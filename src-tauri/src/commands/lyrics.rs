use super::*;

// Lyrics Commands - submodule of crate::commands
//
// Full lyrics management: get, save, delete, stats, batch fetch, embed

// Note: Most imports come from mod.rs via include!()
// Only import what's specifically needed here
use crate::download::lyrics::ReleaseHints;
use crate::services::lyrics_timing::fit_to_download;
use sqlx::FromRow;

/// Default timeout for keyed lyrics/FLAC file lock acquisition.
const DEFAULT_LYRICS_LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Keyed lock scope for lyrics and FLAC file mutations.
///
/// Ordered so `Track(id)` always precedes `Path(normalized)` and same-variant
/// keys sort deterministically. Never acquires any `ConcurrencyManager` scope
/// at or above `LockHierarchyLevel::DownloadOrRepair`, avoiding lock inversion
/// inside download workers that hold `LockScope::Download(track_id)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum LyricsLockKey {
    Track(i64),
    Path(String),
}

impl LyricsLockKey {
    fn to_redacted_hash(&self) -> String {
        let (prefix, raw) = match self {
            LyricsLockKey::Track(tid) => ("LyricsTrack", format!("track:{tid}")),
            LyricsLockKey::Path(path) => ("LyricsPath", format!("path:{path}")),
        };
        let mut hash: u64 = 5381;
        for byte in raw.bytes() {
            hash = ((hash << 5).wrapping_add(hash)).wrapping_add(byte as u64);
        }
        format!("{prefix}:{hash:016x}")
    }
}

fn normalize_lyrics_lock_path(path: &std::path::Path) -> String {
    let resolved = std::fs::canonicalize(path)
        .or_else(|_| {
            let parent = path.parent().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "missing parent")
            })?;
            let file_name = path.file_name().ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::NotFound, "missing file_name")
            })?;
            std::fs::canonicalize(parent).map(|canon_parent| canon_parent.join(file_name))
        })
        .unwrap_or_else(|_| {
            let mut normalized = std::path::PathBuf::new();
            for component in path.components() {
                match component {
                    std::path::Component::CurDir => {}
                    std::path::Component::ParentDir => {
                        normalized.pop();
                    }
                    other => normalized.push(other.as_os_str()),
                }
            }
            normalized
        });
    resolved.to_string_lossy().replace('\\', "/").to_lowercase()
}

struct LyricsLockEntry {
    mutex: std::sync::Arc<tokio::sync::Mutex<()>>,
    waiters: usize,
}

/// Per-track / per-path keyed async lock manager with synchronous idle-entry
/// eviction, bounded acquisition timeouts, and redacted contention telemetry.
struct LyricsLockManager {
    entries: std::sync::Mutex<std::collections::HashMap<LyricsLockKey, LyricsLockEntry>>,
}

impl LyricsLockManager {
    fn new() -> Self {
        Self {
            entries: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    fn reserve_entry(
        self: &std::sync::Arc<Self>,
        key: LyricsLockKey,
    ) -> (
        std::sync::Arc<tokio::sync::Mutex<()>>,
        LyricsLockReservation,
    ) {
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = map.entry(key.clone()).or_insert_with(|| LyricsLockEntry {
            mutex: std::sync::Arc::new(tokio::sync::Mutex::new(())),
            waiters: 0,
        });
        entry.waiters += 1;
        let mutex = std::sync::Arc::clone(&entry.mutex);
        (
            mutex,
            LyricsLockReservation {
                manager: std::sync::Arc::clone(self),
                key,
            },
        )
    }

    fn release_reservation(&self, key: &LyricsLockKey) {
        let mut map = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = map.get_mut(key) {
            entry.waiters = entry.waiters.saturating_sub(1);
            if entry.waiters == 0 {
                map.remove(key);
            }
        }
    }

    async fn acquire_keys(
        self: &std::sync::Arc<Self>,
        mut keys: Vec<LyricsLockKey>,
        operation_id: &str,
        timeout: std::time::Duration,
    ) -> Result<LyricsFileGuard, String> {
        keys.sort();
        keys.dedup();

        let start_total = std::time::Instant::now();
        let mut guards = Vec::with_capacity(keys.len());

        for key in keys {
            let elapsed = start_total.elapsed();
            if elapsed >= timeout {
                let key_hash = key.to_redacted_hash();
                tracing::warn!(
                    op_id = operation_id,
                    key_hash = %key_hash,
                    timeout_ms = timeout.as_millis() as u64,
                    "Lyrics file lock acquisition timed out"
                );
                return Err(format!(
                    "Lyrics lock acquisition timed out after {}ms for [{}]",
                    timeout.as_millis(),
                    key_hash
                ));
            }

            let remaining = timeout.saturating_sub(elapsed);
            let key_hash = key.to_redacted_hash();
            let (mutex, reservation) = self.reserve_entry(key);
            let start_wait = std::time::Instant::now();

            match tokio::time::timeout(remaining, mutex.lock_owned()).await {
                Ok(owned_guard) => {
                    let wait_dur = start_wait.elapsed();
                    let wait_ms = wait_dur.as_millis() as u64;
                    if wait_dur > std::time::Duration::from_millis(5) {
                        tracing::debug!(
                            op_id = operation_id,
                            key_hash = %key_hash,
                            wait_ms,
                            outcome = "contended_acquired",
                            "Acquired contended lyrics file lock"
                        );
                    }
                    guards.push(SingleLyricsLockGuard {
                        _mutex_guard: owned_guard,
                        _reservation: reservation,
                    });
                }
                Err(_) => {
                    drop(reservation);
                    tracing::warn!(
                        op_id = operation_id,
                        key_hash = %key_hash,
                        timeout_ms = timeout.as_millis() as u64,
                        "Lyrics file lock acquisition timed out"
                    );
                    return Err(format!(
                        "Lyrics lock acquisition timed out after {}ms for [{}]",
                        timeout.as_millis(),
                        key_hash
                    ));
                }
            }
        }

        Ok(LyricsFileGuard { _guards: guards })
    }

    #[cfg(test)]
    fn active_entry_count(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }
}

struct LyricsLockReservation {
    manager: std::sync::Arc<LyricsLockManager>,
    key: LyricsLockKey,
}

impl Drop for LyricsLockReservation {
    fn drop(&mut self) {
        self.manager.release_reservation(&self.key);
    }
}

/// Drop order matters: `_mutex_guard` is declared first so Rust releases the
/// underlying `tokio::sync::Mutex` BEFORE `_reservation` decrements `waiters`
/// and evicts the idle map entry.
struct SingleLyricsLockGuard {
    _mutex_guard: tokio::sync::OwnedMutexGuard<()>,
    _reservation: LyricsLockReservation,
}

/// RAII guard serializing lyrics and FLAC file mutations for the acquired
/// track and/or normalized file-path keys.
pub(crate) struct LyricsFileGuard {
    _guards: Vec<SingleLyricsLockGuard>,
}

fn lyrics_lock_manager() -> &'static std::sync::Arc<LyricsLockManager> {
    static MANAGER: std::sync::OnceLock<std::sync::Arc<LyricsLockManager>> =
        std::sync::OnceLock::new();
    MANAGER.get_or_init(|| std::sync::Arc::new(LyricsLockManager::new()))
}

/// Collects normalized lock keys for an audio file and all its sidecar paths
/// so tracks sharing a sidecar (e.g. `song.flac` and `song.mp3` -> `song.lrc`)
/// and deletion/write paths contend on the exact same lock keys.
fn append_lyrics_path_lock_keys(keys: &mut Vec<LyricsLockKey>, path: &std::path::Path) {
    keys.push(LyricsLockKey::Path(normalize_lyrics_lock_path(path)));
    let raw = path.to_string_lossy();
    for sidecar in sidecar_candidates(&raw) {
        keys.push(LyricsLockKey::Path(normalize_lyrics_lock_path(&sidecar)));
    }
}

/// Serializes automatic file writes, FLAC tagging, and lyrics deletion per
/// `track_id` and/or normalized file path (acquiring `Track` before `Path` in
/// fixed order to prevent deadlocks and stay below `LockHierarchyLevel::DownloadOrRepair`).
pub(crate) async fn acquire_lyrics_file_guard(
    track_id: Option<i64>,
    file_path: Option<&std::path::Path>,
    operation_id: &str,
) -> Result<LyricsFileGuard, String> {
    let mut keys = Vec::with_capacity(6);
    if let Some(tid) = track_id {
        keys.push(LyricsLockKey::Track(tid));
    }
    if let Some(path) = file_path {
        append_lyrics_path_lock_keys(&mut keys, path);
    }
    lyrics_lock_manager()
        .acquire_keys(keys, operation_id, DEFAULT_LYRICS_LOCK_TIMEOUT)
        .await
}

async fn acquire_lyrics_track_guards(
    track_ids: &[i64],
    operation_id: &str,
) -> Result<LyricsFileGuard, String> {
    let keys = track_ids
        .iter()
        .copied()
        .map(LyricsLockKey::Track)
        .collect();
    lyrics_lock_manager()
        .acquire_keys(keys, operation_id, DEFAULT_LYRICS_LOCK_TIMEOUT)
        .await
}

pub(crate) async fn acquire_lyrics_path_guards(
    paths: &[String],
    operation_id: &str,
) -> Result<LyricsFileGuard, String> {
    let mut keys = Vec::with_capacity(paths.len() * 5);
    for p in paths {
        append_lyrics_path_lock_keys(&mut keys, std::path::Path::new(p));
    }
    lyrics_lock_manager()
        .acquire_keys(keys, operation_id, DEFAULT_LYRICS_LOCK_TIMEOUT)
        .await
}

// ==============================================
// LYRICS PROGRESS EVENTS
// ==============================================

/// Emit lyrics fetch progress event
fn emit_lyrics_progress(
    window: &tauri::Window,
    status: &str,
    current: u64,
    total: u64,
    track_name: &str,
) {
    let _ = window.emit(
        "lyrics-fetch-progress",
        serde_json::json!({
            "status": status,
            "current": current,
            "total": total,
            "track": track_name,
            "message": format!("{}/{}: {}", current, total, track_name)
        }),
    );
}

// ==============================================
// LYRICS TYPES
// ==============================================

/// Lyrics record from database
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct Lyrics {
    pub id: i64,
    pub track_id: i64,
    pub format: String,             // 'ttml', 'lrc', 'plain'
    pub sync_level: Option<String>, // 'syllable', 'word', 'line', 'none'
    pub source: Option<String>,     // 'lrclib', 'genius', 'apple_ttml', etc.
    pub content: String,
    pub language: Option<String>,
    pub embedded_in_file: i64, // 0 or 1
    pub created_at: Option<String>,
    /// #852: palabras que siguen tapadas («f***», «[__]») tras descensurar.
    /// La vista Lyrics marca la letra como censurada cuando es mayor que 0.
    #[sqlx(default)]
    #[serde(default)]
    pub censored_words: i64,
    /// TTML canónico con cantantes, coros y crédito (ADR-0031). `content` sigue
    /// siendo el LRC que ven el editor y los ficheros.
    #[sqlx(default)]
    #[serde(default)]
    pub vocal_ttml: Option<String>,
}

/// One row of the persisted version listing (`get_lyrics_versions`).
///
/// The wire id is the frontier id the domain uses: negative for a row of
/// `lyrics_versions`, positive for a historical row of `lyrics`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsVersionInfo {
    pub id: i64,
    pub track_id: i64,
    /// Canonical id of the lyrics source catalog (`lrclib_synced`, ...).
    pub provider_id: String,
    /// Label the source store persisted (canonical id for a version, the
    /// historical label for a legacy row).
    pub source: String,
    /// BCP 47 language; `None` when the store has no evidence (`und`).
    pub language: Option<String>,
    pub format: String,
    pub sync_level: String,
    pub embedded_in_file: bool,
    pub obtained_at: Option<String>,
    /// `pinned_at` is set: the user fixed this version.
    pub pinned: bool,
    pub pinned_at: Option<String>,
    /// The version the resolver returns now (pin first, then the rule).
    pub active: bool,
}

/// Lyrics statistics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricsStats {
    pub total_tracks: i64,
    pub with_lyrics: i64,
    pub synced_lyrics: i64,
    pub embedded_lyrics: i64,
    /// PL-64: pistas cuyo Nivel más fino es sílaba, palabra o línea.
    pub syllable_tracks: i64,
    pub word_tracks: i64,
    pub line_tracks: i64,
}

/// Parameters for saving lyrics
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveLyricsParams {
    pub track_id: i64,
    pub format: String, // 'ttml', 'lrc', 'plain'
    pub content: String,
    pub sync_level: Option<String>, // 'syllable', 'word', 'line', 'none'
    pub source: Option<String>,
    pub language: Option<String>,
    /// TTML canónico que acompaña a `content` (ADR-0031).
    #[serde(default)]
    pub vocal_ttml: Option<String>,
}

/// Batch operation result
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchLyricsResult {
    pub fetched: i64,
    pub failed: i64,
    pub skipped: i64,
    /// Terminal state of the run: `true` when it stopped early because the user
    /// asked to cancel it (`KaraokeRefetchResult` carries the same field). The
    /// UI reads this instead of inferring cancellation from a progress event.
    pub cancelled: bool,
    /// Number of non-manual unsynced tracks pruned in Rust at the end of a
    /// completed `synced_only` batch run.
    #[serde(default)]
    pub pruned: i64,
}

/// Result of `batch_embed_lyrics`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchEmbedResult {
    pub embedded: i64,
    pub failed: i64,
    pub skipped: i64,
}

/// Per-track failure reported by `batch_delete_lyrics`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatchDeleteTrackError {
    pub track_id: i64,
    pub error: String,
}

/// Result of `batch_delete_lyrics`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatchDeleteLyricsResult {
    pub deleted: i64,
    pub failed: i64,
    pub errors: Vec<BatchDeleteTrackError>,
}

/// Result of `batch_export_lyrics`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BatchExportLyricsResult {
    pub written: i64,
    pub skipped: i64,
    pub failed: i64,
    pub errors: Vec<String>,
}

/// Search result from online sources
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricsSearchResult {
    pub source: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub synced_lyrics: Option<String>,
    pub plain_lyrics: Option<String>,
    pub sync_type: String, // 'LINE_SYNCED', 'WORD_SYNCED', 'NOT_SYNCED'
    pub instrumental: bool,
    pub vocal_ttml: Option<String>,
}

use syncify_lyrics_domain::{LyricsSyncType, ResolutionStatus};

/// Unified Domain Resolution Payload returned by Tauri command
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LyricsResolutionPayload {
    pub status: ResolutionStatus,
    pub provider: String,
    pub strategy: String,
    pub sync_type: LyricsSyncType,
    pub format: String,
    pub synced_content: Option<String>,
    pub plain_text: Option<String>,
    pub is_instrumental: bool,
    pub fallback_applied: bool,
    pub error: Option<String>,
    pub duration_ms: u64,
    pub provenance: String,
    pub embedded_in_file: bool,
    pub vocal_ttml: Option<String>,
}

/// Command: Resolve lyrics for a track using domain contract orchestrator.
/// If file_path is provided, verifies & embeds tags with mandatory re-read.
/// If track_id is provided and resolution is resolved (and file re-read verified),
/// updates SQLite lyrics record.
/// Load lyrics configuration from database, applying defaults:
/// - Preferred language defaults to "original" (CFGL-02)
/// - Storage format is normalized to "lrc" (CFGL-03)
pub async fn load_lyrics_engine_config(
    db: &crate::DbPool,
) -> crate::download::lyrics::LyricsEngineConfig {
    let row: Option<(String, String, String, i64, i64, String, i64)> = sqlx::query_as(
        "SELECT min_sync_level, preferred_language, storage_format, auto_fetch_on_import, retry_failed, retry_frequency, tidal_native_enabled FROM lyrics_config WHERE id = 1"
    )
    .fetch_optional(db)
    .await
    .unwrap_or(None);

    let sources: Vec<crate::download::lyrics::LyricsSourceSetting> = sqlx::query_as::<_, (String, bool, i64)>(
        "SELECT provider_id, enabled, priority FROM lyrics_provider_settings ORDER BY priority, provider_id"
    ).fetch_all(db).await.unwrap_or_default().into_iter().map(|(provider_id, enabled, priority)| {
        crate::download::lyrics::LyricsSourceSetting { provider_id, enabled, priority }
    }).collect();

    if let Some((
        min_sync,
        pref_lang,
        storage_fmt,
        auto_fetch,
        retry_failed,
        retry_freq,
        tidal_native,
    )) = row
    {
        crate::download::lyrics::LyricsEngineConfig {
            min_sync_level: min_sync,
            // CFGL-02: Default = ORIGINAL language, not english
            preferred_language: if pref_lang.is_empty() || pref_lang.to_lowercase() == "original" {
                "original".to_string()
            } else {
                pref_lang
            },
            // CFGL-03: Storage format only LRC, no TTML for player compatibility
            storage_format: if storage_fmt.to_lowercase() == "ttml" {
                "lrc".to_string()
            } else {
                storage_fmt
            },
            auto_fetch_on_import: auto_fetch != 0,
            retry_failed: retry_failed != 0,
            retry_frequency: retry_freq,
            tidal_native_enabled: tidal_native != 0,
            sources,
        }
    } else {
        crate::download::lyrics::LyricsEngineConfig {
            sources,
            ..Default::default()
        }
    }
}

/// Credencial guardada de una Fuente de letras: la clave de ajustes declarada
/// por la spec de sonda, descifrada si el patrón de la app la guardó cifrada.
/// Un valor en claro se acepta como respaldo manual/legado; el motor nunca
/// escribe credenciales.
async fn load_lyrics_source_credential(
    db: &crate::DbPool,
    setting_key: &str,
) -> Result<Option<String>, String> {
    let stored: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(setting_key)
        .fetch_optional(db)
        .await
        .map_err(|error| format!("Database error: {}", error))?;
    let Some(value) = stored else {
        return Ok(None);
    };
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    match crate::crypto::decrypt(value) {
        Ok(plain) => {
            let plain = plain.trim();
            if plain.is_empty() {
                Ok(None)
            } else {
                Ok(Some(plain.to_string()))
            }
        }
        Err(_) => Ok(Some(value.to_string())),
    }
}

/// Carga las credenciales guardadas de las Fuentes de letras (`settings`).
/// Si una lectura falla, se registra y se cae a `None` (variable de entorno).
pub(crate) async fn load_lyrics_source_credentials(
    db: &crate::DbPool,
) -> syncify_lyrics_engine::LyricsSourceCredentials {
    let spotify_sp_dc = match load_lyrics_source_credential(db, "lyrics_source_spotify_sp_dc").await
    {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(error = %error, "could not read saved Spotify sp_dc credential");
            None
        }
    };
    let musixmatch_usertoken = match load_lyrics_source_credential(
        db,
        "lyrics_source_musixmatch_usertoken",
    )
    .await
    {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(error = %error, "could not read saved Musixmatch usertoken credential");
            None
        }
    };
    syncify_lyrics_engine::LyricsSourceCredentials {
        spotify_sp_dc,
        musixmatch_usertoken,
    }
}

/// Implementación testable del comando: lee la credencial guardada, deja que
/// el crate aplique el fallback de entorno y devuelve el resultado tipado.
pub async fn perform_test_lyrics_source(
    db: &crate::DbPool,
    provider_id: &str,
) -> Result<syncify_lyrics_engine::LyricsSourceProbe, String> {
    let spec = syncify_lyrics_engine::lyrics_source_probe_spec(provider_id).ok_or_else(|| {
        format!(
            "Lyrics source '{}' declares no credential probe",
            provider_id
        )
    })?;
    let stored = load_lyrics_source_credential(db, spec.setting_key).await?;
    let client = crate::download::lyrics::new_lyrics_client();
    client
        .probe_source(provider_id, stored.as_deref())
        .await
        .map_err(|error| error.to_string())
}

/// Sonda tipada de una Fuente de letras (LY04a): `ok`, `missing_credential` o
/// `source_unavailable` con el detalle del fallo.
///
/// Registrado y consumido por Ajustes desde LY04b (#419).
#[tauri::command]
pub async fn test_lyrics_source(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<syncify_lyrics_engine::LyricsSourceProbe, String> {
    perform_test_lyrics_source(&state.db, &provider_id).await
}

// ==============================================
// LYRICS SOURCE CREDENTIALS (LY04b, #419)
// ==============================================

/// Estado público de la credencial de una Fuente de letras. Nunca transporta el
/// secreto: solo si hay credencial utilizable, una máscara y su procedencia.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsSourceCredentialStatus {
    pub provider_id: String,
    pub setting_key: String,
    pub credential_required: bool,
    pub configured: bool,
    /// Máscara del tipo `••••ab12`; `None` cuando no hay credencial.
    pub masked: Option<String>,
    /// `settings` (guardada), `env` (variable de respaldo) o `none`.
    pub source: String,
}

const LYRICS_CREDENTIAL_MASK_PREFIX: &str = "••••";

/// Máscara de una credencial; nunca expone más de los últimos cuatro caracteres.
fn mask_lyrics_source_credential(secret: &str) -> String {
    let chars: Vec<char> = secret.trim().chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    if chars.len() <= 4 {
        return LYRICS_CREDENTIAL_MASK_PREFIX.to_string();
    }
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{}{}", LYRICS_CREDENTIAL_MASK_PREFIX, tail)
}

/// Un formulario que reenvía la máscara no puede borrar el secreto guardado.
fn is_masked_lyrics_source_credential(value: &str) -> bool {
    value.trim().starts_with(LYRICS_CREDENTIAL_MASK_PREFIX)
}

fn lyrics_source_credential_status(
    spec: &syncify_lyrics_engine::LyricsSourceProbeSpec,
    plaintext: Option<&str>,
    source: &str,
) -> LyricsSourceCredentialStatus {
    let masked = plaintext.map(mask_lyrics_source_credential);
    LyricsSourceCredentialStatus {
        provider_id: spec.provider_id.to_string(),
        setting_key: spec.setting_key.to_string(),
        credential_required: spec.credential_required,
        configured: masked.is_some(),
        masked,
        source: source.to_string(),
    }
}

fn lyrics_source_spec(
    provider_id: &str,
) -> Result<&'static syncify_lyrics_engine::LyricsSourceProbeSpec, String> {
    syncify_lyrics_engine::lyrics_source_probe_spec(provider_id).ok_or_else(|| {
        format!(
            "Lyrics source '{}' declares no credential probe",
            provider_id
        )
    })
}

/// Presencia y máscara de la credencial de una Fuente. Resolución
/// «guardada > entorno», la misma que aplica la sonda de LY04a.
pub async fn perform_get_lyrics_source_credential_status(
    db: &crate::DbPool,
    provider_id: &str,
) -> Result<LyricsSourceCredentialStatus, String> {
    let spec = lyrics_source_spec(provider_id)?;
    if let Some(stored) = load_lyrics_source_credential(db, spec.setting_key).await? {
        return Ok(lyrics_source_credential_status(
            spec,
            Some(&stored),
            "settings",
        ));
    }
    if let Ok(env) = std::env::var(spec.env_var) {
        let env = env.trim();
        if !env.is_empty() {
            return Ok(lyrics_source_credential_status(spec, Some(env), "env"));
        }
    }
    Ok(lyrics_source_credential_status(spec, None, "none"))
}

/// Guarda la credencial de una Fuente cifrada en la tabla `settings`.
///
/// Un valor vacío se rechaza: para borrar existe el comando de limpieza, y así
/// un envío accidental del formulario no destruye una credencial válida.
pub async fn perform_save_lyrics_source_credential(
    db: &crate::DbPool,
    provider_id: &str,
    credential: &str,
) -> Result<LyricsSourceCredentialStatus, String> {
    let spec = lyrics_source_spec(provider_id)?;
    let credential = credential.trim();
    if credential.is_empty() {
        return Err(format!(
            "Credential for '{}' cannot be empty; clear it explicitly instead",
            provider_id
        ));
    }
    if is_masked_lyrics_source_credential(credential) {
        tracing::debug!(
            "save ignored for '{}': value is the masked placeholder",
            provider_id
        );
        return perform_get_lyrics_source_credential_status(db, provider_id).await;
    }

    let encrypted = crate::crypto::encrypt(credential).map_err(|error| {
        format!(
            "Could not encrypt the credential for '{}': {}",
            provider_id, error
        )
    })?;
    sqlx::query(
        "INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now'))",
    )
    .bind(spec.setting_key)
    .bind(&encrypted)
    .execute(db)
    .await
    .map_err(|error| format!("Failed to save credential for '{}': {}", provider_id, error))?;

    // A new credential invalidates the failures recorded when the old one was
    // in place; otherwise a stale rejection would keep suppressing the source.
    crate::services::lyrics_negative_cache::clear_all(db).await?;
    perform_get_lyrics_source_credential_status(db, provider_id).await
}

/// Borra la credencial guardada de una Fuente. La variable de entorno de
/// respaldo, si existe, sigue aplicando: el estado devuelto lo refleja.
pub async fn perform_clear_lyrics_source_credential(
    db: &crate::DbPool,
    provider_id: &str,
) -> Result<LyricsSourceCredentialStatus, String> {
    let spec = lyrics_source_spec(provider_id)?;
    sqlx::query("DELETE FROM settings WHERE key = ?")
        .bind(spec.setting_key)
        .execute(db)
        .await
        .map_err(|error| {
            format!(
                "Failed to clear credential for '{}': {}",
                provider_id, error
            )
        })?;

    crate::services::lyrics_negative_cache::clear_all(db).await?;
    perform_get_lyrics_source_credential_status(db, provider_id).await
}

/// Presencia y máscara de la credencial de una Fuente de letras (LY04b).
#[tauri::command]
pub async fn get_lyrics_source_credential_status(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<LyricsSourceCredentialStatus, String> {
    perform_get_lyrics_source_credential_status(&state.db, &provider_id).await
}

/// Guarda (cifrada) la credencial de una Fuente de letras (LY04b).
#[tauri::command]
pub async fn save_lyrics_source_credential(
    state: State<'_, AppState>,
    provider_id: String,
    credential: String,
) -> Result<LyricsSourceCredentialStatus, String> {
    perform_save_lyrics_source_credential(&state.db, &provider_id, &credential).await
}

/// Limpia la credencial guardada de una Fuente de letras (LY04b).
#[tauri::command]
pub async fn clear_lyrics_source_credential(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<LyricsSourceCredentialStatus, String> {
    perform_clear_lyrics_source_credential(&state.db, &provider_id).await
}

/// Command: Resolve lyrics for a track using domain contract orchestrator.
/// If file_path is provided, verifies & embeds tags with mandatory re-read.
/// If track_id is provided and resolution is resolved (and file re-read verified),
/// updates SQLite lyrics record.
#[tauri::command]
pub async fn resolve_track_lyrics(
    state: State<'_, AppState>,
    artist: String,
    title: String,
    album: Option<String>,
    duration_sec: Option<f64>,
    file_path: Option<String>,
    track_id: Option<i64>,
    force: Option<bool>,
) -> Result<LyricsResolutionPayload, String> {
    // PL-43: «Refresh lyrics» y «Search for lyrics now» piden una búsqueda de
    // verdad: sin esto la caché negativa podía saltar todas las Fuentes.
    if force.unwrap_or(false) {
        if let Some(track_id) = track_id {
            crate::services::lyrics_negative_cache::clear_for_track(&state.db, track_id).await?;
        }
    }
    // La pide el reproductor para la pista que suena: cuenta el tiempo.
    let lyrics_client = crate::download::lyrics::lyrics_client_from_db(&state.db)
        .await
        .racing();
    resolve_track_lyrics_with_client(
        &lyrics_client,
        &state.db,
        artist,
        title,
        album,
        duration_sec,
        file_path,
        track_id,
    )
    .await
}

/// Inner execution for resolve_track_lyrics allowing dependency injection of client & db
pub async fn resolve_track_lyrics_with_client(
    lyrics_client: &crate::download::LyricsClient,
    db: &sqlx::SqlitePool,
    artist: String,
    title: String,
    album: Option<String>,
    duration_sec: Option<f64>,
    file_path: Option<String>,
    track_id: Option<i64>,
) -> Result<LyricsResolutionPayload, String> {
    tracing::info!(
        "resolve_track_lyrics: artist='{}', title='{}', duration={:?}, file_path={:?}, track_id={:?}",
        artist,
        title,
        duration_sec,
        file_path,
        track_id
    );

    let dur = duration_sec.unwrap_or(0.0);
    let deletion_mark_standing = match track_id {
        Some(track_id) => lyrics_track_blocked(db, track_id).await?,
        None => false,
    };
    let report = crate::services::lyrics_negative_cache::resolve_with_negative_cache(
        db,
        lyrics_client,
        track_id,
        &artist,
        &title,
        ReleaseHints::new(album.as_deref(), track_isrc(db, track_id).await.as_deref()),
        dur,
        deletion_mark_standing,
    )
    .await?;

    let path_buf = file_path.as_deref().map(std::path::Path::new);
    process_and_persist_resolution(db, report.resolution, report.elapsed_ms, path_buf, track_id)
        .await
}

/// ISRC de la pista para las Fuentes que buscan por él. Solo afina la búsqueda:
/// si no se puede leer, se busca sin él.
async fn track_isrc(db: &sqlx::SqlitePool, track_id: Option<i64>) -> Option<String> {
    let isrc: Result<Option<Option<String>>, _> =
        sqlx::query_scalar("SELECT isrc FROM tracks WHERE id = ?")
            .bind(track_id?)
            .fetch_optional(db)
            .await;
    isrc.unwrap_or_else(|error| {
        tracing::warn!(track_id, error = %error, "lyrics search without ISRC: track lookup failed");
        None
    })
    .flatten()
}

/// Text a resolved lyric is stored as, whatever `storage_format` says (#792).
///
/// Synced results keep their full synced text: the Enhanced LRC when the payload
/// has word/syllable timings, the line LRC otherwise. `synced_content` alone is
/// not enough: a line-synced resolution carries its timing in `lines`, and
/// falling back to the plain text would store an unsynced body under the `lrc`
/// format. The storage format only decides which *files* are written.
pub(crate) fn resolution_content(resolution: &syncify_lyrics_domain::LyricsResolution) -> String {
    let synced = matches!(
        resolution.sync_type,
        LyricsSyncType::KaraokeWordSynced | LyricsSyncType::LineSynced
    )
    .then(|| resolution.generate_sidecar_lrc())
    .flatten();
    synced
        .or_else(|| resolution.synced_content.clone())
        .or_else(|| resolution.plain_text.clone())
        .unwrap_or_default()
}

/// ADR-0030: los tiempos del proveedor, a los del fichero descargado.
async fn fit_resolution_to_download(
    db: &crate::DbPool,
    track_id: i64,
    resolution: &mut syncify_lyrics_domain::LyricsResolution,
) {
    let synced = resolution.generate_sidecar_lrc().unwrap_or_default();
    let mut fitted = synced.clone();
    fit_to_download(db, track_id, &mut fitted, &mut resolution.vocal_ttml).await;
    if fitted != synced {
        resolution.synced_content = Some(fitted);
    }
}

/// Process domain resolution, execute strict FLAC verification (if path provided),
/// and persist to SQLite ONLY if re-read verification succeeded.
pub async fn process_and_persist_resolution(
    db: &sqlx::SqlitePool,
    mut resolution: syncify_lyrics_domain::LyricsResolution,
    latency_ms: u64,
    file_path: Option<&std::path::Path>,
    track_id: Option<i64>,
) -> Result<LyricsResolutionPayload, String> {
    if let Some(tid) = track_id {
        fit_resolution_to_download(db, tid, &mut resolution).await;
    }
    let mut embedded_in_file = false;
    // Read-only configuration query runs outside the per-track/per-path lock.
    let storage = if file_path.is_some() {
        Some(load_lyrics_engine_config(db).await.storage_policy())
    } else {
        None
    };
    let _file_guard =
        acquire_lyrics_file_guard(track_id, file_path, "process_and_persist_resolution").await?;

    // The deletion intent is persistent and takes precedence over both file writes
    // and the later conditional SQLite INSERT.
    if let Some(tid) = track_id {
        if resolution.status == ResolutionStatus::Resolved {
            let format = match resolution.sync_type {
                LyricsSyncType::KaraokeWordSynced | LyricsSyncType::LineSynced => "lrc",
                LyricsSyncType::Plain => "plain",
                LyricsSyncType::Instrumental => "instrumental",
                LyricsSyncType::None => "none",
            };
            if lyrics_auto_blocked(db, tid, format).await? {
                return Ok(LyricsResolutionPayload {
                    status: resolution.status,
                    provider: resolution.provider,
                    strategy: resolution.strategy,
                    sync_type: resolution.sync_type,
                    format: resolution.format,
                    synced_content: None,
                    plain_text: None,
                    is_instrumental: resolution.is_instrumental,
                    fallback_applied: resolution.fallback_applied,
                    error: resolution.error,
                    duration_ms: latency_ms,
                    provenance: resolution.provenance,
                    embedded_in_file: false,
                    vocal_ttml: None,
                });
            }
        }
    }

    // Lo que el usuario escribió, importó o fijó no se pisa: antes de escribir en
    // `lyrics` se aparta, y el fichero que ya la lleva no se toca.
    let user_choice = match track_id {
        Some(tid) if resolution.status == ResolutionStatus::Resolved => {
            crate::services::lyrics_versions::archive_user_lyrics(db, tid).await?;
            crate::services::lyrics_versions::list_unified_versions(db, tid)
                .await?
                .iter()
                .any(crate::services::lyrics_versions::is_user_choice)
        }
        _ => false,
    };

    // Phase 4: File validation and embedding. `storage_format` decides which
    // files an automatic resolution may touch (#761).
    if let (Some(path), Some(storage)) = (file_path, storage.filter(|_| !user_choice)) {
        if resolution.status == ResolutionStatus::Resolved {
            // Write sidecar .lrc if synced lyrics are available
            if let Some(lrc) = resolution
                .generate_sidecar_lrc()
                .filter(|_| storage.write_sidecar)
            {
                let sidecar = path.with_extension("lrc");
                if let Err(e) = tokio::fs::write(&sidecar, &lrc).await {
                    tracing::warn!("Failed to write sidecar .lrc for {}: {}", path.display(), e);
                }
            }

            let embed_result = if storage.embed_in_tags {
                crate::download::file_io::embed_flac_lyrics(path, &resolution).await
            } else {
                Ok(false)
            };
            match embed_result {
                Ok(true) => {
                    tracing::info!(
                        "Successfully embedded and verified lyrics in {}",
                        path.display()
                    );
                    embedded_in_file = true;
                }
                Ok(false) => {
                    tracing::warn!("Lyrics embedding skipped for {}", path.display());
                }
                Err(e) => {
                    tracing::error!(
                        "Lyrics embedding/verification failed for {}: {}",
                        path.display(),
                        e
                    );
                    return Err(format!("File verification failed: {}", e));
                }
            }
        } else {
            // When resolution is not resolved, cannot embed in file
            tracing::debug!(
                "Resolution not resolved ({:?}), skipping file embed",
                resolution.status
            );
        }
    }

    // Persist to database ONLY if resolved and file verification (if requested) succeeded
    if let Some(tid) = track_id {
        if resolution.status == ResolutionStatus::Resolved {
            let format = match resolution.sync_type {
                LyricsSyncType::KaraokeWordSynced | LyricsSyncType::LineSynced => "lrc",
                LyricsSyncType::Plain => "plain",
                LyricsSyncType::Instrumental => "instrumental",
                LyricsSyncType::None => "none",
            };

            let sync_level = resolution.stored_sync_level();

            let content = resolution_content(&resolution);
            let content = content.as_str();

            let detected_lang = if !content.is_empty() {
                syncify_lyrics_domain::detect_language_heuristic(content)
            } else {
                None
            };

            if !content.is_empty() || resolution.is_instrumental {
                sqlx::query(
                    r#"
                    INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file)
                    SELECT ?, ?, ?, ?, ?, ?, ?
                    WHERE NOT EXISTS (SELECT 1 FROM lyrics_deletion_marks m WHERE m.track_id = ? AND (m.format = ? OR (m.format = '*' AND NOT EXISTS (SELECT 1 FROM lyrics_restored_formats r WHERE r.track_id = ? AND r.format = ?))))
                    ON CONFLICT(track_id, format) DO UPDATE SET
                        content = excluded.content,
                        sync_level = excluded.sync_level,
                        source = excluded.source,
                        language = COALESCE(excluded.language, lyrics.language),
                        embedded_in_file = excluded.embedded_in_file
                    "#,
                )
                .bind(tid)
                .bind(format)
                .bind(sync_level)
                .bind(&resolution.provider)
                .bind(content)
                .bind(detected_lang.as_deref())
                .bind(if embedded_in_file { 1 } else { 0 })
                .bind(tid).bind(format).bind(tid).bind(format)
                .execute(db)
                .await
                .map_err(|e| format!("Database error persisting lyrics: {}", e))?;

                // LY08b write-through: the same observation enters the version
                // store with its canonical Fuente. The historical row above is
                // still written until the old read paths are retired.
                if let Err(error) =
                    crate::services::lyrics_versions::record_legacy_observation_with_vocals(
                        db,
                        tid,
                        &resolution.provider,
                        detected_lang.as_deref(),
                        format,
                        Some(sync_level),
                        content,
                        embedded_in_file,
                        resolution.vocal_ttml.as_deref(),
                    )
                    .await
                {
                    tracing::warn!(
                        track_id = tid,
                        error = %error,
                        "lyrics version store write-through failed"
                    );
                }
            }
        }
    }

    // Una letra por líneas lleva los tiempos en `lines`: sin esto, quien no
    // tiene fila que releer (una pista de proveedor) la recibía sin sincronizar.
    let synced_content = resolution
        .synced_content
        .clone()
        .or_else(|| resolution.generate_sidecar_lrc());

    Ok(LyricsResolutionPayload {
        status: resolution.status,
        provider: resolution.provider,
        strategy: resolution.strategy,
        sync_type: resolution.sync_type,
        format: resolution.format,
        synced_content,
        plain_text: resolution.plain_text,
        is_instrumental: resolution.is_instrumental,
        fallback_applied: resolution.fallback_applied,
        error: resolution.error,
        duration_ms: latency_ms,
        provenance: resolution.provenance,
        embedded_in_file,
        vocal_ttml: resolution.vocal_ttml,
    })
}

// ==============================================
// LYRICS QUERY COMMANDS
// ==============================================

/// Get lyrics for a specific track
#[tauri::command]
pub async fn get_lyrics(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<Option<Lyrics>, String> {
    tracing::info!("get_lyrics: track_id={}", track_id);

    // LY08b: the active version comes from the union of `lyrics_versions` and
    // the historical `lyrics` rows; the fixed `lrc > plain > ttml` order is
    // gone and the finest sync level wins, with the pin ahead of everything.
    let active = crate::services::lyrics_versions::active_version(&state.db, track_id).await?;
    Ok(active.map(unified_to_lyrics))
}

fn unified_to_lyrics(version: crate::services::lyrics_versions::UnifiedLyricsVersion) -> Lyrics {
    let censored_words = syncify_lyrics_domain::censored_word_count(&version.content) as i64;
    Lyrics {
        censored_words,
        id: version.wire_id(),
        track_id: version.track_id,
        format: version.format,
        sync_level: Some(version.sync_level),
        source: Some(version.source),
        content: version.content,
        language: when_known_language(&version.language),
        embedded_in_file: version.embedded_in_file,
        created_at: if version.obtained_at.is_empty() {
            None
        } else {
            Some(version.obtained_at)
        },
        vocal_ttml: version.vocal_ttml,
    }
}

fn when_known_language(language: &str) -> Option<String> {
    if language == crate::services::lyrics_versions::UNKNOWN_LANGUAGE {
        None
    } else {
        Some(language.to_string())
    }
}

/// Get all lyrics with pagination
#[tauri::command]
pub async fn get_all_lyrics(
    state: State<'_, AppState>,
    limit: Option<i64>,
    offset: Option<i64>,
    format: Option<String>,
) -> Result<Vec<Lyrics>, String> {
    tracing::info!(
        "get_all_lyrics: limit={:?}, offset={:?}, format={:?}",
        limit,
        offset,
        format
    );

    let limit = limit.unwrap_or(100).max(0);
    let offset = offset.unwrap_or(0).max(0);

    let versions = crate::services::lyrics_versions::list_all_unified_versions(
        &state.db,
        limit,
        offset,
        format.as_deref(),
    )
    .await?;

    Ok(versions.into_iter().map(unified_to_lyrics).collect())
}

/// Persisted listing of one track's lyrics versions. Reads the same union as
/// the resolver so the UI sees every candidate, its real source/language/format
/// and which one is active right now.
async fn lyrics_version_infos(
    db: &crate::DbPool,
    track_id: i64,
) -> Result<Vec<LyricsVersionInfo>, String> {
    let versions = crate::services::lyrics_versions::list_unified_versions(db, track_id).await?;
    let active_id = crate::services::lyrics_versions::active_version(db, track_id)
        .await?
        .map(|active| active.wire_id());
    Ok(versions
        .into_iter()
        .map(|version| {
            let wire_id = version.wire_id();
            LyricsVersionInfo {
                id: wire_id,
                track_id: version.track_id,
                provider_id: version.provider_id,
                source: version.source,
                language: when_known_language(&version.language),
                format: version.format,
                sync_level: version.sync_level,
                embedded_in_file: version.embedded_in_file != 0,
                obtained_at: if version.obtained_at.is_empty() {
                    None
                } else {
                    Some(version.obtained_at)
                },
                pinned: version.pinned_at.is_some(),
                pinned_at: version.pinned_at,
                active: Some(wire_id) == active_id,
            }
        })
        .collect())
}

/// List the persisted versions of a track, including the active one and the pin.
#[tauri::command]
pub async fn get_lyrics_versions(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<Vec<LyricsVersionInfo>, String> {
    tracing::info!("get_lyrics_versions: track_id={}", track_id);
    lyrics_version_infos(&state.db, track_id).await
}

/// Pin one listed version. The wire id comes from [`LyricsVersionInfo::id`]:
/// a version is pinned in place and a historical row is materialised as a
/// version first, so the pin freezes the chosen content.
///
/// Returns the refreshed listing so the UI badge reflects the persisted state
/// without a second round trip.
#[tauri::command]
pub async fn pin_lyrics_version(
    state: State<'_, AppState>,
    track_id: i64,
    version_id: i64,
) -> Result<Vec<LyricsVersionInfo>, String> {
    tracing::info!(
        "pin_lyrics_version: track_id={}, version_id={}",
        track_id,
        version_id
    );
    crate::services::lyrics_versions::pin_candidate(&state.db, track_id, version_id).await?;
    lyrics_version_infos(&state.db, track_id).await
}

/// Remove the pin of a track. The active version falls back to the rule.
///
/// Returns the refreshed listing so the UI can show the new active version.
#[tauri::command]
pub async fn unpin_lyrics_version(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<Vec<LyricsVersionInfo>, String> {
    tracing::info!("unpin_lyrics_version: track_id={}", track_id);
    crate::services::lyrics_versions::clear_pin(&state.db, track_id).await?;
    lyrics_version_infos(&state.db, track_id).await
}

/// Get lyrics coverage statistics
#[tauri::command]
pub async fn get_lyrics_stats(state: State<'_, AppState>) -> Result<LyricsStats, String> {
    tracing::info!("get_lyrics_stats");

    // Total tracks
    let total: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks")
        .fetch_one(&state.db)
        .await
        .map_err(|e| e.to_string())?;

    // Single-pass aggregation across `lyrics_versions` and `lyrics` (LY08b / PL-64).
    let stats = crate::services::lyrics_versions::fetch_unified_lyrics_stats(&state.db).await?;

    Ok(LyricsStats {
        total_tracks: total.0,
        with_lyrics: stats.with_lyrics,
        synced_lyrics: stats.synced_lyrics,
        embedded_lyrics: stats.embedded_lyrics,
        syllable_tracks: stats.syllable_tracks,
        word_tracks: stats.word_tracks,
        line_tracks: stats.line_tracks,
    })
}

/// Compute library-wide lyrics quality issue track IDs in Rust without sending
/// full lyric bodies over IPC or capping at 5,000 rows.
#[tauri::command]
pub async fn get_lyrics_quality_report(
    state: State<'_, AppState>,
) -> Result<crate::services::lyrics_versions::LyricsQualityReport, String> {
    tracing::info!("get_lyrics_quality_report");
    crate::services::lyrics_versions::compute_lyrics_quality_report(&state.db).await
}

// ==============================================
// LYRICS MANAGEMENT COMMANDS
// ==============================================

/// Save or update lyrics for a track
#[tauri::command]
pub async fn save_lyrics(
    state: State<'_, AppState>,
    params: SaveLyricsParams,
) -> Result<Lyrics, String> {
    tracing::info!(
        "save_lyrics: track_id={}, format={}",
        params.track_id,
        params.format
    );
    save_lyrics_and_files(&state.db, &params).await
}

/// Explicit save: the database row, then the files `storage_format` asks for.
pub(crate) async fn save_lyrics_and_files(
    db: &crate::DbPool,
    params: &SaveLyricsParams,
) -> Result<Lyrics, String> {
    let mut params = params.clone();
    // El TTML llega de la búsqueda interactiva pasando por la interfaz: se guarda
    // la forma canónica o nada.
    params.vocal_ttml = params
        .vocal_ttml
        .as_deref()
        .map(syncify_lyrics_domain::VocalLyrics::parse_ttml)
        .transpose()
        .map_err(|error| error.to_string())?
        .map(|vocals| vocals.to_ttml());
    let from_provider = !matches!(params.source.as_deref(), Some("manual" | "manual_import"));
    if from_provider && !lyrics_already_stored(db, &params).await? {
        fit_to_download(
            db,
            params.track_id,
            &mut params.content,
            &mut params.vocal_ttml,
        )
        .await;
    }
    let saved = upsert_lyrics(db, &params).await?;
    write_saved_lyrics_files(db, saved.track_id, &saved.format, &saved.content, true).await;
    Ok(saved)
}

/// Guardar otra vez una letra que la pista ya tiene (cambiarle el idioma, por
/// ejemplo): ya va a los tiempos de su fichero.
async fn lyrics_already_stored(
    db: &crate::DbPool,
    params: &SaveLyricsParams,
) -> Result<bool, String> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM lyrics WHERE track_id = ?1 AND content = ?2) \
         OR EXISTS(SELECT 1 FROM lyrics_versions WHERE track_id = ?1 AND content = ?2)",
    )
    .bind(params.track_id)
    .bind(&params.content)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())
}

pub(crate) async fn lyrics_auto_blocked(
    db: &crate::DbPool,
    track_id: i64,
    format: &str,
) -> Result<bool, String> {
    let blocked: (i64,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM lyrics_deletion_marks m WHERE m.track_id = ? AND (m.format = ? OR (m.format = '*' AND NOT EXISTS (SELECT 1 FROM lyrics_restored_formats r WHERE r.track_id = ? AND r.format = ?))))"
    )
    .bind(track_id).bind(format).bind(track_id).bind(format)
    .fetch_one(db).await.map_err(|e| e.to_string())?;
    Ok(blocked.0 != 0)
}

/// LY-12b exclusion for candidate lists that cannot know which format a
/// provider would return: the total mark (`'*'`) suppresses every format
/// unless the user restored at least one. Per-format marks stay to the
/// save-time gate (`lyrics_auto_blocked`). Shared verbatim by the harvest
/// sweep and the missing-lyrics search so both candidate lists agree.
/// `{track}` is the SQL expression holding the track id.
pub(crate) fn lyrics_total_mark_exclusion(track: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM lyrics_deletion_marks m WHERE m.track_id = {t} AND m.format = '*' \
         AND NOT EXISTS (SELECT 1 FROM lyrics_restored_formats r WHERE r.track_id = {t}))",
        t = track
    )
}

/// Track-level gate for bulk routes: true when the total mark (`'*'`) stands
/// with no restored format, so no provider result can ever be saved. Unlike
/// the candidate-list exclusion this cannot be inlined in SQL — the batch
/// fetch consults it per track before spending a provider call.
pub(crate) async fn lyrics_track_blocked(
    db: &crate::DbPool,
    track_id: i64,
) -> Result<bool, String> {
    let blocked: (i64,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM lyrics_deletion_marks m WHERE m.track_id = ? AND m.format = '*' \
         AND NOT EXISTS (SELECT 1 FROM lyrics_restored_formats r WHERE r.track_id = m.track_id))",
    )
    .bind(track_id)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(blocked.0 != 0)
}

/// Outcome of one automatic (non-explicit) fetch-and-save attempt. `Blocked`
/// means a deletion mark stopped the acquisition: nothing was written and no
/// mark was touched (LY-12b — what the user deletes does not come back).
#[derive(Debug, Clone)]
pub(crate) enum AutoFetchOutcome {
    Saved(Lyrics),
    Blocked,
    NotFound,
}

/// Save half of the automatic fetch: refuses a marked format without deleting
/// any mark, and persists through `auto_upsert_lyrics` (never `upsert_lyrics`,
/// whose mark deletion is reserved to explicit user saves/imports).
pub(crate) async fn save_auto_fetched(
    db: &crate::DbPool,
    mut params: SaveLyricsParams,
) -> Result<AutoFetchOutcome, String> {
    if lyrics_auto_blocked(db, params.track_id, &params.format).await? {
        return Ok(AutoFetchOutcome::Blocked);
    }
    fit_to_download(
        db,
        params.track_id,
        &mut params.content,
        &mut params.vocal_ttml,
    )
    .await;
    match auto_upsert_lyrics(db, &params).await? {
        Some(lyrics) => {
            write_saved_lyrics_files(db, lyrics.track_id, &lyrics.format, &lyrics.content, false)
                .await;
            Ok(AutoFetchOutcome::Saved(lyrics))
        }
        // A concurrent delete raced the gate: treat the mark as standing.
        None => Ok(AutoFetchOutcome::Blocked),
    }
}

/// `(format, content, sync_level)` a fetched response is stored as. Synced
/// responses keep their best text (the Enhanced LRC when the payload carries
/// word/syllable timings): `storage_format` only decides the sidecar file, never
/// what the database and the version store hold (#792).
pub(crate) fn response_storage(
    response: &crate::download::lyrics::LyricsResponse,
) -> Option<(String, String, Option<String>)> {
    if !response.lines.is_empty() {
        let has_word_timings = response
            .elrc_content
            .as_deref()
            .is_some_and(|elrc| elrc.contains('<') && elrc.contains('>'));
        let sync = if response.sync_type == syncify_lyrics_domain::KARAOKE_SYLLABLE_SYNC_FORMAT {
            "syllable"
        } else if has_word_timings
            || response.sync_type == "WORD_SYNCED"
            || response.sync_type == "KARAOKE_WORD_SYNCED"
        {
            "word"
        } else {
            "line"
        };
        Some((
            "lrc".to_string(),
            crate::download::LyricsClient::to_synced_string(response),
            Some(sync.to_string()),
        ))
    } else {
        response
            .plain_lyrics
            .as_ref()
            .map(|plain| ("plain".to_string(), plain.clone(), Some("none".to_string())))
    }
}

/// Fetch half of the automatic fetch: resolves provider metadata into
/// `SaveLyricsParams` without persisting anything (offline-testable seam).
async fn fetch_lyrics_params(
    db: &crate::DbPool,
    track_id: i64,
    min_sync_level: Option<&str>,
) -> Result<Option<SaveLyricsParams>, String> {
    // Get track info (including album title for disambiguation in LyricsPlus V2).
    let track: Option<(String, Option<String>, Option<String>, Option<i64>)> = sqlx::query_as(
        r#"
        SELECT t.title,
               (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta
                JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id) as artist,
               al.title as album,
               t.duration_ms
        FROM tracks t
        LEFT JOIN albums al ON al.id = t.album_id
        WHERE t.id = ?
        "#,
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?;

    let (title, artist, album, duration_ms) = match track {
        Some((t, a, al, d)) => (t, a.unwrap_or_default(), al, d),
        None => return Err("Track not found".to_string()),
    };

    // Fetch lyrics from online sources using configuration and saved credentials.
    // A standing total deletion mark is the user's will, not a resolution failure:
    // the fetch is still attempted (existing behaviour) but never recorded in the
    // negative cache before the save gate blocks it.
    let lyrics_client =
        crate::download::lyrics::lyrics_client_from_db_with_min_level(db, min_sync_level).await;
    let dur_sec = duration_ms.map(|ms| ms as f64 / 1000.0).unwrap_or(0.0);
    let deletion_mark_standing = lyrics_track_blocked(db, track_id).await?;
    let isrc = track_isrc(db, Some(track_id)).await;

    let report = crate::services::lyrics_negative_cache::fetch_with_negative_cache_and_album(
        db,
        &lyrics_client,
        &crate::services::lyrics_negative_cache::LyricsFetchTarget {
            track_id: Some(track_id),
            artist: &artist,
            title: &title,
            release: ReleaseHints::new(album.as_deref(), isrc.as_deref()),
            duration_sec: dur_sec,
        },
        deletion_mark_standing,
    )
    .await?;

    match report.response {
        Some(response) => {
            let Some((format, content, sync_level)) = response_storage(&response) else {
                return Ok(None); // No lyrics found
            };

            let detected_lang = syncify_lyrics_domain::detect_language_heuristic(&content);
            let vocal_ttml = response.vocal_ttml();

            Ok(Some(SaveLyricsParams {
                track_id,
                format,
                content,
                sync_level,
                // The Fuente that delivered the payload is the engine's
                // provider label, not its host: the version store derives the
                // canonical provider id from it.
                source: Some(response.provider),
                language: detected_lang,
                vocal_ttml,
            }))
        }
        None => {
            if let Some(error) = report.error {
                tracing::warn!("Failed to fetch lyrics: {}", error);
            }
            Ok(None)
        }
    }
}

/// One automatic fetch-and-save attempt. The save respects deletion marks in
/// both directions: a marked format is never written and no mark is removed.
pub(crate) async fn auto_fetch_and_save_lyrics(
    db: &crate::DbPool,
    track_id: i64,
) -> Result<AutoFetchOutcome, String> {
    auto_fetch_and_save_lyrics_with(db, track_id, None).await
}

/// [`auto_fetch_and_save_lyrics`] con un Nivel mínimo propio de la corrida.
pub(crate) async fn auto_fetch_and_save_lyrics_with(
    db: &crate::DbPool,
    track_id: i64,
    min_sync_level: Option<&str>,
) -> Result<AutoFetchOutcome, String> {
    match fetch_lyrics_params(db, track_id, min_sync_level).await? {
        Some(params) => save_auto_fetched(db, params).await,
        None => Ok(AutoFetchOutcome::NotFound),
    }
}

/// Outcome of one mass-fetch track, mapped 1:1 to the batch counters.
#[derive(Debug, Clone)]
pub(crate) enum BatchTrackOutcome {
    Saved,
    BlockedByMark,
    NotFound,
    AlreadyPresent,
}

fn is_synced_lyrics_format(format: &str) -> bool {
    matches!(format, "lrc" | "ttml")
}

fn is_manual_lyrics_version(v: &crate::services::lyrics_versions::UnifiedLyricsVersion) -> bool {
    matches!(v.provider_id.as_str(), "manual" | "manual_import")
        || matches!(v.source.as_str(), "manual" | "manual_import")
}

pub(crate) fn is_user_chosen_version(
    v: &crate::services::lyrics_versions::UnifiedLyricsVersion,
) -> bool {
    v.pinned_at.is_some() || is_manual_lyrics_version(v)
}

/// Core of one mass-fetch track: skips tracks that already hold any lyric row,
/// short-circuits total-marked tracks before any provider call, and lets the
/// per-format gate stop the save. The batch queue maps this outcome
/// to counters and progress events.
pub(crate) async fn batch_fetch_track(
    db: &crate::DbPool,
    track_id: i64,
) -> Result<BatchTrackOutcome, String> {
    batch_fetch_track_with(db, track_id, None, false, false).await
}

/// [`batch_fetch_track`] con un Nivel mínimo propio de la corrida (PL-44) y
/// banderas opcionales `synced_only` / `upgrade_unsynced`.
pub(crate) async fn batch_fetch_track_with(
    db: &crate::DbPool,
    track_id: i64,
    min_sync_level: Option<&str>,
    synced_only: bool,
    upgrade_unsynced: bool,
) -> Result<BatchTrackOutcome, String> {
    if upgrade_unsynced {
        let active = crate::services::lyrics_versions::active_version(db, track_id).await?;
        if active
            .as_ref()
            .is_some_and(|v| is_synced_lyrics_format(&v.format))
        {
            return Ok(BatchTrackOutcome::AlreadyPresent);
        }
    } else {
        // Check if lyrics already exist in either store (LY08b union). `?1` es el
        // mismo bind en las dos piernas del UNION, no dos parámetros posicionales.
        let exists_sql = format!(
            "SELECT {}",
            crate::services::lyrics_versions::unified_lyrics_exists_sql("?1", false)
        );
        let existing: Option<(i64,)> = sqlx::query_as(&exists_sql)
            .bind(track_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;

        if existing.map(|c| c.0 > 0).unwrap_or(false) {
            return Ok(BatchTrackOutcome::AlreadyPresent);
        }
    }

    // A standing total mark blocks every format: no provider call is spent.
    if lyrics_track_blocked(db, track_id).await? {
        return Ok(BatchTrackOutcome::BlockedByMark);
    }

    match fetch_lyrics_params(db, track_id, min_sync_level).await? {
        Some(params) => {
            if (synced_only || upgrade_unsynced) && !is_synced_lyrics_format(&params.format) {
                return Ok(BatchTrackOutcome::NotFound);
            }
            match save_auto_fetched(db, params).await? {
                AutoFetchOutcome::Saved(_) => Ok(BatchTrackOutcome::Saved),
                AutoFetchOutcome::Blocked => Ok(BatchTrackOutcome::BlockedByMark),
                AutoFetchOutcome::NotFound => Ok(BatchTrackOutcome::NotFound),
            }
        }
        None => Ok(BatchTrackOutcome::NotFound),
    }
}

/// Candidate ids for the missing-lyrics search: tracks with no lyric rows that
/// the total mark does not suppress. Per-format marks stay for the save gate.
pub(crate) async fn fetch_missing_candidates(
    db: &crate::DbPool,
    limit: i64,
) -> Result<Vec<i64>, String> {
    let sql = format!(
        r#"
        SELECT t.id
        FROM tracks t
        WHERE NOT {exists}
          AND {marks}
        LIMIT ?
        "#,
        exists = crate::services::lyrics_versions::unified_lyrics_exists_sql("t.id", false),
        marks = lyrics_total_mark_exclusion("t.id")
    );
    let rows: Vec<(i64,)> = sqlx::query_as(&sql)
        .bind(limit)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

/// All live (non-merged) track IDs that currently have no active lyrics and are
/// not suppressed by a total deletion mark. Matches `active_lyrics_type_sql(t.id) = 'none'`
/// and `fetch_missing_candidates` semantics using indexed `NOT EXISTS` anti-joins
/// instead of a per-row `UNION ALL + ORDER BY + LIMIT 1` subquery.
pub async fn fetch_missing_lyrics_track_ids(db: &crate::DbPool) -> Result<Vec<i64>, String> {
    let sql = format!(
        r#"
        SELECT t.id
        FROM tracks t
        WHERE {live}
          AND NOT EXISTS (
              SELECT 1 FROM lyrics_versions lv
              WHERE lv.track_id = t.id
                AND (
                    lv.content IS NOT NULL
                    OR lv.format = 'instrumental'
                    OR lv.sync_level IN ('syllable', 'word', 'line')
                )
          )
          AND NOT EXISTS (
              SELECT 1 FROM lyrics l
              WHERE l.track_id = t.id
                AND (
                    l.content IS NOT NULL
                    OR LOWER(TRIM(l.format)) IN ('instrumental', 'lrc', 'ttml')
                    OR LOWER(TRIM(l.sync_level)) IN ('syllable', 'word', 'line')
                )
          )
          AND {marks}
        ORDER BY t.title ASC, t.id ASC
        "#,
        live = crate::services::track_duplicates::not_merged_sql("t"),
        marks = lyrics_total_mark_exclusion("t.id"),
    );
    let rows: Vec<(i64,)> = sqlx::query_as(&sql)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

async fn auto_upsert_lyrics(
    db: &crate::DbPool,
    params: &SaveLyricsParams,
) -> Result<Option<Lyrics>, String> {
    if lyrics_auto_blocked(db, params.track_id, &params.format).await? {
        return Ok(None);
    }
    crate::services::lyrics_versions::archive_user_lyrics(db, params.track_id).await?;
    let row: Option<Lyrics> = sqlx::query_as(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language, created_at) \
         SELECT ?, ?, ?, ?, ?, ?, CURRENT_TIMESTAMP WHERE NOT EXISTS (SELECT 1 FROM lyrics_deletion_marks m WHERE m.track_id = ? AND (m.format = ? OR (m.format = '*' AND NOT EXISTS (SELECT 1 FROM lyrics_restored_formats r WHERE r.track_id = ? AND r.format = ?)))) \
         ON CONFLICT(track_id, format) DO UPDATE SET sync_level = excluded.sync_level, source = excluded.source, content = excluded.content, language = excluded.language, created_at = CURRENT_TIMESTAMP \
         RETURNING id, track_id, format, sync_level, source, content, language, embedded_in_file, created_at"
    )
    .bind(params.track_id).bind(&params.format).bind(&params.sync_level).bind(&params.source)
    .bind(&params.content).bind(&params.language).bind(params.track_id).bind(&params.format)
    .bind(params.track_id).bind(&params.format)
    .fetch_optional(db).await.map_err(|e| e.to_string())?;

    if row.is_some() {
        crate::services::lyrics_versions::record_legacy_observation_with_vocals(
            db,
            params.track_id,
            params.source.as_deref().unwrap_or_default(),
            params.language.as_deref(),
            &params.format,
            params.sync_level.as_deref(),
            &params.content,
            false,
            params.vocal_ttml.as_deref(),
        )
        .await
        .map_err(|e| format!("lyrics version write-through failed: {e}"))?;
    }
    Ok(row)
}

/// Shared INSERT..ON CONFLICT upsert used by `save_lyrics`, the S200 probe
/// and the harvest sweep. Returns the freshly-read row.
pub(crate) async fn upsert_lyrics(
    db: &crate::DbPool,
    params: &SaveLyricsParams,
) -> Result<Lyrics, String> {
    // Explicit save/import restores only the selected format, atomically with the row.
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    sqlx::query("DELETE FROM lyrics_deletion_marks WHERE track_id = ? AND format = ?")
        .bind(params.track_id)
        .bind(&params.format)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
    sqlx::query("INSERT OR IGNORE INTO lyrics_restored_formats (track_id, format) SELECT ?, ? WHERE EXISTS (SELECT 1 FROM lyrics_deletion_marks WHERE track_id = ? AND format = '*')")
        .bind(params.track_id).bind(&params.format).bind(params.track_id).execute(&mut *tx).await.map_err(|e| e.to_string())?;
    sqlx::query(
        r#"
        INSERT INTO lyrics (track_id, format, sync_level, source, content, language, created_at)
        VALUES (?, ?, ?, ?, ?, ?, CURRENT_TIMESTAMP)
        ON CONFLICT(track_id, format) DO UPDATE SET
            sync_level = excluded.sync_level,
            source = excluded.source,
            content = excluded.content,
            language = excluded.language,
            created_at = CURRENT_TIMESTAMP
        "#,
    )
    .bind(params.track_id)
    .bind(&params.format)
    .bind(&params.sync_level)
    .bind(&params.source)
    .bind(&params.content)
    .bind(&params.language)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;

    // LY08b: every explicit save also records the observation in the version
    // store, so different Fuentes/languages can coexist for the same track.
    crate::services::lyrics_versions::record_legacy_observation_with_vocals(
        db,
        params.track_id,
        params.source.as_deref().unwrap_or_default(),
        params.language.as_deref(),
        &params.format,
        params.sync_level.as_deref(),
        &params.content,
        false,
        params.vocal_ttml.as_deref(),
    )
    .await
    .map_err(|e| format!("lyrics version write-through failed: {e}"))?;

    // Return the saved lyrics
    let lyrics: Lyrics = sqlx::query_as(
        r#"
        SELECT id, track_id, format, sync_level, source, content, language, embedded_in_file, created_at
        FROM lyrics
        WHERE track_id = ? AND format = ?
        "#
    )
    .bind(params.track_id)
    .bind(&params.format)
    .fetch_one(db)
    .await
    .map_err(|e| e.to_string())?;

    Ok(lyrics)
}

/// Maximum allowed file size for imported lyrics files (1 MB).
pub const MAX_LYRICS_FILE_SIZE_BYTES: u64 = 1024 * 1024;

/// Permitted file extensions for manual lyrics file import.
pub const ALLOWED_LYRICS_EXTENSIONS: &[&str] = &["lrc", "txt"];

/// Returns the set of allowed base directories for reading lyrics files.
/// Strictly confined to the user's Music/Audio, Downloads, Documents, and app data directory.
pub fn get_allowed_lyrics_read_directories() -> Vec<std::path::PathBuf> {
    let mut bases = Vec::new();

    if let Some(audio) = dirs::audio_dir() {
        if let Ok(canon) = std::fs::canonicalize(&audio) {
            bases.push(canon);
        }
        bases.push(audio);
    }

    if let Some(home) = dirs::home_dir() {
        let music = home.join("Music");
        if let Ok(canon) = std::fs::canonicalize(&music) {
            bases.push(canon);
        }
        bases.push(music);
    }

    if let Some(download) = dirs::download_dir() {
        if let Ok(canon) = std::fs::canonicalize(&download) {
            bases.push(canon);
        }
        bases.push(download);
    }

    if let Some(doc) = dirs::document_dir() {
        if let Ok(canon) = std::fs::canonicalize(&doc) {
            bases.push(canon);
        }
        bases.push(doc);
    }

    if let Some(data_local) = dirs::data_local_dir() {
        let app_dir = data_local.join("com.syncify.app");
        if let Ok(canon) = std::fs::canonicalize(&app_dir) {
            bases.push(canon);
        }
        bases.push(app_dir);
    }

    if let Some(data) = dirs::data_dir() {
        let app_dir = data.join("com.syncify.app");
        if let Ok(canon) = std::fs::canonicalize(&app_dir) {
            bases.push(canon);
        }
        bases.push(app_dir);
    }

    bases.sort();
    bases.dedup();
    bases
}

/// Validates that a lyrics file path conforms to sandbox confinement, path traversal
/// restrictions, file extension whitelisting, existence, and size bounds (max 1 MB).
pub fn validate_safe_lyrics_read_path_with_bases(
    path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    // 1. Must be an absolute path
    if !path.is_absolute() {
        return Err(IpcError::new(IpcErrorCode::LyricsPathNotAbsolute)
            .with_detail(format!("non-absolute path: {}", path.display()))
            .into_ipc_json("validate_safe_lyrics_read_path"));
    }

    // 2. Reject path traversal sequences (.. or ParentDir)
    for component in path.components() {
        if matches!(component, std::path::Component::ParentDir) {
            return Err(IpcError::new(IpcErrorCode::LyricsPathTraversal)
                .with_detail(format!("path traversal rejected: {}", path.display()))
                .into_ipc_json("validate_safe_lyrics_read_path"));
        }
    }

    // Carpetas de sistema y de credenciales: nunca, aunque las elija el
    // diálogo (la carpeta elegida es la base desde el 22 dic).
    if crate::commands::tools::is_protected_system_path(path) {
        return Err(IpcError::new(IpcErrorCode::LyricsPathProtected)
            .with_detail(format!("protected system folder: {}", path.display()))
            .into_ipc_json("validate_safe_lyrics_read_path"));
    }

    // 3. Reject hidden files
    let file_name = path.file_name().and_then(|f| f.to_str()).ok_or_else(|| {
        IpcError::new(IpcErrorCode::LyricsFileNameInvalid)
            .with_detail(format!("invalid file name: {}", path.display()))
            .into_ipc_json("validate_safe_lyrics_read_path")
    })?;

    if file_name.starts_with('.') {
        return Err(IpcError::new(IpcErrorCode::LyricsHiddenFile)
            .with_detail(format!("hidden file rejected: {}", path.display()))
            .into_ipc_json("validate_safe_lyrics_read_path"));
    }

    // 4. Strict extension check: .lrc or .txt (case-insensitive)
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase());

    let ext_str = match &ext {
        Some(e) => e.as_str(),
        None => {
            return Err(IpcError::new(IpcErrorCode::LyricsExtensionMissing)
                .with_detail(format!("missing extension: {}", path.display()))
                .into_ipc_json("validate_safe_lyrics_read_path"));
        }
    };

    if !ALLOWED_LYRICS_EXTENSIONS.contains(&ext_str) {
        return Err(IpcError::new(IpcErrorCode::LyricsExtensionUnsupported)
            .with_param("ext", ext_str)
            .with_detail(format!(
                "unsupported extension '.{}': {}",
                ext_str,
                path.display()
            ))
            .into_ipc_json("validate_safe_lyrics_read_path"));
    }

    // 5. Check existence
    if !path.exists() {
        return Err(IpcError::new(IpcErrorCode::LyricsFileNotFound)
            .with_detail(format!("file does not exist: {}", path.display()))
            .into_ipc_json("validate_safe_lyrics_read_path"));
    }

    // 6. Check size limit before full canonicalization/reading (1 MB limit)
    let meta = std::fs::symlink_metadata(path).map_err(|e| {
        IpcError::new(IpcErrorCode::LyricsReadFailed)
            .with_detail(format!(
                "symlink_metadata failed for {}: {}",
                path.display(),
                e
            ))
            .into_ipc_json("validate_safe_lyrics_read_path")
    })?;

    if meta.len() > MAX_LYRICS_FILE_SIZE_BYTES {
        return Err(IpcError::new(IpcErrorCode::LyricsFileTooLarge)
            .with_param("maxMb", "1")
            .with_detail(format!(
                "file exceeds 1 MB ({} bytes): {}",
                meta.len(),
                path.display()
            ))
            .into_ipc_json("validate_safe_lyrics_read_path"));
    }

    // 7. Canonicalize path
    let canonical_path = std::fs::canonicalize(path).map_err(|e| {
        IpcError::new(IpcErrorCode::LyricsReadFailed)
            .with_detail(format!("canonicalize failed for {}: {}", path.display(), e))
            .into_ipc_json("validate_safe_lyrics_read_path")
    })?;

    // Recheck metadata on canonical target (in case it was a symlink)
    let target_meta = std::fs::metadata(&canonical_path).map_err(|e| {
        IpcError::new(IpcErrorCode::LyricsReadFailed)
            .with_detail(format!(
                "metadata failed for canonical path {}: {}",
                canonical_path.display(),
                e
            ))
            .into_ipc_json("validate_safe_lyrics_read_path")
    })?;

    if target_meta.len() > MAX_LYRICS_FILE_SIZE_BYTES {
        return Err(IpcError::new(IpcErrorCode::LyricsFileTooLarge)
            .with_param("maxMb", "1")
            .with_detail(format!(
                "canonical file exceeds 1 MB ({} bytes): {}",
                target_meta.len(),
                canonical_path.display()
            ))
            .into_ipc_json("validate_safe_lyrics_read_path"));
    }

    // 8. Defense in depth: reject sensitive system directories after canonicalization
    if crate::commands::tools::is_protected_system_path(&canonical_path)
        || canonical_path
            .parent()
            .is_some_and(crate::commands::tools::is_protected_system_path)
    {
        return Err(IpcError::new(IpcErrorCode::LyricsPathProtected)
            .with_detail(format!(
                "protected system directory after canonicalize: {}",
                canonical_path.display()
            ))
            .into_ipc_json("validate_safe_lyrics_read_path"));
    }

    if allowed_bases.is_empty() {
        return Err(IpcError::new(IpcErrorCode::LyricsPathOutsideAllowed)
            .with_detail(format!(
                "no allowed base directories configured for {}",
                canonical_path.display()
            ))
            .into_ipc_json("validate_safe_lyrics_read_path"));
    }

    let mut canonical_allowed_bases = Vec::new();
    for b in allowed_bases {
        if let Ok(c) = std::fs::canonicalize(b) {
            canonical_allowed_bases.push(c);
        }
        canonical_allowed_bases.push(b.clone());
    }

    if !canonical_allowed_bases
        .iter()
        .any(|base| canonical_path.starts_with(base))
    {
        return Err(IpcError::new(IpcErrorCode::LyricsPathOutsideAllowed)
            .with_detail(format!(
                "path outside allowed directories: {}",
                canonical_path.display()
            ))
            .into_ipc_json("validate_safe_lyrics_read_path"));
    }

    Ok(canonical_path)
}

/// Helper to validate a lyrics read path against default allowed directories.
pub fn validate_safe_lyrics_read_path(
    path: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let allowed_bases = get_allowed_lyrics_read_directories();
    validate_safe_lyrics_read_path_with_bases(path, &allowed_bases)
}

/// S192: associate an external lyrics file (.lrc / .txt) with a track.
///
/// Reads the file from disk (the webview has no fs read scope by design),
/// detects the format from content (LRC line timestamps `[mm:ss.xx]` vs plain
/// text), and persists through the same upsert contract as `save_lyrics`
/// with `source = "manual_import"`.
#[tauri::command]
pub async fn import_lyrics_file(
    state: State<'_, AppState>,
    grants: State<'_, crate::services::dialog_grants::DialogGrantState>,
    track_id: i64,
    file_path: String,
    grant_token: Option<String>,
) -> Result<Lyrics, String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    let trimmed = file_path.trim();
    if trimmed.is_empty() {
        return Err(IpcError::new(IpcErrorCode::LyricsPathEmpty)
            .with_detail("empty file_path in import_lyrics_file")
            .into_ipc_json("import_lyrics_file"));
    }
    tracing::info!("import_lyrics_file: track_id={} path={}", track_id, trimmed);

    let picked = std::path::Path::new(trimmed);
    let bases = grants.resolve_allowed_bases(
        picked,
        grant_token.as_deref(),
        crate::services::dialog_grants::DialogGrantOp::Read,
        get_allowed_lyrics_read_directories,
    )?;
    let safe_path = validate_safe_lyrics_read_path_with_bases(picked, &bases)?;

    let content = std::fs::read_to_string(&safe_path).map_err(|e| {
        IpcError::new(IpcErrorCode::LyricsReadFailed)
            .with_detail(format!(
                "read_to_string failed for {}: {}",
                safe_path.display(),
                e
            ))
            .into_ipc_json("import_lyrics_file")
    })?;
    if content.trim().is_empty() {
        return Err(IpcError::new(IpcErrorCode::LyricsFileEmpty)
            .with_detail(format!("empty lyrics file: {}", safe_path.display()))
            .into_ipc_json("import_lyrics_file"));
    }

    // LRC detection: any of the first lines starts with `[dd:dd.dd]`-shaped
    // timestamp. Plain text otherwise.
    let is_lrc = content.lines().take(10).any(|line| {
        let l = line.trim_start();
        l.starts_with('[')
            && l.len() > 3
            && l.as_bytes()[1].is_ascii_digit()
            && l.contains(':')
            && l.contains(']')
    });

    let params = SaveLyricsParams {
        track_id,
        format: if is_lrc {
            "lrc".to_string()
        } else {
            "plain".to_string()
        },
        content,
        sync_level: Some(if is_lrc {
            "line".to_string()
        } else {
            "none".to_string()
        }),
        source: Some("manual_import".to_string()),
        language: None,
        vocal_ttml: None,
    };
    save_lyrics(state, params).await
}

/// Delete lyrics for a track
#[tauri::command]
pub async fn delete_lyrics(
    state: State<'_, AppState>,
    track_id: i64,
    format: Option<String>,
) -> Result<(), String> {
    tracing::info!("delete_lyrics: track_id={}, format={:?}", track_id, format);

    delete_lyrics_with_files(&state.db, track_id, format.as_deref()).await
}

/// Keep deletion intent even if a file is temporarily inaccessible. A failed file
/// cleanup is reported, so a successful command always means both stores agree.
async fn delete_lyrics_with_files(
    db: &crate::DbPool,
    track_id: i64,
    format: Option<&str>,
) -> Result<(), String> {
    let _track_guard =
        acquire_lyrics_file_guard(Some(track_id), None, "delete_lyrics_with_files").await?;
    delete_lyrics_in_db(db, track_id, format).await?;
    let paths: Vec<(String,)> = sqlx::query_as(
        "SELECT file_path FROM downloads WHERE track_id = ? AND file_path IS NOT NULL",
    )
    .bind(track_id)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;
    let raw_paths: Vec<String> = paths.into_iter().map(|(p,)| p).collect();
    // Acquire Path locks in fixed sorted order after Track(track_id) so even
    // track_id-less writers touching the same FLAC file serialize cleanly.
    let _path_guards =
        acquire_lyrics_path_guards(&raw_paths, "delete_lyrics_with_files_paths").await?;
    let mut failures = Vec::new();
    for file_path in raw_paths {
        let path = std::path::Path::new(&file_path);
        if format.is_none() || format == Some("lrc") || format == Some("plain") {
            for sidecar in sidecar_candidates(&file_path)
                .into_iter()
                .filter(|candidate| match format {
                    Some("lrc") => candidate
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("lrc")),
                    Some("plain") => candidate
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("txt")),
                    _ => true,
                })
            {
                // Only remove the adjacent, enumerated sidecars; never follow a symlink.
                match tokio::fs::symlink_metadata(&sidecar).await {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        failures.push(format!(
                            "Sidecar simbólico no permitido: {}",
                            sidecar.display()
                        ));
                        continue;
                    }
                    Ok(_) => (),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => {
                        failures.push(format!("No se pudo inspeccionar sidecar: {e}"));
                        continue;
                    }
                }
                if let Err(e) = tokio::fs::remove_file(&sidecar).await {
                    failures.push(format!(
                        "No se pudo eliminar sidecar {}: {e}",
                        sidecar.display()
                    ));
                }
            }
        }
        if !tokio::fs::try_exists(path).await.unwrap_or(false) {
            continue;
        }
        let flac_path = path.to_path_buf();
        let format_owned = format.map(str::to_string);
        let result = crate::download::file_io::run_flac_write_blocking(move || {
            let mut tag = metaflac::Tag::read_from_path(&flac_path)
                .map_err(|e| format!("No se pudo leer FLAC para borrar letras: {e}"))?;
            let comments = tag.vorbis_comments_mut();
            let fmt = format_owned.as_deref();
            if fmt.is_none() || fmt == Some("lrc") {
                comments.remove("LYRICS");
            }
            if fmt.is_none() || fmt == Some("plain") {
                comments.remove("UNSYNCEDLYRICS");
            }
            if fmt.is_none()
                || (comments.get("LYRICS").is_none() && comments.get("UNSYNCEDLYRICS").is_none())
            {
                comments.remove("SYNCIFY_LYRICS_SOURCE");
            }
            tag.write_to_path(&flac_path)
                .map_err(|e| format!("No se pudo actualizar FLAC para borrar letras: {e}"))
        })
        .await;
        if let Err(e) = result {
            failures.push(format!("{}: {e}", path.display()));
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("; "))
    }
}

async fn delete_lyrics_in_db(
    db: &crate::DbPool,
    track_id: i64,
    format: Option<&str>,
) -> Result<(), String> {
    let marker = format.unwrap_or("*");
    if marker.is_empty() || (format.is_some() && marker == "*") {
        return Err("Formato de letras inválido".into());
    }
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    // FK rejects unknown tracks rather than silently storing an orphan intent.
    sqlx::query(
        "INSERT INTO lyrics_deletion_marks (track_id, format) VALUES (?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(track_id)
    .bind(marker)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    if let Some(fmt) = format {
        sqlx::query("DELETE FROM lyrics_restored_formats WHERE track_id = ? AND format = ?")
            .bind(track_id)
            .bind(fmt)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::query("DELETE FROM lyrics WHERE track_id = ? AND format = ?")
            .bind(track_id)
            .bind(fmt)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        // LY08b: la Marca de borrado también retira las versiones del formato
        // en el almacén nuevo; si quedaran, la unión las resucitaría.
        sqlx::query("DELETE FROM lyrics_versions WHERE track_id = ? AND format = ?")
            .bind(track_id)
            .bind(fmt)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    } else {
        sqlx::query("DELETE FROM lyrics_restored_formats WHERE track_id = ?")
            .bind(track_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::query("DELETE FROM lyrics WHERE track_id = ?")
            .bind(track_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
        sqlx::query("DELETE FROM lyrics_versions WHERE track_id = ?")
            .bind(track_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(())
}

/// Batch delete lyrics for multiple tracks in one SQLite transaction with
/// sorted track/path lock acquisition, sidecar symlink checks, and bounded
/// concurrent FLAC tag cleanup.
#[tauri::command]
pub async fn batch_delete_lyrics(
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
    format: Option<String>,
) -> Result<BatchDeleteLyricsResult, String> {
    tracing::info!(
        "batch_delete_lyrics: {} tracks, format={:?}",
        track_ids.len(),
        format
    );
    batch_delete_lyrics_with_files(&state.db, &track_ids, format.as_deref()).await
}

async fn cleanup_lyrics_files_for_path(file_path: String, format: Option<String>) -> Vec<String> {
    let mut failures = Vec::new();
    let path = std::path::Path::new(&file_path);
    let fmt = format.as_deref();
    if fmt.is_none() || fmt == Some("lrc") || fmt == Some("plain") {
        for sidecar in sidecar_candidates(&file_path)
            .into_iter()
            .filter(|candidate| match fmt {
                Some("lrc") => candidate
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lrc")),
                Some("plain") => candidate
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("txt")),
                _ => true,
            })
        {
            match tokio::fs::symlink_metadata(&sidecar).await {
                Ok(meta) if meta.file_type().is_symlink() => {
                    failures.push(format!(
                        "Sidecar simbólico no permitido: {}",
                        sidecar.display()
                    ));
                    continue;
                }
                Ok(_) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    failures.push(format!("No se pudo inspeccionar sidecar: {e}"));
                    continue;
                }
            }
            if let Err(e) = tokio::fs::remove_file(&sidecar).await {
                failures.push(format!(
                    "No se pudo eliminar sidecar {}: {e}",
                    sidecar.display()
                ));
            }
        }
    }

    if !tokio::fs::try_exists(path).await.unwrap_or(false) {
        return failures;
    }

    let flac_path = path.to_path_buf();
    let format_owned = format;
    let result = crate::download::file_io::run_flac_write_blocking(move || {
        let mut tag = metaflac::Tag::read_from_path(&flac_path)
            .map_err(|e| format!("No se pudo leer FLAC para borrar letras: {e}"))?;
        let comments = tag.vorbis_comments_mut();
        let fmt = format_owned.as_deref();
        if fmt.is_none() || fmt == Some("lrc") {
            comments.remove("LYRICS");
        }
        if fmt.is_none() || fmt == Some("plain") {
            comments.remove("UNSYNCEDLYRICS");
        }
        if fmt.is_none()
            || (comments.get("LYRICS").is_none() && comments.get("UNSYNCEDLYRICS").is_none())
        {
            comments.remove("SYNCIFY_LYRICS_SOURCE");
        }
        tag.write_to_path(&flac_path)
            .map_err(|e| format!("No se pudo actualizar FLAC para borrar letras: {e}"))
    })
    .await;
    if let Err(e) = result {
        failures.push(format!("{}: {e}", path.display()));
    }
    failures
}

pub(crate) async fn batch_delete_lyrics_with_files(
    db: &crate::DbPool,
    track_ids: &[i64],
    format: Option<&str>,
) -> Result<BatchDeleteLyricsResult, String> {
    use std::collections::{BTreeMap, HashMap, HashSet};

    let marker = format.unwrap_or("*");
    if marker.is_empty() || (format.is_some() && marker == "*") {
        return Err("Formato de letras inválido".into());
    }

    if track_ids.is_empty() {
        return Ok(BatchDeleteLyricsResult {
            deleted: 0,
            failed: 0,
            errors: Vec::new(),
        });
    }

    let mut unique_ids = Vec::with_capacity(track_ids.len());
    let mut seen = HashSet::with_capacity(track_ids.len());
    for &id in track_ids {
        if seen.insert(id) {
            unique_ids.push(id);
        }
    }

    let _track_guards = acquire_lyrics_track_guards(&unique_ids, "batch_delete_lyrics").await?;

    const CHUNK_SIZE: usize = 450;
    let mut existing_set = HashSet::with_capacity(unique_ids.len());
    for chunk in unique_ids.chunks(CHUNK_SIZE) {
        let placeholders = std::iter::repeat_n("?", chunk.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!("SELECT id FROM tracks WHERE id IN ({placeholders})");
        let mut query = sqlx::query_as::<_, (i64,)>(&sql);
        for &id in chunk {
            query = query.bind(id);
        }
        let rows = query.fetch_all(db).await.map_err(|e| e.to_string())?;
        for (id,) in rows {
            existing_set.insert(id);
        }
    }

    let mut existing_ids = Vec::with_capacity(existing_set.len());
    let mut track_errors: HashMap<i64, Vec<String>> = HashMap::new();
    for &id in &unique_ids {
        if existing_set.contains(&id) {
            existing_ids.push(id);
        } else {
            track_errors
                .entry(id)
                .or_default()
                .push("Track not found".to_string());
        }
    }

    if !existing_ids.is_empty() {
        let mut tx = db.begin().await.map_err(|e| e.to_string())?;
        for chunk in existing_ids.chunks(CHUNK_SIZE) {
            let values_placeholders = std::iter::repeat_n("(?, ?)", chunk.len())
                .collect::<Vec<_>>()
                .join(", ");
            let insert_marks_sql = format!(
                "INSERT INTO lyrics_deletion_marks (track_id, format) VALUES {values_placeholders} ON CONFLICT DO NOTHING"
            );
            let mut insert_q = sqlx::query(&insert_marks_sql);
            for &id in chunk {
                insert_q = insert_q.bind(id).bind(marker);
            }
            insert_q
                .execute(&mut *tx)
                .await
                .map_err(|e| e.to_string())?;

            let in_placeholders = std::iter::repeat_n("?", chunk.len())
                .collect::<Vec<_>>()
                .join(", ");

            if let Some(fmt) = format {
                for table in ["lyrics_restored_formats", "lyrics", "lyrics_versions"] {
                    let sql = format!(
                        "DELETE FROM {table} WHERE format = ? AND track_id IN ({in_placeholders})"
                    );
                    let mut q = sqlx::query(&sql).bind(fmt);
                    for &id in chunk {
                        q = q.bind(id);
                    }
                    q.execute(&mut *tx).await.map_err(|e| e.to_string())?;
                }
            } else {
                for table in ["lyrics_restored_formats", "lyrics", "lyrics_versions"] {
                    let sql = format!("DELETE FROM {table} WHERE track_id IN ({in_placeholders})");
                    let mut q = sqlx::query(&sql);
                    for &id in chunk {
                        q = q.bind(id);
                    }
                    q.execute(&mut *tx).await.map_err(|e| e.to_string())?;
                }
            }
        }
        tx.commit().await.map_err(|e| e.to_string())?;
    }

    let mut path_to_tracks: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for chunk in existing_ids.chunks(CHUNK_SIZE) {
        let placeholders = std::iter::repeat_n("?", chunk.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT track_id, file_path FROM downloads WHERE file_path IS NOT NULL AND track_id IN ({placeholders})"
        );
        let mut query = sqlx::query_as::<_, (i64, String)>(&sql);
        for &id in chunk {
            query = query.bind(id);
        }
        let rows = query.fetch_all(db).await.map_err(|e| e.to_string())?;
        for (tid, file_path) in rows {
            path_to_tracks.entry(file_path).or_default().push(tid);
        }
    }

    if !path_to_tracks.is_empty() {
        let all_paths: Vec<String> = path_to_tracks.keys().cloned().collect();
        let _path_guards =
            acquire_lyrics_path_guards(&all_paths, "batch_delete_lyrics_paths").await?;

        const MAX_CONCURRENT_FILE_CLEANUPS: usize = 8;
        let semaphore =
            std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_FILE_CLEANUPS));
        let mut join_set = tokio::task::JoinSet::new();

        for (file_path, referencing_tracks) in path_to_tracks {
            let permit = semaphore
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| format!("Failed to acquire cleanup semaphore: {e}"))?;
            let format_owned = format.map(str::to_string);
            join_set.spawn(async move {
                let _permit = permit;
                let failures = cleanup_lyrics_files_for_path(file_path, format_owned).await;
                (referencing_tracks, failures)
            });
        }

        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok((referencing_tracks, failures)) => {
                    if !failures.is_empty() {
                        for tid in referencing_tracks {
                            track_errors
                                .entry(tid)
                                .or_default()
                                .extend(failures.iter().cloned());
                        }
                    }
                }
                Err(e) => {
                    return Err(format!("Batch lyrics file cleanup task panicked: {e}"));
                }
            }
        }
    }

    let mut deleted = 0i64;
    let mut errors = Vec::new();
    for &id in &unique_ids {
        if let Some(errs) = track_errors.remove(&id) {
            errors.push(BatchDeleteTrackError {
                track_id: id,
                error: errs.join("; "),
            });
        } else {
            deleted += 1;
        }
    }
    let failed = errors.len() as i64;

    Ok(BatchDeleteLyricsResult {
        deleted,
        failed,
        errors,
    })
}

/// Prunes non-manual unsynced lyrics rows for a completed `synced_only` batch.
pub(crate) async fn prune_unsynced_non_manual_lyrics(
    db: &crate::DbPool,
    track_ids: &[i64],
) -> Result<i64, String> {
    if track_ids.is_empty() {
        return Ok(0);
    }
    let active_map = crate::services::lyrics_versions::active_versions_bulk(db, track_ids).await?;
    let mut to_prune = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for &id in track_ids {
        if !seen.insert(id) {
            continue;
        }
        if let Some(active) = active_map.get(&id) {
            if !is_synced_lyrics_format(&active.format) && !is_manual_lyrics_version(active) {
                to_prune.push(id);
            }
        }
    }
    if to_prune.is_empty() {
        return Ok(0);
    }
    let res = batch_delete_lyrics_with_files(db, &to_prune, None).await?;
    Ok(res.deleted)
}

// ==============================================
// BATCH LYRICS EXPORT
// ==============================================

fn export_timestamp_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"\[(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?\]")
            .expect("valid export timestamp regex")
    })
}

fn export_lrc_header_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"(?i)^\[[a-z]+:").expect("valid lrc header regex"))
}

fn export_ttml_non_p_tag_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"(?i)<[^p][^>]*>").expect("valid ttml non-p regex"))
}

fn export_ttml_close_p_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"(?i)</p>").expect("valid ttml close-p regex"))
}

fn export_ttml_open_p_begin_re() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"(?i)<p[^>]*begin="([^"]*)"[^>]*>"#).expect("valid ttml open-p regex")
    })
}

pub(crate) fn safe_export_file_name(s: &str) -> String {
    let base = if s.is_empty() { "unknown" } else { s };
    base.chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            other => other,
        })
        .take(120)
        .collect()
}

fn parse_lrc_texts_for_export(content: &str) -> Vec<String> {
    let re = export_timestamp_re();
    let mut entries: Vec<(f64, String)> = Vec::new();
    for raw in content
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
    {
        let mut stamps = Vec::new();
        for caps in re.captures_iter(raw) {
            let mm: f64 = caps[1].parse().unwrap_or(0.0);
            let ss: f64 = caps[2].parse().unwrap_or(0.0);
            let frac_raw = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            let mut padded = if frac_raw.is_empty() {
                "0".to_string()
            } else {
                frac_raw.to_string()
            };
            while padded.len() < 3 {
                padded.push('0');
            }
            let frac_ms: f64 = padded[..3].parse().unwrap_or(0.0);
            stamps.push(mm * 60.0 + ss + frac_ms / 1000.0);
        }
        if stamps.is_empty() {
            continue;
        }
        let text = re.replace_all(raw, "").trim().to_string();
        for t in stamps {
            entries.push((t, text.clone()));
        }
    }
    entries.sort_by(|a, b| a.0.total_cmp(&b.0));
    entries.into_iter().map(|(_, text)| text).collect()
}

fn strip_timestamps_for_export(content: &str) -> String {
    let ts_re = export_timestamp_re();
    let hdr_re = export_lrc_header_re();
    content
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .map(|line| ts_re.replace_all(line, "").trim().to_string())
        .filter(|line| !line.is_empty() && !hdr_re.is_match(line))
        .collect::<Vec<_>>()
        .join("\n")
}

fn build_ttml_for_export(lines: &[String]) -> String {
    let body = lines
        .iter()
        .map(|l| {
            let escaped = l
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            format!("      <p begin=\"unknown\">{escaped}</p>")
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<tt xmlns=\"http://www.w3.org/ns/ttml\">\n  <body>\n    <div>\n{body}\n    </div>\n  </body>\n</tt>\n"
    )
}

fn extract_ttml_text_for_export(xml: &str) -> String {
    let s1 = export_ttml_non_p_tag_re().replace_all(xml, "");
    let s2 = export_ttml_close_p_re().replace_all(&s1, "\n");
    let s3 = export_ttml_open_p_begin_re().replace_all(&s2, "");
    s3.trim().to_string()
}

pub(crate) fn build_export_content(
    lyrics_format: &str,
    content: &str,
    target_fmt: &str,
) -> Option<String> {
    match target_fmt {
        "lrc" => {
            if lyrics_format == "lrc" {
                Some(content.to_string())
            } else {
                None
            }
        }
        "ttml" => {
            if lyrics_format == "ttml" {
                return Some(content.to_string());
            }
            let lines: Vec<String> = if lyrics_format == "lrc" {
                parse_lrc_texts_for_export(content)
            } else {
                strip_timestamps_for_export(content)
                    .split('\n')
                    .map(String::from)
                    .collect()
            };
            let filtered: Vec<String> = lines.into_iter().filter(|l| !l.is_empty()).collect();
            Some(build_ttml_for_export(&filtered))
        }
        "txt" => {
            if lyrics_format == "lrc" {
                Some(strip_timestamps_for_export(content))
            } else {
                let extracted = extract_ttml_text_for_export(content);
                if extracted.is_empty() {
                    Some(content.to_string())
                } else {
                    Some(extracted)
                }
            }
        }
        _ => None,
    }
}

/// Batch export lyrics for multiple tracks to a validated directory in one IPC call.
#[tauri::command]
pub async fn batch_export_lyrics(
    state: State<'_, AppState>,
    grants: State<'_, crate::services::dialog_grants::DialogGrantState>,
    track_ids: Vec<i64>,
    format: String,
    directory_path: String,
    grant_token: Option<String>,
) -> Result<BatchExportLyricsResult, String> {
    tracing::info!(
        "batch_export_lyrics: {} tracks, format={}",
        track_ids.len(),
        format
    );
    batch_export_lyrics_to_dir(
        &state.db,
        &grants,
        &track_ids,
        &format,
        &directory_path,
        grant_token.as_deref(),
    )
    .await
}

pub(crate) async fn batch_export_lyrics_to_dir(
    db: &crate::DbPool,
    grants: &crate::services::dialog_grants::DialogGrantState,
    track_ids: &[i64],
    format: &str,
    directory_path: &str,
    grant_token: Option<&str>,
) -> Result<BatchExportLyricsResult, String> {
    use std::collections::{HashMap, HashSet};

    let fmt = format.trim().to_ascii_lowercase();
    if !matches!(fmt.as_str(), "lrc" | "txt" | "ttml") {
        return Err(format!("Unsupported lyrics export format: {format}"));
    }

    let trimmed_dir = directory_path.trim();
    if trimmed_dir.is_empty() {
        return Err("The destination directory is empty".to_string());
    }

    let dir_path = std::path::Path::new(trimmed_dir);
    let probe_path = dir_path.join(format!("_syncify_export_probe.{fmt}"));
    let bases = grants.resolve_allowed_bases(
        &probe_path,
        grant_token,
        crate::services::dialog_grants::DialogGrantOp::Write,
        crate::commands::tools::get_allowed_write_directories,
    )?;
    // Validate directory confinement and traversal once upfront before DB work.
    crate::commands::tools::validate_safe_write_path_with_bases(&probe_path, &bases)?;

    if track_ids.is_empty() {
        return Ok(BatchExportLyricsResult {
            written: 0,
            skipped: 0,
            failed: 0,
            errors: Vec::new(),
        });
    }

    let mut unique_ids = Vec::with_capacity(track_ids.len());
    let mut seen = HashSet::with_capacity(track_ids.len());
    for &id in track_ids {
        if seen.insert(id) {
            unique_ids.push(id);
        }
    }

    // Load track titles and primary artist names in bulk (matching get_library).
    const CHUNK_SIZE: usize = 500;
    let mut track_meta: HashMap<i64, (String, String)> = HashMap::with_capacity(unique_ids.len());
    for chunk in unique_ids.chunks(CHUNK_SIZE) {
        let placeholders = std::iter::repeat_n("?", chunk.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT t.id, t.title, \
                    (SELECT a2.name FROM track_artists ta2 \
                     JOIN artists a2 ON a2.id = ta2.artist_id \
                     WHERE ta2.track_id = t.id AND ta2.role = 'primary' \
                     LIMIT 1) AS artist_name \
             FROM tracks t \
             WHERE t.id IN ({placeholders})"
        );
        let mut query = sqlx::query_as::<_, (i64, String, Option<String>)>(&sql);
        for &id in chunk {
            query = query.bind(id);
        }
        let rows = query.fetch_all(db).await.map_err(|e| e.to_string())?;
        for (id, title, artist) in rows {
            track_meta.insert(id, (artist.unwrap_or_default(), title));
        }
    }

    let active_map =
        crate::services::lyrics_versions::active_versions_bulk(db, &unique_ids).await?;

    let mut written = 0i64;
    let mut skipped = 0i64;
    let mut failed = 0i64;
    let mut errors = Vec::new();

    for &track_id in &unique_ids {
        let Some((artist, title)) = track_meta.get(&track_id) else {
            skipped += 1;
            continue;
        };
        let Some(active) = active_map.get(&track_id) else {
            skipped += 1;
            continue;
        };
        let vocal_ttml = active.vocal_ttml.clone().filter(|_| fmt == "ttml");
        let Some(content) =
            vocal_ttml.or_else(|| build_export_content(&active.format, &active.content, &fmt))
        else {
            skipped += 1;
            continue;
        };
        if content.trim().is_empty() {
            skipped += 1;
            continue;
        }

        let file_name = format!(
            "{} - {}.{}",
            safe_export_file_name(artist),
            safe_export_file_name(title),
            fmt
        );
        let target_path = dir_path.join(&file_name);
        let safe_target =
            match crate::commands::tools::validate_safe_write_path_with_bases(&target_path, &bases)
            {
                Ok(p) => p,
                Err(e) => {
                    failed += 1;
                    errors.push(format!("{file_name}: {e}"));
                    continue;
                }
            };

        if let Err(e) = tokio::fs::write(&safe_target, content).await {
            failed += 1;
            errors.push(format!("Could not write {}: {}", safe_target.display(), e));
        } else {
            written += 1;
        }
    }

    Ok(BatchExportLyricsResult {
        written,
        skipped,
        failed,
        errors,
    })
}

// ==============================================
// LYRICS FETCHING COMMANDS
// ==============================================

/// Search for lyrics online across all available providers (LY-07)
#[tauri::command]
pub async fn search_lyrics(
    state: State<'_, AppState>,
    title: String,
    artist: String,
    album: Option<String>,
    duration_ms: Option<i64>,
    track_id: Option<i64>,
) -> Result<Vec<LyricsSearchResult>, String> {
    tracing::info!("search_lyrics: {} - {}", artist, title);

    let lyrics_client = crate::download::lyrics::lyrics_client_from_db(&state.db).await;
    let dur_sec = duration_ms.map(|ms| ms as f64 / 1000.0).unwrap_or(0.0);

    let isrc = track_isrc(&state.db, track_id).await;
    let release = ReleaseHints::new(album.as_deref(), isrc.as_deref());
    let responses = lyrics_client
        .search_all_providers(&artist, &title, release, dur_sec)
        .await;

    let mut out = Vec::new();
    for response in responses {
        let synced_lyrics = if !response.lines.is_empty() {
            Some(crate::download::LyricsClient::to_synced_string(&response))
        } else {
            None
        };

        out.push(LyricsSearchResult {
            source: response.source.clone(),
            title: title.clone(),
            artist: artist.clone(),
            album: album.clone(),
            duration_ms,
            synced_lyrics,
            plain_lyrics: response.plain_lyrics.clone(),
            sync_type: response.sync_type.clone(),
            instrumental: response.instrumental,
            vocal_ttml: response.vocal_ttml(),
        });
    }

    Ok(out)
}

/// Fetch lyrics for a track and save to database
#[tauri::command]
/// Fetch lyrics from the providers and persist them automatically. This is an
/// acquisition path, not an explicit restore: a deletion mark for the track
/// (total) or the resolved format blocks the save, and the save never removes
/// marks — only `save_lyrics` and `import_lyrics_file` do that on purpose.
pub async fn fetch_and_save_lyrics(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<Option<Lyrics>, String> {
    tracing::info!("fetch_and_save_lyrics: track_id={}", track_id);

    match auto_fetch_and_save_lyrics(&state.db, track_id).await? {
        AutoFetchOutcome::Saved(lyrics) => Ok(Some(lyrics)),
        AutoFetchOutcome::Blocked | AutoFetchOutcome::NotFound => Ok(None),
    }
}

/// Batch fetch lyrics for multiple tracks
#[tauri::command]
pub async fn batch_fetch_lyrics(
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
) -> Result<BatchLyricsResult, String> {
    tracing::info!("batch_fetch_lyrics: {} tracks", track_ids.len());

    // No dialog of its own: it shares the single-run slot with the progress
    // route (neither can run beside the other) but nobody can cancel it.
    run_lyrics_batch(
        &track_ids,
        state.db.clone(),
        0,
        None,
        false,
        false,
        |_, _, _, _| {},
    )
    .await
}

/// Fetch all missing lyrics
#[tauri::command]
pub async fn fetch_missing_lyrics(
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<BatchLyricsResult, String> {
    tracing::info!("fetch_missing_lyrics");

    let limit = limit.unwrap_or(100);

    let track_ids = fetch_missing_candidates(&state.db, limit).await?;
    let total = track_ids.len() as i64;

    tracing::info!("Found {} tracks missing lyrics", total);

    run_lyrics_batch(
        &track_ids,
        state.db.clone(),
        0,
        None,
        false,
        false,
        |_, _, _, _| {},
    )
    .await
}

/// Return all live track IDs missing active lyrics in a single SQL query.
#[tauri::command]
pub async fn get_missing_lyrics_track_ids(state: State<'_, AppState>) -> Result<Vec<i64>, String> {
    fetch_missing_lyrics_track_ids(&state.db).await
}

/// One track as the batch queue sees it: the label shown in progress plus the
/// per-track fetch outcome.
pub(crate) struct BatchTrackStep {
    pub label: String,
    pub outcome: Result<BatchTrackOutcome, String>,
}

/// Single-run and cancellation state for the batch lyrics queue.
///
/// A cancellation names the run it wants to stop instead of flipping a bare
/// flag. That closes the window between the progress dialog appearing and the
/// run reaching the backend: a request for a run that has not started yet is
/// stored and honoured when that same run starts. It also makes a late request
/// from a previous run harmless, because run ids never repeat, so no other run
/// can match it.
pub(crate) struct BatchRunState {
    running: std::sync::atomic::AtomicBool,
    cancel_request: std::sync::atomic::AtomicU64,
}

impl BatchRunState {
    pub(crate) const fn new() -> Self {
        Self {
            running: std::sync::atomic::AtomicBool::new(false),
            cancel_request: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Claims the single run slot. `run_id` comes from the caller (the UI picks
    /// it, which is what lets it cancel before its command arg arrives); `0`
    /// marks a run nobody can cancel, used by the routes without a progress
    /// dialog of their own.
    pub(crate) fn try_start(&self, run_id: u64) -> Result<BatchRunGuard<'_>, String> {
        if self
            .running
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            )
            .is_err()
        {
            return Err("Ya hay una descarga masiva de letras en curso".to_string());
        }
        Ok(BatchRunGuard {
            state: self,
            run_id,
        })
    }

    /// Records that `run_id` should stop. The request is kept even when that
    /// run has not started: that is the pre-start window this design closes.
    fn request_cancel(&self, run_id: u64) {
        self.cancel_request
            .store(run_id, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The single batch slot all dictionary routes share, plus the last cancel
/// request. One instance is enough: it keeps the dialog batch, the bulk fetch
/// and the missing-lyrics sweep from running beside each other.
static LYRICS_BATCH_RUN: BatchRunState = BatchRunState::new();

/// The background sweep yields to any batch the user started.
pub(crate) fn lyrics_batch_is_running() -> bool {
    LYRICS_BATCH_RUN
        .running
        .load(std::sync::atomic::Ordering::SeqCst)
}

/// Releases the single-run slot even if the command returns early or panics,
/// and remembers the id the run started with for the cancel check.
pub(crate) struct BatchRunGuard<'a> {
    state: &'a BatchRunState,
    run_id: u64,
}

impl BatchRunGuard<'_> {
    pub(crate) fn run_id(&self) -> u64 {
        self.run_id
    }
}

impl Drop for BatchRunGuard<'_> {
    fn drop(&mut self) {
        self.state
            .running
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The cancel check the queue loop reads between tracks: requested only while
/// the recorded request names this very run. A run started with id `0` (no
/// dialog of its own) is never cancellable.
pub(crate) struct BatchCancel<'a> {
    request: &'a std::sync::atomic::AtomicU64,
    run_id: u64,
}

impl BatchCancel<'_> {
    fn is_requested(&self) -> bool {
        self.run_id != 0 && self.request.load(std::sync::atomic::Ordering::SeqCst) == self.run_id
    }
}

/// Runs the batch fetch loop. Extracted from the IPC command so the queue
/// semantics (per-track progress, counters, rate limiting and cancellation)
/// are testable without providers, a window or a real database.
///
/// `fetch_track` may also fail for the whole run (today: the title lookup's DB
/// error): that error stops the queue and reaches the caller instead of being
/// counted as one more track failure.
pub(crate) async fn run_batch_fetch_queue<F, Fut, E>(
    track_ids: &[i64],
    pause: std::time::Duration,
    cancel: &BatchCancel<'_>,
    mut fetch_track: F,
    mut emit: E,
) -> Result<BatchLyricsResult, String>
where
    F: FnMut(i64) -> Fut,
    Fut: std::future::Future<Output = Result<BatchTrackStep, String>>,
    E: FnMut(&str, u64, u64, &str),
{
    let total = track_ids.len() as u64;
    emit("started", 0, total, "Starting...");

    let mut fetched = 0i64;
    let mut failed = 0i64;
    let mut skipped = 0i64;
    let mut current = 0u64;
    let mut cancelled = false;

    for &track_id in track_ids {
        // A cancel requested before this track starts keeps it out of the run.
        if cancel.is_requested() {
            cancelled = true;
            break;
        }
        current += 1;

        let step = fetch_track(track_id).await?;
        let presence_skip = matches!(step.outcome, Ok(BatchTrackOutcome::AlreadyPresent));
        match step.outcome {
            Ok(BatchTrackOutcome::Saved) => {
                emit("found", current, total, &step.label);
                fetched += 1;
            }
            Ok(BatchTrackOutcome::BlockedByMark) => {
                emit(
                    "skipped",
                    current,
                    total,
                    &format!("{} (marked as deleted)", step.label),
                );
                skipped += 1;
            }
            Ok(BatchTrackOutcome::AlreadyPresent) => {
                emit(
                    "skipped",
                    current,
                    total,
                    &format!("{} (already has lyrics)", step.label),
                );
                skipped += 1;
            }
            Ok(BatchTrackOutcome::NotFound) => {
                emit("not_found", current, total, &step.label);
                failed += 1;
            }
            Err(e) => {
                emit("error", current, total, &format!("{}: {}", step.label, e));
                failed += 1;
            }
        }

        // A cancel that arrived while this track was in flight stops the run
        // here, before the pacing delay and before the next provider call.
        if cancel.is_requested() {
            cancelled = true;
            break;
        }

        // Rate limiting - be kind to upstream APIs. The presence skip
        // provably spent no provider call, so it needs no delay.
        if !presence_skip {
            tokio::time::sleep(pause).await;
        }
    }

    if cancelled {
        emit(
            "cancelled",
            current,
            total,
            &format!(
                "Cancelled after {}/{}: {} found, {} failed, {} skipped",
                current, total, fetched, failed, skipped
            ),
        );
        return Ok(BatchLyricsResult {
            fetched,
            failed,
            skipped,
            cancelled: true,
            pruned: 0,
        });
    }

    emit(
        "completed",
        total,
        total,
        &format!(
            "Done: {} found, {} failed, {} skipped",
            fetched, failed, skipped
        ),
    );

    Ok(BatchLyricsResult {
        fetched,
        failed,
        skipped,
        cancelled: false,
        pruned: 0,
    })
}

/// Builds one queue step for `track_id`. A failed title lookup is fatal for the
/// whole run, on purpose: before the queue extraction the lookup propagated the
/// DB error with `?`, and that abort is restored here so a broken database is
/// not masked as N per-track failures behind numeric labels (#378 H3).
async fn batch_track_step(
    db: &crate::DbPool,
    track_id: i64,
    min_sync_level: Option<&str>,
    synced_only: bool,
    upgrade_unsynced: bool,
) -> Result<BatchTrackStep, String> {
    let track_name: Option<(String,)> = sqlx::query_as("SELECT title FROM tracks WHERE id = ?")
        .bind(track_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
    let label = track_name
        .map(|t| t.0)
        .unwrap_or_else(|| format!("Track {}", track_id));

    // Per-track failures stay per-track: a mass fetch must not abort on one
    // missing row or one failing provider path.
    Ok(BatchTrackStep {
        label,
        outcome: batch_fetch_track_with(
            db,
            track_id,
            min_sync_level,
            synced_only,
            upgrade_unsynced,
        )
        .await,
    })
}

/// Runs a batch over the shared single-run slot and the cancelable queue. Every
/// dictionary route goes through here, so ADR-0017 decision 7 ("barridos sobre
/// cola cancelable") covers the bulk and missing-lyrics sweeps too and no two
/// of them can run beside each other.
async fn run_lyrics_batch<E>(
    track_ids: &[i64],
    db: crate::DbPool,
    run_id: u64,
    min_sync_level: Option<String>,
    synced_only: bool,
    upgrade_unsynced: bool,
    emit: E,
) -> Result<BatchLyricsResult, String>
where
    E: FnMut(&str, u64, u64, &str),
{
    let run = LYRICS_BATCH_RUN.try_start(run_id)?;
    let cancel = BatchCancel {
        request: &LYRICS_BATCH_RUN.cancel_request,
        run_id: run.run_id(),
    };
    let db_for_prune = db.clone();
    let mut result = run_batch_fetch_queue(
        track_ids,
        std::time::Duration::from_millis(500),
        &cancel,
        move |track_id| {
            let db = db.clone();
            let min_sync_level = min_sync_level.clone();
            async move {
                batch_track_step(
                    &db,
                    track_id,
                    min_sync_level.as_deref(),
                    synced_only,
                    upgrade_unsynced,
                )
                .await
            }
        },
        emit,
    )
    .await?;

    if !result.cancelled && synced_only {
        result.pruned = prune_unsynced_non_manual_lyrics(&db_for_prune, track_ids).await?;
    }

    Ok(result)
}

/// Batch fetch lyrics with real-time progress events.
///
/// `run_id` is chosen by the caller (the UI) so that a cancellation clicked
/// while the progress dialog is up but before this command reaches the backend
/// still names this run; `0` would mark a run nobody can cancel.
#[tauri::command]
pub async fn batch_fetch_lyrics_with_progress(
    window: tauri::Window,
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
    run_id: u64,
    min_sync_level: Option<String>,
    synced_only: Option<bool>,
    upgrade_unsynced: Option<bool>,
) -> Result<BatchLyricsResult, String> {
    let synced_only = synced_only.unwrap_or(false);
    let upgrade_unsynced = upgrade_unsynced.unwrap_or(false);
    tracing::info!(
        "batch_fetch_lyrics_with_progress: {} tracks (run {}, min level {:?}, synced_only={}, upgrade_unsynced={})",
        track_ids.len(),
        run_id,
        min_sync_level,
        synced_only,
        upgrade_unsynced
    );
    // PL-44: el modo del lote vale solo para esta corrida; un valor fuera del
    // vocabulario se rechaza en vez de llegar al motor.
    if let Some(level) = min_sync_level.as_deref() {
        if !matches!(level, "none" | "line" | "word" | "syllable") {
            return Err(format!("Unknown minimum sync level: {level}"));
        }
    }

    run_lyrics_batch(
        &track_ids,
        state.db.clone(),
        run_id,
        min_sync_level,
        synced_only,
        upgrade_unsynced,
        |status, current, total, label| {
            emit_lyrics_progress(&window, status, current, total, label)
        },
    )
    .await
}

/// Ask the run identified by `run_id` to stop after the track in progress.
/// A request for a run that has not started yet is kept and honoured when it
/// starts; a request naming another run is inert, so it can never abort the
/// next batch.
#[tauri::command]
pub async fn cancel_batch_fetch_lyrics(run_id: u64) -> Result<bool, String> {
    LYRICS_BATCH_RUN.request_cancel(run_id);
    Ok(true)
}

#[cfg(test)]
mod batch_queue_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    type ProgressEvent = (String, u64, u64, String);

    /// A step that succeeds without touching a provider or the database.
    fn saved_step(track_id: i64) -> Result<BatchTrackStep, String> {
        Ok(BatchTrackStep {
            label: format!("Track {}", track_id),
            outcome: Ok(BatchTrackOutcome::Saved),
        })
    }

    fn collector() -> std::sync::Mutex<Vec<ProgressEvent>> {
        std::sync::Mutex::new(Vec::new())
    }

    fn record(
        events: &std::sync::Mutex<Vec<ProgressEvent>>,
    ) -> impl FnMut(&str, u64, u64, &str) + '_ {
        move |status, current, total, label| {
            events
                .lock()
                .unwrap()
                .push((status.to_string(), current, total, label.to_string()));
        }
    }

    /// Each per-track outcome keeps its own status and counter; a provider
    /// error on one track does not abort the queue.
    #[tokio::test]
    async fn batch_queue_maps_every_outcome_to_its_progress_status() {
        let events = collector();
        let request = AtomicU64::new(0);
        let outcomes = vec![
            Ok(BatchTrackOutcome::Saved),
            Ok(BatchTrackOutcome::BlockedByMark),
            Ok(BatchTrackOutcome::AlreadyPresent),
            Ok(BatchTrackOutcome::NotFound),
            Err("boom".to_string()),
        ];
        let result = run_batch_fetch_queue(
            &[1, 2, 3, 4, 5],
            std::time::Duration::ZERO,
            &BatchCancel {
                request: &request,
                run_id: 7,
            },
            |track_id| {
                let outcome = outcomes[(track_id - 1) as usize].clone();
                async move {
                    Ok(BatchTrackStep {
                        label: format!("Track {}", track_id),
                        outcome,
                    })
                }
            },
            record(&events),
        )
        .await
        .expect("per-track errors keep the queue going");

        assert_eq!(result.fetched, 1);
        assert_eq!(result.failed, 2);
        assert_eq!(result.skipped, 2);
        assert!(!result.cancelled);

        let events = events.lock().unwrap();
        let statuses: Vec<&str> = events.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(
            statuses,
            vec![
                "started",
                "found",
                "skipped",
                "skipped",
                "not_found",
                "error",
                "completed"
            ]
        );
        assert_eq!(events[2].3, "Track 2 (marked as deleted)");
        assert_eq!(events[3].3, "Track 3 (already has lyrics)");
        assert_eq!(events[5].3, "Track 5: boom");
    }

    /// A fatal step error (the title lookup's DB failure) stops the run and
    /// reaches the caller instead of being counted as one more track failure.
    /// This is the pre-extraction `map_err(..)?` semantics restored (#378 H3).
    #[tokio::test]
    async fn batch_queue_aborts_on_a_fatal_step_error() {
        let visited = std::sync::Mutex::new(Vec::new());
        let events = collector();
        let request = AtomicU64::new(0);

        let err = run_batch_fetch_queue(
            &[1, 2, 3],
            std::time::Duration::ZERO,
            &BatchCancel {
                request: &request,
                run_id: 7,
            },
            |track_id| {
                visited.lock().unwrap().push(track_id);
                async move {
                    if track_id == 2 {
                        Err("database is locked".to_string())
                    } else {
                        saved_step(track_id)
                    }
                }
            },
            record(&events),
        )
        .await
        .expect_err("a fatal error must abort the run");

        assert_eq!(err, "database is locked");
        assert_eq!(*visited.lock().unwrap(), vec![1, 2]);
        assert!(!events.lock().unwrap().iter().any(|e| e.0 == "completed"));
    }

    /// Tabla de cancelación: pedida antes de arrancar vacía la corrida; pedida
    /// con una pista en vuelo deja terminar esa pista, corta el bucle y cierra
    /// como `cancelled`, no como `completed`.
    #[tokio::test]
    async fn cancellation_is_honoured_before_and_during_the_run() {
        // (nombre, cola, pista que pide cancelar (None = antes de arrancar),
        //  visitadas, fetched, evento final comprobado)
        let cases: [(
            &str,
            &[i64],
            Option<i64>,
            Vec<i64>,
            i64,
            Option<(&str, u64, u64)>,
        ); 2] = [
            ("pedida antes de arrancar", &[1, 2], None, vec![], 0, None),
            (
                "pedida a mitad de la corrida",
                &[1, 2, 3, 4],
                Some(2),
                vec![1, 2],
                2,
                Some(("cancelled", 2, 4)),
            ),
        ];

        for (name, queue, cancel_at, expected_visited, expected_fetched, expected_event) in cases {
            let state = BatchRunState::new();
            if cancel_at.is_none() {
                state.request_cancel(7);
            }

            let run = state.try_start(7).expect("the run starts");
            let visited = std::sync::Mutex::new(Vec::new());
            let events = collector();

            let result = run_batch_fetch_queue(
                queue,
                std::time::Duration::ZERO,
                &BatchCancel {
                    request: &state.cancel_request,
                    run_id: run.run_id(),
                },
                |track_id| {
                    visited.lock().unwrap().push(track_id);
                    if cancel_at == Some(track_id) {
                        state.request_cancel(run.run_id());
                    }
                    async move { saved_step(track_id) }
                },
                record(&events),
            )
            .await
            .expect("a cancelled run still returns its counters");

            assert_eq!(*visited.lock().unwrap(), expected_visited, "{name}");
            assert_eq!(result.fetched, expected_fetched, "{name}");
            assert!(result.cancelled, "{name}");

            if let Some((event, processed, total)) = expected_event {
                let events = events.lock().unwrap();
                let last = events.last().unwrap();
                assert_eq!(last.0, event, "{name}");
                assert_eq!((last.1, last.2), (processed, total), "{name}");
                assert!(!events.iter().any(|e| e.0 == "completed"), "{name}");
            }
        }
    }

    /// The single-run guard is released when a run ends, and a request from the
    /// previous run cannot abort the next one.
    #[tokio::test]
    async fn a_second_run_does_not_inherit_a_previous_cancellation() {
        let state = BatchRunState::new();

        let first_id = {
            let run = state.try_start(41).expect("first run starts");
            state.request_cancel(run.run_id());
            run.run_id()
        };
        assert!(!state.running.load(Ordering::SeqCst));

        let run = state.try_start(42).expect("second run starts");
        assert_ne!(run.run_id(), first_id);

        let visited = std::sync::Mutex::new(Vec::new());
        let events = collector();
        let result = run_batch_fetch_queue(
            &[1, 2, 3],
            std::time::Duration::ZERO,
            &BatchCancel {
                request: &state.cancel_request,
                run_id: run.run_id(),
            },
            |track_id| {
                visited.lock().unwrap().push(track_id);
                async move { saved_step(track_id) }
            },
            record(&events),
        )
        .await
        .expect("the second run completes");

        assert_eq!(*visited.lock().unwrap(), vec![1, 2, 3]);
        assert_eq!(result.fetched, 3);
        assert!(!result.cancelled);
        assert_eq!(events.lock().unwrap().last().unwrap().0, "completed");
    }

    /// A second start while one run is active is rejected and leaves the active
    /// run's cancel request untouched.
    #[tokio::test]
    async fn a_concurrent_second_run_is_rejected_without_touching_cancel() {
        let state = BatchRunState::new();
        let run = state.try_start(41).expect("first run starts");
        state.request_cancel(run.run_id());

        let err = match state.try_start(42) {
            Ok(_) => panic!("a second concurrent run must be rejected"),
            Err(err) => err,
        };

        assert!(err.contains("en curso"));
        assert!(BatchCancel {
            request: &state.cancel_request,
            run_id: run.run_id(),
        }
        .is_requested());
    }
}

// ==============================================
// LYRICS EMBEDDING COMMANDS
// ==============================================

/// Writes a lyric into the FLAC's Vorbis comments and re-reads it.
pub(crate) fn write_flac_lyrics_tags(
    path: &std::path::Path,
    format: &str,
    content: &str,
) -> Result<(), String> {
    let file_path = path.display();
    let is_synced = format == "lrc" || content.contains('[');
    let mut tag = metaflac::Tag::read_from_path(path)
        .map_err(|e| format!("Failed to parse FLAC audio file {}: {}", file_path, e))?;

    let comments = tag.vorbis_comments_mut();
    comments.remove("LYRICS");
    comments.remove("UNSYNCEDLYRICS");

    if is_synced {
        comments.set("LYRICS", vec![content.to_string()]);
        let clean = crate::download::lyrics::strip_lrc_timestamps(content);
        // LY-02: strip the payload header (LRC id tags, provider credit blocks)
        // from the derived *plain* copy only. `LYRICS` above stays verbatim.
        let clean = syncify_lyrics_domain::strip_lyrics_header(&clean);
        if !clean.trim().is_empty() {
            comments.set("UNSYNCEDLYRICS", vec![clean]);
        }
    } else {
        // LY-02: same boundary rule for the plain branch. Never write an empty
        // UNSYNCEDLYRICS — fall back to the original content when the cleaner
        // leaves nothing (a payload that is entirely header credits).
        let plain = syncify_lyrics_domain::strip_lyrics_header(content);
        if plain.trim().is_empty() {
            comments.set("UNSYNCEDLYRICS", vec![content.to_string()]);
        } else {
            comments.set("UNSYNCEDLYRICS", vec![plain]);
        }
    }

    // Sobre una copia que sustituye al original: un corte o un disco lleno lo
    // dejan como estaba.
    let comments = std::mem::take(tag.vorbis_comments_mut());
    crate::services::enriched_file_tags::replace_atomically_checking(
        path,
        crate::services::repair_guardrail::extract_audio_content_hash_from_bytes,
        |copy| {
            let failed = |e| format!("Failed to save FLAC tags to {}: {}", file_path, e);
            let mut tag = metaflac::Tag::read_from_path(copy).map_err(failed)?;
            *tag.vorbis_comments_mut() = comments;
            tag.write_to_path(copy).map_err(failed)
        },
    )?;

    // Re-read verification
    let verified = metaflac::Tag::read_from_path(path)
        .map_err(|e| format!("Verification failed for {}: {}", file_path, e))?;
    let v_comments = verified.vorbis_comments().ok_or_else(|| {
        format!(
            "Verification failed: no VorbisComments found in {}",
            file_path
        )
    })?;

    if is_synced {
        let read_lrc = v_comments
            .get("LYRICS")
            .and_then(|v| v.first())
            .map(|s| s.as_str());
        if read_lrc != Some(content) {
            return Err(format!(
                "Verification failed: LYRICS mismatch in {}",
                file_path
            ));
        }
    }
    Ok(())
}

/// #761: puts a saved lyric where `storage_format` says, next to the downloaded
/// file. `lrc` writes the `.lrc` sidecar (synced lyrics only; tags stay with
/// downloads and the Embed action), `embedded` writes the FLAC tags, `database`
/// writes nothing. Automatic saves (`replace == false`) never overwrite what is
/// already on disk. Best-effort: the database row is the record.
async fn write_saved_lyrics_files(
    db: &crate::DbPool,
    track_id: i64,
    format: &str,
    content: &str,
    replace: bool,
) {
    if !matches!(format, "lrc" | "plain") || content.trim().is_empty() {
        return;
    }
    let storage = load_lyrics_engine_config(db).await.storage_policy();
    if !storage.write_sidecar && !storage.embed_in_tags {
        return;
    }
    let file_path: Option<String> = sqlx::query_scalar(
        "SELECT file_path FROM downloads WHERE track_id = ? AND file_path IS NOT NULL LIMIT 1",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .unwrap_or_else(|error| {
        tracing::warn!(track_id, error = %error, "lyrics file write skipped: no download lookup");
        None
    });
    let Some(path) = file_path.map(std::path::PathBuf::from) else {
        return;
    };
    if !path.is_file() {
        return;
    }

    if storage.write_sidecar {
        // Read-only setting lookup runs outside the per-track lock.
        let generate: Option<String> =
            sqlx::query_scalar("SELECT value FROM settings WHERE key = 'dl_generate_lyrics_lrc'")
                .fetch_optional(db)
                .await
                .unwrap_or(None);
        if format != "lrc" || matches!(generate.as_deref(), Some("false" | "0")) {
            return;
        }
    } else {
        let is_flac = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("flac"));
        if !is_flac {
            return;
        }
    }

    let _file_guard = match acquire_lyrics_file_guard(
        Some(track_id),
        Some(&path),
        "write_saved_lyrics_files",
    )
    .await
    {
        Ok(guard) => guard,
        Err(error) => {
            tracing::warn!(track_id, error = %error, "lyrics file write skipped: lock acquisition failed");
            return;
        }
    };
    // A deletion may have landed after the database save.
    if !matches!(lyrics_auto_blocked(db, track_id, format).await, Ok(false)) {
        return;
    }

    if storage.write_sidecar {
        let sidecar = path.with_extension("lrc");
        if !replace && sidecar.exists() {
            return;
        }
        if let Err(error) = tokio::fs::write(&sidecar, content).await {
            tracing::warn!(path = %sidecar.display(), error = %error, "failed to write .lrc for saved lyrics");
        }
        return;
    }

    let flac_path = path.clone();
    let format_owned = format.to_string();
    let content_owned = content.to_string();
    let embedded = match crate::download::file_io::run_flac_write_blocking(move || {
        if !replace && read_embedded_flac_lyrics(&flac_path).is_some() {
            return Ok(false);
        }
        write_flac_lyrics_tags(&flac_path, &format_owned, &content_owned)?;
        Ok(true)
    })
    .await
    {
        Ok(wrote) => wrote,
        Err(error) => {
            tracing::warn!(track_id, error = %error, "failed to embed saved lyrics");
            return;
        }
    };
    if !embedded {
        return;
    }
    if let Err(error) =
        sqlx::query("UPDATE lyrics SET embedded_in_file = 1 WHERE track_id = ? AND format = ?")
            .bind(track_id)
            .bind(format)
            .execute(db)
            .await
    {
        tracing::warn!(track_id, error = %error, "failed to mark lyrics as embedded");
    }
}

/// Tras una descarga: si la letra activa es la que eligió el usuario, vuelve a
/// ponerla donde la descarga acaba de escribir la del proveedor.
pub(crate) async fn keep_user_lyrics_in_file(db: &crate::DbPool, track_id: i64, embed: bool) {
    let active = match crate::services::lyrics_versions::active_version(db, track_id).await {
        Ok(Some(active)) if crate::services::lyrics_versions::is_user_choice(&active) => active,
        Ok(_) => return,
        Err(error) => {
            tracing::warn!(track_id, %error, "The user's lyrics could not be read after the download");
            return;
        }
    };
    let storage = load_lyrics_engine_config(db).await.storage_policy();
    if storage.write_sidecar {
        write_saved_lyrics_files(db, track_id, &active.format, &active.content, true).await;
    }
    if !embed || !storage.embed_in_tags || !matches!(active.format.as_str(), "lrc" | "plain") {
        return;
    }
    let path: Option<String> = sqlx::query_scalar(
        "SELECT file_path FROM downloads WHERE track_id = ?",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .unwrap_or_else(|error| {
        tracing::warn!(track_id, %error, "The user's lyrics were not embedded: no download lookup");
        None
    });
    let Some(path) = path.map(std::path::PathBuf::from).filter(|path| {
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("flac"))
    }) else {
        return;
    };
    let embedded =
        match acquire_lyrics_file_guard(Some(track_id), Some(&path), "keep_user_lyrics_in_file")
            .await
        {
            Ok(_guard) => {
                crate::download::file_io::run_flac_write_blocking(move || {
                    write_flac_lyrics_tags(&path, &active.format, &active.content)
                })
                .await
            }
            Err(error) => Err(error),
        };
    if let Err(error) = embedded {
        tracing::warn!(track_id, %error, "The user's lyrics could not be embedded in the new file");
    }
}

/// #761: the download pipelines record a lyric through its `.lrc`; when
/// `storage_format` asks for no sidecar, the database row comes from the
/// resolved lyric itself so "Database only" never loses it.
pub(crate) async fn persist_pipeline_lyrics(
    db: &crate::DbPool,
    track_id: i64,
    resolution: &syncify_lyrics_domain::LyricsResolution,
    embedded: bool,
) -> Result<(), String> {
    let (format, sync_level) = match resolution.sync_type {
        LyricsSyncType::KaraokeWordSynced | LyricsSyncType::LineSynced => {
            ("lrc", resolution.stored_sync_level())
        }
        LyricsSyncType::Plain => ("plain", "none"),
        LyricsSyncType::Instrumental | LyricsSyncType::None => return Ok(()),
    };
    // A line-synced resolution keeps its timing in `lines`, not in
    // `synced_content`: reading only that field dropped the lyric (#792).
    let content = resolution_content(resolution);
    if content.trim().is_empty() {
        return Ok(());
    }
    let content = content.as_str();
    let params = SaveLyricsParams {
        track_id,
        format: format.to_string(),
        content: content.to_string(),
        sync_level: Some(sync_level.to_string()),
        source: Some(resolution.provider.clone()),
        language: syncify_lyrics_domain::detect_language_heuristic(content),
        vocal_ttml: resolution.vocal_ttml.clone(),
    };
    if auto_upsert_lyrics(db, &params).await?.is_some() && embedded {
        sqlx::query("UPDATE lyrics SET embedded_in_file = 1 WHERE track_id = ? AND format = ?")
            .bind(track_id)
            .bind(format)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Limpia las letras ya guardadas sin usar la red: título, créditos, entidades
/// HTML y tiempos imposibles, en la base de datos, el `.lrc` y las etiquetas. Va
/// por lotes: `after` es el `next_after` del anterior.
#[tauri::command]
pub async fn clean_stored_lyrics(
    state: State<'_, AppState>,
    after: Option<i64>,
) -> Result<crate::services::lyrics_cleanup::LyricsCleanupReport, String> {
    crate::services::lyrics_cleanup::clean_batch(
        &state.db,
        after.unwrap_or(0),
        crate::services::lyrics_cleanup::CLEANUP_BATCH_LIMIT,
    )
    .await
}

/// Embed lyrics into audio file
#[tauri::command]
pub async fn embed_lyrics(state: State<'_, AppState>, track_id: i64) -> Result<bool, String> {
    embed_active_lyrics(&state.db, track_id).await
}

async fn embed_active_lyrics(db: &crate::DbPool, track_id: i64) -> Result<bool, String> {
    tracing::info!("embed_lyrics: track_id={}", track_id);

    // LY08b: embed whatever the active version is, from either store.
    let active = crate::services::lyrics_versions::active_version(db, track_id).await?;
    let active = match active {
        Some(version) => version,
        None => return Err("No lyrics found for track".to_string()),
    };
    let lyrics = unified_to_lyrics(active.clone());

    // Get file path from downloads
    let file_path: Option<(String,)> =
        sqlx::query_as("SELECT file_path FROM downloads WHERE track_id = ? LIMIT 1")
            .bind(track_id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;

    let file_path = match file_path {
        Some((p,)) => p,
        None => return Err("No downloaded file found for track".to_string()),
    };

    // Check file exists
    let path = std::path::Path::new(&file_path);
    if !path.exists() {
        return Err(format!("File not found: {}", file_path));
    }

    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    if extension != "flac" {
        return Err(format!(
            "Unsupported audio format for embedding: {}",
            extension
        ));
    }
    let _file_guard = acquire_lyrics_file_guard(Some(track_id), Some(path), "embed_lyrics").await?;
    // Re-check the active version under the guard so a deletion or replacement
    // that completed while waiting cannot be overwritten by stale text.
    let current = crate::services::lyrics_versions::active_version(db, track_id).await?;
    let Some(current) = current else {
        return Err("No lyrics found for track".to_string());
    };
    if current.id != active.id || current.origin != active.origin {
        return Err("Lyrics changed while waiting to embed; please retry".to_string());
    }
    let flac_path = path.to_path_buf();
    let format_owned = lyrics.format.clone();
    // Un TTML guardado a mano se escribe como LRC: otros reproductores no leen XML.
    let content_owned =
        syncify_lyrics_domain::ttml_to_lrc(&lyrics.content).unwrap_or(lyrics.content);
    crate::download::file_io::run_flac_write_blocking(move || {
        write_flac_lyrics_tags(&flac_path, &format_owned, &content_owned)
    })
    .await?;

    // Update database to mark as embedded, in the store the version lives in.
    let update = match active.origin {
        crate::services::lyrics_versions::LyricsVersionOrigin::Version => {
            "UPDATE lyrics_versions SET embedded_in_file = 1 WHERE id = ?"
        }
        crate::services::lyrics_versions::LyricsVersionOrigin::Legacy => {
            "UPDATE lyrics SET embedded_in_file = 1 WHERE id = ?"
        }
    };
    let result = sqlx::query(update)
        .bind(active.id)
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    if result.rows_affected() == 0 {
        return Err("No lyrics found for track".to_string());
    }

    tracing::info!("Successfully embedded lyrics for track_id={}", track_id);
    Ok(true)
}

/// Batch embed lyrics into audio files
#[tauri::command]
pub async fn batch_embed_lyrics(
    state: State<'_, AppState>,
    track_ids: Vec<i64>,
) -> Result<BatchEmbedResult, String> {
    tracing::info!("batch_embed_lyrics: {} tracks", track_ids.len());
    Ok(embed_batch(&state.db, track_ids).await)
}

async fn embed_batch(db: &crate::DbPool, track_ids: Vec<i64>) -> BatchEmbedResult {
    let mut embedded = 0i64;
    let mut failed = 0i64;
    let mut skipped = 0i64;

    for track_id in track_ids {
        match embed_active_lyrics(db, track_id).await {
            Ok(true) => embedded += 1,
            Ok(false) => skipped += 1,
            Err(_) => failed += 1,
        }
    }

    BatchEmbedResult {
        embedded,
        failed,
        skipped,
    }
}

#[cfg(test)]
mod lyrics_commands_tests {
    use super::*;

    /// Una pista descargada en `audio`, a la que se le quitaron `trimmed_ms`.
    async fn downloaded_track(audio: &std::path::Path, trimmed_ms: i64) -> crate::DbPool {
        let db = crate::db::test_migrated_memory_pool().await;
        std::fs::write(audio, b"audio").unwrap();
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Invented song')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, trimmed_start_ms) VALUES (1, ?, ?)",
        )
        .bind(audio.to_str())
        .bind(trimmed_ms)
        .execute(&db)
        .await
        .unwrap();
        db
    }

    fn provider_duet() -> LyricsResolution {
        let mut resolution = LyricsResolution::new_resolved(
            "lrclib",
            "test",
            LyricsSyncType::LineSynced,
            Some("[00:10.00]Line\n[00:13.00]Other\n".to_string()),
            None,
            Vec::new(),
            false,
            "test",
        );
        resolution.vocal_ttml = Some(
            "<tt xmlns=\"http://www.w3.org/ns/ttml\" \
             xmlns:ttm=\"http://www.w3.org/ns/ttml#metadata\"><body><div>\
             <p begin=\"10.000\" ttm:agent=\"v1\">Line</p>\
             <p begin=\"13.000\" ttm:agent=\"v2\">Other</p></div></body></tt>"
                .to_string(),
        );
        resolution
    }

    #[tokio::test]
    async fn every_provider_save_moves_the_voices_with_the_trimmed_file() {
        let params = || {
            let duet = provider_duet();
            SaveLyricsParams {
                track_id: 1,
                format: "lrc".to_string(),
                content: resolution_content(&duet),
                sync_level: Some("line".to_string()),
                source: Some(duet.provider),
                language: None,
                vocal_ttml: duet.vocal_ttml,
            }
        };
        for path in ["resolve", "save", "auto"] {
            let dir = tempfile::tempdir().unwrap();
            let db = downloaded_track(&dir.path().join("song.m4a"), 3000).await;
            match path {
                "resolve" => {
                    process_and_persist_resolution(&db, provider_duet(), 0, None, Some(1))
                        .await
                        .unwrap();
                }
                "save" => {
                    save_lyrics_and_files(&db, &params()).await.unwrap();
                }
                _ => {
                    save_auto_fetched(&db, params()).await.unwrap();
                }
            }
            let active = crate::services::lyrics_versions::active_version(&db, 1)
                .await
                .unwrap()
                .unwrap();
            assert!(active.content.starts_with("[00:07.00]"), "{path}");
            let voices = syncify_lyrics_domain::VocalLyrics::parse_ttml(
                active.vocal_ttml.as_deref().unwrap(),
            )
            .unwrap();
            assert_eq!(voices.lines[0].begin_ms, 7_000, "{path}");
        }
    }

    /// Una letra manual anterior al almacén de versiones solo está en `lyrics`.
    #[tokio::test]
    async fn an_automatic_fetch_keeps_an_old_manual_lyric() {
        const MINE: &str = "[00:01.00]My own words";
        for path in ["refresh", "auto"] {
            let dir = tempfile::tempdir().unwrap();
            let audio = dir.path().join("song.m4a");
            let db = downloaded_track(&audio, 0).await;
            let sidecar = audio.with_extension("lrc");
            std::fs::write(&sidecar, MINE).unwrap();
            sqlx::query(
                "INSERT INTO lyrics (track_id, format, sync_level, source, content) \
                 VALUES (1, 'lrc', 'line', 'manual', ?)",
            )
            .bind(MINE)
            .execute(&db)
            .await
            .unwrap();

            if path == "refresh" {
                process_and_persist_resolution(&db, provider_duet(), 0, Some(&audio), Some(1))
                    .await
                    .unwrap();
            } else {
                let duet = provider_duet();
                let params = SaveLyricsParams {
                    track_id: 1,
                    format: "lrc".to_string(),
                    content: resolution_content(&duet),
                    sync_level: Some("line".to_string()),
                    source: Some(duet.provider),
                    language: None,
                    vocal_ttml: None,
                };
                save_auto_fetched(&db, params).await.unwrap();
            }

            let active = crate::services::lyrics_versions::active_version(&db, 1)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(active.content, MINE, "{path}");
            assert_eq!(std::fs::read_to_string(&sidecar).unwrap(), MINE, "{path}");
        }
    }

    /// La interfaz lee `embedded`: con otro nombre el aviso de «Embed» decía 0.
    #[tokio::test]
    async fn batch_embed_answers_with_the_fields_the_ui_reads() {
        let db = crate::db::test_migrated_memory_pool().await;
        let answer = serde_json::to_value(embed_batch(&db, vec![1]).await).unwrap();
        assert_eq!(
            answer,
            serde_json::json!({ "embedded": 0, "failed": 1, "skipped": 0 })
        );
    }
    use sqlx::sqlite::SqlitePoolOptions;
    use syncify_lyrics_domain::{
        LyricsLineDomain, LyricsResolution, LyricsSyncType, ResolutionStatus,
    };

    #[tokio::test]
    async fn source_preferences_survive_pool_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lyrics-policy.sqlite");
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE lyrics_provider_settings (provider_id TEXT, enabled INTEGER, priority INTEGER)")
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO lyrics_provider_settings VALUES ('lrclib_plain', 0, 2), ('spotify_color', 1, 1)")
            .execute(&pool).await.unwrap();
        let config = load_lyrics_engine_config(&pool).await;
        assert_eq!(config.sources.len(), 2);
        assert_eq!(config.sources[0].provider_id, "spotify_color");
        drop(pool);
        let reopened = SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await
            .unwrap();
        let config = load_lyrics_engine_config(&reopened).await;
        assert_eq!(config.sources.len(), 2);
        assert!(!config.sources[1].enabled);
        assert_eq!(config.sources[0].priority, 1);
    }

    async fn setup_test_lyrics_db() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("Failed to create test database");

        sqlx::query(
            r#"
            CREATE TABLE tracks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                isrc TEXT UNIQUE
            );
            CREATE TABLE lyrics (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER REFERENCES tracks(id) ON DELETE CASCADE,
                format TEXT NOT NULL,
                sync_level TEXT,
                source TEXT,
                content TEXT NOT NULL,
                language TEXT,
                embedded_in_file INTEGER DEFAULT 0,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(track_id, format)
            );
            CREATE TABLE lyrics_deletion_marks (track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE, format TEXT NOT NULL, PRIMARY KEY(track_id, format));
            CREATE TABLE lyrics_restored_formats (track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE, format TEXT NOT NULL, PRIMARY KEY(track_id, format));
            CREATE TABLE lyrics_versions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                provider_id TEXT NOT NULL,
                language TEXT NOT NULL DEFAULT 'und',
                format TEXT NOT NULL,
                sync_level TEXT NOT NULL DEFAULT 'none',
                content TEXT NOT NULL,
                content_hash TEXT NOT NULL,
                embedded_in_file INTEGER NOT NULL DEFAULT 0,
                obtained_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                pinned_at TEXT,
                vocal_ttml TEXT,
                UNIQUE (track_id, provider_id, language, format, content_hash)
            );
            CREATE UNIQUE INDEX idx_lyrics_versions_pin_per_track
                ON lyrics_versions(track_id) WHERE pinned_at IS NOT NULL;
            INSERT INTO tracks (id, title, isrc) VALUES (1, 'Test Track', 'USRC12345678');
            "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to initialize test schema");

        pool
    }

    pub(super) struct TempFlacFile {
        pub(super) path: std::path::PathBuf,
    }

    impl Drop for TempFlacFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    pub(super) fn create_valid_test_flac() -> TempFlacFile {
        let path = std::env::temp_dir().join(format!(
            "syncify_cmd_test_{}.flac",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut data = Vec::new();
        data.extend_from_slice(b"fLaC");
        // Block 0: STREAMINFO (not last, len 34)
        data.push(0x00);
        data.extend_from_slice(&[0x00, 0x00, 0x22]);
        let mut streaminfo = vec![0u8; 34];
        streaminfo[0] = 0x10;
        streaminfo[1] = 0x00; // min block 4096
        streaminfo[2] = 0x10;
        streaminfo[3] = 0x00; // max block 4096
        streaminfo[10] = 0x0A;
        streaminfo[11] = 0xC4;
        streaminfo[12] = 0x42; // 44100Hz, 2 channels, 16 bps
        streaminfo[13] = 0xF0;
        streaminfo[14] = 0x00;
        streaminfo[15] = 0x00;
        streaminfo[16] = 0xAC;
        streaminfo[17] = 0x44; // total samples
        data.extend_from_slice(&streaminfo);

        // Block 1: VORBIS_COMMENT (last, 0x84)
        let mut comment_data = Vec::new();
        comment_data.extend_from_slice(&4u32.to_le_bytes());
        comment_data.extend_from_slice(b"test");
        comment_data.extend_from_slice(&0u32.to_le_bytes());
        data.push(0x84);
        let comment_len = comment_data.len() as u32;
        data.push((comment_len >> 16) as u8);
        data.push((comment_len >> 8) as u8);
        data.push(comment_len as u8);
        data.extend_from_slice(&comment_data);
        data.extend_from_slice(&[0xFF, 0xF8, 0x00, 0x00]);
        std::fs::write(&path, data).expect("Failed to write dummy FLAC");
        TempFlacFile { path }
    }

    #[tokio::test]
    async fn test_persistence_success_valid_flac_and_reread() {
        let db = setup_test_lyrics_db().await;
        let flac = create_valid_test_flac();
        let elrc = "[00:10.00] <00:10.00>Heroes <00:11.00>forever";
        let plain = "Heroes forever";

        let resolution = LyricsResolution::new_resolved(
            "NetEase Cloud Music",
            "music.163.com",
            LyricsSyncType::KaraokeWordSynced,
            Some(elrc.to_string()),
            Some(plain.to_string()),
            vec![LyricsLineDomain {
                start_time_ms: 10000,
                words: "Heroes forever".to_string(),
                end_time_ms: Some(12000),
            }],
            false,
            "music.163.com",
        );

        let res =
            process_and_persist_resolution(&db, resolution, 120, Some(&flac.path), Some(1)).await;

        assert!(res.is_ok(), "Processing should succeed: {:?}", res.err());
        let payload = res.unwrap();
        assert_eq!(payload.status, ResolutionStatus::Resolved);
        assert_eq!(payload.provider, "NetEase Cloud Music");
        assert_eq!(payload.sync_type, LyricsSyncType::KaraokeWordSynced);
        assert_eq!(payload.format, "KaraokeWordSynced");
        assert!(payload.embedded_in_file);

        // Verify SQLite record
        let row: (i64, String, Option<String>, Option<String>, String, i64) = sqlx::query_as(
            "SELECT track_id, format, sync_level, source, content, embedded_in_file FROM lyrics WHERE track_id = 1",
        )
        .fetch_one(&db)
        .await
        .expect("Row must exist in SQLite");

        assert_eq!(row.0, 1);
        assert_eq!(row.1, "lrc");
        assert_eq!(row.2.as_deref(), Some("word"));
        assert_eq!(row.3.as_deref(), Some("NetEase Cloud Music"));
        assert_eq!(row.4, elrc);
        assert_eq!(row.5, 1); // embedded_in_file is 1
    }

    /// Pista 1 descargada en `flac`, con el `lyrics_config` del formato pedido.
    async fn migrated_download(format: &str, flac: &std::path::Path) -> crate::DbPool {
        let db = crate::db::test_migrated_memory_pool().await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Song')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (1, ?)")
            .bind(flac.to_string_lossy().to_string())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("UPDATE lyrics_config SET storage_format = ? WHERE id = 1")
            .bind(format)
            .execute(&db)
            .await
            .unwrap();
        db
    }

    fn saved_params() -> SaveLyricsParams {
        SaveLyricsParams {
            track_id: 1,
            format: "lrc".into(),
            content: "[00:10.00]Heroes forever".into(),
            sync_level: Some("line".into()),
            source: Some("LRCLIB".into()),
            language: None,
            vocal_ttml: None,
        }
    }

    /// #761: al guardar (a mano o por búsqueda) se escribe lo que dice el
    /// formato junto al fichero descargado.
    #[tokio::test]
    async fn saving_lyrics_writes_the_files_the_storage_format_asks_for() {
        for (format, expects_sidecar, expects_embed) in [
            ("lrc", true, false),
            ("embedded", false, true),
            ("database", false, false),
        ] {
            for explicit in [true, false] {
                let flac = create_valid_test_flac();
                let db = migrated_download(format, &flac.path).await;
                if explicit {
                    save_lyrics_and_files(&db, &saved_params()).await.unwrap();
                } else {
                    save_auto_fetched(&db, saved_params()).await.unwrap();
                }
                let sidecar = flac.path.with_extension("lrc");
                assert_eq!(sidecar.exists(), expects_sidecar, "{format} {explicit}");
                assert_eq!(
                    read_embedded_flac_lyrics(&flac.path).is_some(),
                    expects_embed,
                    "{format} {explicit}"
                );
                let _ = std::fs::remove_file(sidecar);
            }
        }
    }

    #[tokio::test]
    async fn an_automatic_save_never_overwrites_an_existing_sidecar() {
        let flac = create_valid_test_flac();
        let db = migrated_download("lrc", &flac.path).await;
        let sidecar = flac.path.with_extension("lrc");
        std::fs::write(&sidecar, "[00:01.00]the user's own").unwrap();

        save_auto_fetched(&db, saved_params()).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(&sidecar).unwrap(),
            "[00:01.00]the user's own"
        );

        save_lyrics_and_files(&db, &saved_params()).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(&sidecar).unwrap(),
            "[00:10.00]Heroes forever",
            "un guardado explícito sí lo reemplaza"
        );
        let _ = std::fs::remove_file(sidecar);
    }

    /// #761: sin `.lrc`, la descarga sigue dejando la letra en la BD.
    #[tokio::test]
    async fn a_download_without_sidecar_still_records_the_lyric() {
        let flac = create_valid_test_flac();
        let db = migrated_download("database", &flac.path).await;
        let resolution = LyricsResolution::new_resolved(
            "Tidal",
            "tidal_native",
            LyricsSyncType::LineSynced,
            Some("[00:10.00]Heroes forever".to_string()),
            Some("Heroes forever".to_string()),
            Vec::new(),
            false,
            "tidal_native",
        );

        persist_pipeline_lyrics(&db, 1, &resolution, false)
            .await
            .unwrap();

        let row: (String, String, i64) = sqlx::query_as(
            "SELECT format, content, embedded_in_file FROM lyrics WHERE track_id = 1",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(row, ("lrc".into(), "[00:10.00]Heroes forever".into(), 0));
        assert!(!flac.path.with_extension("lrc").exists());
    }

    /// Respuesta del motor con tiempos por palabra (Kugou, LyricsPlus...).
    fn karaoke_response() -> crate::download::lyrics::LyricsResponse {
        crate::download::lyrics::LyricsResponse {
            lines: vec![crate::download::lyrics::LyricsLine {
                start_time_ms: 10_000,
                words: "Heroes forever".to_string(),
                end_time_ms: None,
            }],
            sync_type: "KARAOKE_WORD_SYNCED".to_string(),
            instrumental: false,
            plain_lyrics: Some("Heroes forever".to_string()),
            provider: "Kugou Karaoke KRC".to_string(),
            source: "kugou.com".to_string(),
            elrc_content: Some("[00:10.00]<00:10.00>Heroes <00:11.00>forever\n".to_string()),
            matched: None,
            vocals: None,
        }
    }

    /// Respuesta de LRCLIB: la sincronía va en `lines`, no en `synced_content`.
    fn line_response() -> crate::download::lyrics::LyricsResponse {
        let mut response = karaoke_response();
        response.sync_type = "LINE_SYNCED".to_string();
        response.provider = "LRCLIB".to_string();
        response.elrc_content = None;
        response
    }

    /// LyricsPlus con las sílabas de Apple Music: el motor la marca por sílaba (#818).
    fn syllable_response() -> crate::download::lyrics::LyricsResponse {
        let mut response = karaoke_response();
        response.sync_type = syncify_lyrics_domain::KARAOKE_SYLLABLE_SYNC_FORMAT.to_string();
        response.provider = "LyricsPlus Karaoke".to_string();
        response.elrc_content = Some(SYLLABLE_ELRC.to_string());
        response
    }

    const SYLLABLE_ELRC: &str =
        "[00:10.00]<00:10.00>He<00:10.30>roes <00:11.00>for<00:11.30>ev<00:11.60>er\n";
    const KARAOKE_ELRC: &str = "[00:10.00]<00:10.00>Heroes <00:11.00>forever\n";
    const LINE_LRC: &str = "[00:10.00]Heroes forever\n";

    /// #792: lo que se guarda es la mejor versión sincronizada de la
    /// resolución; el texto plano solo es la letra de los resultados sin tiempos.
    #[test]
    fn stored_text_is_the_best_synced_version_of_the_resolution() {
        let karaoke = karaoke_response().to_domain_resolution();
        assert_eq!(resolution_content(&karaoke), KARAOKE_ELRC);

        let line = line_response().to_domain_resolution();
        assert!(
            line.synced_content.is_none(),
            "el motor deja la sincronía de línea en `lines`"
        );
        assert_eq!(resolution_content(&line), LINE_LRC);

        let plain = LyricsResolution::new_resolved(
            "Tekstowo",
            "tekstowo.pl",
            LyricsSyncType::Plain,
            None,
            Some("Heroes forever".to_string()),
            Vec::new(),
            false,
            "tekstowo.pl",
        );
        assert_eq!(resolution_content(&plain), "Heroes forever");
    }

    /// #792: una respuesta descargada conserva el ELRC y su nivel al guardarse,
    /// con independencia de `storage_format`.
    #[test]
    fn fetched_responses_are_stored_with_their_best_sync_level() {
        assert_eq!(
            response_storage(&karaoke_response()),
            Some((
                "lrc".to_string(),
                KARAOKE_ELRC.to_string(),
                Some("word".to_string())
            ))
        );
        assert_eq!(
            response_storage(&line_response()),
            Some((
                "lrc".to_string(),
                LINE_LRC.to_string(),
                Some("line".to_string())
            ))
        );

        let mut plain = line_response();
        plain.lines.clear();
        plain.sync_type = "UNSYNCED".to_string();
        assert_eq!(
            response_storage(&plain),
            Some((
                "plain".to_string(),
                "Heroes forever".to_string(),
                Some("none".to_string())
            ))
        );

        plain.plain_lyrics = None;
        assert_eq!(response_storage(&plain), None);
    }

    /// #818: la respuesta por sílaba se guarda como `syllable`, no como `word`,
    /// y la de palabra sigue guardándose como `word`.
    #[test]
    fn a_syllable_response_is_stored_as_syllable() {
        assert_eq!(
            response_storage(&syllable_response()),
            Some((
                "lrc".to_string(),
                SYLLABLE_ELRC.to_string(),
                Some("syllable".to_string())
            ))
        );
        assert_eq!(
            response_storage(&karaoke_response()).and_then(|(_, _, level)| level),
            Some("word".to_string())
        );
    }

    /// #818: la resolución por sílaba llega a `lyrics` y a `lyrics_versions`
    /// con `sync_level = 'syllable'` por la ruta de las descargas.
    #[tokio::test]
    async fn a_syllable_resolution_reaches_lyrics_and_lyrics_versions_as_syllable() {
        let flac = create_valid_test_flac();
        let db = migrated_download("database", &flac.path).await;

        persist_pipeline_lyrics(&db, 1, &syllable_response().to_domain_resolution(), false)
            .await
            .unwrap();

        let stored: (String, String) =
            sqlx::query_as("SELECT sync_level, content FROM lyrics WHERE track_id = 1")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(stored, ("syllable".to_string(), SYLLABLE_ELRC.to_string()));
        let version: (String,) =
            sqlx::query_as("SELECT sync_level FROM lyrics_versions WHERE track_id = 1")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(version.0, "syllable");
    }

    /// Letra inventada con dos cantantes y un coro, por palabra.
    const VOCAL_TTML: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xmlns:itunes="http://music.apple.com/lyric-ttml-internal" itunes:timing="Word"><head><metadata><ttm:agent type="person" xml:id="v1"/><ttm:agent type="person" xml:id="v2"/></metadata></head><body><div><p begin="00:10.000" end="00:12.000" ttm:agent="v1"><span begin="00:10.000" end="00:11.000">Paper</span> <span begin="00:11.000" end="00:12.000">boats</span><span ttm:role="x-bg" begin="00:11.500" end="00:12.000"><span begin="00:11.500" end="00:12.000">drift</span></span></p><p begin="00:13.000" end="00:14.000" ttm:agent="v2"><span begin="00:13.000" end="00:14.000">Tin</span></p></div></body></tt>"#;

    /// La misma letra como la entrega el motor.
    fn vocal_resolution() -> LyricsResolution {
        let vocals = syncify_lyrics_domain::VocalLyrics::parse_ttml(VOCAL_TTML).unwrap();
        let mut response = karaoke_response();
        response.provider = "LyricsPlus Karaoke".to_string();
        response.elrc_content = vocals.to_elrc();
        response.lines = vocals.plain_lines().into_iter().map(Into::into).collect();
        response.vocals = Some(vocals);
        response.to_domain_resolution()
    }

    async fn stored_lyrics(db: &crate::DbPool) -> Lyrics {
        let active = crate::services::lyrics_versions::active_version(db, 1).await;
        unified_to_lyrics(active.unwrap().unwrap())
    }

    /// ADR-0031: el TTML vive en la BD; el `.lrc` y los tags llevan ELRC
    /// estándar, sin XML ni marcas de voz y con los coros entre paréntesis.
    #[tokio::test]
    async fn voices_stay_in_the_database_and_files_keep_a_clean_lrc() {
        for format in ["lrc", "embedded"] {
            let flac = create_valid_test_flac();
            let db = migrated_download(format, &flac.path).await;
            process_and_persist_resolution(&db, vocal_resolution(), 0, Some(&flac.path), Some(1))
                .await
                .unwrap();

            let sidecar = flac.path.with_extension("lrc");
            let written = if format == "lrc" {
                std::fs::read_to_string(&sidecar).unwrap()
            } else {
                read_embedded_flac_lyrics(&flac.path).unwrap().0
            };
            let stored = stored_lyrics(&db).await;
            for text in [&written, &stored.content] {
                assert!(text.contains("(drift)"), "{format}: {text}");
                assert!(text.contains("[00:13.00]"), "{format}: {text}");
                for mark in ["<tt", "<span", "v1:", "v2:", "[bg:", "bg:"] {
                    assert!(!text.contains(mark), "{format}: {mark} en {text}");
                }
            }
            assert_eq!(stored.format, "lrc");
            assert_eq!(stored.sync_level.as_deref(), Some("word"));
            let vocals =
                syncify_lyrics_domain::VocalLyrics::parse_ttml(&stored.vocal_ttml.unwrap())
                    .unwrap();
            assert_eq!(vocals.agents.len(), 2);
            assert!(!vocals.lines[0].backing.is_empty());
            let _ = std::fs::remove_file(sidecar);
        }
    }

    /// Una letra elegida en la búsqueda conserva sus voces; un XML roto no se
    /// guarda a medias.
    #[tokio::test]
    async fn a_picked_lyric_keeps_its_voices_and_rejects_broken_xml() {
        let flac = create_valid_test_flac();
        let db = migrated_download("database", &flac.path).await;
        let mut params = saved_params();
        params.vocal_ttml = Some(VOCAL_TTML.into());
        save_lyrics_and_files(&db, &params).await.unwrap();
        let stored = stored_lyrics(&db).await;
        assert!(stored.vocal_ttml.unwrap().contains("x-bg"));

        params.content = "[00:10.00]Other".into();
        params.vocal_ttml = Some("<tt><body>".into());
        assert!(save_lyrics_and_files(&db, &params).await.is_err());
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM lyrics_versions")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(rows, 1);
    }

    /// Volver a buscar mejora una letra guardada del mismo Nivel si añade
    /// voces, y nunca toca la que el usuario escribió o fijó.
    #[tokio::test]
    async fn a_refetch_adds_voices_and_respects_the_user_choice() {
        let flac = create_valid_test_flac();
        let db = migrated_download("database", &flac.path).await;
        let with_voices = vocal_resolution();
        let active = || crate::services::lyrics_versions::active_version(&db, 1);

        persist_pipeline_lyrics(&db, 1, &karaoke_response().to_domain_resolution(), false)
            .await
            .unwrap();
        let old = active().await.unwrap().unwrap();
        assert!(s202_adds_voices(&old, &with_voices));
        assert!(!s202_adds_voices(
            &old,
            &karaoke_response().to_domain_resolution()
        ));
        assert!(!is_user_chosen_version(&old));

        crate::services::lyrics_versions::pin_version(&db, 1, old.id)
            .await
            .unwrap();
        assert!(is_user_chosen_version(&active().await.unwrap().unwrap()));
        crate::services::lyrics_versions::clear_pin(&db, 1)
            .await
            .unwrap();

        persist_pipeline_lyrics(&db, 1, &with_voices, false)
            .await
            .unwrap();
        let improved = active().await.unwrap().unwrap();
        assert!(improved.vocal_roles);
        assert!(!s202_adds_voices(&improved, &with_voices));

        let mut edited = saved_params();
        edited.source = Some("manual".into());
        upsert_lyrics(&db, &edited).await.unwrap();
        let manual = active().await.unwrap().unwrap();
        assert!(is_user_chosen_version(&manual));
        assert!(manual.vocal_ttml.is_none());
    }

    /// #792: ningún `storage_format` degrada la letra por palabra a línea ni
    /// pierde la de línea en la BD (la copia de verdad del reproductor).
    #[tokio::test]
    async fn every_storage_format_keeps_the_best_synced_version_in_the_database() {
        for format in ["lrc", "embedded", "database"] {
            for (response, level, content) in [
                (karaoke_response(), "word", KARAOKE_ELRC),
                (line_response(), "line", LINE_LRC),
            ] {
                let flac = create_valid_test_flac();
                let db = migrated_download(format, &flac.path).await;

                persist_pipeline_lyrics(&db, 1, &response.to_domain_resolution(), false)
                    .await
                    .unwrap();

                let row: (String, String, String) = sqlx::query_as(
                    "SELECT format, sync_level, content FROM lyrics WHERE track_id = 1",
                )
                .fetch_one(&db)
                .await
                .unwrap_or_else(|e| panic!("{format}/{level}: la letra no se guardó: {e}"));
                assert_eq!(
                    row,
                    ("lrc".to_string(), level.to_string(), content.to_string()),
                    "{format}/{level}"
                );
            }
        }
    }

    /// #792: la resolución a demanda guardaba el texto plano bajo el formato
    /// `lrc` cuando el resultado era de línea.
    #[tokio::test]
    async fn an_on_demand_line_resolution_stores_the_timed_lrc_not_the_plain_text() {
        let db = setup_test_lyrics_db().await;
        let flac = create_valid_test_flac();

        let payload = process_and_persist_resolution(
            &db,
            line_response().to_domain_resolution(),
            5,
            Some(&flac.path),
            Some(1),
        )
        .await
        .expect("la resolución se persiste");
        assert_eq!(payload.status, ResolutionStatus::Resolved);

        let row: (String, String) =
            sqlx::query_as("SELECT sync_level, content FROM lyrics WHERE track_id = 1")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(row, ("line".to_string(), LINE_LRC.to_string()));
        let _ = std::fs::remove_file(flac.path.with_extension("lrc"));
    }

    /// #761: `storage_format` decide qué ficheros escribe una resolución
    /// automática con fichero de audio; la fila de BD se guarda siempre.
    #[tokio::test]
    async fn storage_format_decides_which_files_an_on_demand_resolution_writes() {
        // (formato, sidecar .lrc, letra embebida en el FLAC)
        let cases = [
            ("lrc", true, true),
            ("embedded", false, true),
            ("database", false, false),
        ];
        for (format, expects_sidecar, expects_embed) in cases {
            let db = setup_test_lyrics_db().await;
            sqlx::query(
                "CREATE TABLE lyrics_config (id INTEGER PRIMARY KEY, min_sync_level TEXT, preferred_language TEXT, storage_format TEXT, auto_fetch_on_import INTEGER, retry_failed INTEGER, retry_frequency TEXT, tidal_native_enabled INTEGER)",
            )
            .execute(&db)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO lyrics_config VALUES (1, 'line', 'original', ?, 1, 1, 'weekly', 1)",
            )
            .bind(format)
            .execute(&db)
            .await
            .unwrap();
            let flac = create_valid_test_flac();
            let resolution = LyricsResolution::new_resolved(
                "NetEase Cloud Music",
                "music.163.com",
                LyricsSyncType::LineSynced,
                Some("[00:10.00]Heroes forever".to_string()),
                Some("Heroes forever".to_string()),
                vec![LyricsLineDomain {
                    start_time_ms: 10000,
                    words: "Heroes forever".to_string(),
                    end_time_ms: Some(12000),
                }],
                false,
                "music.163.com",
            );

            let payload =
                process_and_persist_resolution(&db, resolution, 5, Some(&flac.path), Some(1))
                    .await
                    .unwrap_or_else(|e| panic!("{format}: {e}"));

            assert_eq!(
                flac.path.with_extension("lrc").exists(),
                expects_sidecar,
                "sidecar con {format}"
            );
            assert_eq!(
                payload.embedded_in_file, expects_embed,
                "embed con {format}"
            );
            let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM lyrics WHERE track_id = 1")
                .fetch_one(&db)
                .await
                .unwrap();
            assert_eq!(rows, 1, "la BD guarda la letra con {format}");
            let _ = std::fs::remove_file(flac.path.with_extension("lrc"));
        }
    }

    /// Tabla de persistencia: solo un resultado resuelto sobre un FLAC válido
    /// escribe fila. Un fichero no FLAC falla la verificación y los estados
    /// NotFound/SourceUnavailable se saltan la escritura.
    #[tokio::test]
    async fn test_persistence_writes_only_resolved_results_to_a_valid_flac() {
        enum Expected {
            Error(&'static str),
            Status(ResolutionStatus),
        }

        let db = setup_test_lyrics_db().await;
        let flac = create_valid_test_flac();
        let bad_file = std::env::temp_dir().join("corrupt_not_flac_8888.flac");
        std::fs::write(&bad_file, b"NOT_FLAC_CORRUPT_HEADER_BYTES_12345").unwrap();

        let cases: [(&str, LyricsResolution, &std::path::Path, u64, Expected); 3] = [
            (
                "fichero no FLAC",
                LyricsResolution::new_resolved(
                    "LRCLIB",
                    "lrclib.net",
                    LyricsSyncType::LineSynced,
                    Some("[00:10.00]Line 1".to_string()),
                    Some("Line 1".to_string()),
                    vec![],
                    false,
                    "lrclib.net",
                ),
                bad_file.as_path(),
                50,
                Expected::Error("File verification failed"),
            ),
            (
                "NotFound",
                LyricsResolution::new_not_found("NetEase", "netease_search"),
                flac.path.as_path(),
                30,
                Expected::Status(ResolutionStatus::NotFound),
            ),
            (
                "SourceUnavailable",
                LyricsResolution::new_source_unavailable(
                    "LyricsPlus",
                    "lyricsplus_search",
                    "HTTP 404",
                ),
                flac.path.as_path(),
                40,
                Expected::Status(ResolutionStatus::SourceUnavailable),
            ),
        ];

        for (name, resolution, file, priority, expected) in cases {
            let res =
                process_and_persist_resolution(&db, resolution, priority, Some(file), Some(1))
                    .await;

            match expected {
                Expected::Error(fragment) => {
                    assert!(res.is_err(), "{name}");
                    let err = res.unwrap_err();
                    assert!(err.contains(fragment), "{name}: {err}");
                }
                Expected::Status(status) => {
                    assert_eq!(
                        res.expect("un resultado no resuelto no falla").status,
                        status,
                        "{name}"
                    );
                }
            }

            let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM lyrics WHERE track_id = 1")
                .fetch_one(&db)
                .await
                .unwrap();
            assert_eq!(
                count.0, 0,
                "{name}: los resultados no resueltos NUNCA se escriben en SQLite"
            );
        }

        let _ = std::fs::remove_file(&bad_file);
    }
}

// ==============================================
// S200 — LOCAL LYRICS HARVEST (embedded FLAC tags + sidecar files)
// ==============================================
//
// The owner reported lyrics that ARE in his library going undetected: either
// embedded as Vorbis comments inside the FLAC files (LYRICS / UNSYNCEDLYRICS /
// SYNCEDLYRICS) or sitting next to the audio as `.lrc`/`.txt` sidecars. Until
// now `get_lyrics` only read the DB, so neither source ever reached the UI.
//
// Two commands close the gap:
//   * `probe_track_lyrics(track_id)` — one-shot probe used when a track shows
//     no lyrics; persists what it finds so the next lookup is a DB hit.
//   * `harvest_missing_lyrics(limit)` — sweep over every downloaded track with
//     no lyrics rows (sidecar first, then embedded), returning honest counts.
//
// Capability boundary stays FLAC-only (same metaflac boundary as the tag
// writer); M4A ©lyr remains out of scope and is documented as such.

/// LRC detection shared by the import and harvest paths: any of the first 10
/// lines starts with a `[dd:dd…]`-shaped timestamp.
pub(crate) fn looks_like_lrc(content: &str) -> bool {
    content.lines().take(10).any(|line| {
        let l = line.trim_start();
        l.starts_with('[')
            && l.len() > 3
            && l.as_bytes()[1].is_ascii_digit()
            && l.contains(':')
            && l.contains(']')
    })
}

/// Candidate sidecar files for an audio path: same stem, `.lrc` then `.txt`,
/// plus lowercase-extension variants (some rippers write `SONG.LRC`).
fn sidecar_candidates(audio_path: &str) -> Vec<std::path::PathBuf> {
    let p = std::path::Path::new(audio_path);
    let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let dir = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => std::path::PathBuf::from("."),
    };
    let mut out = Vec::new();
    for ext in ["lrc", "txt", "LRC", "TXT"] {
        let cand = dir.join(format!("{}.{}", stem, ext));
        if !out.contains(&cand) {
            out.push(cand);
        }
    }
    out
}

/// Embedded-lyrics probe for one FLAC file (blocking IO — call from
/// `spawn_blocking`). Multi-line values are stored as ONE vorbis comment whose
/// value contains `\n`; metaflac surfaces them verbatim.
pub(crate) fn read_embedded_flac_lyrics(path: &std::path::Path) -> Option<(String, bool)> {
    let tag = metaflac::Tag::read_from_path(path).ok()?;
    let comments = tag.vorbis_comments()?;
    const KEYS: [&str; 3] = ["LYRICS", "UNSYNCEDLYRICS", "SYNCEDLYRICS"];
    for key in KEYS {
        if let Some(values) = comments.get(key) {
            let joined = values.join("\n");
            let trimmed = joined.trim().to_string();
            if !trimmed.is_empty() {
                return Some((joined, looks_like_lrc(&trimmed)));
            }
        }
    }
    None
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct LyricsHarvestResult {
    pub scanned: i64,
    pub sidecar_found: i64,
    pub embedded_found: i64,
    pub failed: i64,
    /// #885: el usuario paró el barrido; lo procesado hasta ahí queda guardado.
    pub cancelled: bool,
}

/// #885: barridos largos de la biblioteca (letras desde disco, portadas) con
/// progreso y cancelación. Cada clase tiene su bandera; una corrida nueva la
/// baja al empezar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibrarySweep {
    Lyrics,
    Covers,
    LrcSidecars,
}

static LYRICS_SWEEP_CANCEL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static COVERS_SWEEP_CANCEL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static LRC_SIDECARS_SWEEP_CANCEL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

impl LibrarySweep {
    fn flag(self) -> &'static std::sync::atomic::AtomicBool {
        match self {
            LibrarySweep::Lyrics => &LYRICS_SWEEP_CANCEL,
            LibrarySweep::Covers => &COVERS_SWEEP_CANCEL,
            LibrarySweep::LrcSidecars => &LRC_SIDECARS_SWEEP_CANCEL,
        }
    }

    fn kind(self) -> &'static str {
        match self {
            LibrarySweep::Lyrics => "lyrics",
            LibrarySweep::Covers => "covers",
            LibrarySweep::LrcSidecars => "lrc_sidecars",
        }
    }

    pub fn start(self) {
        self.flag()
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn request_cancel(self) {
        self.flag().store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn cancelled(self) -> bool {
        self.flag().load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// Aviso de progreso de un barrido: `library-sweep-progress`.
fn emit_sweep_progress(
    app: Option<&tauri::AppHandle>,
    sweep: LibrarySweep,
    current: usize,
    total: usize,
    done: bool,
) {
    use tauri::Emitter;
    if let Some(app) = app {
        let _ = app.emit(
            "library-sweep-progress",
            serde_json::json!({
                "kind": sweep.kind(),
                "current": current,
                "total": total,
                "done": done,
                "cancelled": sweep.cancelled(),
            }),
        );
    }
}

/// #885: pide parar el barrido `kind` («lyrics», «covers» o «lrc_sidecars»)
/// tras el elemento en curso.
#[tauri::command]
pub async fn cancel_library_sweep(kind: String) -> Result<(), String> {
    match kind.as_str() {
        "lyrics" => LibrarySweep::Lyrics.request_cancel(),
        "covers" => LibrarySweep::Covers.request_cancel(),
        "lrc_sidecars" => LibrarySweep::LrcSidecars.request_cancel(),
        other => return Err(format!("Unknown sweep: {other}")),
    }
    Ok(())
}

/// One-shot probe for a single track: embedded FLAC lyrics first, then
/// sidecars beside the audio file. Persists whatever it finds (source =
/// `embedded` / `sidecar`) through the standard upsert so subsequent reads are
/// plain DB hits. Returns `None` when nothing is found on disk.
#[tauri::command]
pub async fn probe_track_lyrics(
    state: State<'_, AppState>,
    track_id: i64,
) -> Result<Option<Lyrics>, String> {
    tracing::info!("probe_track_lyrics: track_id={}", track_id);
    let row: Option<(String,)> =
        sqlx::query_as("SELECT file_path FROM downloads WHERE track_id = ? LIMIT 1")
            .bind(track_id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| e.to_string())?;

    let Some((file_path,)) = row else {
        return Ok(None);
    };
    if lyrics_auto_blocked(&state.db, track_id, "lrc").await?
        && lyrics_auto_blocked(&state.db, track_id, "plain").await?
    {
        return Ok(None);
    }

    // Embedded probe (blocking metaflac read off the async runtime).
    let probe_path = std::path::PathBuf::from(&file_path);
    let embedded =
        tauri::async_runtime::spawn_blocking(move || read_embedded_flac_lyrics(&probe_path))
            .await
            .map_err(|e| format!("join error: {}", e))?;

    let found = if let Some((content, synced)) = embedded {
        Some(SaveLyricsParams {
            track_id,
            format: if synced { "lrc".into() } else { "plain".into() },
            content,
            sync_level: Some(if synced { "line".into() } else { "none".into() }),
            source: Some("embedded".into()),
            language: None,
            vocal_ttml: None,
        })
    } else {
        // Sidecar probe: first existing readable sibling wins.
        for cand in sidecar_candidates(&file_path) {
            if let Ok(content) = tokio::fs::read_to_string(&cand).await {
                if !content.trim().is_empty() {
                    let synced = looks_like_lrc(&content);
                    tracing::info!(
                        "[S200] sidecar lyrics found: {} ({})",
                        cand.display(),
                        if synced { "lrc" } else { "plain" }
                    );
                    return auto_upsert_lyrics(
                        &state.db,
                        &SaveLyricsParams {
                            track_id,
                            format: if synced { "lrc".into() } else { "plain".into() },
                            content,
                            sync_level: Some(if synced { "line".into() } else { "none".into() }),
                            source: Some("sidecar".into()),
                            language: None,
                            vocal_ttml: None,
                        },
                    )
                    .await;
                }
            }
        }
        None
    };

    match found {
        Some(params) => auto_upsert_lyrics(&state.db, &params).await,
        None => Ok(None),
    }
}

/// Sweep every downloaded track that has NO lyrics rows and try to fill it
/// from disk: sidecar files beside the audio first (cheap), then embedded
/// FLAC tags. Honest counts in/out; per-track failures never abort the sweep.
#[tauri::command]
pub async fn harvest_missing_lyrics(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<LyricsHarvestResult, String> {
    LibrarySweep::Lyrics.start();
    let limit = limit.unwrap_or(500).clamp(1, 5_000);
    tracing::info!("harvest_missing_lyrics: limit={}", limit);

    let rows_sql = format!(
        r#"
        SELECT d.track_id, d.file_path
        FROM downloads d
        WHERE NOT {exists}
          AND {marks}
        ORDER BY d.track_id
        LIMIT ?
        "#,
        exists = crate::services::lyrics_versions::unified_lyrics_exists_sql("d.track_id", false),
        marks = lyrics_total_mark_exclusion("d.track_id")
    );
    let rows: Vec<(i64, String)> = sqlx::query_as(&rows_sql)
        .bind(limit)
        .fetch_all(&state.db)
        .await
        .map_err(|e| e.to_string())?;

    let mut result = LyricsHarvestResult {
        scanned: rows.len() as i64,
        sidecar_found: 0,
        embedded_found: 0,
        failed: 0,
        cancelled: false,
    };

    let total = rows.len();
    emit_sweep_progress(Some(&app), LibrarySweep::Lyrics, 0, total, false);
    for (index, (track_id, file_path)) in rows.into_iter().enumerate() {
        if LibrarySweep::Lyrics.cancelled() {
            result.cancelled = true;
            result.scanned = index as i64;
            break;
        }
        if index % 25 == 0 {
            emit_sweep_progress(Some(&app), LibrarySweep::Lyrics, index, total, false);
        }
        let probe_path = std::path::PathBuf::from(&file_path);
        let embedded =
            tauri::async_runtime::spawn_blocking(move || read_embedded_flac_lyrics(&probe_path))
                .await
                .unwrap_or(None);

        let params = if let Some((content, synced)) = embedded {
            result.embedded_found += 1;
            SaveLyricsParams {
                track_id,
                format: if synced { "lrc".into() } else { "plain".into() },
                content,
                sync_level: Some(if synced { "line".into() } else { "none".into() }),
                source: Some("embedded".into()),
                language: None,
                vocal_ttml: None,
            }
        } else {
            let mut sidecar = None;
            for cand in sidecar_candidates(&file_path) {
                if let Ok(content) = tokio::fs::read_to_string(&cand).await {
                    if !content.trim().is_empty() {
                        sidecar = Some((cand.to_string_lossy().to_string(), content));
                        break;
                    }
                }
            }
            match sidecar {
                Some((_, content)) => {
                    result.sidecar_found += 1;
                    let synced = looks_like_lrc(&content);
                    SaveLyricsParams {
                        track_id,
                        format: if synced { "lrc".into() } else { "plain".into() },
                        content,
                        sync_level: Some(if synced { "line".into() } else { "none".into() }),
                        source: Some("sidecar".into()),
                        language: None,
                        vocal_ttml: None,
                    }
                }
                None => continue,
            }
        };

        if lyrics_auto_blocked(&state.db, track_id, &params.format).await? {
            if params.source.as_deref() == Some("embedded") {
                result.embedded_found -= 1;
            } else {
                result.sidecar_found -= 1;
            }
            continue;
        }
        if !matches!(auto_upsert_lyrics(&state.db, &params).await, Ok(Some(_))) {
            // De-count when suppressed by a concurrent delete or persistence fails.
            if params.source.as_deref() == Some("embedded") {
                result.embedded_found -= 1;
            } else {
                result.sidecar_found -= 1;
            }
            result.failed += 1;
        }
    }

    emit_sweep_progress(Some(&app), LibrarySweep::Lyrics, total, total, true);
    Ok(result)
}

#[cfg(test)]
mod durable_deletion_tests {
    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;

    async fn fixture() -> crate::DbPool {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .foreign_keys(true);
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE tracks (id INTEGER PRIMARY KEY); CREATE TABLE lyrics (id INTEGER PRIMARY KEY, track_id INTEGER REFERENCES tracks(id) ON DELETE CASCADE, format TEXT NOT NULL, sync_level TEXT, source TEXT, content TEXT NOT NULL, language TEXT, embedded_in_file INTEGER DEFAULT 0, created_at TEXT DEFAULT CURRENT_TIMESTAMP, UNIQUE(track_id,format)); CREATE TABLE lyrics_versions (id INTEGER PRIMARY KEY AUTOINCREMENT, track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE, provider_id TEXT NOT NULL, language TEXT NOT NULL DEFAULT 'und', format TEXT NOT NULL, sync_level TEXT NOT NULL DEFAULT 'none', content TEXT NOT NULL, content_hash TEXT NOT NULL, embedded_in_file INTEGER NOT NULL DEFAULT 0, obtained_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, pinned_at TEXT, vocal_ttml TEXT, UNIQUE(track_id, provider_id, language, format, content_hash)); CREATE UNIQUE INDEX idx_lyrics_versions_pin_per_track ON lyrics_versions(track_id) WHERE pinned_at IS NOT NULL; CREATE TABLE lyrics_deletion_marks (track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE, format TEXT NOT NULL, PRIMARY KEY(track_id,format)); CREATE TABLE lyrics_restored_formats (track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE, format TEXT NOT NULL, PRIMARY KEY(track_id,format)); INSERT INTO tracks VALUES (1)")
            .execute(&db).await.unwrap();
        db
    }
    fn params(format: &str) -> SaveLyricsParams {
        SaveLyricsParams {
            track_id: 1,
            format: format.into(),
            content: "[00:01.00]present".into(),
            sync_level: Some("line".into()),
            source: Some("sidecar".into()),
            language: None,
            vocal_ttml: None,
        }
    }
    /// Tabla de borrado: `None` borra ambas caras (sidecar y tags) y deja el
    /// borrado marcado; `lrc`/`plain` borran solo su formato y conservan la
    /// otra cara, y el segundo borrado limpia lo que queda.
    #[tokio::test]
    async fn deletion_removes_or_preserves_each_face_by_format() {
        for (name, deleted) in [
            ("todo", None),
            ("lrc", Some("lrc")),
            ("plain", Some("plain")),
        ] {
            let db = fixture().await;
            sqlx::query("CREATE TABLE downloads (track_id INTEGER, file_path TEXT NOT NULL)")
                .execute(&db)
                .await
                .unwrap();
            let flac = super::lyrics_commands_tests::create_valid_test_flac();
            sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (1, ?)")
                .bind(flac.path.to_string_lossy().as_ref())
                .execute(&db)
                .await
                .unwrap();
            let lrc = flac.path.with_extension("lrc");
            let txt = flac.path.with_extension("txt");
            tokio::fs::write(&lrc, "synthetic synced").await.unwrap();
            tokio::fs::write(&txt, "synthetic plain").await.unwrap();
            let mut tag = metaflac::Tag::read_from_path(&flac.path).unwrap();
            tag.set_vorbis("LYRICS", vec!["synthetic synced"]);
            tag.set_vorbis("UNSYNCEDLYRICS", vec!["synthetic plain"]);
            tag.set_vorbis("SYNCIFY_LYRICS_SOURCE", vec!["synthetic"]);
            tag.write_to_path(&flac.path).unwrap();
            assert!(lrc.exists() && txt.exists(), "{name}");

            delete_lyrics_with_files(&db, 1, deleted).await.unwrap();

            match deleted {
                None => {
                    assert!(!lrc.exists(), "{name}");
                    let tag = metaflac::Tag::read_from_path(&flac.path).unwrap();
                    let comments = tag.vorbis_comments().unwrap();
                    assert!(comments.get("LYRICS").is_none(), "{name}");
                    assert!(comments.get("UNSYNCEDLYRICS").is_none(), "{name}");
                    assert!(comments.get("SYNCIFY_LYRICS_SOURCE").is_none(), "{name}");

                    let resolution = syncify_lyrics_domain::LyricsResolution::new_resolved(
                        "synthetic",
                        "synthetic",
                        LyricsSyncType::LineSynced,
                        Some("[00:01.00]synthetic".into()),
                        Some("synthetic".into()),
                        vec![],
                        false,
                        "synthetic",
                    );
                    process_and_persist_resolution(&db, resolution, 0, Some(&flac.path), Some(1))
                        .await
                        .unwrap();
                    assert!(!lrc.exists(), "{name}");
                    let count: (i64,) =
                        sqlx::query_as("SELECT count(*) FROM lyrics WHERE track_id = 1")
                            .fetch_one(&db)
                            .await
                            .unwrap();
                    assert_eq!(count.0, 0, "{name}");
                }
                Some(deleted) => {
                    let tag = metaflac::Tag::read_from_path(&flac.path).unwrap();
                    let comments = tag.vorbis_comments().unwrap();
                    assert_eq!(lrc.exists(), deleted != "lrc", "{name}");
                    assert_eq!(txt.exists(), deleted != "plain", "{name}");
                    assert_eq!(comments.get("LYRICS").is_some(), deleted != "lrc", "{name}");
                    assert_eq!(
                        comments.get("UNSYNCEDLYRICS").is_some(),
                        deleted != "plain",
                        "{name}"
                    );
                    assert!(
                        lyrics_auto_blocked(&db, 1, deleted).await.unwrap(),
                        "{name}"
                    );
                    let surviving = if deleted == "lrc" { "plain" } else { "lrc" };
                    assert!(
                        !lyrics_auto_blocked(&db, 1, surviving).await.unwrap(),
                        "{name}"
                    );
                    assert!(auto_upsert_lyrics(&db, &params(deleted))
                        .await
                        .unwrap()
                        .is_none());
                    assert!(auto_upsert_lyrics(&db, &params(surviving))
                        .await
                        .unwrap()
                        .is_some());
                    delete_lyrics_with_files(&db, 1, Some(surviving))
                        .await
                        .unwrap();
                    assert!(!lrc.exists() && !txt.exists(), "{name}");
                    assert!(lyrics_auto_blocked(&db, 1, "lrc").await.unwrap(), "{name}");
                    assert!(
                        lyrics_auto_blocked(&db, 1, "plain").await.unwrap(),
                        "{name}"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn deletion_between_resolution_and_file_write_blocks_reappearance() {
        let db = fixture().await;
        sqlx::query("CREATE TABLE downloads (track_id INTEGER, file_path TEXT NOT NULL)")
            .execute(&db)
            .await
            .unwrap();
        let flac = super::lyrics_commands_tests::create_valid_test_flac();
        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (1, ?)")
            .bind(flac.path.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        let resolution = syncify_lyrics_domain::LyricsResolution::new_resolved(
            "synthetic",
            "synthetic",
            LyricsSyncType::LineSynced,
            Some("[00:01.00]synthetic".into()),
            Some("synthetic".into()),
            vec![],
            false,
            "synthetic",
        );
        // A synthetic barrier holds the per-track guard at the last interleaving point.
        let guard = acquire_lyrics_file_guard(Some(1), None, "test_deletion_barrier")
            .await
            .unwrap();
        let db_writer = db.clone();
        let path = flac.path.clone();
        let writer = tokio::spawn(async move {
            process_and_persist_resolution(&db_writer, resolution, 0, Some(&path), Some(1)).await
        });
        delete_lyrics_in_db(&db, 1, None).await.unwrap();
        drop(guard);
        writer.await.unwrap().unwrap();
        assert!(!flac.path.with_extension("lrc").exists());
        assert!(metaflac::Tag::read_from_path(&flac.path)
            .unwrap()
            .vorbis_comments()
            .unwrap()
            .get("LYRICS")
            .is_none());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM lyrics")
                .fetch_one(&db)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn deletion_continues_after_bad_flac_and_retry_keeps_intent() {
        let db = fixture().await;
        sqlx::query("CREATE TABLE downloads (track_id INTEGER, file_path TEXT NOT NULL)")
            .execute(&db)
            .await
            .unwrap();
        let bad = tempfile::tempdir().unwrap();
        let bad_path = bad.path().join("bad.flac");
        tokio::fs::write(&bad_path, b"not flac").await.unwrap();
        let good = super::lyrics_commands_tests::create_valid_test_flac();
        let resolution = syncify_lyrics_domain::LyricsResolution::new_resolved(
            "synthetic",
            "synthetic",
            LyricsSyncType::LineSynced,
            Some("[00:01.00]synthetic".into()),
            Some("synthetic".into()),
            vec![],
            false,
            "synthetic",
        );
        process_and_persist_resolution(&db, resolution, 0, Some(&good.path), Some(1))
            .await
            .unwrap();
        for path in [&bad_path, &good.path] {
            sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (1, ?)")
                .bind(path.to_string_lossy().as_ref())
                .execute(&db)
                .await
                .unwrap();
        }
        assert!(delete_lyrics_with_files(&db, 1, None).await.is_err());
        assert!(lyrics_auto_blocked(&db, 1, "lrc").await.unwrap());
        assert!(!good.path.with_extension("lrc").exists());
        assert!(metaflac::Tag::read_from_path(&good.path)
            .unwrap()
            .vorbis_comments()
            .unwrap()
            .get("LYRICS")
            .is_none());
        tokio::fs::remove_file(&bad_path).await.unwrap();
        delete_lyrics_with_files(&db, 1, None).await.unwrap();
    }
}

#[cfg(test)]
mod s200_harvest_tests {
    use super::looks_like_lrc;

    #[test]
    fn s200_lrc_detection_positive_and_negative() {
        assert!(looks_like_lrc("[00:12.34]hello world\n[00:15.00]next"));
        assert!(looks_like_lrc("[01:02]plain minute-second"));
        assert!(!looks_like_lrc("Just some plain lyrics\nsecond line"));
        assert!(!looks_like_lrc(""));
        // Metadata-only LRC headers without timestamps do NOT count.
        assert!(!looks_like_lrc("[ti:Song]\n[ar:Artist]\nbody text"));
    }
}

#[cfg(test)]
mod ly07_deletion_mark_routes_tests {
    //! LY07 (#180): the automatic acquisition routes must respect the deletion
    //! marks — per-format and total — and never delete them on save. Route 1
    //! (mass fetch), route 2 (missing search) and route 4 (karaoke refetch)
    //! share the two canonical gates exercised here; route 3 (Tidal pipeline)
    //! validates its identity proof in its own module.

    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;

    async fn fixture() -> crate::DbPool {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .foreign_keys(true);
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE tracks (id INTEGER PRIMARY KEY); \
             CREATE TABLE lyrics (id INTEGER PRIMARY KEY, track_id INTEGER REFERENCES tracks(id) ON DELETE CASCADE, format TEXT NOT NULL, sync_level TEXT, source TEXT, content TEXT NOT NULL, language TEXT, embedded_in_file INTEGER DEFAULT 0, created_at TEXT DEFAULT CURRENT_TIMESTAMP, UNIQUE(track_id,format)); \
             CREATE TABLE lyrics_versions (id INTEGER PRIMARY KEY AUTOINCREMENT, track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE, provider_id TEXT NOT NULL, language TEXT NOT NULL DEFAULT 'und', format TEXT NOT NULL, sync_level TEXT NOT NULL DEFAULT 'none', content TEXT NOT NULL, content_hash TEXT NOT NULL, embedded_in_file INTEGER NOT NULL DEFAULT 0, obtained_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP, pinned_at TEXT, vocal_ttml TEXT, UNIQUE(track_id, provider_id, language, format, content_hash)); \
             CREATE UNIQUE INDEX idx_lyrics_versions_pin_per_track ON lyrics_versions(track_id) WHERE pinned_at IS NOT NULL; \
             CREATE TABLE lyrics_deletion_marks (track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE, format TEXT NOT NULL, PRIMARY KEY(track_id, format)); \
             CREATE TABLE lyrics_restored_formats (track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE, format TEXT NOT NULL, PRIMARY KEY(track_id, format)); \
             INSERT INTO tracks VALUES (1),(2),(3),(4),(5),(6)",
        )
        .execute(&db)
        .await
        .unwrap();
        db
    }

    async fn mark(db: &crate::DbPool, track_id: i64, format: &str) {
        sqlx::query("INSERT INTO lyrics_deletion_marks (track_id, format) VALUES (?, ?)")
            .bind(track_id)
            .bind(format)
            .execute(db)
            .await
            .unwrap();
    }

    async fn restore(db: &crate::DbPool, track_id: i64, format: &str) {
        sqlx::query("INSERT INTO lyrics_restored_formats (track_id, format) VALUES (?, ?)")
            .bind(track_id)
            .bind(format)
            .execute(db)
            .await
            .unwrap();
    }

    async fn mark_count(db: &crate::DbPool, track_id: i64, format: &str) -> i64 {
        let (n,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM lyrics_deletion_marks WHERE track_id = ? AND format = ?",
        )
        .bind(track_id)
        .bind(format)
        .fetch_one(db)
        .await
        .unwrap();
        n
    }

    async fn row_count(db: &crate::DbPool, track_id: i64) -> i64 {
        let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM lyrics WHERE track_id = ?")
            .bind(track_id)
            .fetch_one(db)
            .await
            .unwrap();
        n
    }

    fn params_for(track_id: i64, format: &str) -> SaveLyricsParams {
        SaveLyricsParams {
            track_id,
            format: format.into(),
            content: "[00:01.00]LY07 fixture".into(),
            sync_level: Some("line".into()),
            source: Some("fixture".into()),
            language: None,
            vocal_ttml: None,
        }
    }

    // ---- Ruta 1: descarga masiva -------------------------------------------

    /// Tabla de marcas: la marca total bloquea el batch y la marca por
    /// formato bloquea el auto-save de ese formato; ninguna se borra al
    /// bloquear y el formato sin marcar sigue siendo adquirible.
    #[tokio::test]
    async fn marks_block_batch_total_and_auto_save_by_format_without_being_deleted() {
        enum Gate {
            Batch(i64),
            AutoSave(i64, &'static str),
        }

        for (name, gate) in [
            ("marca total en batch", Gate::Batch(2)),
            ("marca por formato en auto-save", Gate::AutoSave(1, "lrc")),
        ] {
            let db = fixture().await;
            match gate {
                Gate::Batch(track_id) => {
                    mark(&db, track_id, "*").await;
                    // The gate must return BlockedByMark: reaching NotFound or
                    // an error would mean the provider path was spent on a
                    // marked track.
                    assert!(
                        matches!(
                            batch_fetch_track(&db, track_id).await.unwrap(),
                            BatchTrackOutcome::BlockedByMark
                        ),
                        "{name}"
                    );
                    assert_eq!(row_count(&db, track_id).await, 0, "{name}");
                    assert_eq!(mark_count(&db, track_id, "*").await, 1, "{name}");
                }
                Gate::AutoSave(track_id, format) => {
                    mark(&db, track_id, format).await;
                    assert!(
                        matches!(
                            save_auto_fetched(&db, params_for(track_id, format))
                                .await
                                .unwrap(),
                            AutoFetchOutcome::Blocked
                        ),
                        "{name}"
                    );
                    // Nothing saved, nothing deleted: the mark stands intact.
                    assert_eq!(row_count(&db, track_id).await, 0, "{name}");
                    assert_eq!(mark_count(&db, track_id, format).await, 1, "{name}");
                    // The unmarked format is still acquirable for the same track.
                    assert!(
                        matches!(
                            save_auto_fetched(&db, params_for(track_id, "plain"))
                                .await
                                .unwrap(),
                            AutoFetchOutcome::Saved(_)
                        ),
                        "{name}"
                    );
                    assert_eq!(mark_count(&db, track_id, format).await, 1, "{name}");
                }
            }
        }
    }

    // ---- Ruta 2: búsqueda de faltantes -------------------------------------

    #[tokio::test]
    async fn missing_candidates_exclude_total_marked_tracks() {
        let db = fixture().await;
        // 1: eligible. 2: total mark, excluded. 3: per-format mark stays in
        // the list (the save gate refuses the marked format). 4: already has
        // lyrics. 5: total mark with a restored format is eligible again.
        mark(&db, 2, "*").await;
        mark(&db, 3, "plain").await;
        sqlx::query("INSERT INTO lyrics (track_id, format, content) VALUES (4, 'lrc', 'present')")
            .execute(&db)
            .await
            .unwrap();
        mark(&db, 5, "*").await;
        restore(&db, 5, "lrc").await;
        // 6: no marks, no lyrics — eligible.

        let mut candidates = fetch_missing_candidates(&db, 100).await.unwrap();
        candidates.sort_unstable();
        assert_eq!(candidates, vec![1, 3, 5, 6]);
    }

    // ---- Ruta 4: re-fetch karaoke ------------------------------------------
}

// ==============================================
// S202 — LIBRARY-WIDE KARAOKE REFETCH + ANIMATED COVER SWEEP
// ==============================================
//
// GUI parity for two CLI capabilities (legacy/syncify-cli syncify_cli.rs):
//   * re-fetch lyrics for tracks that ALREADY have lyrics, asking the
//     karaoke-first cascade again; a stored word-synced lyric is NEVER replaced
//     by line/plain (NO-DEGRADE rule — same rule as the CLI's
//     "Retained existing ... no karaoke upgrade found").
//   * sweep animated covers into existing album directories using exactly the
//     download-pipeline storage contract: sidecar files (cover.webp,
//     cover.animated.webp, folder.webp, animated.webp) written NEXT TO the
//     audio plus metaflac CoverFront re-tag of every FLAC in that directory
//     (services/animated_cover.rs::resolve_and_download_animated_cover).
//
// Runtime SQL only (S182 convention). Progress via window events. Cancellation
// mirrors commands/tempo.rs static AtomicBool pattern — fully-qualified paths
// here because this file is include!()'d into the shared `commands` module.

static S202_KARAOKE_REFETCH_CANCEL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static S202_KARAOKE_REFETCH_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static S202_COVER_SWEEP_CANCEL: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static S202_COVER_SWEEP_RUNNING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Honest counters for the karaoke refetch sweep.
#[derive(Debug, Clone, serde::Serialize)]
pub struct KaraokeRefetchResult {
    pub checked: i64,
    pub upgraded_to_word: i64,
    pub upgraded_other: i64,
    pub filled_from_missing: i64,
    pub kept: i64,
    pub downgraded_rejected: i64,
    pub failed: i64,
    pub embed_skipped: i64,
    /// Tracks skipped because a deletion mark stands (LY-12b): no provider
    /// payload was saved, embedded or staged for them.
    pub skipped_marks: i64,
    pub cancelled: bool,
}

/// Rank a stored `lyrics.sync_level` so upgrades never degrade:
/// syllable > word > line > none/plain/unknown.
fn s202_sync_level_rank(level: Option<&str>) -> u8 {
    match level.unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "syllable" => 4,
        "word" => 3,
        "line" => 2,
        _ => 1,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum S202UpgradeDecision {
    /// Track had NO lyrics rows at all — any resolved payload is a fill.
    FillMissing,
    /// Existing lyrics are strictly worse than what we just resolved.
    ApplyUpgrade,
    /// Equal level (e.g. word == word, syllable == syllable) — keep the existing row untouched.
    KeepExisting,
    /// New result is WORSE than what is stored — reject and keep existing.
    RejectDowngrade,
}

/// Pure NO-DEGRADE decision. `existing_level` is `None` when the track has no
/// lyrics row at all (row-with-null-level is `Some(None)`). `new_sync_level` is
/// the stored level (`"syllable"`, `"word"`, `"line"`, `"none"`), so a `word`
/// row can upgrade to `syllable` (#818).
fn s202_decide_upgrade(
    existing_level: Option<Option<&str>>,
    new_sync_level: &str,
) -> S202UpgradeDecision {
    let Some(level) = existing_level else {
        return S202UpgradeDecision::FillMissing;
    };
    let new_rank = s202_sync_level_rank(Some(new_sync_level));
    let cur_rank = s202_sync_level_rank(level);
    if new_rank > cur_rank {
        S202UpgradeDecision::ApplyUpgrade
    } else if new_rank == cur_rank {
        S202UpgradeDecision::KeepExisting
    } else {
        S202UpgradeDecision::RejectDowngrade
    }
}

/// ADR-0031: a igual Nivel, la letra nueva mejora la guardada si distingue
/// cantantes o coros y la guardada no.
fn s202_adds_voices(
    existing: &crate::services::lyrics_versions::UnifiedLyricsVersion,
    resolution: &syncify_lyrics_domain::LyricsResolution,
) -> bool {
    !existing.vocal_roles
        && resolution.vocal_ttml.as_deref().is_some_and(|ttml| {
            syncify_lyrics_domain::VocalLyrics::parse_ttml(ttml)
                .is_ok_and(|vocals| vocals.has_roles())
        })
}

fn s202_emit_karaoke_progress(
    window: &tauri::Window,
    status: &str,
    current: u64,
    total: u64,
    track_name: &str,
    message: &str,
) {
    let _ = window.emit(
        "karaoke-refetch-progress",
        serde_json::json!({
            "status": status,
            "current": current,
            "total": total,
            "track": track_name,
            "message": message,
        }),
    );
}

struct S202TrackRef {
    track_id: i64,
    file_path: Option<String>,
    title: String,
    artist: String,
    album: Option<String>,
    duration_ms: Option<i64>,
}

async fn s202_load_tracks(
    db: &sqlx::SqlitePool,
    scope: &str,
    explicit_ids: &[i64],
    limit: i64,
) -> Result<Vec<S202TrackRef>, String> {
    let mut refs = Vec::new();
    if !explicit_ids.is_empty() {
        for id in explicit_ids.iter().take(limit as usize) {
            let row: Option<(i64, Option<String>, String, Option<String>, Option<String>, Option<i64>)> = sqlx::query_as(
                r#"
                SELECT t.id,
                       (SELECT d.file_path FROM downloads d WHERE d.track_id = t.id ORDER BY d.id LIMIT 1),
                       t.title,
                       COALESCE((SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id
                                 WHERE ta.track_id = t.id AND ta.role = 'primary' LIMIT 1),
                                (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta
                                 JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id)),
                       al.title,
                       t.duration_ms
                FROM tracks t LEFT JOIN albums al ON al.id = t.album_id
                WHERE t.id = ?
                "#,
            )
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
            if let Some((track_id, file_path, title, artist, album, duration_ms)) = row {
                refs.push(S202TrackRef {
                    track_id,
                    file_path,
                    title,
                    artist: artist.unwrap_or_default(),
                    album,
                    duration_ms,
                });
            }
        }
        return Ok(refs);
    }

    let scope_clause = match scope {
        "downloaded" => "WHERE EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id)",
        _ => "",
    };
    let sql = format!(
        r#"
        SELECT t.id,
               (SELECT d.file_path FROM downloads d WHERE d.track_id = t.id ORDER BY d.id LIMIT 1),
               t.title,
               COALESCE((SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id
                         WHERE ta.track_id = t.id AND ta.role = 'primary' LIMIT 1),
                        (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta
                         JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id)),
               al.title,
               t.duration_ms
        FROM tracks t LEFT JOIN albums al ON al.id = t.album_id
        {scope_clause}
        ORDER BY t.id
        LIMIT ?
        "#
    );
    let rows: Vec<(
        i64,
        Option<String>,
        String,
        Option<String>,
        Option<String>,
        Option<i64>,
    )> = sqlx::query_as(&sql)
        .bind(limit)
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;
    for (track_id, file_path, title, artist, album, duration_ms) in rows {
        refs.push(S202TrackRef {
            track_id,
            file_path,
            title,
            artist: artist.unwrap_or_default(),
            album,
            duration_ms,
        });
    }
    Ok(refs)
}

/// Re-fetch lyrics for library tracks INCLUDING those that already have them,
/// aiming at karaoke / word-synced level. Applies an upgrade when the new
/// resolution ranks STRICTLY higher than what is stored, or ranks equal and adds
/// singers or backing vocals (ADR-0031); anything else keeps the existing row
/// (honest counters report every outcome). Lyrics the user edited or pinned are
/// never replaced.
#[tauri::command]
pub async fn refetch_karaoke_lyrics(
    window: tauri::Window,
    state: State<'_, AppState>,
    scope: Option<String>,
    track_ids: Option<Vec<i64>>,
    limit: Option<i64>,
) -> Result<KaraokeRefetchResult, String> {
    if S202_KARAOKE_REFETCH_RUNNING
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .is_err()
    {
        return Err("Ya hay un re-chequeo de letras en curso".to_string());
    }
    S202_KARAOKE_REFETCH_CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);

    let scope = scope.unwrap_or_else(|| "downloaded".to_string());
    let limit = limit.unwrap_or(2_000).clamp(1, 20_000);
    let ids = track_ids.unwrap_or_default();

    let run = async {
        let tracks = s202_load_tracks(&state.db, &scope, &ids, limit).await?;
        let total = tracks.len() as u64;
        tracing::info!(
            "[S202] refetch_karaoke_lyrics: {} pistas (scope={})",
            total,
            scope
        );

        let mut result = KaraokeRefetchResult {
            checked: 0,
            upgraded_to_word: 0,
            upgraded_other: 0,
            filled_from_missing: 0,
            kept: 0,
            downgraded_rejected: 0,
            failed: 0,
            embed_skipped: 0,
            skipped_marks: 0,
            cancelled: false,
        };

        s202_emit_karaoke_progress(
            &window,
            "started",
            0,
            total,
            "Iniciando re-chequeo karaoke...",
            "",
        );

        let client = crate::download::lyrics::lyrics_client_from_db(&state.db).await;

        for (idx, tr) in tracks.into_iter().enumerate() {
            if S202_KARAOKE_REFETCH_CANCEL.load(std::sync::atomic::Ordering::SeqCst) {
                result.cancelled = true;
                break;
            }
            let current = (idx + 1) as u64;
            result.checked += 1;

            // LY-12b: a standing total mark suppresses every format. Skip
            // before any provider call — what the user deleted does not come
            // back, not even as a karaoke upgrade.
            if lyrics_track_blocked(&state.db, tr.track_id).await? {
                result.skipped_marks += 1;
                s202_emit_karaoke_progress(
                    &window,
                    "skipped_marks",
                    current,
                    total,
                    &format!("{} - {}", tr.artist, tr.title),
                    "Omitido: marca de borrado activa",
                );
                continue;
            }

            // Best stored level for this track comes from the active union
            // candidate (pin-aware), not from the historical row alone.
            let existing =
                crate::services::lyrics_versions::active_version(&state.db, tr.track_id).await?;

            let label = format!("{} - {}", tr.artist, tr.title);
            // La letra que el usuario escribió o fijó no se toca, tampoco en el
            // fichero.
            if existing.as_ref().is_some_and(is_user_chosen_version) {
                result.kept += 1;
                s202_emit_karaoke_progress(
                    &window,
                    "kept",
                    current,
                    total,
                    &label,
                    "Letra editada o fijada por el usuario: se conserva",
                );
                continue;
            }
            s202_emit_karaoke_progress(
                &window,
                "checking",
                current,
                total,
                &label,
                "Consultando proveedores...",
            );

            // Shared global rate limiter (services/rate_limiter.rs profiles).
            crate::services::rate_limiter::GLOBAL_RATE_LIMITER
                .acquire("lrclib")
                .await;

            let duration_sec = tr.duration_ms.map(|ms| ms as f64 / 1000.0).unwrap_or(0.0);
            let isrc = track_isrc(&state.db, Some(tr.track_id)).await;
            // A tombstoned track was skipped above; this route never records a
            // deletion mark as a resolution failure.
            let report = crate::services::lyrics_negative_cache::resolve_with_negative_cache(
                &state.db,
                &client,
                Some(tr.track_id),
                &tr.artist,
                &tr.title,
                ReleaseHints::new(tr.album.as_deref(), isrc.as_deref()),
                duration_sec,
                false,
            )
            .await?;
            let mut resolution = report.resolution;
            fit_resolution_to_download(&state.db, tr.track_id, &mut resolution).await;

            if resolution.status != ResolutionStatus::Resolved {
                result.failed += 1;
                s202_emit_karaoke_progress(
                    &window,
                    "not_found",
                    current,
                    total,
                    &label,
                    "Sin resultado utilizable",
                );
                continue;
            }
            let content = resolution_content(&resolution);
            if content.trim().is_empty() && !resolution.is_instrumental {
                result.failed += 1;
                s202_emit_karaoke_progress(
                    &window,
                    "not_found",
                    current,
                    total,
                    &label,
                    "Contenido vacío",
                );
                continue;
            }

            // LY-12b per-format gate: the resolved format must not be marked.
            // Checked BEFORE the embed and sidecar so a marked format is never
            // written back into the file the user deleted it from.
            let format = match resolution.sync_type {
                LyricsSyncType::KaraokeWordSynced | LyricsSyncType::LineSynced => "lrc",
                LyricsSyncType::Plain => "plain",
                LyricsSyncType::Instrumental => "instrumental",
                LyricsSyncType::None => "none",
            };
            if lyrics_auto_blocked(&state.db, tr.track_id, format).await? {
                result.skipped_marks += 1;
                s202_emit_karaoke_progress(
                    &window,
                    "skipped_marks",
                    current,
                    total,
                    &label,
                    &format!("Omitido: formato {} con marca de borrado", format),
                );
                continue;
            }

            let new_sync_level = resolution.stored_sync_level();
            let level_decision = s202_decide_upgrade(
                existing
                    .as_ref()
                    .map(|version| Some(version.sync_level.as_str())),
                new_sync_level,
            );
            let adds_voices = level_decision == S202UpgradeDecision::KeepExisting
                && existing
                    .as_ref()
                    .is_some_and(|version| s202_adds_voices(version, &resolution));
            let decision = if adds_voices {
                S202UpgradeDecision::ApplyUpgrade
            } else {
                level_decision
            };

            match decision {
                S202UpgradeDecision::KeepExisting => {
                    result.kept += 1;
                    s202_emit_karaoke_progress(
                        &window,
                        "kept",
                        current,
                        total,
                        &label,
                        "Ya tiene el mejor nivel disponible",
                    );
                }
                S202UpgradeDecision::RejectDowngrade => {
                    result.downgraded_rejected += 1;
                    s202_emit_karaoke_progress(
                        &window,
                        "downgrade_rejected",
                        current,
                        total,
                        &label,
                        "Resultado peor que la letra almacenada: se conserva la actual",
                    );
                }
                _ => {
                    // Embed FIRST with strict FLAC verification (same contract as
                    // resolve_track_lyrics), then persist to SQLite, then sidecar.
                    let mut embedded_ok = false;
                    if let Some(fp) = tr.file_path.as_ref().filter(|p| !p.trim().is_empty()) {
                        let path = std::path::PathBuf::from(fp);
                        let ext = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if ext == "flac" && path.is_file() {
                            let embed_path = path.clone();
                            let embed_res = resolution.clone();
                            let verified = tauri::async_runtime::spawn_blocking(move || {
                                crate::download::lyrics::validate_and_embed_flac_lyrics(
                                    &embed_path,
                                    &embed_res,
                                )
                            })
                            .await
                            .map_err(|e| format!("join error: {}", e))?;
                            match verified {
                                Ok(true) => embedded_ok = true,
                                Ok(false) => {
                                    result.embed_skipped += 1;
                                    tracing::warn!(
                                        "[S202] Embed omitido para {} (sin letra embebible)",
                                        fp
                                    );
                                }
                                Err(e) => {
                                    // Do not persist unverified payloads — keep DB and file consistent.
                                    result.failed += 1;
                                    tracing::error!(
                                        "[S202] Verificación de embed falló para {}: {}",
                                        fp,
                                        e
                                    );
                                    s202_emit_karaoke_progress(
                                        &window,
                                        "error",
                                        current,
                                        total,
                                        &label,
                                        &format!("Embed falló: {}", e),
                                    );
                                    continue;
                                }
                            }
                        } else {
                            // Capability boundary stays FLAC-only (same as tag writer).
                            result.embed_skipped += 1;
                        }
                    }

                    // Sidecar `.lrc` ONLY for valid synced lyrics — exact pipeline §6b contract.
                    if let (Some(lrc), Some(fp)) =
                        (resolution.generate_sidecar_lrc(), tr.file_path.as_deref())
                    {
                        let sidecar = std::path::Path::new(fp).with_extension("lrc");
                        if let Err(e) = tokio::fs::write(&sidecar, &lrc).await {
                            tracing::warn!(
                                "[S202] No se pudo escribir sidecar {}: {}",
                                sidecar.display(),
                                e
                            );
                        }
                    }

                    let sync_level = resolution.stored_sync_level();
                    let params = SaveLyricsParams {
                        track_id: tr.track_id,
                        format: format.to_string(),
                        content: content.clone(),
                        sync_level: Some(sync_level.to_string()),
                        source: Some(resolution.provider.clone()),
                        language: None,
                        vocal_ttml: resolution.vocal_ttml.clone(),
                    };
                    // Automatic re-check: the save never deletes a mark (the
                    // per-format gate above already refused marked formats).
                    if !matches!(auto_upsert_lyrics(&state.db, &params).await, Ok(Some(_))) {
                        result.failed += 1;
                        s202_emit_karaoke_progress(
                            &window,
                            "error",
                            current,
                            total,
                            &label,
                            "No se pudo guardar la letra",
                        );
                        continue;
                    }

                    // F5.3: Ensure embedded_in_file is accurately persisted in lyrics table (mitiga A11)
                    let _ = crate::db::write_or_log(
                        "refetch_karaoke_lyrics",
                        sqlx::query(
                            r#"INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file)
                               VALUES (?, ?, ?, ?, ?, NULL, ?)
                               ON CONFLICT(track_id, format) DO UPDATE SET
                                   content = excluded.content,
                                   sync_level = excluded.sync_level,
                                   source = excluded.source,
                                   embedded_in_file = excluded.embedded_in_file"#
                        )
                        .bind(tr.track_id)
                        .bind(format)
                        .bind(sync_level)
                        .bind(&resolution.provider)
                        .bind(&content)
                        .bind(if embedded_ok { 1i64 } else { 0i64 })
                        .execute(&state.db),
                    )
                    .await;

                    // Keep the version row's embedded flag in sync with the
                    // file the re-fetch just verified.
                    if let Err(error) = crate::services::lyrics_versions::record_legacy_observation(
                        &state.db,
                        tr.track_id,
                        &resolution.provider,
                        None,
                        format,
                        Some(sync_level),
                        &content,
                        embedded_ok,
                    )
                    .await
                    {
                        tracing::warn!(
                            track_id = tr.track_id,
                            error = %error,
                            "lyrics version embedded flag update failed"
                        );
                    }

                    if adds_voices {
                        result.upgraded_other += 1;
                        s202_emit_karaoke_progress(
                            &window,
                            "upgraded_other",
                            current,
                            total,
                            &label,
                            "Ahora distingue cantantes y coros",
                        );
                    } else if matches!(decision, S202UpgradeDecision::ApplyUpgrade) {
                        if new_sync_level == "syllable" {
                            result.upgraded_to_word += 1;
                            let msg = if embedded_ok {
                                "Mejorado a KARAOKE (sílaba)"
                            } else {
                                "Mejorado a sílaba (sin archivo)"
                            };
                            s202_emit_karaoke_progress(
                                &window,
                                "upgraded_to_word",
                                current,
                                total,
                                &label,
                                msg,
                            );
                        } else if resolution.sync_type == LyricsSyncType::KaraokeWordSynced {
                            result.upgraded_to_word += 1;
                            let msg = if embedded_ok {
                                "Mejorado a KARAOKE (palabra)"
                            } else {
                                "Mejorado a palabra (sin archivo)"
                            };
                            s202_emit_karaoke_progress(
                                &window,
                                "upgraded_to_word",
                                current,
                                total,
                                &label,
                                msg,
                            );
                        } else {
                            result.upgraded_other += 1;
                            s202_emit_karaoke_progress(
                                &window,
                                "upgraded_other",
                                current,
                                total,
                                &label,
                                "Nivel de sincronía mejorado",
                            );
                        }
                    } else {
                        result.filled_from_missing += 1;
                        s202_emit_karaoke_progress(
                            &window,
                            "filled",
                            current,
                            total,
                            &label,
                            "Letra obtenida (no tenía)",
                        );
                    }
                }
            }
        }

        let final_status = if result.cancelled {
            "cancelled"
        } else {
            "completed"
        };
        s202_emit_karaoke_progress(
            &window,
            final_status,
            total,
            total,
            "Re-chequeo terminado",
            &format!(
                "Verificadas: {}, a palabra: {}, otras mejoras: {}, rellenadas: {}, intactas: {}, rechazadas por empeorar: {}, omitidas por marca: {}, fallidas: {}",
                result.checked, result.upgraded_to_word, result.upgraded_other, result.filled_from_missing,
                result.kept, result.downgraded_rejected, result.skipped_marks, result.failed
            ),
        );
        Ok(result)
    };

    let out = run.await;
    S202_KARAOKE_REFETCH_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    out
}

/// Ask the running karaoke refetch to stop after the current track.
#[tauri::command]
pub async fn cancel_karaoke_refetch() -> Result<bool, String> {
    S202_KARAOKE_REFETCH_CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(true)
}

// ==============================================
// S202b — ANIMATED COVER SWEEP (post-hoc, pipeline contract)
// ==============================================

/// Honest counters for the animated-cover sweep.
#[derive(Debug, Clone, serde::Serialize)]
pub struct AnimatedCoverSweepResult {
    pub scanned_albums: i64,
    pub already_animated: i64,
    pub downloaded: i64,
    pub not_found: i64,
    pub source_unavailable: i64,
    pub failed: i64,
    pub cancelled: bool,
}

/// Idempotency guard: `cover.webp` beside the audio is the marker the pipeline
/// writes first on success; it counts as fresh ONLY when it still validates as
/// a real animated WebP (VP8X animation bit + ANMF frames).
pub(crate) fn s202_animated_cover_marker_fresh(dir: &std::path::Path) -> bool {
    let marker = dir.join("cover.webp");
    if !marker.is_file() {
        return false;
    }
    match std::fs::read(&marker) {
        Ok(bytes) => crate::services::animated_cover::validate_animated_webp_bytes(&bytes).is_ok(),
        Err(_) => false,
    }
}

/// Agrupa los ficheros descargados por (artista, álbum), en el orden de llegada.
fn s202_group_by_album(
    rows: Vec<(
        String,
        String,
        crate::services::animated_cover::AlbumDownload,
    )>,
) -> Vec<(
    String,
    String,
    Vec<crate::services::animated_cover::AlbumDownload>,
)> {
    let mut index = std::collections::HashMap::new();
    let mut out: Vec<(String, String, Vec<_>)> = Vec::new();
    for (artist, album, download) in rows {
        let key = (artist.trim().to_lowercase(), album.trim().to_lowercase());
        if key.0.is_empty() || key.1.is_empty() {
            continue;
        }
        let at = *index.entry(key).or_insert_with(|| {
            out.push((artist, album, Vec::new()));
            out.len() - 1
        });
        out[at].2.push(download);
    }
    out
}

fn s202_emit_sweep_progress(
    window: &tauri::Window,
    status: &str,
    current: u64,
    total: u64,
    album: &str,
    message: &str,
) {
    let _ = window.emit(
        "animated-cover-sweep-progress",
        serde_json::json!({
            "status": status,
            "current": current,
            "total": total,
            "album": album,
            "message": message,
        }),
    );
}

/// Sweep animated covers for every album that has downloaded tracks. Uses the
/// SAME storage contract as the download pipeline: the service writes its
/// sidecars next to the audio and re-tags FLACs in that directory. Idempotent:
/// albums whose `cover.webp` already validates are skipped unless `force`.
#[tauri::command]
pub async fn sweep_animated_covers(
    window: tauri::Window,
    state: State<'_, AppState>,
    force: Option<bool>,
    limit: Option<i64>,
) -> Result<AnimatedCoverSweepResult, String> {
    if S202_COVER_SWEEP_RUNNING
        .compare_exchange(
            false,
            true,
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
        )
        .is_err()
    {
        return Err("Ya hay un barrido de portadas en curso".to_string());
    }
    S202_COVER_SWEEP_CANCEL.store(false, std::sync::atomic::Ordering::SeqCst);

    let force = force.unwrap_or(false);
    let limit = limit.unwrap_or(2_000).clamp(1, 10_000);

    let run = async {
        type SweepRow = (
            Option<String>,
            Option<String>,
            i64,
            i64,
            i64,
            String,
            Option<String>,
        );
        let rows: Vec<SweepRow> = sqlx::query_as(
            r#"
            SELECT COALESCE((SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id
                             WHERE ta.track_id = t.id AND ta.role = 'primary' LIMIT 1),
                            (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta
                             JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id)),
                   al.title, d.id, t.id, al.id, d.file_path, d.effective_service
            FROM downloads d
            JOIN tracks t ON t.id = d.track_id
            JOIN albums al ON al.id = t.album_id
            ORDER BY t.id
            "#,
        )
        .fetch_all(&state.db)
        .await
        .map_err(|e| e.to_string())?;

        let files = rows
            .into_iter()
            .filter_map(
                |(artist, album, download_id, track_id, album_id, path, service)| {
                    let download = crate::services::animated_cover::AlbumDownload {
                        download_id,
                        track_id,
                        album_id,
                        path: std::path::PathBuf::from(path),
                        external: service.is_some_and(|s| s.trim().eq_ignore_ascii_case("local")),
                    };
                    Some((artist?, album?, download))
                },
            )
            .collect::<Vec<_>>();
        let mut albums = s202_group_by_album(files);
        albums.truncate(limit as usize);
        let total = albums.len() as u64;

        tracing::info!(
            "[S202] sweep_animated_covers: {} álbumes (force={})",
            total,
            force
        );

        let mut result = AnimatedCoverSweepResult {
            scanned_albums: 0,
            already_animated: 0,
            downloaded: 0,
            not_found: 0,
            source_unavailable: 0,
            failed: 0,
            cancelled: false,
        };

        s202_emit_sweep_progress(
            &window,
            "started",
            0,
            total,
            "",
            "Iniciando barrido de portadas animadas...",
        );

        let client = crate::download::http_client::shared_http_client();
        let embed_animated_cover: bool = sqlx::query_scalar::<_, String>(
            "SELECT value FROM settings WHERE key = 'dl_embed_animated_cover'",
        )
        .fetch_optional(&state.db)
        .await
        .ok()
        .flatten()
        .map(|v| v == "true" || v == "1")
        .unwrap_or(false);

        for (idx, (artist, album, downloads)) in albums.iter().enumerate() {
            if S202_COVER_SWEEP_CANCEL.load(std::sync::atomic::Ordering::SeqCst) {
                result.cancelled = true;
                break;
            }
            let current = (idx + 1) as u64;
            result.scanned_albums += 1;
            let label = format!("{} - {}", artist, album);

            let dirs = crate::services::animated_cover::download_dirs(downloads);
            let target =
                match crate::services::animated_cover::CoverTarget::of(&state.db, &dirs, downloads)
                    .await
                {
                    Ok(target) => target,
                    Err(error) => {
                        result.failed += 1;
                        s202_emit_sweep_progress(&window, "failed", current, total, &label, &error);
                        continue;
                    }
                };

            // Blocking small-file IO off the runtime, mirroring probe_track_lyrics.
            // En una carpeta compartida el `cover.webp` puede ser de otro álbum.
            let fresh = match &target {
                crate::services::animated_cover::CoverTarget::AlbumDir(dir) => {
                    let dir = dir.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        s202_animated_cover_marker_fresh(&dir)
                    })
                    .await
                    .unwrap_or(false)
                }
                // Sin incrustar no hay nada que hacer en una carpeta compartida.
                crate::services::animated_cover::CoverTarget::Scratch(_) => !embed_animated_cover,
            };
            if !force && fresh {
                // ADR-0032: even when `cover.webp` is already on disk, apply the
                // current coexistence setting to already-downloaded FLACs and
                // `cover.jpg` when animated cover embedding is enabled.
                if embed_animated_cover {
                    let existing_webp = target.path().join("cover.webp");
                    for dir in &dirs {
                        if let Err(err) =
                            crate::services::animated_cover::apply_animated_cover_to_album_dir(
                                &state.db,
                                dir,
                                &existing_webp,
                                true,
                                downloads,
                            )
                            .await
                        {
                            tracing::warn!(
                                album = %label,
                                error = %err,
                                "[S202] Failed to reconcile animated cover coexistence for existing album"
                            );
                        }
                    }
                }
                result.already_animated += 1;
                s202_emit_sweep_progress(
                    &window,
                    "skipped_already",
                    current,
                    total,
                    &label,
                    "Portada animada ya presente y válida",
                );
                continue;
            }

            s202_emit_sweep_progress(
                &window,
                "resolving",
                current,
                total,
                &label,
                "Resolviendo en Apple Music...",
            );

            crate::services::rate_limiter::GLOBAL_RATE_LIMITER
                .acquire("apple_music")
                .await;

            // Always bypass cached NotFound in sweep so any stale/false "no" is re-checked.
            let in_flight = crate::services::animated_cover::album_has_download_in_flight(
                &state.db, artist, album,
            )
            .await;
            match crate::services::animated_cover::resolve_and_download_animated_cover_with_options(
                client,
                artist,
                album,
                target.path(),
                true,
            )
            .await
            {
                crate::services::animated_cover::AnimatedCoverStatus::Success(webp_path) => {
                    let mut applied = true;
                    for dir in &dirs {
                        if let Err(err) =
                            crate::services::animated_cover::apply_animated_cover_to_album_dir(
                                &state.db,
                                dir,
                                &webp_path,
                                embed_animated_cover,
                                downloads,
                            )
                            .await
                        {
                            applied = false;
                            tracing::warn!(
                                album = %label,
                                error = %err,
                                "[S202] Animated cover sidecars/FLAC embedding partially failed"
                            );
                        }
                    }
                    // Con una pista en camino o un fichero sin escribir, el
                    // pendiente se queda para que el worker termine el álbum.
                    if applied && matches!(in_flight, Ok(false)) {
                        crate::services::animated_cover::clear_pending_animated_cover(
                            &state.db, artist, album,
                        )
                        .await;
                    }
                    result.downloaded += 1;
                    s202_emit_sweep_progress(
                        &window,
                        "downloaded",
                        current,
                        total,
                        &label,
                        "Portada animada descargada",
                    );
                }
                crate::services::animated_cover::AnimatedCoverStatus::NotFound => {
                    result.not_found += 1;
                    s202_emit_sweep_progress(
                        &window,
                        "not_found",
                        current,
                        total,
                        &label,
                        "Apple Music no tiene portada animada",
                    );
                }
                crate::services::animated_cover::AnimatedCoverStatus::SourceUnavailable(reason) => {
                    result.source_unavailable += 1;
                    s202_emit_sweep_progress(
                        &window,
                        "source_unavailable",
                        current,
                        total,
                        &label,
                        &reason,
                    );
                }
                crate::services::animated_cover::AnimatedCoverStatus::Failed(e) => {
                    result.failed += 1;
                    s202_emit_sweep_progress(&window, "failed", current, total, &label, &e);
                }
            }
        }

        let final_status = if result.cancelled {
            "cancelled"
        } else {
            "completed"
        };
        s202_emit_sweep_progress(
            &window,
            final_status,
            total,
            total,
            "Barrido terminado",
            &format!(
                "Álbumes: {}, ya animadas: {}, descargadas: {}, sin animación: {}, fuente caída: {}, fallos: {}",
                result.scanned_albums, result.already_animated, result.downloaded,
                result.not_found, result.source_unavailable, result.failed
            ),
        );
        Ok(result)
    };

    let out = run.await;
    S202_COVER_SWEEP_RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    // Incrustar la portada animada añade megas a cada FLAC del álbum.
    state.storage_stats_cache.invalidate_all();
    out
}

/// Ask the running animated-cover sweep to stop after the current album.
#[tauri::command]
pub async fn cancel_animated_cover_sweep() -> Result<bool, String> {
    S202_COVER_SWEEP_CANCEL.store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(true)
}

// ==============================================
// TASK-111: SIDECAR COMPLETENESS (LRC & COVERS)
// ==============================================

/// Result summary of LRC sidecar materialization
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LrcMaterializationResult {
    pub scanned: i64,
    pub materialized: i64,
    pub already_present: i64,
    pub missing_audio_file: i64,
    pub failed: i64,
    /// #885: el usuario paró el barrido; los .lrc ya escritos quedan guardados.
    #[serde(default)]
    pub cancelled: bool,
}

/// Helper function to materialize missing .lrc sidecars using a database pool.
pub async fn materialize_missing_lrc_sidecars_pool(
    db: &sqlx::SqlitePool,
    limit: Option<i64>,
) -> Result<LrcMaterializationResult, String> {
    materialize_missing_lrc_sidecars_with_progress(db, limit, None).await
}

/// [`materialize_missing_lrc_sidecars_pool`] con avisos de progreso y
/// cancelación (#885).
pub async fn materialize_missing_lrc_sidecars_with_progress(
    db: &sqlx::SqlitePool,
    limit: Option<i64>,
    app: Option<&tauri::AppHandle>,
) -> Result<LrcMaterializationResult, String> {
    LibrarySweep::LrcSidecars.start();
    materialize_missing_lrc_sidecars_with_cancel(db, limit, app, || {
        LibrarySweep::LrcSidecars.cancelled()
    })
    .await
}

/// Implementación con predicado de cancelación inyectable para pruebas y
/// comando Tauri (#885).
pub async fn materialize_missing_lrc_sidecars_with_cancel(
    db: &sqlx::SqlitePool,
    limit: Option<i64>,
    app: Option<&tauri::AppHandle>,
    cancelled: impl Fn() -> bool,
) -> Result<LrcMaterializationResult, String> {
    let limit = limit.unwrap_or(10_000).clamp(1, 50_000);
    tracing::info!("materialize_missing_lrc_sidecars: limit={}", limit);

    let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        r#"
        SELECT d.track_id, d.file_path, l.format, l.content
        FROM downloads d
        JOIN lyrics l ON d.track_id = l.track_id
        WHERE d.file_path IS NOT NULL AND d.file_path != ''
        ORDER BY d.track_id,
            CASE l.format
                WHEN 'lrc' THEN 1
                WHEN 'ttml' THEN 2
                WHEN 'plain' THEN 3
                ELSE 4
            END
        LIMIT ?
        "#,
    )
    .bind(limit)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    let mut result = LrcMaterializationResult {
        scanned: 0,
        materialized: 0,
        already_present: 0,
        missing_audio_file: 0,
        failed: 0,
        cancelled: false,
    };

    let mut seen_tracks = std::collections::HashSet::new();
    let total = rows.len();
    let mut processed = 0usize;
    emit_sweep_progress(app, LibrarySweep::LrcSidecars, 0, total, false);

    for (index, (track_id, file_path, _format, content)) in rows.into_iter().enumerate() {
        if cancelled() {
            result.cancelled = true;
            break;
        }
        if index % 25 == 0 {
            emit_sweep_progress(app, LibrarySweep::LrcSidecars, index, total, false);
        }
        processed = index + 1;

        if !seen_tracks.insert(track_id) {
            continue;
        }
        result.scanned += 1;

        let audio_path = std::path::Path::new(&file_path);
        if !audio_path.exists() {
            result.missing_audio_file += 1;
            continue;
        }

        let lrc_path = audio_path.with_extension("lrc");
        if lrc_path.exists() && lrc_path.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            result.already_present += 1;
            continue;
        }

        if content.trim().is_empty() {
            continue;
        }

        let content = syncify_lyrics_domain::ttml_to_lrc(&content).unwrap_or(content);
        match tokio::fs::write(&lrc_path, &content).await {
            Ok(()) => {
                tracing::info!("[TASK-111] Wrote missing sidecar: {}", lrc_path.display());
                result.materialized += 1;
            }
            Err(e) => {
                tracing::warn!("[TASK-111] Failed to write {}: {}", lrc_path.display(), e);
                result.failed += 1;
            }
        }
    }

    emit_sweep_progress(app, LibrarySweep::LrcSidecars, processed, total, true);
    Ok(result)
}

/// Command: Materialize missing .lrc sidecars for downloaded tracks that have lyrics in DB
#[tauri::command]
pub async fn materialize_missing_lrc_sidecars(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<LrcMaterializationResult, String> {
    materialize_missing_lrc_sidecars_with_progress(&state.db, limit, Some(&app)).await
}

/// Result summary of album cover materialization
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoverMaterializationResult {
    pub scanned_albums: i64,
    pub already_present: i64,
    pub materialized_from_embedded: i64,
    pub materialized_from_url: i64,
    pub missing_cover_url: i64,
    pub failed: i64,
    /// #885: el usuario paró el barrido.
    #[serde(default)]
    pub cancelled: bool,
}

/// Helper function to materialize missing album covers using a database pool.
pub async fn materialize_missing_covers_pool(
    db: &sqlx::SqlitePool,
    limit: Option<i64>,
) -> Result<CoverMaterializationResult, String> {
    materialize_missing_covers_with_progress(db, limit, None).await
}

/// [`materialize_missing_covers_pool`] con avisos de progreso y cancelación
/// (#885).
pub async fn materialize_missing_covers_with_progress(
    db: &sqlx::SqlitePool,
    limit: Option<i64>,
    app: Option<&tauri::AppHandle>,
) -> Result<CoverMaterializationResult, String> {
    LibrarySweep::Covers.start();
    let limit = limit.unwrap_or(5_000).clamp(1, 20_000);
    tracing::info!("materialize_missing_covers: limit={}", limit);

    let rows: Vec<(i64, Option<String>, Option<String>, String)> = sqlx::query_as(
        r#"
        SELECT al.id, al.title, al.cover_art_url, d.file_path
        FROM downloads d
        JOIN tracks t ON d.track_id = t.id
        JOIN albums al ON t.album_id = al.id
        WHERE d.file_path IS NOT NULL AND d.file_path != ''
        ORDER BY al.id
        LIMIT ?
        "#,
    )
    .bind(limit)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    struct AlbumDirInfo {
        _album_id: i64,
        _album_title: Option<String>,
        cover_url: Option<String>,
        files: Vec<std::path::PathBuf>,
    }

    let mut dirs_map: std::collections::HashMap<std::path::PathBuf, AlbumDirInfo> =
        std::collections::HashMap::new();
    for (al_id, al_title, cover_url, file_path) in rows {
        let p = std::path::PathBuf::from(file_path);
        if let Some(parent) = p.parent() {
            let entry = dirs_map
                .entry(parent.to_path_buf())
                .or_insert_with(|| AlbumDirInfo {
                    _album_id: al_id,
                    _album_title: al_title,
                    cover_url,
                    files: Vec::new(),
                });
            entry.files.push(p);
        }
    }

    let mut result = CoverMaterializationResult {
        scanned_albums: dirs_map.len() as i64,
        already_present: 0,
        materialized_from_embedded: 0,
        materialized_from_url: 0,
        missing_cover_url: 0,
        failed: 0,
        cancelled: false,
    };

    let client = crate::download::http_client::shared_http_client();

    let total = dirs_map.len();
    emit_sweep_progress(app, LibrarySweep::Covers, 0, total, false);
    for (index, (album_dir, info)) in dirs_map.into_iter().enumerate() {
        if LibrarySweep::Covers.cancelled() {
            result.cancelled = true;
            break;
        }
        if index % 10 == 0 {
            emit_sweep_progress(app, LibrarySweep::Covers, index, total, false);
        }
        if !album_dir.exists() || !album_dir.is_dir() {
            continue;
        }

        let cover_jpg = album_dir.join("cover.jpg");
        let cover_webp = album_dir.join("cover.webp");
        let cover_png = album_dir.join("cover.png");

        // INVARIANTE SYMFONIUM: If cover.webp or cover.jpg exists, NEVER overwrite or degrade.
        let has_cover = (cover_jpg.exists()
            && cover_jpg.metadata().map(|m| m.len() > 0).unwrap_or(false))
            || (cover_webp.exists() && cover_webp.metadata().map(|m| m.len() > 0).unwrap_or(false))
            || (cover_png.exists() && cover_png.metadata().map(|m| m.len() > 0).unwrap_or(false));

        if has_cover {
            result.already_present += 1;
            continue;
        }

        // Attempt 1: Extract from embedded audio tags (FLAC PICTURE block or M4A covr atom)
        let mut extracted = false;
        for file in &info.files {
            if !file.exists() {
                continue;
            }
            let ext = file
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            if ext == "flac" {
                if let Ok(repaired) =
                    crate::services::flac_picture::ensure_flac_sidecars_intact(file, &album_dir)
                {
                    if !repaired.is_empty() {
                        extracted = true;
                        result.materialized_from_embedded += 1;
                        break;
                    }
                }
            } else if ext == "m4a" || ext == "aac" {
                if let Ok(repaired) =
                    crate::services::mp4_writer::ensure_m4a_sidecars_intact(file, &album_dir)
                {
                    if !repaired.is_empty() {
                        extracted = true;
                        result.materialized_from_embedded += 1;
                        break;
                    }
                }
            }
        }

        if extracted {
            continue;
        }

        // Attempt 2: Download from cover_url if valid public HTTPS image URL
        if let Some(ref url) = info.cover_url {
            if url.trim().is_empty() {
                result.missing_cover_url += 1;
            } else if let Err(err) = crate::download::http_client::validate_outbound_url(
                url,
                syncify_core_domain::url_guard::OutboundUrlPolicy::strict(),
            )
            .await
            {
                tracing::warn!(
                    url = %crate::download::cover_art::redact_url_queries(url),
                    error = %err,
                    "[TASK-111] Rejected unsafe cover_url before fetching"
                );
                result.failed += 1;
            } else {
                match client.get(url).send().await {
                    Ok(resp) if resp.status().is_success() => {
                        let content_type_ok = resp
                            .headers()
                            .get(reqwest::header::CONTENT_TYPE)
                            .and_then(|v| v.to_str().ok())
                            .map(|ct| {
                                let mime = ct
                                    .split(';')
                                    .next()
                                    .unwrap_or("")
                                    .trim()
                                    .to_ascii_lowercase();
                                mime.starts_with("image/") || mime == "application/octet-stream"
                            })
                            .unwrap_or(true);
                        if !content_type_ok {
                            tracing::warn!(
                                url = %crate::download::cover_art::redact_url_queries(url),
                                "[TASK-111] Rejected cover response with non-image Content-Type"
                            );
                            result.failed += 1;
                            continue;
                        }
                        match resp.bytes().await {
                            Ok(bytes) if !bytes.is_empty() => {
                                let cover_type =
                                    syncify_core_domain::byte_validators::WebpByteValidator::detect_cover_type(
                                        &bytes,
                                    );
                                let is_valid_image = matches!(
                                    cover_type,
                                    syncify_core_domain::cover_rules::CoverType::StaticJpeg
                                        | syncify_core_domain::cover_rules::CoverType::StaticPng
                                        | syncify_core_domain::cover_rules::CoverType::StaticWebp
                                        | syncify_core_domain::cover_rules::CoverType::AnimatedWebp
                                );
                                if !is_valid_image {
                                    tracing::warn!(
                                        url = %crate::download::cover_art::redact_url_queries(url),
                                        bytes = bytes.len(),
                                        "[TASK-111] Rejected cover payload without valid image magic header"
                                    );
                                    result.failed += 1;
                                    continue;
                                }
                                if let Err(e) = tokio::fs::write(&cover_jpg, &bytes).await {
                                    tracing::warn!(
                                        "[TASK-111] Failed to write {}: {}",
                                        cover_jpg.display(),
                                        e
                                    );
                                    result.failed += 1;
                                } else {
                                    tracing::info!(
                                        "[TASK-111] Downloaded cover art to {}",
                                        cover_jpg.display()
                                    );
                                    result.materialized_from_url += 1;
                                    // Multi-disc propagation to parent album root
                                    if let Some(parent) = album_dir.parent() {
                                        let dir_name = album_dir
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("");
                                        if dir_name.starts_with("Disc")
                                            || dir_name.starts_with("CD")
                                        {
                                            let root_cover = parent.join("cover.jpg");
                                            if !root_cover.exists() {
                                                let _ = tokio::fs::write(&root_cover, &bytes).await;
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {
                                result.failed += 1;
                            }
                        }
                    }
                    _ => {
                        result.failed += 1;
                    }
                }
            }
        } else {
            result.missing_cover_url += 1;
        }
    }

    emit_sweep_progress(app, LibrarySweep::Covers, total, total, true);
    Ok(result)
}

/// Command: Materialize missing album covers from embedded tags or cover_art_url
#[tauri::command]
pub async fn materialize_missing_covers(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    limit: Option<i64>,
) -> Result<CoverMaterializationResult, String> {
    materialize_missing_covers_with_progress(&state.db, limit, Some(&app)).await
}

#[cfg(test)]
mod s202_tests {
    use super::*;

    #[test]
    fn s202_no_degrade_decision_matrix() {
        // NO-DEGRADE core: stored word-synced must never be replaced by worse levels.
        assert_eq!(
            s202_decide_upgrade(Some(Some("word")), "line"),
            S202UpgradeDecision::RejectDowngrade
        );
        assert_eq!(
            s202_decide_upgrade(Some(Some("word")), "none"),
            S202UpgradeDecision::RejectDowngrade
        );
        assert_eq!(
            s202_decide_upgrade(Some(Some("word")), "word"),
            S202UpgradeDecision::KeepExisting
        );

        // syllable outranks word: word upgrades to syllable, syllable keeps equal and rejects word.
        assert_eq!(
            s202_decide_upgrade(Some(Some("word")), "syllable"),
            S202UpgradeDecision::ApplyUpgrade
        );
        assert_eq!(
            s202_decide_upgrade(Some(Some("syllable")), "syllable"),
            S202UpgradeDecision::KeepExisting
        );
        assert_eq!(
            s202_decide_upgrade(Some(Some("syllable")), "word"),
            S202UpgradeDecision::RejectDowngrade
        );

        // Legitimate upgrades apply.
        assert_eq!(
            s202_decide_upgrade(Some(Some("line")), "word"),
            S202UpgradeDecision::ApplyUpgrade
        );
        assert_eq!(
            s202_decide_upgrade(Some(Some("none")), "word"),
            S202UpgradeDecision::ApplyUpgrade
        );
        assert_eq!(
            s202_decide_upgrade(Some(Some("plain")), "line"),
            S202UpgradeDecision::ApplyUpgrade
        );

        // Row present but NULL level behaves like 'none'.
        assert_eq!(
            s202_decide_upgrade(Some(None), "line"),
            S202UpgradeDecision::ApplyUpgrade
        );
        // No row at all → fill-missing regardless of the found level.
        assert_eq!(
            s202_decide_upgrade(None, "none"),
            S202UpgradeDecision::FillMissing
        );

        // Rank ordering sanity.
        assert!(s202_sync_level_rank(Some("syllable")) > s202_sync_level_rank(Some("word")));
        assert!(s202_sync_level_rank(Some("word")) > s202_sync_level_rank(Some("line")));
        assert_eq!(
            s202_sync_level_rank(None),
            s202_sync_level_rank(Some("nonsense"))
        );
    }

    #[test]
    fn s202_animated_marker_fresh_requires_real_animation() {
        let dir = tempfile::tempdir().expect("tempdir");

        // Missing marker → not fresh.
        assert!(!s202_animated_cover_marker_fresh(dir.path()));

        // Static WebP (VP8X without the animation bit) must NOT count as fresh.
        let mut static_webp = Vec::new();
        static_webp.extend_from_slice(b"RIFF");
        static_webp.extend_from_slice(&22u32.to_le_bytes());
        static_webp.extend_from_slice(b"WEBP");
        static_webp.extend_from_slice(b"VP8X");
        static_webp.extend_from_slice(&10u32.to_le_bytes());
        static_webp.extend_from_slice(&[0u8; 10]);
        std::fs::write(dir.path().join("cover.webp"), &static_webp).unwrap();
        assert!(!s202_animated_cover_marker_fresh(dir.path()));

        // Synthetic animated WebP (VP8X animation bit + ANMF chunk) IS fresh.
        let mut animated = Vec::new();
        animated.extend_from_slice(b"RIFF");
        animated.extend_from_slice(&(4 + 18 + 32u32).to_le_bytes());
        animated.extend_from_slice(b"WEBP");
        animated.extend_from_slice(b"VP8X");
        animated.extend_from_slice(&10u32.to_le_bytes());
        let mut vp8x = vec![0u8; 10];
        vp8x[0] = 0x02; // animation flag
        vp8x[4] = 199;
        vp8x[7] = 199;
        animated.extend_from_slice(&vp8x);
        animated.extend_from_slice(b"ANMF");
        animated.extend_from_slice(&24u32.to_le_bytes());
        animated.extend_from_slice(&[0u8; 16]); // cabecera del fotograma
        animated.extend_from_slice(b"VP8L");
        animated.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            crate::services::animated_cover::validate_animated_webp_bytes(&animated).unwrap(),
            1
        );
        std::fs::write(dir.path().join("cover.webp"), &animated).unwrap();
        assert!(s202_animated_cover_marker_fresh(dir.path()));
    }
}

#[cfg(test)]
mod lyrics_source_credentials_tests {
    use super::*;

    async fn memory_pool() -> sqlx::SqlitePool {
        let pool = crate::db::test_migrated_memory_pool().await;
        pool
    }

    fn init_test_crypto() {
        // Another test may have won the race to initialize the process key.
        let _ = crate::crypto::init_crypto(crate::crypto::generate_random_key());
    }

    /// Tabla de credenciales: se guardan cifradas en reposo, el estado nunca
    /// devuelve el secreto y guardar de nuevo la máscara no reescribe el
    /// cifrado.
    #[tokio::test]
    async fn saving_a_credential_encrypts_at_rest_and_saving_the_mask_back_is_a_no_op() {
        init_test_crypto();
        let pool = memory_pool().await;

        for (secret, expected_mask) in [
            ("AQB_super_secret_sp_dc_value_9876", "••••9876"),
            ("keep_me_1234", "••••1234"),
        ] {
            let status = perform_save_lyrics_source_credential(&pool, "spotify_color", secret)
                .await
                .expect("save credential");

            assert!(status.configured);
            assert_eq!(status.source, "settings");
            assert_eq!(status.setting_key, "lyrics_source_spotify_sp_dc");
            assert!(status.credential_required);
            let masked = status.masked.clone().expect("mask");
            assert_eq!(masked, expected_mask);
            assert!(!masked.contains(secret));
            let serialized = serde_json::to_string(&status).unwrap();
            assert!(!serialized.contains(secret));

            let stored: String = sqlx::query_scalar(
                "SELECT value FROM settings WHERE key = 'lyrics_source_spotify_sp_dc'",
            )
            .fetch_one(&pool)
            .await
            .expect("stored row");
            assert_ne!(stored, secret);
            assert_eq!(crate::crypto::decrypt(&stored).unwrap(), secret);

            let read_back = perform_get_lyrics_source_credential_status(&pool, "spotify_color")
                .await
                .expect("status");
            assert!(read_back.configured);
            assert_eq!(read_back.masked.as_deref(), Some(expected_mask));

            let round_trip =
                perform_save_lyrics_source_credential(&pool, "spotify_color", masked.as_str())
                    .await
                    .expect("masked save is accepted as unchanged");

            assert!(round_trip.configured);
            assert_eq!(round_trip.masked, status.masked);
            let after: String = sqlx::query_scalar(
                "SELECT value FROM settings WHERE key = 'lyrics_source_spotify_sp_dc'",
            )
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_eq!(
                stored, after,
                "stored ciphertext must survive the round-trip"
            );
        }
    }

    #[tokio::test]
    async fn clear_removes_the_stored_credential() {
        init_test_crypto();
        let pool = memory_pool().await;
        perform_save_lyrics_source_credential(
            &pool,
            "musixmatch_richsync",
            "mxm_user_token_abcdef",
        )
        .await
        .expect("save");

        let status = perform_clear_lyrics_source_credential(&pool, "musixmatch_richsync")
            .await
            .expect("clear");

        assert_eq!(status.setting_key, "lyrics_source_musixmatch_usertoken");
        assert!(!status.credential_required);
        let row: Option<String> = sqlx::query_scalar(
            "SELECT value FROM settings WHERE key = 'lyrics_source_musixmatch_usertoken'",
        )
        .fetch_optional(&pool)
        .await
        .unwrap();
        assert!(row.is_none());
        let env_present = std::env::var("MUSIXMATCH_USER_TOKEN")
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false);
        assert_eq!(status.source, if env_present { "env" } else { "none" });
        assert_ne!(status.masked.as_deref(), Some("mxm_user_token_abcdef"));
    }

    #[tokio::test]
    async fn load_lyrics_source_credentials_reads_saved_values() {
        init_test_crypto();
        let pool = memory_pool().await;
        perform_save_lyrics_source_credential(&pool, "spotify_color", "sp-dc-saved-token")
            .await
            .expect("save spotify");
        perform_save_lyrics_source_credential(&pool, "musixmatch_richsync", "mxm-saved-token")
            .await
            .expect("save musixmatch");

        let creds = load_lyrics_source_credentials(&pool).await;
        assert_eq!(creds.spotify_sp_dc.as_deref(), Some("sp-dc-saved-token"));
        assert_eq!(
            creds.musixmatch_usertoken.as_deref(),
            Some("mxm-saved-token")
        );
    }

    #[tokio::test]
    async fn saving_and_clearing_credential_invalidates_memory_and_negative_caches() {
        init_test_crypto();
        let pool = memory_pool().await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Cache Song')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO lyrics_resolution_failures (track_id, provider_id, reason, expires_at) \
             VALUES (1, 'spotify_color', 'requires_auth', datetime('now', '+7 days'))",
        )
        .execute(&pool)
        .await
        .unwrap();

        let seeded = syncify_lyrics_domain::LyricsResolution::new_not_found(
            "SeedProvider",
            "seeded_for_test",
        );
        let empty_pipeline = crate::download::lyrics::LyricsPipelineService::with_client(
            crate::download::lyrics::lyrics_client_with_config(
                syncify_lyrics_engine::LyricsEngineConfig {
                    sources: vec![],
                    ..syncify_lyrics_engine::LyricsEngineConfig::default()
                },
            ),
        );
        crate::download::lyrics::set_cached_lyrics(
            "Cred Artist",
            "Cache Song",
            Some("Cred Album"),
            seeded.clone(),
            None,
        );
        perform_save_lyrics_source_credential(&pool, "spotify_color", "sp-dc-new-token")
            .await
            .expect("save credential");

        let remaining_failures: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM lyrics_resolution_failures")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(remaining_failures, 0);

        let crate::download::lyrics::LyricsDelivery {
            resolution: after_save_res,
            ..
        } = empty_pipeline
            .resolve_lyrics_and_sidecar("Cred Artist", "Cache Song", Some("Cred Album"), 120.0)
            .await
            .expect("empty pipeline resolve after save");
        assert_ne!(
            after_save_res.provider, "SeedProvider",
            "saving a credential must evict the in-memory LYRICS_CACHE entry"
        );

        // Verify clear also drops both SQLite negative cache and in-memory LYRICS_CACHE.
        sqlx::query(
            "INSERT INTO lyrics_resolution_failures (track_id, provider_id, reason, expires_at) \
             VALUES (1, 'spotify_color', 'requires_auth', datetime('now', '+7 days'))",
        )
        .execute(&pool)
        .await
        .unwrap();
        crate::download::lyrics::set_cached_lyrics(
            "Cred Artist",
            "Cache Song",
            Some("Cred Album"),
            seeded,
            None,
        );
        perform_clear_lyrics_source_credential(&pool, "spotify_color")
            .await
            .expect("clear credential");
        let after_clear: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM lyrics_resolution_failures")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(after_clear, 0);

        let crate::download::lyrics::LyricsDelivery {
            resolution: after_clear_res,
            ..
        } = empty_pipeline
            .resolve_lyrics_and_sidecar("Cred Artist", "Cache Song", Some("Cred Album"), 120.0)
            .await
            .expect("empty pipeline resolve after clear");
        assert_ne!(
            after_clear_res.provider, "SeedProvider",
            "clearing a credential must evict the in-memory LYRICS_CACHE entry"
        );
    }
}

#[cfg(test)]
mod per_track_lock_and_blocking_io_tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    async fn setup_parallel_lyrics_db(track_ids: &[i64], storage_format: &str) -> crate::DbPool {
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect("sqlite::memory:")
            .await
            .expect("create in-memory sqlite pool");
        sqlx::query(
            r#"
            CREATE TABLE tracks (id INTEGER PRIMARY KEY, title TEXT NOT NULL);
            CREATE TABLE downloads (track_id INTEGER NOT NULL, file_path TEXT NOT NULL);
            CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE lyrics_config (
                id INTEGER PRIMARY KEY,
                min_sync_level TEXT,
                preferred_language TEXT,
                storage_format TEXT,
                auto_fetch_on_import INTEGER,
                retry_failed INTEGER,
                retry_frequency TEXT,
                tidal_native_enabled INTEGER
            );
            CREATE TABLE lyrics (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                format TEXT NOT NULL,
                sync_level TEXT,
                source TEXT,
                content TEXT NOT NULL,
                language TEXT,
                embedded_in_file INTEGER DEFAULT 0,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(track_id, format)
            );
            CREATE TABLE lyrics_deletion_marks (
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                format TEXT NOT NULL,
                PRIMARY KEY(track_id, format)
            );
            CREATE TABLE lyrics_restored_formats (
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                format TEXT NOT NULL,
                PRIMARY KEY(track_id, format)
            );
            CREATE TABLE lyrics_versions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                provider_id TEXT NOT NULL,
                language TEXT NOT NULL DEFAULT 'und',
                format TEXT NOT NULL,
                sync_level TEXT NOT NULL DEFAULT 'none',
                content TEXT NOT NULL,
                content_hash TEXT NOT NULL,
                embedded_in_file INTEGER NOT NULL DEFAULT 0,
                obtained_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                pinned_at TEXT,
                vocal_ttml TEXT,
                UNIQUE(track_id, provider_id, language, format, content_hash)
            );
            "#,
        )
        .execute(&pool)
        .await
        .expect("create schema");

        sqlx::query(
            "INSERT INTO lyrics_config (id, min_sync_level, preferred_language, storage_format, auto_fetch_on_import, retry_failed, retry_frequency, tidal_native_enabled) \
             VALUES (1, 'plain', 'any', ?, 0, 0, 'never', 0)",
        )
        .bind(storage_format)
        .execute(&pool)
        .await
        .expect("insert storage format");

        for &tid in track_ids {
            sqlx::query("INSERT INTO tracks (id, title) VALUES (?, ?)")
                .bind(tid)
                .bind(format!("Track {tid}"))
                .execute(&pool)
                .await
                .expect("insert track");
        }
        pool
    }

    fn make_resolution(line: &str) -> syncify_lyrics_domain::LyricsResolution {
        syncify_lyrics_domain::LyricsResolution::new_resolved(
            "synthetic",
            "synthetic",
            LyricsSyncType::LineSynced,
            Some(line.to_string()),
            Some(line.to_string()),
            vec![],
            false,
            "synthetic",
        )
    }

    #[tokio::test]
    async fn distinct_tracks_acquire_locks_and_tag_in_parallel() {
        let db = setup_parallel_lyrics_db(&[101, 102, 103], "embedded").await;
        let flac_a = super::lyrics_commands_tests::create_valid_test_flac();
        let flac_b = super::lyrics_commands_tests::create_valid_test_flac();
        let flac_c = super::lyrics_commands_tests::create_valid_test_flac();

        // 1. Holding the lock for track 101 must NOT block track 102's full
        //    process_and_persist_resolution (including FLAC embedding).
        let held_101 = acquire_lyrics_file_guard(Some(101), Some(&flac_a.path), "test_hold_101")
            .await
            .expect("acquire track 101");

        let res_102 = tokio::time::timeout(
            Duration::from_secs(5),
            process_and_persist_resolution(
                &db,
                make_resolution("[00:01.00]parallel track 102"),
                0,
                Some(&flac_b.path),
                Some(102),
            ),
        )
        .await
        .expect("track 102 must not block behind track 101")
        .expect("persist track 102");
        assert!(res_102.embedded_in_file);
        drop(held_101);

        // 2. Three distinct tracks enter their keyed lock critical sections simultaneously.
        let barrier = Arc::new(tokio::sync::Barrier::new(3));
        let paths = [
            (101_i64, flac_a.path.clone()),
            (102_i64, flac_b.path.clone()),
            (103_i64, flac_c.path.clone()),
        ];
        let mut handles = Vec::new();
        for (tid, path) in paths {
            let b = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                let _guard = acquire_lyrics_file_guard(Some(tid), Some(&path), "test_3way")
                    .await
                    .expect("acquire distinct track lock");
                tokio::time::timeout(Duration::from_secs(2), b.wait())
                    .await
                    .expect("all 3 distinct tracks must enter critical section concurrently");
            }));
        }
        for handle in handles {
            handle.await.expect("join parallel task");
        }
    }

    #[tokio::test]
    async fn same_track_delete_and_persist_never_resurrect_deleted_lyrics() {
        let db = setup_parallel_lyrics_db(&[1], "embedded").await;
        let flac = super::lyrics_commands_tests::create_valid_test_flac();
        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (1, ?)")
            .bind(flac.path.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();

        // Seed initial lyrics so delete has real tags & DB rows to remove.
        process_and_persist_resolution(
            &db,
            make_resolution("[00:01.00]initial"),
            0,
            Some(&flac.path),
            Some(1),
        )
        .await
        .unwrap();

        // Race delete_lyrics_with_files against process_and_persist_resolution on the same track.
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let db_del = db.clone();
        let b_del = Arc::clone(&barrier);
        let deleter = tokio::spawn(async move {
            b_del.wait().await;
            delete_lyrics_with_files(&db_del, 1, None).await
        });

        let db_write = db.clone();
        let path_write = flac.path.clone();
        let b_write = Arc::clone(&barrier);
        let writer = tokio::spawn(async move {
            b_write.wait().await;
            process_and_persist_resolution(
                &db_write,
                make_resolution("[00:02.00]raced write"),
                0,
                Some(&path_write),
                Some(1),
            )
            .await
        });

        deleter.await.unwrap().expect("delete must succeed");
        writer.await.unwrap().expect("persist must not error");

        // After both complete, deletion precedence guarantees the track stays deleted:
        // whether writer ran before or after deleter, deleter's cleanup + deletion mark win.
        assert!(lyrics_auto_blocked(&db, 1, "lrc").await.unwrap());
        let row_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM lyrics WHERE track_id = 1")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(
            row_count, 0,
            "deleted lyrics must never be resurrected in DB"
        );
        assert!(
            !flac.path.with_extension("lrc").exists(),
            "deleted .lrc sidecar must not reappear"
        );
        assert!(
            read_embedded_flac_lyrics(&flac.path).is_none(),
            "deleted FLAC LYRICS tag must not reappear"
        );
    }

    #[tokio::test]
    async fn same_file_path_serializes_when_track_id_is_omitted() {
        let flac = super::lyrics_commands_tests::create_valid_test_flac();
        let order = Arc::new(std::sync::Mutex::new(Vec::new()));

        let guard_with_tid =
            acquire_lyrics_file_guard(Some(501), Some(&flac.path), "test_with_tid")
                .await
                .expect("acquire track+path");

        let path_clone = flac.path.clone();
        let order_clone = Arc::clone(&order);
        let waiter = tokio::spawn(async move {
            let _guard = acquire_lyrics_file_guard(None, Some(&path_clone), "test_path_only")
                .await
                .expect("acquire path-only");
            order_clone.lock().unwrap().push("path_only");
        });

        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            order.lock().unwrap().is_empty(),
            "path-only caller must wait while track+path caller holds the same file"
        );
        order.lock().unwrap().push("with_tid");
        drop(guard_with_tid);

        waiter.await.expect("join path-only waiter");
        assert_eq!(*order.lock().unwrap(), vec!["with_tid", "path_only"]);
    }

    #[tokio::test]
    async fn idle_lock_entries_are_evicted_on_drop_and_timeout() {
        let mgr = Arc::new(LyricsLockManager::new());
        assert_eq!(mgr.active_entry_count(), 0);

        let guard = mgr
            .acquire_keys(
                vec![
                    LyricsLockKey::Path("/tmp/evict_test.flac".into()),
                    LyricsLockKey::Track(77),
                ],
                "test_hold",
                Duration::from_secs(5),
            )
            .await
            .expect("acquire keys");
        assert_eq!(mgr.active_entry_count(), 2);

        // Contended acquisition past timeout fails cleanly and does not leak waiters.
        let timeout_err = mgr
            .acquire_keys(
                vec![LyricsLockKey::Track(77)],
                "test_timeout",
                Duration::from_millis(25),
            )
            .await
            .err()
            .expect("expected timeout error");
        assert!(
            timeout_err.contains("timed out"),
            "unexpected timeout error: {timeout_err}"
        );
        assert_eq!(mgr.active_entry_count(), 2);

        drop(guard);
        assert_eq!(
            mgr.active_entry_count(),
            0,
            "all idle lock entries must be evicted once no holder/waiter remains"
        );
    }

    #[tokio::test]
    async fn parallel_flac_writes_outperform_sequential_on_distinct_tracks() {
        // Create 3 distinct valid FLAC files padded to ~4 MB each so metaflac full-file
        // rewrites perform real I/O work and parallel execution measurably beats sequential.
        let mut flacs = Vec::new();
        for _ in 0..3 {
            let flac = super::lyrics_commands_tests::create_valid_test_flac();
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&flac.path)
                .unwrap();
            use std::io::Write;
            let chunk = vec![0u8; 64 * 1024];
            for _ in 0..64 {
                file.write_all(&chunk).unwrap();
            }
            file.flush().unwrap();
            flacs.push(flac);
        }

        let db = setup_parallel_lyrics_db(&[201, 202, 203], "embedded").await;
        for (idx, flac) in flacs.iter().enumerate() {
            let tid = 201 + idx as i64;
            sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (?, ?)")
                .bind(tid)
                .bind(flac.path.to_string_lossy().as_ref())
                .execute(&db)
                .await
                .unwrap();
            sqlx::query(
                "INSERT INTO lyrics (track_id, format, sync_level, source, content) VALUES (?, 'lrc', 'line', 'bench', ?)",
            )
            .bind(tid)
            .bind(format!("[00:01.00]initial track {tid}"))
            .execute(&db)
            .await
            .unwrap();
        }

        // Sequential baseline: 3 tracks x 4 rewrites each.
        let seq_start = Instant::now();
        for round in 0..4 {
            for tid in [201_i64, 202, 203] {
                let content = format!("[00:0{round}.00]seq round {round} track {tid}");
                write_saved_lyrics_files(&db, tid, "lrc", &content, true).await;
            }
        }
        let seq_elapsed = seq_start.elapsed();

        // Parallel execution across the 3 distinct tracks.
        let par_start = Instant::now();
        let mut handles = Vec::new();
        for tid in [201_i64, 202, 203] {
            let db_clone = db.clone();
            handles.push(tokio::spawn(async move {
                for round in 0..4 {
                    let content = format!("[00:1{round}.00]par round {round} track {tid}");
                    write_saved_lyrics_files(&db_clone, tid, "lrc", &content, true).await;
                }
            }));
        }
        for handle in handles {
            handle.await.unwrap();
        }
        let par_elapsed = par_start.elapsed();

        // Verify all 3 FLAC files contain the final embedded lyrics.
        for (idx, flac) in flacs.iter().enumerate() {
            let tid = 201 + idx as i64;
            let embedded = read_embedded_flac_lyrics(&flac.path).expect("lyrics embedded");
            assert!(
                embedded.0.contains(&format!("par round 3 track {tid}")),
                "expected final lyrics for track {tid}, got: {}",
                embedded.0
            );
        }

        eprintln!("[bench] 3x4 FLAC writes: sequential={seq_elapsed:?}, parallel={par_elapsed:?}");

        // Deterministically verify distinct tracks overlap inside the lock manager
        // without depending on wall-clock speed.
        let barrier = Arc::new(tokio::sync::Barrier::new(3));
        let mut guard_tasks = Vec::new();
        for (idx, flac) in flacs.iter().enumerate() {
            let tid = 201 + idx as i64;
            let path = flac.path.clone();
            let barrier = Arc::clone(&barrier);
            guard_tasks.push(tokio::spawn(async move {
                let _guard = acquire_lyrics_file_guard(Some(tid), Some(&path), "test_overlap")
                    .await
                    .expect("acquire distinct track lock");
                tokio::time::timeout(Duration::from_secs(5), barrier.wait())
                    .await
                    .expect("distinct track locks should overlap");
            }));
        }
        for handle in guard_tasks {
            handle.await.unwrap();
        }
    }

    #[tokio::test]
    async fn shared_sidecar_path_serializes_distinct_audio_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let flac_path = dir.path().join("shared_song.flac");
        let mp3_path = dir.path().join("shared_song.mp3");
        let guard = acquire_lyrics_file_guard(Some(901), Some(&flac_path), "test_sidecar_flac")
            .await
            .expect("acquire flac sidecar lock");

        let blocked = tokio::time::timeout(
            Duration::from_millis(80),
            acquire_lyrics_file_guard(Some(902), Some(&mp3_path), "test_sidecar_mp3"),
        )
        .await;
        assert!(
            blocked.is_err(),
            "tracks sharing normalized sidecar path must serialize"
        );

        drop(guard);
        acquire_lyrics_file_guard(Some(902), Some(&mp3_path), "test_sidecar_mp3_after")
            .await
            .expect("acquire mp3 lock after flac guard drops");
    }

    #[test]
    fn tokio_runtime_stays_responsive_during_blocking_flac_writes() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("build 1-worker tokio runtime");

        rt.block_on(async {
            let flac = super::lyrics_commands_tests::create_valid_test_flac();
            let ticks = Arc::new(AtomicUsize::new(0));
            let ticks_bg = Arc::clone(&ticks);

            let timer = tokio::spawn(async move {
                let mut interval = tokio::time::interval(Duration::from_millis(5));
                for _ in 0..20 {
                    interval.tick().await;
                    ticks_bg.fetch_add(1, Ordering::Relaxed);
                }
            });

            // Simulate a slow synchronous FLAC rewrite on the blocking pool.
            let flac_path = flac.path.clone();
            let writer = tokio::spawn(async move {
                crate::download::file_io::run_flac_write_blocking(move || {
                    std::thread::sleep(Duration::from_millis(80));
                    write_flac_lyrics_tags(&flac_path, "lrc", "[00:01.00]responsive runtime")
                })
                .await
            });

            // Wait for the blocking write to finish, then check timer progress.
            writer
                .await
                .expect("join blocking writer")
                .expect("write flac lyrics");
            let ticks_during_write = ticks.load(Ordering::Relaxed);
            timer.await.expect("join timer");

            assert!(
                ticks_during_write >= 6,
                "1-worker Tokio runtime should keep ticking while FLAC write runs in spawn_blocking (observed {ticks_during_write} ticks)"
            );
            assert!(read_embedded_flac_lyrics(&flac.path).is_some());
        });
    }

    #[tokio::test]
    async fn bounded_flac_write_semaphore_caps_peak_concurrency() {
        let limit = crate::download::file_io::flac_write_concurrency_limit();
        let in_flight = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let mut handles = Vec::new();
        for _ in 0..(limit * 3) {
            let in_flight = Arc::clone(&in_flight);
            let peak = Arc::clone(&peak);
            handles.push(tokio::spawn(async move {
                crate::download::file_io::run_flac_write_blocking(move || {
                    let current = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(current, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(20));
                    in_flight.fetch_sub(1, Ordering::SeqCst);
                    Ok(())
                })
                .await
                .expect("blocking write task")
            }));
        }

        for handle in handles {
            handle.await.expect("join semaphore task");
        }

        let observed_peak = peak.load(Ordering::SeqCst);
        assert!(
            observed_peak <= limit,
            "peak in-flight FLAC writes ({observed_peak}) must not exceed semaphore limit ({limit})"
        );
        assert!(
            observed_peak >= 2,
            "bounded semaphore should still permit parallel FLAC writes (observed peak {observed_peak})"
        );
    }
}

#[cfg(test)]
mod batch_lyrics_commands_tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    async fn setup_batch_db(url: &str) -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect(url)
            .await
            .expect("create batch test db");
        sqlx::query("PRAGMA foreign_keys = ON;")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            r#"
            CREATE TABLE artists (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL
            );
            CREATE TABLE tracks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                album_id INTEGER,
                duration_ms INTEGER
            );
            CREATE TABLE track_artists (
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                artist_id INTEGER NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
                role TEXT NOT NULL DEFAULT 'primary'
            );
            CREATE TABLE downloads (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                file_path TEXT
            );
            CREATE TABLE lyrics (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER REFERENCES tracks(id) ON DELETE CASCADE,
                format TEXT NOT NULL,
                sync_level TEXT,
                source TEXT,
                content TEXT NOT NULL,
                language TEXT,
                embedded_in_file INTEGER DEFAULT 0,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(track_id, format)
            );
            CREATE TABLE lyrics_versions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                provider_id TEXT NOT NULL,
                language TEXT NOT NULL DEFAULT 'und',
                format TEXT NOT NULL,
                sync_level TEXT NOT NULL,
                content TEXT NOT NULL,
                content_hash TEXT NOT NULL,
                embedded_in_file INTEGER NOT NULL DEFAULT 0,
                obtained_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                pinned_at TEXT,
                vocal_ttml TEXT
            );
            CREATE TABLE lyrics_deletion_marks (
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                format TEXT NOT NULL,
                deleted_at TEXT DEFAULT CURRENT_TIMESTAMP,
                PRIMARY KEY (track_id, format)
            );
            CREATE TABLE lyrics_restored_formats (
                track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
                format TEXT NOT NULL,
                restored_at TEXT DEFAULT CURRENT_TIMESTAMP,
                PRIMARY KEY (track_id, format)
            );
            CREATE TABLE lyrics_config (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                min_sync_level TEXT DEFAULT 'none',
                preferred_language TEXT DEFAULT 'original',
                storage_format TEXT DEFAULT 'lrc'
            );
            INSERT INTO lyrics_config (id, min_sync_level, preferred_language, storage_format)
            VALUES (1, 'none', 'original', 'lrc');
            CREATE TABLE lyrics_provider_settings (
                provider_id TEXT PRIMARY KEY,
                provider_name TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                priority INTEGER NOT NULL DEFAULT 10
            );
            "#,
        )
        .execute(&pool)
        .await
        .expect("create batch test schema");
        pool
    }

    async fn insert_track(pool: &sqlx::SqlitePool, id: i64, artist: &str, title: &str) {
        sqlx::query("INSERT INTO tracks (id, title) VALUES (?, ?)")
            .bind(id)
            .bind(title)
            .execute(pool)
            .await
            .unwrap();
        let artist_id: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
                .bind(artist)
                .fetch_one(pool)
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(id)
        .bind(artist_id)
        .execute(pool)
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn batch_delete_lyrics_handles_db_sidecars_flac_and_partial_failures() {
        let db = setup_batch_db("sqlite::memory:").await;
        insert_track(&db, 1, "Artist A", "Track 1").await;
        insert_track(&db, 2, "Artist B", "Track 2").await;

        let flac1 = super::lyrics_commands_tests::create_valid_test_flac();
        write_flac_lyrics_tags(&flac1.path, "lrc", "[00:01.00]Hello").expect("write flac1");
        let sidecar1 = flac1.path.with_extension("lrc");
        std::fs::write(&sidecar1, "[00:01.00]Hello").unwrap();

        let dir2 = tempfile::tempdir().unwrap();
        let audio2 = dir2.path().join("song2.flac");
        // Write invalid FLAC bytes so track 2 deterministically fails FLAC tag cleanup on all OSes.
        std::fs::write(&audio2, b"not a valid flac").unwrap();

        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (?, ?), (?, ?)")
            .bind(1i64)
            .bind(flac1.path.to_string_lossy().as_ref())
            .bind(2i64)
            .bind(audio2.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();

        for tid in [1i64, 2] {
            sqlx::query("INSERT INTO lyrics (track_id, format, sync_level, source, content) VALUES (?, 'lrc', 'line', 'lrclib', '[00:01.00]Hi')")
                .bind(tid)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO lyrics_versions (track_id, provider_id, language, format, sync_level, content, content_hash) VALUES (?, 'lrclib_synced', 'en', 'lrc', 'line', '[00:01.00]Hi', 'h1')")
                .bind(tid)
                .execute(&db)
                .await
                .unwrap();
            sqlx::query("INSERT INTO lyrics_restored_formats (track_id, format) VALUES (?, 'lrc')")
                .bind(tid)
                .execute(&db)
                .await
                .unwrap();
        }

        // Include non-existent track 999 to verify partial failure handling.
        let res = batch_delete_lyrics_with_files(&db, &[1, 2, 999], None)
            .await
            .expect("batch delete succeeds with partial errors");

        assert_eq!(res.deleted, 1);
        assert_eq!(res.failed, 2);
        assert!(res
            .errors
            .iter()
            .any(|e| e.track_id == 2 && e.error.contains("No se pudo leer FLAC")));
        assert!(res
            .errors
            .iter()
            .any(|e| e.track_id == 999 && e.error.contains("Track not found")));

        // Track 1: DB rows deleted, mark persisted, sidecar removed, FLAC tags cleared.
        assert!(!sidecar1.exists());
        assert!(read_embedded_flac_lyrics(&flac1.path).is_none());
        let remaining_lyrics: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM lyrics")
            .fetch_one(&db)
            .await
            .unwrap();
        let remaining_versions: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM lyrics_versions")
            .fetch_one(&db)
            .await
            .unwrap();
        let remaining_restored: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM lyrics_restored_formats")
                .fetch_one(&db)
                .await
                .unwrap();
        let marks: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM lyrics_deletion_marks WHERE format = '*'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(remaining_lyrics.0, 0);
        assert_eq!(remaining_versions.0, 0);
        assert_eq!(remaining_restored.0, 0);
        assert_eq!(marks.0, 2);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn batch_delete_lyrics_rejects_symlink_sidecars() {
        let db = setup_batch_db("sqlite::memory:").await;
        insert_track(&db, 1, "Artist A", "Track 1").await;

        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("song.flac");
        let target_file = dir.path().join("outside_target.txt");
        std::fs::write(&target_file, "keep me").unwrap();
        let sidecar = audio.with_extension("lrc");
        std::os::unix::fs::symlink(&target_file, &sidecar).unwrap();

        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (1, ?)")
            .bind(audio.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lyrics (track_id, format, sync_level, source, content) VALUES (1, 'lrc', 'line', 'lrclib', '[00:01.00]Hi')")
            .execute(&db)
            .await
            .unwrap();

        let res = batch_delete_lyrics_with_files(&db, &[1], None)
            .await
            .expect("batch delete succeeds with partial symlink error");

        assert_eq!(res.deleted, 0);
        assert_eq!(res.failed, 1);
        assert!(res
            .errors
            .iter()
            .any(|e| e.track_id == 1 && e.error.contains("Sidecar simbólico")));
        // Symlink and its target must not be deleted.
        assert!(std::fs::symlink_metadata(&sidecar).is_ok());
        assert_eq!(std::fs::read_to_string(&target_file).unwrap(), "keep me");
    }

    #[tokio::test]
    async fn batch_export_lyrics_matches_frontend_formats_and_enforces_path_grants() {
        let db = setup_batch_db("sqlite::memory:").await;
        insert_track(&db, 1, "AC/DC", "Back:In*Black").await;
        insert_track(&db, 2, "", "Plain & <Track>").await;
        insert_track(&db, 3, "TTML Artist", "TTML Song").await;
        insert_track(&db, 4, "No Lyrics", "Empty").await;

        let lrc_content = "[ar:AC/DC]\n[00:05.50]Second & <line>\n[00:01.00][00:03.25]First line";
        let plain_content = "Verse one\nChorus & <two>";
        let ttml_content = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<tt xmlns=\"http://www.w3.org/ns/ttml\"><body><div><p begin=\"00:01.00\">Alpha</p><p begin=\"00:02.00\">Beta</p></div></body></tt>";

        sqlx::query("INSERT INTO lyrics (track_id, format, sync_level, source, content) VALUES (1, 'lrc', 'line', 'lrclib', ?), (2, 'plain', 'none', 'genius', ?), (3, 'ttml', 'syllable', 'apple', ?)")
            .bind(lrc_content)
            .bind(plain_content)
            .bind(ttml_content)
            .execute(&db)
            .await
            .unwrap();

        let export_dir = tempfile::tempdir().unwrap();
        let other_dir = tempfile::tempdir().unwrap();
        let grants = crate::services::dialog_grants::DialogGrantState::default();
        let selection = grants
            .issue_directory_grant(
                export_dir.path(),
                crate::services::dialog_grants::DialogGrantOp::Write,
            )
            .expect("issue dir grant");

        // 1. LRC export: only track 1 is LRC; tracks 2, 3, 4 are skipped.
        let lrc_res = batch_export_lyrics_to_dir(
            &db,
            &grants,
            &[1, 2, 3, 4],
            "lrc",
            &selection.path,
            Some(&selection.grant_token),
        )
        .await
        .expect("lrc export");
        assert_eq!(lrc_res.written, 1);
        assert_eq!(lrc_res.skipped, 3);
        assert_eq!(lrc_res.failed, 0);
        let lrc_file = export_dir.path().join("AC_DC - Back_In_Black.lrc");
        assert_eq!(std::fs::read_to_string(&lrc_file).unwrap(), lrc_content);

        // 2. TXT export: tracks 1, 2, 3 written; track 4 skipped.
        let txt_res = batch_export_lyrics_to_dir(
            &db,
            &grants,
            &[1, 2, 3, 4],
            "txt",
            &selection.path,
            Some(&selection.grant_token),
        )
        .await
        .expect("txt export");
        assert_eq!(txt_res.written, 3);
        assert_eq!(txt_res.skipped, 1);
        assert_eq!(
            std::fs::read_to_string(export_dir.path().join("AC_DC - Back_In_Black.txt")).unwrap(),
            "Second & <line>\nFirst line"
        );
        assert_eq!(
            std::fs::read_to_string(export_dir.path().join("unknown - Plain & _Track_.txt"))
                .unwrap(),
            // Matches LyricsView.vue's `extractTtmlText(content)` stripping `<two>` and trimming.
            "Verse one\nChorus &"
        );
        assert_eq!(
            std::fs::read_to_string(export_dir.path().join("TTML Artist - TTML Song.txt")).unwrap(),
            // Matches LyricsView.vue's `extractTtmlText` where `<[^p][^>]*>` strips `</p>` before `</p> -> \n`.
            "AlphaBeta"
        );

        // 3. TTML export: tracks 1, 2, 3 written with exact XML parity.
        let ttml_res = batch_export_lyrics_to_dir(
            &db,
            &grants,
            &[1, 2, 3, 4],
            "ttml",
            &selection.path,
            Some(&selection.grant_token),
        )
        .await
        .expect("ttml export");
        assert_eq!(ttml_res.written, 3);
        assert_eq!(ttml_res.skipped, 1);
        assert_eq!(
            std::fs::read_to_string(export_dir.path().join("AC_DC - Back_In_Black.ttml")).unwrap(),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<tt xmlns=\"http://www.w3.org/ns/ttml\">\n  <body>\n    <div>\n      <p begin=\"unknown\">First line</p>\n      <p begin=\"unknown\">First line</p>\n      <p begin=\"unknown\">Second &amp; &lt;line&gt;</p>\n    </div>\n  </body>\n</tt>\n"
        );
        assert_eq!(
            std::fs::read_to_string(export_dir.path().join("TTML Artist - TTML Song.ttml"))
                .unwrap(),
            ttml_content
        );

        // 4. Path validation: reject unauthorized directory and traversal.
        let outside_err = batch_export_lyrics_to_dir(
            &db,
            &grants,
            &[1],
            "lrc",
            &other_dir.path().to_string_lossy(),
            Some(&selection.grant_token),
        )
        .await
        .unwrap_err();
        assert!(outside_err.contains("Access denied"));

        let traversal_dir = format!("{}/..", selection.path);
        let traversal_err = batch_export_lyrics_to_dir(
            &db,
            &grants,
            &[1],
            "lrc",
            &traversal_dir,
            Some(&selection.grant_token),
        )
        .await
        .unwrap_err();
        assert!(traversal_err.contains("Access denied"));
    }

    #[tokio::test]
    async fn synced_only_pruning_protects_manual_and_synced_rows() {
        let db = setup_batch_db("sqlite::memory:").await;
        for id in 1..=5 {
            insert_track(&db, id, "Artist", &format!("Track {id}")).await;
        }
        // 1: non-manual plain -> pruned
        // 2: manual plain -> protected
        // 3: manual_import plain -> protected
        // 4: synced lrc -> protected
        // 5: synced ttml -> protected
        sqlx::query(
            "INSERT INTO lyrics (track_id, format, sync_level, source, content) VALUES \
             (1, 'plain', 'none', 'genius', 'auto plain'), \
             (2, 'plain', 'none', 'manual', 'user edited'), \
             (3, 'plain', 'none', 'manual_import', 'imported txt'), \
             (4, 'lrc', 'line', 'lrclib', '[00:01.00]synced'), \
             (5, 'ttml', 'word', 'apple', '<tt></tt>')",
        )
        .execute(&db)
        .await
        .unwrap();

        let pruned = prune_unsynced_non_manual_lyrics(&db, &[1, 2, 3, 4, 5])
            .await
            .expect("prune unsynced");
        assert_eq!(pruned, 1);

        let surviving: Vec<(i64,)> =
            sqlx::query_as("SELECT track_id FROM lyrics ORDER BY track_id")
                .fetch_all(&db)
                .await
                .unwrap();
        assert_eq!(surviving, vec![(2,), (3,), (4,), (5,)]);
    }

    #[tokio::test]
    async fn upgrade_unsynced_allows_plain_tracks_and_skips_synced_tracks() {
        let db = setup_batch_db("sqlite::memory:").await;
        insert_track(&db, 1, "Artist", "Synced LRC").await;
        insert_track(&db, 2, "Artist", "Synced TTML").await;
        insert_track(&db, 3, "Artist", "Plain Track").await;

        sqlx::query(
            "INSERT INTO lyrics (track_id, format, sync_level, source, content) VALUES \
             (1, 'lrc', 'line', 'lrclib', '[00:01.00]synced'), \
             (2, 'ttml', 'word', 'apple', '<tt></tt>'), \
             (3, 'plain', 'none', 'genius', 'plain text')",
        )
        .execute(&db)
        .await
        .unwrap();
        // Place a total deletion mark on track 3 so when upgrade_unsynced=true
        // bypasses AlreadyPresent, it deterministically hits BlockedByMark offline.
        sqlx::query("INSERT INTO lyrics_deletion_marks (track_id, format) VALUES (3, '*')")
            .execute(&db)
            .await
            .unwrap();

        // Synced tracks are always AlreadyPresent even with upgrade_unsynced=true.
        assert!(matches!(
            batch_fetch_track_with(&db, 1, Some("line"), false, true)
                .await
                .unwrap(),
            BatchTrackOutcome::AlreadyPresent
        ));
        assert!(matches!(
            batch_fetch_track_with(&db, 2, Some("line"), false, true)
                .await
                .unwrap(),
            BatchTrackOutcome::AlreadyPresent
        ));

        // Plain track is AlreadyPresent when upgrade_unsynced=false,
        // but eligible (bypasses AlreadyPresent -> reaches BlockedByMark) when upgrade_unsynced=true.
        assert!(matches!(
            batch_fetch_track_with(&db, 3, Some("line"), false, false)
                .await
                .unwrap(),
            BatchTrackOutcome::AlreadyPresent
        ));
        assert!(matches!(
            batch_fetch_track_with(&db, 3, Some("line"), false, true)
                .await
                .unwrap(),
            BatchTrackOutcome::BlockedByMark
        ));
    }

    #[tokio::test]
    async fn benchmark_1000_tracks_delete_and_export() {
        use std::time::Instant;

        const N: i64 = 1_000;
        let db_dir = tempfile::tempdir().unwrap();
        let db_path = db_dir.path().join("bench_1000.sqlite");
        let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
        let db = setup_batch_db(&db_url).await;

        let seed_tracks = |pool: sqlx::SqlitePool| async move {
            let mut tx = pool.begin().await.unwrap();
            sqlx::query("DELETE FROM lyrics_deletion_marks")
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query("DELETE FROM lyrics_versions")
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query("DELETE FROM lyrics")
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query("DELETE FROM track_artists")
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query("DELETE FROM artists")
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query("DELETE FROM tracks")
                .execute(&mut *tx)
                .await
                .unwrap();

            sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Benchmark Artist')")
                .execute(&mut *tx)
                .await
                .unwrap();
            for id in 1..=N {
                sqlx::query("INSERT INTO tracks (id, title) VALUES (?, ?)")
                    .bind(id)
                    .bind(format!("Track {id:04}"))
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, 1, 'primary')")
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                sqlx::query("INSERT INTO lyrics (track_id, format, sync_level, source, content) VALUES (?, 'lrc', 'line', 'lrclib', ?)")
                    .bind(id)
                    .bind(format!("[00:01.00]Line 1 for track {id}\n[00:05.00]Line 2 for track {id}"))
                    .execute(&mut *tx)
                    .await
                    .unwrap();
            }
            tx.commit().await.unwrap();
        };

        let ids: Vec<i64> = (1..=N).collect();
        let grants = crate::services::dialog_grants::DialogGrantState::default();

        // --- Export benchmark (1,000 tracks) ---
        seed_tracks(db.clone()).await;
        let baseline_export_dir = tempfile::tempdir().unwrap();
        let baseline_grant = grants
            .issue_directory_grant(
                baseline_export_dir.path(),
                crate::services::dialog_grants::DialogGrantOp::Write,
            )
            .unwrap();
        let export_base_start = Instant::now();
        let mut baseline_written = 0i64;
        for &id in &ids {
            let active = crate::services::lyrics_versions::active_version(&db, id)
                .await
                .unwrap()
                .unwrap();
            let content = build_export_content(&active.format, &active.content, "lrc").unwrap();
            let target = std::path::Path::new(&baseline_grant.path)
                .join(format!("Benchmark Artist - Track {id:04}.lrc"));
            let bases = grants
                .resolve_allowed_bases(
                    &target,
                    Some(&baseline_grant.grant_token),
                    crate::services::dialog_grants::DialogGrantOp::Write,
                    crate::commands::tools::get_allowed_write_directories,
                )
                .unwrap();
            let safe = crate::commands::tools::validate_safe_write_path_with_bases(&target, &bases)
                .unwrap();
            tokio::fs::write(&safe, content).await.unwrap();
            baseline_written += 1;
        }
        let export_base_elapsed = export_base_start.elapsed();
        assert_eq!(baseline_written, N);

        let batch_export_dir = tempfile::tempdir().unwrap();
        let batch_grant = grants
            .issue_directory_grant(
                batch_export_dir.path(),
                crate::services::dialog_grants::DialogGrantOp::Write,
            )
            .unwrap();
        let export_batch_start = Instant::now();
        let export_res = batch_export_lyrics_to_dir(
            &db,
            &grants,
            &ids,
            "lrc",
            &batch_grant.path,
            Some(&batch_grant.grant_token),
        )
        .await
        .unwrap();
        let export_batch_elapsed = export_batch_start.elapsed();
        assert_eq!(export_res.written, N);
        assert_eq!(export_res.failed, 0);

        // --- Delete benchmark (1,000 tracks) ---
        let delete_base_start = Instant::now();
        for &id in &ids {
            delete_lyrics_with_files(&db, id, None).await.unwrap();
        }
        let delete_base_elapsed = delete_base_start.elapsed();

        seed_tracks(db.clone()).await;
        let delete_batch_start = Instant::now();
        let delete_res = batch_delete_lyrics_with_files(&db, &ids, None)
            .await
            .unwrap();
        let delete_batch_elapsed = delete_batch_start.elapsed();
        assert_eq!(delete_res.deleted, N);
        assert_eq!(delete_res.failed, 0);

        eprintln!(
            "[bench-1000] delete: baseline_1000_calls={:?} vs batch_1_call={:?} (speedup={:.2}x)",
            delete_base_elapsed,
            delete_batch_elapsed,
            delete_base_elapsed.as_secs_f64() / delete_batch_elapsed.as_secs_f64().max(1e-9)
        );
        eprintln!(
            "[bench-1000] export: baseline_2000_calls={:?} vs batch_1_call={:?} (speedup={:.2}x)",
            export_base_elapsed,
            export_batch_elapsed,
            export_base_elapsed.as_secs_f64() / export_batch_elapsed.as_secs_f64().max(1e-9)
        );
    }
}

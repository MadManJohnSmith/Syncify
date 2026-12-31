//! MusicBrainz API client for metadata enrichment
//!
//! Looks up recordings by ISRC to get MusicBrainz IDs and additional metadata.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;
use syncify_metadata_domain::FieldValidator;
use tokio::time::sleep;

const MUSICBRAINZ_API_BASE: &str = "https://musicbrainz.org/ws/2";
const USER_AGENT: &str = "Syncify/1.0.0 (https://github.com/syncify/syncify)";

/// MusicBrainz recording info
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzRecording {
    pub id: String,
    pub title: String,
    #[serde(rename = "artist-credit", alias = "artist_credit", default)]
    pub artist_credit: Option<Vec<ArtistCredit>>,
    pub releases: Option<Vec<Release>>,
    pub genres: Option<Vec<MusicBrainzGenre>>,
    pub tags: Option<Vec<MusicBrainzGenre>>,
    #[serde(default)]
    pub isrcs: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ArtistCredit {
    #[serde(default)]
    pub name: String,
    pub artist: Artist,
    #[serde(default)]
    pub joinphrase: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Artist {
    pub id: String,
    pub name: String,
    #[serde(rename = "sort-name", alias = "sort_name", default)]
    pub sort_name: Option<String>,
    #[serde(default)]
    pub disambiguation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextRepresentation {
    pub language: Option<String>,
    pub script: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Release {
    pub id: String,
    pub title: String,
    pub status: Option<String>,
    pub country: Option<String>,
    pub date: Option<String>,
    pub barcode: Option<String>,
    #[serde(rename = "release-group")]
    pub release_group: Option<ReleaseGroup>,
    #[serde(rename = "label-info")]
    pub label_info: Option<Vec<LabelInfo>>,
    #[serde(rename = "text-representation")]
    pub text_representation: Option<TextRepresentation>,
    #[serde(rename = "artist-credit", alias = "artist_credit", default)]
    pub artist_credit: Option<Vec<ArtistCredit>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LabelInfo {
    #[serde(rename = "catalog-number")]
    pub catalog_number: Option<String>,
    pub label: Option<Label>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Label {
    pub id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseGroup {
    pub id: String,
    pub title: Option<String>,
    #[serde(rename = "primary-type")]
    pub primary_type: Option<String>,
    #[serde(rename = "secondary-types", default)]
    pub secondary_types: Option<Vec<String>>,
    #[serde(rename = "artist-credit", alias = "artist_credit", default)]
    pub artist_credit: Option<Vec<ArtistCredit>>,
    pub genres: Option<Vec<MusicBrainzGenre>>,
    pub tags: Option<Vec<MusicBrainzGenre>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzGenre {
    pub name: String,
    pub count: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzRecordingDetail {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub length: Option<u64>,
    pub genres: Option<Vec<MusicBrainzGenre>>,
    pub isrcs: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct RecordingQueryResponse {
    recordings: Option<Vec<MusicBrainzRecording>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzArtistItem {
    pub id: String,
    pub name: String,
    pub score: Option<i32>,
    #[serde(rename = "type")]
    pub artist_type: Option<String>,
    pub country: Option<String>,
    pub disambiguation: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ArtistQueryResponse {
    pub artists: Option<Vec<MusicBrainzArtistItem>>,
}

#[derive(Debug, Deserialize)]
struct ReleaseQueryResponse {
    pub releases: Option<Vec<Release>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzArtistDetail {
    pub id: String,
    pub name: String,
    pub relations: Option<Vec<MusicBrainzRelation>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzRelation {
    #[serde(rename = "type")]
    pub relation_type: Option<String>,
    pub url: Option<MusicBrainzUrlResource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzUrlResource {
    pub resource: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzReleaseWithMedia {
    pub id: String,
    pub title: String,
    pub date: Option<String>,
    pub barcode: Option<String>,
    pub media: Option<Vec<MusicBrainzMedium>>,
    #[serde(rename = "artist-credit", alias = "artist_credit", default)]
    pub artist_credit: Option<Vec<ArtistCredit>>,
    #[serde(rename = "label-info")]
    pub label_info: Option<Vec<LabelInfo>>,
    #[serde(rename = "release-group", alias = "release_group", default)]
    pub release_group: Option<ReleaseGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzMedium {
    pub position: Option<u32>,
    pub format: Option<String>,
    #[serde(rename = "track-count")]
    pub track_count: Option<u32>,
    pub tracks: Option<Vec<MusicBrainzReleaseTrack>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzReleaseTrack {
    pub id: String,
    pub position: Option<u32>,
    pub number: Option<String>,
    pub title: String,
    pub length: Option<i64>,
    pub recording: Option<MusicBrainzRecordingSummary>,
    #[serde(rename = "artist-credit", alias = "artist_credit", default)]
    pub artist_credit: Option<Vec<ArtistCredit>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicBrainzRecordingSummary {
    pub id: String,
    pub title: String,
    pub length: Option<i64>,
    #[serde(rename = "first-release-date")]
    pub first_release_date: Option<String>,
    #[serde(rename = "artist-credit", alias = "artist_credit", default)]
    pub artist_credit: Option<Vec<ArtistCredit>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GhostArtistReport {
    pub duplicates_merged: usize,
    pub musicbrainz_resolved: usize,
    pub external_ids_linked: usize,
    pub total_processed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StubAlbumHydrationReport {
    pub duplicate_stubs_merged: usize,
    pub albums_hydrated: usize,
    pub tracks_inserted: usize,
    pub total_processed: usize,
    /// L-75: con un solo álbum, otro álbum con el mismo UPC que ya tiene
    /// pistas. Desde un clic no se fusiona ni se borra nada: la ficha lo abre.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_album_id: Option<i64>,
}

use std::collections::HashMap;
use std::sync::RwLock;

/// In-memory cache for MusicBrainz lookups
static MB_QUERY_CACHE: RwLock<Option<HashMap<String, Option<MusicBrainzRecording>>>> =
    RwLock::new(None);

/// In-memory L1 cache for MusicBrainz recording detail lookups (`get_recording_details`)
static MB_RECORDING_DETAIL_CACHE: RwLock<Option<HashMap<String, MusicBrainzRecordingDetail>>> =
    RwLock::new(None);

/// Clear MusicBrainz in-memory cache
#[cfg(any(test, feature = "test-helpers"))]
pub fn clear_musicbrainz_cache() {
    if let Ok(mut guard) = MB_QUERY_CACHE.write() {
        *guard = Some(HashMap::new());
    }
    if let Ok(mut guard) = MB_RECORDING_DETAIL_CACHE.write() {
        *guard = Some(HashMap::new());
    }
}

/// Set a cached entry in the MusicBrainz query cache
pub fn set_cached_musicbrainz_recording(key: &str, recording: Option<MusicBrainzRecording>) {
    if let Ok(mut guard) = MB_QUERY_CACHE.write() {
        let cache = guard.get_or_insert_with(HashMap::new);
        cache.insert(key.to_string(), recording);
    }
}

/// Puerta de MusicBrainz compartida por todo el proceso.
///
/// Antes cada `MusicBrainzClient` llevaba su propio `last_request`: con dos
/// descargas en paralelo más el enriquecimiento, cada instancia respetaba
/// 1 petición/s pero el proceso no, y MusicBrainz respondía 503 «server is
/// currently busy» (su aviso de límite) a cientos de consultas seguidas
/// (prueba manual 2026-11-30). La puerta reparte turnos entre todas las
/// instancias y, tras un 503/429, abre un enfriamiento exponencial durante el
/// que las consultas fallan al momento: la descarga sigue sin metadatos MB en
/// vez de esperar y volver a recibir 503.
#[derive(Debug)]
pub(crate) struct MbGate {
    next_slot: std::time::Instant,
    cooldown_until: Option<std::time::Instant>,
    consecutive_busy: u32,
    cooldown_epoch: u64,
    warned_cooldown_epoch: u64,
    /// Duración de la última ventana anunciada.
    announced: Duration,
}

pub(crate) const MB_MIN_INTERVAL: Duration = Duration::from_millis(1100);
pub(crate) const MB_BASE_COOLDOWN: Duration = Duration::from_secs(5);
pub(crate) const MB_MAX_COOLDOWN: Duration = Duration::from_secs(60);
/// Maximum cooldown a foreground download caller waits inline before deferring
/// to `EnrichmentWorker` (which sleeps out full cooldowns and backfills the FLAC).
const MB_FOREGROUND_MAX_COOLDOWN_WAIT: Duration = Duration::from_secs(15);

impl MbGate {
    pub(crate) fn new(now: std::time::Instant) -> Self {
        Self {
            next_slot: now,
            cooldown_until: None,
            consecutive_busy: 0,
            cooldown_epoch: 0,
            warned_cooldown_epoch: 0,
            announced: Duration::ZERO,
        }
    }

    /// Remaining cooldown duration if active, without reserving a request slot.
    pub(crate) fn cooldown_remaining(&mut self, now: std::time::Instant) -> Option<Duration> {
        let until = self.cooldown_until?;
        if now < until {
            Some(until - now)
        } else {
            self.cooldown_until = None;
            None
        }
    }

    /// Returns the remaining cooldown duration at most once per announced
    /// window, so callers log a single warning instead of one per track. A
    /// window is announced when it starts a busy episode or lengthens it.
    pub(crate) fn take_cooldown_warning(&mut self, now: std::time::Instant) -> Option<Duration> {
        let remaining = self.cooldown_remaining(now)?;
        if self.warned_cooldown_epoch == self.cooldown_epoch {
            return None;
        }
        self.warned_cooldown_epoch = self.cooldown_epoch;
        Some(remaining)
    }

    /// Reserva el siguiente turno: `Ok(espera)` hasta poder enviar, o
    /// `Err(restante)` si hay enfriamiento activo (no se reserva turno).
    pub(crate) fn reserve(&mut self, now: std::time::Instant) -> Result<Duration, Duration> {
        if let Some(remaining) = self.cooldown_remaining(now) {
            return Err(remaining);
        }
        let slot = self.next_slot.max(now);
        self.next_slot = slot + MB_MIN_INTERVAL;
        Ok(slot - now)
    }

    /// Anota la respuesta: 503/429 abren o alargan el enfriamiento; cualquier
    /// otra lo cierra.
    #[cfg(test)]
    pub(crate) fn observe(&mut self, busy: bool, now: std::time::Instant) {
        self.observe_with_retry_after(busy, None, now);
    }

    /// Anota la respuesta respetando `Retry-After` cuando el servidor lo envía,
    /// acotado entre `MB_BASE_COOLDOWN` y `MB_MAX_COOLDOWN`.
    pub(crate) fn observe_with_retry_after(
        &mut self,
        busy: bool,
        retry_after: Option<Duration>,
        now: std::time::Instant,
    ) {
        if !busy {
            self.consecutive_busy = 0;
            return;
        }
        let starting_new_window = self.cooldown_until.is_none_or(|until| now >= until);
        let factor = 1u32 << self.consecutive_busy.min(4);
        let exp_cooldown = (MB_BASE_COOLDOWN * factor).min(MB_MAX_COOLDOWN);
        let cooldown = match retry_after {
            Some(ra) if !ra.is_zero() => ra.clamp(Duration::from_secs(1), MB_MAX_COOLDOWN),
            _ => exp_cooldown,
        };
        self.consecutive_busy = self.consecutive_busy.saturating_add(1);
        self.cooldown_until = Some(now + cooldown);
        self.next_slot = self.next_slot.max(now + cooldown);
        // Con `Retry-After: 1` cada pausa cierra su ventana: seguir ocupado sin
        // esperar más que antes es el mismo episodio y no se vuelve a avisar.
        if starting_new_window && (self.consecutive_busy == 1 || cooldown > self.announced) {
            self.announced = cooldown;
            self.cooldown_epoch = self.cooldown_epoch.wrapping_add(1);
        }
    }

    #[cfg(test)]
    pub(crate) fn force_cooldown(&mut self, duration: Duration, now: std::time::Instant) {
        self.cooldown_until = Some(now + duration);
        self.next_slot = self.next_slot.max(now + duration);
        self.cooldown_epoch = self.cooldown_epoch.wrapping_add(1);
    }

    #[cfg(test)]
    pub(crate) fn clear_cooldown(&mut self, now: std::time::Instant) {
        self.cooldown_until = None;
        self.consecutive_busy = 0;
        self.next_slot = now;
    }
}

static MB_GATE: std::sync::LazyLock<std::sync::Mutex<MbGate>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(MbGate::new(std::time::Instant::now())));

fn mb_gate() -> std::sync::MutexGuard<'static, MbGate> {
    MB_GATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Abre el enfriamiento de la puerta como lo haría un 503/429 real.
/// Decisión de corazón de una fila que se va a borrar, llevada a la que queda.
async fn adopt_merged_favorite(
    db: &sqlx::Pool<sqlx::Sqlite>,
    entity_type: &str,
    source: i64,
    target: i64,
) -> Result<(), sqlx::Error> {
    let mut conn = db.acquire().await?;
    crate::services::library_dedup::adopt_favorite_choice(&mut conn, entity_type, source, target)
        .await
}

/// Remaining MusicBrainz cooldown duration if the shared gate is cooling down.
pub(crate) fn musicbrainz_cooldown_remaining() -> Option<Duration> {
    mb_gate().cooldown_remaining(std::time::Instant::now())
}

/// Returns the remaining MusicBrainz cooldown at most once per cooldown window.
pub(crate) fn take_musicbrainz_cooldown_warning() -> Option<Duration> {
    mb_gate().take_cooldown_warning(std::time::Instant::now())
}

/// True when a MusicBrainz client error reflects rate limiting / busy cooldown.
pub(crate) fn is_musicbrainz_busy_error(err: &str) -> bool {
    err.contains("MusicBrainz busy; lookups paused")
        || err.contains("MusicBrainz returned 503")
        || err.contains("MusicBrainz returned 429")
}

static MB_PRIORITY_WAITERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct PriorityDemandGuard;

impl PriorityDemandGuard {
    fn acquire() -> Self {
        MB_PRIORITY_WAITERS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self
    }
}

impl Drop for PriorityDemandGuard {
    fn drop(&mut self) {
        MB_PRIORITY_WAITERS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// True while a foreground download/sync lookup is waiting on or executing a
/// MusicBrainz request so the background `EnrichmentWorker` yields the 1 req/s slot.
pub(crate) fn musicbrainz_has_priority_demand() -> bool {
    MB_PRIORITY_WAITERS.load(std::sync::atomic::Ordering::SeqCst) > 0
}

#[cfg(test)]
pub(crate) fn force_busy_cooldown_for_tests() {
    mb_gate().force_cooldown(MB_MAX_COOLDOWN, std::time::Instant::now());
}

#[cfg(test)]
pub(crate) fn force_busy_cooldown_duration_for_tests(duration: Duration) {
    mb_gate().force_cooldown(duration, std::time::Instant::now());
}

#[cfg(test)]
pub(crate) fn clear_busy_cooldown_for_tests() {
    mb_gate().clear_cooldown(std::time::Instant::now());
}

/// Pasa cada respuesta HTTP de MusicBrainz por la puerta.
fn observe_mb_response(response: reqwest::Response) -> reqwest::Response {
    let status = response.status().as_u16();
    let busy = status == 503 || status == 429;
    let retry_after = busy
        .then(|| {
            crate::services::rate_limiter::retry_after_delay(response.headers(), Duration::ZERO)
        })
        .filter(|d| !d.is_zero());
    if busy {
        tracing::debug!(
            status,
            ?retry_after,
            "MusicBrainz busy: cooling down all lookups"
        );
    }
    mb_gate().observe_with_retry_after(busy, retry_after, std::time::Instant::now());
    response
}

/// Outcome of a batch ISRC lookup, including whether MusicBrainz hit the
/// 100-recording response limit and may have omitted valid matches.
#[derive(Debug, Clone)]
pub struct BatchIsrcLookupOutcome {
    pub recordings: HashMap<String, MusicBrainzRecording>,
    pub truncated: bool,
}

/// MusicBrainz API client with rate limiting and in-memory response caching
pub struct MusicBrainzClient {
    client: Client,
    last_request: std::sync::Mutex<std::time::Instant>,
    db: Option<crate::db::DbPool>,
    api_base: String,
    is_background: bool,
    max_cooldown_wait: Duration,
}

impl MusicBrainzClient {
    pub fn new() -> Self {
        Self {
            client: crate::download::http_client::create_http_client(),
            last_request: std::sync::Mutex::new(std::time::Instant::now() - Duration::from_secs(2)),
            db: None,
            api_base: MUSICBRAINZ_API_BASE.to_string(),
            is_background: false,
            max_cooldown_wait: MB_FOREGROUND_MAX_COOLDOWN_WAIT,
        }
    }

    /// Create a client with access to the persistent query cache (`mb_query_cache`, L2).
    pub fn with_db(db: crate::db::DbPool) -> Self {
        Self {
            client: crate::download::http_client::create_http_client(),
            last_request: std::sync::Mutex::new(std::time::Instant::now() - Duration::from_secs(2)),
            db: Some(db),
            api_base: MUSICBRAINZ_API_BASE.to_string(),
            is_background: false,
            max_cooldown_wait: MB_FOREGROUND_MAX_COOLDOWN_WAIT,
        }
    }

    /// Create a client for the background `EnrichmentWorker`: yields priority
    /// to foreground downloads and lets the worker manage interruptible cooldown sleeps.
    pub(crate) fn for_background_worker(db: crate::db::DbPool) -> Self {
        Self {
            client: crate::download::http_client::create_http_client(),
            last_request: std::sync::Mutex::new(std::time::Instant::now() - Duration::from_secs(2)),
            db: Some(db),
            api_base: MUSICBRAINZ_API_BASE.to_string(),
            is_background: true,
            max_cooldown_wait: Duration::ZERO,
        }
    }

    /// Create a client with persistent cache access and a custom API base URL (used in offline tests).
    pub fn with_db_and_base_url(db: crate::db::DbPool, api_base: impl Into<String>) -> Self {
        Self {
            client: crate::download::http_client::create_http_client(),
            last_request: std::sync::Mutex::new(std::time::Instant::now() - Duration::from_secs(2)),
            db: Some(db),
            api_base: api_base.into().trim_end_matches('/').to_string(),
            is_background: false,
            max_cooldown_wait: MB_FOREGROUND_MAX_COOLDOWN_WAIT,
        }
    }

    /// Cache key for a recording detail lookup (`get_recording_details`).
    pub fn recording_detail_cache_key(mbid: &str) -> String {
        format!("recording_detail:{}", mbid.trim())
    }

    /// Cache key for a recording lookup by ISRC (ISRC already trimmed by the caller).
    ///
    /// Se mantiene el formato literal `isrc:<ISRC>` que ya usaba `lookup_by_isrc`
    /// para no invalidar las entradas de la capa L1 ni la paridad con los tests.
    pub fn isrc_cache_key(isrc: &str) -> String {
        format!("isrc:{}", isrc)
    }

    /// Canonical ISRC form used by the library-scoped index: uppercase, without
    /// separators. It matches how `tracks.isrc` is normalized at runtime
    /// (`db.rs` re-applies `UPPER(REPLACE(TRIM(isrc), '-', ''))`), so a lookup and
    /// the ISRC EXISTS check always use the same identity.
    pub fn normalize_isrc(isrc: &str) -> String {
        let mut normalized = isrc.trim().to_uppercase();
        normalized.retain(|c| c != '-' && c != ' ');
        normalized
    }

    /// Cache key for a search by artist/title/album (same canonicalization as before).
    pub fn search_cache_key(artist: &str, title: &str, album: Option<&str>) -> String {
        format!(
            "search:{}:::{}:::{}",
            artist.trim().to_lowercase(),
            title.trim().to_lowercase(),
            album.unwrap_or("").trim().to_lowercase()
        )
    }

    /// Turno compartido de 1 petición/s (ver [`MbGate`]). Si el enfriamiento
    /// cabe en `max_cooldown_wait`, espera a que termine y toma el siguiente
    /// turno en vez de fallar al instante; si excede el presupuesto, devuelve
    /// error para que la descarga siga y `EnrichmentWorker` complete después.
    async fn rate_limit(&self) -> Result<(), String> {
        self.rate_limit_with_wait(!self.max_cooldown_wait.is_zero())
            .await
    }

    async fn rate_limit_with_wait(&self, allow_cooldown_wait: bool) -> Result<(), String> {
        loop {
            let reservation = mb_gate().reserve(std::time::Instant::now());
            match reservation {
                Ok(wait) => {
                    if !wait.is_zero() {
                        sleep(wait).await;
                    }
                    *self.last_request.lock().unwrap_or_else(|e| e.into_inner()) =
                        std::time::Instant::now();
                    return Ok(());
                }
                Err(remaining) => {
                    if allow_cooldown_wait
                        && !self.max_cooldown_wait.is_zero()
                        && remaining <= self.max_cooldown_wait
                    {
                        if take_musicbrainz_cooldown_warning().is_some() {
                            tracing::warn!(
                                cooldown_secs = remaining.as_secs().max(1),
                                "[MusicBrainz] Rate limited (503/429); waiting for cooldown before retrying"
                            );
                        }
                        sleep(remaining).await;
                        continue;
                    }
                    return Err(format!(
                        "MusicBrainz busy; lookups paused for {}s",
                        remaining.as_secs().max(1)
                    ));
                }
            }
        }
    }

    /// Sends a single batch MusicBrainz GET request without sleeping through
    /// cooldowns or retrying inline on 503, so batch callers observe cooldown
    /// immediately and defer cleanly.
    async fn send_get_batch_once(&self, url: &str) -> Result<reqwest::Response, String> {
        self.rate_limit_with_wait(false).await?;
        self.client
            .get(url)
            .header("User-Agent", USER_AGENT)
            .send()
            .await
            .map(observe_mb_response)
            .map_err(|e| format!("MusicBrainz request failed: {}", e))
    }

    /// Sends a MusicBrainz GET request honoring the global 1 req/s gate and
    /// retrying once after waiting out a short 503/429 cooldown.
    async fn send_get_with_retry(&self, url: &str) -> Result<reqwest::Response, String> {
        let _priority = (!self.is_background).then(PriorityDemandGuard::acquire);
        for attempt in 0..2 {
            self.rate_limit().await?;
            let response = self
                .client
                .get(url)
                .header("User-Agent", USER_AGENT)
                .send()
                .await
                .map(observe_mb_response)
                .map_err(|e| format!("MusicBrainz request failed: {}", e))?;

            let status = response.status().as_u16();
            if (status == 503 || status == 429)
                && attempt == 0
                && !self.max_cooldown_wait.is_zero()
                && musicbrainz_cooldown_remaining().is_some_and(|rem| rem <= self.max_cooldown_wait)
            {
                continue;
            }
            return Ok(response);
        }
        Err("MusicBrainz request exhausted retries".to_string())
    }

    /// Read L2 only after an L1 miss. A NULL payload is a genuine negative.
    async fn read_persistent_cache(
        &self,
        key: &str,
        kind: &str,
    ) -> Option<Option<MusicBrainzRecording>> {
        let db = self.db.as_ref()?;
        let row: Option<(Option<String>,)> = match sqlx::query_as(
            "SELECT payload FROM mb_query_cache WHERE cache_key = ? AND kind = ?",
        )
        .bind(key)
        .bind(kind)
        .fetch_optional(db)
        .await
        {
            Ok(row) => row,
            Err(error) => {
                tracing::warn!(%error, "[MusicBrainz] Could not read persistent cache");
                return None;
            }
        };
        let value = match row?.0 {
            Some(payload) => match serde_json::from_str(&payload) {
                Ok(recording) => Some(recording),
                Err(error) => {
                    tracing::warn!(%error, "[MusicBrainz] Invalid persistent cache payload");
                    return None;
                }
            },
            None => None,
        };
        set_cached_musicbrainz_recording(key, value.clone());
        Some(value)
    }

    /// Persist only successful lookups and confirmed negatives; failures never reach here.
    async fn write_persistent_cache(
        &self,
        key: &str,
        kind: &str,
        value: &Option<MusicBrainzRecording>,
    ) {
        let Some(db) = self.db.as_ref() else { return };
        let payload = match value {
            Some(recording) => match serde_json::to_string(recording) {
                Ok(json) => Some(json),
                Err(error) => {
                    tracing::warn!(%error, "[MusicBrainz] Could not serialize cache payload");
                    return;
                }
            },
            None => None,
        };
        if let Err(error) = sqlx::query(
            "INSERT INTO mb_query_cache (cache_key, kind, payload) VALUES (?, ?, ?) \
             ON CONFLICT(cache_key) DO UPDATE SET kind = excluded.kind, \
             payload = excluded.payload, fetched_at = datetime('now')",
        )
        .bind(key)
        .bind(kind)
        .bind(payload)
        .execute(db)
        .await
        {
            tracing::warn!(%error, "[MusicBrainz] Could not write persistent cache");
        }
    }

    /// Read L2 recording detail cache after an L1 miss.
    async fn read_persistent_detail_cache(&self, key: &str) -> Option<MusicBrainzRecordingDetail> {
        let db = self.db.as_ref()?;
        let row: Option<(Option<String>,)> = match sqlx::query_as(
            "SELECT payload FROM mb_query_cache WHERE cache_key = ? AND kind = 'recording_detail'",
        )
        .bind(key)
        .fetch_optional(db)
        .await
        {
            Ok(row) => row,
            Err(error) => {
                tracing::warn!(%error, "[MusicBrainz] Could not read persistent detail cache");
                return None;
            }
        };
        let payload = row?.0?;
        match serde_json::from_str::<MusicBrainzRecordingDetail>(&payload) {
            Ok(detail) => {
                if let Ok(mut guard) = MB_RECORDING_DETAIL_CACHE.write() {
                    let cache = guard.get_or_insert_with(HashMap::new);
                    cache.insert(key.to_string(), detail.clone());
                }
                Some(detail)
            }
            Err(error) => {
                tracing::warn!(%error, "[MusicBrainz] Invalid persistent detail cache payload");
                None
            }
        }
    }

    /// Persist a successful recording detail lookup into L2 (`kind = "recording_detail"`).
    async fn write_persistent_detail_cache(&self, key: &str, detail: &MusicBrainzRecordingDetail) {
        let Some(db) = self.db.as_ref() else { return };
        let payload = match serde_json::to_string(detail) {
            Ok(json) => json,
            Err(error) => {
                tracing::warn!(%error, "[MusicBrainz] Could not serialize detail cache payload");
                return;
            }
        };
        if let Err(error) = sqlx::query(
            "INSERT INTO mb_query_cache (cache_key, kind, payload) VALUES (?, 'recording_detail', ?) \
             ON CONFLICT(cache_key) DO UPDATE SET kind = excluded.kind, \
             payload = excluded.payload, fetched_at = datetime('now')",
        )
        .bind(key)
        .bind(payload)
        .execute(db)
        .await
        {
            tracing::warn!(%error, "[MusicBrainz] Could not write persistent detail cache");
        }
    }

    /// SQLite date modifier for the freshness window of the library-scoped
    /// MusicBrainz index (`mb_library_index`, migration 0094). Rows older than
    /// this — or rows whose ISRC is no longer present, after normalization, in
    /// `tracks` — are ignored at lookup time and are never refreshed without a
    /// fresh API result.
    const LIBRARY_INDEX_TTL_DAYS: &str = "-30 days";

    /// Read only fresh index entries still backed by a local track. An index hit
    /// is deliberately not promoted to L1/L2: doing so would bypass its expiry.
    async fn read_library_index(&self, isrc: &str) -> Option<MusicBrainzRecording> {
        let db = self.db.as_ref()?;
        let row: Option<(String, String)> = match sqlx::query_as(
            r#"
            SELECT i.mbid, i.payload
            FROM mb_library_index i
            WHERE i.isrc = ?
              AND i.updated_at >= datetime('now', ?)
              AND i.updated_at <= datetime('now')
              AND EXISTS (
                  SELECT 1 FROM tracks t
                  WHERE t.isrc IS NOT NULL AND t.isrc = i.isrc COLLATE NOCASE
              )
            "#,
        )
        .bind(isrc)
        .bind(Self::LIBRARY_INDEX_TTL_DAYS)
        .fetch_optional(db)
        .await
        {
            Ok(row) => row,
            Err(error) => {
                tracing::warn!(%error, "[MusicBrainz] Could not read library index");
                return None;
            }
        };

        let (mbid, payload) = row?;
        match serde_json::from_str::<MusicBrainzRecording>(&payload) {
            Ok(recording) if recording.id == mbid => Some(recording),
            Ok(_) => {
                tracing::warn!("[MusicBrainz] Library index MBID/payload mismatch");
                None
            }
            Err(error) => {
                tracing::warn!(%error, "[MusicBrainz] Invalid library index payload");
                None
            }
        }
    }

    /// Index a positive API result only when the normalized ISRC is in the library.
    /// This never touches `tracks` or their existing MusicBrainz matches.
    async fn index_library_recording(&self, isrc: &str, recording: &MusicBrainzRecording) {
        let Some(db) = self.db.as_ref() else { return };
        if recording.id.trim().is_empty() {
            return;
        }
        let payload = match serde_json::to_string(recording) {
            Ok(payload) => payload,
            Err(error) => {
                tracing::warn!(%error, "[MusicBrainz] Could not serialize library index payload");
                return;
            }
        };

        if let Err(error) = sqlx::query(
            r#"
            INSERT INTO mb_library_index (isrc, mbid, payload)
            SELECT ?, ?, ?
            WHERE EXISTS (
                SELECT 1 FROM tracks t
                WHERE t.isrc IS NOT NULL AND t.isrc = ? COLLATE NOCASE
            )
            ON CONFLICT(isrc) DO UPDATE SET
                mbid = excluded.mbid,
                payload = excluded.payload,
                updated_at = datetime('now')
            "#,
        )
        .bind(isrc)
        .bind(&recording.id)
        .bind(payload)
        .bind(isrc)
        .execute(db)
        .await
        {
            tracing::warn!(%error, "[MusicBrainz] Could not write library index");
        }
    }

    /// Look up a recording by ISRC with L1 and optional persistent L2 caching
    pub async fn lookup_by_isrc(&self, isrc: &str) -> Result<Option<MusicBrainzRecording>, String> {
        let trimmed_isrc = isrc.trim();
        if trimmed_isrc.is_empty() {
            return Ok(None);
        }

        let cache_key = Self::isrc_cache_key(trimmed_isrc);

        // Check cache
        let cached_opt: Option<Option<MusicBrainzRecording>> =
            if let Ok(guard) = MB_QUERY_CACHE.read() {
                guard
                    .as_ref()
                    .and_then(|c: &HashMap<String, Option<MusicBrainzRecording>>| {
                        c.get(&cache_key).cloned()
                    })
            } else {
                None
            };

        if let Some(cached) = cached_opt {
            tracing::debug!(
                "[MusicBrainz] Reusing cached lookup for ISRC {}",
                trimmed_isrc
            );
            return Ok(cached);
        }

        if let Some(cached) = self.read_persistent_cache(&cache_key, "isrc").await {
            tracing::debug!(
                "[MusicBrainz] Reusing persistent lookup for ISRC {}",
                trimmed_isrc
            );
            return Ok(cached);
        }

        // L3: library-scoped MusicBrainz index, before any HTTP call.
        let normalized_isrc = Self::normalize_isrc(trimmed_isrc);
        if let Some(indexed) = self.read_library_index(&normalized_isrc).await {
            tracing::debug!(
                "[MusicBrainz] Reusing library index for ISRC {}",
                trimmed_isrc
            );
            return Ok(Some(indexed));
        }

        // Use recording query with ISRC instead of /isrc/ endpoint
        let url = format!(
            "{}/recording?query=isrc:{}&fmt=json",
            self.api_base, trimmed_isrc
        );

        tracing::debug!("MusicBrainz lookup: {}", url);

        let response = self.send_get_with_retry(&url).await?;

        if response.status() == 404 {
            tracing::debug!("ISRC {} not found in MusicBrainz", trimmed_isrc);
            if let Ok(mut guard) = MB_QUERY_CACHE.write() {
                let cache = guard.get_or_insert_with(HashMap::new);
                cache.insert(cache_key.clone(), None);
            }
            self.write_persistent_cache(&cache_key, "isrc", &None).await;
            return Ok(None);
        }

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            tracing::debug!("MusicBrainz error response: {}", body);
            return Err(format!("MusicBrainz returned {}", status));
        }

        let data: RecordingQueryResponse = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse MusicBrainz response: {}", e))?;

        // Return the first recording if available
        let result = data
            .recordings
            .and_then(|r: Vec<MusicBrainzRecording>| r.into_iter().next());

        // Cache result
        if let Ok(mut guard) = MB_QUERY_CACHE.write() {
            let cache = guard.get_or_insert_with(HashMap::new);
            cache.insert(cache_key.clone(), result.clone());
        }
        self.write_persistent_cache(&cache_key, "isrc", &result)
            .await;
        if let Some(recording) = &result {
            self.index_library_recording(&normalized_isrc, recording)
                .await;
        }

        Ok(result)
    }

    /// Batch lookup recordings by multiple ISRCs in one request.
    /// Returns a map of normalized ISRC -> MusicBrainzRecording.
    pub async fn batch_lookup_by_isrc(
        &self,
        isrcs: &[String],
    ) -> Result<std::collections::HashMap<String, MusicBrainzRecording>, String> {
        self.batch_lookup_by_isrc_with_status(isrcs)
            .await
            .map(|outcome| outcome.recordings)
    }

    /// Batch lookup recordings by multiple ISRCs with L1, L2, and L3 caching.
    /// Keys the returned map by normalized ISRC and reports whether the HTTP
    /// response hit the 100-recording limit (`truncated = true`).
    pub async fn batch_lookup_by_isrc_with_status(
        &self,
        isrcs: &[String],
    ) -> Result<BatchIsrcLookupOutcome, String> {
        use std::collections::HashSet;

        if isrcs.is_empty() {
            return Ok(BatchIsrcLookupOutcome {
                recordings: HashMap::new(),
                truncated: false,
            });
        }

        let mut result: HashMap<String, MusicBrainzRecording> = HashMap::new();
        let mut uncached: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        for raw_isrc in isrcs {
            let trimmed = raw_isrc.trim();
            if trimmed.is_empty() {
                continue;
            }
            let normalized = Self::normalize_isrc(trimmed);
            if normalized.is_empty() || !seen.insert(normalized.clone()) {
                continue;
            }

            let norm_key = Self::isrc_cache_key(&normalized);
            let raw_key = if trimmed != normalized {
                Some(Self::isrc_cache_key(trimmed))
            } else {
                None
            };

            // L1 check
            let l1_hit: Option<Option<MusicBrainzRecording>> =
                if let Ok(guard) = MB_QUERY_CACHE.read() {
                    guard.as_ref().and_then(|c| {
                        c.get(&norm_key)
                            .cloned()
                            .or_else(|| raw_key.as_ref().and_then(|rk| c.get(rk).cloned()))
                    })
                } else {
                    None
                };

            if let Some(cached) = l1_hit {
                if let Some(rec) = cached {
                    result.insert(normalized, rec);
                }
                continue;
            }

            // L2 check
            let l2_hit = match self.read_persistent_cache(&norm_key, "isrc").await {
                Some(hit) => Some(hit),
                None => match raw_key.as_deref() {
                    Some(rk) => self.read_persistent_cache(rk, "isrc").await,
                    None => None,
                },
            };

            if let Some(cached) = l2_hit {
                if let Some(rec) = cached {
                    result.insert(normalized, rec);
                }
                continue;
            }

            // L3 check (library-scoped index; deliberately not promoted to L1/L2)
            if let Some(indexed) = self.read_library_index(&normalized).await {
                result.insert(normalized, indexed);
                continue;
            }

            uncached.push(normalized);
        }

        if uncached.is_empty() {
            return Ok(BatchIsrcLookupOutcome {
                recordings: result,
                truncated: false,
            });
        }

        // Build OR query: isrc:(ISRC1 OR ISRC2 OR ISRC3 ...)
        let isrc_query = uncached.join(" OR ");

        let url = format!(
            "{}/recording?query=isrc:({})&fmt=json&limit=100",
            self.api_base,
            urlencoding::encode(&isrc_query)
        );

        tracing::debug!(
            "MusicBrainz batch lookup: {} uncached ISRCs ({} requested)",
            uncached.len(),
            isrcs.len()
        );

        let response = self.send_get_batch_once(&url).await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            tracing::debug!("MusicBrainz error: {}", body);
            return Err(format!("MusicBrainz returned {}", status));
        }

        let data: RecordingQueryResponse = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse MusicBrainz response: {}", e))?;

        let recordings = data.recordings.unwrap_or_default();
        let truncated = recordings.len() >= 100;
        let uncached_set: HashSet<&str> = uncached.iter().map(|s| s.as_str()).collect();
        let mut matched_in_batch: HashMap<String, MusicBrainzRecording> = HashMap::new();

        for recording in recordings {
            if let Some(rec_isrcs) = &recording.isrcs {
                for rec_isrc in rec_isrcs {
                    let norm = Self::normalize_isrc(rec_isrc);
                    if uncached_set.contains(norm.as_str()) && !matched_in_batch.contains_key(&norm)
                    {
                        matched_in_batch.insert(norm, recording.clone());
                    }
                }
            }
        }

        for (norm, recording) in matched_in_batch {
            let cache_key = Self::isrc_cache_key(&norm);
            set_cached_musicbrainz_recording(&cache_key, Some(recording.clone()));
            self.write_persistent_cache(&cache_key, "isrc", &Some(recording.clone()))
                .await;
            self.index_library_recording(&norm, &recording).await;
            result.insert(norm, recording);
        }

        if !truncated {
            for norm in &uncached {
                if !result.contains_key(norm) {
                    let cache_key = Self::isrc_cache_key(norm);
                    set_cached_musicbrainz_recording(&cache_key, None);
                    self.write_persistent_cache(&cache_key, "isrc", &None).await;
                }
            }
        }

        Ok(BatchIsrcLookupOutcome {
            recordings: result,
            truncated,
        })
    }

    /// Search for recordings by title and artist with L1 and optional L2 caching
    pub async fn search_recordings(
        &self,
        title: &str,
        artist: &str,
        album: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MusicBrainzRecording>, String> {
        let cache_key = Self::search_cache_key(artist, title, album);

        let cached_search: Option<Option<MusicBrainzRecording>> =
            if let Ok(guard) = MB_QUERY_CACHE.read() {
                guard
                    .as_ref()
                    .and_then(|c: &HashMap<String, Option<MusicBrainzRecording>>| {
                        c.get(&cache_key).cloned()
                    })
            } else {
                None
            };

        if let Some(Some(rec)) = cached_search {
            tracing::debug!(
                "[MusicBrainz] Reusing cached search for {} - {}",
                artist,
                title
            );
            return Ok(vec![rec]);
        }

        if let Some(Some(rec)) = self.read_persistent_cache(&cache_key, "search").await {
            tracing::debug!(
                "[MusicBrainz] Reusing persistent search for {} - {}",
                artist,
                title
            );
            return Ok(vec![rec]);
        }

        let mut query = format!(
            "recording:{} AND artist:{}",
            escape_lucene(title),
            escape_lucene(artist)
        );

        if let Some(a) = album {
            if !a.is_empty() {
                query.push_str(&format!(" AND release:{}", escape_lucene(a)));
            }
        }

        let url = format!(
            "{}/recording?query={}&fmt=json&limit={}",
            self.api_base,
            urlencoding::encode(&query),
            limit
        );

        tracing::debug!("MusicBrainz search: {}", query);

        let response = self.send_get_with_retry(&url).await?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            tracing::debug!("MusicBrainz error: {}", body);
            return Err(format!("MusicBrainz returned {}", status));
        }

        let data: RecordingQueryResponse = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse MusicBrainz response: {}", e))?;

        let list = data.recordings.unwrap_or_default();

        if let Ok(mut guard) = MB_QUERY_CACHE.write() {
            let cache = guard.get_or_insert_with(HashMap::new);
            cache.insert(cache_key.clone(), list.first().cloned());
        }
        self.write_persistent_cache(&cache_key, "search", &list.first().cloned())
            .await;

        Ok(list)
    }

    /// Get detailed recording info including genres, length and ISRCs (with L1 and L2 caching)
    pub async fn get_recording_details(
        &self,
        mbid: &str,
    ) -> Result<MusicBrainzRecordingDetail, String> {
        let trimmed_mbid = mbid.trim();
        if trimmed_mbid.is_empty() {
            return Err("Empty MBID".to_string());
        }

        let cache_key = Self::recording_detail_cache_key(trimmed_mbid);

        // L1 check
        let cached_l1 = if let Ok(guard) = MB_RECORDING_DETAIL_CACHE.read() {
            guard.as_ref().and_then(|c| c.get(&cache_key).cloned())
        } else {
            None
        };
        if let Some(detail) = cached_l1 {
            tracing::debug!(
                "[MusicBrainz] Reusing cached recording detail for MBID {}",
                trimmed_mbid
            );
            return Ok(detail);
        }

        // L2 check
        if let Some(detail) = self.read_persistent_detail_cache(&cache_key).await {
            tracing::debug!(
                "[MusicBrainz] Reusing persistent recording detail for MBID {}",
                trimmed_mbid
            );
            return Ok(detail);
        }

        let url = format!(
            "{}/recording/{}?inc=genres+isrcs&fmt=json",
            self.api_base, trimmed_mbid
        );

        let mut last_err = String::new();
        for attempt in 1..=3u64 {
            self.rate_limit().await?;
            tracing::debug!("MusicBrainz detail lookup (attempt {}): {}", attempt, url);

            match self
                .client
                .get(&url)
                .header("User-Agent", USER_AGENT)
                .send()
                .await
                .map(observe_mb_response)
            {
                Ok(response) if response.status().is_success() => {
                    let detail = response
                        .json::<MusicBrainzRecordingDetail>()
                        .await
                        .map_err(|e| format!("Failed to parse MusicBrainz response: {}", e))?;

                    if let Ok(mut guard) = MB_RECORDING_DETAIL_CACHE.write() {
                        let cache = guard.get_or_insert_with(HashMap::new);
                        cache.insert(cache_key.clone(), detail.clone());
                    }
                    self.write_persistent_detail_cache(&cache_key, &detail)
                        .await;
                    return Ok(detail);
                }
                Ok(response) => {
                    let status = response.status();
                    let body = response.text().await.unwrap_or_default();
                    tracing::debug!("MusicBrainz error: {}", body);
                    last_err = format!("MusicBrainz returned {}", status);
                    if status.as_u16() != 503 && status.as_u16() != 429 && !status.is_server_error()
                    {
                        return Err(last_err);
                    }
                }
                Err(e) => {
                    last_err = format!("MusicBrainz request failed: {}", e);
                }
            }

            if attempt < 3 {
                sleep(Duration::from_millis(1200 * attempt)).await;
            }
        }

        Err(last_err)
    }

    /// Search for an artist by name
    pub async fn search_artist(&self, name: &str) -> Result<Option<MusicBrainzArtistItem>, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }

        self.rate_limit().await?;

        let query = format!("artist:\"{}\"", escape_lucene(trimmed));
        let url = format!(
            "{}/artist?query={}&fmt=json&limit=5",
            MUSICBRAINZ_API_BASE,
            urlencoding::encode(&query)
        );

        let response = self
            .client
            .get(&url)
            .header("User-Agent", USER_AGENT)
            .send()
            .await
            .map(observe_mb_response)
            .map_err(|e| format!("MusicBrainz artist search failed: {}", e))?;

        if !response.status().is_success() {
            return Err(format!("MusicBrainz returned {}", response.status()));
        }

        let data: ArtistQueryResponse = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse MusicBrainz response: {}", e))?;

        let first = data.artists.and_then(|list| list.into_iter().next());
        Ok(first)
    }

    /// Get streaming/external IDs (Spotify, Tidal) from artist URL relationships
    pub async fn get_artist_external_ids(
        &self,
        mbid: &str,
    ) -> Result<(Option<String>, Option<String>), String> {
        if mbid.is_empty() {
            return Ok((None, None));
        }

        self.rate_limit().await?;

        let url = format!(
            "{}/artist/{}?inc=url-rels&fmt=json",
            MUSICBRAINZ_API_BASE, mbid
        );

        let response = self
            .client
            .get(&url)
            .header("User-Agent", USER_AGENT)
            .send()
            .await
            .map(observe_mb_response)
            .map_err(|e| format!("MusicBrainz artist rels failed: {}", e))?;

        if !response.status().is_success() {
            return Ok((None, None));
        }

        let data: MusicBrainzArtistDetail = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse MusicBrainz rels response: {}", e))?;

        let mut spotify_id = None;
        let mut tidal_id = None;

        if let Some(rels) = data.relations {
            for rel in rels {
                if let Some(url_obj) = rel.url {
                    let r = url_obj.resource;
                    if r.contains("open.spotify.com/artist/") {
                        if let Some(id) = r.split("/artist/").nth(1) {
                            let clean_id = id.split('?').next().unwrap_or(id);
                            spotify_id = Some(clean_id.to_string());
                        }
                    } else if r.contains("tidal.com/artist/") {
                        if let Some(id) = r.split("/artist/").nth(1) {
                            let clean_id = id.split('?').next().unwrap_or(id);
                            tidal_id = Some(clean_id.to_string());
                        }
                    }
                }
            }
        }

        Ok((spotify_id, tidal_id))
    }

    /// Search for release by barcode / UPC
    pub async fn search_release_by_barcode(
        &self,
        barcode: &str,
    ) -> Result<Option<Release>, String> {
        let trimmed = barcode.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }

        self.rate_limit().await?;

        let url = format!(
            "{}/release?query=barcode:{}&fmt=json&limit=5",
            MUSICBRAINZ_API_BASE,
            urlencoding::encode(trimmed)
        );

        let response = self
            .client
            .get(&url)
            .header("User-Agent", USER_AGENT)
            .send()
            .await
            .map(observe_mb_response)
            .map_err(|e| format!("MusicBrainz release barcode failed: {}", e))?;

        if !response.status().is_success() {
            return Ok(None);
        }

        let data: ReleaseQueryResponse = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse MusicBrainz response: {}", e))?;

        let first = data.releases.and_then(|list| list.into_iter().next());
        Ok(first)
    }

    /// Search for release by title and artist
    pub async fn search_release_by_title_and_artist(
        &self,
        title: &str,
        artist: &str,
    ) -> Result<Option<Release>, String> {
        let trimmed_t = title.trim();
        let trimmed_a = artist.trim();
        if trimmed_t.is_empty() {
            return Ok(None);
        }

        self.rate_limit().await?;

        let query = if !trimmed_a.is_empty() {
            format!(
                "release:\"{}\" AND artist:\"{}\"",
                escape_lucene(trimmed_t),
                escape_lucene(trimmed_a)
            )
        } else {
            format!("release:\"{}\"", escape_lucene(trimmed_t))
        };

        let url = format!(
            "{}/release?query={}&fmt=json&limit=5",
            MUSICBRAINZ_API_BASE,
            urlencoding::encode(&query)
        );

        let response = self
            .client
            .get(&url)
            .header("User-Agent", USER_AGENT)
            .send()
            .await
            .map(observe_mb_response)
            .map_err(|e| format!("MusicBrainz release search failed: {}", e))?;

        if !response.status().is_success() {
            return Ok(None);
        }

        let data: ReleaseQueryResponse = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse MusicBrainz response: {}", e))?;

        let first = data.releases.and_then(|list| list.into_iter().next());
        Ok(first)
    }

    /// Fetch full release details including media and tracklist
    pub async fn get_release_with_tracks(
        &self,
        release_mbid: &str,
    ) -> Result<Option<MusicBrainzReleaseWithMedia>, String> {
        if release_mbid.is_empty() {
            return Ok(None);
        }

        self.rate_limit().await?;

        let url = format!(
            "{}/release/{}?inc=recordings+artists+labels&fmt=json",
            MUSICBRAINZ_API_BASE, release_mbid
        );

        let response = self
            .client
            .get(&url)
            .header("User-Agent", USER_AGENT)
            .send()
            .await
            .map(observe_mb_response)
            .map_err(|e| format!("MusicBrainz release detail failed: {}", e))?;

        if !response.status().is_success() {
            return Ok(None);
        }

        let data: MusicBrainzReleaseWithMedia = response
            .json()
            .await
            .map_err(|e| format!("Failed to parse MusicBrainz release with tracks: {}", e))?;

        Ok(Some(data))
    }

    /// Resolve ghost favorite artists: merge casing duplicates into populated library artists,
    /// and resolve standalone favorite artists against MusicBrainz linking MBIDs and external IDs.
    pub async fn resolve_ghost_artists(
        &self,
        db: &sqlx::SqlitePool,
    ) -> Result<GhostArtistReport, String> {
        let mut report = GhostArtistReport::default();

        let ghost_artists: Vec<(i64, String, Option<String>)> = sqlx::query_as(
            r#"
            SELECT g.id, g.name, g.favorite_at
            FROM artists g
            WHERE g.is_favorite = 1
              AND g.id NOT IN (SELECT DISTINCT artist_id FROM track_artists)
              AND g.id NOT IN (SELECT DISTINCT artist_id FROM album_artists)
            ORDER BY g.id
            "#,
        )
        .fetch_all(db)
        .await
        .map_err(|e| format!("DB query failed: {}", e))?;

        report.total_processed = ghost_artists.len();

        for (ghost_id, ghost_name, ghost_fav_at) in ghost_artists {
            let existing_match: Option<(i64, String)> = sqlx::query_as(
                r#"
                SELECT a.id, a.name
                FROM artists a
                WHERE LOWER(a.name) = LOWER(?) AND a.id != ?
                  AND (a.id IN (SELECT artist_id FROM track_artists) OR a.id IN (SELECT artist_id FROM album_artists))
                LIMIT 1
                "#
            )
            .bind(&ghost_name)
            .bind(ghost_id)
            .fetch_optional(db)
            .await
            .unwrap_or(None);

            if let Some((target_id, _target_name)) = existing_match {
                let _ = crate::db::write_or_log("resolve_ghost_artists", sqlx::query(
                    "UPDATE artists SET is_favorite = 1, favorite_at = COALESCE(favorite_at, ?) WHERE id = ?"
                )
                .bind(ghost_fav_at)
                .bind(target_id)
                .execute(db)
                )
                .await;

                let _ = crate::db::write_or_log(
                    "resolve_ghost_artists",
                    sqlx::query(
                        "UPDATE OR IGNORE track_credits SET artist_id = ? WHERE artist_id = ?",
                    )
                    .bind(target_id)
                    .bind(ghost_id)
                    .execute(db),
                )
                .await;
                let _ = crate::db::write_or_log(
                    "resolve_ghost_artists",
                    sqlx::query("DELETE FROM track_credits WHERE artist_id = ?")
                        .bind(ghost_id)
                        .execute(db),
                )
                .await;

                if let Err(error) = adopt_merged_favorite(db, "artist", ghost_id, target_id).await {
                    tracing::warn!("resolve_ghost_artists: favorite choice lost: {}", error);
                }

                let _ = crate::db::write_or_log(
                    "resolve_ghost_artists",
                    sqlx::query("DELETE FROM artists WHERE id = ?")
                        .bind(ghost_id)
                        .execute(db),
                )
                .await;

                report.duplicates_merged += 1;
            } else {
                match self.search_artist(&ghost_name).await {
                    Ok(Some(mb_artist)) => {
                        let mbid = mb_artist.id;
                        if !FieldValidator::is_valid_musicbrainz_artist_id(&mbid, Some(&ghost_name))
                        {
                            tracing::warn!(
                                "Rejecting invalid or synthetic MBID from API for artist {}: {}",
                                ghost_name,
                                mbid
                            );
                            continue;
                        }

                        let (spotify_id, tidal_id) = self
                            .get_artist_external_ids(&mbid)
                            .await
                            .unwrap_or((None, None));
                        let has_ext = spotify_id.is_some() || tidal_id.is_some();

                        let _ = crate::db::write_or_log(
                            "resolve_ghost_artists",
                            sqlx::query(
                                r#"
                            UPDATE artists
                            SET musicbrainz_id = ?,
                                spotify_id = COALESCE(spotify_id, ?),
                                tidal_id = COALESCE(tidal_id, ?)
                            WHERE id = ?
                            "#,
                            )
                            .bind(&mbid)
                            .bind(spotify_id)
                            .bind(tidal_id)
                            .bind(ghost_id)
                            .execute(db),
                        )
                        .await;

                        report.musicbrainz_resolved += 1;
                        if has_ext {
                            report.external_ids_linked += 1;
                        }
                    }
                    Ok(None) => {
                        let _ = crate::db::write_or_log(
                            "resolve_ghost_artists",
                            sqlx::query(
                                "UPDATE artists SET musicbrainz_id = 'NOT_FOUND' WHERE id = ?",
                            )
                            .bind(ghost_id)
                            .execute(db),
                        )
                        .await;
                    }
                    Err(e) => {
                        tracing::warn!("Failed MusicBrainz search for {}: {}", ghost_name, e);
                    }
                }
            }
        }

        Ok(report)
    }

    /// Hydrate stub favorite albums: merge duplicate stubs with populated counterparts,
    /// and fetch full tracklists for unpopulated stubs via MusicBrainz.
    pub async fn hydrate_stub_albums(
        &self,
        db: &sqlx::SqlitePool,
    ) -> Result<StubAlbumHydrationReport, String> {
        self.hydrate_stubs(db, None).await
    }

    /// L-75: rellena un solo álbum sin pistas (el botón «Refresh Album» de su
    /// ficha), favorito o no. Si otro álbum con el mismo UPC ya tiene pistas,
    /// lo dice en `same_album_id` y no fusiona ni borra nada. Los fallos de
    /// MusicBrainz llegan como error (la pasada de todos sigue a ciegas).
    pub async fn hydrate_stub_album(
        &self,
        db: &sqlx::SqlitePool,
        album_id: i64,
    ) -> Result<StubAlbumHydrationReport, String> {
        self.hydrate_stubs(db, Some(album_id)).await
    }

    async fn hydrate_stubs(
        &self,
        db: &sqlx::SqlitePool,
        only: Option<i64>,
    ) -> Result<StubAlbumHydrationReport, String> {
        use crate::services::library_dedup;

        let mut report = StubAlbumHydrationReport::default();

        let stub_albums: Vec<StubAlbumRow> = sqlx::query_as(
            r#"
            SELECT a.id, a.title, a.release_date, a.upc, a.musicbrainz_id
            FROM albums a
            WHERE (a.is_favorite = 1 OR ?1 IS NOT NULL)
              AND a.id NOT IN (SELECT DISTINCT album_id FROM tracks WHERE album_id IS NOT NULL)
              -- Un álbum cuyas pistas llegan por enlace tras una fusión (0148)
              -- no es un stub: fusionarlo o rellenarlo perdería o duplicaría
              -- esas pistas (#789).
              AND a.id NOT IN (SELECT album_id FROM track_album_links)
              AND (?1 IS NULL OR a.id = ?1)
            ORDER BY a.id
            "#,
        )
        .bind(only)
        .fetch_all(db)
        .await
        .map_err(|e| format!("DB query failed: {}", e))?;

        report.total_processed = stub_albums.len();

        // Copia verificada, una por pasada y solo si hay algo que ligar.
        let mut backed_up: Option<bool> = None;

        for (stub_id, stub_title, rel_date, upc, stored_mbid) in stub_albums {
            let clean_upc = upc
                .as_deref()
                .map(|u| u.trim_start_matches('0'))
                .filter(|u| !u.is_empty());

            // Un álbum con UPC nunca se une por título (ADR-0027 §6).
            let has_upc = upc.as_deref().is_some_and(|u| !u.trim().is_empty());
            let target_populated = if has_upc && only.is_none() {
                match link_stub_by_upc(db, stub_id, &mut backed_up).await? {
                    UpcStub::Linked => {
                        report.duplicate_stubs_merged += 1;
                        continue;
                    }
                    // Se queda como está: se decide en Reviews.
                    UpcStub::LeftForReview => continue,
                    UpcStub::NoTwin => None,
                }
            } else {
                stub_merge_target(
                    db,
                    stub_id,
                    &stub_title,
                    clean_upc,
                    only.is_some() || has_upc,
                )
                .await
            };

            if let (Some((target_id,)), Some(_)) = (target_populated, only) {
                report.same_album_id = Some(target_id);
            } else if let Some((target_id,)) = target_populated {
                // Nada se borra sin copia verificada de la base.
                if !ensure_stub_backup(db, &mut backed_up).await {
                    continue;
                }
                match library_dedup::link_empty_album(db, stub_id, target_id).await {
                    Ok(()) => report.duplicate_stubs_merged += 1,
                    Err(library_dedup::DedupError::Stale) => {}
                    Err(error) => return Err(error.to_string()),
                }
            } else {
                let artist_name_row: Option<(String,)> = sqlx::query_as(
                    r#"
                    SELECT ar.name FROM album_artists aa
                    JOIN artists ar ON ar.id = aa.artist_id
                    WHERE aa.album_id = ?
                    LIMIT 1
                    "#,
                )
                .bind(stub_id)
                .fetch_optional(db)
                .await
                .unwrap_or(None);

                let artist_name = artist_name_row.map(|r| r.0).unwrap_or_default();

                // Un álbum sin UPC que ya sabe su lanzamiento de MusicBrainz
                // se rellena con ese, sin volver a adivinar por el título.
                let stored = stored_mbid
                    .filter(|id| !has_upc && FieldValidator::is_valid_musicbrainz_id(id));
                let found = match stored {
                    Some(id) => Some((id, None, None)),
                    None => {
                        let searched = if let Some(u) = clean_upc {
                            self.search_release_by_barcode(u).await
                        } else {
                            self.search_release_by_title_and_artist(&stub_title, &artist_name)
                                .await
                        };
                        // Con un solo álbum, un fallo de red no se disfraza de
                        // «no hay lanzamiento»; la pasada de todos sigue.
                        match searched {
                            Ok(found) => found.map(|r| (r.id, r.date, r.release_group)),
                            Err(e) if only.is_some() => return Err(e),
                            Err(_) => None,
                        }
                    }
                };

                if let Some((release_id, search_date, search_group)) = found {
                    let detail = match self.get_release_with_tracks(&release_id).await {
                        Err(e) if only.is_some() => return Err(e),
                        other => other,
                    };
                    if let Ok(Some(full_rel)) = detail {
                        let release_group = search_group.or(full_rel.release_group);
                        let release_date = search_date.or(full_rel.date);
                        let mut inserted_for_album = 0;
                        if let Some(media_list) = full_rel.media {
                            for medium in media_list {
                                let disc_num = medium.position.unwrap_or(1) as i32;
                                if let Some(tracks) = medium.tracks {
                                    for t in tracks {
                                        let track_num = t.position.unwrap_or(1) as i32;
                                        let duration = t.length;
                                        let rec_id =
                                            t.recording.as_ref().map(|r| r.id.clone()).filter(
                                                |id| FieldValidator::is_valid_musicbrainz_id(id),
                                            );

                                        let track_artist_name = t
                                            .artist_credit
                                            .as_ref()
                                            .and_then(|ac| {
                                                ac.first().map(|a| {
                                                    if !a.name.is_empty() {
                                                        a.name.clone()
                                                    } else if !a.artist.name.is_empty() {
                                                        a.artist.name.clone()
                                                    } else {
                                                        String::new()
                                                    }
                                                })
                                            })
                                            .filter(|name| !name.is_empty())
                                            .unwrap_or_else(|| {
                                                if artist_name.is_empty() {
                                                    "Various Artists".to_string()
                                                } else {
                                                    artist_name.clone()
                                                }
                                            });

                                        let mut artist_id: Option<i64> = sqlx::query_scalar(
                                            "SELECT id FROM artists WHERE LOWER(name) = LOWER(?)",
                                        )
                                        .bind(&track_artist_name)
                                        .fetch_optional(db)
                                        .await
                                        .unwrap_or(None);

                                        let track_artist_mbid = t
                                            .artist_credit
                                            .as_ref()
                                            .and_then(|ac| ac.first())
                                            .map(|a| a.artist.id.as_str())
                                            .filter(|id| {
                                                FieldValidator::is_valid_musicbrainz_artist_id(
                                                    id,
                                                    Some(&track_artist_name),
                                                )
                                            });

                                        if artist_id.is_none() {
                                            artist_id = sqlx::query_scalar(
                                                "INSERT INTO artists (name, musicbrainz_id) VALUES (?, ?) RETURNING id"
                                            )
                                            .bind(&track_artist_name)
                                            .bind(track_artist_mbid)
                                            .fetch_optional(db)
                                            .await
                                            .unwrap_or(None);
                                        } else if let (Some(aid), Some(mbid)) =
                                            (artist_id, track_artist_mbid)
                                        {
                                            let _ = crate::db::write_or_log("hydrate_stub_albums", sqlx::query(
                                                "UPDATE artists SET musicbrainz_id = ? WHERE id = ? AND musicbrainz_id IS NULL"
                                            )
                                            .bind(mbid)
                                            .bind(aid)
                                            .execute(db)
                                            )
                                            .await;
                                        }

                                        let mb_track_genre = release_group
                                            .as_ref()
                                            .and_then(|rg| rg.genres.as_ref())
                                            .and_then(|g| g.first().map(|g| g.name.as_str()))
                                            .or_else(|| {
                                                release_group
                                                    .as_ref()
                                                    .and_then(|rg| rg.tags.as_ref())
                                                    .and_then(|t| {
                                                        t.first().map(|t| t.name.as_str())
                                                    })
                                            })
                                            .and_then(
                                                crate::services::enrichment::clean_primary_genre,
                                            );

                                        let effective_rel_date =
                                            rel_date.as_deref().or(release_date.as_deref());
                                        let effective_track_year =
                                            effective_rel_date.and_then(|d| {
                                                d.get(..4).and_then(|y| y.parse::<i32>().ok())
                                            });

                                        let track_id_res: Option<i64> = sqlx::query_scalar(
                                            r#"
                                            INSERT INTO tracks (title, album_id, duration_ms, track_number, disc_number, musicbrainz_id, enrichment_status, release_year, genre)
                                            VALUES (?, ?, ?, ?, ?, ?, 'enriched', ?, ?)
                                            RETURNING id
                                            "#
                                        )
                                        .bind(&t.title)
                                        .bind(stub_id)
                                        .bind(duration)
                                        .bind(track_num)
                                        .bind(disc_num)
                                        .bind(rec_id)
                                        .bind(effective_track_year)
                                        .bind(mb_track_genre)
                                        .fetch_optional(db)
                                        .await
                                        .unwrap_or(None);

                                        if let (Some(tid), Some(aid)) = (track_id_res, artist_id) {
                                            let _ = crate::db::write_or_log("hydrate_stub_albums", sqlx::query(
                                                "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')"
                                            )
                                            .bind(tid)
                                            .bind(aid)
                                            .execute(db)
                                            )
                                            .await;
                                            inserted_for_album += 1;
                                            report.tracks_inserted += 1;
                                        }
                                    }
                                }
                            }
                        }

                        if inserted_for_album > 0 {
                            let rel_mbid = if FieldValidator::is_valid_musicbrainz_id(&release_id) {
                                Some(release_id.as_str())
                            } else {
                                None
                            };

                            let effective_rel_date =
                                rel_date.as_deref().or(release_date.as_deref());
                            let _ = crate::db::write_or_log("hydrate_stub_albums", sqlx::query("UPDATE albums SET musicbrainz_id = COALESCE(?, musicbrainz_id), release_date = COALESCE(release_date, ?), total_tracks = ? WHERE id = ?")
                                .bind(rel_mbid)
                                .bind(effective_rel_date)
                                .bind(inserted_for_album)
                                .bind(stub_id)
                                .execute(db)
                                )
                                .await;
                            report.albums_hydrated += 1;
                        }
                    }
                }
            }
        }

        Ok(report)
    }
}

impl Default for MusicBrainzClient {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct EnrichmentResult {
    pub total: usize,
    pub enriched: usize,
    pub failed: usize,
}

/// Escape special characters for Lucene query syntax
fn escape_lucene(input: &str) -> String {
    let special_chars = [
        '+', '-', '&', '|', '!', '(', ')', '{', '}', '[', ']', '^', '"', '~', '*', '?', ':', '\\',
        '/',
    ];
    let mut escaped = String::with_capacity(input.len());
    for c in input.chars() {
        if special_chars.contains(&c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    escaped
}

/// Vorbis comment fields needed for MusicBrainz FLAC reconciliation, read in one pass.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FlacReconciliationTags {
    musicbrainz_track_id: Option<String>,
    isrc: Option<String>,
}

/// Read `MUSICBRAINZ_TRACKID` (or `MUSICBRAINZ_RELEASETRACKID`) and optional `ISRC`
/// from a FLAC file's Vorbis comments in a single `metaflac::Tag::read_from_path` call.
fn read_flac_reconciliation_tags(flac_path: &Path) -> Option<FlacReconciliationTags> {
    if !flac_path.exists() || !flac_path.is_file() {
        return None;
    }
    let tag = metaflac::Tag::read_from_path(flac_path).ok()?;
    let vc = tag.vorbis_comments()?;
    let musicbrainz_track_id = vc
        .get("MUSICBRAINZ_TRACKID")
        .and_then(|v| v.first())
        .or_else(|| vc.get("MUSICBRAINZ_RELEASETRACKID").and_then(|v| v.first()))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let isrc = vc
        .get("ISRC")
        .and_then(|v| v.first())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    Some(FlacReconciliationTags {
        musicbrainz_track_id,
        isrc,
    })
}

/// Extract MusicBrainz track/recording ID physically recorded in FLAC Vorbis comments (TASK-84).
pub fn extract_musicbrainz_track_id_from_flac(flac_path: &Path) -> Option<String> {
    read_flac_reconciliation_tags(flac_path).and_then(|tags| tags.musicbrainz_track_id)
}

/// Helper that reads physical Vorbis comments from a FLAC file and updates `tracks.musicbrainz_id` in SQLite (TASK-84).
pub async fn sync_flac_musicbrainz_id_to_track(
    db: &sqlx::SqlitePool,
    track_id: i64,
    flac_path: &Path,
) -> Result<Option<String>, String> {
    let owned_path = flac_path.to_path_buf();
    let mbid_opt =
        tokio::task::spawn_blocking(move || extract_musicbrainz_track_id_from_flac(&owned_path))
            .await
            .map_err(|e| {
                format!(
                    "Failed to join blocking FLAC tag read for track {}: {}",
                    track_id, e
                )
            })?;

    if let Some(mbid) = mbid_opt {
        sqlx::query("UPDATE tracks SET musicbrainz_id = ? WHERE id = ?")
            .bind(&mbid)
            .bind(track_id)
            .execute(db)
            .await
            .map_err(|e| format!("Failed to update track {}: {}", track_id, e))?;
        tracing::info!(track_id = track_id, mbid = %mbid, "[MusicBrainz] ✓ Synced physical Vorbis MBID to tracks table");
        Ok(Some(mbid))
    } else {
        Ok(None)
    }
}

/// Report detailing the results of MusicBrainz tag reconciliation across physical FLAC files (TASK-84).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct MusicBrainzTagReconciliationReport {
    pub scanned_files: usize,
    pub mbid_found_in_tags: usize,
    pub db_updated: usize,
    pub already_synchronized: usize,
    pub errors: Vec<String>,
}

struct ScannedFlacTagRecord {
    file_path: String,
    musicbrainz_track_id: String,
    isrc: Option<String>,
}

struct OverrideScanBatch {
    scanned_files: usize,
    records: Vec<ScannedFlacTagRecord>,
}

enum OverrideScanOutcome<F> {
    Matched(OverrideScanBatch),
    NotFileOrDir(F),
}

struct LedgerScanBatch {
    scanned_files: usize,
    records: Vec<(i64, Option<String>, String)>,
}

/// Reconciles physical FLAC Vorbis comments with `tracks.musicbrainz_id` in SQLite (TASK-84).
/// If `path_override` is specified:
/// - A single file will be reconciled against the corresponding track in the database.
/// - A directory will be scanned recursively for `.flac` files.
///
/// If `path_override` is None, all FLAC files registered in the `downloads` ledger are checked.
pub async fn reconcile_musicbrainz_from_physical_flacs(
    db: &sqlx::SqlitePool,
    path_override: Option<&Path>,
) -> Result<MusicBrainzTagReconciliationReport, String> {
    reconcile_musicbrainz_from_physical_flacs_with(db, path_override, read_flac_reconciliation_tags)
        .await
}

async fn reconcile_musicbrainz_from_physical_flacs_with<F>(
    db: &sqlx::SqlitePool,
    path_override: Option<&Path>,
    mut read_tags: F,
) -> Result<MusicBrainzTagReconciliationReport, String>
where
    F: FnMut(&Path) -> Option<FlacReconciliationTags> + Send + 'static,
{
    let mut report = MusicBrainzTagReconciliationReport::default();

    if let Some(path) = path_override {
        let owned_path = path.to_path_buf();
        let outcome = tokio::task::spawn_blocking(move || {
            if owned_path.is_file() {
                let mut records = Vec::new();
                if let Some(tags) = read_tags(&owned_path) {
                    if let Some(mbid) = tags.musicbrainz_track_id {
                        records.push(ScannedFlacTagRecord {
                            file_path: owned_path.to_string_lossy().to_string(),
                            musicbrainz_track_id: mbid,
                            isrc: tags.isrc,
                        });
                    }
                }
                OverrideScanOutcome::Matched(OverrideScanBatch {
                    scanned_files: 1,
                    records,
                })
            } else if owned_path.is_dir() {
                let mut scanned_files = 0;
                let mut records = Vec::new();
                for entry in walkdir::WalkDir::new(&owned_path)
                    .into_iter()
                    .filter_map(|e| e.ok())
                {
                    let p = entry.path();
                    if p.is_file()
                        && p.extension()
                            .map(|e| e.to_string_lossy().to_lowercase() == "flac")
                            .unwrap_or(false)
                    {
                        scanned_files += 1;
                        if let Some(tags) = read_tags(p) {
                            if let Some(mbid) = tags.musicbrainz_track_id {
                                records.push(ScannedFlacTagRecord {
                                    file_path: p.to_string_lossy().to_string(),
                                    musicbrainz_track_id: mbid,
                                    isrc: tags.isrc,
                                });
                            }
                        }
                    }
                }
                OverrideScanOutcome::Matched(OverrideScanBatch {
                    scanned_files,
                    records,
                })
            } else {
                OverrideScanOutcome::NotFileOrDir(read_tags)
            }
        })
        .await
        .map_err(|e| format!("Failed to join blocking FLAC reconciliation scan: {}", e))?;

        match outcome {
            OverrideScanOutcome::Matched(batch) => {
                report.scanned_files = batch.scanned_files;
                for record in batch.records {
                    report.mbid_found_in_tags += 1;

                    // 1. Try resolving track by downloads.file_path
                    let mut tid_opt: Option<i64> = sqlx::query_scalar(
                        "SELECT track_id FROM downloads WHERE file_path = ? LIMIT 1",
                    )
                    .bind(&record.file_path)
                    .fetch_optional(db)
                    .await
                    .unwrap_or(None);

                    // 2. Fallback: match by ISRC extracted in the same FLAC header read
                    if tid_opt.is_none() {
                        if let Some(isrc) = record.isrc.as_deref() {
                            tid_opt =
                                sqlx::query_scalar("SELECT id FROM tracks WHERE isrc = ? LIMIT 1")
                                    .bind(isrc)
                                    .fetch_optional(db)
                                    .await
                                    .unwrap_or(None);
                        }
                    }

                    if let Some(tid) = tid_opt {
                        let current_mbid: Option<String> =
                            sqlx::query_scalar("SELECT musicbrainz_id FROM tracks WHERE id = ?")
                                .bind(tid)
                                .fetch_optional(db)
                                .await
                                .unwrap_or(None)
                                .flatten();

                        if current_mbid.as_deref() != Some(&record.musicbrainz_track_id) {
                            if let Err(e) =
                                sqlx::query("UPDATE tracks SET musicbrainz_id = ? WHERE id = ?")
                                    .bind(&record.musicbrainz_track_id)
                                    .bind(tid)
                                    .execute(db)
                                    .await
                            {
                                report
                                    .errors
                                    .push(format!("Failed to update track {}: {}", tid, e));
                            } else {
                                report.db_updated += 1;
                            }
                        } else {
                            report.already_synchronized += 1;
                        }
                    }
                }
                return Ok(report);
            }
            OverrideScanOutcome::NotFileOrDir(returned_reader) => {
                read_tags = returned_reader;
            }
        }
    }

    // Default: query all recorded FLAC files from downloads ledger
    let rows: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        r#"
        SELECT d.track_id, d.file_path, t.musicbrainz_id
        FROM downloads d
        JOIN tracks t ON t.id = d.track_id
        WHERE d.file_path LIKE '%.flac'
        "#,
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to query downloads for FLAC reconciliation: {}", e))?;

    let ledger_batch = tokio::task::spawn_blocking(move || {
        let mut scanned_files = 0;
        let mut records = Vec::new();
        for (tid, file_path_str, current_mbid) in rows {
            let p = Path::new(&file_path_str);
            if !p.exists() {
                continue;
            }
            scanned_files += 1;
            if let Some(mbid) = read_tags(p).and_then(|tags| tags.musicbrainz_track_id) {
                records.push((tid, current_mbid, mbid));
            }
        }
        LedgerScanBatch {
            scanned_files,
            records,
        }
    })
    .await
    .map_err(|e| {
        format!(
            "Failed to join blocking ledger FLAC reconciliation scan: {}",
            e
        )
    })?;

    report.scanned_files = ledger_batch.scanned_files;
    for (tid, current_mbid, mbid) in ledger_batch.records {
        report.mbid_found_in_tags += 1;
        if current_mbid.as_deref() != Some(&mbid) {
            if let Err(e) = sqlx::query("UPDATE tracks SET musicbrainz_id = ? WHERE id = ?")
                .bind(&mbid)
                .bind(tid)
                .execute(db)
                .await
            {
                report
                    .errors
                    .push(format!("Failed to update track {}: {}", tid, e));
            } else {
                report.db_updated += 1;
            }
        } else {
            report.already_synchronized += 1;
        }
    }

    Ok(report)
}

#[cfg(test)]
mod flac_reconciliation_tests {
    use super::{
        extract_musicbrainz_track_id_from_flac, read_flac_reconciliation_tags,
        reconcile_musicbrainz_from_physical_flacs, reconcile_musicbrainz_from_physical_flacs_with,
        sync_flac_musicbrainz_id_to_track, MusicBrainzTagReconciliationReport,
    };
    use std::collections::HashMap;
    use std::fs::File;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    fn write_minimal_flac(path: &Path, mbid_tag: Option<(&str, &str)>, isrc: Option<&str>) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let mut file = File::create(path).unwrap();
        let flac_header: [u8; 8] = [0x66, 0x4C, 0x61, 0x43, 0x80, 0x00, 0x00, 0x22];
        file.write_all(&flac_header).unwrap();
        file.write_all(&[0u8; 34]).unwrap();
        file.flush().unwrap();

        if mbid_tag.is_some() || isrc.is_some() {
            let mut tag = metaflac::Tag::read_from_path(path).unwrap();
            let vc = tag.vorbis_comments_mut();
            if let Some((key, value)) = mbid_tag {
                vc.set(key, vec![value.to_string()]);
            }
            if let Some(isrc_val) = isrc {
                vc.set("ISRC", vec![isrc_val.to_string()]);
            }
            tag.write_to_path(path).unwrap();
        }
    }

    #[tokio::test]
    async fn single_file_override_uses_isrc_fallback_with_single_read() {
        let db = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let flac_path = dir.path().join("unmatched_by_path.flac");
        let expected_mbid = "11111111-2222-3333-4444-555555555555";
        write_minimal_flac(
            &flac_path,
            Some(("MUSICBRAINZ_TRACKID", expected_mbid)),
            Some("USRC99990001"),
        );

        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, isrc, musicbrainz_id) VALUES ('Single Track', 'USRC99990001', NULL) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();

        let read_counts = Arc::new(Mutex::new(HashMap::<PathBuf, usize>::new()));
        let counts_clone = Arc::clone(&read_counts);

        let report = reconcile_musicbrainz_from_physical_flacs_with(
            &db,
            Some(&flac_path),
            move |p: &Path| {
                *counts_clone
                    .lock()
                    .unwrap()
                    .entry(p.to_path_buf())
                    .or_insert(0) += 1;
                read_flac_reconciliation_tags(p)
            },
        )
        .await
        .unwrap();

        assert_eq!(
            report,
            MusicBrainzTagReconciliationReport {
                scanned_files: 1,
                mbid_found_in_tags: 1,
                db_updated: 1,
                already_synchronized: 0,
                errors: Vec::new(),
            }
        );

        let stored_mbid: Option<String> =
            sqlx::query_scalar("SELECT musicbrainz_id FROM tracks WHERE id = ?")
                .bind(track_id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(stored_mbid.as_deref(), Some(expected_mbid));

        let counts = read_counts.lock().unwrap();
        assert_eq!(
            counts.get(&flac_path).copied(),
            Some(1),
            "unmatched single file must be read exactly once even when falling back to ISRC"
        );
    }

    #[tokio::test]
    async fn directory_override_reconciles_path_isrc_and_errors_reading_each_file_once() {
        let db = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let music_dir = dir.path().join("library");
        std::fs::create_dir_all(&music_dir).unwrap();

        let service_id: i64 =
            sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz' LIMIT 1")
                .fetch_one(&db)
                .await
                .unwrap();

        // 1. Matched by downloads.file_path -> updated
        let path_matched = music_dir.join("01_path_match.flac");
        write_minimal_flac(
            &path_matched,
            Some((
                "MUSICBRAINZ_TRACKID",
                "aaaaaaaa-1111-1111-1111-111111111111",
            )),
            Some("USRC10000001"),
        );
        let tid1: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, isrc, musicbrainz_id) VALUES ('Path Match', 'USRC10000001', NULL) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, ?, ?, 'FLAC')",
        )
        .bind(tid1)
        .bind(service_id)
        .bind(path_matched.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();

        // 2. Unmatched by downloads.file_path, matched via ISRC fallback (using MUSICBRAINZ_RELEASETRACKID)
        let isrc_fallback = music_dir.join("nested").join("02_isrc_fallback.flac");
        write_minimal_flac(
            &isrc_fallback,
            Some((
                "MUSICBRAINZ_RELEASETRACKID",
                "bbbbbbbb-2222-2222-2222-222222222222",
            )),
            Some("USRC10000002"),
        );
        let tid2: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, isrc, musicbrainz_id) VALUES ('ISRC Match', 'USRC10000002', NULL) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();

        // 3. Already synchronized via ISRC fallback
        let already_synced = music_dir.join("03_synced.flac");
        write_minimal_flac(
            &already_synced,
            Some((
                "MUSICBRAINZ_TRACKID",
                "cccccccc-3333-3333-3333-333333333333",
            )),
            Some("USRC10000003"),
        );
        sqlx::query(
            "INSERT INTO tracks (title, isrc, musicbrainz_id) VALUES ('Synced', 'USRC10000003', 'cccccccc-3333-3333-3333-333333333333')",
        )
        .execute(&db)
        .await
        .unwrap();

        // 4. FLAC without Vorbis comments (scanned, no MBID found)
        let no_tags = music_dir.join("04_no_tags.flac");
        write_minimal_flac(&no_tags, None, None);

        // 5. Non-FLAC file (ignored)
        std::fs::write(music_dir.join("notes.txt"), b"ignore me").unwrap();

        let read_counts = Arc::new(Mutex::new(HashMap::<PathBuf, usize>::new()));
        let counts_clone = Arc::clone(&read_counts);

        let report = reconcile_musicbrainz_from_physical_flacs_with(
            &db,
            Some(&music_dir),
            move |p: &Path| {
                *counts_clone
                    .lock()
                    .unwrap()
                    .entry(p.to_path_buf())
                    .or_insert(0) += 1;
                read_flac_reconciliation_tags(p)
            },
        )
        .await
        .unwrap();

        assert_eq!(
            report,
            MusicBrainzTagReconciliationReport {
                scanned_files: 4,
                mbid_found_in_tags: 3,
                db_updated: 2,
                already_synchronized: 1,
                errors: Vec::new(),
            }
        );

        let mbid1: Option<String> =
            sqlx::query_scalar("SELECT musicbrainz_id FROM tracks WHERE id = ?")
                .bind(tid1)
                .fetch_one(&db)
                .await
                .unwrap();
        let mbid2: Option<String> =
            sqlx::query_scalar("SELECT musicbrainz_id FROM tracks WHERE id = ?")
                .bind(tid2)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(
            mbid1.as_deref(),
            Some("aaaaaaaa-1111-1111-1111-111111111111")
        );
        assert_eq!(
            mbid2.as_deref(),
            Some("bbbbbbbb-2222-2222-2222-222222222222")
        );

        let counts = read_counts.lock().unwrap();
        assert_eq!(counts.len(), 4);
        for flac in [&path_matched, &isrc_fallback, &already_synced, &no_tags] {
            assert_eq!(
                counts.get(flac).copied(),
                Some(1),
                "expected {:?} to be read exactly once",
                flac
            );
        }
    }

    #[tokio::test]
    async fn default_ledger_mode_skips_missing_files_and_records_update_errors() {
        let db = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let service_id: i64 =
            sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz' LIMIT 1")
                .fetch_one(&db)
                .await
                .unwrap();

        // Track 1: exists on disk, needs update
        let flac1 = dir.path().join("ledger_update.flac");
        write_minimal_flac(
            &flac1,
            Some((
                "MUSICBRAINZ_TRACKID",
                "dddddddd-4444-4444-4444-444444444444",
            )),
            None,
        );
        let tid1: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, musicbrainz_id) VALUES ('Ledger Update', NULL) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();

        // Track 2: exists on disk, already synchronized
        let flac2 = dir.path().join("ledger_synced.flac");
        write_minimal_flac(
            &flac2,
            Some((
                "MUSICBRAINZ_TRACKID",
                "eeeeeeee-5555-5555-5555-555555555555",
            )),
            None,
        );
        let tid2: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, musicbrainz_id) VALUES ('Ledger Synced', 'eeeeeeee-5555-5555-5555-555555555555') RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();

        // Track 3: missing on disk -> skipped
        let missing_flac = dir.path().join("missing.flac");
        let tid3: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, musicbrainz_id) VALUES ('Missing', NULL) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();

        // Track 4: exists on disk, trigger rejects update -> error recorded
        let flac4 = dir.path().join("ledger_error.flac");
        write_minimal_flac(
            &flac4,
            Some((
                "MUSICBRAINZ_TRACKID",
                "ffffffff-6666-6666-6666-666666666666",
            )),
            None,
        );
        let tid4: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, musicbrainz_id) VALUES ('Ledger Error', NULL) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();

        for (tid, path) in [
            (tid1, &flac1),
            (tid2, &flac2),
            (tid3, &missing_flac),
            (tid4, &flac4),
        ] {
            sqlx::query(
                "INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, ?, ?, 'FLAC')",
            )
            .bind(tid)
            .bind(service_id)
            .bind(path.to_string_lossy().to_string())
            .execute(&db)
            .await
            .unwrap();
        }

        sqlx::query(&format!(
            "CREATE TRIGGER block_track_{tid4}_mbid_update \
             BEFORE UPDATE OF musicbrainz_id ON tracks \
             WHEN NEW.id = {tid4} \
             BEGIN SELECT RAISE(ABORT, 'simulated update failure'); END;"
        ))
        .execute(&db)
        .await
        .unwrap();

        let report = reconcile_musicbrainz_from_physical_flacs(&db, None)
            .await
            .unwrap();

        assert_eq!(report.scanned_files, 3);
        assert_eq!(report.mbid_found_in_tags, 3);
        assert_eq!(report.db_updated, 1);
        assert_eq!(report.already_synchronized, 1);
        assert_eq!(report.errors.len(), 1);
        assert!(
            report.errors[0].contains(&format!("Failed to update track {}", tid4)),
            "unexpected error entry: {:?}",
            report.errors
        );

        // Verify sync_flac_musicbrainz_id_to_track & extract_musicbrainz_track_id_from_flac public API
        assert_eq!(
            extract_musicbrainz_track_id_from_flac(&flac1).as_deref(),
            Some("dddddddd-4444-4444-4444-444444444444")
        );
        let synced = sync_flac_musicbrainz_id_to_track(&db, tid1, &flac1)
            .await
            .unwrap();
        assert_eq!(
            synced.as_deref(),
            Some("dddddddd-4444-4444-4444-444444444444")
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn directory_reconciliation_does_not_block_concurrent_tokio_ticks() {
        let db = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        let music_dir = dir.path().join("bulk");
        std::fs::create_dir_all(&music_dir).unwrap();

        let file_count = 12usize;
        for i in 0..file_count {
            let isrc = format!("USRC2000{:04}", i);
            let mbid = format!("00000000-0000-0000-0000-{:012}", i);
            let flac = music_dir.join(format!("track_{:02}.flac", i));
            write_minimal_flac(&flac, Some(("MUSICBRAINZ_TRACKID", &mbid)), Some(&isrc));
            sqlx::query("INSERT INTO tracks (title, isrc) VALUES (?, ?)")
                .bind(format!("Track {}", i))
                .bind(&isrc)
                .execute(&db)
                .await
                .unwrap();
        }

        let ticks = Arc::new(AtomicUsize::new(0));
        let ticks_clone = Arc::clone(&ticks);
        let ticker = tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(5));
            loop {
                interval.tick().await;
                ticks_clone.fetch_add(1, Ordering::Relaxed);
            }
        });

        let reads = Arc::new(AtomicUsize::new(0));
        let reads_clone = Arc::clone(&reads);

        // Simulate realistic blocking disk latency per FLAC header read on a single-threaded runtime.
        let report = reconcile_musicbrainz_from_physical_flacs_with(
            &db,
            Some(&music_dir),
            move |p: &Path| {
                reads_clone.fetch_add(1, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(8));
                read_flac_reconciliation_tags(p)
            },
        )
        .await
        .unwrap();

        ticker.abort();

        assert_eq!(report.scanned_files, file_count);
        assert_eq!(report.mbid_found_in_tags, file_count);
        assert_eq!(report.db_updated, file_count);
        assert!(report.errors.is_empty());
        assert_eq!(
            reads.load(Ordering::Relaxed),
            file_count,
            "every unmatched file must be read once"
        );
        assert!(
            ticks.load(Ordering::Relaxed) >= 3,
            "expected concurrent Tokio ticker to keep ticking during blocking FLAC scan, got {} ticks",
            ticks.load(Ordering::Relaxed)
        );
    }
}

#[cfg(test)]
mod mb_gate_tests {
    use super::{MbGate, MB_BASE_COOLDOWN, MB_MAX_COOLDOWN, MB_MIN_INTERVAL};
    use std::time::{Duration, Instant};

    #[test]
    fn concurrent_clients_share_one_request_per_interval() {
        let t0 = Instant::now();
        let mut gate = MbGate::new(t0);
        // Tres consultas a la vez (dos descargas + enriquecimiento): turnos
        // escalonados, no tres peticiones en el mismo segundo.
        assert_eq!(gate.reserve(t0), Ok(Duration::ZERO));
        assert_eq!(gate.reserve(t0), Ok(MB_MIN_INTERVAL));
        assert_eq!(gate.reserve(t0), Ok(MB_MIN_INTERVAL * 2));
    }

    #[test]
    fn repeated_busy_answers_back_off_exponentially_up_to_a_cap_and_success_resets() {
        let t0 = Instant::now();
        let mut gate = MbGate::new(t0);
        let mut now = t0;
        let mut cooldowns = Vec::new();
        for _ in 0..7 {
            gate.observe(true, now);
            let Err(remaining) = gate.reserve(now) else {
                panic!("cooldown expected")
            };
            cooldowns.push(remaining);
            now += remaining;
        }
        assert_eq!(cooldowns[0], MB_BASE_COOLDOWN);
        assert_eq!(cooldowns[1], MB_BASE_COOLDOWN * 2);
        assert_eq!(*cooldowns.last().unwrap(), MB_MAX_COOLDOWN);

        gate.observe(false, now);
        gate.observe(true, now);
        assert_eq!(gate.reserve(now), Err(MB_BASE_COOLDOWN));
    }

    #[test]
    fn cooldown_warning_fires_once_per_window_and_resets_for_next_window() {
        let t0 = Instant::now();
        let mut gate = MbGate::new(t0);

        assert_eq!(gate.take_cooldown_warning(t0), None);

        gate.observe(true, t0);
        assert_eq!(gate.take_cooldown_warning(t0), Some(MB_BASE_COOLDOWN));
        // Repeated checks during the same cooldown window must not re-warn.
        assert_eq!(
            gate.take_cooldown_warning(t0 + Duration::from_secs(1)),
            None
        );
        assert_eq!(
            gate.take_cooldown_warning(t0 + Duration::from_secs(2)),
            None
        );

        // Once the first cooldown expires and a new 503 opens a fresh window,
        // warning fires once again for the new window.
        let t1 = t0 + MB_BASE_COOLDOWN + Duration::from_secs(1);
        assert_eq!(gate.cooldown_remaining(t1), None);
        gate.observe(true, t1);
        assert_eq!(gate.take_cooldown_warning(t1), Some(MB_BASE_COOLDOWN * 2));
        assert_eq!(gate.take_cooldown_warning(t1), None);
    }

    #[test]
    fn repeated_one_second_pauses_warn_once_until_a_good_answer() {
        let mut now = Instant::now();
        let mut gate = MbGate::new(now);
        let second = Duration::from_secs(1);
        let mut warnings = 0;
        for _ in 0..5 {
            gate.observe_with_retry_after(true, Some(second), now);
            warnings += usize::from(gate.take_cooldown_warning(now).is_some());
            now += second;
        }
        assert_eq!(warnings, 1);

        gate.observe(false, now);
        gate.observe_with_retry_after(true, Some(second), now);
        assert_eq!(gate.take_cooldown_warning(now), Some(second));
    }

    #[test]
    fn observe_respects_retry_after_header_within_cap() {
        let t0 = Instant::now();
        let mut gate = MbGate::new(t0);
        gate.observe_with_retry_after(true, Some(Duration::from_secs(12)), t0);
        assert_eq!(gate.reserve(t0), Err(Duration::from_secs(12)));

        // Excessive Retry-After is clamped to MB_MAX_COOLDOWN.
        let t1 = t0 + Duration::from_secs(13);
        gate.observe_with_retry_after(true, Some(Duration::from_secs(999)), t1);
        assert_eq!(gate.reserve(t1), Err(MB_MAX_COOLDOWN));
    }

    #[tokio::test]
    async fn lookup_by_isrc_waits_out_short_503_cooldown_and_retries_successfully() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        super::clear_busy_cooldown_for_tests();
        super::clear_musicbrainz_cache();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_srv = hits.clone();
        tokio::spawn(async move {
            for attempt in 0..2 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                hits_srv.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf).await;
                let resp = if attempt == 0 {
                    // Retry-After: 1 keeps the test fast (~1s) while exercising the real wait+retry path.
                    "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 1\r\nContent-Length: 4\r\n\r\nbusy"
                        .to_string()
                } else {
                    let body = r#"{"recordings":[{"id":"11111111-2222-3333-4444-555555555555","title":"Recovered Song"}]}"#;
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let pool = crate::db::test_migrated_memory_pool().await;
        let client = super::MusicBrainzClient::with_db_and_base_url(pool, format!("http://{addr}"));
        let rec = client
            .lookup_by_isrc("ZZ503RETRY01")
            .await
            .expect("transient 503 must wait out cooldown and succeed on retry")
            .expect("recording must be returned after retry");
        assert_eq!(rec.id, "11111111-2222-3333-4444-555555555555");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 2);
        super::clear_busy_cooldown_for_tests();
    }
}

type StubAlbumRow = (i64, String, Option<String>, Option<String>, Option<String>);

/// Copia verificada de la base, una por pasada. `false` si no se pudo.
async fn ensure_stub_backup(db: &sqlx::SqlitePool, backed_up: &mut Option<bool>) -> bool {
    use crate::services::orphan_albums::{backup_and_verify, backup_path_beside};

    if let Some(done) = *backed_up {
        return done;
    }
    let copied = match backup_path_beside(db, "stub_album_link").await {
        Some(target) => backup_and_verify(db, &target).await,
        None => Err("no database file to back up".to_string()),
    };
    if let Err(error) = &copied {
        tracing::warn!(%error, "stub albums left unlinked: no verified backup");
    }
    *backed_up = Some(copied.is_ok());
    copied.is_ok()
}

/// Qué pasó con un stub con UPC en la pasada de todos.
#[derive(Debug, PartialEq, Eq)]
enum UpcStub {
    Linked,
    LeftForReview,
    NoTwin,
}

/// Liga un stub con UPC a su único gemelo seguro, solo con copia verificada de
/// la base; en cualquier otro caso no lo toca.
async fn link_stub_by_upc(
    db: &sqlx::SqlitePool,
    stub_id: i64,
    backed_up: &mut Option<bool>,
) -> Result<UpcStub, String> {
    use crate::services::library_dedup::{self, DedupError, UpcTwinClass};

    let candidate = {
        let mut conn = db
            .acquire()
            .await
            .map_err(|e| format!("DB query failed: {e}"))?;
        library_dedup::empty_upc_candidates(&mut conn, Some(stub_id))
            .await
            .map_err(|e| format!("DB query failed: {e}"))?
            .pop()
    };
    let Some(candidate) = candidate else {
        return Ok(UpcStub::LeftForReview);
    };
    let twin = match (candidate.class, candidate.twins.first()) {
        (UpcTwinClass::NoTwin, _) => return Ok(UpcStub::NoTwin),
        (UpcTwinClass::Linkable, Some(twin)) => twin.id,
        _ => return Ok(UpcStub::LeftForReview),
    };
    if !ensure_stub_backup(db, backed_up).await {
        return Ok(UpcStub::LeftForReview);
    }
    match library_dedup::link_empty_upc_album(db, stub_id, twin).await {
        Ok(()) => Ok(UpcStub::Linked),
        Err(DedupError::Stale) => Ok(UpcStub::LeftForReview),
        Err(error) => Err(error.to_string()),
    }
}

/// El álbum con pistas al que se une un stub: por UPC, o por título y artista
/// cuando `upc_only` es falso (la pasada de todos los stubs). L-75.
async fn stub_merge_target(
    db: &sqlx::SqlitePool,
    stub_id: i64,
    stub_title: &str,
    clean_upc: Option<&str>,
    upc_only: bool,
) -> Option<(i64,)> {
    if let Some(u) = clean_upc {
        sqlx::query_as(
            r#"
            SELECT a.id FROM albums a
            WHERE a.id != ?
              AND LTRIM(a.upc, '0') = ?
              AND a.id IN (
                  SELECT DISTINCT t.album_id FROM tracks t
                  WHERE t.album_id IS NOT NULL
                    AND NOT EXISTS (
                        SELECT 1 FROM track_merges tm
                        WHERE tm.source_track_id = t.id AND tm.status = 'applied'
                    )
              )
            LIMIT 1
            "#,
        )
        .bind(stub_id)
        .bind(u)
        .fetch_optional(db)
        .await
        .unwrap_or(None)
    } else if upc_only {
        None
    } else {
        // Sin UPC, el título solo no identifica: además comparte artista, no
        // tiene ids de proveedor distintos y es el único así.
        let twins: Vec<(i64,)> = sqlx::query_as(
            r#"
            SELECT a.id FROM albums a JOIN albums s ON s.id = ?1
            WHERE a.id != s.id
              AND LOWER(a.title) = LOWER(?2)
              AND a.id IN (
                  SELECT DISTINCT t.album_id FROM tracks t
                  WHERE t.album_id IS NOT NULL
                    AND NOT EXISTS (
                        SELECT 1 FROM track_merges tm
                        WHERE tm.source_track_id = t.id AND tm.status = 'applied'
                    )
              )
              AND EXISTS (
                  SELECT 1 FROM album_artists mine
                  JOIN album_artists theirs ON theirs.artist_id = mine.artist_id
                  JOIN artists ar ON ar.id = mine.artist_id
                  WHERE mine.album_id = s.id AND theirs.album_id = a.id
                    AND LOWER(TRIM(ar.name)) <> 'various artists'
              )
              AND (NULLIF(s.spotify_id, '') IS NULL OR NULLIF(a.spotify_id, '') IS NULL
                   OR s.spotify_id = a.spotify_id)
              AND (NULLIF(s.tidal_id, '') IS NULL OR NULLIF(a.tidal_id, '') IS NULL
                   OR s.tidal_id = a.tidal_id)
              AND (NULLIF(s.qobuz_id, '') IS NULL OR NULLIF(a.qobuz_id, '') IS NULL
                   OR s.qobuz_id = a.qobuz_id)
              AND (NULLIF(s.musicbrainz_id, '') IS NULL OR NULLIF(a.musicbrainz_id, '') IS NULL
                   OR s.musicbrainz_id = a.musicbrainz_id)
            LIMIT 2
            "#,
        )
        .bind(stub_id)
        .bind(stub_title)
        .fetch_all(db)
        .await
        .unwrap_or_default();
        match twins.as_slice() {
            [twin] => Some(*twin),
            _ => None,
        }
    }
}

#[cfg(test)]
mod stub_album_link_tests {
    use super::MusicBrainzClient;

    /// #789: un álbum favorito sin pistas propias pero con una enlazada por la
    /// fusión de duplicados no se trata como stub; ni se borra ni pierde el
    /// enlace (ni se pide su lista de pistas a MusicBrainz).
    #[tokio::test]
    async fn un_album_con_pistas_enlazadas_no_es_un_stub() {
        let db = crate::db::test_migrated_memory_pool().await;
        let populated: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Mismo título') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        let linked: i64 = sqlx::query_scalar(
            "INSERT INTO albums (title, is_favorite) VALUES ('Mismo título', 1) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let track: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id) VALUES ('Pista', ?) RETURNING id",
        )
        .bind(populated)
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO track_album_links (track_id, album_id) VALUES (?, ?)")
            .bind(track)
            .bind(linked)
            .execute(&db)
            .await
            .unwrap();

        let report = MusicBrainzClient::new()
            .hydrate_stub_albums(&db)
            .await
            .unwrap();

        assert_eq!(report.total_processed, 0);
        assert_eq!(report.duplicate_stubs_merged, 0);
        let links: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM track_album_links WHERE album_id = ?")
                .bind(linked)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(links, 1);
    }

    /// L-75: rellenar un solo álbum no lo une a otro por el título; con el
    /// mismo UPC dice cuál es, sin fusionar ni borrar.
    #[tokio::test]
    async fn rellenar_un_album_solo_se_une_por_upc() {
        let db = crate::db::test_migrated_memory_pool().await;
        let populated: i64 = sqlx::query_scalar(
            "INSERT INTO albums (title, upc) VALUES ('Greatest Hits', '00123') RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO tracks (title, album_id) VALUES ('Pista', ?)")
            .bind(populated)
            .execute(&db)
            .await
            .unwrap();
        let same_title: i64 = sqlx::query_scalar(
            "INSERT INTO albums (title, is_favorite, upc) VALUES ('Greatest Hits', 1, '999') RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let same_upc: i64 = sqlx::query_scalar(
            "INSERT INTO albums (title, is_favorite, upc) VALUES ('Otro', 1, '123') RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        // Sin red: solo la elección del destino. Con un título igual y otro
        // UPC, rellenar un álbum suelto no lo une a nada.
        assert_eq!(
            super::stub_merge_target(&db, same_title, "Greatest Hits", Some("999"), true).await,
            None
        );
        assert_eq!(
            super::stub_merge_target(&db, same_title, "Greatest Hits", None, true).await,
            None
        );
        // Sin artista en común, la pasada de todos tampoco une por título.
        assert_eq!(
            super::stub_merge_target(&db, same_title, "Greatest Hits", None, false).await,
            None
        );
        for sql in [
            "INSERT INTO artists (id, name) VALUES (1, 'Band')",
            "INSERT INTO album_artists (album_id, artist_id) SELECT id, 1 FROM albums",
        ] {
            sqlx::query(sql).execute(&db).await.expect(sql);
        }
        assert_eq!(
            super::stub_merge_target(&db, same_title, "Greatest Hits", None, false).await,
            Some((populated,))
        );

        let client = MusicBrainzClient::new();
        let report = client.hydrate_stub_album(&db, same_upc).await.unwrap();
        assert_eq!(report.total_processed, 1);
        assert_eq!(report.same_album_id, Some(populated));
        assert_eq!(report.duplicate_stubs_merged, 0);
        let kept: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums WHERE id = ?")
            .bind(same_upc)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(kept, 1, "desde un clic no se borra el stub");
    }

    /// L-75: desde la ficha también se procesa un álbum vacío que no es
    /// favorito (antes la pasada lo saltaba y la ficha culpaba a MusicBrainz).
    #[tokio::test]
    async fn rellenar_un_album_no_favorito_tambien_lo_procesa() {
        let db = crate::db::test_migrated_memory_pool().await;
        let populated: i64 =
            sqlx::query_scalar("INSERT INTO albums (title, upc) VALUES ('X', '777') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        sqlx::query("INSERT INTO tracks (title, album_id) VALUES ('t', ?)")
            .bind(populated)
            .execute(&db)
            .await
            .unwrap();
        let not_favorite: i64 = sqlx::query_scalar(
            "INSERT INTO albums (title, upc, is_favorite) VALUES ('X', '777', 0) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let report = MusicBrainzClient::new()
            .hydrate_stub_album(&db, not_favorite)
            .await
            .unwrap();
        assert_eq!(report.total_processed, 1);
        assert_eq!(report.same_album_id, Some(populated));
    }

    async fn file_db(dir: &std::path::Path) -> sqlx::SqlitePool {
        crate::db::test_migrated_file_pool(&dir.join("library.db")).await
    }

    async fn run(db: &sqlx::SqlitePool, sql: &str) {
        sqlx::query(sql).execute(db).await.expect(sql);
    }

    async fn album_ids(db: &sqlx::SqlitePool) -> Vec<i64> {
        sqlx::query_scalar("SELECT id FROM albums ORDER BY id")
            .fetch_all(db)
            .await
            .unwrap()
    }

    /// Un favorito vacío con UPC y su gemelo con pistas (1 ← 2).
    const UPC_PAIR: [&str; 3] = [
        "INSERT INTO albums (id, title, upc) VALUES (1, 'Twin', '00123')",
        "INSERT INTO tracks (title, album_id) VALUES ('t', 1)",
        "INSERT INTO albums (id, title, upc, is_favorite) VALUES (2, 'Stub', '123', 1)",
    ];

    /// ADR-0027 §6: la pasada de todos liga un stub con UPC solo a su gemelo
    /// exacto y después de copiar la base.
    #[tokio::test]
    async fn la_pasada_liga_por_upc_exacto_con_copia() {
        let dir = tempfile::tempdir().unwrap();
        let db = file_db(dir.path()).await;
        for sql in UPC_PAIR {
            run(&db, sql).await;
        }

        let report = MusicBrainzClient::new()
            .hydrate_stub_albums(&db)
            .await
            .unwrap();

        assert_eq!(report.duplicate_stubs_merged, 1);
        assert_eq!(album_ids(&db).await, [1]);
        let favorite: bool = sqlx::query_scalar("SELECT is_favorite FROM albums WHERE id = 1")
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(favorite);
        let copies = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".db.bak"))
            .count();
        assert_eq!(copies, 1);
    }

    #[tokio::test]
    async fn la_pasada_no_toca_un_upc_sin_copia_ni_ambiguo() {
        // Sin archivo que copiar.
        let memory = crate::db::test_migrated_memory_pool().await;
        for sql in UPC_PAIR {
            run(&memory, sql).await;
        }
        // Ids de proveedor en conflicto.
        let dir = tempfile::tempdir().unwrap();
        let conflict = file_db(dir.path()).await;
        for sql in UPC_PAIR {
            run(&conflict, sql).await;
        }
        run(&conflict, "UPDATE albums SET qobuz_id = 'q' || id").await;

        for db in [&memory, &conflict] {
            let report = MusicBrainzClient::new()
                .hydrate_stub_albums(db)
                .await
                .unwrap();
            assert_eq!(report.total_processed, 1);
            assert_eq!(report.duplicate_stubs_merged, 0);
            assert_eq!(album_ids(db).await, [1, 2]);
        }
    }

    /// Mismo título y otro UPC: antes de ADR-0027 §6 se podía unir por título.
    #[tokio::test]
    async fn la_pasada_no_une_por_titulo_un_album_con_upc() {
        let dir = tempfile::tempdir().unwrap();
        let db = file_db(dir.path()).await;
        for sql in [
            "INSERT INTO albums (id, title, upc) VALUES (1, 'Hits', '111')",
            "INSERT INTO tracks (title, album_id) VALUES ('t', 1)",
            "INSERT INTO albums (id, title, upc, is_favorite) VALUES (2, 'Hits', '222', 1)",
            // Solo ceros: hay código escrito aunque no identifique nada.
            "INSERT INTO albums (id, title, upc, is_favorite) VALUES (3, 'Hits', '000', 1)",
        ] {
            run(&db, sql).await;
        }
        // Sin red: MusicBrainz responde «ocupado» al momento.
        super::force_busy_cooldown_for_tests();

        let report = MusicBrainzClient::new()
            .hydrate_stub_albums(&db)
            .await
            .unwrap();

        assert_eq!(report.duplicate_stubs_merged, 0);
        assert_eq!(album_ids(&db).await, [1, 2, 3]);
    }

    /// Un favorito vacío sin UPC (2) y un álbum con pistas del mismo título (1).
    async fn title_pair(db: &sqlx::SqlitePool, second_artist: &str) {
        for sql in [
            "INSERT INTO artists (id, name) VALUES (1, 'Band'), (2, 'Other')",
            "INSERT INTO albums (id, title) VALUES (1, 'Hits')",
            "INSERT INTO tracks (title, album_id) VALUES ('t', 1)",
            "INSERT INTO albums (id, title, is_favorite, qobuz_id) VALUES (2, 'Hits', 1, 'q2')",
            "INSERT INTO album_artists (album_id, artist_id) VALUES (1, 1)",
        ] {
            run(db, sql).await;
        }
        run(
            db,
            &format!("INSERT INTO album_artists (album_id, artist_id) VALUES (2, {second_artist})"),
        )
        .await;
    }

    #[tokio::test]
    async fn la_pasada_une_por_titulo_solo_el_mismo_artista_y_con_copia() {
        let dir = tempfile::tempdir().unwrap();
        let db = file_db(dir.path()).await;
        title_pair(&db, "1").await;

        let report = MusicBrainzClient::new()
            .hydrate_stub_albums(&db)
            .await
            .unwrap();

        assert_eq!(report.duplicate_stubs_merged, 1);
        assert_eq!(album_ids(&db).await, [1]);
        let kept: (bool, Option<String>) =
            sqlx::query_as("SELECT is_favorite, qobuz_id FROM albums WHERE id = 1")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(kept, (true, Some("q2".to_string())));
        let copies = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".db.bak"))
            .count();
        assert_eq!(copies, 1);
    }

    #[tokio::test]
    async fn la_pasada_no_une_por_titulo_otro_artista_ni_sin_copia() {
        let dir = tempfile::tempdir().unwrap();
        let other_artist = file_db(dir.path()).await;
        title_pair(&other_artist, "2").await;
        let no_file = crate::db::test_migrated_memory_pool().await;
        title_pair(&no_file, "1").await;
        // Sin red: MusicBrainz responde «ocupado» al momento.
        super::force_busy_cooldown_for_tests();

        for db in [&other_artist, &no_file] {
            let report = MusicBrainzClient::new()
                .hydrate_stub_albums(db)
                .await
                .unwrap();
            assert_eq!(report.duplicate_stubs_merged, 0);
            assert_eq!(album_ids(db).await, [1, 2]);
        }
    }

    /// L-75: un álbum cuyas pistas están todas plegadas en otras (fusión
    /// vigente) no cuenta como «ya tiene pistas».
    #[tokio::test]
    async fn un_album_con_solo_pistas_plegadas_no_es_destino() {
        let db = crate::db::test_migrated_memory_pool().await;
        let folded_album: i64 =
            sqlx::query_scalar("INSERT INTO albums (title, upc) VALUES ('A', '555') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        let other_album: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('B') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        let source: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title, album_id) VALUES ('x', ?) RETURNING id")
                .bind(folded_album)
                .fetch_one(&db)
                .await
                .unwrap();
        let target: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title, album_id) VALUES ('x', ?) RETURNING id")
                .bind(other_album)
                .fetch_one(&db)
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json) VALUES (?, ?, 'isrc', '{}')",
        )
        .bind(source)
        .bind(target)
        .execute(&db)
        .await
        .unwrap();
        assert_eq!(
            super::stub_merge_target(&db, 999, "A", Some("555"), true).await,
            None
        );
    }
}

//! Almacén de versiones de letras (LY08a, issue #404; ADR-0018 decisiones 1-3).
//!
//! Una **Versión de letra** vive en `lyrics_versions`. Su hueco es (pista,
//! Fuente de letras, idioma, formato) y dentro de él conviven varias versiones:
//! la huella SHA-256 del contenido las distingue. El formato describe el
//! contenido y forma parte del hueco; el orden de llegada no identifica nada.
//! La migración 0121 crea el almacén sin tocar `lyrics`; la lectura en unión,
//! la regla de Versión activa y el pin de lectura son #411.
//!
//! Este módulo es la única puerta de escritura del almacén nuevo: normaliza la
//! identidad (minúsculas, sin espacios sobrantes, `und` para idioma
//! desconocido), calcula la huella y hace idempotente la repetición de una
//! observación. También resuelve la **Versión activa** sobre la unión del
//! almacén nuevo con las filas del antiguo, que no se migran (ADR-0018).
//!
//! ```text
//! identidad de una versión:
//!   (track_id, provider_id, language, format) + content_hash
//!
//! Versión activa (LY08b, issue #411):
//!   pin → sync_level (más fino gana) → idioma preferido → voces y coros
//!       → prioridad de Fuente
//! ```
//!
//! `provider_id` es el identificador canónico del catálogo de Fuentes
//! (`lyrics_provider_settings.provider_id`), no el nombre de presentación que
//! guarda `lyrics.source`. El pin (`pinned_at`) vive en la fila de la versión y
//! el índice parcial de la migración garantiza como mucho uno por pista. Fijar
//! una fila histórica la materializa como versión ([`pin_candidate`]) para que
//! el pin congele el contenido y el re-fetch no lo degrade.
//!
//! Las filas antiguas de `lyrics` se proyectan a la misma forma con
//! [`legacy_provider_id`] (etiquetas y hosts históricos → id canónico) y con el
//! Nivel de sincronía que la fila ya guardaba; cuando falta, se infiere de la
//! forma más conservadora (`lrc`/`ttml` → `line`, el resto → `none`) y nunca se
//! usa el formato como criterio de prioridad.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Executor, FromRow, Sqlite, SqliteConnection, SqlitePool};

/// Idioma de una versión cuando ninguna evidencia permite determinarlo.
pub const UNKNOWN_LANGUAGE: &str = "und";

/// Niveles de sincronía aceptados por el esquema, del más fino al más grueso.
pub const SYNC_LEVELS: [&str; 4] = ["syllable", "word", "line", "none"];

/// Rango de orden del Nivel de sincronía: menor gana (más fino primero).
pub fn sync_level_rank(level: &str) -> u8 {
    match level {
        "syllable" => 0,
        "word" => 1,
        "line" => 2,
        _ => 3,
    }
}

/// Etiquetas y hosts con los que el almacén antiguo ha guardado la Fuente.
/// `lyrics.source` nunca fue canónico: unas rutas escribieron el nombre de
/// presentación (`Apple Music TTML`) y otras el host (`lrclib.net`). La unión
/// los traduce al `provider_id` del catálogo para que la prioridad de Fuente
/// signifique lo mismo en ambos almacenes. El orden importa: las etiquetas
/// específicas van antes que sus prefijos.
const LEGACY_PROVIDER_ALIASES: &[(&str, &str)] = &[
    ("lrclib plain", "lrclib_plain"),
    ("lrclib.net", "lrclib_synced"),
    ("lrclib", "lrclib_synced"),
    ("musixmatch richsync", "musixmatch_richsync"),
    ("musixmatch plain", "musixmatch_plain"),
    ("musixmatch.com", "musixmatch_richsync"),
    ("netease cloud music", "netease_synced"),
    ("music.163.com", "netease_synced"),
    ("netease", "netease_synced"),
    ("apple music ttml", "apple_music_ttml"),
    ("apple music", "apple_music_ttml"),
    ("music.apple.com", "apple_music_ttml"),
    ("kugou karaoke krc", "kugou"),
    ("kugou.com", "kugou"),
    ("kugou", "kugou"),
    ("lyricsplus karaoke", "lyricsplus"),
    ("lyricsplus-api.vercel.app", "lyricsplus"),
    ("unison.betterlyrics.org", "unison"),
    ("unison", "unison"),
    ("qq music", "qqmusic"),
    ("y.qq.com", "qqmusic"),
    ("spotify color lyrics", "spotify_color"),
    ("spotify.com", "spotify_color"),
    ("tekstowo.pl", "tekstowo_plain"),
    ("tekstowo plain", "tekstowo_plain"),
    ("tekstowo", "tekstowo_plain"),
    ("ultrastar karaoke", "ultrastar"),
    ("usdb.animux.de", "ultrastar"),
    ("ultrastar", "ultrastar"),
];

/// Identificador canónico de una Fuente histórica. Reconoce las etiquetas y
/// hosts que el almacén antiguo escribió; cualquier otro valor se normaliza
/// (minúsculas, sin espacios sobrantes) porque es lo único que el CHECK del
/// esquema exige y porque inventar una prioridad sería peor que no tenerla.
pub fn legacy_provider_id(label: &str) -> String {
    let normalised = label.trim().to_ascii_lowercase();
    if normalised.is_empty() {
        return "unknown".to_string();
    }
    // Algunas rutas ya escriben el id canónico (`lrclib_plain`): no debe pasar
    // por los alias de presentación, donde `lrclib` arrastraría a `_synced`.
    if syncify_lyrics_engine::LYRICS_SOURCE_IDS.contains(&normalised.as_str()) {
        return normalised;
    }
    for (alias, provider_id) in LEGACY_PROVIDER_ALIASES {
        if normalised == *alias {
            return (*provider_id).to_string();
        }
    }
    for (alias, provider_id) in LEGACY_PROVIDER_ALIASES {
        if normalised.contains(alias) {
            return (*provider_id).to_string();
        }
    }
    normalised
}

/// Origen de una candidata: el almacén nuevo o una fila histórica de `lyrics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricsVersionOrigin {
    Version,
    Legacy,
}

/// Una candidata de la unión, normalizada al vocabulario de versiones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedLyricsVersion {
    pub origin: LyricsVersionOrigin,
    /// Id local de su almacén. Para la UI se expone con [`Self::wire_id`].
    pub id: i64,
    pub track_id: i64,
    pub provider_id: String,
    /// Etiqueta tal como la guardó el almacén de origen.
    pub source: String,
    pub language: String,
    pub format: String,
    pub sync_level: String,
    pub content: String,
    pub content_hash: String,
    pub embedded_in_file: i64,
    pub obtained_at: String,
    pub pinned_at: Option<String>,
    /// TTML canónico de la versión (ADR-0031); solo lo trae el almacén nuevo.
    pub vocal_ttml: Option<String>,
    /// El TTML distingue cantantes o coros (no solo lleva un crédito).
    pub vocal_roles: bool,
}

impl UnifiedLyricsVersion {
    /// Id estable para la frontera IPC sin colisiones entre almacenes: las
    /// filas históricas conservan su id positivo y las versiones nuevas usan
    /// el negativo. `#189` es libre de sustituir esta codificación cuando la
    /// UI hable directamente de versiones.
    pub fn wire_id(&self) -> i64 {
        match self.origin {
            LyricsVersionOrigin::Version => -self.id,
            LyricsVersionOrigin::Legacy => self.id,
        }
    }
}

/// Una fila del almacén de versiones, tal como la leen los consumidores.
#[derive(Debug, Clone, PartialEq, Eq, FromRow, Serialize, Deserialize)]
pub struct LyricsVersion {
    pub id: i64,
    pub track_id: i64,
    pub provider_id: String,
    pub language: String,
    pub format: String,
    pub sync_level: String,
    pub content: String,
    pub content_hash: String,
    pub embedded_in_file: i64,
    pub obtained_at: String,
    /// `None` salvo que esta versión sea el Pin de la pista.
    pub pinned_at: Option<String>,
    /// TTML canónico (ADR-0031). Las lecturas de listado no lo piden.
    #[sqlx(default)]
    pub vocal_ttml: Option<String>,
}

/// Datos de una observación nueva. La huella se calcula aquí a partir de
/// `content`; el llamador no puede inventarla.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLyricsVersion {
    pub track_id: i64,
    pub provider_id: String,
    /// Etiqueta BCP 47; `None` o vacío se guardan como [`UNKNOWN_LANGUAGE`].
    pub language: Option<String>,
    pub format: String,
    /// `None` o vacío se guarda como `none` (sin timings).
    pub sync_level: Option<String>,
    pub content: String,
    pub embedded_in_file: bool,
}

/// SHA-256 del contenido en hexadecimal minúscula: la misma forma que exige el
/// CHECK de la migración 0121.
pub fn content_hash(content: &str) -> String {
    format!("{:x}", Sha256::digest(content.as_bytes()))
}

fn canonical_identity(value: &str, field: &str) -> Result<String, String> {
    let normalised = value.trim().to_ascii_lowercase();
    if normalised.is_empty() {
        return Err(format!("lyrics version {field} is empty"));
    }
    Ok(normalised)
}

fn canonical_language(language: Option<&str>) -> Result<String, String> {
    match language.map(str::trim).filter(|value| !value.is_empty()) {
        None => Ok(UNKNOWN_LANGUAGE.to_string()),
        Some(value) => canonical_identity(value, "language"),
    }
}

fn canonical_sync_level(sync_level: Option<&str>) -> Result<String, String> {
    let normalised = match sync_level.map(str::trim).filter(|value| !value.is_empty()) {
        None => "none".to_string(),
        Some(value) => value.to_ascii_lowercase(),
    };
    if SYNC_LEVELS.contains(&normalised.as_str()) {
        Ok(normalised)
    } else {
        Err(format!(
            "lyrics version sync_level '{normalised}' is not one of {SYNC_LEVELS:?}"
        ))
    }
}

/// Guarda una observación y devuelve la fila resultante.
///
/// Repetir la misma observación (misma identidad y mismo contenido) es
/// idempotente: conserva `id` y `obtained_at` y solo refresca el Nivel de
/// sincronía y la marca de embebido. Un contenido distinto en el mismo hueco
/// crea otra versión, que es el caso que el almacén antiguo no podía guardar.
pub async fn record_version(
    db: &SqlitePool,
    version: &NewLyricsVersion,
) -> Result<LyricsVersion, String> {
    record_version_with(db, version).await
}

/// Igual que [`record_version`], sobre cualquier ejecutor (pool o transacción).
/// La escritura nueva comparte camino entre la ruta de comandos y los
/// pipelines para que la identidad canónica no se duplique.
pub async fn record_version_with<'e, E>(
    executor: E,
    version: &NewLyricsVersion,
) -> Result<LyricsVersion, String>
where
    E: Executor<'e, Database = Sqlite>,
{
    insert_version(executor, version, None).await
}

/// `vocal_ttml` acompaña al contenido; repetir la observación sin él no borra
/// el que ya tenía.
async fn insert_version<'e, E>(
    executor: E,
    version: &NewLyricsVersion,
    vocal_ttml: Option<&str>,
) -> Result<LyricsVersion, String>
where
    E: Executor<'e, Database = Sqlite>,
{
    let provider_id = canonical_identity(&version.provider_id, "provider_id")?;
    let language = canonical_language(version.language.as_deref())?;
    let format = canonical_identity(&version.format, "format")?;
    let sync_level = canonical_sync_level(version.sync_level.as_deref())?;
    let hash = content_hash(&version.content);
    // Volver a guardar un texto propio anterior lo hace otra vez el más
    // reciente. Con milisegundos: dos guardados seguidos no empatan.
    let user_save = i64::from(is_user_source(&provider_id));

    sqlx::query_as::<_, LyricsVersion>(
        r#"
        INSERT INTO lyrics_versions
            (track_id, provider_id, language, format, sync_level, content,
             content_hash, embedded_in_file, obtained_at, vocal_ttml)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?,
                CASE WHEN ? THEN STRFTIME('%Y-%m-%d %H:%M:%f', 'now')
                     ELSE CURRENT_TIMESTAMP END, ?)
        ON CONFLICT(track_id, provider_id, language, format, content_hash)
        DO UPDATE SET
            sync_level = excluded.sync_level,
            embedded_in_file = excluded.embedded_in_file,
            obtained_at = CASE WHEN ? THEN excluded.obtained_at
                               ELSE lyrics_versions.obtained_at END,
            vocal_ttml = COALESCE(excluded.vocal_ttml, lyrics_versions.vocal_ttml)
        RETURNING id, track_id, provider_id, language, format, sync_level, content,
                  content_hash, embedded_in_file, obtained_at, pinned_at, vocal_ttml
        "#,
    )
    .bind(version.track_id)
    .bind(&provider_id)
    .bind(&language)
    .bind(&format)
    .bind(&sync_level)
    .bind(&version.content)
    .bind(&hash)
    .bind(i64::from(version.embedded_in_file))
    .bind(user_save)
    .bind(vocal_ttml)
    .bind(user_save)
    .fetch_one(executor)
    .await
    .map_err(|e| format!("lyrics version write failed: {e}"))
}

/// Registra en el almacén de versiones una observación que la ruta histórica
/// acaba de escribir en `lyrics`. Es el puente de LY08b mientras el almacén
/// antiguo siga recibiendo escrituras: la identidad se deriva de la etiqueta
/// de Fuente y el contenido conserva su Nivel de sincronía.
pub async fn record_legacy_observation<'e, E>(
    executor: E,
    track_id: i64,
    source_label: &str,
    language: Option<&str>,
    format: &str,
    sync_level: Option<&str>,
    content: &str,
    embedded_in_file: bool,
) -> Result<LyricsVersion, String>
where
    E: Executor<'e, Database = Sqlite>,
{
    record_legacy_observation_with_vocals(
        executor,
        track_id,
        source_label,
        language,
        format,
        sync_level,
        content,
        embedded_in_file,
        None,
    )
    .await
}

/// [`record_legacy_observation`] con el TTML canónico de la letra, si lo hay.
pub async fn record_legacy_observation_with_vocals<'e, E>(
    executor: E,
    track_id: i64,
    source_label: &str,
    language: Option<&str>,
    format: &str,
    sync_level: Option<&str>,
    content: &str,
    embedded_in_file: bool,
    vocal_ttml: Option<&str>,
) -> Result<LyricsVersion, String>
where
    E: Executor<'e, Database = Sqlite>,
{
    let version = NewLyricsVersion {
        track_id,
        provider_id: legacy_provider_id(source_label),
        language: language.map(str::to_string),
        format: format.to_string(),
        sync_level: sync_level.map(str::to_string),
        content: content.to_string(),
        embedded_in_file,
    };
    insert_version(executor, &version, vocal_ttml).await
}

/// Historial de una pista, de la observación más reciente a la más antigua.
pub async fn list_versions(db: &SqlitePool, track_id: i64) -> Result<Vec<LyricsVersion>, String> {
    sqlx::query_as::<_, LyricsVersion>(
        r#"
        SELECT id, track_id, provider_id, language, format, sync_level, content,
               content_hash, embedded_in_file, obtained_at, pinned_at
        FROM lyrics_versions
        WHERE track_id = ?
        ORDER BY obtained_at DESC, id DESC
        "#,
    )
    .bind(track_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("lyrics version read failed: {e}"))
}

/// La versión fijada por el usuario, si hay Pin.
pub async fn pinned_version(
    db: &SqlitePool,
    track_id: i64,
) -> Result<Option<LyricsVersion>, String> {
    sqlx::query_as::<_, LyricsVersion>(
        r#"
        SELECT id, track_id, provider_id, language, format, sync_level, content,
               content_hash, embedded_in_file, obtained_at, pinned_at
        FROM lyrics_versions
        WHERE track_id = ? AND pinned_at IS NOT NULL
        "#,
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("lyrics version pin read failed: {e}"))
}

/// Fija una versión de la pista y retira el Pin anterior. La comprobación de
/// pertenencia y el cambio van en la misma transacción: una versión de otra
/// pista no deja la pista sin Pin.
pub async fn pin_version(
    db: &SqlitePool,
    track_id: i64,
    version_id: i64,
) -> Result<LyricsVersion, String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("lyrics version pin write failed: {e}"))?;
    let pinned = pin_version_with(&mut tx, track_id, version_id).await?;
    tx.commit()
        .await
        .map_err(|e| format!("lyrics version pin write failed: {e}"))?;
    Ok(pinned)
}

/// Cuerpo de [`pin_version`] sobre una conexión ya transaccionada. Recibe la
/// conexión y no el ejecutor genérico porque fija el Pin en tres pasos que
/// deben compartir la misma transacción con quien materializa la versión.
async fn pin_version_with(
    conn: &mut SqliteConnection,
    track_id: i64,
    version_id: i64,
) -> Result<LyricsVersion, String> {
    let belongs: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM lyrics_versions WHERE id = ? AND track_id = ?")
            .bind(version_id)
            .bind(track_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| format!("lyrics version pin read failed: {e}"))?;
    if belongs.is_none() {
        return Err(format!(
            "lyrics version {version_id} does not belong to track {track_id}"
        ));
    }

    sqlx::query(
        "UPDATE lyrics_versions SET pinned_at = NULL \
         WHERE track_id = ? AND pinned_at IS NOT NULL",
    )
    .bind(track_id)
    .execute(&mut *conn)
    .await
    .map_err(|e| format!("lyrics version pin write failed: {e}"))?;

    sqlx::query("UPDATE lyrics_versions SET pinned_at = datetime('now') WHERE id = ?")
        .bind(version_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("lyrics version pin write failed: {e}"))?;

    sqlx::query_as::<_, LyricsVersion>(
        r#"
        SELECT id, track_id, provider_id, language, format, sync_level, content,
               content_hash, embedded_in_file, obtained_at, pinned_at, vocal_ttml
        FROM lyrics_versions
        WHERE id = ?
        "#,
    )
    .bind(version_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| format!("lyrics version pin read failed: {e}"))
}

/// Fija la versión que un consumidor señala con su id de frontera
/// ([`UnifiedLyricsVersion::wire_id`]): negativo para el almacén de versiones,
/// positivo para una fila histórica de `lyrics`.
///
/// Una fila histórica todavía se reescribe en su sitio (misma fila, contenido
/// nuevo) en cada re-fetch, así que un Pin que la apuntara seguiría al
/// contenido nuevo y se degradaría. Fijarla la **materializa** en el almacén de
/// versiones dentro de la misma transacción, con la identidad canónica y el
/// contenido del momento: el Pin queda congelado en esa observación y los
/// re-fetch posteriores crean o refrescan sus propias versiones sin tocarlo.
/// Es una escritura explícita del usuario sobre una fila, no una migración del
/// almacén antiguo (ADR-0018 decisión 3).
pub async fn pin_candidate(
    db: &SqlitePool,
    track_id: i64,
    wire_id: i64,
) -> Result<UnifiedLyricsVersion, String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("lyrics version pin write failed: {e}"))?;

    let version_id = if wire_id < 0 {
        wire_id
            .checked_neg()
            .ok_or_else(|| format!("lyrics version wire id {wire_id} is out of range"))?
    } else {
        let row: Option<LegacyLyricsRow> = sqlx::query_as(
            r#"
            SELECT id, track_id, format, sync_level, source, content, language,
                   embedded_in_file, created_at
            FROM lyrics
            WHERE id = ? AND track_id = ?
            "#,
        )
        .bind(wire_id)
        .bind(track_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("lyrics legacy pin read failed: {e}"))?;
        let Some(row) = row else {
            return Err(format!(
                "lyrics row {wire_id} does not belong to track {track_id}"
            ));
        };
        let candidate = legacy_to_unified(row);
        let materialised = record_version_with(
            &mut *tx,
            &NewLyricsVersion {
                track_id,
                provider_id: candidate.provider_id,
                language: Some(candidate.language),
                format: candidate.format,
                sync_level: Some(candidate.sync_level),
                content: candidate.content,
                embedded_in_file: candidate.embedded_in_file != 0,
            },
        )
        .await?;
        materialised.id
    };

    let pinned = pin_version_with(&mut tx, track_id, version_id).await?;
    tx.commit()
        .await
        .map_err(|e| format!("lyrics version pin write failed: {e}"))?;
    Ok(version_to_unified(track_id, pinned))
}

/// Retira el Pin de la pista. Devuelve `true` si había uno.
pub async fn clear_pin(db: &SqlitePool, track_id: i64) -> Result<bool, String> {
    let result = sqlx::query(
        "UPDATE lyrics_versions SET pinned_at = NULL \
         WHERE track_id = ? AND pinned_at IS NOT NULL",
    )
    .bind(track_id)
    .execute(db)
    .await
    .map_err(|e| format!("lyrics version pin write failed: {e}"))?;
    Ok(result.rows_affected() > 0)
}

// ==============================================
// LECTURA EN UNIÓN Y VERSIÓN ACTIVA (LY08b, #411)
// ==============================================

/// Fila histórica de `lyrics` proyectada a la unión.
#[derive(Debug, FromRow)]
struct LegacyLyricsRow {
    id: i64,
    track_id: i64,
    format: String,
    sync_level: Option<String>,
    source: Option<String>,
    content: String,
    language: Option<String>,
    embedded_in_file: Option<i64>,
    created_at: Option<String>,
}

fn normalize_language(language: Option<&str>) -> Option<String> {
    language
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase)
}

/// Nivel de sincronía de una fila histórica. La fila puede no traerlo; en ese
/// caso se infiere de la forma del contenido (`lrc`/`ttml` suelen llevar
/// timings) y **nunca** se usa el formato para ordenar candidatas.
fn legacy_sync_level(sync_level: Option<&str>, format: &str) -> String {
    match sync_level.map(str::trim).filter(|value| !value.is_empty()) {
        Some(level) if SYNC_LEVELS.contains(&level.to_ascii_lowercase().as_str()) => {
            level.to_ascii_lowercase()
        }
        Some(_) => "none".to_string(),
        None => match format.to_ascii_lowercase().as_str() {
            "lrc" | "ttml" => "line".to_string(),
            _ => "none".to_string(),
        },
    }
}

fn legacy_to_unified(row: LegacyLyricsRow) -> UnifiedLyricsVersion {
    let source = row.source.unwrap_or_default();
    let format = row.format.trim().to_ascii_lowercase();
    let language =
        normalize_language(row.language.as_deref()).unwrap_or_else(|| UNKNOWN_LANGUAGE.to_string());
    UnifiedLyricsVersion {
        origin: LyricsVersionOrigin::Legacy,
        id: row.id,
        track_id: row.track_id,
        provider_id: legacy_provider_id(&source),
        source,
        language,
        sync_level: legacy_sync_level(row.sync_level.as_deref(), &format),
        content_hash: content_hash(&row.content),
        format,
        content: row.content,
        embedded_in_file: row.embedded_in_file.unwrap_or(0),
        obtained_at: row.created_at.unwrap_or_default(),
        pinned_at: None,
        vocal_ttml: None,
        vocal_roles: false,
    }
}

fn version_to_unified(track_id: i64, version: LyricsVersion) -> UnifiedLyricsVersion {
    let vocal_roles = version.vocal_ttml.as_deref().is_some_and(|ttml| {
        syncify_lyrics_domain::VocalLyrics::parse_ttml(ttml).is_ok_and(|vocals| vocals.has_roles())
    });
    UnifiedLyricsVersion {
        origin: LyricsVersionOrigin::Version,
        id: version.id,
        track_id,
        provider_id: version.provider_id.clone(),
        source: version.provider_id,
        language: version.language,
        format: version.format,
        sync_level: version.sync_level,
        content: version.content,
        content_hash: version.content_hash,
        embedded_in_file: version.embedded_in_file,
        obtained_at: version.obtained_at,
        pinned_at: version.pinned_at,
        vocal_ttml: version.vocal_ttml,
        vocal_roles,
    }
}

/// Candidatas de la unión para una pista, sin duplicar la misma observación:
/// si el almacén nuevo ya contiene el mismo contenido que una fila histórica,
/// la histórica no se repite. El orden es el de observación más reciente.
pub async fn list_unified_versions(
    db: &SqlitePool,
    track_id: i64,
) -> Result<Vec<UnifiedLyricsVersion>, String> {
    let versions: Vec<LyricsVersion> = sqlx::query_as(
        r#"
        SELECT id, track_id, provider_id, language, format, sync_level, content,
               content_hash, embedded_in_file, obtained_at, pinned_at, vocal_ttml
        FROM lyrics_versions
        WHERE track_id = ?
        ORDER BY obtained_at DESC, id DESC
        "#,
    )
    .bind(track_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("lyrics version read failed: {e}"))?;

    // Clave de la observación dual-escrita: la identidad canónica completa. Dos
    // Fuentes distintas con el mismo texto siguen siendo versiones distintas.
    let known: std::collections::HashSet<(String, String, String, String)> = versions
        .iter()
        .map(|v| {
            (
                v.provider_id.clone(),
                v.language.clone(),
                v.format.clone(),
                v.content_hash.clone(),
            )
        })
        .collect();
    let mut candidates: Vec<UnifiedLyricsVersion> = versions
        .into_iter()
        .map(|version| version_to_unified(track_id, version))
        .collect();

    let legacy: Vec<LegacyLyricsRow> = sqlx::query_as(
        r#"
        SELECT id, track_id, format, sync_level, source, content, language,
               embedded_in_file, created_at
        FROM lyrics
        WHERE track_id = ?
        ORDER BY created_at DESC, id DESC
        "#,
    )
    .bind(track_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("lyrics legacy read failed: {e}"))?;

    for row in legacy {
        let candidate = legacy_to_unified(row);
        if known.contains(&(
            candidate.provider_id.clone(),
            candidate.language.clone(),
            candidate.format.clone(),
            candidate.content_hash.clone(),
        )) {
            continue;
        }
        candidates.push(candidate);
    }

    candidates.sort_by(|a, b| {
        b.obtained_at
            .cmp(&a.obtained_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    Ok(candidates)
}

/// Candidatas de la unión paginadas para los consumidores de listado. Cada
/// almacén aporta como mucho `limit + offset` filas; la unión se ordena y se
/// recorta en memoria para que la página no dependa del almacén de origen.
pub async fn list_all_unified_versions(
    db: &SqlitePool,
    limit: i64,
    offset: i64,
    format: Option<&str>,
) -> Result<Vec<UnifiedLyricsVersion>, String> {
    let window = (limit.max(0) + offset.max(0)).max(1);
    let format_clause = if format.is_some() {
        " AND format = ?"
    } else {
        ""
    };

    let versions_sql = format!(
        "SELECT id, track_id, provider_id, language, format, sync_level, content, \
                content_hash, embedded_in_file, obtained_at, pinned_at \
         FROM lyrics_versions WHERE 1 = 1{format_clause} \
         ORDER BY obtained_at DESC, id DESC LIMIT ?"
    );
    let mut versions_query = sqlx::query_as::<_, LyricsVersion>(&versions_sql);
    if let Some(fmt) = format {
        versions_query = versions_query.bind(fmt);
    }
    let versions: Vec<LyricsVersion> = versions_query
        .bind(window)
        .fetch_all(db)
        .await
        .map_err(|e| format!("lyrics version read failed: {e}"))?;

    let legacy_sql = format!(
        "SELECT id, track_id, format, sync_level, source, content, language, \
                embedded_in_file, created_at \
         FROM lyrics WHERE 1 = 1{format_clause} \
         ORDER BY created_at DESC, id DESC LIMIT ?"
    );
    let mut legacy_query = sqlx::query_as::<_, LegacyLyricsRow>(&legacy_sql);
    if let Some(fmt) = format {
        legacy_query = legacy_query.bind(fmt);
    }
    let legacy_rows: Vec<LegacyLyricsRow> = legacy_query
        .bind(window)
        .fetch_all(db)
        .await
        .map_err(|e| format!("lyrics legacy read failed: {e}"))?;

    let mut candidates: Vec<UnifiedLyricsVersion> = versions
        .into_iter()
        .map(|version| version_to_unified(version.track_id, version))
        .collect();
    let mut known: std::collections::HashSet<(i64, String, String, String, String)> = candidates
        .iter()
        .map(|candidate| {
            (
                candidate.track_id,
                candidate.provider_id.clone(),
                candidate.language.clone(),
                candidate.format.clone(),
                candidate.content_hash.clone(),
            )
        })
        .collect();

    for row in legacy_rows {
        let candidate = legacy_to_unified(row);
        let key = (
            candidate.track_id,
            candidate.provider_id.clone(),
            candidate.language.clone(),
            candidate.format.clone(),
            candidate.content_hash.clone(),
        );
        if !known.insert(key) {
            continue;
        }
        candidates.push(candidate);
    }

    candidates.sort_by(|a, b| {
        b.obtained_at
            .cmp(&a.obtained_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    let offset = offset.max(0) as usize;
    let limit = limit.max(0) as usize;
    Ok(candidates.into_iter().skip(offset).take(limit).collect())
}

#[derive(Debug, Clone)]
struct ProviderSetting {
    provider_id: String,
    provider_name: String,
    priority: i64,
}

async fn load_active_criteria(
    db: &SqlitePool,
) -> Result<(Option<String>, Vec<ProviderSetting>), String> {
    let preferred: Option<(String,)> =
        sqlx::query_as("SELECT preferred_language FROM lyrics_config WHERE id = 1")
            .fetch_optional(db)
            .await
            .map_err(|e| format!("lyrics config read failed: {e}"))?;
    let preferred_language = match preferred {
        Some((value,)) => {
            let value = value.trim().to_ascii_lowercase();
            if value.is_empty() || value == "original" || value == "any" {
                None
            } else {
                Some(value)
            }
        }
        None => None,
    };

    let settings: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT provider_id, provider_name, priority FROM lyrics_provider_settings \
         ORDER BY priority, provider_id",
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("lyrics provider settings read failed: {e}"))?;
    Ok((
        preferred_language,
        settings
            .into_iter()
            .map(|(provider_id, provider_name, priority)| ProviderSetting {
                provider_id,
                provider_name,
                priority,
            })
            .collect(),
    ))
}

/// Rango del idioma frente a la preferencia: 0 si la etiqueta cae dentro del
/// rango BCP 47 preferido (`es` acepta `es-MX`), 1 si es desconocido y 2 si es
/// otro idioma. El idioma solo desempata Niveles de sincronía iguales.
fn language_rank(language: &str, preferred: Option<&str>) -> u8 {
    match preferred {
        None => 0,
        Some(preferred)
            if language == preferred
                || language
                    .strip_prefix(preferred)
                    .is_some_and(|rest| rest.starts_with('-')) =>
        {
            0
        }
        Some(_) if language == UNKNOWN_LANGUAGE => 1,
        Some(_) => 2,
    }
}

/// Prioridad de Fuente de una candidata. El id canónico manda; si la etiqueta
/// histórica no se pudo traducir, se compara contra el nombre de presentación
/// (y su base antes del paréntesis, p. ej. `LRCLIB (synced)` → `lrclib`). Sin
/// coincidencia, la Fuente pierde todos los empates.
fn source_priority(provider_id: &str, settings: &[ProviderSetting]) -> i64 {
    if let Some(setting) = settings.iter().find(|s| s.provider_id == provider_id) {
        return setting.priority;
    }
    let mut best: Option<i64> = None;
    for setting in settings {
        let name = setting.provider_name.trim().to_ascii_lowercase();
        let base = name.split(" (").next().unwrap_or(&name).trim();
        if name == provider_id || base == provider_id {
            best = Some(best.map_or(setting.priority, |current| current.min(setting.priority)));
        }
    }
    best.unwrap_or(i64::MAX)
}

/// Fuentes que solo escribe el usuario: una edición o un archivo asociado a
/// mano.
const USER_SOURCE_IDS: &[&str] = &["manual", "manual_import"];

/// PL-41: lo que el usuario guarda a mano es lo que espera ver. Antes una
/// edición manual perdía el empate con lrclib al mismo Nivel (sin prioridad de
/// Fuente) o frente a cualquier Nivel más fino, y el reproductor seguía con la
/// versión vieja. Entre dos ediciones del usuario gana la más reciente.
fn is_user_source(provider_id: &str) -> bool {
    USER_SOURCE_IDS.contains(&provider_id)
}

/// La elige el usuario: la fijó, la escribió o la importó él.
pub fn is_user_choice(version: &UnifiedLyricsVersion) -> bool {
    version.pinned_at.is_some() || is_user_source(&version.provider_id)
}

/// Copia al almacén de versiones las letras del usuario que solo están en
/// `lyrics` (las anteriores a la migración 0121): esa fila se reescribe con la
/// del proveedor en cada descarga.
pub async fn archive_user_lyrics(db: &SqlitePool, track_id: i64) -> Result<(), String> {
    for version in list_unified_versions(db, track_id).await? {
        if version.origin == LyricsVersionOrigin::Legacy && is_user_source(&version.provider_id) {
            record_version(
                db,
                &NewLyricsVersion {
                    track_id,
                    provider_id: version.provider_id,
                    language: Some(version.language),
                    format: version.format,
                    sync_level: Some(version.sync_level),
                    content: version.content,
                    embedded_in_file: version.embedded_in_file != 0,
                },
            )
            .await?;
        }
    }
    Ok(())
}

fn compare_candidates(
    a: &UnifiedLyricsVersion,
    b: &UnifiedLyricsVersion,
    preferred_language: Option<&str>,
    settings: &[ProviderSetting],
) -> std::cmp::Ordering {
    match (
        is_user_source(&a.provider_id),
        is_user_source(&b.provider_id),
    ) {
        (true, false) => return std::cmp::Ordering::Less,
        (false, true) => return std::cmp::Ordering::Greater,
        (true, true) => {
            return b
                .obtained_at
                .cmp(&a.obtained_at)
                .then_with(|| b.id.cmp(&a.id))
        }
        (false, false) => {}
    }
    sync_level_rank(&a.sync_level)
        .cmp(&sync_level_rank(&b.sync_level))
        .then_with(|| {
            language_rank(&a.language, preferred_language)
                .cmp(&language_rank(&b.language, preferred_language))
        })
        // ADR-0031: a igual Nivel e idioma, la que distingue cantantes o coros.
        .then_with(|| b.vocal_roles.cmp(&a.vocal_roles))
        .then_with(|| {
            source_priority(&a.provider_id, settings)
                .cmp(&source_priority(&b.provider_id, settings))
        })
        // Empates: la observación más reciente y, en último término, el
        // almacén nuevo (la fila histórica equivalente ya se deduplicó).
        .then_with(|| b.obtained_at.cmp(&a.obtained_at))
        .then_with(|| b.id.cmp(&a.id))
        .then_with(|| {
            let rank = |origin| match origin {
                LyricsVersionOrigin::Version => 0,
                LyricsVersionOrigin::Legacy => 1,
            };
            rank(a.origin).cmp(&rank(b.origin))
        })
}

/// Versión activa de una pista. El Pin gana siempre; sin Pin decide la regla:
/// Nivel de sincronía más fino, idioma preferido, voces y prioridad de Fuente.
pub async fn active_version(
    db: &SqlitePool,
    track_id: i64,
) -> Result<Option<UnifiedLyricsVersion>, String> {
    let candidates = list_unified_versions(db, track_id).await?;
    if candidates.is_empty() {
        return Ok(None);
    }
    if let Some(pinned) = candidates
        .iter()
        .find(|candidate| candidate.pinned_at.is_some())
    {
        return Ok(Some(pinned.clone()));
    }
    let (preferred_language, settings) = load_active_criteria(db).await?;
    let mut candidates = candidates;
    candidates.sort_by(|a, b| compare_candidates(a, b, preferred_language.as_deref(), &settings));
    Ok(candidates.into_iter().next())
}

/// Resolves the active lyrics version for many tracks in bulk using the exact
/// same deduplication, pin-first, and tie-breaking rules as [`active_version`],
/// loading provider settings and language preference once.
pub async fn active_versions_bulk(
    db: &SqlitePool,
    track_ids: &[i64],
) -> Result<std::collections::HashMap<i64, UnifiedLyricsVersion>, String> {
    use std::collections::{HashMap, HashSet};

    if track_ids.is_empty() {
        return Ok(HashMap::new());
    }

    let mut unique_ids = Vec::with_capacity(track_ids.len());
    let mut seen = HashSet::with_capacity(track_ids.len());
    for &id in track_ids {
        if seen.insert(id) {
            unique_ids.push(id);
        }
    }

    let mut per_track: HashMap<i64, Vec<UnifiedLyricsVersion>> =
        HashMap::with_capacity(unique_ids.len());
    let mut known: HashMap<i64, HashSet<(String, String, String, String)>> =
        HashMap::with_capacity(unique_ids.len());

    const CHUNK_SIZE: usize = 500;
    for chunk in unique_ids.chunks(CHUNK_SIZE) {
        let placeholders = std::iter::repeat_n("?", chunk.len())
            .collect::<Vec<_>>()
            .join(", ");

        let versions_sql = format!(
            "SELECT id, track_id, provider_id, language, format, sync_level, content, \
                    content_hash, embedded_in_file, obtained_at, pinned_at, vocal_ttml \
             FROM lyrics_versions \
             WHERE track_id IN ({placeholders}) \
             ORDER BY obtained_at DESC, id DESC"
        );
        let mut versions_query = sqlx::query_as::<_, LyricsVersion>(&versions_sql);
        for &id in chunk {
            versions_query = versions_query.bind(id);
        }
        let versions = versions_query
            .fetch_all(db)
            .await
            .map_err(|e| format!("lyrics version bulk read failed: {e}"))?;

        for version in versions {
            let tid = version.track_id;
            let candidate = version_to_unified(tid, version);
            known.entry(tid).or_default().insert((
                candidate.provider_id.clone(),
                candidate.language.clone(),
                candidate.format.clone(),
                candidate.content_hash.clone(),
            ));
            per_track.entry(tid).or_default().push(candidate);
        }

        let legacy_sql = format!(
            "SELECT id, track_id, format, sync_level, source, content, language, \
                    embedded_in_file, created_at \
             FROM lyrics \
             WHERE track_id IN ({placeholders}) \
             ORDER BY created_at DESC, id DESC"
        );
        let mut legacy_query = sqlx::query_as::<_, LegacyLyricsRow>(&legacy_sql);
        for &id in chunk {
            legacy_query = legacy_query.bind(id);
        }
        let legacy_rows = legacy_query
            .fetch_all(db)
            .await
            .map_err(|e| format!("lyrics legacy bulk read failed: {e}"))?;

        for row in legacy_rows {
            let candidate = legacy_to_unified(row);
            let tid = candidate.track_id;
            let key = (
                candidate.provider_id.clone(),
                candidate.language.clone(),
                candidate.format.clone(),
                candidate.content_hash.clone(),
            );
            if known.get(&tid).is_some_and(|set| set.contains(&key)) {
                continue;
            }
            per_track.entry(tid).or_default().push(candidate);
        }
    }

    if per_track.is_empty() {
        return Ok(HashMap::new());
    }

    let (preferred_language, settings) = load_active_criteria(db).await?;
    let mut active = HashMap::with_capacity(per_track.len());
    for (tid, mut candidates) in per_track {
        candidates.sort_by(|a, b| {
            b.obtained_at
                .cmp(&a.obtained_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        if let Some(pinned) = candidates
            .iter()
            .find(|candidate| candidate.pinned_at.is_some())
        {
            active.insert(tid, pinned.clone());
            continue;
        }
        candidates
            .sort_by(|a, b| compare_candidates(a, b, preferred_language.as_deref(), &settings));
        if let Some(winner) = candidates.into_iter().next() {
            active.insert(tid, winner);
        }
    }

    Ok(active)
}

// ==============================================
// SQL REUTILIZABLE PARA CONSUMIDORES MASIVOS
// ==============================================

/// Proyección SQL de la unión, con el mismo vocabulario de columnas que
/// [`UnifiedLyricsVersion`]. No incluye la etiqueta de Fuente traducida porque
/// los consumidores masivos solo necesitan nivel, contenido, idioma y pin.
/// `track_expr` empuja el filtro a cada pierna del UNION: en consultas de
/// biblioteca la subconsulta es correlacionada por fila y sin él recorrería
/// toda la tabla de letras.
fn candidates_sql(track_expr: Option<&str>) -> String {
    let filter = track_expr
        .map(|track| format!(" WHERE track_id = {track}"))
        .unwrap_or_default();
    format!(
        r#"
    SELECT 'version' AS origin, id, track_id, provider_id, language, format,
           sync_level, content, obtained_at, pinned_at, embedded_in_file
    FROM lyrics_versions{filter}
    UNION ALL
    SELECT 'legacy', id, track_id, LOWER(TRIM(COALESCE(source, ''))),
           COALESCE(NULLIF(TRIM(LOWER(language)), ''), 'und'),
           LOWER(TRIM(format)),
           CASE
               WHEN LOWER(TRIM(sync_level)) IN ('syllable', 'word', 'line', 'none')
                   THEN LOWER(TRIM(sync_level))
               WHEN LOWER(TRIM(format)) IN ('lrc', 'ttml') THEN 'line'
               ELSE 'none'
           END,
           content, created_at, NULL, COALESCE(embedded_in_file, 0)
    FROM lyrics{filter}
    "#
    )
}

/// Expresión SQL del tipo de letra de la Versión activa (`synced`, `timed`,
/// `plain`, `instrumental`, `none`). La usan las consultas de biblioteca, donde resolver la
/// regla por fila en Rust sería un N+1. El Pin manda; después el Nivel de
/// sincronía; a igual nivel, una candidata con contenido da un tipo más
/// informativo que una instrumental vacía. El desempate por idioma/Fuente no
/// cambia el tipo salvo en ese caso `none`/`plain`, que resuelve el contenido.
pub fn active_lyrics_type_sql(track_expr: &str) -> String {
    format!(
        r#"COALESCE((
            SELECT CASE
                WHEN c.format = 'instrumental'
                     OR LOWER(TRIM(c.content)) = '[instrumental]' THEN 'instrumental'
                WHEN c.sync_level IN ('syllable', 'word') THEN 'synced'
                WHEN c.sync_level = 'line' THEN 'timed'
                WHEN c.content IS NOT NULL THEN 'plain'
                ELSE 'none'
            END
            FROM ({candidates}) c
            -- La fila histórica de una edición que ya tiene versión no cuenta,
            -- igual que en la unión en Rust: manda la fecha de la versión.
            WHERE NOT (c.origin = 'legacy'
                       AND c.provider_id IN ('manual', 'manual_import')
                       AND EXISTS (SELECT 1 FROM lyrics_versions v
                                   WHERE v.track_id = c.track_id
                                     AND v.provider_id = c.provider_id
                                     AND v.language = c.language
                                     AND v.format = c.format
                                     AND v.content = c.content))
            ORDER BY
                (c.pinned_at IS NOT NULL) DESC,
                (c.provider_id IN ('manual', 'manual_import')) DESC,
                -- Entre ediciones del usuario gana la más reciente, sin mirar
                -- el Nivel (mismo desempate que `compare_candidates`).
                CASE WHEN c.provider_id IN ('manual', 'manual_import')
                     THEN c.obtained_at END DESC,
                CASE WHEN c.provider_id IN ('manual', 'manual_import')
                     THEN CASE c.origin WHEN 'version' THEN -c.id ELSE c.id END END DESC,
                CASE c.sync_level
                    WHEN 'syllable' THEN 0
                    WHEN 'word' THEN 1
                    WHEN 'line' THEN 2
                    ELSE 3
                END,
                CASE WHEN c.content IS NOT NULL AND LENGTH(TRIM(c.content)) > 0
                     THEN 0 ELSE 1 END,
                c.obtained_at DESC,
                c.id DESC
            LIMIT 1
        ), 'none')"#,
        candidates = candidates_sql(Some(track_expr))
    )
}

/// `EXISTS` sobre la unión. `require_content` añade la condición que usan los
/// filtros de «tiene letra» (contenido con algo más que espacios).
pub fn unified_lyrics_exists_sql(track_expr: &str, require_content: bool) -> String {
    let content_filter = if require_content {
        " AND c.content IS NOT NULL AND LENGTH(TRIM(c.content)) > 0"
    } else {
        ""
    };
    format!(
        "EXISTS (SELECT 1 FROM ({candidates}) c WHERE 1 = 1{content_filter})",
        candidates = candidates_sql(Some(track_expr)),
        content_filter = content_filter
    )
}

/// Conteo de pistas distintas con al menos una candidata en la unión.
/// PL-64: pistas por su Nivel más fino (0 sílaba, 1 palabra, 2 línea, 3 sin
/// marcas), una fila por Nivel. Cuenta pistas, no versiones, y sin tope.
pub fn unified_best_level_counts_sql() -> String {
    format!(
        "SELECT best, COUNT(*) FROM (SELECT c.track_id, MIN(CASE c.sync_level \
         WHEN 'syllable' THEN 0 WHEN 'word' THEN 1 WHEN 'line' THEN 2 ELSE 3 END) AS best \
         FROM ({candidates}) c GROUP BY c.track_id) GROUP BY best",
        candidates = candidates_sql(None)
    )
}

pub fn unified_distinct_tracks_sql(filter: &str) -> String {
    format!(
        "SELECT COUNT(DISTINCT c.track_id) FROM ({candidates}) c{filter}",
        candidates = candidates_sql(None),
        filter = filter
    )
}

/// Cobertura de letras agregada en una sola pasada sobre `lyrics_versions` y
/// `lyrics`, agrupada por `track_id`.
///
/// Reúne en una única lectura las métricas que necesitan `get_lyrics_stats` y
/// `get_dashboard_snapshot` (`snap_tracks_with_lyrics`), proyectando solo
/// columnas enteras pequeñas en vez del blob `content` completo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, FromRow)]
pub struct UnifiedLyricsStats {
    /// Pistas distintas con al menos una fila en `lyrics_versions` o `lyrics`.
    pub with_lyrics: i64,
    /// Pistas distintas cuyo mejor nivel normalizado es `syllable`, `word` o `line`.
    pub synced_lyrics: i64,
    /// Pistas distintas con al menos una fila con `embedded_in_file = 1`.
    pub embedded_lyrics: i64,
    /// Pistas cuyo mejor nivel es `syllable` (rango 0).
    pub syllable_tracks: i64,
    /// Pistas cuyo mejor nivel es `word` (rango 1).
    pub word_tracks: i64,
    /// Pistas cuyo mejor nivel es `line` (rango 2).
    pub line_tracks: i64,
    /// Pistas distintas con al menos una fila con `content IS NOT NULL AND content != ''`
    /// (semántica de `library_snapshots.tracks_with_lyrics`).
    pub with_non_empty_content: i64,
}

/// Consulta CTE de una sola pasada sobre `lyrics_versions UNION ALL lyrics`.
///
/// Proyecta únicamente `(track_id, sync_rank, is_embedded, has_content)` para
/// evitar copiar el texto completo de `content` y metadatos innecesarios al
/// árbol B temporal del `GROUP BY track_id`. Conserva las reglas de respaldo
/// del almacén histórico `lyrics` (`lrc`/`ttml` → `line` solo cuando
/// `sync_level` no es un valor reconocido).
pub fn unified_lyrics_stats_sql() -> &'static str {
    r#"
WITH per_track AS (
    SELECT
        track_id,
        MIN(sync_rank) AS best_rank,
        MAX(is_embedded) AS has_embedded,
        MAX(has_content) AS has_content
    FROM (
        SELECT
            track_id,
            CASE sync_level
                WHEN 'syllable' THEN 0
                WHEN 'word' THEN 1
                WHEN 'line' THEN 2
                ELSE 3
            END AS sync_rank,
            CASE WHEN embedded_in_file = 1 THEN 1 ELSE 0 END AS is_embedded,
            CASE WHEN content IS NOT NULL AND content != '' THEN 1 ELSE 0 END AS has_content
        FROM lyrics_versions
        UNION ALL
        SELECT
            track_id,
            CASE
                WHEN LOWER(TRIM(sync_level)) = 'syllable' THEN 0
                WHEN LOWER(TRIM(sync_level)) = 'word' THEN 1
                WHEN LOWER(TRIM(sync_level)) = 'line' THEN 2
                WHEN LOWER(TRIM(sync_level)) = 'none' THEN 3
                WHEN LOWER(TRIM(format)) IN ('lrc', 'ttml') THEN 2
                ELSE 3
            END AS sync_rank,
            CASE WHEN embedded_in_file = 1 THEN 1 ELSE 0 END AS is_embedded,
            CASE WHEN content IS NOT NULL AND content != '' THEN 1 ELSE 0 END AS has_content
        FROM lyrics
        WHERE track_id IS NOT NULL
    )
    GROUP BY track_id
)
SELECT
    COUNT(*) AS with_lyrics,
    COALESCE(SUM(CASE WHEN best_rank < 3 THEN 1 ELSE 0 END), 0) AS synced_lyrics,
    COALESCE(SUM(has_embedded), 0) AS embedded_lyrics,
    COALESCE(SUM(CASE WHEN best_rank = 0 THEN 1 ELSE 0 END), 0) AS syllable_tracks,
    COALESCE(SUM(CASE WHEN best_rank = 1 THEN 1 ELSE 0 END), 0) AS word_tracks,
    COALESCE(SUM(CASE WHEN best_rank = 2 THEN 1 ELSE 0 END), 0) AS line_tracks,
    COALESCE(SUM(has_content), 0) AS with_non_empty_content
FROM per_track
"#
}

/// Ejecuta la agregación en una sola pasada sobre `lyrics_versions` y `lyrics`.
pub async fn fetch_unified_lyrics_stats(db: &SqlitePool) -> Result<UnifiedLyricsStats, String> {
    sqlx::query_as::<_, UnifiedLyricsStats>(unified_lyrics_stats_sql())
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())
}

// ==============================================
// LYRICS QUALITY REPORT (SINGLE-PASS RUST SCAN)
// ==============================================

/// Track IDs flagged with lyrics quality issues across the full unified store
/// (`lyrics_versions` ∪ `lyrics`), without a 5,000-row cap or lyric body IPC.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsQualityReport {
    pub invalid_timestamp_track_ids: Vec<i64>,
    pub missing_timestamp_track_ids: Vec<i64>,
    pub not_embedded_track_ids: Vec<i64>,
}

/// Classification of a single LRC payload matching `TIMESTAMP_RE`, `parseLrc`,
/// and `analyzeLrc` in `ui/src/views/LyricsView.vue`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LrcQualityIssues {
    pub invalid_timestamps: bool,
    pub missing_timestamps: bool,
}

/// Parses one `[mm:ss]`, `[mm:ss.xxx]`, or `[mm:ss:xxx]` timestamp starting at
/// `bytes[start]` (which must be `b'['`). Returns `(milliseconds, end_index)`
/// matching JS `TIMESTAMP_RE = /\[(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?\]/g`.
fn parse_lrc_timestamp_at(bytes: &[u8], start: usize) -> Option<(u64, usize)> {
    let len = bytes.len();
    let mut pos = start + 1;

    // 1..=3 minute digits
    let mm_start = pos;
    let mut mm: u64 = 0;
    while pos < len && pos - mm_start < 3 && bytes[pos].is_ascii_digit() {
        mm = mm * 10 + u64::from(bytes[pos] - b'0');
        pos += 1;
    }
    if pos == mm_start || pos >= len || bytes[pos] != b':' {
        return None;
    }
    pos += 1; // consume ':'

    // Exactly 2 second digits
    if pos + 2 > len || !bytes[pos].is_ascii_digit() || !bytes[pos + 1].is_ascii_digit() {
        return None;
    }
    let ss = u64::from(bytes[pos] - b'0') * 10 + u64::from(bytes[pos + 1] - b'0');
    pos += 2;

    if pos >= len {
        return None;
    }

    let frac_ms = if bytes[pos] == b']' {
        0
    } else if bytes[pos] == b'.' || bytes[pos] == b':' {
        pos += 1; // consume '.' or ':'
        let frac_start = pos;
        let mut frac_val: u64 = 0;
        while pos < len && pos - frac_start < 3 && bytes[pos].is_ascii_digit() {
            frac_val = frac_val * 10 + u64::from(bytes[pos] - b'0');
            pos += 1;
        }
        let frac_digits = pos - frac_start;
        if frac_digits == 0 || pos >= len || bytes[pos] != b']' {
            return None;
        }
        match frac_digits {
            1 => frac_val * 100,
            2 => frac_val * 10,
            _ => frac_val,
        }
    } else {
        return None;
    };

    // Consume closing ']'
    let end = pos + 1;
    let total_ms = mm * 60_000 + ss * 1_000 + frac_ms;
    Some((total_ms, end))
}

/// Single-pass, zero-allocation LRC timestamp validator with exact parity to
/// `analyzeLrc` and `parseLrc` in `LyricsView.vue`:
/// - `invalid_timestamps`: true when any line containing `[` followed by an
///   ASCII digit has no valid `[mm:ss]` / `[mm:ss.xxx]` timestamp, or when
///   timestamps go backwards across lines (with multiple timestamps on a single
///   line evaluated in ascending order, matching `parseLrc(line)`).
/// - `missing_timestamps`: true when the entire LRC payload contains zero valid
///   timestamps.
pub fn classify_lrc_quality(content: &str) -> LrcQualityIssues {
    let mut invalid_timestamps = false;
    let mut has_any_valid_timestamp = false;
    let mut prev_ms: Option<u64> = None;

    for raw_line in content.split('\n') {
        let bytes = raw_line.as_bytes();
        let len = bytes.len();
        let mut i = 0;
        let mut has_bracket_digit = false;
        let mut line_min_ms: Option<u64> = None;
        let mut line_max_ms: Option<u64> = None;

        while i < len {
            if bytes[i] == b'[' && i + 1 < len && bytes[i + 1].is_ascii_digit() {
                has_bracket_digit = true;
                if let Some((ms, end)) = parse_lrc_timestamp_at(bytes, i) {
                    line_min_ms = Some(line_min_ms.map_or(ms, |cur| cur.min(ms)));
                    line_max_ms = Some(line_max_ms.map_or(ms, |cur| cur.max(ms)));
                    i = end;
                    continue;
                }
            }
            i += 1;
        }

        if !has_bracket_digit {
            continue;
        }

        match (line_min_ms, line_max_ms) {
            (Some(min_ms), Some(max_ms)) => {
                has_any_valid_timestamp = true;
                if let Some(prev) = prev_ms {
                    if min_ms < prev {
                        invalid_timestamps = true;
                    } else {
                        prev_ms = Some(max_ms);
                    }
                } else {
                    prev_ms = Some(max_ms);
                }
            }
            _ => {
                invalid_timestamps = true;
            }
        }

        if invalid_timestamps && has_any_valid_timestamp {
            break;
        }
    }

    LrcQualityIssues {
        invalid_timestamps,
        missing_timestamps: !has_any_valid_timestamp,
    }
}

const QUALITY_SCAN_BATCH_SIZE: usize = 512;

fn classify_lrc_batch(batch: Vec<(i64, String)>) -> (Vec<i64>, Vec<i64>) {
    let mut invalid = Vec::new();
    let mut missing = Vec::new();
    for (track_id, content) in batch {
        let issues = classify_lrc_quality(&content);
        if issues.invalid_timestamps {
            invalid.push(track_id);
        }
        if issues.missing_timestamps {
            missing.push(track_id);
        }
    }
    (invalid, missing)
}

/// Computes library-wide lyrics quality issue track IDs across the full union
/// of `lyrics_versions` and legacy `lyrics`:
/// - `not_embedded_track_ids` directly in SQLite (joined with `tracks` where
///   `download_status = 'downloaded'`).
/// - `invalid_timestamp_track_ids` and `missing_timestamp_track_ids` by
///   streaming LRC rows in bounded batches and classifying them inside
///   `tokio::task::spawn_blocking` so concurrent IPC commands stay responsive.
pub async fn compute_lyrics_quality_report(db: &SqlitePool) -> Result<LyricsQualityReport, String> {
    use futures_util::TryStreamExt;
    use std::collections::BTreeSet;

    let not_embedded_rows: Vec<(i64,)> = sqlx::query_as(
        "SELECT c.track_id \
         FROM ( \
             SELECT track_id, embedded_in_file FROM lyrics_versions \
             UNION ALL \
             SELECT track_id, COALESCE(embedded_in_file, 0) AS embedded_in_file \
             FROM lyrics \
             WHERE track_id IS NOT NULL \
         ) c \
         INNER JOIN tracks t ON t.id = c.track_id \
         WHERE EXISTS ( \
               SELECT 1 FROM downloads d \
               WHERE d.track_id = t.id \
                 AND d.file_path IS NOT NULL \
                 AND d.missing_since IS NULL \
           ) \
         GROUP BY c.track_id \
         HAVING MAX(CASE WHEN c.embedded_in_file = 1 THEN 1 ELSE 0 END) = 0 \
         ORDER BY c.track_id",
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("lyrics quality not-embedded query failed: {e}"))?;

    let not_embedded_track_ids: Vec<i64> = not_embedded_rows.into_iter().map(|(id,)| id).collect();

    let mut invalid_set = BTreeSet::new();
    let mut missing_set = BTreeSet::new();

    let mut stream = sqlx::query_as::<_, (i64, String)>(
        "SELECT track_id, COALESCE(content, '') AS content \
         FROM lyrics_versions \
         WHERE format = 'lrc' \
         UNION ALL \
         SELECT track_id, COALESCE(content, '') AS content \
         FROM lyrics \
         WHERE track_id IS NOT NULL \
           AND LOWER(TRIM(format)) = 'lrc'",
    )
    .fetch(db);

    let mut batch: Vec<(i64, String)> = Vec::with_capacity(QUALITY_SCAN_BATCH_SIZE);
    while let Some((track_id, content)) = stream
        .try_next()
        .await
        .map_err(|e| format!("lyrics quality LRC stream failed: {e}"))?
    {
        if invalid_set.contains(&track_id) && missing_set.contains(&track_id) {
            continue;
        }
        batch.push((track_id, content));
        if batch.len() >= QUALITY_SCAN_BATCH_SIZE {
            let chunk = std::mem::replace(&mut batch, Vec::with_capacity(QUALITY_SCAN_BATCH_SIZE));
            let (inv, miss) = tokio::task::spawn_blocking(move || classify_lrc_batch(chunk))
                .await
                .map_err(|e| format!("lyrics quality scan task failed: {e}"))?;
            invalid_set.extend(inv);
            missing_set.extend(miss);
        }
    }

    if !batch.is_empty() {
        let (inv, miss) = tokio::task::spawn_blocking(move || classify_lrc_batch(batch))
            .await
            .map_err(|e| format!("lyrics quality scan task failed: {e}"))?;
        invalid_set.extend(inv);
        missing_set.extend(miss);
    }

    Ok(LyricsQualityReport {
        invalid_timestamp_track_ids: invalid_set.into_iter().collect(),
        missing_timestamp_track_ids: missing_set.into_iter().collect(),
        not_embedded_track_ids,
    })
}

#[cfg(test)]
mod tests {
    use super::{classify_lrc_quality, LrcQualityIssues};

    #[test]
    fn valid_lrc_single_and_multi_timestamps() {
        let lrc = "\
[ar:Artist Name]
[ti:Track Title]
[Chorus]
[00:00.00]Intro
[00:05.5]Half second (1 digit)
[00:05.50]Equal timestamp is valid
[00:10:250]Colon ms separator (3 digits)
[00:12]No fractional part
[00:15.00][00:20.00]Multi-timestamp ascending
[120:59.999]Three-digit minutes";

        assert_eq!(
            classify_lrc_quality(lrc),
            LrcQualityIssues {
                invalid_timestamps: false,
                missing_timestamps: false,
            }
        );
    }

    #[test]
    fn multi_timestamp_line_sorted_ascending_matches_parse_lrc() {
        // On a single line, `parseLrc(line)` sorts timestamps ascending before
        // `analyzeLrc` checks monotonicity against `prev`.
        let valid_same_line = "[00:05.00]First\n[00:20.00][00:10.00]Chorus";
        assert_eq!(
            classify_lrc_quality(valid_same_line),
            LrcQualityIssues {
                invalid_timestamps: false,
                missing_timestamps: false,
            }
        );

        // If the smallest timestamp on the line is earlier than the previous
        // line's max timestamp, it is non-monotonic.
        let backward_multi = "[00:15.00]First\n[00:20.00][00:10.00]Chorus";
        assert_eq!(
            classify_lrc_quality(backward_multi),
            LrcQualityIssues {
                invalid_timestamps: true,
                missing_timestamps: false,
            }
        );
    }

    #[test]
    fn malformed_brackets_flagged_as_invalid() {
        for sample in [
            "[12:3]Single digit second",
            "[1234:00]Four digit minute",
            "[00:01.1234]Four digit fraction",
            "[00:01.]Trailing dot without digits",
            "[1abc]Unclosed or garbage digit bracket",
            "[00:01.00]Ok line\n[0:5]Malformed second line",
        ] {
            let res = classify_lrc_quality(sample);
            assert!(
                res.invalid_timestamps,
                "expected invalid_timestamps for sample: {sample:?}"
            );
        }

        // Only malformed line -> both invalid AND missing valid timestamps.
        assert_eq!(
            classify_lrc_quality("[12:3]Broken only"),
            LrcQualityIssues {
                invalid_timestamps: true,
                missing_timestamps: true,
            }
        );

        // A line with a malformed bracket AND a valid timestamp is valid
        // because `parseLrc(line).length > 0`.
        assert_eq!(
            classify_lrc_quality("[1abc [00:05.00]Recovered"),
            LrcQualityIssues {
                invalid_timestamps: false,
                missing_timestamps: false,
            }
        );
    }

    #[test]
    fn backward_timestamps_across_lines_flagged_as_invalid() {
        let lrc = "[00:10.00]Line one\r\n[00:09.99]Line two goes back\r\n[00:20.00]Line three";
        assert_eq!(
            classify_lrc_quality(lrc),
            LrcQualityIssues {
                invalid_timestamps: true,
                missing_timestamps: false,
            }
        );
    }

    #[test]
    fn plain_text_marked_as_lrc_is_missing_not_invalid() {
        let plain = "[Verse 1]\nHello world\nNo timestamps here";
        assert_eq!(
            classify_lrc_quality(plain),
            LrcQualityIssues {
                invalid_timestamps: false,
                missing_timestamps: true,
            }
        );
    }

    #[test]
    fn empty_and_whitespace_content_is_missing_not_invalid() {
        for empty in ["", "   \n\r\n\t  "] {
            assert_eq!(
                classify_lrc_quality(empty),
                LrcQualityIssues {
                    invalid_timestamps: false,
                    missing_timestamps: true,
                }
            );
        }
    }
}

//! Consulta de biblioteca v2 — L01 (issue #98, spec #96).
//!
//! Módulo propio extraído de `commands/library.rs` (8k líneas): es la pieza
//! que habilita el paralelismo de la serie (L02-L12 extienden ESTE módulo,
//! no `library.rs`). La función [`query_library`] recibe el pool de SQLite
//! y nada de Tauri; el comando `query_library` de `library.rs` es un
//! wrapper fino.
//!
//! Contrato (una sola llamada IPC):
//! - una fila por `tracks.id` — nunca una por release, entrada o item de
//!   proveedor; los favoritos no se expanden por release;
//! - una pista solo visible si tiene pertenencia viva (ver [`MEMBERSHIP_SQL`]);
//! - filtros con AND entre dimensiones y OR dentro de cada lista;
//! - cuenta y servicio evaluados sobre la MISMA pertenencia cuando ambos
//!   vienen (ver [`AccountsServicesCombined`]);
//! - total exacto del filtro (`COUNT(DISTINCT tracks.id)`), sin consultas por
//!   fila; los contadores de cabecera se piden APARTE con
//!   [`query_library_counts`] para que la primera página no espere por ellos
//!   (#619);
//! - orden en servidor con desempates estables (título `NOCASE`, artista,
//!   `tracks.id`) y nulos/centinelas al final; dirección solo en la clave
//!   primaria;
//! - paginación `offset`/`limit` con `limit` por defecto 100 y máximo 200.
//!
//! Pertenencia (L00, issue #97): la biblioteca incluye TODO lo importado de
//! cualquier colección. El borde de visibilidad ([`MEMBERSHIP_SQL`]) es la
//! unión de las tres fuentes de pertenencia viva: favoritos por cuenta
//! (`library_entries`), pistas de playlist (`playlist_tracks`) y la
//! pertenencia completa por cuenta/track/colección (`library_memberships`,
//! migración 0112 — álbumes, artistas, compras e importación local). La
//! cuenta de una pista sale solo de esas pertenencias; el orden por fecha de
//! añadido lee el materializado `tracks.library_added_at` (índice
//! `idx_tracks_library_added_at` de 0112) y las colecciones `album`/`artist`
//! del filtro entran por `library_memberships`.
//!
//! Cuarentena (L09, #457): el modo `exclude` (por defecto) deja fuera las
//! pertenencias marcadas en `sync_quarantine`; `only` devuelve las pistas sin
//! pertenencia viva y con alguna en cuarentena, con motivo y última fecha
//! vista; `include` las mezcla y las marca. La definición de «vivo» y la
//! evidencia viven en `services::sync_quarantine` — este módulo las consume,
//! no las reimplementa.
//!
//! Duplicados (107b, #447; #779): el filtro `only`/`exclude` y el contador del
//! chip leen lo MISMO que `/library/duplicates`: los clústeres de clave fuerte
//! (`track_duplicate_clusters`, migración 0131) y las fusiones propuestas por
//! la puerta de identidad (`services::identity_duplicates`); la agrupación no
//! se reimplementa aquí.
//!
//! Búsqueda de texto (L02, issue #99): FTS5 sobre `library_fts` (columnas de
//! 0107: título, artista, álbum, género e ISRC; sin stemmer desde 0142)
//! combinada con los filtros (no los sustituye). Relevancia `bm25` ponderada — título > artista >
//! álbum > género > ISRC —; si el texto tiene forma de ISRC (12 caracteres
//! normalizados sin guiones), las coincidencias exactas por ISRC van
//! DELANTE de las de relevancia y el ISRC no se busca solo por prefijo.
//! Los caracteres especiales de FTS se escapan y cada token va en modo
//! prefijo (#745: alargar el texto nunca añade resultados). Con texto vacío se
//! usa el orden elegido.
//!
//! Descargas y calidad (L14, issue #109): la fila resuelve en la MISMA
//! consulta de página los cinco estados de descarga (`downloaded`, `queued`,
//! `downloading`, `failed`, `not_downloaded`) y la calidad efectiva del
//! fichero (`FLAC 24/96`). El filtro `download_statuses` usa la misma
//! expresión que la fila ([`DOWNLOAD_STATUS_SQL`]) y `quality_buckets` la
//! misma clasificación que el dashboard; no hay una consulta por pista.
//!
//! Detalle de pista (L04, issue #101): [`get_track_detail`] devuelve en UNA
//! llamada IPC el Track canónico (misma proyección que la lista, más
//! MusicBrainz), sus TrackSource por servicio, sus pertenencias por cuenta y
//! colección (LibraryItem) y la descarga (estado, servicio efectivo,
//! calidad y ruta). Consultas por faceta —una para la fila, una para todas
//! las fuentes, una para todas las pertenencias—, nunca por fuente ni por
//! pertenencia (no N+1). Una pista inexistente es un error tipado
//! ([`TrackDetailError::TrackNotFound`]), no una fila vacía.
//!
//! Facetas deshabilitadas con su motivo (no inventadas), como en el resto
//! del contrato:
//! - `duplicate_group` es `None`: la identidad ISRC∪huella y el grupo de
//!   duplicados llegan con L10 (#73). No se simulan.

use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};

use crate::services::identity_duplicates::{find_merge_groups, IdentityDuplicatesCache};
use crate::services::sync_quarantine::{self, QuarantineFilter};
use crate::services::track_appearances;

// ==========================================================================
// Contrato
// ==========================================================================

/// Clave de orden. La dirección solo afecta a esta clave; los desempates son
/// siempre título `NOCASE`, artista y `tracks.id` ascendentes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LibrarySortKey {
    /// Fecha de añadido: `tracks.library_added_at` materializado por L00
    /// (#97) — máximo `added_at` vivo no nulo/distinto de 1970, con
    /// `created_at` como respaldo. La consulta entra por
    /// `idx_tracks_library_added_at` (0112).
    #[default]
    DateAdded,
    Title,
    Artist,
    Album,
    Duration,
    Quality,
    MetadataScore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortDirection {
    Asc,
    #[default]
    Desc,
}

impl SortDirection {
    pub(crate) fn sql(self) -> &'static str {
        match self {
            SortDirection::Asc => "ASC",
            SortDirection::Desc => "DESC",
        }
    }
}

/// Modo de cuarentena del contrato. `exclude` (por defecto) oculta las
/// pertenencias marcadas en `sync_quarantine`; `only` deja solo las pistas
/// sin pertenencia viva que tienen alguna en cuarentena; `include` devuelve
/// ambas mezcladas y marcadas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QuarantineMode {
    #[default]
    Exclude,
    Only,
    Include,
}

impl QuarantineMode {
    /// Traducción al filtro del servicio de cuarentena: una sola definición
    /// de «vivo», «ya no está» y «todo» para listados y contadores.
    fn filter(self) -> QuarantineFilter {
        match self {
            QuarantineMode::Exclude => QuarantineFilter::Live,
            QuarantineMode::Only => QuarantineFilter::Gone,
            QuarantineMode::Include => QuarantineFilter::All,
        }
    }
}

/// Estado de descarga reconocido por el filtro (L14, #109): los cinco estados
/// del badge de biblioteca. La clasificación vive en [`DOWNLOAD_STATUS_SQL`]
/// y la comparte la cobertura de álbum (`library_albums.rs`): una sola regla,
/// no una copia por consulta.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatusFilter {
    Downloaded,
    Queued,
    Downloading,
    Failed,
    NotDownloaded,
}

impl DownloadStatusFilter {
    fn sql(self) -> &'static str {
        match self {
            DownloadStatusFilter::Downloaded => "downloaded",
            DownloadStatusFilter::Queued => "queued",
            DownloadStatusFilter::Downloading => "downloading",
            DownloadStatusFilter::Failed => "failed",
            DownloadStatusFilter::NotDownloaded => "not_downloaded",
        }
    }
}

/// Bucket de calidad reconocido por el filtro. Mismas etiquetas que
/// `get_audio_quality_distribution` (deep-link FE-10 del dashboard).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityBucketFilter {
    HiRes,
    CdQuality,
    Lossy,
}

impl QualityBucketFilter {
    fn label(self) -> &'static str {
        match self {
            QualityBucketFilter::HiRes => "Hi-Res (24-bit+)",
            QualityBucketFilter::CdQuality => "CD Quality",
            QualityBucketFilter::Lossy => "Lossy",
        }
    }
}

/// Colección del filtro (L00, #97): las cuatro colecciones del contrato.
/// `favorite` y `playlist` conservan sus bordes de L01; `album`/`artist`
/// entran por `library_memberships` (0112) con el id local de la colección.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectionFilter {
    Favorite,
    Playlist,
    Album,
    Artist,
}

/// Huecos de metadatos (PL-13, PL-14, X-12): los filtros de la vista Metadata
/// se evalúan en el servidor sobre toda la biblioteca, no sobre las páginas ya
/// cargadas. Los seis campos son los mismos que cuenta la UI para «issues».
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataIssueFilter {
    MissingIsrc,
    MissingMbid,
    MissingArt,
    MissingGenre,
    MissingYear,
    MissingAlbum,
    /// Puntuación < 90 o algún campo vacío («Needs work»).
    NeedsWork,
    /// Puntuación < 70 («Low score»).
    LowScore,
    /// Tres o más de los seis campos vacíos («Missing metadata»).
    Missing,
}

/// Condiciones «campo vacío» de los seis campos que cuenta la UI.
const MISSING_ISRC_SQL: &str = "(t.isrc IS NULL OR TRIM(t.isrc) = '')";
const MISSING_MBID_SQL: &str =
    "(t.musicbrainz_id IS NULL OR TRIM(t.musicbrainz_id) = '' OR t.musicbrainz_id = 'NOT_FOUND')";
const MISSING_ART_SQL: &str = "NOT EXISTS (SELECT 1 FROM albums al_m WHERE al_m.id = t.album_id \
     AND al_m.cover_art_url IS NOT NULL AND TRIM(al_m.cover_art_url) <> '')";
const MISSING_GENRE_SQL: &str = "(t.genre IS NULL OR TRIM(t.genre) = '')";
const MISSING_YEAR_SQL: &str = "(t.release_year IS NULL OR t.release_year = 0)";
const MISSING_ALBUM_SQL: &str = "NOT EXISTS (SELECT 1 FROM albums al_t WHERE al_t.id = t.album_id \
     AND TRIM(al_t.title) <> '')";

fn missing_count_sql() -> String {
    [
        MISSING_ISRC_SQL,
        MISSING_MBID_SQL,
        MISSING_ART_SQL,
        MISSING_GENRE_SQL,
        MISSING_YEAR_SQL,
        MISSING_ALBUM_SQL,
    ]
    .iter()
    .map(|c| format!("(CASE WHEN {c} THEN 1 ELSE 0 END)"))
    .collect::<Vec<_>>()
    .join(" + ")
}

impl MetadataIssueFilter {
    fn sql(self, score_sql: &str) -> String {
        match self {
            MetadataIssueFilter::MissingIsrc => MISSING_ISRC_SQL.to_owned(),
            MetadataIssueFilter::MissingMbid => MISSING_MBID_SQL.to_owned(),
            MetadataIssueFilter::MissingArt => MISSING_ART_SQL.to_owned(),
            MetadataIssueFilter::MissingGenre => MISSING_GENRE_SQL.to_owned(),
            MetadataIssueFilter::MissingYear => MISSING_YEAR_SQL.to_owned(),
            MetadataIssueFilter::MissingAlbum => MISSING_ALBUM_SQL.to_owned(),
            MetadataIssueFilter::NeedsWork => format!(
                "(COALESCE({score_sql}, 0) < 90 OR ({}) > 0)",
                missing_count_sql()
            ),
            MetadataIssueFilter::LowScore => format!("COALESCE({score_sql}, 0) < 70"),
            MetadataIssueFilter::Missing => format!("({}) > 2", missing_count_sql()),
        }
    }
}

/// Filtro de duplicados (107b, #447; #779): la MISMA definición que la vista
/// `/library/duplicates` y el contador de la cabecera. `only` deja las pistas
/// que comparten ISRC canónico o huella con otra, o que la puerta de identidad
/// propone fusionar; `exclude` las quita.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicatesFilter {
    Only,
    Exclude,
}

fn default_include_duplicates() -> bool {
    true
}

/// Consulta de biblioteca v2 (issue #98). AND entre dimensiones, OR dentro
/// de cada lista. Cuenta y servicio se evalúan sobre la misma pertenencia
/// cuando ambos vienen.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LibraryQuery {
    /// Texto libre (título, artista, álbum, género, ISRC). L02: FTS5 con
    /// relevancia bm25 ponderada, combinado con los filtros (no los
    /// sustituye). Con texto vacío manda el orden elegido.
    pub text: Option<String>,
    /// Servicios por id. Solo: pertenencia por `track_sources` (badges).
    /// Con cuentas: pertenencia de esa cuenta en ese servicio.
    pub service_ids: Vec<i64>,
    /// Cuentas por id. La atribución de cuenta sale de las pertenencias
    /// (library_entries, playlists con dueño y library_memberships de L00),
    /// no se inventa ni se rellena con la cuenta activa.
    pub account_ids: Vec<i64>,
    /// Colecciones (L00, #97): favorite, playlist, album y artist.
    pub collections: Vec<CollectionFilter>,
    /// Solo favoritos (`tracks.is_favorite`).
    pub favorites_only: bool,
    /// Estado de descarga (OR dentro de la lista).
    pub download_statuses: Vec<DownloadStatusFilter>,
    /// Buckets de calidad (OR dentro de la lista).
    pub quality_buckets: Vec<QualityBucketFilter>,
    /// «En playlist»: `Some(true)` exige pertenencia, `Some(false)` la excluye.
    pub in_playlists: Option<bool>,
    /// «Duplicados» (107b, #447): `only` deja las pistas que comparten una
    /// clave fuerte o tienen una fusión propuesta; `exclude` las quita. Misma
    /// definición que la vista.
    pub duplicates: Option<DuplicatesFilter>,
    /// Cuando es `false` y `duplicates` es `None`, `build_counts` omite el
    /// recuento de duplicados (y no ejecuta `find_merge_groups`), devolviendo
    /// `duplicates: 0`. Por defecto `true` para mantener compatibilidad.
    #[serde(default = "default_include_duplicates")]
    pub include_duplicates: bool,
    /// Pistas con una fusión propuesta (#779). Las rellena el servidor
    /// ([`fill_identity_duplicates`]): SQL no puede evaluar la puerta.
    #[serde(skip)]
    pub identity_duplicate_ids: Vec<i64>,
    /// Modo de cuarentena; por defecto `exclude`.
    pub quarantine: QuarantineMode,
    /// Géneros exactos (OR dentro de la lista).
    pub genre: Vec<String>,
    /// Huecos de metadatos (OR dentro de la lista): vista Metadata.
    pub metadata_issues: Vec<MetadataIssueFilter>,
    /// Expresión SQL de la puntuación con los pesos guardados. La rellena el
    /// servidor antes de traducir filtros (no viaja por IPC).
    #[serde(skip)]
    pub metadata_score_sql: Option<String>,
    pub sort: LibrarySortKey,
    pub direction: SortDirection,
    pub offset: i64,
    /// Por defecto 100, máximo 200.
    pub limit: Option<i64>,
}

impl Default for LibraryQuery {
    fn default() -> Self {
        Self {
            text: None,
            service_ids: Vec::new(),
            account_ids: Vec::new(),
            collections: Vec::new(),
            favorites_only: false,
            download_statuses: Vec::new(),
            quality_buckets: Vec::new(),
            in_playlists: None,
            duplicates: None,
            include_duplicates: true,
            identity_duplicate_ids: Vec::new(),
            quarantine: QuarantineMode::default(),
            genre: Vec::new(),
            metadata_issues: Vec::new(),
            metadata_score_sql: None,
            sort: LibrarySortKey::default(),
            direction: SortDirection::default(),
            offset: 0,
            limit: None,
        }
    }
}

/// Contadores de cabecera (solo en la primera página: `offset == 0`).
/// Cada contador se calcula sobre el filtro actual SIN su propia dimensión
/// (story 11 del spec #96), para que el número del chip coincida con el
/// total que se ve al aplicarlo.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryQueryCounts {
    /// Mismo valor que `total` de la página (redundante a propósito).
    pub total: i64,
    pub favorites: i64,
    pub downloaded: i64,
    pub in_playlists: i64,
    /// Álbumes DISTINTOS con al menos una pista viva en el filtro (L07,
    /// #104): el contador de la cabecera no cuenta filas de `tracks` ni
    /// álbumes sin pistas vivas.
    pub albums: i64,
    /// Artistas DISTINTOS con al menos una pista viva en el filtro (L08,
    /// #105): pistas de `track_artists`, nunca ids de artista repetidos ni
    /// artistas sin pistas vivas.
    pub artists: i64,
    /// Pistas que comparten ISRC o huella con otra (107b, #447): el contador
    /// del chip «Duplicados», calculado sin su propia dimensión para que
    /// coincida con el total al aplicar el filtro.
    pub duplicates: i64,
    /// Pistas que el modo `only` devuelve con el resto del filtro actual
    /// (L09, #457/#466). Es el contador del chip «Cuarentena»: se calcula
    /// SIEMPRE en `only`, sin la dimensión de cuarentena, para que el número
    /// coincida con el total al aplicar el filtro, también con el modo
    /// `exclude` (por defecto) o `include` activo.
    pub quarantine: i64,
    /// Pistas distintas con fuente en cada servicio (badges: track_sources).
    pub by_service: Vec<ServiceCount>,
    /// Pistas distintas por cuenta (pertenencias: library_entries +
    /// playlists con dueño + library_memberships de L00). PUEDE superar el
    /// total global: una pista en dos cuentas cuenta en las dos; la UI no
    /// debe presentar la suma como total.
    pub by_account: Vec<AccountCount>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ServiceCount {
    pub service_id: i64,
    pub service_name: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct AccountCount {
    pub account_id: i64,
    pub display_name: Option<String>,
    pub service_name: String,
    pub count: i64,
}

/// Resultado de una llamada: página + total exacto + `has_more`.
///
/// Desde #619 no lleva contadores: la primera página se pinta sin esperar a
/// [`query_library_counts`], que la vista pide después.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryQueryResult {
    pub tracks: Vec<crate::commands::types::LibraryTrack>,
    pub total: i64,
    pub offset: i64,
    pub limit: i64,
    pub has_more: bool,
}

// ==========================================================================
// Expresiones SQL compartidas (una definición, varios usos: filtro y fila)
// ==========================================================================

/// Pertenencia viva (L01 + L00 + L09): el predicado de visibilidad es el del
/// servicio de cuarentena ([`sync_quarantine::live_track_sql`]): una pista
/// sin ninguna pertenencia viva no aparece, y una pertenencia marcada deja de
/// contar. Esa es la ÚNICA definición; este módulo no detecta ausencias.
///
/// Nombre del artista primario (subconsulta, sin depender de joins externos).
const PRIMARY_ARTIST_NAME_SQL: &str = "(SELECT a2.name FROM track_artists ta2 \
    JOIN artists a2 ON a2.id = ta2.artist_id \
    WHERE ta2.track_id = t.id AND ta2.role = 'primary' LIMIT 1)";

/// Título del álbum canónico de la pista.
const ALBUM_TITLE_SQL: &str = "(SELECT al2.title FROM albums al2 WHERE al2.id = t.album_id)";

/// Estado de descarga como subescalar (L14, #109): los cinco estados del
/// badge. Descargado manda sobre la cola: si el ledger `downloads` tiene
/// fichero, la pista está descargada aunque quede una fila de cola vieja.
/// Después, el estado activo de la cola (`downloading` antes que `queued`) y
/// el último fallo. `cancelled`/`complete` sin ledger no son un estado de
/// descarga: la pista queda `not_downloaded`. Una fila del ledger marcada
/// `missing_since` (#647: fichero borrado fuera de la app) no cuenta como
/// descargada.
///
/// La regla es ÚNICA: el filtro de la consulta de pistas, la fila y la
/// cobertura de álbum (`library_albums.rs`) leen esta misma expresión.
pub(crate) const DOWNLOAD_STATUS_SQL: &str = "(CASE \
    WHEN EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id AND d.file_path IS NOT NULL AND d.missing_since IS NULL) THEN 'downloaded' \
    WHEN EXISTS (SELECT 1 FROM download_queue dq WHERE dq.track_id = t.id AND dq.status = 'downloading') THEN 'downloading' \
    WHEN EXISTS (SELECT 1 FROM download_queue dq WHERE dq.track_id = t.id AND dq.status = 'queued') THEN 'queued' \
    WHEN EXISTS (SELECT 1 FROM download_queue dq WHERE dq.track_id = t.id AND dq.status = 'failed') THEN 'failed' \
    ELSE 'not_downloaded' END)";

/// Calidad efectiva de la descarga (L14, #109): formato + profundidad y
/// frecuencia reales del fichero (`FLAC 24/96`, `MP3`). Sale de la MISMA
/// fila `downloads` que el estado; no hay consulta por pista. `NULL` si la
/// pista no está descargada: una pista en cola no declara una calidad que
/// todavía no tiene.
pub(crate) const DOWNLOAD_QUALITY_SQL: &str = "(CASE \
    WHEN NOT EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id AND d.file_path IS NOT NULL AND d.missing_since IS NULL) THEN NULL \
    ELSE (SELECT NULLIF(TRIM( \
        CASE WHEN d.file_format IS NOT NULL AND TRIM(d.file_format) != '' THEN d.file_format || ' ' ELSE '' END || \
        CASE WHEN d.bit_depth IS NOT NULL AND d.sample_rate IS NOT NULL \
             THEN d.bit_depth || '/' || printf('%g', d.sample_rate / 1000.0) ELSE '' END \
    ), '') FROM downloads d WHERE d.track_id = t.id AND d.file_path IS NOT NULL AND d.missing_since IS NULL LIMIT 1) END)";

/// Bucket de calidad (misma clasificación que `get_audio_quality_distribution`
/// y el deep-link FE-10; `downloads.track_id` es UNIQUE, así que la
/// subescalar es equivalente al join original).
const QUALITY_BUCKET_SQL: &str = "(CASE \
    WHEN NOT EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id AND d.missing_since IS NULL) THEN NULL \
    WHEN EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id AND (COALESCE(d.bit_depth, 0) >= 24 OR COALESCE(d.sample_rate, 0) > 48000)) THEN 'Hi-Res (24-bit+)' \
    WHEN EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id AND d.file_format IN ('FLAC', 'ALAC', 'WAV')) THEN 'CD Quality' \
    ELSE 'Lossy' END)";

/// Calidad como texto: formato del download si existe, si no el de la mejor
/// fuente disponible (mismo orden que `idx_track_sources_best`).
const QUALITY_SQL: &str = "(COALESCE(\
    (SELECT d.file_format FROM downloads d WHERE d.track_id = t.id AND d.missing_since IS NULL LIMIT 1), \
    (SELECT ts.format FROM track_sources ts WHERE ts.track_id = t.id AND ts.format IS NOT NULL \
     ORDER BY ts.available DESC, ts.quality_score DESC LIMIT 1)))";

/// L-22: rango numérico de calidad para ordenar: 3 = 24-bit o más de 48 kHz,
/// 2 = sin pérdida, 1 = con pérdida, 0 = sin datos. Desempata la frecuencia.
const QUALITY_RANK_SQL: &str = "(COALESCE(\
    (SELECT CASE \
        WHEN COALESCE(d.bit_depth, 0) >= 24 OR COALESCE(d.sample_rate, 0) > 48000 THEN 3 \
        WHEN UPPER(d.file_format) IN ('FLAC', 'ALAC', 'WAV', 'AIFF') THEN 2 \
        WHEN d.file_format IS NOT NULL THEN 1 ELSE 0 END * 1000000 + COALESCE(d.sample_rate, 0) \
     FROM downloads d WHERE d.track_id = t.id AND d.missing_since IS NULL \
     ORDER BY COALESCE(d.bit_depth, 0) DESC, COALESCE(d.sample_rate, 0) DESC LIMIT 1), \
    (SELECT CASE \
        WHEN COALESCE(ts.bit_depth, 0) >= 24 OR COALESCE(ts.sample_rate, 0) > 48000 THEN 3 \
        WHEN UPPER(ts.format) IN ('FLAC', 'ALAC', 'WAV', 'AIFF') THEN 2 \
        ELSE 1 END * 1000000 + COALESCE(ts.sample_rate, 0) \
     FROM track_sources ts WHERE ts.track_id = t.id AND ts.format IS NOT NULL \
     ORDER BY ts.available DESC, ts.quality_score DESC LIMIT 1), 0))";

/// Metadata score (0-100) con los pesos guardados. Llega al álbum con
/// subconsultas para no depender de joins externos.
async fn metadata_score_sql(db: &SqlitePool) -> String {
    crate::services::metadata_score::load_points(db).await.sql(
        "(SELECT al2.title FROM albums al2 WHERE al2.id = t.album_id)",
        "(SELECT al2.cover_art_url FROM albums al2 WHERE al2.id = t.album_id)",
    )
}

// ==========================================================================
// Búsqueda FTS (L02, issue #99)
// ==========================================================================

/// Pesos bm25 en orden de columnas de `library_fts` (migración 0107:
/// título, artista, álbum, género, isrc). Criterio del issue #99:
/// título > artista > álbum > género > ISRC. Cuanto mayor el peso, más
/// manda la columna en la relevancia.
const FTS_BM25_WEIGHTS: &str = "10.0, 5.0, 3.0, 2.0, 1.0";

/// ¿Tiene forma de ISRC tras normalizar? 12 caracteres: 2 letras, 5
/// alfanuméricos y 5 dígitos (CC-XXX-YY-NNNNN).
fn looks_like_isrc(normalized: &str) -> bool {
    let b = normalized.as_bytes();
    b.len() == 12
        && b[..2].iter().all(u8::is_ascii_alphabetic)
        && b[2..7].iter().all(u8::is_ascii_alphanumeric)
        && b[7..].iter().all(u8::is_ascii_digit)
}

/// Consulta MATCH de FTS5 desde el texto del usuario:
/// - cada token se envuelve entre comillas (los caracteres especiales de
///   FTS5 no se interpretan; `"` interna se duplica);
/// - cada token va en modo prefijo (`"tok"*`): cada palabra escrita es el
///   comienzo de una palabra de la pista (AND entre ellas). El índice no lleva
///   stemmer (0142), así que un prefijo halla al menos lo que halla la palabra;
/// - si el texto completo tiene forma de ISRC, es un token EXACTO sin
///   prefijo (un ISRC no se busca solo por prefijo);
/// - los tokens sin ningún alfanumérico se descartan. `None` = texto sin
///   tokens de búsqueda: se comporta como texto vacío.
pub(crate) fn build_fts_match_query(raw: &str) -> Option<String> {
    let normalized = crate::services::track_identity::normalize_isrc(raw);
    if looks_like_isrc(&normalized) {
        return Some(format!("\"{normalized}\""));
    }
    let parts: Vec<String> = raw
        .split_whitespace()
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .map(|t| format!("\"{}\"*", t.replace('"', "\"\"")))
        .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Plan de búsqueda derivado del texto: la consulta MATCH ya construida y el
/// ISRC exacto si el texto tiene forma de ISRC. `None` = sin búsqueda activa
/// (texto vacío o sin tokens de búsqueda): manda el orden elegido.
struct SearchPlan {
    /// Consulta MATCH ya construida (escape + prefijo en cada token).
    fts_query: String,
    /// ISRC normalizado del texto, si tiene forma de ISRC. Con `Some`, los
    /// tracks con ese ISRC exacto van delante de las coincidencias por
    /// relevancia (criterio del issue #99).
    isrc_exact: Option<String>,
}

fn search_plan(query: &LibraryQuery) -> Option<SearchPlan> {
    let text = query
        .text
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())?;
    let normalized = crate::services::track_identity::normalize_isrc(text);
    let isrc_exact = looks_like_isrc(&normalized).then_some(normalized);
    let fts_query = build_fts_match_query(text)?;
    Some(SearchPlan {
        fts_query,
        isrc_exact,
    })
}

// ==========================================================================
// Construcción de WHERE (AND entre dimensiones, OR dentro de la lista)
// ==========================================================================

/// Dimensión que un contador excluye de sí mismo (story 11: cada chip se
/// calcula sin su propia condición).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dimension {
    All,
    Services,
    Accounts,
    Favorites,
    DownloadStatus,
    InPlaylists,
    Duplicates,
}

// ==========================================================================
// Pertenencia de playlist y apariciones (#108)
// ==========================================================================

/// Pertenencia viva de la biblioteca (L00/L01 + #77): la de
/// [`sync_quarantine::live_track_sql`] o una aparición viva. Las apariciones
/// de #77 son la evidencia de la playlist del proveedor; su cuarentena
/// derivada (playlist ausente o cuenta desvinculada) las excluye igual que
/// una pertenencia marcada.
fn live_library_membership_sql(track_alias: &str) -> String {
    format!(
        "({} OR {})",
        sync_quarantine::live_track_sql(track_alias),
        track_appearances::live_appearance_sql(track_alias)
    )
}

/// Cualquier pertenencia (viva o en cuarentena) para el modo `All`, con la
/// definición de pertenencia de sync_quarantine más las apariciones.
fn any_library_membership_sql(track_alias: &str) -> String {
    format!(
        "({} OR {})",
        sync_quarantine::track_membership_sql(track_alias, QuarantineFilter::All),
        track_appearances::any_appearance_sql(track_alias)
    )
}

/// Predicado de visibilidad de la biblioteca con las apariciones de #77
/// integradas: `Live` oculta lo marcado (pertenencia o aparición), `Gone`
/// deja lo que solo tiene evidencia en cuarentena y `All` mezcla.
pub(crate) fn library_membership_sql(track_alias: &str, filter: QuarantineFilter) -> String {
    let live = live_library_membership_sql(track_alias);
    match filter {
        QuarantineFilter::Live => live,
        QuarantineFilter::Gone => {
            format!(
                "(NOT {live} AND {})",
                any_library_membership_sql(track_alias)
            )
        }
        QuarantineFilter::All => any_library_membership_sql(track_alias),
    }
}

/// «En playlist viva»: la pista tiene una aparición viva, una fila de
/// playlist viva o una pertenencia viva de playlist. Es la ÚNICA definición
/// del filtro, el chip de cabecera y el badge de fila.
fn live_playlist_sql(track_alias: &str) -> String {
    let playlist_match = sync_quarantine::playlist_track_matches_filter_sql(
        "pl_lp",
        "pt_lp",
        QuarantineFilter::Live,
    );
    let membership_live = sync_quarantine::live_membership_sql("lm_lp");
    format!(
        "({} \
          OR EXISTS (SELECT 1 FROM playlist_tracks pt_lp \
                     JOIN playlists pl_lp ON pl_lp.id = pt_lp.playlist_id \
                     WHERE pt_lp.track_id = {track_alias}.id AND {playlist_match}) \
          OR EXISTS (SELECT 1 FROM library_memberships lm_lp \
                     WHERE lm_lp.track_id = {track_alias}.id \
                       AND lm_lp.collection_type = 'playlist' AND {membership_live}))",
        track_appearances::live_appearance_sql(track_alias)
    )
}

/// Número de playlists de la pista según el modo de cuarentena: playlists
/// DISTINTAS, sin duplicar la misma playlist aunque la evidencia venga de una
/// aparición, una fila legacy y una pertenencia a la vez.
fn playlist_count_sql(track_alias: &str, filter: QuarantineFilter) -> String {
    let appearance = track_appearances::appearance_row_matches_filter_sql("ta_pc", filter);
    let playlist_match =
        sync_quarantine::playlist_track_matches_filter_sql("pl_pc", "pt_pc", filter);
    let membership_match = sync_quarantine::membership_matches_filter_sql("lm_pc", filter);
    format!(
        "(SELECT COUNT(*) FROM ( \
             SELECT ps_pc.playlist_id AS playlist_id \
             FROM track_appearances ta_pc \
             JOIN playlist_sources ps_pc ON ps_pc.id = ta_pc.playlist_source_id \
             WHERE ta_pc.track_id = {track_alias}.id AND {appearance} \
             UNION \
             SELECT pl_pc.id FROM playlist_tracks pt_pc \
             JOIN playlists pl_pc ON pl_pc.id = pt_pc.playlist_id \
             WHERE pt_pc.track_id = {track_alias}.id AND {playlist_match} \
             UNION \
             SELECT lm_pc.collection_id FROM library_memberships lm_pc \
             WHERE lm_pc.track_id = {track_alias}.id \
               AND lm_pc.collection_type = 'playlist' AND {membership_match} \
         )) "
    )
}

/// WHERE dinámico con binds de texto. Los ids (`i64` del contrato serde) se
/// interpolan: un `i64` no portador de SQL es seguro por construcción.
struct WhereBuilder {
    fragments: Vec<String>,
    binds: Vec<String>,
}

impl WhereBuilder {
    fn new(filter: QuarantineFilter) -> Self {
        // La pertenencia entra SIEMPRE, con la definición de visibilidad del
        // servicio de cuarentena más las apariciones de #77: la lista refleja
        // lo importado y vivo, no un catálogo residual (story 3). El modo
        // elige si se oculta lo marcado (`Live`), se deja solo lo marcado
        // (`Gone`) o se mezcla.
        WhereBuilder {
            fragments: vec![library_membership_sql("t", filter)],
            binds: Vec::new(),
        }
    }

    /// Un fragmento puede traer varios binds (p. ej. el LIKE repetido).
    fn push_binds(&mut self, sql: String, binds: Vec<String>) {
        self.binds.extend(binds);
        self.fragments.push(sql);
    }

    fn finish(self) -> (String, Vec<String>) {
        let WhereBuilder { fragments, binds } = self;
        let sql = fragments
            .iter()
            .map(|f| format!("({f})"))
            .collect::<Vec<_>>()
            .join(" AND ");
        (sql, binds)
    }
}

/// Construye el WHERE de la consulta (o de un contador) según la dimensión
/// que se ignora.
fn build_where(query: &LibraryQuery, skip: Dimension) -> Result<(String, Vec<String>), String> {
    let filter = query.quarantine.filter();
    let mut w = WhereBuilder::new(filter);

    // Texto: FTS5 sobre library_fts (título, artista, álbum, género, ISRC).
    // Se COMBINA con los filtros (no sustituye la lista). Los caracteres
    // especiales de FTS van escapados y cada token en prefijo; un texto
    // sin tokens de búsqueda se comporta como texto vacío.
    if let Some(plan) = search_plan(query) {
        w.push_binds(
            "t.id IN (SELECT rowid FROM library_fts WHERE library_fts MATCH ?)".to_owned(),
            vec![plan.fts_query],
        );
    }

    // Cuenta + servicio sobre la MISMA pertenencia (favorito, playlist con
    // dueño o pertenencia L00 en ese servicio); servicio solo, sobre las
    // fuentes (badges). Las pertenencias se evalúan con el MISMO filtro de
    // cuarentena que la lista: el total de un chip de cuenta debe coincidir
    // con lo que se ve al aplicarlo.
    let has_services = !query.service_ids.is_empty() && skip != Dimension::Services;
    let has_accounts = !query.account_ids.is_empty() && skip != Dimension::Accounts;
    if has_services && has_accounts {
        let accounts = inline_ids(&query.account_ids);
        let services = inline_ids(&query.service_ids);
        let entry_match = sync_quarantine::favorite_entry_matches_filter_sql("le_c", filter);
        let playlist_match =
            sync_quarantine::playlist_track_matches_filter_sql("pl_c", "pt_c", filter);
        let membership_match = sync_quarantine::membership_matches_filter_sql("lm_c", filter);
        let appearance_match = track_appearances::appearance_row_matches_filter_sql("ta_c", filter);
        w.fragments.push(format!(
            "(EXISTS (SELECT 1 FROM library_entries le_c \
                JOIN accounts ac_c ON ac_c.id = le_c.account_id \
                JOIN services sv_c ON sv_c.id = ac_c.service_id \
                WHERE le_c.track_id = t.id AND le_c.account_id IN ({accounts}) \
                  AND sv_c.id IN ({services}) AND {entry_match}) \
             OR EXISTS (SELECT 1 FROM playlist_tracks pt_c \
                JOIN playlists pl_c ON pl_c.id = pt_c.playlist_id \
                JOIN accounts ac_c ON ac_c.id = pl_c.account_id \
                JOIN services sv_c ON sv_c.id = ac_c.service_id \
                WHERE pt_c.track_id = t.id AND pl_c.account_id IN ({accounts}) \
                  AND sv_c.id IN ({services}) AND {playlist_match}) \
             OR EXISTS (SELECT 1 FROM library_memberships lm_c \
                JOIN accounts ac_c ON ac_c.id = lm_c.account_id \
                JOIN services sv_c ON sv_c.id = ac_c.service_id \
                WHERE lm_c.track_id = t.id AND lm_c.account_id IN ({accounts}) \
                  AND sv_c.id IN ({services}) AND {membership_match}) \
             OR EXISTS (SELECT 1 FROM track_appearances ta_c \
                JOIN accounts ac_c ON ac_c.id = ta_c.account_id \
                JOIN services sv_c ON sv_c.id = ac_c.service_id \
                WHERE ta_c.track_id = t.id AND ta_c.account_id IN ({accounts}) \
                  AND sv_c.id IN ({services}) AND {appearance_match}))"
        ));
    } else {
        if has_services {
            let services = inline_ids(&query.service_ids);
            w.fragments.push(format!(
                "EXISTS (SELECT 1 FROM track_sources ts_f JOIN services s_f ON s_f.id = ts_f.service_id \
                 WHERE ts_f.track_id = t.id AND ts_f.service_id IN ({services}))"
            ));
        }
        if has_accounts {
            let accounts = inline_ids(&query.account_ids);
            let entry_match = sync_quarantine::favorite_entry_matches_filter_sql("le_a", filter);
            let playlist_match =
                sync_quarantine::playlist_track_matches_filter_sql("pl_a", "pt_a", filter);
            let membership_match = sync_quarantine::membership_matches_filter_sql("lm_a", filter);
            let appearance_match =
                track_appearances::appearance_row_matches_filter_sql("ta_a", filter);
            w.fragments.push(format!(
                "(EXISTS (SELECT 1 FROM library_entries le_a \
                    WHERE le_a.track_id = t.id AND le_a.account_id IN ({accounts}) \
                      AND {entry_match}) \
                 OR EXISTS (SELECT 1 FROM playlist_tracks pt_a \
                    JOIN playlists pl_a ON pl_a.id = pt_a.playlist_id \
                    WHERE pt_a.track_id = t.id AND pl_a.account_id IN ({accounts}) \
                      AND {playlist_match}) \
                 OR EXISTS (SELECT 1 FROM library_memberships lm_a \
                    WHERE lm_a.track_id = t.id AND lm_a.account_id IN ({accounts}) \
                      AND {membership_match}) \
                 OR EXISTS (SELECT 1 FROM track_appearances ta_a \
                    WHERE ta_a.track_id = t.id AND ta_a.account_id IN ({accounts}) \
                      AND {appearance_match}))"
            ));
        }
    }

    // Colecciones (L00, #97 + L09, #457): las cuatro del contrato.
    // `favorite` y `playlist` ven sus DOS fuentes (los bordes de L01 y las
    // pertenencias de 0112); `album`/`artist` entran solo por la pertenencia
    // completa de `library_memberships` (0112). Cada fuente respeta el modo
    // de cuarentena para no ofrecer como filtro una colección ya oculta.
    if !query.collections.is_empty() {
        let mut kinds = Vec::new();
        for collection in &query.collections {
            match collection {
                CollectionFilter::Favorite => {
                    let entry_match =
                        sync_quarantine::favorite_entry_matches_filter_sql("le_k", filter);
                    let membership_match =
                        sync_quarantine::membership_matches_filter_sql("lm_k", filter);
                    kinds.push(format!(
                        "(EXISTS (SELECT 1 FROM library_entries le_k \
                                  WHERE le_k.track_id = t.id AND {entry_match}) \
                         OR EXISTS (SELECT 1 FROM library_memberships lm_k \
                          WHERE lm_k.track_id = t.id AND lm_k.collection_type = 'favorite' \
                            AND {membership_match}))"
                    ));
                }
                CollectionFilter::Playlist => {
                    let playlist_match =
                        sync_quarantine::playlist_track_matches_filter_sql("pl_k", "pt_k", filter);
                    let membership_match =
                        sync_quarantine::membership_matches_filter_sql("lm_k", filter);
                    let appearance_match =
                        track_appearances::track_has_matching_appearance_sql("t", filter);
                    kinds.push(format!(
                        "(EXISTS (SELECT 1 FROM playlist_tracks pt_k \
                                  JOIN playlists pl_k ON pl_k.id = pt_k.playlist_id \
                                  WHERE pt_k.track_id = t.id AND {playlist_match}) \
                         OR EXISTS (SELECT 1 FROM library_memberships lm_k \
                          WHERE lm_k.track_id = t.id AND lm_k.collection_type = 'playlist' \
                            AND {membership_match}) \
                         OR {appearance_match})"
                    ));
                }
                CollectionFilter::Album => {
                    let membership_match =
                        sync_quarantine::membership_matches_filter_sql("lm_k", filter);
                    kinds.push(format!(
                        "EXISTS (SELECT 1 FROM library_memberships lm_k \
                         WHERE lm_k.track_id = t.id AND lm_k.collection_type = 'album' \
                           AND {membership_match})"
                    ));
                }
                CollectionFilter::Artist => {
                    let membership_match =
                        sync_quarantine::membership_matches_filter_sql("lm_k", filter);
                    kinds.push(format!(
                        "EXISTS (SELECT 1 FROM library_memberships lm_k \
                         WHERE lm_k.track_id = t.id AND lm_k.collection_type = 'artist' \
                           AND {membership_match})"
                    ));
                }
            }
        }
        w.fragments.push(format!("({})", kinds.join(" OR ")));
    }

    // Solo favoritos. El contador propio (Dimension::Favorites) lo omite.
    if query.favorites_only && skip != Dimension::Favorites {
        w.fragments.push("t.is_favorite = 1".to_owned());
    }

    // Estado de descarga.
    if !query.download_statuses.is_empty() && skip != Dimension::DownloadStatus {
        let statuses = query
            .download_statuses
            .iter()
            .map(|s| format!("'{}'", s.sql()))
            .collect::<Vec<_>>()
            .join(", ");
        w.fragments
            .push(format!("{DOWNLOAD_STATUS_SQL} IN ({statuses})"));
    }

    // Buckets de calidad.
    if !query.quality_buckets.is_empty() {
        let buckets = query
            .quality_buckets
            .iter()
            .map(|b| format!("'{}'", b.label()))
            .collect::<Vec<_>>()
            .join(", ");
        w.fragments
            .push(format!("{QUALITY_BUCKET_SQL} IN ({buckets})"));
    }

    // «En playlist»: la pista pertenece a alguna playlist VIVA. La definición
    // incluye las apariciones de #77 (una pista que solo vive en una playlist
    // aparece y se filtra), las filas de playlist y la pertenencia de L00.
    if let Some(in_playlists) = query.in_playlists {
        if skip != Dimension::InPlaylists {
            let any_playlist = live_playlist_sql("t");
            match in_playlists {
                true => w.fragments.push(any_playlist),
                false => w.fragments.push(format!("NOT ({any_playlist})")),
            }
        }
    }

    // Duplicados (107b, #447; #779): ver [`duplicate_sql`].
    if let Some(duplicates) = query.duplicates {
        if skip != Dimension::Duplicates {
            match duplicates {
                DuplicatesFilter::Only => w.fragments.push(duplicate_sql(query)),
                DuplicatesFilter::Exclude => {
                    w.fragments.push(format!("NOT {}", duplicate_sql(query)))
                }
            }
        }
    }

    // Género exacto (OR dentro de la lista).
    if !query.genre.is_empty() {
        let placeholders = vec!["?"; query.genre.len()].join(", ");
        w.fragments.push(format!("t.genre IN ({placeholders})"));
        w.binds.extend(query.genre.iter().cloned());
    }

    // Huecos de metadatos (PL-13): mismo cálculo para toda la biblioteca.
    if !query.metadata_issues.is_empty() {
        let score = query.metadata_score_sql.as_deref().unwrap_or("NULL");
        let issues = query
            .metadata_issues
            .iter()
            .map(|issue| issue.sql(score))
            .collect::<Vec<_>>()
            .join(" OR ");
        w.fragments.push(format!("({issues})"));
    }

    Ok(w.finish())
}

/// Condición «es un duplicado»: clúster de clave fuerte o fusión propuesta.
fn duplicate_sql(query: &LibraryQuery) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM track_duplicate_clusters dc WHERE dc.track_id = t.id) \
          OR t.id IN ({}))",
        inline_ids(&query.identity_duplicate_ids)
    )
}

/// Deja en `query` las pistas de los grupos que la puerta de identidad propone
/// fusionar (#779). Se llama una vez por consulta, antes de traducir filtros.
pub(crate) async fn fill_identity_duplicates(
    conn: &mut SqliteConnection,
    query: &mut LibraryQuery,
) -> Result<(), String> {
    query.identity_duplicate_ids = find_merge_groups(conn)
        .await
        .map_err(|e| format!("query_library: error buscando duplicados: {e}"))?
        .into_iter()
        .flat_map(|group| std::iter::once(group.keep_track_id).chain(group.merge_track_ids))
        .collect();
    Ok(())
}

async fn identity_duplicates_for(
    db: &SqlitePool,
    cache: Option<&IdentityDuplicatesCache>,
    mut query: LibraryQuery,
) -> Result<LibraryQuery, String> {
    if let Some(cache) = cache {
        let ids = cache
            .get_or_compute(db)
            .await
            .map_err(|e| format!("query_library: error buscando duplicados: {e}"))?;
        query.identity_duplicate_ids = (*ids).clone();
        return Ok(query);
    }
    let mut conn = db
        .acquire()
        .await
        .map_err(|e| format!("query_library: no se pudo abrir conexión: {e}"))?;
    fill_identity_duplicates(&mut conn, &mut query).await?;
    Ok(query)
}

fn inline_ids(ids: &[i64]) -> String {
    ids.iter()
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// WHERE del filtro de la consulta, sin paginación ni orden, para el runner
/// de acciones por lotes (L05, #102). Es la MISMA traducción que usa
/// [`query_library`]: el runner no reimplementa filtros ni pertenencia.
pub(crate) fn filter_where(query: &LibraryQuery) -> Result<(String, Vec<String>), String> {
    build_where(query, Dimension::All)
}

/// Cláusula ORDER BY. Con búsqueda activa: ISRC exacto delante (si el texto
/// tiene forma de ISRC), relevancia bm25 después (título > artista > álbum >
/// género > ISRC) y los desempates estables de siempre. Sin búsqueda: nulos/
/// centinelas al final, dirección SOLO en la clave primaria, desempates
/// siempre título `NOCASE`, artista e id ascendentes.
///
/// Devuelve la SQL y los binds de la cláusula (el ISRC exacto). La cláusula
/// exige `library_fts` en el FROM — solo la usa la consulta de ids de página;
/// las filas se devuelven siguiendo ese mismo orden de ids.
fn order_clause(query: &LibraryQuery, metadata_score: &str) -> (String, Vec<String>) {
    let search = search_plan(query);
    let mut binds: Vec<String> = Vec::new();

    if let Some(search) = search {
        let mut clauses = Vec::new();
        if let Some(isrc) = &search.isrc_exact {
            clauses.push(
                "(CASE WHEN REPLACE(UPPER(t.isrc), '-', '') = ? THEN 0 ELSE 1 END) ASC".to_owned(),
            );
            binds.push(isrc.clone());
        }
        clauses.push(format!("bm25(library_fts, {FTS_BM25_WEIGHTS}) ASC"));
        clauses.push("t.title COLLATE NOCASE ASC".to_owned());
        clauses.push(format!(
            "{PRIMARY_ARTIST_NAME_SQL} IS NULL ASC, {PRIMARY_ARTIST_NAME_SQL} ASC"
        ));
        clauses.push("t.id ASC".to_owned());
        return (clauses.join(", "), binds);
    }

    let dir = query.direction.sql();
    // DateAdded (L00, #97): el materializado `tracks.library_added_at`
    // (máximo added_at vivo no nulo/distinto de 1970, con created_at como
    // respaldo). Centinela '' y NULL se tratan igual para que el desempate
    // por título decida dentro del bloque de "sin fecha".
    let (primary, guard) = match query.sort {
        LibrarySortKey::DateAdded => (
            "COALESCE(t.library_added_at, '')".to_owned(),
            "(t.library_added_at IS NULL OR t.library_added_at = '')".to_owned(),
        ),
        LibrarySortKey::Title => (
            "t.title COLLATE NOCASE".to_owned(),
            "t.title IS NULL".to_owned(),
        ),
        LibrarySortKey::Artist => (
            PRIMARY_ARTIST_NAME_SQL.to_owned(),
            format!("{PRIMARY_ARTIST_NAME_SQL} IS NULL"),
        ),
        LibrarySortKey::Album => (
            ALBUM_TITLE_SQL.to_owned(),
            format!("{ALBUM_TITLE_SQL} IS NULL"),
        ),
        LibrarySortKey::Duration => (
            "t.duration_ms".to_owned(),
            "t.duration_ms IS NULL".to_owned(),
        ),
        // L-22: orden por rango numérico (24-bit > CD > con pérdida), no
        // alfabético por el nombre del formato.
        LibrarySortKey::Quality => (
            QUALITY_RANK_SQL.to_owned(),
            format!("{QUALITY_SQL} IS NULL"),
        ),
        LibrarySortKey::MetadataScore => (
            metadata_score.to_owned(),
            format!("{metadata_score} IS NULL"),
        ),
    };
    (
        format!(
            "{guard} ASC, {primary} {dir}, \
         t.title COLLATE NOCASE ASC, \
         {PRIMARY_ARTIST_NAME_SQL} IS NULL ASC, {PRIMARY_ARTIST_NAME_SQL} ASC, \
         t.id ASC"
        ),
        binds,
    )
}

// ==========================================================================
// Proyección de fila (una fila por tracks.id, badges agregados en la misma
// consulta — sin N+1)
// ==========================================================================

/// Proyección de fila: idéntica semántica a la de `get_library` (la vista
/// mapea igual), pero con las expresiones compartidas de este módulo para
/// que el filtro y la fila mostrada nunca diverjan.
const ROW_COLUMNS_SQL: &str = "
        t.id,
        t.title,
        {PRIMARY_ARTIST} as artist_name,
        (SELECT a2.id FROM track_artists ta2
         JOIN artists a2 ON a2.id = ta2.artist_id
         WHERE ta2.track_id = t.id AND ta2.role = 'primary'
         LIMIT 1) as artist_id,
        al.title as album_name,
        al.id as album_id,
        t.duration_ms,
        t.isrc,
        GROUP_CONCAT(DISTINCT s.name) as services,
        {IMPORTED_FROM} as imported_from,
        {PLAYLIST_COUNT} as playlist_count,
        COALESCE(d.effective_service, (SELECT s_dl.name FROM services s_dl WHERE s_dl.id = d.source_service_id)) as downloaded_from,
        (SELECT GROUP_CONCAT(DISTINCT s_avail.name)
         FROM track_sources ts_avail
         JOIN services s_avail ON s_avail.id = ts_avail.service_id
         WHERE ts_avail.track_id = t.id AND ts_avail.availability_status = 'available') as available_services,
        (SELECT GROUP_CONCAT(s_all.name || ':' || COALESCE(ts_all.availability_status, 'unknown_unchecked'), ', ')
         FROM track_sources ts_all
         JOIN services s_all ON s_all.id = ts_all.service_id
         WHERE ts_all.track_id = t.id) as availability_summary,
        {QUALITY} as quality,
        {QUALITY_BUCKET} as quality_bucket,
        {DOWNLOAD_STATUS} as download_status,
        {DOWNLOAD_QUALITY} as download_quality,
        {METADATA_SCORE} as metadata_score,
        {LYRICS_TYPE} as lyrics_type,
        al.cover_art_url as cover_art_url,
        ts_spot.service_track_id as spotify_track_id,
        t.track_number,
        t.disc_number,
        t.genre,
        t.bpm,
        t.musical_key,
        t.release_year,
        t.musicbrainz_id as musicbrainz_id,
        t.explicit,
        t.is_favorite,
        t.favorite_at,
        d.file_path,
        t.display_title,
        COALESCE(t.source_title, t.title) as source_title,
        COALESCE(t.file_disambiguator, d.file_disambiguator) as file_disambiguator,
        {QUARANTINED} as quarantined,
        {QUARANTINE_REASON} as quarantine_reason,
        {QUARANTINE_LAST_SEEN} as quarantine_last_seen_at,
        (SELECT a_al.name FROM album_artists aa_al
         JOIN artists a_al ON a_al.id = aa_al.artist_id
         WHERE aa_al.album_id = t.album_id
         ORDER BY aa_al.is_primary DESC, aa_al.rowid LIMIT 1) as album_artist_name,
        t.subgenre,
        t.record_label,
        (SELECT GROUP_CONCAT(a_cr.name, ', ') FROM track_credits tc_cr
         JOIN artists a_cr ON a_cr.id = tc_cr.artist_id
         WHERE tc_cr.track_id = t.id AND tc_cr.role = 'composer') as composer,
        al.upc as album_upc,
        COALESCE(al.musicbrainz_id, d.musicbrainz_release_id) as album_musicbrainz_id,
        al.is_compilation as album_is_compilation,
        t.energy,
        t.danceability,
        t.valence,
        d.file_format as file_format,
        d.file_size_bytes as file_size_bytes,
        d.bit_depth as file_bit_depth,
        d.sample_rate as file_sample_rate";

fn imported_from_sql(filter: QuarantineFilter) -> String {
    let entry = sync_quarantine::favorite_entry_matches_filter_sql("le", filter);
    let membership = sync_quarantine::membership_matches_filter_sql("lm_imp", filter);
    let appearance = track_appearances::appearance_row_matches_filter_sql("ta_imp", filter);
    format!(
        "(SELECT GROUP_CONCAT(DISTINCT s_imp.name) \
          FROM (SELECT le.account_id AS account_id FROM library_entries le \
                WHERE le.track_id = t.id AND {entry} \
                UNION \
                SELECT lm_imp.account_id FROM library_memberships lm_imp \
                WHERE lm_imp.track_id = t.id AND {membership} \
                UNION \
                SELECT ta_imp.account_id FROM track_appearances ta_imp \
                WHERE ta_imp.track_id = t.id AND {appearance}) m_imp \
          JOIN accounts acc ON acc.id = m_imp.account_id \
          JOIN services s_imp ON s_imp.id = acc.service_id)"
    )
}

/// La pista tiene alguna causa de cuarentena (marca directa o una fuente de
/// playlist ausente). En `exclude` una pista con una pertenencia viva puede
/// seguir marcada: es cuarentena parcial y el panel debe poder decir cuál.
fn track_quarantined_sql() -> String {
    format!(
        "CASE WHEN EXISTS ({}) THEN 1 ELSE 0 END",
        sync_quarantine::track_quarantine_evidence_sql("t.id")
    )
}

fn track_quarantine_reason_sql() -> String {
    format!(
        "(SELECT e.reason FROM ({}) e \
          ORDER BY e.last_seen_at DESC, e.reason ASC LIMIT 1)",
        sync_quarantine::track_quarantine_evidence_sql("t.id")
    )
}

fn track_quarantine_last_seen_sql() -> String {
    format!(
        "(SELECT MAX(e.last_seen_at) FROM ({}) e)",
        sync_quarantine::track_quarantine_evidence_sql("t.id")
    )
}

fn page_rows_sql(filter: QuarantineFilter, metadata_score: &str) -> String {
    ROW_COLUMNS_SQL
        .replace("{PRIMARY_ARTIST}", PRIMARY_ARTIST_NAME_SQL)
        .replace("{IMPORTED_FROM}", &imported_from_sql(filter))
        .replace("{PLAYLIST_COUNT}", &playlist_count_sql("t", filter))
        .replace("{QUALITY}", QUALITY_SQL)
        .replace("{QUALITY_BUCKET}", QUALITY_BUCKET_SQL)
        .replace("{DOWNLOAD_STATUS}", DOWNLOAD_STATUS_SQL)
        .replace("{DOWNLOAD_QUALITY}", DOWNLOAD_QUALITY_SQL)
        .replace("{METADATA_SCORE}", metadata_score)
        .replace("{QUARANTINED}", &track_quarantined_sql())
        .replace("{QUARANTINE_REASON}", &track_quarantine_reason_sql())
        .replace("{QUARANTINE_LAST_SEEN}", &track_quarantine_last_seen_sql())
        .replace(
            "{LYRICS_TYPE}",
            &crate::services::lyrics_versions::active_lyrics_type_sql("t.id"),
        )
}

// ==========================================================================
// La consulta
// ==========================================================================

/// Total exacto del filtro: la MISMA consulta para la página y para los
/// contadores, para que `counts.total` y `result.total` no puedan divergir.
async fn fetch_total(db: &SqlitePool, where_sql: &str, binds: &[String]) -> Result<i64, String> {
    let sql = format!("SELECT COUNT(DISTINCT t.id) FROM tracks t WHERE {where_sql}");
    let mut query = sqlx::query_as::<_, (i64,)>(&sql);
    for bind in binds {
        query = query.bind(bind);
    }
    let (total,): (i64,) = query
        .fetch_one(db)
        .await
        .map_err(|e| format!("query_library: error contando: {e}"))?;
    Ok(total)
}

/// Consulta de biblioteca v2 (issue #98). Recibe el pool — la costura de
/// prueba es esta función, no el comando de Tauri.
pub async fn query_library(
    db: &SqlitePool,
    query: LibraryQuery,
) -> Result<LibraryQueryResult, String> {
    query_library_inner(db, None, query).await
}

/// Variante con caché en memoria por epoch del catálogo, usada por el comando
/// Tauri para evitar recomputar `find_merge_groups` entre lecturas consecutivas.
pub async fn query_library_cached(
    db: &SqlitePool,
    cache: &IdentityDuplicatesCache,
    query: LibraryQuery,
) -> Result<LibraryQueryResult, String> {
    query_library_inner(db, Some(cache), query).await
}

async fn query_library_inner(
    db: &SqlitePool,
    cache: Option<&IdentityDuplicatesCache>,
    query: LibraryQuery,
) -> Result<LibraryQueryResult, String> {
    let query = match query.duplicates {
        Some(_) => identity_duplicates_for(db, cache, query).await?,
        None => query,
    };
    let offset = query.offset.max(0);
    let limit = query.limit.unwrap_or(100).clamp(1, 200);
    let plan = search_plan(&query);
    let searching = plan.is_some();
    let metadata_score = metadata_score_sql(db).await;
    let mut query = query;
    if !query.metadata_issues.is_empty() {
        query.metadata_score_sql = Some(metadata_score.clone());
    }
    let (order, order_binds) = order_clause(&query, &metadata_score);
    // Con búsqueda activa la cláusula de relevancia (bm25) exige la tabla
    // FTS en el FROM con SU constraint MATCH (el de la subconsulta de filtro
    // no la cubre): la fila de FTS es 1:1 con el track (rebuild de 0107),
    // así que el join no descarta ni duplica filas.
    let fts_join = if searching {
        " JOIN library_fts ON library_fts.rowid = t.id"
    } else {
        ""
    };

    // Total exacto del filtro (independiente de la página).
    let (where_all, binds_all) = build_where(&query, Dimension::All)?;
    let total = fetch_total(db, &where_all, &binds_all).await?;

    // Ids de la página, ordenados en servidor. Con búsqueda: ISRC exacto
    // delante y relevancia bm25 después (con el MATCH sobre la instancia
    // unida); sin ella, el orden elegido.
    let page_ids_sql = if searching {
        format!(
            "SELECT t.id FROM tracks t{fts_join} WHERE ({where_all}) AND library_fts MATCH ? \
             ORDER BY {order} LIMIT {limit} OFFSET {offset}"
        )
    } else {
        format!(
            "SELECT t.id FROM tracks t WHERE {where_all} ORDER BY {order} LIMIT {limit} OFFSET {offset}"
        )
    };
    let mut page_ids_query = sqlx::query_as::<_, (i64,)>(&page_ids_sql);
    for bind in &binds_all {
        page_ids_query = page_ids_query.bind(bind);
    }
    if let Some(plan) = &plan {
        page_ids_query = page_ids_query.bind(&plan.fts_query);
    }
    for bind in order_binds.iter() {
        page_ids_query = page_ids_query.bind(bind);
    }
    let page_ids: Vec<(i64,)> = page_ids_query
        .fetch_all(db)
        .await
        .map_err(|e| format!("query_library: error paginando: {e}"))?;
    let page_ids = page_ids.into_iter().map(|(id,)| id).collect::<Vec<_>>();

    // Filas de la página: una consulta con los badges agregados (GROUP_CONCAT),
    // sin N+1. Sin ids no se consulta nada. El WHERE es solo la lista de ids
    // (ya pasaron el filtro): sin binds que encajar. Sin ORDER BY en SQL: el
    // orden lo decidió la consulta de ids (con búsqueda, relevancia bm25 que
    // aquí no se puede reproducir sin contexto MATCH) y se restaura en Rust.
    let mut tracks: Vec<crate::commands::types::LibraryTrack> = Vec::new();
    if !page_ids.is_empty() {
        let ids = inline_ids(&page_ids);
        let rows_sql = format!(
            "SELECT {} \
             FROM tracks t \
             LEFT JOIN albums al ON al.id = t.album_id \
             LEFT JOIN track_sources ts ON ts.track_id = t.id \
             LEFT JOIN services s ON s.id = ts.service_id \
             LEFT JOIN track_sources ts_spot ON ts_spot.track_id = t.id AND ts_spot.service_id = (SELECT id FROM services WHERE name = 'spotify') \
             LEFT JOIN downloads d ON d.track_id = t.id \
             WHERE t.id IN ({ids}) \
             GROUP BY t.id",
            page_rows_sql(query.quarantine.filter(), &metadata_score)
        );
        let mut rows = sqlx::query_as::<_, crate::commands::types::LibraryTrack>(&rows_sql)
            .fetch_all(db)
            .await
            .map_err(|e| format!("query_library: error leyendo filas: {e}"))?;

        // Misma verificación de ficheros que get_library: un download cuyo
        // fichero desapareció baja a not_downloaded.
        crate::commands::library::verify_page_files(&mut rows).await?;

        // Orden de la página = orden de los ids (relevancia o elegido).
        let mut by_id: std::collections::HashMap<i64, crate::commands::types::LibraryTrack> =
            rows.into_iter().map(|t| (t.id, t)).collect();
        for id in &page_ids {
            if let Some(track) = by_id.remove(id) {
                tracks.push(track);
            }
        }
    }

    let has_more = offset + (tracks.len() as i64) < total;

    Ok(LibraryQueryResult {
        tracks,
        total,
        offset,
        limit,
        has_more,
    })
}

/// Contadores de cabecera en UNA llamada aparte (issue #619): la vista pide
/// primero las filas y luego esto, para que la lista no espere al contador
/// «por cuenta», que es el más caro. Es el MISMO cálculo que antes hacía
/// `query_library` en `offset == 0`; el `total` se recalcula aquí para que el
/// contador y la cabecera no puedan divergir.
pub async fn query_library_counts(
    db: &SqlitePool,
    query: LibraryQuery,
) -> Result<LibraryQueryCounts, String> {
    query_library_counts_inner(db, None, query).await
}

/// Variante con caché en memoria por epoch del catálogo, usada por el comando
/// Tauri para evitar recomputar `find_merge_groups` entre búsquedas y filtros.
pub async fn query_library_counts_cached(
    db: &SqlitePool,
    cache: &IdentityDuplicatesCache,
    query: LibraryQuery,
) -> Result<LibraryQueryCounts, String> {
    query_library_counts_inner(db, Some(cache), query).await
}

async fn query_library_counts_inner(
    db: &SqlitePool,
    cache: Option<&IdentityDuplicatesCache>,
    mut query: LibraryQuery,
) -> Result<LibraryQueryCounts, String> {
    if !query.metadata_issues.is_empty() {
        query.metadata_score_sql = Some(metadata_score_sql(db).await);
    }
    if query.duplicates.is_some() {
        query = identity_duplicates_for(db, cache, query).await?;
    }
    build_counts(db, cache, &query).await
}

/// Plan de la consulta de conteo (EXPLAIN QUERY PLAN) para la verificación
/// de los issues #98 y #97. Entra por los índices de pertenencia: los de
/// L01 (`idx_library_track`, `idx_playlist_tracks_track`,
/// `idx_track_sources_*`) y los de L00 en `library_memberships`
/// (`idx_library_memberships_track_added`, `idx_library_memberships_account_track`,
/// 0112). Esta función es el punto de re-verificación del plan.
#[cfg(any(test, feature = "test-helpers"))]
pub async fn query_plan(db: &SqlitePool, query: &LibraryQuery) -> Result<Vec<String>, String> {
    let (where_all, binds) = build_where(query, Dimension::All)?;
    let sql =
        format!("EXPLAIN QUERY PLAN SELECT COUNT(DISTINCT t.id) FROM tracks t WHERE {where_all}");
    let mut q = sqlx::query_as::<_, (i64, i64, i64, String)>(&sql);
    for bind in &binds {
        q = q.bind(bind);
    }
    let rows = q
        .fetch_all(db)
        .await
        .map_err(|e| format!("query_plan: {e}"))?;
    Ok(rows.into_iter().map(|(_, _, _, detail)| detail).collect())
}
async fn count_matching(
    db: &SqlitePool,
    query: &LibraryQuery,
    skip: Dimension,
    extra_condition: &str,
) -> Result<i64, String> {
    let (where_sql, binds) = build_where(query, skip)?;
    let sql = format!(
        "SELECT COUNT(DISTINCT t.id) FROM tracks t WHERE ({where_sql}) AND ({extra_condition})"
    );
    let mut q = sqlx::query_as::<_, (i64,)>(&sql);
    for bind in &binds {
        q = q.bind(bind);
    }
    let (count,): (i64,) = q
        .fetch_one(db)
        .await
        .map_err(|e| format!("query_library: error contando: {e}"))?;
    Ok(count)
}

/// Álbumes distintos con al menos una pista viva del filtro (L07, #104).
/// Es el contador de la cabecera y `COUNT(DISTINCT t.album_id)` — no una
/// fila por pista ni un álbum sin pistas vivas.
async fn count_albums(db: &SqlitePool, query: &LibraryQuery) -> Result<i64, String> {
    let (where_sql, binds) = build_where(query, Dimension::All)?;
    let sql = format!(
        "SELECT COUNT(DISTINCT t.album_id) FROM tracks t \
         WHERE ({where_sql}) AND t.album_id IS NOT NULL"
    );
    let mut q = sqlx::query_as::<_, (i64,)>(&sql);
    for bind in &binds {
        q = q.bind(bind);
    }
    let (count,): (i64,) = q
        .fetch_one(db)
        .await
        .map_err(|e| format!("query_library: error contando álbumes: {e}"))?;
    Ok(count)
}

/// Artistas distintos con al menos una pista viva del filtro (L08, #105).
/// Es el contador de la cabecera y `COUNT(DISTINCT ta.artist_id)` — no una
/// fila por pista ni un artista sin pistas vivas.
async fn count_artists(db: &SqlitePool, query: &LibraryQuery) -> Result<i64, String> {
    let (where_sql, binds) = build_where(query, Dimension::All)?;
    let sql = format!(
        "SELECT COUNT(DISTINCT ta.artist_id) FROM tracks t \
         JOIN track_artists ta ON ta.track_id = t.id \
         WHERE {where_sql}"
    );
    let mut q = sqlx::query_as::<_, (i64,)>(&sql);
    for bind in &binds {
        q = q.bind(bind);
    }
    let (count,): (i64,) = q
        .fetch_one(db)
        .await
        .map_err(|e| format!("query_library: error contando artistas: {e}"))?;
    Ok(count)
}

/// Por servicio (badges: track_sources), sin el propio filtro de servicios.
async fn count_by_service(
    db: &SqlitePool,
    query: &LibraryQuery,
) -> Result<Vec<ServiceCount>, String> {
    let (where_svc, binds_svc) = build_where(query, Dimension::Services)?;
    let by_service_sql = format!(
        "SELECT s.id AS service_id, s.name AS service_name, COUNT(DISTINCT t.id) AS count \
         FROM tracks t \
         JOIN track_sources ts ON ts.track_id = t.id \
         JOIN services s ON s.id = ts.service_id \
         WHERE {where_svc} \
         GROUP BY s.id, s.name \
         ORDER BY s.name COLLATE NOCASE"
    );
    let mut by_service_query = sqlx::query_as::<_, ServiceCount>(&by_service_sql);
    for bind in &binds_svc {
        by_service_query = by_service_query.bind(bind);
    }
    by_service_query
        .fetch_all(db)
        .await
        .map_err(|e| format!("query_library: error contando servicios: {e}"))
}

/// Por cuenta (L00, #97 + L09, #457): pertenencias de las TRES fuentes
/// (favoritos por cuenta, playlists con dueño y pertenencias completas
/// de library_memberships: álbumes, artistas, compras e importación
/// local), sin el propio filtro de cuentas, y cada fuente según el modo
/// de cuarentena. El UNION deduplica los pares (cuenta, pista) — las
/// pertenencias espejo de L00 no duplican — y el COUNT es de PISTAS
/// DISTINTAS por cuenta: puede superar el total global (una pista en dos
/// cuentas cuenta en las dos). El conjunto filtrado va en un CTE para no
/// duplicar sus placeholders, MATERIALIZED (#622): las cuatro ramas lo
/// leen y, sin materializar, cada una recorría otra vez el filtro de
/// pertenencia viva sobre toda la tabla.
async fn count_by_account(
    db: &SqlitePool,
    query: &LibraryQuery,
) -> Result<Vec<AccountCount>, String> {
    let filter = query.quarantine.filter();
    let entry_match = sync_quarantine::favorite_entry_matches_filter_sql("le", filter);
    let playlist_match = sync_quarantine::playlist_track_matches_filter_sql("pl", "pt", filter);
    let membership_match = sync_quarantine::membership_matches_filter_sql("lm", filter);
    let appearance_match = track_appearances::appearance_row_matches_filter_sql("ta", filter);
    let (where_acc, binds_acc) = build_where(query, Dimension::Accounts)?;
    let by_account_sql = format!(
        "WITH matched AS MATERIALIZED (SELECT t.id FROM tracks t WHERE {where_acc}) \
         SELECT a.id AS account_id, a.display_name, sv.name AS service_name, COUNT(DISTINCT m.track_id) AS count \
         FROM ( \
           SELECT le.account_id AS account_id, le.track_id AS track_id \
           FROM library_entries le \
           WHERE le.track_id IN (SELECT id FROM matched) AND {entry_match} \
           UNION \
           SELECT pl.account_id AS account_id, pt.track_id AS track_id \
           FROM playlist_tracks pt \
           JOIN playlists pl ON pl.id = pt.playlist_id \
           WHERE pt.track_id IN (SELECT id FROM matched) AND {playlist_match} \
           UNION \
           SELECT lm.account_id AS account_id, lm.track_id AS track_id \
           FROM library_memberships lm \
           WHERE lm.track_id IN (SELECT id FROM matched) AND {membership_match} \
           UNION \
           SELECT ta.account_id AS account_id, ta.track_id AS track_id \
           FROM track_appearances ta \
           WHERE ta.track_id IN (SELECT id FROM matched) AND {appearance_match} \
         ) m \
         JOIN accounts a ON a.id = m.account_id \
         JOIN services sv ON sv.id = a.service_id \
         GROUP BY a.id, a.display_name, sv.name \
         ORDER BY sv.name COLLATE NOCASE, a.id"
    );
    let mut by_account_query = sqlx::query_as::<_, AccountCount>(&by_account_sql);
    for bind in &binds_acc {
        by_account_query = by_account_query.bind(bind);
    }
    by_account_query
        .fetch_all(db)
        .await
        .map_err(|e| format!("query_library: error contando cuentas: {e}"))
}

/// Contadores de cabecera. Cada uno sobre el filtro SIN su propia dimensión,
/// ejecutados en paralelo sobre el pool WAL.
async fn build_counts(
    db: &SqlitePool,
    cache: Option<&IdentityDuplicatesCache>,
    query: &LibraryQuery,
) -> Result<LibraryQueryCounts, String> {
    let downloaded_condition = format!("{DOWNLOAD_STATUS_SQL} = 'downloaded'");
    let in_playlists_condition = live_playlist_sql("t");

    // Contador del chip de cuarentena: SIEMPRE el conjunto `only` (pistas sin
    // pertenencia viva y con al menos una marca), con el resto del filtro
    // actual intacto. Así el número no depende del modo visible (por defecto
    // `exclude`, que las oculta) y coincide con el total al aplicar `only`.
    let mut quarantine_query = query.clone();
    quarantine_query.quarantine = QuarantineMode::Only;

    let total_fut = async {
        let (where_all, binds_all) = build_where(query, Dimension::All)?;
        fetch_total(db, &where_all, &binds_all).await
    };
    let favorites_fut = count_matching(db, query, Dimension::Favorites, "t.is_favorite = 1");
    let downloaded_fut =
        count_matching(db, query, Dimension::DownloadStatus, &downloaded_condition);
    let in_playlists_fut =
        count_matching(db, query, Dimension::InPlaylists, &in_playlists_condition);
    let albums_fut = count_albums(db, query);
    let artists_fut = count_artists(db, query);
    let duplicates_fut = async {
        if !query.include_duplicates && query.duplicates.is_none() {
            return Ok(0);
        }
        if query.duplicates.is_some() {
            count_matching(db, query, Dimension::Duplicates, &duplicate_sql(query)).await
        } else {
            let dup_query = identity_duplicates_for(db, cache, query.clone()).await?;
            count_matching(
                db,
                &dup_query,
                Dimension::Duplicates,
                &duplicate_sql(&dup_query),
            )
            .await
        }
    };
    let quarantine_fut = count_matching(db, &quarantine_query, Dimension::All, "1 = 1");
    let by_service_fut = count_by_service(db, query);
    let by_account_fut = count_by_account(db, query);

    let (
        total,
        favorites,
        downloaded,
        in_playlists,
        albums,
        artists,
        duplicates,
        quarantine,
        by_service,
        by_account,
    ) = tokio::try_join!(
        total_fut,
        favorites_fut,
        downloaded_fut,
        in_playlists_fut,
        albums_fut,
        artists_fut,
        duplicates_fut,
        quarantine_fut,
        by_service_fut,
        by_account_fut,
    )?;

    Ok(LibraryQueryCounts {
        total,
        favorites,
        downloaded,
        in_playlists,
        albums,
        artists,
        duplicates,
        quarantine,
        by_service,
        by_account,
    })
}

// ==========================================================================
// Detalle de pista (L04, issue #101)
// ==========================================================================

/// Error tipado del panel de detalle. Una pista inexistente es
/// [`TrackDetailError::TrackNotFound`], no una fila vacía ni un error de
/// texto suelto: la UI puede discriminarse por `kind`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TrackDetailError {
    #[serde(rename_all = "camelCase")]
    TrackNotFound { track_id: i64 },
    #[serde(rename_all = "camelCase")]
    Database { message: String },
}

impl From<String> for TrackDetailError {
    fn from(message: String) -> Self {
        TrackDetailError::Database { message }
    }
}

/// TrackSource de la pista, por servicio (story 17 del spec #96): formato,
/// profundidad de bits, frecuencia, bitrate y disponibilidad.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TrackDetailSource {
    pub service_id: i64,
    pub service_name: String,
    pub service_track_id: Option<String>,
    pub format: Option<String>,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<i32>,
    pub bitrate: Option<i32>,
    pub quality_score: Option<i32>,
    pub available: bool,
    pub availability_status: String,
    pub availability_reason: Option<String>,
    pub last_checked: Option<String>,
}

/// LibraryItem de la pista: pertenencia por cuenta y colección (story 18).
/// `favorite` es library_entries; `playlist` es playlist_tracks con el dueño
/// de la playlist atribuyendo la cuenta (la misma regla de
/// [`sync_quarantine::live_track_sql`] y los contadores de cuenta de L01);
/// `album`/`artist`/`purchase`/`library` son `library_memberships` (0112,
/// L00). La cuenta sale solo de las pertenencias; no se infiere ni se
/// rellena con la cuenta activa. `quarantined` marca las pertenencias que el
/// proveedor ya no devuelve (cuarentena parcial incluida).
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TrackDetailMembership {
    pub account_id: i64,
    pub display_name: Option<String>,
    pub service_name: String,
    /// "favorite" | "playlist" | "album" | "artist" | "purchase" | "library".
    pub collection: String,
    pub collection_id: Option<i64>,
    pub collection_name: Option<String>,
    pub added_at: Option<String>,
    /// #108: posición y fechas de la aparición de #77 que sostiene la
    /// pertenencia de playlist. `None` en favoritos, álbumes, artistas y en
    /// playlists locales sin aparición registrada.
    pub position: Option<i64>,
    pub first_seen_at: Option<String>,
    pub last_seen_at: Option<String>,
    /// `true` si esta pertenencia está en cuarentena (directa o por una
    /// fuente de playlist ausente).
    pub quarantined: bool,
}

/// Estado de descarga, servicio efectivo, calidad y ruta (story 19). La
/// faceta existe siempre; sin fila `downloads` (o con el fichero perdido,
/// que `verify_page_files` baja) los campos de fichero son `None`. El
/// `status` usa la MISMA clasificación que la lista para que el panel y la
/// fila nunca diverjan.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackDetailDownload {
    pub status: String,
    pub effective_service: Option<String>,
    pub file_path: Option<String>,
    pub file_format: Option<String>,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<i32>,
    pub downloaded_at: Option<String>,
}

/// Contrato del panel para la cuarentena por pertenencia: motivo, cuenta y
/// colección afectadas y última fecha vista. La evidencia sale de
/// [`sync_quarantine::list_track_quarantine`]; la biblioteca no la detecta.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct TrackDetailQuarantine {
    /// Motivo estable (`favorite_removed`, `playlist_track_removed`, …).
    pub reason: String,
    /// Tipo de entidad marcada: `favorite`, `playlist`, `album`, `artist`, …
    pub collection: String,
    pub collection_id: Option<i64>,
    pub account_id: Option<i64>,
    pub service_name: Option<String>,
    pub collection_name: Option<String>,
    /// Fecha de la evidencia (`sync_quarantine.quarantined_at`).
    pub last_seen_at: Option<String>,
}

/// Contrato del panel para el grupo de duplicados. La identidad ISRC∪huella
/// llega con L10 (#73): `duplicate_group` es `None` hoy y la UI muestra la
/// sección deshabilitada con su motivo. No se agrupa por título/artista.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackDetailDuplicateGroup {
    /// "isrc" | "fingerprint": la clave que formó el clúster.
    pub matched_on: String,
    pub member_track_ids: Vec<i64>,
}

/// Respuesta de UNA llamada (`get_library_track_detail`): el panel abre con
/// todo, sin consulta por campo, fuente o pertenencia.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackDetail {
    /// Track canónico (título, artista, álbum, duración, ISRC, género, año,
    /// MusicBrainz): la MISMA proyección que la fila de la lista, más
    /// `musicbrainz_id`.
    pub track: crate::commands::types::LibraryTrack,
    pub sources: Vec<TrackDetailSource>,
    pub memberships: Vec<TrackDetailMembership>,
    pub download: TrackDetailDownload,
    /// Evidencia de cuarentena más reciente, si la pista tiene alguna
    /// pertenencia marcada o una fuente de playlist ausente.
    pub quarantine: Option<TrackDetailQuarantine>,
    /// `None` hasta #73/L10 (ver cabecera del módulo).
    pub duplicate_group: Option<TrackDetailDuplicateGroup>,
}

/// Detalle de pista para el panel lateral (L04, issue #101). Recibe el pool
/// — la costura de prueba es esta función, no el comando de Tauri.
pub async fn get_track_detail(
    db: &SqlitePool,
    track_id: i64,
) -> Result<TrackDetail, TrackDetailError> {
    // Fila canónica: la MISMA proyección de la lista (los badges agregados en
    // la misma consulta) filtrada a un id. Una pista inexistente es error
    // tipado, no una fila vacía.
    let rows_sql = format!(
        "SELECT {} \
         FROM tracks t \
         LEFT JOIN albums al ON al.id = t.album_id \
         LEFT JOIN track_sources ts ON ts.track_id = t.id \
         LEFT JOIN services s ON s.id = ts.service_id \
         LEFT JOIN track_sources ts_spot ON ts_spot.track_id = t.id AND ts_spot.service_id = (SELECT id FROM services WHERE name = 'spotify') \
         LEFT JOIN downloads d ON d.track_id = t.id \
         WHERE t.id = ? \
         GROUP BY t.id",
        page_rows_sql(QuarantineFilter::All, &metadata_score_sql(db).await)
    );
    let mut rows = sqlx::query_as::<_, crate::commands::types::LibraryTrack>(&rows_sql)
        .bind(track_id)
        .fetch_all(db)
        .await
        .map_err(|e| TrackDetailError::Database {
            message: format!("get_track_detail: error leyendo la pista: {e}"),
        })?;
    if rows.len() != 1 {
        // UNIQUE de downloads y FTS garantizan que nunca sea >1; un resultado
        // vacío es pista inexistente.
        return Err(TrackDetailError::TrackNotFound { track_id });
    }
    let mut row = rows.remove(0);

    // Misma verificación de ficheros que la lista: un download cuyo fichero
    // desapareció baja a not_downloaded AQUÍ TAMBIÉN.
    crate::commands::library::verify_page_files(std::slice::from_mut(&mut row)).await?;

    // Todas las fuentes en UNA consulta (no una por servicio).
    let sources_sql = "SELECT ts.service_id, s.name AS service_name, ts.service_track_id, \
         ts.format, ts.bit_depth, ts.sample_rate, ts.bitrate, ts.quality_score, \
         COALESCE(ts.available, 0) != 0 AS available, ts.availability_status, ts.availability_reason, ts.last_checked \
         FROM track_sources ts \
         JOIN services s ON s.id = ts.service_id \
         WHERE ts.track_id = ? \
         ORDER BY ts.quality_score DESC, s.name COLLATE NOCASE";
    let sources = sqlx::query_as::<_, TrackDetailSource>(sources_sql)
        .bind(track_id)
        .fetch_all(db)
        .await
        .map_err(|e| TrackDetailError::Database {
            message: format!("get_track_detail: error leyendo fuentes: {e}"),
        })?;

    // Todas las pertenencias en UNA consulta (no una por cuenta ni por
    // colección): favoritos por cuenta, apariciones de playlist de #77
    // (cuenta, servicio, posición y fechas), filas de playlist sin aparición
    // (playlists locales o evidencia legacy) y la pertenencia completa de
    // library_memberships (álbumes, artistas, compras e importación local —
    // L00). Las fuentes espejo no duplican una misma pertenencia.
    let favorite_gone =
        sync_quarantine::favorite_entry_matches_filter_sql("le", QuarantineFilter::Gone);
    let playlist_gone =
        sync_quarantine::playlist_track_matches_filter_sql("pl", "pt", QuarantineFilter::Gone);
    let membership_gone =
        sync_quarantine::membership_matches_filter_sql("lm", QuarantineFilter::Gone);
    let appearance_gone =
        track_appearances::appearance_row_matches_filter_sql("ta", QuarantineFilter::Gone);
    let playlist_membership_live = sync_quarantine::live_membership_sql("lm_pa");
    let memberships_sql = format!(
        "SELECT le.account_id, a.display_name, sv.name AS service_name, \
         'favorite' AS collection, NULL AS collection_id, NULL AS collection_name, \
         le.added_at, NULL AS position, NULL AS first_seen_at, NULL AS last_seen_at, \
         CASE WHEN {favorite_gone} THEN 1 ELSE 0 END AS quarantined \
         FROM library_entries le \
         JOIN accounts a ON a.id = le.account_id \
         JOIN services sv ON sv.id = a.service_id \
         WHERE le.track_id = ?1 \
         UNION ALL \
         SELECT ta.account_id, a2.display_name, sv2.name, \
         'playlist', ps.playlist_id, p2.name, ta.first_seen_at, \
         ta.position, ta.first_seen_at, ta.last_seen_at, \
         CASE WHEN {appearance_gone} OR EXISTS ( \
             SELECT 1 FROM library_memberships lm_pa \
             WHERE lm_pa.collection_type = 'playlist' \
               AND lm_pa.collection_id = ps.playlist_id \
               AND lm_pa.account_id = ta.account_id \
               AND lm_pa.track_id = ta.track_id \
               AND NOT {playlist_membership_live}) THEN 1 ELSE 0 END \
         FROM track_appearances ta \
         JOIN playlist_sources ps ON ps.id = ta.playlist_source_id \
         JOIN playlists p2 ON p2.id = ps.playlist_id \
         JOIN accounts a2 ON a2.id = ta.account_id \
         JOIN services sv2 ON sv2.id = ta.service_id \
         WHERE ta.track_id = ?1 \
         UNION ALL \
         SELECT pl.account_id, a4.display_name, sv4.name, \
         'playlist', pl.id, pl.name, pt.added_at, \
         NULL, NULL, NULL, \
         CASE WHEN {playlist_gone} THEN 1 ELSE 0 END \
         FROM playlist_tracks pt \
         JOIN playlists pl ON pl.id = pt.playlist_id \
         JOIN accounts a4 ON a4.id = pl.account_id \
         JOIN services sv4 ON sv4.id = a4.service_id \
         WHERE pt.track_id = ?1 \
           AND NOT EXISTS ( \
               SELECT 1 FROM track_appearances ta2 \
               JOIN playlist_sources ps2 ON ps2.id = ta2.playlist_source_id \
               WHERE ps2.playlist_id = pl.id AND ps2.account_id = pl.account_id \
                 AND ta2.track_id = pt.track_id) \
         UNION ALL \
         SELECT lm.account_id, a3.display_name, sv3.name, \
         lm.collection_type, lm.collection_id, \
         CASE lm.collection_type \
             WHEN 'album' THEN (SELECT al2.title FROM albums al2 WHERE al2.id = lm.collection_id) \
             WHEN 'playlist' THEN (SELECT pl2.name FROM playlists pl2 WHERE pl2.id = lm.collection_id) \
             WHEN 'artist' THEN (SELECT ar2.name FROM artists ar2 WHERE ar2.id = lm.collection_id) \
             ELSE NULL \
         END, \
         lm.added_at, NULL, NULL, NULL, \
         CASE WHEN {membership_gone} THEN 1 ELSE 0 END \
         FROM library_memberships lm \
         JOIN accounts a3 ON a3.id = lm.account_id \
         JOIN services sv3 ON sv3.id = a3.service_id \
         WHERE lm.track_id = ?1 \
           AND NOT (lm.collection_type = 'favorite' AND EXISTS ( \
               SELECT 1 FROM library_entries le_d \
               WHERE le_d.account_id = lm.account_id AND le_d.track_id = lm.track_id)) \
           AND NOT (lm.collection_type = 'playlist' AND ( \
               EXISTS (SELECT 1 FROM track_appearances ta_d \
                       JOIN playlist_sources ps_d ON ps_d.id = ta_d.playlist_source_id \
                       WHERE ps_d.playlist_id = lm.collection_id \
                         AND ps_d.account_id = lm.account_id \
                         AND ta_d.track_id = lm.track_id) \
               OR EXISTS (SELECT 1 FROM playlist_tracks pt_d \
                          WHERE pt_d.playlist_id = lm.collection_id \
                            AND pt_d.track_id = lm.track_id))) \
         ORDER BY service_name COLLATE NOCASE, collection, collection_name, account_id"
    );
    let mut memberships = sqlx::query_as::<_, TrackDetailMembership>(&memberships_sql)
        .bind(track_id)
        .fetch_all(db)
        .await
        .map_err(|e| TrackDetailError::Database {
            message: format!("get_track_detail: error leyendo pertenencias: {e}"),
        })?;
    for membership in &mut memberships {
        if membership.collection == "playlist" {
            membership.collection_name = Some(
                syncify_core_domain::playlist_display_name(membership.collection_name.as_deref())
                    .to_string(),
            );
        }
    }

    // Descarga: servicio efectivo, calidad y ruta de la fila `downloads`.
    // `status` viene de la fila canónica ya verificada contra el disco.
    let download_sql = "SELECT \
         COALESCE(d.effective_service, (SELECT s2.name FROM services s2 WHERE s2.id = d.source_service_id)) AS effective_service, \
         d.file_path, d.file_format, d.bit_depth, d.sample_rate, d.downloaded_at \
         FROM downloads d WHERE d.track_id = ? LIMIT 1";
    let download_row = sqlx::query_as::<
        _,
        (
            Option<String>,
            Option<String>,
            Option<String>,
            Option<i32>,
            Option<i32>,
            Option<String>,
        ),
    >(download_sql)
    .bind(track_id)
    .fetch_optional(db)
    .await
    .map_err(|e| TrackDetailError::Database {
        message: format!("get_track_detail: error leyendo descarga: {e}"),
    })?;
    // La faceta existe SIEMPRE: el estado viene de la fila canónica (en cola
    // sin fila `downloads` incluido); los datos del fichero solo cuando hay
    // fila. Si verify_page_files bajó el estado, el panel lo refleja aunque
    // la fila `downloads` siga existiendo.
    let download = TrackDetailDownload {
        status: row
            .download_status
            .clone()
            .unwrap_or_else(|| "not_downloaded".to_owned()),
        effective_service: download_row.as_ref().and_then(|d| d.0.clone()),
        file_path: download_row.as_ref().and_then(|d| d.1.clone()),
        file_format: download_row.as_ref().and_then(|d| d.2.clone()),
        bit_depth: download_row.as_ref().and_then(|d| d.3),
        sample_rate: download_row.as_ref().and_then(|d| d.4),
        downloaded_at: download_row.as_ref().and_then(|d| d.5.clone()),
    };

    // Evidencia de cuarentena: UNA consulta para todas las causas (no una
    // por pertenencia). La más reciente es la que resume el panel; las
    // demás siguen visibles en `memberships[].quarantined`.
    let quarantine = sync_quarantine::list_track_quarantine(db, track_id)
        .await
        .map_err(|e| TrackDetailError::Database {
            message: format!("get_track_detail: error leyendo cuarentena: {e}"),
        })?
        .into_iter()
        .next()
        .map(|evidence| {
            let collection_name = if evidence.collection == "playlist" {
                Some(
                    syncify_core_domain::playlist_display_name(evidence.collection_name.as_deref())
                        .to_string(),
                )
            } else {
                evidence.collection_name
            };
            TrackDetailQuarantine {
                reason: evidence.reason,
                collection: evidence.collection,
                collection_id: evidence.collection_id,
                account_id: evidence.account_id,
                service_name: evidence.service_name,
                collection_name,
                last_seen_at: evidence.last_seen_at,
            }
        });

    Ok(TrackDetail {
        track: row,
        sources,
        memberships,
        download,
        quarantine,
        // Sin #73 no hay identidad ISRC∪huella: `None` con motivo
        // documentado, no se simula.
        duplicate_group: None,
    })
}

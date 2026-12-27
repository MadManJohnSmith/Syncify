//! IPC de la vista de duplicados (107b, issue #447).
//!
//! La lógica de clústeres, fusión y deshacer vive en
//! `services::track_duplicates` (#446). Aquí solo se lee la ficha que la
//! vista necesita (pistas, fuentes, cuentas, descarga y calidad), se calcula
//! el diff campo a campo y se exponen los comandos finos de fusión/deshacer.
//!
//! La vista nunca llama a `invoke`: entra por `ui/src/api/trackDuplicates.ts`.
//!
//! Contrato:
//! - `get_track_duplicate_clusters`: los mismos clústeres que las vistas de
//!   0131 (la UI no reimplementa la agrupación), con la ficha de cada pista.
//! - `get_track_duplicate_diff`: diff campo a campo de dos pistas del MISMO
//!   clúster; fuera de un clúster no hay diff que mostrar.
//! - `merge_track_duplicates`: fusión manual; el origen se pliega en el
//!   destino y queda el registro con lo movido.
//! - `get_track_merge_undo_blockers` / `undo_track_merge`: deshacer todo o
//!   nada, con los motivos que lo impiden.
//! - `get_track_merges`: el registro completo, la fusión más reciente primero.
//! - `get_track_merge_proposals`: la vista previa de los grupos que la puerta
//!   de identidad propone (#779), con la ficha de cada fila.
//! - `apply_track_merge_proposals`: pliega los grupos confirmados, todos o
//!   ninguno.
//! - `dismiss_track_duplicates` / `undo_track_duplicate_dismissal` /
//!   `list_track_duplicate_dismissals`: «no es duplicado», reversible (#516).
//!
//! Las consultas de facetas son tres para todo el lote (pistas, fuentes y
//! cuentas); no hay una consulta por pista, fuente ni cuenta. Los ids viajan
//! en un solo bind JSON (`json_each`), así que el número de clústeres no
//! cambia el número de placeholders.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use sqlx::{FromRow, SqlitePool};

use crate::commands::library_query::{DOWNLOAD_QUALITY_SQL, DOWNLOAD_STATUS_SQL};
use crate::services::identity_duplicates::{
    find_merge_groups, find_same_song_groups, without_identity_overlap, MergeGroup,
};
use crate::services::track_duplicates::{
    self, DismissalGroup, DuplicateCluster, TrackDuplicateDismissal, TrackMerge, TrackMergeError,
};
use crate::services::track_identity::normalize_isrc;

/// Fuente de una pista con la calidad que declara el proveedor.
#[derive(Debug, Clone, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateTrackSource {
    pub track_id: i64,
    pub service_id: i64,
    pub service_name: String,
    pub service_track_id: String,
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

/// Cuenta que tiene la pista en su biblioteca. `collections` reúne las
/// pertenencias de esa misma cuenta (favorite, playlist, album, ...), no una
/// fila por colección.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateTrackAccount {
    pub account_id: i64,
    pub display_name: Option<String>,
    pub service_name: String,
    pub collections: Vec<String>,
}

/// Pista del clúster con lo que la vista muestra: metadatos, descarga,
/// fuentes y cuentas.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateTrack {
    pub id: i64,
    pub title: String,
    pub artist_name: Option<String>,
    pub album_name: Option<String>,
    pub duration_ms: Option<i64>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub isrc: Option<String>,
    pub acoustid_fingerprint: Option<String>,
    pub audio_quality: Option<String>,
    pub genre: Option<String>,
    pub release_year: Option<i32>,
    pub musicbrainz_id: Option<String>,
    /// C-43: la pista es explícita (clave para elegir versión y comparar lado a lado).
    #[serde(default)]
    pub explicit: bool,
    pub download_status: String,
    pub download_quality: Option<String>,
    pub sources: Vec<DuplicateTrackSource>,
    pub accounts: Vec<DuplicateTrackAccount>,
}

/// Fila de `tracks` antes de colgar las facetas; las fuentes y cuentas se
/// leen en otras dos consultas y se adjuntan en memoria.
#[derive(FromRow)]
struct DuplicateTrackRow {
    id: i64,
    title: String,
    artist_name: Option<String>,
    album_name: Option<String>,
    duration_ms: Option<i64>,
    track_number: Option<i32>,
    disc_number: Option<i32>,
    isrc: Option<String>,
    acoustid_fingerprint: Option<String>,
    audio_quality: Option<String>,
    genre: Option<String>,
    release_year: Option<i32>,
    musicbrainz_id: Option<String>,
    explicit: bool,
    download_status: String,
    download_quality: Option<String>,
}

impl From<DuplicateTrackRow> for DuplicateTrack {
    fn from(row: DuplicateTrackRow) -> Self {
        Self {
            id: row.id,
            title: row.title,
            artist_name: row.artist_name,
            album_name: row.album_name,
            duration_ms: row.duration_ms,
            track_number: row.track_number,
            disc_number: row.disc_number,
            isrc: row.isrc,
            acoustid_fingerprint: row.acoustid_fingerprint,
            audio_quality: row.audio_quality,
            genre: row.genre,
            release_year: row.release_year,
            musicbrainz_id: row.musicbrainz_id,
            explicit: row.explicit,
            download_status: row.download_status,
            download_quality: row.download_quality,
            sources: Vec::new(),
            accounts: Vec::new(),
        }
    }
}

/// Clave fuerte que comparte una pista del clúster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateClusterKey {
    pub track_id: i64,
    pub reason: String,
    pub key_value: String,
}

/// Un clúster con su ficha completa y el motivo por el que agrupa.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateClusterView {
    pub cluster_id: i64,
    /// `isrc`, `fingerprint` o ambos, ordenados.
    pub reasons: Vec<String>,
    pub keys: Vec<DuplicateClusterKey>,
    pub tracks: Vec<DuplicateTrack>,
}

/// Fusión propuesta: la fila que queda y las que se pliegan en ella.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeProposalView {
    /// `identity` (#779: una fila sin ISRC) o `same_song` (#814: la misma
    /// canción con ISRC distinto en otro lanzamiento; pide revisión).
    pub rule: String,
    pub keep: DuplicateTrack,
    pub merge: Vec<DuplicateTrack>,
}

/// Una fila del diff campo a campo. `differs` se calcula sobre el valor
/// mostrado, no sobre el tipo Rust: dos campos ausentes son iguales.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateFieldDiff {
    pub field: String,
    pub label: String,
    pub source_value: Option<String>,
    pub target_value: Option<String>,
    pub differs: bool,
}

#[derive(FromRow)]
struct AccountRow {
    track_id: i64,
    account_id: i64,
    display_name: Option<String>,
    service_name: String,
    collection: String,
}

fn json_ids(ids: &[i64]) -> Result<String, String> {
    serde_json::to_string(ids).map_err(|e| format!("track duplicates: invalid id list: {e}"))
}

fn reason_label(reason: track_duplicates::DuplicateReason) -> String {
    match reason {
        track_duplicates::DuplicateReason::Isrc => "isrc".to_string(),
        track_duplicates::DuplicateReason::Fingerprint => "fingerprint".to_string(),
    }
}

fn sorted_ids(clusters: &[DuplicateCluster]) -> Vec<i64> {
    let ids: BTreeSet<i64> = clusters
        .iter()
        .flat_map(|cluster| cluster.track_ids.iter().copied())
        .collect();
    ids.into_iter().collect()
}

/// Tres consultas para todo el lote: pistas, fuentes y cuentas.
async fn load_tracks(
    db: &SqlitePool,
    ids: &[i64],
) -> Result<BTreeMap<i64, DuplicateTrack>, String> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let sql = format!(
        "SELECT t.id, t.title, \
                (SELECT a2.name FROM track_artists ta2 \
                   JOIN artists a2 ON a2.id = ta2.artist_id \
                  WHERE ta2.track_id = t.id AND ta2.role = 'primary' LIMIT 1) AS artist_name, \
                (SELECT al2.title FROM albums al2 WHERE al2.id = t.album_id) AS album_name, \
                t.duration_ms, t.track_number, t.disc_number, t.isrc, \
                t.acoustid_fingerprint, t.audio_quality, t.genre, t.release_year, \
                t.musicbrainz_id, \
                COALESCE(t.explicit, 0) != 0 AS explicit, \
                {DOWNLOAD_STATUS_SQL} AS download_status, \
                {DOWNLOAD_QUALITY_SQL} AS download_quality \
         FROM tracks t \
         WHERE t.id IN (SELECT value FROM json_each(?)) \
         ORDER BY t.id"
    );
    let ids = json_ids(ids)?;
    let rows = sqlx::query_as::<_, DuplicateTrackRow>(&sql)
        .bind(ids)
        .fetch_all(db)
        .await
        .map_err(|e| format!("track duplicates: error leyendo pistas: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let track = DuplicateTrack::from(row);
            (track.id, track)
        })
        .collect())
}

async fn load_sources(
    db: &SqlitePool,
    ids: &[i64],
) -> Result<BTreeMap<i64, Vec<DuplicateTrackSource>>, String> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let sql = "SELECT ts.track_id, ts.service_id, s.name AS service_name, \
                      ts.service_track_id, ts.format, ts.bit_depth, ts.sample_rate, \
                      ts.bitrate, ts.quality_score, \
                      COALESCE(ts.available, 0) != 0 AS available, \
                      ts.availability_status, ts.availability_reason, ts.last_checked \
               FROM track_sources ts \
               JOIN services s ON s.id = ts.service_id \
               WHERE ts.track_id IN (SELECT value FROM json_each(?)) \
               ORDER BY ts.track_id, ts.quality_score DESC, s.name COLLATE NOCASE";
    let ids = json_ids(ids)?;
    let rows = sqlx::query_as::<_, DuplicateTrackSource>(sql)
        .bind(ids)
        .fetch_all(db)
        .await
        .map_err(|e| format!("track duplicates: error leyendo fuentes: {e}"))?;
    let mut by_track: BTreeMap<i64, Vec<DuplicateTrackSource>> = BTreeMap::new();
    for row in rows {
        by_track.entry(row.track_id).or_default().push(row);
    }
    Ok(by_track)
}

async fn load_accounts(
    db: &SqlitePool,
    ids: &[i64],
) -> Result<BTreeMap<i64, Vec<DuplicateTrackAccount>>, String> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let sql = "WITH ids AS (SELECT value AS id FROM json_each(?)), \
                    memberships AS ( \
                      SELECT track_id, account_id, 'favorite' AS collection \
                        FROM library_entries \
                       WHERE track_id IN (SELECT id FROM ids) \
                      UNION ALL \
                      SELECT pt.track_id, pl.account_id, 'playlist' \
                        FROM playlist_tracks pt \
                        JOIN playlists pl ON pl.id = pt.playlist_id \
                       WHERE pt.track_id IN (SELECT id FROM ids) \
                      UNION ALL \
                      SELECT track_id, account_id, collection_type \
                        FROM library_memberships \
                       WHERE track_id IN (SELECT id FROM ids) \
                    ) \
               SELECT m.track_id, a.id AS account_id, a.display_name, \
                      sv.name AS service_name, m.collection \
               FROM memberships m \
               JOIN accounts a ON a.id = m.account_id \
               JOIN services sv ON sv.id = a.service_id \
               ORDER BY m.track_id, sv.name COLLATE NOCASE, a.id, m.collection";
    let ids = json_ids(ids)?;
    let rows = sqlx::query_as::<_, AccountRow>(sql)
        .bind(ids)
        .fetch_all(db)
        .await
        .map_err(|e| format!("track duplicates: error leyendo cuentas: {e}"))?;

    let mut grouped: BTreeMap<(i64, i64), (Option<String>, String, BTreeSet<String>)> =
        BTreeMap::new();
    for row in rows {
        let entry = grouped
            .entry((row.track_id, row.account_id))
            .or_insert_with(|| (row.display_name, row.service_name, BTreeSet::new()));
        entry.2.insert(row.collection);
    }
    let mut by_track: BTreeMap<i64, Vec<DuplicateTrackAccount>> = BTreeMap::new();
    for ((track_id, account_id), (display_name, service_name, collections)) in grouped {
        by_track
            .entry(track_id)
            .or_default()
            .push(DuplicateTrackAccount {
                account_id,
                display_name,
                service_name,
                collections: collections.into_iter().collect(),
            });
    }
    Ok(by_track)
}

fn attach_facets(
    tracks: &mut [DuplicateTrack],
    sources: BTreeMap<i64, Vec<DuplicateTrackSource>>,
    accounts: BTreeMap<i64, Vec<DuplicateTrackAccount>>,
) {
    let mut sources = sources;
    let mut accounts = accounts;
    for track in tracks {
        track.sources = sources.remove(&track.id).unwrap_or_default();
        track.accounts = accounts.remove(&track.id).unwrap_or_default();
    }
}

async fn load_some(db: &SqlitePool, ids: &[i64]) -> Result<BTreeMap<i64, DuplicateTrack>, String> {
    let mut tracks = load_tracks(db, ids).await?;
    let sources = load_sources(db, ids).await?;
    let accounts = load_accounts(db, ids).await?;
    let mut values: Vec<DuplicateTrack> = tracks.values().cloned().collect();
    attach_facets(&mut values, sources, accounts);
    tracks = values.into_iter().map(|track| (track.id, track)).collect();
    Ok(tracks)
}

/// Todos los clústeres vigentes con la ficha de sus pistas. Es el MISMO
/// `list_clusters` de #446: la vista no reimplementa la agrupación.
pub async fn get_duplicate_clusters(db: &SqlitePool) -> Result<Vec<DuplicateClusterView>, String> {
    let clusters = track_duplicates::list_clusters(db).await?;
    let ids = sorted_ids(&clusters);
    let tracks = load_some(db, &ids).await?;

    let mut views = Vec::with_capacity(clusters.len());
    for cluster in clusters {
        let mut members = Vec::with_capacity(cluster.track_ids.len());
        for track_id in &cluster.track_ids {
            if let Some(track) = tracks.get(track_id) {
                members.push(track.clone());
            }
        }
        let reasons = cluster
            .reasons
            .iter()
            .map(|reason| reason_label(*reason))
            .collect::<Vec<_>>();
        let keys = cluster
            .keys
            .into_iter()
            .map(|key| DuplicateClusterKey {
                track_id: key.track_id,
                reason: reason_label(key.reason),
                key_value: key.key_value,
            })
            .collect();
        views.push(DuplicateClusterView {
            cluster_id: cluster.cluster_id,
            reasons,
            keys,
            tracks: members,
        });
    }
    Ok(views)
}

/// Grupos de la puerta de identidad con la ficha de cada fila. Solo lee.
pub async fn get_merge_proposals(db: &SqlitePool) -> Result<Vec<MergeProposalView>, String> {
    let mut conn = db
        .acquire()
        .await
        .map_err(|e| format!("duplicate proposal connection failed: {e}"))?;
    let identity = find_merge_groups(&mut conn)
        .await
        .map_err(|e| format!("duplicate proposal lookup failed: {e}"))?;
    let same_song = find_same_song_groups(&mut conn)
        .await
        .map_err(|e| format!("duplicate proposal lookup failed: {e}"))?;
    drop(conn);
    let same_song = without_identity_overlap(&identity, same_song);
    let groups: Vec<(&'static str, MergeGroup)> = identity
        .into_iter()
        .map(|group| ("identity", group))
        .chain(same_song.into_iter().map(|group| ("same_song", group)))
        .collect();
    let ids: Vec<i64> = groups
        .iter()
        .flat_map(|(_, group)| {
            std::iter::once(group.keep_track_id).chain(group.merge_track_ids.iter().copied())
        })
        .collect();
    let tracks = load_some(db, &ids).await?;
    Ok(groups
        .into_iter()
        .filter_map(|(rule, group)| {
            Some(MergeProposalView {
                rule: rule.to_string(),
                keep: tracks.get(&group.keep_track_id)?.clone(),
                merge: group
                    .merge_track_ids
                    .iter()
                    .filter_map(|id| tracks.get(id).cloned())
                    .collect(),
            })
        })
        .collect())
}

fn khz_label(sample_rate: i32) -> String {
    let khz = f64::from(sample_rate) / 1000.0;
    if (khz.fract()).abs() < f64::EPSILON {
        format!("{khz:.0}")
    } else {
        format!("{khz:.1}")
    }
}

fn source_quality_label(source: &DuplicateTrackSource) -> String {
    let mut parts = vec![source.service_name.clone()];
    if let Some(format) = &source.format {
        parts.push(format.clone());
    }
    if let (Some(bits), Some(rate)) = (source.bit_depth, source.sample_rate) {
        parts.push(format!("{bits}/{}", khz_label(rate)));
    } else if let Some(bitrate) = source.bitrate {
        parts.push(format!("{bitrate}kbps"));
    }
    if !source.available {
        parts.push(format!("({})", source.availability_status));
    }
    parts.join(" ")
}

fn sources_label(track: &DuplicateTrack) -> Option<String> {
    if track.sources.is_empty() {
        return None;
    }
    Some(
        track
            .sources
            .iter()
            .map(source_quality_label)
            .collect::<Vec<_>>()
            .join("; "),
    )
}

fn accounts_label(track: &DuplicateTrack) -> Option<String> {
    if track.accounts.is_empty() {
        return None;
    }
    Some(
        track
            .accounts
            .iter()
            .map(|account| {
                let name = account
                    .display_name
                    .clone()
                    .unwrap_or_else(|| format!("account {}", account.account_id));
                let collections = account.collections.join(", ");
                format!("{name} ({}): {collections}", account.service_name)
            })
            .collect::<Vec<_>>()
            .join("; "),
    )
}

fn field_diff(
    field: &str,
    label: &str,
    source: Option<String>,
    target: Option<String>,
) -> DuplicateFieldDiff {
    DuplicateFieldDiff {
        field: field.to_string(),
        label: label.to_string(),
        differs: source != target,
        source_value: source,
        target_value: target,
    }
}

fn text_diff(
    field: &str,
    label: &str,
    source: Option<&str>,
    target: Option<&str>,
) -> DuplicateFieldDiff {
    field_diff(
        field,
        label,
        source.map(ToOwned::to_owned),
        target.map(ToOwned::to_owned),
    )
}

fn number_diff<T: ToString>(
    field: &str,
    label: &str,
    source: Option<T>,
    target: Option<T>,
) -> DuplicateFieldDiff {
    field_diff(
        field,
        label,
        source.map(|value| value.to_string()),
        target.map(|value| value.to_string()),
    )
}

/// ISRC canónico para comparar: dos formas del mismo código no son un cambio
/// de identidad. Vacío después de normalizar es ausencia, no un valor.
fn canonical_isrc(raw: Option<&str>) -> Option<String> {
    raw.map(normalize_isrc).filter(|value| !value.is_empty())
}

/// Diff campo a campo entre dos pistas del mismo clúster. Un par que no
/// comparte ISRC ni huella no tiene diff: se devuelve un error explícito.
pub async fn get_duplicate_diff(
    db: &SqlitePool,
    source_track_id: i64,
    target_track_id: i64,
) -> Result<Vec<DuplicateFieldDiff>, String> {
    if source_track_id == target_track_id {
        return Err("cannot diff a track against itself".to_string());
    }
    let clusters = track_duplicates::list_clusters(db).await?;
    let in_same_cluster = clusters.iter().any(|cluster| {
        cluster.track_ids.contains(&source_track_id) && cluster.track_ids.contains(&target_track_id)
    });
    if !in_same_cluster {
        return Err(format!(
            "tracks {source_track_id} and {target_track_id} are not duplicates: \
             they share no ISRC or acoustic fingerprint"
        ));
    }

    let ids = [source_track_id, target_track_id];
    let mut tracks = load_some(db, &ids).await?;
    let source = tracks
        .remove(&source_track_id)
        .ok_or_else(|| format!("track {source_track_id} does not exist"))?;
    let target = tracks
        .remove(&target_track_id)
        .ok_or_else(|| format!("track {target_track_id} does not exist"))?;

    Ok(vec![
        text_diff("title", "Title", Some(&source.title), Some(&target.title)),
        text_diff(
            "artist",
            "Artist",
            source.artist_name.as_deref(),
            target.artist_name.as_deref(),
        ),
        text_diff(
            "album",
            "Album",
            source.album_name.as_deref(),
            target.album_name.as_deref(),
        ),
        number_diff(
            "duration_ms",
            "Duration (ms)",
            source.duration_ms,
            target.duration_ms,
        ),
        text_diff(
            "isrc",
            "ISRC (canonical)",
            canonical_isrc(source.isrc.as_deref()).as_deref(),
            canonical_isrc(target.isrc.as_deref()).as_deref(),
        ),
        text_diff(
            "acoustid_fingerprint",
            "Acoustic fingerprint",
            source
                .acoustid_fingerprint
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty()),
            target
                .acoustid_fingerprint
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty()),
        ),
        number_diff(
            "track_number",
            "Track number",
            source.track_number,
            target.track_number,
        ),
        number_diff(
            "disc_number",
            "Disc number",
            source.disc_number,
            target.disc_number,
        ),
        text_diff(
            "genre",
            "Genre",
            source.genre.as_deref(),
            target.genre.as_deref(),
        ),
        number_diff(
            "release_year",
            "Release year",
            source.release_year,
            target.release_year,
        ),
        text_diff(
            "audio_quality",
            "Audio quality",
            source.audio_quality.as_deref(),
            target.audio_quality.as_deref(),
        ),
        text_diff(
            "explicit",
            "Explicit",
            Some(if source.explicit { "Explicit" } else { "Clean" }),
            Some(if target.explicit { "Explicit" } else { "Clean" }),
        ),
        text_diff(
            "download_status",
            "Download status",
            Some(&source.download_status),
            Some(&target.download_status),
        ),
        text_diff(
            "download_quality",
            "Download quality",
            source.download_quality.as_deref(),
            target.download_quality.as_deref(),
        ),
        text_diff(
            "sources",
            "Sources",
            sources_label(&source).as_deref(),
            sources_label(&target).as_deref(),
        ),
        text_diff(
            "accounts",
            "Accounts",
            accounts_label(&source).as_deref(),
            accounts_label(&target).as_deref(),
        ),
    ])
}

fn merge_error(error: TrackMergeError) -> String {
    error.to_string()
}

/// Clústeres con motivos, pistas, fuentes, cuentas y calidad.
#[tauri::command]
pub async fn get_track_duplicate_clusters(
    state: tauri::State<'_, crate::AppState>,
) -> Result<Vec<DuplicateClusterView>, String> {
    get_duplicate_clusters(&state.db).await
}

/// Diff campo a campo de dos pistas del mismo clúster.
#[tauri::command]
pub async fn get_track_duplicate_diff(
    state: tauri::State<'_, crate::AppState>,
    source_track_id: i64,
    target_track_id: i64,
) -> Result<Vec<DuplicateFieldDiff>, String> {
    get_duplicate_diff(&state.db, source_track_id, target_track_id).await
}

/// Fusión manual: pliega el origen en el destino. La confirmación es de la
/// UI; este comando no fusiona nada que no comparta clúster.
#[tauri::command]
pub async fn merge_track_duplicates(
    state: tauri::State<'_, crate::AppState>,
    source_track_id: i64,
    target_track_id: i64,
) -> Result<TrackMerge, String> {
    track_duplicates::merge_tracks(&state.db, source_track_id, target_track_id)
        .await
        .map_err(merge_error)
}

/// Qué impide deshacer esta fusión ahora mismo; lista vacía si se puede.
#[tauri::command]
pub async fn get_track_merge_undo_blockers(
    state: tauri::State<'_, crate::AppState>,
    merge_id: i64,
) -> Result<Vec<String>, String> {
    track_duplicates::undo_blockers(&state.db, merge_id)
        .await
        .map_err(merge_error)
}

/// Deshace una fusión vigente. Si algo cambió después, no restaura nada y
/// devuelve los motivos del conflicto.
#[tauri::command]
pub async fn undo_track_merge(
    state: tauri::State<'_, crate::AppState>,
    merge_id: i64,
) -> Result<TrackMerge, String> {
    track_duplicates::undo_merge(&state.db, merge_id)
        .await
        .map_err(merge_error)
}

/// Registro de fusiones, la más reciente primero.
#[tauri::command]
pub async fn get_track_merges(
    state: tauri::State<'_, crate::AppState>,
) -> Result<Vec<TrackMerge>, String> {
    track_duplicates::list_merges(&state.db).await
}

/// «No es duplicado»: descarta todas las parejas de cada grupo y devuelve
/// cuántos descartes nuevos se guardaron.
#[tauri::command]
pub async fn dismiss_track_duplicates(
    state: tauri::State<'_, crate::AppState>,
    groups: Vec<DismissalGroup>,
) -> Result<usize, String> {
    track_duplicates::dismiss_duplicates(&state.db, &groups)
        .await
        .map_err(merge_error)
}

/// Pares descartados, el más reciente primero.
#[tauri::command]
pub async fn list_track_duplicate_dismissals(
    state: tauri::State<'_, crate::AppState>,
    include_undone: bool,
) -> Result<Vec<TrackDuplicateDismissal>, String> {
    track_duplicates::list_dismissals(&state.db, include_undone)
        .await
        .map_err(merge_error)
}

/// Deshace un descarte y devuelve el par restaurado.
#[tauri::command]
pub async fn undo_track_duplicate_dismissal(
    state: tauri::State<'_, crate::AppState>,
    dismissal_id: i64,
) -> Result<TrackDuplicateDismissal, String> {
    track_duplicates::undo_dismissal(&state.db, dismissal_id)
        .await
        .map_err(merge_error)
}

/// Vista previa de las fusiones por identidad (#779).
#[tauri::command]
pub async fn get_track_merge_proposals(
    state: tauri::State<'_, crate::AppState>,
) -> Result<Vec<MergeProposalView>, String> {
    get_merge_proposals(&state.db).await
}

/// Aplica los grupos que el usuario confirmó en una sola transacción y
/// devuelve cuántas filas se plegaron.
#[tauri::command]
pub async fn apply_track_merge_proposals(
    state: tauri::State<'_, crate::AppState>,
    groups: Vec<MergeGroup>,
) -> Result<usize, String> {
    track_duplicates::merge_identity_groups(&state.db, &groups)
        .await
        .map_err(merge_error)
}

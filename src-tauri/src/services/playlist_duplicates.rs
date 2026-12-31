//! Casi duplicados de playlist (issue #75, ADR-0006 decisión 34).
//!
//! Dos playlists remotas con el mismo nombre normalizado y un Jaccard de pistas
//! de al menos 90 % se marcan `possible_duplicate`. El conjunto exacto ya lo
//! fusiona `playlist_canonical`; aquí solo entran los pares con contenido
//! distinto. La detección nunca fusiona: la ficha muestra el diff y solo la
//! decisión del usuario (`merged`) agrupa ambas playlists en la misma canónica.
//! Fusionar o separar no borra playlists, fuentes ni pistas.
//!
//! La reconciliación la invoca `playlist_canonical` por cada grupo de nombre,
//! en la misma transacción, para que la evidencia y la agrupación no diverjan.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sqlx::{SqliteConnection, SqlitePool};

pub const DUPLICATE_STATUS_POSSIBLE: &str = "possible_duplicate";
pub const DUPLICATE_STATUS_MERGED: &str = "merged";
pub const DUPLICATE_STATUS_DISMISSED: &str = "dismissed";

/// Umbral de Jaccard como fracción entera (9/10) para no comparar flotantes.
const THRESHOLD_NUMERATOR: usize = 9;
const THRESHOLD_DENOMINATOR: usize = 10;

/// Solapamiento de dos conjuntos de Tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackSetOverlap {
    pub shared: usize,
    pub union: usize,
    pub only_left: Vec<i64>,
    pub only_right: Vec<i64>,
}

impl TrackSetOverlap {
    /// Casi duplicado: Jaccard >= 90 % y contenido distinto. Un conjunto
    /// idéntico es copia exacta, no casi duplicado.
    pub fn is_near_duplicate(&self) -> bool {
        self.shared > 0
            && self.shared < self.union
            && self.shared * THRESHOLD_DENOMINATOR >= self.union * THRESHOLD_NUMERATOR
    }
}

pub fn track_set_overlap(left: &BTreeSet<i64>, right: &BTreeSet<i64>) -> TrackSetOverlap {
    let only_left: Vec<i64> = left.difference(right).copied().collect();
    let only_right: Vec<i64> = right.difference(left).copied().collect();
    let shared = left.len() - only_left.len();
    TrackSetOverlap {
        shared,
        union: shared + only_left.len() + only_right.len(),
        only_left,
        only_right,
    }
}

/// Decisión explícita del usuario sobre un par.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistDuplicateDecision {
    Merge,
    Dismiss,
}

impl PlaylistDuplicateDecision {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "merge" => Ok(Self::Merge),
            "dismiss" => Ok(Self::Dismiss),
            other => Err(format!(
                "Unknown playlist duplicate decision '{other}': expected merge or dismiss"
            )),
        }
    }

    fn status(self) -> &'static str {
        match self {
            Self::Merge => DUPLICATE_STATUS_MERGED,
            Self::Dismiss => DUPLICATE_STATUS_DISMISSED,
        }
    }
}

/// Una pista que solo está en uno de los lados del par.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistDuplicateDiffTrack {
    pub track_id: i64,
    pub title: String,
    pub artist_name: Option<String>,
}

/// Un casi duplicado visto desde la ficha de `playlist_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistDuplicateCandidate {
    pub review_id: i64,
    pub playlist_id: i64,
    pub other_playlist_id: i64,
    pub other_playlist_name: String,
    pub other_service_name: Option<String>,
    pub other_account_name: Option<String>,
    pub status: String,
    pub shared_tracks: i64,
    pub union_tracks: i64,
    /// Jaccard en por mil (900 = 90,0 %), entero para que la UI no redondee.
    pub similarity_permille: i64,
    pub only_in_playlist: Vec<PlaylistDuplicateDiffTrack>,
    pub only_in_other: Vec<PlaylistDuplicateDiffTrack>,
    pub detected_at: String,
    pub decided_at: Option<String>,
}

/// Una playlist elegible de un grupo de nombre, tal como la ve la canónica.
pub(crate) struct NameGroupMember<'a> {
    pub playlist_id: i64,
    pub content_hash: &'a str,
    pub track_ids: &'a BTreeSet<i64>,
}

/// Reconcilia los pares de un grupo de nombre y devuelve los pares fusionados
/// a mano que siguen vigentes (ordenados `low < high`).
///
/// - Inserta o refresca los pares que cumplen el umbral, conservando su estado.
/// - Retira los pares pendientes del nombre, o de `focus_playlist_id`, que ya no
///   lo cumplen. Una decisión del usuario (`merged`/`dismissed`) se conserva
///   (DT-C): una fuente que diverge, cambia de nombre o deja de ser elegible
///   se separa igual, porque solo se unen los pares que cumplen el umbral.
pub(crate) async fn reconcile_name_group(
    conn: &mut SqliteConnection,
    normalized_name: &str,
    focus_playlist_id: i64,
    members: &[NameGroupMember<'_>],
) -> Result<Vec<(i64, i64)>, String> {
    let mut qualifying: BTreeMap<(i64, i64), TrackSetOverlap> = BTreeMap::new();
    for (index, left) in members.iter().enumerate() {
        for right in &members[index + 1..] {
            if left.content_hash == right.content_hash {
                continue;
            }
            let (low, high) = if left.playlist_id < right.playlist_id {
                (left, right)
            } else {
                (right, left)
            };
            let overlap = track_set_overlap(low.track_ids, high.track_ids);
            if overlap.is_near_duplicate() {
                qualifying.insert((low.playlist_id, high.playlist_id), overlap);
            }
        }
    }

    let existing: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT id, playlist_low_id, playlist_high_id
         FROM playlist_duplicate_reviews
         WHERE normalized_name = ? OR playlist_low_id = ? OR playlist_high_id = ?",
    )
    .bind(normalized_name)
    .bind(focus_playlist_id)
    .bind(focus_playlist_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("Failed to read playlist duplicate reviews: {e}"))?;
    for (review_id, low, high) in existing {
        if !qualifying.contains_key(&(low, high)) {
            delete_review(&mut *conn, review_id).await?;
        }
    }

    if qualifying.is_empty() {
        return Ok(Vec::new());
    }

    for ((low, high), overlap) in &qualifying {
        upsert_review(&mut *conn, *low, *high, normalized_name, overlap).await?;
    }

    let merged: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT playlist_low_id, playlist_high_id
         FROM playlist_duplicate_reviews
         WHERE normalized_name = ? AND status = ?
         ORDER BY playlist_low_id, playlist_high_id",
    )
    .bind(normalized_name)
    .bind(DUPLICATE_STATUS_MERGED)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("Failed to read merged playlist duplicates: {e}"))?;
    Ok(merged
        .into_iter()
        .filter(|pair| qualifying.contains_key(pair))
        .collect())
}

/// Reconcilia todos los grupos de nombre en una sola pasada de lote.
///
/// - Calcula los pares que cumplen Jaccard >= 90 % una vez por grupo de nombre.
/// - Lee las revisiones existentes en una sola consulta, retira las `possible_duplicate`
///   obsoletas (incluidas playlists renombradas, borradas, vacías o incompletas) y
///   conserva intactas las decisiones del usuario (`merged` / `dismissed`).
/// - Devuelve, por cada `normalized_name`, los pares `merged` vigentes ordenados por
///   `(playlist_low_id, playlist_high_id)`.
pub(crate) async fn reconcile_all_name_groups(
    conn: &mut SqliteConnection,
    groups: &BTreeMap<String, Vec<NameGroupMember<'_>>>,
) -> Result<BTreeMap<String, Vec<(i64, i64)>>, String> {
    let mut all_qualifying: BTreeMap<(i64, i64), (&str, TrackSetOverlap)> = BTreeMap::new();
    for (normalized_name, members) in groups {
        if members.len() < 2 {
            continue;
        }
        for (index, left) in members.iter().enumerate() {
            for right in &members[index + 1..] {
                if left.content_hash == right.content_hash {
                    continue;
                }
                let (low, high) = if left.playlist_id < right.playlist_id {
                    (left, right)
                } else {
                    (right, left)
                };
                let overlap = track_set_overlap(low.track_ids, high.track_ids);
                if overlap.is_near_duplicate() {
                    all_qualifying.insert(
                        (low.playlist_id, high.playlist_id),
                        (normalized_name.as_str(), overlap),
                    );
                }
            }
        }
    }

    let existing: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        "SELECT id, playlist_low_id, playlist_high_id, status
         FROM playlist_duplicate_reviews
         ORDER BY playlist_low_id, playlist_high_id",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("Failed to read playlist duplicate reviews: {e}"))?;

    let mut merged_by_name: BTreeMap<String, Vec<(i64, i64)>> = BTreeMap::new();
    for (review_id, low, high, status) in existing {
        if let Some((group_name, _)) = all_qualifying.get(&(low, high)) {
            if status == DUPLICATE_STATUS_MERGED {
                merged_by_name
                    .entry((*group_name).to_string())
                    .or_default()
                    .push((low, high));
            }
        } else if status == DUPLICATE_STATUS_POSSIBLE {
            delete_review(&mut *conn, review_id).await?;
        }
    }

    for ((low, high), (normalized_name, overlap)) in &all_qualifying {
        upsert_review(&mut *conn, *low, *high, normalized_name, overlap).await?;
    }

    Ok(merged_by_name)
}

async fn upsert_review(
    conn: &mut SqliteConnection,
    low: i64,
    high: i64,
    normalized_name: &str,
    overlap: &TrackSetOverlap,
) -> Result<(), String> {
    sqlx::query(
        r#"
        INSERT INTO playlist_duplicate_reviews
            (playlist_low_id, playlist_high_id, normalized_name, shared_tracks, union_tracks)
        VALUES (?, ?, ?, ?, ?)
        ON CONFLICT(playlist_low_id, playlist_high_id) DO UPDATE SET
            normalized_name = excluded.normalized_name,
            shared_tracks = excluded.shared_tracks,
            union_tracks = excluded.union_tracks,
            updated_at = CASE
                WHEN playlist_duplicate_reviews.shared_tracks != excluded.shared_tracks
                  OR playlist_duplicate_reviews.union_tracks != excluded.union_tracks
                THEN CURRENT_TIMESTAMP
                ELSE playlist_duplicate_reviews.updated_at
            END
        "#,
    )
    .bind(low)
    .bind(high)
    .bind(normalized_name)
    .bind(overlap.shared as i64)
    .bind(overlap.union as i64)
    .execute(conn)
    .await
    .map_err(|e| format!("Failed to record playlist duplicate review: {e}"))?;
    Ok(())
}

/// Retira los pares pendientes de una playlist que ya no pertenece a ningún
/// grupo de nombre (local, smart, borrada o sin fuentes).
pub(crate) async fn forget_playlist(
    conn: &mut SqliteConnection,
    playlist_id: i64,
) -> Result<(), String> {
    sqlx::query(
        "DELETE FROM playlist_duplicate_reviews
         WHERE (playlist_low_id = ? OR playlist_high_id = ?) AND status = ?",
    )
    .bind(playlist_id)
    .bind(playlist_id)
    .bind(DUPLICATE_STATUS_POSSIBLE)
    .execute(conn)
    .await
    .map_err(|e| format!("Failed to retire playlist duplicate reviews: {e}"))?;
    Ok(())
}

async fn delete_review(conn: &mut SqliteConnection, review_id: i64) -> Result<(), String> {
    sqlx::query("DELETE FROM playlist_duplicate_reviews WHERE id = ? AND status = ?")
        .bind(review_id)
        .bind(DUPLICATE_STATUS_POSSIBLE)
        .execute(conn)
        .await
        .map_err(|e| format!("Failed to retire stale playlist duplicate review: {e}"))?;
    Ok(())
}

/// Agrupa los grupos de contenido exacto unidos por pares fusionados a mano.
/// Cada grupo de salida conserva el orden por `playlist_id`, así el primero
/// (el más antiguo por id) da la huella de la canónica resultante.
pub(crate) fn union_merged_groups<T>(
    groups: Vec<Vec<T>>,
    playlist_id: impl Fn(&T) -> i64,
    merged_pairs: &[(i64, i64)],
) -> Vec<Vec<T>> {
    if merged_pairs.is_empty() {
        return groups;
    }
    let mut parent: Vec<usize> = (0..groups.len()).collect();
    fn find(parent: &mut [usize], index: usize) -> usize {
        let mut root = index;
        while parent[root] != root {
            root = parent[root];
        }
        let mut node = index;
        while parent[node] != root {
            let next = parent[node];
            parent[node] = root;
            node = next;
        }
        root
    }

    let mut group_of: BTreeMap<i64, usize> = BTreeMap::new();
    for (index, group) in groups.iter().enumerate() {
        for member in group {
            group_of.insert(playlist_id(member), index);
        }
    }
    for (low, high) in merged_pairs {
        if let (Some(&left), Some(&right)) = (group_of.get(low), group_of.get(high)) {
            let (left, right) = (find(&mut parent, left), find(&mut parent, right));
            if left != right {
                parent[left.max(right)] = left.min(right);
            }
        }
    }

    let mut unions: BTreeMap<usize, Vec<T>> = BTreeMap::new();
    for (index, group) in groups.into_iter().enumerate() {
        let root = find(&mut parent, index);
        unions.entry(root).or_default().extend(group);
    }
    unions
        .into_values()
        .map(|mut group| {
            group.sort_by_key(|member| playlist_id(member));
            group
        })
        .collect()
}

/// Casi duplicados vigentes de una playlist (pendientes y fusionados), con el
/// diff pista a pista calculado desde `playlist_tracks`.
pub async fn list_playlist_duplicates(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<Vec<PlaylistDuplicateCandidate>, String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to start playlist duplicate read: {e}"))?;
    let candidates = list_playlist_duplicates_in_conn(&mut tx, playlist_id).await?;
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist duplicate read: {e}"))?;
    Ok(candidates)
}

/// Variante transaccional de [`list_playlist_duplicates`].
pub async fn list_playlist_duplicates_in_conn(
    conn: &mut SqliteConnection,
    playlist_id: i64,
) -> Result<Vec<PlaylistDuplicateCandidate>, String> {
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
        i64,
        i64,
        String,
        Option<String>,
        Option<String>,
        String,
        i64,
        i64,
        String,
        Option<String>,
    )> = sqlx::query_as(
        r#"
        SELECT r.id,
               other.id,
               other.name,
               s.name,
               COALESCE(NULLIF(TRIM(a.display_name), ''), a.email),
               r.status,
               r.shared_tracks,
               r.union_tracks,
               r.detected_at,
               r.decided_at
        FROM playlist_duplicate_reviews r
        JOIN playlists other
            ON other.id = CASE WHEN r.playlist_low_id = ?1
                               THEN r.playlist_high_id ELSE r.playlist_low_id END
        LEFT JOIN accounts a ON a.id = other.account_id
        LEFT JOIN services s ON s.id = a.service_id
        WHERE (r.playlist_low_id = ?1 OR r.playlist_high_id = ?1)
          AND r.status IN ('possible_duplicate', 'merged')
          AND other.deleted_at IS NULL
        ORDER BY r.shared_tracks * 1000 / r.union_tracks DESC, other.id ASC
        "#,
    )
    .bind(playlist_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("Failed to list playlist duplicates: {e}"))?;

    if rows.is_empty() {
        return Ok(Vec::new());
    }

    let own_tracks = read_track_set(&mut *conn, playlist_id).await?;

    let mut candidates = Vec::with_capacity(rows.len());
    for (
        review_id,
        other_playlist_id,
        other_playlist_name,
        other_service_name,
        other_account_name,
        status,
        shared_tracks,
        union_tracks,
        detected_at,
        decided_at,
    ) in rows
    {
        if !pair_is_current(&mut *conn, playlist_id, other_playlist_id).await? {
            continue;
        }
        let other_tracks = read_track_set(&mut *conn, other_playlist_id).await?;
        let overlap = track_set_overlap(&own_tracks, &other_tracks);
        candidates.push(PlaylistDuplicateCandidate {
            review_id,
            playlist_id,
            other_playlist_id,
            other_playlist_name: syncify_core_domain::playlist_display_name(Some(
                &other_playlist_name,
            ))
            .to_string(),
            other_service_name,
            other_account_name,
            status,
            shared_tracks,
            union_tracks,
            similarity_permille: shared_tracks * 1000 / union_tracks.max(1),
            only_in_playlist: read_diff_tracks(&mut *conn, &overlap.only_left).await?,
            only_in_other: read_diff_tracks(&mut *conn, &overlap.only_right).await?,
            detected_at,
            decided_at,
        });
    }
    Ok(candidates)
}

/// Un par pendiente de decidir, para la bandeja de revisiones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct PendingPlaylistDuplicate {
    pub review_id: i64,
    pub playlist_id: i64,
    pub playlist_name: String,
    pub other_playlist_id: i64,
    pub other_playlist_name: String,
    pub shared_tracks: i64,
    pub union_tracks: i64,
}

/// Pares `possible_duplicate` que siguen vigentes. Solo lee.
pub async fn list_pending_playlist_duplicates(
    db: &SqlitePool,
) -> Result<Vec<PendingPlaylistDuplicate>, String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to start playlist duplicate read: {e}"))?;
    let rows: Vec<PendingPlaylistDuplicate> = sqlx::query_as(
        "SELECT r.id AS review_id,
                low.id AS playlist_id, low.name AS playlist_name,
                high.id AS other_playlist_id, high.name AS other_playlist_name,
                r.shared_tracks, r.union_tracks
         FROM playlist_duplicate_reviews r
         JOIN playlists low ON low.id = r.playlist_low_id AND low.deleted_at IS NULL
         JOIN playlists high ON high.id = r.playlist_high_id AND high.deleted_at IS NULL
         WHERE r.status = ?
         ORDER BY r.id",
    )
    .bind(DUPLICATE_STATUS_POSSIBLE)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Failed to list pending playlist duplicates: {e}"))?;
    let mut current = Vec::with_capacity(rows.len());
    for mut row in rows {
        if pair_is_current(&mut tx, row.playlist_id, row.other_playlist_id).await? {
            row.playlist_name =
                syncify_core_domain::playlist_display_name(Some(&row.playlist_name)).to_string();
            row.other_playlist_name =
                syncify_core_domain::playlist_display_name(Some(&row.other_playlist_name))
                    .to_string();
            current.push(row);
        }
    }
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist duplicate read: {e}"))?;
    Ok(current)
}

/// Aplica la decisión del usuario sobre el par (`merge` o `dismiss`) y
/// recanonicaliza en la misma transacción. Solo acepta un par que, con los
/// datos actuales, sigue siendo casi duplicado. `dismiss` sobre un par
/// fusionado lo separa. Nunca borra playlists, fuentes ni pistas.
pub async fn decide_playlist_duplicate(
    db: &SqlitePool,
    playlist_id: i64,
    other_playlist_id: i64,
    decision: PlaylistDuplicateDecision,
) -> Result<Vec<PlaylistDuplicateCandidate>, String> {
    if playlist_id == other_playlist_id {
        return Err("A playlist cannot be its own duplicate".to_string());
    }
    let (low, high) = if playlist_id < other_playlist_id {
        (playlist_id, other_playlist_id)
    } else {
        (other_playlist_id, playlist_id)
    };

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start playlist duplicate decision: {e}"))?;

    // Evidencia fresca antes de decidir: el par pudo divergir desde que la
    // ficha lo mostró.
    crate::services::playlist_canonical::canonicalize_playlist_in_conn(&mut tx, playlist_id)
        .await?;

    if !pair_is_current(&mut tx, low, high).await? {
        return Err(format!(
            "Playlists {playlist_id} and {other_playlist_id} are not a near-duplicate pair"
        ));
    }
    let result = sqlx::query(
        "UPDATE playlist_duplicate_reviews
         SET status = ?, decided_at = CURRENT_TIMESTAMP, updated_at = CURRENT_TIMESTAMP
         WHERE playlist_low_id = ? AND playlist_high_id = ?",
    )
    .bind(decision.status())
    .bind(low)
    .bind(high)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to record playlist duplicate decision: {e}"))?;
    if result.rows_affected() == 0 {
        return Err(format!(
            "Playlists {playlist_id} and {other_playlist_id} are not a near-duplicate pair"
        ));
    }

    crate::services::playlist_canonical::canonicalize_playlist_in_conn(&mut tx, playlist_id)
        .await?;
    let candidates = list_playlist_duplicates_in_conn(&mut tx, playlist_id).await?;
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist duplicate decision: {e}"))?;
    Ok(candidates)
}

/// Si el par sigue siendo casi duplicado hoy: ambas en canónicas del mismo
/// nombre (elegibles y completas) y sobre el umbral. Una decisión conservada
/// de un par que dejó de serlo no se muestra ni se cambia.
async fn pair_is_current(
    conn: &mut SqliteConnection,
    left: i64,
    right: i64,
) -> Result<bool, String> {
    let same_name: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM playlist_canonical_members ml
             JOIN playlist_canonicals cl ON cl.id = ml.canonical_id
             JOIN playlist_canonical_members mr ON mr.playlist_id = ?2
             JOIN playlist_canonicals cr ON cr.id = mr.canonical_id
             WHERE ml.playlist_id = ?1 AND cl.normalized_name = cr.normalized_name)",
    )
    .bind(left)
    .bind(right)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| format!("Failed to check playlist duplicate pair: {e}"))?;
    if !same_name {
        return Ok(false);
    }
    let left_tracks = read_track_set(&mut *conn, left).await?;
    let right_tracks = read_track_set(&mut *conn, right).await?;
    Ok(track_set_overlap(&left_tracks, &right_tracks).is_near_duplicate())
}

async fn read_track_set(
    conn: &mut SqliteConnection,
    playlist_id: i64,
) -> Result<BTreeSet<i64>, String> {
    let rows: Vec<(i64,)> =
        sqlx::query_as("SELECT DISTINCT track_id FROM playlist_tracks WHERE playlist_id = ?")
            .bind(playlist_id)
            .fetch_all(conn)
            .await
            .map_err(|e| format!("Failed to read playlist tracks for {playlist_id}: {e}"))?;
    Ok(rows.into_iter().map(|(track_id,)| track_id).collect())
}

async fn read_diff_tracks(
    conn: &mut SqliteConnection,
    track_ids: &[i64],
) -> Result<Vec<PlaylistDuplicateDiffTrack>, String> {
    let mut tracks = Vec::with_capacity(track_ids.len());
    for track_id in track_ids {
        let row: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT t.title,
                    (SELECT a.name FROM track_artists ta
                     JOIN artists a ON a.id = ta.artist_id
                     WHERE ta.track_id = t.id
                     ORDER BY CASE WHEN ta.role = 'primary' THEN 0 ELSE 1 END, a.name
                     LIMIT 1)
             FROM tracks t WHERE t.id = ?",
        )
        .bind(track_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(|e| format!("Failed to read duplicate diff track {track_id}: {e}"))?;
        let (title, artist_name) = row.unwrap_or_else(|| (format!("Track {track_id}"), None));
        tracks.push(PlaylistDuplicateDiffTrack {
            track_id: *track_id,
            title,
            artist_name,
        });
    }
    Ok(tracks)
}

#[cfg(test)]
#[path = "playlist_duplicates_tests.rs"]
mod tests;

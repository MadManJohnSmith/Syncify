//! Clústeres de pistas duplicadas y fusión manual reversible (107a, issue
//! #446; split de #107). Esquema en la migración 0131.
//!
//! Este módulo es la única puerta de escritura de `track_merges` y
//! `track_merge_items`, y lee los clústeres de las vistas de 0131: ninguna
//! regla de agrupación vive en Rust.
//!
//! ```text
//! operación       entrada                    efecto
//! list_clusters   —                          clústeres con motivos y claves
//! merge_tracks    (origen, destino)          pliega el origen en el destino
//! merge_identity_groups  grupos confirmados  pliega varios (#779), todo o nada
//! list_merges     —                          registro con lo movido
//! undo_blockers   fusión                     qué impide deshacer (o nada)
//! undo_merge      fusión                     restaura el origen
//! dismiss/undo    pares y clave              «no es duplicado» (0165)
//! ```
//!
//! Reglas que fija:
//!
//!   * **Los clústeres solo agrupan claves fuertes.** ISRC canónico o huella
//!     acústica no vacíos; título y artista nunca. Fusionar a mano exige que
//!     origen y destino estén en el mismo clúster en ese momento.
//!   * **Una fila sin ISRC se empareja por la puerta de identidad** (#779,
//!     `services::identity_duplicates`). Esos grupos solo se pliegan si
//!     siguen siendo los que la puerta propone al aplicar.
//!   * **Fusionar no borra nada que no quede en el registro.** Toda fusión,
//!     manual o propuesta, mueve y combina lo mismo
//!     (`track_duplicates_identity.rs`): fuentes, entradas y pertenencias de biblioteca, filas de playlist y la
//!     descarga. La fila que no puede coexistir con una del destino por una
//!     clave única se retira con su foto entera (`absorbed`); la descarga que
//!     no cabe se queda en el origen (`kept`). La pista origen no se borra y
//!     el audio no se toca. La decisión local de corazón y las revisiones de
//!     descarga viajan con ella (`track_duplicates_carry.rs`).
//!   * **Deshacer no fuerza.** Si una fila movida cambió, una clave única ya
//!     está ocupada o falta una de las pistas, no se restaura nada y se dice
//!     qué lo impide. Deshacer es todo o nada. El uso normal no cuenta como
//!     cambio: en las colas solo vuelve `track_id`, y las escuchas
//!     posteriores se quedan en el destino.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::{FromRow, SqliteConnection, SqlitePool};

use crate::services::identity_duplicates::{find_merge_groups, find_same_song_groups, MergeGroup};
use crate::services::library_membership::refresh_track_library_added_at;

#[path = "track_duplicates_identity.rs"]
mod identity;

#[path = "track_duplicates_carry.rs"]
mod carry;

#[path = "track_duplicates_dismissals.rs"]
mod dismissals;
pub use dismissals::{
    dismiss_duplicates, kept_apart, list_dismissals, repoint_dismissals, undo_dismissal,
    DismissalGroup, KeptApart, TrackDuplicateDismissal,
};

/// Predicado SQL «la pista `alias` no está plegada en otra»: una fila plegada
/// se conserva como evidencia y para deshacer, pero ya no es una pista de
/// ningún álbum, búsqueda ni lote de descarga.
pub fn not_merged_sql(alias: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM track_merges tm \
         WHERE tm.source_track_id = {alias}.id AND tm.status = 'applied')"
    )
}

/// Clave fuerte que forma un clúster (vista `track_duplicate_keys`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateReason {
    Isrc,
    Fingerprint,
}

impl DuplicateReason {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "isrc" => Ok(Self::Isrc),
            "fingerprint" => Ok(Self::Fingerprint),
            other => Err(format!("unknown duplicate reason: {other}")),
        }
    }
}

/// Clave que una pista comparte con al menos otra de su clúster.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DuplicateKey {
    pub track_id: i64,
    pub reason: DuplicateReason,
    pub key_value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DuplicateCluster {
    /// El menor `track_id` de la componente.
    pub cluster_id: i64,
    pub track_ids: Vec<i64>,
    pub reasons: BTreeSet<DuplicateReason>,
    pub keys: Vec<DuplicateKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, FromRow)]
pub struct TrackMergeItem {
    pub id: i64,
    pub table_name: String,
    pub row_id: i64,
    pub action: String,
    pub before_json: String,
    pub after_json: Option<String>,
    pub conflict_row_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TrackMerge {
    pub id: i64,
    pub source_track_id: i64,
    pub target_track_id: i64,
    pub reason: String,
    pub evidence_json: String,
    pub status: String,
    pub created_at: String,
    pub undone_at: Option<String>,
    /// Título, artista y álbum de cada lado, si las pistas siguen existiendo.
    pub source: MergeSide,
    pub target: MergeSide,
    pub items: Vec<TrackMergeItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, FromRow)]
pub struct MergeSide {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
}

async fn merge_side(
    conn: &mut SqliteConnection,
    track_id: i64,
) -> Result<MergeSide, TrackMergeError> {
    sqlx::query_as(
        "SELECT t.title,
                (SELECT ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id
                 WHERE ta.track_id = t.id
                 ORDER BY CASE WHEN ta.role = 'primary' THEN 0 ELSE 1 END, ar.name LIMIT 1)
                    AS artist,
                al.title AS album
         FROM tracks t LEFT JOIN albums al ON al.id = t.album_id
         WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_optional(&mut *conn)
    .await
    .map(Option::unwrap_or_default)
    .map_err(db_error("track merge side lookup failed"))
}

#[derive(FromRow)]
struct TrackMergeRow {
    id: i64,
    source_track_id: i64,
    target_track_id: i64,
    reason: String,
    evidence_json: String,
    status: String,
    created_at: String,
    undone_at: Option<String>,
}

/// Error de fusión o deshacer. `Conflict` es el caso que la UI debe mostrar
/// tal cual: la operación es válida, pero el estado actual no permite
/// restaurar sin pisar algo posterior.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "detail", rename_all = "snake_case")]
pub enum TrackMergeError {
    Invalid(String),
    Conflict(Vec<String>),
    Database(String),
}

impl fmt::Display for TrackMergeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) | Self::Database(message) => f.write_str(message),
            Self::Conflict(reasons) => write!(f, "Conflict: {}", reasons.join("; ")),
        }
    }
}

impl std::error::Error for TrackMergeError {}

fn db_error(context: &str) -> impl FnOnce(sqlx::Error) -> TrackMergeError + '_ {
    move |e| TrackMergeError::Database(format!("{context}: {e}"))
}

/// Qué hacer con una fila del origen que choca con una del destino.
#[derive(Clone, Copy)]
enum OnConflict {
    /// Se retira y su foto queda en el registro.
    Absorb,
    /// Se queda en el origen sin cambios.
    Keep,
}

/// Una tabla que la fusión mueve. `conflict_sql` recibe (fila del origen,
/// destino) y devuelve la fila del destino que impide la coexistencia.
struct MovedTable {
    name: &'static str,
    conflict_sql: Option<&'static str>,
    on_conflict: OnConflict,
}

/// Orden de la fusión. Deshacer recorre los ítems al revés, así que una
/// pertenencia retirada se restaura antes que su cuarentena.
const MOVED_TABLES: &[MovedTable] = &[
    MovedTable {
        name: "track_sources",
        conflict_sql: Some(
            "SELECT t.id FROM track_sources s
             JOIN track_sources t ON t.track_id = ?2 AND t.service_id = s.service_id
             WHERE s.id = ?1",
        ),
        on_conflict: OnConflict::Absorb,
    },
    MovedTable {
        name: "library_entries",
        conflict_sql: Some(
            "SELECT t.id FROM library_entries s
             JOIN library_entries t ON t.track_id = ?2 AND t.account_id = s.account_id
             WHERE s.id = ?1",
        ),
        on_conflict: OnConflict::Absorb,
    },
    MovedTable {
        name: "library_memberships",
        conflict_sql: Some(
            "SELECT t.id FROM library_memberships s
             JOIN library_memberships t
               ON t.track_id = ?2
              AND t.account_id = s.account_id
              AND t.collection_type = s.collection_type
              AND ifnull(t.collection_id, -1) = ifnull(s.collection_id, -1)
             WHERE s.id = ?1",
        ),
        on_conflict: OnConflict::Absorb,
    },
    MovedTable {
        name: "playlist_tracks",
        conflict_sql: None,
        on_conflict: OnConflict::Absorb,
    },
    MovedTable {
        name: "downloads",
        conflict_sql: Some("SELECT id FROM downloads WHERE track_id = ?2 AND ?1 IS NOT NULL"),
        on_conflict: OnConflict::Keep,
    },
];

/// Tablas cuyas filas puede tocar el registro: las movidas y la cuarentena
/// de una pertenencia retirada. Espejo del CHECK de `track_merge_items`.
fn known_table(name: &str) -> Option<&'static str> {
    MOVED_TABLES
        .iter()
        .chain(identity::IDENTITY_TABLES)
        .map(|table| table.name)
        .chain(identity::IDENTITY_WRITTEN_TABLES.iter().copied())
        .chain(std::iter::once("sync_quarantine"))
        .find(|known| *known == name)
}

/// Colas que el uso normal reescribe (estado, posición, progreso) y la
/// columna que identifica su fila. Deshacer solo les devuelve `track_id`.
fn runtime_key(table: &str) -> Option<&'static str> {
    match table {
        "player_queue_entries" => Some("entry_id"),
        "download_queue" => Some("id"),
        _ => None,
    }
}

/// Contadores de escucha de `tracks`: cambian al reproducir, así que no
/// impiden deshacer.
const PLAY_COUNTERS: [&str; 2] = ["play_count", "last_played"];

/// Columnas de una tabla en el orden del esquema vigente.
async fn columns(conn: &mut SqliteConnection, table: &str) -> Result<Vec<String>, TrackMergeError> {
    sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
        .bind(table)
        .fetch_all(&mut *conn)
        .await
        .map_err(db_error("track merge column lookup failed"))
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn json_path(column: &str) -> String {
    format!(
        "'$.\"{}\"'",
        column.replace('\'', "''").replace('"', "\\\"")
    )
}

/// Expresión que fotografía todas las columnas de `table`.
async fn snapshot_expr(
    conn: &mut SqliteConnection,
    table: &str,
) -> Result<String, TrackMergeError> {
    let pairs = columns(conn, table)
        .await?
        .iter()
        .map(|col| format!("'{}', {}", col.replace('\'', "''"), quote_ident(col)))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!("json_object({pairs})"))
}

/// Foto JSON de la fila `rowid` (que es el `id` donde lo hay), o `None`.
async fn snapshot(
    conn: &mut SqliteConnection,
    table: &str,
    row_id: i64,
) -> Result<Option<String>, TrackMergeError> {
    let expr = snapshot_expr(conn, table).await?;
    sqlx::query_scalar(&format!(
        "SELECT {expr} FROM {} WHERE rowid = ?",
        quote_ident(table)
    ))
    .bind(row_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_error("track merge snapshot failed"))
}

async fn require_snapshot(
    conn: &mut SqliteConnection,
    table: &str,
    row_id: i64,
) -> Result<String, TrackMergeError> {
    snapshot(conn, table, row_id)
        .await?
        .ok_or_else(|| TrackMergeError::Database(format!("{table} {row_id} vanished")))
}

/// Cómo volver a encontrar, al deshacer, la fila de un ítem: por su `id` y,
/// en las tablas de clave compuesta o textual, por el contenido de la foto
/// (su rowid no es estable tras un `VACUUM`). `clause` usa `?1` = `bind`.
struct Locator {
    clause: String,
    bind: String,
}

async fn locate(
    conn: &mut SqliteConnection,
    table: &str,
    row_id: i64,
    json: &str,
) -> Result<Locator, TrackMergeError> {
    let cols = columns(conn, table).await?;
    if cols.iter().any(|col| col == "id") {
        return Ok(Locator {
            clause: "id = CAST(?1 AS INTEGER)".to_string(),
            bind: row_id.to_string(),
        });
    }
    let present = parse_object(json)?;
    let clause = cols
        .iter()
        .filter(|col| present.contains_key(col.as_str()))
        .map(|col| {
            format!(
                "{} IS json_extract(?1, {})",
                quote_ident(col),
                json_path(col)
            )
        })
        .collect::<Vec<_>>()
        .join(" AND ");
    if clause.is_empty() {
        return Err(TrackMergeError::Database(format!(
            "{table} {row_id}: empty merge snapshot"
        )));
    }
    Ok(Locator {
        clause,
        bind: json.to_string(),
    })
}

async fn located_snapshot(
    conn: &mut SqliteConnection,
    table: &str,
    locator: &Locator,
) -> Result<Option<String>, TrackMergeError> {
    let expr = snapshot_expr(conn, table).await?;
    sqlx::query_scalar(&format!(
        "SELECT {expr} FROM {} WHERE {} LIMIT 1",
        quote_ident(table),
        locator.clause
    ))
    .bind(&locator.bind)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_error("track merge snapshot failed"))
}

fn parse_object(json: &str) -> Result<Map<String, Value>, TrackMergeError> {
    match serde_json::from_str(json) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err(TrackMergeError::Database(format!(
            "track merge snapshot is not a JSON object: {json}"
        ))),
    }
}

/// La fila sigue como la dejó la fusión: cada columna de la foto conserva su
/// valor. Una columna añadida después por otra migración no cuenta.
fn matches_snapshot(current: &str, expected: &str) -> Result<bool, TrackMergeError> {
    let current = parse_object(current)?;
    let expected = parse_object(expected)?;
    Ok(expected
        .iter()
        .all(|(column, value)| current.get(column) == Some(value)))
}

/// Pista plegada por una fusión vigente, si lo está.
async fn applied_merge_of_source(
    conn: &mut SqliteConnection,
    track_id: i64,
) -> Result<Option<(i64, i64)>, TrackMergeError> {
    sqlx::query_as(
        "SELECT id, target_track_id FROM track_merges
         WHERE source_track_id = ? AND status = 'applied'",
    )
    .bind(track_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_error("track merge lookup failed"))
}

async fn track_exists(conn: &mut SqliteConnection, track_id: i64) -> Result<bool, TrackMergeError> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tracks WHERE id = ?)")
        .bind(track_id)
        .fetch_one(&mut *conn)
        .await
        .map_err(db_error("track lookup failed"))
}

/// Todos los clústeres vigentes, ordenados por `cluster_id`.
pub async fn list_clusters(pool: &SqlitePool) -> Result<Vec<DuplicateCluster>, String> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| format!("duplicate cluster connection failed: {e}"))?;
    clusters(&mut conn, None).await.map_err(|e| e.to_string())
}

/// Clústeres de las vistas de 0131; con `track_id`, solo el que lo contiene.
async fn clusters(
    conn: &mut SqliteConnection,
    track_id: Option<i64>,
) -> Result<Vec<DuplicateCluster>, TrackMergeError> {
    let rows: Vec<(i64, i64, String, String)> = sqlx::query_as(
        "WITH clusters AS MATERIALIZED (SELECT track_id, cluster_id FROM track_duplicate_clusters)
         SELECT DISTINCT c.cluster_id, l.track_id, l.reason, l.key_value
         FROM track_duplicate_links l
         JOIN clusters c ON c.track_id = l.track_id
         WHERE ?1 IS NULL
            OR c.cluster_id = (SELECT cluster_id FROM clusters WHERE track_id = ?1)
         ORDER BY c.cluster_id, l.track_id, l.reason, l.key_value",
    )
    .bind(track_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_error("duplicate cluster lookup failed"))?;

    let mut by_cluster: BTreeMap<i64, DuplicateCluster> = BTreeMap::new();
    for (cluster_id, track_id, reason, key_value) in rows {
        let reason = DuplicateReason::parse(&reason).map_err(TrackMergeError::Database)?;
        let cluster = by_cluster
            .entry(cluster_id)
            .or_insert_with(|| DuplicateCluster {
                cluster_id,
                track_ids: Vec::new(),
                reasons: BTreeSet::new(),
                keys: Vec::new(),
            });
        if cluster.track_ids.last() != Some(&track_id) {
            cluster.track_ids.push(track_id);
        }
        cluster.reasons.insert(reason);
        cluster.keys.push(DuplicateKey {
            track_id,
            reason,
            key_value,
        });
    }
    Ok(by_cluster.into_values().collect())
}

fn reason_label(reasons: &BTreeSet<DuplicateReason>) -> &'static str {
    match (
        reasons.contains(&DuplicateReason::Isrc),
        reasons.contains(&DuplicateReason::Fingerprint),
    ) {
        (true, true) => "isrc_fingerprint",
        (true, false) => "isrc",
        _ => "fingerprint",
    }
}

/// Pliega `source_track_id` en `target_track_id`. Ambos deben existir, no
/// estar plegados y compartir clúster. Devuelve el registro escrito.
pub async fn merge_tracks(
    pool: &SqlitePool,
    source_track_id: i64,
    target_track_id: i64,
) -> Result<TrackMerge, TrackMergeError> {
    if source_track_id == target_track_id {
        return Err(TrackMergeError::Invalid(
            "cannot merge a track into itself".to_string(),
        ));
    }
    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(db_error("track merge transaction failed"))?;

    for track_id in [source_track_id, target_track_id] {
        if !track_exists(&mut tx, track_id).await? {
            return Err(TrackMergeError::Invalid(format!(
                "track {track_id} does not exist"
            )));
        }
        if let Some((merge_id, into)) = applied_merge_of_source(&mut tx, track_id).await? {
            return Err(TrackMergeError::Invalid(format!(
                "track {track_id} is already merged into track {into} (merge {merge_id})"
            )));
        }
    }

    let cluster = clusters(&mut tx, Some(source_track_id))
        .await?
        .into_iter()
        .next()
        .filter(|cluster| cluster.track_ids.contains(&target_track_id))
        .ok_or_else(|| {
            TrackMergeError::Invalid(format!(
                "tracks {source_track_id} and {target_track_id} are not duplicates: \
                 they share no ISRC or acoustic fingerprint"
            ))
        })?;
    let evidence = serde_json::json!({
        "cluster_track_ids": cluster.track_ids,
        "keys": cluster.keys,
    })
    .to_string();

    let merge_id = insert_merge(
        &mut tx,
        source_track_id,
        target_track_id,
        reason_label(&cluster.reasons),
        &evidence,
    )
    .await?;

    fold(&mut tx, merge_id, source_track_id, target_track_id).await?;

    let merge = load_merge(&mut tx, merge_id).await?;
    tx.commit()
        .await
        .map_err(db_error("track merge commit failed"))?;
    Ok(merge)
}

/// Aplica grupos que la puerta de identidad (#779) o la regla «misma canción»
/// (#814) proponen en UNA
/// transacción: se pliegan todas las filas confirmadas o ninguna. Un grupo
/// que ya no es el propuesto cuando se aplica (el usuario confirmó una vista
/// vieja) rechaza el lote entero. Devuelve las filas plegadas.
pub async fn merge_identity_groups(
    pool: &SqlitePool,
    groups: &[MergeGroup],
) -> Result<usize, TrackMergeError> {
    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(db_error("track merge transaction failed"))?;
    let by_keeper = |groups: Vec<MergeGroup>| -> BTreeMap<i64, BTreeSet<i64>> {
        groups
            .into_iter()
            .map(|group| {
                (
                    group.keep_track_id,
                    group.merge_track_ids.into_iter().collect(),
                )
            })
            .collect()
    };
    let identity_rule = by_keeper(
        find_merge_groups(&mut tx)
            .await
            .map_err(db_error("duplicate proposal lookup failed"))?,
    );
    let same_song_rule = by_keeper(
        find_same_song_groups(&mut tx)
            .await
            .map_err(db_error("duplicate proposal lookup failed"))?,
    );

    // La regla de cada grupo: la de identidad (#779) o la de «misma canción»
    // (#814). Un grupo que ya no coincide con ninguna es una vista vieja.
    let mut folded = BTreeSet::new();
    let mut rules: Vec<&'static str> = Vec::with_capacity(groups.len());
    for group in groups {
        let covers = |rule: &BTreeMap<i64, BTreeSet<i64>>| {
            rule.get(&group.keep_track_id)
                .is_some_and(|ids| group.merge_track_ids.iter().all(|id| ids.contains(id)))
        };
        let rule = if covers(&identity_rule) {
            Some("identity_gate")
        } else if covers(&same_song_rule) {
            Some("same_song")
        } else {
            None
        };
        let confirmed = rule.is_some()
            && !group.merge_track_ids.is_empty()
            && group.merge_track_ids.iter().all(|id| folded.insert(*id));
        let Some(rule) = rule.filter(|_| confirmed) else {
            return Err(TrackMergeError::Invalid(
                "the proposed merges changed since the preview; reload and review them again"
                    .to_string(),
            ));
        };
        rules.push(rule);
    }
    // Dos reglas pueden proponer la misma fila destino: lo que reciba junto no
    // puede incluir un par que la persona separó.
    let apart = kept_apart(&mut tx)
        .await
        .map_err(db_error("duplicate dismissal lookup failed"))?;
    let mut joined: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for group in groups {
        joined
            .entry(group.keep_track_id)
            .or_insert_with(|| vec![group.keep_track_id])
            .extend(&group.merge_track_ids);
    }
    if joined
        .into_values()
        .any(|ids| apart.partition(ids).len() > 1)
    {
        return Err(TrackMergeError::Invalid(
            "these merges would join tracks marked as not duplicates; merge one group at a time"
                .to_string(),
        ));
    }
    // Una fila no se pliega en otra y a la vez recibe una tercera: dos reglas
    // pueden proponer la misma fila con papeles distintos.
    if groups
        .iter()
        .any(|group| folded.contains(&group.keep_track_id))
    {
        return Err(TrackMergeError::Invalid(
            "the proposed merges changed since the preview; reload and review them again"
                .to_string(),
        ));
    }

    for (group, rule) in groups.iter().zip(rules) {
        let target = group.keep_track_id;
        for &source in &group.merge_track_ids {
            let evidence = serde_json::json!({
                "rule": rule,
                "keep_track_id": target,
                "group_track_ids": group.merge_track_ids,
            })
            .to_string();
            let merge_id = insert_merge(&mut tx, source, target, "identity", &evidence).await?;
            fold(&mut tx, merge_id, source, target).await?;
        }
    }
    tx.commit()
        .await
        .map_err(db_error("track merge commit failed"))?;
    Ok(folded.len())
}

/// Lo que mueve, copia y combina toda fusión, manual o propuesta (S-64).
async fn fold(
    conn: &mut SqliteConnection,
    merge_id: i64,
    source: i64,
    target: i64,
) -> Result<(), TrackMergeError> {
    let items = identity::before_move(conn, merge_id, source, target).await?;
    carry::carry(conn, merge_id, source, target).await?;
    for table in MOVED_TABLES.iter().chain(identity::IDENTITY_TABLES) {
        move_rows(conn, merge_id, table, source, target).await?;
    }
    identity::after_move(conn, merge_id, source, target, &items).await?;
    refresh_both(conn, source, target).await
}

async fn insert_merge(
    conn: &mut SqliteConnection,
    source_track_id: i64,
    target_track_id: i64,
    reason: &str,
    evidence: &str,
) -> Result<i64, TrackMergeError> {
    sqlx::query_scalar(
        "INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json)
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(source_track_id)
    .bind(target_track_id)
    .bind(reason)
    .bind(evidence)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_error("track merge insert failed"))
}

async fn refresh_both(
    conn: &mut SqliteConnection,
    source_track_id: i64,
    target_track_id: i64,
) -> Result<(), TrackMergeError> {
    for track_id in [source_track_id, target_track_id] {
        refresh_track_library_added_at(&mut *conn, track_id)
            .await
            .map_err(db_error("track merge library_added_at refresh failed"))?;
    }
    Ok(())
}

/// Fila del registro antes de escribirla.
struct NewItem<'a> {
    table_name: &'a str,
    row_id: i64,
    action: &'a str,
    before_json: &'a str,
    after_json: Option<&'a str>,
    conflict_row_id: Option<i64>,
}

async fn record_item(
    conn: &mut SqliteConnection,
    merge_id: i64,
    item: NewItem<'_>,
) -> Result<(), TrackMergeError> {
    sqlx::query(
        "INSERT INTO track_merge_items
             (merge_id, table_name, row_id, action, before_json, after_json, conflict_row_id)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(merge_id)
    .bind(item.table_name)
    .bind(item.row_id)
    .bind(item.action)
    .bind(item.before_json)
    .bind(item.after_json)
    .bind(item.conflict_row_id)
    .execute(&mut *conn)
    .await
    .map_err(db_error("track merge item insert failed"))?;
    Ok(())
}

async fn delete_row(
    conn: &mut SqliteConnection,
    table: &str,
    row_id: i64,
) -> Result<(), TrackMergeError> {
    sqlx::query(&format!(
        "DELETE FROM {} WHERE rowid = ?",
        quote_ident(table)
    ))
    .bind(row_id)
    .execute(&mut *conn)
    .await
    .map_err(db_error("track merge row retire failed"))?;
    Ok(())
}

async fn move_rows(
    conn: &mut SqliteConnection,
    merge_id: i64,
    table: &MovedTable,
    source_track_id: i64,
    target_track_id: i64,
) -> Result<(), TrackMergeError> {
    let row_ids: Vec<i64> = sqlx::query_scalar(&format!(
        "SELECT rowid FROM {} WHERE track_id = ? ORDER BY rowid",
        quote_ident(table.name)
    ))
    .bind(source_track_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_error("track merge row lookup failed"))?;

    for row_id in row_ids {
        let before = require_snapshot(conn, table.name, row_id).await?;
        let conflict_row_id: Option<i64> = match table.conflict_sql {
            Some(sql) => sqlx::query_scalar(sql)
                .bind(row_id)
                .bind(target_track_id)
                .fetch_optional(&mut *conn)
                .await
                .map_err(db_error("track merge conflict lookup failed"))?,
            None => None,
        };

        match (conflict_row_id, table.on_conflict) {
            (None, _) => {
                sqlx::query(&format!(
                    "UPDATE {} SET track_id = ? WHERE rowid = ?",
                    quote_ident(table.name)
                ))
                .bind(target_track_id)
                .bind(row_id)
                .execute(&mut *conn)
                .await
                .map_err(db_error("track merge row move failed"))?;
                let after = require_snapshot(conn, table.name, row_id).await?;
                record_item(
                    conn,
                    merge_id,
                    NewItem {
                        table_name: table.name,
                        row_id,
                        action: "moved",
                        before_json: &before,
                        after_json: Some(&after),
                        conflict_row_id: None,
                    },
                )
                .await?;
            }
            (Some(conflict), OnConflict::Keep) => {
                record_item(
                    conn,
                    merge_id,
                    NewItem {
                        table_name: table.name,
                        row_id,
                        action: "kept",
                        before_json: &before,
                        after_json: None,
                        conflict_row_id: Some(conflict),
                    },
                )
                .await?;
            }
            (Some(conflict), OnConflict::Absorb) => {
                if table.name == "library_memberships" {
                    absorb_quarantine(conn, merge_id, row_id, conflict).await?;
                }
                absorb_row(conn, merge_id, table.name, row_id, conflict).await?;
            }
        }
    }
    Ok(())
}

/// Retira una fila que no puede coexistir con `conflict_row_id`, con su foto
/// entera en el registro.
async fn absorb_row(
    conn: &mut SqliteConnection,
    merge_id: i64,
    table: &str,
    row_id: i64,
    conflict_row_id: i64,
) -> Result<(), TrackMergeError> {
    let before = require_snapshot(conn, table, row_id).await?;
    record_item(
        conn,
        merge_id,
        NewItem {
            table_name: table,
            row_id,
            action: "absorbed",
            before_json: &before,
            after_json: None,
            conflict_row_id: Some(conflict_row_id),
        },
    )
    .await?;
    delete_row(conn, table, row_id).await
}

/// Retirar una pertenencia borraría en cascada su cuarentena: se retira
/// antes, de forma explícita y con foto, para que deshacer la devuelva.
async fn absorb_quarantine(
    conn: &mut SqliteConnection,
    merge_id: i64,
    membership_id: i64,
    target_membership_id: i64,
) -> Result<(), TrackMergeError> {
    let quarantine_ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM sync_quarantine WHERE membership_id = ? ORDER BY id")
            .bind(membership_id)
            .fetch_all(&mut *conn)
            .await
            .map_err(db_error("track merge quarantine lookup failed"))?;
    for quarantine_id in quarantine_ids {
        absorb_row(
            conn,
            merge_id,
            "sync_quarantine",
            quarantine_id,
            target_membership_id,
        )
        .await?;
    }
    Ok(())
}

async fn load_merge(
    conn: &mut SqliteConnection,
    merge_id: i64,
) -> Result<TrackMerge, TrackMergeError> {
    let row: Option<TrackMergeRow> = sqlx::query_as(
        "SELECT id, source_track_id, target_track_id, reason, evidence_json, status,
                created_at, undone_at
         FROM track_merges WHERE id = ?",
    )
    .bind(merge_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db_error("track merge lookup failed"))?;
    let row =
        row.ok_or_else(|| TrackMergeError::Invalid(format!("merge {merge_id} does not exist")))?;
    let items: Vec<TrackMergeItem> = sqlx::query_as(
        "SELECT id, table_name, row_id, action, before_json, after_json, conflict_row_id
         FROM track_merge_items WHERE merge_id = ? ORDER BY id",
    )
    .bind(merge_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db_error("track merge items lookup failed"))?;
    let source = merge_side(conn, row.source_track_id).await?;
    let target = merge_side(conn, row.target_track_id).await?;
    Ok(TrackMerge {
        source,
        target,
        id: row.id,
        source_track_id: row.source_track_id,
        target_track_id: row.target_track_id,
        reason: row.reason,
        evidence_json: row.evidence_json,
        status: row.status,
        created_at: row.created_at,
        undone_at: row.undone_at,
        items,
    })
}

/// Registro completo, la fusión más reciente primero.
pub async fn list_merges(pool: &SqlitePool) -> Result<Vec<TrackMerge>, String> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| format!("track merge connection failed: {e}"))?;
    let ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM track_merges ORDER BY created_at DESC, id DESC")
            .fetch_all(&mut *conn)
            .await
            .map_err(|e| format!("track merge list failed: {e}"))?;
    let mut merges = Vec::with_capacity(ids.len());
    for id in ids {
        merges.push(load_merge(&mut conn, id).await.map_err(|e| e.to_string())?);
    }
    Ok(merges)
}

/// Qué impide deshacer la fusión ahora mismo; vacío si se puede. No escribe.
pub async fn undo_blockers(
    pool: &SqlitePool,
    merge_id: i64,
) -> Result<Vec<String>, TrackMergeError> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(db_error("track merge connection failed"))?;
    let merge = load_merge(&mut conn, merge_id).await?;
    blockers(&mut conn, &merge).await
}

async fn blockers(
    conn: &mut SqliteConnection,
    merge: &TrackMerge,
) -> Result<Vec<String>, TrackMergeError> {
    if merge.status != "applied" {
        return Err(TrackMergeError::Invalid(format!(
            "merge {} is already undone",
            merge.id
        )));
    }
    let mut blockers = Vec::new();
    for track_id in [merge.source_track_id, merge.target_track_id] {
        if !track_exists(conn, track_id).await? {
            blockers.push(format!("track {track_id} no longer exists"));
        }
    }
    // Las colas no se comparan: sin esto, una fusión encadenada dejaría sus
    // filas en la tercera pista.
    let moved_queues = merge
        .items
        .iter()
        .any(|item| item.action == "moved" && runtime_key(&item.table_name).is_some());
    if moved_queues {
        if let Some((_, into)) = applied_merge_of_source(conn, merge.target_track_id).await? {
            blockers.push(format!(
                "track {} was merged into track {into} afterwards",
                merge.target_track_id
            ));
        }
    }
    for item in &merge.items {
        let table = known_table(&item.table_name).ok_or_else(|| {
            TrackMergeError::Database(format!("unknown merge item table {}", item.table_name))
        })?;
        if item.action == "kept" || (item.action == "moved" && runtime_key(table).is_some()) {
            continue;
        }
        // Lo retirado se busca como era; lo demás, como lo dejó la fusión.
        let json = item.after_json.as_deref().unwrap_or(&item.before_json);
        let locator = locate(conn, table, item.row_id, json).await?;
        let current = located_snapshot(conn, table, &locator).await?;
        match (item.action.as_str(), current, item.after_json.as_deref()) {
            ("moved" | "updated", None, _) => blockers.push(format!(
                "{table} {} changed by the merge no longer exists as it was left",
                item.row_id
            )),
            ("moved" | "updated" | "inserted", Some(current), Some(after)) => {
                let mut expected = parse_object(after)?;
                if table == "tracks" && item.action == "updated" {
                    expected.retain(|column, _| !PLAY_COUNTERS.contains(&column.as_str()));
                }
                if !matches_snapshot(&current, &Value::Object(expected).to_string())? {
                    blockers.push(format!("{table} {} changed after the merge", item.row_id));
                }
            }
            ("absorbed", Some(_), _) => blockers.push(format!(
                "{table} {} retired by the merge was recreated",
                item.row_id
            )),
            _ => {}
        }
    }
    Ok(blockers)
}

/// Deshace una fusión vigente: devuelve al origen lo movido y reinserta lo
/// retirado con su id. Si algo cambió después, `Conflict` y nada cambia.
pub async fn undo_merge(pool: &SqlitePool, merge_id: i64) -> Result<TrackMerge, TrackMergeError> {
    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(db_error("track merge undo transaction failed"))?;
    let merge = load_merge(&mut tx, merge_id).await?;
    let found = blockers(&mut tx, &merge).await?;
    if !found.is_empty() {
        return Err(TrackMergeError::Conflict(found));
    }

    let carried = carry::carried(&merge.evidence_json)?;
    let released = carry::release(&mut tx, &carried, merge.target_track_id).await?;

    let mut conflicts = Vec::new();
    for item in merge.items.iter().rev() {
        let table = known_table(&item.table_name).ok_or_else(|| {
            TrackMergeError::Database(format!("unknown merge item table {}", item.table_name))
        })?;
        let outcome = match item.action.as_str() {
            "moved" => match runtime_key(table) {
                Some(key) => {
                    let ids = (merge.source_track_id, merge.target_track_id);
                    restore_queued(&mut tx, table, key, item, ids).await
                }
                None => restore_moved(&mut tx, table, item, merge.source_track_id).await,
            },
            "updated" => restore_updated(&mut tx, table, item).await,
            "inserted" => delete_inserted(&mut tx, table, item).await,
            "absorbed" => reinsert(&mut tx, table, item)
                .await
                .map_err(db_error("track merge reinsert failed")),
            _ => Ok(()),
        };
        if let Err(e) = outcome {
            conflicts.push(format!("{table} {}: {e}", item.row_id));
        }
    }
    if !conflicts.is_empty() {
        // Sin commit: la transacción se descarta y nada queda a medias.
        return Err(TrackMergeError::Conflict(conflicts));
    }

    carry::restore(
        &mut tx,
        &carried,
        merge.source_track_id,
        merge.target_track_id,
        released,
    )
    .await?;

    for track_id in [merge.source_track_id, merge.target_track_id] {
        refresh_track_library_added_at(&mut *tx, track_id)
            .await
            .map_err(db_error("track merge library_added_at refresh failed"))?;
    }
    sqlx::query(
        "UPDATE track_merges SET status = 'undone', undone_at = CURRENT_TIMESTAMP
         WHERE id = ? AND status = 'applied'",
    )
    .bind(merge_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error("track merge undo mark failed"))?;
    let merge = load_merge(&mut tx, merge_id).await?;
    tx.commit()
        .await
        .map_err(db_error("track merge undo commit failed"))?;
    Ok(merge)
}

/// Devuelve la fila al origen y después repone el resto de columnas de su
/// foto previa. Con `id`, en dos pasos: el segundo no nombra `track_id`, así
/// que un trigger `AFTER UPDATE OF track_id` no vuelve a escribir encima.
/// Sin `id`, la fila se encuentra por su contenido y se repone de una vez.
async fn restore_moved(
    conn: &mut SqliteConnection,
    table: &str,
    item: &TrackMergeItem,
    source_track_id: i64,
) -> Result<(), TrackMergeError> {
    if !columns(conn, table).await?.iter().any(|col| col == "id") {
        let after = item.after_json.as_deref().unwrap_or(&item.before_json);
        let locator = locate(conn, table, item.row_id, after).await?;
        return write_columns(conn, table, &locator, &item.before_json, &["id"]).await;
    }
    sqlx::query(&format!(
        "UPDATE {} SET track_id = ? WHERE id = ?",
        quote_ident(table)
    ))
    .bind(source_track_id)
    .bind(item.row_id)
    .execute(&mut *conn)
    .await
    .map_err(db_error("track merge row restore failed"))?;
    let locator = locate(conn, table, item.row_id, &item.before_json).await?;
    write_columns(
        conn,
        table,
        &locator,
        &item.before_json,
        &["id", "track_id"],
    )
    .await
}

/// Devuelve al origen una fila de cola que sigue en el destino. Si se retiró
/// o cambió de pista, no hay nada que devolver.
async fn restore_queued(
    conn: &mut SqliteConnection,
    table: &str,
    key: &str,
    item: &TrackMergeItem,
    (source, target): (i64, i64),
) -> Result<(), TrackMergeError> {
    sqlx::query(&format!(
        "UPDATE {} SET track_id = ?1 WHERE {key} = json_extract(?2, {}) AND track_id = ?3",
        quote_ident(table),
        json_path(key)
    ))
    .bind(source)
    .bind(&item.before_json)
    .bind(target)
    .execute(&mut *conn)
    .await
    .map_err(db_error("track merge queue restore failed"))?;
    Ok(())
}

/// Repone las columnas que la fusión cambió en una fila que no se movió.
async fn restore_updated(
    conn: &mut SqliteConnection,
    table: &str,
    item: &TrackMergeItem,
) -> Result<(), TrackMergeError> {
    let after = item.after_json.as_deref().unwrap_or(&item.before_json);
    let locator = locate(conn, table, item.row_id, after).await?;
    if table != "tracks" {
        return write_columns(conn, table, &locator, &item.before_json, &["id"]).await;
    }
    let skip = ["id", PLAY_COUNTERS[0], PLAY_COUNTERS[1]];
    write_columns(conn, table, &locator, &item.before_json, &skip).await?;
    restore_play_counters(conn, item, after).await
}

/// Resta las escuchas que la fusión sumó (o devuelve las que quitó) sin perder
/// las posteriores; la última escucha solo vuelve si nadie reprodujo después.
async fn restore_play_counters(
    conn: &mut SqliteConnection,
    item: &TrackMergeItem,
    after: &str,
) -> Result<(), TrackMergeError> {
    for sql in [
        "UPDATE tracks SET play_count = MAX(0, COALESCE(play_count, 0)
             - COALESCE(json_extract(?2, '$.play_count'), 0)
             + COALESCE(json_extract(?3, '$.play_count'), 0))
         WHERE id = ?1 AND json_type(?3, '$.play_count') IS NOT NULL",
        "UPDATE tracks SET last_played = json_extract(?3, '$.last_played')
         WHERE id = ?1 AND json_type(?3, '$.last_played') IS NOT NULL
           AND last_played IS json_extract(?2, '$.last_played')",
    ] {
        sqlx::query(sql)
            .bind(item.row_id)
            .bind(after)
            .bind(&item.before_json)
            .execute(&mut *conn)
            .await
            .map_err(db_error("track merge play counter restore failed"))?;
    }
    Ok(())
}

/// Retira una fila que la fusión creó. Si ya no está, no hay nada que hacer.
async fn delete_inserted(
    conn: &mut SqliteConnection,
    table: &str,
    item: &TrackMergeItem,
) -> Result<(), TrackMergeError> {
    let after = item.after_json.as_deref().unwrap_or(&item.before_json);
    let locator = locate(conn, table, item.row_id, after).await?;
    sqlx::query(&format!(
        "DELETE FROM {} WHERE {}",
        quote_ident(table),
        locator.clause
    ))
    .bind(&locator.bind)
    .execute(&mut *conn)
    .await
    .map_err(db_error("track merge row delete failed"))?;
    Ok(())
}

/// Escribe en la fila localizada las columnas de `json`, salvo `skip`.
async fn write_columns(
    conn: &mut SqliteConnection,
    table: &str,
    locator: &Locator,
    json: &str,
    skip: &[&str],
) -> Result<(), TrackMergeError> {
    let assignments = restorable_columns(conn, table, json)
        .await
        .map_err(db_error("track merge column lookup failed"))?
        .iter()
        .filter(|col| !skip.contains(&col.as_str()))
        .map(|col| {
            format!(
                "{} = json_extract(?2, {})",
                quote_ident(col),
                json_path(col)
            )
        })
        .collect::<Vec<_>>();
    if assignments.is_empty() {
        return Ok(());
    }
    sqlx::query(&format!(
        "UPDATE {} SET {} WHERE {}",
        quote_ident(table),
        assignments.join(", "),
        locator.clause
    ))
    .bind(&locator.bind)
    .bind(json)
    .execute(&mut *conn)
    .await
    .map_err(db_error("track merge row restore failed"))?;
    Ok(())
}

/// Reinserta una fila retirada con su id y sus valores. Una clave única ya
/// ocupada o una FK rota hacen fallar el INSERT: eso es el conflicto.
async fn reinsert(
    conn: &mut SqliteConnection,
    table: &str,
    item: &TrackMergeItem,
) -> Result<(), sqlx::Error> {
    let cols = restorable_columns(conn, table, &item.before_json).await?;
    let names = cols.iter().map(|col| quote_ident(col)).collect::<Vec<_>>();
    let values = cols
        .iter()
        .map(|col| format!("json_extract(?1, {})", json_path(col)))
        .collect::<Vec<_>>();
    sqlx::query(&format!(
        "INSERT INTO {} ({}) VALUES ({})",
        quote_ident(table),
        names.join(", "),
        values.join(", ")
    ))
    .bind(&item.before_json)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Columnas del esquema vigente que la foto conserva.
async fn restorable_columns(
    conn: &mut SqliteConnection,
    table: &str,
    before_json: &str,
) -> Result<Vec<String>, sqlx::Error> {
    let present: BTreeSet<String> = match serde_json::from_str::<Value>(before_json) {
        Ok(Value::Object(map)) => map.keys().cloned().collect(),
        _ => BTreeSet::new(),
    };
    let cols: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
            .bind(table)
            .fetch_all(&mut *conn)
            .await?;
    Ok(cols
        .into_iter()
        .filter(|col| present.contains(col))
        .collect())
}

#[cfg(test)]
#[path = "track_duplicates_tests.rs"]
mod tests;

//! Filas de `tracks` que son la misma grabación aunque una no tenga ISRC
//! (#779). Solo lee: fusionar es de `services::track_duplicates`.
//!
//! La regla no es nueva:
//!
//!   * la puerta de identidad de `download::identity`
//!     (`same_recording_by_metadata`: título, artista y duración ±5 s);
//!   * la del sync (ADR-0006, decisión 16): dos ISRC distintos son dos
//!     grabaciones, así que solo una fila sin ISRC busca pareja;
//!   * dos posiciones distintas del mismo álbum son dos pistas (reprise,
//!     interludio repetido), aunque todo lo demás coincida.
//!
//! Segunda regla, «misma canción en otro lanzamiento» (#814): dos filas CON
//! ISRC distinto que comparten título comparable, artista y duración a ±2 s
//! (el sencillo y el álbum, la edición deluxe, la recopilación, el máster
//! nuevo). El ISRC distinto puede ser otra mezcla, así que no se funde nunca
//! a ciegas: esta regla solo propone (la fusión la confirma una persona
//! sobre la vista previa), y «Live», «Remix» o «Acoustic» siguen en el
//! título comparable y separan. Una versión explícita y una limpia tampoco
//! se proponen.
//!
//! Reglas del usuario (#44) en las dos: un directo no se junta con uno de
//! estudio (lo dice el título del lanzamiento), una versión explícita no se
//! junta con una limpia, y un sencillo no se pliega en su álbum cuando las dos
//! filas están guardadas en la biblioteca.
//!
//! Cada grupo es una estrella: la fila que queda y filas que pasan la puerta
//! **contra ella**. No se encadena A≈B≈C, que juntaría dos ISRC distintos a
//! través de una fila sin código.
//!
//! Coste: una consulta de parejas que parte de las filas sin ISRC y entra por
//! `track_artists(artist_id)` a las pistas de sus artistas con duración
//! cercana, y una consulta de fichas. Ninguna recorre el catálogo por fila.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use tokio::sync::Notify;

use crate::download::identity::{
    comparable_title, release_title_is_live, same_recording_by_metadata, same_recording_within,
    same_release_title, IdentityCandidate, METADATA_MATCH_DURATION_TOLERANCE_MS,
    SAME_SONG_DURATION_TOLERANCE_MS,
};
use crate::services::track_duplicates::{kept_apart, not_merged_sql, KeptApart};

/// Grupo propuesto: `merge_track_ids` se pliegan en `keep_track_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeGroup {
    pub keep_track_id: i64,
    pub merge_track_ids: Vec<i64>,
}

#[derive(FromRow)]
struct Facts {
    id: i64,
    title: String,
    artist: Option<String>,
    duration_ms: Option<i64>,
    has_isrc: bool,
    explicit: Option<i64>,
    album_id: Option<i64>,
    album_title: Option<String>,
    album_size: Option<i64>,
    track_number: Option<i64>,
    disc_number: Option<i64>,
    downloaded: bool,
    downloadable: bool,
    memberships: i64,
}

impl Facts {
    fn candidate(&self) -> IdentityCandidate {
        IdentityCandidate::new(
            self.title.clone(),
            self.artist.clone().unwrap_or_default(),
            self.duration_ms.unwrap_or(0),
        )
    }

    /// Cuanto mayor, mejor para ser la fila que queda: código, fichero,
    /// fuente descargable, pertenencias y, a igualdad, la más antigua.
    fn rank(&self) -> (bool, bool, bool, i64, i64) {
        (
            self.has_isrc,
            self.downloaded,
            self.downloadable,
            self.memberships,
            -self.id,
        )
    }

    /// ¿Lanzamiento sencillo? Su título es el de la pista y trae a lo sumo
    /// tres pistas (la cifra declarada o, sin ella, las que hay aquí).
    fn on_single(&self) -> bool {
        match (&self.album_title, self.album_size) {
            (Some(album), Some(size)) => {
                (1..=3).contains(&size) && same_release_title(album, &self.title)
            }
            _ => false,
        }
    }

    fn on_live_release(&self) -> Option<bool> {
        self.album_title.as_deref().map(release_title_is_live)
    }

    /// Reglas del usuario (#44) que separan dos filas aunque la puerta de
    /// identidad las dé por iguales: explícita frente a limpia, directo frente
    /// a estudio, y sencillo frente a álbum cuando las dos están guardadas.
    fn release_rules_keep_apart(&self, other: &Facts) -> bool {
        let explicit_differs =
            matches!((self.explicit, other.explicit), (Some(x), Some(y)) if (x != 0) != (y != 0));
        let live_differs = matches!((self.on_live_release(), other.on_live_release()), (Some(a), Some(b)) if a != b);
        let single_and_album = self.album_id.is_some()
            && other.album_id.is_some()
            && self.album_id != other.album_id
            && self.on_single() != other.on_single()
            && self.memberships > 0
            && other.memberships > 0;
        explicit_differs || live_differs || single_and_album
    }

    fn other_position_of_same_album(&self, other: &Facts) -> bool {
        let position = |facts: &Facts| {
            facts
                .track_number
                .filter(|number| *number > 0)
                .map(|number| (facts.disc_number.unwrap_or(1), number))
        };
        self.album_id.is_some()
            && self.album_id == other.album_id
            && matches!((position(self), position(other)), (Some(a), Some(b)) if a != b)
    }
}

#[derive(FromRow)]
struct CandidateRow {
    id: i64,
    title: String,
    duration_ms: i64,
    has_isrc: bool,
}

/// Parejas candidatas: (fila sin ISRC, pista de un artista suyo con título
/// comparable idéntico y duración dentro de la tolerancia). La puerta decide
/// después.
async fn blocked_pairs(conn: &mut SqliteConnection) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    let live = not_merged_sql("t");
    let has_seed_sql = format!(
        "SELECT EXISTS ( \
             SELECT 1 FROM tracks t \
             WHERE (t.isrc IS NULL OR TRIM(t.isrc) = '') \
               AND t.duration_ms > 0 \
               AND {live} \
         )"
    );
    let (has_seed,): (bool,) = sqlx::query_as(&has_seed_sql).fetch_one(&mut *conn).await?;
    if !has_seed {
        return Ok(Vec::new());
    }

    let scan_sql = format!(
        "SELECT t.id, t.title, t.duration_ms, \
                COALESCE(TRIM(t.isrc), '') <> '' AS has_isrc \
         FROM tracks t \
         WHERE t.duration_ms > 0 AND {live}"
    );
    let rows: Vec<CandidateRow> = sqlx::query_as(&scan_sql).fetch_all(&mut *conn).await?;

    let mut buckets: HashMap<String, Vec<CandidateRow>> = HashMap::new();
    for row in rows {
        let key = comparable_title(&row.title);
        if key.is_empty() {
            continue;
        }
        buckets.entry(key).or_default().push(row);
    }

    let eligible_buckets: Vec<&Vec<CandidateRow>> = buckets
        .values()
        .filter(|bucket| bucket.len() >= 2 && bucket.iter().any(|row| !row.has_isrc))
        .collect();
    if eligible_buckets.is_empty() {
        return Ok(Vec::new());
    }

    let eligible_ids: BTreeSet<i64> = eligible_buckets
        .iter()
        .flat_map(|bucket| bucket.iter().map(|row| row.id))
        .collect();
    let ids_json = format!(
        "[{}]",
        eligible_ids
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",")
    );
    let artist_rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT track_id, artist_id \
         FROM track_artists \
         WHERE track_id IN (SELECT value FROM json_each(?))",
    )
    .bind(ids_json)
    .fetch_all(&mut *conn)
    .await?;

    let mut artists_by_track: HashMap<i64, Vec<i64>> = HashMap::new();
    for (track_id, artist_id) in artist_rows {
        artists_by_track
            .entry(track_id)
            .or_default()
            .push(artist_id);
    }

    let mut pairs: BTreeSet<(i64, i64)> = BTreeSet::new();
    for bucket in eligible_buckets {
        let mut by_artist: HashMap<i64, Vec<&CandidateRow>> = HashMap::new();
        for row in bucket {
            if let Some(artists) = artists_by_track.get(&row.id) {
                for &artist_id in artists {
                    by_artist.entry(artist_id).or_default().push(row);
                }
            }
        }
        for seed in bucket.iter().filter(|row| !row.has_isrc) {
            let Some(seed_artists) = artists_by_track.get(&seed.id) else {
                continue;
            };
            for artist_id in seed_artists {
                let Some(peers) = by_artist.get(artist_id) else {
                    continue;
                };
                for other in peers {
                    if other.id != seed.id
                        && (seed.duration_ms - other.duration_ms).abs()
                            <= METADATA_MATCH_DURATION_TOLERANCE_MS
                    {
                        pairs.insert((seed.id, other.id));
                    }
                }
            }
        }
    }

    Ok(pairs.into_iter().collect())
}

async fn facts(
    conn: &mut SqliteConnection,
    ids: &BTreeSet<i64>,
) -> Result<HashMap<i64, Facts>, sqlx::Error> {
    // Solo ids enteros leídos de la BD.
    let ids = format!(
        "[{}]",
        ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
    );
    let rows: Vec<Facts> = sqlx::query_as(
        "SELECT t.id, t.title, \
                (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta \
                   JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id) AS artist, \
                t.duration_ms, \
                COALESCE(TRIM(t.isrc), '') <> '' AS has_isrc, \
                t.explicit, \
                t.album_id, al.title AS album_title, \
                COALESCE(NULLIF(al.total_tracks, 0), \
                         (SELECT COUNT(*) FROM tracks o WHERE o.album_id = al.id)) AS album_size, \
                t.track_number, t.disc_number, \
                EXISTS (SELECT 1 FROM downloads d WHERE d.track_id = t.id) AS downloaded, \
                EXISTS (SELECT 1 FROM track_sources ts JOIN services s ON s.id = ts.service_id \
                         WHERE ts.track_id = t.id AND ts.available = 1 \
                           AND COALESCE(s.supports_download, 0) = 1) AS downloadable, \
                (SELECT COUNT(*) FROM library_memberships lm WHERE lm.track_id = t.id) AS memberships \
         FROM tracks t LEFT JOIN albums al ON al.id = t.album_id \
         WHERE t.id IN (SELECT value FROM json_each(?))",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|row| (row.id, row)).collect())
}

/// Grupos vigentes, ordenados por la fila que queda.
pub async fn find_merge_groups(
    conn: &mut SqliteConnection,
) -> Result<Vec<MergeGroup>, sqlx::Error> {
    let pairs = blocked_pairs(conn).await?;
    if pairs.is_empty() {
        return Ok(Vec::new());
    }
    let ids = pairs.iter().flat_map(|(a, b)| [*a, *b]).collect();
    let facts = facts(conn, &ids).await?;
    Ok(group(&pairs, &facts, &kept_apart(conn).await?))
}

#[derive(Debug, Default)]
struct CacheInner {
    cached: Option<(i64, Arc<Vec<i64>>)>,
    in_flight: Option<(i64, Arc<Notify>)>,
    computations: u64,
}

struct InFlightGuard {
    inner: Arc<Mutex<CacheInner>>,
    notify: Arc<Notify>,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard
            .in_flight
            .as_ref()
            .is_some_and(|(_, current)| Arc::ptr_eq(current, &self.notify))
        {
            guard.in_flight = None;
        }
        self.notify.notify_waiters();
    }
}

/// Caché en memoria de los IDs devueltos por [`find_merge_groups`], indexada
/// por el contador monolítico `identity_duplicate_epoch` (migración 0171).
/// Coalesce lecturas concurrentes del mismo epoch sin retener el mutex durante
/// I/O de SQLite.
#[derive(Clone, Debug, Default)]
pub struct IdentityDuplicatesCache {
    inner: Arc<Mutex<CacheInner>>,
}

impl IdentityDuplicatesCache {
    /// Devuelve los IDs de pistas con fusión propuesta para el epoch actual del
    /// catálogo, reutilizando el resultado en caché o coalesciendo el cálculo
    /// con otra tarea en curso para el mismo epoch.
    pub async fn get_or_compute(&self, db: &SqlitePool) -> Result<Arc<Vec<i64>>, sqlx::Error> {
        let epoch: i64 =
            sqlx::query_scalar("SELECT epoch FROM identity_duplicate_epoch WHERE id = 1")
                .fetch_optional(db)
                .await?
                .unwrap_or(0);

        enum Step {
            Hit(Arc<Vec<i64>>),
            Wait(tokio::sync::futures::OwnedNotified),
            Compute(Arc<Notify>),
        }

        loop {
            let step = {
                let mut guard = self
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Some((cached_epoch, ids)) = &guard.cached {
                    if *cached_epoch >= epoch {
                        Step::Hit(Arc::clone(ids))
                    } else if let Some((flight_epoch, notify)) = &guard.in_flight {
                        if *flight_epoch == epoch {
                            Step::Wait(Arc::clone(notify).notified_owned())
                        } else {
                            let notify = Arc::new(Notify::new());
                            guard.in_flight = Some((epoch, Arc::clone(&notify)));
                            Step::Compute(notify)
                        }
                    } else {
                        let notify = Arc::new(Notify::new());
                        guard.in_flight = Some((epoch, Arc::clone(&notify)));
                        Step::Compute(notify)
                    }
                } else if let Some((flight_epoch, notify)) = &guard.in_flight {
                    if *flight_epoch == epoch {
                        Step::Wait(Arc::clone(notify).notified_owned())
                    } else {
                        let notify = Arc::new(Notify::new());
                        guard.in_flight = Some((epoch, Arc::clone(&notify)));
                        Step::Compute(notify)
                    }
                } else {
                    let notify = Arc::new(Notify::new());
                    guard.in_flight = Some((epoch, Arc::clone(&notify)));
                    Step::Compute(notify)
                }
            };

            let notify = match step {
                Step::Hit(ids) => return Ok(ids),
                Step::Wait(notified) => {
                    notified.await;
                    continue;
                }
                Step::Compute(notify) => notify,
            };

            let _flight_guard = InFlightGuard {
                inner: Arc::clone(&self.inner),
                notify: Arc::clone(&notify),
            };

            let mut conn = db.acquire().await?;
            let groups = find_merge_groups(&mut conn).await?;
            let ids: Arc<Vec<i64>> = Arc::new(
                groups
                    .into_iter()
                    .flat_map(|group| {
                        std::iter::once(group.keep_track_id).chain(group.merge_track_ids)
                    })
                    .collect(),
            );

            {
                let mut guard = self
                    .inner
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.computations += 1;
                let should_update = guard
                    .cached
                    .as_ref()
                    .is_none_or(|(cached_epoch, _)| epoch >= *cached_epoch);
                if should_update {
                    guard.cached = Some((epoch, Arc::clone(&ids)));
                }
            }

            return Ok(ids);
        }
    }

    /// Número de recomputaciones de [`find_merge_groups`] ejecutadas por esta
    /// instancia de caché (útil para pruebas y telemetría).
    pub fn computation_count(&self) -> u64 {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .computations
    }
}

fn group(pairs: &[(i64, i64)], facts: &HashMap<i64, Facts>, apart: &KeptApart) -> Vec<MergeGroup> {
    // Parejas que pasan la puerta, en los dos sentidos.
    let mut links: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    for (a, b) in pairs {
        let (Some(first), Some(second)) = (facts.get(a), facts.get(b)) else {
            continue;
        };
        if apart.separates(*a, *b)
            || first.other_position_of_same_album(second)
            || first.release_rules_keep_apart(second)
            || !same_recording_by_metadata(&first.candidate(), &second.candidate())
        {
            continue;
        }
        links.entry(*a).or_default().insert(*b);
        links.entry(*b).or_default().insert(*a);
    }

    // Las filas sin ISRC eligen destino, la mejor primero: así quien queda
    // como líder de un grupo sin códigos es la mejor de ellas.
    let mut loose: Vec<&Facts> = links
        .keys()
        .filter_map(|id| facts.get(id))
        .filter(|row| !row.has_isrc)
        .collect();
    loose.sort_by_key(|row| std::cmp::Reverse(row.rank()));

    let mut groups: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for row in loose {
        let keeper = links[&row.id]
            .iter()
            .filter_map(|id| facts.get(id))
            .filter(|other| other.has_isrc || groups.contains_key(&other.id))
            .filter(|other| {
                groups.get(&other.id).is_none_or(|members| {
                    members.iter().all(|id| {
                        !row.other_position_of_same_album(&facts[id])
                            && !apart.separates(row.id, *id)
                    })
                })
            })
            .max_by_key(|other| {
                let delta = (row.duration_ms.unwrap_or(0) - other.duration_ms.unwrap_or(0)).abs();
                (
                    other.has_isrc,
                    row.album_id.is_some() && row.album_id == other.album_id,
                    -delta,
                    other.rank(),
                )
            });
        match keeper {
            Some(keeper) => groups.entry(keeper.id).or_default().push(row.id),
            // Sin destino todavía: puede serlo de las siguientes.
            None => {
                groups.entry(row.id).or_default();
            }
        }
    }

    groups
        .into_iter()
        .filter(|(_, members)| !members.is_empty())
        .map(|(keep_track_id, mut merge_track_ids)| {
            merge_track_ids.sort_unstable();
            MergeGroup {
                keep_track_id,
                merge_track_ids,
            }
        })
        .collect()
}

/// S-63: quita de los grupos «misma canción» las filas que la regla de
/// identidad ya usa, para que aplicar todo lo propuesto no se rechace por
/// solapamiento. Un grupo cuya fila destino se pliega en otra, o que se queda
/// sin filas, no se propone hasta que la primera fusión esté hecha.
pub fn without_identity_overlap(
    identity: &[MergeGroup],
    same_song: Vec<MergeGroup>,
) -> Vec<MergeGroup> {
    let folded: BTreeSet<i64> = identity
        .iter()
        .flat_map(|group| group.merge_track_ids.iter().copied())
        .collect();
    let used: BTreeSet<i64> = identity
        .iter()
        .map(|group| group.keep_track_id)
        .chain(folded.iter().copied())
        .collect();
    same_song
        .into_iter()
        .filter_map(|mut group| {
            group.merge_track_ids.retain(|id| !used.contains(id));
            (!folded.contains(&group.keep_track_id) && !group.merge_track_ids.is_empty())
                .then_some(group)
        })
        .collect()
}

/// Parejas candidatas de la regla «misma canción»: dos pistas vivas con ISRC
/// distinto (en forma canónica), un artista primario común y duración dentro
/// de la tolerancia. La puerta decide después.
async fn same_song_pairs(conn: &mut SqliteConnection) -> Result<Vec<(i64, i64)>, sqlx::Error> {
    const CANON: &str = "UPPER(REPLACE(REPLACE(TRIM({}.isrc), '-', ''), ' ', ''))";
    let canon = |alias: &str| CANON.replace("{}", alias);
    let sql = format!(
        "SELECT DISTINCT a.id, b.id \
         FROM tracks a \
         JOIN track_artists ta ON ta.track_id = a.id \
              AND (ta.role IS NULL OR ta.role = 'primary') \
         JOIN track_artists tb ON tb.artist_id = ta.artist_id AND tb.track_id > a.id \
              AND (tb.role IS NULL OR tb.role = 'primary') \
         JOIN tracks b ON b.id = tb.track_id \
         WHERE a.duration_ms > 0 \
           AND b.duration_ms BETWEEN a.duration_ms - ?1 AND a.duration_ms + ?1 \
           AND COALESCE(TRIM(a.isrc), '') <> '' AND COALESCE(TRIM(b.isrc), '') <> '' \
           AND {a_isrc} <> {b_isrc} \
           AND ta.artist_id NOT IN \
               (SELECT id FROM artists WHERE LOWER(TRIM(name)) = 'various artists') \
           AND {a_live} AND {b_live}",
        a_isrc = canon("a"),
        b_isrc = canon("b"),
        a_live = not_merged_sql("a"),
        b_live = not_merged_sql("b"),
    );
    sqlx::query_as(&sql)
        .bind(SAME_SONG_DURATION_TOLERANCE_MS)
        .fetch_all(conn)
        .await
}

/// Grupos de la regla «misma canción en otro lanzamiento» (#814), con la fila
/// que queda primero. Disjuntos entre sí; una fila ya propuesta por
/// [`find_merge_groups`] puede aparecer también aquí, y quien aplica rechaza
/// el solapamiento.
pub async fn find_same_song_groups(
    conn: &mut SqliteConnection,
) -> Result<Vec<MergeGroup>, sqlx::Error> {
    let pairs = same_song_pairs(conn).await?;
    if pairs.is_empty() {
        return Ok(Vec::new());
    }
    let ids = pairs.iter().flat_map(|(a, b)| [*a, *b]).collect();
    let facts = facts(conn, &ids).await?;
    Ok(group_same_song(&pairs, &facts, &kept_apart(conn).await?))
}

fn group_same_song(
    pairs: &[(i64, i64)],
    facts: &HashMap<i64, Facts>,
    apart: &KeptApart,
) -> Vec<MergeGroup> {
    let mut links: BTreeMap<i64, BTreeSet<i64>> = BTreeMap::new();
    for (a, b) in pairs {
        let (Some(first), Some(second)) = (facts.get(a), facts.get(b)) else {
            continue;
        };
        if apart.separates(*a, *b)
            || first.release_rules_keep_apart(second)
            || first.other_position_of_same_album(second)
            || !same_recording_within(
                &first.candidate(),
                &second.candidate(),
                SAME_SONG_DURATION_TOLERANCE_MS,
            )
        {
            continue;
        }
        links.entry(*a).or_default().insert(*b);
        links.entry(*b).or_default().insert(*a);
    }

    let mut rows: Vec<&Facts> = links.keys().filter_map(|id| facts.get(id)).collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row.rank()));

    let mut taken: BTreeSet<i64> = BTreeSet::new();
    let mut groups = Vec::new();
    for row in rows {
        if taken.contains(&row.id) {
            continue;
        }
        let mut members: Vec<i64> = Vec::new();
        for other_id in &links[&row.id] {
            let Some(other) = facts.get(other_id) else {
                continue;
            };
            if taken.contains(other_id)
                || members.iter().any(|member| {
                    other.other_position_of_same_album(&facts[member])
                        || apart.separates(*other_id, *member)
                })
            {
                continue;
            }
            members.push(*other_id);
        }
        if members.is_empty() {
            continue;
        }
        taken.insert(row.id);
        taken.extend(members.iter().copied());
        members.sort_unstable();
        groups.push(MergeGroup {
            keep_track_id: row.id,
            merge_track_ids: members,
        });
    }
    groups.sort_by_key(|group| group.keep_track_id);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Row(Facts);

    impl Row {
        fn new(id: i64, title: &str, duration_ms: i64) -> Self {
            Row(Facts {
                id,
                title: title.to_string(),
                artist: Some("Fixture Band".to_string()),
                duration_ms: Some(duration_ms),
                has_isrc: false,
                explicit: None,
                album_id: None,
                album_title: None,
                album_size: None,
                track_number: None,
                disc_number: Some(1),
                downloaded: false,
                downloadable: false,
                memberships: 1,
            })
        }

        fn isrc(mut self) -> Self {
            self.0.has_isrc = true;
            self
        }

        fn at(mut self, album: i64, number: i64) -> Self {
            self.0.album_id = Some(album);
            self.0.track_number = Some(number);
            self
        }
    }

    fn groups(rows: Vec<Row>) -> Vec<(i64, Vec<i64>)> {
        let facts: HashMap<i64, Facts> = rows.into_iter().map(|row| (row.0.id, row.0)).collect();
        let mut pairs = Vec::new();
        for a in facts.values().filter(|row| !row.has_isrc) {
            pairs.extend(facts.keys().filter(|b| **b != a.id).map(|b| (a.id, *b)));
        }
        group(&pairs, &facts, &KeptApart::default())
            .into_iter()
            .map(|g| (g.keep_track_id, g.merge_track_ids))
            .collect()
    }

    #[test]
    fn same_song_groups_never_reuse_a_row_of_the_identity_rule() {
        let group = |keep_track_id, merge_track_ids: &[i64]| MergeGroup {
            keep_track_id,
            merge_track_ids: merge_track_ids.to_vec(),
        };
        let identity = [group(1, &[2])];
        let trimmed = without_identity_overlap(
            &identity,
            vec![
                group(2, &[5]),
                group(3, &[1, 4]),
                group(1, &[6]),
                group(7, &[2]),
            ],
        );
        assert_eq!(trimmed, vec![group(3, &[4]), group(1, &[6])]);
    }

    #[test]
    fn the_row_with_isrc_stays() {
        assert_eq!(
            groups(vec![
                Row::new(1, "Paper Boats", 200_000),
                Row::new(2, "Paper Boats", 201_000).isrc(),
            ]),
            vec![(2, vec![1])]
        );
    }

    #[test]
    fn another_take_or_length_is_not_the_same_recording() {
        assert_eq!(
            groups(vec![
                Row::new(1, "Paper Boats", 200_000),
                Row::new(2, "Paper Boats (Live)", 200_000).isrc(),
                Row::new(3, "Paper Boats", 207_000).isrc(),
            ]),
            Vec::new()
        );
    }

    #[test]
    fn a_row_without_isrc_never_bridges_two_isrcs() {
        assert_eq!(
            groups(vec![
                Row::new(1, "Paper Boats", 200_000).at(7, 3),
                Row::new(2, "Paper Boats", 200_000).isrc().at(8, 1),
                Row::new(3, "Paper Boats", 200_500).isrc().at(7, 3),
            ]),
            vec![(3, vec![1])],
            "gana la del mismo álbum y la otra queda aparte"
        );
    }

    #[test]
    fn two_positions_of_one_album_are_two_tracks() {
        assert_eq!(
            groups(vec![
                Row::new(1, "Interlude", 60_000).at(7, 3),
                Row::new(2, "Interlude", 60_000).at(7, 9),
            ]),
            Vec::new()
        );
        // Tampoco juntas en un tercer lanzamiento.
        assert_eq!(
            groups(vec![
                Row::new(1, "Interlude", 60_000).at(7, 3),
                Row::new(2, "Interlude", 60_000).at(7, 9),
                Row::new(3, "Interlude", 60_000).isrc().at(8, 1),
            ]),
            vec![(3, vec![1])]
        );
    }

    fn on(mut row: Row, album: i64, title: &str, size: i64) -> Row {
        row.0.album_id = Some(album);
        row.0.album_title = Some(title.to_string());
        row.0.album_size = Some(size);
        row
    }

    #[test]
    fn user_rules_keep_single_live_and_clean_apart() {
        // Sencillo y álbum guardados los dos: se quedan las dos filas.
        assert_eq!(
            groups(vec![
                on(Row::new(1, "Paper Boats", 200_000), 7, "Paper Boats", 1),
                on(
                    Row::new(2, "Paper Boats", 200_000).isrc(),
                    8,
                    "Harbour Lights",
                    11
                ),
            ]),
            Vec::new()
        );
        // Sin guardar el sencillo, sí se pliega.
        let mut unsaved = on(Row::new(1, "Paper Boats", 200_000), 7, "Paper Boats", 1);
        unsaved.0.memberships = 0;
        assert_eq!(
            groups(vec![
                unsaved,
                on(
                    Row::new(2, "Paper Boats", 200_000).isrc(),
                    8,
                    "Harbour Lights",
                    11
                )
            ]),
            vec![(2, vec![1])]
        );
        // Directo frente a estudio.
        assert_eq!(
            groups(vec![
                on(
                    Row::new(1, "Paper Boats", 200_000),
                    7,
                    "Live at the Harbour",
                    14
                ),
                on(
                    Row::new(2, "Paper Boats", 200_000).isrc(),
                    8,
                    "Harbour Lights",
                    11
                ),
            ]),
            Vec::new()
        );
        // Explícita frente a limpia.
        let mut clean = Row::new(1, "Paper Boats", 200_000);
        clean.0.explicit = Some(0);
        let mut explicit = Row::new(2, "Paper Boats", 200_000).isrc();
        explicit.0.explicit = Some(1);
        assert_eq!(groups(vec![clean, explicit]), Vec::new());
    }

    #[test]
    fn rows_without_isrc_group_around_the_best_one() {
        let mut downloaded = Row::new(3, "Paper Boats", 200_000);
        downloaded.0.downloaded = true;
        assert_eq!(
            groups(vec![
                Row::new(1, "Paper Boats", 200_000),
                Row::new(2, "Paper Boats", 200_000),
                downloaded,
            ]),
            vec![(3, vec![1, 2])]
        );
    }

    fn same_song(rows: Vec<Row>) -> Vec<(i64, Vec<i64>)> {
        let facts: HashMap<i64, Facts> = rows.into_iter().map(|row| (row.0.id, row.0)).collect();
        let ids: Vec<i64> = facts.keys().copied().collect();
        let mut pairs = Vec::new();
        for a in &ids {
            pairs.extend(ids.iter().filter(|b| *b > a).map(|b| (*a, *b)));
        }
        group_same_song(&pairs, &facts, &KeptApart::default())
            .into_iter()
            .map(|g| (g.keep_track_id, g.merge_track_ids))
            .collect()
    }

    #[test]
    fn one_song_on_two_releases_with_different_isrc_is_proposed() {
        assert_eq!(
            same_song(vec![
                Row::new(1, "Perfect", 263_000).isrc().at(7, 3),
                Row::new(2, "Perfect", 263_900).isrc().at(8, 4),
            ]),
            vec![(1, vec![2])]
        );
    }

    #[test]
    fn live_remix_acoustic_and_length_split_same_song_rows() {
        for other in [
            Row::new(2, "Perfect (Live)", 263_000).isrc(),
            Row::new(2, "Perfect - Remix", 263_000).isrc(),
            Row::new(2, "Perfect (Acoustic)", 263_000).isrc(),
            Row::new(2, "Perfect", 266_500).isrc(),
        ] {
            assert_eq!(
                same_song(vec![Row::new(1, "Perfect", 263_000).isrc(), other]),
                Vec::new()
            );
        }
    }

    #[test]
    fn explicit_and_clean_cuts_are_not_proposed_together() {
        let mut clean = Row::new(2, "Perfect", 263_000).isrc();
        clean.0.explicit = Some(0);
        let mut explicit = Row::new(1, "Perfect", 263_000).isrc();
        explicit.0.explicit = Some(1);
        assert_eq!(same_song(vec![explicit, clean]), Vec::new());
    }

    #[test]
    fn two_positions_of_one_album_are_never_the_same_song_group() {
        assert_eq!(
            same_song(vec![
                Row::new(1, "Interlude", 60_000).isrc().at(7, 3),
                Row::new(2, "Interlude", 60_000).isrc().at(7, 9),
            ]),
            Vec::new()
        );
    }

    #[test]
    fn same_song_groups_are_stars_not_chains() {
        // 1≈2 y 2≈3 pasan la puerta, 1≈3 no (1,9 s de más): no se encadenan.
        let groups = same_song(vec![
            Row::new(1, "Perfect", 262_000).isrc(),
            Row::new(2, "Perfect", 263_500).isrc(),
            Row::new(3, "Perfect", 265_000).isrc(),
        ]);
        let folded: usize = groups.iter().map(|(_, members)| members.len()).sum();
        assert_eq!(folded, 1, "{groups:?}");
    }

    async fn seeded_pool() -> sqlx::SqlitePool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        pool
    }

    #[tokio::test]
    async fn blocked_pairs_returns_empty_when_all_tracks_have_isrc() {
        let pool = seeded_pool().await;
        sqlx::raw_sql(
            "INSERT INTO artists (id, name) VALUES (1, 'Fixture Band'); \
             INSERT INTO tracks (id, title, duration_ms, isrc) VALUES \
               (1, 'Paper Boats', 200000, 'USRC10000001'), \
               (2, 'Paper Boats', 200500, 'USRC10000002'); \
             INSERT INTO track_artists (track_id, artist_id, role) VALUES \
               (1, 1, 'primary'), (2, 1, 'primary');",
        )
        .execute(&pool)
        .await
        .unwrap();

        let mut conn = pool.acquire().await.unwrap();
        assert!(blocked_pairs(&mut conn).await.unwrap().is_empty());
        assert!(find_merge_groups(&mut conn).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn find_merge_groups_handles_qualifiers_positions_shared_artists_and_punctuation_titles()
    {
        let pool = seeded_pool().await;
        sqlx::raw_sql(
            "INSERT INTO artists (id, name) VALUES \
               (1, 'Fixture Band'), \
               (2, 'Other Band'); \
             INSERT INTO albums (id, title, total_tracks) VALUES \
               (10, 'Harbour Lights', 10), \
               (11, 'Harbour Lights (2020 Remaster)', 10); \
             INSERT INTO tracks (id, title, album_id, track_number, disc_number, duration_ms, isrc) VALUES \
               (1, 'Paper Boats', 10, 1, 1, 200000, NULL), \
               (2, 'Paper Boats (2020 Remastered)', 11, 1, 1, 201500, 'USRC10000001'), \
               (3, 'Paper Boats', 10, 2, 1, 200000, NULL), \
               (4, 'Paper Boats', 10, 1, 1, 200000, NULL), \
               (5, '!!!', 10, 3, 1, 120000, NULL), \
               (6, '???', 11, 3, 1, 120000, 'USRC10000002'); \
             INSERT INTO track_artists (track_id, artist_id, role) VALUES \
               (1, 1, 'primary'), \
               (2, 1, 'primary'), \
               (3, 1, 'primary'), \
               (4, 2, 'primary'), \
               (5, 1, 'primary'), \
               (6, 1, 'primary');",
        )
        .execute(&pool)
        .await
        .unwrap();

        let mut conn = pool.acquire().await.unwrap();
        // Track 4 has a different artist (Other Band), so it is never paired with 1/2/3.
        // Tracks 5 and 6 have empty comparable_title and are skipped.
        // Tracks 1 and 3 are distinct positions on album 10, so only one can merge into 2.
        let pairs = blocked_pairs(&mut conn).await.unwrap();
        assert!(
            !pairs.iter().any(|(a, b)| *a == 4 || *b == 4),
            "non-shared artist track should not appear in blocked_pairs: {pairs:?}"
        );
        assert!(
            !pairs
                .iter()
                .any(|(a, b)| *a == 5 || *b == 5 || *a == 6 || *b == 6),
            "punctuation-only titles should be skipped: {pairs:?}"
        );

        let groups = find_merge_groups(&mut conn).await.unwrap();
        assert_eq!(
            groups,
            vec![MergeGroup {
                keep_track_id: 2,
                merge_track_ids: vec![1],
            }]
        );
    }
}

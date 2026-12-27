//! Álbumes y artistas repetidos en la biblioteca (#815, #816).
//!
//! Hermano de `services::identity_duplicates` (pistas, #779/#814): una
//! detección que solo lee y devuelve grupos con su evidencia (la vista
//! previa), y una fusión transaccional que, antes de escribir, vuelve a
//! detectar dentro de la transacción y rechaza lo que ya no es lo que el
//! usuario vio.
//!
//! **Álbumes.** Mismo UPC (sin ceros a la izquierda: el relleno cambia según el
//! proveedor), o mismo título comparable (sin «Deluxe», «Remastered»,
//! «[Explicit]», «- EP» ni año) y mismo artista principal con el mismo número
//! de pistas. «Live» y cualquier otro calificador siguen en el título: otra
//! edición. Un UPC distinto, un id de proveedor en conflicto o una
//! compilación (Various Artists) nunca se proponen por título.
//!
//! Las importaciones parciales (#890) no declaran total de pistas y cada
//! servicio trajo un trozo distinto: se proponen aparte si el título es el
//! mismo letra por letra y ninguna posición (disco, número) se contradice.
//!
//! **Artistas.** Nombres que solo difieren en mayúsculas, puntos, espacios,
//! guiones, tildes, un «The» inicial o «&»/«and». Eso por sí solo NO basta: `Air` y `A.I.R.` tienen la misma clave y
//! son artistas distintos. Hace falta evidencia: un id externo compartido,
//! una pista en la que figuran los dos, una grabación o un álbum del mismo
//! título en ambos. Un id externo distinto (Spotify, Tidal, Qobuz, MBID) lo
//! impide siempre.
//!
//! **La fusión no borra nada que el usuario haya marcado.** El favorito, las
//! pertenencias de cuenta, los créditos, los enlaces de álbum y los ids de
//! proveedor de la fila que desaparece pasan a la que queda; lo único que se
//! retira son filas que ya estaban repetidas en el destino. La decisión local
//! de corazón del álbum (0163) también pasa a la que queda. Las pistas no se
//! tocan (solo su `album_id` / crédito): la fusión de pistas es de
//! `services::track_duplicates`.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqliteConnection, SqlitePool};
use unicode_normalization::UnicodeNormalization;

use crate::services::track_duplicates::not_merged_sql;

// ---------------------------------------------------------------------------
// Normalización
// ---------------------------------------------------------------------------

/// Clave de nombre de artista: solo letras y dígitos, en minúsculas, sin
/// tildes latinas, sin «The» inicial y con «&» (o `\u0026` sin decodificar)
/// igual a «and» (#890). Coincidir en la clave no basta para fusionar.
pub fn artist_name_key(name: &str) -> String {
    let spelled = name.replace("\\u0026", "&").replace('&', " and ");
    // Solo se quitan los diacríticos de una base latina: en cirílico o kana
    // la marca cambia la letra.
    let mut latin_base = false;
    let mut folded = String::with_capacity(spelled.len());
    for c in spelled.nfd() {
        if ('\u{0300}'..='\u{036f}').contains(&c) {
            if latin_base {
                continue;
            }
        } else {
            latin_base = c.is_ascii_alphabetic();
        }
        folded.push(c);
    }
    let lower = folded.to_lowercase();
    let trimmed = lower.trim();
    let bare = trimmed
        .strip_prefix("the ")
        .filter(|rest| rest.chars().any(char::is_alphanumeric))
        .unwrap_or(trimmed);
    bare.nfc().filter(|c| c.is_alphanumeric()).collect()
}

/// Calificadores de edición que no cambian de qué lanzamiento se habla.
const NEUTRAL_EDITION_WORDS: &[&str] = &[
    "deluxe",
    "edition",
    "remaster",
    "remastered",
    "explicit",
    "expanded",
    "version",
    "ep",
    "single",
    "standard",
    "special",
    "bonus",
    "track",
    "tracks",
    "original",
];

fn title_words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace('&', " and ")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// Calificadores que, además, no separan ediciones de un mismo disco en el
/// álbum completo bajo pedido. La fusión de duplicados no los usa.
const RELEASE_EDITION_WORDS: &[&str] = &[
    "super",
    "anniversary",
    "collector",
    "collectors",
    "complete",
    "extended",
    "clean",
];

fn is_ordinal(word: &str) -> bool {
    ["st", "nd", "rd", "th"].iter().any(|suffix| {
        word.strip_suffix(suffix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn is_neutral_segment(words: &[String], release: bool) -> bool {
    !words.is_empty()
        && words.iter().all(|word| {
            NEUTRAL_EDITION_WORDS.contains(&word.as_str())
                || (release && (RELEASE_EDITION_WORDS.contains(&word.as_str()) || is_ordinal(word)))
                || (word.len() == 4
                    && word
                        .parse::<u16>()
                        .is_ok_and(|year| (1900..2100).contains(&year)))
        })
}

/// Título de álbum reducido a lo que nombra el lanzamiento: sin calificadores
/// neutros (`(Deluxe Edition)`, `[Explicit]`, `- EP`, `(Remastered 2011)`), sin
/// puntuación ni mayúsculas. «Live» y compañía se conservan.
pub fn album_title_key(title: &str) -> String {
    title_key(title, false)
}

/// Como [`album_title_key`], y además agrupa «Super Deluxe», «20th
/// Anniversary», «Collector's», «Complete», «Extended» y «Clean». Cualquier
/// otro paréntesis («Blue Album», «Live») sigue nombrando otro disco.
pub fn release_title_key(title: &str) -> String {
    title_key(&title.replace(['\'', '’'], ""), true)
}

fn title_key(title: &str, release: bool) -> String {
    // Los calificadores llegan como «(…)», «[…]» o « - …».
    let spaced = title.replace(" - ", " ( ");
    let mut segments: Vec<String> = Vec::new();
    let mut current = String::new();
    for c in spaced.chars() {
        if matches!(c, '(' | ')' | '[' | ']') {
            segments.push(std::mem::take(&mut current));
        } else {
            current.push(c);
        }
    }
    segments.push(current);

    let key = segments
        .iter()
        .enumerate()
        .filter_map(|(index, segment)| {
            let words = title_words(segment);
            if index == 0 && words.is_empty() && !segment.trim().is_empty() {
                // Un título de solo símbolos («÷») se compara tal cual.
                return Some(segment.trim().to_lowercase());
            }
            if words.is_empty() || (index > 0 && is_neutral_segment(&words, release)) {
                None
            } else {
                Some(words.join(" "))
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if key.is_empty() {
        // Un título de solo símbolos («÷») se compara tal cual.
        title.trim().to_lowercase()
    } else {
        key
    }
}

// ---------------------------------------------------------------------------
// Tipos de la vista previa
// ---------------------------------------------------------------------------

/// Grupo detectado: `merge_ids` se pliegan en `keep_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DedupGroupIds {
    pub keep_id: i64,
    pub merge_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumRef {
    pub id: i64,
    pub title: String,
    pub artist: Option<String>,
    pub upc: Option<String>,
    pub release_year: Option<i64>,
    /// Pistas propias y enlazadas por una fusión.
    pub track_count: i64,
    pub declared_tracks: Option<i64>,
    pub is_favorite: bool,
    pub is_stub: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumGroupView {
    /// `upc`, `title_artist_tracks` o `title_artist_partial`.
    pub basis: String,
    pub keep: AlbumRef,
    pub merge: Vec<AlbumRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistRef {
    pub id: i64,
    pub name: String,
    pub track_count: i64,
    pub album_count: i64,
    pub is_favorite: bool,
    pub has_external_id: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistGroupView {
    pub keep: ArtistRef,
    pub merge: Vec<ArtistRef>,
    /// Por qué se cree que son la misma persona (en inglés, para la UI).
    pub evidence: Vec<String>,
}

/// Lo que se fusionaría. No escribe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryDedupPreview {
    pub albums: Vec<AlbumGroupView>,
    pub artists: Vec<ArtistGroupView>,
    /// Álbumes sin ninguna pista ni enlace que no son favoritos: no se
    /// cuentan ni se listan; se informan para que no parezcan perdidos.
    pub hidden_empty_albums: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryDedupApplied {
    pub albums_merged: usize,
    pub artists_merged: usize,
}

/// Error de la fusión. `Stale` es la vista previa caducada: la UI recarga.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DedupError {
    Stale,
    Database(String),
}

impl std::fmt::Display for DedupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stale => f.write_str(
                "the proposed merges changed since the preview; reload and review them again",
            ),
            Self::Database(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for DedupError {}

fn db_error(context: &'static str) -> impl FnOnce(sqlx::Error) -> DedupError {
    move |e| DedupError::Database(format!("{context}: {e}"))
}

// ---------------------------------------------------------------------------
// Álbumes: detección
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, FromRow)]
struct AlbumFacts {
    id: i64,
    title: String,
    upc: Option<String>,
    declared: Option<i64>,
    release_year: Option<i64>,
    is_favorite: bool,
    is_stub: bool,
    is_compilation: bool,
    spotify_id: Option<String>,
    tidal_id: Option<String>,
    qobuz_id: Option<String>,
    musicbrainz_id: Option<String>,
    track_count: i64,
    artist: Option<String>,
}

fn differs(a: &Option<String>, b: &Option<String>) -> bool {
    matches!((a, b), (Some(x), Some(y)) if x != y)
}

impl AlbumFacts {
    /// Número de pistas del lanzamiento: el declarado, o el que tiene.
    fn tracks(&self) -> Option<i64> {
        self.declared
            .filter(|n| *n > 0)
            .or(Some(self.track_count).filter(|n| *n > 0))
    }

    fn provider_ids(&self) -> usize {
        [
            &self.spotify_id,
            &self.tidal_id,
            &self.qobuz_id,
            &self.musicbrainz_id,
        ]
        .iter()
        .filter(|id| id.is_some())
        .count()
    }

    fn sizes_declared(&self, other: &AlbumFacts) -> bool {
        self.declared.is_some_and(|n| n > 0) && other.declared.is_some_and(|n| n > 0)
    }

    fn years_fit(&self, other: &AlbumFacts) -> bool {
        !matches!((self.release_year, other.release_year), (Some(a), Some(b)) if a != b)
    }

    /// Cuanto mayor, mejor para ser el álbum que queda.
    fn rank(&self) -> (i64, bool, usize, bool, Reverse<i64>) {
        (
            self.track_count,
            self.is_favorite,
            self.provider_ids(),
            self.upc.is_some(),
            Reverse(self.id),
        )
    }

    /// Un id de proveedor distinto en la misma columna: otro lanzamiento.
    fn ids_conflict(&self, other: &AlbumFacts) -> bool {
        differs(&self.spotify_id, &other.spotify_id)
            || differs(&self.tidal_id, &other.tidal_id)
            || differs(&self.qobuz_id, &other.qobuz_id)
            || differs(&self.musicbrainz_id, &other.musicbrainz_id)
    }

    fn is_various(&self) -> bool {
        self.is_compilation
            || self
                .artist
                .as_deref()
                .is_some_and(|name| artist_name_key(name) == "variousartists")
    }

    /// ¿Mismo lanzamiento que `keeper` por título, artista y tamaño? El
    /// llamador ya garantiza título comparable y artista iguales.
    fn same_release_as(&self, keeper: &AlbumFacts) -> bool {
        if differs(&self.upc, &keeper.upc) || self.ids_conflict(keeper) {
            return false;
        }
        match (self.tracks(), keeper.tracks()) {
            // Sin total declarado de algún lado, contar lo mismo no basta: un
            // año distinto es otra edición (las posiciones se miran aparte).
            (Some(a), Some(b)) => a == b && (self.sizes_declared(keeper) || self.years_fit(keeper)),
            // Sin tamaño de un lado (un favorito importado sin pistas): vale
            // el mismo año o el mismo título escrito igual.
            _ => {
                let same_year = matches!(
                    (self.release_year, keeper.release_year),
                    (Some(a), Some(b)) if a == b
                );
                let same_literal_title =
                    self.title.trim().to_lowercase() == keeper.title.trim().to_lowercase();
                same_year || same_literal_title
            }
        }
    }
}

/// Posiciones conocidas de un álbum: (disco, número) → título comparable.
type Positions = BTreeMap<(i64, i64), String>;

/// ¿Las dos mitades caben en un mismo lanzamiento? Ninguna posición con dos
/// títulos y ningún título en dos posiciones.
fn positions_fit(a: &Positions, b: &Positions) -> bool {
    b.iter().all(|(position, title)| match a.get(position) {
        Some(other) => other == title,
        None => !a.values().any(|other| other == title),
    })
}

/// Sin total declarado, «los dos tienen N pistas» no dice nada: además de no
/// contradecirse tienen que compartir alguna posición (o no traer ninguna).
fn same_copy(a: &Positions, b: &Positions) -> bool {
    a.is_empty()
        || b.is_empty()
        || (positions_fit(a, b)
            && b.iter()
                .any(|(position, title)| a.get(position) == Some(title)))
}

impl AlbumFacts {
    /// ¿Otra importación parcial del lanzamiento de `keeper`? El llamador ya
    /// garantiza el mismo título literal y el mismo artista.
    fn partial_of(&self, keeper: &AlbumFacts) -> bool {
        if differs(&self.upc, &keeper.upc) || self.ids_conflict(keeper) {
            return false;
        }
        if self.track_count == 0 || keeper.track_count == 0 {
            return false;
        }
        if !self.years_fit(keeper) {
            return false;
        }
        let declared = |row: &AlbumFacts| row.declared.filter(|n| *n > 0);
        match (declared(self), declared(keeper)) {
            (Some(a), Some(b)) => a == b,
            (Some(total), None) => keeper.track_count <= total,
            (None, Some(total)) => self.track_count <= total,
            (None, None) => true,
        }
    }
}

/// Grupo crudo: el que queda, los que se pliegan y la base.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RawAlbumGroup {
    keep: i64,
    merge: Vec<i64>,
    basis: &'static str,
}

fn group_albums(rows: &[AlbumFacts], positions: &HashMap<i64, Positions>) -> Vec<RawAlbumGroup> {
    let mut ordered: Vec<&AlbumFacts> = rows.iter().collect();
    ordered.sort_by_key(|row| Reverse(row.rank()));

    let mut taken: BTreeSet<i64> = BTreeSet::new();
    let mut groups = Vec::new();

    // 1. Mismo UPC: el código identifica el lanzamiento.
    let mut by_upc: BTreeMap<&str, Vec<&AlbumFacts>> = BTreeMap::new();
    for row in ordered.iter().copied() {
        if let Some(upc) = row.upc.as_deref() {
            by_upc.entry(upc).or_default().push(row);
        }
    }
    for members in by_upc.values().filter(|members| members.len() > 1) {
        let keeper = members[0];
        let mut merge: Vec<&AlbumFacts> = Vec::new();
        for &other in &members[1..] {
            if !other.ids_conflict(keeper) && merge.iter().all(|m| !m.ids_conflict(other)) {
                merge.push(other);
            }
        }
        if merge.is_empty() {
            continue;
        }
        taken.insert(keeper.id);
        taken.extend(merge.iter().map(|row| row.id));
        groups.push(RawAlbumGroup {
            keep: keeper.id,
            merge: merge.iter().map(|row| row.id).collect(),
            basis: "upc",
        });
    }

    // 2. Título comparable + artista principal + tamaño.
    let mut buckets: BTreeMap<(String, String), Vec<&AlbumFacts>> = BTreeMap::new();
    for row in ordered.iter().copied() {
        if taken.contains(&row.id) || row.is_various() {
            continue;
        }
        let Some(artist) = row.artist.as_deref().map(artist_name_key) else {
            continue;
        };
        if artist.is_empty() {
            continue;
        }
        buckets
            .entry((album_title_key(&row.title), artist))
            .or_default()
            .push(row);
    }
    let none = Positions::new();
    for mut remaining in buckets.into_values().filter(|b| b.len() > 1) {
        while remaining.len() > 1 {
            let keeper = remaining.remove(0);
            let mut union = positions.get(&keeper.id).unwrap_or(&none).clone();
            let mut merge: Vec<&AlbumFacts> = Vec::new();
            let mut rest: Vec<&AlbumFacts> = Vec::new();
            for other in remaining {
                let theirs = positions.get(&other.id).unwrap_or(&none);
                if other.same_release_as(keeper)
                    && merge.iter().all(|m| !m.ids_conflict(other))
                    && (other.sizes_declared(keeper) || same_copy(&union, theirs))
                {
                    union.extend(theirs.clone());
                    merge.push(other);
                } else {
                    rest.push(other);
                }
            }
            if !merge.is_empty() {
                taken.insert(keeper.id);
                taken.extend(merge.iter().map(|row| row.id));
                groups.push(RawAlbumGroup {
                    keep: keeper.id,
                    merge: merge.iter().map(|row| row.id).collect(),
                    basis: "title_artist_tracks",
                });
            }
            remaining = rest;
        }
    }

    // 3. Importaciones parciales: mismo título escrito igual y mismo artista.
    let mut halves: BTreeMap<(String, String), Vec<&AlbumFacts>> = BTreeMap::new();
    for row in ordered.iter().copied() {
        if taken.contains(&row.id) || row.is_various() {
            continue;
        }
        let artist = row
            .artist
            .as_deref()
            .map(artist_name_key)
            .unwrap_or_default();
        if artist.is_empty() {
            continue;
        }
        halves
            .entry((row.title.trim().to_lowercase(), artist))
            .or_default()
            .push(row);
    }
    for mut remaining in halves.into_values().filter(|b| b.len() > 1) {
        while remaining.len() > 1 {
            let keeper = remaining.remove(0);
            let mut union = positions.get(&keeper.id).unwrap_or(&none).clone();
            let mut merge: Vec<&AlbumFacts> = Vec::new();
            let mut rest: Vec<&AlbumFacts> = Vec::new();
            for other in remaining {
                let theirs = positions.get(&other.id).unwrap_or(&none);
                if other.partial_of(keeper)
                    && merge
                        .iter()
                        .all(|m| !m.ids_conflict(other) && !differs(&m.upc, &other.upc))
                    && positions_fit(&union, theirs)
                {
                    union.extend(theirs.clone());
                    merge.push(other);
                } else {
                    rest.push(other);
                }
            }
            if !merge.is_empty() {
                groups.push(RawAlbumGroup {
                    keep: keeper.id,
                    merge: merge.iter().map(|row| row.id).collect(),
                    basis: "title_artist_partial",
                });
            }
            remaining = rest;
        }
    }

    for group in &mut groups {
        group.merge.sort_unstable();
    }
    groups.sort_by_key(|group| group.keep);
    groups
}

/// Todos los álbumes, o solo los de un UPC ya normalizado (`upc_key`).
async fn album_facts(
    conn: &mut SqliteConnection,
    upc_key: Option<&str>,
) -> Result<Vec<AlbumFacts>, sqlx::Error> {
    let sql = format!(
        "SELECT al.id, al.title, \
                NULLIF(LTRIM(TRIM(al.upc), '0'), '') AS upc, \
                NULLIF(al.declared_total_tracks, 0) AS declared, \
                NULLIF(CAST(SUBSTR(al.release_date, 1, 4) AS INTEGER), 0) AS release_year, \
                al.is_favorite, al.is_stub, al.is_compilation, \
                al.spotify_id, al.tidal_id, al.qobuz_id, al.musicbrainz_id, \
                (SELECT COUNT(*) FROM tracks t WHERE t.album_id = al.id AND {live}) \
                  + (SELECT COUNT(*) FROM track_album_links l WHERE l.album_id = al.id) \
                  AS track_count, \
                (SELECT ar.name FROM album_artists aa JOIN artists ar ON ar.id = aa.artist_id \
                  WHERE aa.album_id = al.id \
                  ORDER BY aa.is_primary DESC, aa.artist_id LIMIT 1) AS artist \
         FROM albums al \
         WHERE ?1 IS NULL OR LTRIM(TRIM(al.upc), '0') = ?1",
        live = not_merged_sql("t"),
    );
    sqlx::query_as(&sql).bind(upc_key).fetch_all(conn).await
}

async fn album_positions(
    conn: &mut SqliteConnection,
) -> Result<HashMap<i64, Positions>, sqlx::Error> {
    let sql = format!(
        "SELECT t.album_id, COALESCE(t.disc_number, 1), t.track_number, t.title \
           FROM tracks t WHERE t.album_id IS NOT NULL AND t.track_number > 0 AND {live} \
         UNION ALL \
         SELECT l.album_id, COALESCE(l.disc_number, 1), l.track_number, t.title \
           FROM track_album_links l JOIN tracks t ON t.id = l.track_id \
          WHERE l.track_number > 0",
        live = not_merged_sql("t"),
    );
    let rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(&sql).fetch_all(conn).await?;
    let mut positions: HashMap<i64, Positions> = HashMap::new();
    for (album, disc, number, title) in rows {
        positions
            .entry(album)
            .or_default()
            .insert((disc, number), album_title_key(&title));
    }
    Ok(positions)
}

async fn find_album_groups(
    conn: &mut SqliteConnection,
) -> Result<(Vec<RawAlbumGroup>, Vec<AlbumFacts>), sqlx::Error> {
    let facts = album_facts(&mut *conn, None).await?;
    let positions = album_positions(conn).await?;
    let groups = group_albums(&facts, &positions);
    Ok((groups, facts))
}

impl From<&AlbumFacts> for AlbumRef {
    fn from(row: &AlbumFacts) -> Self {
        AlbumRef {
            id: row.id,
            title: row.title.clone(),
            artist: row.artist.clone(),
            upc: row.upc.clone(),
            release_year: row.release_year,
            track_count: row.track_count,
            declared_tracks: row.declared,
            is_favorite: row.is_favorite,
            is_stub: row.is_stub,
        }
    }
}

// ---------------------------------------------------------------------------
// Álbumes vacíos con UPC (ADR-0027 §6)
// ---------------------------------------------------------------------------

/// Qué se puede hacer con un álbum vacío que tiene UPC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpcTwinClass {
    /// Un solo álbum con pistas y el mismo UPC, sin ids en conflicto.
    Linkable,
    /// Varios álbumes con pistas y ese UPC, o ids de proveedor en conflicto.
    Ambiguous,
    /// Ningún álbum con pistas tiene ese UPC.
    NoTwin,
}

impl UpcTwinClass {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Linkable => "linkable",
            Self::Ambiguous => "ambiguous",
            Self::NoTwin => "no_twin",
        }
    }
}

/// Álbum sin pistas por ningún camino y con UPC, con sus gemelos con pistas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EmptyUpcCandidate {
    pub album: AlbumRef,
    /// UPC sin ceros a la izquierda (tal cual si es todo ceros).
    pub upc_key: String,
    pub class: UpcTwinClass,
    pub twins: Vec<AlbumRef>,
}

fn classify(album: &AlbumFacts, twins: &[&AlbumFacts]) -> UpcTwinClass {
    match twins {
        [] => UpcTwinClass::NoTwin,
        [twin] if !album.ids_conflict(twin) => UpcTwinClass::Linkable,
        _ => UpcTwinClass::Ambiguous,
    }
}

/// Todos los álbumes vacíos con UPC, o solo `only`. No escribe.
pub(crate) async fn empty_upc_candidates(
    conn: &mut SqliteConnection,
    only: Option<i64>,
) -> Result<Vec<EmptyUpcCandidate>, sqlx::Error> {
    let empty: Vec<(i64, String)> = sqlx::query_as(
        "SELECT a.id, TRIM(a.upc) FROM albums a \
         WHERE (?1 IS NULL OR a.id = ?1) AND TRIM(COALESCE(a.upc, '')) <> '' \
           AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id) \
           AND NOT EXISTS (SELECT 1 FROM track_album_links l WHERE l.album_id = a.id)",
    )
    .bind(only)
    .fetch_all(&mut *conn)
    .await?;
    let Some((_, first_upc)) = empty.first() else {
        return Ok(Vec::new());
    };
    // Con un solo álbum basta leer los de su UPC.
    let filter = only
        .map(|_| first_upc.trim_start_matches('0').to_string())
        .filter(|key| !key.is_empty());
    let facts = album_facts(conn, filter.as_deref()).await?;
    let mut by_id: HashMap<i64, &AlbumFacts> = HashMap::new();
    let mut populated: HashMap<&str, Vec<&AlbumFacts>> = HashMap::new();
    for row in &facts {
        by_id.insert(row.id, row);
        if let (Some(upc), true) = (row.upc.as_deref(), row.track_count > 0) {
            populated.entry(upc).or_default().push(row);
        }
    }
    Ok(empty
        .into_iter()
        .filter_map(|(id, upc)| {
            let row = *by_id.get(&id)?;
            let twins = row
                .upc
                .as_deref()
                .and_then(|key| populated.get(key))
                .map(Vec::as_slice)
                .unwrap_or_default();
            let mut album = AlbumRef::from(row);
            album.upc = Some(upc.clone());
            Some(EmptyUpcCandidate {
                album,
                upc_key: row.upc.clone().unwrap_or(upc),
                class: classify(row, twins),
                twins: twins.iter().map(|twin| AlbumRef::from(*twin)).collect(),
            })
        })
        .collect())
}

/// Liga un álbum vacío a su único gemelo seguro, con la fusión de siempre.
/// Vuelve a clasificar dentro de la transacción; `Stale` si ya no es lo mismo.
/// El llamador hace antes la copia verificada de la base.
pub(crate) async fn link_empty_upc_album(
    pool: &SqlitePool,
    album_id: i64,
    twin_id: i64,
) -> Result<(), DedupError> {
    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(db_error("empty album link transaction failed"))?;
    let candidate = empty_upc_candidates(&mut tx, Some(album_id))
        .await
        .map_err(db_error("empty album lookup failed"))?
        .pop();
    let still_safe = candidate.is_some_and(|c| {
        c.class == UpcTwinClass::Linkable && c.twins.first().is_some_and(|t| t.id == twin_id)
    });
    if !still_safe {
        return Err(DedupError::Stale);
    }
    merge_album(&mut tx, album_id, twin_id).await?;
    tx.commit()
        .await
        .map_err(db_error("empty album link commit failed"))
}

/// Liga un álbum vacío al gemelo por título y artista que eligió la pasada de
/// stubs, con la fusión de siempre. `Stale` si ya no está vacío. El llamador
/// hace antes la copia verificada de la base.
pub(crate) async fn link_empty_album(
    pool: &SqlitePool,
    album_id: i64,
    twin_id: i64,
) -> Result<(), DedupError> {
    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(db_error("empty album link transaction failed"))?;
    let still_empty: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM albums a WHERE a.id = ?1 \
           AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = a.id) \
           AND NOT EXISTS (SELECT 1 FROM track_album_links l WHERE l.album_id = a.id))",
    )
    .bind(album_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error("empty album lookup failed"))?;
    if !still_empty {
        return Err(DedupError::Stale);
    }
    merge_album(&mut tx, album_id, twin_id).await?;
    tx.commit()
        .await
        .map_err(db_error("empty album link commit failed"))
}

// ---------------------------------------------------------------------------
// Artistas: detección
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, FromRow)]
struct ArtistFacts {
    id: i64,
    name: String,
    spotify_id: Option<String>,
    tidal_id: Option<String>,
    qobuz_id: Option<String>,
    musicbrainz_id: Option<String>,
    is_favorite: bool,
}

impl ArtistFacts {
    fn external_ids(&self) -> usize {
        [
            &self.spotify_id,
            &self.tidal_id,
            &self.qobuz_id,
            &self.musicbrainz_id,
        ]
        .iter()
        .filter(|id| id.is_some())
        .count()
    }

    fn ids_conflict(&self, other: &ArtistFacts) -> bool {
        differs(&self.spotify_id, &other.spotify_id)
            || differs(&self.tidal_id, &other.tidal_id)
            || differs(&self.qobuz_id, &other.qobuz_id)
            || differs(&self.musicbrainz_id, &other.musicbrainz_id)
    }

    fn shares_id_with(&self, other: &ArtistFacts) -> bool {
        let same =
            |a: &Option<String>, b: &Option<String>| matches!((a, b), (Some(x), Some(y)) if x == y);
        same(&self.spotify_id, &other.spotify_id)
            || same(&self.tidal_id, &other.tidal_id)
            || same(&self.qobuz_id, &other.qobuz_id)
            || same(&self.musicbrainz_id, &other.musicbrainz_id)
    }
}

/// Grupo de artistas con la evidencia de cada fila que se pliega.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RawArtistGroup {
    keep: i64,
    merge: Vec<i64>,
    evidence: Vec<String>,
}

/// Evidencia de que `a` y `b` son la misma persona, más allá del nombre.
async fn pair_evidence(
    conn: &mut SqliteConnection,
    a: &ArtistFacts,
    b: &ArtistFacts,
) -> Result<Vec<String>, sqlx::Error> {
    let mut evidence = Vec::new();
    if a.shares_id_with(b) {
        evidence.push("share an external id".to_string());
    }
    let queries: [(&str, &str); 3] = [
        (
            "are credited on the same track",
            "SELECT 1 FROM track_artists x \
             JOIN track_artists y ON y.track_id = x.track_id AND y.artist_id = ?2 \
             WHERE x.artist_id = ?1 LIMIT 1",
        ),
        (
            "have a recording with the same title",
            "SELECT 1 FROM track_artists x \
             JOIN tracks tx ON tx.id = x.track_id \
             JOIN track_artists y ON y.artist_id = ?2 \
             JOIN tracks ty ON ty.id = y.track_id \
              AND LOWER(ty.title) = LOWER(tx.title) \
              AND ty.duration_ms BETWEEN tx.duration_ms - 5000 AND tx.duration_ms + 5000 \
             WHERE x.artist_id = ?1 LIMIT 1",
        ),
        (
            "have an album with the same title",
            "SELECT 1 FROM album_artists x \
             JOIN albums ax ON ax.id = x.album_id \
             JOIN album_artists y ON y.artist_id = ?2 \
             JOIN albums ay ON ay.id = y.album_id AND LOWER(ay.title) = LOWER(ax.title) \
             WHERE x.artist_id = ?1 LIMIT 1",
        ),
    ];
    for (label, sql) in queries {
        let hit: Option<i64> = sqlx::query_scalar(sql)
            .bind(a.id)
            .bind(b.id)
            .fetch_optional(&mut *conn)
            .await?;
        if hit.is_some() {
            evidence.push(label.to_string());
        }
    }
    Ok(evidence)
}

async fn find_artist_groups(
    conn: &mut SqliteConnection,
) -> Result<(Vec<RawArtistGroup>, HashMap<i64, ArtistFacts>), sqlx::Error> {
    let rows: Vec<ArtistFacts> = sqlx::query_as(
        "SELECT id, name, spotify_id, tidal_id, qobuz_id, musicbrainz_id, is_favorite FROM artists",
    )
    .fetch_all(&mut *conn)
    .await?;

    let mut buckets: BTreeMap<String, Vec<ArtistFacts>> = BTreeMap::new();
    for row in rows {
        let key = artist_name_key(&row.name);
        if !key.is_empty() && key != "variousartists" {
            buckets.entry(key).or_default().push(row);
        }
    }
    buckets.retain(|_, members| members.len() > 1);
    if buckets.is_empty() {
        return Ok((Vec::new(), HashMap::new()));
    }

    // Cuántas pistas tiene cada candidato decide quién queda.
    let ids = format!(
        "[{}]",
        buckets
            .values()
            .flatten()
            .map(|row| row.id.to_string())
            .collect::<Vec<_>>()
            .join(",")
    );
    let counts: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT artist_id, COUNT(*) FROM track_artists \
         WHERE artist_id IN (SELECT value FROM json_each(?)) GROUP BY artist_id",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let tracks: HashMap<i64, i64> = counts.into_iter().collect();

    let mut groups = Vec::new();
    for mut members in buckets.into_values() {
        members.sort_by_key(|row| {
            (
                Reverse(row.external_ids()),
                Reverse(tracks.get(&row.id).copied().unwrap_or(0)),
                Reverse(row.is_favorite),
                row.id,
            )
        });
        while members.len() > 1 {
            let keeper = members.remove(0);
            let mut merge: Vec<i64> = Vec::new();
            let mut evidence: BTreeSet<String> = BTreeSet::new();
            let mut accepted: Vec<ArtistFacts> = Vec::new();
            let mut rest = Vec::new();
            for other in members {
                let compatible = !other.ids_conflict(&keeper)
                    && accepted.iter().all(|taken| !taken.ids_conflict(&other));
                let found = if compatible {
                    pair_evidence(conn, &keeper, &other).await?
                } else {
                    Vec::new()
                };
                if found.is_empty() {
                    rest.push(other);
                } else {
                    evidence.extend(found);
                    merge.push(other.id);
                    accepted.push(other);
                }
            }
            if !merge.is_empty() {
                merge.sort_unstable();
                groups.push(RawArtistGroup {
                    keep: keeper.id,
                    merge,
                    evidence: evidence.into_iter().collect(),
                });
            }
            members = rest;
        }
    }
    groups.sort_by_key(|group| group.keep);

    let rows: Vec<ArtistFacts> = sqlx::query_as(
        "SELECT id, name, spotify_id, tidal_id, qobuz_id, musicbrainz_id, is_favorite \
         FROM artists WHERE id IN (SELECT value FROM json_each(?))",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    Ok((groups, rows.into_iter().map(|row| (row.id, row)).collect()))
}

// ---------------------------------------------------------------------------
// Vista previa
// ---------------------------------------------------------------------------

/// Lo que se fusionaría, sin escribir nada.
pub async fn preview(pool: &SqlitePool) -> Result<LibraryDedupPreview, String> {
    let mut conn = pool
        .acquire()
        .await
        .map_err(|e| format!("library dedup connection failed: {e}"))?;
    let (album_groups, album_rows) = find_album_groups(&mut conn)
        .await
        .map_err(|e| format!("album duplicate lookup failed: {e}"))?;
    let (artist_groups, artist_rows) = find_artist_groups(&mut conn)
        .await
        .map_err(|e| format!("artist duplicate lookup failed: {e}"))?;

    let by_id: HashMap<i64, &AlbumFacts> = album_rows.iter().map(|row| (row.id, row)).collect();
    let albums = album_groups
        .iter()
        .filter_map(|group| {
            Some(AlbumGroupView {
                basis: group.basis.to_string(),
                keep: AlbumRef::from(*by_id.get(&group.keep)?),
                merge: group
                    .merge
                    .iter()
                    .filter_map(|id| by_id.get(id).map(|row| AlbumRef::from(*row)))
                    .collect(),
            })
        })
        .collect();

    let ids: Vec<i64> = artist_groups
        .iter()
        .flat_map(|group| std::iter::once(group.keep).chain(group.merge.iter().copied()))
        .collect();
    let counts = artist_counts(&mut conn, &ids)
        .await
        .map_err(|e| format!("artist duplicate counts failed: {e}"))?;
    let artist_ref = |id: &i64| -> Option<ArtistRef> {
        let row = artist_rows.get(id)?;
        let (track_count, album_count) = counts.get(id).copied().unwrap_or((0, 0));
        Some(ArtistRef {
            id: row.id,
            name: row.name.clone(),
            track_count,
            album_count,
            is_favorite: row.is_favorite,
            has_external_id: row.external_ids() > 0,
        })
    };
    let artists = artist_groups
        .iter()
        .filter_map(|group| {
            Some(ArtistGroupView {
                keep: artist_ref(&group.keep)?,
                merge: group.merge.iter().filter_map(artist_ref).collect(),
                evidence: group.evidence.clone(),
            })
        })
        .collect();

    let hidden_empty_albums: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM albums al \
         WHERE al.is_stub = 1 AND al.is_favorite = 0 \
           AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = al.id) \
           AND NOT EXISTS (SELECT 1 FROM track_album_links l WHERE l.album_id = al.id)",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| format!("empty album count failed: {e}"))?;

    Ok(LibraryDedupPreview {
        albums,
        artists,
        hidden_empty_albums,
    })
}

async fn artist_counts(
    conn: &mut SqliteConnection,
    ids: &[i64],
) -> Result<HashMap<i64, (i64, i64)>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let json = format!(
        "[{}]",
        ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
    );
    let rows: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT a.value, \
                (SELECT COUNT(*) FROM track_artists ta WHERE ta.artist_id = a.value), \
                (SELECT COUNT(*) FROM album_artists aa WHERE aa.artist_id = a.value) \
         FROM json_each(?) a",
    )
    .bind(json)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, tracks, albums)| (id, (tracks, albums)))
        .collect())
}

// ---------------------------------------------------------------------------
// Aplicar
// ---------------------------------------------------------------------------

/// Pliega los grupos confirmados en UNA transacción: todos o ninguno. Cada
/// grupo tiene que seguir siendo lo que la detección propone ahora; si no, se
/// rechaza el lote entero (`Stale`).
pub async fn apply(
    pool: &SqlitePool,
    albums: &[DedupGroupIds],
    artists: &[DedupGroupIds],
) -> Result<LibraryDedupApplied, DedupError> {
    let mut tx = pool
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(db_error("library dedup transaction failed"))?;

    let (album_groups, _) = find_album_groups(&mut tx)
        .await
        .map_err(db_error("album duplicate lookup failed"))?;
    let (artist_groups, _) = find_artist_groups(&mut tx)
        .await
        .map_err(db_error("artist duplicate lookup failed"))?;
    let proposed_albums = by_keeper(album_groups.iter().map(|g| (g.keep, &g.merge)));
    let proposed_artists = by_keeper(artist_groups.iter().map(|g| (g.keep, &g.merge)));
    confirm(albums, &proposed_albums)?;
    confirm(artists, &proposed_artists)?;

    let mut applied = LibraryDedupApplied::default();
    for group in albums {
        for &source in &group.merge_ids {
            merge_album(&mut tx, source, group.keep_id).await?;
            applied.albums_merged += 1;
        }
    }
    for group in artists {
        for &source in &group.merge_ids {
            merge_artist(&mut tx, source, group.keep_id).await?;
            applied.artists_merged += 1;
        }
    }
    tx.commit()
        .await
        .map_err(db_error("library dedup commit failed"))?;
    Ok(applied)
}

fn by_keeper<'a>(
    groups: impl Iterator<Item = (i64, &'a Vec<i64>)>,
) -> BTreeMap<i64, BTreeSet<i64>> {
    groups
        .map(|(keep, merge)| (keep, merge.iter().copied().collect()))
        .collect()
}

/// Cada grupo pedido está cubierto por uno propuesto y ninguna fila aparece
/// dos veces ni como origen y destino a la vez.
fn confirm(
    requested: &[DedupGroupIds],
    proposed: &BTreeMap<i64, BTreeSet<i64>>,
) -> Result<(), DedupError> {
    let mut folded: BTreeSet<i64> = BTreeSet::new();
    for group in requested {
        let covered = !group.merge_ids.is_empty()
            && proposed
                .get(&group.keep_id)
                .is_some_and(|ids| group.merge_ids.iter().all(|id| ids.contains(id)));
        if !covered || !group.merge_ids.iter().all(|id| folded.insert(*id)) {
            return Err(DedupError::Stale);
        }
    }
    if requested
        .iter()
        .any(|group| folded.contains(&group.keep_id))
    {
        return Err(DedupError::Stale);
    }
    Ok(())
}

#[derive(FromRow)]
struct AlbumRow {
    upc: Option<String>,
    release_date: Option<String>,
    label: Option<String>,
    cover_art_url: Option<String>,
    total_tracks: Option<i64>,
    total_discs: Option<i64>,
    animated_cover_path: Option<String>,
    spotify_id: Option<String>,
    tidal_id: Option<String>,
    qobuz_id: Option<String>,
    musicbrainz_id: Option<String>,
    musicbrainz_release_group_id: Option<String>,
    is_favorite: bool,
    favorite_at: Option<String>,
}

/// Decisión local de corazón (0163) que sobrevive a la fusión de dos entidades,
/// escrita ya en el destino para que sus disparadores la respeten. Lo elegido
/// a mano manda sobre el estado del servicio; entre dos elecciones, la más
/// reciente, y a igualdad la que enciende.
async fn carry_favorite_choice(
    conn: &mut SqliteConnection,
    entity_type: &str,
    source: i64,
    target: i64,
) -> Result<Option<bool>, sqlx::Error> {
    let choice: Option<(bool, bool, String)> = sqlx::query_as(
        "SELECT is_favorite, local_only, updated_at FROM favorite_local_overrides \
         WHERE entity_type = ?3 AND entity_id IN (?1, ?2) \
         ORDER BY updated_at DESC, is_favorite DESC LIMIT 1",
    )
    .bind(source)
    .bind(target)
    .bind(entity_type)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((is_favorite, local_only, updated_at)) = choice else {
        return Ok(None);
    };
    sqlx::query(
        "INSERT INTO favorite_local_overrides \
             (entity_type, entity_id, is_favorite, local_only, updated_at) \
         VALUES (?, ?, ?, ?, ?) \
         ON CONFLICT(entity_type, entity_id) DO UPDATE SET \
             is_favorite = excluded.is_favorite, local_only = excluded.local_only, \
             updated_at = excluded.updated_at",
    )
    .bind(entity_type)
    .bind(target)
    .bind(is_favorite)
    .bind(local_only)
    .bind(updated_at)
    .execute(&mut *conn)
    .await?;
    Ok(Some(is_favorite))
}

/// [`carry_favorite_choice`] y deja el destino en el estado elegido. La usan
/// todas las fusiones que borran la fila de origen.
pub(crate) async fn adopt_favorite_choice(
    conn: &mut SqliteConnection,
    entity_type: &str,
    source: i64,
    target: i64,
) -> Result<(), sqlx::Error> {
    let Some(is_favorite) = carry_favorite_choice(conn, entity_type, source, target).await? else {
        return Ok(());
    };
    let table = match entity_type {
        "track" => "tracks",
        "album" => "albums",
        _ => "artists",
    };
    sqlx::query(&format!(
        "UPDATE {table} SET is_favorite = ?1, \
             favorite_at = CASE WHEN ?1 = 1 THEN COALESCE(favorite_at, CURRENT_TIMESTAMP) END \
         WHERE id = ?2"
    ))
    .bind(is_favorite)
    .bind(target)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn merge_album(
    conn: &mut SqliteConnection,
    source: i64,
    target: i64,
) -> Result<(), DedupError> {
    let row: AlbumRow = sqlx::query_as(
        "SELECT upc, release_date, label, cover_art_url, total_tracks, total_discs, \
                animated_cover_path, spotify_id, tidal_id, qobuz_id, musicbrainz_id, \
                musicbrainz_release_group_id, is_favorite, favorite_at \
         FROM albums WHERE id = ?",
    )
    .bind(source)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_error("album merge lookup failed"))?;

    // Pistas, enlaces de fusiones, pertenencias y artistas pasan al destino.
    sqlx::query("UPDATE tracks SET album_id = ? WHERE album_id = ?")
        .bind(target)
        .bind(source)
        .execute(&mut *conn)
        .await
        .map_err(db_error("album merge tracks failed"))?;
    for sql in [
        "UPDATE OR IGNORE track_album_links SET album_id = ?1 WHERE album_id = ?2",
        "UPDATE albums SET is_compilation = 1 \
           WHERE id = ?1 AND EXISTS (SELECT 1 FROM albums s WHERE s.id = ?2 AND s.is_compilation = 1)",
        "UPDATE album_artists SET is_primary = 1 \
           WHERE album_id = ?1 AND artist_id IN \
                 (SELECT artist_id FROM album_artists WHERE album_id = ?2 AND is_primary = 1)",
        "UPDATE OR IGNORE album_artists SET album_id = ?1 WHERE album_id = ?2",
        "UPDATE OR IGNORE library_memberships SET collection_id = ?1 \
           WHERE collection_type = 'album' AND collection_id = ?2",
    ] {
        sqlx::query(sql)
            .bind(target)
            .bind(source)
            .execute(&mut *conn)
            .await
            .map_err(db_error("album merge relations failed"))?;
    }
    // Lo que no cupo es una fila ya repetida en el destino.
    sqlx::query(
        "DELETE FROM library_memberships WHERE collection_type = 'album' AND collection_id = ?",
    )
    .bind(source)
    .execute(&mut *conn)
    .await
    .map_err(db_error("album merge memberships failed"))?;

    // Los ids de proveedor son únicos por columna: se liberan antes de
    // pasárselos al destino, y el sync que los traiga encuentra el álbum que
    // queda en vez de crear otro.
    sqlx::query(
        "UPDATE albums SET spotify_id = NULL, tidal_id = NULL, qobuz_id = NULL, \
                musicbrainz_id = NULL WHERE id = ?",
    )
    .bind(source)
    .execute(&mut *conn)
    .await
    .map_err(db_error("album merge ids failed"))?;
    sqlx::query(
        "UPDATE albums SET \
            upc = COALESCE(upc, ?), release_date = COALESCE(release_date, ?), \
            label = COALESCE(label, ?), cover_art_url = COALESCE(cover_art_url, ?), \
            total_tracks = COALESCE(total_tracks, ?), total_discs = COALESCE(total_discs, ?), \
            animated_cover_path = COALESCE(animated_cover_path, ?), \
            spotify_id = COALESCE(spotify_id, ?), tidal_id = COALESCE(tidal_id, ?), \
            qobuz_id = COALESCE(qobuz_id, ?), musicbrainz_id = COALESCE(musicbrainz_id, ?), \
            musicbrainz_release_group_id = COALESCE(musicbrainz_release_group_id, ?), \
            is_favorite = MAX(is_favorite, ?), \
            favorite_at = CASE WHEN favorite_at IS NULL THEN ? \
                               WHEN ? IS NULL THEN favorite_at \
                               ELSE MIN(favorite_at, ?) END, \
            is_stub = CASE WHEN EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = albums.id) \
                             OR EXISTS (SELECT 1 FROM track_album_links l WHERE l.album_id = albums.id) \
                           THEN 0 ELSE is_stub END \
         WHERE id = ?",
    )
    .bind(&row.upc)
    .bind(&row.release_date)
    .bind(&row.label)
    .bind(&row.cover_art_url)
    .bind(row.total_tracks)
    .bind(row.total_discs)
    .bind(&row.animated_cover_path)
    .bind(&row.spotify_id)
    .bind(&row.tidal_id)
    .bind(&row.qobuz_id)
    .bind(&row.musicbrainz_id)
    .bind(&row.musicbrainz_release_group_id)
    .bind(row.is_favorite)
    .bind(&row.favorite_at)
    .bind(&row.favorite_at)
    .bind(&row.favorite_at)
    .bind(target)
    .execute(&mut *conn)
    .await
    .map_err(db_error("album merge metadata failed"))?;
    adopt_favorite_choice(conn, "album", source, target)
        .await
        .map_err(db_error("album merge favorite choice failed"))?;

    // Lo que quede colgando de la fila vieja (enlaces repetidos, artistas ya
    // presentes) cae con ella por CASCADE.
    sqlx::query("DELETE FROM albums WHERE id = ?")
        .bind(source)
        .execute(&mut *conn)
        .await
        .map_err(db_error("album merge retire failed"))?;
    Ok(())
}

#[derive(FromRow)]
struct ArtistRow {
    spotify_id: Option<String>,
    tidal_id: Option<String>,
    qobuz_id: Option<String>,
    musicbrainz_id: Option<String>,
    image_url: Option<String>,
    is_favorite: bool,
    favorite_at: Option<String>,
}

async fn merge_artist(
    conn: &mut SqliteConnection,
    source: i64,
    target: i64,
) -> Result<(), DedupError> {
    let row: ArtistRow = sqlx::query_as(
        "SELECT spotify_id, tidal_id, qobuz_id, musicbrainz_id, image_url, is_favorite, favorite_at \
         FROM artists WHERE id = ?",
    )
    .bind(source)
    .fetch_one(&mut *conn)
    .await
    .map_err(db_error("artist merge lookup failed"))?;

    // Créditos de pista: se retiran las filas del origen y se reinsertan con
    // el destino. No es un `UPDATE`: el índice de búsqueda y el disparador de
    // 0151 miran los INSERT/DELETE, y el disparador ignoraría el reinsertado
    // mientras la fila del origen siguiera ahí.
    let credits: Vec<(i64, Option<String>)> =
        sqlx::query_as("SELECT track_id, role FROM track_artists WHERE artist_id = ?")
            .bind(source)
            .fetch_all(&mut *conn)
            .await
            .map_err(db_error("artist merge credits lookup failed"))?;
    sqlx::query("DELETE FROM track_artists WHERE artist_id = ?")
        .bind(source)
        .execute(&mut *conn)
        .await
        .map_err(db_error("artist merge credits failed"))?;
    for (track_id, role) in credits {
        sqlx::query(
            "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, ?)",
        )
        .bind(track_id)
        .bind(target)
        .bind(role)
        .execute(&mut *conn)
        .await
        .map_err(db_error("artist merge credits failed"))?;
    }

    for sql in [
        "UPDATE album_artists SET is_primary = 1 \
           WHERE artist_id = ?1 AND album_id IN \
                 (SELECT album_id FROM album_artists WHERE artist_id = ?2 AND is_primary = 1)",
        "UPDATE OR IGNORE album_artists SET artist_id = ?1 WHERE artist_id = ?2",
        "UPDATE OR IGNORE track_credits SET artist_id = ?1 WHERE artist_id = ?2",
        "UPDATE OR IGNORE library_memberships SET collection_id = ?1 \
           WHERE collection_type = 'artist' AND collection_id = ?2",
    ] {
        sqlx::query(sql)
            .bind(target)
            .bind(source)
            .execute(&mut *conn)
            .await
            .map_err(db_error("artist merge relations failed"))?;
    }
    sqlx::query(
        "DELETE FROM library_memberships WHERE collection_type = 'artist' AND collection_id = ?",
    )
    .bind(source)
    .execute(&mut *conn)
    .await
    .map_err(db_error("artist merge memberships failed"))?;

    sqlx::query(
        "UPDATE artists SET spotify_id = NULL, tidal_id = NULL, qobuz_id = NULL, \
                musicbrainz_id = NULL WHERE id = ?",
    )
    .bind(source)
    .execute(&mut *conn)
    .await
    .map_err(db_error("artist merge ids failed"))?;
    sqlx::query(
        "UPDATE artists SET \
            spotify_id = COALESCE(spotify_id, ?), tidal_id = COALESCE(tidal_id, ?), \
            qobuz_id = COALESCE(qobuz_id, ?), musicbrainz_id = COALESCE(musicbrainz_id, ?), \
            image_url = COALESCE(image_url, ?), \
            is_favorite = MAX(is_favorite, ?), \
            favorite_at = CASE WHEN favorite_at IS NULL THEN ? \
                               WHEN ? IS NULL THEN favorite_at \
                               ELSE MIN(favorite_at, ?) END \
         WHERE id = ?",
    )
    .bind(&row.spotify_id)
    .bind(&row.tidal_id)
    .bind(&row.qobuz_id)
    .bind(&row.musicbrainz_id)
    .bind(&row.image_url)
    .bind(row.is_favorite)
    .bind(&row.favorite_at)
    .bind(&row.favorite_at)
    .bind(&row.favorite_at)
    .bind(target)
    .execute(&mut *conn)
    .await
    .map_err(db_error("artist merge metadata failed"))?;
    adopt_favorite_choice(conn, "artist", source, target)
        .await
        .map_err(db_error("artist merge favorite choice failed"))?;

    sqlx::query("DELETE FROM artists WHERE id = ?")
        .bind(source)
        .execute(&mut *conn)
        .await
        .map_err(db_error("artist merge retire failed"))?;
    Ok(())
}

#[cfg(test)]
#[path = "library_dedup_tests.rs"]
mod tests;

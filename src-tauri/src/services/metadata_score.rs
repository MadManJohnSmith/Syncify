//! Puntuación de metadatos (0-100) que se muestra en la biblioteca (#886).
//!
//! Es un alias SQL calculado al leer, no una columna. Título y artista valen 10
//! puntos cada uno; los otros 80 se reparten entre seis campos según
//! `puntos base × peso`, con los pesos de Settings → Metadata. Con todos los
//! pesos iguales el reparto es el base (10/20/20/10/10/10). Con todos a cero solo
//! cuentan título y artista, 50 cada uno, como en
//! `syncify_metadata_domain::scoring`.
//!
//! Este módulo es el único sitio con la fórmula: todas las lecturas de la lista,
//! el detalle, las búsquedas y la media de Metadata la piden aquí. El desempate
//! al fusionar duplicados (`library.rs`) NO la usa a propósito: qué copia
//! sobrevive no debe depender de una preferencia de presentación.

use sqlx::SqlitePool;
use syncify_metadata_domain::scoring::ScoringWeights;

/// Expresiones del álbum en consultas que ya unen `albums al`.
pub const JOINED_ALBUM_TITLE: &str = "al.title";
pub const JOINED_ALBUM_COVER: &str = "al.cover_art_url";

/// Tope de un peso guardado; la UI ofrece de 0 a 10. Evita desbordes con una
/// fila editada a mano.
const MAX_WEIGHT: i64 = 1_000;

/// Puntos de cada campo configurable antes de repartir los 80.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScorePoints {
    pub album: i64,
    pub isrc: i64,
    pub musicbrainz: i64,
    pub cover: i64,
    pub year: i64,
    pub genre: i64,
}

impl ScorePoints {
    pub fn new(weights: &ScoringWeights) -> Self {
        let points = |base: i64, weight: i64| base * weight.clamp(0, MAX_WEIGHT);
        Self {
            album: points(10, weights.weight_album),
            isrc: points(20, weights.weight_isrc),
            musicbrainz: points(20, weights.weight_mb_id),
            cover: points(10, weights.weight_cover),
            year: points(10, weights.weight_year),
            genre: points(10, weights.weight_genre),
        }
    }

    pub fn total(&self) -> i64 {
        self.album + self.isrc + self.musicbrainz + self.cover + self.year + self.genre
    }

    /// Expresión SQL de la puntuación sobre `tracks t`. `album_title` y
    /// `album_cover` son las expresiones con las que la consulta llega al álbum.
    pub fn sql(&self, album_title: &str, album_cover: &str) -> String {
        const TITLE: &str = "CASE WHEN t.title IS NOT NULL AND t.title != '' THEN 1 ELSE 0 END";
        const ARTIST: &str =
            "CASE WHEN EXISTS (SELECT 1 FROM track_artists WHERE track_id = t.id) THEN 1 ELSE 0 END";
        let total = self.total();
        if total == 0 {
            return format!("(50 * {TITLE} + 50 * {ARTIST})");
        }
        let Self {
            album,
            isrc,
            musicbrainz,
            cover,
            year,
            genre,
        } = self;
        format!(
            "(10 * {TITLE} + 10 * {ARTIST} + CAST(ROUND(80.0 * (\
             CASE WHEN {album_title} IS NOT NULL AND {album_title} != '' THEN {album} ELSE 0 END + \
             CASE WHEN t.isrc IS NOT NULL AND t.isrc != '' THEN {isrc} ELSE 0 END + \
             CASE WHEN t.musicbrainz_id IS NOT NULL AND t.musicbrainz_id NOT IN ('NOT_FOUND', 'MISMATCH') THEN {musicbrainz} ELSE 0 END + \
             CASE WHEN {album_cover} IS NOT NULL AND {album_cover} != '' THEN {cover} ELSE 0 END + \
             CASE WHEN t.release_year IS NOT NULL AND t.release_year > 0 THEN {year} ELSE 0 END + \
             CASE WHEN t.genre IS NOT NULL AND t.genre != '' THEN {genre} ELSE 0 END\
             ) / {total}) AS INTEGER))"
        )
    }
}

/// Puntos vigentes. Leer una lista no puede fallar por la preferencia: sin fila,
/// o si no se puede leer, se usan los pesos de fábrica y queda en el log.
pub async fn load_points(db: &SqlitePool) -> ScorePoints {
    let row: Result<Option<(i64, i64, i64, i64, i64, i64)>, sqlx::Error> = sqlx::query_as(
        "SELECT weight_album, weight_isrc, weight_mb_id, weight_cover, weight_year, weight_genre \
         FROM metadata_preferences WHERE id = 1",
    )
    .fetch_optional(db)
    .await;
    let weights = match row {
        Ok(Some((album, isrc, mb_id, cover, year, genre))) => ScoringWeights {
            weight_album: album,
            weight_isrc: isrc,
            weight_mb_id: mb_id,
            weight_cover: cover,
            weight_year: year,
            weight_genre: genre,
        },
        Ok(None) => ScoringWeights::default(),
        Err(error) => {
            tracing::warn!(%error, "no se pudieron leer los pesos de metadatos; se usan los de fábrica");
            ScoringWeights::default()
        }
    };
    ScorePoints::new(&weights)
}

/// La expresión para una consulta que une `albums al`.
pub async fn joined_score_sql(db: &SqlitePool) -> String {
    load_points(db)
        .await
        .sql(JOINED_ALBUM_TITLE, JOINED_ALBUM_COVER)
}

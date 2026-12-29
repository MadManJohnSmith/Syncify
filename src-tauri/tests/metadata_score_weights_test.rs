//! #886: los pesos de Settings → Metadata deciden la puntuación que se ve.
//!
//! 1. Con los pesos de fábrica, las 256 combinaciones de campos presentes dan lo
//!    mismo que la suma fija 10/10/10/20/20/10/10/10 que había antes.
//! 2. Un peso cambiado se nota en la lista, en su orden, en la ficha y en las
//!    playlists, y el valor de fábrica vuelve a dar el de siempre.

use sqlx::SqlitePool;
use syncify_metadata_domain::scoring::ScoringWeights;
use syncify_tauri_lib::commands::fetch_local_playlist_tracks_page;
use syncify_tauri_lib::commands::library_query::{
    get_track_detail, query_library, LibraryQuery, LibrarySortKey, SortDirection,
};
use syncify_tauri_lib::commands::metadata::metadata_stats;
use syncify_tauri_lib::services::metadata_score::{
    ScorePoints, JOINED_ALBUM_COVER, JOINED_ALBUM_TITLE,
};

/// La suma fija anterior a #886, tal cual estaba en `library.rs`.
const FIXED_SCORE_SQL: &str = "(
    CASE WHEN t.title IS NOT NULL AND t.title != '' THEN 10 ELSE 0 END +
    CASE WHEN EXISTS(SELECT 1 FROM track_artists WHERE track_id = t.id) THEN 10 ELSE 0 END +
    CASE WHEN al.title IS NOT NULL AND al.title != '' THEN 10 ELSE 0 END +
    CASE WHEN t.isrc IS NOT NULL AND t.isrc != '' THEN 20 ELSE 0 END +
    CASE WHEN t.musicbrainz_id IS NOT NULL AND t.musicbrainz_id NOT IN ('NOT_FOUND', 'MISMATCH') THEN 20 ELSE 0 END +
    CASE WHEN al.cover_art_url IS NOT NULL AND al.cover_art_url != '' THEN 10 ELSE 0 END +
    CASE WHEN t.release_year IS NOT NULL AND t.release_year > 0 THEN 10 ELSE 0 END +
    CASE WHEN t.genre IS NOT NULL AND t.genre != '' THEN 10 ELSE 0 END
)";

async fn set_weights(pool: &SqlitePool, weights: [i64; 6]) {
    sqlx::query("INSERT OR IGNORE INTO metadata_preferences (id) VALUES (1)")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE metadata_preferences SET weight_album = ?, weight_isrc = ?, weight_mb_id = ?, \
         weight_cover = ?, weight_year = ?, weight_genre = ? WHERE id = 1",
    )
    .bind(weights[0])
    .bind(weights[1])
    .bind(weights[2])
    .bind(weights[3])
    .bind(weights[4])
    .bind(weights[5])
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn con_los_pesos_de_fabrica_nada_cambia() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Artist')")
        .execute(&pool)
        .await
        .unwrap();
    // Los cuatro álbumes posibles: con y sin título, con y sin portada.
    for (id, title, cover) in [
        (1, "", None),
        (2, "Album", None),
        (3, "", Some("http://c")),
        (4, "Album", Some("http://c")),
    ] {
        sqlx::query("INSERT INTO albums (id, title, cover_art_url) VALUES (?, ?, ?)")
            .bind(id)
            .bind(title)
            .bind(cover)
            .execute(&pool)
            .await
            .unwrap();
    }
    for bits in 0i64..256 {
        let on = |bit: i64| bits & (1 << bit) != 0;
        let id = bits + 1;
        sqlx::query(
            "INSERT INTO tracks (id, title, album_id, isrc, musicbrainz_id, release_year, genre) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(if on(0) { "Song" } else { "" })
        .bind(1 + i64::from(on(2)) + 2 * i64::from(on(3)))
        .bind(on(4).then(|| format!("USTEST{id:06}")))
        .bind(if on(5) { "mb-1" } else { "NOT_FOUND" })
        .bind(on(6).then_some(1999))
        .bind(on(7).then_some("Rock"))
        .execute(&pool)
        .await
        .unwrap();
        if on(1) {
            sqlx::query(
                "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, 1, 'primary')",
            )
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        }
    }

    // Subir todos por igual no cambia el reparto.
    for equal in [1, 10] {
        let weights = ScoringWeights {
            weight_album: equal,
            weight_isrc: equal,
            weight_mb_id: equal,
            weight_cover: equal,
            weight_year: equal,
            weight_genre: equal,
        };
        let score = ScorePoints::new(&weights).sql(JOINED_ALBUM_TITLE, JOINED_ALBUM_COVER);
        let (rows, different): (i64, i64) = sqlx::query_as(&format!(
            "SELECT COUNT(*), SUM({score} IS NOT {FIXED_SCORE_SQL}) \
             FROM tracks t LEFT JOIN albums al ON al.id = t.album_id"
        ))
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((rows, different), (256, 0), "todos los pesos a {equal}");
    }
}

/// Puntuación por título en la lista, que además debe salir ordenada por ella.
async fn listed(pool: &SqlitePool) -> Vec<(String, i32)> {
    query_library(
        pool,
        LibraryQuery {
            sort: LibrarySortKey::MetadataScore,
            direction: SortDirection::Desc,
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .tracks
    .into_iter()
    .map(|t| (t.title, t.metadata_score.unwrap()))
    .collect()
}

#[tokio::test]
async fn un_peso_cambiado_se_ve_en_lista_orden_ficha_y_playlist() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    for sql in [
        "INSERT INTO artists (id, name) VALUES (1, 'Artist')",
        "INSERT INTO tracks (id, title, isrc) VALUES (1, 'Has ISRC', 'USTEST000001')",
        "INSERT INTO tracks (id, title, genre) VALUES (2, 'Has genre', 'Rock')",
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (1, 1, 'primary'), (2, 1, 'primary')",
        "INSERT INTO playlists (id, local_uuid, service_playlist_id, name) VALUES (1, 'u', 'l', 'Mix')",
        "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (1, 1, 0), (1, 2, 1)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let rows = |isrc: i32, genre: i32| {
        let mut rows = vec![
            ("Has ISRC".to_string(), isrc),
            ("Has genre".to_string(), genre),
        ];
        rows.sort_by_key(|(_, score)| -score);
        rows
    };

    assert_eq!(listed(&pool).await, rows(40, 30));

    // Género al máximo e ISRC apagado: 100 de 150 puntos.
    set_weights(&pool, [1, 0, 1, 1, 1, 10]).await;
    let expected = (20, 20 + 80 * 100 / (10 + 20 + 10 + 10 + 100));
    assert_eq!(listed(&pool).await, rows(expected.0, expected.1));
    let detail = get_track_detail(&pool, 2).await.unwrap();
    assert_eq!(detail.track.metadata_score, Some(expected.1));
    let playlist = fetch_local_playlist_tracks_page(&pool, 1, 0, 10, None, None)
        .await
        .unwrap();
    assert_eq!(
        playlist
            .iter()
            .map(|t| t.metadata_score)
            .collect::<Vec<_>>(),
        vec![Some(expected.0), Some(expected.1)]
    );

    // La media de Metadata es la de esas puntuaciones, ya redondeadas: 20 y 73.
    let stats = metadata_stats(&pool).await.unwrap();
    assert_eq!(stats.average_completeness, 46.5);

    // Todo a cero: solo título y artista.
    set_weights(&pool, [0; 6]).await;
    assert_eq!(
        listed(&pool).await.iter().map(|r| r.1).collect::<Vec<_>>(),
        vec![100, 100]
    );

    set_weights(&pool, [1; 6]).await;
    assert_eq!(listed(&pool).await, rows(40, 30));
}

//! Beta #42/#43: una importación deja un álbum vacío sin identidad cuando la
//! pista ya existía, y la limpieza de cierre quita solo lo que creó esa
//! importación con el criterio exacto.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::import_cache::ImportCache;
use syncify_tauri_lib::services::orphan_albums::{
    count_orphan_albums, db_now, discard_orphans_created_since,
};
use syncify_tauri_lib::services::spotify::SpotifyTrack;
use syncify_tauri_lib::services::SpotifyClient;

async fn fresh_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

async fn tracks_in(pool: &SqlitePool, album_id: i64) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE album_id = ?")
        .bind(album_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn importar_una_pista_existente_con_otro_titulo_de_album_deja_un_album_vacio() {
    let pool = fresh_pool().await;
    // Estado previo: la pista ya está en «Affection (Deluxe)» por ISRC.
    let artist: i64 = sqlx::query_scalar(
        "INSERT INTO artists (name) VALUES ('Cigarettes After Sex') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let deluxe: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Affection (Deluxe)') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(deluxe)
        .bind(artist)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO tracks (title, album_id, isrc) VALUES ('Affection', ?, 'USX9P1700001')",
    )
    .bind(deluxe)
    .execute(&pool)
    .await
    .unwrap();
    let before = db_now(&pool).await.unwrap();

    // La importación crea primero «Affection» (el título que trae Spotify)…
    let mut cache = ImportCache::new();
    let created = cache
        .get_or_create_album_with_compilation(
            &pool,
            &format!("{artist}:Affection"),
            "Affection",
            artist,
            Some("2017-01-01"),
            None,
            false,
        )
        .await
        .unwrap();
    assert_ne!(created, deluxe);

    // …y luego la pista se reconoce por ISRC y se queda en su álbum.
    let track: SpotifyTrack = serde_json::from_value(serde_json::json!({
        "id": "sp-affection",
        "name": "Affection",
        "duration_ms": 200000,
        "external_ids": { "isrc": "USX9P1700001" }
    }))
    .unwrap();
    let client = SpotifyClient::new("token".into(), None, 0);
    client
        .get_or_create_track(&pool, &track, Some("USX9P1700001"), Some(created))
        .await
        .unwrap();

    // Causa: el álbum recién creado queda sin pistas, sin UPC y sin ID.
    assert_eq!(tracks_in(&pool, created).await, 0);
    assert_eq!(tracks_in(&pool, deluxe).await, 1);
    assert_eq!(count_orphan_albums(&pool).await.unwrap(), 1);

    // Corrección: al cerrar la importación se quita solo lo que ella creó.
    let removed = discard_orphans_created_since(&pool, &before).await.unwrap();
    assert_eq!(removed, 1);
    assert_eq!(count_orphan_albums(&pool).await.unwrap(), 0);
    let deluxe_left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums WHERE id = ?")
        .bind(deluxe)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(deluxe_left, 1);
}

#[tokio::test]
async fn el_criterio_respeta_upc_ids_favoritos_y_filas_anteriores_aunque_esten_marcadas_stub() {
    let pool = fresh_pool().await;
    // Fila vacía anterior a la importación: no se toca (espera la limpieza con copia).
    sqlx::query(
        "INSERT INTO albums (title, created_at) VALUES ('Old empty', '2026-12-11 02:56:38')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let since = db_now(&pool).await.unwrap();
    for sql in [
        "INSERT INTO albums (title, upc) VALUES ('With UPC', '0602557')",
        "INSERT INTO albums (title, qobuz_id) VALUES ('With Qobuz id', 'q1')",
        "INSERT INTO albums (title, is_favorite) VALUES ('Favorite', 1)",
        "INSERT INTO albums (title, is_stub, is_favorite) VALUES ('Favorite stub', 1, 1)",
        // Como las que marcó 0151: vacía y con is_stub = 1, sin identidad.
        "INSERT INTO albums (title, is_stub) VALUES ('New empty marked stub', 1)",
        "INSERT INTO albums (title) VALUES ('New empty')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }

    // «Old empty», «New empty» y «New empty marked stub» cumplen el criterio;
    // la limpieza de cierre solo quita las dos creadas desde `since`.
    assert_eq!(count_orphan_albums(&pool).await.unwrap(), 3);
    assert_eq!(
        discard_orphans_created_since(&pool, &since).await.unwrap(),
        2
    );
    let titles: Vec<String> = sqlx::query_scalar("SELECT title FROM albums ORDER BY title")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert!(!titles.contains(&"New empty".to_string()));
    assert!(!titles.contains(&"New empty marked stub".to_string()));
    for kept in [
        "Old empty",
        "With UPC",
        "With Qobuz id",
        "Favorite",
        "Favorite stub",
    ] {
        assert!(
            titles.contains(&kept.to_string()),
            "{kept} debe quedarse: {titles:?}"
        );
    }
}

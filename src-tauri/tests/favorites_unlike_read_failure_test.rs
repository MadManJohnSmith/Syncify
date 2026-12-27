//! #660 F7 — al quitar un favorito, `tracks.is_favorite` solo se limpia si
//! las lecturas de «quedan otros likes/favoritos» responden. Si una falla, el
//! recuento no puede tomarse como 0: eso borraba el favorito de una pista que
//! otro servicio aún tiene marcada.

use syncify_tauri_lib::commands::perform_push_favorite_sync;

#[tokio::test]
async fn una_lectura_fallida_no_limpia_el_favorito_de_otro_servicio() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    sqlx::query(
        "INSERT INTO services (id, name, supports_download, max_quality) VALUES \
         (101, 'spotify-f7', 0, 'lossy'), (102, 'tidal-f7', 1, 'hires')",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email, is_active) VALUES \
         (101, 101, 'A', 'a@example.invalid', 1), (102, 102, 'B', 'b@example.invalid', 1)",
    )
    .execute(&db)
    .await
    .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, is_favorite, favorite_at) VALUES ('Starman', 1, datetime('now')) RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES \
         (?1, 101, 'sp-1'), (?1, 102, 'ti-1')",
    )
    .bind(track_id)
    .execute(&db)
    .await
    .unwrap();
    // El otro servicio sigue teniendo la pista como favorita.
    sqlx::query(
        "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, favorited_at) \
         VALUES (102, 102, 'track', 'ti-1', 'Starman', datetime('now'))",
    )
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at, is_liked) \
         VALUES (101, ?, datetime('now'), 1)",
    )
    .bind(track_id)
    .execute(&db)
    .await
    .unwrap();

    // Fallo inyectado: leer la fila del OTRO servicio aborta con «integer
    // overflow». La pista se resuelve por `sp-1`; falla el recuento de favoritos.
    sqlx::raw_sql(
        "ALTER TABLE track_sources RENAME TO track_sources_real; \
         CREATE VIEW track_sources AS SELECT * FROM track_sources_real \
         WHERE abs(CASE WHEN service_id = 102 THEN -9223372036854775808 ELSE 1 END) > 0;",
    )
    .execute(&db)
    .await
    .unwrap();

    let result =
        perform_push_favorite_sync(&db, 101, 101, "spotify-f7", "track", "sp-1", false).await;

    let is_favorite: i64 = sqlx::query_scalar("SELECT is_favorite FROM tracks WHERE id = ?")
        .bind(track_id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        is_favorite, 1,
        "sin poder contar los favoritos restantes no se limpia is_favorite"
    );
    let error = result.expect_err("el fallo de lectura se propaga");
    assert!(error.contains("remaining favorites"), "{error}");
}

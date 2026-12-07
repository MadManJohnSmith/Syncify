//! Contrato IPC de la ficha de conflicto de playlists (#410).
//!
//! Fija que resolver una revisión con `local` o `dismiss` nunca sobrescribe la
//! playlist, y que resolver una pertenencia con el proveedor reemplaza orden y
//! contador. La decisión de sync de los modos está en
//! `playlist_conflict_modes_test.rs` (#403).

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::resolve_playlist_conflict_review_core;

async fn migrated_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones reales aplicadas");
    pool
}

async fn seed_account(pool: &SqlitePool, service: &str, label: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         SELECT id, ?, ? FROM services WHERE name = ? RETURNING id",
    )
    .bind(label)
    .bind(format!("{label}@example.test"))
    .bind(service)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada")
}

async fn seed_remote_playlist(
    pool: &SqlitePool,
    account_id: i64,
    remote_id: &str,
    name: &str,
) -> i64 {
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name, track_count)
         VALUES (?, ?, ?, 0) RETURNING id",
    )
    .bind(account_id)
    .bind(remote_id)
    .bind(name)
    .fetch_one(pool)
    .await
    .expect("playlist remota sembrada");
    sqlx::query(
        "INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
         SELECT ?, ?, service_id, ? FROM accounts WHERE id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(remote_id)
    .bind(account_id)
    .execute(pool)
    .await
    .expect("fuente de playlist sembrada");
    playlist_id
}

async fn seed_tracks(pool: &SqlitePool, count: usize) -> Vec<i64> {
    let mut ids = Vec::new();
    for index in 0..count {
        let id = sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id")
            .bind(format!("Conflict UI track {index}"))
            .bind(format!("CONFLICT-UI-{}-{index}", uuid::Uuid::new_v4()))
            .fetch_one(pool)
            .await
            .expect("track sembrada");
        ids.push(id);
    }
    ids
}

async fn seed_review(
    pool: &SqlitePool,
    playlist_id: i64,
    kind: &str,
    local_value: Option<&str>,
    provider_value: Option<&str>,
) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO playlist_conflict_reviews
            (playlist_id, conflict_kind, local_value, provider_value, status)
         VALUES (?, ?, ?, ?, 'needs_review') RETURNING id",
    )
    .bind(playlist_id)
    .bind(kind)
    .bind(local_value)
    .bind(provider_value)
    .fetch_one(pool)
    .await
    .expect("revisión sembrada")
}

async fn membership(pool: &SqlitePool, playlist_id: i64) -> Vec<i64> {
    sqlx::query_scalar(
        "SELECT track_id FROM playlist_tracks
         WHERE playlist_id = ? ORDER BY position ASC, id ASC",
    )
    .bind(playlist_id)
    .fetch_all(pool)
    .await
    .expect("pertenencia de playlist")
}

#[tokio::test]
async fn resolving_with_local_or_dismiss_never_overwrites() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "soundcloud", "UI contract SoundCloud").await;
    let playlist_id = seed_remote_playlist(&pool, account_id, "resolve-local", "Mi nombre").await;
    let local_review = seed_review(
        &pool,
        playlist_id,
        "name",
        Some("Mi nombre"),
        Some("Nombre del proveedor"),
    )
    .await;

    let resolved = resolve_playlist_conflict_review_core(&pool, local_review, "local")
        .await
        .expect("resolución local");
    assert_eq!(resolved.status, "resolved_local");
    let name: String = sqlx::query_scalar("SELECT name FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .fetch_one(&pool)
        .await
        .expect("nombre conservado");
    assert_eq!(name, "Mi nombre");

    let dismiss_review = seed_review(
        &pool,
        playlist_id,
        "name",
        Some("Mi nombre"),
        Some("Otro nombre"),
    )
    .await;
    let dismissed = resolve_playlist_conflict_review_core(&pool, dismiss_review, "dismiss")
        .await
        .expect("descarte");
    assert_eq!(dismissed.status, "dismissed");
    let still_local: String = sqlx::query_scalar("SELECT name FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .fetch_one(&pool)
        .await
        .expect("nombre intacto");
    assert_eq!(still_local, "Mi nombre");

    let invalid = resolve_playlist_conflict_review_core(&pool, dismiss_review, "otra").await;
    assert!(invalid.is_err(), "una resolución desconocida no escribe");
}

#[tokio::test]
async fn resolving_membership_with_the_provider_replaces_order_and_count() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "spotify", "UI contract membership").await;
    let tracks = seed_tracks(&pool, 3).await;
    let playlist_id =
        seed_remote_playlist(&pool, account_id, "resolve-membership", "Mi lista").await;
    for (index, track_id) in [tracks[0], tracks[1]].iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind((index + 1) as i64)
        .execute(&pool)
        .await
        .expect("pertenencia local");
    }
    sqlx::query("UPDATE playlists SET track_count = 2 WHERE id = ?")
        .bind(playlist_id)
        .execute(&pool)
        .await
        .expect("contador local");

    let local_membership = serde_json::to_string(&vec![tracks[0], tracks[1]]).unwrap();
    let provider_membership = serde_json::to_string(&vec![tracks[2], tracks[0]]).unwrap();
    let review_id = seed_review(
        &pool,
        playlist_id,
        "membership",
        Some(&local_membership),
        Some(&provider_membership),
    )
    .await;

    let resolved = resolve_playlist_conflict_review_core(&pool, review_id, "provider")
        .await
        .expect("resolución de pertenencia");
    assert_eq!(resolved.status, "resolved_provider");
    assert_eq!(
        membership(&pool, playlist_id).await,
        vec![tracks[2], tracks[0]],
        "el orden del proveedor es el que queda"
    );
    let track_count: i64 = sqlx::query_scalar("SELECT track_count FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .fetch_one(&pool)
        .await
        .expect("contador reconciliado");
    assert_eq!(track_count, 2);
}

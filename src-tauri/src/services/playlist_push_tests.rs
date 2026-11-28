//! Push opt-in (PL07a, #420) contra el esquema real: todas las migraciones
//! sobre `:memory:` y, para el upgrade, el migrador truncado en 0122 con datos
//! ya escritos antes de aplicar 0123.

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::*;
use crate::services::playlist_canonical::PlaylistConflictMode;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn pool_through(max_version: Option<i64>) -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("FK activas");
    let migrator = Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| max_version.is_none_or(|max| m.version <= max))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    migrator.run(&pool).await.expect("migraciones reales");
    pool
}

async fn migrated_pool() -> Pool<Sqlite> {
    pool_through(None).await
}

async fn seed_account(pool: &Pool<Sqlite>, label: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         SELECT id, ?, ? FROM services WHERE name = 'deezer' RETURNING id",
    )
    .bind(label)
    .bind(format!("{label}@example.test"))
    .fetch_one(pool)
    .await
    .expect("cuenta")
}

/// Playlist remota con fuente: lo mínimo para que el push tenga destino.
async fn seed_playlist(pool: &Pool<Sqlite>, account: i64, remote_id: &str) -> i64 {
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name)
         VALUES (?, ?, ?) RETURNING id",
    )
    .bind(account)
    .bind(remote_id)
    .bind(format!("Playlist {remote_id}"))
    .fetch_one(pool)
    .await
    .expect("playlist");
    sqlx::query(
        "INSERT INTO playlist_sources
             (playlist_id, account_id, service_id, service_playlist_id, synced_at)
         SELECT ?, ?, id, ?, '2026-01-01 00:00:00' FROM services WHERE name = 'deezer'",
    )
    .bind(playlist_id)
    .bind(account)
    .bind(remote_id)
    .execute(pool)
    .await
    .expect("fuente");
    playlist_id
}

async fn seed_editable_playlist(pool: &Pool<Sqlite>, label: &str) -> (i64, i64) {
    let account = seed_account(pool, label).await;
    let playlist = seed_playlist(pool, account, &format!("pl-{label}")).await;
    sqlx::query("UPDATE playlists SET conflict_mode = 'editable' WHERE id = ?")
        .bind(playlist)
        .execute(pool)
        .await
        .expect("modo editable");
    (playlist, account)
}

async fn enable_push(pool: &Pool<Sqlite>, playlist: i64, account: i64) {
    assert!(set_playlist_push_mode(pool, playlist, PushMode::Push)
        .await
        .unwrap());
    assert!(
        set_source_push_mode(pool, playlist, account, PushMode::Push)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn new_rows_default_to_off_and_expose_an_idle_state() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "a").await;
    let playlist = seed_playlist(&pool, account, "pl").await;

    assert_eq!(
        get_playlist_push_mode(&pool, playlist).await.unwrap(),
        PushMode::Off
    );
    assert_eq!(
        get_source_push_mode(&pool, playlist, account)
            .await
            .unwrap(),
        Some(PushMode::Off)
    );

    let state = get_push_state(&pool, playlist, account)
        .await
        .unwrap()
        .expect("la fuente nace con estado");
    assert_eq!(state.status_kind(), PushStatus::Idle);
    assert_eq!(state.last_synced_at.as_deref(), Some("2026-01-01 00:00:00"));
}

#[tokio::test]
async fn modes_persist_per_playlist_and_source() {
    let pool = migrated_pool().await;
    let (playlist, account) = seed_editable_playlist(&pool, "a").await;
    let other = seed_account(&pool, "b").await;

    assert!(set_playlist_push_mode(&pool, playlist, PushMode::Push)
        .await
        .unwrap());
    assert!(
        set_source_push_mode(&pool, playlist, account, PushMode::Push)
            .await
            .unwrap()
    );

    assert_eq!(
        get_playlist_push_mode(&pool, playlist).await.unwrap(),
        PushMode::Push
    );
    assert_eq!(
        get_source_push_mode(&pool, playlist, account)
            .await
            .unwrap(),
        Some(PushMode::Push)
    );
    // Otra cuenta no hereda el opt-in de la fuente.
    assert_eq!(
        get_source_push_mode(&pool, playlist, other).await.unwrap(),
        None
    );
    assert!(!set_playlist_push_mode(&pool, 9_999, PushMode::Push)
        .await
        .unwrap());
    assert!(
        !set_source_push_mode(&pool, playlist, other, PushMode::Push)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn enqueue_requires_both_opt_in_levels() {
    let pool = migrated_pool().await;
    let (playlist, account) = seed_editable_playlist(&pool, "a").await;

    let error = enqueue_push(&pool, playlist, account, None)
        .await
        .expect_err("sin opt-in no se encola");
    assert!(error.contains("playlist"), "{error}");

    set_playlist_push_mode(&pool, playlist, PushMode::Push)
        .await
        .unwrap();
    let error = enqueue_push(&pool, playlist, account, None)
        .await
        .expect_err("sin opt-in de la fuente no se encola");
    assert!(error.contains("fuente"), "{error}");

    set_source_push_mode(&pool, playlist, account, PushMode::Push)
        .await
        .unwrap();
    enqueue_push(&pool, playlist, account, Some("2026-01-01 00:00:00"))
        .await
        .expect("con los dos opt-in se encola");
    assert!(get_queue_entry(&pool, playlist, account)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn provider_wins_is_read_only_and_never_enqueues() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "a").await;
    let playlist = seed_playlist(&pool, account, "pl").await;
    enable_push(&pool, playlist, account).await;

    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT conflict_mode FROM playlists WHERE id = ?")
            .bind(playlist)
            .fetch_one(&pool)
            .await
            .unwrap(),
        PlaylistConflictMode::ProviderWins.as_str()
    );
    let error = enqueue_push(&pool, playlist, account, None)
        .await
        .expect_err("gana_proveedor no escribe");
    assert!(error.contains("conflicto"), "{error}");

    sqlx::query("UPDATE playlists SET conflict_mode = 'gana_local' WHERE id = ?")
        .bind(playlist)
        .execute(&pool)
        .await
        .unwrap();
    enqueue_push(&pool, playlist, account, None)
        .await
        .expect("gana_local sí escribe");
}

#[tokio::test]
async fn enqueue_is_idempotent_and_keeps_earlier_attempt() {
    let pool = migrated_pool().await;
    let (playlist, account) = seed_editable_playlist(&pool, "a").await;
    enable_push(&pool, playlist, account).await;

    enqueue_push(&pool, playlist, account, Some("2026-01-02 00:00:00"))
        .await
        .unwrap();
    enqueue_push(&pool, playlist, account, Some("2026-01-03 00:00:00"))
        .await
        .unwrap();

    let entry = get_queue_entry(&pool, playlist, account)
        .await
        .unwrap()
        .expect("una sola fila");
    assert_eq!(entry.attempts, 0);
    assert_eq!(entry.next_attempt_at, "2026-01-02 00:00:00");
    let state = get_push_state(&pool, playlist, account)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.status_kind(), PushStatus::Pending);
}

#[tokio::test]
async fn failure_persists_attempts_next_try_and_last_error() {
    let pool = migrated_pool().await;
    let (playlist, account) = seed_editable_playlist(&pool, "a").await;
    enable_push(&pool, playlist, account).await;
    enqueue_push(&pool, playlist, account, Some("2026-01-01 00:00:00"))
        .await
        .unwrap();

    let claimed = claim_next_push(&pool, "2026-01-01 00:00:00")
        .await
        .unwrap()
        .expect("vencido");
    assert_eq!(claimed.playlist_id, playlist);
    assert_eq!(
        get_push_state(&pool, playlist, account)
            .await
            .unwrap()
            .unwrap()
            .status_kind(),
        PushStatus::InProgress
    );

    mark_push_failed(
        &pool,
        playlist,
        account,
        "429 Too Many Requests",
        "2026-01-01 00:05:00",
    )
    .await
    .unwrap();
    let entry = get_queue_entry(&pool, playlist, account)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.attempts, 1);
    assert_eq!(entry.next_attempt_at, "2026-01-01 00:05:00");
    assert_eq!(entry.last_error.as_deref(), Some("429 Too Many Requests"));
    let state = get_push_state(&pool, playlist, account)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.status_kind(), PushStatus::Error);
    assert_eq!(state.last_error.as_deref(), Some("429 Too Many Requests"));

    // Un segundo fallo acumula intentos sobre la misma fila.
    mark_push_failed(&pool, playlist, account, "timeout", "2026-01-01 00:10:00")
        .await
        .unwrap();
    let entry = get_queue_entry(&pool, playlist, account)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry.attempts, 2);
    assert_eq!(entry.last_error.as_deref(), Some("timeout"));
}

#[tokio::test]
async fn success_drops_the_queue_and_records_last_sync() {
    let pool = migrated_pool().await;
    let (playlist, account) = seed_editable_playlist(&pool, "a").await;
    enable_push(&pool, playlist, account).await;
    enqueue_push(&pool, playlist, account, Some("2026-01-01 00:00:00"))
        .await
        .unwrap();

    mark_push_succeeded(&pool, playlist, account, Some("2026-01-01 00:01:00"))
        .await
        .unwrap();

    assert!(get_queue_entry(&pool, playlist, account)
        .await
        .unwrap()
        .is_none());
    let state = get_push_state(&pool, playlist, account)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.status_kind(), PushStatus::Synced);
    assert_eq!(state.last_synced_at.as_deref(), Some("2026-01-01 00:01:00"));
    assert_eq!(state.last_error, None);
}

#[tokio::test]
async fn turning_a_mode_off_drops_its_pending_work() {
    let pool = migrated_pool().await;
    let (first, first_account) = seed_editable_playlist(&pool, "a").await;
    let (second, second_account) = seed_editable_playlist(&pool, "b").await;
    enable_push(&pool, first, first_account).await;
    enable_push(&pool, second, second_account).await;
    enqueue_push(&pool, first, first_account, None)
        .await
        .unwrap();
    enqueue_push(&pool, second, second_account, None)
        .await
        .unwrap();

    set_source_push_mode(&pool, first, first_account, PushMode::Off)
        .await
        .unwrap();
    assert!(get_queue_entry(&pool, first, first_account)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        get_push_state(&pool, first, first_account)
            .await
            .unwrap()
            .unwrap()
            .status_kind(),
        PushStatus::Idle
    );

    assert!(get_queue_entry(&pool, second, second_account)
        .await
        .unwrap()
        .is_some());
    set_playlist_push_mode(&pool, second, PushMode::Off)
        .await
        .unwrap();
    assert!(get_queue_entry(&pool, second, second_account)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn claim_orders_by_due_time_and_skips_ineligible_rows() {
    let pool = migrated_pool().await;
    let (later, later_account) = seed_editable_playlist(&pool, "a").await;
    let (sooner, sooner_account) = seed_editable_playlist(&pool, "b").await;
    enable_push(&pool, later, later_account).await;
    enable_push(&pool, sooner, sooner_account).await;
    enqueue_push(&pool, later, later_account, Some("2026-01-02 00:00:00"))
        .await
        .unwrap();
    enqueue_push(&pool, sooner, sooner_account, Some("2026-01-01 00:00:00"))
        .await
        .unwrap();

    let first = claim_next_push(&pool, "2026-01-01 12:00:00")
        .await
        .unwrap()
        .expect("el más temprano");
    assert_eq!(first.playlist_id, sooner);

    // La playlist que pasa a gana_proveedor no se empuja aunque su fila siga
    // en la cola (el cambio de modo es de #403 y no borra la nuestra).
    sqlx::query("UPDATE playlists SET conflict_mode = 'gana_proveedor' WHERE id = ?")
        .bind(later)
        .execute(&pool)
        .await
        .unwrap();
    assert!(claim_next_push(&pool, "2026-01-03 00:00:00")
        .await
        .unwrap()
        .is_none());

    sqlx::query("UPDATE playlists SET conflict_mode = 'editable' WHERE id = ?")
        .bind(later)
        .execute(&pool)
        .await
        .unwrap();
    let again = claim_next_push(&pool, "2026-01-03 00:00:00")
        .await
        .unwrap()
        .expect("vuelve a ser elegible");
    assert_eq!(again.playlist_id, later);
}

#[tokio::test]
async fn state_constraints_reject_error_without_a_cause() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "a").await;
    let playlist = seed_playlist(&pool, account, "pl").await;

    let error = sqlx::query(
        "UPDATE playlist_push_state SET status = 'error'
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist)
    .bind(account)
    .execute(&pool)
    .await;
    assert!(error.is_err(), "error sin last_error viola el CHECK");
}

#[tokio::test]
async fn deleting_playlist_cascades_state_and_queue() {
    let pool = migrated_pool().await;
    let (playlist, account) = seed_editable_playlist(&pool, "a").await;
    enable_push(&pool, playlist, account).await;
    enqueue_push(&pool, playlist, account, None).await.unwrap();

    sqlx::query("DELETE FROM playlists WHERE id = ?")
        .bind(playlist)
        .execute(&pool)
        .await
        .unwrap();

    let states: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM playlist_push_state")
        .fetch_one(&pool)
        .await
        .unwrap();
    let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM playlist_push_queue")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((states, queued), (0, 0));
}

/// Mina de AGENTS: una BD recién migrada no prueba el upgrade. Datos escritos
/// con el esquema 0122, después 0123 con el migrador completo (que revalida
/// los checksums): todo sigue visible y nada queda empujable por defecto.
#[tokio::test]
async fn upgrade_from_0122_defaults_existing_rows_to_off() {
    let pool = pool_through(Some(122)).await;
    let account = seed_account(&pool, "a").await;
    let playlist = seed_playlist(&pool, account, "pl").await;

    MIGRATOR.run(&pool).await.expect("upgrade a 0123");

    let applied: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM _sqlx_migrations WHERE version = 123 AND success = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(applied, 1);

    assert_eq!(
        get_playlist_push_mode(&pool, playlist).await.unwrap(),
        PushMode::Off
    );
    assert_eq!(
        get_source_push_mode(&pool, playlist, account)
            .await
            .unwrap(),
        Some(PushMode::Off)
    );
    let state = get_push_state(&pool, playlist, account)
        .await
        .unwrap()
        .expect("la fuente existente recibe estado");
    assert_eq!(state.status_kind(), PushStatus::Idle);
    assert_eq!(state.last_synced_at.as_deref(), Some("2026-01-01 00:00:00"));

    let queued: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM playlist_push_queue")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(queued, 0);
    assert!(enqueue_push(&pool, playlist, account, None).await.is_err());

    // Una playlist creada después del upgrade también arranca en off.
    let new_playlist = seed_playlist(&pool, account, "pl-2").await;
    assert_eq!(
        get_playlist_push_mode(&pool, new_playlist).await.unwrap(),
        PushMode::Off
    );
    assert_eq!(
        get_source_push_mode(&pool, new_playlist, account)
            .await
            .unwrap(),
        Some(PushMode::Off)
    );
}

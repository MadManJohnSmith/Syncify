//! Contrato IPC del push de playlists (#422), sobre el servicio de #420/#421.
//!
//! Cubre lo que consume la ficha: el modo vigente por playlist y por fuente, el
//! estado visible con su último error, el reintento manual como trabajo real de
//! la cola y `gana_proveedor` como solo lectura sin control de push.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::{
    get_playlist_push_state_core, retry_playlist_push_core, set_playlist_conflict_mode_core,
    set_playlist_push_mode_core, set_playlist_source_push_mode_core,
};
use syncify_tauri_lib::services::playlist_push::{claim_next_push, enqueue_push, mark_push_failed};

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

async fn enable_push(pool: &SqlitePool, playlist_id: i64, account_id: i64) {
    set_playlist_conflict_mode_core(pool, playlist_id, "editable")
        .await
        .expect("modo editable");
    set_playlist_push_mode_core(pool, playlist_id, "push")
        .await
        .expect("push de playlist");
    set_playlist_source_push_mode_core(pool, playlist_id, account_id, "push")
        .await
        .expect("push de la fuente");
}

#[tokio::test]
async fn the_surface_reports_the_mode_of_the_playlist_and_each_source() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "spotify", "Push UI Spotify").await;
    let playlist_id = seed_remote_playlist(&pool, account_id, "push-modes", "Remota").await;

    let initial = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado inicial");
    assert_eq!(initial.playlist_mode, "off");
    assert_eq!(initial.conflict_mode, "gana_proveedor");
    assert!(initial.is_remote);
    assert!(initial.read_only);
    assert_eq!(initial.sources.len(), 1);
    assert_eq!(initial.sources[0].push_mode, "off");
    assert_eq!(initial.sources[0].status, "idle");
    assert_eq!(initial.sources[0].service_name, "spotify");
    assert_eq!(initial.sources[0].account_label, "Push UI Spotify");
    assert!(!initial.sources[0].orphaned);

    set_playlist_conflict_mode_core(&pool, playlist_id, "editable")
        .await
        .expect("modo editable habilita la escritura");
    let playlist_on = set_playlist_push_mode_core(&pool, playlist_id, "push")
        .await
        .expect("la playlist deja de ser solo lectura con editable");
    assert_eq!(playlist_on.playlist_mode, "push");
    assert_eq!(playlist_on.sources[0].push_mode, "off");

    let source_on = set_playlist_source_push_mode_core(&pool, playlist_id, account_id, "push")
        .await
        .expect("push de fuente");
    assert_eq!(source_on.sources[0].push_mode, "push");

    // Persistido: se relee sin pasar por la respuesta del setter.
    let reloaded = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado releído");
    assert_eq!(reloaded.playlist_mode, "push");
    assert_eq!(reloaded.sources[0].push_mode, "push");

    let playlist_off = set_playlist_push_mode_core(&pool, playlist_id, "off")
        .await
        .expect("apagar playlist");
    assert_eq!(playlist_off.playlist_mode, "off");
    assert_eq!(playlist_off.sources[0].status, "idle");

    let invalid = set_playlist_push_mode_core(&pool, playlist_id, "sometimes").await;
    assert!(invalid.is_err(), "un modo desconocido no se persiste");
}

#[tokio::test]
async fn provider_wins_is_read_only_and_refuses_to_enable_push() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "tidal", "Push UI Tidal").await;
    let playlist_id = seed_remote_playlist(&pool, account_id, "provider-wins", "Remota").await;

    let state = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado");
    assert!(state.read_only, "gana_proveedor se muestra solo lectura");

    let playlist = set_playlist_push_mode_core(&pool, playlist_id, "push").await;
    assert!(playlist.is_err(), "el push de la playlist se rechaza");
    let source = set_playlist_source_push_mode_core(&pool, playlist_id, account_id, "push").await;
    assert!(source.is_err(), "el push de la fuente se rechaza");

    set_playlist_conflict_mode_core(&pool, playlist_id, "gana_local")
        .await
        .expect("modo local permite escribir");
    let editable = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado tras el modo local");
    assert!(!editable.read_only);
    set_playlist_push_mode_core(&pool, playlist_id, "push")
        .await
        .expect("con gana_local sí se activa");
}

#[tokio::test]
async fn a_local_playlist_has_no_push_surface() {
    let pool = migrated_pool().await;
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (name, track_count) VALUES ('Local', 0) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("playlist local");

    let state = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado local");
    assert!(!state.is_remote);
    assert!(state.sources.is_empty());
    assert_eq!(state.playlist_mode, "off");
    assert!(
        set_playlist_source_push_mode_core(&pool, playlist_id, 1, "push")
            .await
            .is_err()
    );
}

#[tokio::test]
async fn retrying_a_failed_push_requeues_real_work_and_shows_pending() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "qobuz", "Push UI Qobuz").await;
    let playlist_id = seed_remote_playlist(&pool, account_id, "retry-push", "Remota").await;
    enable_push(&pool, playlist_id, account_id).await;

    enqueue_push(&pool, playlist_id, account_id, Some("2020-01-01 00:00:00"))
        .await
        .expect("trabajo encolado");
    mark_push_failed(
        &pool,
        playlist_id,
        account_id,
        "el proveedor respondió 503",
        "2026-01-01 00:00:00",
    )
    .await
    .expect("fallo registrado");

    let failed = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado con error");
    assert_eq!(failed.sources[0].status, "error");
    assert_eq!(
        failed.sources[0].last_error.as_deref(),
        Some("el proveedor respondió 503")
    );
    assert_eq!(failed.sources[0].attempts, 1);
    assert!(failed.sources[0].can_retry);

    let retried = retry_playlist_push_core(&pool, playlist_id, account_id)
        .await
        .expect("reintento manual");
    assert_eq!(retried.sources[0].status, "pending");
    assert_eq!(retried.sources[0].last_error, None);
    assert_eq!(retried.sources[0].attempts, 0, "el backoff se resetea");

    let claimed = claim_next_push(&pool, "2030-01-01 00:00:00")
        .await
        .expect("reclamo del gateway")
        .expect("el reintento se reclama de verdad");
    assert_eq!(claimed.playlist_id, playlist_id);
    assert_eq!(claimed.account_id, account_id);
    assert_eq!(claimed.attempts, 0);

    let in_progress = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado tras el reclamo");
    assert_eq!(in_progress.sources[0].status, "in_progress");
}

#[tokio::test]
async fn retrying_with_push_off_is_rejected_instead_of_forgotten() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "deezer", "Push UI Deezer").await;
    let playlist_id = seed_remote_playlist(&pool, account_id, "retry-off", "Remota").await;
    enable_push(&pool, playlist_id, account_id).await;
    set_playlist_push_mode_core(&pool, playlist_id, "off")
        .await
        .expect("apagar push");

    let retried = retry_playlist_push_core(&pool, playlist_id, account_id).await;
    assert!(retried.is_err(), "sin opt-in no hay reintento real");
}

#[tokio::test]
async fn a_second_source_keeps_its_own_mode_and_state() {
    let pool = migrated_pool().await;
    let first = seed_account(&pool, "spotify", "Push UI first").await;
    let second = seed_account(&pool, "tidal", "Push UI second").await;
    let playlist_id = seed_remote_playlist(&pool, first, "two-sources", "Remota").await;
    sqlx::query(
        "INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
         SELECT ?, ?, service_id, 'two-sources-tidal' FROM accounts WHERE id = ?",
    )
    .bind(playlist_id)
    .bind(second)
    .bind(second)
    .execute(&pool)
    .await
    .expect("segunda fuente");

    set_playlist_conflict_mode_core(&pool, playlist_id, "editable")
        .await
        .expect("modo editable");
    set_playlist_push_mode_core(&pool, playlist_id, "push")
        .await
        .expect("playlist push");
    set_playlist_source_push_mode_core(&pool, playlist_id, first, "push")
        .await
        .expect("primera fuente push");

    let state = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado de dos fuentes");
    assert_eq!(state.sources.len(), 2);
    let first_state = state
        .sources
        .iter()
        .find(|source| source.account_id == first)
        .expect("primera fuente");
    let second_state = state
        .sources
        .iter()
        .find(|source| source.account_id == second)
        .expect("segunda fuente");
    assert_eq!(first_state.push_mode, "push");
    assert_eq!(second_state.push_mode, "off");
    assert_eq!(first_state.status, "idle");
    assert_eq!(second_state.status, "idle");
}

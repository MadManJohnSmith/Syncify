//! PL07b (#421): push contra el esquema real y el proveedor falso del gateway.
//!
//! Cada prueba monta un SQLite `:memory:` con todas las migraciones, siembra
//! una cuenta del servicio `fake` y ejercita el ejecutor sin red.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::*;
use crate::services::playlist_push::{
    get_push_state, get_queue_entry, is_orphan_error, retry_delay_seconds, PushMode, PushStatus,
    ORPHAN_ERROR_PREFIX, PUSH_BACKOFF_BASE_SECONDS, PUSH_BACKOFF_MAX_SECONDS, PUSH_MAX_ATTEMPTS,
};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");
const NOW: &str = "2026-01-01 00:00:00";
const LATER: &str = "2026-01-02 00:00:00";
/// El guardado encola con `CURRENT_TIMESTAMP` real; este instante siempre
/// queda por delante para que el reclamo sea determinista.
const FUTURE: &str = "2100-01-01 00:00:00";

async fn migrated_pool() -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("FK activas");
    MIGRATOR.run(&pool).await.expect("migraciones reales");
    pool
}

/// Cuenta del servicio `fake`, el mismo nombre que declara
/// [`FakePlaylistWriteProvider`]. Devuelve (cuenta, service_id).
async fn seed_fake_account(pool: &Pool<Sqlite>) -> (i64, i64) {
    sqlx::query("INSERT OR IGNORE INTO services (name) VALUES ('fake')")
        .execute(pool)
        .await
        .expect("servicio fake");
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'fake'")
        .fetch_one(pool)
        .await
        .expect("id del servicio fake");
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         VALUES (?, 'Fake', 'fake@example.test') RETURNING id",
    )
    .bind(service_id)
    .fetch_one(pool)
    .await
    .expect("cuenta fake");
    (account, service_id)
}

async fn seed_track(pool: &Pool<Sqlite>, service_id: i64, remote_id: &str) -> i64 {
    let track_id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(format!("Track {remote_id}"))
        .fetch_one(pool)
        .await
        .expect("pista");
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, ?)",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(remote_id)
    .execute(pool)
    .await
    .expect("fuente de pista");
    track_id
}

async fn seed_local_playlist(pool: &Pool<Sqlite>, name: &str, tracks: &[i64]) -> i64 {
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, local_uuid, name, track_count)
         VALUES (NULL, ?, ?, 0) RETURNING id",
    )
    .bind(format!("local-{name}"))
    .bind(name)
    .fetch_one(pool)
    .await
    .expect("playlist local");
    append_tracks(pool, playlist_id, tracks).await;
    playlist_id
}

async fn append_tracks(pool: &Pool<Sqlite>, playlist_id: i64, tracks: &[i64]) {
    let base: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position), 0) FROM playlist_tracks WHERE playlist_id = ?",
    )
    .bind(playlist_id)
    .fetch_one(pool)
    .await
    .expect("última posición");
    for (index, track_id) in tracks.iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind(base + index as i64 + 1)
        .execute(pool)
        .await
        .expect("pertenencia");
    }
    sqlx::query(
        "UPDATE playlists SET track_count =
             (SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = ?)
         WHERE id = ?",
    )
    .bind(playlist_id)
    .bind(playlist_id)
    .execute(pool)
    .await
    .expect("track_count");
}

/// Playlist remota con fuente ya enlazada. `provider_track_ids` es la huella
/// que el pull habría dejado.
async fn seed_remote_source(
    pool: &Pool<Sqlite>,
    account: i64,
    remote_id: &str,
    provider_track_ids: Option<&[i64]>,
) -> i64 {
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name)
         VALUES (?, ?, ?) RETURNING id",
    )
    .bind(account)
    .bind(remote_id)
    .bind(format!("Remota {remote_id}"))
    .fetch_one(pool)
    .await
    .expect("playlist remota");
    let json = provider_track_ids.map(|ids| serde_json::to_string(ids).expect("huella"));
    sqlx::query(
        "INSERT INTO playlist_sources
             (playlist_id, account_id, service_id, service_playlist_id,
              provider_name, provider_track_ids)
         SELECT ?, ?, a.service_id, ?, p.name, ?
         FROM accounts a JOIN playlists p ON p.id = ?
         WHERE a.id = ?",
    )
    .bind(playlist_id)
    .bind(account)
    .bind(remote_id)
    .bind(json)
    .bind(playlist_id)
    .bind(account)
    .execute(pool)
    .await
    .expect("fuente remota");
    enable_push(pool, playlist_id, account).await;
    playlist_id
}

async fn enable_push(pool: &Pool<Sqlite>, playlist_id: i64, account: i64) {
    sqlx::query("UPDATE playlists SET push_mode = 'push', conflict_mode = 'editable' WHERE id = ?")
        .bind(playlist_id)
        .execute(pool)
        .await
        .expect("opt-in de playlist");
    sqlx::query(
        "UPDATE playlist_sources SET push_mode = 'push'
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist_id)
    .bind(account)
    .execute(pool)
    .await
    .expect("opt-in de fuente");
}

#[tokio::test]
async fn publishing_keeps_local_identity_and_links_the_source() {
    let pool = migrated_pool().await;
    let (account, service_id) = seed_fake_account(&pool).await;
    let first = seed_track(&pool, service_id, "fake-track-1").await;
    let second = seed_track(&pool, service_id, "fake-track-2").await;
    let playlist = seed_local_playlist(&pool, "Mix", &[first, second]).await;
    let provider = FakePlaylistWriteProvider::new();

    let report = publish_local_playlist(&pool, &provider, playlist, account, NOW)
        .await
        .expect("publicar");
    assert_eq!(
        report.status,
        PushReportStatus::Published { added: 2 },
        "publica las dos pistas"
    );

    let identity: (Option<i64>, Option<String>, Option<String>, String, String) = sqlx::query_as(
        "SELECT account_id, service_playlist_id, local_uuid, push_mode, conflict_mode
         FROM playlists WHERE id = ?",
    )
    .bind(playlist)
    .fetch_one(&pool)
    .await
    .expect("identidad local");
    assert_eq!(identity.0, None, "la playlist local sigue sin cuenta");
    assert_eq!(identity.1, None, "no adopta el id remoto como identidad");
    assert_eq!(identity.2.as_deref(), Some("local-Mix"));
    assert_eq!(identity.3, "push");
    assert_eq!(identity.4, "editable", "publicar la vuelve bidireccional");

    let source: (String, String, String) = sqlx::query_as(
        "SELECT service_playlist_id, provider_track_ids, push_mode
         FROM playlist_sources WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist)
    .bind(account)
    .fetch_one(&pool)
    .await
    .expect("fuente enlazada");
    assert_eq!(source.0, "fake-playlist-1");
    assert_eq!(source.1, format!("[{first},{second}]"));
    assert_eq!(source.2, "push");

    let remote = provider.playlist("fake-playlist-1").expect("remota");
    assert_eq!(remote.name, "Mix");
    assert_eq!(
        remote
            .items
            .iter()
            .map(|item| item.track_id.as_str())
            .collect::<Vec<_>>(),
        vec!["fake-track-1", "fake-track-2"]
    );
    let state = get_push_state(&pool, playlist, account)
        .await
        .unwrap()
        .expect("estado");
    assert_eq!(state.status_kind(), PushStatus::Synced);
    assert_eq!(state.last_synced_at.as_deref(), Some(NOW));
}

#[tokio::test]
async fn saving_after_publish_enqueues_and_pushes_only_the_delta() {
    let pool = migrated_pool().await;
    let (account, service_id) = seed_fake_account(&pool).await;
    let first = seed_track(&pool, service_id, "fake-track-1").await;
    let second = seed_track(&pool, service_id, "fake-track-2").await;
    let playlist = seed_local_playlist(&pool, "Mix", &[first]).await;
    let provider = FakePlaylistWriteProvider::new();
    publish_local_playlist(&pool, &provider, playlist, account, NOW)
        .await
        .expect("publicar");

    append_tracks(&pool, playlist, &[second]).await;
    let enqueued = enqueue_after_local_save(&pool, playlist, Some(NOW))
        .await
        .expect("encolar tras guardar");
    assert_eq!(enqueued, vec![account]);

    let reports = drain_push_queue(&pool, &provider, account, LATER, 10)
        .await
        .expect("drenar");
    assert_eq!(reports.len(), 1);
    assert_eq!(
        reports[0].status,
        PushReportStatus::Pushed {
            added: 1,
            renamed: false
        }
    );
    assert_eq!(
        provider
            .playlist("fake-playlist-1")
            .expect("remota")
            .items
            .len(),
        2,
        "el delta no duplica la pista ya empujada"
    );

    assert!(get_queue_entry(&pool, playlist, account)
        .await
        .unwrap()
        .is_none());
    assert!(
        drain_push_queue(&pool, &provider, account, LATER, 10)
            .await
            .expect("segundo drenaje")
            .is_empty(),
        "sin trabajo pendiente no se reclama nada"
    );
}

#[tokio::test]
async fn saving_a_renamed_playlist_enqueues_and_pushes_the_change() {
    use crate::commands::playlists::update_playlist_core;

    let pool = migrated_pool().await;
    let (account, service_id) = seed_fake_account(&pool).await;
    let track = seed_track(&pool, service_id, "fake-track-1").await;
    let playlist = seed_local_playlist(&pool, "Mix", &[track]).await;
    let provider = FakePlaylistWriteProvider::new();
    publish_local_playlist(&pool, &provider, playlist, account, NOW)
        .await
        .expect("publicar");

    update_playlist_core(&pool, playlist, Some("Renamed".into()), None, None)
        .await
        .expect("guardar el nombre");

    assert!(
        get_queue_entry(&pool, playlist, account)
            .await
            .unwrap()
            .is_some(),
        "el guardado encola con el modo push"
    );
    let reports = drain_push_queue(&pool, &provider, account, FUTURE, 10)
        .await
        .expect("drenar");
    assert_eq!(
        reports[0].status,
        PushReportStatus::Pushed {
            added: 0,
            renamed: true
        }
    );
    assert_eq!(
        provider.playlist("fake-playlist-1").expect("remota").name,
        "Renamed"
    );
}

#[tokio::test]
async fn provider_wins_neither_enqueues_nor_pushes() {
    let pool = migrated_pool().await;
    let (account, service_id) = seed_fake_account(&pool).await;
    let track = seed_track(&pool, service_id, "fake-track-1").await;
    let playlist = seed_remote_source(&pool, account, "remote-1", Some(&[])).await;
    append_tracks(&pool, playlist, &[track]).await;
    sqlx::query("UPDATE playlists SET conflict_mode = 'gana_proveedor' WHERE id = ?")
        .bind(playlist)
        .execute(&pool)
        .await
        .expect("modo de solo lectura");
    let provider = FakePlaylistWriteProvider::new();

    assert!(
        enqueue_after_local_save(&pool, playlist, Some(NOW))
            .await
            .expect("guardar")
            .is_empty(),
        "gana_proveedor no encola"
    );
    assert!(get_queue_entry(&pool, playlist, account)
        .await
        .unwrap()
        .is_none());

    let report = push_playlist(&pool, &provider, playlist, account, NOW)
        .await
        .expect("push");
    assert_eq!(
        report.status,
        PushReportStatus::Skipped(PushSkip::ProviderWins)
    );
    assert!(provider.calls().is_empty(), "no se abrió el proveedor");
}

#[tokio::test]
async fn rate_limited_backs_off_and_the_retry_adds_no_duplicates() {
    let pool = migrated_pool().await;
    let (account, service_id) = seed_fake_account(&pool).await;
    let first = seed_track(&pool, service_id, "fake-track-1").await;
    let second = seed_track(&pool, service_id, "fake-track-2").await;
    let playlist = seed_local_playlist(&pool, "Mix", &[first]).await;
    let provider = FakePlaylistWriteProvider::new();
    publish_local_playlist(&pool, &provider, playlist, account, NOW)
        .await
        .expect("publicar");

    append_tracks(&pool, playlist, &[second]).await;
    enqueue_after_local_save(&pool, playlist, Some(NOW))
        .await
        .expect("encolar");
    provider.schedule_failure(
        PlaylistWriteOperation::AddTracks,
        PlaylistWriteErrorKind::RateLimited,
    );

    let reports = drain_push_queue(&pool, &provider, account, NOW, 10)
        .await
        .expect("primer intento");
    let expected_next = "2026-01-01 00:00:30";
    assert_eq!(
        reports[0].status,
        PushReportStatus::Retry {
            next_attempt_at: expected_next.to_string(),
            error_kind: PlaylistWriteErrorKind::RateLimited,
        }
    );
    let entry = get_queue_entry(&pool, playlist, account)
        .await
        .unwrap()
        .expect("sigue en cola");
    assert_eq!(entry.attempts, 1);
    assert_eq!(entry.next_attempt_at, expected_next);
    let state = get_push_state(&pool, playlist, account)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(state.status_kind(), PushStatus::Error);
    assert!(state.last_error.expect("causa").contains("rate_limited"));

    assert!(
        drain_push_queue(&pool, &provider, account, NOW, 10)
            .await
            .expect("antes del vencimiento")
            .is_empty(),
        "el backoff no se salta"
    );

    let reports = drain_push_queue(&pool, &provider, account, expected_next, 10)
        .await
        .expect("reintento");
    assert_eq!(
        reports[0].status,
        PushReportStatus::Pushed {
            added: 1,
            renamed: false
        }
    );
    let remote = provider.playlist("fake-playlist-1").expect("remota");
    assert_eq!(remote.items.len(), 2, "ni pierde ni duplica ocurrencias");
    assert_eq!(
        get_push_state(&pool, playlist, account)
            .await
            .unwrap()
            .unwrap()
            .status_kind(),
        PushStatus::Synced
    );
}

#[tokio::test]
async fn a_missing_remote_playlist_is_orphaned_and_preserved() {
    let pool = migrated_pool().await;
    let (account, service_id) = seed_fake_account(&pool).await;
    let track = seed_track(&pool, service_id, "fake-track-1").await;
    let playlist = seed_remote_source(&pool, account, "missing-remote", Some(&[])).await;
    append_tracks(&pool, playlist, &[track]).await;
    enqueue_after_local_save(&pool, playlist, Some(NOW))
        .await
        .expect("encolar");
    let provider = FakePlaylistWriteProvider::new();

    let reports = drain_push_queue(&pool, &provider, account, NOW, 10)
        .await
        .expect("drenar");
    assert_eq!(reports[0].status, PushReportStatus::Orphaned);
    assert_eq!(provider.calls().len(), 1, "no se reintenta sola");

    let preserved: (Option<String>, Option<i64>) =
        sqlx::query_as("SELECT deleted_at, account_id FROM playlists WHERE id = ?")
            .bind(playlist)
            .fetch_one(&pool)
            .await
            .expect("la playlist se conserva");
    assert_eq!(preserved, (None, Some(account)));

    let source: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM playlist_sources
         WHERE playlist_id = ? AND account_id = ? AND service_playlist_id = 'missing-remote'",
    )
    .bind(playlist)
    .bind(account)
    .fetch_one(&pool)
    .await
    .expect("la fuente se conserva");
    assert_eq!(source, 1);

    let state = get_push_state(&pool, playlist, account)
        .await
        .unwrap()
        .expect("estado");
    assert_eq!(state.status_kind(), PushStatus::Error);
    assert!(is_orphan_error(state.last_error.as_deref()));
    assert!(get_queue_entry(&pool, playlist, account)
        .await
        .unwrap()
        .is_none());

    assert!(
        enqueue_after_local_save(&pool, playlist, Some(LATER))
            .await
            .expect("guardar tras huérfana")
            .is_empty(),
        "una huérfana no vuelve a encolar"
    );
    assert_eq!(
        push_playlist(&pool, &provider, playlist, account, LATER)
            .await
            .expect("push de huérfana")
            .status,
        PushReportStatus::Skipped(PushSkip::Orphaned)
    );
    assert_eq!(provider.calls().len(), 1);
}

#[tokio::test]
async fn remote_delete_needs_explicit_confirmation() {
    let pool = migrated_pool().await;
    let (account, service_id) = seed_fake_account(&pool).await;
    let track = seed_track(&pool, service_id, "fake-track-1").await;
    let playlist = seed_local_playlist(&pool, "Mix", &[track]).await;
    let provider = FakePlaylistWriteProvider::new();
    publish_local_playlist(&pool, &provider, playlist, account, NOW)
        .await
        .expect("publicar");
    let calls_before = provider.calls().len();

    let error = delete_remote_playlist(&pool, playlist, account, false)
        .await
        .expect_err("sin confirmación no se borra");
    assert!(error.contains("confirmación"), "{error}");
    assert_eq!(provider.calls().len(), calls_before);

    let error = delete_remote_playlist(&pool, playlist, account, true)
        .await
        .expect_err("el adaptador no expone borrado");
    assert!(error.contains("no expone borrado"), "{error}");
    assert_eq!(provider.calls().len(), calls_before);
    assert_eq!(provider.playlist_count(), 1, "la remota sigue intacta");

    let sources: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM playlist_sources WHERE playlist_id = ?")
            .bind(playlist)
            .fetch_one(&pool)
            .await
            .expect("fuente");
    assert_eq!(sources, 1);
}

#[test]
fn backoff_doubles_and_stops_at_the_attempt_budget() {
    assert_eq!(retry_delay_seconds(1), Some(PUSH_BACKOFF_BASE_SECONDS));
    assert_eq!(retry_delay_seconds(2), Some(PUSH_BACKOFF_BASE_SECONDS * 2));
    assert_eq!(retry_delay_seconds(3), Some(PUSH_BACKOFF_BASE_SECONDS * 4));
    assert_eq!(
        retry_delay_seconds(PUSH_MAX_ATTEMPTS - 1),
        Some(PUSH_BACKOFF_BASE_SECONDS << (PUSH_MAX_ATTEMPTS - 2))
    );
    assert!(retry_delay_seconds(PUSH_MAX_ATTEMPTS - 1).unwrap() <= PUSH_BACKOFF_MAX_SECONDS);
    assert_eq!(retry_delay_seconds(PUSH_MAX_ATTEMPTS), None);
    assert_eq!(retry_delay_seconds(0), None);
}

#[test]
fn push_modes_and_orphan_markers_are_stable() {
    assert_eq!(PushMode::parse("push"), Some(PushMode::Push));
    assert_eq!(PushMode::parse("off"), Some(PushMode::Off));
    assert!(!is_orphan_error(None));
    assert!(!is_orphan_error(Some("429 Too Many Requests")));
    assert!(is_orphan_error(Some(&format!(
        "{ORPHAN_ERROR_PREFIX}el proveedor no la tiene"
    ))));
}

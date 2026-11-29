//! M03a (#423): preview por colección, preflight bloqueante y paginación con
//! cursor estable sobre `:memory:` y fixtures. Todo el archivo comprueba una
//! condición del ticket: los conteos no escriben, el preflight devuelve el
//! motivo y la página no materializa el universo.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite, SqlitePool};

use syncify_tauri_lib::commands::migration::{
    cancel_migration_preview, preview_migration_page, start_migration,
};
use syncify_tauri_lib::models::MigrationOptions;
use syncify_tauri_lib::services::migration_preview::{
    count_migration_source_collections, parse_preview_collections, preflight_migration,
    preview_migration_page as preview_page_core, preview_migration_summary,
    MigrationCollectionCount, MigrationPreviewDestination, MigrationPreviewRequest,
    MissingDestinationAccount,
};
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn setup_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory database");
    MIGRATOR.run(&pool).await.expect("Failed to run migrations");
    pool
}

async fn setup_db_through(max_version: i64) -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    let migrator = Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|migration| migration.version <= max_version)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    migrator.run(&pool).await.expect("migrations through 0112");
    pool
}

fn test_app(pool: SqlitePool) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
    });
    app
}

fn options(create_playlists: bool) -> MigrationOptions {
    MigrationOptions {
        match_threshold: 0.8,
        skip_unmatched: true,
        create_playlists,
        merge_existing: false,
        download_matched: false,
    }
}

async fn seed_services(pool: &SqlitePool) {
    sqlx::query(
        "INSERT OR IGNORE INTO services (id, name) VALUES (1, 'spotify'), (2, 'qobuz'), (3, 'soundcloud')",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// Inserta `count` pistas de spotify con identidad de servicio y artista. El
/// trigger 0086 las refleja en `library_items`, que es lo que lee el preview.
async fn seed_tracks(pool: &SqlitePool, count: i64) {
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Preview Artist') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query(
        r#"WITH RECURSIVE seq(value) AS (
               SELECT 1 UNION ALL SELECT value + 1 FROM seq WHERE value < ?
           )
           INSERT INTO tracks (title, duration_ms)
           SELECT 'Preview Track ' || value, 200000 FROM seq"#,
    )
    .bind(count)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) SELECT id, ?, 'primary' FROM tracks",
    )
    .bind(artist_id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id)
         SELECT id, 1, 'sp-' || id FROM tracks",
    )
    .execute(pool)
    .await
    .unwrap();
}

/// Fixture de colecciones: 5 pistas, 2 álbumes favoritos, 2 artistas seguidos y
/// 1 playlist de origen. Los álbumes/artistas usan el espejo de servicio (la
/// lectura sin cuenta explícita).
async fn seed_collections(pool: &SqlitePool) -> (i64, i64) {
    seed_services(pool).await;
    seed_tracks(pool, 5).await;

    sqlx::query(
        "INSERT INTO albums (title, is_favorite, spotify_id) VALUES
             ('Favorite Album A', 1, 'sp-alb-a'),
             ('Favorite Album B', 1, 'sp-alb-b'),
             ('Not Favorite', 0, 'sp-alb-c')",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO artists (name, is_favorite, spotify_id) VALUES
             ('Followed Artist A', 1, 'sp-art-a'),
             ('Followed Artist B', 1, 'sp-art-b'),
             ('Not Followed', 0, 'sp-art-c')",
    )
    .execute(pool)
    .await
    .unwrap();

    let spotify_account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, email, credentials_json, is_active)
         VALUES (1, 'preview@test.dev', '{}', 1) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let qobuz_account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, email, credentials_json, is_active)
         VALUES (2, 'qobuz-preview@test.dev', '{\"user_auth_token\":\"token\"}', 1) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();

    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, external_id, name, source_service)
         VALUES (?, 'pl-preview', 'Preview Playlist', 'spotify') RETURNING id",
    )
    .bind(spotify_account)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_tracks (playlist_id, track_id, position)
         SELECT ?, id, ROW_NUMBER() OVER (ORDER BY id) FROM tracks LIMIT 2",
    )
    .bind(playlist_id)
    .execute(pool)
    .await
    .unwrap();

    (spotify_account, qobuz_account)
}

fn summary_request(
    collections: Vec<&str>,
    destinations: Vec<MigrationPreviewDestination>,
) -> MigrationPreviewRequest {
    MigrationPreviewRequest {
        source_service: "spotify".to_string(),
        source_account_id: None,
        playlist_ids: None,
        collections: collections
            .into_iter()
            .map(|name| parse_preview_collections(Some(&[name.to_string()])).unwrap()[0])
            .collect(),
        destinations,
    }
}

fn destination(service: &str, account_id: Option<i64>) -> MigrationPreviewDestination {
    MigrationPreviewDestination {
        service: service.to_string(),
        account_id,
    }
}

fn count_for(counts: &[MigrationCollectionCount], collection: &str) -> i64 {
    counts
        .iter()
        .find(|count| format!("{:?}", count.collection).eq_ignore_ascii_case(collection))
        .map(|count| count.total)
        .unwrap_or_else(|| panic!("collection {collection} is missing from {counts:?}"))
}

// ============================================================================
// Conteos por colección y por destino, sin escribir
// ============================================================================

#[tokio::test]
async fn test_preview_counts_every_collection_and_destination_without_writing() {
    let pool = setup_test_db().await;
    let (_, qobuz_account) = seed_collections(&pool).await;

    let counts = count_migration_source_collections(&pool, "spotify", None, None)
        .await
        .expect("counts");
    assert_eq!(count_for(&counts, "Tracks"), 5, "all spotify tracks");
    assert_eq!(count_for(&counts, "Albums"), 2, "favorite albums only");
    assert_eq!(count_for(&counts, "Artists"), 2, "followed artists only");
    assert_eq!(count_for(&counts, "Playlists"), 1, "source playlists");

    let request = summary_request(
        vec!["tracks", "albums"],
        vec![
            destination("qobuz", Some(qobuz_account)),
            destination("soundcloud", None),
        ],
    );
    let summary = preview_migration_summary(&pool, &request)
        .await
        .expect("summary");

    assert_eq!(summary.collections.len(), 4, "the four collections count");
    let qobuz = summary
        .destinations
        .iter()
        .find(|destination| destination.destination_service == "qobuz")
        .expect("qobuz projection");
    assert_eq!(qobuz.total, 7, "qobuz receives tracks + albums");
    assert!(qobuz.collections.iter().all(|cell| cell.supported));

    let soundcloud = summary
        .destinations
        .iter()
        .find(|destination| destination.destination_service == "soundcloud")
        .expect("soundcloud projection");
    assert_eq!(soundcloud.total, 5, "soundcloud receives tracks only");
    let albums = soundcloud
        .collections
        .iter()
        .find(|cell| format!("{:?}", cell.collection) == "Albums")
        .expect("albums cell");
    assert!(!albums.supported);
    assert_eq!(albums.total, 0, "unsupported collection is not promised");
    assert!(albums
        .reason
        .as_deref()
        .unwrap_or("")
        .contains("does not support"));

    // Ningún conteo ni proyección crea job o ítem: el preview es de solo
    // lectura.
    let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM migration_jobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    let items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM migration_items")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((jobs, items), (0, 0), "preview must not write");
}

// ============================================================================
// Preflight: esquema, credenciales y capacidades
// ============================================================================

#[tokio::test]
async fn test_preflight_is_ready_for_a_supported_destination_with_credentials() {
    let pool = setup_test_db().await;
    let (_, qobuz_account) = seed_collections(&pool).await;
    let request = summary_request(
        vec!["tracks", "albums", "artists", "playlists"],
        vec![destination("qobuz", Some(qobuz_account))],
    );
    let report = preflight_migration(
        &pool,
        &request,
        &options(true),
        MissingDestinationAccount::Block,
    )
    .await
    .expect("preflight");

    assert!(
        report.ready,
        "qobuz covers the four collections: {report:?}"
    );
    assert!(report.schema_version >= 113);
    assert!(report.schema_issues.is_empty());
    assert!(report.destinations[0].ready);
}

#[tokio::test]
async fn test_preflight_blocks_an_unsupported_collection_with_a_readable_reason() {
    let pool = setup_test_db().await;
    seed_collections(&pool).await;
    let request = summary_request(
        vec!["tracks", "albums"],
        vec![destination("soundcloud", None)],
    );
    let report = preflight_migration(
        &pool,
        &request,
        &options(false),
        MissingDestinationAccount::Block,
    )
    .await
    .expect("preflight");

    assert!(!report.ready);
    assert!(
        report
            .reason()
            .contains("does not support the 'albums' collection"),
        "reason: {}",
        report.reason()
    );
}

#[tokio::test]
async fn test_preflight_blocks_missing_destination_credentials_and_start_creates_no_job() {
    let pool = setup_test_db().await;
    let (_, qobuz_account) = seed_collections(&pool).await;
    sqlx::query("UPDATE accounts SET credentials_json = NULL, credentials = NULL WHERE id = ?")
        .bind(qobuz_account)
        .execute(&pool)
        .await
        .unwrap();

    let request = summary_request(
        vec!["tracks"],
        vec![destination("qobuz", Some(qobuz_account))],
    );
    let report = preflight_migration(
        &pool,
        &request,
        &options(false),
        MissingDestinationAccount::Block,
    )
    .await
    .expect("preflight");
    assert!(!report.ready);
    assert!(
        report.reason().contains("has no stored credentials"),
        "reason: {}",
        report.reason()
    );

    let app = test_app(pool.clone());
    let error = start_migration(
        app.handle().clone(),
        app.state::<AppState>(),
        "spotify".to_string(),
        "qobuz".to_string(),
        None,
        options(false),
        None,
        Some(qobuz_account),
        Some(vec!["tracks".to_string()]),
    )
    .await
    .expect_err("the blocked preflight must not start the job");
    assert!(
        error.contains("Migration preflight failed") && error.contains("credentials"),
        "error: {error}"
    );
    let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM migration_jobs")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(jobs, 0, "the job row is never created");
}

#[tokio::test]
async fn test_preflight_blocks_without_a_connected_destination_account() {
    let pool = setup_test_db().await;
    seed_services(&pool).await;
    let request = summary_request(vec!["tracks"], vec![destination("qobuz", None)]);
    let report = preflight_migration(
        &pool,
        &request,
        &options(false),
        MissingDestinationAccount::Block,
    )
    .await
    .expect("preflight");

    assert!(!report.ready);
    assert!(
        report
            .reason()
            .to_lowercase()
            .contains("no connected qobuz account"),
        "reason: {}",
        report.reason()
    );
}

#[tokio::test]
async fn test_preflight_blocks_a_schema_without_item_kinds_and_job_collections() {
    let pool = setup_db_through(112).await;
    let request = summary_request(vec!["tracks"], vec![destination("qobuz", None)]);
    let report = preflight_migration(
        &pool,
        &request,
        &options(false),
        MissingDestinationAccount::Block,
    )
    .await
    .expect("preflight");

    assert!(!report.ready);
    assert_eq!(report.schema_version, 112);
    assert!(
        report.reason().contains("older than v113"),
        "reason: {}",
        report.reason()
    );
    assert!(
        report.reason().contains("migration_items.kind")
            || report.reason().contains("migration_jobs.collections"),
        "the missing columns are named: {}",
        report.reason()
    );
}

// ============================================================================
// Paginación estable y cancelable
// ============================================================================

fn page_request(collections: Vec<&str>) -> MigrationPreviewRequest {
    MigrationPreviewRequest {
        source_service: "spotify".to_string(),
        source_account_id: None,
        playlist_ids: None,
        collections: collections
            .into_iter()
            .map(|name| parse_preview_collections(Some(&[name.to_string()])).unwrap()[0])
            .collect(),
        destinations: vec![destination("qobuz", None)],
    }
}

#[tokio::test]
async fn test_preview_pages_with_a_stable_cursor_without_loading_the_universe() {
    let pool = setup_test_db().await;
    seed_services(&pool).await;
    seed_tracks(&pool, 250).await;
    let request = page_request(vec!["tracks"]);
    let cancel = AtomicBool::new(false);

    let mut cursor = None;
    let mut seen: Vec<String> = Vec::new();
    let mut pages = 0usize;
    loop {
        let page = preview_page_core(&pool, &request, cursor.as_deref(), Some(40), &cancel)
            .await
            .expect("page");
        assert!(page.items.len() <= 40, "the page never exceeds its limit");
        if pages == 0 {
            assert_eq!(page.counts.len(), 4, "first page carries the counts");
            assert_eq!(count_for(&page.counts, "Tracks"), 250);
        }
        seen.extend(page.items.into_iter().map(|item| item.external_id));
        pages += 1;
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(seen.len(), 250, "every track is seen exactly once");
    assert_eq!(pages, 7, "250 tracks in pages of 40");
    let unique: std::collections::HashSet<&String> = seen.iter().collect();
    assert_eq!(unique.len(), seen.len(), "the cursor does not repeat rows");
}

#[tokio::test]
async fn test_preview_cursor_survives_an_insert_between_pages() {
    let pool = setup_test_db().await;
    seed_services(&pool).await;
    seed_tracks(&pool, 60).await;
    let request = page_request(vec!["tracks"]);
    let cancel = AtomicBool::new(false);

    let first = preview_page_core(&pool, &request, None, Some(20), &cancel)
        .await
        .expect("first page");
    let cursor = first.next_cursor.expect("more pages");
    let mut seen: Vec<String> = first
        .items
        .into_iter()
        .map(|item| item.external_id)
        .collect();

    // A row appended after the cursor is new source data; it may appear at the
    // end, but it must not shift or repeat the rows already read.
    sqlx::query("INSERT INTO tracks (title, duration_ms) VALUES ('Late Track', 200000)")
        .execute(&pool)
        .await
        .unwrap();
    let late_id: i64 = sqlx::query_scalar("SELECT MAX(id) FROM tracks")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role)
         SELECT ?, id, 'primary' FROM artists WHERE name = 'Preview Artist'",
    )
    .bind(late_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 1, 'sp-late')",
    )
    .bind(late_id)
    .execute(&pool)
    .await
    .unwrap();

    let mut cursor = Some(cursor);
    while let Some(current) = cursor {
        let page = preview_page_core(&pool, &request, Some(&current), Some(20), &cancel)
            .await
            .expect("next page");
        seen.extend(page.items.into_iter().map(|item| item.external_id));
        cursor = page.next_cursor;
    }

    assert_eq!(seen.len(), 61, "the late row is appended, not lost");
    let unique: std::collections::HashSet<&String> = seen.iter().collect();
    assert_eq!(unique.len(), seen.len(), "no row is read twice");
    assert!(seen.iter().any(|id| id == "sp-late"));
}

#[tokio::test]
async fn test_preview_cancels_between_pages() {
    let pool = setup_test_db().await;
    seed_services(&pool).await;
    seed_tracks(&pool, 120).await;
    let request = page_request(vec!["tracks"]);
    let cancel = AtomicBool::new(false);

    let first = preview_page_core(&pool, &request, None, Some(25), &cancel)
        .await
        .expect("first page");
    assert_eq!(first.items.len(), 25);
    let cursor = first.next_cursor.expect("more pages");

    cancel.store(true, Ordering::Relaxed);
    let cancelled = preview_page_core(&pool, &request, Some(&cursor), Some(25), &cancel)
        .await
        .expect("cancelled page");
    assert!(cancelled.cancelled);
    assert!(cancelled.items.is_empty(), "cancelling reads no more rows");
    assert!(cancelled.next_cursor.is_none());
}

#[tokio::test]
async fn test_preview_30k_pages_without_materializing_the_universe() {
    let pool = setup_test_db().await;
    seed_services(&pool).await;
    seed_tracks(&pool, 30_000).await;
    let request = page_request(vec!["tracks"]);
    let cancel = AtomicBool::new(false);

    let mut cursor = None;
    let mut total = 0usize;
    let mut pages = 0usize;
    loop {
        let page = preview_page_core(&pool, &request, cursor.as_deref(), Some(500), &cancel)
            .await
            .expect("page");
        assert!(page.items.len() <= 500);
        total += page.items.len();
        pages += 1;
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(total, 30_000);
    assert_eq!(pages, 60, "30k in pages of 500");
}

// ============================================================================
// IPC: el comando de preview usa el mismo cursor y el registro de cancelación
// ============================================================================

#[tokio::test]
async fn test_ipc_preview_pages_and_cancels_through_the_command() {
    let pool = setup_test_db().await;
    seed_services(&pool).await;
    seed_tracks(&pool, 80).await;
    let app = test_app(pool.clone());

    let first = preview_migration_page(
        app.state::<AppState>(),
        "spotify".to_string(),
        vec![destination("qobuz", None)],
        None,
        Some(vec!["tracks".to_string()]),
        None,
        None,
        Some(20),
        Some("ipc-preview".to_string()),
    )
    .await
    .expect("first IPC page");
    assert_eq!(first.items.len(), 20);
    let cursor = first.next_cursor.expect("more pages");

    assert!(
        cancel_migration_preview("ipc-preview".to_string())
            .await
            .expect("cancel command"),
        "the preview session is registered"
    );

    let cancelled = preview_migration_page(
        app.state::<AppState>(),
        "spotify".to_string(),
        vec![destination("qobuz", None)],
        None,
        Some(vec!["tracks".to_string()]),
        None,
        Some(cursor),
        Some(20),
        Some("ipc-preview".to_string()),
    )
    .await
    .expect("cancelled IPC page");
    assert!(cancelled.cancelled);
    assert!(cancelled.items.is_empty());
}

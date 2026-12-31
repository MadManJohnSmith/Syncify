//! Regression tests for migration 0173 (`idx_migration_items_job_kind_source`)
//! and in-memory `migration_items.id` reuse across `execute_migration_job` and
//! `resume_migration_job_inner`.

use std::collections::HashSet;
use std::sync::Arc;

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Row, SqlitePool};

use syncify_tauri_lib::commands::migration::{
    resume_migration_job_with_gateway, run_album_collection, run_artist_collection,
    run_track_collection, start_migration, AlbumTransferGateway, ArtistTransferGateway,
    MigrationCounters, MigrationSourceAlbum, MigrationSourceArtist, MigrationSourceTrack,
    TrackTransferGateway,
};
use syncify_tauri_lib::models::MigrationOptions;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;

async fn setup_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory database");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");

    pool
}

fn test_app(pool: SqlitePool) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app
}

fn default_options() -> MigrationOptions {
    MigrationOptions {
        match_threshold: 0.8,
        skip_unmatched: false,
        create_playlists: false,
        merge_existing: false,
        download_matched: false,
    }
}

struct FakeGateway;

impl TrackTransferGateway for FakeGateway {
    async fn existing_tracks(&self) -> Result<HashSet<String>, String> {
        Ok(HashSet::new())
    }

    async fn match_track(
        &self,
        _isrc: Option<&str>,
        title: &str,
        _artist: &str,
    ) -> (f64, &'static str, Option<String>, Option<String>) {
        (1.0, "isrc", Some(format!("qb-{title}")), None)
    }

    async fn write_track(&self, _dest_track_id: &str) -> Result<(), String> {
        Ok(())
    }
}

impl AlbumTransferGateway for FakeGateway {
    async fn existing_albums(&self) -> Result<HashSet<String>, String> {
        Ok(HashSet::new())
    }

    async fn match_album(
        &self,
        album: &MigrationSourceAlbum,
    ) -> Result<Option<(String, f64, &'static str)>, String> {
        Ok(Some((format!("qb-{}", album.external_id), 1.0, "upc")))
    }

    async fn write_album(&self, _dest_album_id: &str) -> Result<(), String> {
        Ok(())
    }
}

impl ArtistTransferGateway for FakeGateway {
    async fn existing_artists(&self) -> Result<HashSet<String>, String> {
        Ok(HashSet::new())
    }

    async fn match_artist(
        &self,
        artist: &MigrationSourceArtist,
    ) -> Result<Option<(String, f64, &'static str)>, String> {
        Ok(Some((format!("qb-{}", artist.external_id), 1.0, "name")))
    }

    async fn write_artist(&self, _dest_artist_id: &str) -> Result<(), String> {
        Ok(())
    }
}

async fn explain_details(pool: &SqlitePool, sql: &str) -> Vec<String> {
    let rows = sqlx::query(&format!("EXPLAIN QUERY PLAN {sql}"))
        .fetch_all(pool)
        .await
        .expect("EXPLAIN QUERY PLAN must succeed");
    rows.into_iter()
        .map(|row| row.get::<String, _>("detail"))
        .collect()
}

/// Acceptance criterion 1: `EXPLAIN QUERY PLAN` on the `NOT EXISTS` subquery
/// and `find_migration_item_id` confirms SQLite uses
/// `idx_migration_items_job_kind_source` as a covering index.
#[tokio::test]
async fn migration_items_identity_queries_use_composite_covering_index() {
    let pool = setup_test_db().await;

    let index_exists: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_migration_items_job_kind_source'",
    )
    .fetch_optional(&pool)
    .await
    .unwrap();
    assert_eq!(
        index_exists.as_deref(),
        Some("idx_migration_items_job_kind_source"),
        "migration 0173 must create idx_migration_items_job_kind_source"
    );

    let queries = [
        // Track NOT EXISTS subquery (`source_playlist_id IS ?`)
        "SELECT 1 FROM migration_items WHERE job_id = 'j1' AND kind = 'track' AND source_track_id = 'sp-1' AND source_playlist_id IS 'pl-1'",
        // Album/artist NOT EXISTS subquery (`source_playlist_id IS NULL`)
        "SELECT 1 FROM migration_items WHERE job_id = 'j1' AND kind = 'album' AND source_track_id = 'sp-alb-1' AND source_playlist_id IS NULL",
        // find_migration_item_id / fallback SELECT id ORDER BY id LIMIT 1
        "SELECT id FROM migration_items WHERE job_id = 'j1' AND kind = 'track' AND source_track_id = 'sp-1' AND source_playlist_id IS 'pl-1' ORDER BY id LIMIT 1",
        "SELECT id FROM migration_items WHERE job_id = 'j1' AND kind = 'artist' AND source_track_id = 'sp-art-1' AND source_playlist_id IS NULL ORDER BY id LIMIT 1",
    ];

    for query in queries {
        let details = explain_details(&pool, query).await;
        let joined = details.join(" | ");
        assert!(
            joined.contains("USING COVERING INDEX idx_migration_items_job_kind_source"),
            "Expected covering index idx_migration_items_job_kind_source for `{query}`, got: {joined}"
        );
        assert!(
            !joined.contains("idx_migration_items_job_kind "),
            "Query must not fall back to idx_migration_items_job_kind: {joined}"
        );
    }
}

/// Acceptance criterion 3 (part 1): `execute_migration_job` (via `start_migration`)
/// preserves distinct `migration_items.id` rows for duplicate `source_track_id`
/// entries across different playlists.
#[tokio::test]
async fn execute_migration_job_preserves_distinct_ids_for_duplicate_track_across_playlists() {
    let pool = setup_test_db().await;

    sqlx::query("INSERT OR IGNORE INTO services (id, name) VALUES (1, 'spotify'), (2, 'qobuz')")
        .execute(&pool)
        .await
        .unwrap();
    let album_id: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Shared Album') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Shared Artist') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms) VALUES ('Shared Song', ?, 180000) RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 1, 'sp-shared')",
    )
    .bind(track_id)
    .execute(&pool)
    .await
    .unwrap();

    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, email, credentials_json, is_active) VALUES (1, 'dup@test.dev', '{}', 1) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let pl_a: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, external_id, name, source_service) VALUES (?, 'pl-a', 'Playlist A', 'spotify') RETURNING id",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let pl_b: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, external_id, name, source_service) VALUES (?, 'pl-b', 'Playlist B', 'spotify') RETURNING id",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 1), (?, ?, 1)",
    )
    .bind(pl_a)
    .bind(track_id)
    .bind(pl_b)
    .bind(track_id)
    .execute(&pool)
    .await
    .unwrap();

    let app = test_app(pool.clone());
    let job_id = start_migration(
        app.handle().clone(),
        app.state::<AppState>(),
        "spotify".to_string(),
        "qobuz".to_string(),
        Some(vec!["pl-a".to_string(), "pl-b".to_string()]),
        default_options(),
        None,
        None,
        None,
    )
    .await
    .expect("start_migration must succeed");

    let rows: Vec<(i64, String, Option<String>, String)> = sqlx::query_as(
        "SELECT id, source_track_id, source_playlist_id, status FROM migration_items WHERE job_id = ? ORDER BY id",
    )
    .bind(&job_id)
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(
        rows.len(),
        2,
        "same track in two playlists produces two rows"
    );
    assert_ne!(
        rows[0].0, rows[1].0,
        "each playlist occurrence has a distinct row id"
    );
    assert_eq!(rows[0].1, "sp-shared");
    assert_eq!(rows[1].1, "sp-shared");
    assert_eq!(rows[0].2.as_deref(), Some("pl-a"));
    assert_eq!(rows[1].2.as_deref(), Some("pl-b"));
    assert_ne!(rows[0].3, "pending", "first occurrence must be processed");
    assert_ne!(rows[1].3, "pending", "second occurrence must be processed");
}

/// Acceptance criterion 3 (part 2): `resume_migration_job_inner` reuses loaded
/// `MigrationItem.id` values in memory for tracks (including duplicate
/// `source_track_id` across playlists and duplicate-key rows), albums, and
/// artists without re-running per-item upsert/lookup queries.
///
/// If ID reuse were removed and the runner fell back to
/// `SELECT id ... ORDER BY id LIMIT 1`, the second duplicate-key row would never
/// be addressed and `resume_migration_job_inner` would fail with non-terminal items.
#[tokio::test]
async fn resume_migration_job_reuses_loaded_item_ids_for_playlist_duplicates_and_collections() {
    let pool = setup_test_db().await;

    let options_json = serde_json::to_string(&default_options()).unwrap();
    sqlx::query(
        r#"INSERT INTO migration_jobs
               (id, source_service, destination_service, options, status,
                total_items, completed_items, failed_items, collections)
           VALUES ('resume-reuse-job', 'spotify', 'qobuz', ?, 'running',
                   5, 0, 0, '["tracks","albums","artists"]')"#,
    )
    .bind(&options_json)
    .execute(&pool)
    .await
    .unwrap();

    // Two distinct playlists with the same source_track_id, plus a second row
    // with the same (source_track_id, source_playlist_id) key: only in-memory
    // ID reuse updates both rows instead of resolving both to ORDER BY id LIMIT 1.
    sqlx::query(
        r#"INSERT INTO migration_items
               (job_id, kind, source_track_id, source_track_title, source_track_artist,
                source_playlist_id, source_playlist_name, status)
           VALUES ('resume-reuse-job', 'track', 'sp-dup', 'Dup Song', 'Artist', 'pl-1', 'PL 1', 'pending'),
                  ('resume-reuse-job', 'track', 'sp-dup', 'Dup Song', 'Artist', 'pl-2', 'PL 2', 'pending'),
                  ('resume-reuse-job', 'track', 'sp-dup', 'Dup Song', 'Artist', 'pl-2', 'PL 2', 'pending'),
                  ('resume-reuse-job', 'album', 'sp-alb', 'Alb', 'Artist', NULL, NULL, 'pending'),
                  ('resume-reuse-job', 'artist', 'sp-art', 'Artist', 'Artist', NULL, NULL, 'pending')"#,
    )
    .execute(&pool)
    .await
    .unwrap();

    // Guard against any INSERT into migration_items during resume.
    sqlx::query(
        r#"CREATE TRIGGER forbid_resume_migration_item_inserts
           BEFORE INSERT ON migration_items
           BEGIN
               SELECT RAISE(ABORT, 'resume_migration_job_inner must not insert migration_items');
           END"#,
    )
    .execute(&pool)
    .await
    .unwrap();

    let app = test_app(pool.clone());
    resume_migration_job_with_gateway(&pool, app.handle(), "resume-reuse-job", &FakeGateway)
        .await
        .expect("resume_migration_job_with_gateway must reuse loaded item IDs and succeed");

    let rows: Vec<(i64, String, String, Option<String>, String)> = sqlx::query_as(
        "SELECT id, kind, source_track_id, source_playlist_id, status FROM migration_items WHERE job_id = 'resume-reuse-job' ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(rows.len(), 5);
    let unique_ids: HashSet<i64> = rows.iter().map(|r| r.0).collect();
    assert_eq!(unique_ids.len(), 5, "all 5 rows must have distinct IDs");
    // Row 1 writes the track to the destination; rows 2 and 3 target the same
    // destination track ID and therefore resolve to `preexisting` under M05's
    // no-duplicate rule. All 5 rows must reach a terminal status via their own
    // in-memory ID.
    let expected_statuses = [
        "transferred",
        "preexisting",
        "preexisting",
        "transferred",
        "transferred",
    ];
    for (row, expected_status) in rows.iter().zip(expected_statuses.iter()) {
        assert_eq!(
            row.4, *expected_status,
            "row {} ({}, playlist {:?}) must reach terminal status via its own in-memory ID",
            row.0, row.1, row.3
        );
    }

    let (status, completed, skipped): (String, i64, i64) = sqlx::query_as(
        "SELECT status, completed_items, skipped_items FROM migration_jobs WHERE id = 'resume-reuse-job'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "completed");
    assert_eq!(completed, 5);
    assert_eq!(skipped, 0);
}

/// Requirement 5: Standalone public runners continue to work via the indexed
/// upsert fallback when called without preinserted IDs.
#[tokio::test]
async fn standalone_collection_runners_still_work_without_preinsertion() {
    let pool = setup_test_db().await;
    let options = default_options();
    let options_json = serde_json::to_string(&options).unwrap();

    sqlx::query(
        r#"INSERT INTO migration_jobs
               (id, source_service, destination_service, options, status,
                total_items, collections)
           VALUES ('standalone-job', 'spotify', 'qobuz', ?, 'running',
                   4, '["tracks","albums","artists"]')"#,
    )
    .bind(&options_json)
    .execute(&pool)
    .await
    .unwrap();

    let tracks = vec![
        MigrationSourceTrack {
            external_id: "sp-t1".to_string(),
            title: "Song".to_string(),
            artist: "Artist".to_string(),
            album: None,
            duration_ms: None,
            playlist_id: Some("pl-1".to_string()),
            playlist_name: Some("PL 1".to_string()),
        },
        MigrationSourceTrack {
            external_id: "sp-t1".to_string(),
            title: "Song".to_string(),
            artist: "Artist".to_string(),
            album: None,
            duration_ms: None,
            playlist_id: Some("pl-2".to_string()),
            playlist_name: Some("PL 2".to_string()),
        },
    ];
    let albums = vec![MigrationSourceAlbum {
        external_id: "sp-a1".to_string(),
        title: "Album".to_string(),
        artist: "Artist".to_string(),
        upc: None,
        total_tracks: None,
    }];
    let artists = vec![MigrationSourceArtist {
        external_id: "sp-r1".to_string(),
        name: "Artist".to_string(),
    }];

    let app = test_app(pool.clone());
    let mut counters = MigrationCounters::default();
    let started_at = std::time::Instant::now();

    assert!(!run_track_collection(
        &pool,
        app.handle(),
        "standalone-job",
        "qobuz",
        None,
        &tracks,
        &FakeGateway,
        &options,
        &mut counters,
        0,
        4,
        started_at,
    )
    .await
    .expect("standalone run_track_collection"));
    assert!(!run_album_collection(
        &pool,
        app.handle(),
        "standalone-job",
        "spotify",
        "qobuz",
        None,
        &albums,
        &FakeGateway,
        &options,
        &mut counters,
        2,
        4,
        started_at,
    )
    .await
    .expect("standalone run_album_collection"));
    assert!(!run_artist_collection(
        &pool,
        app.handle(),
        "standalone-job",
        "spotify",
        "qobuz",
        None,
        &artists,
        &FakeGateway,
        &options,
        &mut counters,
        3,
        4,
        started_at,
    )
    .await
    .expect("standalone run_artist_collection"));

    assert_eq!(counters.completed, 4);
    assert_eq!(counters.skipped, 0);
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM migration_items WHERE job_id = 'standalone-job' AND status IN ('transferred', 'preexisting')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 4);
}

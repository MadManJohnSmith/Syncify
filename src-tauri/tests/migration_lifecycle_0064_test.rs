//! Migration 0064 Lifecycle, Schema, and Hardening Integrity Test

use sqlx::sqlite::SqlitePoolOptions;
use tempfile::TempDir;

#[tokio::test]
async fn test_migration_0064_on_real_user_db_copy() {
    let user_db_path = std::path::Path::new("/home/user/.local/share/com.syncify.app/syncify.db");
    if !user_db_path.exists() {
        return;
    }

    let temp_dir = TempDir::new().unwrap();
    let test_db_path = temp_dir.path().join("real_user_copy.db");
    std::fs::copy(user_db_path, &test_db_path).expect("Failed to copy user db");

    let db_url = format!("sqlite:{}?mode=rwc", test_db_path.display());
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&db_url)
        .await
        .expect("Failed to connect to copied user DB");

    // Run canonical migrator (will apply 0064 on the existing 0063 db)
    let migrator = sqlx::migrate!("./migrations");
    migrator
        .run(&pool)
        .await
        .expect("Migrator must successfully upgrade real user db from 0063 to 0064");

    // Verify foreign key integrity
    let fk_violations: Vec<(String, i64, String, i64)> = sqlx::query_as("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .expect("PRAGMA foreign_key_check failed");
    assert!(
        fk_violations.is_empty(),
        "Foreign key check must have zero violations on user db"
    );

    // Verify zero duplicate ISRCs
    let dup_isrc_count: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM (SELECT isrc COLLATE NOCASE, count(*) c FROM tracks WHERE isrc IS NOT NULL GROUP BY 1 HAVING c > 1)"
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        dup_isrc_count.0, 0,
        "All duplicate ISRCs must be eliminated"
    );

    // Verify max migration version is 64
    let max_v: (i64,) = sqlx::query_as("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        max_v.0 >= 64,
        "Database must be at least migration version 64"
    );
}

#[tokio::test]
async fn test_migration_0064_upgrade_stepwise_with_existing_data() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("migration_0064_upgrade.db");

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(syncify_tauri_lib::db::test_fast_file_connect_options(
            &db_path,
        ))
        .await
        .expect("Failed to connect to test DB");

    // 1. Run migrations up to 63
    let migrator = sqlx::migrate!("./migrations");
    let initial_migrations: Vec<_> = migrator
        .migrations
        .iter()
        .filter(|m| m.version <= 63)
        .cloned()
        .collect();

    let partial_migrator = sqlx::migrate::Migrator {
        migrations: std::borrow::Cow::Owned(initial_migrations),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    partial_migrator
        .run(&pool)
        .await
        .expect("Migrations 1..=63 must succeed");

    // Populate existing data at schema v63
    sqlx::query("INSERT INTO services (id, name) VALUES (999, 'test_svc') ON CONFLICT DO NOTHING")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO accounts (id, service_id, display_name) VALUES (999, 999, 'test_acc') ON CONFLICT DO NOTHING")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO playlists (id, account_id, service_playlist_id, name) VALUES (200, 999, 'svc_pl_200', 'Existing Playlist')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO tracks (id, title, duration_ms, isrc) VALUES (601, 'Track 1', 120000, 'USAAA1000001')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO tracks (id, title, duration_ms, isrc) VALUES (602, 'Track 2', 130000, 'USAAA1000002')")
        .execute(&pool)
        .await
        .unwrap();

    // Insert playlist_tracks with old schema
    sqlx::query(
        "INSERT INTO playlist_tracks (id, playlist_id, track_id, position) VALUES (1, 200, 601, 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_tracks (id, playlist_id, track_id, position) VALUES (2, 200, 602, 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Insert duplicate track_sources to test dedup in migration 0064
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (601, 999, 'dup_svc_trk')")
        .execute(&pool)
        .await
        .unwrap();
    // Another row with different id but same (service_id, service_track_id)
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (602, 999, 'dup_svc_trk')")
        .execute(&pool)
        .await
        .unwrap();

    // Insert tracks with casing and hyphen ISRC collisions to test migration 0064 dedup
    sqlx::query("INSERT INTO tracks (id, title, duration_ms, isrc, is_favorite) VALUES (603, 'Track 1 Lower', 120000, 'usaaa1000001', 1)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO tracks (id, title, duration_ms, isrc) VALUES (604, 'Track 2 Hyphen', 130000, 'US-AAA-10-00002')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO playlist_tracks (id, playlist_id, track_id, position) VALUES (3, 200, 603, 2)",
    )
    .execute(&pool)
    .await
    .unwrap();

    // 2. Now run all migrations (including 0064)
    migrator
        .run(&pool)
        .await
        .expect("Canonical migrator must upgrade from 63 to 64 with existing data");

    // 3. Verify existing playlist tracks preserved and repointed
    let pt_count: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = 200")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(pt_count.0, 3);

    // Verify track 603 was merged into 601 and repointed in playlist_tracks.
    // The row is identified by its stable id, not by `position`: migration 0064 merged the loser
    // into the winner on the row that was inserted with position 2, but the later migration
    // 0077 renumbers playlist positions to 1..N, so that row now sits at position 3.
    let repointed: (i64, i64) = sqlx::query_as(
        "SELECT track_id, position FROM playlist_tracks WHERE id = 3 AND playlist_id = 200",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        repointed.0, 601,
        "Playlist track row 3 must be repointed from loser 603 to winner 601"
    );
    assert_eq!(
        repointed.1, 3,
        "Migration 0077 must compact playlist positions to 1..N"
    );

    // Positions are 1-indexed, sequential and gap-free after 0077
    let positions: Vec<(i64,)> = sqlx::query_as(
        "SELECT position FROM playlist_tracks WHERE playlist_id = 200 ORDER BY position",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        positions.iter().map(|p| p.0).collect::<Vec<_>>(),
        vec![1, 2, 3],
        "Playlist positions must be compacted to 1..N"
    );

    // Verify winner 601 inherited is_favorite = 1 from loser 603
    let trk_601_fav: (i64,) = sqlx::query_as("SELECT is_favorite FROM tracks WHERE id = 601")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        trk_601_fav.0, 1,
        "Winner 601 must inherit is_favorite = 1 from loser 603"
    );

    // Verify loser tracks 603 and 604 were removed
    let loser_count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks WHERE id IN (603, 604)")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(loser_count.0, 0, "Loser tracks must be removed after dedup");

    // Verify all ISRCs in tracks are normalized
    let unnormalized_count: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM tracks WHERE isrc != UPPER(REPLACE(isrc, '-', ''))")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        unnormalized_count.0, 0,
        "All ISRCs must be uppercase and without hyphens"
    );

    // 4. Verify duplicate track_sources was deduplicated and unique index exists
    let ts_count: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM track_sources WHERE service_track_id = 'dup_svc_trk'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        ts_count.0, 1,
        "Duplicate track_sources must be deduplicated to 1 row"
    );

    // 5. Verify soundcloud values updated
    let sc_service: (String,) =
        sqlx::query_as("SELECT max_quality FROM services WHERE name = 'soundcloud'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(sc_service.0, "lossy");
}

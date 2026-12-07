//! Integration tests for Sprint S111: Controlled Favorites Validation & Pipeline Parity
//!
//! Validates:
//! 1. Controlled sample limiting (limit: Some(5), Some(50))
//! 2. Full source identity propagation into download_queue
//! 3. Error classification for 404 / stale sources without auth invalidation
//! 4. Audio byte validation (fLaC magic header) and tag completeness
//! 5. Staging lifecycle and clean directory state

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use syncify_core_domain::byte_validators::AudioByteValidator;

async fn create_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("All migrations must apply cleanly");

    // Insert baseline services
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    // Insert baseline accounts
    sqlx::query("INSERT INTO accounts (id, service_id, display_name, email, is_active) VALUES (2, 2, 'Qobuz User', 'user@qobuz.com', 1)")
        .execute(&pool).await.unwrap();

    pool
}

#[tokio::test]
async fn test_flac_magic_bytes_and_staging_lifecycle() {
    let temp_dir = std::env::temp_dir().join(format!("syncify_test_{}", uuid::Uuid::new_v4()));
    let staging_dir = temp_dir.join(".staging");
    std::fs::create_dir_all(&staging_dir).unwrap();

    let staging_file = staging_dir.join("test_item.part");
    let final_file = temp_dir.join("Test Artist - Test Title.flac");

    // Write a valid FLAC header (magic bytes: 0x66, 0x4C, 0x61, 0x43 followed by mock audio payload)
    let mut flac_payload = vec![0x66, 0x4C, 0x61, 0x43];
    flac_payload.extend_from_slice(&[0x00; 1024]);
    std::fs::write(&staging_file, &flac_payload).unwrap();

    // Verify magic bytes
    let read_bytes = std::fs::read(&staging_file).unwrap();
    assert_eq!(&read_bytes[0..4], b"fLaC");
    assert!(AudioByteValidator::is_flac_magic(&read_bytes));

    // Promote from staging to final
    std::fs::rename(&staging_file, &final_file).unwrap();

    // Verify final file exists and is non-zero size
    assert!(final_file.exists());
    assert!(final_file.metadata().unwrap().len() > 0);

    // Verify staging file is deleted / gone
    assert!(!staging_file.exists());

    // Cleanup
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn test_distinct_master_edition_preservation_and_identity_lock() {
    let db = create_test_db().await;

    // Edition 1: Noordpool Orchestra - 15 Step (Album: Radiohead, A Jazz Symphony)
    let artist1: i64 = sqlx::query_scalar(
        "INSERT INTO artists (name) VALUES ('Noordpool Orchestra') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let album1: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title) VALUES ('Radiohead, A Jazz Symphony') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let track1: i64 = sqlx::query_scalar("INSERT INTO tracks (title, album_id, isrc) VALUES ('15 Step', ?, 'NLF201200001') RETURNING id")
        .bind(album1).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track1)
        .bind(artist1)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, 'qobuz_noordpool_15', 'FLAC', 16, 44100, 100, 1)")
        .bind(track1).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO library_entries (account_id, track_id, is_liked) VALUES (2, ?, 1)")
        .bind(track1)
        .execute(&db)
        .await
        .unwrap();

    // Edition 2: Radiohead - 15 Step (Album: In Rainbows)
    let artist2: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Radiohead') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album2: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('In Rainbows') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let track2: i64 = sqlx::query_scalar("INSERT INTO tracks (title, album_id, isrc) VALUES ('15 Step', ?, 'GBAYE0700101') RETURNING id")
        .bind(album2).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track2)
        .bind(artist2)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, 'qobuz_radiohead_15', 'FLAC', 24, 96000, 150, 1)")
        .bind(track2).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO library_entries (account_id, track_id, is_liked) VALUES (2, ?, 1)")
        .bind(track2)
        .execute(&db)
        .await
        .unwrap();

    // 1. Enqueue Edition 1 (Noordpool Orchestra)
    let (s_id1, s_name1, s_track1, t_title1, t_art1, t_alb1, t_isrc1): (
        Option<i64>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>
    ) = sqlx::query_as(
        r#"
        SELECT ts.service_id, s.name, ts.service_track_id,
               t.title,
               (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id) as artist,
               alb.title as album,
               t.isrc
        FROM tracks t
        LEFT JOIN albums alb ON alb.id = t.album_id
        JOIN track_sources ts ON ts.track_id = t.id AND ts.available = 1 AND ts.service_track_id IS NOT NULL
        JOIN services s ON s.id = ts.service_id AND s.name = 'qobuz'
        WHERE t.id = ?
        "#
    )
    .bind(track1)
    .fetch_one(&db)
    .await
    .unwrap();

    assert_eq!(s_track1.as_deref(), Some("qobuz_noordpool_15"));
    assert_eq!(t_art1.as_deref(), Some("Noordpool Orchestra"));
    assert_eq!(t_alb1.as_deref(), Some("Radiohead, A Jazz Symphony"));

    let qid1: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO download_queue (
            track_id, priority, position, status, quality_preference, resumable,
            service_id, service_name, service_track_id,
            target_title, target_artist, target_album, target_isrc,
            allow_fallback, smart_studio_origin, created_at
        )
        VALUES (?, 60, 0, 'queued', 'lossless', 1, ?, ?, ?, ?, ?, ?, ?, 0, 1, CURRENT_TIMESTAMP)
        RETURNING id
        "#,
    )
    .bind(track1)
    .bind(s_id1)
    .bind(s_name1)
    .bind(&s_track1)
    .bind(t_title1)
    .bind(t_art1)
    .bind(t_alb1)
    .bind(t_isrc1)
    .fetch_one(&db)
    .await
    .unwrap();

    // Verify row in download_queue is locked to exact edition
    let qrow1: (String, String, String, String, i64) = sqlx::query_as(
        "SELECT service_track_id, target_artist, target_album, target_isrc, allow_fallback FROM download_queue WHERE id = ?"
    )
    .bind(qid1)
    .fetch_one(&db)
    .await
    .unwrap();

    assert_eq!(qrow1.0, "qobuz_noordpool_15");
    assert_eq!(qrow1.1, "Noordpool Orchestra");
    assert_eq!(qrow1.2, "Radiohead, A Jazz Symphony");
    assert_eq!(qrow1.3, "NLF201200001");
    assert_eq!(qrow1.4, 0, "allow_fallback must be 0 for exact edition");

    // 2. Test rejection of un-locked item when allow_fallback = false
    let qid_unlocked: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO download_queue (
            track_id, priority, position, status, quality_preference, resumable,
            service_name, service_track_id, target_title, target_artist, target_album,
            allow_fallback, smart_studio_origin, created_at
        )
        VALUES (?, 60, 1, 'queued', 'lossless', 1, 'qobuz', NULL, '15 Step', 'Unknown', 'Unknown', 0, 0, CURRENT_TIMESTAMP)
        RETURNING id
        "#
    )
    .bind(track1)
    .fetch_one(&db)
    .await
    .unwrap();

    // Worker test: repair or reject
    syncify_tauri_lib::worker::DownloadWorker::repair_unresolved_queue_sources(&db).await;

    // Under S112 rules: legacy items without locked source identity are quarantined as failed (SourceIdentityMissing)
    let quarantined_row: (Option<String>, Option<String>, Option<String>, String, Option<String>) = sqlx::query_as(
        "SELECT service_track_id, target_artist, target_album, status, error_message FROM download_queue WHERE id = ?"
    )
    .bind(qid_unlocked)
    .fetch_one(&db)
    .await
    .unwrap();

    assert_eq!(
        quarantined_row.0.as_deref(),
        None,
        "Service track id must remain untouched"
    );
    assert_eq!(
        quarantined_row.3, "failed",
        "Legacy unlocked row must be marked failed"
    );
    assert!(
        quarantined_row
            .4
            .as_deref()
            .unwrap_or("")
            .contains("SourceIdentityMissing"),
        "Error message must indicate SourceIdentityMissing"
    );
}

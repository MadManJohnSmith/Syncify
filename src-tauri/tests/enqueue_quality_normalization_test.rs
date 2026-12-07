//! Integration Test: Quality Preference Normalization & CHECK Constraint Safety
//!
//! Asserts that raw quality preference strings (HI_RES_LOSSLESS, LOSSLESS, HIGH, ANY, None,
//! and unknown garbage strings) are normalized safely to canonical SQLite CHECK constraint values
//! ('hires', 'lossless', 'high', 'any', or NULL) with zero exclusions.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use syncify_tauri_lib::commands::{normalize_quality_preference, perform_add_to_queue};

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
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (4, 'soundcloud', 1, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (5, 'deezer', 1, 'lossy')")
        .execute(&pool).await.unwrap();

    // Insert baseline accounts
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (1, 1, 'Spotify User', 'user@spotify.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (2, 2, 'Qobuz User', 'user@qobuz.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (3, 3, 'Tidal User', 'user@tidal.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (4, 4, 'SoundCloud User', 'user@soundcloud.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (5, 5, 'Deezer User', 'user@deezer.com', 1)")
        .execute(&pool).await.unwrap();

    // Insert baseline service preferences
    sqlx::query(
        "INSERT OR IGNORE INTO service_preferences (service_name, priority) VALUES ('qobuz', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO service_preferences (service_name, priority) VALUES ('tidal', 2)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT OR IGNORE INTO service_preferences (service_name, priority) VALUES ('soundcloud', 3)")
        .execute(&pool).await.unwrap();
    sqlx::query(
        "INSERT OR IGNORE INTO service_preferences (service_name, priority) VALUES ('deezer', 4)",
    )
    .execute(&pool)
    .await
    .unwrap();

    pool
}

#[tokio::test]
async fn test_quality_preference_normalization_canonical_values() {
    let db = create_test_db().await;

    // Direct unit assertions on normalization function
    assert_eq!(
        normalize_quality_preference(Some("HI_RES_LOSSLESS")),
        Some("hires".to_string())
    );
    assert_eq!(
        normalize_quality_preference(Some("HI_RES")),
        Some("hires".to_string())
    );
    assert_eq!(
        normalize_quality_preference(Some("hires")),
        Some("hires".to_string())
    );
    assert_eq!(
        normalize_quality_preference(Some("LOSSLESS")),
        Some("lossless".to_string())
    );
    assert_eq!(
        normalize_quality_preference(Some("lossless")),
        Some("lossless".to_string())
    );
    assert_eq!(
        normalize_quality_preference(Some("HIGH")),
        Some("high".to_string())
    );
    assert_eq!(
        normalize_quality_preference(Some("high")),
        Some("high".to_string())
    );
    assert_eq!(
        normalize_quality_preference(Some("ANY")),
        Some("any".to_string())
    );
    assert_eq!(
        normalize_quality_preference(Some("any")),
        Some("any".to_string())
    );
    assert_eq!(normalize_quality_preference(None), None);
    assert_eq!(normalize_quality_preference(Some("")), None);
    assert_eq!(
        normalize_quality_preference(Some("UNKNOWN_GARBAGE_STRING")),
        None
    );

    // Test database insertion via perform_add_to_queue for various raw inputs
    let test_cases = vec![
        ("Track HiRes", "HI_RES_LOSSLESS", Some("hires")),
        ("Track Lossless", "LOSSLESS", Some("lossless")),
        ("Track High", "HIGH", Some("high")),
        ("Track Any", "ANY", Some("any")),
        ("Track None", "", None),
        ("Track Garbage", "INVALID_QUALITY_PARAM_123", None),
    ];

    for (idx, (title, raw_quality, expected_db_quality)) in test_cases.into_iter().enumerate() {
        let isrc_code = format!("US123456{:04}", idx);
        let tid: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id")
                .bind(title)
                .bind(isrc_code)
                .fetch_one(&db)
                .await
                .unwrap();

        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, ?, 'FLAC', 24, 96000, 100, 1)"
        )
        .bind(tid)
        .bind(format!("q_{}", tid))
        .execute(&db)
        .await
        .unwrap();

        let qual_opt = if raw_quality.is_empty() {
            None
        } else {
            Some(raw_quality.to_string())
        };

        let q_id = perform_add_to_queue(
            &db,
            tid,
            Some(50),
            qual_opt,
            None,
            Some(2),
            Some("qobuz".to_string()),
            None,
            Some(format!("q_{}", tid)),
            None,
            Some(title.to_string()),
            None,
            None,
            None,
            Some(false),
            Some(true),
            None,
            None,
        )
        .await
        .expect("perform_add_to_queue must succeed without CHECK constraint failure");

        let db_quality: Option<String> =
            sqlx::query_scalar("SELECT quality_preference FROM download_queue WHERE id = ?")
                .bind(q_id)
                .fetch_one(&db)
                .await
                .unwrap();

        assert_eq!(
            db_quality.as_deref(),
            expected_db_quality,
            "Quality for '{}' must match expected DB quality",
            title
        );
    }
}

#[tokio::test]
async fn test_enqueue_lossy_candidates_without_explicit_quality_inserts_high() {
    let db = create_test_db().await;

    // Test cases representing tracks available only on lossy services/formats
    let cases = vec![
        ("SoundCloud Track MP3", 4, "sc_123", "MP3"),
        ("Spotify Track OGG", 1, "sp_456", "OGG"),
        ("Deezer Track AAC", 5, "dz_789", "AAC"),
    ];

    for (idx, (title, s_id, s_track_id, fmt)) in cases.into_iter().enumerate() {
        let isrc_code = format!("USLOSSY{:04}", idx);
        let tid: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id")
                .bind(title)
                .bind(isrc_code)
                .fetch_one(&db)
                .await
                .unwrap();

        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, ?, ?, ?, NULL, 44100, 50, 1)"
        )
        .bind(tid)
        .bind(s_id)
        .bind(s_track_id)
        .bind(fmt)
        .execute(&db)
        .await
        .unwrap();

        // Enqueue without explicit quality preference or service, letting candidate resolution & audio tier classification run
        let q_id = perform_add_to_queue(
            &db,
            tid,
            Some(50),
            None, // quality_preference is None -> resolves candidate tier (Lossy -> "high")
            None,
            None, // No service_id passed
            None, // No service_name passed
            None,
            None, // No service_track_id passed
            None,
            Some(title.to_string()),
            None,
            None,
            None,
            Some(false),
            Some(true),
            None,
            None,
        )
        .await
        .expect("Enqueuing lossy candidate must succeed without CHECK constraint failure");

        let db_quality: Option<String> =
            sqlx::query_scalar("SELECT quality_preference FROM download_queue WHERE id = ?")
                .bind(q_id)
                .fetch_one(&db)
                .await
                .unwrap();

        assert_eq!(
            db_quality.as_deref(),
            Some("high"),
            "Lossy candidate '{}' with format '{}' must resolve quality_preference to 'high'",
            title,
            fmt
        );
    }
}

#[tokio::test]
async fn test_enqueue_explicit_quality_variations_satisfy_check_constraint() {
    let db = create_test_db().await;

    let test_inputs = vec![
        ("Track Lossy", "lossy", Some("high")),
        ("Track Standard", "standard", Some("high")),
        ("Track Low", "low", Some("high")),
        ("Track Medium", "medium", Some("high")),
        ("Track MP3", "mp3", Some("high")),
        ("Track AAC", "aac", Some("high")),
        ("Track OGG", "ogg", Some("high")),
        ("Track Hires", "hires", Some("hires")),
        ("Track Lossless", "lossless", Some("lossless")),
        ("Track High", "high", Some("high")),
        ("Track Any", "any", Some("any")),
        ("Track None", "", None),
    ];

    for (idx, (title, pref, expected_db_val)) in test_inputs.into_iter().enumerate() {
        let isrc_code = format!("USCHECK{:04}", idx);
        let tid: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id")
                .bind(title)
                .bind(isrc_code)
                .fetch_one(&db)
                .await
                .unwrap();

        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, ?, 'FLAC', 16, 44100, 80, 1)"
        )
        .bind(tid)
        .bind(format!("src_{}", tid))
        .execute(&db)
        .await
        .unwrap();

        let qual_opt = if pref.is_empty() {
            None
        } else {
            Some(pref.to_string())
        };

        let q_id = perform_add_to_queue(
            &db,
            tid,
            Some(50),
            qual_opt,
            None,
            Some(2),
            Some("qobuz".to_string()),
            None,
            Some(format!("src_{}", tid)),
            None,
            Some(title.to_string()),
            None,
            None,
            None,
            Some(false),
            Some(true),
            None,
            None,
        )
        .await
        .expect("Adding to queue with explicit quality variation must not trigger CHECK constraint violation");

        let db_quality: Option<String> =
            sqlx::query_scalar("SELECT quality_preference FROM download_queue WHERE id = ?")
                .bind(q_id)
                .fetch_one(&db)
                .await
                .unwrap();

        assert_eq!(
            db_quality.as_deref(),
            expected_db_val,
            "Quality for '{}' with input '{}' must match expected DB value",
            title,
            pref
        );
    }
}

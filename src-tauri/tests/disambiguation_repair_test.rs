//! Unit and Integration Tests for Retroactive Version Disambiguation & Repair (S143B)
//! Verifies:
//! 1. successful rename of FLAC + sidecar LRC
//! 2. SHA-256 bit-for-bit invariance before and after move
//! 3. full rollback of FS and DB on transaction failure
//! 4. atypical path handling without panic

use std::path::PathBuf;
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::services::disambiguation_repair::{
    compute_file_sha256, execute_disambiguation_repair, plan_disambiguation_repair,
    resolve_disambiguated_target_path,
};
use tempfile::TempDir;

async fn setup_test_db() -> (sqlx::SqlitePool, TempDir) {
    let _ = crypto::init_keychain_crypto().or_else(|_| crypto::init_crypto([42u8; 32]));

    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("test_repair.db");
    let db_url = format!("sqlite:{}?mode=rwc", db_path.display());

    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&db_url)
        .await
        .unwrap();

    sqlx::migrate!("./migrations").run(&pool).await.unwrap();

    // Populate services, artist, album
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (2, 'qobuz', 1, 'hires')")
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Gorillaz')")
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO albums (id, title) VALUES (1, 'Gorillaz')")
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (1, 1, 1)")
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO tracks (id, title, album_id, track_number, isrc) VALUES (2512, '19-2000', 1, 11, 'GBAYE1400474')")
        .execute(&pool)
        .await
        .unwrap();

    (pool, temp_dir)
}

#[tokio::test]
async fn test_successful_flac_and_lrc_rename_with_sha256_invariance() {
    let (pool, temp) = setup_test_db().await;

    let music_dir = temp.path().join("Gorillaz").join("Gorillaz");
    tokio::fs::create_dir_all(&music_dir).await.unwrap();

    let flac_path = music_dir.join("17 - 19-2000.flac");
    let lrc_path = music_dir.join("17 - 19-2000.lrc");

    let fake_audio_data = b"AUDIO_DATA_FOR_SOULCHILD_REMIX_EXACT_SHA256";
    let fake_lrc_data = b"[00:01.00] 19-2000 Soulchild Remix Lyrics";

    tokio::fs::write(&flac_path, fake_audio_data).await.unwrap();
    tokio::fs::write(&lrc_path, fake_lrc_data).await.unwrap();

    let expected_hash = compute_file_sha256(&flac_path).await.unwrap();

    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, track_number, isrc) VALUES (2507, '19-2000', 1, 17, 'GBAYE1400480')"
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (2507, 1, 'primary')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO downloads (id, track_id, source_service_id, file_path, file_format) VALUES (806, 2507, 2, ?, 'FLAC')"
    )
    .bind(flac_path.to_string_lossy().to_string())
    .execute(&pool)
    .await
    .unwrap();

    let plan = plan_disambiguation_repair(&pool).await.unwrap();
    let report = execute_disambiguation_repair(&pool, plan).await.unwrap();

    assert_eq!(report.total_renamed, 1);
    assert!(report.errors.is_empty());

    let target_flac = music_dir.join("17 - 19-2000 [Soulchild Remix].flac");
    let target_lrc = music_dir.join("17 - 19-2000 [Soulchild Remix].lrc");

    // Verify FS changes
    assert!(
        !flac_path.exists(),
        "Old FLAC path must not exist after rename"
    );
    assert!(
        !lrc_path.exists(),
        "Old LRC path must not exist after rename"
    );
    assert!(target_flac.exists(), "New FLAC path must exist");
    assert!(target_lrc.exists(), "New LRC path must exist");

    // Verify SHA-256 after move is bit-for-bit identical
    let actual_hash_after = compute_file_sha256(&target_flac).await.unwrap();
    assert_eq!(
        actual_hash_after, expected_hash,
        "Audio SHA-256 must remain identical after rename"
    );

    // Verify SQLite updated atomically
    let (db_path, db_disambiguator): (String, Option<String>) =
        sqlx::query_as("SELECT file_path, file_disambiguator FROM downloads WHERE track_id = 2507")
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(db_path, target_flac.to_string_lossy().to_string());
    assert_eq!(db_disambiguator, Some("Soulchild Remix".to_string()));

    let (display_title, source_title, file_disambiguator): (
        Option<String>,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT display_title, source_title, file_disambiguator FROM tracks WHERE id = 2507",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(display_title, Some("19-2000 (Soulchild Remix)".to_string()));
    assert_eq!(source_title, Some("19-2000".to_string()));
    assert_eq!(file_disambiguator, Some("Soulchild Remix".to_string()));
}

#[tokio::test]
async fn test_rollback_preserves_original_state_on_failure() {
    let (pool, temp) = setup_test_db().await;

    let music_dir = temp.path().join("Gorillaz").join("Gorillaz");
    tokio::fs::create_dir_all(&music_dir).await.unwrap();

    let flac_path = music_dir.join("17 - 19-2000.flac");
    let lrc_path = music_dir.join("17 - 19-2000.lrc");

    let fake_audio_data = b"ORIGINAL_AUDIO_DATA_BEFORE_FAILED_REPAIR";
    let fake_lrc_data = b"[00:01.00] 19-2000 Original Lyrics";

    tokio::fs::write(&flac_path, fake_audio_data).await.unwrap();
    tokio::fs::write(&lrc_path, fake_lrc_data).await.unwrap();

    let expected_hash = compute_file_sha256(&flac_path).await.unwrap();

    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, track_number, isrc) VALUES (2507, '19-2000', 1, 17, 'GBAYE1400480')"
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (2507, 1, 'primary')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO downloads (id, track_id, source_service_id, file_path, file_format) VALUES (806, 2507, 2, ?, 'FLAC')"
    )
    .bind(flac_path.to_string_lossy().to_string())
    .execute(&pool)
    .await
    .unwrap();

    // Create a plan where target audio path has an invalid/read-only or colliding condition
    let plan = plan_disambiguation_repair(&pool).await.unwrap();

    // Simulate failure by corrupting the item target path or breaking the DB constraint
    // Drop table downloads before execution to simulate unexpected DB failure mid-transaction
    sqlx::query("DROP TABLE downloads")
        .execute(&pool)
        .await
        .unwrap();

    let report = execute_disambiguation_repair(&pool, plan).await.unwrap();

    assert_eq!(
        report.total_renamed, 0,
        "No tracks should be successfully renamed on DB failure"
    );
    assert!(
        !report.errors.is_empty(),
        "Errors must be captured in report"
    );

    // Assert that FS rollback occurred and files were returned to their exact original locations
    assert!(
        flac_path.exists(),
        "Original FLAC path must still exist after rollback"
    );
    assert!(
        lrc_path.exists(),
        "Original LRC path must still exist after rollback"
    );

    let restored_hash = compute_file_sha256(&flac_path).await.unwrap();
    assert_eq!(
        restored_hash, expected_hash,
        "Hash after rollback must be identical"
    );
}

#[test]
fn test_resolve_target_path_atypical_paths_no_panic() {
    // 1. Root path "/"
    let root_path = PathBuf::from("/");
    let res_root = resolve_disambiguated_target_path(&root_path, "Soulchild Remix", 17, "19-2000");
    assert!(
        res_root.is_err(),
        "Root path '/' must return Err without panicking"
    );
    let err_str = res_root.unwrap_err().to_string();
    assert!(
        err_str.contains("InvalidPath"),
        "Error should describe InvalidPath: {}",
        err_str
    );

    // 2. Empty path ""
    let empty_path = PathBuf::from("");
    let res_empty =
        resolve_disambiguated_target_path(&empty_path, "Soulchild Remix", 17, "19-2000");
    assert!(
        res_empty.is_err(),
        "Empty path '' must return Err without panicking"
    );
    let err_str = res_empty.unwrap_err().to_string();
    assert!(
        err_str.contains("InvalidPath"),
        "Error should describe InvalidPath: {}",
        err_str
    );

    // 3. Single component relative path "track.flac"
    let rel_path = PathBuf::from("track.flac");
    let res_rel = resolve_disambiguated_target_path(&rel_path, "Soulchild Remix", 17, "19-2000");
    assert!(
        res_rel.is_err(),
        "Single component relative path 'track.flac' must return Err without panicking"
    );
    let err_str = res_rel.unwrap_err().to_string();
    assert!(
        err_str.contains("InvalidPath: Path has no parent directory"),
        "Error should specifically identify missing parent directory: {}",
        err_str
    );

    // 4. Valid path works correctly
    let valid_path = PathBuf::from("/music/Gorillaz/17 - 19-2000.flac");
    let res_valid =
        resolve_disambiguated_target_path(&valid_path, "Soulchild Remix", 17, "19-2000");
    assert!(res_valid.is_ok(), "Valid path should succeed");
    assert_eq!(
        res_valid.unwrap(),
        PathBuf::from("/music/Gorillaz/17 - 19-2000 [Soulchild Remix].flac")
    );
}

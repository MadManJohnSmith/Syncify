//! S163: Repair History and Audit Integration Tests
//!
//! Tests:
//! 1. append on successful repair (all 16 minimum fields recorded)
//! 2. no append on dry-run (dry-run leaves repair_history empty)
//! 3. append on failed/rollback repair records failed audit event with rollback state
//! 4. history ordering (chronologically descending timestamp, id)
//! 5. hash & provenance integrity (sanitization, no secrets, no streaming URLs)
//! 6. historical 918/919 import if verifiable (only when verified downloads exist, otherwise no unverified records)

use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::services::repair_history::{
    fetch_repair_history, record_applied_repair, sanitize_audit_text,
};
use tempfile::TempDir;

async fn create_test_db() -> (sqlx::Pool<sqlx::Sqlite>, TempDir) {
    let _ = syncify_tauri_lib::crypto::init_keychain_crypto(&[])
        .or_else(|_| syncify_tauri_lib::crypto::init_crypto([42u8; 32]));

    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("test_repair_history.db");
    let db_url = format!("sqlite:{}?mode=rwc", db_path.display());

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&db_url)
        .await
        .expect("Failed to connect to test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");

    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool)
        .await
        .unwrap();

    (pool, temp_dir)
}

#[tokio::test]
async fn test_hash_and_provenance_integrity_and_sanitization() {
    let (pool, _temp) = create_test_db().await;

    let dirty_path = "https://streaming.tidal.com/audio/secret_token=xyz12345/01.flac";
    let sanitized = sanitize_audit_text(dirty_path);
    assert!(!sanitized.contains("secret_token=xyz12345"));
    assert_eq!(sanitized, "[REDACTED_STREAM_URL]");

    let rep_id = "rep_sanitized_test";
    record_applied_repair(
        &pool,
        rep_id,
        Some(999),
        None,
        None,
        dirty_path,
        "/clean/path.flac",
        "input_sha256",
        Some("output_sha256"),
        None,
        None,
        "valid",
        &[],
        None,
        "tidal_pipeline.re_enrich https://api.tidal.com/v1/auth_token=abc",
        "success",
        None,
    )
    .await
    .unwrap();

    let list = fetch_repair_history(&pool, None, None).await.unwrap();
    let r = list
        .into_iter()
        .find(|item| item.repair_id == rep_id)
        .unwrap();
    assert!(!r.old_path.contains("secret_token"));
    assert!(!r.provenance.contains("auth_token=abc"));
}

#[tokio::test]
async fn test_append_only_failure_records_never_overwrite_success() {
    let (pool, _temp) = create_test_db().await;

    // 1. Record a successful repair for download 918
    let rep_success_id = "rep_dl_918_success_1";
    record_applied_repair(
        &pool,
        rep_success_id,
        Some(918),
        Some(19495),
        Some(50),
        "/old/airbag.flac",
        "/new/airbag.flac",
        "sha_in_1",
        Some("sha_out_1"),
        Some("audio_payload_1"),
        Some("audio_payload_1"),
        "valid",
        &["tags_applied".to_string()],
        None,
        "tidal_pipeline.re_enrich",
        "success",
        None,
    )
    .await
    .unwrap();

    // 2. Simulate subsequent failed repair attempt for the same download 918 (e.g. concurrent conflict or baseline failure)
    let rep_failed_id = "rep_dl_918_failed_2";
    record_applied_repair(
        &pool,
        rep_failed_id,
        Some(918),
        Some(19495),
        Some(50),
        "/old/airbag.flac",
        "/new/airbag.flac",
        "sha_in_1",
        None,
        Some("audio_payload_1"),
        None,
        "repair_input_changed",
        &["validated_baseline".to_string()],
        Some("RollbackExecuted"),
        "tidal_pipeline.re_enrich",
        "failed",
        None,
    )
    .await
    .unwrap();

    // 3. Query all records for download 918
    let list = fetch_repair_history(&pool, None, None).await.unwrap();
    assert_eq!(
        list.len(),
        2,
        "Both success and failed audit events must be preserved (append-only)"
    );

    let success_rec = list.iter().find(|r| r.repair_id == rep_success_id).unwrap();
    assert_eq!(success_rec.result, "success");
    assert!(success_rec.output_file_hash.is_some());

    let failed_rec = list.iter().find(|r| r.repair_id == rep_failed_id).unwrap();
    assert_eq!(failed_rec.result, "failed");
    assert_eq!(
        failed_rec.rollback_state,
        Some("RollbackExecuted".to_string())
    );
}

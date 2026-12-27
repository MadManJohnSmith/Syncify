//! Unit and Integration Tests for Retroactive Version Disambiguation & Repair (S143B)
//! Verifies:
//! 1. dry-run does not alter FS or SQLite
//! 2. successful rename of FLAC + sidecar LRC
//! 3. SHA-256 bit-for-bit invariance before and after move
//! 4. full rollback of FS and DB on transaction failure
//! 5. separation of canonical, source, display, and file titles

use std::path::PathBuf;
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::services::disambiguation_repair::{
    compute_file_sha256, execute_disambiguation_repair,
    execute_disambiguation_repair_with_progress, plan_disambiguation_repair,
    plan_disambiguation_repair_with, plan_disambiguation_repair_with_progress,
    resolve_disambiguated_target_path, DisambiguationRepairReport, PlanCancellation,
    PLAN_CANCELLED,
};
use tempfile::TempDir;

async fn setup_test_db() -> (sqlx::SqlitePool, TempDir) {
    let _ = crypto::init_keychain_crypto(&[]).or_else(|_| crypto::init_crypto([42u8; 32]));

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
async fn test_dry_run_does_not_modify_fs_or_sqlite() {
    let (pool, temp) = setup_test_db().await;

    // Create fake audio and LRC files
    let music_dir = temp.path().join("Gorillaz").join("Gorillaz");
    tokio::fs::create_dir_all(&music_dir).await.unwrap();

    let flac_path = music_dir.join("17 - 19-2000.flac");
    let lrc_path = music_dir.join("17 - 19-2000.lrc");

    let fake_audio_data = b"AUDIO_DATA_FOR_SOULCHILD_REMIX_TRACK_17";
    let fake_lrc_data = b"[00:01.00] 19-2000 Soulchild Remix";

    tokio::fs::write(&flac_path, fake_audio_data).await.unwrap();
    tokio::fs::write(&lrc_path, fake_lrc_data).await.unwrap();

    // Insert track 2507 into SQLite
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

    // Run dry-run plan
    let plan = plan_disambiguation_repair(&pool).await.unwrap();

    assert!(plan.dry_run);
    assert_eq!(plan.total_candidates, 1);
    assert_eq!(plan.total_renamed, 1);
    assert_eq!(plan.items[0].display_title, "19-2000 (Soulchild Remix)");
    assert_eq!(plan.items[0].file_disambiguator, "Soulchild Remix");
    assert!(plan.items[0]
        .target_audio_path
        .contains("17 - 19-2000 [Soulchild Remix].flac"));

    // Verify files on disk have NOT moved
    assert!(
        flac_path.exists(),
        "Original FLAC must remain in place after dry-run"
    );
    assert!(
        lrc_path.exists(),
        "Original LRC must remain in place after dry-run"
    );
    assert!(
        !PathBuf::from(&plan.items[0].target_audio_path).exists(),
        "Target file must not exist in dry-run"
    );

    // Verify SQLite has NOT changed
    let db_path: String =
        sqlx::query_scalar("SELECT file_path FROM downloads WHERE track_id = 2507")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(db_path, flac_path.to_string_lossy().to_string());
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

#[tokio::test]
async fn test_plan_disambiguation_repair_skips_invalid_path_without_panic() {
    let (pool, _temp) = setup_test_db().await;

    // Track 2507 pointing to root path "/" (which exists on disk, but has no filename / parent)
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
        "INSERT INTO downloads (id, track_id, source_service_id, file_path, file_format) VALUES (806, 2507, 2, '/', 'FLAC')"
    )
    .execute(&pool)
    .await
    .unwrap();

    // Planning should not panic on the invalid path, but skip it gracefully with a warning
    let plan = plan_disambiguation_repair(&pool).await;
    assert!(
        plan.is_ok(),
        "Planning should succeed and not panic when processing invalid path"
    );
    let report = plan.unwrap();
    assert_eq!(
        report.items.len(),
        0,
        "Invalid path candidate should be safely skipped"
    );
}

/// The frontend holds the plan as its canonical snake_case contract
/// (`DisambiguationRepairReport` in ui/src/api/types.ts, produced by
/// `normalizeDisambiguationRepairReport` in ui/src/api/metadata.ts) and sends that
/// object straight back as the `plan` argument of `execute_disambiguation_repair`.
/// The Rust argument must therefore accept snake_case, otherwise the UI's "Apply repair"
/// button can never reach the executor.
#[test]
fn test_execute_plan_argument_accepts_frontend_snake_case_payload() {
    let payload = serde_json::json!({
        "dry_run": true,
        "items": [{
            "track_id": 2507,
            "isrc": "GBAYE1400480",
            "current_audio_path": "/music/Gorillaz/17 - 19-2000.flac",
            "target_audio_path": "/music/Gorillaz/17 - 19-2000 [Soulchild Remix].flac",
            "current_lrc_path": "/music/Gorillaz/17 - 19-2000.lrc",
            "target_lrc_path": "/music/Gorillaz/17 - 19-2000 [Soulchild Remix].lrc",
            "source_title": "19-2000",
            "display_title": "19-2000 (Soulchild Remix)",
            "file_disambiguator": "Soulchild Remix",
            "sha256_before": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "status": "ready",
            "baseline": {
                "file_path": "/music/Gorillaz/17 - 19-2000.flac",
                "input_sha256": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
                "input_size": 4096,
                "input_modified_at": 1755000000u64,
                "audio_content_hash": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                "lrc_path": "/music/Gorillaz/17 - 19-2000.lrc",
                "lrc_sha256": "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae",
                "lrc_size": 128,
                "lrc_modified_at": 1755000001u64,
            },
            "output_hashes": null,
            "applied_actions": [],
            "rollback_state": null,
        }],
        "total_candidates": 1,
        "total_renamed": 0,
        "total_skipped": 0,
        "errors": [],
        "applied_actions": [],
        "rollback_state": null,
    });

    let plan: DisambiguationRepairReport = serde_json::from_value(payload).unwrap_or_else(|e| {
        panic!(
            "execute_disambiguation_repair cannot deserialize the plan the frontend sends: {}",
            e
        )
    });

    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].track_id, 2507);
    assert_eq!(plan.items[0].status, "ready");
    let baseline = plan.items[0]
        .baseline
        .as_ref()
        .expect("baseline must survive the frontend round-trip");
    assert_eq!(baseline.input_size, 4096);
    assert_eq!(
        baseline.input_sha256,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

/// #712: el MBID de la grabación (UUID) no es la desambiguación de
/// MusicBrainz. No debe producir una propuesta de renombrar el fichero a
/// `NN - Título [<uuid>].ext`.
#[tokio::test]
async fn test_recording_mbid_is_not_a_version_disambiguator() {
    const MBID: &str = "5441c29d-3602-4898-b1a1-b77fa23b8e50";
    let (pool, temp) = setup_test_db().await;

    let music_dir = temp.path().join("Gorillaz");
    tokio::fs::create_dir_all(&music_dir).await.unwrap();
    let flac_path = music_dir.join("03 - Heroes.flac");
    tokio::fs::write(&flac_path, b"MBID_IS_NOT_A_DISAMBIGUATION")
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, track_number, musicbrainz_id)
         VALUES (2601, 'Heroes', 1, 3, ?)",
    )
    .bind(MBID)
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO downloads (id, track_id, source_service_id, file_path, file_format)
         VALUES (9601, 2601, 2, ?, 'FLAC')",
    )
    .bind(flac_path.to_string_lossy().to_string())
    .execute(&pool)
    .await
    .unwrap();

    let plan = plan_disambiguation_repair(&pool).await.unwrap();

    assert_eq!(
        plan.total_candidates, 0,
        "un MBID no debe generar propuesta de renombrado: {:?}",
        plan.items
    );
}

/// #712: un crédito `performer` es un intérprete, no un remezclador. No debe
/// convertirse en «<nombre> Remix» ni proponer renombrar el fichero.
#[tokio::test]
async fn test_performer_credit_is_not_a_remixer() {
    let (pool, temp) = setup_test_db().await;

    sqlx::query("INSERT INTO artists (id, name) VALUES (2, 'David Bowie')")
        .execute(&pool)
        .await
        .unwrap();

    let music_dir = temp.path().join("Gorillaz");
    tokio::fs::create_dir_all(&music_dir).await.unwrap();
    let flac_path = music_dir.join("03 - Heroes.flac");
    tokio::fs::write(&flac_path, b"PERFORMER_IS_NOT_A_REMIXER")
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, track_number)
         VALUES (2602, 'Heroes', 1, 3)",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (2602, 2, 'performer')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO downloads (id, track_id, source_service_id, file_path, file_format)
         VALUES (9602, 2602, 2, ?, 'FLAC')",
    )
    .bind(flac_path.to_string_lossy().to_string())
    .execute(&pool)
    .await
    .unwrap();

    let plan = plan_disambiguation_repair(&pool).await.unwrap();

    assert_eq!(
        plan.total_candidates, 0,
        "un performer no es remezclador: {:?}",
        plan.items
    );
}

/// #885: cancelar para los planes ya empezados; uno que empieza después no se
/// ve afectado ni borra la cancelación del anterior.
#[test]
fn plan_cancellation_is_scoped_to_plans_already_started() {
    let cancellation = PlanCancellation::new();
    let a = cancellation.start();
    cancellation.cancel();
    let b = cancellation.start();
    assert!(cancellation.is_cancelled(a), "el plan A se para");
    assert!(!cancellation.is_cancelled(b), "el plan B sigue");
    assert!(
        cancellation.is_cancelled(a),
        "empezar B no borra la cancelación de A"
    );
}

/// #885: una cancelación con cero filas no publica un informe vacío.
#[tokio::test]
async fn cancelled_plan_with_no_rows_returns_cancelled() {
    let (pool, _temp) = setup_test_db().await;
    let result = plan_disambiguation_repair_with(&pool, || true).await;
    assert_eq!(result.err().as_deref(), Some(PLAN_CANCELLED));
}

/// #885: una cancelación que llega durante la última fila tampoco publica el
/// informe.
#[tokio::test]
async fn cancel_during_the_last_row_returns_cancelled() {
    let (pool, temp) = setup_test_db().await;
    let music_dir = temp.path().join("Gorillaz").join("Gorillaz");
    tokio::fs::create_dir_all(&music_dir).await.unwrap();
    let flac_path = music_dir.join("17 - 19-2000.flac");
    tokio::fs::write(&flac_path, b"AUDIO").await.unwrap();
    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, track_number, isrc) VALUES (2507, '19-2000', 1, 17, 'GBAYE1400480')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO downloads (id, track_id, source_service_id, file_path, file_format) VALUES (806, 2507, 2, ?, 'FLAC')",
    )
    .bind(flac_path.to_string_lossy().to_string())
    .execute(&pool)
    .await
    .unwrap();

    // La comprobación antes de la única fila dice «no»; la de después, «sí».
    let checks = std::cell::Cell::new(0);
    let result = plan_disambiguation_repair_with(&pool, || {
        checks.set(checks.get() + 1);
        checks.get() > 1
    })
    .await;
    assert!(checks.get() >= 2, "se volvió a mirar antes de publicar");
    assert_eq!(result.err().as_deref(), Some(PLAN_CANCELLED));
}

/// #885: plan and execute emit per-item progress, and cooperative execution
/// cancellation stops between tracks while preserving already-committed tracks.
#[tokio::test]
async fn progress_emission_and_cooperative_between_track_execution_cancel() {
    let (pool, temp) = setup_test_db().await;
    let music_dir = temp.path().join("Gorillaz").join("Gorillaz");
    tokio::fs::create_dir_all(&music_dir).await.unwrap();

    let flac_1 = music_dir.join("17 - 19-2000.flac");
    let flac_2 = music_dir.join("18 - 19-2000.flac");
    tokio::fs::write(&flac_1, b"AUDIO-TRACK-1").await.unwrap();
    tokio::fs::write(&flac_2, b"AUDIO-TRACK-2").await.unwrap();

    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, track_number, isrc, file_disambiguator)
         VALUES (3501, '19-2000', 1, 17, 'GBAYE1400480', 'Soulchild Remix'),
                (3502, '19-2000', 1, 18, 'GBAYE1400481', 'Wiseguys Remix')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO downloads (id, track_id, source_service_id, file_path, file_format)
         VALUES (9501, 3501, 2, ?, 'FLAC'),
                (9502, 3502, 2, ?, 'FLAC')",
    )
    .bind(flac_1.to_string_lossy().to_string())
    .bind(flac_2.to_string_lossy().to_string())
    .execute(&pool)
    .await
    .unwrap();

    let mut plan_events: Vec<(String, usize, usize, bool)> = Vec::new();
    let plan = plan_disambiguation_repair_with_progress(
        &pool,
        || false,
        None,
        |phase, current, total, cancelled| {
            plan_events.push((phase.to_string(), current, total, cancelled));
        },
    )
    .await
    .expect("plan should succeed");

    assert_eq!(plan.items.len(), 2);
    assert!(!plan.cancelled);
    assert_eq!(
        plan_events,
        vec![
            ("plan".to_string(), 0, 2, false),
            ("plan".to_string(), 1, 2, false),
            ("plan".to_string(), 2, 2, false),
        ]
    );

    let first_target = PathBuf::from(&plan.items[0].target_audio_path);
    let second_target = PathBuf::from(&plan.items[1].target_audio_path);

    // Cancel after track 1 finishes, before track 2 starts.
    let checks = std::cell::Cell::new(0usize);
    let mut exec_events: Vec<(String, usize, usize, bool)> = Vec::new();
    let report = execute_disambiguation_repair_with_progress(
        &pool,
        plan,
        || {
            let n = checks.get();
            checks.set(n + 1);
            n >= 1
        },
        None,
        |phase, current, total, cancelled| {
            exec_events.push((phase.to_string(), current, total, cancelled));
        },
    )
    .await
    .expect("partial execution should succeed");

    assert!(report.cancelled, "report must be marked cancelled=true");
    assert_eq!(report.total_renamed, 1, "first track must remain committed");
    assert_eq!(
        report.total_skipped, 1,
        "second track must be counted as skipped"
    );
    assert_eq!(report.items.len(), 2);
    assert_eq!(report.items[0].status, "repaired_success");
    assert!(!report.items[0].applied_actions.is_empty());
    assert_eq!(
        report.items[1].status, "ready",
        "second track remains untouched"
    );

    assert!(
        first_target.exists(),
        "first track rename must be preserved on disk"
    );
    assert!(
        flac_2.exists(),
        "second track original file must remain untouched"
    );
    assert!(
        !second_target.exists(),
        "second track target must not be created"
    );

    let db_path_1: String =
        sqlx::query_scalar("SELECT file_path FROM downloads WHERE track_id = 3501")
            .fetch_one(&pool)
            .await
            .unwrap();
    let db_path_2: String =
        sqlx::query_scalar("SELECT file_path FROM downloads WHERE track_id = 3502")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(db_path_1, first_target.to_string_lossy().to_string());
    assert_eq!(db_path_2, flac_2.to_string_lossy().to_string());

    assert_eq!(
        exec_events,
        vec![
            ("execute".to_string(), 0, 2, false),
            ("execute".to_string(), 1, 2, false),
            ("execute".to_string(), 1, 2, true),
        ]
    );
}

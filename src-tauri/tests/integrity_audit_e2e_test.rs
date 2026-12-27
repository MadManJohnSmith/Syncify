//! E2E Test Suite for Sprint S100: Hardening de Descargas en Producción
//!
//! Validates physical file checking, magic bytes validation, staging purge,
//! database referential consistency, and automatic repair routines using production commands.

use sqlx::sqlite::SqlitePool;
use std::fs;
use syncify_tauri_lib::commands::integrity::{
    perform_repair_integrity_issues, perform_run_integrity_audit,
};

async fn create_test_db() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    // Seed services
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (1, 'spotify', 0, 'lossy')")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires')")
        .execute(&pool).await.unwrap();

    pool
}

fn create_temp_test_dir(prefix: &str) -> std::path::PathBuf {
    let temp_dir = std::env::temp_dir().join(format!("{}_{}", prefix, uuid::Uuid::new_v4()));
    fs::create_dir_all(&temp_dir).unwrap();
    temp_dir
}

#[tokio::test]
async fn test_integrity_audit_clean_database_passes() {
    let db = create_test_db().await;
    let temp_dir = create_temp_test_dir("syncify_audit_clean");
    let flac_path = temp_dir.join("valid_track.flac");

    let mut valid_flac_data = Vec::new();
    valid_flac_data.extend_from_slice(b"fLaC");
    valid_flac_data.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]); // STREAMINFO header
    valid_flac_data.resize(42, 0);
    fs::write(&flac_path, &valid_flac_data).unwrap();

    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Valid FLAC Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();

    sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, ?, 'FLAC')")
        .bind(track_id)
        .bind(flac_path.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();

    // Invoke production integrity audit
    let report = perform_run_integrity_audit(&db, Some(temp_dir.to_string_lossy().to_string()))
        .await
        .expect("perform_run_integrity_audit must succeed");

    assert!(
        report.is_healthy,
        "Audit must report healthy for valid file and database state"
    );
    assert_eq!(report.total_tracks_scanned, 1);
    assert_eq!(report.verified_files, 1);
    assert!(report.missing_files.is_empty());
    assert!(report.corrupt_or_zero_byte_files.is_empty());

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn test_integrity_audit_missing_physical_file_detected() {
    let db = create_test_db().await;

    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Missing Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();

    sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, '/non_existent_folder/missing.flac', 'FLAC')")
        .bind(track_id)
        .execute(&db)
        .await
        .unwrap();

    // Invoke production integrity audit
    let report = perform_run_integrity_audit(&db, None)
        .await
        .expect("perform_run_integrity_audit must succeed");

    assert!(
        !report.is_healthy,
        "Audit must flag missing files as unhealthy"
    );
    assert_eq!(
        report.missing_files.len(),
        1,
        "Missing physical file must be flagged in audit"
    );
    assert!(report.missing_files[0].contains("missing.flac"));
}

#[tokio::test]
async fn test_integrity_audit_detects_corrupt_files_and_abandoned_staging() {
    enum Case {
        CorruptFiles,
        AbandonedStaging,
    }
    // Tabla de casos: cada defecto se siembra y se comprueba en su campo del informe.
    for (case, label) in [
        (Case::CorruptFiles, "syncify_audit_corrupt"),
        (Case::AbandonedStaging, "syncify_audit_staging"),
    ] {
        let db = create_test_db().await;
        let temp_dir = create_temp_test_dir(label);

        match case {
            Case::CorruptFiles => {
                let zero_byte = temp_dir.join("zero.flac");
                fs::write(&zero_byte, b"").unwrap();

                let corrupt_header = temp_dir.join("corrupt.flac");
                fs::write(&corrupt_header, b"CORRUPT_NOT_AUDIO_BYTES_HERE").unwrap();

                let t1: i64 = sqlx::query_scalar(
                    "INSERT INTO tracks (title) VALUES ('Zero Byte Track') RETURNING id",
                )
                .fetch_one(&db)
                .await
                .unwrap();
                let t2: i64 = sqlx::query_scalar(
                    "INSERT INTO tracks (title) VALUES ('Corrupt Track') RETURNING id",
                )
                .fetch_one(&db)
                .await
                .unwrap();

                sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, ?, 'FLAC')")
                    .bind(t1).bind(zero_byte.to_string_lossy().to_string()).execute(&db).await.unwrap();
                sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, ?, 'FLAC')")
                    .bind(t2).bind(corrupt_header.to_string_lossy().to_string()).execute(&db).await.unwrap();

                // Production audit detects both zero-byte and corrupt audio magic bytes
                let report = perform_run_integrity_audit(&db, None)
                    .await
                    .expect("perform_run_integrity_audit must succeed");

                assert!(!report.is_healthy);
                assert_eq!(
                    report.corrupt_or_zero_byte_files.len(),
                    2,
                    "Both zero-byte and corrupt header must be flagged"
                );
            }
            Case::AbandonedStaging => {
                let part1 = temp_dir.join("track_1.flac.part");
                let part2 = temp_dir.join("track_2.m4a.partial");
                fs::write(&part1, b"partial data 1").unwrap();
                fs::write(&part2, b"partial data 2").unwrap();

                let report =
                    perform_run_integrity_audit(&db, Some(temp_dir.to_string_lossy().to_string()))
                        .await
                        .expect("perform_run_integrity_audit must succeed");

                assert_eq!(
                    report.abandoned_staging_files.len(),
                    2,
                    "Audit must detect both abandoned staging files"
                );
            }
        }

        let _ = fs::remove_dir_all(&temp_dir);
    }
}

#[tokio::test]
async fn test_integrity_audit_stuck_downloading_repaired() {
    let db = create_test_db().await;

    let tid: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Stuck Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();

    sqlx::query("INSERT INTO download_queue (track_id, status, priority, position) VALUES (?, 'downloading', 50, 0)")
        .bind(tid).execute(&db).await.unwrap();

    // Verify detection in production audit
    let report = perform_run_integrity_audit(&db, None).await.unwrap();
    assert!(report
        .database_inconsistencies
        .iter()
        .any(|s| s.contains("stuck in 'downloading'")));

    // Invoke production repair command to reset stuck items
    let repair_res = perform_repair_integrity_issues(&db, None)
        .await
        .expect("perform_repair_integrity_issues must succeed");

    assert_eq!(repair_res.cleaned_database_entries, 1);

    let queued_count: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM download_queue WHERE status = 'queued'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        queued_count.0, 1,
        "Stuck download must be reset to 'queued' by repair"
    );
}

#[tokio::test]
async fn test_integrity_audit_magic_headers_and_edge_sizes() {
    let db = create_test_db().await;
    let temp_dir = create_temp_test_dir("syncify_audit_headers");

    let valid_cases: [(&str, &str, &[u8]); 5] = [
        (
            "valid_flac.flac",
            "FLAC",
            b"fLaC\x80\x00\x00\x22\x00\x00\x00\x00",
        ),
        (
            "valid_m4a_offset4.m4a",
            "AAC",
            b"\x00\x00\x00\x20ftypM4A \x00\x00\x00\x00",
        ),
        ("valid_m4a_offset0.m4a", "ALAC", b"ftypM4A \x00\x00\x00\x00"),
        (
            "valid_mp3_id3.mp3",
            "MP3",
            b"ID3\x03\x00\x00\x00\x00\x00\x00",
        ),
        (
            "valid_mp3_sync.mp3",
            "MP3",
            &[0xFF, 0xFB, 0x90, 0x64, 0x00, 0x00],
        ),
    ];

    for (filename, fmt, bytes) in valid_cases {
        let path = temp_dir.join(filename);
        fs::write(&path, bytes).unwrap();
        let tid: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(filename)
            .fetch_one(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, ?, ?)",
        )
        .bind(tid)
        .bind(path.to_string_lossy().to_string())
        .bind(fmt)
        .execute(&db)
        .await
        .unwrap();
    }

    // 1-to-3 byte files are neither zero-byte nor header-checked (existing contract)
    for (filename, bytes) in [
        ("tiny_1_byte.flac", &[0x42u8][..]),
        ("tiny_3_bytes.flac", b"abc"),
    ] {
        let path = temp_dir.join(filename);
        fs::write(&path, bytes).unwrap();
        let tid: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(filename)
            .fetch_one(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, ?, 'FLAC')",
        )
        .bind(tid)
        .bind(path.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    }

    let report = perform_run_integrity_audit(&db, Some(temp_dir.to_string_lossy().to_string()))
        .await
        .expect("perform_run_integrity_audit must succeed");

    assert!(
        report.is_healthy,
        "Valid headers and 1-3 byte edge files must keep audit healthy: {:?}",
        report
    );
    assert_eq!(report.total_tracks_scanned, 7);
    assert_eq!(report.verified_files, 5);
    assert!(report.corrupt_or_zero_byte_files.is_empty());
    assert!(report.missing_files.is_empty());
    assert!(report.orphan_files.is_empty());

    // Now add zero-byte, corrupt, and (on Unix when non-root) unreadable files
    let zero_path = temp_dir.join("zero.flac");
    fs::write(&zero_path, b"").unwrap();
    let corrupt_path = temp_dir.join("corrupt.flac");
    fs::write(&corrupt_path, b"NOT_VALID_AUDIO_MAGIC").unwrap();

    for (title, path) in [("zero", &zero_path), ("corrupt", &corrupt_path)] {
        let tid: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(title)
            .fetch_one(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, ?, 'FLAC')",
        )
        .bind(tid)
        .bind(path.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    }

    #[cfg(unix)]
    let unreadable_path = {
        use std::os::unix::fs::PermissionsExt;
        let path = temp_dir.join("unreadable.flac");
        fs::write(&path, b"fLaC\x80\x00\x00\x22\x00\x00\x00\x00").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        // Only register if the current user cannot open a 0o000 file (i.e. non-root)
        if fs::File::open(&path).is_err() {
            let tid: i64 =
                sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('unreadable') RETURNING id")
                    .fetch_one(&db)
                    .await
                    .unwrap();
            sqlx::query(
                "INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, ?, 'FLAC')",
            )
            .bind(tid)
            .bind(path.to_string_lossy().to_string())
            .execute(&db)
            .await
            .unwrap();
            Some(path)
        } else {
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o644));
            let _ = fs::remove_file(&path);
            None
        }
    };

    let report2 = perform_run_integrity_audit(&db, Some(temp_dir.to_string_lossy().to_string()))
        .await
        .expect("perform_run_integrity_audit must succeed");

    assert!(!report2.is_healthy);
    assert!(report2
        .corrupt_or_zero_byte_files
        .iter()
        .any(|s| s.starts_with("Zero-byte file detected:") && s.contains("zero.flac")));
    assert!(report2.corrupt_or_zero_byte_files.iter().any(|s| {
        s.starts_with("Invalid audio container magic header:") && s.contains("corrupt.flac")
    }));

    #[cfg(unix)]
    if let Some(ref path) = unreadable_path {
        use std::os::unix::fs::PermissionsExt;
        assert!(
            report2
                .corrupt_or_zero_byte_files
                .iter()
                .any(|s| s.starts_with("Unreadable file:") && s.contains("unreadable.flac")),
            "Unreadable file must be reported with 'Unreadable file:' prefix: {:?}",
            report2.corrupt_or_zero_byte_files
        );
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
    }

    let _ = fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn test_integrity_audit_large_flac_bounded_header_and_concurrent_responsiveness() {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Instant;

    let db = create_test_db().await;
    let temp_dir = create_temp_test_dir("syncify_audit_large_flac");

    const TRACK_COUNT: usize = 8;
    const FILE_SIZE_BYTES: u64 = 16 * 1024 * 1024; // 16 MiB per FLAC (128 MiB total)

    for i in 0..TRACK_COUNT {
        let flac_path = temp_dir.join(format!("large_track_{i}.flac"));
        let mut file = fs::File::create(&flac_path).unwrap();
        file.write_all(b"fLaC\x80\x00\x00\x22").unwrap();
        file.set_len(FILE_SIZE_BYTES).unwrap();

        let tid: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(format!("Large FLAC {i}"))
            .fetch_one(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES (?, 3, ?, 'FLAC')",
        )
        .bind(tid)
        .bind(flac_path.to_string_lossy().to_string())
        .execute(&db)
        .await
        .unwrap();
    }

    let ticks = Arc::new(AtomicUsize::new(0));
    let ticks_bg = Arc::clone(&ticks);
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);

    let heartbeat = tokio::spawn(async move {
        while !stop_bg.load(Ordering::Relaxed) {
            ticks_bg.fetch_add(1, Ordering::Relaxed);
            tokio::task::yield_now().await;
        }
    });

    let started = Instant::now();
    let report = perform_run_integrity_audit(&db, Some(temp_dir.to_string_lossy().to_string()))
        .await
        .expect("perform_run_integrity_audit must succeed");
    let elapsed = started.elapsed();

    stop.store(true, Ordering::Relaxed);
    heartbeat.await.unwrap();
    let observed_ticks = ticks.load(Ordering::Relaxed);

    eprintln!(
        "[integrity_audit_bench] tracks={} total_mb={} elapsed_ms={:.3} heartbeat_ticks={}",
        TRACK_COUNT,
        (TRACK_COUNT as u64 * FILE_SIZE_BYTES) / (1024 * 1024),
        elapsed.as_secs_f64() * 1000.0,
        observed_ticks
    );

    assert!(report.is_healthy, "Large FLAC audit must be healthy");
    assert_eq!(report.total_tracks_scanned, TRACK_COUNT as i64);
    assert_eq!(report.verified_files, TRACK_COUNT as i64);
    assert!(report.corrupt_or_zero_byte_files.is_empty());
    assert!(report.missing_files.is_empty());
    assert!(report.orphan_files.is_empty());
    assert!(
        observed_ticks > 0,
        "Concurrent Tokio task must make progress while integrity audit runs off-thread"
    );

    let _ = fs::remove_dir_all(&temp_dir);
}

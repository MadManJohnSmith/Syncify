//! Synthetic Integration Test Suite for Sprint S152:
//! Library Physical State vs Downloads SQLite Reconciliation
//!
//! Deterministic in-memory/tempdir integration test suite verifying physical library reconciliation.
//!
//! Validates:
//! 1. Purging historical missing downloads records whose files no longer exist on disk.
//! 2. Re-linking physical orphan audio files in the library directory to `tracks` in DB.
//! 3. Cleaning orphaned staging residuals in `.staging`.
//! 4. Idempotency: Running reconciliation a second time produces 0 purged, 0 relinked, and 100% verified state.

use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::{
    perform_reconcile_library_physical_state, MissingFilePolicy, OrphanPolicy,
    ReconciliationOptions, ReconciliationScope, StagingPolicy,
};
use tempfile::TempDir;

#[tokio::test]
async fn test_library_physical_reconciliation_lifecycle() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test database");

    // Run minimal schema setup
    sqlx::query(
        r#"
        CREATE TABLE services (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            supports_download INTEGER DEFAULT 1
        );
        INSERT INTO services (id, name) VALUES (1, 'spotify'), (2, 'qobuz'), (3, 'tidal');

        CREATE TABLE artists (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL
        );

        CREATE TABLE albums (
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            artist_id INTEGER,
            cover_art_url TEXT
        );

        CREATE TABLE tracks (
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            album_id INTEGER,
            isrc TEXT,
            duration_ms INTEGER,
            download_status TEXT
        );

        CREATE TABLE track_artists (
            id INTEGER PRIMARY KEY,
            track_id INTEGER NOT NULL,
            artist_id INTEGER NOT NULL,
            role TEXT DEFAULT 'primary'
        );

        CREATE TABLE track_sources (
            id INTEGER PRIMARY KEY,
            track_id INTEGER NOT NULL,
            service_id INTEGER NOT NULL,
            service_track_id TEXT,
            available INTEGER DEFAULT 1
        );

        CREATE TABLE downloads (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER UNIQUE REFERENCES tracks(id),
            source_service_id INTEGER REFERENCES services(id),
            file_path TEXT NOT NULL,
            file_format TEXT,
            file_size_bytes INTEGER,
            file_hash TEXT,
            bit_depth INTEGER,
            sample_rate INTEGER,
            metadata_completeness INTEGER DEFAULT 0,
            downloaded_at TEXT DEFAULT CURRENT_TIMESTAMP,
            effective_service TEXT,
            effective_service_track_id TEXT
        );

        CREATE TABLE folder_settings (
            id INTEGER PRIMARY KEY,
            base_folder TEXT NOT NULL
        );
        "#,
    )
    .execute(&pool)
    .await
    .expect("Failed to create test schema");

    let temp_root = TempDir::new().expect("Failed to create temporary directory");
    let base_music_dir = temp_root.path().join("Music");
    let staging_dir = base_music_dir.join(".staging");
    std::fs::create_dir_all(&base_music_dir).unwrap();
    std::fs::create_dir_all(&staging_dir).unwrap();

    let base_music_dir_str = base_music_dir.to_str().unwrap();

    sqlx::query("INSERT INTO folder_settings (id, base_folder) VALUES (1, ?)")
        .bind(base_music_dir_str)
        .execute(&pool)
        .await
        .unwrap();

    // 1. Seed tracks in database
    // Track 1: Existing on disk
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Mid-Air Thief') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, artist_id) VALUES ('Crumbling', ?) RETURNING id",
    )
    .bind(artist_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let track_id_1: i64 = sqlx::query_scalar("INSERT INTO tracks (id, title, album_id, isrc) VALUES (19, 'These Chains', ?, 'USEZ61920802') RETURNING id")
        .bind(album_id).fetch_one(&pool).await.unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id) VALUES (?, ?)")
        .bind(track_id_1)
        .bind(artist_id)
        .execute(&pool)
        .await
        .unwrap();

    // Track 2: Missing on disk (should be purged)
    let track_id_2: i64 = sqlx::query_scalar("INSERT INTO tracks (id, title, album_id, isrc) VALUES (999, 'Deleted Track', ?, 'USXX12345678') RETURNING id")
        .bind(album_id).fetch_one(&pool).await.unwrap();

    // Track 3: Orphan physical file on disk (should be re-linked)
    let artist_id_3: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Vito Bambino') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let album_id_3: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, artist_id) VALUES ('Pracownia', ?) RETURNING id",
    )
    .bind(artist_id_3)
    .fetch_one(&pool)
    .await
    .unwrap();
    let track_id_3: i64 = sqlx::query_scalar("INSERT INTO tracks (id, title, album_id, isrc) VALUES (25, 'Lekko', ?, 'PLUM72300154') RETURNING id")
        .bind(album_id_3).fetch_one(&pool).await.unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id) VALUES (?, ?)")
        .bind(track_id_3)
        .bind(artist_id_3)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 2, '208216979')")
        .bind(track_id_3).execute(&pool).await.unwrap();

    // 2. Create physical files on disk
    fn make_test_flac(path: &std::path::Path, isrc: &str, title: &str, artist: &str) {
        let mut data = Vec::new();
        data.extend_from_slice(b"fLaC");
        data.extend_from_slice(&[0x00, 0x00, 0x00, 0x22]); // STREAMINFO header
        data.extend_from_slice(&[0u8; 34]); // STREAMINFO body (34 bytes)
        data.extend_from_slice(&[0x81, 0x00, 0x00, 0x00]); // PADDING header
        data.extend(vec![0xAA; 1024]);
        std::fs::write(path, &data).unwrap();

        let meta = syncify_flac_writer::FlacMetadata {
            title: title.to_string(),
            artist: artist.to_string(),
            album: "Test Album".to_string(),
            album_artist: None,
            composer: None,
            performers: None,
            work: None,
            genre: None,
            style: None,
            mood: None,
            release_type: None,
            release_status: None,
            release_country: None,
            release_region: None,
            language: None,
            copyright: None,
            label: None,
            barcode: None,
            catalog_number: None,
            original_date: None,
            track_number: 1,
            track_total: 10,
            disc_number: 1,
            disc_total: 1,
            disc_subtitle: None,
            isrc: Some(isrc.to_string()),
            release_year: Some("2026".to_string()),
            release_date: None,
            explicit: None,
            bpm: None,
            initial_key: None,
            energy: None,
            danceability: None,
            loudness: None,
            replaygain_track_gain: None,
            replaygain_track_peak: None,
            replaygain_album_gain: None,
            replaygain_album_peak: None,
            r128_track_gain: None,
            comment: None,
            bit_depth: Some(24),
            sample_rate: Some(48000.0),
            lyrics_lrc: None,
            lyrics_source: None,
            cover_source: None,
            cover_data: None,
            audio_source: Some("Qobuz".to_string()),
            musicbrainz_track_id: None,
            musicbrainz_artist_id: None,
            musicbrainz_album_id: None,
            musicbrainz_albumartist_id: None,
            musicbrainz_release_group_id: None,
            musicbrainz_work_id: None,
            ..Default::default()
        };
        let _ = syncify_flac_writer::apply_and_verify_flac_tags(path, &meta);
    }

    // Real physical file for Track 1
    let track1_dir = base_music_dir.join("Mid-Air Thief").join("Crumbling");
    std::fs::create_dir_all(&track1_dir).unwrap();
    let track1_file = track1_dir.join("02 - These Chains.flac");
    make_test_flac(
        &track1_file,
        "USEZ61920802",
        "These Chains",
        "Mid-Air Thief",
    );

    // Real physical file for Track 3 (Orphan on disk)
    let track3_dir = base_music_dir.join("Vito Bambino").join("Pracownia");
    std::fs::create_dir_all(&track3_dir).unwrap();
    let track3_file = track3_dir.join("08 - Lekko.flac");
    make_test_flac(&track3_file, "PLUM72300154", "Lekko", "Vito Bambino");

    // Staging residual files
    std::fs::write(staging_dir.join("animated.webp"), b"fake-webp-animation").unwrap();
    std::fs::write(staging_dir.join("folder.webp"), b"fake-webp-folder").unwrap();

    // Seed downloads table:
    // Row 1: Valid (points to track1_file)
    sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_format, file_size_bytes) VALUES (?, 2, ?, 'FLAC', 1000)")
        .bind(track_id_1).bind(track1_file.to_str().unwrap()).execute(&pool).await.unwrap();

    // Row 2: Missing (points to non-existent file)
    let missing_path = base_music_dir.join("NonExistent").join("ghost_track.flac");
    sqlx::query("INSERT INTO downloads (track_id, source_service_id, file_path, file_format, file_size_bytes) VALUES (?, 2, ?, 'FLAC', 500)")
        .bind(track_id_2).bind(missing_path.to_str().unwrap()).execute(&pool).await.unwrap();

    // Check pre-state
    let count_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count_before, 2);

    // =========================================================================
    // EXECUTE RECONCILIATION (APPLY MODE WITH EXPLICIT CONFIRMATION)
    // =========================================================================
    let opts = ReconciliationOptions {
        dry_run: false,
        scope: ReconciliationScope::All,
        missing_file_policy: MissingFilePolicy::DeleteRecord,
        orphan_policy: OrphanPolicy::RelinkIfExactIdentity,
        staging_policy: StagingPolicy::PurgeSafeResiduals,
        confirm_delete: Some(true),
        base_folder_override: Some(base_music_dir_str.to_string()),
    };

    let report = perform_reconcile_library_physical_state(&pool, Some(opts.clone()))
        .await
        .expect("Reconciliation must succeed");

    assert_eq!(
        report.purged_missing, 1,
        "Must purge 1 missing download record"
    );
    assert_eq!(
        report.cleaned_staging_residuals, 2,
        "Must clean 2 staging residual files"
    );
    assert_eq!(
        report.verified_total, 1,
        "ISRC alone cannot verify the orphan's edition"
    );
    assert_eq!(report.relinked_orphans, 0);
    assert_eq!(
        report.ambiguous_orphans,
        vec![track3_file.to_str().unwrap()]
    );

    // Verify downloads row for Track 2 (ghost) is removed
    let ghost_dl: Option<(i64,)> = sqlx::query_as("SELECT id FROM downloads WHERE track_id = ?")
        .bind(track_id_2)
        .fetch_optional(&pool)
        .await
        .unwrap();
    assert!(ghost_dl.is_none(), "Missing download row must be purged");

    // Track 3 remains an orphan: ISRC does not prove edition identity.
    let relinked_dl: Option<(String, i64)> =
        sqlx::query_as("SELECT file_path, file_size_bytes FROM downloads WHERE track_id = ?")
            .bind(track_id_3)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert!(
        relinked_dl.is_none(),
        "Unverified orphan must not be linked in downloads"
    );

    // Verify staging directory is clean
    let staging_entries: Vec<_> = std::fs::read_dir(&staging_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .collect();
    assert!(
        staging_entries.is_empty(),
        "Staging directory must have 0 residual files"
    );

    // =========================================================================
    // IDEMPOTENCY CHECK
    // =========================================================================
    let report_second = perform_reconcile_library_physical_state(&pool, Some(opts))
        .await
        .expect("Second reconciliation must succeed");

    assert_eq!(report_second.purged_missing, 0, "Second run must purge 0");
    assert_eq!(
        report_second.relinked_orphans, 0,
        "Second run must re-link 0"
    );
    assert_eq!(
        report_second.cleaned_staging_residuals, 0,
        "Second run must clean 0"
    );
    assert_eq!(
        report_second.verified_total, 1,
        "Only the existing download is verified"
    );
    assert_eq!(
        report_second.ambiguous_orphans,
        vec![track3_file.to_str().unwrap()]
    );
}

async fn setup_reconciliation_schema(pool: &sqlx::SqlitePool) {
    sqlx::query(
        r#"
        CREATE TABLE services (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            supports_download INTEGER DEFAULT 1
        );
        INSERT INTO services (id, name) VALUES (1, 'spotify'), (2, 'qobuz'), (3, 'tidal');

        CREATE TABLE artists (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL
        );

        CREATE TABLE albums (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL,
            artist_id INTEGER,
            cover_art_url TEXT
        );

        CREATE TABLE tracks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL,
            album_id INTEGER,
            isrc TEXT,
            duration_ms INTEGER,
            download_status TEXT
        );

        CREATE TABLE track_artists (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER NOT NULL,
            artist_id INTEGER NOT NULL,
            role TEXT DEFAULT 'primary'
        );

        CREATE TABLE track_sources (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER NOT NULL,
            service_id INTEGER NOT NULL,
            service_track_id TEXT,
            available INTEGER DEFAULT 1
        );

        CREATE TABLE downloads (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER UNIQUE REFERENCES tracks(id),
            source_service_id INTEGER REFERENCES services(id),
            file_path TEXT NOT NULL,
            file_format TEXT,
            file_size_bytes INTEGER,
            file_hash TEXT,
            bit_depth INTEGER,
            sample_rate INTEGER,
            metadata_completeness INTEGER DEFAULT 0,
            downloaded_at TEXT DEFAULT CURRENT_TIMESTAMP,
            effective_service TEXT,
            effective_service_track_id TEXT
        );

        CREATE TABLE folder_settings (
            id INTEGER PRIMARY KEY,
            base_folder TEXT NOT NULL
        );
        "#,
    )
    .execute(pool)
    .await
    .expect("Failed to create reconciliation test schema");
}

fn write_minimal_flac_with_payload(path: &std::path::Path, payload_len: usize) {
    let mut data = Vec::with_capacity(46 + payload_len);
    data.extend_from_slice(b"fLaC");
    data.extend_from_slice(&[0x00, 0x00, 0x00, 0x22]); // STREAMINFO header
    data.extend_from_slice(&[0u8; 34]); // STREAMINFO body (34 bytes)
    data.extend_from_slice(&[0x81, 0x00, 0x00, 0x00]); // PADDING header (last metadata block)
    for i in 0..payload_len {
        data.push(((i * 31 + 17) & 0xFF) as u8);
    }
    std::fs::write(path, &data).expect("Failed to write test FLAC file");
}

#[tokio::test]
async fn test_reconcile_scopes_do_not_flag_tracked_files_as_orphans() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test database");
    setup_reconciliation_schema(&pool).await;

    let temp_root = TempDir::new().unwrap();
    let music_dir = temp_root.path().join("Music");
    let root_a = music_dir.join("RootA");
    let root_b = music_dir.join("RootB");
    std::fs::create_dir_all(&root_a).unwrap();
    std::fs::create_dir_all(&root_b).unwrap();

    sqlx::query("INSERT INTO folder_settings (id, base_folder) VALUES (1, ?)")
        .bind(music_dir.to_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();

    let track_a_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Track A') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let track_b_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Track B') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();

    let file_a = root_a.join("01 - Track A.flac");
    let file_b = root_b.join("02 - Track B.flac");
    let orphan_file = root_a.join("03 - True Orphan.flac");
    write_minimal_flac_with_payload(&file_a, 1024);
    write_minimal_flac_with_payload(&file_b, 1024);
    write_minimal_flac_with_payload(&orphan_file, 1024);

    let dl_a_id: i64 = sqlx::query_scalar(
        "INSERT INTO downloads (track_id, source_service_id, file_path, file_format, file_size_bytes) VALUES (?, 2, ?, 'FLAC', 1070) RETURNING id",
    )
    .bind(track_a_id)
    .bind(file_a.to_str().unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();

    let _dl_b_id: i64 = sqlx::query_scalar(
        "INSERT INTO downloads (track_id, source_service_id, file_path, file_format, file_size_bytes) VALUES (?, 2, ?, 'FLAC', 1070) RETURNING id",
    )
    .bind(track_b_id)
    .bind(file_b.to_str().unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();

    let expected_orphans = vec![orphan_file.to_str().unwrap().to_string()];

    // 1. SelectedDownloadIds containing only dl_a_id must NOT flag file_b as an orphan
    let report_selected_ids = perform_reconcile_library_physical_state(
        &pool,
        Some(ReconciliationOptions {
            dry_run: true,
            scope: ReconciliationScope::SelectedDownloadIds(vec![dl_a_id]),
            missing_file_policy: MissingFilePolicy::ReportOnly,
            orphan_policy: OrphanPolicy::ReportOnly,
            staging_policy: StagingPolicy::ReportOnly,
            confirm_delete: None,
            base_folder_override: Some(music_dir.to_str().unwrap().to_string()),
        }),
    )
    .await
    .expect("SelectedDownloadIds reconciliation must succeed");
    assert_eq!(
        report_selected_ids.orphan_files, expected_orphans,
        "SelectedDownloadIds must not flag tracked files outside the selected IDs as orphans"
    );

    // 2. Empty SelectedDownloadIds must still NOT flag any tracked files as orphans
    let report_empty_ids = perform_reconcile_library_physical_state(
        &pool,
        Some(ReconciliationOptions {
            dry_run: true,
            scope: ReconciliationScope::SelectedDownloadIds(vec![]),
            missing_file_policy: MissingFilePolicy::ReportOnly,
            orphan_policy: OrphanPolicy::ReportOnly,
            staging_policy: StagingPolicy::ReportOnly,
            confirm_delete: None,
            base_folder_override: Some(music_dir.to_str().unwrap().to_string()),
        }),
    )
    .await
    .expect("Empty SelectedDownloadIds reconciliation must succeed");
    assert_eq!(
        report_empty_ids.orphan_files, expected_orphans,
        "Empty SelectedDownloadIds must not flag tracked files as orphans"
    );

    // 3. SelectedRoot(root_a) with parent base_folder_override must NOT flag tracked file_b in root_b
    let report_selected_root = perform_reconcile_library_physical_state(
        &pool,
        Some(ReconciliationOptions {
            dry_run: true,
            scope: ReconciliationScope::SelectedRoot(root_a.to_str().unwrap().to_string()),
            missing_file_policy: MissingFilePolicy::ReportOnly,
            orphan_policy: OrphanPolicy::ReportOnly,
            staging_policy: StagingPolicy::ReportOnly,
            confirm_delete: None,
            base_folder_override: Some(music_dir.to_str().unwrap().to_string()),
        }),
    )
    .await
    .expect("SelectedRoot reconciliation must succeed");
    assert_eq!(
        report_selected_root.orphan_files, expected_orphans,
        "SelectedRoot must not flag tracked files outside the selected root as orphans"
    );

    // 4. All scope must detect only the true orphan
    let report_all = perform_reconcile_library_physical_state(
        &pool,
        Some(ReconciliationOptions {
            dry_run: true,
            scope: ReconciliationScope::All,
            missing_file_policy: MissingFilePolicy::ReportOnly,
            orphan_policy: OrphanPolicy::ReportOnly,
            staging_policy: StagingPolicy::ReportOnly,
            confirm_delete: None,
            base_folder_override: Some(music_dir.to_str().unwrap().to_string()),
        }),
    )
    .await
    .expect("All scope reconciliation must succeed");
    assert_eq!(
        report_all.orphan_files, expected_orphans,
        "All scope must detect only the true orphan"
    );
}

#[tokio::test]
async fn test_reconcile_streaming_orphan_hash_and_unreadable_file_handling() {
    use sha2::Digest;

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test database");
    setup_reconciliation_schema(&pool).await;

    let temp_root = TempDir::new().unwrap();
    let music_dir = temp_root.path().join("Music");
    std::fs::create_dir_all(&music_dir).unwrap();

    sqlx::query("INSERT INTO folder_settings (id, base_folder) VALUES (1, ?)")
        .bind(music_dir.to_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();

    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Large Orphan Track') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();

    // Create an orphan FLAC larger than 2 * 64 KiB so streaming hashing reads multiple chunks
    let large_orphan = music_dir.join("01 - Large Orphan.flac");
    write_minimal_flac_with_payload(&large_orphan, 150 * 1024);

    // Embed explicit SYNCIFY_TRACK_ID Vorbis comment so reconciliation relinks it
    let mut tag = metaflac::Tag::read_from_path(&large_orphan).expect("Read minimal FLAC tag");
    tag.vorbis_comments_mut()
        .set("SYNCIFY_TRACK_ID", vec![track_id.to_string()]);
    tag.vorbis_comments_mut()
        .set("SYNCIFY_AUDIO_SOURCE", vec!["Qobuz".to_string()]);
    tag.save().expect("Save SYNCIFY_TRACK_ID tag to FLAC");

    let expected_bytes = std::fs::read(&large_orphan).unwrap();
    assert!(
        expected_bytes.len() > 128 * 1024,
        "Fixture must span multiple 64 KiB streaming chunks"
    );
    let expected_size = expected_bytes.len() as i64;
    let mut hasher = sha2::Sha256::new();
    hasher.update(&expected_bytes);
    let expected_hash = format!("{:x}", hasher.finalize());

    let report = perform_reconcile_library_physical_state(
        &pool,
        Some(ReconciliationOptions {
            dry_run: false,
            scope: ReconciliationScope::All,
            missing_file_policy: MissingFilePolicy::ReportOnly,
            orphan_policy: OrphanPolicy::RelinkIfExactIdentity,
            staging_policy: StagingPolicy::ReportOnly,
            confirm_delete: Some(false),
            base_folder_override: Some(music_dir.to_str().unwrap().to_string()),
        }),
    )
    .await
    .expect("Reconciliation with exact SYNCIFY_TRACK_ID must succeed");

    assert_eq!(report.relinked_orphans, 1);
    assert!(report.failures.is_empty());

    let (stored_hash, stored_size): (String, i64) =
        sqlx::query_as("SELECT file_hash, file_size_bytes FROM downloads WHERE track_id = ?")
            .bind(track_id)
            .fetch_one(&pool)
            .await
            .expect("Relinked download row must exist");

    assert_eq!(
        stored_hash, expected_hash,
        "Streaming SHA-256 must match full-file SHA-256"
    );
    assert_eq!(
        stored_size, expected_size,
        "Streaming byte count must match physical file size"
    );

    // Verify unreadable orphan files record a failure and do not abort scanning other orphans
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let unreadable_orphan = music_dir.join("02 - Unreadable.flac");
        let readable_orphan = music_dir.join("03 - Readable.flac");
        write_minimal_flac_with_payload(&unreadable_orphan, 1024);
        write_minimal_flac_with_payload(&readable_orphan, 1024);

        std::fs::set_permissions(&unreadable_orphan, std::fs::Permissions::from_mode(0o000))
            .unwrap();

        // Under Linux `unshare -rn` (used by CI for network-isolated tests), the process
        // maps to UID 0 with CAP_DAC_OVERRIDE, so mode 0o000 does not block File::open.
        let unreadable_enforced = std::fs::File::open(&unreadable_orphan).is_err();

        let dry_report = perform_reconcile_library_physical_state(
            &pool,
            Some(ReconciliationOptions {
                dry_run: true,
                scope: ReconciliationScope::All,
                missing_file_policy: MissingFilePolicy::ReportOnly,
                orphan_policy: OrphanPolicy::ReportOnly,
                staging_policy: StagingPolicy::ReportOnly,
                confirm_delete: None,
                base_folder_override: Some(music_dir.to_str().unwrap().to_string()),
            }),
        )
        .await
        .expect("Dry-run scan must complete despite unreadable orphan");

        // Restore permissions so TempDir cleanup succeeds
        std::fs::set_permissions(&unreadable_orphan, std::fs::Permissions::from_mode(0o644))
            .unwrap();

        assert!(
            dry_report
                .ambiguous_orphans
                .contains(&readable_orphan.to_str().unwrap().to_string()),
            "Scan must continue processing readable orphans after an unreadable file"
        );

        if unreadable_enforced {
            assert_eq!(
                dry_report.failures.len(),
                1,
                "Unreadable orphan must append one failure"
            );
            assert!(
                dry_report.failures[0].contains("Failed to read file"),
                "Failure message must preserve 'Failed to read file' prefix: {}",
                dry_report.failures[0]
            );
            assert!(
                !dry_report
                    .ambiguous_orphans
                    .contains(&unreadable_orphan.to_str().unwrap().to_string()),
                "Unreadable orphan must skip relink/ambiguous planning"
            );
        }
    }
}

#[tokio::test]
async fn test_reconcile_synthetic_multi_thousand_file_library() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test database");
    setup_reconciliation_schema(&pool).await;

    let temp_root = TempDir::new().unwrap();
    let music_dir = temp_root.path().join("Music");
    std::fs::create_dir_all(&music_dir).unwrap();

    sqlx::query("INSERT INTO folder_settings (id, base_folder) VALUES (1, ?)")
        .bind(music_dir.to_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();

    const TRACKED_COUNT: usize = 2_000;
    let mut tx = pool.begin().await.unwrap();
    for i in 0..TRACKED_COUNT {
        let dir = music_dir.join(format!("Artist_{:02}", i % 40));
        if i < 40 {
            std::fs::create_dir_all(&dir).unwrap();
        }
        let file_path = dir.join(format!("track_{:04}.flac", i));
        std::fs::write(&file_path, b"fLaC").unwrap();

        let track_id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                .bind(format!("Track {}", i))
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, source_service_id, file_path, file_format, file_size_bytes) VALUES (?, 2, ?, 'FLAC', 4)",
        )
        .bind(track_id)
        .bind(file_path.to_str().unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();

    // Add 1 true orphan
    let orphan_path = music_dir.join("orphan_track.flac");
    write_minimal_flac_with_payload(&orphan_path, 512);

    let start = std::time::Instant::now();
    let report = perform_reconcile_library_physical_state(
        &pool,
        Some(ReconciliationOptions {
            dry_run: true,
            scope: ReconciliationScope::All,
            missing_file_policy: MissingFilePolicy::ReportOnly,
            orphan_policy: OrphanPolicy::ReportOnly,
            staging_policy: StagingPolicy::ReportOnly,
            confirm_delete: None,
            base_folder_override: Some(music_dir.to_str().unwrap().to_string()),
        }),
    )
    .await
    .expect("Synthetic 2,000-file reconciliation must succeed");
    let elapsed = start.elapsed();

    eprintln!(
        "[reconcile benchmark] files={} elapsed={:?}",
        report.before_stats.physical_audio_files, elapsed
    );

    assert_eq!(
        report.before_stats.physical_audio_files,
        (TRACKED_COUNT + 1) as u64
    );
    assert_eq!(
        report.orphan_files,
        vec![orphan_path.to_str().unwrap().to_string()]
    );
    assert!(report.missing_files.is_empty());
}

//! Integration tests for Sprint S112: Legacy Queue Sanitation & Mass Download Guardrails
//!
//! Validates:
//! 1. Classification & quarantine of legacy unresolved rows (SourceIdentityMissing, retry_count=99)
//! 2. Stale source classification (404/NotFound, retry_count=99)
//! 3. Ambiguous source classification (AmbiguousSource, retry_count=99)
//! 4. Source locked items execution and audit report accuracy
//! 5. Preflight dry-run guardrail preventing accidental mass enqueueing

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};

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
async fn test_queue_audit_and_item_classification() {
    let db = create_test_db().await;

    // 1. Setup artist, album, and tracks
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Guardrail Artist') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, upc) VALUES ('Guardrail Album', '112233445566') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(album_id)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();

    // Track 1: Source locked (valid)
    let t1: i64 = sqlx::query_scalar("INSERT INTO tracks (title, album_id, isrc) VALUES ('Track 1 Locked', ?, 'USRC11200001') RETURNING id")
        .bind(album_id).fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, available) VALUES (?, 2, 'qobuz_valid_101', 1)")
        .bind(t1).execute(&db).await.unwrap();

    // Insert into download_queue as source_locked
    sqlx::query(
        r#"
        INSERT INTO download_queue (
            track_id, priority, position, status, quality_preference, resumable,
            service_id, service_name, service_track_id,
            target_title, target_artist, target_album, target_isrc,
            allow_fallback, smart_studio_origin
        ) VALUES (?, 60, 0, 'queued', 'lossless', 1, 2, 'qobuz', 'qobuz_valid_101', 'Track 1 Locked', 'Guardrail Artist', 'Guardrail Album', 'USRC11200001', 0, 1)
        "#
    ).bind(t1).execute(&db).await.unwrap();

    // Track 2: Legacy unresolved (service_track_id is NULL)
    let t2: i64 = sqlx::query_scalar("INSERT INTO tracks (title, album_id, isrc) VALUES ('Track 2 Legacy', ?, 'USRC11200002') RETURNING id")
        .bind(album_id).fetch_one(&db).await.unwrap();
    sqlx::query(
        r#"
        INSERT INTO download_queue (
            track_id, priority, position, status, quality_preference, resumable,
            service_id, service_name, service_track_id,
            target_title, target_artist, target_album, target_isrc,
            allow_fallback, smart_studio_origin
        ) VALUES (?, 60, 1, 'queued', 'lossless', 1, 2, 'qobuz', NULL, 'Track 2 Legacy', 'Guardrail Artist', 'Guardrail Album', 'USRC11200002', 0, 1)
        "#
    ).bind(t2).execute(&db).await.unwrap();

    // Track 3: Stale source (404 / NotFound)
    let t3: i64 = sqlx::query_scalar("INSERT INTO tracks (title, album_id, isrc) VALUES ('Track 3 Stale', ?, 'USRC11200003') RETURNING id")
        .bind(album_id).fetch_one(&db).await.unwrap();
    sqlx::query(
        r#"
        INSERT INTO download_queue (
            track_id, priority, position, status, quality_preference, resumable,
            service_id, service_name, service_track_id,
            target_title, target_artist, target_album, target_isrc,
            allow_fallback, smart_studio_origin, error_message, last_error, retry_count
        ) VALUES (?, 60, 2, 'failed', 'lossless', 1, 2, 'qobuz', 'qobuz_stale_404', 'Track 3 Stale', 'Guardrail Artist', 'Guardrail Album', 'USRC11200003', 0, 1, 'StaleSource: Qobuz returned HTTP 404 (NotFound)', 'StaleSource: Qobuz returned HTTP 404 (NotFound)', 99)
        "#
    ).bind(t3).execute(&db).await.unwrap();

    // Track 4: Ambiguous source
    let t4: i64 = sqlx::query_scalar("INSERT INTO tracks (title, album_id, isrc) VALUES ('Track 4 Ambiguous', ?, 'USRC11200004') RETURNING id")
        .bind(album_id).fetch_one(&db).await.unwrap();
    sqlx::query(
        r#"
        INSERT INTO download_queue (
            track_id, priority, position, status, quality_preference, resumable,
            service_id, service_name, service_track_id,
            target_title, target_artist, target_album, target_isrc,
            allow_fallback, smart_studio_origin, error_message, last_error, retry_count
        ) VALUES (?, 60, 3, 'failed', 'lossless', 1, 2, 'qobuz', NULL, 'Track 4 Ambiguous', 'Guardrail Artist', 'Guardrail Album', 'USRC11200004', 0, 1, 'AmbiguousSource: Multiple competing sources', 'AmbiguousSource: Multiple competing sources', 99)
        "#
    ).bind(t4).execute(&db).await.unwrap();

    // Execute quarantine on legacy unresolved items
    let unresolved_items: Vec<(i64, i64, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT id, track_id, service_name, allow_fallback FROM download_queue WHERE status = 'queued' AND (service_track_id IS NULL OR TRIM(service_track_id) = '')"
    )
    .fetch_all(&db)
    .await
    .unwrap_or_default();

    assert_eq!(
        unresolved_items.len(),
        1,
        "Exactly one legacy unresolved item in queue"
    );
    let (legacy_qid, _, _, _) = unresolved_items[0];

    // Quarantine as SourceIdentityMissing
    let reason = "SourceIdentityMissing: Legacy queue row without locked source identity";
    sqlx::query("UPDATE download_queue SET status = 'failed', error_message = ?, last_error = ?, retry_count = 99 WHERE id = ?")
        .bind(reason)
        .bind(reason)
        .bind(legacy_qid)
        .execute(&db)
        .await
        .unwrap();

    // Audit the download queue
    let rows: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT status, service_track_id, error_message FROM download_queue")
            .fetch_all(&db)
            .await
            .unwrap();

    let mut ready_count = 0i64;
    let mut source_locked_count = 0i64;
    let mut legacy_unresolved_count = 0i64;
    let mut stale_source_count = 0i64;
    let mut ambiguous_source_count = 0i64;
    let mut source_identity_missing_count = 0i64;
    let mut failed_count = 0i64;

    for (status, s_track_id, err_opt) in rows {
        let is_locked = s_track_id
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if is_locked {
            source_locked_count += 1;
        }

        match status.as_str() {
            "queued" => {
                if is_locked {
                    ready_count += 1;
                } else {
                    legacy_unresolved_count += 1;
                }
            }
            "failed" => {
                failed_count += 1;
                let err = err_opt.unwrap_or_default();
                if err.contains("404") || err.contains("NotFound") || err.contains("StaleSource") {
                    stale_source_count += 1;
                } else if err.contains("AmbiguousSource") {
                    ambiguous_source_count += 1;
                } else if err.contains("SourceIdentityMissing") {
                    source_identity_missing_count += 1;
                }
            }
            _ => {}
        }
    }

    assert_eq!(
        ready_count, 1,
        "Only source_locked item remains ready/queued"
    );
    assert_eq!(
        source_locked_count, 2,
        "Two items have locked source ids (1 queued, 1 stale 404)"
    );
    assert_eq!(
        legacy_unresolved_count, 0,
        "No legacy unresolved items remain in queued state"
    );
    assert_eq!(stale_source_count, 1, "One stale source classified");
    assert_eq!(ambiguous_source_count, 1, "One ambiguous source classified");
    assert_eq!(
        source_identity_missing_count, 1,
        "One legacy row quarantined as SourceIdentityMissing"
    );
    assert_eq!(
        failed_count, 3,
        "3 failed items (legacy quarantined, stale, ambiguous)"
    );
}

#[tokio::test]
async fn test_mass_download_preflight_guardrail() {
    let db = create_test_db().await;

    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Preflight Artist') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, upc) VALUES ('Preflight Album', '998877665544') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(album_id)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();

    // Create 150 favorite tracks to simulate mass library
    for i in 1..=150 {
        let tid: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, isrc) VALUES (?, ?, ?) RETURNING id",
        )
        .bind(format!("Preflight Track {:03}", i))
        .bind(album_id)
        .bind(format!("USPF112{:05}", i))
        .fetch_one(&db)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(tid)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();

        if i <= 140 {
            // Valid Qobuz source
            sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, ?, 'FLAC', 16, 44100, 100, 1)")
                .bind(tid).bind(format!("qobuz_pf_{:03}", i)).execute(&db).await.unwrap();
        }
        // 10 tracks have no sources (unresolved)

        sqlx::query(
            "INSERT INTO library_entries (account_id, track_id, is_liked) VALUES (2, ?, 1)",
        )
        .bind(tid)
        .execute(&db)
        .await
        .unwrap();
    }

    // 5 tracks are already downloaded
    for i in 1..=5 {
        let tid: i64 = i;
        sqlx::query("INSERT INTO downloads (track_id, file_path, file_format, file_size_bytes) VALUES (?, ?, 'FLAC', 25000000)")
            .bind(tid).bind(format!("C:/Music/Preflight Track {:03}.flac", i)).execute(&db).await.unwrap();
    }

    // 5 tracks are already in queue
    for i in 6..=10 {
        let tid: i64 = i;
        sqlx::query(
            r#"
            INSERT INTO download_queue (
                track_id, priority, position, status, quality_preference, resumable,
                service_id, service_name, service_track_id,
                target_title, target_artist, target_album, target_isrc,
                allow_fallback, smart_studio_origin
            ) VALUES (?, 60, ?, 'queued', 'lossless', 1, 2, 'qobuz', ?, 'Title', 'Artist', 'Album', 'ISRC', 0, 1)
            "#
        )
        .bind(tid).bind(i).bind(format!("qobuz_pf_{:03}", i)).execute(&db).await.unwrap();
    }

    // Verify initial queue count = 5
    let initial_queued: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM download_queue WHERE status = 'queued'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(initial_queued, 5);

    // Run preflight evaluation (dry_run = true)
    let candidates: Vec<(i64,)> = sqlx::query_as(
        r#"
        SELECT DISTINCT t.id
        FROM tracks t
        LEFT JOIN library_entries le ON le.track_id = t.id
        WHERE le.is_liked = 1
        ORDER BY t.id ASC
        "#,
    )
    .fetch_all(&db)
    .await
    .unwrap();

    let total_candidates = candidates.len() as i64;
    assert_eq!(total_candidates, 150);

    let mut ready_for_queue = 0i64;
    let mut already_downloaded = 0i64;
    let mut already_queued = 0i64;
    let mut unresolved_sources = 0i64;

    for (tid,) in &candidates {
        let dl_exists: Option<(String,)> =
            sqlx::query_as("SELECT file_path FROM downloads WHERE track_id = ? LIMIT 1")
                .bind(tid)
                .fetch_optional(&db)
                .await
                .unwrap();
        if let Some((fp,)) = dl_exists {
            if !fp.trim().is_empty() {
                already_downloaded += 1;
                continue;
            }
        }

        let q_exists: Option<(i64,)> = sqlx::query_as("SELECT id FROM download_queue WHERE track_id = ? AND status IN ('queued', 'downloading') LIMIT 1")
            .bind(tid).fetch_optional(&db).await.unwrap();
        if q_exists.is_some() {
            already_queued += 1;
            continue;
        }

        let src_exists: Option<(String,)> = sqlx::query_as("SELECT service_track_id FROM track_sources WHERE track_id = ? AND service_id = 2 AND available = 1 AND service_track_id IS NOT NULL")
            .bind(tid).fetch_optional(&db).await.unwrap();
        if src_exists.is_none() {
            unresolved_sources += 1;
            continue;
        }

        ready_for_queue += 1;
    }

    assert_eq!(already_downloaded, 5);
    assert_eq!(already_queued, 5);
    assert_eq!(unresolved_sources, 10);
    assert_eq!(ready_for_queue, 130);

    // Verify dry-run did NOT insert any new rows into download_queue
    let queue_count_after_preflight: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM download_queue WHERE status = 'queued'")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(
        queue_count_after_preflight, 5,
        "Preflight must not alter download_queue rows"
    );
}

#[tokio::test]
async fn test_download_favorites_contract_qobuz_5_batch() {
    let db = create_test_db().await;

    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Contract Artist') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, upc) VALUES ('Contract Album', '112233445577') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(album_id)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();

    // Insert 10 tracks linked via library_entries (is_liked=1, account_id=2) and track_sources
    for i in 1..=10 {
        let tid: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, isrc) VALUES (?, ?, ?) RETURNING id",
        )
        .bind(format!("Contract Track {:02}", i))
        .bind(album_id)
        .bind(format!("USCT113{:05}", i))
        .fetch_one(&db)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(tid)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();

        sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 2, ?, 'FLAC', 16, 44100, 100, 1)")
            .bind(tid).bind(format!("qobuz_contract_{:02}", i)).execute(&db).await.unwrap();

        sqlx::query(
            "INSERT INTO library_entries (account_id, track_id, is_liked) VALUES (2, ?, 1)",
        )
        .bind(tid)
        .execute(&db)
        .await
        .unwrap();
    }

    // Query candidate tracks using the canonical query with service_filter = 'qobuz'
    let srv_param = Some("qobuz");
    let mut candidate_track_ids: Vec<i64> = Vec::new();
    let mut seen: std::collections::HashSet<i64> = std::collections::HashSet::new();

    let raw_tracks: Vec<(i64,)> = sqlx::query_as(
        r#"
        SELECT DISTINCT t.id
        FROM tracks t
        LEFT JOIN library_entries le ON le.track_id = t.id
        LEFT JOIN accounts acc_le ON acc_le.id = le.account_id
        LEFT JOIN services s_le ON s_le.id = acc_le.service_id
        LEFT JOIN favorites f ON f.item_type = 'track' AND (f.service_item_id = CAST(t.id AS TEXT) OR f.service_item_id = t.isrc)
        LEFT JOIN accounts acc_f ON acc_f.id = f.account_id
        LEFT JOIN services s_f ON s_f.id = acc_f.service_id
        LEFT JOIN track_sources ts ON ts.track_id = t.id AND ts.available = 1
        LEFT JOIN services s_ts ON s_ts.id = ts.service_id
        WHERE (t.favorite_at IS NOT NULL OR t.is_favorite = 1 OR f.id IS NOT NULL OR le.is_liked = 1)
          AND (? IS NULL OR s_le.name = ? OR s_f.name = ? OR s_ts.name = ?)
        ORDER BY t.id ASC
        "#,
    )
    .bind(srv_param)
    .bind(srv_param)
    .bind(srv_param)
    .bind(srv_param)
    .fetch_all(&db)
    .await
    .unwrap();

    for (tid,) in raw_tracks {
        if seen.insert(tid) {
            candidate_track_ids.push(tid);
        }
    }

    let total_candidates = candidate_track_ids.len() as i64;
    assert_eq!(
        total_candidates, 10,
        "Must discover all 10 candidates from library_entries + track_sources"
    );

    // Apply limit = 5
    let limit = Some(5usize);
    if let Some(lim) = limit {
        candidate_track_ids.truncate(lim);
    }
    assert_eq!(candidate_track_ids.len(), 5);

    let mut enqueued = 0i64;
    for (pos, tid) in candidate_track_ids.iter().enumerate() {
        let (s_id, s_name, s_track_id, t_title, t_artist, t_album, t_isrc): (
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
            JOIN track_sources ts ON ts.track_id = t.id AND ts.available = 1 AND ts.service_track_id IS NOT NULL AND TRIM(ts.service_track_id) != ''
            JOIN services s ON s.id = ts.service_id AND s.name = ?
            WHERE t.id = ?
            ORDER BY COALESCE(ts.quality_score, 0) DESC, COALESCE(ts.bit_depth, 0) DESC
            LIMIT 1
            "#
        )
        .bind(srv_param)
        .bind(tid)
        .fetch_optional(&db)
        .await
        .unwrap()
        .unwrap();

        assert!(s_track_id.is_some());
        assert_eq!(s_name.as_deref(), Some("qobuz"));

        sqlx::query(
            r#"
            INSERT INTO download_queue (
                track_id, priority, position, status, quality_preference, resumable,
                service_id, service_name, service_track_id,
                target_title, target_artist, target_album, target_isrc,
                allow_fallback, smart_studio_origin
            ) VALUES (?, 60, ?, 'queued', 'lossless', 1, ?, ?, ?, ?, ?, ?, ?, 0, 1)
            "#,
        )
        .bind(tid)
        .bind(pos as i64)
        .bind(s_id)
        .bind(&s_name)
        .bind(&s_track_id)
        .bind(&t_title)
        .bind(&t_artist)
        .bind(&t_album)
        .bind(&t_isrc)
        .execute(&db)
        .await
        .unwrap();

        enqueued += 1;
    }

    assert_eq!(enqueued, 5);

    // Verify exactly 5 rows in download_queue, all source-locked
    let queued_rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT track_id, status, service_name, service_track_id FROM download_queue ORDER BY position ASC"
    )
    .fetch_all(&db)
    .await
    .unwrap();

    assert_eq!(queued_rows.len(), 5);
    for (i, row) in queued_rows.iter().enumerate() {
        assert_eq!(row.1, "queued");
        assert_eq!(row.2, "qobuz");
        assert_eq!(row.3, format!("qobuz_contract_{:02}", i + 1));
    }
}

#[tokio::test]
async fn test_guardrail_c3_isrc_and_canonical_signature() {
    use syncify_tauri_lib::commands::{check_queue_guardrail, QueueGuardrailMatch};

    let db = create_test_db().await;

    // 1. Setup artist
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Oasis') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();

    // 2. Track 1: Downloaded with uppercase ISRC without dashes
    let t1: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc) VALUES ('Wonderwall', 258000, 'USRC17607839') RETURNING id"
    )
    .fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(t1)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();
    let music_dir = tempfile::tempdir().unwrap();
    let downloaded_file = music_dir.path().join("01.flac");
    std::fs::write(&downloaded_file, b"fLaC").unwrap();
    sqlx::query("INSERT INTO downloads (track_id, file_path, source_service_id, file_format) VALUES (?, ?, 2, 'FLAC')")
        .bind(t1)
        .bind(downloaded_file.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();

    // Candidate A: same recording ISRC does not prove this remaster is the downloaded edition.
    let t_cand_a: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc) VALUES ('Wonderwall (Remaster)', 258100, 'us-rc1-76-07839') RETURNING id"
    )
    .fetch_one(&db).await.unwrap();
    let res_a = check_queue_guardrail(&db, t_cand_a, None, None, None)
        .await
        .unwrap();
    assert!(
        !matches!(res_a, Some(QueueGuardrailMatch::AlreadyDownloaded { .. })),
        "A remaster must not be tombstoned by recording ISRC alone"
    );

    std::fs::remove_file(&downloaded_file).unwrap();
    let missing_file_result = check_queue_guardrail(&db, t_cand_a, None, None, None)
        .await
        .unwrap();
    assert!(
        !matches!(
            missing_file_result,
            Some(QueueGuardrailMatch::AlreadyDownloaded { .. })
        ),
        "A download row with a missing file must not block another request"
    );

    // 2b. The first equivalent row has no file; a different canonical track
    // with the same ISRC has a surviving file.
    let surviving_file = music_dir.path().join("02.flac");
    std::fs::write(&surviving_file, b"fLaC").unwrap();
    sqlx::query("INSERT INTO downloads (track_id, file_path, source_service_id, file_format) VALUES (?, ?, 2, 'FLAC')")
        .bind(t_cand_a)
        .bind(surviving_file.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    let mixed_rows_result = check_queue_guardrail(&db, t_cand_a, None, None, None)
        .await
        .unwrap();
    assert!(
        matches!(
            mixed_rows_result,
            Some(QueueGuardrailMatch::AlreadyDownloaded { track_id, .. }) if track_id == t_cand_a
        ),
        "A surviving file on an equivalent row must keep AlreadyDownloaded"
    );
    std::fs::remove_file(&surviving_file).unwrap();

    // 3. Track 2: In download_queue (queued) without ISRC
    let t2: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms) VALUES ('Don''t Look Back in Anger', 288000) RETURNING id"
    )
    .fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(t2)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();
    let _q2_id: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status, priority, position) VALUES (?, 'queued', 50, 1) RETURNING id"
    )
    .bind(t2).fetch_one(&db).await.unwrap();

    // Candidate B: title/artist/duration similarity alone is not an exact queue identity.
    let t_cand_b: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms) VALUES ('don''t look back in anger', 289000) RETURNING id"
    )
    .fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(t_cand_b)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();
    let res_b = check_queue_guardrail(&db, t_cand_b, None, None, None)
        .await
        .unwrap();
    assert!(
        !matches!(res_b, Some(QueueGuardrailMatch::AlreadyQueued { .. })),
        "A similar recording must not tombstone a distinct queue item"
    );

    // Candidate C: Same title and artist, but duration difference > 2000 ms (|300000 - 288000| = 12000) -> MUST NOT match
    let t_cand_c: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms) VALUES ('Don''t Look Back in Anger (Live)', 300000) RETURNING id"
    )
    .fetch_one(&db).await.unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(t_cand_c)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();
    let res_c = check_queue_guardrail(&db, t_cand_c, None, None, None)
        .await
        .unwrap();
    assert_eq!(
        res_c, None,
        "Candidate C with Δdur > 2000 ms must not match"
    );
}

/// #459: un fichero por `track_id`. El guardrail compara la calidad del
/// fichero existente con la pedida: igual o peor se omite, mejor se encola
/// una sola vez, y una mejora que ya se intentó no se repite.
#[tokio::test]
async fn test_guardrail_quality_upgrade_dedupe_per_track_id() {
    use syncify_tauri_lib::commands::queue::perform_add_to_queue;
    use syncify_tauri_lib::commands::{check_queue_guardrail_for_quality, QueueGuardrailMatch};

    let db = create_test_db().await;
    let music_dir = tempfile::tempdir().unwrap();

    let track: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc) VALUES ('Upgrade Me', 200000, 'USUP10000001') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let cd_file = music_dir.path().join("Upgrade Me.flac");
    std::fs::write(&cd_file, b"fLaC").unwrap();
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path, source_service_id, file_format, bit_depth, sample_rate) VALUES (?, ?, 2, 'FLAC', 16, 44100)",
    )
    .bind(track)
    .bind(cd_file.to_str().unwrap())
    .execute(&db)
    .await
    .unwrap();
    let original_row: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status, priority, position, quality_preference) VALUES (?, 'complete', 50, 1, 'lossless') RETURNING id",
    )
    .bind(track)
    .fetch_one(&db)
    .await
    .unwrap();

    for same_or_worse in [
        None,
        Some("any"),
        Some("lossless"),
        Some("high"),
        Some("mp3"),
    ] {
        let result = check_queue_guardrail_for_quality(&db, track, None, None, None, same_or_worse)
            .await
            .unwrap();
        assert!(
            matches!(result, Some(QueueGuardrailMatch::AlreadyDownloaded { track_id, .. }) if track_id == track),
            "{same_or_worse:?} does not improve a 16-bit FLAC and must be skipped, got {result:?}"
        );
    }

    let upgrade = check_queue_guardrail_for_quality(&db, track, None, None, None, Some("hires"))
        .await
        .unwrap();
    assert_eq!(
        upgrade, None,
        "hi-res improves the CD file: neither the file nor its complete queue row may block"
    );

    let upgrade_row = perform_add_to_queue(
        &db,
        track,
        Some(50),
        Some("hires".to_string()),
        None,
        Some(2),
        Some("qobuz".to_string()),
        None,
        Some("qobuz_upgrade_1".to_string()),
        None,
        Some("Upgrade Me".to_string()),
        Some("Upgrade Artist".to_string()),
        None,
        None,
        Some(false),
        Some(true),
        None,
        None,
    )
    .await
    .expect("an upgrade must be enqueued");
    assert_ne!(upgrade_row, original_row, "the upgrade is a new queue row");
    let (status, preference): (String, Option<String>) =
        sqlx::query_as("SELECT status, quality_preference FROM download_queue WHERE id = ?")
            .bind(upgrade_row)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status, "queued");
    assert_eq!(preference.as_deref(), Some("hires"));

    // Pedirla otra vez reutiliza la fila: no hay dos mejoras de la misma pista.
    let again = check_queue_guardrail_for_quality(&db, track, None, None, None, Some("hires"))
        .await
        .unwrap();
    assert!(
        matches!(again, Some(QueueGuardrailMatch::AlreadyQueued { queue_id, .. }) if queue_id == upgrade_row),
        "a pending upgrade must dedupe, got {again:?}"
    );

    // El proveedor solo entregó CD: la mejora ya se intentó y no se repite.
    sqlx::query("UPDATE download_queue SET status = 'complete' WHERE id = ?")
        .bind(upgrade_row)
        .execute(&db)
        .await
        .unwrap();
    let retried = check_queue_guardrail_for_quality(&db, track, None, None, None, Some("hires"))
        .await
        .unwrap();
    assert!(
        matches!(retried, Some(QueueGuardrailMatch::AlreadyDownloaded { .. })),
        "an attempted upgrade must not loop, got {retried:?}"
    );

    // La mejora completada a hi-res deja de ser mejorable.
    sqlx::query("UPDATE downloads SET bit_depth = 24, sample_rate = 96000 WHERE track_id = ?")
        .bind(track)
        .execute(&db)
        .await
        .unwrap();
    let hires_done = check_queue_guardrail_for_quality(&db, track, None, None, None, Some("hires"))
        .await
        .unwrap();
    assert!(matches!(
        hires_done,
        Some(QueueGuardrailMatch::AlreadyDownloaded { .. })
    ));
}

/// #459: filas antiguas sin formato. La extensión decide el nivel; una
/// extensión ambigua no se trata como mejorable.
#[tokio::test]
async fn test_guardrail_quality_upgrade_uses_extension_for_legacy_rows() {
    use syncify_tauri_lib::commands::{check_queue_guardrail_for_quality, QueueGuardrailMatch};

    let db = create_test_db().await;
    let music_dir = tempfile::tempdir().unwrap();

    let lossy: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Legacy MP3') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let mp3 = music_dir.path().join("Legacy.mp3");
    std::fs::write(&mp3, b"ID3").unwrap();
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (?, ?)")
        .bind(lossy)
        .bind(mp3.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        check_queue_guardrail_for_quality(&db, lossy, None, None, None, Some("lossless"))
            .await
            .unwrap(),
        None,
        "a lossless request improves a legacy MP3"
    );
    assert!(matches!(
        check_queue_guardrail_for_quality(&db, lossy, None, None, None, Some("high"))
            .await
            .unwrap(),
        Some(QueueGuardrailMatch::AlreadyDownloaded { .. })
    ));

    let ambiguous: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Legacy M4A') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let m4a = music_dir.path().join("Legacy.m4a");
    std::fs::write(&m4a, b"ftyp").unwrap();
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (?, ?)")
        .bind(ambiguous)
        .bind(m4a.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
    assert!(matches!(
        check_queue_guardrail_for_quality(&db, ambiguous, None, None, None, Some("hires"))
            .await
            .unwrap(),
        Some(QueueGuardrailMatch::AlreadyDownloaded { .. })
    ));
}

/// Prueba manual 2026-11-30: Downloads releía la cola entera (hasta 50 000
/// filas) para encontrar las pocas que añadió un job lanzado desde otra vista.
/// Los ids de la cola son crecientes: `after_id` trae solo lo posterior.
#[tokio::test]
async fn get_queue_after_id_returns_only_newer_rows() {
    use syncify_tauri_lib::commands::queue::perform_get_queue;
    let db = create_test_db().await;
    let mut ids = Vec::new();
    for n in 0..5 {
        let track_id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                .bind(format!("Track {n}"))
                .fetch_one(&db)
                .await
                .unwrap();
        let id: i64 = sqlx::query_scalar(
            r#"INSERT INTO download_queue (
                   track_id, priority, position, status, quality_preference, resumable,
                   service_id, service_name, target_title, target_artist, allow_fallback
               ) VALUES (?, 50, ?, 'queued', 'lossless', 1, 3, 'tidal', ?, 'Artist', 0)
               RETURNING id"#,
        )
        .bind(track_id)
        .bind(n)
        .bind(format!("Track {n}"))
        .fetch_one(&db)
        .await
        .unwrap();
        ids.push(id);
    }

    let all = perform_get_queue(&db, None, None, None, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 5);

    let newer = perform_get_queue(&db, None, None, Some(ids[2]), None)
        .await
        .unwrap();
    let mut newer_ids: Vec<i64> = newer.iter().map(|item| item.id).collect();
    newer_ids.sort_unstable();
    assert_eq!(newer_ids, vec![ids[3], ids[4]]);

    let filtered = perform_get_queue(&db, Some("queued".into()), None, Some(ids[3]), None)
        .await
        .unwrap();
    assert_eq!(
        filtered.iter().map(|item| item.id).collect::<Vec<_>>(),
        vec![ids[4]]
    );
}

/// #609 (A1): «Show More» pagina el historial con un cursor `id > ?`; si el
/// orden de página es otro (priority/position/created_at), una página puede
/// contener un id alto y dejar atrás ids menores sin cargar nunca. Con
/// `order_by_id` el orden de página y el cursor comparten clave: las páginas
/// reparten el historial exactamente una vez.
#[tokio::test]
async fn get_queue_order_by_id_partitions_history_exactly() {
    use syncify_tauri_lib::commands::queue::perform_get_queue;
    let db = create_test_db().await;
    let mut ids = Vec::new();
    // Prioridades y posiciones invertidas respecto al id: el orden de cola
    // pone primero al id mayor, que es justo el caso que saltaba filas.
    for (n, (priority, position)) in [(10, 4), (40, 3), (30, 2), (20, 1), (50, 0)]
        .iter()
        .enumerate()
    {
        let track_id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                .bind(format!("Track {n}"))
                .fetch_one(&db)
                .await
                .unwrap();
        let id: i64 = sqlx::query_scalar(
            r#"INSERT INTO download_queue (
                   track_id, priority, position, status, quality_preference, resumable,
                   service_id, service_name, target_title, target_artist, allow_fallback
               ) VALUES (?, ?, ?, 'complete', 'lossless', 1, 3, 'tidal', ?, 'Artist', 0)
               RETURNING id"#,
        )
        .bind(track_id)
        .bind(*priority)
        .bind(*position)
        .bind(format!("History {n}"))
        .fetch_one(&db)
        .await
        .unwrap();
        ids.push(id);
    }
    let mut sorted = ids.clone();
    sorted.sort_unstable();

    // Dos páginas de 3 por id cubren los 5 ids exactamente una vez.
    let page1 = perform_get_queue(&db, Some("complete".into()), Some(3), None, Some(true))
        .await
        .unwrap();
    let page1_ids: Vec<i64> = page1.iter().map(|item| item.id).collect();
    assert_eq!(page1_ids, sorted[..3]);

    let cursor = page1_ids[2];
    let page2 = perform_get_queue(
        &db,
        Some("complete".into()),
        Some(3),
        Some(cursor),
        Some(true),
    )
    .await
    .unwrap();
    let page2_ids: Vec<i64> = page2.iter().map(|item| item.id).collect();
    assert_eq!(page2_ids, sorted[3..]);

    // La página 3 ya no tiene nada: historial agotado, sin duplicados.
    let page3 = perform_get_queue(
        &db,
        Some("complete".into()),
        Some(3),
        Some(page2_ids[1]),
        Some(true),
    )
    .await
    .unwrap();
    assert!(page3.is_empty());

    let mut union = [page1_ids, page2_ids].concat();
    union.sort_unstable();
    assert_eq!(union, sorted);
}

/// #609 (A1): sin `order_by_id` se conserva el orden de cola (priority DESC,
/// position ASC) que pintan activos y en cola.
#[tokio::test]
async fn get_queue_without_order_by_id_keeps_queue_order() {
    use syncify_tauri_lib::commands::queue::perform_get_queue;
    let db = create_test_db().await;
    let mut ids = Vec::new();
    for (n, (priority, position)) in [(10, 0), (50, 1)].iter().enumerate() {
        let track_id: i64 =
            sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                .bind(format!("Track {n}"))
                .fetch_one(&db)
                .await
                .unwrap();
        let id: i64 = sqlx::query_scalar(
            r#"INSERT INTO download_queue (
                   track_id, priority, position, status, quality_preference, resumable,
                   service_id, service_name, target_title, target_artist, allow_fallback
               ) VALUES (?, ?, ?, 'queued', 'lossless', 1, 3, 'tidal', ?, 'Artist', 0)
               RETURNING id"#,
        )
        .bind(track_id)
        .bind(*priority)
        .bind(*position)
        .bind(format!("Queued {n}"))
        .fetch_one(&db)
        .await
        .unwrap();
        ids.push(id);
    }

    let rows = perform_get_queue(&db, Some("queued".into()), None, None, None)
        .await
        .unwrap();
    // priority 50 primero aunque su id sea el segundo.
    assert_eq!(
        rows.iter().map(|item| item.id).collect::<Vec<_>>(),
        vec![ids[1], ids[0]]
    );
}

//! Integration tests for Sprint S112: Legacy Queue Sanitation & Mass Download Guardrails
//!
//! Validates:
//! 1. Classification & quarantine of legacy unresolved rows (SourceIdentityMissing, retry_count=99)
//! 2. Stale source classification (404/NotFound, retry_count=99)
//! 3. Ambiguous source classification (AmbiguousSource, retry_count=99)
//! 4. Source locked items execution and audit report accuracy
//! 5. Preflight dry-run guardrail preventing accidental mass enqueueing
use sqlx::sqlite::SqlitePool;

async fn create_test_db() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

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

/// #828: borrar los ficheros fuera de la app deja filas `downloads` y filas
/// `complete` de la cola huérfanas. Ninguna debe hacer pasar la pista por
/// «ya descargada» ni por «ya en cola»: hay que volver a encolarla.
#[tokio::test]
async fn deleted_file_with_complete_queue_row_is_enqueued_again() {
    use syncify_tauri_lib::commands::queue::perform_add_to_queue;
    use syncify_tauri_lib::commands::{check_queue_guardrail_for_quality, QueueGuardrailMatch};

    let db = create_test_db().await;
    let music_dir = tempfile::tempdir().unwrap();
    let track: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms) VALUES ('Gone', 200000) RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let file = music_dir.path().join("Gone.flac");
    std::fs::write(&file, b"fLaC").unwrap();
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path, source_service_id, file_format) VALUES (?, ?, 2, 'FLAC')",
    )
    .bind(track)
    .bind(file.to_str().unwrap())
    .execute(&db)
    .await
    .unwrap();
    let finished_row: i64 = sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status, priority, position) VALUES (?, 'complete', 50, 1) RETURNING id",
    )
    .bind(track)
    .fetch_one(&db)
    .await
    .unwrap();

    let present = check_queue_guardrail_for_quality(&db, track, None, None, None, None)
        .await
        .unwrap();
    assert!(matches!(
        present,
        Some(QueueGuardrailMatch::AlreadyDownloaded { .. })
    ));

    std::fs::remove_file(&file).unwrap();
    let gone = check_queue_guardrail_for_quality(&db, track, None, None, None, None)
        .await
        .unwrap();
    assert_eq!(
        gone, None,
        "a finished queue row without its file must not block, got {gone:?}"
    );

    let new_row = perform_add_to_queue(
        &db,
        track,
        Some(50),
        None,
        None,
        Some(2),
        Some("qobuz".to_string()),
        None,
        Some("qobuz_gone_1".to_string()),
        None,
        Some("Gone".to_string()),
        Some("Artist".to_string()),
        None,
        None,
        Some(false),
        Some(true),
        None,
        None,
    )
    .await
    .expect("the track must be enqueued again");
    assert_ne!(new_row, finished_row, "a new row, not the finished one");
    let status: String = sqlx::query_scalar("SELECT status FROM download_queue WHERE id = ?")
        .bind(new_row)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(status, "queued");
}

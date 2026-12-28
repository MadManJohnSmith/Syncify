use tempfile::TempDir;

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;

use syncify_tauri_lib::services::incremental_enrichment::{
    EnrichmentMode, IncrementalEnrichmentService, JobStatus,
};

async fn setup_test_db() -> (SqlitePool, TempDir) {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("syncify_test.db");

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&format!("sqlite://{}?mode=rwc", db_path.to_str().unwrap()))
        .await
        .unwrap();

    sqlx::query(
        r#"
        CREATE TABLE artists (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            image_url TEXT,
            bio TEXT
        );

        CREATE TABLE albums (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL,
            release_date TEXT,
            cover_art_url TEXT,
            total_tracks INTEGER
        );

        CREATE TABLE album_artists (
            album_id INTEGER,
            artist_id INTEGER,
            is_primary INTEGER DEFAULT 1,
            PRIMARY KEY (album_id, artist_id)
        );

        CREATE TABLE tracks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL,
            source_title TEXT,
            display_title TEXT,
            file_disambiguator TEXT,
            album_id INTEGER,
            duration_ms INTEGER,
            track_number INTEGER,
            disc_number INTEGER DEFAULT 1,
            isrc TEXT,
            musicbrainz_id TEXT,
            release_year INTEGER,
            genre TEXT,
            subgenre TEXT,
            record_label TEXT,
            bpm REAL,
            musical_key TEXT,
            energy REAL,
            acoustid_fingerprint TEXT,
            explicit INTEGER DEFAULT 0,
            enrichment_status TEXT DEFAULT 'pending',
            enriched_at TEXT,
            enrichment_error TEXT,
            is_favorite INTEGER DEFAULT 0,
            favorite_at TEXT,
            qobuz_id TEXT,
            spotify_id TEXT,
            audio_quality TEXT
        );

        CREATE TABLE track_artists (
            track_id INTEGER,
            artist_id INTEGER,
            role TEXT DEFAULT 'primary',
            PRIMARY KEY (track_id, artist_id, role)
        );

        CREATE TABLE services (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL UNIQUE
        );

        CREATE TABLE track_sources (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER NOT NULL,
            service_id INTEGER NOT NULL,
            service_track_id TEXT NOT NULL,
            service_name TEXT,
            extra_metadata TEXT
        );

        CREATE TABLE downloads (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER NOT NULL,
            source_service_id INTEGER NOT NULL,
            file_path TEXT NOT NULL,
            file_format TEXT NOT NULL,
            file_disambiguator TEXT,
            status TEXT DEFAULT 'completed'
        );
        "#,
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO services (id, name) VALUES (1, 'spotify'), (2, 'qobuz'), (3, 'tidal')",
    )
    .execute(&pool)
    .await
    .unwrap();

    (pool, temp_dir)
}

#[tokio::test]
async fn test_manual_metadata_is_never_replaced() {
    let (pool, _temp) = setup_test_db().await;

    // Track with manual enrichment status
    sqlx::query(
        "INSERT INTO tracks (id, title, source_title, release_year, genre, enrichment_status)
         VALUES (101, 'Bohemian Rhapsody', 'Bohemian Rhapsody', 1975, 'Progressive Rock', 'manual')"
    )
    .execute(&pool)
    .await
    .unwrap();

    let service = IncrementalEnrichmentService::new();
    let summary = service
        .run_enrichment(&pool, EnrichmentMode::RevalidateAll, None, |_| {})
        .await
        .unwrap();

    assert_eq!(summary.total_tracks, 1);
    assert_eq!(summary.skipped_precedence_tracks, 1);
    assert_eq!(summary.modified_tracks, 0);

    let (year, genre, status): (i32, String, String) =
        sqlx::query_as("SELECT release_year, genre, enrichment_status FROM tracks WHERE id = 101")
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(year, 1975);
    assert_eq!(genre, "Progressive Rock");
    assert_eq!(status, "manual");
}

#[tokio::test]
async fn test_complete_track_is_marked_skipped_complete() {
    let (pool, _temp) = setup_test_db().await;

    sqlx::query(
        "INSERT INTO tracks (
            id, title, source_title, release_year, genre, record_label, bpm, musical_key, acoustid_fingerprint, isrc, musicbrainz_id, enrichment_status
        ) VALUES (
            401, 'Clint Eastwood', 'Clint Eastwood', 2001, 'Alternative', 'Parlophone', 168.0, 'Ebm', 'AQAA_sample_fp', 'GBAYE0100010', 'mb-rec-1234', 'enriched'
        )"
    )
    .execute(&pool)
    .await
    .unwrap();

    let service = IncrementalEnrichmentService::new();
    let preview = service
        .preview_enrichment(&pool, EnrichmentMode::IncompleteOnly, None)
        .await
        .unwrap();

    assert_eq!(preview.total_eligible, 0);
    assert_eq!(preview.total_complete, 1);

    let summary = service
        .run_enrichment(&pool, EnrichmentMode::IncompleteOnly, None, |_| {})
        .await
        .unwrap();

    assert_eq!(summary.skipped_complete_tracks, 1);
    assert_eq!(summary.modified_tracks, 0);
}

#[tokio::test]
async fn test_no_audio_path_lrc_or_download_mutation() {
    let (pool, temp) = setup_test_db().await;

    let music_dir = temp.path().join("Gorillaz");
    tokio::fs::create_dir_all(&music_dir).await.unwrap();

    let flac_file = music_dir.join("01 - Clint Eastwood.flac");
    let lrc_file = music_dir.join("01 - Clint Eastwood.lrc");

    tokio::fs::write(&flac_file, b"MOCK_FLAC_AUDIO_PAYLOAD")
        .await
        .unwrap();
    tokio::fs::write(&lrc_file, b"[00:01.00] Mock lyrics")
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO tracks (id, title, source_title) VALUES (501, 'Clint Eastwood', 'Clint Eastwood')"
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO downloads (id, track_id, source_service_id, file_path, file_format)
         VALUES (901, 501, 2, ?, 'FLAC')",
    )
    .bind(flac_file.to_string_lossy().to_string())
    .execute(&pool)
    .await
    .unwrap();

    let service = IncrementalEnrichmentService::new();
    service
        .run_enrichment(&pool, EnrichmentMode::RevalidateAll, None, |_| {})
        .await
        .unwrap();

    // Verify audio file & LRC on disk exist and are unmodified
    assert!(flac_file.exists());
    assert!(lrc_file.exists());
    assert_eq!(
        tokio::fs::read(&flac_file).await.unwrap(),
        b"MOCK_FLAC_AUDIO_PAYLOAD"
    );

    // Verify download table path is untouched
    let db_path: String = sqlx::query_scalar("SELECT file_path FROM downloads WHERE id = 901")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(db_path, flac_file.to_string_lossy().to_string());
}

#[tokio::test]
async fn test_cancellation_and_restart() {
    let (pool, _temp) = setup_test_db().await;

    for i in 1..=5 {
        sqlx::query("INSERT INTO tracks (id, title, source_title) VALUES (?, ?, ?)")
            .bind(700 + i)
            .bind(format!("Track {}", i))
            .bind(format!("Track {}", i))
            .execute(&pool)
            .await
            .unwrap();
    }

    let service = IncrementalEnrichmentService::new();
    service.cancel_job();

    let summary = service
        .run_enrichment(&pool, EnrichmentMode::RevalidateAll, None, |_| {})
        .await
        .unwrap();

    assert_eq!(summary.status, JobStatus::Cancelled);

    // El servicio de la app es global: el siguiente trabajo no nace cancelado.
    let next = service
        .start_enrichment(
            &pool,
            EnrichmentMode::Selection,
            Some(vec![701, 702]),
            |_| {},
        )
        .await
        .unwrap();
    assert_ne!(next.status, JobStatus::Cancelled);
    assert_eq!((next.total_tracks, next.processed_tracks), (2, 2));

    // Restart works cleanly
    let fresh_service = IncrementalEnrichmentService::new();
    let fresh_summary = fresh_service
        .run_enrichment(&pool, EnrichmentMode::RevalidateAll, None, |_| {})
        .await
        .unwrap();

    assert_eq!(fresh_summary.status, JobStatus::Completed);
    assert_eq!(fresh_summary.processed_tracks, 5);
}

/// #712: `musicbrainz_id` es el MBID de la grabación (un UUID), no el
/// comentario de desambiguación de MusicBrainz. Revalidar una pista con MBID
/// no debe escribir `display_title = "Título (<uuid>)"`.
#[tokio::test]
async fn test_recording_mbid_is_not_derived_as_display_title() {
    const MBID: &str = "5441c29d-3602-4898-b1a1-b77fa23b8e50";
    let (pool, _temp) = setup_test_db().await;

    sqlx::query(
        "INSERT INTO tracks (
            id, title, source_title, musicbrainz_id, release_year, genre,
            record_label, bpm, musical_key, enrichment_status
        ) VALUES (601, 'Heroes', 'Heroes', ?, 1977, 'Rock', 'RCA', NULL, 'D', 'enriched')",
    )
    .bind(MBID)
    .execute(&pool)
    .await
    .unwrap();

    // Solo falta `bpm`: se deriva el título sin consultar MusicBrainz.
    let service = IncrementalEnrichmentService::new();
    service
        .run_enrichment(&pool, EnrichmentMode::IncompleteOnly, None, |_| {})
        .await
        .unwrap();

    let (display_title, file_disambiguator): (Option<String>, Option<String>) =
        sqlx::query_as("SELECT display_title, file_disambiguator FROM tracks WHERE id = 601")
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(
        display_title, None,
        "el MBID de la grabación no es una desambiguación de versión"
    );
    assert_eq!(file_disambiguator, None);
}

#[tokio::test]
async fn test_progress_events_are_throttled_scalar_and_preserve_final_summary_items() {
    use std::sync::{Arc, Mutex};
    use syncify_tauri_lib::events::EnrichmentEvent;
    use syncify_tauri_lib::services::incremental_enrichment::EnrichmentProgress;

    let (pool, _temp) = setup_test_db().await;

    const TRACK_COUNT: usize = 50;
    for i in 1..=TRACK_COUNT {
        sqlx::query(
            "INSERT INTO tracks (id, title, source_title, release_year, genre, enrichment_status)
             VALUES (?, ?, ?, 2000, 'Electronic', 'manual')",
        )
        .bind(800 + i as i64)
        .bind(format!("Manual Track {}", i))
        .bind(format!("Manual Track {}", i))
        .execute(&pool)
        .await
        .unwrap();
    }

    let emitted: Arc<Mutex<Vec<EnrichmentProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let emitted_cb = Arc::clone(&emitted);

    let service = IncrementalEnrichmentService::new();
    let summary = service
        .start_enrichment(
            &pool,
            EnrichmentMode::RevalidateAll,
            None,
            move |progress| {
                emitted_cb.lock().unwrap().push(progress.clone());
            },
        )
        .await
        .unwrap();

    let events = emitted.lock().unwrap();
    assert!(
        events.len() >= 2,
        "start and finish transitions must always be emitted immediately"
    );
    assert!(
        events.len() < TRACK_COUNT,
        "fast skip loop should be throttled well below 2N+2 emissions (got {})",
        events.len()
    );

    assert_eq!(events.first().unwrap().status, JobStatus::Running);
    assert_eq!(
        events.first().unwrap().current_phase.as_deref(),
        Some("Resolving")
    );

    let last = events.last().unwrap();
    assert_eq!(last.status, JobStatus::Completed);
    assert_eq!(last.processed_tracks, TRACK_COUNT);
    assert_eq!(last.skipped_precedence_tracks, TRACK_COUNT);
    assert_eq!(last.current_phase.as_deref(), Some("Finished"));
    assert!(last.completed_at.is_some());

    for progress in events.iter() {
        let json = serde_json::to_value(EnrichmentEvent::IncrementalProgress(progress.clone()))
            .expect("serialize progress event");
        assert_eq!(json["kind"], "incrementalProgress");
        assert!(
            json.get("items").is_none(),
            "live progress event must not serialize items"
        );
    }

    assert_eq!(summary.items.len(), TRACK_COUNT);
    let stored = service
        .get_job_status()
        .expect("active_job should retain final summary");
    assert_eq!(stored.items.len(), TRACK_COUNT);
    assert_eq!(stored.status, JobStatus::Completed);
}

//! Integration tests for S123A & FS-05: fallback de identidad entre servicios.
//!
//! Tests:
//! 1. Qobuz 404 + ISRC exacto en Tidal: descarga Tidal.
//! 2. Qobuz 404 + solo titulo/artista: no descarga (AmbiguousSource).
//! 3. FS-05: Suelo mínimo estricto de 320 kbps (nunca descender por debajo de 320).

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use syncify_core_domain::quality::QualityPolicy;
use syncify_tauri_lib::download::orchestrator::DownloadOrchestrator;
use syncify_tauri_lib::download::progress::DownloadRequest;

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

    // Insert active tidal account
    sqlx::query(
        r#"
        INSERT INTO accounts (id, service_id, display_name, email, is_active, credentials_json)
        VALUES (301, 3, 'Tidal Test User', 'test@tidal.com', 1, '{"access_token":"mock_tidal_token","user_id":123,"country_code":"US","expires_in":3600}')
        "#
    )
    .execute(&pool)
    .await
    .unwrap();

    pool
}

#[tokio::test]
async fn test_2_qobuz_404_exact_isrc_in_tidal_downloads_tidal() {
    let db = create_test_db().await;
    let orchestrator = DownloadOrchestrator::new().with_db(db.clone());

    let isrc_val = "GBAYE7700021";

    let _artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('David Bowie') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album_id: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Heroes') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc) VALUES ('Heroes', ?, ?) RETURNING id",
    )
    .bind(album_id)
    .bind(isrc_val)
    .fetch_one(&db)
    .await
    .unwrap();

    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, available) VALUES (?, 3, '555666', 'FLAC', 24, 96000, 1)")
        .bind(track_id).execute(&db).await.unwrap();

    let req = DownloadRequest {
        item_id: "test_qobuz_404_isrc".to_string(),
        isrc: Some(isrc_val.to_string()),
        service_name: Some("qobuz".to_string()),
        service_track_id: Some("999404".to_string()),
        track_name: "Heroes".to_string(),
        artist_name: "David Bowie".to_string(),
        album_name: "Heroes".to_string(),
        duration_ms: 360000,
        quality: "HI_RES_LOSSLESS".to_string(),
        allow_fallback: true,
        strict_quality: false,
        ..Default::default()
    };

    let fallback_res = orchestrator.resolve_edition_identity_fallback(&req).await;
    assert!(fallback_res.is_ok(), "Must resolve via exact ISRC in DB");
    let matched = fallback_res.unwrap();
    assert_eq!(matched.target_service, "tidal");
    assert_eq!(matched.target_track_id, 555666);
    assert_eq!(matched.match_method, "exact_isrc");
    assert_eq!(matched.match_confidence, 1.0);
}

#[tokio::test]
async fn test_4_qobuz_404_only_title_artist_does_not_download() {
    let db = create_test_db().await;
    let orchestrator = DownloadOrchestrator::new().with_db(db.clone());

    let _artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Loose Artist') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album_id: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Loose Album') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id) VALUES ('Loose Track', ?) RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&db)
    .await
    .unwrap();

    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, available) VALUES (?, 3, '444555', 'FLAC', 16, 44100, 1)")
        .bind(track_id).execute(&db).await.unwrap();

    let req = DownloadRequest {
        item_id: "test_loose_metadata".to_string(),
        isrc: None,
        musicbrainz_recording_id: None,
        acoustid_fingerprint: None,
        service_name: Some("qobuz".to_string()),
        service_track_id: Some("999404".to_string()),
        track_name: "Loose Track".to_string(),
        artist_name: "Loose Artist".to_string(),
        album_name: "Loose Album".to_string(),
        quality: "LOSSLESS".to_string(),
        allow_fallback: true,
        ..Default::default()
    };

    let res = orchestrator.resolve_edition_identity_fallback(&req).await;
    assert!(
        res.is_err(),
        "Must reject automatic download for loose metadata match without edition proof"
    );
    let err = res.unwrap_err();
    assert!(
        err.contains("AmbiguousSource"),
        "Error must indicate AmbiguousSource requiring user approval, got: {}",
        err
    );
}

#[tokio::test]
async fn test_11_quality_floor_enforcement_never_below_320() {
    // Policy rule: "solo si no se encuentra en ninguno, bajar a 320 — pero NUNCA por debajo."
    // 320 kbps ("high", "320", "mp3") is the minimum allowable floor.
    assert!(!QualityPolicy::is_below_minimum_floor(
        Some("high"),
        Some("AAC"),
        None
    ));
    assert!(!QualityPolicy::is_below_minimum_floor(
        Some("320"),
        Some("MP3"),
        None
    ));
    assert!(!QualityPolicy::is_below_minimum_floor(
        Some("320kbps"),
        Some("MP3"),
        None
    ));
    assert!(!QualityPolicy::is_below_minimum_floor(
        Some("lossy"),
        Some("AAC"),
        Some(320)
    ));

    // Quality values below 320 kbps must be detected as below floor
    assert!(QualityPolicy::is_below_minimum_floor(
        Some("low"),
        Some("AAC"),
        None
    ));
    assert!(QualityPolicy::is_below_minimum_floor(
        Some("medium"),
        Some("MP3"),
        None
    ));
    assert!(QualityPolicy::is_below_minimum_floor(
        Some("96"),
        Some("AAC"),
        None
    ));
    assert!(QualityPolicy::is_below_minimum_floor(
        Some("128"),
        Some("MP3"),
        None
    ));
    assert!(QualityPolicy::is_below_minimum_floor(
        Some("160"),
        Some("MP3"),
        None
    ));
    assert!(QualityPolicy::is_below_minimum_floor(
        Some("256"),
        Some("AAC"),
        None
    ));
    assert!(QualityPolicy::is_below_minimum_floor(None, None, Some(192)));

    // Stream resolution evaluation with quality below floor must be rejected even with allow_fallback=true
    let decision_low = QualityPolicy::evaluate_stream_resolution(
        "lossless", "low", "AAC", 16, 44100.0, "tidal", "tidal", false, true, 320,
    );
    assert_eq!(
        decision_low.decision,
        syncify_core_domain::quality::QualityDecisionKind::RejectedQuality
    );
    assert!(decision_low
        .reason
        .as_deref()
        .unwrap()
        .contains("below the minimum allowed floor of 320 kbps"));
}

//! Integration test suite for S138A: Preflight de Descargabilidad y Selección Segura de Lote
//!
//! Tests:
//! 1. Lote Spotify sin mapping: NoDownloadProvider, no encola, mensaje explicativo.
//! 2. Qobuz exacto: ReadyExactSource, cuenta activa, encolable.
//! 3. Fallback ISRC: ReadyFallbackExactIdentity, resuelve proveedor descargable.
//! 4. Ambiguous title: Coincidencia débil por título/artista clasifica como AmbiguousSource y no se encola automáticamente.
//! 5. Tidal AAC con strict: Calidad inferior AAC/MP3 rechazada con strict activo -> RejectedQuality.
//! 6. Already downloaded: Pista ya descargada clasifica como AlreadyDownloaded y se separa en contadores.
//! 7. Already queued: Pista ya en cola clasifica como AlreadyQueued y se separa en contadores.
//! 8. Conteos exactos: Resumen de preflight cuadra exactamente con las clasificaciones individuales.
//! 9. Batch solo encola elegibles: Un lote mixto solo encola ReadyExactSource y ReadyFallbackExactIdentity en download_queue.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use syncify_tauri_lib::commands::{evaluate_track_preflight, DownloadPreflightStatus};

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
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (1, 1, 'Spotify User', 'user@spotify.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (2, 2, 'Qobuz User', 'user@qobuz.com', 1)")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (3, 3, 'Tidal User', 'user@tidal.com', 1)")
        .execute(&pool).await.unwrap();

    pool
}

#[tokio::test]
async fn test_3_fallback_exact_isrc_resolves_ready_fallback_exact_identity() {
    let db = create_test_db().await;

    let isrc_code = "USRC17605432";
    // Track with stale direct source on Qobuz, but active Tidal source matching exact ISRC
    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES ('Heroes', ?) RETURNING id")
            .bind(isrc_code)
            .fetch_one(&db)
            .await
            .unwrap();

    // Qobuz direct source is stale 404
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available, availability_status) VALUES (?, 2, 'qobuz_stale_99', 'FLAC', 24, 96000, 120, 1, 'stale_404')")
        .bind(track_id).execute(&db).await.unwrap();

    // Tidal fallback source is active and valid
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 3, 'tidal_heroes_99', 'FLAC', 24, 96000, 120, 1)")
        .bind(track_id).execute(&db).await.unwrap();

    // Requesting Qobuz specifically encounters stale direct source, triggering fallback to Tidal
    let res = evaluate_track_preflight(&db, track_id, Some("qobuz"), Some("lossless"), false, true)
        .await
        .unwrap();

    assert_eq!(
        res.status,
        DownloadPreflightStatus::ReadyFallbackExactIdentity
    );
    assert!(res.is_eligible);
    assert_eq!(res.resolved_service_name.as_deref(), Some("tidal"));
    assert_eq!(
        res.resolved_service_track_id.as_deref(),
        Some("tidal_heroes_99")
    );
    assert_eq!(res.match_method.as_deref(), Some("exact_isrc"));
}

#[tokio::test]
async fn test_4_ambiguous_title_artist_without_exact_identity_is_ambiguous_source() {
    let db = create_test_db().await;

    // Track 1: Source track without ISRC or MBID
    let track_id_1: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Loose Title Song') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();

    // Track 2: Tidal track that shares the same title loosely but no ISRC/MBID
    let track_id_2: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('Loose Title Song') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 3, 'tidal_loose_44', 'FLAC', 16, 44100, 80, 1)")
        .bind(track_id_2).execute(&db).await.unwrap();

    let res = evaluate_track_preflight(&db, track_id_1, None, Some("lossless"), false, true)
        .await
        .unwrap();

    assert_eq!(res.status, DownloadPreflightStatus::AmbiguousSource);
    assert!(!res.is_eligible);
    assert!(res.reason.contains("loose"));
}

#[tokio::test]
async fn test_5_tidal_aac_with_strict_quality_returns_rejected_quality() {
    let db = create_test_db().await;

    // Track requested Hi-Res with strict quality, but source is AAC/lossy
    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('AAC Only Track') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, 3, 'tidal_aac_1', 'AAC', 16, 44100, 40, 1)")
        .bind(track_id).execute(&db).await.unwrap();

    let res = evaluate_track_preflight(&db, track_id, Some("tidal"), Some("hires"), true, true)
        .await
        .unwrap();

    assert_eq!(res.status, DownloadPreflightStatus::RejectedQuality);
    assert!(!res.is_eligible);
    assert!(res.reason.contains("strict"));
}

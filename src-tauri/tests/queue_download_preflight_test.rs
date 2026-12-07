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

#[derive(Clone, Copy)]
struct SourceSeed {
    service_id: i64,
    service_track_id: &'static str,
    format: &'static str,
    bit_depth: i64,
    sample_rate: i64,
    quality_score: i64,
    available: i64,
    availability_status: Option<&'static str>,
}

struct Case {
    name: &'static str,
    title: &'static str,
    tracks: usize,
    isrc: Option<&'static str>,
    sources_on: usize,
    sources: &'static [SourceSeed],
    preferred: Option<&'static str>,
    quality: Option<&'static str>,
    strict: bool,
    allow_fallback: bool,
    status: DownloadPreflightStatus,
    eligible: bool,
    match_method: Option<&'static str>,
    reason_contains: Option<&'static str>,
    resolved_service: Option<&'static str>,
    resolved_track: Option<&'static str>,
}

/// Tabla del mismo armazón (sembrar pistas y fuentes, llamar al preflight,
/// comprobar el veredicto): fallback por ISRC exacto, título ambiguo y AAC con
/// strict.
#[tokio::test]
async fn preflight_status_matrix_covers_fallback_ambiguity_and_quality() {
    let cases = [
        Case {
            name: "fallback ISRC exacto resuelve Tidal",
            title: "Heroes",
            tracks: 1,
            isrc: Some("USRC17605432"),
            sources_on: 0,
            sources: &[
                SourceSeed {
                    service_id: 2,
                    service_track_id: "qobuz_stale_99",
                    format: "FLAC",
                    bit_depth: 24,
                    sample_rate: 96000,
                    quality_score: 120,
                    available: 1,
                    availability_status: Some("stale_404"),
                },
                SourceSeed {
                    service_id: 3,
                    service_track_id: "tidal_heroes_99",
                    format: "FLAC",
                    bit_depth: 24,
                    sample_rate: 96000,
                    quality_score: 120,
                    available: 1,
                    availability_status: None,
                },
            ],
            preferred: Some("qobuz"),
            quality: Some("lossless"),
            strict: false,
            allow_fallback: true,
            status: DownloadPreflightStatus::ReadyFallbackExactIdentity,
            eligible: true,
            match_method: Some("exact_isrc"),
            reason_contains: None,
            resolved_service: Some("tidal"),
            resolved_track: Some("tidal_heroes_99"),
        },
        Case {
            name: "título y artista laxos sin identidad exacta son ambiguos",
            title: "Loose Title Song",
            tracks: 2,
            isrc: None,
            sources_on: 1,
            sources: &[SourceSeed {
                service_id: 3,
                service_track_id: "tidal_loose_44",
                format: "FLAC",
                bit_depth: 16,
                sample_rate: 44100,
                quality_score: 80,
                available: 1,
                availability_status: None,
            }],
            preferred: None,
            quality: Some("lossless"),
            strict: false,
            allow_fallback: true,
            status: DownloadPreflightStatus::AmbiguousSource,
            eligible: false,
            match_method: None,
            reason_contains: Some("loose"),
            resolved_service: None,
            resolved_track: None,
        },
        Case {
            name: "AAC con strict y calidad Hi-Res se rechaza",
            title: "AAC Only Track",
            tracks: 1,
            isrc: None,
            sources_on: 0,
            sources: &[SourceSeed {
                service_id: 3,
                service_track_id: "tidal_aac_1",
                format: "AAC",
                bit_depth: 16,
                sample_rate: 44100,
                quality_score: 40,
                available: 1,
                availability_status: None,
            }],
            preferred: Some("tidal"),
            quality: Some("hires"),
            strict: true,
            allow_fallback: true,
            status: DownloadPreflightStatus::RejectedQuality,
            eligible: false,
            match_method: None,
            reason_contains: Some("strict"),
            resolved_service: None,
            resolved_track: None,
        },
    ];

    for case in cases {
        let db = create_test_db().await;

        let mut track_ids = Vec::new();
        for index in 0..case.tracks {
            let id: i64 = if index == 0 {
                match case.isrc {
                    Some(isrc) => sqlx::query_scalar(
                        "INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id",
                    )
                    .bind(case.title)
                    .bind(isrc)
                    .fetch_one(&db)
                    .await
                    .unwrap(),
                    None => {
                        sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                            .bind(case.title)
                            .fetch_one(&db)
                            .await
                            .unwrap()
                    }
                }
            } else {
                sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                    .bind(case.title)
                    .fetch_one(&db)
                    .await
                    .unwrap()
            };
            track_ids.push(id);
        }

        for source in case.sources {
            let track_id = track_ids[case.sources_on];
            match source.availability_status {
                Some(availability_status) => {
                    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available, availability_status) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)")
                        .bind(track_id)
                        .bind(source.service_id)
                        .bind(source.service_track_id)
                        .bind(source.format)
                        .bind(source.bit_depth)
                        .bind(source.sample_rate)
                        .bind(source.quality_score)
                        .bind(source.available)
                        .bind(availability_status)
                        .execute(&db)
                        .await
                        .unwrap();
                }
                None => {
                    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) VALUES (?, ?, ?, ?, ?, ?, ?, ?)")
                        .bind(track_id)
                        .bind(source.service_id)
                        .bind(source.service_track_id)
                        .bind(source.format)
                        .bind(source.bit_depth)
                        .bind(source.sample_rate)
                        .bind(source.quality_score)
                        .bind(source.available)
                        .execute(&db)
                        .await
                        .unwrap();
                }
            }
        }

        let res = evaluate_track_preflight(
            &db,
            track_ids[0],
            case.preferred,
            case.quality,
            case.strict,
            case.allow_fallback,
        )
        .await
        .unwrap();

        assert_eq!(res.status, case.status, "{}", case.name);
        assert_eq!(res.is_eligible, case.eligible, "{}", case.name);
        if let Some(match_method) = case.match_method {
            assert_eq!(
                res.match_method.as_deref(),
                Some(match_method),
                "{}",
                case.name
            );
        }
        if let Some(reason) = case.reason_contains {
            assert!(res.reason.contains(reason), "{}: {}", case.name, res.reason);
        }
        if let Some(service) = case.resolved_service {
            assert_eq!(
                res.resolved_service_name.as_deref(),
                Some(service),
                "{}",
                case.name
            );
        }
        if let Some(track) = case.resolved_track {
            assert_eq!(
                res.resolved_service_track_id.as_deref(),
                Some(track),
                "{}",
                case.name
            );
        }
    }
}

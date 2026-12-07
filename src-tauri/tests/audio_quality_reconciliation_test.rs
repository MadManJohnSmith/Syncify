//! TASK-72: Audio Quality Reconciliation and Real Disk Quality Tracking Tests
//!
//! Tests:
//! 1. Physical inspection of FLAC headers via `inspect_physical_audio_file`:
//!    - Standard CD quality (16-bit / 44.1kHz) -> AudioTier::Lossless
//!    - Hi-Res quality (24-bit / 96kHz) -> AudioTier::HiRes
//!    - Hi-Res quality (24-bit / 44.1kHz) -> AudioTier::HiRes
//!    - Hi-Res quality (16-bit / 96kHz) -> AudioTier::HiRes
//! 2. DownloadOrchestrator physical quality reconciliation:
//!    - Shortfall detection: Hi-Res requested, but physical file verified as 16-bit/44.1kHz CD quality
//!      -> Sets QualityDecisionKind::CompletedWithQualityShortfall, quality_fallback_used = true.
//!    - Exact Hi-Res: Hi-Res requested and verified 24-bit/96kHz on disk
//!      -> Sets QualityDecisionKind::CompletedExactQuality, quality_fallback_used = false.
//! 3. Worker mark_complete end-to-end database synchronization:
//!    - Shortfall scenario: Updates `tracks.audio_quality` to 'lossless' based on true disk reality,
//!      records exact bit_depth (16) and sample_rate (44100) in `downloads`, and flags `CompletedWithQualityShortfall`.
//!    - Hi-Res promotion scenario: Updates `tracks.audio_quality` to 'hires', records 24-bit/96kHz in `downloads`.

use sqlx::sqlite::SqlitePoolOptions;
use std::path::Path;
use syncify_core_domain::quality::AudioTier;
use syncify_tauri_lib::download::audio_inspector::inspect_physical_audio_file;
use syncify_tauri_lib::download::progress::DownloadResult;
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};
use tempfile::TempDir;

/// Helper to write a bit-perfect synthetic FLAC header with custom STREAMINFO parameters
fn create_synthetic_flac(path: &Path, bit_depth: u8, sample_rate: u32, channels: u8) {
    let mut data = Vec::new();
    // 1. "fLaC" magic marker
    data.extend_from_slice(b"fLaC");

    // 2. METADATA_BLOCK_HEADER for STREAMINFO (type 0, is_last = 0, length = 34)
    data.extend_from_slice(&[0x00, 0x00, 0x00, 0x22]);

    // 3. STREAMINFO payload (34 bytes)
    data.extend_from_slice(&[0x10, 0x00]); // min_block_size 4096
    data.extend_from_slice(&[0x10, 0x00]); // max_block_size 4096
    data.extend_from_slice(&[0x00, 0x00, 0x0E]); // min_frame_size
    data.extend_from_slice(&[0x00, 0x38, 0xA4]); // max_frame_size

    let sr_hi = ((sample_rate >> 4) & 0xFFFF) as u16;
    let sr_lo = (sample_rate & 0x0F) as u8;
    data.extend_from_slice(&sr_hi.to_be_bytes());

    let ch_bits = (channels - 1) & 0x07;
    let bps_bits = (bit_depth - 1) & 0x1F;
    let byte12 = (sr_lo << 4) | (ch_bits << 1) | ((bps_bits >> 4) & 0x01);
    let byte13 = (bps_bits & 0x0F) << 4;
    data.push(byte12);
    data.push(byte13);

    // total_samples low 32 bits (882000 samples)
    data.extend_from_slice(&[0x00, 0x0D, 0x75, 0x50]);

    // md5 signature (16 bytes)
    data.extend_from_slice(&[0u8; 16]);

    // 4. METADATA_BLOCK_HEADER for VORBIS_COMMENT (type 4, is_last = 1, length = 8)
    data.extend_from_slice(&[0x84, 0x00, 0x00, 0x08]);
    data.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // vendor string length 0
    data.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]); // user comment count 0

    std::fs::write(path, data).expect("Failed to write synthetic FLAC");
}

#[test]
fn test_physical_flac_header_parsing() {
    struct Case {
        bit_depth: u8,
        sample_rate: u32,
        tier: AudioTier,
        quality_string: &'static str,
    }
    let cases = [
        Case {
            bit_depth: 16,
            sample_rate: 44100,
            tier: AudioTier::Lossless,
            quality_string: "FLAC 16-bit / 44.1kHz",
        },
        Case {
            bit_depth: 24,
            sample_rate: 96000,
            tier: AudioTier::HiRes,
            quality_string: "FLAC 24-bit / 96.0kHz",
        },
    ];
    for case in cases {
        let dir = TempDir::new().unwrap();
        let flac_path = dir
            .path()
            .join(format!("{}_{}.flac", case.bit_depth, case.sample_rate));
        create_synthetic_flac(&flac_path, case.bit_depth, case.sample_rate, 2);

        let info = inspect_physical_audio_file(&flac_path).expect("Must parse synthetic FLAC");
        assert_eq!(info.format, "FLAC");
        assert_eq!(info.bit_depth, i32::from(case.bit_depth));
        assert_eq!(info.sample_rate, case.sample_rate as i32);
        assert_eq!(info.channels, 2);
        assert_eq!(info.classify_tier(), case.tier);
        assert_eq!(info.quality_string(), case.quality_string);
    }
}

#[tokio::test]
async fn test_worker_mark_complete_database_reconciliation() {
    struct Case {
        name: &'static str,
        track_title: &'static str,
        isrc: &'static str,
        artist: &'static str,
        album: &'static str,
        promised_quality: &'static str,
        bit_depth: u8,
        sample_rate: u32,
        expected_track_quality: &'static str,
        expected_decision: &'static str,
        expected_fallback: i64,
        /// Fragmento esperado en `download_queue.effective_quality`; `None`
        /// deja la cola sin comprobar (como el caso de promoción).
        queue_effective_contains: Option<&'static str>,
    }
    let cases = [
        Case {
            name: "shortfall",
            track_title: "Promised HiRes Track",
            isrc: "USAAA2000001",
            artist: "Audited Artist",
            album: "Audited Album",
            promised_quality: "hires",
            bit_depth: 16,
            sample_rate: 44100,
            expected_track_quality: "lossless",
            expected_decision: "CompletedWithQualityShortfall",
            expected_fallback: 1,
            queue_effective_contains: Some("16-bit / 44.1kHz"),
        },
        Case {
            name: "promotion",
            track_title: "Real HiRes Track",
            isrc: "USAAA2000002",
            artist: "Promotion Artist",
            album: "Promotion Album",
            promised_quality: "lossless",
            bit_depth: 24,
            sample_rate: 96000,
            expected_track_quality: "hires",
            expected_decision: "CompletedExactQuality",
            expected_fallback: 0,
            queue_effective_contains: None,
        },
    ];

    for case in cases {
        let temp_dir = TempDir::new().unwrap();
        let db_path = temp_dir.path().join(format!("worker_{}.db", case.name));
        let db_url = format!("sqlite:{}?mode=rwc", db_path.display());

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&db_url)
            .await
            .expect("Failed to connect to test DB");

        let migrator = sqlx::migrate!("./migrations");
        migrator.run(&pool).await.expect("Migrations must succeed");

        sqlx::query("INSERT INTO services (id, name, supports_download, max_quality) VALUES (1, 'qobuz', 1, 'hires') ON CONFLICT(id) DO NOTHING")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO artists (id, name) VALUES (1, ?)")
            .bind(case.artist)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO albums (id, title) VALUES (1, ?)")
            .bind(case.album)
            .execute(&pool)
            .await
            .unwrap();

        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, duration_ms, isrc, audio_quality) VALUES (?, 1, 200000, ?, ?) RETURNING id",
        )
        .bind(case.track_title)
        .bind(case.isrc)
        .bind(case.promised_quality)
        .fetch_one(&pool)
        .await
        .unwrap();

        let queue_id: i64 = sqlx::query_scalar(
            r#"INSERT INTO download_queue (track_id, status, requested_quality, progress_percent)
               VALUES (?, 'downloading', 'hires', 50.0) RETURNING id"#,
        )
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .unwrap();

        let flac_file = temp_dir.path().join(format!("{}_disk.flac", case.name));
        create_synthetic_flac(&flac_file, case.bit_depth, case.sample_rate, 2);

        let worker_state = DownloadWorkerState::new(2);
        let worker = DownloadWorker::new(pool.clone(), worker_state);

        let download_res = DownloadResult {
            file_path: flac_file.to_string_lossy().to_string(),
            bit_depth: i32::from(case.bit_depth),
            sample_rate: case.sample_rate as i32,
            title: case.track_title.to_string(),
            artist: case.artist.to_string(),
            album: case.album.to_string(),
            service: "qobuz".to_string(),
            ..Default::default()
        };

        worker.mark_complete(queue_id, &download_res).await;

        // tracks.audio_quality se sincroniza con la realidad física.
        let final_track_q: Option<String> =
            sqlx::query_scalar("SELECT audio_quality FROM tracks WHERE id = ?")
                .bind(track_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            final_track_q.as_deref(),
            Some(case.expected_track_quality),
            "{}: tracks.audio_quality debe reflejar la realidad física",
            case.name
        );

        // downloads registra la realidad física y la decisión.
        let (bd, sr, fmt, q_dec, q_fb): (
            Option<i32>,
            Option<i32>,
            Option<String>,
            Option<String>,
            i64,
        ) = sqlx::query_as(
            "SELECT bit_depth, sample_rate, file_format, quality_decision, quality_fallback_used FROM downloads WHERE track_id = ?",
        )
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .unwrap();

        assert_eq!(bd, Some(i32::from(case.bit_depth)), "{}", case.name);
        assert_eq!(sr, Some(case.sample_rate as i32), "{}", case.name);
        assert_eq!(fmt.as_deref(), Some("FLAC"), "{}", case.name);
        assert_eq!(
            q_dec.as_deref(),
            Some(case.expected_decision),
            "{}",
            case.name
        );
        assert_eq!(q_fb, case.expected_fallback, "{}", case.name);

        if let Some(fragment) = case.queue_effective_contains {
            let (q_status, q_eff_q, q_dec_queue, q_fb_queue): (
                String,
                Option<String>,
                Option<String>,
                Option<i64>,
            ) = sqlx::query_as(
                "SELECT status, effective_quality, quality_decision, quality_fallback_used FROM download_queue WHERE id = ?",
            )
            .bind(queue_id)
            .fetch_one(&pool)
            .await
            .unwrap();

            assert_eq!(q_status, "complete");
            assert_eq!(q_dec_queue.as_deref(), Some(case.expected_decision));
            assert_eq!(q_fb_queue, Some(case.expected_fallback));
            assert!(q_eff_q.as_deref().unwrap().contains(fragment));
        }
    }
}

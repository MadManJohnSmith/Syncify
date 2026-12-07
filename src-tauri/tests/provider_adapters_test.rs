use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use anyhow::Result;
use sqlx::SqlitePool;
use syncify_tauri_lib::download::progress::{DownloadRequest, DownloadResult};
use syncify_tauri_lib::download::provider_gateway::{
    DownloadProvider, ProviderRequest, ProviderRouting,
};
use syncify_tauri_lib::download::providers::qobuz::{QobuzEngine, QobuzProvider};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

fn write_synthetic_flac(path: &Path) {
    let mut flac_bytes = Vec::new();
    flac_bytes.extend_from_slice(b"fLaC");
    flac_bytes.extend_from_slice(&[0x80, 0x00, 0x00, 0x22]);
    let mut streaminfo = [0u8; 34];
    streaminfo[0..2].copy_from_slice(&4608u16.to_be_bytes());
    streaminfo[2..4].copy_from_slice(&4608u16.to_be_bytes());
    streaminfo[10] = 0x0A;
    streaminfo[11] = 0xC4;
    streaminfo[12] = 0x42;
    streaminfo[13] = 0xF0;
    flac_bytes.extend_from_slice(&streaminfo);
    flac_bytes.extend_from_slice(&[0xFF, 0xF8, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00]);
    std::fs::write(path, &flac_bytes).unwrap();
}

fn test_request(dir: &Path) -> ProviderRequest {
    ProviderRequest::new(DownloadRequest {
        item_id: "p5-1".to_string(),
        track_name: "Adapter Track".to_string(),
        artist_name: "Adapter Artist".to_string(),
        album_name: "Adapter Album".to_string(),
        output_dir: dir.to_string_lossy().to_string(),
        quality: "lossless".to_string(),
        service_name: Some("qobuz".to_string()),
        service_track_id: Some("qobuz-track-1".to_string()),
        ..Default::default()
    })
    .with_account(Some(11))
}

/// Motor grabador de Qobuz: entrega un FLAC sintético con las métricas dadas.
struct RecordingEngine {
    service: &'static str,
    bit_depth: i32,
    sample_rate: i32,
}

impl RecordingEngine {
    fn delivering(service: &'static str, bit_depth: i32, sample_rate: i32) -> Arc<Self> {
        Arc::new(Self {
            service,
            bit_depth,
            sample_rate,
        })
    }
}

impl QobuzEngine for RecordingEngine {
    fn download<'a>(
        &'a self,
        request: &'a DownloadRequest,
        _db: Option<&'a SqlitePool>,
        _cancel_token: Option<&'a CancellationToken>,
    ) -> Pin<Box<dyn Future<Output = Result<DownloadResult>> + Send + 'a>> {
        let service = self.service.to_string();
        let bit_depth = self.bit_depth;
        let sample_rate = self.sample_rate;
        let output_dir = request.output_dir.clone();
        let title = request.track_name.clone();
        let artist = request.artist_name.clone();
        let album = request.album_name.clone();
        Box::pin(async move {
            let path = Path::new(&output_dir).join(format!("{service}_adapter.flac"));
            write_synthetic_flac(&path);
            Ok(DownloadResult {
                file_path: path.to_string_lossy().to_string(),
                service,
                bit_depth,
                sample_rate,
                title,
                artist,
                album,
                ..Default::default()
            })
        })
    }
}

#[tokio::test]
async fn routing_is_applied_to_the_result() {
    let dir = TempDir::new().unwrap();
    let engine = RecordingEngine::delivering("qobuz", 16, 44100);
    let provider = QobuzProvider::new(engine, None);
    let request = test_request(dir.path()).with_routing(ProviderRouting {
        origin_service: Some("deezer".to_string()),
        origin_service_track_id: Some("dz-1".to_string()),
        effective_service_track_id: Some("qz-1".to_string()),
        match_method: Some("isrc_match".to_string()),
        match_confidence: Some(0.87),
        fallback_reason: Some("quality".to_string()),
    });

    let delivery = provider.download(&request, None).await.unwrap();

    assert_eq!(delivery.result.origin_service.as_deref(), Some("deezer"));
    assert_eq!(
        delivery.result.origin_service_track_id.as_deref(),
        Some("dz-1")
    );
    assert_eq!(delivery.result.effective_service.as_deref(), Some("qobuz"));
    assert_eq!(
        delivery.result.effective_service_track_id.as_deref(),
        Some("qz-1")
    );
    assert_eq!(delivery.result.match_method.as_deref(), Some("isrc_match"));
    assert_eq!(delivery.result.match_confidence, Some(0.87));
    assert_eq!(delivery.result.fallback_reason.as_deref(), Some("quality"));
}

#[tokio::test]
async fn quality_reconciliation_overrides_declared_metrics() {
    let dir = TempDir::new().unwrap();
    let engine = RecordingEngine::delivering("qobuz", 24, 48000);
    let provider = QobuzProvider::new(engine, None);

    let delivery = provider
        .download(&test_request(dir.path()), None)
        .await
        .unwrap();

    assert_eq!(
        delivery.result.bit_depth, 16,
        "manda el FLAC sintético, no lo declarado por el motor"
    );
    assert_eq!(delivery.result.sample_rate, 44100);
    assert_eq!(delivery.bit_depth, 16);
    assert_eq!(delivery.sample_rate, 44100);
    assert!(delivery.quality_decision.is_some());
}

//! D12 (#124, #460): adaptador nativo de SoundCloud, sin red.
//!
//! Dos servidores locales: la API (donde debe viajar el token) y el CDN (donde
//! no). Los segmentos fMP4 de `fixtures/soundcloud_hls` son 3 s de silencio AAC.

use std::sync::{Arc, Mutex};

use syncify_tauri_lib::download::orchestrator::DownloadOrchestrator;
use syncify_tauri_lib::download::progress::DownloadRequest;
use syncify_tauri_lib::download::providers::SoundCloudProvider;
use syncify_tauri_lib::download::soundcloud::{
    parse_playlist, select_transcoding, Playlist, SoundCloudDownloader, StreamKind, Transcoding,
};
use syncify_tauri_lib::services::soundcloud::normalize_oauth_token;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const INIT: &[u8] = include_bytes!("fixtures/soundcloud_hls/init.mp4");
const SEG0: &[u8] = include_bytes!("fixtures/soundcloud_hls/seg0.m4s");
const SEG1: &[u8] = include_bytes!("fixtures/soundcloud_hls/seg1.m4s");
const SEG2: &[u8] = include_bytes!("fixtures/soundcloud_hls/seg2.m4s");
const SEG3: &[u8] = include_bytes!("fixtures/soundcloud_hls/seg3.m4s");

type Seen = Arc<Mutex<Vec<(String, Option<String>)>>>;
type Responder = Arc<dyn Fn(&str) -> (u16, Vec<u8>) + Send + Sync>;

async fn spawn_mock(responder: Responder) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (responder, log) = (responder.clone(), log.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                let target = raw.split_whitespace().nth(1).unwrap_or("").to_string();
                let authorization = raw.lines().find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("authorization")
                        .then(|| value.trim().to_string())
                });
                log.lock().unwrap().push((target.clone(), authorization));
                let (status, body) = responder(&target);
                let head = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(head.as_bytes()).await;
                let _ = socket.write_all(&body).await;
                let _ = socket.flush().await;
            });
        }
    });
    (base, seen)
}

async fn cdn(playlist_extra: &'static str) -> (String, Seen) {
    spawn_mock(Arc::new(move |target| match target {
        "/media.m3u8" => (
            200,
            format!(
                "#EXTM3U\n{playlist_extra}#EXT-X-MAP:URI=\"init.mp4\"\n\
                 #EXTINF:1,\nseg0.m4s\n#EXTINF:1,\nseg1.m4s\n\
                 #EXTINF:1,\nseg2.m4s\n#EXTINF:1,\nseg3.m4s\n#EXT-X-ENDLIST\n"
            )
            .into_bytes(),
        ),
        "/init.mp4" => (200, INIT.to_vec()),
        "/seg0.m4s" => (200, SEG0.to_vec()),
        "/seg1.m4s" => (200, SEG1.to_vec()),
        "/seg2.m4s" => (200, SEG2.to_vec()),
        "/seg3.m4s" => (200, SEG3.to_vec()),
        _ => (404, Vec::new()),
    }))
    .await
}

/// API falsa: una pista con un transcoding HLS del protocolo pedido.
async fn api(cdn_base: String, protocol: &'static str, policy: &'static str) -> (String, Seen) {
    let base: Arc<Mutex<String>> = Arc::default();
    let own = base.clone();
    let (url, seen) = spawn_mock(Arc::new(move |target| {
        let path = target.split('?').next().unwrap_or("");
        let body = match path {
            "/tracks/42" => serde_json::json!({
                "id": 42, "title": "Quiet", "duration": 3000, "full_duration": 3000,
                "policy": policy, "streamable": true, "downloadable": false,
                "media": { "transcodings": [{
                    "url": format!("{}/media/42/{protocol}", own.lock().unwrap()),
                    "format": { "protocol": protocol, "mime_type": "audio/mp4; codecs=\"mp4a.40.2\"" }
                }]}
            }),
            p if p.starts_with("/media/42/") => {
                serde_json::json!({ "url": format!("{cdn_base}/media.m3u8") })
            }
            _ => return (404, b"{}".to_vec()),
        };
        (200, body.to_string().into_bytes())
    }))
    .await;
    *base.lock().unwrap() = url.clone();
    (url, seen)
}

async fn database() -> (sqlx::SqlitePool, i64) {
    // Idempotente entre tests: el segundo `init` solo devuelve error.
    let _ = syncify_tauri_lib::crypto::init_crypto([7u8; 32]);
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let credentials = syncify_tauri_lib::crypto::encrypt(
        &serde_json::json!({ "oauth_token": "OAuth test-token-0123456789" }).to_string(),
    )
    .expect("encrypt");
    let account_id = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active, credentials_json) \
         SELECT id, 'SoundCloud Test', 1, ? FROM services WHERE name = 'soundcloud' RETURNING id",
    )
    .bind(credentials)
    .fetch_one(&pool)
    .await
    .expect("account");
    (pool, account_id)
}

fn request(output_dir: &std::path::Path, quality: &str) -> DownloadRequest {
    serde_json::from_value(serde_json::json!({
        "item_id": "sc-test", "isrc": null, "spotify_id": null,
        "service_name": "soundcloud", "service_track_id": "42", "service_album_id": null,
        "track_name": "Quiet", "artist_name": "Someone", "album_name": "Silence",
        "album_artist": null, "duration_ms": 3000, "track_number": 1, "disc_number": 1,
        "total_tracks": 1, "release_date": null, "cover_url": null,
        "output_dir": output_dir.to_string_lossy(), "quality": quality,
        "embed_lyrics": false, "embed_artwork": false,
        "smart_studio_origin": false, "allow_fallback": false
    }))
    .expect("request")
}

fn orchestrator(pool: &sqlx::SqlitePool, api_base: String) -> DownloadOrchestrator {
    let engine = Arc::new(SoundCloudDownloader::new().with_api_base(api_base));
    DownloadOrchestrator::new()
        .with_db(pool.clone())
        .with_provider_override(
            "soundcloud",
            Arc::new(SoundCloudProvider::new(engine, Some(pool.clone()))),
        )
}

#[test]
fn oauth_prefix_is_sent_once() {
    for raw in ["abc", "OAuth abc", "OAuth OAuth abc", "  oauth   abc "] {
        assert_eq!(normalize_oauth_token(raw), "abc");
    }
}

#[test]
fn only_unprotected_full_transcodings_are_chosen() {
    let make = |protocol: &str, mime: &str, snipped: bool| -> Transcoding {
        serde_json::from_value(serde_json::json!({
            "url": "https://api.test/x", "snipped": snipped,
            "format": { "protocol": protocol, "mime_type": mime }
        }))
        .unwrap()
    };
    let protected = [
        make("ctr-encrypted-hls", "audio/mp4", false),
        make("cbc-encrypted-hls", "audio/mp4", false),
        make("hls", "audio/mpeg", true),
        make("hls", "audio/ogg; codecs=\"opus\"", false),
    ];
    assert!(select_transcoding(&protected).is_none());

    let open = [
        make("hls", "audio/mpeg", false),
        make("hls", "audio/mp4", false),
    ];
    assert_eq!(select_transcoding(&open).unwrap().1, StreamKind::Aac);
}

#[test]
fn encrypted_playlists_are_rejected_and_uris_resolved() {
    let base = reqwest::Url::parse("https://cdn.test/a/media.m3u8?sig=1").unwrap();
    let encrypted = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:1,\ns.ts\n";
    assert!(parse_playlist(encrypted, &base)
        .unwrap_err()
        .to_string()
        .contains("encrypted"));
    assert!(parse_playlist("<html>", &base).is_err());

    let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1\nlow.m3u8\n\
                  #EXT-X-STREAM-INF:BANDWIDTH=9\nhigh.m3u8\n";
    assert_eq!(
        parse_playlist(master, &base).unwrap(),
        Playlist::Master(reqwest::Url::parse("https://cdn.test/a/high.m3u8").unwrap())
    );
}

#[tokio::test]
async fn hls_aac_is_concatenated_tagged_and_the_token_stays_on_the_api() {
    let (cdn_base, cdn_seen) = cdn("").await;
    let (api_base, api_seen) = api(cdn_base, "hls", "ALLOW").await;
    let (pool, account_id) = database().await;
    let library = tempfile::tempdir().unwrap();

    let result = orchestrator(&pool, api_base)
        .download_track_cancellable(&request(library.path(), "high"), None)
        .await
        .expect("delivery");

    assert_eq!(result.service, "soundcloud");
    assert_eq!(result.account_id, Some(account_id));
    assert!(result.file_path.ends_with("Someone - Quiet.m4a"));
    let tag = mp4ameta::Tag::read_from_path(&result.file_path).expect("readable m4a");
    assert_eq!(tag.title(), Some("Quiet"));
    assert!(tag.duration().as_secs_f64() > 2.5);

    let api_seen = api_seen.lock().unwrap();
    assert!(api_seen
        .iter()
        .all(|(_, auth)| auth.as_deref() == Some("OAuth test-token-0123456789")));
    let cdn_seen = cdn_seen.lock().unwrap();
    assert_eq!(cdn_seen.len(), 6, "playlist, init and four segments");
    assert!(cdn_seen.iter().all(|(_, auth)| auth.is_none()));
}

#[tokio::test]
async fn protected_preview_and_lossless_requests_fail_without_leaving_files() {
    let cases = [
        ("ctr-encrypted-hls", "ALLOW", "high", "", "protected"),
        ("hls", "SNIP", "high", "", "preview"),
        ("hls", "ALLOW", "LOSSLESS", "", "RejectedQuality"),
        (
            "hls",
            "ALLOW",
            "high",
            "#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://k\"\n",
            "encrypted",
        ),
    ];
    for (protocol, policy, quality, extra, expected) in cases {
        let (cdn_base, _) = cdn(extra).await;
        let (api_base, _) = api(cdn_base, protocol, policy).await;
        let (pool, _) = database().await;
        let library = tempfile::tempdir().unwrap();

        let error = orchestrator(&pool, api_base)
            .download_track_cancellable(&request(library.path(), quality), None)
            .await
            .expect_err(expected)
            .to_string();

        assert!(error.contains(expected), "{expected}: {error}");
        let audio = std::fs::read_dir(library.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_file())
            .count();
        assert_eq!(audio, 0, "{expected}");
    }
}

#[tokio::test]
async fn a_401_is_reported_as_requires_auth() {
    let (api_base, _) = spawn_mock(Arc::new(|_| (401, b"{}".to_vec()))).await;
    let (pool, _) = database().await;
    let library = tempfile::tempdir().unwrap();

    let error = orchestrator(&pool, api_base)
        .download_track_cancellable(&request(library.path(), "high"), None)
        .await
        .expect_err("401")
        .to_string();

    assert!(error.contains("RequiresAuth"), "{error}");
}

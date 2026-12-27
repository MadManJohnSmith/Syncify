//! SSRF (CWE-918) regression tests for Syncify's shared URL validator,
//! redirect-safe HTTP client, and affected Rust media fetchers.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sqlx::SqlitePool;
use syncify_core_domain::url_guard::OutboundUrlPolicy;
use syncify_tauri_lib::commands::lyrics::materialize_missing_covers_pool;
use syncify_tauri_lib::download::cover_art::{
    fetch_cover_uncached, CoverCache, CoverError, CoverIdentity,
};
use syncify_tauri_lib::download::http_client::{build_central_http_client, validate_outbound_url};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_counting_server() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local_addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_task = hits.clone();
    let handle = tokio::spawn(async move {
        loop {
            let Ok(Ok((mut socket, _))) =
                tokio::time::timeout(Duration::from_secs(5), listener.accept()).await
            else {
                break;
            };
            hits_task.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 1024];
            let _ = socket.read(&mut buf).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ntest")
                .await;
        }
    });
    (format!("http://{}", addr), hits, handle)
}

#[tokio::test]
async fn cover_fetchers_reject_loopback_private_link_local_userinfo_and_http_with_zero_hits() {
    let (base, hits, server) = spawn_counting_server().await;
    let cache = CoverCache::new();
    let client = reqwest::Client::new();
    let identity = CoverIdentity::new("tidal", 1, "album-ssrf").unwrap();

    let blocked_urls = [
        format!("{}/cover.jpg?token=secret", base),
        "http://cdn.example.com/cover.jpg".to_string(),
        "https://user:pass@cdn.example.com/cover.jpg".to_string(),
        "https://127.0.0.1/cover.jpg".to_string(),
        "https://169.254.169.254/latest/meta-data/".to_string(),
        "https://10.0.0.1/cover.jpg".to_string(),
        "https://172.16.0.1/cover.jpg".to_string(),
        "https://192.168.1.1/cover.jpg".to_string(),
        "https://100.64.0.1/cover.jpg".to_string(),
        "https://[fc00::1]/cover.jpg".to_string(),
        "https://[fe80::1]/cover.jpg".to_string(),
        "https://[::ffff:127.0.0.1]/cover.jpg".to_string(),
    ];

    for url in &blocked_urls {
        let cached_err = cache
            .fetch(&client, url, Some(&identity), None)
            .await
            .expect_err(&format!("CoverCache::fetch must reject {url}"));
        assert!(
            matches!(cached_err, CoverError::InvalidUrl(_)),
            "expected InvalidUrl for {url}, got {cached_err}"
        );
        assert!(
            !cached_err.to_string().contains("secret"),
            "error must not leak query token"
        );

        let uncached_err = fetch_cover_uncached(&client, url, None)
            .await
            .expect_err(&format!("fetch_cover_uncached must reject {url}"));
        assert!(
            matches!(uncached_err, CoverError::InvalidUrl(_)),
            "expected InvalidUrl for {url}, got {uncached_err}"
        );
    }

    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "no request may reach loopback server"
    );
    server.abort();
}

#[tokio::test]
async fn central_http_client_redirect_policy_blocks_loopback_and_link_local() {
    let (target_base, target_hits, target_server) = spawn_counting_server().await;
    let client = build_central_http_client(Duration::from_secs(5));

    for redirect_target in [
        format!("{}/ssrf-target", target_base),
        "http://169.254.169.254/latest/meta-data/".to_string(),
        "https://192.168.1.10/secret".to_string(),
        "https://user:pass@cdn.example.com/file".to_string(),
    ] {
        let hop_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind hop");
        let hop_addr = hop_listener.local_addr().expect("hop addr");
        let loc = redirect_target.clone();
        let hop_server = tokio::spawn(async move {
            if let Ok(Ok((mut socket, _))) =
                tokio::time::timeout(Duration::from_secs(2), hop_listener.accept()).await
            {
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    loc
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            }
        });

        let res = client
            .get(format!("http://{}/start", hop_addr))
            .send()
            .await;
        assert!(
            res.is_err(),
            "central HTTP client must abort redirect to {redirect_target}"
        );
        hop_server.abort();
    }

    assert_eq!(
        target_hits.load(Ordering::SeqCst),
        0,
        "redirect target must never receive a request"
    );
    target_server.abort();
}

#[tokio::test]
async fn materialize_missing_covers_rejects_loopback_cover_url_with_zero_hits() {
    let (base, hits, server) = spawn_counting_server().await;
    let pool = SqlitePool::connect(":memory:").await.expect("memory db");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations");

    let temp_dir = TempDir::new().expect("temp dir");
    let album_dir = temp_dir.path().join("Artist - Album");
    std::fs::create_dir_all(&album_dir).expect("create album dir");
    // Dummy non-audio file so embedded cover extraction finds nothing
    let track_path = album_dir.join("01 Track.mp3");
    std::fs::write(&track_path, b"not-an-embedded-cover").expect("write dummy track");

    let evil_url = format!("{}/cover.jpg?token=secret", base);
    sqlx::query("INSERT INTO albums (id, title, cover_art_url) VALUES (1, 'Album', ?)")
        .bind(&evil_url)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO tracks (id, album_id, title) VALUES (1, 1, 'Track')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO downloads (id, track_id, file_path) VALUES (1, 1, ?)")
        .bind(track_path.to_str().unwrap())
        .execute(&pool)
        .await
        .unwrap();

    let result = materialize_missing_covers_pool(&pool, None)
        .await
        .expect("materialize_missing_covers_pool");
    assert_eq!(result.scanned_albums, 1);
    assert_eq!(result.materialized_from_url, 0);
    assert_eq!(result.failed, 1);
    assert!(!album_dir.join("cover.jpg").exists());
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "materialize_missing_covers must not connect to loopback URLs"
    );
    server.abort();
}

#[tokio::test]
async fn validate_outbound_url_rejects_all_unsafe_schemes_and_ip_ranges() {
    let strict = OutboundUrlPolicy::strict();
    for bad in [
        "http://127.0.0.1:8080/init.mp4",
        "https://127.0.0.1/init.mp4",
        "https://169.254.169.254/latest/meta-data/",
        "https://10.1.2.3/booklet.pdf",
        "https://172.20.0.1/booklet.pdf",
        "https://192.168.0.1/booklet.pdf",
        "https://100.64.1.1/booklet.pdf",
        "https://[fc00::1]/booklet.pdf",
        "https://[fe80::1]/booklet.pdf",
        "https://user:pass@cdn.example.com/booklet.pdf",
        "http://cdn.example.com/booklet.pdf",
    ] {
        assert!(
            validate_outbound_url(bad, strict).await.is_err(),
            "validate_outbound_url must reject {bad}"
        );
    }
}

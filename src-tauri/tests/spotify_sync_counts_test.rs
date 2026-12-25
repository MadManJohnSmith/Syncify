//! #889: contadores de una corrida de Spotify contra un proveedor simulado.
//!
//! 1. N álbumes guardados cuentan N, no 2N: las fases 2 y 3b recorren los mismos.
//! 2. Cada colección lleva su propio veredicto: unos favoritos cortados a media
//!    paginación no degradan los álbumes, que se leyeron enteros.
//!
//! Solo loopback; sin red externa ni datos personales.

use sqlx::sqlite::SqlitePool;
use syncify_tauri_lib::commands::{
    perform_sync_service_with_emitter, ImportPreferences, SyncProgressEmitter, SyncProgressEvent,
};
use syncify_tauri_lib::services::spotify::SPOTIFY_API_BASE_ENV;
use syncify_tauri_lib::{crypto, db};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct Silent;
impl SyncProgressEmitter for Silent {
    fn emit_sync_progress(&self, _event: &SyncProgressEvent) {}
}

fn track(n: usize) -> serde_json::Value {
    serde_json::json!({
        "id": format!("trk{n}"), "name": format!("Song {n}"), "duration_ms": 1000 * n,
        "external_ids": {"isrc": format!("USSP0000{n:04}")},
        "artists": [{"id": "art1", "name": "Artist"}],
    })
}

fn album(n: usize) -> serde_json::Value {
    serde_json::json!({
        "id": format!("alb{n}"), "name": format!("Album {n}"),
        "artists": [{"id": "art1", "name": "Artist"}],
        "tracks": page(vec![track(900 + n)], 1, 0),
    })
}

fn page(items: Vec<serde_json::Value>, total: usize, offset: usize) -> serde_json::Value {
    serde_json::json!({
        "items": items, "total": total, "limit": 50, "offset": offset, "next": null, "previous": null,
    })
}

/// 3 álbumes guardados y 60 favoritos cuya segunda página responde 404.
fn respond(target: &str) -> (u16, String) {
    let saved = |items: Vec<serde_json::Value>, key: &str| -> Vec<serde_json::Value> {
        items
            .into_iter()
            .map(|item| serde_json::json!({"added_at": "2026-01-01T00:00:00Z", key: item}))
            .collect()
    };
    if target.starts_with("/me/albums") {
        let items = if target.contains("offset=0") {
            saved((1..=3).map(album).collect(), "album")
        } else {
            Vec::new()
        };
        return (200, page(items, 3, 0).to_string());
    }
    if target.starts_with("/albums/") {
        return (200, page(Vec::new(), 0, 0).to_string());
    }
    if target.starts_with("/me/tracks") && target.contains("offset=0") {
        let items = saved((1..=50).map(track).collect(), "track");
        return (200, page(items, 60, 0).to_string());
    }
    (404, "{}".to_string())
}

async fn spawn_provider() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buffer = vec![0u8; 65536];
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buffer[..read]).to_string();
                let (status, body) = respond(raw.split_whitespace().nth(1).unwrap_or(""));
                let response = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    format!("http://{address}")
}

async fn snapshot(pool: &SqlitePool, account: i64, collection: &str) -> (Option<i64>, i64, String) {
    sqlx::query_as(
        "SELECT reported_total, imported_total, completeness FROM account_import_counts \
         WHERE account_id = ? AND collection = ?",
    )
    .bind(account)
    .bind(collection)
    .fetch_one(pool)
    .await
    .expect("snapshot de la colección")
}

#[tokio::test]
async fn los_albumes_cuentan_una_vez_y_cada_coleccion_lleva_su_veredicto() {
    let _ = crypto::init_crypto([42u8; 32]);
    let pool = db::test_migrated_memory_pool().await;
    let creds = serde_json::json!({
        "access_token": "tok", "refresh_token": "ref", "expires_at": 4_102_444_800i64,
    });
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active, credentials_json) \
         VALUES ((SELECT id FROM services WHERE name = 'spotify'), 'Test', 1, ?) RETURNING id",
    )
    .bind(crypto::encrypt(&creds.to_string()).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();

    std::env::set_var(SPOTIFY_API_BASE_ENV, spawn_provider().await);
    let result = perform_sync_service_with_emitter(
        &pool,
        "spotify",
        Some(account),
        Some(ImportPreferences {
            service_name: "spotify".to_string(),
            favorite_tracks: true,
            favorite_albums: true,
            favorite_artists: false,
            playlists: false,
            purchases: false,
            library_history: false,
            include_appearances: false,
            force_retry_unavailable: false,
            only_playlist_ids: None,
            reopen_deleted_mixes: false,
        }),
        Some(&Silent),
    )
    .await
    .expect("una corrida con huecos no es Err");
    std::env::remove_var(SPOTIFY_API_BASE_ENV);

    assert_eq!(result.favorite_albums_total, 3, "3 álbumes guardados, no 6");
    assert_eq!(
        snapshot(&pool, account, "albums").await,
        (Some(3), 3, "complete".to_string())
    );
    assert_eq!(
        snapshot(&pool, account, "favorites").await,
        (Some(60), 50, "partial".to_string())
    );
    assert_eq!(result.sync_outcome.as_deref(), Some("partial_failure"));
    // La fase 3b sigue materializándolos como favoritos.
    let favorites: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM albums WHERE is_favorite = 1 AND spotify_id LIKE 'alb%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(favorites, 3);
}

//! Regression and characterization tests for playlist `added_at` dates and
//! unnamed playlists across all services, operations, backups, and exports.
//!
//! Offline-only: every provider runs against an in-process loopback mock
//! (`127.0.0.1:0`) with fabricated data and an isolated `:memory:` SQLite DB.

use std::sync::{Arc, Mutex};
use syncify_core_domain::{playlist_display_name, UNTITLED_PLAYLIST_NAME};
use syncify_tauri_lib::commands::backup::{
    export_library_with_bases, import_library_with_bases, BackupAlbumDto, BackupArtistDto,
    BackupPlaylistDto, BackupTrackDto, LibraryBackupManifest,
};
use syncify_tauri_lib::commands::playlist_conflicts::list_playlist_conflict_reviews_core;
use syncify_tauri_lib::commands::playlists::{
    clone_playlist_core, export_playlist_file_core_with_bases, export_playlist_m3u_core,
    get_playlist_detail_core, import_playlist_from_file_core, m3u_playlist_file_stem,
    merge_playlists_core, split_playlist_core, write_playlist_m3u8_to_library, MergePlaylistsMode,
    SplitPlaylistMode,
};
use syncify_tauri_lib::commands::{
    get_playlists_core, perform_sync_account_scope, sync_soundcloud_playlists_with_engine,
    ManualSyncScope, SyncProgressEmitter, SyncProgressEvent,
};
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::download::jobs::favorite_track_playlists;
use syncify_tauri_lib::services::import_pagination::{
    normalize_optional_added_at, normalize_optional_unix_added_at,
};
use syncify_tauri_lib::services::playlist_duplicates::list_pending_playlist_duplicates;
use syncify_tauri_lib::services::tidal::{TidalClient, TidalPlaylistTrackItem};
use syncify_tauri_lib::services::{AppleMusicClient, SoundCloudClient};
use syncify_tauri_lib::sync::source::SyncScope;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Responder = Arc<dyn Fn(&str, &str) -> (u16, String) + Send + Sync>;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

struct EnvGuard {
    key: &'static str,
    previous: Option<String>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = std::env::var(key).ok();
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(v) => std::env::set_var(self.key, v),
            None => std::env::remove_var(self.key),
        }
    }
}

async fn serve_one(mut socket: TcpStream, responder: Responder) {
    let mut buf = vec![0u8; 32768];
    let n = socket.read(&mut buf).await.unwrap_or(0);
    let raw = String::from_utf8_lossy(&buf[..n]);
    let mut parts = raw.lines().next().unwrap_or("").split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    let (status, body) = responder(&method, &target);
    let resp = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        status,
        if (200..300).contains(&status) { "OK" } else { "Error" },
        body.len(),
        body
    );
    let _ = socket.write_all(resp.as_bytes()).await;
    let _ = socket.flush().await;
}

async fn spawn_mock(responder: Responder) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let responder = responder.clone();
            tokio::spawn(serve_one(socket, responder));
        }
    });
    format!("http://{}", addr)
}

#[derive(Clone, Default)]
struct NoopEmitter;

impl SyncProgressEmitter for NoopEmitter {
    fn emit_sync_progress(&self, _event: &SyncProgressEvent) {}
}

async fn setup_db() -> sqlx::SqlitePool {
    let _ = crypto::init_crypto([42u8; 32]);
    syncify_tauri_lib::db::test_migrated_memory_pool().await
}

async fn seed_account(pool: &sqlx::SqlitePool, service: &str, creds: serde_json::Value) -> i64 {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(service)
        .fetch_one(pool)
        .await
        .expect("service seeded");
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, credentials_json, is_active)
         VALUES (?, ?, ?, 1) RETURNING id",
    )
    .bind(service_id)
    .bind(format!("{service} test"))
    .bind(crypto::encrypt(&creds.to_string()).unwrap())
    .fetch_one(pool)
    .await
    .expect("insert account")
}

async fn read_playlist_track_dates(
    pool: &sqlx::SqlitePool,
    playlist_id: i64,
) -> Vec<(String, i64, Option<String>)> {
    sqlx::query_as(
        "SELECT t.title, pt.position, pt.added_at
         FROM playlist_tracks pt
         JOIN tracks t ON t.id = pt.track_id
         WHERE pt.playlist_id = ?
         ORDER BY pt.position ASC, pt.id ASC",
    )
    .bind(playlist_id)
    .fetch_all(pool)
    .await
    .expect("read playlist tracks")
}

// ============================================================================
// 1. Timestamp normalization & Tidal JSON deserialization
// ============================================================================

#[test]
fn optional_added_at_normalization_preserves_real_dates_and_returns_none_when_absent() {
    // Spotify / Apple Music RFC 3339
    assert_eq!(
        normalize_optional_added_at(Some("2024-03-15T10:20:30Z")).as_deref(),
        Some("2024-03-15T10:20:30Z")
    );
    assert_eq!(
        normalize_optional_added_at(Some("2024-03-15T12:20:30+02:00")).as_deref(),
        Some("2024-03-15T10:20:30Z")
    );
    // Tidal ISO-8601 without colon in timezone offset
    assert_eq!(
        normalize_optional_added_at(Some("2023-03-01T23:23:53.167+0000")).as_deref(),
        Some("2023-03-01T23:23:53Z")
    );
    // Deezer Unix seconds & Tidal Unix milliseconds
    assert_eq!(
        normalize_optional_unix_added_at(Some(1_492_790_520)).as_deref(),
        Some("2017-04-21T16:02:00Z")
    );
    assert_eq!(
        normalize_optional_unix_added_at(Some(1_677_713_033_167)).as_deref(),
        Some("2023-03-01T23:23:53Z")
    );

    // Missing, blank, 1970 sentinel, zero, or unparseable -> None (NEVER Utc::now)
    assert_eq!(normalize_optional_added_at(None), None);
    assert_eq!(normalize_optional_added_at(Some("")), None);
    assert_eq!(normalize_optional_added_at(Some("   ")), None);
    assert_eq!(
        normalize_optional_added_at(Some("1970-01-01T00:00:00Z")),
        None
    );
    assert_eq!(normalize_optional_added_at(Some("0")), None);
    assert_eq!(normalize_optional_added_at(Some("not-a-date")), None);
    assert_eq!(normalize_optional_unix_added_at(None), None);
    assert_eq!(normalize_optional_unix_added_at(Some(0)), None);
    assert_eq!(normalize_optional_unix_added_at(Some(86_400)), None);
}

#[test]
fn tidal_playlist_item_deserializes_outer_inner_and_created_dates() {
    let outer: TidalPlaylistTrackItem = serde_json::from_value(serde_json::json!({
        "type": "track",
        "dateAdded": "2024-05-25T14:02:45.798+0000",
        "item": { "id": 101, "title": "Outer Date", "duration": 200 }
    }))
    .expect("outer dateAdded");
    assert_eq!(outer.added_at().as_deref(), Some("2024-05-25T14:02:45Z"));

    let inner: TidalPlaylistTrackItem = serde_json::from_value(serde_json::json!({
        "type": "track",
        "item": {
            "id": 102,
            "title": "Inner Date",
            "duration": 200,
            "dateAdded": "2023-08-10T09:15:00.000+0000"
        }
    }))
    .expect("inner item.dateAdded");
    assert_eq!(inner.added_at().as_deref(), Some("2023-08-10T09:15:00Z"));

    let created_ms: TidalPlaylistTrackItem = serde_json::from_value(serde_json::json!({
        "type": "track",
        "created": 1_677_713_033_167i64,
        "item": { "id": 103, "title": "Created Ms", "duration": 200 }
    }))
    .expect("created ms");
    assert_eq!(
        created_ms.added_at().as_deref(),
        Some("2023-03-01T23:23:53Z")
    );

    let missing: TidalPlaylistTrackItem = serde_json::from_value(serde_json::json!({
        "type": "track",
        "item": { "id": 104, "title": "No Date", "duration": 200 }
    }))
    .expect("missing date");
    assert_eq!(missing.added_at(), None);
}

// ============================================================================
// 2. Tidal: main sync, backfill of NULL rows, local-edit/duplicate preservation,
//    plus legacy TidalClient::import_playlists & import_single_playlist_scoped
// ============================================================================

#[tokio::test]
async fn tidal_sync_saves_dates_backfills_nulls_and_preserves_local_edits_and_duplicates() {
    let _lock = lock_env();
    let pool = setup_db().await;
    let account_id = seed_account(
        &pool,
        "tidal",
        serde_json::json!({
            "access_token": "simulated-tidal-token-0123456789",
            "user_id": "77",
            "country_code": "US",
            "session_id": "sim-session",
            "expires_at": 4_102_444_800.0
        }),
    )
    .await;

    let tidal_track = |id: i64, title: &str, isrc: &str| {
        serde_json::json!({
            "id": id,
            "title": title,
            "duration": 210,
            "isrc": isrc,
            "audioQuality": "LOSSLESS",
            "artist": { "id": 1, "name": "Tidal Band" },
            "album": { "id": 10, "title": "Tidal LP" },
            "trackNumber": 1,
            "volumeNumber": 1
        })
    };

    let mock_base = spawn_mock(Arc::new(move |_method, target| {
        let path = target.split('?').next().unwrap_or("");
        match path {
            "/users/77/playlists" => (
                200,
                serde_json::json!({
                    "totalNumberOfItems": 2,
                    "items": [
                        {
                            "uuid": "pl-tidal-dates",
                            "title": "Tidal Dates",
                            "numberOfTracks": 4,
                            "public_playlist": false
                        },
                        {
                            "uuid": "pl-tidal-unnamed",
                            "title": "   ",
                            "numberOfTracks": 1,
                            "public_playlist": false
                        }
                    ]
                })
                .to_string(),
            ),
            "/playlists/pl-tidal-dates/items" => (
                200,
                serde_json::json!({
                    "totalNumberOfItems": 4,
                    "items": [
                        {
                            "type": "track",
                            "dateAdded": "2024-01-10T08:00:00.000+0000",
                            "item": tidal_track(1001, "Alpha", "USTDL0000001")
                        },
                        {
                            "type": "track",
                            "item": {
                                "id": 1002,
                                "title": "Beta",
                                "duration": 210,
                                "isrc": "USTDL0000002",
                                "audioQuality": "LOSSLESS",
                                "artist": { "id": 1, "name": "Tidal Band" },
                                "album": { "id": 10, "title": "Tidal LP" },
                                "trackNumber": 2,
                                "volumeNumber": 1,
                                "dateAdded": "2024-02-20T12:30:00.000+0000"
                            }
                        },
                        {
                            "type": "track",
                            "dateAdded": "2024-03-30T18:45:00.000+0000",
                            "item": tidal_track(1001, "Alpha", "USTDL0000001")
                        },
                        {
                            "type": "track",
                            "item": tidal_track(1003, "Gamma No Date", "USTDL0000003")
                        }
                    ]
                })
                .to_string(),
            ),
            "/playlists/pl-tidal-unnamed/items" => (
                200,
                serde_json::json!({
                    "totalNumberOfItems": 1,
                    "items": [
                        {
                            "type": "track",
                            "dateAdded": "2024-04-01T00:00:00.000+0000",
                            "item": tidal_track(1001, "Alpha", "USTDL0000001")
                        }
                    ]
                })
                .to_string(),
            ),
            _ => (404, "{}".to_string()),
        }
    }))
    .await;
    let _guard = EnvGuard::set("TIDAL_API_BASE_URL", &mock_base);

    let emitter = NoopEmitter;

    // 1. First sync imports dates (outer + inner), duplicates keep distinct dates, missing stays NULL.
    perform_sync_account_scope(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Playlists),
        Some(&emitter),
    )
    .await
    .expect("first tidal sync");

    let pl_id: i64 = sqlx::query_scalar(
        "SELECT id FROM playlists WHERE account_id = ? AND service_playlist_id = 'pl-tidal-dates'",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            ("Alpha".into(), 0, Some("2024-01-10T08:00:00Z".into())),
            ("Beta".into(), 1, Some("2024-02-20T12:30:00Z".into())),
            ("Alpha".into(), 2, Some("2024-03-30T18:45:00Z".into())),
            ("Gamma No Date".into(), 3, None),
        ]
    );

    // 2. Simulate pre-existing library: wipe dates to NULL except one pre-existing custom date
    //    AND switch to `gana_local` with reordered rows + a local extra track.
    let local_extra_track: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc) VALUES ('Local Extra', 180000, 'USLOC0000099') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let rows_before: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT id, track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(pl_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    let alpha_id = rows_before[0].1;
    let beta_id = rows_before[1].1;
    let gamma_id = rows_before[3].1;

    // Rewrite local playlist in custom order: [Beta (NULL), Alpha (keep existing date), Local Extra (local date), Alpha (NULL), Gamma (NULL)]
    sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
        .bind(pl_id)
        .execute(&pool)
        .await
        .unwrap();
    for (pos, (tid, date)) in [
        (beta_id, None),
        (alpha_id, Some("2021-11-11T11:11:11Z")),
        (local_extra_track, Some("2026-05-05T05:05:05Z")),
        (alpha_id, None),
        (gamma_id, None),
    ]
    .into_iter()
    .enumerate()
    {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at) VALUES (?, ?, ?, ?)",
        )
        .bind(pl_id)
        .bind(tid)
        .bind(pos as i64)
        .bind(date)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query("UPDATE playlists SET conflict_mode = 'gana_local' WHERE id = ?")
        .bind(pl_id)
        .execute(&pool)
        .await
        .unwrap();

    // Re-sync: must backfill NULL rows WITHOUT overwriting existing date or altering local order/extras/duplicates.
    perform_sync_account_scope(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Playlists),
        Some(&emitter),
    )
    .await
    .expect("second tidal sync");

    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            ("Beta".into(), 0, Some("2024-02-20T12:30:00Z".into())),
            ("Alpha".into(), 1, Some("2021-11-11T11:11:11Z".into())),
            ("Local Extra".into(), 2, Some("2026-05-05T05:05:05Z".into())),
            ("Alpha".into(), 3, Some("2024-03-30T18:45:00Z".into())),
            ("Gamma No Date".into(), 4, None),
        ],
        "re-sync must backfill NULLs while preserving existing dates, order, duplicates, and local edits"
    );

    // Unnamed Tidal playlist kept raw whitespace in DB (not overwritten with fallback),
    // yet displays as "Untitled playlist" everywhere via get_playlists_core/get_playlist_core.
    let raw_unnamed: (i64, String) = sqlx::query_as(
        "SELECT id, name FROM playlists WHERE account_id = ? AND service_playlist_id = 'pl-tidal-unnamed'",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(raw_unnamed.1, "   ", "DB must retain real provider name");

    let displayed = get_playlists_core(&pool).await.unwrap();
    let unnamed_dto = displayed.iter().find(|p| p.id == raw_unnamed.0).unwrap();
    assert_eq!(unnamed_dto.name, UNTITLED_PLAYLIST_NAME);
}

#[tokio::test]
async fn tidal_legacy_importers_persist_and_backfill_added_at() {
    let _lock = lock_env();
    let pool = setup_db().await;
    let account_id = seed_account(
        &pool,
        "tidal",
        serde_json::json!({ "access_token": "sim", "user_id": "99", "country_code": "US" }),
    )
    .await;

    let mock_base = spawn_mock(Arc::new(|_method, target| {
        let path = target.split('?').next().unwrap_or("");
        match path {
            "/users/99/playlists" => (
                200,
                serde_json::json!({
                    "totalNumberOfItems": 1,
                    "items": [{ "uuid": "legacy-pl", "title": "Legacy Tidal", "numberOfTracks": 2 }]
                })
                .to_string(),
            ),
            "/playlists/legacy-pl/items" => (
                200,
                serde_json::json!({
                    "totalNumberOfItems": 2,
                    "items": [
                        {
                            "type": "track",
                            "dateAdded": "2024-06-01T10:00:00.000+0000",
                            "item": {
                                "id": 5001, "title": "Legacy One", "duration": 180,
                                "isrc": "USLEG0000001", "audioQuality": "LOSSLESS",
                                "artist": { "id": 1, "name": "Legacy Artist" },
                                "album": { "id": 1, "title": "Legacy Album" }
                            }
                        },
                        {
                            "type": "track",
                            "item": {
                                "id": 5002, "title": "Legacy Two", "duration": 180,
                                "isrc": "USLEG0000002", "audioQuality": "LOSSLESS",
                                "artist": { "id": 1, "name": "Legacy Artist" },
                                "album": { "id": 1, "title": "Legacy Album" }
                            }
                        }
                    ]
                })
                .to_string(),
            ),
            _ => (404, "{}".to_string()),
        }
    }))
    .await;

    let client = TidalClient::new("sim".to_string())
        .with_user("99".to_string(), "US".to_string())
        .with_base_url(mock_base);

    // First run via import_playlists
    client
        .import_playlists(&pool, account_id, None)
        .await
        .expect("import_playlists");
    let pl_id: i64 = sqlx::query_scalar(
        "SELECT id FROM playlists WHERE account_id = ? AND service_playlist_id = 'legacy-pl'",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            ("Legacy One".into(), 0, Some("2024-06-01T10:00:00Z".into())),
            ("Legacy Two".into(), 1, None),
        ]
    );

    // Wipe to NULL and re-run import_playlists -> must backfill
    sqlx::query("UPDATE playlist_tracks SET added_at = NULL WHERE playlist_id = ?")
        .bind(pl_id)
        .execute(&pool)
        .await
        .unwrap();
    client
        .import_playlists(&pool, account_id, None)
        .await
        .expect("import_playlists backfill");
    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            ("Legacy One".into(), 0, Some("2024-06-01T10:00:00Z".into())),
            ("Legacy Two".into(), 1, None),
        ]
    );

    // Wipe to NULL and run import_single_playlist_scoped -> must also backfill
    sqlx::query("UPDATE playlist_tracks SET added_at = NULL WHERE playlist_id = ?")
        .bind(pl_id)
        .execute(&pool)
        .await
        .unwrap();
    client
        .import_single_playlist_scoped(&pool, account_id, "legacy-pl", Some(10))
        .await
        .expect("import_single_playlist_scoped");
    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            ("Legacy One".into(), 0, Some("2024-06-01T10:00:00Z".into())),
            ("Legacy Two".into(), 1, None),
        ]
    );
}

// ============================================================================
// 3. Spotify: backfill NULL rows + provider prepend preserving existing dates
// ============================================================================

#[tokio::test]
async fn spotify_sync_saves_dates_backfills_nulls_and_handles_provider_prepend() {
    let _lock = lock_env();
    let pool = setup_db().await;
    let account_id = seed_account(
        &pool,
        "spotify",
        serde_json::json!({ "access_token": "sim-sp-token" }),
    )
    .await;

    let phase = Arc::new(std::sync::atomic::AtomicUsize::new(1));
    let phase_ref = phase.clone();

    let sp_track = |id: &str, name: &str, isrc: &str| {
        serde_json::json!({
            "id": id,
            "name": name,
            "duration_ms": 200_000,
            "explicit": false,
            "track_number": 1,
            "disc_number": 1,
            "artists": [{ "id": "a1", "name": "Spotify Artist" }],
            "album": {
                "id": "al1",
                "name": "Spotify Album",
                "album_type": "album",
                "release_date": "2020-01-01",
                "images": []
            },
            "external_ids": { "isrc": isrc }
        })
    };

    let mock_base = spawn_mock(Arc::new(move |_method, target| {
        let path = target.split('?').next().unwrap_or("");
        let current = phase_ref.load(std::sync::atomic::Ordering::SeqCst);
        match path {
            "/me/playlists" => (
                200,
                serde_json::json!({
                    "total": 1,
                    "next": null,
                    "items": [{
                        "id": "sp-pl-1",
                        "name": "Spotify Mix",
                        "tracks": { "total": if current == 1 { 3 } else { 4 } },
                        "images": []
                    }]
                })
                .to_string(),
            ),
            "/playlists/sp-pl-1/tracks" => {
                let items = if current == 1 {
                    vec![
                        serde_json::json!({
                            "added_at": "2023-01-15T10:00:00Z",
                            "track": sp_track("sp1", "First", "USSPT0000001")
                        }),
                        serde_json::json!({
                            "added_at": "1970-01-01T00:00:00Z",
                            "track": sp_track("sp2", "Ancient Sentinel", "USSPT0000002")
                        }),
                        serde_json::json!({
                            "added_at": "2024-09-09T09:09:09Z",
                            "track": sp_track("sp1", "First", "USSPT0000001")
                        }),
                    ]
                } else {
                    // Phase 2: provider prepends a brand new track at position 0!
                    vec![
                        serde_json::json!({
                            "added_at": "2025-12-01T20:00:00Z",
                            "track": sp_track("sp0", "Prepended", "USSPT0000000")
                        }),
                        serde_json::json!({
                            "added_at": "2023-01-15T10:00:00Z",
                            "track": sp_track("sp1", "First", "USSPT0000001")
                        }),
                        serde_json::json!({
                            "added_at": "1970-01-01T00:00:00Z",
                            "track": sp_track("sp2", "Ancient Sentinel", "USSPT0000002")
                        }),
                        serde_json::json!({
                            "added_at": "2024-09-09T09:09:09Z",
                            "track": sp_track("sp1", "First", "USSPT0000001")
                        }),
                    ]
                };
                (
                    200,
                    serde_json::json!({
                        "total": items.len(),
                        "next": null,
                        "items": items
                    })
                    .to_string(),
                )
            }
            _ => (404, "{}".to_string()),
        }
    }))
    .await;
    let _guard = EnvGuard::set("SYNCIFY_SPOTIFY_API_BASE", &mock_base);

    let emitter = NoopEmitter;

    perform_sync_account_scope(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Playlists),
        Some(&emitter),
    )
    .await
    .expect("spotify initial sync");

    let pl_id: i64 = sqlx::query_scalar(
        "SELECT id FROM playlists WHERE account_id = ? AND service_playlist_id = 'sp-pl-1'",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            ("First".into(), 0, Some("2023-01-15T10:00:00Z".into())),
            ("Ancient Sentinel".into(), 1, None),
            ("First".into(), 2, Some("2024-09-09T09:09:09Z".into())),
        ],
        "1970 sentinel must stay NULL and duplicates keep distinct dates"
    );

    // Simulate legacy DB where ALL rows had NULL added_at -> re-sync must backfill both duplicates.
    sqlx::query("UPDATE playlist_tracks SET added_at = NULL WHERE playlist_id = ?")
        .bind(pl_id)
        .execute(&pool)
        .await
        .unwrap();
    perform_sync_account_scope(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Playlists),
        Some(&emitter),
    )
    .await
    .expect("spotify backfill sync");
    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            ("First".into(), 0, Some("2023-01-15T10:00:00Z".into())),
            ("Ancient Sentinel".into(), 1, None),
            ("First".into(), 2, Some("2024-09-09T09:09:09Z".into())),
        ]
    );

    // Phase 2: provider prepends a new track, shifting positions. Wipe row 2 to NULL and set row 0 to a custom date.
    sqlx::query("UPDATE playlist_tracks SET added_at = '2022-02-02T02:02:02Z' WHERE playlist_id = ? AND position = 0")
        .bind(pl_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE playlist_tracks SET added_at = NULL WHERE playlist_id = ? AND position = 2",
    )
    .bind(pl_id)
    .execute(&pool)
    .await
    .unwrap();
    phase.store(2, std::sync::atomic::Ordering::SeqCst);

    perform_sync_account_scope(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Playlists),
        Some(&emitter),
    )
    .await
    .expect("spotify prepend sync");
    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            ("Prepended".into(), 0, Some("2025-12-01T20:00:00Z".into())),
            ("First".into(), 1, Some("2022-02-02T02:02:02Z".into())),
            ("Ancient Sentinel".into(), 2, None),
            ("First".into(), 3, Some("2024-09-09T09:09:09Z".into())),
        ],
        "prepend must write new track's real date, preserve existing non-NULL date, and backfill shifted NULL"
    );
}

// ============================================================================
// 4. Deezer: time_add Unix seconds + backfill of NULL rows
// ============================================================================

#[tokio::test]
async fn deezer_sync_saves_time_add_and_backfills_null_rows() {
    let _lock = lock_env();
    let pool = setup_db().await;
    let account_id = seed_account(
        &pool,
        "deezer",
        serde_json::json!({ "arl": "sim-deezer-arl" }),
    )
    .await;

    let mock_base = spawn_mock(Arc::new(|method, target| {
        if method == "POST" && target.contains("method=deezer.getUserData") {
            return (
                200,
                r#"{"results":{"checkForm":"tok","USER":{"USER_ID":"555"}}}"#.to_string(),
            );
        }
        let path = target.split('?').next().unwrap_or("");
        match path {
            "/user/555/playlists" => (
                200,
                serde_json::json!({
                    "total": 1,
                    "data": [{ "id": 9001, "title": "Deezer Dates", "nb_tracks": 2, "public": true }]
                })
                .to_string(),
            ),
            "/playlist/9001/tracks" => (
                200,
                serde_json::json!({
                    "total": 2,
                    "data": [
                        {
                            "id": 701,
                            "title": "Dz Dated",
                            "duration": 200,
                            "isrc": "USDZR0000001",
                            "time_add": 1_492_790_520i64,
                            "artist": { "name": "Dz Artist" },
                            "album": { "title": "Dz Album" }
                        },
                        {
                            "id": 702,
                            "title": "Dz Zero Time",
                            "duration": 200,
                            "isrc": "USDZR0000002",
                            "time_add": 0,
                            "artist": { "name": "Dz Artist" },
                            "album": { "title": "Dz Album" }
                        }
                    ]
                })
                .to_string(),
            ),
            _ => (404, "{}".to_string()),
        }
    }))
    .await;
    let _g1 = EnvGuard::set("SYNCIFY_DEEZER_API_BASE", &mock_base);
    let _g2 = EnvGuard::set("SYNCIFY_DEEZER_PUBLIC_API_BASE", &mock_base);

    let emitter = NoopEmitter;

    perform_sync_account_scope(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Playlists),
        Some(&emitter),
    )
    .await
    .expect("deezer first sync");
    let pl_id: i64 = sqlx::query_scalar(
        "SELECT id FROM playlists WHERE account_id = ? AND service_playlist_id = '9001'",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            ("Dz Dated".into(), 0, Some("2017-04-21T16:02:00Z".into())),
            ("Dz Zero Time".into(), 1, None),
        ]
    );

    sqlx::query("UPDATE playlist_tracks SET added_at = NULL WHERE playlist_id = ?")
        .bind(pl_id)
        .execute(&pool)
        .await
        .unwrap();
    perform_sync_account_scope(
        &pool,
        account_id,
        ManualSyncScope::Collection(SyncScope::Playlists),
        Some(&emitter),
    )
    .await
    .expect("deezer backfill sync");
    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            ("Dz Dated".into(), 0, Some("2017-04-21T16:02:00Z".into())),
            ("Dz Zero Time".into(), 1, None),
        ]
    );
}

// ============================================================================
// 5. Apple Music: track dateAdded persisted (never playlist date), NULL backfilled
// ============================================================================

#[tokio::test]
async fn apple_music_import_playlists_saves_track_date_and_backfills_nulls() {
    let _lock = lock_env();
    let pool = setup_db().await;
    let account_id = seed_account(
        &pool,
        "apple_music",
        serde_json::json!({ "developer_token": "dev", "music_user_token": "mut" }),
    )
    .await;

    let mock_base = spawn_mock(Arc::new(|_method, target| {
        let path = target.split('?').next().unwrap_or("");
        match path {
            "/me/library/playlists" => (
                200,
                serde_json::json!({
                    "data": [{
                        "id": "p.am1",
                        "attributes": {
                            "name": "AM Mix",
                            "dateAdded": "2020-01-01T00:00:00Z"
                        }
                    }],
                    "meta": { "total": 1 }
                })
                .to_string(),
            ),
            "/me/library/playlists/p.am1/tracks" => (
                200,
                serde_json::json!({
                    "data": [
                        {
                            "id": "i.am1",
                            "attributes": {
                                "name": "AM Track Dated",
                                "artistName": "AM Artist",
                                "albumName": "AM Album",
                                "durationInMillis": 180000,
                                "isrc": "USAPM0000001",
                                "dateAdded": "2025-02-14T15:00:00Z"
                            }
                        },
                        {
                            "id": "i.am2",
                            "attributes": {
                                "name": "AM Track No Date",
                                "artistName": "AM Artist",
                                "albumName": "AM Album",
                                "durationInMillis": 180000,
                                "isrc": "USAPM0000002"
                            }
                        }
                    ],
                    "meta": { "total": 2 }
                })
                .to_string(),
            ),
            _ => (404, "{}".to_string()),
        }
    }))
    .await;
    let _guard = EnvGuard::set("SYNCIFY_APPLE_MUSIC_BASE_URL", &mock_base);

    let client = AppleMusicClient::new("dev".to_string(), "mut".to_string());
    client
        .import_playlists(&pool, account_id)
        .await
        .expect("apple music import");

    let pl_id: i64 = sqlx::query_scalar(
        "SELECT id FROM playlists WHERE account_id = ? AND service_playlist_id = 'p.am1'",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            (
                "AM Track Dated".into(),
                0,
                Some("2025-02-14T15:00:00Z".into())
            ),
            ("AM Track No Date".into(), 1, None),
        ],
        "track without dateAdded must stay NULL, not inherit playlist creation date"
    );

    // Wipe to NULL and re-import -> must backfill without overwriting existing dates
    sqlx::query("UPDATE playlist_tracks SET added_at = NULL WHERE playlist_id = ?")
        .bind(pl_id)
        .execute(&pool)
        .await
        .unwrap();
    client
        .import_playlists(&pool, account_id)
        .await
        .expect("apple music backfill");
    assert_eq!(
        read_playlist_track_dates(&pool, pl_id).await,
        vec![
            (
                "AM Track Dated".into(),
                0,
                Some("2025-02-14T15:00:00Z".into())
            ),
            ("AM Track No Date".into(), 1, None),
        ]
    );
}

// ============================================================================
// 6. Qobuz & SoundCloud: provider omits per-playlist added_at -> MUST stay NULL
// ============================================================================

#[tokio::test]
async fn qobuz_and_soundcloud_leave_playlist_added_at_null_instead_of_fabricating() {
    let _lock = lock_env();
    let pool = setup_db().await;

    // Qobuz
    let qobuz_account = seed_account(
        &pool,
        "qobuz",
        serde_json::json!({ "user_auth_token": "simulated_token_0123456789abcdef", "user_id": "1" }),
    )
    .await;
    let qobuz_base = spawn_mock(Arc::new(|_method, target| {
        let path = target.split('?').next().unwrap_or("");
        match path.trim_start_matches('/') {
            "playlist/getUserPlaylists" => (
                200,
                serde_json::json!({
                    "playlists": {
                        "total": 1,
                        "items": [{ "id": 601, "name": "Qobuz List", "tracks_count": 1 }]
                    }
                })
                .to_string(),
            ),
            "playlist/get" => (
                200,
                serde_json::json!({
                    "id": 601,
                    "name": "Qobuz List",
                    "tracks": {
                        "total": 1,
                        "items": [{
                            "id": 9901,
                            "title": "Qobuz Song",
                            "duration": 200,
                            "isrc": "USQOB0000001",
                            "performer": { "id": 1, "name": "Qobuz Artist" },
                            "album": { "id": "al1", "title": "Qobuz Album" }
                        }]
                    }
                })
                .to_string(),
            ),
            _ => (404, "{}".to_string()),
        }
    }))
    .await;
    let _gq = EnvGuard::set("SYNCIFY_QOBUZ_API_BASE", &qobuz_base);
    perform_sync_account_scope(
        &pool,
        qobuz_account,
        ManualSyncScope::Collection(SyncScope::Playlists),
        Some(&NoopEmitter),
    )
    .await
    .expect("qobuz sync");
    let qpl_id: i64 = sqlx::query_scalar(
        "SELECT id FROM playlists WHERE account_id = ? AND service_playlist_id = '601'",
    )
    .bind(qobuz_account)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        read_playlist_track_dates(&pool, qpl_id).await,
        vec![("Qobuz Song".into(), 0, None)],
        "Qobuz does not provide playlist track added_at; must stay NULL"
    );

    // SoundCloud
    let sc_account = seed_account(
        &pool,
        "soundcloud",
        serde_json::json!({ "oauth_token": "sctok" }),
    )
    .await;
    let sc_service_id: i64 =
        sqlx::query_scalar("SELECT id FROM services WHERE name = 'soundcloud'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let sc_base = spawn_mock(Arc::new(|_method, target| {
        let path = target.split('?').next().unwrap_or("");
        match path {
            "/me/library/playlists_without_albums" => (
                200,
                serde_json::json!({
                    "collection": [{
                        "playlist": {
                            "id": 8801,
                            "title": "SC Set",
                            "track_count": 1,
                            "duration": 200000,
                            "user": { "id": 1, "username": "dj" }
                        }
                    }],
                    "next_href": null
                })
                .to_string(),
            ),
            "/playlists/8801/tracks" => (
                200,
                serde_json::json!({
                    "collection": [{
                        "created_at": "2019-01-01T00:00:00Z",
                        "track": {
                            "id": 4401,
                            "title": "SC Track",
                            "duration": 200000,
                            "user": { "id": 2, "username": "producer" }
                        }
                    }],
                    "next_href": null
                })
                .to_string(),
            ),
            _ => (404, "{}".to_string()),
        }
    }))
    .await;
    let _gsc = EnvGuard::set("SYNCIFY_SOUNDCLOUD_API_BASE", &sc_base);
    let sc_client = SoundCloudClient::new("sctok".to_string());
    sync_soundcloud_playlists_with_engine(
        &pool,
        sc_account,
        sc_service_id,
        &sc_client,
        false,
        |_, _, _, _| {},
    )
    .await
    .expect("soundcloud sync");
    let scpl_id: i64 = sqlx::query_scalar(
        "SELECT id FROM playlists WHERE account_id = ? AND service_playlist_id = '8801'",
    )
    .bind(sc_account)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        read_playlist_track_dates(&pool, scpl_id).await,
        vec![("SC Track".into(), 0, None)],
        "SoundCloud does not provide playlist track added_at; must stay NULL"
    );
}

// ============================================================================
// 7. Clone, Merge (Append & Join), Split, and File Import preserve NULL & real dates
// ============================================================================

#[tokio::test]
async fn clone_merge_split_and_file_import_preserve_real_dates_and_nulls() {
    let pool = setup_db().await;
    let _account = seed_account(
        &pool,
        "spotify",
        serde_json::json!({ "access_token": "tok" }),
    )
    .await;

    let t1: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc) VALUES ('Song 1', 180000, 'USOPS0000001') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let t2: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc) VALUES ('Song 2', 180000, 'USOPS0000002') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let src: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, local_uuid, name, track_count)
         VALUES (NULL, 'local_src', 'uuid-src', '   ', 2) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at)
         VALUES (?, ?, 0, '2024-07-01T10:00:00Z'), (?, ?, 1, NULL)",
    )
    .bind(src)
    .bind(t1)
    .bind(src)
    .bind(t2)
    .execute(&pool)
    .await
    .unwrap();

    // Clone: preserves real date + NULL, and uses "Untitled playlist (Copy)" for unnamed source.
    let cloned = clone_playlist_core(&pool, src, None).await.expect("clone");
    assert_eq!(cloned.name, format!("{UNTITLED_PLAYLIST_NAME} (Copy)"));
    assert_eq!(
        read_playlist_track_dates(&pool, cloned.playlist_id).await,
        vec![
            ("Song 1".into(), 0, Some("2024-07-01T10:00:00Z".into())),
            ("Song 2".into(), 1, None),
        ]
    );

    // Split: preserves real date + NULL, and uses "Untitled playlist (Part 1/2)" for unnamed source.
    let split = split_playlist_core(&pool, src, SplitPlaylistMode::ByPartCount, 2, None)
        .await
        .expect("split");
    assert_eq!(
        split.parts[0].name,
        format!("{UNTITLED_PLAYLIST_NAME} (Part 1/2)")
    );
    assert_eq!(
        read_playlist_track_dates(&pool, split.parts[0].playlist_id).await,
        vec![("Song 1".into(), 0, Some("2024-07-01T10:00:00Z".into()))]
    );
    assert_eq!(
        read_playlist_track_dates(&pool, split.parts[1].playlist_id).await,
        vec![("Song 2".into(), 0, None)]
    );

    // Merge Join: preserves dates & NULLs, unnamed source formats with "Untitled playlist".
    let joined = merge_playlists_core(
        &pool,
        MergePlaylistsMode::Join,
        &[src, split.parts[1].playlist_id],
        None,
        None,
        false,
    )
    .await
    .expect("merge join");
    assert!(joined
        .name
        .starts_with(&format!("{UNTITLED_PLAYLIST_NAME} + ")));
    assert_eq!(
        read_playlist_track_dates(&pool, joined.playlist_id).await,
        vec![
            ("Song 1".into(), 0, Some("2024-07-01T10:00:00Z".into())),
            ("Song 2".into(), 1, None),
            ("Song 2".into(), 2, None),
        ]
    );

    // Merge Append: preserves NULL instead of fabricating CURRENT_TIMESTAMP.
    let target: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, local_uuid, name, track_count)
         VALUES (NULL, 'local_tgt', 'uuid-tgt', 'Target', 0) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    merge_playlists_core(
        &pool,
        MergePlaylistsMode::Append,
        &[src],
        Some(target),
        None,
        false,
    )
    .await
    .expect("merge append");
    assert_eq!(
        read_playlist_track_dates(&pool, target).await,
        vec![
            ("Song 1".into(), 0, Some("2024-07-01T10:00:00Z".into())),
            ("Song 2".into(), 1, None),
        ]
    );

    // File import: CSV with added_at keeps real date and leaves missing as NULL; M3U leaves NULL.
    let csv =
        "title,isrc,added_at\nSong 1,USOPS0000001,2024-08-15T12:00:00Z\nSong 2,USOPS0000002,\n";
    let csv_res = import_playlist_from_file_core(&pool, "dated.csv", csv, None, None)
        .await
        .expect("csv import");
    assert_eq!(
        read_playlist_track_dates(&pool, csv_res.playlist_id).await,
        vec![
            ("Song 1".into(), 0, Some("2024-08-15T12:00:00Z".into())),
            ("Song 2".into(), 1, None),
        ]
    );

    let m3u = "#EXTM3U\n#EXTINF:180,Song 1\n# ISRC: USOPS0000001\n/tmp/song1.flac\n";
    let m3u_res = import_playlist_from_file_core(&pool, "plain.m3u8", m3u, None, None)
        .await
        .expect("m3u import");
    assert_eq!(
        read_playlist_track_dates(&pool, m3u_res.playlist_id).await,
        vec![("Song 1".into(), 0, None)],
        "M3U import has no added_at and must leave NULL instead of fabricating CURRENT_TIMESTAMP"
    );
}

// ============================================================================
// 8. Backup export & restore: round-trip dates AND backwards compatibility
// ============================================================================

#[tokio::test]
async fn backup_roundtrip_preserves_playlist_added_at_and_reads_legacy_manifests() {
    let source_db = setup_db().await;
    let t1: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc) VALUES ('Backup Track 1', 180000, 'USBKP0000001') RETURNING id",
    )
    .fetch_one(&source_db)
    .await
    .unwrap();
    let t2: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, isrc) VALUES ('Backup Track 2', 180000, 'USBKP0000002') RETURNING id",
    )
    .fetch_one(&source_db)
    .await
    .unwrap();
    let pl_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, local_uuid, name, track_count)
         VALUES (NULL, 'local_bkp', 'uuid-bkp', 'Backed Up', 3) RETURNING id",
    )
    .fetch_one(&source_db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at)
         VALUES (?, ?, 0, '2024-01-01T00:00:00Z'), (?, ?, 1, NULL), (?, ?, 2, '2025-06-15T12:30:00Z')",
    )
    .bind(pl_id)
    .bind(t1)
    .bind(pl_id)
    .bind(t2)
    .bind(pl_id)
    .bind(t1)
    .execute(&source_db)
    .await
    .unwrap();

    let temp_dir = tempfile::tempdir().expect("tempdir");
    let base = temp_dir.path().canonicalize().unwrap();
    let backup_path = base.join("roundtrip.json").to_string_lossy().to_string();
    let allowed = vec![base.clone()];

    let make_app = |pool: sqlx::SqlitePool| {
        let app = tauri::test::mock_app();
        app.manage(AppState {
            db: pool,
            worker_state: DownloadWorkerState::new(1),
            enrichment_state: EnrichmentWorkerState::new(),
            concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
            identity_duplicates_cache: Default::default(),
            storage_stats_cache: Default::default(),
            local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        app
    };

    let source_app = make_app(source_db);
    export_library_with_bases(
        source_app.state::<AppState>(),
        Some(backup_path.clone()),
        &allowed,
    )
    .await
    .expect("export backup");

    let target_db = setup_db().await;
    let target_app = make_app(target_db.clone());
    import_library_with_bases(target_app.state::<AppState>(), backup_path, None, &allowed)
        .await
        .expect("import backup");

    let restored_pl_id: i64 =
        sqlx::query_scalar("SELECT id FROM playlists WHERE name = 'Backed Up'")
            .fetch_one(&target_db)
            .await
            .unwrap();
    assert_eq!(
        read_playlist_track_dates(&target_db, restored_pl_id).await,
        vec![
            (
                "Backup Track 1".into(),
                0,
                Some("2024-01-01T00:00:00Z".into())
            ),
            ("Backup Track 2".into(), 1, None),
            (
                "Backup Track 1".into(),
                2,
                Some("2025-06-15T12:30:00Z".into())
            ),
        ]
    );

    // Legacy backup JSON WITHOUT `track_added_at` field must still deserialize and restore with NULL.
    let mut legacy_manifest = LibraryBackupManifest {
        version: "1.0.0".to_string(),
        schema_version: 1,
        exported_at: "2025-01-01T00:00:00Z".to_string(),
        app_version: "0.9.0".to_string(),
        checksum_sha256: None,
        tracks: vec![BackupTrackDto {
            isrc: Some("USLEG9999999".to_string()),
            title: "Legacy Track".to_string(),
            artist: "Legacy Artist".to_string(),
            album: Some("Legacy Album".to_string()),
            track_number: Some(1),
            disc_number: Some(1),
            duration_ms: Some(180000),
            explicit: Some(0),
            favorite_at: None,
            service: None,
            service_track_id: None,
            downloaded_format: None,
        }],
        albums: vec![BackupAlbumDto {
            title: "Legacy Album".to_string(),
            artist: "Legacy Artist".to_string(),
            upc: None,
            release_date: None,
            favorite_at: None,
        }],
        artists: vec![BackupArtistDto {
            name: "Legacy Artist".to_string(),
            favorite_at: None,
        }],
        playlists: vec![BackupPlaylistDto {
            name: "Legacy No Dates".to_string(),
            description: None,
            track_isrcs: vec!["USLEG9999999".to_string()],
            track_added_at: Vec::new(),
        }],
        settings: None,
        accounts: None,
    };
    let raw = serde_json::to_string_pretty(&legacy_manifest).unwrap();
    // Ensure `track_added_at` is completely absent from JSON just like old backups.
    assert!(!raw.contains("track_added_at"));
    use sha2::{Digest, Sha256};
    legacy_manifest.checksum_sha256 = Some(format!("{:x}", Sha256::digest(raw.as_bytes())));
    let legacy_path = base.join("legacy.json").to_string_lossy().to_string();
    std::fs::write(
        &legacy_path,
        serde_json::to_string_pretty(&legacy_manifest).unwrap(),
    )
    .unwrap();

    let legacy_db = setup_db().await;
    let legacy_app = make_app(legacy_db.clone());
    import_library_with_bases(legacy_app.state::<AppState>(), legacy_path, None, &allowed)
        .await
        .expect("import legacy backup");
    let legacy_pl_id: i64 =
        sqlx::query_scalar("SELECT id FROM playlists WHERE name = 'Legacy No Dates'")
            .fetch_one(&legacy_db)
            .await
            .unwrap();
    assert_eq!(
        read_playlist_track_dates(&legacy_db, legacy_pl_id).await,
        vec![("Legacy Track".into(), 0, None)]
    );
}

// ============================================================================
// 9. Unnamed playlists across all Rust read/export/m3u8/dialog surfaces
// ============================================================================

#[tokio::test]
async fn unnamed_playlists_resolve_consistently_without_mutating_db_name() {
    let pool = setup_db().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let library_root = temp.path().canonicalize().unwrap();
    let audio_path = library_root.join("track.flac");
    std::fs::write(&audio_path, b"fake-flac").unwrap();

    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, is_favorite) VALUES ('Fav Song', 180000, 1) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'FLAC')")
        .bind(track_id)
        .bind(audio_path.to_string_lossy().as_ref())
        .execute(&pool)
        .await
        .unwrap();

    let pl_empty: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, local_uuid, name, track_count)
         VALUES (NULL, 'local_empty', 'uuid-empty', '', 1) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let pl_spaces: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, local_uuid, name, track_count)
         VALUES (NULL, 'local_spaces', 'uuid-spaces', '   ', 1) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    for pid in [pl_empty, pl_spaces] {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 0)",
        )
        .bind(pid)
        .bind(track_id)
        .execute(&pool)
        .await
        .unwrap();
    }

    assert_eq!(playlist_display_name(Some("")), UNTITLED_PLAYLIST_NAME);
    assert_eq!(playlist_display_name(Some("   ")), UNTITLED_PLAYLIST_NAME);
    assert_eq!(m3u_playlist_file_stem(""), UNTITLED_PLAYLIST_NAME);
    assert_eq!(m3u_playlist_file_stem("   "), UNTITLED_PLAYLIST_NAME);

    // get_playlists_core & get_playlist_core
    let listed = get_playlists_core(&pool).await.unwrap();
    assert_eq!(
        listed.iter().find(|p| p.id == pl_empty).unwrap().name,
        UNTITLED_PLAYLIST_NAME
    );
    assert_eq!(
        listed.iter().find(|p| p.id == pl_spaces).unwrap().name,
        UNTITLED_PLAYLIST_NAME
    );
    let detail = get_playlist_detail_core(&pool, pl_empty)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.playlist.name, UNTITLED_PLAYLIST_NAME);

    // Library .m3u8 files get clean English filename + stable disambiguator for second unnamed playlist
    let path1 = write_playlist_m3u8_to_library(&pool, pl_empty, &library_root)
        .await
        .unwrap()
        .expect("m3u8 written");
    assert_eq!(
        path1.file_name().and_then(|s| s.to_str()),
        Some("Untitled playlist.m3u8")
    );
    let path2 = write_playlist_m3u8_to_library(&pool, pl_spaces, &library_root)
        .await
        .unwrap()
        .expect("second m3u8 written");
    assert_eq!(
        path2.file_name().and_then(|s| s.to_str()),
        Some(format!("Untitled playlist [{pl_spaces}].m3u8").as_str())
    );

    // Manual M3U and JSON file exports
    let m3u_res = export_playlist_m3u_core(&pool, pl_empty, None)
        .await
        .unwrap();
    assert_eq!(m3u_res.playlist_name, UNTITLED_PLAYLIST_NAME);

    let json_path = library_root
        .join("export.json")
        .to_string_lossy()
        .to_string();
    let file_res = export_playlist_file_core_with_bases(
        &pool,
        pl_empty,
        json_path.clone(),
        vec![library_root.clone()],
    )
    .await
    .unwrap();
    assert_eq!(file_res.playlist_name, UNTITLED_PLAYLIST_NAME);
    let exported_json = std::fs::read_to_string(&json_path).unwrap();
    assert!(exported_json.contains(UNTITLED_PLAYLIST_NAME));

    // Bulk download favorite playlist selector
    let fav_playlists = favorite_track_playlists(&pool).await.unwrap();
    assert!(fav_playlists
        .iter()
        .any(|p| p.playlist_id == pl_empty && p.name == UNTITLED_PLAYLIST_NAME));

    // Conflict reviews & pending duplicates dialogs
    sqlx::query(
        "INSERT INTO playlist_conflict_reviews (playlist_id, conflict_kind, local_value, provider_value, status)
         VALUES (?, 'membership', '[]', '[]', 'needs_review')",
    )
    .bind(pl_empty)
    .execute(&pool)
    .await
    .unwrap();
    let reviews = list_playlist_conflict_reviews_core(&pool, Some(pl_empty), None)
        .await
        .unwrap();
    assert_eq!(reviews[0].playlist_name, UNTITLED_PLAYLIST_NAME);

    // Seed 9 shared tracks + 1 extra in pl_spaces so overlap is 9/10 (90% near-duplicate).
    for idx in 1..=9 {
        let tid: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, duration_ms) VALUES (?, 180000) RETURNING id",
        )
        .bind(format!("Shared Song {idx}"))
        .fetch_one(&pool)
        .await
        .unwrap();
        for pid in [pl_empty, pl_spaces] {
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
            )
            .bind(pid)
            .bind(tid)
            .bind(idx)
            .execute(&pool)
            .await
            .unwrap();
        }
    }
    let extra_tid: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms) VALUES ('Only In Spaces', 180000) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 10)")
        .bind(pl_spaces)
        .bind(extra_tid)
        .execute(&pool)
        .await
        .unwrap();

    let hash_a = "a".repeat(64);
    let hash_b = "b".repeat(64);
    let c1: i64 = sqlx::query_scalar(
        "INSERT INTO playlist_canonicals (normalized_name, content_hash, track_count) VALUES ('mix', ?, 10) RETURNING id",
    )
    .bind(&hash_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    let c2: i64 = sqlx::query_scalar(
        "INSERT INTO playlist_canonicals (normalized_name, content_hash, track_count) VALUES ('mix', ?, 11) RETURNING id",
    )
    .bind(&hash_b)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_canonical_members (canonical_id, playlist_id) VALUES (?, ?), (?, ?)",
    )
    .bind(c1)
    .bind(pl_empty)
    .bind(c2)
    .bind(pl_spaces)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_duplicate_reviews (playlist_low_id, playlist_high_id, normalized_name, shared_tracks, union_tracks, status)
         VALUES (?, ?, 'mix', 10, 11, 'possible_duplicate')",
    )
    .bind(pl_empty)
    .bind(pl_spaces)
    .execute(&pool)
    .await
    .unwrap();
    let dupes = list_pending_playlist_duplicates(&pool).await.unwrap();
    assert_eq!(dupes[0].playlist_name, UNTITLED_PLAYLIST_NAME);
    assert_eq!(dupes[0].other_playlist_name, UNTITLED_PLAYLIST_NAME);

    // Crucial invariant: DB `playlists.name` itself was NEVER mutated to the fallback label!
    let db_names: Vec<String> =
        sqlx::query_scalar("SELECT name FROM playlists WHERE id IN (?, ?) ORDER BY id ASC")
            .bind(pl_empty)
            .bind(pl_spaces)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(db_names, vec!["".to_string(), "   ".to_string()]);
}

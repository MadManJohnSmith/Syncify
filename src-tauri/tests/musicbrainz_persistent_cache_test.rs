//! Offline coverage for the persistent MusicBrainz query cache (`mb_query_cache`,
//! L2, migration `0093`). A cache hit returns before any network request, so
//! these tests perform zero network I/O.
//!
//! `MB_QUERY_CACHE` (L1) is a process-wide static shared by every test in this
//! binary; each test uses an ISRC unique to this file so leaked entries cannot
//! answer on another test's behalf.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::Pool;
use syncify_tauri_lib::services::musicbrainz::MusicBrainzClient;
use tempfile::TempDir;

/// Minimal `mb_query_cache` schema, mirroring `migrations/0093_musicbrainz_query_cache.sql`.
const CACHE_SCHEMA: &str = "CREATE TABLE mb_query_cache (\
     cache_key TEXT PRIMARY KEY,\
     kind TEXT NOT NULL,\
     payload TEXT,\
     fetched_at TEXT NOT NULL DEFAULT (datetime('now'))\
 )";

/// Open a fresh SQLite file holding only the persistent-cache table.
async fn cache_pool(dir: &TempDir) -> Pool<sqlx::Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&format!(
            "sqlite:{}?mode=rwc",
            dir.path().join("cache.db").display()
        ))
        .await
        .expect("open temporary SQLite database");
    sqlx::query(CACHE_SCHEMA)
        .execute(&pool)
        .await
        .expect("create minimal mb_query_cache schema");
    pool
}

/// Insert one L2 row exactly the way the service would.
async fn seed(pool: &Pool<sqlx::Sqlite>, key: &str, kind: &str, payload: Option<&str>) {
    sqlx::query("INSERT INTO mb_query_cache (cache_key, kind, payload) VALUES (?, ?, ?)")
        .bind(key)
        .bind(kind)
        .bind(payload)
        .execute(pool)
        .await
        .expect("seed cache row");
}

/// JSON for a positive entry, shaped like what the service serializes.
fn recording_json(id: &str, title: &str) -> String {
    format!(r#"{{"id":"{id}","title":"{title}"}}"#)
}

#[tokio::test]
async fn distinct_isrc_rows_never_collide() {
    let dir = TempDir::new().expect("temp dir");
    let (first, second) = ("USRC1FIRSTA", "USRC1SECOND");
    let id_a = "44444444-4444-4444-4444-444444444444";
    let id_b = "55555555-5555-5555-5555-555555555555";
    let pool = cache_pool(&dir).await;
    seed(
        &pool,
        &MusicBrainzClient::isrc_cache_key(first),
        "isrc",
        Some(&recording_json(id_a, "First recording")),
    )
    .await;
    seed(
        &pool,
        &MusicBrainzClient::isrc_cache_key(second),
        "isrc",
        Some(&recording_json(id_b, "Second recording")),
    )
    .await;

    let client = MusicBrainzClient::with_db(pool);
    let first_hit = client
        .lookup_by_isrc(first)
        .await
        .expect("first lookup")
        .expect("first recording");
    assert_eq!(first_hit.id, id_a);
    assert_eq!(first_hit.title, "First recording");

    let second_hit = client
        .lookup_by_isrc(second)
        .await
        .expect("second lookup")
        .expect("second recording");
    assert_eq!(
        second_hit.id, id_b,
        "the second ISRC must map to its own MBID"
    );
    assert_eq!(second_hit.title, "Second recording");
}

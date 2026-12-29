//! Integration, scale, query-plan, lock-retry, and regression tests for
//! [`FavoritesBatch`] and the indexed, transactional canonical favorites flow.

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::Row;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use syncify_tauri_lib::commands::favorites::FIND_ALBUM_BY_TITLE_AND_ARTIST_SQL;
use syncify_tauri_lib::sync::batch::{
    FavoriteBatchItem, FavoriteCanonicalOp, FavoritedAtConflictPolicy, FavoritesBatch,
    ENRICHMENT_CHUNK_SIZE, FAVORITES_CANONICAL_CHUNK_SIZE, FAVORITES_ROW_CHUNK_SIZE,
};

async fn file_pool(dir: &tempfile::TempDir, busy_timeout_ms: u64) -> sqlx::SqlitePool {
    let path = dir.path().join("favorites_batch.db");
    syncify_tauri_lib::db::populate_migrated_file_db(&path)
        .await
        .expect("migrated file db");
    let options = SqliteConnectOptions::from_str(&format!("sqlite:{}", path.display()))
        .expect("sqlite url")
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_millis(busy_timeout_ms));
    SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(options)
        .await
        .expect("file pool")
}

async fn seed_account(pool: &sqlx::SqlitePool, service: &str) -> (i64, i64) {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(service)
        .fetch_one(pool)
        .await
        .expect("service row");
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, ?, 1) RETURNING id",
    )
    .bind(service_id)
    .bind(format!("BatchUser-{service}"))
    .fetch_one(pool)
    .await
    .expect("account row");
    (account_id, service_id)
}

#[tokio::test]
async fn favorites_batch_preserves_coalesce_and_overwrite_conflict_semantics() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let (tidal_acc, tidal_svc) = seed_account(&pool, "tidal").await;
    let (spotify_acc, spotify_svc) = seed_account(&pool, "spotify").await;

    // 1. Seed initial Tidal favorite track & album with full metadata
    let mut tidal_batch = FavoritesBatch::for_tracks(
        tidal_acc,
        tidal_svc,
        "tidal",
        FavoritedAtConflictPolicy::Coalesce,
    );
    tidal_batch.push(FavoriteBatchItem {
        item_type: "track",
        service_item_id: "t-1".to_string(),
        title: "Old Title".to_string(),
        artist_name: Some("Old Artist".to_string()),
        album_name: Some("Old Album".to_string()),
        isrc: Some("USISRC000001".to_string()),
        upc: None,
        image_url: Some("https://img/old.jpg".to_string()),
        favorited_at: Some("2025-01-01T00:00:00Z".to_string()),
        canonical: FavoriteCanonicalOp::None,
    });
    tidal_batch.push(FavoriteBatchItem {
        item_type: "album",
        service_item_id: "a-1".to_string(),
        title: "Old Album Title".to_string(),
        artist_name: Some("Old Album Artist".to_string()),
        album_name: Some("Original Album Name".to_string()),
        isrc: None,
        upc: Some("000111222333".to_string()),
        image_url: Some("https://img/alb_old.jpg".to_string()),
        favorited_at: Some("2025-01-02T00:00:00Z".to_string()),
        canonical: FavoriteCanonicalOp::None,
    });
    let r1 = tidal_batch.flush(&pool).await;
    assert_eq!(r1.commits, 1);
    assert_eq!(r1.favorites_statements, 1);
    assert_eq!(r1.imported, 2);

    // 2. Re-upsert with NULL isrc, upc, image_url, favorited_at under Coalesce policy
    tidal_batch.push(FavoriteBatchItem {
        item_type: "track",
        service_item_id: "t-1".to_string(),
        title: "New Title".to_string(),
        artist_name: Some("New Artist".to_string()),
        album_name: Some("New Album".to_string()),
        isrc: None,
        upc: None,
        image_url: None,
        favorited_at: None,
        canonical: FavoriteCanonicalOp::None,
    });
    tidal_batch.push(FavoriteBatchItem {
        item_type: "album",
        service_item_id: "a-1".to_string(),
        title: "New Album Title".to_string(),
        artist_name: Some("New Album Artist".to_string()),
        album_name: Some("Should Not Overwrite Album Name".to_string()),
        isrc: None,
        upc: None,
        image_url: None,
        favorited_at: None,
        canonical: FavoriteCanonicalOp::None,
    });
    tidal_batch.flush(&pool).await;

    let track_row: (String, String, Option<String>, Option<String>, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT title, artist_name, album_name, isrc, image_url, favorited_at
             FROM favorites WHERE account_id = ? AND item_type = 'track' AND service_item_id = 't-1'",
        )
        .bind(tidal_acc)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(track_row.0, "New Title");
    assert_eq!(track_row.1, "New Artist");
    assert_eq!(track_row.2.as_deref(), Some("New Album"));
    assert_eq!(
        track_row.3.as_deref(),
        Some("USISRC000001"),
        "isrc must be preserved via COALESCE"
    );
    assert_eq!(
        track_row.4.as_deref(),
        Some("https://img/old.jpg"),
        "image_url must be preserved via COALESCE"
    );
    assert_eq!(
        track_row.5.as_deref(),
        Some("2025-01-01T00:00:00Z"),
        "favorited_at must be preserved via COALESCE"
    );

    let album_row: (String, Option<String>, Option<String>, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT title, album_name, upc, image_url, favorited_at
             FROM favorites WHERE account_id = ? AND item_type = 'album' AND service_item_id = 'a-1'",
        )
        .bind(tidal_acc)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(album_row.0, "New Album Title");
    assert_eq!(
        album_row.1.as_deref(),
        Some("Original Album Name"),
        "album_name must not be overwritten on album conflict"
    );
    assert_eq!(album_row.2.as_deref(), Some("000111222333"));
    assert_eq!(album_row.3.as_deref(), Some("https://img/alb_old.jpg"));
    assert_eq!(album_row.4.as_deref(), Some("2025-01-02T00:00:00Z"));

    // 3. Spotify Overwrite policy replaces favorited_at while still coalescing isrc/image_url
    let mut sp_batch = FavoritesBatch::for_tracks(
        spotify_acc,
        spotify_svc,
        "spotify",
        FavoritedAtConflictPolicy::Overwrite,
    );
    sp_batch.push(FavoriteBatchItem {
        item_type: "track",
        service_item_id: "sp-1".to_string(),
        title: "Track".to_string(),
        artist_name: Some("Artist".to_string()),
        album_name: Some("Alb".to_string()),
        isrc: Some("SPISRC1".to_string()),
        upc: None,
        image_url: Some("https://sp/1.jpg".to_string()),
        favorited_at: Some("2024-01-01T00:00:00Z".to_string()),
        canonical: FavoriteCanonicalOp::None,
    });
    sp_batch.flush(&pool).await;

    sp_batch.push(FavoriteBatchItem {
        item_type: "track",
        service_item_id: "sp-1".to_string(),
        title: "Track".to_string(),
        artist_name: Some("Artist".to_string()),
        album_name: Some("Alb".to_string()),
        isrc: None,
        upc: None,
        image_url: None,
        favorited_at: Some("2026-06-01T00:00:00Z".to_string()),
        canonical: FavoriteCanonicalOp::None,
    });
    sp_batch.flush(&pool).await;

    let sp_row: (Option<String>, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT isrc, image_url, favorited_at FROM favorites
         WHERE account_id = ? AND item_type = 'track' AND service_item_id = 'sp-1'",
    )
    .bind(spotify_acc)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(sp_row.0.as_deref(), Some("SPISRC1"));
    assert_eq!(sp_row.1.as_deref(), Some("https://sp/1.jpg"));
    assert_eq!(
        sp_row.2.as_deref(),
        Some("2026-06-01T00:00:00Z"),
        "Overwrite policy must update favorited_at"
    );
}

#[tokio::test]
async fn favorites_batch_preserves_album_identity_stub_status_and_merges_provider_ids() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let (tidal_acc, tidal_svc) = seed_account(&pool, "tidal").await;
    let (qobuz_acc, qobuz_svc) = seed_account(&pool, "qobuz").await;

    // Seed two albums with the same title for Artist A (one with 3 tracks, one with 0 tracks)
    // and one album with the same title for Artist B.
    let artist_a: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Artist A') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let artist_b: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Artist B') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();

    let empty_a: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, is_stub) VALUES ('Greatest Hits', 1) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let populated_a: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, is_stub) VALUES ('Greatest Hits', 0) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let album_b: i64 = sqlx::query_scalar("INSERT INTO albums (title, is_stub, tidal_id) VALUES ('Greatest Hits', 0, 'td_taken') RETURNING id")
        .fetch_one(&pool)
        .await
        .unwrap();

    for (alb, art) in [
        (empty_a, artist_a),
        (populated_a, artist_a),
        (album_b, artist_b),
    ] {
        sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
            .bind(alb)
            .bind(art)
            .execute(&pool)
            .await
            .unwrap();
    }
    for i in 0..3 {
        sqlx::query("INSERT INTO tracks (title, album_id, duration_ms) VALUES (?, ?, 180000)")
            .bind(format!("Track {i}"))
            .bind(populated_a)
            .execute(&pool)
            .await
            .unwrap();
    }

    // Batch-upsert favorite album for Artist A (no UPC): must match populated_a (track-count tie-break),
    // keep is_stub = 0, and attach tidal_id = 'td_pop_a'.
    // Also upsert a new album for Artist C with colliding tidal_id = 'td_taken': must NOT fail UNIQUE constraint!
    let mut tidal_albums = FavoritesBatch::for_canonical(
        tidal_acc,
        tidal_svc,
        "tidal",
        FavoritedAtConflictPolicy::Coalesce,
    );
    tidal_albums.push(FavoriteBatchItem {
        item_type: "album",
        service_item_id: "td_pop_a".to_string(),
        title: "greatest hits".to_string(),
        artist_name: Some("Artist A".to_string()),
        album_name: Some("greatest hits".to_string()),
        isrc: None,
        upc: Some("999888777666".to_string()),
        image_url: Some("https://img/a.jpg".to_string()),
        favorited_at: None,
        canonical: FavoriteCanonicalOp::Album {
            service_album_id: "td_pop_a".to_string(),
            title: "greatest hits".to_string(),
            artist_name: "Artist A".to_string(),
            upc: Some("999888777666".to_string()),
            image_url: Some("https://img/a.jpg".to_string()),
        },
    });
    tidal_albums.push(FavoriteBatchItem {
        item_type: "album",
        service_item_id: "td_taken".to_string(),
        title: "Greatest Hits".to_string(),
        artist_name: Some("Artist C".to_string()),
        album_name: Some("Greatest Hits".to_string()),
        isrc: None,
        upc: None,
        image_url: None,
        favorited_at: None,
        canonical: FavoriteCanonicalOp::Album {
            service_album_id: "td_taken".to_string(),
            title: "Greatest Hits".to_string(),
            artist_name: "Artist C".to_string(),
            upc: None,
            image_url: None,
        },
    });
    let report = tidal_albums.flush(&pool).await;
    assert_eq!(report.commits, 1);
    assert_eq!(report.canonical_succeeded, 2);
    assert_eq!(report.canonical_failed, 0);

    let pop_row: (i64, i64, Option<String>, Option<String>) =
        sqlx::query_as("SELECT is_favorite, is_stub, upc, tidal_id FROM albums WHERE id = ?")
            .bind(populated_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(pop_row.0, 1);
    assert_eq!(pop_row.1, 0, "album with tracks must remain non-stub");
    assert_eq!(pop_row.2.as_deref(), Some("999888777666"));
    assert_eq!(pop_row.3.as_deref(), Some("td_pop_a"));

    // Artist C got its own stub album (never attached to Artist A/B) and tidal_id stayed NULL instead of crashing
    let artist_c_album: (i64, i64, Option<String>) = sqlx::query_as(
        "SELECT a.is_stub, a.is_favorite, a.tidal_id
         FROM albums a
         JOIN album_artists aa ON aa.album_id = a.id
         JOIN artists ar ON ar.id = aa.artist_id
         WHERE ar.name = 'Artist C'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(artist_c_album.0, 1, "new album with no tracks must be stub");
    assert_eq!(artist_c_album.1, 1);
    assert_eq!(
        artist_c_album.2, None,
        "colliding provider id must be skipped safely without UNIQUE error"
    );

    // Qobuz upsert with the same UPC matches populated_a and merges qobuz_id in-place
    let mut qobuz_albums = FavoritesBatch::for_canonical(
        qobuz_acc,
        qobuz_svc,
        "qobuz",
        FavoritedAtConflictPolicy::Coalesce,
    );
    qobuz_albums.push(FavoriteBatchItem {
        item_type: "album",
        service_item_id: "qb_pop_a".to_string(),
        title: "Different Edition Title".to_string(),
        artist_name: Some("Artist A".to_string()),
        album_name: Some("Different Edition Title".to_string()),
        isrc: None,
        upc: Some("999888777666".to_string()),
        image_url: None,
        favorited_at: None,
        canonical: FavoriteCanonicalOp::Album {
            service_album_id: "qb_pop_a".to_string(),
            title: "Different Edition Title".to_string(),
            artist_name: "Artist A".to_string(),
            upc: Some("999888777666".to_string()),
            image_url: None,
        },
    });
    qobuz_albums.flush(&pool).await;

    let merged_ids: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT tidal_id, qobuz_id FROM albums WHERE id = ?")
            .bind(populated_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(merged_ids.0.as_deref(), Some("td_pop_a"));
    assert_eq!(merged_ids.1.as_deref(), Some("qb_pop_a"));
}

#[tokio::test]
async fn favorite_album_matches_a_stored_title_with_stray_spaces() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let (account_id, service_id) = seed_account(&pool, "tidal").await;
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Spaced Artist') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let album_id: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES (' Spaced Album ') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(album_id)
        .bind(artist_id)
        .execute(&pool)
        .await
        .unwrap();

    let mut batch = FavoritesBatch::for_canonical(
        account_id,
        service_id,
        "tidal",
        FavoritedAtConflictPolicy::Coalesce,
    );
    batch.push(FavoriteBatchItem {
        item_type: "album",
        service_item_id: "td_spaced".into(),
        title: "spaced album".into(),
        artist_name: Some("Spaced Artist".into()),
        album_name: Some("spaced album".into()),
        isrc: None,
        upc: None,
        image_url: None,
        favorited_at: None,
        canonical: FavoriteCanonicalOp::Album {
            service_album_id: "td_spaced".into(),
            title: "spaced album".into(),
            artist_name: "Spaced Artist".into(),
            upc: None,
            image_url: None,
        },
    });
    assert_eq!(batch.flush(&pool).await.canonical_succeeded, 1);

    let albums: Vec<(i64, i64)> = sqlx::query_as("SELECT id, is_favorite FROM albums")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(albums, [(album_id, 1)]);
}

#[tokio::test]
async fn explain_query_plan_for_album_title_and_artist_uses_index_not_table_scan() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    // Seed some rows so SQLite's query planner has realistic table metadata
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Plan Artist') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    for i in 0..50 {
        let album_id: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
                .bind(format!("Album {i}"))
                .fetch_one(&pool)
                .await
                .unwrap();
        sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
            .bind(album_id)
            .bind(artist_id)
            .execute(&pool)
            .await
            .unwrap();
    }

    let plan_sql = format!("EXPLAIN QUERY PLAN {FIND_ALBUM_BY_TITLE_AND_ARTIST_SQL}");
    let rows = sqlx::query(&plan_sql)
        .bind("Album 25")
        .bind(artist_id)
        .fetch_all(&pool)
        .await
        .expect("EXPLAIN QUERY PLAN");

    let details: Vec<String> = rows
        .iter()
        .map(|row| row.get::<String, _>("detail"))
        .collect();
    let plan_text = details.join("\n");
    eprintln!("[explain-query-plan] find_album_by_title_and_artist:\n{plan_text}");

    assert!(
        details.iter().any(|d| d.contains("USING INDEX")
            || d.contains("USING COVERING INDEX")
            || d.contains("PRIMARY KEY")),
        "Query plan must use an index, got:\n{plan_text}"
    );
    assert!(
        !details
            .iter()
            .any(|d| d.contains("SCAN a") || d.contains("SCAN albums")),
        "Query plan must NOT perform a full table scan on albums, got:\n{plan_text}"
    );
}

#[tokio::test]
async fn favorites_batch_scale_commit_count_and_runtime_benchmark() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pool = file_pool(&dir, 30_000).await;
    let (account_id, service_id) = seed_account(&pool, "tidal").await;

    const TRACKS: usize = 10_000;
    const ALBUMS: usize = 2_000;
    const ARTISTS: usize = 1_000;

    // 1. Batched run: 10,000 tracks + 2,000 albums + 1,000 artists
    let batched_start = Instant::now();

    let mut track_fav_batch = FavoritesBatch::for_tracks(
        account_id,
        service_id,
        "tidal",
        FavoritedAtConflictPolicy::Coalesce,
    );
    for i in 0..TRACKS {
        track_fav_batch.push(FavoriteBatchItem {
            item_type: "track",
            service_item_id: format!("trk-{i}"),
            title: format!("Track {i}"),
            artist_name: Some(format!("Artist {}", i % ARTISTS)),
            album_name: Some(format!("Album {}", i % ALBUMS)),
            isrc: Some(format!("USFAV{:07}", i)),
            upc: None,
            image_url: None,
            favorited_at: None,
            canonical: FavoriteCanonicalOp::None,
        });
    }
    let tracks_report = track_fav_batch.flush(&pool).await;

    let mut album_fav_batch = FavoritesBatch::for_canonical(
        account_id,
        service_id,
        "tidal",
        FavoritedAtConflictPolicy::Coalesce,
    );
    for i in 0..ALBUMS {
        let title = format!("Album {i}");
        let artist_name = format!("Artist {}", i % ARTISTS);
        let upc = Some(format!("000000{:06}", i));
        let image_url = Some(format!("https://img.example/{i}.jpg"));
        album_fav_batch.push(FavoriteBatchItem {
            item_type: "album",
            service_item_id: format!("alb-{i}"),
            title: title.clone(),
            artist_name: Some(artist_name.clone()),
            album_name: Some(title.clone()),
            isrc: None,
            upc: upc.clone(),
            image_url: image_url.clone(),
            favorited_at: None,
            canonical: FavoriteCanonicalOp::Album {
                service_album_id: format!("alb-{i}"),
                title,
                artist_name,
                upc,
                image_url,
            },
        });
    }
    let albums_report = album_fav_batch.flush(&pool).await;

    let mut artist_fav_batch = FavoritesBatch::for_canonical(
        account_id,
        service_id,
        "tidal",
        FavoritedAtConflictPolicy::Coalesce,
    );
    for i in 0..ARTISTS {
        let name = format!("Artist {i}");
        artist_fav_batch.push(FavoriteBatchItem {
            item_type: "artist",
            service_item_id: format!("art-{i}"),
            title: name.clone(),
            artist_name: Some(name.clone()),
            album_name: None,
            isrc: None,
            upc: None,
            image_url: None,
            favorited_at: None,
            canonical: FavoriteCanonicalOp::Artist {
                service_artist_id: format!("art-{i}"),
                name,
            },
        });
    }
    let artists_report = artist_fav_batch.flush(&pool).await;

    let batched_elapsed = batched_start.elapsed();

    let expected_track_commits = TRACKS.div_ceil(FAVORITES_ROW_CHUNK_SIZE);
    let expected_album_commits = ALBUMS.div_ceil(FAVORITES_CANONICAL_CHUNK_SIZE);
    let expected_artist_commits = ARTISTS.div_ceil(FAVORITES_CANONICAL_CHUNK_SIZE);
    let expected_enrichment_commits = TRACKS.div_ceil(ENRICHMENT_CHUNK_SIZE);

    assert_eq!(tracks_report.commits, expected_track_commits);
    assert_eq!(tracks_report.favorites_statements, expected_track_commits);
    assert_eq!(albums_report.commits, expected_album_commits);
    assert_eq!(albums_report.favorites_statements, expected_album_commits);
    assert_eq!(albums_report.canonical_succeeded, ALBUMS);
    assert_eq!(albums_report.canonical_failed, 0);
    assert_eq!(artists_report.commits, expected_artist_commits);
    assert_eq!(artists_report.favorites_statements, expected_artist_commits);
    assert_eq!(artists_report.canonical_succeeded, ARTISTS);
    assert_eq!(artists_report.canonical_failed, 0);

    let batcher_commits = tracks_report.commits + albums_report.commits + artists_report.commits;
    let total_sync_commits = batcher_commits + expected_enrichment_commits;
    assert!(
        total_sync_commits < 200,
        "Expected < 200 total commits for 10k tracks + 2k albums + 1k artists, got {total_sync_commits}"
    );

    let fav_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM favorites WHERE account_id = ?")
        .bind(account_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let album_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums WHERE is_favorite = 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    let artist_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM artists WHERE is_favorite = 1")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(fav_count, (TRACKS + ALBUMS + ARTISTS) as i64);
    assert_eq!(album_count, ALBUMS as i64);
    assert_eq!(artist_count, ARTISTS as i64);

    // 2. Measure a small per-item autocommit baseline (200 items) on a separate WAL DB
    //    to report before-vs-after throughput without slowing down CI.
    let baseline_dir = tempfile::tempdir().expect("baseline tempdir");
    let baseline_pool = file_pool(&baseline_dir, 30_000).await;
    let (base_acc, base_svc) = seed_account(&baseline_pool, "tidal").await;
    const SAMPLE: usize = 200;
    let baseline_start = Instant::now();
    for i in 0..SAMPLE {
        sqlx::query(
            "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, artist_name)
             VALUES (?, ?, 'track', ?, ?, ?)
             ON CONFLICT(account_id, item_type, service_item_id) DO UPDATE SET
                 title = excluded.title, artist_name = excluded.artist_name",
        )
        .bind(base_acc)
        .bind(base_svc)
        .bind(format!("base-{i}"))
        .bind(format!("Track {i}"))
        .bind("Artist")
        .execute(&baseline_pool)
        .await
        .unwrap();
    }
    let baseline_elapsed = baseline_start.elapsed();
    let projected_unbatched_ms =
        (baseline_elapsed.as_secs_f64() * 1000.0) * (23_000.0 / SAMPLE as f64);

    eprintln!(
        "[favorites-batch-bench] batched 13,000 items ({batcher_commits} batcher commits, {total_sync_commits} total w/ enrichment): {} ms | unbatched 200-commit sample: {} ms (projected 23k commits: {:.0} ms)",
        batched_elapsed.as_millis(),
        baseline_elapsed.as_millis(),
        projected_unbatched_ms,
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn favorites_batch_retries_transient_lock_and_yields_to_ui_reads() {
    let dir = tempfile::tempdir().expect("tempdir");
    // Short busy_timeout (50ms) so a 180ms external writer forces a real SQLITE_BUSY retry.
    let pool = file_pool(&dir, 50).await;
    let (account_id, service_id) = seed_account(&pool, "qobuz").await;

    // Hold a BEGIN IMMEDIATE write lock on a separate connection for 180ms.
    let blocker_pool = pool.clone();
    let blocker = tokio::spawn(async move {
        let tx = blocker_pool
            .begin_with("BEGIN IMMEDIATE")
            .await
            .expect("blocker begin immediate");
        tokio::time::sleep(Duration::from_millis(180)).await;
        tx.commit().await.expect("blocker commit");
    });

    // Wait briefly so blocker acquires the write lock first.
    tokio::time::sleep(Duration::from_millis(30)).await;

    let ui_reads = Arc::new(AtomicUsize::new(0));
    let reader_pool = pool.clone();
    let reader_counter = ui_reads.clone();
    let reader = tokio::spawn(async move {
        for _ in 0..10 {
            let _: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM favorites")
                .fetch_one(&reader_pool)
                .await
                .expect("UI read must succeed concurrently");
            reader_counter.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });

    let mut batch = FavoritesBatch::with_chunk_size(
        account_id,
        service_id,
        "qobuz",
        FavoritedAtConflictPolicy::Coalesce,
        50,
    );
    for i in 0..150 {
        let name = format!("Lock Artist {i}");
        batch.push(FavoriteBatchItem {
            item_type: "artist",
            service_item_id: format!("qb-art-{i}"),
            title: name.clone(),
            artist_name: Some(name.clone()),
            album_name: None,
            isrc: None,
            upc: None,
            image_url: None,
            favorited_at: None,
            canonical: FavoriteCanonicalOp::Artist {
                service_artist_id: format!("qb-art-{i}"),
                name,
            },
        });
    }

    let report = batch.flush(&pool).await;
    blocker.await.expect("blocker task");
    reader.await.expect("reader task");

    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(report.commits, 3);
    assert_eq!(report.canonical_succeeded, 150);
    assert_eq!(ui_reads.load(Ordering::Relaxed), 10);

    let persisted: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM favorites WHERE account_id = ?")
        .bind(account_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(persisted, 150);
}

#[test]
fn regression_perform_sync_favorites_never_uses_per_item_autocommit_writes() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(manifest_dir.join("src/commands/favorites.rs"))
        .expect("read src/commands/favorites.rs");

    let start = src
        .find("pub async fn perform_sync_favorites(")
        .expect("perform_sync_favorites must exist");
    let body = &src[start..];

    assert!(
        !body.contains("INSERT INTO favorites (") && !body.contains("INSERT INTO favorites("),
        "Regression: perform_sync_favorites must not execute per-item `INSERT INTO favorites`; use FavoritesBatch"
    );
    assert!(
        !body.contains("upsert_canonical_favorite_album("),
        "Regression: perform_sync_favorites must not call per-item `upsert_canonical_favorite_album`; use FavoritesBatch"
    );
    assert!(
        !body.contains("upsert_canonical_favorite_artist("),
        "Regression: perform_sync_favorites must not call per-item `upsert_canonical_favorite_artist`; use FavoritesBatch"
    );
    assert!(
        body.contains("FavoritesBatch::for_tracks")
            && body.contains("FavoritesBatch::for_canonical"),
        "perform_sync_favorites must use FavoritesBatch for tracks, albums, and artists"
    );
}

/// Una fila que la base de datos rechaza no arrastra a las demás de su página, y
/// el resultado dice cuál falta.
#[tokio::test]
async fn one_rejected_row_does_not_drop_the_rest_of_the_page() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let (account_id, service_id) = seed_account(&pool, "qobuz").await;
    sqlx::query(
        "CREATE TRIGGER reject_one BEFORE INSERT ON favorites WHEN NEW.service_item_id = '42' \
         BEGIN SELECT RAISE(ABORT, 'rejected row'); END",
    )
    .execute(&pool)
    .await
    .unwrap();

    let mut batch = FavoritesBatch::for_tracks(
        account_id,
        service_id,
        "qobuz",
        FavoritedAtConflictPolicy::Coalesce,
    );
    for id in 0..100 {
        batch.push(FavoriteBatchItem {
            item_type: "track",
            service_item_id: id.to_string(),
            title: format!("Song {id}"),
            artist_name: None,
            album_name: None,
            isrc: None,
            upc: None,
            image_url: None,
            favorited_at: None,
            canonical: FavoriteCanonicalOp::None,
        });
    }
    let report = batch.flush(&pool).await;

    assert_eq!((report.rows, report.imported), (100, 99));
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].service_item_id, "42");
    assert_eq!(report.failed[0].title, "Song 42");
    assert!(report.failed[0].error.contains("rejected row"));
    let stored: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM favorites WHERE account_id = ?")
        .bind(account_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, 99);
}

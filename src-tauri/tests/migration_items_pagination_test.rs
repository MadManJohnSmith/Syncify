//! Integration tests and 30,000-row regression benchmark for paginated migration item
//! queries (`get_migration_items_page`), SQLite summary counts (`get_migration_item_summary`),
//! and bounded backward-compatible `get_migration_items_by_status`.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use std::time::Instant;
use syncify_tauri_lib::commands::migration::{
    clamp_migration_items_page, get_migration_item_summary_core,
    get_migration_items_by_status_core, get_migration_items_page_core,
    DEFAULT_MIGRATION_ITEMS_PAGE_LIMIT, MAX_MIGRATION_ITEMS_PAGE_LIMIT,
};

async fn setup_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory database");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");
    pool
}

async fn seed_job(pool: &SqlitePool, job_id: &str) {
    sqlx::query(
        "INSERT INTO migration_jobs (id, source_service, destination_service, options, status) \
         VALUES (?, 'spotify', 'qobuz', '{}', 'completed')",
    )
    .bind(job_id)
    .execute(pool)
    .await
    .unwrap();
}

#[allow(clippy::too_many_arguments)]
async fn seed_item(
    pool: &SqlitePool,
    job_id: &str,
    source_track_id: &str,
    title: &str,
    artist: &str,
    kind: &str,
    destination_track_id: Option<&str>,
    match_method: Option<&str>,
    status: &str,
) {
    sqlx::query(
        r#"
        INSERT INTO migration_items (
            job_id, source_track_id, source_track_title, source_track_artist,
            kind, destination_track_id, match_method, status
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind(job_id)
    .bind(source_track_id)
    .bind(title)
    .bind(artist)
    .bind(kind)
    .bind(destination_track_id)
    .bind(match_method)
    .bind(status)
    .execute(pool)
    .await
    .unwrap();
}

#[test]
fn clamp_migration_items_page_enforces_bounds() {
    assert_eq!(
        clamp_migration_items_page(None, None),
        (DEFAULT_MIGRATION_ITEMS_PAGE_LIMIT, 0)
    );
    assert_eq!(clamp_migration_items_page(Some(0), Some(-5)), (1, 0));
    assert_eq!(clamp_migration_items_page(Some(-10), Some(-1)), (1, 0));
    assert_eq!(
        clamp_migration_items_page(Some(50_000), Some(25)),
        (MAX_MIGRATION_ITEMS_PAGE_LIMIT, 25)
    );
    assert_eq!(clamp_migration_items_page(Some(25), Some(50)), (25, 50));
}

#[tokio::test]
async fn get_migration_items_page_matches_all_five_filter_predicates_and_orders_by_id() {
    let db = setup_test_db().await;
    seed_job(&db, "job-filters").await;
    seed_job(&db, "job-other").await;

    // 1. Transferred track with destination_track_id -> matched
    seed_item(
        &db,
        "job-filters",
        "sp-1",
        "Transferred Track",
        "Artist 1",
        "track",
        Some("qb-1"),
        Some("isrc"),
        "transferred",
    )
    .await;
    // 2. Transferred album with destination_track_id -> matched
    seed_item(
        &db,
        "job-filters",
        "sp-2",
        "Transferred Album",
        "Artist 2",
        "album",
        Some("qb-alb-2"),
        Some("metadata"),
        "transferred",
    )
    .await;
    // 3. Manual match (status = 'matched', match_method = 'manual') -> matched & manual_matched
    seed_item(
        &db,
        "job-filters",
        "sp-3",
        "Manual Track",
        "Artist 3",
        "track",
        Some("qb-3"),
        Some("manual"),
        "matched",
    )
    .await;
    // 4. Auto matched without transfer yet (status = 'matched', match_method = 'isrc') -> matched only
    seed_item(
        &db,
        "job-filters",
        "sp-4",
        "Auto Matched",
        "Artist 4",
        "track",
        None,
        Some("isrc"),
        "matched",
    )
    .await;
    // 5. Failed item with destination_track_id (e.g., matched then failed write) -> BOTH matched AND failed
    seed_item(
        &db,
        "job-filters",
        "sp-5",
        "Failed After Match",
        "Artist 5",
        "track",
        Some("qb-5"),
        Some("metadata"),
        "failed",
    )
    .await;
    // 6. Failed item without destination_track_id -> failed only
    seed_item(
        &db,
        "job-filters",
        "sp-6",
        "Failed No Match",
        "Artist 6",
        "track",
        None,
        None,
        "failed",
    )
    .await;
    // 7. Skipped item -> skipped only
    seed_item(
        &db,
        "job-filters",
        "sp-7",
        "Skipped Song",
        "Artist 7",
        "track",
        None,
        Some("none"),
        "skipped",
    )
    .await;
    // 8. Item belonging to another job (must never bleed into job-filters)
    seed_item(
        &db,
        "job-other",
        "sp-other",
        "Other Job Track",
        "Other Artist",
        "track",
        Some("qb-other"),
        Some("isrc"),
        "transferred",
    )
    .await;

    // All filter + pagination check
    let page1 = get_migration_items_page_core(&db, "job-filters", Some("all"), Some(3), Some(0))
        .await
        .expect("page 1");
    assert_eq!(page1.total, 7);
    assert_eq!(page1.items.len(), 3);
    assert!(page1.has_more);
    assert!(page1.items.windows(2).all(|w| w[0].id < w[1].id));

    let page3 = get_migration_items_page_core(&db, "job-filters", None, Some(3), Some(6))
        .await
        .expect("page 3");
    assert_eq!(page3.total, 7);
    assert_eq!(page3.items.len(), 1);
    assert!(!page3.has_more);
    assert_eq!(page3.items[0].source_track_id, "sp-7");

    // Matched: sp-1, sp-2, sp-3, sp-4, sp-5 (5 items)
    let matched =
        get_migration_items_page_core(&db, "job-filters", Some("matched"), Some(25), Some(0))
            .await
            .expect("matched");
    assert_eq!(matched.total, 5);
    assert!(!matched.has_more);
    let matched_ids: Vec<&str> = matched
        .items
        .iter()
        .map(|i| i.source_track_id.as_str())
        .collect();
    assert_eq!(matched_ids, vec!["sp-1", "sp-2", "sp-3", "sp-4", "sp-5"]);

    // Failed: sp-5, sp-6 (2 items)
    let failed =
        get_migration_items_page_core(&db, "job-filters", Some("failed"), Some(25), Some(0))
            .await
            .expect("failed");
    assert_eq!(failed.total, 2);
    assert_eq!(
        failed
            .items
            .iter()
            .map(|i| i.source_track_id.as_str())
            .collect::<Vec<_>>(),
        vec!["sp-5", "sp-6"]
    );

    // Skipped: sp-7 (1 item)
    let skipped =
        get_migration_items_page_core(&db, "job-filters", Some("skipped"), Some(25), Some(0))
            .await
            .expect("skipped");
    assert_eq!(skipped.total, 1);
    assert_eq!(skipped.items[0].source_track_id, "sp-7");

    // Manual matched: sp-3 (1 item)
    let manual = get_migration_items_page_core(
        &db,
        "job-filters",
        Some("manual_matched"),
        Some(25),
        Some(0),
    )
    .await
    .expect("manual_matched");
    assert_eq!(manual.total, 1);
    assert_eq!(manual.items[0].source_track_id, "sp-3");

    // Invalid filter returns error
    let err = get_migration_items_page_core(&db, "job-filters", Some("bogus"), Some(10), Some(0))
        .await
        .unwrap_err();
    assert!(err.contains("Unsupported migration item filter"));

    // Summary matches all counts + transferred_by_kind
    let summary = get_migration_item_summary_core(&db, "job-filters")
        .await
        .expect("summary");
    assert_eq!(summary.total, 7);
    assert_eq!(summary.matched, 5);
    assert_eq!(summary.failed, 2);
    assert_eq!(summary.skipped, 1);
    assert_eq!(summary.manual_matched, 1);
    assert_eq!(summary.transferred_by_kind.get("track"), Some(&1));
    assert_eq!(summary.transferred_by_kind.get("album"), Some(&1));
    assert_eq!(summary.transferred_by_kind.len(), 2);

    // Backward-compatible get_migration_items_by_status_core respects limit/offset
    let legacy =
        get_migration_items_by_status_core(&db, "job-filters", Some("failed"), Some(1), Some(1))
            .await
            .expect("legacy");
    assert_eq!(legacy.len(), 1);
    assert_eq!(legacy[0].source_track_id, "sp-6");
}

#[tokio::test]
async fn benchmark_30k_migration_items_paginated_and_summary_stay_bounded() {
    let db = setup_test_db().await;
    seed_job(&db, "job-30k").await;

    // Seed 30,000 items in a single transaction for fast test setup
    let mut tx = db.begin().await.expect("begin tx");
    for i in 0..30_000_i64 {
        let (status, kind, dest_id, method): (&str, &str, Option<String>, Option<&str>) =
            match i % 20 {
                0 => ("failed", "track", None, None),
                1 => ("skipped", "track", None, Some("none")),
                2 => (
                    "matched",
                    "track",
                    Some(format!("qb-m-{}", i)),
                    Some("manual"),
                ),
                3 => (
                    "transferred",
                    "album",
                    Some(format!("qb-a-{}", i)),
                    Some("metadata"),
                ),
                _ => (
                    "transferred",
                    "track",
                    Some(format!("qb-t-{}", i)),
                    Some("isrc"),
                ),
            };
        sqlx::query(
            r#"
            INSERT INTO migration_items (
                job_id, source_track_id, source_track_title, source_track_artist,
                source_track_album, source_playlist_id, source_playlist_name,
                kind, destination_track_id, match_confidence, match_method, status
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            "#,
        )
        .bind("job-30k")
        .bind(format!("sp-track-{:06}", i))
        .bind(format!("Track Title Number {:06}", i))
        .bind(format!("Artist Name {:04}", i % 500))
        .bind(format!("Album Name {:04}", i % 1000))
        .bind("pl-001")
        .bind("Favorites")
        .bind(kind)
        .bind(dest_id)
        .bind(if status == "transferred" {
            Some(0.95_f64)
        } else {
            None
        })
        .bind(method)
        .bind(status)
        .execute(&mut *tx)
        .await
        .expect("insert item");
    }
    tx.commit().await.expect("commit 30k rows");

    // Warm up SQLite page cache once
    let _ = get_migration_item_summary_core(&db, "job-30k")
        .await
        .unwrap();

    // 1) Paginated 100-row details page
    let start_100 = Instant::now();
    let page_100 =
        get_migration_items_page_core(&db, "job-30k", Some("failed"), Some(100), Some(0))
            .await
            .expect("page 100");
    let elapsed_100 = start_100.elapsed();
    let json_100_bytes = serde_json::to_vec(&page_100).unwrap().len();

    assert_eq!(page_100.items.len(), 100);
    assert_eq!(page_100.total, 1_500);
    assert!(page_100.has_more);
    assert!(
        json_100_bytes < 70 * 1024,
        "100-row page serialized payload {} bytes exceeded 70 KiB",
        json_100_bytes
    );

    // 2) Paginated 25-row review page
    let start_25 = Instant::now();
    let page_25 = get_migration_items_page_core(&db, "job-30k", Some("all"), Some(25), Some(0))
        .await
        .expect("page 25");
    let elapsed_25 = start_25.elapsed();
    let json_25_bytes = serde_json::to_vec(&page_25).unwrap().len();

    assert_eq!(page_25.items.len(), 25);
    assert_eq!(page_25.total, 30_000);
    assert!(page_25.has_more);
    assert!(
        json_25_bytes < 25 * 1024,
        "25-row page serialized payload {} bytes exceeded 25 KiB",
        json_25_bytes
    );

    // 3) Summary aggregate query
    let start_summary = Instant::now();
    let summary = get_migration_item_summary_core(&db, "job-30k")
        .await
        .expect("summary 30k");
    let elapsed_summary = start_summary.elapsed();
    let json_summary_bytes = serde_json::to_vec(&summary).unwrap().len();

    assert_eq!(summary.total, 30_000);
    assert_eq!(summary.failed, 1_500);
    assert_eq!(summary.skipped, 1_500);
    assert_eq!(summary.manual_matched, 1_500);
    assert_eq!(summary.matched, 27_000);
    assert_eq!(summary.transferred_by_kind.get("track"), Some(&24_000));
    assert_eq!(summary.transferred_by_kind.get("album"), Some(&1_500));
    assert!(
        json_summary_bytes < 1024,
        "summary serialized payload {} bytes exceeded 1 KiB",
        json_summary_bytes
    );

    // 4) Legacy command with default limit stays bounded (<= 100 rows)
    let legacy_default = get_migration_items_by_status_core(&db, "job-30k", None, None, None)
        .await
        .expect("legacy default");
    assert_eq!(legacy_default.len(), 100);

    // Log timing for benchmark visibility (debug builds are slower than release, so keep
    // generous CI headroom while printing exact measurements)
    println!(
        "30k benchmark: page(100)={:?} ({} B), page(25)={:?} ({} B), summary={:?} ({} B)",
        elapsed_100, json_100_bytes, elapsed_25, json_25_bytes, elapsed_summary, json_summary_bytes
    );
    assert!(
        elapsed_100.as_millis() < 250,
        "100-row page took too long: {:?}",
        elapsed_100
    );
    assert!(
        elapsed_25.as_millis() < 250,
        "25-row page took too long: {:?}",
        elapsed_25
    );
    assert!(
        elapsed_summary.as_millis() < 500,
        "summary query took too long: {:?}",
        elapsed_summary
    );
}

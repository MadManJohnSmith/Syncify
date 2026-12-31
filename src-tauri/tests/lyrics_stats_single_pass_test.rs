//! Tests for single-pass CTE lyrics stats aggregation (`fetch_unified_lyrics_stats`),
//! `get_lyrics_stats`, and `get_dashboard_snapshot` reuse.
//!
//! Verifies:
//! 1. Empty tables return all zeros without NULL decoding errors.
//! 2. Edge cases: overlapping `track_id` across `lyrics_versions` and `lyrics`,
//!    empty `content` strings vs non-empty content, mixed-case/whitespace
//!    `sync_level` values, legacy `lrc`/`ttml` fallbacks, explicit `none` on
//!    `lrc`/`ttml`, and NULL `embedded_in_file`.
//! 3. Exact parity between `fetch_unified_lyrics_stats` and the legacy multi-scan
//!    SQL helpers (`unified_distinct_tracks_sql` and `unified_best_level_counts_sql`).
//! 4. Exact parity between `get_dashboard_snapshot`, `get_lyrics_stats`, and
//!    `read_unified_library_counts`.
//! 5. `EXPLAIN QUERY PLAN` confirms `unified_lyrics_stats_sql` scans
//!    `lyrics_versions` and `lyrics` at most once each.

use sqlx::SqlitePool;
use std::sync::Arc;
use syncify_tauri_lib::commands::dashboard::{get_dashboard_snapshot, read_unified_library_counts};
use syncify_tauri_lib::commands::lyrics::get_lyrics_stats;
use syncify_tauri_lib::services::lyrics_versions::{
    content_hash, fetch_unified_lyrics_stats, unified_best_level_counts_sql,
    unified_distinct_tracks_sql, unified_lyrics_stats_sql, UnifiedLyricsStats,
};
use syncify_tauri_lib::services::ConcurrencyManager;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;

async fn insert_track(pool: &SqlitePool, title: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(pool)
        .await
        .expect("insert track")
}

async fn insert_version(
    pool: &SqlitePool,
    track_id: i64,
    provider_id: &str,
    format: &str,
    sync_level: &str,
    content: &str,
    embedded_in_file: i64,
) {
    sqlx::query(
        "INSERT INTO lyrics_versions \
         (track_id, provider_id, language, format, sync_level, content, content_hash, embedded_in_file) \
         VALUES (?, ?, 'en', ?, ?, ?, ?, ?)",
    )
    .bind(track_id)
    .bind(provider_id)
    .bind(format)
    .bind(sync_level)
    .bind(content)
    .bind(content_hash(content))
    .bind(embedded_in_file)
    .execute(pool)
    .await
    .expect("insert lyrics_versions");
}

async fn insert_legacy(
    pool: &SqlitePool,
    track_id: i64,
    format: &str,
    sync_level: Option<&str>,
    content: &str,
    embedded_in_file: Option<i64>,
) {
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, content, embedded_in_file) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(track_id)
    .bind(format)
    .bind(sync_level)
    .bind(content)
    .bind(embedded_in_file)
    .execute(pool)
    .await
    .expect("insert lyrics");
}

async fn compute_legacy_stats(pool: &SqlitePool) -> UnifiedLyricsStats {
    let (with_lyrics,): (i64,) = sqlx::query_as(&unified_distinct_tracks_sql(""))
        .fetch_one(pool)
        .await
        .expect("legacy with_lyrics");
    let (synced_lyrics,): (i64,) = sqlx::query_as(&unified_distinct_tracks_sql(
        " WHERE c.sync_level IN ('syllable', 'word', 'line')",
    ))
    .fetch_one(pool)
    .await
    .expect("legacy synced_lyrics");
    let (embedded_lyrics,): (i64,) = sqlx::query_as(&unified_distinct_tracks_sql(
        " WHERE c.embedded_in_file = 1",
    ))
    .fetch_one(pool)
    .await
    .expect("legacy embedded_lyrics");
    let (with_non_empty_content,): (i64,) = sqlx::query_as(&unified_distinct_tracks_sql(
        " WHERE c.content IS NOT NULL AND c.content != ''",
    ))
    .fetch_one(pool)
    .await
    .expect("legacy with_non_empty_content");

    let level_rows: Vec<(i64, i64)> = sqlx::query_as(&unified_best_level_counts_sql())
        .fetch_all(pool)
        .await
        .expect("legacy best_level_counts");
    let level_count = |rank: i64| {
        level_rows
            .iter()
            .find(|(best, _)| *best == rank)
            .map_or(0, |(_, count)| *count)
    };

    UnifiedLyricsStats {
        with_lyrics,
        synced_lyrics,
        embedded_lyrics,
        syllable_tracks: level_count(0),
        word_tracks: level_count(1),
        line_tracks: level_count(2),
        with_non_empty_content,
    }
}

#[tokio::test]
async fn test_single_pass_lyrics_stats_empty_tables() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let stats = fetch_unified_lyrics_stats(&pool)
        .await
        .expect("empty tables must succeed");

    assert_eq!(
        stats,
        UnifiedLyricsStats {
            with_lyrics: 0,
            synced_lyrics: 0,
            embedded_lyrics: 0,
            syllable_tracks: 0,
            word_tracks: 0,
            line_tracks: 0,
            with_non_empty_content: 0,
        }
    );
    assert_eq!(stats, compute_legacy_stats(&pool).await);
}

#[tokio::test]
async fn test_single_pass_lyrics_stats_edge_cases_and_legacy_parity() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    // Track 1: Overlap across both tables.
    // Legacy has `line` + embedded=1 + empty content; version has `syllable` + embedded=0 + non-empty.
    // Expected: best=syllable, embedded=1, has_content=1 (counted once).
    let t1 = insert_track(&pool, "Overlap Syllable + Embedded").await;
    insert_legacy(&pool, t1, "lrc", Some("line"), "", Some(1)).await;
    insert_version(&pool, t1, "apple_music_ttml", "ttml", "syllable", "la", 0).await;

    // Track 2: Overlap across both tables where legacy has finer mixed-case ` WORD `
    // and version has `none` + embedded=1.
    // Expected: best=word, embedded=1, has_content=1.
    let t2 = insert_track(&pool, "Overlap Mixed Case Word").await;
    insert_legacy(&pool, t2, "plain", Some("  WoRd  "), "hello", None).await;
    insert_version(&pool, t2, "lrclib_plain", "plain", "none", "hello", 1).await;

    // Track 3: Legacy `lrc` with NULL sync_level -> falls back to `line`.
    let t3 = insert_track(&pool, "Legacy LRC Fallback").await;
    insert_legacy(&pool, t3, " LRC ", None, "[00:01] line", Some(0)).await;

    // Track 4: Legacy `ttml` with unknown sync_level -> falls back to `line`.
    let t4 = insert_track(&pool, "Legacy TTML Fallback").await;
    insert_legacy(
        &pool,
        t4,
        " ttml ",
        Some("unknown_level"),
        "<tt>hi</tt>",
        Some(1),
    )
    .await;

    // Track 5: Legacy `lrc` with explicit ` NONE ` sync_level -> MUST stay `none` (not `line`).
    let t5 = insert_track(&pool, "Legacy LRC Explicit None").await;
    insert_legacy(&pool, t5, "lrc", Some(" NONE "), "plain text", Some(0)).await;

    // Track 6: Empty content only in `lyrics_versions` -> counts in `with_lyrics`,
    // NOT in `with_non_empty_content` (`snap_tracks_with_lyrics`).
    let t6 = insert_track(&pool, "Empty Content Version").await;
    insert_version(&pool, t6, "lrclib_plain", "plain", "none", "", 0).await;

    // Track 7: Empty content only in `lyrics` with mixed-case `  SyLLaBlE ` ->
    // counts in `with_lyrics`, `synced_lyrics`, `syllable_tracks`, NOT in `with_non_empty_content`.
    let t7 = insert_track(&pool, "Empty Content Legacy Syllable").await;
    insert_legacy(&pool, t7, "plain", Some("  SyLLaBlE "), "", Some(0)).await;

    // Track 8: Whitespace-only content (`"   "`) -> `content != ''` is true, so counts in
    // both `with_lyrics` and `with_non_empty_content`.
    let t8 = insert_track(&pool, "Whitespace Content").await;
    insert_legacy(&pool, t8, "plain", None, "   ", Some(0)).await;

    // Track 9: Track with no lyrics at all (must contribute only to `total_tracks`).
    let _t9 = insert_track(&pool, "No Lyrics").await;

    let actual = fetch_unified_lyrics_stats(&pool)
        .await
        .expect("single-pass stats must succeed");
    let legacy = compute_legacy_stats(&pool).await;

    // Exact parity against all 5 legacy SQL queries.
    assert_eq!(
        actual, legacy,
        "single-pass CTE must match legacy multi-scan queries exactly"
    );

    // Explicit expected counts for the 8 tracks with lyrics out of 9 total tracks:
    // - syllable: t1, t7 -> 2
    // - word:     t2     -> 1
    // - line:     t3, t4 -> 2
    // - none:     t5, t6, t8 -> 3
    // - synced:   2 + 1 + 2 = 5
    // - embedded: t1, t2, t4 -> 3
    // - with_non_empty_content: t1, t2, t3, t4, t5, t8 -> 6 (t6 and t7 have empty content)
    assert_eq!(actual.with_lyrics, 8);
    assert_eq!(actual.synced_lyrics, 5);
    assert_eq!(actual.embedded_lyrics, 3);
    assert_eq!(actual.syllable_tracks, 2);
    assert_eq!(actual.word_tracks, 1);
    assert_eq!(actual.line_tracks, 2);
    assert_eq!(actual.with_non_empty_content, 6);

    // Verify Tauri commands (`get_lyrics_stats`, `get_dashboard_snapshot`, and
    // standalone `read_unified_library_counts`) agree on every field.
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });

    let lyrics_cmd = get_lyrics_stats(app.state::<AppState>())
        .await
        .expect("get_lyrics_stats");
    let dashboard = get_dashboard_snapshot(app.state::<AppState>(), 30)
        .await
        .expect("get_dashboard_snapshot");
    let standalone_counts = read_unified_library_counts(&pool)
        .await
        .expect("read_unified_library_counts");

    assert_eq!(lyrics_cmd.total_tracks, 9);
    assert_eq!(lyrics_cmd.with_lyrics, 8);
    assert_eq!(lyrics_cmd.synced_lyrics, 5);
    assert_eq!(lyrics_cmd.embedded_lyrics, 3);
    assert_eq!(lyrics_cmd.syllable_tracks, 2);
    assert_eq!(lyrics_cmd.word_tracks, 1);
    assert_eq!(lyrics_cmd.line_tracks, 2);

    assert_eq!(dashboard.lyrics.total_tracks, lyrics_cmd.total_tracks);
    assert_eq!(dashboard.lyrics.with_lyrics, lyrics_cmd.with_lyrics);
    assert_eq!(dashboard.lyrics.synced_lyrics, lyrics_cmd.synced_lyrics);
    assert_eq!(dashboard.lyrics.embedded_lyrics, lyrics_cmd.embedded_lyrics);
    assert_eq!(dashboard.lyrics.syllable_tracks, lyrics_cmd.syllable_tracks);
    assert_eq!(dashboard.lyrics.word_tracks, lyrics_cmd.word_tracks);
    assert_eq!(dashboard.lyrics.line_tracks, lyrics_cmd.line_tracks);

    assert_eq!(
        dashboard.snapshot.tracks_with_lyrics, 6,
        "snapshot tracks_with_lyrics excludes empty-content-only tracks"
    );
    assert_eq!(
        standalone_counts.snap_tracks_with_lyrics, dashboard.snapshot.tracks_with_lyrics,
        "standalone read_unified_library_counts must match get_dashboard_snapshot"
    );
}

#[tokio::test]
async fn test_single_pass_query_plan_scans_each_lyrics_table_once() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let explain_sql = format!("EXPLAIN QUERY PLAN {}", unified_lyrics_stats_sql());
    let plan_rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(&explain_sql)
        .fetch_all(&pool)
        .await
        .expect("EXPLAIN QUERY PLAN must succeed");

    let details: Vec<&str> = plan_rows.iter().map(|(_, _, _, d)| d.as_str()).collect();
    let lyrics_versions_scans = details
        .iter()
        .filter(|d| d.contains("lyrics_versions"))
        .count();
    let lyrics_scans = details
        .iter()
        .filter(|d| d.contains("SCAN lyrics") && !d.contains("lyrics_versions"))
        .count();

    assert_eq!(
        lyrics_versions_scans, 1,
        "expected exactly 1 scan of lyrics_versions, got plan: {details:?}"
    );
    assert_eq!(
        lyrics_scans, 1,
        "expected exactly 1 scan of lyrics, got plan: {details:?}"
    );
}

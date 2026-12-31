//! FE-PERF-04 (#51): contrato de la lectura unificada del Dashboard.
//!
//! `get_dashboard_snapshot` debe devolver, en un solo payload, EXACTAMENTE
//! las mismas cifras que antes se leían por separado:
//!   - `stats`     == `get_library_stats` (vista `library_stats`)
//!   - `metadata`  == `get_metadata_stats` (misma consulta, sin re-cálculos)
//!   - `lyrics`    == `get_lyrics_stats`
//!   - `snapshots` == `get_library_snapshots(days)`
//!   - `snapshot`  == el snapshot del día que escribía `create_library_snapshot`
//!
//! Además fija la diferencia de semántica que ya existía entre la vista y el
//! snapshot para `total_artists` (la vista cuenta todos los artists; el
//! snapshot solo los con presencia o favorito) — las dos cifras conviven en
//! el payload sin mezclarse.

use sqlx::SqlitePool;
use std::sync::Arc;
use syncify_tauri_lib::commands::dashboard::get_dashboard_snapshot;
use syncify_tauri_lib::commands::library::get_library_stats;
use syncify_tauri_lib::commands::lyrics::get_lyrics_stats;
use syncify_tauri_lib::commands::metadata::get_metadata_stats;
use syncify_tauri_lib::services::ConcurrencyManager;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;

async fn setup_test_db() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    pool
}

/// Biblioteca sembrada con recuentos no triviales:
///   - 2 álbumes, 4 artistas (a4 sin presencia y sin favorito: la vista lo
///     cuenta, el snapshot NO), 4 pistas (2 lossless, 1 hires, 1 lossy),
///   - 2 descargas (3000 bytes en total), cola con 1 queued + 1 downloading,
///   - 3 pistas con letra en la unión (lrc histórico, plain histórico y una
///     versión de palabra solo en `lyrics_versions`).
async fn seed_library(pool: &SqlitePool) {
    let alb1: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Album One') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    let alb2: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Album Two') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();

    let a1: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Artist One') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    let a2: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Artist Two') RETURNING id")
            .fetch_one(pool)
            .await
            .unwrap();
    // Favorito sin presencia en pistas: lo cuentan AMBAS semánticas.
    sqlx::query("INSERT INTO artists (name, is_favorite) VALUES ('Fav Artist', 1)")
        .execute(pool)
        .await
        .unwrap();
    // Huérfano: ni pistas ni favorito. La vista lo cuenta; el snapshot no.
    sqlx::query("INSERT INTO artists (name) VALUES ('Orphan Artist')")
        .execute(pool)
        .await
        .unwrap();

    let t1: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, audio_quality, genre, isrc, release_year) VALUES ('T1', ?, 'lossless', 'Rock', 'ISRC1', 2020) RETURNING id",
    )
    .bind(alb1)
    .fetch_one(pool)
    .await
    .unwrap();
    let t2: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, audio_quality, genre) VALUES ('T2', ?, 'hires', 'Pop') RETURNING id",
    )
    .bind(alb1)
    .fetch_one(pool)
    .await
    .unwrap();
    let t3: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, audio_quality) VALUES ('T3', ?, 'lossy') RETURNING id",
    )
    .bind(alb2)
    .fetch_one(pool)
    .await
    .unwrap();
    let t4: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, audio_quality) VALUES ('T4', ?, 'lossless') RETURNING id",
    )
    .bind(alb2)
    .fetch_one(pool)
    .await
    .unwrap();

    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary'), (?, ?, 'primary'), (?, ?, 'primary'), (?, ?, 'primary')")
        .bind(t1).bind(a1)
        .bind(t2).bind(a1)
        .bind(t3).bind(a2)
        .bind(t4).bind(a2)
        .execute(pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO lyrics (track_id, format, content) VALUES (?, 'lrc', '[00:01] la'), (?, 'plain', 'la la')")
        .bind(t1)
        .bind(t3)
        .execute(pool)
        .await
        .unwrap();
    // LY08b: una versión solo en el almacén nuevo también cuenta para la
    // cobertura; el snapshot y `get_lyrics_stats` leen la unión.
    sqlx::query(
        "INSERT INTO lyrics_versions (track_id, provider_id, language, format, sync_level, content, content_hash)
         VALUES (?, 'apple_music_ttml', 'en', 'ttml', 'word', 'la la la', ?)",
    )
    .bind(t4)
    .bind(syncify_tauri_lib::services::lyrics_versions::content_hash(
        "la la la",
    ))
    .execute(pool)
    .await
    .unwrap();

    sqlx::query("INSERT INTO downloads (track_id, file_path, file_size_bytes) VALUES (?, '/lib/T1.flac', 1000), (?, '/lib/T2.flac', 2000)")
        .bind(t1)
        .bind(t2)
        .execute(pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO download_queue (track_id, status) VALUES (?, 'queued'), (?, 'downloading')",
    )
    .bind(t3)
    .bind(t4)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn test_dashboard_snapshot_unified_payload_matches_separate_reads() {
    let pool = setup_test_db().await;
    seed_library(&pool).await;

    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
    });

    let payload = get_dashboard_snapshot(app.state::<AppState>(), 30)
        .await
        .expect("get_dashboard_snapshot must succeed");

    // stats == get_library_stats (vista library_stats), campo a campo.
    let stats = get_library_stats(app.state::<AppState>())
        .await
        .expect("get_library_stats must succeed");
    assert_eq!(payload.stats.total_tracks, stats.total_tracks);
    assert_eq!(payload.stats.total_artists, stats.total_artists);
    assert_eq!(payload.stats.total_albums, stats.total_albums);
    assert_eq!(payload.stats.total_downloads, stats.total_downloads);
    assert_eq!(payload.stats.queued_downloads, stats.queued_downloads);
    assert_eq!(payload.stats.active_downloads, stats.active_downloads);
    assert_eq!(payload.stats.library_entries, stats.library_entries);
    assert_eq!(payload.stats.playlists, stats.playlists);
    assert_eq!(payload.stats.services_with_data, stats.services_with_data);

    // metadata == get_metadata_stats (misma consulta, sin re-cálculos).
    let metadata = get_metadata_stats(app.state::<AppState>())
        .await
        .expect("get_metadata_stats must succeed");
    assert_eq!(payload.metadata.total_tracks, metadata.total_tracks);
    assert_eq!(payload.metadata.with_isrc, metadata.with_isrc);
    assert_eq!(
        payload.metadata.with_musicbrainz_id,
        metadata.with_musicbrainz_id
    );
    assert_eq!(payload.metadata.with_album, metadata.with_album);
    assert_eq!(payload.metadata.with_year, metadata.with_year);
    assert_eq!(payload.metadata.with_genre, metadata.with_genre);
    assert_eq!(payload.metadata.with_art, metadata.with_art);
    assert!(
        (payload.metadata.average_completeness - metadata.average_completeness).abs() < 1e-9,
        "average_completeness diverged: {} vs {}",
        payload.metadata.average_completeness,
        metadata.average_completeness
    );

    // lyrics == get_lyrics_stats.
    let lyrics = get_lyrics_stats(app.state::<AppState>())
        .await
        .expect("get_lyrics_stats must succeed");
    assert_eq!(payload.lyrics.total_tracks, lyrics.total_tracks);
    assert_eq!(payload.lyrics.with_lyrics, lyrics.with_lyrics);
    assert_eq!(payload.lyrics.synced_lyrics, lyrics.synced_lyrics);
    assert_eq!(payload.lyrics.embedded_lyrics, lyrics.embedded_lyrics);
    assert_eq!(lyrics.with_lyrics, 3, "la cobertura suma el almacén nuevo");
    assert_eq!(
        lyrics.synced_lyrics, 2,
        "lrc histórico + versión de palabra; plain no cuenta como sincronizada"
    );

    // snapshots == get_library_snapshots(days), y el snapshot del día
    // recién escrito aparece en el historial (como en la app: se crea y
    // luego se lee la ventana de días).
    let snapshots =
        syncify_tauri_lib::commands::dashboard::get_library_snapshots(app.state::<AppState>(), 30)
            .await
            .expect("get_library_snapshots must succeed");
    assert_eq!(payload.snapshots.len(), snapshots.len());
    for (a, b) in payload.snapshots.iter().zip(snapshots.iter()) {
        assert_eq!(a.id, b.id);
        assert_eq!(a.snapshot_date, b.snapshot_date);
        assert_eq!(a.total_tracks, b.total_tracks);
        assert_eq!(a.downloaded_tracks, b.downloaded_tracks);
    }
    assert!(
        payload
            .snapshots
            .iter()
            .any(|s| s.id == payload.snapshot.id),
        "today's snapshot must be in the history window"
    );

    // snapshot == las cifras que escribía create_library_snapshot, con la
    // MISMA semántica por columna (verificado contra el seed).
    let snap = &payload.snapshot;
    assert_eq!(snap.total_tracks, 4, "COUNT(*) FROM tracks");
    assert_eq!(
        snap.total_albums, 2,
        "COUNT(*) FROM albums (semántica snapshot, no la CASE de la vista)"
    );
    // El snapshot cuenta artistas con presencia o favorito (3); la vista
    // cuenta TODOS los artists (4). Ambas cifras conviven sin mezclarse.
    assert_eq!(snap.total_artists, 3, "snapshot: presencia o favorito");
    assert_eq!(
        payload.stats.total_artists, 4,
        "vista: COUNT(*) FROM artists"
    );
    assert_eq!(snap.downloaded_tracks, 2, "COUNT(*) FROM downloads");
    assert_eq!(snap.total_size_bytes, 3000);
    assert_eq!(
        snap.tracks_with_lyrics, 3,
        "letras con contenido no vacío en la unión (2 históricas + 1 versión)"
    );
    assert_eq!(snap.tracks_lossless, 2);
    assert_eq!(snap.tracks_hires, 1);

    // Los recuentos de cola de la vista llegan en stats, no en el snapshot.
    assert_eq!(payload.stats.queued_downloads, 1);
    assert_eq!(payload.stats.active_downloads, 1);
}

#[tokio::test]
async fn test_dashboard_snapshot_upserts_todays_row() {
    let pool = setup_test_db().await;
    seed_library(&pool).await;

    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
    });

    let first = get_dashboard_snapshot(app.state::<AppState>(), 30)
        .await
        .expect("first read must succeed");
    let second = get_dashboard_snapshot(app.state::<AppState>(), 30)
        .await
        .expect("second read must succeed");

    assert_eq!(
        second.snapshot.id, first.snapshot.id,
        "re-running updates today's snapshot in place"
    );

    let (rows,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM library_snapshots")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 1, "one snapshot row for today, not one per call");
}

#[tokio::test]
async fn test_dashboard_snapshot_empty_library_defaults_and_single_connection_pool() {
    let pool = setup_test_db().await;

    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
    });

    let payload = get_dashboard_snapshot(app.state::<AppState>(), 30)
        .await
        .expect("empty library get_dashboard_snapshot must succeed without deadlock");

    assert_eq!(payload.stats.total_tracks, 0);
    assert_eq!(payload.snapshot.total_tracks, 0);
    assert_eq!(payload.snapshot.tracks_lossless, 0);
    assert_eq!(payload.snapshot.tracks_hires, 0);
    assert_eq!(payload.snapshot.tracks_with_lyrics, 0);
    assert_eq!(payload.metadata.total_tracks, 0);
    assert!(
        payload.metadata.average_completeness.abs() < 1e-9,
        "empty library average_completeness must be 0.0, got {}",
        payload.metadata.average_completeness
    );
    assert_eq!(payload.snapshots.len(), 1);
    assert_eq!(payload.snapshots[0].id, payload.snapshot.id);
}

#[tokio::test]
async fn test_dashboard_snapshot_counts_album_only_artists_equally() {
    let pool = setup_test_db().await;
    seed_library(&pool).await;

    let alb_extra: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Album Extra') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let album_only_artist: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Album Only Artist') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(alb_extra)
        .bind(album_only_artist)
        .execute(&pool)
        .await
        .unwrap();

    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
    });

    let payload = get_dashboard_snapshot(app.state::<AppState>(), 30)
        .await
        .expect("get_dashboard_snapshot must succeed");
    let standalone = syncify_tauri_lib::commands::dashboard::read_unified_library_counts(&pool)
        .await
        .expect("read_unified_library_counts must succeed");

    // 2 track artists + 1 favorite artist + 1 album-only artist = 4 (orphan excluded).
    assert_eq!(payload.snapshot.total_artists, 4);
    assert_eq!(standalone.snap_total_artists, 4);
    assert_eq!(payload.stats.total_artists, 5);
}

#[tokio::test]
async fn test_dashboard_snapshot_query_plan_has_no_union_temp_btree_and_single_tracks_scan() {
    let pool = setup_test_db().await;

    let counts_sql = syncify_tauri_lib::commands::dashboard::unified_library_counts_snapshot_sql();
    let counts_plan: Vec<(i64, i64, i64, String)> =
        sqlx::query_as(&format!("EXPLAIN QUERY PLAN {counts_sql}"))
            .fetch_all(&pool)
            .await
            .expect("EXPLAIN QUERY PLAN on snapshot counts must succeed");
    let counts_details: Vec<&str> = counts_plan.iter().map(|(_, _, _, d)| d.as_str()).collect();

    assert!(
        !counts_details
            .iter()
            .any(|d| d.contains("UNION USING TEMP B-TREE") || d.contains("TEMP B-TREE")),
        "snapshot counts query must not build a UNION/TEMP B-TREE, got plan: {counts_details:?}"
    );

    let counts_full_tracks_scans = counts_details
        .iter()
        .filter(|d| {
            **d == "SCAN tracks"
                || (d.starts_with("SCAN tracks ") && !d.contains("USING COVERING INDEX"))
        })
        .count();
    assert_eq!(
        counts_full_tracks_scans, 0,
        "snapshot counts query must not perform full-table SCAN tracks passes, got plan: {counts_details:?}"
    );

    let score = syncify_tauri_lib::services::metadata_score::joined_score_sql(&pool).await;
    let metadata_sql =
        syncify_tauri_lib::commands::metadata::metadata_stats_with_audio_quality_sql(&score);
    let metadata_plan: Vec<(i64, i64, i64, String)> =
        sqlx::query_as(&format!("EXPLAIN QUERY PLAN {metadata_sql}"))
            .fetch_all(&pool)
            .await
            .expect("EXPLAIN QUERY PLAN on metadata_stats_with_audio_quality must succeed");
    let metadata_details: Vec<&str> = metadata_plan
        .iter()
        .map(|(_, _, _, d)| d.as_str())
        .collect();

    let metadata_tracks_scans = metadata_details
        .iter()
        .filter(|d| {
            **d == "SCAN t"
                || **d == "SCAN tracks"
                || ((d.starts_with("SCAN t ") || d.starts_with("SCAN tracks "))
                    && !d.contains("USING COVERING INDEX"))
        })
        .count();
    assert_eq!(
        metadata_tracks_scans, 1,
        "metadata_stats_with_audio_quality must perform exactly 1 full-table tracks scan, got plan: {metadata_details:?}"
    );
    assert!(
        !metadata_details
            .iter()
            .any(|d| d.contains("TEMP B-TREE")),
        "metadata_stats_with_audio_quality must not regress to a temp B-tree CTE, got plan: {metadata_details:?}"
    );
}

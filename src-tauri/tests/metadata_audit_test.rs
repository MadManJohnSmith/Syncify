//! Auditoría de Metadata (WP-14).
//! - PL-01: la migración 0160 repara pistas guardadas con el rol 'main', que
//!   el resto de la app no lee.
//! - PL-13: los filtros de huecos se evalúan sobre toda la biblioteca.

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library_query::{
    query_library, LibraryQuery, MetadataIssueFilter,
};
use syncify_tauri_lib::commands::{
    apply_musicbrainz_match, get_library, get_tracks_needing_metadata, update_track_metadata,
    UpdateTrackMetadata,
};
use tauri::Manager;

async fn seed() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Ana'), (2, 'Bea')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO albums (id, title) VALUES (1, 'First')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, isrc, genre, release_year) VALUES \
         (1, 'Has all', 1, 'ISRC1', 'Rock', 2001), \
         (2, 'No isrc', 1, NULL, 'Rock', 2002), \
         (3, 'No genre', 1, 'ISRC3', NULL, 2003)",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

#[tokio::test]
async fn la_migracion_0160_pasa_main_a_primary_sin_duplicar() {
    let pool = seed().await;
    // Pista 1: solo 'main' (debe pasar a 'primary'). Pista 2: 'primary' y un
    // 'main' sobrante del mismo artista (debe desaparecer).
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES \
         (1, 1, 'main'), (2, 2, 'primary'), (2, 1, 'main')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let sql = include_str!("../migrations/0160_track_artists_main_to_primary.sql");
    sqlx::raw_sql(sql).execute(&pool).await.unwrap();

    let rows: Vec<(i64, i64, String)> = sqlx::query_as(
        "SELECT track_id, artist_id, role FROM track_artists ORDER BY track_id, artist_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![(1, 1, "primary".to_string()), (2, 2, "primary".to_string())]
    );
}

#[tokio::test]
async fn los_filtros_de_huecos_miran_toda_la_biblioteca() {
    let pool = seed().await;
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES \
         (1, 1, 'primary'), (2, 1, 'primary'), (3, 2, 'primary')",
    )
    .execute(&pool)
    .await
    .unwrap();
    // Pertenencia viva: sin ella la pista no sale en la biblioteca.
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES (1, 1, 'A1', 'a1@x')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, is_liked) VALUES (1, 1, 1), (1, 2, 1), (1, 3, 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let ids = |result: &syncify_tauri_lib::commands::library_query::LibraryQueryResult| {
        let mut ids: Vec<i64> = result.tracks.iter().map(|t| t.id).collect();
        ids.sort();
        ids
    };
    let all = query_library(&pool, LibraryQuery::default()).await.unwrap();
    assert_eq!(ids(&all), vec![1, 2, 3], "sin filtro");
    let missing_isrc = query_library(
        &pool,
        LibraryQuery {
            metadata_issues: vec![MetadataIssueFilter::MissingIsrc],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&missing_isrc), vec![2]);

    let either = query_library(
        &pool,
        LibraryQuery {
            metadata_issues: vec![
                MetadataIssueFilter::MissingIsrc,
                MetadataIssueFilter::MissingGenre,
            ],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(ids(&either), vec![2, 3]);
}

async fn app_con(pool: SqlitePool) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    app.manage(syncify_tauri_lib::AppState {
        db: pool,
        worker_state: syncify_tauri_lib::worker::DownloadWorkerState::new(2),
        enrichment_state: syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState::new(),
        concurrency_manager: std::sync::Arc::new(
            syncify_tauri_lib::services::ConcurrencyManager::new(),
        ),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app
}

/// PL-07: la lista por defecto trae el MBID y un lote no pisa el que ya hay.
#[tokio::test]
async fn pl07_la_lista_trae_el_mbid_y_el_lote_solo_rellena_huecos() {
    let pool = seed().await;
    sqlx::query("UPDATE tracks SET musicbrainz_id = 'propio', record_label = 'Sello' WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tracks SET musicbrainz_id = 'NOT_FOUND' WHERE id = 2")
        .execute(&pool)
        .await
        .unwrap();
    let app = app_con(pool.clone()).await;

    let page = get_library(app.state(), Some(0), Some(50)).await.unwrap();
    let first = page.tracks.iter().find(|t| t.id == 1).unwrap();
    assert_eq!(first.musicbrainz_id.as_deref(), Some("propio"));
    assert_eq!(first.record_label.as_deref(), Some("Sello"));

    for (id, applied) in [(1, false), (2, true), (3, true)] {
        let changed = apply_musicbrainz_match(app.state(), id, "lote".to_string(), Some(true))
            .await
            .unwrap();
        assert_eq!(changed, applied, "pista {id}");
    }
    let ids: Vec<String> = sqlx::query_scalar("SELECT musicbrainz_id FROM tracks ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(ids, vec!["propio", "lote", "lote"]);

    // La elección a mano en el modal de coincidencias sí sustituye.
    assert!(
        apply_musicbrainz_match(app.state(), 1, "a-mano".to_string(), None)
            .await
            .unwrap()
    );
}

/// PL-49: el título visible que solo copiaba al canónico lo sigue; el
/// desambiguado se conserva.
#[tokio::test]
async fn pl49_el_titulo_visible_sigue_al_canonico_salvo_si_esta_desambiguado() {
    let pool = seed().await;
    sqlx::query(
        "UPDATE tracks SET display_title = CASE id WHEN 1 THEN title ELSE 'No isrc (Live)' END \
         WHERE id IN (1, 2)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let app = app_con(pool.clone()).await;
    for id in [1, 2] {
        let edit: UpdateTrackMetadata =
            serde_json::from_value(serde_json::json!({ "title": "Nuevo" })).unwrap();
        update_track_metadata(app.state(), id, edit).await.unwrap();
    }
    let titles: Vec<(String, String)> =
        sqlx::query_as("SELECT title, display_title FROM tracks WHERE id IN (1, 2) ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        titles,
        vec![
            ("Nuevo".to_string(), "Nuevo".to_string()),
            ("Nuevo".to_string(), "No isrc (Live)".to_string()),
        ]
    );
}

/// PL-14: «Missing metadata» da una fila por pista aunque tenga varias fuentes.
#[tokio::test]
async fn pl14_missing_metadata_no_repite_la_pista_por_cada_fuente() {
    let pool = seed().await;
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES \
         (1, 1, 'a'), (1, 2, 'b')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let app = app_con(pool).await;
    let rows = get_tracks_needing_metadata(app.state(), 100).await.unwrap();
    let mut ids: Vec<i64> = rows.iter().map(|t| t.id).collect();
    ids.sort();
    assert_eq!(ids, vec![1, 2, 3]);
}

/// La lista «Missing metadata» trae la misma fila que la biblioteca: «Guardar»
/// la escribe en el archivo, así que no puede faltar el artista del álbum.
#[tokio::test]
async fn missing_metadata_trae_la_fila_completa() {
    let pool = seed().await;
    let audio = tempfile::NamedTempFile::new().unwrap();
    let path = audio.path().to_string_lossy().into_owned();
    for sql in [
        "INSERT INTO artists (id, name) VALUES (3, 'Various Artists')",
        "INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (1, 3, 1)",
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (1, 1, 'primary'), (1, 2, 'composer')",
        "INSERT INTO track_credits (track_id, artist_id, role) VALUES (1, 2, 'composer')",
        "UPDATE albums SET upc = 'UPC1', musicbrainz_id = 'mb-release' WHERE id = 1",
        "UPDATE tracks SET record_label = 'Sello', subgenre = 'Sub', display_title = 'Has all (Live)' WHERE id = 1",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path, file_format, file_size_bytes, bit_depth, sample_rate) \
         VALUES (1, ?, 'FLAC', 4096, 24, 96000)",
    )
    .bind(&path)
    .execute(&pool)
    .await
    .unwrap();
    let app = app_con(pool).await;

    let rows = get_tracks_needing_metadata(app.state(), 100).await.unwrap();
    let row = rows.iter().find(|t| t.id == 1).unwrap();
    assert_eq!(row.artist_name.as_deref(), Some("Ana"));
    assert_eq!(row.album_artist_name.as_deref(), Some("Various Artists"));
    assert_eq!(row.record_label.as_deref(), Some("Sello"));
    assert_eq!(row.subgenre.as_deref(), Some("Sub"));
    assert_eq!(row.composer.as_deref(), Some("Bea"));
    assert_eq!(row.album_upc.as_deref(), Some("UPC1"));
    assert_eq!(row.album_musicbrainz_id.as_deref(), Some("mb-release"));
    assert_eq!(row.title, "Has all");
    assert_eq!(row.display_title.as_deref(), Some("Has all (Live)"));
    assert_eq!(row.file_path.as_deref(), Some(path.as_str()));
    assert_eq!(row.download_status.as_deref(), Some("downloaded"));
    assert_eq!(row.file_format.as_deref(), Some("FLAC"));
    assert_eq!(
        (
            row.file_size_bytes,
            row.file_bit_depth,
            row.file_sample_rate
        ),
        (Some(4096), Some(24), Some(96000))
    );
}

/// Un download cuyo fichero ya no está no sale como descargado.
#[tokio::test]
async fn missing_metadata_marca_como_no_descargado_el_fichero_borrado() {
    let pool = seed().await;
    let dir = tempfile::tempdir().unwrap();
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (1, ?)")
        .bind(dir.path().join("gone.flac").to_string_lossy().into_owned())
        .execute(&pool)
        .await
        .unwrap();
    let app = app_con(pool).await;

    let rows = get_tracks_needing_metadata(app.state(), 100).await.unwrap();
    let row = rows.iter().find(|t| t.id == 1).unwrap();
    assert_eq!(row.download_status.as_deref(), Some("not_downloaded"));
}

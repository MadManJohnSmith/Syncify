//! 107b (#447) — contrato IPC de la vista de duplicados.
//!
//! Fija el borde entre `services::track_duplicates` (#446, vistas de 0131) y
//! la UI:
//! - grupos con motivos, pistas, fuentes, cuentas y calidad;
//! - diff campo a campo de dos pistas del MISMO clúster (ISRC canónico, así
//!   que dos formas del mismo código no cuentan como cambio);
//! - fusión manual y registro de lo movido;
//! - deshacer todo o nada: con cambios posteriores no restaura nada;
//! - el filtro `duplicates` de `query_library` y el contador del chip leen
//!   los mismos clústeres que la vista.
//!
//! Todo corre sobre SQLite `:memory:` recién migrado, sin red y sin tocar
//! datos personales.

use std::sync::Arc;

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library_query::{
    query_library, query_library_counts, DuplicatesFilter, LibraryQuery,
};
use syncify_tauri_lib::commands::track_duplicates::{
    get_duplicate_clusters, get_duplicate_diff, get_track_duplicate_clusters,
    get_track_duplicate_diff, get_track_merge_undo_blockers, get_track_merges,
    merge_track_duplicates, undo_track_merge,
};
use syncify_tauri_lib::services::ConcurrencyManager;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;

async fn migrated_pool() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    pool
}

fn app_state(pool: SqlitePool) -> AppState {
    AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    }
}

async fn service_id(pool: &SqlitePool, name: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("servicio sembrado por migraciones")
}

/// Clúster de tres pistas: A y B comparten ISRC en formas distintas
/// (`US-ABC-12-34567` / `usabc1234567`) y C comparte huella con B (cierre
/// transitivo). D comparte SOLO título y artista: no puede agrupar.
struct Fixture {
    pool: SqlitePool,
    a: i64,
    b: i64,
    c: i64,
    d: i64,
    a_entry: i64,
    a_source: i64,
    a_playlist_track: i64,
}

async fn seed() -> Fixture {
    let pool = migrated_pool().await;
    let spotify = service_id(&pool, "spotify").await;
    let qobuz = service_id(&pool, "qobuz").await;
    let tidal = service_id(&pool, "tidal").await;

    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES \
         (1, ?, 'Cuenta A', 'a@test.invalid'), (2, ?, 'Cuenta B', 'b@test.invalid')",
    )
    .bind(spotify)
    .bind(qobuz)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Same Artist'), (2, 'Other Artist')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO albums (id, title) VALUES (1, 'Same Album'), (2, 'Other Album')")
        .execute(&pool)
        .await
        .unwrap();

    let a: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, track_number, disc_number, isrc,
                             audio_quality, genre, release_year)
         VALUES ('Song (Deluxe)', 1, 200000, 1, 1, 'US-ABC-12-34567', 'lossless', 'Rock', 2020)
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let b: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, track_number, disc_number, isrc,
                             acoustid_fingerprint, audio_quality, genre, release_year)
         VALUES ('Song', 2, 201000, 2, 1, 'usabc1234567', 'fp-123', 'lossy', 'Pop', 2021)
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let c: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, acoustid_fingerprint, audio_quality)
         VALUES ('Song (fingerprinted)', 1, 200000, '  fp-123  ', 'lossless')
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let d: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms)
         VALUES ('Song', 1, 200000)
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES \
         (?, 1, 'primary'), (?, 2, 'primary'), (?, 1, 'primary'), (?, 1, 'primary')",
    )
    .bind(a)
    .bind(b)
    .bind(c)
    .bind(d)
    .execute(&pool)
    .await
    .unwrap();

    // Fuentes distintas: al fusionar A en B, la de A se mueve (no choca con
    // la unicidad (track_id, service_id)).
    let a_source: i64 = sqlx::query_scalar(
        "INSERT INTO track_sources
             (track_id, service_id, service_track_id, format, bit_depth, sample_rate,
              quality_score, available, availability_status)
         VALUES (?, ?, 'sp-a', 'FLAC', 24, 96000, 100, 1, 'available')
         RETURNING id",
    )
    .bind(a)
    .bind(spotify)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources
             (track_id, service_id, service_track_id, format, bitrate, quality_score,
              available, availability_status)
         VALUES (?, ?, 'qo-b', 'AAC', 320, 60, 1, 'available')",
    )
    .bind(b)
    .bind(qobuz)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, quality_score)
         VALUES (?, ?, 'ti-c', 'FLAC', 80)",
    )
    .bind(c)
    .bind(tidal)
    .execute(&pool)
    .await
    .unwrap();

    // Pertenencia viva: las cuatro pistas son visibles en la biblioteca.
    let a_entry: i64 = sqlx::query_scalar(
        "INSERT INTO library_entries (account_id, track_id, added_at, is_liked)
         VALUES (1, ?, '2026-01-01', 1) RETURNING id",
    )
    .bind(a)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at) VALUES \
         (2, ?, '2026-01-02'), (1, ?, '2026-01-03'), (1, ?, '2026-01-04')",
    )
    .bind(b)
    .bind(c)
    .bind(d)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id)
         VALUES (1, ?, 'album', 1)",
    )
    .bind(a)
    .execute(&pool)
    .await
    .unwrap();

    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, name, service_playlist_id)
         VALUES (1, 'Merge fixture', 'fixture-playlist') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let a_playlist_track: i64 = sqlx::query_scalar(
        "INSERT INTO playlist_tracks (playlist_id, track_id, position)
         VALUES (?, ?, 1) RETURNING id",
    )
    .bind(playlist_id)
    .bind(a)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate) VALUES (?, '/tmp/syncify-447-a.flac', 'FLAC', 24, 96000)")
        .bind(a)
        .execute(&pool)
        .await
        .unwrap();

    Fixture {
        pool,
        a,
        b,
        c,
        d,
        a_entry,
        a_source,
        a_playlist_track,
    }
}

#[tokio::test]
async fn grupos_diff_y_fusion_manual_tienen_contrato_ipc() {
    let fixture = seed().await;
    let app = tauri::test::mock_app();
    app.manage(app_state(fixture.pool.clone()));

    // 1. Grupos: un clúster transitivo A-B-C; D (título/artista) no entra.
    let groups = get_track_duplicate_clusters(app.state::<AppState>())
        .await
        .expect("la vista lista grupos");
    assert_eq!(groups.len(), 1, "un solo clúster");
    let group = &groups[0];
    assert_eq!(group.tracks.len(), 3, "A, B y C en el clúster");
    assert!(
        group.reasons.contains(&"isrc".to_string())
            && group.reasons.contains(&"fingerprint".to_string()),
        "motivos reales: {:?}",
        group.reasons
    );
    assert!(
        !group.tracks.iter().any(|track| track.id == fixture.d),
        "mismo título/artista no agrupa"
    );
    let a = group
        .tracks
        .iter()
        .find(|track| track.id == fixture.a)
        .expect("pista A en el grupo");
    assert_eq!(a.sources.len(), 1);
    assert_eq!(a.sources[0].service_name, "spotify");
    assert_eq!(a.sources[0].bit_depth, Some(24));
    assert_eq!(a.accounts.len(), 1);
    assert_eq!(a.accounts[0].display_name.as_deref(), Some("Cuenta A"));
    assert_eq!(a.download_quality.as_deref(), Some("FLAC 24/96"));
    assert_eq!(a.audio_quality.as_deref(), Some("lossless"));

    // La consulta de servicio (costura sin Tauri) devuelve lo mismo.
    let same = get_duplicate_clusters(&fixture.pool).await.unwrap();
    assert_eq!(same.len(), 1);
    assert_eq!(same[0].tracks.len(), 3);

    // 2. Diff campo a campo: ISRC canónico igual; título y fuente difieren.
    let diff = get_track_duplicate_diff(app.state::<AppState>(), fixture.a, fixture.b)
        .await
        .expect("diff de pistas del mismo clúster");
    let field = |name: &str| diff.iter().find(|row| row.field == name).unwrap();
    assert!(
        !field("isrc").differs,
        "dos formas del mismo ISRC no cambian"
    );
    assert!(field("title").differs);
    assert_eq!(
        field("title").source_value.as_deref(),
        Some("Song (Deluxe)")
    );
    assert_eq!(field("title").target_value.as_deref(), Some("Song"));
    assert!(field("sources").differs, "spotify FLAC 24/96 vs qobuz AAC");
    assert!(field("accounts").differs, "Cuenta A vs Cuenta B");
    assert!(diff.iter().any(|row| row.differs));
    assert!(
        get_duplicate_diff(&fixture.pool, fixture.a, fixture.d)
            .await
            .is_err(),
        "pistas que no comparten clave no tienen diff"
    );

    // 3. Fusión manual: se mueve lo que no choca y queda el registro.
    let merge = merge_track_duplicates(app.state::<AppState>(), fixture.a, fixture.b)
        .await
        .expect("fusión manual");
    assert_eq!(merge.source_track_id, fixture.a);
    assert_eq!(merge.target_track_id, fixture.b);
    assert_eq!(merge.status, "applied");
    let moved: Vec<&str> = merge
        .items
        .iter()
        .filter(|item| item.action == "moved")
        .map(|item| item.table_name.as_str())
        .collect();
    assert_eq!(
        moved,
        [
            "track_sources",
            "library_entries",
            "library_memberships",
            "playlist_tracks",
            "downloads"
        ]
    );
    assert!(
        merge
            .items
            .iter()
            .all(|item| !["absorbed", "kept"].contains(&item.action.as_str())),
        "sin conflictos en este fixture"
    );

    // El origen sale de los clústeres; las fuentes se agregaron al destino.
    let after = get_track_duplicate_clusters(app.state::<AppState>())
        .await
        .unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].tracks.len(), 2, "A plegada; quedan B y C");
    let b = after[0]
        .tracks
        .iter()
        .find(|track| track.id == fixture.b)
        .expect("B sigue en el grupo");
    assert_eq!(b.sources.len(), 2, "la fuente de A se movió a B");

    // 4. Registro y deshacer: no hay bloqueos y todo vuelve.
    let merges = get_track_merges(app.state::<AppState>()).await.unwrap();
    assert_eq!(merges.len(), 1);
    assert_eq!(merges[0].id, merge.id);
    let blockers = get_track_merge_undo_blockers(app.state::<AppState>(), merge.id)
        .await
        .unwrap();
    assert!(blockers.is_empty(), "sin cambios posteriores: {blockers:?}");

    let undone = undo_track_merge(app.state::<AppState>(), merge.id)
        .await
        .expect("deshacer restaura");
    assert_eq!(undone.status, "undone");

    let source_back: i64 = sqlx::query_scalar("SELECT track_id FROM track_sources WHERE id = ?")
        .bind(fixture.a_source)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(source_back, fixture.a);
    let entry_back: i64 = sqlx::query_scalar("SELECT track_id FROM library_entries WHERE id = ?")
        .bind(fixture.a_entry)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(entry_back, fixture.a);
    let playlist_back: i64 =
        sqlx::query_scalar("SELECT track_id FROM playlist_tracks WHERE id = ?")
            .bind(fixture.a_playlist_track)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(playlist_back, fixture.a);
    let download_back: i64 =
        sqlx::query_scalar("SELECT track_id FROM downloads WHERE track_id IN (?, ?)")
            .bind(fixture.a)
            .bind(fixture.b)
            .fetch_one(&fixture.pool)
            .await
            .unwrap();
    assert_eq!(download_back, fixture.a);

    let restored = get_track_duplicate_clusters(app.state::<AppState>())
        .await
        .unwrap();
    assert_eq!(restored[0].tracks.len(), 3, "A vuelve al clúster");

    // 5. Los comandos delgados de lectura son los mismos de la costura.
    let via_command = get_track_duplicate_diff(app.state::<AppState>(), fixture.a, fixture.c)
        .await
        .unwrap();
    let via_pool = get_duplicate_diff(&fixture.pool, fixture.a, fixture.c)
        .await
        .unwrap();
    assert_eq!(via_command, via_pool);
}

#[tokio::test]
async fn deshacer_no_fuerza_cambios_posteriores_y_no_restaura_nada() {
    let fixture = seed().await;
    let app = tauri::test::mock_app();
    app.manage(app_state(fixture.pool.clone()));

    let merge = merge_track_duplicates(app.state::<AppState>(), fixture.a, fixture.b)
        .await
        .expect("fusión manual");

    // Un cambio posterior sobre una fila movida es un conflicto: la foto
    // `after_json` ya no coincide. Deshacer debe decirlo y no tocar nada.
    sqlx::query("UPDATE library_entries SET is_liked = 0 WHERE id = ?")
        .bind(fixture.a_entry)
        .execute(&fixture.pool)
        .await
        .unwrap();

    let blockers = get_track_merge_undo_blockers(app.state::<AppState>(), merge.id)
        .await
        .unwrap();
    assert!(
        blockers
            .iter()
            .any(|blocker| blocker.contains("changed after the merge")),
        "bloqueo real: {blockers:?}"
    );

    let error = undo_track_merge(app.state::<AppState>(), merge.id)
        .await
        .expect_err("no fuerza la restauración");
    assert!(error.contains("Conflict"), "error con motivos: {error}");

    let entry_track: i64 = sqlx::query_scalar("SELECT track_id FROM library_entries WHERE id = ?")
        .bind(fixture.a_entry)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(entry_track, fixture.b, "la fila movida sigue en el destino");
    let status: String = sqlx::query_scalar("SELECT status FROM track_merges WHERE id = ?")
        .bind(merge.id)
        .fetch_one(&fixture.pool)
        .await
        .unwrap();
    assert_eq!(status, "applied", "el registro no se marca deshecho");
}

#[tokio::test]
async fn filtro_y_contador_de_duplicados_leen_los_mismos_clusteres() {
    let fixture = seed().await;

    let groups = get_duplicate_clusters(&fixture.pool).await.unwrap();
    let mut members: Vec<i64> = groups
        .iter()
        .flat_map(|group| group.tracks.iter().map(|track| track.id))
        .collect();
    members.sort_unstable();

    let only = query_library(
        &fixture.pool,
        LibraryQuery {
            duplicates: Some(DuplicatesFilter::Only),
            limit: Some(200),
            ..Default::default()
        },
    )
    .await
    .expect("filtro only activo");
    let mut filtered: Vec<i64> = only.tracks.iter().map(|track| track.id).collect();
    filtered.sort_unstable();
    assert_eq!(filtered, members, "mismo conjunto que la vista");
    assert_eq!(only.total, 3);
    assert_eq!(
        query_library_counts(
            &fixture.pool,
            LibraryQuery {
                duplicates: Some(DuplicatesFilter::Only),
                limit: Some(200),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .duplicates,
        3
    );

    let exclude = query_library(
        &fixture.pool,
        LibraryQuery {
            duplicates: Some(DuplicatesFilter::Exclude),
            limit: Some(200),
            ..Default::default()
        },
    )
    .await
    .expect("filtro exclude activo");
    let excluded: Vec<i64> = exclude.tracks.iter().map(|track| track.id).collect();
    assert_eq!(excluded, vec![fixture.d], "solo la pista sin clave fuerte");
    assert_eq!(
        query_library_counts(
            &fixture.pool,
            LibraryQuery {
                duplicates: Some(DuplicatesFilter::Exclude),
                limit: Some(200),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .duplicates,
        3
    );
}

/// C-43: los duplicados exponen `explicit` y lo comparan en el diff campo a campo.
#[tokio::test]
async fn duplicados_exponen_y_comparan_explicit() {
    let fixture = seed().await;
    sqlx::query("UPDATE tracks SET explicit = 1 WHERE id = ?")
        .bind(fixture.a)
        .execute(&fixture.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE tracks SET explicit = 0 WHERE id = ?")
        .bind(fixture.b)
        .execute(&fixture.pool)
        .await
        .unwrap();

    let clusters = get_duplicate_clusters(&fixture.pool).await.unwrap();
    let tracks = &clusters[0].tracks;
    assert!(tracks.iter().find(|t| t.id == fixture.a).unwrap().explicit);
    assert!(!tracks.iter().find(|t| t.id == fixture.b).unwrap().explicit);

    let diff = get_duplicate_diff(&fixture.pool, fixture.a, fixture.b)
        .await
        .unwrap();
    let explicit_row = diff.iter().find(|row| row.field == "explicit").unwrap();
    assert!(explicit_row.differs);
    assert_eq!(explicit_row.source_value.as_deref(), Some("Explicit"));
    assert_eq!(explicit_row.target_value.as_deref(), Some("Clean"));
}

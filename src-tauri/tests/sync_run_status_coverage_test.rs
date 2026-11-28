//! Issue #71 — estado de corrida y cobertura en dos ejes, con historial de 20.
//!
//! Pruebas de agregación y poda con BD `:memory:` sobre el esquema real
//! (migraciones aplicadas). El eje de ejecución (`sync_runs.status`) y el eje
//! de cobertura (`sync_run_collections`) nunca se mezclan (ADR-0006,
//! decisiones 5, 9 y 22): un total ausente queda `unknown` con `percent: null`,
//! la cobertura se agrega por cuenta tomando la última corrida de cada
//! colección, los contadores de una cuenta no ven los de otra, y una corrida
//! cerrada sin errores pero con huecos se lee como parcial.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::sync_run::{
    account_coverage, account_sync_status, list_run_collections, SyncRunCollectionCoverage,
};
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::sync::runs;
use syncify_tauri_lib::sync::source::SyncScope;

async fn setup_test_db() -> SqlitePool {
    let _ = crypto::init_crypto([71u8; 32]);

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");

    pool
}

/// Cuenta de prueba sobre el esquema migrado; devuelve (account_id, service_id).
async fn seed_account(pool: &SqlitePool, display_name: &str) -> (i64, i64) {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .expect("services sembrados por migraciones");

    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, ?, 1) RETURNING id",
    )
    .bind(service_id)
    .bind(display_name)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada");

    (account_id, service_id)
}

async fn insert_run(
    pool: &SqlitePool,
    account_id: i64,
    service_id: i64,
    scope: &str,
    status: &str,
    error_count: i64,
) -> i64 {
    let run_id = runs::insert_running_run(
        pool,
        account_id,
        service_id,
        SyncScope::parse(scope).expect("scope del contrato"),
        "import_only",
    )
    .await
    .expect("corrida insertada");
    runs::finish_run(pool, run_id, status, None, 0, error_count)
        .await
        .expect("corrida cerrada");
    run_id
}

fn by_collection<'a>(
    coverage: &'a [SyncRunCollectionCoverage],
    collection: &str,
) -> &'a SyncRunCollectionCoverage {
    coverage
        .iter()
        .find(|entry| entry.collection == collection)
        .unwrap_or_else(|| panic!("falta la colección {}", collection))
}

#[tokio::test]
async fn coverage_states_never_invent_a_percentage_for_an_unknown_total() {
    let pool = setup_test_db().await;
    let (account_id, service_id) = seed_account(&pool, "Coverage Qobuz").await;
    let run_id = insert_run(&pool, account_id, service_id, "favorites", "completed", 0).await;

    // Sin total publicado: desconocido, no 0 % ni 100 %.
    runs::upsert_run_collection(&pool, run_id, "favorites", None, 0)
        .await
        .unwrap();
    // Total cero: tampoco se puede calcular un porcentaje.
    runs::upsert_run_collection(&pool, run_id, "playlists", Some(0), 0)
        .await
        .unwrap();
    // Cobertura parcial: reportado frente a importado.
    runs::upsert_run_collection(&pool, run_id, "albums", Some(10), 4)
        .await
        .unwrap();
    // Importado >= reportado: cubierto; el porcentaje se acota a 100.
    runs::upsert_run_collection(&pool, run_id, "artists", Some(10), 15)
        .await
        .unwrap();

    let coverage = list_run_collections(&pool, run_id).await.unwrap();
    assert_eq!(
        coverage
            .iter()
            .map(|entry| entry.collection.as_str())
            .collect::<Vec<_>>(),
        vec!["favorites", "playlists", "albums", "artists"],
        "el orden es el del contrato, no el alfabético de la tabla"
    );

    let favorites = by_collection(&coverage, "favorites");
    assert_eq!(favorites.coverage, "unknown");
    assert_eq!(favorites.percent, None);
    assert_eq!(favorites.reported, None);

    let playlists = by_collection(&coverage, "playlists");
    assert_eq!(playlists.coverage, "unknown");
    assert_eq!(playlists.percent, None);

    let albums = by_collection(&coverage, "albums");
    assert_eq!(albums.coverage, "reported");
    assert_eq!(albums.percent, Some(40.0));

    let artists = by_collection(&coverage, "artists");
    assert_eq!(artists.coverage, "imported");
    assert_eq!(artists.percent, Some(100.0));
}

#[tokio::test]
async fn account_coverage_aggregates_the_latest_run_per_collection_and_isolates_accounts() {
    let pool = setup_test_db().await;
    let (account_a, service_id) = seed_account(&pool, "Cuenta A").await;
    let (account_b, _) = seed_account(&pool, "Cuenta B").await;

    // Corrida vieja de A: favoritos a medias y playlists desconocidas.
    let run_old = insert_run(&pool, account_a, service_id, "favorites", "completed", 0).await;
    runs::upsert_run_collection(&pool, run_old, "favorites", Some(10), 5)
        .await
        .unwrap();
    runs::upsert_run_collection(&pool, run_old, "playlists", None, 0)
        .await
        .unwrap();

    // Corrida nueva de A: favoritos completos y álbumes completos. Debe mandar
    // sobre la vieja para favoritos; playlists conserva la última conocida.
    let run_new = insert_run(&pool, account_a, service_id, "favorites", "partial", 1).await;
    runs::upsert_run_collection(&pool, run_new, "favorites", Some(20), 20)
        .await
        .unwrap();
    runs::upsert_run_collection(&pool, run_new, "albums", Some(5), 5)
        .await
        .unwrap();

    // Otra cuenta con un favorito distinto: no puede contaminar a A.
    let run_b = insert_run(&pool, account_b, service_id, "favorites", "completed", 0).await;
    runs::upsert_run_collection(&pool, run_b, "favorites", Some(99), 99)
        .await
        .unwrap();

    let coverage = account_coverage(&pool, account_a, runs::KEEP_RUNS_PER_ACCOUNT)
        .await
        .unwrap();
    assert_eq!(
        coverage
            .iter()
            .map(|entry| entry.collection.as_str())
            .collect::<Vec<_>>(),
        vec!["favorites", "playlists", "albums"]
    );

    let favorites = by_collection(&coverage, "favorites");
    assert_eq!(favorites.reported, Some(20));
    assert_eq!(favorites.imported, 20);
    assert_eq!(favorites.coverage, "imported");
    assert_eq!(favorites.percent, Some(100.0));

    let playlists = by_collection(&coverage, "playlists");
    assert_eq!(playlists.coverage, "unknown");
    assert_eq!(playlists.percent, None);

    let albums = by_collection(&coverage, "albums");
    assert_eq!(albums.percent, Some(100.0));

    // La corrida parcial sigue siendo parcial en el eje de ejecución.
    let history = runs::list_runs(&pool, account_a, runs::KEEP_RUNS_PER_ACCOUNT)
        .await
        .unwrap();
    assert_eq!(history[0].status, "partial");
    assert_eq!(history[0].error_count, 1);

    // B solo ve su propia cobertura.
    let coverage_b = account_coverage(&pool, account_b, runs::KEEP_RUNS_PER_ACCOUNT)
        .await
        .unwrap();
    assert_eq!(coverage_b.len(), 1);
    assert_eq!(by_collection(&coverage_b, "favorites").imported, 99);
}

#[tokio::test]
async fn prune_keeps_the_latest_twenty_runs_per_account() {
    let pool = setup_test_db().await;
    let (account_a, service_id) = seed_account(&pool, "Cuenta con historial").await;
    let (account_b, _) = seed_account(&pool, "Cuenta corta").await;

    let mut ids = Vec::new();
    for index in 0..25 {
        let run_id = insert_run(&pool, account_a, service_id, "favorites", "completed", 0).await;
        runs::upsert_run_collection(&pool, run_id, "favorites", Some(100), index)
            .await
            .unwrap();
        ids.push(run_id);
    }
    for _ in 0..3 {
        insert_run(&pool, account_b, service_id, "favorites", "completed", 0).await;
    }

    // Antes de podar, la cobertura agregada ya se limita a las 20 retenidas.
    let bounded = account_coverage(&pool, account_a, runs::KEEP_RUNS_PER_ACCOUNT)
        .await
        .unwrap();
    assert_eq!(
        by_collection(&bounded, "favorites").imported,
        24,
        "solo cuenta la corrida más reciente dentro de la ventana de 20"
    );

    let removed = runs::prune_runs(&pool, account_a, runs::KEEP_RUNS_PER_ACCOUNT)
        .await
        .unwrap();
    assert_eq!(removed, 5);

    let kept = runs::list_runs(&pool, account_a, 50).await.unwrap();
    assert_eq!(kept.len(), 20);
    assert_eq!(kept.first().unwrap().id, *ids.last().unwrap());
    assert_eq!(kept.last().unwrap().id, ids[5]);

    // La poda de una cuenta no toca el historial de otra.
    let other = runs::list_runs(&pool, account_b, 50).await.unwrap();
    assert_eq!(other.len(), 3);
}

/// Criterio del issue #71: «una corrida sin errores con huecos se muestra
/// parcial, no completada». El job persiste `completed` cuando no registró
/// errores; la lectura corrige el estado con la evidencia de cobertura sin
/// reescribir la fila (ADR-0006, decisión 5).
#[tokio::test]
async fn a_completed_run_with_coverage_gaps_reads_as_partial() {
    let pool = setup_test_db().await;
    let (account_id, service_id) = seed_account(&pool, "Cuenta con huecos").await;

    // Reportado 10, visto 6, sin errores registrados: hueco silencioso.
    let gapped = insert_run(&pool, account_id, service_id, "favorites", "completed", 0).await;
    runs::upsert_run_collection(&pool, gapped, "favorites", Some(10), 6)
        .await
        .unwrap();

    // Corrida posterior completa: describe la cuenta y sigue completada.
    let complete = insert_run(&pool, account_id, service_id, "favorites", "completed", 0).await;
    runs::upsert_run_collection(&pool, complete, "favorites", Some(10), 10)
        .await
        .unwrap();

    // Total desconocido: no hay hueco demostrable, no se degrada el estado.
    let unknown = insert_run(&pool, account_id, service_id, "favorites", "completed", 0).await;
    runs::upsert_run_collection(&pool, unknown, "favorites", None, 0)
        .await
        .unwrap();

    let status = account_sync_status(&pool, account_id).await.unwrap();
    assert_eq!(status.history.len(), 3);
    assert_eq!(
        status.run_state.as_deref(),
        Some("completed"),
        "la corrida más reciente describe el eje de ejecución"
    );
    assert_eq!(status.history[0].effective_state, "completed");
    assert_eq!(status.history[1].effective_state, "completed");
    assert_eq!(status.history[2].effective_state, "partial");
    assert_eq!(
        status.history[2].run.status, "completed",
        "la fila persistida no se reescribe: el estado guardado sigue visible"
    );

    // El eje de cobertura toma la última corrida de la colección: total
    // desconocido, nunca el 100 % inventado de un total ausente.
    let favorites = by_collection(&status.collections, "favorites");
    assert_eq!(favorites.coverage, "unknown");
    assert_eq!(favorites.percent, None);
}

#[tokio::test]
async fn account_sync_status_rejects_an_unknown_account() {
    let pool = setup_test_db().await;

    let error = account_sync_status(&pool, 9_999).await.unwrap_err();
    assert!(
        error.starts_with("AccountNotFound"),
        "error inesperado: {}",
        error
    );
}

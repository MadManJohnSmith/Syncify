//! Fixture de 30.000 pistas para la caracterización de #450 (split de #127).
//!
//! El fixture siembra el catálogo Qobuz y encola por lotes explícitos de
//! [`ENQUEUE_BATCH_SIZE`], midiendo cada lote. El presupuesto total está
//! declarado aquí ([`TOTAL_ENQUEUE_BUDGET`]) y lo consume el test de carga:
//! no es una cifra escondida en una aserción.
//!
//! No duplica la prueba de carga de #82: aquella mide el motor de
//! sincronización (30.000 pistas / 192.000 pertenencias). Esta mide el
//! encolado de descargas, que es la entrada de `worker` y de los jobs.
//!
//! Todo corre sobre `sqlite::memory:` migrada, sin red y sin tocar datos
//! personales.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use std::time::{Duration, Instant};
use syncify_tauri_lib::download::jobs::{self, DownloadJobFilter, DownloadJobRequest};

/// Pistas del fixture (la escala de la biblioteca real).
pub const TRACKS: i64 = 30_000;

/// Tamaño de lote del encolado: el mismo que usa producción en
/// `download::jobs`.
pub const ENQUEUE_BATCH_SIZE: usize = jobs::ENQUEUE_BATCH_SIZE;

/// Presupuesto declarado para encolar las 30.000 pistas en lotes, medido en
/// caliente en el runner de CI más lento. La prueba informa siempre el tiempo
/// observado y el lote más lento, para que un fallo diga dónde mirar.
pub const TOTAL_ENQUEUE_BUDGET: Duration = Duration::from_secs(30);

/// BD en memoria con todas las migraciones del árbol, como la convención de
/// `db.rs`: una sola conexión para que el fixture y el worker compartan vista.
pub async fn migrated_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory pool");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("fresh migrations");
    pool
}

/// Siembra `count` pistas deterministas (`1..=count`) con su fuente Qobuz y
/// devuelve los ids. Las fuentes se escriben en una sola sentencia porque el
/// criterio de lotes aplica al encolado, no al catálogo.
pub async fn seed_qobuz_catalog(pool: &SqlitePool, count: i64) -> Vec<i64> {
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1) \
         INSERT INTO tracks (id, title, duration_ms, isrc) \
         SELECT i, 'Scale ' || i, 180000, printf('QZSCALE%07d', i) FROM n",
    )
    .bind(count)
    .execute(pool)
    .await
    .expect("tracks fixture");

    sqlx::query(
        "INSERT INTO track_sources \
         (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available) \
         SELECT t.id, (SELECT id FROM services WHERE name = 'qobuz'), CAST(t.id AS TEXT), \
                'FLAC', 16, 44100, 100, 1 \
         FROM tracks t",
    )
    .execute(pool)
    .await
    .expect("track_sources fixture");

    (1..=count).collect()
}

/// Crea el job de selección que agrupa el encolado, con el filtro real.
pub async fn create_selection_job(pool: &SqlitePool, ids: &[i64], label: &str) -> i64 {
    let request = DownloadJobRequest {
        kind: "selection".to_string(),
        label: Some(label.to_string()),
        filter: DownloadJobFilter {
            track_ids: Some(ids.to_vec()),
            ..Default::default()
        },
        ..Default::default()
    };
    jobs::create_job(pool, &request)
        .await
        .expect("create selection job")
}

/// Cierra el encolado del job: los contadores que `run_job` escribiría.
pub async fn finish_job_enqueue(pool: &SqlitePool, job_id: i64, requested: i64) {
    sqlx::query(
        "UPDATE download_jobs SET requested_count = ?, estimated_count = ?, updated_at = CURRENT_TIMESTAMP \
         WHERE id = ?",
    )
    .bind(requested)
    .bind(requested)
    .bind(job_id)
    .execute(pool)
    .await
    .expect("job counters fixture");
}

/// Tiempo de un lote del fixture.
#[derive(Debug, Clone)]
pub struct BatchTiming {
    pub index: usize,
    pub rows: usize,
    pub enqueued: i64,
    pub elapsed: Duration,
}

/// Resultado del encolado por lotes: lo que la prueba usa para el veredicto.
#[derive(Debug, Clone)]
pub struct EnqueueBatchReport {
    pub batches: Vec<BatchTiming>,
    pub enqueued: i64,
}

impl EnqueueBatchReport {
    pub fn total_elapsed(&self) -> Duration {
        self.batches.iter().map(|b| b.elapsed).sum()
    }

    pub fn slowest_batch(&self) -> Option<&BatchTiming> {
        self.batches.iter().max_by_key(|b| b.elapsed)
    }
}

/// Encola `ids` en lotes de [`ENQUEUE_BATCH_SIZE`] con `jobs::enqueue_candidates`
/// (la misma función que `run_job`). Mide cada lote; el presupuesto lo aplica
/// el llamador con [`TOTAL_ENQUEUE_BUDGET`].
pub async fn enqueue_in_batches(pool: &SqlitePool, job_id: i64, ids: &[i64]) -> EnqueueBatchReport {
    let mut batches = Vec::with_capacity(ids.len().div_ceil(ENQUEUE_BATCH_SIZE));
    let mut enqueued = 0_i64;

    for (index, chunk) in ids.chunks(ENQUEUE_BATCH_SIZE).enumerate() {
        let started = Instant::now();
        let outcome = jobs::enqueue_candidates(pool, job_id, chunk, 50, None, true)
            .await
            .expect("batch enqueue");
        let elapsed = started.elapsed();
        enqueued += outcome.enqueued;
        batches.push(BatchTiming {
            index,
            rows: chunk.len(),
            enqueued: outcome.enqueued,
            elapsed,
        });
    }

    EnqueueBatchReport { batches, enqueued }
}

/// Veredicto de presupuesto: falla con el tiempo observado y el lote más lento.
pub fn assert_within_budget(report: &EnqueueBatchReport) {
    let total = report.total_elapsed();
    let slowest = report
        .slowest_batch()
        .map(|batch| {
            format!(
                "{} filas en lote #{} ({:?})",
                batch.rows, batch.index, batch.elapsed
            )
        })
        .unwrap_or_else(|| "sin lotes".to_string());
    eprintln!(
        "[fixture 30k] {} lotes, {} filas, {:?} total, presupuesto {:?}; lote más lento: {}",
        report.batches.len(),
        report.enqueued,
        total,
        TOTAL_ENQUEUE_BUDGET,
        slowest
    );
    assert!(
        total <= TOTAL_ENQUEUE_BUDGET,
        "encolar 30k en {} lotes tardó {:?}, presupuesto {:?}; lote más lento: {}",
        report.batches.len(),
        total,
        TOTAL_ENQUEUE_BUDGET,
        slowest
    );
}

//! Banco local de carga de la cola de reproducción (#461, parte de #149).
//!
//! Carga N entradas por la MISMA vía que la UI: una llamada a
//! `playback_queue_enqueue`/`perform_enqueue` con la lista completa de
//! `track_id`, sobre una BD SQLite en fichero con los pragmas de producción.
//! Después lee la instantánea completa (`perform_get_playback_queue`), que es
//! lo que la restauración al arrancar pide de una vez. Por último invierte el
//! orden de las N entradas con `perform_reorder_queue` (el contrato que usan
//! un arrastre o el shuffle) y vuelve a leer la instantánea para comprobar el
//! orden.
//!
//! No forma parte de la suite normal: el guardia reducido vive en
//! `tests/player_queue_load_guard_test.rs`. Este binario es la herramienta
//! local para reproducir la evidencia de `docs/historico/`.
//!
//! Uso:
//!
//! ```text
//! tools/bench-queue-30k.sh            # 30 000 entradas (por defecto)
//! SYNCIFY_QUEUE_BENCH_ENTRIES=5000 tools/bench-queue-30k.sh
//! ```
//!
//! La memoria se lee de `/proc/self/status` (Linux); en otros sistemas se
//! informa `n/d` y solo se miden tiempos y tamaño de la BD.

use std::path::Path;
use std::time::{Duration, Instant};

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Pool, Sqlite};
use syncify_tauri_lib::commands::playback_queue::{
    perform_enqueue, perform_get_playback_queue, perform_reorder_queue,
};

const MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

const DEFAULT_ENTRIES: usize = 30_000;
/// Presupuesto por defecto del banco (no del guardia): 30k en menos de 5 s.
const DEFAULT_MAX_TOTAL_MS: u64 = 5_000;
/// Cotas de memoria del banco: el delta de RSS al cargar y el pico del proceso.
const MAX_RSS_DELTA_MIB: u64 = 64;
const MAX_PEAK_RSS_MIB: u64 = 256;

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.trim().parse().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.trim().parse().ok())
        .unwrap_or(default)
}

fn read_vm_kib(field: &str) -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| {
        let rest = line.strip_prefix(field)?;
        rest.split_whitespace().next()?.parse().ok()
    })
}

/// RSS residente actual del proceso, en KiB.
fn rss_kib() -> Option<u64> {
    read_vm_kib("VmRSS:")
}

/// Pico de RSS residente desde el arranque del proceso, en KiB.
fn peak_rss_kib() -> Option<u64> {
    read_vm_kib("VmHWM:")
}

fn mib(kib: Option<u64>) -> String {
    kib.map_or_else(
        || "n/d".to_string(),
        |value| format!("{:.1}", value as f64 / 1024.0),
    )
}

fn jsonish_bool(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

async fn open_pool(path: &Path) -> Pool<Sqlite> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(30));
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap_or_else(|error| panic!("no se pudo abrir {}: {error}", path.display()));
    MIGRATOR
        .run(&pool)
        .await
        .unwrap_or_else(|error| panic!("migraciones sobre {}: {error}", path.display()));
    pool
}

/// Siembra la biblioteca de prueba (los tracks deben existir por la FK).
async fn seed_tracks(pool: &Pool<Sqlite>, count: usize) -> Vec<i64> {
    let mut tx = pool.begin().await.expect("transacción de siembra");
    let mut ids = Vec::with_capacity(count);
    for index in 0..count {
        let id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(format!("Queue bench track {index:05}"))
            .fetch_one(&mut *tx)
            .await
            .expect("track de prueba");
        ids.push(id);
    }
    tx.commit().await.expect("commit de siembra");
    ids
}

fn validate_snapshot(
    pending_len: usize,
    positions: impl Iterator<Item = i64>,
    expected: usize,
) -> bool {
    pending_len == expected && positions.eq(0..expected as i64)
}

#[tokio::main]
async fn main() {
    let entries = env_usize("SYNCIFY_QUEUE_BENCH_ENTRIES", DEFAULT_ENTRIES);
    let max_total_ms = env_u64("SYNCIFY_QUEUE_BENCH_MAX_MS", DEFAULT_MAX_TOTAL_MS);

    let dir = tempfile::tempdir().expect("directorio desechable del banco");
    let db_path = dir.path().join("queue-bench.db");
    let pool = open_pool(&db_path).await;

    let seed_started = Instant::now();
    let track_ids = seed_tracks(&pool, entries).await;
    let seed_ms = seed_started.elapsed().as_secs_f64() * 1_000.0;

    let rss_before = rss_kib();
    let peak_before = peak_rss_kib();

    let enqueue_started = Instant::now();
    let entry_ids = perform_enqueue(&pool, &track_ids, false)
        .await
        .expect("encolar por la vía del backend");
    let enqueue_ms = enqueue_started.elapsed().as_secs_f64() * 1_000.0;

    let rss_after_enqueue = rss_kib();
    let peak_after_enqueue = peak_rss_kib();

    let snapshot_started = Instant::now();
    let snapshot = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea completa de la cola");
    let snapshot_ms = snapshot_started.elapsed().as_secs_f64() * 1_000.0;
    let peak_after_load = peak_rss_kib();

    // Reordenar los 30k (orden inverso al de encolado): la UI envía la lista
    // completa de entry_id, el mismo contrato que un arrastre o un shuffle.
    let reordered_ids: Vec<String> = entry_ids.iter().rev().cloned().collect();
    let reorder_started = Instant::now();
    perform_reorder_queue(&pool, &reordered_ids)
        .await
        .expect("reordenar los 30k por la vía del backend");
    let reorder_ms = reorder_started.elapsed().as_secs_f64() * 1_000.0;

    let snapshot_reordered_started = Instant::now();
    let snapshot_reordered = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea tras reordenar");
    let snapshot_reordered_ms = snapshot_reordered_started.elapsed().as_secs_f64() * 1_000.0;

    let rss_after_reorder = rss_kib();
    let peak_after_snapshot = peak_rss_kib();
    let db_bytes = std::fs::metadata(&db_path).map_or(0, |meta| meta.len());

    let positions = snapshot.pending.iter().map(|entry| entry.position);
    let valid = validate_snapshot(snapshot.pending.len(), positions, entries)
        && entry_ids.len() == entries
        && snapshot.pending.iter().all(|entry| entry.kind == "pending");
    let reorder_valid = snapshot_reordered.pending.len() == entries
        && snapshot_reordered
            .pending
            .iter()
            .map(|entry| entry.entry_id.as_str())
            .eq(reordered_ids.iter().map(String::as_str))
        && snapshot_reordered
            .pending
            .iter()
            .enumerate()
            .all(|(index, entry)| entry.position == index as i64);
    let total_ms = enqueue_ms + snapshot_ms;
    let rss_delta_kib = match (rss_before, rss_after_enqueue) {
        (Some(before), Some(after)) => Some(after.saturating_sub(before)),
        _ => None,
    };

    println!("entradas={entries}");
    println!("siembra_ms={seed_ms:.1}");
    println!("encolar_ms={enqueue_ms:.1}");
    println!("instantanea_ms={snapshot_ms:.1}");
    println!("reordenar_ms={reorder_ms:.1}");
    println!("instantanea_tras_reordenar_ms={snapshot_reordered_ms:.1}");
    println!("total_ms={total_ms:.1}");
    println!("presupuesto_ms={max_total_ms}");
    println!("rss_antes_mib={}", mib(rss_before));
    println!("rss_tras_encolar_mib={}", mib(rss_after_enqueue));
    println!("rss_tras_reordenar_mib={}", mib(rss_after_reorder));
    println!(
        "rss_delta_kib={}",
        rss_delta_kib.map_or_else(|| "n/d".to_string(), |value| value.to_string())
    );
    println!("rss_delta_mib={}", mib(rss_delta_kib));
    println!("max_rss_delta_mib={MAX_RSS_DELTA_MIB}");
    println!("max_rss_pico_mib={MAX_PEAK_RSS_MIB}");
    println!("rss_pico_antes_mib={}", mib(peak_before));
    println!("rss_pico_tras_encolar_mib={}", mib(peak_after_enqueue));
    println!("rss_pico_tras_carga_mib={}", mib(peak_after_load));
    println!("rss_pico_tras_reordenar_mib={}", mib(peak_after_snapshot));
    println!("db_bytes={db_bytes}");
    println!("cola_valida={}", jsonish_bool(valid));
    println!("reordenacion_valida={}", jsonish_bool(reorder_valid));

    if !valid {
        eprintln!("FALLO: la cola no quedó con {entries} pendientes en orden 0..n");
        std::process::exit(1);
    }
    if !reorder_valid {
        eprintln!("FALLO: la reordenación de {entries} entradas no quedó en el orden enviado");
        std::process::exit(1);
    }
    if total_ms > max_total_ms as f64 {
        eprintln!(
            "FALLO: {total_ms:.1} ms supera el presupuesto de {max_total_ms} ms \
             (SYNCIFY_QUEUE_BENCH_MAX_MS lo cambia)"
        );
        std::process::exit(1);
    }
    if rss_delta_kib.is_some_and(|delta| delta > MAX_RSS_DELTA_MIB * 1024) {
        eprintln!("FALLO: el delta de RSS supera {MAX_RSS_DELTA_MIB} MiB");
        std::process::exit(1);
    }
    if peak_after_snapshot.is_some_and(|peak| peak > MAX_PEAK_RSS_MIB * 1024) {
        eprintln!("FALLO: el pico de RSS supera {MAX_PEAK_RSS_MIB} MiB");
        std::process::exit(1);
    }
}

//! #461 (parte de #149) — guardia determinista de carga de la cola.
//!
//! El banco completo de 30 000 entradas es local
//! (`examples/queue_30k_bench.rs` + `tools/bench-queue-30k.sh`); este test
//! corre en la suite normal a escala reducida y fija las propiedades que el
//! banco mide: la cola queda completa y ordenada, la carga no degrada a un
//! coste no lineal y reordenar la lista completa responde en presupuesto.
//!
//! Presupuesto: la medición del 2026-11-29 en TARDIS dio 908 ms para encolar
//! 30k y 265 ms para leer la instantánea (`docs/historico/cola-30k-2026-11-29.md`).
//! A 3 000 entradas el coste esperado es ~1/10; el guardia concede 1 500 ms
//! para encolar (≈16× lo medido) y 750 ms para la instantánea (≈28×). La
//! reordenación de 3 000 medidas el 2026-12-04 dio 114 ms; su presupuesto es
//! 1 500 ms (≈13×). Así absorbe un runner de CI lento sin dejar pasar una
//! regresión de orden cuadrático ni un commit por fila (que multiplicaría el
//! tiempo por ~3000).
//!
//! La BD es `:memory:` de una conexión: elimina la varianza de disco y ejercita
//! exactamente el mismo SQL y la misma transacción que producción.

use std::collections::HashSet;
use std::str::FromStr;
use std::time::{Duration, Instant};

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Pool, Sqlite};
use syncify_tauri_lib::commands::playback_queue::{
    perform_enqueue, perform_get_playback_queue, perform_reorder_queue,
};

const GUARD_ENTRIES: usize = 3_000;
const MAX_ENQUEUE_MS: u128 = 1_500;
const MAX_SNAPSHOT_MS: u128 = 750;
const MAX_REORDER_MS: u128 = 1_500;

async fn memory_pool() -> Pool<Sqlite> {
    let options = SqliteConnectOptions::from_str("sqlite::memory:")
        .expect("cadena en memoria")
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(30));
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("pool en memoria");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones frescas");
    pool
}

/// Siembra los tracks de la biblioteca de prueba (la FK los exige).
async fn seed_tracks(pool: &Pool<Sqlite>, count: usize) -> Vec<i64> {
    let mut tx = pool.begin().await.expect("transacción de siembra");
    let mut ids = Vec::with_capacity(count);
    for index in 0..count {
        let id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(format!("Guard track {index:05}"))
            .fetch_one(&mut *tx)
            .await
            .expect("track de prueba");
        ids.push(id);
    }
    tx.commit().await.expect("commit de siembra");
    ids
}

#[tokio::test]
async fn encolar_tres_mil_entradas_por_el_backend_termina_en_orden_y_en_presupuesto() {
    let pool = memory_pool().await;
    let track_ids = seed_tracks(&pool, GUARD_ENTRIES).await;

    let enqueue_started = Instant::now();
    let entry_ids = perform_enqueue(&pool, &track_ids, false)
        .await
        .expect("encolar por la vía del backend");
    let enqueue_elapsed = enqueue_started.elapsed();

    let snapshot_started = Instant::now();
    let snapshot = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea completa de la cola");
    let snapshot_elapsed = snapshot_started.elapsed();

    assert_eq!(
        entry_ids.len(),
        GUARD_ENTRIES,
        "el backend devuelve un entry_id por track"
    );
    assert_eq!(
        snapshot.pending.len(),
        GUARD_ENTRIES,
        "quedan las 3 000 entradas pendientes, sin recortes"
    );
    assert!(
        snapshot.pending.iter().all(|entry| entry.kind == "pending"),
        "todas las entradas están en la cola pendiente"
    );
    let positions: Vec<i64> = snapshot
        .pending
        .iter()
        .map(|entry| entry.position)
        .collect();
    assert_eq!(
        positions,
        (0..GUARD_ENTRIES as i64).collect::<Vec<_>>(),
        "las posiciones son contiguas y conservan el orden de encolado"
    );
    let unique: HashSet<&str> = entry_ids.iter().map(String::as_str).collect();
    assert_eq!(
        unique.len(),
        GUARD_ENTRIES,
        "cada entrada recibe una identidad distinta"
    );
    let pending_ids: HashSet<&str> = snapshot
        .pending
        .iter()
        .map(|entry| entry.entry_id.as_str())
        .collect();
    assert_eq!(
        pending_ids.len(),
        GUARD_ENTRIES,
        "la instantánea no duplica entradas"
    );

    // Reordenar la lista completa invirtiendo el orden: mismo contrato que un
    // arrastre o el shuffle. La instantánea posterior debe conservar el orden.
    let mut reordered_ids = entry_ids.clone();
    reordered_ids.reverse();
    let reorder_started = Instant::now();
    perform_reorder_queue(&pool, &reordered_ids)
        .await
        .expect("reordenar las entradas del guardia");
    let reorder_elapsed = reorder_started.elapsed();
    let reordered = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea tras reordenar");
    assert!(
        reordered
            .pending
            .iter()
            .map(|entry| entry.entry_id.as_str())
            .eq(reordered_ids.iter().map(String::as_str)),
        "la reordenación conserva el orden enviado"
    );
    assert!(
        reordered
            .pending
            .iter()
            .enumerate()
            .all(|(index, entry)| entry.position == index as i64),
        "las posiciones quedan contiguas tras reordenar"
    );

    assert!(
        enqueue_elapsed.as_millis() < MAX_ENQUEUE_MS,
        "encolar {GUARD_ENTRIES} entradas tardó {enqueue_elapsed:?}; \
         presupuesto {MAX_ENQUEUE_MS} ms (ver docs/historico/cola-30k-2026-11-29.md)"
    );
    assert!(
        snapshot_elapsed.as_millis() < MAX_SNAPSHOT_MS,
        "leer la instantánea de {GUARD_ENTRIES} entradas tardó {snapshot_elapsed:?}; \
         presupuesto {MAX_SNAPSHOT_MS} ms (ver docs/historico/cola-30k-2026-11-29.md)"
    );
    assert!(
        reorder_elapsed.as_millis() < MAX_REORDER_MS,
        "reordenar {GUARD_ENTRIES} entradas tardó {reorder_elapsed:?}; \
         presupuesto {MAX_REORDER_MS} ms (ver docs/historico/EVIDENCIA_149_REPRODUCTOR_2026-12-04.md)"
    );
}

/// La comprobación de «mismo conjunto» de `perform_reorder_queue` era O(n²):
/// a 3k pasaba desapercibida (114 ms) y a 30k tardaba ~6 s (#149). Un
/// presupuesto en milisegundos es frágil en un runner cargado (la pata Windows
/// lo superó con la suite entera en paralelo), así que se compara contra el
/// coste de encolar las mismas filas en la misma máquina y el mismo instante:
/// ambas son N escrituras en una transacción. Lineal, reordenar cuesta del
/// orden de encolar (~0,7×); cuadrático, varias veces más (~3,5× a 20k).
const SCALE_ENTRIES: usize = 20_000;
const MAX_REORDER_TO_ENQUEUE_RATIO: f64 = 2.5;

#[tokio::test]
async fn reordenar_veinte_mil_entradas_cuesta_como_encolarlas() {
    let pool = memory_pool().await;
    let track_ids = seed_tracks(&pool, SCALE_ENTRIES).await;

    let enqueue_started = Instant::now();
    let mut entry_ids = perform_enqueue(&pool, &track_ids, false)
        .await
        .expect("encolar la escala");
    let enqueue_elapsed = enqueue_started.elapsed();
    entry_ids.reverse();

    let reorder_started = Instant::now();
    perform_reorder_queue(&pool, &entry_ids)
        .await
        .expect("reordenar la escala");
    let reorder_elapsed = reorder_started.elapsed();

    let ratio = reorder_elapsed.as_secs_f64() / enqueue_elapsed.as_secs_f64();
    eprintln!(
        "reordenar/encolar {SCALE_ENTRIES}: {reorder_elapsed:?} / {enqueue_elapsed:?} = {ratio:.2}"
    );
    assert!(
        ratio < MAX_REORDER_TO_ENQUEUE_RATIO,
        "reordenar {SCALE_ENTRIES} entradas ({reorder_elapsed:?}) cuesta {ratio:.2}× encolarlas \
         ({enqueue_elapsed:?}); máximo {MAX_REORDER_TO_ENQUEUE_RATIO}×"
    );
}

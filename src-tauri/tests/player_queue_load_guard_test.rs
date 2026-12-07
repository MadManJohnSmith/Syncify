//! #461 (parte de #149) — guardia de carga de la cola a escala reducida.
//!
//! Fija que encolar 3 000 entradas por el backend deja la cola completa, con
//! identidades únicas, posiciones contiguas en el orden de encolado, y que
//! reordenar la lista completa conserva ese orden. Los presupuestos de tiempo
//! se han retirado: dependían del runner y no de la corrección.
//!
//! La BD es `:memory:` de una conexión: ejercita el mismo SQL y la misma
//! transacción que producción.

use std::collections::HashSet;
use std::str::FromStr;
use std::time::Duration;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Pool, Sqlite};
use syncify_tauri_lib::commands::playback_queue::{
    perform_enqueue, perform_get_playback_queue, perform_reorder_queue,
};

const GUARD_ENTRIES: usize = 3_000;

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
async fn encolar_tres_mil_entradas_por_el_backend_termina_en_orden() {
    let pool = memory_pool().await;
    let track_ids = seed_tracks(&pool, GUARD_ENTRIES).await;

    let entry_ids = perform_enqueue(&pool, &track_ids, false)
        .await
        .expect("encolar por la vía del backend");

    let snapshot = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea completa de la cola");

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
    perform_reorder_queue(&pool, &reordered_ids)
        .await
        .expect("reordenar las entradas del guardia");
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
}

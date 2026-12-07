//! #131 (P00, parte de #130) — cola de reproducción persistente en SQLite.
//!
//! Qué fija este archivo:
//!   1. Persistencia al reinicio sobre BD en FICHERO desechable: se escribe el
//!      agregado con los `perform_*` REALES del comando, se cierra el pool y
//!      se reabre (un reinicio de la app es exactamente eso: procesos nuevos
//!      sobre la misma BD); cola, pista actual, posición, modos y volumen
//!      sobreviven.
//!   2. `set_current`: la pista consumida sale de los pendientes y la anterior
//!      pasa al historial.
//!   3. `clear_queue`, `clear_history` y `reset` tocan solo su alcance; modos
//!      y volumen se conservan.
//!
//! Las migraciones aplicadas nunca se editan ni se reutilizan números.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{migrate::Migrator, Pool, Sqlite};
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;
use tempfile::tempdir;

use syncify_tauri_lib::commands::playback_queue::{
    perform_clear_history, perform_clear_queue, perform_enqueue, perform_get_playback_queue,
    perform_reset, perform_set_current, perform_set_modes, perform_set_position,
    perform_set_volume,
};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Pool `:memory:` de UNA conexión con FK activa y migraciones completas,
/// igual que la producción (db.rs activa `PRAGMA foreign_keys` por conexión).
async fn memory_pool() -> Pool<Sqlite> {
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")
        .expect("cadena en memoria")
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(30));
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .expect("pool en memoria");
    MIGRATOR.run(&pool).await.expect("migraciones frescas");
    pool
}

/// Pool en FICHERO desechable (para el test de reinicio) con FK activa.
async fn file_pool(path: &std::path::Path) -> Pool<Sqlite> {
    let url = format!("sqlite://{}", path.to_string_lossy());
    let opts = SqliteConnectOptions::from_str(&url)
        .expect("cadena de fichero")
        .create_if_missing(true)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(30));
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .expect("pool en fichero");
    pool
}

async fn seed_track(pool: &Pool<Sqlite>, title: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(pool)
        .await
        .expect("insertar track de prueba")
}

// ---------------------------------------------------------------------------
// 2. Persistencia al reinicio (BD en fichero, pool cerrado y reabierto)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn la_cola_y_los_modos_sobreviven_al_reinicio() {
    let dir = tempdir().expect("directorio desechable");
    let db_path: PathBuf = dir.path().join("syncify-p00.db");

    // -- Primera sesión de la app: migra, siembra y escribe el agregado.
    let pool = file_pool(&db_path).await;
    MIGRATOR
        .run(&pool)
        .await
        .expect("migraciones primera sesión");
    let t1 = seed_track(&pool, "Una").await;
    let t2 = seed_track(&pool, "Dos").await;
    let t3 = seed_track(&pool, "Tres").await;

    let ids = perform_enqueue(&pool, &[t2, t3], false)
        .await
        .expect("encolar");
    perform_set_current(&pool, &ids[0], t2)
        .await
        .expect("pista actual");
    perform_enqueue(&pool, &[t1], false)
        .await
        .expect("encolar detrás");
    perform_set_position(&pool, 42.5).await.expect("posición");
    perform_set_modes(&pool, true, "one").await.expect("modos");
    perform_set_volume(&pool, 0.3, true).await.expect("volumen");
    let before = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea");
    assert_eq!(before.current.as_ref().expect("current").track_id, t2);
    drop(pool); // -- El proceso «se cierra».

    // -- Segunda sesión: pool nuevo sobre la misma BD. Las migraciones ya
    //    están aplicadas y NO se tocan.
    let pool = file_pool(&db_path).await;
    let after = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea tras reinicio");

    let current = after.current.expect("la pista actual sobrevive");
    assert_eq!(current.track_id, t2);
    assert_eq!(
        after.pending.iter().map(|e| e.track_id).collect::<Vec<_>>(),
        vec![t3, t1],
        "la cola pendiente sobrevive en su orden"
    );
    assert_eq!(after.history.len(), 0, "sin historial previo, sigue vacío");
    assert!(
        (after.position_sec - 42.5).abs() < f64::EPSILON,
        "la posición sobrevive"
    );
    assert!(after.shuffle, "shuffle sobrevive");
    assert_eq!(after.repeat, "one", "repeat sobrevive");
    assert!((after.volume - 0.3).abs() < f64::EPSILON);
    assert!(after.muted);
}

// ---------------------------------------------------------------------------
// 3. CRUD del agregado con los perform_* sobre :memory:
// ---------------------------------------------------------------------------

#[tokio::test]
async fn set_current_mueve_el_current_previo_al_historial() {
    let pool = memory_pool().await;
    let t1 = seed_track(&pool, "A").await;
    let t2 = seed_track(&pool, "B").await;
    let t3 = seed_track(&pool, "C").await;
    let ids = perform_enqueue(&pool, &[t1, t2, t3], false)
        .await
        .expect("encolar");
    perform_set_position(&pool, 17.0)
        .await
        .expect("posición previa");

    // Avanza la cabeza de la cola.
    perform_set_current(&pool, &ids[0], t1)
        .await
        .expect("current 1");
    let snap = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea");
    assert_eq!(snap.current.as_ref().expect("current").entry_id, ids[0]);
    assert_eq!(
        snap.pending
            .iter()
            .map(|e| e.entry_id.as_str())
            .collect::<Vec<_>>(),
        vec![ids[1].as_str(), ids[2].as_str()],
        "la cabeza consumida sale de los pendientes"
    );
    assert_eq!(snap.history.len(), 0, "sin current previo no hay historial");
    assert_eq!(
        snap.position_sec, 0.0,
        "cambiar de pista resetea la posición"
    );

    // Segunda pista: la primera pasa al historial.
    perform_set_current(&pool, &ids[1], t2)
        .await
        .expect("current 2");
    let snap = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea");
    assert_eq!(
        snap.history
            .iter()
            .map(|e| e.entry_id.as_str())
            .collect::<Vec<_>>(),
        vec![ids[0].as_str()],
        "la pista anterior pasa al historial en orden de reproducción"
    );
    assert_eq!(snap.current.as_ref().expect("current").track_id, t2);
    assert_eq!(
        snap.pending[0].entry_id, ids[2],
        "el resto de la cola sigue"
    );
}

#[tokio::test]
async fn clear_y_reset_consus_alcances() {
    let pool = memory_pool().await;
    let t1 = seed_track(&pool, "A").await;
    let t2 = seed_track(&pool, "B").await;
    let ids = perform_enqueue(&pool, &[t1, t2], false)
        .await
        .expect("encolar");
    perform_set_current(&pool, &ids[0], t1)
        .await
        .expect("current");
    perform_set_modes(&pool, true, "all").await.expect("modos");
    perform_set_volume(&pool, 0.5, false)
        .await
        .expect("volumen");

    // clear: solo pendientes; current, historial, modos y volumen intactos.
    perform_clear_queue(&pool).await.expect("clear");
    let snap = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea");
    assert!(snap.pending.is_empty());
    assert!(snap.current.is_some());
    assert!(snap.shuffle);

    // clear history: solo historial.
    perform_clear_history(&pool).await.expect("clear history");
    let snap = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea");
    assert!(snap.history.is_empty());
    assert!(snap.current.is_some());

    // reset: vuelca entradas y posición; modos y volumen se conservan.
    perform_set_position(&pool, 9.0).await.expect("posición");
    perform_reset(&pool).await.expect("reset");
    let snap = perform_get_playback_queue(&pool)
        .await
        .expect("instantánea");
    assert!(snap.pending.is_empty() && snap.history.is_empty() && snap.current.is_none());
    assert_eq!(snap.position_sec, 0.0);
    assert!(snap.shuffle && snap.repeat == "all");
    assert!((snap.volume - 0.5).abs() < f64::EPSILON && !snap.muted);
}

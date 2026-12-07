//! S222 (#222) — puerta offline: la recuperación de la cola no debe bloquear el
//! runtime async.
//!
//! El síntoma reportado (ticker/IPC congelados ~83 s con audio sonando durante
//! la tormenta de reintentos de Qobuz, evidencia en #221/#222) venía de IO sync
//! dentro del runtime: `is_valid_audio_file` leía el fichero entero con
//! `std::fs::read` y `inspect_physical_audio_file` (metaflac) corría inline en
//! `mark_complete` y en la reconciliación.
//!
//! Este test ejercita la reconciliación del journal sobre ficheros reales
//! grandes en un runtime `current_thread` (el que usa `#[tokio::test]` por
//! defecto) mientras una task de interval cuenta ticks. Si el único hilo del
//! runtime se bloquea en IO sync, los ticks dejan de emitirse y la tasa
//! (ticks/segundo de pared) se hunde; con el fix, el trabajo pesado corre en el
//! pool de blocking y el runtime queda libre para atender el interval.
//!
//! La correspondencia con `player:tick` es directa: el ticker del reproductor
//! es otra task del MISMO runtime, así que lo que congela a este interval lo
//! congela a aquél.
//!
//! Solo Unix: el único test que queda necesita un FIFO (`mkfifo`) para
//! reproducir el `open()` bloqueado; en Windows no hay test que ejerza los
//! ayudantes y clippy los marcaría como código muerto.
#![cfg(unix)]

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::services::operation_recovery::reconcile_startup_operations;

/// Interval del ticker-sonda.
const TICK: Duration = Duration::from_millis(5);

async fn setup_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("All migrations must apply cleanly");

    for (id, name) in [(1, "spotify"), (3, "tidal")] {
        sqlx::query(
            "INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (?, ?, 1, 'hires')",
        )
        .bind(id)
        .bind(name)
        .execute(&pool)
        .await
        .expect("services baseline");
    }

    pool
}

/// Un syscall de fichero puede tardar segundos sin que el fichero sea grande:
/// un montaje de red colgado, un disco saturado o un descriptor que espera.
/// Ese es el caso que la puerta anterior no cubre (allí el coste era el tamaño
/// leído). Un FIFO sin escritor es la forma determinista y offline de reproducir
/// ese `open()` bloqueado: la recuperación lo trata como la ruta de destino de
/// una fila del journal y la task-sonda debe seguir tickeando mientras espera.
#[tokio::test]
async fn recovery_keeps_the_runtime_ticking_when_a_file_syscall_stalls() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    fn make_fifo(path: &std::path::Path) {
        let raw = CString::new(path.as_os_str().as_bytes()).expect("ruta sin NUL");
        let rc = unsafe { libc::mkfifo(raw.as_ptr(), 0o600) };
        assert_eq!(
            rc,
            0,
            "mkfifo({}): {}",
            path.display(),
            std::io::Error::last_os_error()
        );
    }

    let dir = tempfile::tempdir().expect("directorio aislado de prueba");
    let stalled = dir.path().join("stalled.flac");
    make_fifo(&stalled);

    let pool = setup_test_db().await;
    sqlx::query(
        r#"
        INSERT INTO operation_journal (
            operation_id, operation_type, entity_id, account_id, track_id,
            download_id, provider, phase, attempt, started_at, checkpoint_at,
            status, input_identity, expected_output_path, staging_path,
            file_baseline, db_transaction_state, rollback_state,
            error_taxonomy, retry_policy, result_summary
        ) VALUES (
            'op-s222-stalled', 'download_qobuz', NULL, NULL, NULL,
            NULL, 'qobuz', 'transfer', 1, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP,
            'started', '{}', ?, NULL,
            NULL, NULL, NULL,
            NULL, NULL, NULL
        )
        "#,
    )
    .bind(stalled.to_string_lossy().to_string())
    .execute(&pool)
    .await
    .expect("insertar fila de journal");

    let ticks = Arc::new(AtomicUsize::new(0));
    let tick_counter = Arc::clone(&ticks);
    // `sleep` y no `interval`: un `interval` con Burst repone de golpe los
    // ticks perdidos al desbloquearse el hilo, que es justo lo que hay que
    // detectar aquí.
    let ticker = tokio::spawn(async move {
        loop {
            tokio::time::sleep(TICK).await;
            tick_counter.fetch_add(1, Ordering::SeqCst);
        }
    });

    // El escritor del FIFO mantiene el `open()` bloqueado durante una ventana
    // controlada y toma instantáneas del contador dentro de esa espera (antes
    // de abrir el FIFO). Si el executor está bloqueado en IO sync, el contador
    // queda congelado en 0 avances; con el runtime libre avanza de sobra sin
    // depender de la granularidad fina del temporizador ni exigir 150 ticks/s.
    const STALL_SETTLE: Duration = Duration::from_millis(250);
    const STALL_WINDOW: Duration = Duration::from_millis(1500);
    const MIN_TICKS_DURING_STALL: usize = 10;

    let writer_path = stalled.clone();
    let writer_ticks = Arc::clone(&ticks);
    let writer = std::thread::spawn(move || {
        std::thread::sleep(STALL_SETTLE);
        let before = writer_ticks.load(Ordering::SeqCst);
        std::thread::sleep(STALL_WINDOW);
        let after = writer_ticks.load(Ordering::SeqCst);
        let mut fifo = std::fs::OpenOptions::new()
            .write(true)
            .open(&writer_path)
            .expect("abrir FIFO para escritura");
        fifo.write_all(b"fLaC").expect("cabecera fLaC");
        fifo.write_all(&[0u8; 32]).expect("relleno");
        (before, after)
    });

    let summary = reconcile_startup_operations(&pool, None)
        .await
        .expect("la reconciliación debe completar sin error");
    ticker.abort();
    let (before_stall, after_stall) = writer.join().expect("el escritor del FIFO no debe fallar");

    assert_eq!(summary.total_journal_scanned, 1);

    let advanced = after_stall.saturating_sub(before_stall);
    assert!(
        advanced >= MIN_TICKS_DURING_STALL,
        "S222: un syscall de fichero bloqueado paró el runtime durante la \
         recuperación ({advanced} ticks en {STALL_WINDOW:?}, antes={before_stall}, \
         después={after_stall}); el IO sync debe correr fuera del hilo del runtime"
    );
}

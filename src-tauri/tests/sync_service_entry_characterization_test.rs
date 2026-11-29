//! Caracterización del punto de entrada manual (`sync_service`, #463).
//!
//! El comando `sync_service` de `commands/service.rs` delega sin más en
//! `perform_sync_service_with_emitter`. Estos tests fijan lo que ese motor ya
//! garantiza antes de que el punto de entrada pida turno al scheduler:
//!
//! - una corrida del mismo servicio espera la puerta por servicio, sin
//!   importar mayúsculas, y no emite nada mientras espera;
//! - una corrida de otro servicio no espera esa puerta.
//!
//! Cada test usa servicios propios: la puerta es global al proceso y los tests
//! de un mismo binario corren en paralelo.

use sqlx::sqlite::SqlitePoolOptions;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use syncify_tauri_lib::commands::{
    perform_sync_service_with_emitter, SyncProgressEmitter, SyncProgressEvent,
};
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::services::concurrency_manager::acquire_service_sync_gate;

async fn setup_test_db() -> sqlx::SqlitePool {
    let _ = crypto::init_crypto([42u8; 32]);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory DB");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations");
    pool
}

#[derive(Clone, Default)]
struct Collector {
    events: Arc<Mutex<Vec<SyncProgressEvent>>>,
}

impl Collector {
    fn phases(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .map(|event| event.phase.clone())
            .collect()
    }
}

impl SyncProgressEmitter for Collector {
    fn emit_sync_progress(&self, event: &SyncProgressEvent) {
        self.events.lock().unwrap().push(event.clone());
    }
}

#[tokio::test]
async fn el_motor_espera_la_puerta_del_mismo_servicio_sin_emitir() {
    let pool = setup_test_db().await;
    let busy = acquire_service_sync_gate("deezer").await;

    let collector = Collector::default();
    let collector_for_run = collector.clone();
    let waiting = tokio::spawn(async move {
        perform_sync_service_with_emitter(&pool, "Deezer", None, None, Some(&collector_for_run))
            .await
    });

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(!waiting.is_finished(), "la corrida espera su turno");
    assert!(
        collector.phases().is_empty(),
        "el motor no emite mientras espera la puerta: {:?}",
        collector.phases()
    );

    drop(busy);
    let result = tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .expect("la corrida arranca al liberar la puerta")
        .expect("join");
    assert!(result.is_err(), "sin cuenta la corrida pide autenticación");
    assert_eq!(
        collector.phases().first().map(String::as_str),
        Some("authenticating"),
        "la primera fase llega solo al tener turno"
    );
    assert!(!collector.phases().contains(&"queued".to_string()));
}

#[tokio::test]
async fn el_motor_no_espera_la_puerta_de_otro_servicio() {
    let pool = setup_test_db().await;
    let _other_busy = acquire_service_sync_gate("spotify").await;

    let collector = Collector::default();
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        perform_sync_service_with_emitter(&pool, "tidal", None, None, Some(&collector)),
    )
    .await
    .expect("otro servicio no espera la puerta ocupada");
    assert!(result.is_err(), "sin cuenta la corrida pide autenticación");
    assert_eq!(
        collector.phases().first().map(String::as_str),
        Some("authenticating")
    );
}

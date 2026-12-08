//! #652/#653 — una corrida interrumpida no puede quedarse `running` para
//! siempre: el barrido de arranque cierra las filas de un proceso anterior y
//! un error temprano tras insertar la corrida la cierra como `failed` y la
//! desregistra. BD `:memory:` sobre el esquema real, sin red.

use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::sync_run::load_run_credentials;
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::sync::events::{SyncRunEmitter, SyncRunEvent};
use syncify_tauri_lib::sync::job::{self, RunMeta};
use syncify_tauri_lib::sync::runs;
use syncify_tauri_lib::sync::source::SyncScope;

async fn setup_test_db() -> sqlx::SqlitePool {
    let _ = crypto::init_crypto([42u8; 32]);
    syncify_tauri_lib::db::test_migrated_memory_pool().await
}

async fn seed_qobuz_account(pool: &sqlx::SqlitePool) -> (i64, i64) {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .expect("services sembrados por migraciones");
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'Recovery Qobuz', 1) RETURNING id",
    )
    .bind(service_id)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada");
    (account_id, service_id)
}

async fn insert_running(pool: &sqlx::SqlitePool, account_id: i64, service_id: i64) -> i64 {
    runs::insert_running_run(
        pool,
        account_id,
        service_id,
        SyncScope::Favorites,
        "import_only",
    )
    .await
    .expect("corrida insertada en running")
}

#[derive(Clone, Default)]
struct TestCollector {
    events: Arc<Mutex<Vec<SyncRunEvent>>>,
}

impl TestCollector {
    fn events(&self) -> Vec<SyncRunEvent> {
        self.events.lock().unwrap().clone()
    }
}

impl SyncRunEmitter for TestCollector {
    fn emit_started(&self, event: &SyncRunEvent) {
        self.events.lock().unwrap().push(event.clone());
    }
    fn emit_progress(&self, event: &SyncRunEvent) {
        self.events.lock().unwrap().push(event.clone());
    }
    fn emit_finished(&self, event: &SyncRunEvent) {
        self.events.lock().unwrap().push(event.clone());
    }
    fn emit_error(&self, event: &SyncRunEvent) {
        self.events.lock().unwrap().push(event.clone());
    }
}

/// (a) Fila `running` sin registro vivo (equivale a un proceso nuevo): tras la
/// recuperación de arranque queda cerrada y la cuenta ya no está ocupada, así
/// que `start_sync_run` no devuelve `SyncRunBusy`.
#[tokio::test]
async fn fila_running_huerfana_se_cierra_al_arrancar_y_libera_la_cuenta() {
    let pool = setup_test_db().await;
    let (account_id, service_id) = seed_qobuz_account(&pool).await;
    let run_id = insert_running(&pool, account_id, service_id).await;
    assert!(
        runs::has_running_run(&pool, account_id).await.unwrap(),
        "antes del barrido la fila running ocupa la cuenta"
    );

    let closed = runs::recover_interrupted_runs(&pool)
        .await
        .expect("el barrido de arranque no falla");
    assert_eq!(closed, 1, "se cierra exactamente la corrida huérfana");

    let run = runs::get_run(&pool, run_id)
        .await
        .unwrap()
        .expect("la corrida sigue en el historial");
    assert_eq!(run.status, "failed", "estado válido del esquema");
    assert!(run.finished_at.is_some(), "la corrida queda cerrada");
    assert_eq!(run.error_count, 1, "el fallo queda contado");

    let reasons: Vec<String> =
        sqlx::query_as::<_, (String,)>("SELECT message FROM sync_run_errors WHERE run_id = ?")
            .bind(run_id)
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .map(|(m,)| m)
            .collect();
    assert!(
        reasons.iter().any(|m| m.contains("interrupted")),
        "el motivo del cierre queda registrado: {:?}",
        reasons
    );

    assert!(
        !runs::has_running_run(&pool, account_id).await.unwrap(),
        "sin fila running, start_sync_run ya no devuelve SyncRunBusy"
    );
    let next = insert_running(&pool, account_id, service_id).await;
    assert_ne!(next, run_id, "una corrida nueva puede arrancar");
}

/// (b) `credentials_json` no vacío pero indescifrable (clave rotada): la
/// corrida acaba `failed` y desregistrada, con evento terminal, sin red.
#[tokio::test]
async fn credenciales_indescifrables_cierran_la_corrida_y_la_desregistran() {
    let pool = setup_test_db().await;
    let (account_id, service_id) = seed_qobuz_account(&pool).await;

    // Cifrado con otra clave: la clave activa del test no puede descifrarlo.
    let other_key = [7u8; 32];
    let undecryptable = crypto::encrypt_with_key("{\"user_auth_token\":\"x\"}", &other_key)
        .expect("cifrado con la clave ajena");
    sqlx::query("UPDATE accounts SET credentials_json = ? WHERE id = ?")
        .bind(&undecryptable)
        .bind(account_id)
        .execute(&pool)
        .await
        .expect("credencial sembrada");

    let run_id = insert_running(&pool, account_id, service_id).await;
    let _cancel = job::register_live_run(run_id);
    let meta = RunMeta {
        run_id,
        account_id,
        service: "qobuz".to_string(),
        scope: "favorites".to_string(),
    };
    let collector = TestCollector::default();

    let result = load_run_credentials(&pool, &meta, &collector).await;
    assert!(result.is_err(), "la credencial indescifrable es un error");

    let run = runs::get_run(&pool, run_id)
        .await
        .unwrap()
        .expect("la corrida existe");
    assert_eq!(run.status, "failed", "no queda running");
    assert!(run.finished_at.is_some(), "queda cerrada");
    assert!(
        !job::request_cancel(run_id),
        "la corrida viva quedó desregistrada"
    );

    let events = collector.events();
    let terminal = events
        .iter()
        .find(|e| e.terminal)
        .expect("se emite el evento terminal");
    assert_eq!(terminal.status, "failed");
    assert!(
        terminal.message.contains("RequiresAuth"),
        "la razón viaja en el evento: {}",
        terminal.message
    );
}

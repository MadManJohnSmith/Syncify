//! Contrato IPC de la pausa y la reautenticación por cuenta (87b, #449).
//!
//! Cubre la superficie aditiva que consume la ficha: por cuenta, si su trabajo
//! está pausado hasta reautenticar o solo esperando el backoff de un proveedor
//! caído, y la acción de reautenticar ESA cuenta sin tocar las demás.
//!
//! También congela el cableado: los dos comandos están en `generate_handler!`,
//! el wrapper de `ui/src/api/accounts.ts` es la única puerta y
//! `AccountsView.vue` no invoca Rust directamente.

use std::time::{Duration, UNIX_EPOCH};

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_core_domain::account_failure::AccountFailure;
use syncify_tauri_lib::commands::perform_get_account_pauses;
use syncify_tauri_lib::sync_scheduler::AccountScheduleState;

async fn migrated_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones reales aplicadas");
    pool
}

async fn seed_account(pool: &SqlitePool, service: &str, label: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email, is_active, credentials_json)
         SELECT id, ?, ?, 1, 'synthetic' FROM services WHERE name = ? RETURNING id",
    )
    .bind(label)
    .bind(format!("{label}@example.test"))
    .bind(service)
    .fetch_one(pool)
    .await
    .expect("cuenta")
}

async fn mark_invalid(pool: &SqlitePool, account_id: i64, last_error: &str) {
    sqlx::query(
        "UPDATE accounts SET credentials_invalid = 1, invalid_reason = 'auth_rejected', \
         last_auth_error = ? WHERE id = ?",
    )
    .bind(last_error)
    .bind(account_id)
    .execute(pool)
    .await
    .expect("marca de credencial inválida");
}

fn scheduled(
    account_id: i64,
    service: &str,
    consecutive_failures: u32,
    last_failure: AccountFailure,
    next_run_secs: u64,
) -> AccountScheduleState {
    AccountScheduleState {
        account_id,
        service: service.to_string(),
        next_run: Some(
            UNIX_EPOCH
                .checked_add(Duration::from_secs(next_run_secs))
                .expect("timestamp"),
        ),
        paused: false,
        pause_cause: None,
        consecutive_failures,
        last_failure: Some(last_failure),
    }
}

#[tokio::test]
async fn la_pausa_distingue_credencial_rechazada_de_proveedor_no_disponible() {
    let pool = migrated_pool().await;
    let rejected = seed_account(&pool, "qobuz", "rechazada").await;
    let outage = seed_account(&pool, "tidal", "caida").await;
    let offline = seed_account(&pool, "deezer", "sin-red").await;
    let healthy = seed_account(&pool, "spotify", "sana").await;
    mark_invalid(&pool, rejected, "HTTP 401 Unauthorized").await;

    let schedule = vec![
        scheduled(
            outage,
            "tidal",
            2,
            AccountFailure::ProviderUnavailable,
            1_700_000_000,
        ),
        scheduled(offline, "deezer", 1, AccountFailure::Network, 1_700_000_300),
    ];
    let rows = perform_get_account_pauses(&pool, &schedule)
        .await
        .expect("pausa por cuenta");
    assert_eq!(rows.len(), 4, "todas las cuentas, también las sanas");
    assert!(
        rows.iter().any(|row| row.account_id == offline),
        "la cuenta con fallo de red conserva su fila"
    );
    assert!(rows.iter().any(|row| row.account_id == healthy));

    let by_id = |id: i64| {
        rows.iter()
            .find(|row| row.account_id == id)
            .unwrap_or_else(|| panic!("falta la cuenta {id}"))
    };

    let rejected_row = by_id(rejected);
    assert!(
        rejected_row.paused,
        "una credencial rechazada pausa la cuenta"
    );
    assert_eq!(rejected_row.reason.as_deref(), Some("invalid_credentials"));
    assert_eq!(rejected_row.failure.as_deref(), Some("auth_expired"));
    assert_eq!(
        rejected_row.retry_at, None,
        "una credencial rechazada no se reintenta sola"
    );

    let outage_row = by_id(outage);
    assert!(
        !outage_row.paused,
        "un 5xx no pausa la cuenta: se reintenta con backoff"
    );
    assert_eq!(
        outage_row.reason.as_deref(),
        Some("provider_unavailable"),
        "el aviso nombra al proveedor, no a la credencial"
    );
    assert_eq!(outage_row.failure.as_deref(), Some("provider_unavailable"));
    assert_eq!(
        outage_row.retry_at.as_deref(),
        Some("2023-11-14T22:13:20Z"),
        "el reintento viaja en RFC 3339 UTC"
    );

    let offline_row = by_id(offline);
    assert!(!offline_row.paused);
    assert_eq!(offline_row.reason.as_deref(), Some("network"));
    assert_eq!(
        offline_row.retry_at.as_deref(),
        Some("2023-11-14T22:18:20Z")
    );

    let healthy_row = by_id(healthy);
    assert!(!healthy_row.paused);
    assert_eq!(healthy_row.reason, None);
    assert_eq!(healthy_row.failure, None);
    assert_eq!(healthy_row.retry_at, None);
}

#[tokio::test]
async fn un_401_del_scheduler_tambien_es_credencial_y_no_proveedor() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "qobuz", "scheduler-401").await;

    let rows = perform_get_account_pauses(
        &pool,
        &[scheduled(
            account,
            "qobuz",
            1,
            AccountFailure::AuthExpired,
            1_700_000_000,
        )],
    )
    .await
    .expect("pausa por cuenta");

    let row = rows
        .iter()
        .find(|row| row.account_id == account)
        .expect("cuenta");
    assert!(
        row.paused,
        "el scheduler ya no la reintenta hasta reautenticar"
    );
    assert_eq!(row.reason.as_deref(), Some("invalid_credentials"));
    assert_eq!(row.failure.as_deref(), Some("auth_expired"));
    assert_eq!(row.retry_at, None);
}

#[tokio::test]
async fn reautenticar_una_cuenta_reanuda_solo_esa_fila() {
    let pool = migrated_pool().await;
    let affected = seed_account(&pool, "qobuz", "afectada").await;
    let sibling = seed_account(&pool, "qobuz", "hermana").await;
    mark_invalid(&pool, affected, "HTTP 403 Forbidden").await;
    mark_invalid(&pool, sibling, "HTTP 403 Forbidden").await;

    let before = perform_get_account_pauses(&pool, &[])
        .await
        .expect("pausa antes");
    assert!(before.iter().all(|row| row.paused), "ambas pausadas");

    // Lo que hace el guardado del login al completar: limpiar la marca de la
    // fila que casó por identidad, y solo esa.
    sqlx::query(
        "UPDATE accounts SET credentials_invalid = 0, invalid_reason = NULL, \
         last_auth_error = NULL WHERE id = ?",
    )
    .bind(affected)
    .execute(&pool)
    .await
    .expect("reauth de la cuenta afectada");

    let after = perform_get_account_pauses(&pool, &[])
        .await
        .expect("pausa después");
    let by_id = |id: i64| after.iter().find(|row| row.account_id == id).expect("fila");
    assert!(
        !by_id(affected).paused,
        "la cuenta reautenticada se reanuda"
    );
    assert!(by_id(sibling).paused, "la hermana conserva su pausa");

    // Un payload serializable con los campos reales, sin inventar reintentos.
    let payload = serde_json::to_value(&after).expect("payload serializable");
    let resumed = payload
        .as_array()
        .expect("array")
        .iter()
        .find(|row| row["account_id"] == affected)
        .expect("fila reanudada");
    assert_eq!(resumed["paused"], false);
    assert_eq!(resumed["reason"], serde_json::Value::Null);
    assert_eq!(resumed["retry_at"], serde_json::Value::Null);
}

#[test]
fn la_superficie_es_aditiva_y_la_vista_no_invoca_rust() {
    let main_rs = include_str!("../src/main.rs");
    assert!(
        main_rs.contains("commands::get_account_pauses"),
        "la consulta de pausa debe estar en generate_handler!"
    );
    assert!(
        main_rs.contains("commands::reauthenticate_account"),
        "la reautenticación por cuenta debe estar en generate_handler!"
    );

    let wrapper = include_str!("../../ui/src/api/accounts.ts");
    assert!(
        wrapper.contains("invokeCommand<unknown>('get_account_pauses')"),
        "el wrapper de la UI debe ser la única puerta de la pausa"
    );
    assert!(
        wrapper.contains("invokeCommand<AccountLoginStart>('reauthenticate_account'"),
        "el wrapper de la UI debe ser la única puerta de la reautenticación"
    );

    let view = include_str!("../../ui/src/views/AccountsView.vue");
    assert!(
        !view.contains("invokeCommand") && !view.contains("@tauri-apps/api/core"),
        "AccountsView no debe invocar Rust directamente"
    );
    assert!(
        view.contains("accountsApi.reauthenticateAccount"),
        "la acción de un clic consume el wrapper de la capa de API"
    );
}

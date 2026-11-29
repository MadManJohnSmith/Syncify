//! Issue #448 — taxonomía de fallos por cuenta y pausa de sync/descargas.
//!
//! Contrato: ADR-0007, decisiones 4 y 12. Un 401/403 marca SOLO la cuenta
//! afectada y pausa su sync (puerta de `ensure_account_can_sync`) y sus
//! descargas (claim del worker); un 5xx o un fallo de red NO marca la cuenta.
//! La clasificación y el backoff son puros y viven en
//! `syncify_core_domain::account_failure`; aquí se comprueba su efecto sobre
//! SQLite `:memory:` migrado, sin red.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_core_domain::account_failure::{
    AccountDisposition, AccountFailure, BACKOFF_BASE_SECS, BACKOFF_MAX_SECS,
};
use syncify_tauri_lib::commands::accounts::{
    ensure_account_can_sync, mark_account_credentials_invalid,
};
use syncify_tauri_lib::sync::profile::active_participating_accounts;
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};

async fn migrated_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("conecta SQLite en memoria");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones completas");
    pool
}

/// Cuenta habilitada y participante del servicio sembrado por migraciones.
async fn seed_account(pool: &SqlitePool, service: &str, label: &str, email: &str) -> i64 {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(service)
        .fetch_one(pool)
        .await
        .expect("servicio sembrado");
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email, is_active, state)
         VALUES (?, ?, ?, 1, 'enabled') RETURNING id",
    )
    .bind(service_id)
    .bind(label)
    .bind(email)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada")
}

async fn credential_flags(pool: &SqlitePool, account_id: i64) -> (i64, Option<String>) {
    sqlx::query_as("SELECT credentials_invalid, invalid_reason FROM accounts WHERE id = ?")
        .bind(account_id)
        .fetch_one(pool)
        .await
        .expect("cuenta existe")
}

async fn seed_queue_item(pool: &SqlitePool, service_name: &str) -> i64 {
    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('T448') RETURNING id")
            .fetch_one(pool)
            .await
            .expect("track sembrado");
    sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, service_name, status)
         VALUES (?, ?, 'queued') RETURNING id",
    )
    .bind(track_id)
    .bind(service_name)
    .fetch_one(pool)
    .await
    .expect("fila de cola sembrada")
}

async fn queue_status(pool: &SqlitePool, queue_id: i64) -> String {
    sqlx::query_scalar("SELECT status FROM download_queue WHERE id = ?")
        .bind(queue_id)
        .fetch_one(pool)
        .await
        .expect("fila sigue en la cola")
}

async fn requeue(pool: &SqlitePool, queue_id: i64) {
    sqlx::query("UPDATE download_queue SET status = 'queued', started_at = NULL WHERE id = ?")
        .bind(queue_id)
        .execute(pool)
        .await
        .expect("fila reencolada");
}

fn worker(pool: &SqlitePool) -> DownloadWorker {
    DownloadWorker::new(pool.clone(), DownloadWorkerState::new(1))
}

#[tokio::test]
async fn un_401_marca_solo_la_cuenta_afectada_y_pausa_su_sync() {
    let pool = migrated_pool().await;
    let account_a = seed_account(&pool, "qobuz", "Cuenta A", "a@test.invalid").await;
    let account_b = seed_account(&pool, "qobuz", "Cuenta B", "b@test.invalid").await;

    ensure_account_can_sync(&pool, account_a)
        .await
        .expect("cuenta sana sincroniza");
    ensure_account_can_sync(&pool, account_b)
        .await
        .expect("cuenta sana sincroniza");

    // 401 de A: la marca es de la cuenta, no del servicio.
    let marked =
        mark_account_credentials_invalid(&pool, "qobuz", "HTTP 401 Unauthorized", Some(account_a))
            .await
            .expect("marca la cuenta afectada");
    assert_eq!(marked, 1, "solo se actualiza la cuenta del account_id");
    assert_eq!(credential_flags(&pool, account_a).await.0, 1);
    assert_eq!(
        credential_flags(&pool, account_b).await.0,
        0,
        "la cuenta hermana sigue sana"
    );

    let error = ensure_account_can_sync(&pool, account_a)
        .await
        .expect_err("la cuenta marcada no sincroniza");
    assert!(
        error.starts_with("RequiresAuth: AccountAuthExpired:"),
        "taxonomía AuthExpired sin romper el contrato RequiresAuth: {error}"
    );
    assert!(error.contains("reauthenticate"), "{error}");
    ensure_account_can_sync(&pool, account_b)
        .await
        .expect("la cuenta sana sigue sincronizando");

    let participating = active_participating_accounts(&pool)
        .await
        .expect("participación");
    assert_eq!(
        participating,
        vec![(account_b, "qobuz".to_string())],
        "el auto-sync y «sincronizar todo» excluyen la cuenta pausada"
    );
}

#[tokio::test]
async fn sin_cuentas_validas_el_servicio_no_reclama_descargas_hasta_reauth() {
    let pool = migrated_pool().await;
    let account_a = seed_account(&pool, "qobuz", "Cuenta A", "a@test.invalid").await;
    let account_b = seed_account(&pool, "qobuz", "Cuenta B", "b@test.invalid").await;
    let queue_id = seed_queue_item(&pool, "qobuz").await;
    let worker = worker(&pool);

    // Con una hermana sana, el servicio sigue descargando con ella.
    mark_account_credentials_invalid(&pool, "qobuz", "HTTP 401 Unauthorized", Some(account_a))
        .await
        .expect("marca A");
    let claimed = worker.claim_next_item().await;
    assert!(
        claimed.is_some(),
        "la cuenta sana mantiene vivo el servicio"
    );
    assert_eq!(claimed.expect("fila reclamada").0, queue_id);
    requeue(&pool, queue_id).await;

    // Con TODAS las cuentas habilitadas inválidas, el claim se pausa sin
    // quemar un intento: la fila conserva su estado.
    mark_account_credentials_invalid(&pool, "qobuz", "HTTP 403 Forbidden", Some(account_b))
        .await
        .expect("marca B");
    assert_eq!(credential_flags(&pool, account_a).await.0, 1);
    assert_eq!(credential_flags(&pool, account_b).await.0, 1);
    assert!(
        worker.claim_next_item().await.is_none(),
        "sin cuentas válidas no se reclama"
    );
    assert_eq!(queue_status(&pool, queue_id).await, "queued");

    // Reautenticar A limpia la marca y las descargas se reanudan solas.
    sqlx::query("UPDATE accounts SET credentials_invalid = 0, invalid_reason = NULL WHERE id = ?")
        .bind(account_a)
        .execute(&pool)
        .await
        .expect("re-login simulado");
    ensure_account_can_sync(&pool, account_a)
        .await
        .expect("reautenticar reabre el sync");
    let claimed = worker
        .claim_next_item()
        .await
        .expect("reautenticar reanuda las descargas");
    assert_eq!(claimed.0, queue_id);
}

#[tokio::test]
async fn un_5xx_o_un_fallo_de_red_no_marca_ni_pausa_la_cuenta() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "qobuz", "Cuenta A", "a@test.invalid").await;
    seed_queue_item(&pool, "qobuz").await;

    for (message, expected) in [
        (
            "HTTP 503 Service Unavailable",
            AccountFailure::ProviderUnavailable,
        ),
        ("HTTP 502 Bad Gateway", AccountFailure::ProviderUnavailable),
        (
            "error sending request: connection reset",
            AccountFailure::Network,
        ),
        ("timed out after 30s", AccountFailure::Network),
    ] {
        assert_eq!(AccountFailure::classify(message), expected, "{message}");
        assert!(expected.is_retryable(), "{message}");
        assert!(!expected.pauses_account(), "{message}");
        assert!(
            matches!(expected.disposition(1), AccountDisposition::RetryAfter(_)),
            "{message}"
        );
    }

    // Ninguna de esas clases toca la cuenta: la puerta de sync sigue abierta
    // y el claim de descargas sigue reclamando.
    assert_eq!(credential_flags(&pool, account_id).await.0, 0);
    ensure_account_can_sync(&pool, account_id)
        .await
        .expect("un 5xx no pausa el sync");
    assert!(
        worker(&pool).claim_next_item().await.is_some(),
        "un 5xx no pausa las descargas"
    );
}

#[test]
fn la_politica_de_backoff_distingue_pausa_de_reintento() {
    assert_eq!(
        AccountFailure::ProviderUnavailable.disposition(1),
        AccountDisposition::RetryAfter(std::time::Duration::from_secs(BACKOFF_BASE_SECS))
    );
    assert_eq!(
        AccountFailure::Network.disposition(2),
        AccountDisposition::RetryAfter(std::time::Duration::from_secs(BACKOFF_BASE_SECS * 2))
    );
    assert_eq!(
        AccountFailure::ProviderUnavailable.disposition(99),
        AccountDisposition::RetryAfter(std::time::Duration::from_secs(BACKOFF_MAX_SECS))
    );
    assert_eq!(
        AccountFailure::AuthExpired.disposition(1),
        AccountDisposition::PauseForReauth
    );
    assert_eq!(
        AccountFailure::Permanent.disposition(1),
        AccountDisposition::RecordGap
    );
}

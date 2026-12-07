//! Reconectar una cuenta existente sin duplicar (issue #94, ADR-0007 decisión 13).
//!
//! Al completar un login, la cuenta ya conectada se reconoce primero por
//! `external_user_id` y después por email normalizado: se actualiza y el
//! resultado dice `reconnected` y por qué identidad casó. Un usuario distinto
//! del mismo servicio se añade como cuenta nueva y el resultado dice `added`.
//! La UI lee esos dos campos para explicar cuál de los dos casos ocurrió.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use syncify_tauri_lib::commands::auth::{upsert_service_account_resolved, AccountMatch};

async fn setup_test_db() -> SqlitePool {
    let _ = syncify_tauri_lib::crypto::init_crypto([94u8; 32]);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory pool");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations apply");
    pool
}

async fn service_id(pool: &SqlitePool, name: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("service seeded by migrations")
}

async fn account_count(pool: &SqlitePool, service: &str) -> i64 {
    let svc = service_id(pool, service).await;
    sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE service_id = ?")
        .bind(svc)
        .fetch_one(pool)
        .await
        .expect("count")
}

async fn stored_credentials(pool: &SqlitePool, account_id: i64) -> String {
    let encrypted: String =
        sqlx::query_scalar("SELECT credentials_json FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(pool)
            .await
            .expect("credentials");
    encrypted
}

#[tokio::test]
async fn same_external_user_id_reconnects_the_existing_account() {
    let pool = setup_test_db().await;
    let svc = service_id(&pool, "tidal").await;

    let first =
        upsert_service_account_resolved(&pool, svc, "Ana", None, Some("tid-1"), "enc_1", None)
            .await
            .expect("first login");
    assert_eq!(first.matched_by, None);
    assert_eq!(first.outcome(), "added");

    let again =
        upsert_service_account_resolved(&pool, svc, "Ana", None, Some(" tid-1 "), "enc_2", None)
            .await
            .expect("relogin");
    assert_eq!(again.account_id, first.account_id, "same row, no duplicate");
    assert_eq!(again.matched_by, Some(AccountMatch::ExternalUserId));
    assert_eq!(again.outcome(), "reconnected");
    assert_eq!(account_count(&pool, "tidal").await, 1);
    assert_eq!(stored_credentials(&pool, first.account_id).await, "enc_2");
}

#[tokio::test]
async fn a_different_user_of_the_same_service_is_added_as_a_new_account() {
    let pool = setup_test_db().await;
    let svc = service_id(&pool, "spotify").await;

    let ana = upsert_service_account_resolved(
        &pool,
        svc,
        "Ana",
        Some("ana@example.com"),
        Some("sp-ana"),
        "enc_ana",
        None,
    )
    .await
    .expect("ana");
    let bea = upsert_service_account_resolved(
        &pool,
        svc,
        "Bea",
        Some("bea@example.com"),
        Some("sp-bea"),
        "enc_bea",
        None,
    )
    .await
    .expect("bea");

    assert_ne!(bea.account_id, ana.account_id);
    assert_eq!(bea.matched_by, None);
    assert_eq!(bea.outcome(), "added");
    assert_eq!(account_count(&pool, "spotify").await, 2);
    assert_eq!(
        stored_credentials(&pool, ana.account_id).await,
        "enc_ana",
        "the other account keeps its own credentials"
    );
}

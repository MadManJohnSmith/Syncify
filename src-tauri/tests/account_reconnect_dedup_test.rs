//! Reconectar una cuenta existente sin duplicar (issue #94, ADR-0007 decisión 13).
//!
//! Al completar un login, la cuenta ya conectada se reconoce primero por
//! `external_user_id` y después por email normalizado: se actualiza y el
//! resultado dice `reconnected` y por qué identidad casó. Un usuario distinto
//! del mismo servicio se añade como cuenta nueva y el resultado dice `added`.
//! La UI lee esos dos campos para explicar cuál de los dos casos ocurrió.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use syncify_tauri_lib::commands::auth::{
    save_auth_result, upsert_service_account_resolved, AccountMatch,
};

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
async fn same_normalized_email_reconnects_the_existing_account() {
    let pool = setup_test_db().await;
    let svc = service_id(&pool, "qobuz").await;

    let first = upsert_service_account_resolved(
        &pool,
        svc,
        "Ana",
        Some("ana@example.com"),
        None,
        "enc_1",
        None,
    )
    .await
    .expect("first login");
    assert!(!first.reconnected());

    let again = upsert_service_account_resolved(
        &pool,
        svc,
        "Ana",
        Some("  ANA@Example.com "),
        None,
        "enc_2",
        None,
    )
    .await
    .expect("relogin");
    assert_eq!(again.account_id, first.account_id);
    assert_eq!(again.matched_by, Some(AccountMatch::Email));
    assert_eq!(account_count(&pool, "qobuz").await, 1);
    assert_eq!(stored_credentials(&pool, first.account_id).await, "enc_2");
}

#[tokio::test]
async fn email_match_fills_the_missing_external_user_id_without_duplicating() {
    // Una cuenta guardada antes de 0089 tiene email y no user_id: el primer
    // login que trae ambos la reconoce por email y le rellena el user_id.
    let pool = setup_test_db().await;
    let svc = service_id(&pool, "spotify").await;

    let legacy = upsert_service_account_resolved(
        &pool,
        svc,
        "Ana",
        Some("ana@example.com"),
        None,
        "enc_1",
        None,
    )
    .await
    .expect("legacy row");

    let relogin = upsert_service_account_resolved(
        &pool,
        svc,
        "Ana",
        Some("ana@example.com"),
        Some("sp-ana"),
        "enc_2",
        None,
    )
    .await
    .expect("relogin");
    assert_eq!(relogin.account_id, legacy.account_id);
    assert_eq!(relogin.matched_by, Some(AccountMatch::Email));

    let external: Option<String> =
        sqlx::query_scalar("SELECT external_user_id FROM accounts WHERE id = ?")
            .bind(legacy.account_id)
            .fetch_one(&pool)
            .await
            .expect("row");
    assert_eq!(external.as_deref(), Some("sp-ana"));

    // A partir de ahí el user_id basta, aunque cambie el email en el proveedor.
    let renamed = upsert_service_account_resolved(
        &pool,
        svc,
        "Ana",
        Some("ana.new@example.com"),
        Some("sp-ana"),
        "enc_3",
        None,
    )
    .await
    .expect("email changed at provider");
    assert_eq!(renamed.account_id, legacy.account_id);
    assert_eq!(renamed.matched_by, Some(AccountMatch::ExternalUserId));
    assert_eq!(account_count(&pool, "spotify").await, 1);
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

#[tokio::test]
async fn the_saved_login_result_tells_the_ui_which_case_happened() {
    let pool = setup_test_db().await;
    let login = |user_id: &str| {
        serde_json::json!({
            "access_token": "fake-tidal-access",
            "refresh_token": "fake-tidal-refresh",
            "user_id": user_id,
        })
    };

    let first = save_auth_result("tidal", login("424242"), &pool)
        .await
        .expect("first login");
    let first = first.data.expect("saved data");
    assert_eq!(first["account_outcome"], "added");
    assert!(first["matched_by"].is_null());
    let account_id = first["account_id"].as_i64().expect("account id");

    let again = save_auth_result("tidal", login("424242"), &pool)
        .await
        .expect("relogin");
    let again = again.data.expect("saved data");
    assert_eq!(again["account_outcome"], "reconnected");
    assert_eq!(again["matched_by"], "external_user_id");
    assert_eq!(again["account_id"].as_i64(), Some(account_id));

    let other = save_auth_result("tidal", login("515151"), &pool)
        .await
        .expect("another user");
    let other = other.data.expect("saved data");
    assert_eq!(other["account_outcome"], "added");
    assert_ne!(other["account_id"].as_i64(), Some(account_id));
    assert_eq!(account_count(&pool, "tidal").await, 2);
}

#[tokio::test]
async fn a_login_without_identity_reports_the_reused_account() {
    // Deezer no devuelve identidad: se conserva el fallback monocuenta y el
    // resultado lo dice, sin fingir que casó por id o por email.
    let pool = setup_test_db().await;
    let arl = "x".repeat(150);
    let payload = || serde_json::json!({ "arl": arl, "access_token": arl });

    let first = save_auth_result("deezer", payload(), &pool)
        .await
        .expect("first")
        .data
        .expect("data");
    assert_eq!(first["account_outcome"], "added");

    let again = save_auth_result("deezer", payload(), &pool)
        .await
        .expect("again")
        .data
        .expect("data");
    assert_eq!(again["account_outcome"], "reconnected");
    assert_eq!(again["matched_by"], "no_identity");
    assert_eq!(again["account_id"], first["account_id"]);
    assert_eq!(account_count(&pool, "deezer").await, 1);
}

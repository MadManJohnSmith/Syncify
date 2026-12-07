//! Sprint S186 «Qobuz auth hotfix» — pruebas de regresión.
//!
//! Cadena demostrada con evidencia de BD/logs del propietario
//! (syncify-dev.log:282786/:283332, accounts row id=5):
//!   el login por navegador captura sesión SIN token de API
//!   («didn't yield token from XHR headers», «JS fetch error»)
//!   → el puente devuelve success con user_auth_token=null + usuario/contraseña
//!   → start_auth_and_save guarda la fila activa SIN token
//!   → perform_get_service_auth_status trata user/pass como connected_valid
//!   → el dispatch de sync exigía token y fallaba SIEMPRE con
//!     «RequiresAuth: Qobuz user auth token missing in credentials»
//!   → la UI etiqueta todo requires_auth como «Token expirado».
//!
//! El pipeline de DESCARGA ya auto-logueaba con usuario/contraseña
//! (download/qobuz.rs); sync no. Estos tests fijan el contrato corregido:
//! 1. Sin token pero con usuario/contraseña: auto-login y PERSISTENCIA del
//!    token fresco en ESA fila (mismo contrato de escritor único que S185).
//! 2. Email-distinto: upsert deja exactamente una fila activa utilizable.
//! 3. Los artefactos de consola pegados como contraseña se rechazan.

use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::{
    is_plausible_qobuz_credential_value, resolve_qobuz_user_auth_token_with, upsert_service_account,
};
use syncify_tauri_lib::crypto;

async fn setup_test_db() -> sqlx::SqlitePool {
    let _ = crypto::init_crypto([186u8; 32]);

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");

    pool
}

async fn qobuz_service_id(pool: &sqlx::SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .expect("qobuz service seeded by migrations")
}

/// Fila Qobuz con credenciales cifradas; reproduce el payload forense real
/// (claves presentes con null incluido) cuando `credentials_json` lo pide.
async fn insert_qobuz_account(
    pool: &sqlx::SqlitePool,
    email: Option<&str>,
    credentials_json: &str,
    credentials_invalid: bool,
) -> i64 {
    let encrypted = crypto::encrypt(credentials_json).expect("encrypt succeeds");
    sqlx::query_scalar(
        r#"INSERT INTO accounts (service_id, display_name, email, credentials_json,
                                 credentials_invalid, invalid_reason, last_auth_error, is_active)
           VALUES (?, 'S186 Tester', ?, ?, ?, NULL, NULL, 1)
           RETURNING id"#,
    )
    .bind(qobuz_service_id(pool).await)
    .bind(email)
    .bind(&encrypted)
    .bind(credentials_invalid as i64)
    .fetch_one(pool)
    .await
    .expect("account insert succeeds")
}

async fn stored_credentials_json(pool: &sqlx::SqlitePool, account_id: i64) -> String {
    let encrypted: String =
        sqlx::query_scalar("SELECT credentials_json FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(pool)
            .await
            .expect("account row exists");
    crypto::decrypt(&encrypted).expect("decrypt succeeds")
}

fn ok_login(
    token: &'static str,
) -> impl Fn(String, String) -> std::future::Ready<Result<String, String>> {
    move |_u, _p| std::future::ready(Ok(token.to_string()))
}

/// Payload que replica EXACTAMENTE la fila envenenada del propietario:
/// tokens null + usuario real + "contraseña" que es un error de consola.
fn poisoned_owner_payload() -> serde_json::Value {
    serde_json::json!({
        "user_id": "rB8kTGqMtbqn8wfcvfcfAg==",
        "user_auth_token": null,
        "auth_token": null,
        "display_name": "rB8kTGqMtbqn8wfcvfcfAg==",
        "username": "owner@example.com",
        "password": "[Error] [Tauri] Command \"sync_service\" failed"
    })
}

#[tokio::test]
async fn test_s186_sync_autologin_with_stored_credentials_persists_fresh_token() {
    let pool = setup_test_db().await;

    // Payload forense: tokens null, usuario/contraseña presentes (reales esta vez).
    let creds = poisoned_owner_payload();
    let creds = serde_json::json!({
        "user_id": creds["user_id"],
        "user_auth_token": null,
        "auth_token": null,
        "display_name": creds["display_name"],
        "username": "owner@example.com",
        "password": "RealCorrectPassword42",
    });
    let account_id = insert_qobuz_account(&pool, None, &creds.to_string(), false).await;

    let fresh = resolve_qobuz_user_auth_token_with(
        &pool,
        account_id,
        &creds,
        ok_login("fresh_auto_login_token_abcd1234"),
    )
    .await
    .expect("auto-login fallback resolves a fresh token");

    assert_eq!(fresh, "fresh_auto_login_token_abcd1234");

    let persisted: serde_json::Value =
        serde_json::from_str(&stored_credentials_json(&pool, account_id).await)
            .expect("persisted credentials stay valid JSON");
    assert_eq!(
        persisted["user_auth_token"].as_str(),
        Some("fresh_auto_login_token_abcd1234"),
        "fresh token must be persisted for later syncs/downloads"
    );
    assert_eq!(persisted["auth_token"], persisted["user_auth_token"]);
    assert_eq!(
        persisted["username"].as_str(),
        Some("owner@example.com"),
        "pre-existing fields must be preserved by the whole-payload replace"
    );
    assert_eq!(
        persisted["display_name"].as_str(),
        Some("rB8kTGqMtbqn8wfcvfcfAg=="),
        "non-credential metadata survives the refresh"
    );

    let flags: i64 =
        sqlx::query_scalar("SELECT COALESCE(credentials_invalid, 0) FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(&pool)
            .await
            .expect("row exists");
    assert_eq!(flags, 0, "refreshed credentials are clean");
}

#[tokio::test]
async fn test_s186_email_distinct_login_leaves_single_usable_active_row() {
    let pool = setup_test_db().await;
    let service_id = qobuz_service_id(&pool).await;

    let encrypted_a =
        crypto::encrypt(r#"{"user_auth_token":"stale_old_row_token_999999"}"#).unwrap();
    sqlx::query(
        r#"INSERT INTO accounts (service_id, display_name, email, credentials_json, credentials_invalid, is_active)
           VALUES (?, 'Old', 'a@example.com', ?, 1, 1)"#,
    )
    .bind(service_id)
    .bind(&encrypted_a)
    .execute(&pool)
    .await
    .expect("insert row A");

    let encrypted_b =
        crypto::encrypt(r#"{"user_auth_token":null,"username":"b@example.com","password":"pw_b"}"#)
            .unwrap();
    sqlx::query(
        r#"INSERT INTO accounts (service_id, display_name, email, credentials_json, credentials_invalid, is_active)
           VALUES (?, 'New', 'b@example.com', ?, 0, 1)"#,
    )
    .bind(service_id)
    .bind(&encrypted_b)
    .execute(&pool)
    .await
    .expect("insert row B");

    // Re-login con el email B: debe activar/limpiar B y desactivar A. A conserva sus
    // flags (multi-cuenta: solo se desactiva; su requires_auth se preserva).
    upsert_service_account(
        &pool,
        service_id,
        "New Login",
        Some("b@example.com"),
        None,
        &crypto::encrypt(r#"{"user_auth_token":"brand_new_login_token_424242"}"#).unwrap(),
        None,
    )
    .await
    .expect("upsert succeeds");

    let rows: Vec<(String, i64, String)> = sqlx::query_as(
        r#"SELECT IFNULL(email,''), is_active, credentials_json FROM accounts a
           JOIN services s ON s.id = a.service_id
           WHERE s.name = 'qobuz' ORDER BY a.id"#,
    )
    .fetch_all(&pool)
    .await
    .expect("rows exist");

    assert_eq!(rows.len(), 2);
    let active_rows: Vec<&(String, i64, String)> =
        rows.iter().filter(|(_, active, _)| *active == 1).collect();
    assert_eq!(
        active_rows.len(),
        1,
        "exactly one usable active row after reconnect, got: {rows:?}"
    );
    assert_eq!(active_rows[0].0, "b@example.com");
    assert!(
        crypto::decrypt(&active_rows[0].2)
            .unwrap()
            .contains("brand_new_login_token_424242"),
        "active row carries the fresh login credentials"
    );

    // La fila seleccionable por sync (ORDER BY id DESC LIMIT 1 WHERE is_active=1) resuelve.
    let (sel_id, sel_json): (i64, String) = sqlx::query_as(
        r#"SELECT a.id, a.credentials_json FROM accounts a
           JOIN services s ON s.id = a.service_id
           WHERE s.name = 'qobuz' AND a.is_active = 1
           ORDER BY a.id DESC LIMIT 1"#,
    )
    .fetch_one(&pool)
    .await
    .expect("sync-selectable row exists");

    let sel_creds: serde_json::Value =
        serde_json::from_str(&crypto::decrypt(&sel_json).unwrap()).expect("valid JSON");
    let resolved = resolve_qobuz_user_auth_token_with(&pool, sel_id, &sel_creds, |_, _| {
        std::future::ready(Err("must_not_be_called".to_string()))
    })
    .await
    .expect("freshly connected row is instantly usable by sync");
    assert_eq!(resolved, "brand_new_login_token_424242");
}

#[tokio::test]
async fn test_s186_console_artifact_password_never_qualifies() {
    let pool = setup_test_db().await;

    let artifact = "[Error] [Tauri] Command \"sync_service\" failed: – \"RequiresAuth: Qobuz user auth token missing in credentials\"";
    assert!(!is_plausible_qobuz_credential_value(artifact));
    assert!(!is_plausible_qobuz_credential_value("[Errno 11] whatever"));
    assert!(!is_plausible_qobuz_credential_value("login failed: boom"));
    assert!(!is_plausible_qobuz_credential_value(""));
    assert!(!is_plausible_qobuz_credential_value(&"x".repeat(200)));

    assert!(is_plausible_qobuz_credential_value("S3cure-Passw0rd!"));
    assert!(is_plausible_qobuz_credential_value("plainpassword"));
    assert!(is_plausible_qobuz_credential_value(
        "alansalasctf@gmail.com"
    ));

    // La fila envenenada real NO puede auto-loguearse: el resolver la rechaza
    // en seco (sin round-trip) con un mensaje accionable.
    let poisoned = poisoned_owner_payload();
    let account_id = insert_qobuz_account(&pool, None, &poisoned.to_string(), false).await;
    let err = resolve_qobuz_user_auth_token_with(&pool, account_id, &poisoned, |_, _| {
        std::future::ready(Ok("token_from_bad_password_12345".to_string()))
    })
    .await
    .expect_err("poisoned password cannot produce a working account silently");

    assert!(
        err.contains("no usable username/password fallback"),
        "implausible credentials must be rejected before any network attempt, got: {err}"
    );
}

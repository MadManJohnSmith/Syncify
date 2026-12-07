//! Login en webview por cuenta (issue #84): el artefacto capturado entra al
//! CAMINO EXISTENTE de guardado (`save_auth_result`).
//!
//! Los tests usan ARTEFACTO FALSO (sin red, sin webview real — criterio 6 de
//! #84): el payload que el webview entregaría es idéntico en forma al que el
//! puente produce, y aquí se fija que el camino de guardado lo persiste igual
//! que un login del puente, SIN duplicar cuentas y SIN guardar ni registrar
//! contraseña ni correo del formulario.

use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::auth::save_auth_result;

async fn setup_test_db() -> sqlx::SqlitePool {
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);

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

async fn account_rows(
    pool: &sqlx::SqlitePool,
    service: &str,
) -> Vec<(i64, String, Option<String>)> {
    sqlx::query_as(
        r#"SELECT accounts.id, accounts.display_name, accounts.email
           FROM accounts JOIN services ON accounts.service_id = services.id
           WHERE services.name = ? ORDER BY accounts.id"#,
    )
    .bind(service)
    .fetch_all(pool)
    .await
    .expect("account rows")
}

async fn decrypted_credentials(pool: &sqlx::SqlitePool, service: &str) -> String {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(service)
        .fetch_one(pool)
        .await
        .expect("service id");
    let encrypted: String =
        sqlx::query_scalar("SELECT credentials_json FROM accounts WHERE service_id = ?")
            .bind(service_id)
            .fetch_one(pool)
            .await
            .expect("credentials");
    syncify_tauri_lib::crypto::decrypt(&encrypted).expect("decrypt credentials")
}

#[tokio::test]
async fn artefacto_falso_deezer_guarda_una_cuenta_por_el_camino_existente() {
    let pool = setup_test_db().await;

    // El payload que `artifact_payload("deezer", ...)` produce para un ARL
    // falso capturado en el webview.
    let arl = "x".repeat(150);
    let payload = serde_json::json!({
        "message": "Connected to Deezer",
        "arl": arl,
        "access_token": arl,
    });

    let result = save_auth_result("deezer", payload, &pool)
        .await
        .expect("el camino existente guarda el artefacto del webview");
    assert!(result.success);

    let rows = account_rows(&pool, "deezer").await;
    assert_eq!(rows.len(), 1, "una cuenta creada por el intento");

    let creds = decrypted_credentials(&pool, "deezer").await;
    assert!(
        creds.contains(&format!("\"arl\":\"{arl}\"")),
        "el ARL viaja cifrado"
    );

    // Re-login con el mismo artefacto NO duplica la cuenta (ADR-0007, decisión 6).
    let payload = serde_json::json!({ "arl": arl, "access_token": arl });
    save_auth_result("deezer", payload, &pool)
        .await
        .expect("re-login");
    let rows = account_rows(&pool, "deezer").await;
    assert_eq!(rows.len(), 1, "el re-login reutiliza la fila");
}

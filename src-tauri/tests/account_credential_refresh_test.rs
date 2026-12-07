//! Issue #95 — refresco de credenciales: proactivo con vencimiento y reactivo
//! al 401/403.
//!
//! Contrato: ADR-0007 decisiones 12 y 14. Todos los tests usan reloj falso
//! (`now` inyectado) y transportes falsos con tokens fabricados: cero red.
//! Las bases son `:memory:` completamente migradas (la puerta de integridad
//! de sqlx aplica).
//!
//! Criterios del issue cubiertos aquí:
//! - Con vencimiento conocido, se refresca antes de usar la credencial.
//! - Sin vencimiento conocido, se refresca al primer 401/403.
//! - Un refresco fallido marca reautenticación y no reintenta en bucle.
//! - El refresco no duplica cuentas ni pierde el artefacto anterior si falla.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use syncify_tauri_lib::commands::account_refresh::{
    handle_credential_rejection, refresh_account_credential, tidal_refresh_payload,
    CredentialRefreshTransport, RefreshError, RefreshOutcome, RejectionOutcome,
};
use syncify_tauri_lib::crypto;

/// Reloj falso compartido: una época arbitraria y estable.
const NOW: i64 = 1_800_000_000;

/// Transporte falso: cuenta los intentos y devuelve el resultado programado.
/// La clave determinista de la suite: el número de llamadas es la evidencia
/// de que no hay bucle de reintentos.
struct FakeTransport {
    outcome: Result<serde_json::Value, RefreshError>,
    calls: AtomicUsize,
}

impl FakeTransport {
    fn ok(payload: serde_json::Value) -> Self {
        Self {
            outcome: Ok(payload),
            calls: AtomicUsize::new(0),
        }
    }

    fn err(error: RefreshError) -> Self {
        Self {
            outcome: Err(error),
            calls: AtomicUsize::new(0),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl CredentialRefreshTransport for FakeTransport {
    fn refresh<'a>(
        &'a self,
        _db: &'a sqlx::SqlitePool,
        _service: &'a str,
        _account_id: i64,
        _creds: &'a serde_json::Value,
    ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, RefreshError>> + Send + 'a>> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.outcome.clone()
        })
    }
}

async fn setup_db() -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones completas");
    pool
}

async fn service_id(pool: &Pool<Sqlite>, service: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(service)
        .fetch_one(pool)
        .await
        .expect("servicio sembrado por las migraciones")
}

/// Inserta una cuenta con el payload de credenciales ya CIFRADO.
/// `creds_json = None` deja la columna a NULL (cuenta sin sesión).
async fn insert_account(
    pool: &Pool<Sqlite>,
    service: &str,
    creds: Option<&serde_json::Value>,
) -> i64 {
    let sid = service_id(pool, service).await;
    let encrypted = creds.map(|payload| {
        crypto::encrypt(&payload.to_string()).expect("cifrado de credenciales de prueba")
    });
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email, is_active, credentials_json) \
         VALUES (?, ?, ?, 1, ?) RETURNING id",
    )
    .bind(sid)
    .bind(format!("Cuenta {service}"))
    .bind(format!("acct-{service}@example.invalid"))
    .bind(&encrypted)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada")
}

async fn stored_credentials(pool: &Pool<Sqlite>, account_id: i64) -> Option<serde_json::Value> {
    let encrypted: Option<String> =
        sqlx::query_scalar("SELECT credentials_json FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(pool)
            .await
            .expect("fila de cuenta");
    encrypted.map(|blob| {
        let plain = crypto::decrypt(&blob).expect("credencial legible");
        serde_json::from_str(&plain).expect("credencial JSON")
    })
}

async fn blob_credentials(pool: &Pool<Sqlite>, account_id: i64) -> Option<String> {
    sqlx::query_scalar("SELECT credentials_json FROM accounts WHERE id = ?")
        .bind(account_id)
        .fetch_one(pool)
        .await
        .expect("fila de cuenta")
}

async fn invalid_flag(pool: &Pool<Sqlite>, account_id: i64) -> bool {
    let flag: i64 =
        sqlx::query_scalar("SELECT IFNULL(credentials_invalid, 0) FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(pool)
            .await
            .expect("fila de cuenta");
    flag != 0
}

async fn invalid_reason(pool: &Pool<Sqlite>, account_id: i64) -> Option<String> {
    sqlx::query_scalar("SELECT invalid_reason FROM accounts WHERE id = ?")
        .bind(account_id)
        .fetch_one(pool)
        .await
        .expect("fila de cuenta")
}

async fn account_count(pool: &Pool<Sqlite>, service: &str) -> i64 {
    let sid = service_id(pool, service).await;
    sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE service_id = ?")
        .bind(sid)
        .fetch_one(pool)
        .await
        .expect("recuento de cuentas")
}

// ═══════════════════════════════════════════════════════
// Criterio 1: con vencimiento conocido, se refresca antes de usar
// ═══════════════════════════════════════════════════════

#[tokio::test]
async fn con_vencimiento_vencido_se_refresca_antes_de_usar() {
    let _ = crypto::init_crypto([95u8; 32]);
    let pool = setup_db().await;
    let account = insert_account(
        &pool,
        "spotify",
        Some(&serde_json::json!({
            "access_token": "viejo",
            "refresh_token": "rt",
            "expires_at": NOW - 10,
        })),
    )
    .await;

    let transport = FakeTransport::ok(serde_json::json!({
        "token_type": "Bearer",
        "access_token": "nuevo",
        "refresh_token": "rt",
        "expires_at": NOW + 3600,
    }));

    let outcome = refresh_account_credential(&pool, "spotify", account, &transport, NOW)
        .await
        .expect("refresco proactivo");

    assert_eq!(outcome, RefreshOutcome::Refreshed);
    assert_eq!(transport.call_count(), 1);

    let creds = stored_credentials(&pool, account)
        .await
        .expect("credencial");
    assert_eq!(creds["access_token"], "nuevo");
    assert_eq!(creds["expires_at"], NOW + 3600);
    assert!(
        !invalid_flag(&pool, account).await,
        "refresco exitoso no marca"
    );
}

// ═══════════════════════════════════════════════════════
// Criterio 2: sin vencimiento conocido, se refresca al primer 401/403
// ═══════════════════════════════════════════════════════

#[tokio::test]
async fn sin_vencimiento_se_refresca_al_primer_401() {
    let _ = crypto::init_crypto([95u8; 32]);
    let pool = setup_db().await;
    let account = insert_account(
        &pool,
        "soundcloud",
        Some(&serde_json::json!({ "oauth_token": "sc-viejo" })),
    )
    .await;

    let transport = FakeTransport::ok(serde_json::json!({ "oauth_token": "sc-nuevo" }));
    let outcome = handle_credential_rejection(
        &pool,
        "soundcloud",
        account,
        401,
        &transport,
        "HTTP 401: token rejected",
    )
    .await
    .expect("refresco reactivo");

    assert_eq!(outcome, RejectionOutcome::Refreshed);
    assert_eq!(transport.call_count(), 1, "un intento en el PRIMER rechazo");
    assert!(!invalid_flag(&pool, account).await);

    let creds = stored_credentials(&pool, account)
        .await
        .expect("credencial");
    assert_eq!(creds["oauth_token"], "sc-nuevo");
}

// ═══════════════════════════════════════════════════════
// Criterio 3: un refresco fallido marca reautenticación y no reintenta
// ═══════════════════════════════════════════════════════

#[tokio::test]
async fn refresco_reactivo_rechazado_marca_reautenticacion_sin_bucle() {
    let _ = crypto::init_crypto([95u8; 32]);
    let pool = setup_db().await;
    let account = insert_account(
        &pool,
        "soundcloud",
        Some(&serde_json::json!({ "oauth_token": "sc-viejo" })),
    )
    .await;
    let original = blob_credentials(&pool, account)
        .await
        .expect("blob original");

    let transport = FakeTransport::err(RefreshError::ProviderRejected(
        "invalid_grant: refresh token rejected".to_string(),
    ));
    let outcome =
        handle_credential_rejection(&pool, "soundcloud", account, 401, &transport, "HTTP 401")
            .await
            .expect("manejo reactivo");

    assert_eq!(outcome, RejectionOutcome::MarkedForReauth);
    assert_eq!(transport.call_count(), 1);
    assert!(invalid_flag(&pool, account).await);
    assert!(invalid_reason(&pool, account).await.is_some());

    // El artefacto anterior NO se pierde: el fallo no escribe credenciales.
    assert_eq!(
        blob_credentials(&pool, account)
            .await
            .expect("blob tras fallo"),
        original,
        "el payload cifrado queda intacto tras el fallo"
    );

    // Segunda llamada con la cuenta ya marcada: sin intento nuevo (no bucle).
    let second =
        handle_credential_rejection(&pool, "soundcloud", account, 401, &transport, "HTTP 401")
            .await
            .expect("segunda llamada");
    assert_eq!(second, RejectionOutcome::AlreadyMarked);
    assert_eq!(
        transport.call_count(),
        1,
        "la cuenta marcada no recibe más intentos"
    );
}

/// Un fallo TEMPORAL (red, 5xx) NO marca la cuenta (decisión 12): una caída
/// del proveedor no es una credencial inválida, y el próximo uso reintenta.
#[tokio::test]
async fn fallo_temporal_no_marca_la_cuenta() {
    let _ = crypto::init_crypto([95u8; 32]);
    let pool = setup_db().await;
    let account = insert_account(
        &pool,
        "spotify",
        Some(&serde_json::json!({
            "access_token": "viejo",
            "refresh_token": "rt",
            "expires_at": NOW - 10,
        })),
    )
    .await;

    let transport = FakeTransport::err(RefreshError::Transient(
        "Refresh request failed: connection refused".to_string(),
    ));
    let outcome = refresh_account_credential(&pool, "spotify", account, &transport, NOW)
        .await
        .expect("refresco proactivo");

    assert_eq!(outcome, RefreshOutcome::RetryLater);
    assert!(!invalid_flag(&pool, account).await, "sin marca por caída");

    // El próximo uso reintenta de verdad: sin latch que lo impida.
    let second = refresh_account_credential(&pool, "spotify", account, &transport, NOW)
        .await
        .expect("segundo intento");
    assert_eq!(second, RefreshOutcome::RetryLater);
    assert_eq!(transport.call_count(), 2, "el fallo temporal no enlaza");
}

// ═══════════════════════════════════════════════════════
// Criterio 4: el refresco no duplica cuentas ni pierde el artefacto
// ═══════════════════════════════════════════════════════

#[tokio::test]
async fn el_refresco_no_duplica_cuentas() {
    let _ = crypto::init_crypto([95u8; 32]);
    let pool = setup_db().await;
    let account = insert_account(
        &pool,
        "spotify",
        Some(&serde_json::json!({
            "access_token": "viejo",
            "refresh_token": "rt",
            "expires_at": NOW - 10,
        })),
    )
    .await;
    let before = account_count(&pool, "spotify").await;

    let transport = FakeTransport::ok(serde_json::json!({
        "token_type": "Bearer",
        "access_token": "nuevo",
        "refresh_token": "rt",
        "expires_at": NOW + 3600,
    }));
    refresh_account_credential(&pool, "spotify", account, &transport, NOW)
        .await
        .expect("refresco");

    assert_eq!(
        account_count(&pool, "spotify").await,
        before,
        "misma fila, sin duplicado"
    );
    let stored = stored_credentials(&pool, account)
        .await
        .expect("credencial");
    assert_eq!(
        stored["access_token"], "nuevo",
        "la MISMA fila recibió el token nuevo"
    );
}

/// La persistencia por fusión conserva campos que el transporte no conoce
/// (el `session_id` de Tidal debe sobrevivir al refresco).
#[tokio::test]
async fn el_payload_persistido_conserva_campos_ajenos_al_refresco() {
    let _ = crypto::init_crypto([95u8; 32]);
    let pool = setup_db().await;
    let account = insert_account(
        &pool,
        "tidal",
        Some(&serde_json::json!({
            "access_token": "viejo",
            "refresh_token": "rt",
            "token_expiry": (NOW - 10) as f64,
            "session_id": "sesion-viva",
            "username": "cuenta",
        })),
    )
    .await;

    // El transporte falso simula el transporte de producción de Tidal:
    // fusiona el struct actualizado sobre el payload actual.
    struct TidalFakeTransport {
        new_token_expiry: f64,
        calls: AtomicUsize,
    }
    impl CredentialRefreshTransport for TidalFakeTransport {
        fn refresh<'a>(
            &'a self,
            _db: &'a sqlx::SqlitePool,
            _service: &'a str,
            _account_id: i64,
            creds: &'a serde_json::Value,
        ) -> Pin<Box<dyn Future<Output = Result<serde_json::Value, RefreshError>> + Send + 'a>>
        {
            Box::pin(async move {
                self.calls.fetch_add(1, Ordering::SeqCst);
                let updated = syncify_tidal_downloader::TidalGuiCredentials {
                    access_token: "tidal-nuevo".to_string(),
                    refresh_token: Some("rt".to_string()),
                    token_expiry: Some(self.new_token_expiry),
                    expires_at: None,
                    expires_in: None,
                    user_id: None,
                    country_code: None,
                    client_id: None,
                    client_secret: None,
                    session_id: None,
                };
                tidal_refresh_payload(creds, &updated).map_err(RefreshError::Transient)
            })
        }
    }

    let transport = TidalFakeTransport {
        new_token_expiry: (NOW + 14400) as f64,
        calls: AtomicUsize::new(0),
    };
    let outcome = refresh_account_credential(&pool, "tidal", account, &transport, NOW)
        .await
        .expect("refresco proactivo tidal");

    assert_eq!(outcome, RefreshOutcome::Refreshed);
    let creds = stored_credentials(&pool, account)
        .await
        .expect("credencial");
    assert_eq!(creds["access_token"], "tidal-nuevo");
    assert_eq!(creds["token_expiry"], (NOW + 14400) as f64);
    assert_eq!(
        creds["session_id"], "sesion-viva",
        "el session_id sobrevive"
    );
    assert_eq!(creds["username"], "cuenta");
}

// ═══════════════════════════════════════════════════════
// Bordes: status no credencial, cuenta ya marcada, credenciales rotas
// ═══════════════════════════════════════════════════════

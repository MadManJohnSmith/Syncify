//! Multi-cuenta: identidad, exclusividad y estado POR CUENTA.
//!
//! El login histórico resolvía la fila destino del servicio por `email IS ?` y,
//! si no coincidía, tomaba la fila MÁS NUEVA y le sobrescribía email y
//! credenciales. Con dos cuentas del mismo servicio eso (a) destruía por CASCADE
//! la biblioteca de la cuenta anterior y (b) hacía indistinguibles dos sesiones
//! del mismo usuario.
//!
//! Estos tests fijan el contrato nuevo:
//!  1. La identidad se resuelve por email NORMALIZADO (LOWER/TRIM) y por
//!     `external_user_id`, sin fusionar cuentas distintas.
//!  2. Sin identidad (SoundCloud con perfil fallido) no se pisa la cuenta
//!     anterior.
//!  3. Exclusividad: activar una cuenta deja EXACTAMENTE una activa por servicio.
//!  4. Desconectar es por cuenta: limpia solo esa fila y no borra su biblioteca
//!     ni sus playlists.
//!  5. Un 401 sobre la cuenta A no envenena a la B.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::sync::Arc;
use syncify_tauri_lib::commands::{
    logout_service, mark_account_credentials_invalid, set_active_account, toggle_account_active,
    upsert_service_account,
};
use syncify_tauri_lib::{crypto, worker::DownloadWorkerState, AppState, EnrichmentWorkerState};
use tauri::Manager;

async fn setup_test_db() -> SqlitePool {
    let _ = crypto::init_crypto([17u8; 32]);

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

fn create_test_app(pool: SqlitePool) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
    });
    app
}

async fn service_id(pool: &SqlitePool, name: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE LOWER(name) = LOWER(?)")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|_| panic!("service {} seeded by migrations", name))
}

/// Inserta una cuenta directamente (sin pasar por el login) para preparar
/// escenarios de identidad.
async fn insert_account(
    pool: &SqlitePool,
    service: &str,
    email: Option<&str>,
    external_user_id: Option<&str>,
    is_active: bool,
) -> i64 {
    let svc = service_id(pool, service).await;
    sqlx::query_scalar(
        r#"INSERT INTO accounts (service_id, display_name, email, external_user_id, is_active, credentials_invalid)
           VALUES (?, 'Seeded', ?, ?, ?, 0) RETURNING id"#,
    )
    .bind(svc)
    .bind(email)
    .bind(external_user_id)
    .bind(if is_active { 1 } else { 0 })
    .fetch_one(pool)
    .await
    .expect("account insert")
}

async fn row_state(
    pool: &SqlitePool,
    account_id: i64,
) -> (Option<String>, Option<String>, i64, i64) {
    sqlx::query_as::<_, (Option<String>, Option<String>, i64, i64)>(
        "SELECT email, credentials_json, is_active, COALESCE(credentials_invalid, 0)
         FROM accounts WHERE id = ?",
    )
    .bind(account_id)
    .fetch_one(pool)
    .await
    .expect("row exists")
}

async fn active_ids(pool: &SqlitePool, service: &str) -> Vec<i64> {
    let svc = service_id(pool, service).await;
    sqlx::query_scalar("SELECT id FROM accounts WHERE service_id = ? AND is_active = 1 ORDER BY id")
        .bind(svc)
        .fetch_all(pool)
        .await
        .expect("actives readable")
}

// ── 1. Matching por email normalizado ──────────────────────────────────────────

#[tokio::test]
async fn test_normalized_email_revives_the_existing_row() {
    let pool = setup_test_db().await;
    let svc = service_id(&pool, "qobuz").await;
    let existing = insert_account(&pool, "qobuz", Some("user@Example.com"), None, false).await;

    let returned = upsert_service_account(
        &pool,
        svc,
        "Owner",
        Some("  USER@example.com "),
        None,
        "enc_fresh",
        None,
    )
    .await
    .expect("login con el mismo email en otra capitalización");

    assert_eq!(returned, existing, "revive SU fila, no crea otra");
    let (email, creds, active, invalid) = row_state(&pool, existing).await;
    assert_eq!(active, 1);
    assert_eq!(invalid, 0, "la fila revive con flags limpios");
    assert_eq!(creds.as_deref(), Some("enc_fresh"));
    assert_eq!(
        email.as_deref(),
        Some("user@example.com"),
        "el email se escribe normalizado"
    );

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE service_id = ?")
        .bind(svc)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1, "no se crea una cuenta duplicada");
}

// ── 2. Matching por external_user_id ──────────────────────────────────────────

/// El usuario cambió su email en el proveedor: el email nuevo no casa con nada,
/// pero el `user_id` es estable y SÍ debe revivir su fila. Sin esta búsqueda el
/// flujo caería al fallback "fila más nueva" y le pisaría email y credenciales.
#[tokio::test]
async fn test_known_user_id_wins_over_an_unknown_email() {
    let pool = setup_test_db().await;
    let svc = service_id(&pool, "qobuz").await;

    let owner = insert_account(&pool, "qobuz", Some("old@x.com"), Some("user-42"), true).await;
    let newest = insert_account(&pool, "qobuz", Some("other@x.com"), Some("user-99"), false).await;
    assert!(newest > owner);

    let returned = upsert_service_account(
        &pool,
        svc,
        "Owner",
        Some("new@x.com"),
        Some("user-42"),
        "enc_email_changed",
        None,
    )
    .await
    .expect("login con email nuevo y user_id conocido");

    assert_eq!(
        returned, owner,
        "reviva la fila del user_id, NO la más reciente"
    );
    let (email, creds, active, _) = row_state(&pool, owner).await;
    assert_eq!(email.as_deref(), Some("new@x.com"), "su email se actualiza");
    assert_eq!(creds.as_deref(), Some("enc_email_changed"));
    assert_eq!(active, 1);
    assert_eq!(
        row_state(&pool, newest).await.2,
        0,
        "la otra cuenta queda intacta y desactivada"
    );
}

#[tokio::test]
async fn soundcloud_placeholder_without_identity_does_not_overwrite_another_account() {
    let pool = setup_test_db().await;
    let svc = service_id(&pool, "soundcloud").await;
    let first = upsert_service_account(&pool, svc, "Unknown 1", None, None, "enc_first", None)
        .await
        .unwrap();
    let second = upsert_service_account(&pool, svc, "Unknown 2", None, None, "enc_second", None)
        .await
        .unwrap();
    assert_ne!(first, second);
    assert_eq!(
        row_state(&pool, first).await.1.as_deref(),
        Some("enc_first")
    );
}

// ── 3. Exclusividad ────────────────────────────────────────────────────────────

#[tokio::test]
async fn test_set_active_account_switches_and_keeps_one_active() {
    let pool = setup_test_db().await;
    let app = create_test_app(pool.clone());

    let first = insert_account(&pool, "qobuz", Some("a@x.com"), None, true).await;
    let second = insert_account(&pool, "qobuz", Some("b@x.com"), None, false).await;

    set_active_account(app.handle().clone(), app.state::<AppState>(), second)
        .await
        .expect("set_active_account");

    assert_eq!(active_ids(&pool, "qobuz").await, vec![second]);
    assert_eq!(
        row_state(&pool, first).await.2,
        0,
        "la hermana queda desactivada"
    );

    // Volver atrás también funciona y no acumula activas.
    set_active_account(app.handle().clone(), app.state::<AppState>(), first)
        .await
        .expect("switch back");
    assert_eq!(active_ids(&pool, "qobuz").await, vec![first]);

    // Un id inexistente no se inventa.
    let err = set_active_account(app.handle().clone(), app.state::<AppState>(), 999_999)
        .await
        .expect_err("unknown account must fail");
    assert!(err.contains("999999"), "el error nombra la cuenta: {}", err);

    // Desactivar la activa sí deja el servicio sin cuenta activa (documentado:
    // es la forma de "silenciar" un servicio).
    toggle_account_active(app.handle().clone(), app.state::<AppState>(), first, false)
        .await
        .expect("toggle off");
    assert!(active_ids(&pool, "qobuz").await.is_empty());

    // Reactivar vuelve a imponer la exclusividad.
    toggle_account_active(app.handle().clone(), app.state::<AppState>(), second, true)
        .await
        .expect("toggle on");
    assert_eq!(active_ids(&pool, "qobuz").await, vec![second]);
}

// ── 4. Logout por cuenta ───────────────────────────────────────────────────────

/// "Desconectar" limpia las credenciales de ESA fila y conserva la fila con su
/// biblioteca. El bridge tiene un único archivo de sesión por servicio, así que
/// con más cuentas vivas su logout se salta (no cerraría las de las demás).
#[tokio::test]
async fn test_logout_by_account_clears_only_that_row() {
    let pool = setup_test_db().await;
    let app = create_test_app(pool.clone());

    let svc = service_id(&pool, "qobuz").await;
    let first = insert_account(&pool, "qobuz", Some("a@x.com"), Some("u-a"), true).await;
    let second = insert_account(&pool, "qobuz", Some("b@x.com"), Some("u-b"), false).await;
    sqlx::query("UPDATE accounts SET credentials_json = 'enc', credentials = 'legacy_ciphertext' WHERE service_id = ?")
        .bind(svc)
        .execute(&pool)
        .await
        .unwrap();

    let result = logout_service("qobuz".to_string(), Some(first), app.state::<AppState>())
        .await
        .expect("logout por cuenta");

    let data = result.data.as_ref().expect("logout returns data");
    assert_eq!(
        data["bridge_logout_skipped"].as_bool(),
        Some(true),
        "con otra cuenta viva no se toca la sesión compartida del bridge"
    );
    assert_eq!(
        data["account_id"].as_i64(),
        Some(first),
        "el logout identifica la fila afectada"
    );
    assert_eq!(
        data["new_active_account_id"].as_i64(),
        Some(second),
        "la cuenta que acaba de perder credenciales cede la activa a la más reciente"
    );

    let (_, creds, active, invalid) = row_state(&pool, first).await;
    assert!(creds.is_none(), "las credenciales de ESA fila se limpian");
    let legacy_credentials: Option<String> =
        sqlx::query_scalar("SELECT credentials FROM accounts WHERE id = ?")
            .bind(first)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        legacy_credentials.is_none(),
        "se borra también la columna heredada"
    );
    assert_eq!(invalid, 1, "y queda marcada como requiere_auth");
    assert_eq!(
        active, 0,
        "y deja de ser la activa: el servicio no puede quedarse apuntando a una fila \
         sin credenciales (todos los resolvedores leen `is_active = 1 ORDER BY id DESC`)"
    );

    let (_, other_creds, other_active, other_invalid) = row_state(&pool, second).await;
    assert_eq!(
        other_creds.as_deref(),
        Some("enc"),
        "la otra cuenta conserva sus credenciales"
    );
    assert_eq!(other_active, 1, "y hereda el hueco de activa");
    assert_eq!(other_invalid, 0);

    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE service_id = ?")
        .bind(svc)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        total, 2,
        "desconectar NO borra filas (ni su biblioteca por CASCADE)"
    );

    let active_now = active_ids(&pool, "qobuz").await;
    assert_eq!(
        active_now,
        vec![second],
        "el logout mantiene el invariante de exactamente una activa por servicio"
    );
}

/// Desconectar la única cuenta, incluso Spotify, conserva la fila y sus
/// library_entries/playlists pero la desactiva: la selección por defecto no
/// debe resolver credenciales recién invalidadas.
#[tokio::test]
async fn test_logout_of_the_only_account_keeps_its_data_but_deactivates_it() {
    let pool = setup_test_db().await;
    let app = create_test_app(pool.clone());

    let only = insert_account(&pool, "spotify", Some("a@x.com"), Some("u-a"), true).await;
    sqlx::query("UPDATE accounts SET credentials_json = 'enc' WHERE service_id = (SELECT id FROM services WHERE name = 'spotify')")
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO tracks (title) VALUES ('Liked')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO library_entries (account_id, track_id) VALUES (?, (SELECT id FROM tracks WHERE title = 'Liked'))")
        .bind(only)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO playlists (account_id, name) VALUES (?, 'Saved playlist')")
        .bind(only)
        .execute(&pool)
        .await
        .unwrap();

    let result = logout_service("spotify".to_string(), Some(only), app.state::<AppState>())
        .await
        .expect("logout por cuenta");

    let data = result.data.as_ref().expect("logout returns data");
    assert_eq!(
        data["new_active_account_id"].as_i64(),
        None,
        "sin hermanas no hay a quién cederle la activa"
    );

    let (_, creds, active, invalid) = row_state(&pool, only).await;
    assert!(creds.is_none());
    assert_eq!(invalid, 1);
    assert_eq!(active, 0, "desconectar desactiva también la última cuenta");
    assert!(active_ids(&pool, "spotify").await.is_empty());

    let total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM accounts WHERE service_id = (SELECT id FROM services WHERE name = 'spotify')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(total, 1, "tampoco se borra la fila");
    let saved: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_entries WHERE account_id = ?")
            .bind(only)
            .fetch_one(&pool)
            .await
            .unwrap();
    let playlists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM playlists WHERE account_id = ?")
        .bind(only)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        (saved, playlists),
        (1, 1),
        "logout no dispara el CASCADE de eliminar cuenta"
    );
}

// ── 5. Estado e invalidación por cuenta ────────────────────────────────────────

/// Un 401 durante el sync de la cuenta A no puede envenenar a la B.
#[tokio::test]
async fn test_mark_credentials_invalid_by_id_leaves_the_active_sibling_alone() {
    let pool = setup_test_db().await;
    let active = insert_account(&pool, "qobuz", Some("b@x.com"), None, true).await;
    let chosen = insert_account(&pool, "qobuz", Some("a@x.com"), None, false).await;

    let affected = mark_account_credentials_invalid(
        &pool,
        "qobuz",
        "HTTP 401: User authentication required",
        Some(chosen),
    )
    .await
    .expect("marking must not fail");

    assert_eq!(affected, 1, "solo la fila elegida se marca");
    assert_eq!(row_state(&pool, chosen).await.3, 1);
    assert_eq!(
        row_state(&pool, active).await.3,
        0,
        "la cuenta activa de otro usuario no se envenena"
    );

    // Y sin account_id se conserva el comportamiento histórico (activas).
    let affected = mark_account_credentials_invalid(&pool, "qobuz", "HTTP 401", None)
        .await
        .expect("legacy path");
    assert_eq!(affected, 1, "None sigue marcando las filas ACTIVAS");
    assert_eq!(row_state(&pool, active).await.3, 1);

    // Un id de otro servicio no envenena nada.
    let tidal_account = insert_account(&pool, "tidal", Some("t@x.com"), None, true).await;
    let affected =
        mark_account_credentials_invalid(&pool, "qobuz", "HTTP 401", Some(tidal_account))
            .await
            .expect("cross-service mark");
    assert_eq!(affected, 0, "una cuenta de otro servicio no se toca");
}

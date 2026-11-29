//! Contrato IPC de la vigencia de suscripción por cuenta (90c, #445).
//!
//! Cubre la superficie aditiva que la ficha de cuenta consume: estado leído
//! del proveedor, fecha de vigencia, última lectura y si la cuenta sigue
//! enrutando descargas. La cuenta caducada no desaparece de la respuesta: la
//! ficha la muestra con aviso y acción de reautenticar.
//!
//! También congela el cableado: el comando está en `generate_handler!`, el
//! wrapper de `ui/src/api/accounts.ts` es la única puerta y `AccountsView.vue`
//! no invoca Rust directamente.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::perform_get_accounts_subscription_validity;
use syncify_tauri_lib::services::account_subscription::{record_subscription, SubscriptionStatus};

const PAST: &str = "2000-01-01T00:00:00Z";
const FUTURE: &str = "2999-01-01T00:00:00Z";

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

#[tokio::test]
async fn la_ficha_recibe_estado_vigencia_y_enrutado_de_cada_cuenta() {
    let pool = migrated_pool().await;
    let current = seed_account(&pool, "qobuz", "vigente").await;
    let expired = seed_account(&pool, "tidal", "caducada").await;
    let unchecked = seed_account(&pool, "deezer", "sin-leer").await;

    record_subscription(&pool, current, SubscriptionStatus::Active, Some(FUTURE))
        .await
        .unwrap();
    record_subscription(&pool, expired, SubscriptionStatus::Expired, Some(PAST))
        .await
        .unwrap();

    let rows = perform_get_accounts_subscription_validity(&pool)
        .await
        .expect("vigencia por cuenta");
    assert_eq!(rows.len(), 3, "la caducada sigue en la ficha");

    let by_id = |id: i64| {
        rows.iter()
            .find(|row| row.account_id == id)
            .unwrap_or_else(|| panic!("falta la cuenta {id}"))
    };

    let current_row = by_id(current);
    assert_eq!(current_row.status, SubscriptionStatus::Active);
    assert_eq!(current_row.valid_until.as_deref(), Some(FUTURE));
    assert!(current_row.checked_at.is_some(), "la lectura queda sellada");
    assert!(current_row.routes_downloads);

    let expired_row = by_id(expired);
    assert_eq!(expired_row.status, SubscriptionStatus::Expired);
    assert_eq!(expired_row.valid_until.as_deref(), Some(PAST));
    assert!(!expired_row.routes_downloads, "caducar corta el enrutado");

    let unchecked_row = by_id(unchecked);
    assert_eq!(unchecked_row.status, SubscriptionStatus::Unknown);
    assert_eq!(unchecked_row.valid_until, None);
    assert_eq!(unchecked_row.checked_at, None);
    assert!(
        unchecked_row.routes_downloads,
        "no saber no es caducar: la cuenta sin leer sigue enrutando"
    );

    assert_eq!(
        rows.iter().map(|row| row.account_id).collect::<Vec<_>>(),
        vec![current, expired, unchecked],
        "orden estable por id"
    );
}

#[tokio::test]
async fn el_payload_serializa_los_campos_reales_y_no_inventa_fecha() {
    let pool = migrated_pool().await;
    let expired = seed_account(&pool, "qobuz", "sin-fecha").await;
    record_subscription(&pool, expired, SubscriptionStatus::Expired, None)
        .await
        .unwrap();

    let rows = perform_get_accounts_subscription_validity(&pool)
        .await
        .expect("vigencia por cuenta");
    let payload = serde_json::to_value(&rows).expect("payload serializable");

    let row = &payload[0];
    assert_eq!(row["account_id"], expired);
    assert_eq!(row["status"], "expired");
    assert_eq!(
        row["valid_until"],
        serde_json::Value::Null,
        "sin fecha del proveedor no se inventa una"
    );
    assert!(row["checked_at"].is_string());
    assert_eq!(row["routes_downloads"], false);
}

#[test]
fn la_superficie_es_aditiva_y_la_vista_no_invoca_rust() {
    let main_rs = include_str!("../src/main.rs");
    assert!(
        main_rs.contains("commands::get_accounts_subscription_validity"),
        "el comando debe estar registrado en generate_handler!"
    );

    let wrapper = include_str!("../../ui/src/api/accounts.ts");
    assert!(
        wrapper.contains("invokeCommand<unknown>('get_accounts_subscription_validity')"),
        "el wrapper de la UI debe ser la única puerta del comando"
    );

    let composable = include_str!("../../ui/src/composables/useAccountsStatus.ts");
    assert!(
        composable.contains("@/api/accounts"),
        "la ficha consume la vigencia por la capa de API"
    );

    let view = include_str!("../../ui/src/views/AccountsView.vue");
    assert!(
        !view.contains("invokeCommand") && !view.contains("@tauri-apps/api/core"),
        "AccountsView no debe invocar Rust directamente"
    );
}

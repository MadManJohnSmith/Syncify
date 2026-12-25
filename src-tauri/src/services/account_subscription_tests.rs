//! Vigencia de suscripción por cuenta (90a, #443) contra el esquema real:
//! todas las migraciones sobre `:memory:` y, para el upgrade, el migrador
//! truncado en 0126 con cuentas ya escritas antes de aplicar 0127.

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::*;
use crate::commands::accounts::get_service_fallback_account_ids;
use crate::download::{resolve_download_plan, DownloadIntent, ResolutionExclusions};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

const PAST: &str = "2000-01-01T00:00:00Z";
const FUTURE: &str = "2999-01-01T00:00:00Z";

async fn pool_through(max_version: Option<i64>) -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    let migrator = Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| max_version.is_none_or(|max| m.version <= max))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    migrator.run(&pool).await.expect("migraciones reales");
    pool
}

async fn migrated_pool() -> Pool<Sqlite> {
    pool_through(None).await
}

async fn seed_account(pool: &Pool<Sqlite>, service: &str, label: &str) -> i64 {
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

async fn fallback(pool: &Pool<Sqlite>, service: &str) -> Vec<i64> {
    let mut ids = get_service_fallback_account_ids(pool, service, None)
        .await
        .expect("orden de fallback");
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn el_upgrade_desde_0126_deja_las_cuentas_en_unknown_y_enrutando() {
    let pool = pool_through(Some(126)).await;
    let first = seed_account(&pool, "qobuz", "antes-uno").await;
    let second = seed_account(&pool, "qobuz", "antes-dos").await;

    MIGRATOR.run(&pool).await.expect("upgrade a 0127");

    for id in [first, second] {
        let validity = subscription_validity(&pool, id)
            .await
            .unwrap()
            .expect("la cuenta sigue");
        assert_eq!(validity.status, SubscriptionStatus::Unknown);
        assert_eq!(validity.valid_until, None);
        assert_eq!(validity.checked_at, None);
        assert!(validity.routes_downloads, "no saber no es caducar");
    }
    assert_eq!(fallback(&pool, "qobuz").await, vec![first, second]);
}

#[tokio::test]
async fn una_cuenta_sin_vigencia_deja_de_enrutar_y_sigue_visible() {
    let pool = migrated_pool().await;
    let current = seed_account(&pool, "qobuz", "vigente").await;
    let expired = seed_account(&pool, "qobuz", "caducada").await;
    let lapsed = seed_account(&pool, "qobuz", "vencida").await;

    record_subscription(&pool, current, SubscriptionStatus::Active, Some(FUTURE))
        .await
        .unwrap();
    let by_status = record_subscription(&pool, expired, SubscriptionStatus::Expired, None)
        .await
        .unwrap();
    // El proveedor aún dice «active», pero la fecha ya pasó: manda la fecha.
    let by_date = record_subscription(&pool, lapsed, SubscriptionStatus::Active, Some(PAST))
        .await
        .unwrap();

    assert!(!by_status.routes_downloads);
    assert!(!by_date.routes_downloads);
    assert_eq!(fallback(&pool, "qobuz").await, vec![current]);

    let card = service_subscription_validity(&pool, "QOBUZ").await.unwrap();
    let ids: Vec<i64> = card.iter().map(|v| v.account_id).collect();
    assert_eq!(ids, vec![current, expired, lapsed], "caducar no oculta");
    let routes: Vec<bool> = card.iter().map(|v| v.routes_downloads).collect();
    assert_eq!(routes, vec![true, false, false]);
}

#[tokio::test]
async fn renovar_devuelve_la_cuenta_al_enrutado() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "tidal", "renueva").await;
    record_subscription(&pool, account, SubscriptionStatus::Expired, Some(PAST))
        .await
        .unwrap();
    assert!(fallback(&pool, "tidal").await.is_empty());

    let renewed = record_subscription(&pool, account, SubscriptionStatus::Active, Some(FUTURE))
        .await
        .unwrap();

    assert!(renewed.routes_downloads);
    assert_eq!(renewed.valid_until.as_deref(), Some(FUTURE));
    assert!(renewed.checked_at.is_some(), "la lectura queda sellada");
    assert_eq!(fallback(&pool, "tidal").await, vec![account]);
}

#[tokio::test]
async fn la_fecha_se_normaliza_a_utc_y_una_ilegible_no_escribe() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "qobuz", "fechas").await;

    let stored = record_subscription(
        &pool,
        account,
        SubscriptionStatus::Active,
        Some("2999-01-01T03:00:00+02:00"),
    )
    .await
    .unwrap();
    assert_eq!(stored.valid_until.as_deref(), Some("2999-01-01T01:00:00Z"));

    let error = record_subscription(&pool, account, SubscriptionStatus::Active, Some("pronto"))
        .await
        .unwrap_err();
    assert!(error.contains("ilegible"), "{error}");
    let after = subscription_validity(&pool, account)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after, stored, "un rechazo no toca la fila");
}

#[tokio::test]
async fn el_esquema_rechaza_estado_y_fecha_invalidos() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "qobuz", "esquema").await;

    for (column, value) in [
        ("subscription_status", "lapsed"),
        ("subscription_valid_until", "mañana"),
    ] {
        let result = sqlx::query(&format!("UPDATE accounts SET {column} = ? WHERE id = ?"))
            .bind(value)
            .bind(account)
            .execute(&pool)
            .await;
        assert!(result.is_err(), "{column} = {value:?} debe fallar el CHECK");
    }
}

#[tokio::test]
async fn el_resolver_no_planifica_con_una_cuenta_caducada() {
    let pool = migrated_pool().await;
    let expired = seed_account(&pool, "qobuz", "plan-caducada").await;
    let current = seed_account(&pool, "qobuz", "plan-vigente").await;
    record_subscription(&pool, expired, SubscriptionStatus::Expired, None)
        .await
        .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc) VALUES ('T', 'GBAAA0000443') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth,
                                    sample_rate, quality_score, available)
         SELECT ?, id, 'qobuz_443', 'FLAC', 24, 96000, 100, 1 FROM services WHERE name = 'qobuz'",
    )
    .bind(track_id)
    .execute(&pool)
    .await
    .unwrap();
    let intent = DownloadIntent {
        canonical_track_id: track_id,
        requested_quality: Some("hires".to_string()),
        preferred_account_id: Some(expired),
        ..Default::default()
    };

    let plan = resolve_download_plan(&pool, &intent, &ResolutionExclusions::default())
        .await
        .expect("la vigente basta");
    let primary = plan.primary().expect("candidato");
    assert_eq!(primary.account.as_ref().unwrap().account_id, current);
    assert!(
        primary.sibling_accounts.is_empty(),
        "la caducada tampoco entra como hermana"
    );

    record_subscription(&pool, current, SubscriptionStatus::Active, Some(PAST))
        .await
        .unwrap();
    assert!(
        resolve_download_plan(&pool, &intent, &ResolutionExclusions::default())
            .await
            .is_err(),
        "sin cuentas vigentes no hay plan"
    );
}

/// #585: la ficha avisa a la tercera pista seguida con fragmentos; reintentar la
/// misma no cuenta y una entrega completa lo borra.
#[tokio::test]
async fn tres_pistas_seguidas_con_fragmentos_marcan_la_cuenta() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "qobuz", "previews").await;
    let other = seed_account(&pool, "qobuz", "full").await;
    let suspected = || async {
        let card = accounts_subscription_validity(&pool).await.expect("ficha");
        card.into_iter()
            .filter(|v| v.serves_previews)
            .map(|v| v.account_id)
            .collect::<Vec<_>>()
    };

    for track in [1, 1, 1, 2] {
        record_delivery(&pool, account, track, true).await;
    }
    assert!(suspected().await.is_empty(), "solo dos pistas distintas");
    record_delivery(&pool, account, 3, true).await;
    record_delivery(&pool, other, 3, false).await;
    assert_eq!(suspected().await, [account]);
    assert!(
        fallback(&pool, "qobuz").await.contains(&account),
        "avisa, pero no cambia el enrutado"
    );

    record_delivery(&pool, account, 4, false).await;
    assert!(suspected().await.is_empty());
    for track in [4, 5] {
        record_delivery(&pool, account, track, true).await;
    }
    assert!(suspected().await.is_empty(), "la racha empieza de cero");
}

//! Refresco de suscripción (90b, #444) contra el esquema real en `:memory:`,
//! con un lector falso: ningún test sale a la red.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::json;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::*;
use crate::commands::accounts::{ensure_account_can_sync_with, get_service_fallback_account_ids};
use crate::services::account_subscription::record_subscription;

const PAST: &str = "2000-01-01T00:00:00Z";
const FUTURE: &str = "2999-01-01T00:00:00Z";

async fn migrated_pool() -> Pool<Sqlite> {
    let _ = crate::crypto::init_crypto([44u8; 32]);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones reales");
    pool
}

async fn seed_account(pool: &Pool<Sqlite>, service: &str, label: &str) -> i64 {
    let credentials = crate::crypto::encrypt(
        &json!({ "user_auth_token": format!("fixture-{label}") }).to_string(),
    )
    .expect("credenciales cifradas");
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email, is_active, credentials_json)
         SELECT id, ?, ?, 1, ? FROM services WHERE name = ? RETURNING id",
    )
    .bind(label)
    .bind(format!("{label}@example.test"))
    .bind(credentials)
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

async fn checked_at(pool: &Pool<Sqlite>, id: i64) -> Option<String> {
    sqlx::query_scalar("SELECT subscription_checked_at FROM accounts WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("sello")
}

/// Lector falso: devuelve siempre la misma respuesta y cuenta las llamadas.
struct FakeReader {
    answer: Mutex<ReadResult>,
    calls: AtomicUsize,
}

impl FakeReader {
    fn new(answer: ReadResult) -> Self {
        Self {
            answer: Mutex::new(answer),
            calls: AtomicUsize::new(0),
        }
    }

    fn reading(status: SubscriptionStatus, valid_until: Option<&str>) -> Self {
        Self::new(Ok(Some(SubscriptionReading {
            status,
            valid_until: valid_until.map(str::to_string),
            plan: None,
        })))
    }

    fn reading_with_plan(status: SubscriptionStatus, plan: &str) -> Self {
        Self::new(Ok(Some(SubscriptionReading {
            status,
            valid_until: None,
            plan: Some(plan.to_string()),
        })))
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl SubscriptionReader for FakeReader {
    fn read<'a>(
        &'a self,
        _service: &'a str,
        credentials: &'a Value,
    ) -> Pin<Box<dyn Future<Output = ReadResult> + Send + 'a>> {
        assert!(
            credentials.get("user_auth_token").is_some(),
            "el lector recibe las credenciales descifradas"
        );
        self.calls.fetch_add(1, Ordering::SeqCst);
        let answer = self.answer.lock().unwrap().clone();
        Box::pin(async move { answer })
    }
}

async fn refresh(
    pool: &Pool<Sqlite>,
    id: i64,
    trigger: RefreshTrigger,
    reader: &FakeReader,
    now: DateTime<Utc>,
) -> SubscriptionRefresh {
    refresh_account_subscription(pool, id, trigger, reader, now)
        .await
        .expect("refresco")
}

// ── Reglas puras ──────────────────────────────────────────────────────────

#[test]
fn refresh_is_due_after_24_hours_or_without_a_readable_stamp() {
    let now = DateTime::parse_from_rfc3339("2026-11-28T12:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let day = DEFAULT_REFRESH_INTERVAL;
    assert!(refresh_due(None, now, day));
    assert!(refresh_due(Some("no es fecha"), now, day));
    assert!(!refresh_due(Some("2026-11-28T00:00:01Z"), now, day));
    assert!(refresh_due(Some("2026-11-27T12:00:00Z"), now, day));
    assert!(refresh_due(Some("2026-11-20T08:00:00Z"), now, day));
}

#[test]
fn qobuz_reading_uses_end_date_and_streaming_flags() {
    let active = qobuz_subscription_reading(&json!({
        "credential": { "parameters": { "lossless_streaming": true } },
        "subscription": { "end_date": "2999-01-15", "is_canceled": true }
    }));
    assert_eq!(
        active,
        Some(SubscriptionReading {
            status: SubscriptionStatus::Active,
            valid_until: Some("2999-01-15".to_string()),
            plan: None,
        })
    );

    let no_streaming = qobuz_subscription_reading(&json!({
        "user": { "credential": { "lossless_streaming": false, "hires_streaming": false } }
    }));
    assert_eq!(
        no_streaming.map(|r| r.status),
        Some(SubscriptionStatus::Expired)
    );

    let past_with_entitlement = qobuz_subscription_reading(&json!({
        "user": {
            "credential": { "lossless_streaming": true, "hires_streaming": true },
            "subscription": { "end_date": "2000-01-01" }
        }
    }));
    assert_eq!(
        past_with_entitlement,
        Some(SubscriptionReading {
            status: SubscriptionStatus::Expired,
            valid_until: Some("2000-01-01".to_string()),
            plan: None,
        }),
        "la fecha pasada manda sobre el flag de entitlement"
    );

    let date_only = qobuz_subscription_reading(&json!({
        "subscription": { "end_date": "2001-02-03" }
    }));
    assert_eq!(
        date_only,
        Some(SubscriptionReading {
            status: SubscriptionStatus::Expired,
            valid_until: Some("2001-02-03".to_string()),
            plan: None,
        })
    );

    assert_eq!(qobuz_subscription_reading(&json!({ "id": 1 })), None);
    assert_eq!(
        qobuz_subscription_reading(&json!({ "subscription": null, "credential": {} })),
        None
    );
}

#[test]
fn tidal_reading_normalizes_valid_until_and_maps_status() {
    let cancelled = tidal_subscription_reading(&json!({
        "status": "CANCELLED",
        "validUntil": "2026-12-01T10:00:00.000+0100"
    }));
    assert_eq!(
        cancelled,
        Some(SubscriptionReading {
            status: SubscriptionStatus::Active,
            valid_until: Some("2026-12-01T09:00:00Z".to_string()),
            plan: None,
        })
    );
    assert_eq!(
        tidal_subscription_reading(&json!({ "status": "EXPIRED" })).map(|r| r.status),
        Some(SubscriptionStatus::Expired)
    );
    assert_eq!(
        tidal_subscription_reading(&json!({ "validUntil": "2026-12-01T10:00:00Z" })),
        Some(SubscriptionReading {
            status: SubscriptionStatus::Unknown,
            valid_until: Some("2026-12-01T10:00:00Z".to_string()),
            plan: None,
        })
    );
    assert_eq!(
        tidal_subscription_reading(&json!({ "status": "ACTIVE", "validUntil": "mañana" })),
        Some(SubscriptionReading {
            status: SubscriptionStatus::Active,
            valid_until: None,
            plan: None,
        }),
        "una fecha ilegible se descarta, no se guarda"
    );
    assert_eq!(tidal_subscription_reading(&json!({})), None);
}

#[test]
fn spotify_reading_maps_product_to_plan() {
    let premium = spotify_subscription_reading(&json!({
        "id": "spotify-user",
        "display_name": "Ana",
        "product": "premium"
    }))
    .expect("premium is a reported plan");
    assert_eq!(premium.status, SubscriptionStatus::Active);
    assert_eq!(premium.plan.as_deref(), Some("premium"));
    assert_eq!(premium.valid_until, None, "Spotify no da fecha aquí");

    let free = spotify_subscription_reading(&json!({ "product": "free" }))
        .expect("free is a reported plan, not an absence");
    assert_eq!(free.status, SubscriptionStatus::Unknown);
    assert_eq!(free.plan.as_deref(), Some("free"));

    // Spotify omits `product` for some development-mode apps: no reading, so
    // the UI says the provider does not report the plan instead of guessing.
    assert_eq!(
        spotify_subscription_reading(&json!({ "id": "spotify-user" })),
        None
    );
    assert_eq!(
        spotify_subscription_reading(&json!({ "product": "  " })),
        None
    );
    assert_eq!(
        spotify_subscription_reading(&json!({ "product": "PREMIUM" }))
            .and_then(|reading| reading.plan),
        Some("premium".to_string())
    );
}

// ── Refresco contra la BD ─────────────────────────────────────────────────

#[tokio::test]
async fn sync_refresh_records_then_waits_24_hours() {
    let pool = migrated_pool().await;
    let id = seed_account(&pool, "qobuz", "ana").await;
    let reader = FakeReader::reading(SubscriptionStatus::Active, Some(FUTURE));
    let now = Utc::now();

    let first = refresh(&pool, id, RefreshTrigger::Sync, &reader, now).await;
    let SubscriptionRefresh::Recorded {
        validity,
        expired_now,
    } = first
    else {
        panic!("primera lectura guardada: {first:?}");
    };
    assert_eq!(validity.status, SubscriptionStatus::Active);
    assert_eq!(validity.valid_until.as_deref(), Some(FUTURE));
    assert!(validity.checked_at.is_some());
    assert!(!expired_now);

    assert_eq!(
        refresh(&pool, id, RefreshTrigger::Sync, &reader, now).await,
        SubscriptionRefresh::NotDue
    );
    assert_eq!(reader.calls(), 1, "dentro de 24 h no se pregunta");

    let tomorrow = now + chrono::Duration::hours(25);
    assert!(matches!(
        refresh(&pool, id, RefreshTrigger::Sync, &reader, tomorrow).await,
        SubscriptionRefresh::Recorded { .. }
    ));
    assert_eq!(reader.calls(), 2, "pasadas 24 h se vuelve a preguntar");
}

#[tokio::test]
async fn reauth_refreshes_even_with_a_fresh_reading() {
    let pool = migrated_pool().await;
    let id = seed_account(&pool, "tidal", "bea").await;
    record_subscription(&pool, id, SubscriptionStatus::Active, Some(FUTURE))
        .await
        .unwrap();

    let reader = FakeReader::reading(SubscriptionStatus::Active, Some("2998-06-01T00:00:00Z"));
    let outcome = refresh(&pool, id, RefreshTrigger::Reauth, &reader, Utc::now()).await;
    assert_eq!(reader.calls(), 1);
    let SubscriptionRefresh::Recorded { validity, .. } = outcome else {
        panic!("reautenticar guarda: {outcome:?}");
    };
    assert_eq!(
        validity.valid_until.as_deref(),
        Some("2998-06-01T00:00:00Z")
    );
}

#[tokio::test]
async fn expired_reading_warns_and_cuts_only_that_account() {
    let pool = migrated_pool().await;
    let expiring = seed_account(&pool, "qobuz", "caducada").await;
    let sibling = seed_account(&pool, "qobuz", "hermana").await;
    let other_service = seed_account(&pool, "tidal", "otra").await;
    assert_eq!(fallback(&pool, "qobuz").await, vec![expiring, sibling]);

    let reader = FakeReader::reading(SubscriptionStatus::Expired, None);
    let outcome = refresh(&pool, expiring, RefreshTrigger::Sync, &reader, Utc::now()).await;
    let SubscriptionRefresh::Recorded {
        validity,
        expired_now,
    } = outcome
    else {
        panic!("lectura guardada: {outcome:?}");
    };
    assert!(expired_now, "la transición a caducada se avisa");
    assert!(!validity.routes_downloads);

    assert_eq!(fallback(&pool, "qobuz").await, vec![sibling]);
    assert_eq!(fallback(&pool, "tidal").await, vec![other_service]);
    for untouched in [sibling, other_service] {
        assert_eq!(
            checked_at(&pool, untouched).await,
            None,
            "hermanas intactas"
        );
    }

    // Una segunda lectura caducada no repite el aviso: ya no enrutaba.
    let again = refresh(&pool, expiring, RefreshTrigger::Reauth, &reader, Utc::now()).await;
    assert!(matches!(
        again,
        SubscriptionRefresh::Recorded {
            expired_now: false,
            ..
        }
    ));
}

#[tokio::test]
async fn past_valid_until_cuts_and_renewal_routes_again() {
    let pool = migrated_pool().await;
    let id = seed_account(&pool, "qobuz", "fecha").await;

    let lapsed = FakeReader::reading(SubscriptionStatus::Active, Some(PAST));
    let outcome = refresh(&pool, id, RefreshTrigger::Sync, &lapsed, Utc::now()).await;
    assert!(matches!(
        outcome,
        SubscriptionRefresh::Recorded {
            expired_now: true,
            ..
        }
    ));
    assert!(fallback(&pool, "qobuz").await.is_empty());

    let renewed = FakeReader::reading(SubscriptionStatus::Active, Some(FUTURE));
    refresh(&pool, id, RefreshTrigger::Reauth, &renewed, Utc::now()).await;
    assert_eq!(fallback(&pool, "qobuz").await, vec![id]);
}

#[tokio::test]
async fn provider_outage_writes_nothing_and_keeps_routing() {
    let pool = migrated_pool().await;
    let id = seed_account(&pool, "qobuz", "caida").await;
    record_subscription(&pool, id, SubscriptionStatus::Active, Some(FUTURE))
        .await
        .unwrap();
    let before = subscription_validity(&pool, id).await.unwrap();

    let reader = FakeReader::new(Err("HTTP 503".to_string()));
    let outcome = refresh(&pool, id, RefreshTrigger::Reauth, &reader, Utc::now()).await;
    assert_eq!(
        outcome,
        SubscriptionRefresh::Unavailable("HTTP 503".to_string())
    );
    assert_eq!(subscription_validity(&pool, id).await.unwrap(), before);
    assert_eq!(fallback(&pool, "qobuz").await, vec![id]);

    // Sin sello nuevo, el siguiente sync vuelve a preguntar.
    let tomorrow = Utc::now() + chrono::Duration::hours(25);
    refresh(&pool, id, RefreshTrigger::Sync, &reader, tomorrow).await;
    assert_eq!(reader.calls(), 2);
}

#[tokio::test]
async fn silent_provider_only_stamps_the_check() {
    let pool = migrated_pool().await;
    let id = seed_account(&pool, "deezer", "muda").await;
    let reader = FakeReader::new(Ok(None));

    let outcome = refresh(&pool, id, RefreshTrigger::Sync, &reader, Utc::now()).await;
    assert_eq!(outcome, SubscriptionRefresh::ProviderSilent);
    let validity = subscription_validity(&pool, id).await.unwrap().unwrap();
    assert_eq!(validity.status, SubscriptionStatus::Unknown);
    assert_eq!(validity.valid_until, None);
    assert!(validity.checked_at.is_some(), "sellado");
    assert!(validity.routes_downloads, "no saber no es caducar");

    assert_eq!(
        refresh(&pool, id, RefreshTrigger::Sync, &reader, Utc::now()).await,
        SubscriptionRefresh::NotDue
    );
}

#[tokio::test]
async fn spotify_plan_is_persisted_and_a_silent_profile_is_stamped() {
    let pool = migrated_pool().await;
    let premium = seed_account(&pool, "spotify", "premium").await;
    let silent = seed_account(&pool, "spotify", "sin-plan").await;

    let reader = FakeReader::reading_with_plan(SubscriptionStatus::Active, "premium");
    let outcome = refresh(&pool, premium, RefreshTrigger::Reauth, &reader, Utc::now()).await;
    let SubscriptionRefresh::Recorded { validity, .. } = outcome else {
        panic!("el plan de Spotify se guarda: {outcome:?}");
    };
    assert_eq!(validity.plan.as_deref(), Some("premium"));
    assert_eq!(validity.status, SubscriptionStatus::Active);

    // /v1/me without `product`: the provider answered but said nothing about
    // the plan. The check is stamped so the UI can be honest, and no plan is
    // invented.
    let silent_reader = FakeReader::new(Ok(None));
    let outcome = refresh(
        &pool,
        silent,
        RefreshTrigger::Sync,
        &silent_reader,
        Utc::now(),
    )
    .await;
    assert_eq!(outcome, SubscriptionRefresh::ProviderSilent);
    let validity = subscription_validity(&pool, silent).await.unwrap().unwrap();
    assert_eq!(validity.plan, None);
    assert_eq!(validity.status, SubscriptionStatus::Unknown);
    assert!(validity.checked_at.is_some());
}

#[tokio::test]
async fn account_without_readable_credentials_is_not_asked() {
    let pool = migrated_pool().await;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active, credentials_json)
         SELECT id, 'rota', 1, 'no-cifrado' FROM services WHERE name = 'qobuz' RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let reader = FakeReader::new(Ok(None));
    assert_eq!(
        refresh(&pool, id, RefreshTrigger::Reauth, &reader, Utc::now()).await,
        SubscriptionRefresh::NoCredentials
    );
    assert_eq!(reader.calls(), 0);
    assert_eq!(checked_at(&pool, id).await, None);
}

// ── Enganches ─────────────────────────────────────────────────────────────

#[tokio::test]
async fn sync_gate_refreshes_and_an_expired_account_still_syncs() {
    let pool = migrated_pool().await;
    let id = seed_account(&pool, "qobuz", "gate").await;
    let reader = FakeReader::reading(SubscriptionStatus::Expired, None);

    ensure_account_can_sync_with(&pool, id, &reader)
        .await
        .expect("caducar corta descargas, no el sync");
    assert_eq!(reader.calls(), 1);
    assert!(fallback(&pool, "qobuz").await.is_empty());

    ensure_account_can_sync_with(&pool, id, &reader)
        .await
        .unwrap();
    assert_eq!(reader.calls(), 1, "el segundo sync del día no pregunta");
}

#[tokio::test]
async fn sync_gate_does_not_refresh_a_disabled_account() {
    let pool = migrated_pool().await;
    let id = seed_account(&pool, "qobuz", "apagada").await;
    sqlx::query("UPDATE accounts SET state = 'disabled' WHERE id = ?")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let reader = FakeReader::reading(SubscriptionStatus::Active, None);
    assert!(ensure_account_can_sync_with(&pool, id, &reader)
        .await
        .is_err());
    assert_eq!(reader.calls(), 0);
}

#[tokio::test]
async fn reauth_save_refreshes_the_saved_account() {
    let pool = migrated_pool().await;
    let previous = seed_account(&pool, "apple_music", "previa").await;
    let reader = FakeReader::reading(SubscriptionStatus::Expired, None);
    // Apple Music: sin red en la identidad ni en el lector falso.
    let payload = json!({
        "user_auth_token": "fixture-apple",
        "email": "nueva@example.test",
        "display_name": "Nueva",
    });
    let saved =
        crate::commands::auth::save_auth_result_with("apple_music", payload, &pool, &reader)
            .await
            .expect("login guardado");
    assert!(saved.success);
    let id = saved.data.unwrap()["account_id"].as_i64().unwrap();
    assert_ne!(id, previous);
    assert_eq!(reader.calls(), 1);

    let validity = subscription_validity(&pool, id).await.unwrap().unwrap();
    assert_eq!(validity.status, SubscriptionStatus::Expired);
    assert_eq!(
        subscription_validity(&pool, previous)
            .await
            .unwrap()
            .unwrap()
            .status,
        SubscriptionStatus::Unknown,
        "solo la cuenta del login"
    );
}

//! Issue #69 (T05, spec #64) — perfil de sincronización resuelto: herencia del
//! servicio, override de cuenta, persistencia, validación de modos sin motor y
//! limpieza del override al borrar la cuenta por cualquiera de sus dos vías.
//!
//! BD `:memory:` y fixtures desechables: nunca la BD personal.

use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::settings::perform_update_service_sync_settings;
use syncify_tauri_lib::sync::profile::{
    self, AccountSyncOverride, ProfileSource, ServiceSyncDefaults, SyncCollections, SyncMode,
    SyncProfileUpdate, BIDIRECTIONAL_UNAVAILABLE_REASON, DEFAULT_INTERVAL_HOURS,
    STRICT_MIRROR_UNAVAILABLE_REASON,
};

async fn setup_test_db() -> sqlx::SqlitePool {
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

/// Cuenta de prueba sobre el esquema migrado; devuelve (account_id, service_id).
async fn seed_account(pool: &sqlx::SqlitePool, service: &str) -> (i64, i64) {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(service)
        .fetch_one(pool)
        .await
        .expect("servicio sembrado por migraciones");

    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'Perfil', 1) RETURNING id",
    )
    .bind(service_id)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada");

    (account_id, service_id)
}

fn service_defaults(
    mode: SyncMode,
    interval_hours: i64,
    collections: SyncCollections,
) -> ServiceSyncDefaults {
    ServiceSyncDefaults {
        service_name: "qobuz".to_string(),
        mode,
        interval_hours,
        collections,
    }
}

/// Sin override: modo solo importar, 24 h y colecciones del servicio.
#[test]
fn resolve_without_override_inherits_the_service_defaults() {
    let service = service_defaults(
        SyncMode::ImportOnly,
        DEFAULT_INTERVAL_HOURS,
        SyncCollections {
            favorites: true,
            playlists: false,
            albums: true,
            artists: false,
        },
    );

    let profile = profile::resolve(7, &service, None);

    assert_eq!(profile.account_id, 7);
    assert!(profile.enabled, "una cuenta participa salvo que se apague");
    assert_eq!(profile.mode, SyncMode::ImportOnly);
    assert_eq!(profile.mode_source, ProfileSource::Service);
    assert_eq!(profile.interval_hours, 24);
    assert_eq!(profile.interval_source, ProfileSource::Service);
    assert_eq!(
        profile.collections,
        SyncCollections {
            favorites: true,
            playlists: false,
            albums: true,
            artists: false,
        }
    );
    assert_eq!(profile.collections_source, ProfileSource::Service);
}

/// Criterio 1: el override de cuenta gana al default del servicio en modo,
/// colecciones e intervalo, y la ficha puede decir de dónde viene cada valor.
#[test]
fn resolve_account_override_wins_on_mode_collections_and_interval() {
    let service = service_defaults(
        SyncMode::ImportOnly,
        DEFAULT_INTERVAL_HOURS,
        SyncCollections::all(),
    );
    let account = AccountSyncOverride {
        enabled: true,
        mode: Some(SyncMode::MirrorQuarantine),
        interval_hours: Some(6),
        collections: Some(SyncCollections {
            favorites: true,
            playlists: true,
            albums: false,
            artists: false,
        }),
    };

    let profile = profile::resolve(7, &service, Some(&account));

    assert_eq!(profile.mode, SyncMode::MirrorQuarantine);
    assert_eq!(profile.mode_source, ProfileSource::Account);
    assert_eq!(profile.interval_hours, 6);
    assert_eq!(profile.interval_source, ProfileSource::Account);
    assert!(!profile.collections.albums);
    assert!(!profile.collections.artists);
    assert_eq!(profile.collections_source, ProfileSource::Account);
}

/// Persistencia: lo guardado por la ficha se lee de vuelta y gana al servicio.
#[tokio::test]
async fn persisted_override_roundtrips_and_wins_over_service_defaults() {
    let pool = setup_test_db().await;
    let (account_id, _) = seed_account(&pool, "qobuz").await;
    perform_update_service_sync_settings(&pool, "qobuz", true, true, false)
        .await
        .expect("defaults del servicio");

    let update = SyncProfileUpdate {
        enabled: true,
        mode: None,
        interval_hours: Some(12),
        collections: Some(SyncCollections {
            favorites: true,
            playlists: true,
            albums: true,
            artists: false,
        }),
    };
    let saved = profile::save_account_profile(&pool, account_id, &update)
        .await
        .expect("guardar el perfil");

    // El modo sigue siendo el único ejecutable; el override es de intervalo y
    // colecciones.
    assert_eq!(saved.mode, SyncMode::ImportOnly);
    assert_eq!(saved.mode_source, ProfileSource::Service);
    assert_eq!(saved.interval_hours, 12);
    assert_eq!(saved.interval_source, ProfileSource::Account);
    assert!(saved.collections.albums);
    assert!(!saved.collections.artists);
    assert_eq!(saved.collections_source, ProfileSource::Account);

    let loaded = profile::load_sync_profile(&pool, account_id)
        .await
        .expect("leer el perfil");
    assert_eq!(loaded, saved);
}

/// Validación: el espejo con cuarentena ya se guarda porque tiene motor; los
/// modos sin motor se rechazan y cada uno nombra su motivo en el error.
#[tokio::test]
async fn update_accepts_mirror_quarantine_and_rejects_modes_without_an_engine() {
    let pool = setup_test_db().await;
    let (account_id, _) = seed_account(&pool, "qobuz").await;

    let mirror = SyncProfileUpdate {
        enabled: true,
        mode: Some("mirror_quarantine".to_string()),
        interval_hours: None,
        collections: None,
    };
    let saved = profile::save_account_profile(&pool, account_id, &mirror)
        .await
        .expect("el espejo con cuarentena tiene motor");
    assert_eq!(saved.mode, SyncMode::MirrorQuarantine);
    assert_eq!(saved.mode_source, ProfileSource::Account);

    for (raw, reason) in [
        ("bidirectional", BIDIRECTIONAL_UNAVAILABLE_REASON),
        ("strict_mirror", STRICT_MIRROR_UNAVAILABLE_REASON),
    ] {
        let update = SyncProfileUpdate {
            enabled: true,
            mode: Some(raw.to_string()),
            interval_hours: None,
            collections: None,
        };
        let error = profile::save_account_profile(&pool, account_id, &update)
            .await
            .expect_err("un modo sin motor no es seleccionable");
        assert!(error.contains(reason), "mode '{}': {error}", raw);
    }
}

/// Con dos cuentas activas en el mismo servicio, el universo de «sincronizar
/// todo» nombra la cuenta que participa y no el servicio: el motor no debe
/// resolver por su cuenta una cuenta pausada.
#[tokio::test]
async fn bulk_sync_names_the_participating_account_not_the_service() {
    let pool = setup_test_db().await;
    let (paused_id, _) = seed_account(&pool, "qobuz").await;
    let (participating_id, _) = seed_account(&pool, "qobuz").await;

    let pause = SyncProfileUpdate {
        enabled: false,
        mode: None,
        interval_hours: None,
        collections: None,
    };
    profile::save_account_profile(&pool, paused_id, &pause)
        .await
        .expect("pausar la primera cuenta");

    let accounts = profile::active_participating_accounts(&pool)
        .await
        .expect("cuentas del sync masivo");
    assert_eq!(
        accounts,
        vec![(participating_id, "qobuz".to_string())],
        "el servicio no basta: la cuenta pausada quedaría dentro"
    );
}

/// Las DOS vías de borrado de cuenta limpian el override, no solo la del
/// borrado completo: `remove_account` (Settings → Services) borra la fila de
/// `accounts` sin pasar por `perform_delete_account`, y la clave de la KV no
/// tiene FK que la arrastre.
#[tokio::test]
async fn both_account_deletion_routes_clear_the_override() {
    use syncify_tauri_lib::commands::accounts::{perform_delete_account, perform_remove_account};

    let pool = setup_test_db().await;

    async fn override_rows(pool: &sqlx::SqlitePool, account_id: i64) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM settings WHERE key = ?")
            .bind(profile::account_profile_key(account_id))
            .fetch_one(pool)
            .await
            .expect("consulta de la KV")
    }

    let update = SyncProfileUpdate {
        enabled: false,
        mode: None,
        interval_hours: Some(6),
        collections: None,
    };

    // Vía 1: borrado completo de la cuenta (issue #85).
    let (full_delete_id, _) = seed_account(&pool, "qobuz").await;
    profile::save_account_profile(&pool, full_delete_id, &update)
        .await
        .expect("override de la vía de borrado completo");
    perform_delete_account(&pool, full_delete_id, false)
        .await
        .expect("borrado completo");
    assert_eq!(
        override_rows(&pool, full_delete_id).await,
        0,
        "el borrado completo no debe dejar la KV huérfana"
    );

    // Vía 2: `remove_account` de Settings → Services.
    let (remove_id, _) = seed_account(&pool, "tidal").await;
    profile::save_account_profile(&pool, remove_id, &update)
        .await
        .expect("override de la vía de Settings");
    perform_remove_account(&pool, remove_id)
        .await
        .expect("remove_account");
    assert_eq!(
        override_rows(&pool, remove_id).await,
        0,
        "remove_account no debe dejar la KV huérfana"
    );

    let remaining_accounts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts")
        .fetch_one(&pool)
        .await
        .expect("consulta de cuentas");
    assert_eq!(remaining_accounts, 0, "ambas vías borran la fila de cuenta");
}

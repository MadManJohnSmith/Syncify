//! P09b (#428): persistencia y validación del EQ de reproducción.
//!
//! El motor de #427 (`syncify_player::eq`) no persiste nada: la capa Tauri
//! guarda una lista acotada de bandas en la KV `settings` y la convierte al
//! contrato del motor. Este test fija el contrato: plano por defecto (sin
//! escribir fila), roundtrip entre lecturas, rechazo de valores fuera de rango
//! por IPC y degradación segura de filas corruptas.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::sync::Arc;
use syncify_tauri_lib::commands::settings::{
    normalize_player_eq_settings, perform_get_player_eq_settings, perform_set_player_eq_settings,
    validate_player_eq_settings, PlayerEqBand, PlayerEqBandKind, PlayerEqSettings,
    MAX_PLAYER_EQ_BANDS, MAX_PLAYER_EQ_FREQUENCY_HZ, MAX_PLAYER_EQ_GAIN_DB, MAX_PLAYER_EQ_Q,
    MIN_PLAYER_EQ_FREQUENCY_HZ, MIN_PLAYER_EQ_Q, PLAYER_EQ_BANDS_KEY,
};
use syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::AppState;

async fn setup_app_state() -> (AppState, SqlitePool) {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Migrations must apply cleanly");

    let state = AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(3),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
    };

    (state, pool)
}

fn band(kind: PlayerEqBandKind, frequency_hz: f32, q: f32, gain_db: f32) -> PlayerEqBand {
    PlayerEqBand {
        kind,
        frequency_hz,
        q,
        gain_db,
    }
}

async fn stored_json(pool: &SqlitePool) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(PLAYER_EQ_BANDS_KEY)
        .fetch_optional(pool)
        .await
        .expect("read settings KV")
}

async fn write_stored_value(pool: &SqlitePool, value: &str) {
    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(PLAYER_EQ_BANDS_KEY)
    .bind(value)
    .execute(pool)
    .await
    .expect("seed settings KV");
}

#[tokio::test]
async fn eq_defaults_to_flat_without_writing() {
    let (_state, pool) = setup_app_state().await;

    let settings = perform_get_player_eq_settings(&pool).await.unwrap();
    assert_eq!(settings, PlayerEqSettings::default());
    assert!(settings.bands.is_empty());
    assert!(
        settings.to_engine().is_flat(),
        "sin fila, el motor debe quedar en plano"
    );
    assert!(
        sqlx::query_scalar::<_, String>("SELECT value FROM settings WHERE key = ?")
            .bind(PLAYER_EQ_BANDS_KEY)
            .fetch_optional(&pool)
            .await
            .unwrap()
            .is_none(),
        "leer no debe escribir la fila por defecto"
    );
}

#[tokio::test]
async fn eq_roundtrips_bands_across_reads() {
    let (_state, pool) = setup_app_state().await;

    let saved = PlayerEqSettings {
        bands: vec![
            band(PlayerEqBandKind::Peak, 1_000.0, 1.2, 6.0),
            band(PlayerEqBandKind::LowShelf, 120.0, 0.7, -3.0),
            band(PlayerEqBandKind::HighPass, 30.0, 0.7, 7.5),
        ],
    };
    let written = perform_set_player_eq_settings(&pool, saved.clone())
        .await
        .unwrap();
    let mut expected = saved.clone();
    expected.bands[2].gain_db = 0.0;
    assert_eq!(written, expected);

    // Otra lectura, como tras reiniciar la app, ve exactamente lo guardado.
    let read = perform_get_player_eq_settings(&pool).await.unwrap();
    assert_eq!(read, expected);
    assert!(stored_json(&pool).await.unwrap().contains("low_shelf"));

    let engine = read.to_engine();
    assert_eq!(engine.len(), 3);
    assert!(!engine.is_flat());
    assert!(engine.response_db(1_000.0, 48_000) > 0.0);
    assert!(engine.response_db(120.0, 48_000) < 0.0);
}

#[tokio::test]
async fn eq_rejects_out_of_range_values_without_writing() {
    let (_state, pool) = setup_app_state().await;
    let valid = PlayerEqSettings {
        bands: vec![band(PlayerEqBandKind::Peak, 1_000.0, 1.0, 6.0)],
    };
    perform_set_player_eq_settings(&pool, valid.clone())
        .await
        .unwrap();
    let before = stored_json(&pool).await.unwrap();

    let invalid_bands = [
        band(PlayerEqBandKind::Peak, 0.0, 1.0, 6.0),
        band(
            PlayerEqBandKind::Peak,
            MAX_PLAYER_EQ_FREQUENCY_HZ + 1.0,
            1.0,
            6.0,
        ),
        band(PlayerEqBandKind::Peak, 1_000.0, MIN_PLAYER_EQ_Q - 0.1, 6.0),
        band(PlayerEqBandKind::Peak, 1_000.0, MAX_PLAYER_EQ_Q + 0.1, 6.0),
        band(
            PlayerEqBandKind::Peak,
            1_000.0,
            1.0,
            MAX_PLAYER_EQ_GAIN_DB + 1.0,
        ),
        band(PlayerEqBandKind::Peak, f32::NAN, 1.0, 6.0),
        band(PlayerEqBandKind::Peak, 1_000.0, 1.0, f32::INFINITY),
    ];

    for invalid in invalid_bands {
        let error = perform_set_player_eq_settings(
            &pool,
            PlayerEqSettings {
                bands: vec![invalid],
            },
        )
        .await
        .expect_err("an out-of-range band must be rejected");
        assert!(
            error.contains("Invalid equalizer"),
            "unexpected rejection message: {error}"
        );
        assert_eq!(
            stored_json(&pool).await.as_deref(),
            Some(before.as_str()),
            "a rejected write must leave the previous value untouched"
        );
    }

    let too_many = PlayerEqSettings {
        bands: (0..=MAX_PLAYER_EQ_BANDS)
            .map(|index| band(PlayerEqBandKind::Peak, 100.0 + index as f32, 1.0, 0.0))
            .collect(),
    };
    assert!(validate_player_eq_settings(&too_many).is_err());
}

#[tokio::test]
async fn eq_read_saturates_corrupt_bands() {
    let (_state, pool) = setup_app_state().await;

    write_stored_value(
        &pool,
        r#"{"bands":[
            {"kind":"peak","frequency_hz":99999.0,"q":99.0,"gain_db":99.0},
            {"kind":"low_pass","frequency_hz":0.0,"q":0.01,"gain_db":7.5}
        ]}"#,
    )
    .await;

    let read = perform_get_player_eq_settings(&pool).await.unwrap();
    assert_eq!(read.bands.len(), 2);
    assert_eq!(read.bands[0].frequency_hz, MAX_PLAYER_EQ_FREQUENCY_HZ);
    assert_eq!(read.bands[0].q, MAX_PLAYER_EQ_Q);
    assert_eq!(read.bands[0].gain_db, MAX_PLAYER_EQ_GAIN_DB);
    assert_eq!(read.bands[1].frequency_hz, MIN_PLAYER_EQ_FREQUENCY_HZ);
    assert_eq!(read.bands[1].q, MIN_PLAYER_EQ_Q);
    assert_eq!(read.bands[1].gain_db, 0.0, "a pass band never carries gain");

    // La normalización no reescribe la fila: solo la lectura es tolerante.
    assert!(stored_json(&pool).await.unwrap().contains("99999"));
}

#[tokio::test]
async fn eq_corrupt_json_degrades_to_flat() {
    let (_state, pool) = setup_app_state().await;
    write_stored_value(&pool, "not-json").await;

    assert_eq!(
        perform_get_player_eq_settings(&pool).await.unwrap(),
        PlayerEqSettings::default()
    );
    assert_eq!(
        perform_get_player_eq_settings(&pool)
            .await
            .unwrap()
            .to_engine()
            .is_flat(),
        true
    );
}

#[tokio::test]
async fn eq_flat_has_no_effect_and_truncates_to_the_limit() {
    let raw = PlayerEqSettings {
        bands: (0..=MAX_PLAYER_EQ_BANDS)
            .map(|index| band(PlayerEqBandKind::Peak, 100.0 + index as f32, 1.0, 0.0))
            .collect(),
    };
    let normalized = normalize_player_eq_settings(&raw);
    assert_eq!(normalized.bands.len(), MAX_PLAYER_EQ_BANDS);

    let flat = PlayerEqSettings::default();
    assert!(flat.to_engine().is_flat());
    assert_eq!(flat.to_engine().response_db(1_000.0, 48_000), 0.0);
}

#[test]
fn eq_ranges_match_the_engine() {
    assert_eq!(MAX_PLAYER_EQ_BANDS, syncify_player::eq::MAX_EQ_BANDS);
    assert_eq!(
        MIN_PLAYER_EQ_FREQUENCY_HZ,
        syncify_player::eq::MIN_EQ_FREQUENCY_HZ
    );
    assert_eq!(MIN_PLAYER_EQ_Q, syncify_player::eq::MIN_EQ_Q);
    assert_eq!(MAX_PLAYER_EQ_Q, syncify_player::eq::MAX_EQ_Q);
    assert_eq!(MAX_PLAYER_EQ_GAIN_DB, syncify_player::eq::MAX_EQ_GAIN_DB);
}

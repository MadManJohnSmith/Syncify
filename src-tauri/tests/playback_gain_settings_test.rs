//! P07b (#415) y P08 (#139): persistencia y validación del ajuste de ganancia
//! de reproducción.
//!
//! El motor de #408 entiende `off`/`track`/`album`; el motor AGC de #139 añade
//! `agc` como modo alternativo. Este test fija el contrato de la capa de
//! preferencias: apagado con el target de referencia por defecto, roundtrip en
//! SQLite separado del etiquetado de descarga, exclusividad entre AGC y
//! ReplayGain, límites inclusivos, rechazo de valores fuera de rango por IPC y
//! degradación segura de filas KV corruptas.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::sync::Arc;
use syncify_player::gain::GainMode;
use syncify_tauri_lib::commands::settings::{
    perform_get_playback_gain_settings, perform_set_playback_gain_settings,
    validate_playback_gain_target_lufs, PlaybackGainMode, PlaybackGainSettings,
    DEFAULT_PLAYBACK_GAIN_TARGET_LUFS, MAX_PLAYBACK_GAIN_TARGET_LUFS,
    MIN_PLAYBACK_GAIN_TARGET_LUFS, PLAYBACK_GAIN_MODE_KEY, PLAYBACK_GAIN_TARGET_LUFS_KEY,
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

async fn stored_value(pool: &SqlitePool, key: &str) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await
        .expect("read settings KV")
}

async fn write_stored_value(pool: &SqlitePool, key: &str, value: &str) {
    sqlx::query(
        "INSERT INTO settings (key, value, updated_at) VALUES (?, ?, datetime('now')) \
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
    )
    .bind(key)
    .bind(value)
    .execute(pool)
    .await
    .expect("seed settings KV");
}

#[test]
fn default_target_is_the_engine_reference() {
    assert_eq!(
        DEFAULT_PLAYBACK_GAIN_TARGET_LUFS,
        syncify_player::gain::REPLAYGAIN_REFERENCE_LUFS as f64,
        "sin target explícito la etiqueta debe aplicarse sin desplazamiento"
    );
    assert_eq!(PlaybackGainSettings::default().mode, PlaybackGainMode::Off);
    assert!(
        !PlaybackGainSettings::default()
            .agc_engine_settings()
            .enabled,
        "AGC debe nacer apagado"
    );
}

#[test]
fn mode_parses_only_the_four_engine_values() {
    assert_eq!(PlaybackGainMode::parse("off"), Some(PlaybackGainMode::Off));
    assert_eq!(
        PlaybackGainMode::parse(" Track "),
        Some(PlaybackGainMode::Track)
    );
    assert_eq!(
        PlaybackGainMode::parse("ALBUM"),
        Some(PlaybackGainMode::Album)
    );
    assert_eq!(
        PlaybackGainMode::parse(" AGC "),
        Some(PlaybackGainMode::Agc)
    );
    assert_eq!(PlaybackGainMode::parse("both"), None);
    assert_eq!(PlaybackGainMode::parse("smart"), None);
    assert_eq!(PlaybackGainMode::parse(""), None);
}

#[test]
fn agc_and_replaygain_are_mutually_exclusive_at_the_engine_boundary() {
    let agc = PlaybackGainSettings {
        mode: PlaybackGainMode::Agc,
        target_lufs: -16.0,
    };
    assert!(
        agc.agc_engine_settings().enabled,
        "el modo agc enciende el motor AGC"
    );
    assert_eq!(
        agc.replaygain_engine_settings().mode,
        GainMode::Off,
        "en modo agc el motor de etiquetas debe quedar apagado"
    );

    for mode in [PlaybackGainMode::Track, PlaybackGainMode::Album] {
        let replaygain = PlaybackGainSettings {
            mode,
            target_lufs: -16.0,
        };
        assert!(
            !replaygain.agc_engine_settings().enabled,
            "{mode:?} no puede encender AGC a la vez"
        );
        assert_ne!(
            replaygain.replaygain_engine_settings().mode,
            GainMode::Off,
            "{mode:?} sí enciende ReplayGain"
        );
    }

    let off = PlaybackGainSettings::default();
    assert!(!off.agc_engine_settings().enabled);
    assert_eq!(off.replaygain_engine_settings().mode, GainMode::Off);
}

#[tokio::test]
async fn playback_gain_defaults_to_off_and_persists_across_reads() {
    let (state, pool) = setup_app_state().await;

    assert_eq!(
        perform_get_playback_gain_settings(&pool).await.unwrap(),
        PlaybackGainSettings::default(),
        "an untouched database must read as off with the reference target"
    );
    assert!(
        stored_value(&pool, PLAYBACK_GAIN_MODE_KEY).await.is_none(),
        "reading must not write a default mode row"
    );
    assert!(
        stored_value(&pool, PLAYBACK_GAIN_TARGET_LUFS_KEY)
            .await
            .is_none(),
        "reading must not write a default target row"
    );

    let saved = perform_set_playback_gain_settings(
        &pool,
        PlaybackGainSettings {
            mode: PlaybackGainMode::Album,
            target_lufs: -14.0,
        },
    )
    .await
    .unwrap();
    assert_eq!(saved.mode, PlaybackGainMode::Album);
    assert_eq!(saved.target_lufs, -14.0);
    assert_eq!(
        stored_value(&pool, PLAYBACK_GAIN_MODE_KEY).await.as_deref(),
        Some("album")
    );
    assert_eq!(
        stored_value(&pool, PLAYBACK_GAIN_TARGET_LUFS_KEY)
            .await
            .as_deref(),
        Some("-14")
    );

    // Una lectura nueva (equivalente a reiniciar la app) ve el valor guardado.
    let reread = perform_get_playback_gain_settings(&state.db).await.unwrap();
    assert_eq!(reread.mode, PlaybackGainMode::Album);
    assert_eq!(reread.target_lufs, -14.0);

    perform_set_playback_gain_settings(
        &pool,
        PlaybackGainSettings {
            mode: PlaybackGainMode::Off,
            target_lufs: DEFAULT_PLAYBACK_GAIN_TARGET_LUFS,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        perform_get_playback_gain_settings(&pool).await.unwrap(),
        PlaybackGainSettings::default()
    );
}

#[tokio::test]
async fn agc_mode_persists_in_sqlite_and_replaces_replaygain() {
    let (_state, pool) = setup_app_state().await;

    // Primero un modo ReplayGain; el modo es una sola clave, así que AGC la
    // sustituye en vez de sumarse.
    perform_set_playback_gain_settings(
        &pool,
        PlaybackGainSettings {
            mode: PlaybackGainMode::Track,
            target_lufs: -18.0,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        stored_value(&pool, PLAYBACK_GAIN_MODE_KEY).await.as_deref(),
        Some("track")
    );

    let saved = perform_set_playback_gain_settings(
        &pool,
        PlaybackGainSettings {
            mode: PlaybackGainMode::Agc,
            target_lufs: -16.0,
        },
    )
    .await
    .unwrap();
    assert_eq!(saved.mode, PlaybackGainMode::Agc);
    assert_eq!(
        stored_value(&pool, PLAYBACK_GAIN_MODE_KEY).await.as_deref(),
        Some("agc"),
        "AGC se persiste como su propio modo, no junto a track"
    );
    assert_eq!(
        stored_value(&pool, PLAYBACK_GAIN_TARGET_LUFS_KEY)
            .await
            .as_deref(),
        Some("-16")
    );

    // Una lectura nueva (equivalente a reiniciar la app) ve AGC y mantiene
    // apagado el motor de etiquetas.
    let reread = perform_get_playback_gain_settings(&pool).await.unwrap();
    assert_eq!(reread.mode, PlaybackGainMode::Agc);
    assert_eq!(reread.target_lufs, -16.0);
    assert!(reread.agc_engine_settings().enabled);
    assert_eq!(reread.replaygain_engine_settings().mode, GainMode::Off);
}

#[tokio::test]
async fn playback_gain_accepts_both_inclusive_bounds() {
    let (_state, pool) = setup_app_state().await;

    let low = perform_set_playback_gain_settings(
        &pool,
        PlaybackGainSettings {
            mode: PlaybackGainMode::Track,
            target_lufs: MIN_PLAYBACK_GAIN_TARGET_LUFS,
        },
    )
    .await
    .unwrap();
    assert_eq!(low.target_lufs, MIN_PLAYBACK_GAIN_TARGET_LUFS);
    assert_eq!(validate_playback_gain_target_lufs(-35.0), Ok(-35.0));

    let high = perform_set_playback_gain_settings(
        &pool,
        PlaybackGainSettings {
            mode: PlaybackGainMode::Track,
            target_lufs: MAX_PLAYBACK_GAIN_TARGET_LUFS,
        },
    )
    .await
    .unwrap();
    assert_eq!(high.target_lufs, MAX_PLAYBACK_GAIN_TARGET_LUFS);
    assert_eq!(
        perform_get_playback_gain_settings(&pool)
            .await
            .unwrap()
            .target_lufs,
        MAX_PLAYBACK_GAIN_TARGET_LUFS
    );
}

#[tokio::test]
async fn playback_gain_rejects_targets_outside_the_range_without_writing() {
    let (_state, pool) = setup_app_state().await;
    perform_set_playback_gain_settings(
        &pool,
        PlaybackGainSettings {
            mode: PlaybackGainMode::Track,
            target_lufs: -18.0,
        },
    )
    .await
    .unwrap();

    for invalid in [
        MIN_PLAYBACK_GAIN_TARGET_LUFS - 0.1,
        MAX_PLAYBACK_GAIN_TARGET_LUFS + 0.1,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        let error = perform_set_playback_gain_settings(
            &pool,
            PlaybackGainSettings {
                mode: PlaybackGainMode::Album,
                target_lufs: invalid,
            },
        )
        .await
        .expect_err("out-of-range target must be rejected");
        assert!(
            error.contains("must be between -35 and -6"),
            "unexpected rejection message: {error}"
        );
        assert_eq!(
            stored_value(&pool, PLAYBACK_GAIN_MODE_KEY).await.as_deref(),
            Some("track"),
            "a rejected write must leave the previous mode untouched"
        );
        assert_eq!(
            stored_value(&pool, PLAYBACK_GAIN_TARGET_LUFS_KEY)
                .await
                .as_deref(),
            Some("-18"),
            "a rejected write must leave the previous target untouched"
        );
    }
}

#[tokio::test]
async fn corrupt_rows_read_as_safe_defaults_without_rewriting() {
    let (_state, pool) = setup_app_state().await;

    write_stored_value(&pool, PLAYBACK_GAIN_MODE_KEY, "both").await;
    write_stored_value(&pool, PLAYBACK_GAIN_TARGET_LUFS_KEY, "loud").await;

    let settings = perform_get_playback_gain_settings(&pool).await.unwrap();
    assert_eq!(settings.mode, PlaybackGainMode::Off);
    assert_eq!(settings.target_lufs, DEFAULT_PLAYBACK_GAIN_TARGET_LUFS);
    assert_eq!(
        stored_value(&pool, PLAYBACK_GAIN_MODE_KEY).await.as_deref(),
        Some("both"),
        "reading must not silently rewrite a corrupt row"
    );
    assert_eq!(
        stored_value(&pool, PLAYBACK_GAIN_TARGET_LUFS_KEY)
            .await
            .as_deref(),
        Some("loud")
    );

    // Un target numérico fuera de rango se satura al límite al leer.
    write_stored_value(&pool, PLAYBACK_GAIN_MODE_KEY, "track").await;
    write_stored_value(&pool, PLAYBACK_GAIN_TARGET_LUFS_KEY, "99").await;
    assert_eq!(
        perform_get_playback_gain_settings(&pool)
            .await
            .unwrap()
            .target_lufs,
        MAX_PLAYBACK_GAIN_TARGET_LUFS
    );

    write_stored_value(&pool, PLAYBACK_GAIN_TARGET_LUFS_KEY, "-99").await;
    assert_eq!(
        perform_get_playback_gain_settings(&pool)
            .await
            .unwrap()
            .target_lufs,
        MIN_PLAYBACK_GAIN_TARGET_LUFS
    );
}

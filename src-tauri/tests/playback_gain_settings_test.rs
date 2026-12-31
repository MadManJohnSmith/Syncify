//! P07b (#415) y P08 (#139): persistencia y validación del ajuste de ganancia
//! de reproducción.
//!
//! El motor de #408 entiende `off`/`track`/`album`; el motor AGC de #139 añade
//! `agc` como modo alternativo. Este test fija el contrato de la capa de
//! preferencias: apagado con el target de referencia por defecto, roundtrip en
//! SQLite separado del etiquetado de descarga, exclusividad entre AGC y
//! ReplayGain, límites inclusivos, rechazo de valores fuera de rango por IPC y
//! degradación segura de filas KV corruptas.

use sqlx::sqlite::SqlitePool;
use std::sync::Arc;
use syncify_player::gain::{GainMode, ReplayGain};
use syncify_tauri_lib::commands::settings::{
    perform_get_playback_gain_settings, perform_set_playback_gain_settings,
    set_playback_gain_settings, PlaybackGainMode, PlaybackGainSettings,
    DEFAULT_PLAYBACK_GAIN_TARGET_LUFS, MAX_PLAYBACK_GAIN_TARGET_LUFS,
    MIN_PLAYBACK_GAIN_TARGET_LUFS, PLAYBACK_GAIN_MODE_KEY, PLAYBACK_GAIN_TARGET_LUFS_KEY,
};
use syncify_tauri_lib::enrichment_worker::EnrichmentWorkerState;
use syncify_tauri_lib::services::playback_session::{load_track_replaygain, PlayerState};
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::AppState;
use tauri::Manager;

async fn setup_app_state() -> (AppState, SqlitePool) {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    let state = AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(3),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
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

#[tokio::test]
async fn saving_the_setting_reaches_the_player() {
    let (state, _pool) = setup_app_state().await;
    let app = tauri::test::mock_app();
    app.manage(state);
    app.manage(PlayerState::default());

    for mode in [PlaybackGainMode::Album, PlaybackGainMode::Agc] {
        let settings = PlaybackGainSettings {
            mode,
            target_lufs: -14.0,
        };
        set_playback_gain_settings(
            app.state::<AppState>(),
            app.state::<PlayerState>(),
            settings,
        )
        .await
        .expect("save");
        assert_eq!(
            app.state::<PlayerState>().playback_gain().unwrap(),
            (
                settings.replaygain_engine_settings(),
                settings.agc_engine_settings()
            ),
        );
    }
}

#[tokio::test]
async fn track_replaygain_reads_valid_missing_and_corrupt_columns() {
    let (_state, pool) = setup_app_state().await;
    let insert = "INSERT INTO tracks (title, replaygain_track_gain, replaygain_track_peak, \
                  replaygain_album_gain, replaygain_album_peak) VALUES ('t', ?, ?, ?, ?) \
                  RETURNING id";
    let tagged: i64 = sqlx::query_scalar(insert)
        .bind("-6.50 dB")
        .bind("0.5")
        .bind("+3.00 dB")
        .bind("0.75")
        .fetch_one(&pool)
        .await
        .unwrap();
    let broken: i64 = sqlx::query_scalar(insert)
        .bind("loud")
        .bind("-1")
        .bind(None::<String>)
        .bind("")
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(
        load_track_replaygain(&pool, tagged).await,
        ReplayGain {
            track_gain_db: Some(-6.5),
            track_peak: Some(0.5),
            album_gain_db: Some(3.0),
            album_peak: Some(0.75),
        }
    );
    assert_eq!(
        load_track_replaygain(&pool, broken).await,
        ReplayGain::default()
    );
    assert_eq!(
        load_track_replaygain(&pool, tagged + 1000).await,
        ReplayGain::default()
    );
}

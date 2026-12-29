//! Tests for output device resolution and hot-switching via `SimulatedBackend`.

mod common;

use std::time::Duration;

use syncify_player::agc::AgcSettings;
use syncify_player::crossfade::CrossfadeConfig;
use syncify_player::eq::{EqBand, EqSettings};
use syncify_player::gain::{GainMode, GainSettings, ReplayGain};
use syncify_player::sim::{SimulatedBackend, VirtualClock};
use syncify_player::{
    resolve_output_device_status, EngineState, GaplessState, OutputDeviceInfo, OutputDeviceStatus,
    PlayerEngine,
};

fn sample_devices() -> Vec<OutputDeviceInfo> {
    vec![
        OutputDeviceInfo {
            id: "alsa:default".to_string(),
            name: "Built-in Speakers".to_string(),
            is_default: true,
        },
        OutputDeviceInfo {
            id: "alsa:usb-dac".to_string(),
            name: "Schiit Modi USB DAC".to_string(),
            is_default: false,
        },
    ]
}

#[test]
fn resolve_status_picks_system_default_when_none_requested() {
    let status = resolve_output_device_status(None, &sample_devices());
    assert_eq!(status.requested_id, None);
    assert_eq!(status.active_id.as_deref(), Some("alsa:default"));
    assert_eq!(status.active_name.as_deref(), Some("Built-in Speakers"));
    assert!(status.using_default);
    assert_eq!(status.fallback_reason, None);
}

#[test]
fn resolve_status_picks_matching_external_dac() {
    let status = resolve_output_device_status(Some("alsa:usb-dac"), &sample_devices());
    assert_eq!(status.requested_id.as_deref(), Some("alsa:usb-dac"));
    assert_eq!(status.active_id.as_deref(), Some("alsa:usb-dac"));
    assert_eq!(status.active_name.as_deref(), Some("Schiit Modi USB DAC"));
    assert!(!status.using_default);
    assert_eq!(status.fallback_reason, None);
}

#[test]
fn resolve_status_falls_back_to_default_when_saved_dac_is_missing() {
    let status = resolve_output_device_status(Some("alsa:unplugged-dac"), &sample_devices());
    assert_eq!(status.requested_id.as_deref(), Some("alsa:unplugged-dac"));
    assert_eq!(status.active_id.as_deref(), Some("alsa:default"));
    assert_eq!(status.active_name.as_deref(), Some("Built-in Speakers"));
    assert!(status.using_default);
    assert_eq!(
        status.fallback_reason.as_deref(),
        Some(syncify_player::OUTPUT_DEVICE_UNAVAILABLE_REASON),
        "missing saved device must report a plain-language fallback reason"
    );
    assert!(
        !status
            .fallback_reason
            .as_deref()
            .unwrap()
            .contains("alsa:unplugged-dac"),
        "fallback reason must not leak raw device IDs"
    );
    assert!(
        !syncify_player::OUTPUT_DEVICE_OPEN_FAILED_REASON.contains('{'),
        "open-failed fallback reason must be plain language without error interpolation"
    );
}

#[test]
fn hot_switch_while_playing_preserves_position_state_dsp_and_clears_gapless() {
    let dir = tempfile::tempdir().unwrap();
    let track1 = dir.path().join("track1.wav");
    let track2 = dir.path().join("track2.wav");
    common::write_sine_wav(&track1, 48_000, 10.0);
    common::write_sine_wav(&track2, 48_000, 10.0);

    let clock1 = VirtualClock::new();
    let backend1 = SimulatedBackend::new(clock1.clone());
    let handle1 = backend1.handle();
    let mut engine = PlayerEngine::with_backend(Box::new(backend1));

    // Configure volume, rate, EQ, ReplayGain, and crossfade before loading.
    let eq = EqSettings::from_bands([EqBand::peak(1000.0, 1.0, 3.0)]);
    let gain = GainSettings {
        mode: GainMode::Track,
        target_lufs: -18.0,
        ..GainSettings::default()
    };
    engine.set_volume(0.75);
    engine.set_rate(1.25);
    engine.set_eq(eq);
    engine.set_playback_gain(gain, AgcSettings::disabled());
    engine.set_crossfade(CrossfadeConfig::from_secs(2.0));

    let rg = ReplayGain {
        track_gain_db: Some(-4.0),
        ..Default::default()
    };
    engine.load_with_gain(&track1, true, rg).unwrap();
    engine.prefetch_next(&track2).unwrap();
    assert!(matches!(
        engine.gapless_state(),
        GaplessState::Queued { .. }
    ));

    // Advance 2.4s virtual time at 1.25x speed => 3.0s track position.
    clock1.advance(Duration::from_millis(2400));
    let pos_before = engine.position();
    assert!(
        (pos_before.as_secs_f64() - 3.0).abs() < 0.05,
        "expected ~3.0s before switch, got {:?}",
        pos_before
    );

    // Hot-switch to a new backend (simulating switching to USB DAC).
    let clock2 = VirtualClock::new();
    let backend2 = SimulatedBackend::new(clock2);
    let handle2 = backend2.handle();
    let dac_status = OutputDeviceStatus {
        requested_id: Some("alsa:usb-dac".to_string()),
        active_id: Some("alsa:usb-dac".to_string()),
        active_name: Some("Schiit Modi USB DAC".to_string()),
        using_default: false,
        fallback_reason: None,
    };

    engine
        .switch_backend(Box::new(backend2), dac_status.clone())
        .unwrap();

    // Old backend stopped; new backend playing at restored position with volume & rate.
    assert_eq!(handle1.queued(), 0);
    assert_eq!(engine.state(), EngineState::Playing);
    assert_eq!(engine.output_device_status(), &dac_status);
    assert!(
        (engine.position().as_secs_f64() - pos_before.as_secs_f64()).abs() < 0.05,
        "expected position near {:?}, got {:?}",
        pos_before,
        engine.position()
    );
    assert!((engine.volume() - 0.75).abs() < 1e-6);
    assert!((engine.rate() - 1.25).abs() < 1e-6);
    assert!((handle2.speed() - 1.25).abs() < 1e-6);
    assert_eq!(engine.eq(), &eq);
    assert_eq!(engine.playback_gain().0, gain);
    assert_eq!(engine.crossfade(), CrossfadeConfig::from_secs(2.0));
    // Gapless prefetch state must be cleared so it cannot diverge from the new sink.
    assert_eq!(engine.gapless_state(), GaplessState::Idle);
    assert_eq!(handle2.queued(), 1);
}

#[test]
fn hot_switch_while_paused_stays_paused_at_same_position() {
    let dir = tempfile::tempdir().unwrap();
    let track = dir.path().join("track.wav");
    common::write_sine_wav(&track, 48_000, 10.0);

    let clock1 = VirtualClock::new();
    let backend1 = SimulatedBackend::new(clock1.clone());
    let mut engine = PlayerEngine::with_backend(Box::new(backend1));
    engine.load(&track, true).unwrap();
    clock1.advance(Duration::from_secs(4));
    engine.pause();
    assert_eq!(engine.state(), EngineState::Paused);
    let paused_at = engine.position();

    let clock2 = VirtualClock::new();
    let backend2 = SimulatedBackend::new(clock2);
    let status = OutputDeviceStatus {
        requested_id: Some("usb-dac".to_string()),
        active_id: Some("usb-dac".to_string()),
        active_name: Some("USB DAC".to_string()),
        using_default: false,
        fallback_reason: None,
    };

    engine.switch_backend(Box::new(backend2), status).unwrap();

    assert_eq!(engine.state(), EngineState::Paused);
    assert!(
        (engine.position().as_secs_f64() - paused_at.as_secs_f64()).abs() < 0.05,
        "expected paused position near {:?}, got {:?}",
        paused_at,
        engine.position()
    );
}

#[test]
fn hot_switch_while_stopped_updates_status_and_stays_stopped() {
    let clock1 = VirtualClock::new();
    let mut engine = PlayerEngine::with_backend(Box::new(SimulatedBackend::new(clock1)));
    engine.set_volume(0.5);
    engine.set_rate(1.5);

    let clock2 = VirtualClock::new();
    let backend2 = SimulatedBackend::new(clock2);
    let handle2 = backend2.handle();
    let status = OutputDeviceStatus {
        requested_id: Some("usb-dac".to_string()),
        active_id: Some("usb-dac".to_string()),
        active_name: Some("USB DAC".to_string()),
        using_default: false,
        fallback_reason: None,
    };

    engine
        .switch_backend(Box::new(backend2), status.clone())
        .unwrap();

    assert_eq!(engine.state(), EngineState::Stopped);
    assert_eq!(engine.output_device_status(), &status);
    assert!((handle2.speed() - 1.5).abs() < 1e-6);
    assert_eq!(handle2.queued(), 0);
}

//! Pruebas de paridad entre preparación fuera del lock (`prepare_track` +
//! `install_prepared`) y `load_with_gain`.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use syncify_player::agc::AgcSettings;
use syncify_player::eq::{EqBand, EqSettings};
use syncify_player::gain::{GainSettings, ReplayGain};
use syncify_player::sim::{SimulatedBackend, VirtualClock};
use syncify_player::{
    prepare_track, DspSnapshot, EngineError, EngineSource, EngineState, OutputDeviceStatus,
    PlaybackBackend, PlayerEngine,
};

#[derive(Default)]
struct CaptureState {
    samples: Vec<f32>,
    volume: f32,
    speed: f32,
    paused: bool,
    stopped_count: usize,
    seek_zero_count: usize,
    queued: usize,
}

struct CapturingBackend {
    state: Arc<Mutex<CaptureState>>,
    sample_limit: usize,
}

impl CapturingBackend {
    fn new(sample_limit: usize) -> (Self, Arc<Mutex<CaptureState>>) {
        let state = Arc::new(Mutex::new(CaptureState::default()));
        (
            Self {
                state: Arc::clone(&state),
                sample_limit,
            },
            state,
        )
    }
}

impl PlaybackBackend for CapturingBackend {
    fn append(&self, source: EngineSource) {
        let captured: Vec<f32> = source.take(self.sample_limit).collect();
        let mut s = self.state.lock().unwrap();
        s.samples = captured;
        s.queued = 1;
    }

    fn play(&self) {
        self.state.lock().unwrap().paused = false;
    }

    fn pause(&self) {
        self.state.lock().unwrap().paused = true;
    }

    fn is_paused(&self) -> bool {
        self.state.lock().unwrap().paused
    }

    fn stop(&self) {
        let mut s = self.state.lock().unwrap();
        s.stopped_count += 1;
        s.queued = 0;
    }

    fn set_volume(&self, volume: f32) {
        self.state.lock().unwrap().volume = volume;
    }

    fn set_speed(&self, rate: f32) {
        self.state.lock().unwrap().speed = rate;
    }

    fn try_seek(&self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        if pos == Duration::ZERO {
            self.state.lock().unwrap().seek_zero_count += 1;
        }
        Ok(())
    }

    fn get_pos(&self) -> Duration {
        Duration::ZERO
    }

    fn empty(&self) -> bool {
        self.state.lock().unwrap().queued == 0
    }

    fn queued_sources(&self) -> usize {
        self.state.lock().unwrap().queued
    }
}

#[test]
fn prepare_and_install_matches_load_with_gain_for_metadata_and_dsp_chains() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("tone.wav");
    common::write_sine_wav(&wav, 8000, 0.5);

    let eq = EqSettings::from_bands([EqBand::peak(440.0, 1.0, 4.5)]);
    let rg = ReplayGain::from_tag_strings(Some("-6.0 dB"), Some("0.9"), None, None);

    let cases = [
        ("flat", DspSnapshot::default(), true, 0.75_f32, 1.25_f32),
        (
            "eq+replaygain",
            DspSnapshot {
                eq,
                gain: GainSettings::track(),
                agc: AgcSettings::disabled(),
                replaygain: rg,
            },
            false,
            0.6_f32,
            0.9_f32,
        ),
        (
            "eq+agc",
            DspSnapshot {
                eq,
                gain: GainSettings::track(),
                agc: AgcSettings::enabled(),
                replaygain: rg,
            },
            true,
            0.85_f32,
            1.1_f32,
        ),
    ];

    for (label, dsp, autoplay, volume, rate) in cases {
        let (backend_direct, cap_direct) = CapturingBackend::new(512);
        let mut engine_direct = PlayerEngine::with_backend(Box::new(backend_direct));
        engine_direct.set_eq(dsp.eq);
        engine_direct.set_playback_gain(dsp.gain, dsp.agc);
        engine_direct.set_volume(volume);
        engine_direct.set_rate(rate);
        let loaded_direct = engine_direct
            .load_with_gain(&wav, autoplay, dsp.replaygain)
            .expect("direct load");

        let (backend_split, cap_split) = CapturingBackend::new(512);
        let mut engine_split = PlayerEngine::with_backend(Box::new(backend_split));
        engine_split.set_eq(dsp.eq);
        engine_split.set_playback_gain(dsp.gain, dsp.agc);
        engine_split.set_volume(volume);
        engine_split.set_rate(rate);
        let prepared = prepare_track(&wav, dsp).expect("prepare_track");
        assert_eq!(prepared.path(), wav.as_path(), "{label}");
        assert_eq!(prepared.duration(), loaded_direct.duration, "{label}");
        let loaded_split = engine_split.install_prepared(prepared, autoplay, None);

        assert_eq!(loaded_split, loaded_direct, "{label}: LoadedTrack mismatch");
        assert_eq!(
            engine_split.state(),
            engine_direct.state(),
            "{label}: state"
        );
        assert_eq!(
            engine_split.loaded(),
            engine_direct.loaded(),
            "{label}: loaded"
        );

        let s_direct = cap_direct.lock().unwrap();
        let s_split = cap_split.lock().unwrap();
        assert_eq!(s_split.samples.len(), 512, "{label}: captured sample count");
        assert_eq!(
            s_split.samples, s_direct.samples,
            "{label}: DSP output samples must be bit-identical"
        );
        assert_eq!(s_split.volume, s_direct.volume, "{label}: volume");
        assert_eq!(s_split.speed, s_direct.speed, "{label}: speed");
        assert_eq!(s_split.paused, s_direct.paused, "{label}: paused");
        assert_eq!(
            s_split.seek_zero_count, s_direct.seek_zero_count,
            "{label}: try_seek(0)"
        );
    }
}

#[test]
fn prepare_track_maps_file_not_found_and_decode_errors_identically_to_load_with_gain() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("does-not-exist.wav");
    let corrupt = dir.path().join("corrupt.wav");
    std::fs::write(&corrupt, b"not a valid audio file at all").unwrap();

    let clock = VirtualClock::new();
    let mut engine = PlayerEngine::with_backend(Box::new(SimulatedBackend::new(clock)));

    let err_direct_missing = engine
        .load_with_gain(&missing, true, ReplayGain::default())
        .unwrap_err();
    let err_split_missing = prepare_track(&missing, DspSnapshot::default())
        .err()
        .expect("missing file should fail");
    assert!(matches!(err_direct_missing, EngineError::FileNotFound));
    assert!(matches!(err_split_missing, EngineError::FileNotFound));
    assert_eq!(
        err_split_missing.to_string(),
        err_direct_missing.to_string()
    );

    let err_direct_corrupt = engine
        .load_with_gain(&corrupt, true, ReplayGain::default())
        .unwrap_err();
    let err_split_corrupt = prepare_track(&corrupt, DspSnapshot::default())
        .err()
        .expect("corrupt file should fail");
    assert!(matches!(err_direct_corrupt, EngineError::Decode(_)));
    assert!(matches!(err_split_corrupt, EngineError::Decode(_)));
    assert_eq!(
        err_split_corrupt.to_string(),
        err_direct_corrupt.to_string()
    );
}

#[test]
fn install_prepared_swaps_preopened_backend_and_applies_volume_and_speed() {
    let dir = tempfile::tempdir().unwrap();
    let wav = dir.path().join("track.wav");
    common::write_sine_wav(&wav, 8000, 0.5);

    let (old_backend, old_state) = CapturingBackend::new(64);
    let (new_backend, new_state) = CapturingBackend::new(64);
    let mut engine = PlayerEngine::with_backend(Box::new(old_backend));
    engine.set_volume(0.42);
    engine.set_rate(1.35);

    let new_status = OutputDeviceStatus {
        requested_id: Some("usb-dac".to_string()),
        active_id: Some("usb-dac".to_string()),
        active_name: Some("USB DAC".to_string()),
        using_default: false,
        fallback_reason: None,
    };

    let prepared = prepare_track(&wav, DspSnapshot::default()).expect("prepare");
    let loaded = engine.install_prepared(
        prepared,
        true,
        Some((Box::new(new_backend), new_status.clone())),
    );

    assert_eq!(loaded.path, wav);
    assert_eq!(engine.state(), EngineState::Playing);
    assert_eq!(engine.output_device_status(), &new_status);
    assert!(
        old_state.lock().unwrap().stopped_count >= 1,
        "previous backend must be stopped before swap"
    );
    let ns = new_state.lock().unwrap();
    assert!((ns.volume - 0.42).abs() < 1e-6);
    assert!((ns.speed - 1.35).abs() < 1e-6);
    assert!(!ns.paused);
    assert_eq!(ns.seek_zero_count, 1);
}

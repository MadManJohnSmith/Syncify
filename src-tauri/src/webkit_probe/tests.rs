//! Pruebas puras y de proceso del probe de composición WebKitGTK.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tempfile::TempDir;

use super::child_request_from_args;
use super::environment::{
    fingerprint_display, fingerprint_wayland_display, select_backend, EnvironmentFingerprint,
};
use super::policy::{
    decide, recovery_override, AttemptLedger, CompositionMode, PolicyInput, ProbeOutcome,
    RenderingRoute, COMPATIBLE_ARG, COMPOSITION_MODE_ARG,
};
use super::report::{assess, Backend, FrameAssessment, ProbeEvidence, Verdict};
use super::supervisor::{supervise, Supervision};
use super::{
    apply_diagnostic_failure, changed_pixels, child_working_dir, configure_child_environment,
    diagnostics_from_bytes, evidence_assessment, parse_evidence_bytes, pixel_stats,
    supervision_failure,
};
use crate::cmd_utils::create_tokio_command;

fn evidence() -> ProbeEvidence {
    ProbeEvidence {
        ready: true,
        hidden: Some(false),
        viewable: true,
        observed_backend: Some(Backend::X11),
        frames_delta: 60,
        paints_delta: 60,
        acceleration_policy: "always".into(),
        ..ProbeEvidence::default()
    }
}

fn x11_pixels() -> ProbeEvidence {
    let mut value = evidence();
    value.window.available = true;
    value.window.capture_supported = true;
    value.window.width = 480;
    value.window.height = 360;
    value.window.red_px = 3697;
    value.window_red_px_t1 = 3697;
    value.window.colored_px = 20_000;
    value.window.max_channel = 242;
    value.window.changed_px = Some(7518);
    value.snapshot.available = true;
    value.snapshot.red_px = 3700;
    value
}

#[test]
fn backend_matrix_keeps_session_and_effective_backend_separate() {
    let cases = [
        (
            None,
            Some("x11"),
            Some(":0"),
            Some("wayland-1"),
            Some(Backend::X11),
        ),
        (
            None,
            Some("wayland"),
            Some(":0"),
            Some("wayland-1"),
            Some(Backend::Wayland),
        ),
        (
            Some("x11"),
            Some("wayland"),
            Some(":0"),
            Some("wayland-1"),
            Some(Backend::X11),
        ),
        (
            Some("wayland"),
            Some("x11"),
            Some(":0"),
            Some("wayland-1"),
            Some(Backend::Wayland),
        ),
        (Some("x11"), Some("wayland"), None, Some("wayland-1"), None),
        (Some("wayland"), Some("x11"), Some(":0"), None, None),
        (None, Some("tty"), Some(":0"), Some("wayland-1"), None),
        (None, Some("x11"), None, Some("wayland-1"), None),
        (None, Some("wayland"), Some(":0"), None, None),
        (None, None, Some(":0"), None, Some(Backend::X11)),
        (None, None, None, Some("wayland-1"), Some(Backend::Wayland)),
        (None, None, Some(":0"), Some("wayland-1"), None),
        (None, None, None, None, None),
        (Some("broadway"), None, Some(":0"), None, None),
    ];

    for (gdk, session, display, wayland, expected) in cases {
        assert_eq!(
            select_backend(gdk, session, display, wayland),
            expected,
            "gdk={gdk:?} session={session:?} display={display:?} wayland={wayland:?}"
        );
    }
}

#[test]
fn fingerprint_endpoints_do_not_leak_remote_hosts_users_or_temp_paths() {
    assert_eq!(fingerprint_display(":0".into()), ":0");
    let remote = fingerprint_display("private-host.example:7".into());
    assert!(remote.starts_with("remote:"));
    assert!(!remote.contains("private-host.example"));
    assert_eq!(
        fingerprint_display("unix:/tmp/private/.X11-unix/X0".into()),
        "unix-local:0"
    );
    assert_eq!(
        fingerprint_wayland_display("/run/user/1234/wayland-7".into()),
        "socket:wayland-7"
    );
}

#[test]
fn fingerprint_key_is_stable_and_every_material_field_invalidates_it() {
    let base = EnvironmentFingerprint::minimal(Some(Backend::X11));
    assert_eq!(base.key(), base.clone().key());
    assert!(!base.is_complete());

    let mut changes = Vec::new();
    let mut value = base.clone();
    value.backend = Some(Backend::Wayland);
    changes.push(value.key());
    let mut value = base.clone();
    value.session_type = "wayland".into();
    changes.push(value.key());
    let mut value = base.clone();
    value.driver_version = "580.196.07".into();
    changes.push(value.key());
    let mut value = base.clone();
    value.webkitgtk_version = "2.54.3".into();
    changes.push(value.key());
    let mut value = base.clone();
    value.mesa_version = "26.3.1".into();
    changes.push(value.key());
    let mut value = base.clone();
    value.mesa_source = "pacman".into();
    changes.push(value.key());
    let mut value = base.clone();
    value.drm_devices.push(super::environment::DrmDevice {
        node: "card1".into(),
        driver: "i915".into(),
        driver_version: "kernel:test".into(),
        pci_id: Some("8086:9A49".into()),
    });
    changes.push(value.key());
    let mut value = base.clone();
    value.rendering_overrides.dri_prime = Some("selected-gpu".into());
    changes.push(value.key());
    let mut value = base.clone();
    value.probe_contract_version += 1;
    changes.push(value.key());

    for key in changes {
        assert_ne!(key, base.key());
    }
}

#[test]
fn incomplete_fingerprint_or_wrong_child_backend_never_yields_supported() {
    let evidence = x11_pixels();
    assert_eq!(
        evidence_assessment(&evidence, Backend::X11, false).verdict,
        Verdict::Inconclusive
    );
    let mut wrong_backend = evidence.clone();
    wrong_backend.requested_backend = Backend::Wayland;
    assert_eq!(
        evidence_assessment(&wrong_backend, Backend::X11, true).verdict,
        Verdict::Inconclusive
    );
    assert_eq!(
        evidence_assessment(&evidence, Backend::X11, true).verdict,
        Verdict::Supported
    );
}

#[test]
fn child_environment_scrubs_credentials_and_redirects_home() {
    const SECRET: &str = "SYNCIFY_WEBKIT_PROBE_TEST_SECRET";
    let previous = std::env::var_os(SECRET);
    std::env::set_var(SECRET, "not-a-real-credential");
    let temp = TempDir::new().unwrap();
    let mut command = create_tokio_command("/bin/true");
    configure_child_environment(&mut command, temp.path(), Backend::X11);
    let mut has_env = |name: &str| {
        command
            .as_std_mut()
            .get_envs()
            .any(|(key, _)| key == OsStr::new(name))
    };
    assert!(!has_env(SECRET));
    assert!(!has_env("DEEZER_ARL"));
    assert!(!has_env("QOBUZ_API_SECRET"));
    assert!(has_env("HOME"));
    assert!(has_env("GDK_BACKEND"));
    assert!(has_env("XDG_DATA_HOME"));

    match previous {
        Some(value) => std::env::set_var(SECRET, value),
        None => std::env::remove_var(SECRET),
    }
}

#[test]
fn wk01_x11_gbm_black_is_rendered_not_presented() {
    let mut value = evidence();
    value.frames_delta = 0;
    value.paints_delta = 0;
    value.window.available = true;
    value.window.capture_supported = true;
    value.window.width = 480;
    value.window.height = 360;
    value.window.max_channel = 0;
    value.window.changed_px = Some(0);
    value.snapshot.available = true;
    value.snapshot.red_px = 3679;

    let assessment = assess(&value);
    assert_eq!(assessment.verdict, Verdict::Unsupported);
    assert_eq!(assessment.frame, FrameAssessment::RenderedNotPresented);
}

#[test]
fn x11_threshold_requires_marker_in_both_captures_and_meaningful_change() {
    let mut boundary = x11_pixels();
    boundary.window.red_px = 300;
    boundary.window_red_px_t1 = 300;
    boundary.window.changed_px = Some(300);
    assert_eq!(assess(&boundary).verdict, Verdict::Supported);

    let mut too_few = boundary.clone();
    too_few.window.red_px = 299;
    assert_ne!(assess(&too_few).verdict, Verdict::Supported);

    let mut missing_initial_marker = boundary.clone();
    missing_initial_marker.window_red_px_t1 = 299;
    assert_ne!(assess(&missing_initial_marker).verdict, Verdict::Supported);

    let mut too_little_change = boundary;
    too_little_change.window.changed_px = Some(299);
    assert_ne!(assess(&too_little_change).verdict, Verdict::Supported);
}

#[test]
fn black_x11_capture_is_inconclusive_without_a_compatible_control() {
    let mut value = evidence();
    value.window.available = true;
    value.window.capture_supported = true;
    value.window.width = 480;
    value.window.height = 360;
    value.window.max_channel = 0;
    value.window.changed_px = Some(0);
    value.snapshot.available = true;
    value.snapshot.red_px = 3600;

    let assessment = assess(&value);
    assert_eq!(assessment.verdict, Verdict::Inconclusive);
    assert_eq!(assessment.frame, FrameAssessment::SuspectedBlack);
}

#[test]
fn wayland_black_capture_is_paint_without_pixel_proof() {
    let mut value = evidence();
    value.requested_backend = Backend::Wayland;
    value.observed_backend = Some(Backend::Wayland);
    value.window.available = true;
    value.window.capture_supported = false;
    value.window.max_channel = 0;
    value.snapshot.available = true;
    value.snapshot.red_px = 3600;

    let assessment = assess(&value);
    assert_eq!(assessment.verdict, Verdict::Inconclusive);
    assert_eq!(assessment.frame, FrameAssessment::PaintObservedNoPixelProof);
}

#[test]
fn wayland_process_failure_is_inconclusive_but_x11_failure_is_unsupported() {
    let failed = Supervision {
        signal: Some(libc::SIGABRT),
        ..Supervision::default()
    };
    assert_eq!(
        supervision_failure(Backend::Wayland, &failed)
            .expect("failed supervision")
            .verdict,
        Verdict::Inconclusive
    );
    assert_eq!(
        supervision_failure(Backend::X11, &failed)
            .expect("failed supervision")
            .verdict,
        Verdict::Unsupported
    );
    assert!(supervision_failure(
        Backend::X11,
        &Supervision {
            exit_code: Some(0),
            ..Supervision::default()
        }
    )
    .is_none());
}

#[test]
fn pixel_stats_handle_rgb_stride_and_bgra_order() {
    let rgb = [224, 64, 64, 0, 16, 24, 32, 64, 16, 0, 0, 0];
    let stats = pixel_stats(&rgb, 2, 2, 3, 6, 0, 1, 2);
    assert_eq!(stats.red_px, 1);
    assert_eq!(stats.max_channel, 224);

    let bgra = [64, 64, 224, 255, 0, 0, 0, 255];
    let stats = pixel_stats(&bgra, 2, 1, 4, 8, 2, 1, 0);
    assert_eq!(stats.red_px, 1);
}

#[test]
fn changed_pixels_respects_stride_and_dimensions() {
    let first = [10, 10, 10, 0, 10, 10, 10, 99];
    let second = [10, 10, 10, 0, 11, 10, 10, 98];
    assert_eq!(changed_pixels(&first, &second, 2, 1, 4, 4, 8, 8), Some(1));
    assert_eq!(changed_pixels(&first, &second, 3, 1, 4, 4, 8, 8), None);
    assert_eq!(changed_pixels(&first, &second, 2, 1, 4, 3, 8, 8), None);
}

#[test]
fn child_request_parser_rejects_missing_or_invalid_backend() {
    let request = child_request_from_args([
        "--syncify-webkit-probe-child".into(),
        "/tmp/result.json".into(),
        "x11".into(),
    ]);
    let request = request.expect("flag present").expect("valid request");
    assert_eq!(request.result_path, PathBuf::from("/tmp/result.json"));
    assert_eq!(request.backend, Backend::X11);
    assert!(child_request_from_args(std::iter::empty::<OsString>()).is_none());
    assert!(child_request_from_args(["--syncify-webkit-probe-child".into()]).is_some());
}

#[test]
fn malformed_or_truncated_evidence_is_rejected() {
    assert!(parse_evidence_bytes(b"{\"schema_version\":1").is_none());
    assert!(parse_evidence_bytes(b"{}").is_none());
    let valid = serde_json::to_vec(&x11_pixels()).unwrap();
    assert!(parse_evidence_bytes(&valid).is_some());
}

#[tokio::test]
async fn supervisor_terms_a_graceful_child_but_still_reports_timeout() {
    let mut command = create_tokio_command("/bin/sh");
    command.args(["-c", "trap 'exit 0' TERM; while :; do sleep 0.05; done"]);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let outcome = supervise(command, Duration::from_millis(80), Duration::from_secs(1)).await;
    assert!(outcome.timed_out);
    assert!(!outcome.kill_escalated);
}

#[tokio::test]
async fn supervisor_kills_a_term_resistant_process_group() {
    let temp = TempDir::new().unwrap();
    let pid_file = temp.path().join("pid");
    let descendant_file = temp.path().join("descendant-pid");
    let mut command = create_tokio_command("/bin/sh");
    command.args([
        "-c",
        "trap '' TERM; echo $$ > \"$1\"; sleep 30 & echo $! > \"$2\"; wait",
        "probe-test",
    ]);
    command.arg(&pid_file).arg(&descendant_file);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let outcome = supervise(
        command,
        Duration::from_millis(120),
        Duration::from_millis(120),
    )
    .await;
    assert!(outcome.timed_out);
    assert!(outcome.kill_escalated);
    assert_eq!(outcome.signal, Some(libc::SIGKILL));

    let leader: i32 = std::fs::read_to_string(pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let descendant: i32 = std::fs::read_to_string(descendant_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    for pid in [leader, descendant] {
        for _ in 0..100 {
            let state = std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|stat| stat.rsplit(") ").next().map(|tail| tail.chars().next()));
            if !matches!(state, Some(Some('R' | 'S' | 'D'))) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let state = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| stat.rsplit(") ").next().map(|tail| tail.chars().next()));
        assert!(
            !matches!(state, Some(Some('R' | 'S' | 'D'))),
            "el proceso {pid} del grupo colgado debe estar muerto o zombi"
        );
    }
    assert!(
        unsafe { libc::kill(leader, 0) } == -1,
        "Tokio debe haber reapado al líder"
    );
}

#[tokio::test]
async fn supervisor_reports_spawn_failure_without_panicking() {
    let command = create_tokio_command("/definitely/missing/syncify-probe");
    let outcome = supervise(command, Duration::from_secs(1), Duration::from_millis(10)).await;
    assert!(outcome.spawn_error.is_some());
    assert!(!outcome.timed_out);
}

fn policy_input<'a>(
    override_mode: Option<CompositionMode>,
    preference: CompositionMode,
    probe: ProbeOutcome,
    fingerprint_complete: bool,
    fingerprint: &'a str,
    ledger: &'a AttemptLedger,
) -> PolicyInput<'a> {
    PolicyInput {
        override_mode,
        preference,
        probe,
        fingerprint_complete,
        fingerprint,
        ledger,
    }
}

#[test]
fn wk04_override_negative_probe_and_incomplete_fingerprint_decide_the_route() {
    let ledger = AttemptLedger::default();
    // (override, preferencia, sonda, fingerprint completo, modo, ruta, reason)
    let cases = [
        (
            Some(CompositionMode::Accelerated),
            CompositionMode::Compatible,
            ProbeOutcome::Unsupported,
            false,
            CompositionMode::Accelerated,
            RenderingRoute::Accelerated,
            "override-accelerated",
        ),
        // Un override a Auto es un acto explícito de este arranque: manda sobre la
        // preferencia persistida y vuelve a consultar la sonda.
        (
            Some(CompositionMode::Auto),
            CompositionMode::Compatible,
            ProbeOutcome::Supported,
            true,
            CompositionMode::Auto,
            RenderingRoute::Accelerated,
            "probe-supported",
        ),
        (
            None,
            CompositionMode::Accelerated,
            ProbeOutcome::Unsupported,
            false,
            CompositionMode::Accelerated,
            RenderingRoute::Accelerated,
            "preference-accelerated",
        ),
        (
            None,
            CompositionMode::Auto,
            ProbeOutcome::Unsupported,
            true,
            CompositionMode::Auto,
            RenderingRoute::Compatible,
            "probe-unsupported",
        ),
        (
            None,
            CompositionMode::Auto,
            ProbeOutcome::Inconclusive,
            true,
            CompositionMode::Auto,
            RenderingRoute::Compatible,
            "probe-inconclusive",
        ),
        (
            None,
            CompositionMode::Auto,
            ProbeOutcome::Skipped,
            true,
            CompositionMode::Auto,
            RenderingRoute::Compatible,
            "probe-skipped",
        ),
        (
            None,
            CompositionMode::Auto,
            ProbeOutcome::Supported,
            false,
            CompositionMode::Auto,
            RenderingRoute::Compatible,
            "fingerprint-incomplete",
        ),
        (
            None,
            CompositionMode::Auto,
            ProbeOutcome::Supported,
            true,
            CompositionMode::Auto,
            RenderingRoute::Accelerated,
            "probe-supported",
        ),
    ];
    for (override_mode, preference, probe, fingerprint_complete, mode, route, reason) in cases {
        let decision = decide(&policy_input(
            override_mode,
            preference,
            probe,
            fingerprint_complete,
            "fp-a",
            &ledger,
        ));
        assert_eq!(decision.mode, mode, "sonda {probe:?}");
        assert_eq!(decision.route, route, "sonda {probe:?}");
        assert_eq!(decision.reason, reason, "sonda {probe:?}");
    }
}

#[test]
fn wk04_accelerated_failure_is_not_retried_in_a_loop() {
    let mut ledger = AttemptLedger::default();
    assert!(!ledger.blocks_auto_acceleration("fp-a"));
    ledger.record_failure("fp-a");
    ledger.record_failure("fp-a");
    assert!(ledger.blocks_auto_acceleration("fp-a"));
    assert!(!ledger.blocks_auto_acceleration("fp-b"));
    assert_eq!(ledger.failed_fingerprint(), Some("fp-a"));

    for attempt in 0..100 {
        let decision = decide(&policy_input(
            None,
            CompositionMode::Auto,
            ProbeOutcome::Supported,
            true,
            "fp-a",
            &ledger,
        ));
        assert_eq!(
            decision.route,
            RenderingRoute::Compatible,
            "el intento {attempt} no puede repetir el arranque acelerado"
        );
        assert_eq!(decision.reason, "previous-failure-fingerprint");
    }

    // Otra clave de fingerprint (driver, WebKitGTK, Mesa o sesión distintos)
    // rearma el intento automático; la clave que falló sigue bloqueada.
    let fresh = decide(&policy_input(
        None,
        CompositionMode::Auto,
        ProbeOutcome::Supported,
        true,
        "fp-b",
        &ledger,
    ));
    assert_eq!(fresh.route, RenderingRoute::Accelerated);

    ledger.record_success();
    let recovered = decide(&policy_input(
        None,
        CompositionMode::Auto,
        ProbeOutcome::Supported,
        true,
        "fp-a",
        &ledger,
    ));
    assert_eq!(recovered.route, RenderingRoute::Accelerated);
}

fn recovery_args(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

#[test]
fn wk03a_emergency_flag_and_argument_outrank_environment() {
    let env = OsStr::new("accelerated");

    // La bandera de emergencia gana sobre la variable y sobre un argumento
    // acelerado, aparezca antes o después.
    for args in [
        recovery_args(&[COMPATIBLE_ARG]),
        recovery_args(&["--syncify-composition-mode=accelerated", COMPATIBLE_ARG]),
        recovery_args(&[COMPATIBLE_ARG, "--syncify-composition-mode=accelerated"]),
    ] {
        assert_eq!(
            recovery_override(args, Some(env)),
            Some(CompositionMode::Compatible)
        );
    }

    // El argumento manda sobre la variable; si se repite, manda el último.
    assert_eq!(
        recovery_override(
            recovery_args(&["--syncify-composition-mode=compatible"]),
            Some(env)
        ),
        Some(CompositionMode::Compatible)
    );
    assert_eq!(
        recovery_override(
            recovery_args(&[
                "--syncify-composition-mode=accelerated",
                "--syncify-composition-mode=auto",
            ]),
            Some(env)
        ),
        Some(CompositionMode::Auto)
    );
}

#[test]
fn wk03a_malformed_recovery_falls_back_to_compatible_never_accelerated() {
    for arg in [
        "--syncify-composition-mode=",
        "--syncify-composition-mode=acelerado",
        "--syncify-composition-mode=yes",
        "--syncify-composition-mode=1",
    ] {
        assert_eq!(
            recovery_override(recovery_args(&[arg]), None),
            Some(CompositionMode::Compatible),
            "{arg}"
        );
    }

    // La bandera sin valor es la vía de emergencia más corta.
    assert_eq!(
        recovery_override(recovery_args(&[COMPOSITION_MODE_ARG]), None),
        Some(CompositionMode::Compatible)
    );

    for value in ["", "  ", "Acelerado", "true"] {
        assert_eq!(
            recovery_override(Vec::new(), Some(OsStr::new(value))),
            Some(CompositionMode::Compatible),
            "entorno {value:?}"
        );
    }
}

// Prueba manual 2026-11-30 (Iris Xe, CachyOS): en el AppImage el WebKit
// empaquetado busca sus subprocesos en `././/lib/webkit2gtk-4.1/…`, relativo al
// directorio de trabajo que fija AppRun (`$APPDIR/usr`). Con el workspace como
// directorio de trabajo el hijo abortaba (SIGABRT) y la sonda declaraba la GPU
// no soportada en toda máquina que use el AppImage.
#[test]
fn probe_child_keeps_the_parent_working_directory() {
    let workspace = PathBuf::from("/run/user/1000/syncify-webkit-probe-1");
    let appdir_usr = PathBuf::from("/tmp/.mount_SyncifX/usr");
    assert_eq!(
        child_working_dir(Some(appdir_usr.clone()), &workspace),
        appdir_usr
    );
}

#[test]
fn probe_child_falls_back_to_the_workspace_without_a_parent_directory() {
    let workspace = PathBuf::from("/run/user/1000/syncify-webkit-probe-1");
    assert_eq!(child_working_dir(None, &workspace), workspace);
}

#[test]
fn a_webkit_subprocess_that_cannot_spawn_is_named_in_the_diagnostics() {
    let stderr = "** (syncify-tauri:34820): ERROR **: 18:27:55.167: Unable to spawn a new child process: \
Failed to spawn child process \u{201c}././/lib/webkit2gtk-4.1/WebKitNetworkProcess\u{201d} (No such file or directory)";
    assert_eq!(
        diagnostics_from_bytes(stderr.as_bytes()),
        vec!["webkit-subprocess-spawn-failed".to_string()]
    );
}

#[test]
fn gtk_gl_init_failure_is_diagnosed_and_benign_dri2_warning_is_ignored() {
    let stderr = "MESA-EGL: warning: egl: failed to create dri2 screen\n\
** (syncify-tauri:123): WARNING **: Disabled hardware acceleration because GTK failed to initialize GL: Unable to create a GL context.\n";
    assert_eq!(
        diagnostics_from_bytes(stderr.as_bytes()),
        vec!["gtk-gl-init-failed".to_string()]
    );

    let benign = "MESA-EGL: warning: egl: failed to create dri2 screen\n";
    assert!(diagnostics_from_bytes(benign.as_bytes()).is_empty());
}

#[test]
fn diagnostic_failure_downgrades_supported_x11_but_preserves_existing_verdicts() {
    let supported = evidence_assessment(&x11_pixels(), Backend::X11, true);
    assert_eq!(supported.verdict, Verdict::Supported);

    let downgraded = apply_diagnostic_failure(
        Backend::X11,
        true,
        supported.clone(),
        &["gtk-gl-init-failed".to_string()],
    );
    assert_eq!(downgraded.verdict, Verdict::Unsupported);
    assert_eq!(downgraded.reason, "gtk-gl-init-failed");

    let clean = apply_diagnostic_failure(Backend::X11, true, supported.clone(), &[]);
    assert_eq!(clean.verdict, Verdict::Supported);

    let mut rendered_not_presented = evidence();
    rendered_not_presented.frames_delta = 0;
    rendered_not_presented.paints_delta = 0;
    rendered_not_presented.snapshot.available = true;
    rendered_not_presented.snapshot.red_px = 3600;
    let existing = assess(&rendered_not_presented);
    assert_eq!(existing.verdict, Verdict::Unsupported);
    assert_eq!(existing.frame, FrameAssessment::RenderedNotPresented);
    let kept = apply_diagnostic_failure(
        Backend::X11,
        true,
        existing,
        &["gtk-gl-init-failed".to_string()],
    );
    assert_eq!(kept.verdict, Verdict::Unsupported);
    assert_eq!(kept.frame, FrameAssessment::RenderedNotPresented);

    let incomplete = evidence_assessment(&x11_pixels(), Backend::X11, false);
    assert_eq!(incomplete.verdict, Verdict::Inconclusive);
    let kept_incomplete = apply_diagnostic_failure(
        Backend::X11,
        false,
        incomplete,
        &["gtk-gl-init-failed".to_string()],
    );
    assert_eq!(kept_incomplete.verdict, Verdict::Inconclusive);
    assert_eq!(kept_incomplete.reason, "fingerprint-incomplete");

    let wayland = apply_diagnostic_failure(
        Backend::Wayland,
        true,
        supported,
        &["gtk-gl-init-failed".to_string()],
    );
    assert_eq!(wayland.verdict, Verdict::Inconclusive);
    assert_eq!(wayland.reason, "gtk-gl-init-failed");
}

#[test]
fn runtime_process_errors_are_unsupported_on_x11_and_inconclusive_on_wayland() {
    for (error, expected_reason) in [
        ("web-process-unresponsive", "web-process-unresponsive"),
        ("web-process-terminated:Crashed", "web-process-terminated"),
    ] {
        let mut x11 = x11_pixels();
        x11.runtime_errors.push(error.into());
        let x11_assessment = assess(&x11);
        assert_eq!(x11_assessment.verdict, Verdict::Unsupported, "{error}");
        assert_eq!(x11_assessment.reason, expected_reason, "{error}");

        let mut wayland = evidence();
        wayland.requested_backend = Backend::Wayland;
        wayland.observed_backend = Some(Backend::Wayland);
        wayland.runtime_errors.push(error.into());
        let wayland_assessment = assess(&wayland);
        assert_eq!(wayland_assessment.verdict, Verdict::Inconclusive, "{error}");
        assert_eq!(wayland_assessment.reason, "probe-runtime-error", "{error}");
    }
}

#[test]
fn the_appimage_mount_point_does_not_change_the_environment_key() {
    use super::environment::stable_path_list;
    let first = stable_path_list(
        "/tmp/.mount_SyncifAbC/usr/lib:/usr/lib",
        Some("/tmp/.mount_SyncifAbC"),
    );
    let second = stable_path_list(
        "/tmp/.mount_SyncifXyZ/usr/lib:/usr/lib",
        Some("/tmp/.mount_SyncifXyZ/"),
    );
    assert_eq!(first, second);
    assert_eq!(first, "$APPDIR/usr/lib:/usr/lib");
    // Fuera de un AppImage la lista se conserva entera: cambiarla sí cuenta.
    assert_ne!(
        stable_path_list("/opt/a/lib", None),
        stable_path_list("/opt/b/lib", None)
    );
}

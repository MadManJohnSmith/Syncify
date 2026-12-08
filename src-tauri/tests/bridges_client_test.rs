//! Caracterización del contrato único de puentes (`bridges::BridgeClient`).
//!
//! Cada test fija un desenlace que antes dependía de uno de los tres
//! lanzadores: éxito con envelope, fallo de dominio con exit 1, salida no-cero
//! sin envelope, stdout ilegible, timeout y entrega por stdin. Los fixtures son
//! scripts Python efímeros en un directorio temporal; `BridgeClient` acepta
//! rutas absolutas, así que no hace falta tocar `scripts/`.

use std::io::Write;
use std::time::Duration;

use syncify_tauri_lib::bridges::{BridgeClient, CallOptions};

fn script(dir: &std::path::Path, name: &str, body: &str) -> String {
    let path = dir.join(name);
    let mut file = std::fs::File::create(&path).expect("create fixture");
    file.write_all(body.as_bytes()).expect("write fixture");
    path.to_string_lossy().into_owned()
}

fn options() -> CallOptions<'static> {
    CallOptions::with_timeout(Duration::from_secs(20))
}

#[tokio::test]
async fn call_parses_success_envelope() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(
        dir.path(),
        "ok.py",
        "print('{\"success\": true, \"data\": {\"n\": 1}}')\n",
    );
    let envelope = BridgeClient::call::<serde_json::Value>(&path, &[], options())
        .await
        .expect("call should succeed");
    assert!(envelope.success);
    assert_eq!(envelope.data.unwrap()["n"], 1);
    assert!(envelope.error.is_none());
}

#[tokio::test]
async fn call_parses_domain_failure_even_with_nonzero_exit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(
        dir.path(),
        "fail.py",
        "import sys\nprint('{\"success\": false, \"error\": \"boom\"}')\nsys.exit(1)\n",
    );
    let envelope = BridgeClient::call::<serde_json::Value>(&path, &[], options())
        .await
        .expect("a domain failure is still a readable envelope");
    assert!(!envelope.success);
    assert_eq!(envelope.error.as_deref(), Some("boom"));
}

#[tokio::test]
async fn call_reports_failures_with_context() {
    struct Case {
        file: &'static str,
        body: &'static str,
        /// Mensaje esperado; `{}` se sustituye por la ruta del script.
        expected: &'static str,
    }
    let cases = [
        Case {
            file: "empty_exit.py",
            body: "import sys\nprint('kaput', file=sys.stderr)\nsys.exit(3)\n",
            expected: "Bridge {} failed: kaput",
        },
        Case {
            file: "garbage.py",
            body: "print('not json')\nprint('bad', file=__import__('sys').stderr)\n",
            expected: "Failed to parse result from {}: not json (stderr: bad)",
        },
        Case {
            file: "stderr_only.py",
            body: "print('problema', file=__import__('sys').stderr)\n",
            expected: "Bridge {} produced no output. Error: problema",
        },
    ];
    for case in cases {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = script(dir.path(), case.file, case.body);
        let err = match BridgeClient::call::<serde_json::Value>(&path, &[], options()).await {
            Err(err) => err,
            Ok(_) => panic!("{} debe fallar sin envelope", case.file),
        };
        assert_eq!(
            err.to_string(),
            case.expected.replacen("{}", &path, 1),
            "{}",
            case.file
        );
    }
}

#[tokio::test]
async fn call_never_exposes_a_python_traceback_to_the_ui() {
    // Dos desenlaces del bug del puente: stdout vacío (ExitFailure) y stdout
    // con basura (Parse). En ambos el traceback se queda en el log y la UI solo
    // recibe el resumen corto (issue #566).
    let cases = [
        (
            "traceback_exit.py",
            "raise RuntimeError('secreto_interno')\n",
        ),
        (
            "traceback_parse.py",
            "print('{oops')\nraise RuntimeError('secreto_interno')\n",
        ),
    ];
    for (file, body) in cases {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = script(dir.path(), file, body);
        let err = BridgeClient::call::<serde_json::Value>(&path, &[], options())
            .await
            .expect_err("un puente que revienta no produce envelope");
        let message = err.to_string();

        assert!(
            message.contains("internal error (traceback in logs)"),
            "{file}: {message}"
        );
        assert!(!message.contains("Traceback"), "{file}: {message}");
        assert!(!message.contains("secreto_interno"), "{file}: {message}");
        assert!(!message.contains("RuntimeError"), "{file}: {message}");
    }
}

#[tokio::test]
async fn call_times_out_with_declared_budget() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(dir.path(), "slow.py", "import time\ntime.sleep(5)\n");
    let started = std::time::Instant::now();
    let err = BridgeClient::call::<serde_json::Value>(
        &path,
        &[],
        CallOptions::with_timeout(Duration::from_millis(250)),
    )
    .await
    .expect_err("must time out");
    let elapsed = started.elapsed();
    assert!(
        err.to_string().contains("timed out"),
        "mensaje inesperado: {err}"
    );
    assert!(elapsed < Duration::from_secs(2), "tardó {elapsed:?}");
}

#[tokio::test]
async fn capture_delivers_stdin_payload() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(
        dir.path(),
        "echo.py",
        "import sys\ndata = sys.stdin.read().strip()\nprint('{\"success\": true, \"data\": {\"echo\": \"%s\"}}' % data)\n",
    );
    let raw = BridgeClient::capture(
        &path,
        &[],
        CallOptions {
            timeout: Duration::from_secs(20),
            stdin: Some(b"secreto"),
        },
    )
    .await
    .expect("capture should succeed");
    assert!(raw.exit_ok());
    assert!(raw.stdout.contains("secreto"), "stdout: {}", raw.stdout);
}

#[tokio::test]
async fn capture_exposes_exit_status_for_callers_with_own_payload() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = script(
        dir.path(),
        "code7.py",
        "import sys\nprint('{\"success\": true}')\nsys.exit(7)\n",
    );
    let raw = BridgeClient::capture(&path, &[], options())
        .await
        .expect("capture should succeed");
    assert!(!raw.exit_ok());
    assert_eq!(raw.exit_code(), Some(7));
    assert!(raw.stdout.contains("\"success\""));
}

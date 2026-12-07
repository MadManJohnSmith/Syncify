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

//! Auditoría 37 y 39: el resultado del puente de autenticación se lee completo.
//!
//! `auth_bridge.py` cierra con código 1 en cuanto `success` es false, así que el
//! JSON que explica el fallo ya está en stdout cuando Rust decide que "el
//! proceso falló" y lo sustituye por un error genérico. Eso convertía un
//! mensaje accionable —"No se pudo abrir el navegador, abre esta URL…",
//! "MissingTidalCredentialsError"— en un timeout o un código de salida, y es la
//! razón por la que el login de Tidal se llevaba 120 s de silencio (R2).
//!
//! Estos tests fijan el contrato de `parse_auth_bridge_output`, que es donde
//! vive la decisión, sin depender de que el intérprete de Python tenga las
//! dependencias de los flujos interactivos instaladas.

use syncify_tauri_lib::commands::parse_auth_bridge_output;

#[test]
fn json_error_survives_non_zero_exit_code() {
    // `json_response(False, error=...)` escribe esto y sale con 1.
    let stdout = r#"{"success": false, "error": "MissingTidalCredentialsError: TIDAL_CLIENT_ID is required"}"#;

    let result = parse_auth_bridge_output("tidal", stdout, "", false, Some(1));

    let auth_result = result.expect("el JSON de error debe deserializarse, no descartarse");
    assert!(!auth_result.success);
    assert_eq!(
        auth_result.error.as_deref(),
        Some("MissingTidalCredentialsError: TIDAL_CLIENT_ID is required")
    );
}

#[test]
fn verification_url_reaches_the_caller_on_failed_tidal_login() {
    // Exactamente el payload que produce `handle_tidal` cuando el escritorio no
    // abre el navegador (R2): el usuario necesita la URL para terminar a mano.
    let stdout = r#"{"success": false, "data": {"verification_url": "https://link.tidal.com/ABC123"}, "error": "No se pudo abrir el navegador automaticamente. Abre esta URL para conectar Tidal: https://link.tidal.com/ABC123"}"#;

    let auth_result = parse_auth_bridge_output("tidal", stdout, "", false, Some(1))
        .expect("el JSON de error debe deserializarse");

    assert!(!auth_result.success);
    let url = auth_result
        .data
        .as_ref()
        .and_then(|d| d.get("verification_url"))
        .and_then(|v| v.as_str())
        .expect("la URL de verificación debe viajar en data");
    assert_eq!(url, "https://link.tidal.com/ABC123");
}

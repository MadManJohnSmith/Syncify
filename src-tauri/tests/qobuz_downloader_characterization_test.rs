//! Caracterización de `QobuzDownloader` antes de tocar `download/qobuz.rs`.
//!
//! `AGENTS.md` marca `src-tauri/src/download/qobuz.rs` como fichero grande a
//! evitar: un cambio ahí se vuelve invisible. La costura de URL base para el
//! test de entrega es un cambio pequeño, pero primero hay que fijar el
//! comportamiento actual que no debe moverse:
//!
//! 1. **Firma determinista**: `build_request_signature` (la firma de
//!    `track/getFileUrl`) y `sign_api_request` (parámetros ordenados + MD5 con
//!    el secreto) producen exactamente los mismos valores que hoy.
//! 2. **Guarda de token vacío**: `get_official_download_url` rechaza un token
//!    vacío antes de cualquier petición de red.
//!
//! La resolución de token ya está caracterizada, sin duplicarla aquí, en
//! `tests/worker_qobuz_service_characterization_test.rs`
//! (`qobuz_token_recorre_los_estados_parciales_de_credenciales`).

use syncify_tauri_lib::download::qobuz::QobuzDownloader;
use syncify_tauri_lib::download::qobuz::{build_request_signature, sign_api_request};
use syncify_tauri_lib::services::qobuz::{QOBUZ_APP_ID, QOBUZ_APP_SECRET};

#[test]
fn file_url_signature_is_pinned() {
    // Firma de `track/getFileUrl` para format_id=6, track_id=12345,
    // request_ts=1700000000 con el secreto público del bundle. Si cambia el
    // orden de concatenación o el secreto usado, este valor cambia.
    assert_eq!(
        build_request_signature("6", "12345", "1700000000", QOBUZ_APP_SECRET),
        "1538fb56a48af448dafb3771ef59d56e"
    );
}

#[test]
fn generic_api_signature_sorts_params_and_appends_sig() {
    let mut params = vec![
        ("track_id", "12345".to_string()),
        ("app_id", QOBUZ_APP_ID.to_string()),
    ];

    sign_api_request("track/get", &mut params, QOBUZ_APP_SECRET);

    assert_eq!(
        params,
        vec![
            ("app_id", QOBUZ_APP_ID.to_string()),
            ("track_id", "12345".to_string()),
            (
                "request_sig",
                "25630397ca3174e41e8039c924f5c58c".to_string()
            ),
        ],
        "los parámetros se ordenan por clave y la firma va al final"
    );
}

#[tokio::test]
async fn official_download_url_rejects_an_empty_token_before_any_request() {
    let downloader = QobuzDownloader::new();

    let error = downloader
        .get_official_download_url(12345, "LOSSLESS", "   ", false)
        .await
        .expect_err("un token vacío no puede resolver una URL oficial");

    assert!(
        error.to_string().contains("user_auth_token is empty"),
        "mensaje caracterizado: {error}"
    );
}

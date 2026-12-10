//! Caracterización de las decisiones puras de `download/qobuz.rs` que no
//! dependen de red ni de BD:
//!
//! 1. **Selección de calidad**: qué `format_id` de Qobuz se pide para cada
//!    token de calidad y en qué orden se degrada la cascada (con y sin
//!    fallback lossy). Son el contrato que comparten cola, preflight y
//!    descarga; si el orden cambia, un mismo token pide otro tier.
//! 2. **Clasificación de un HTTP fallido**: el estado manda al mismo
//!    `ErrorTaxonomy` que decide reintento, presupuesto y texto de UI, y el
//!    status queda textual en el mensaje porque el worker vuelve a clasificar
//!    escaneando ese texto.
//!
//! Es de larga vida: fija valores observables (ids y variantes), no nombres
//! internos ni el detalle de implementación de la tabla.

use reqwest::StatusCode;
use syncify_core_domain::errors::ErrorTaxonomy;
use syncify_tauri_lib::download::qobuz::{
    classify_qobuz_http_failure, map_quality_to_allowed_format_ids_with_lossy_fallback,
    map_quality_to_format_id,
};

#[test]
fn quality_tokens_map_to_their_qobuz_format_id() {
    // Tokens humanos, numéricos y los que usa la cola, todos al mismo tier.
    for (quality, expected) in [
        ("HI_RES_LOSSLESS", "27"),
        ("24-192", "27"),
        ("24/192", "27"),
        ("27", "27"),
        ("HI_RES", "7"),
        ("HIRES", "7"),
        ("24-96", "7"),
        ("7", "7"),
        ("LOSSLESS", "6"),
        ("16-44.1", "6"),
        ("16/44.1", "6"),
        ("6", "6"),
        ("MP3", "5"),
        ("320KBPS", "5"),
        ("HIGH", "5"),
        ("5", "5"),
        // El token se normaliza: mayúsculas y espacios no cambian el tier.
        ("  lossless  ", "6"),
    ] {
        assert_eq!(
            map_quality_to_format_id(quality),
            expected,
            "map_quality_to_format_id({quality:?})"
        );
    }

    // Token desconocido: el default es 16-bit/44.1 kHz FLAC, nunca el mejor tier.
    for unknown in ["", "ULTRA", "24-192-ULTRA", "flac"] {
        assert_eq!(
            map_quality_to_format_id(unknown),
            "6",
            "token desconocido {unknown:?} cae al CD lossless"
        );
    }
}

#[test]
fn lossless_cascade_never_requests_mp3_without_lossy_fallback() {
    // El fallback lossy decide si el último peldaño (5 = MP3 320) entra.
    for (quality, without_lossy, with_lossy) in [
        (
            "HI_RES_LOSSLESS",
            &["27", "7", "6"][..],
            &["27", "7", "6", "5"][..],
        ),
        ("HI_RES", &["7", "6"][..], &["7", "6", "5"][..]),
        ("LOSSLESS", &["6"][..], &["6", "5"][..]),
        // Pedir MP3 ya es el último tier: el flag no cambia nada.
        ("MP3", &["5"][..], &["5"][..]),
        ("HIGH", &["5"][..], &["5"][..]),
    ] {
        assert_eq!(
            map_quality_to_allowed_format_ids_with_lossy_fallback(quality, false),
            without_lossy,
            "cascada sin fallback lossy para {quality:?}"
        );
        assert_eq!(
            map_quality_to_allowed_format_ids_with_lossy_fallback(quality, true),
            with_lossy,
            "cascada con fallback lossy para {quality:?}"
        );
    }
}

#[test]
fn unknown_quality_starts_the_cascade_at_the_best_tier() {
    // Un token que no reconocemos no degrada la petición: empieza en el tier
    // más alto que la cuenta pueda tener y deja que el endpoint responda.
    assert_eq!(
        map_quality_to_allowed_format_ids_with_lossy_fallback("ULTRA", false),
        &["27", "7", "6"]
    );
    assert_eq!(
        map_quality_to_allowed_format_ids_with_lossy_fallback("ULTRA", true),
        &["27", "7", "6", "5"]
    );
}

#[test]
fn http_status_maps_to_the_shared_error_taxonomy() {
    // 401/403: veredicto de credenciales, no reintentable, pide acción del usuario.
    for status in [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN] {
        let taxonomy = classify_qobuz_http_failure(status, "item-1");
        assert!(
            matches!(taxonomy, ErrorTaxonomy::AuthInvalid { .. }),
            "HTTP {status} debe ser AuthInvalid, fue {taxonomy:?}"
        );
        assert!(!taxonomy.is_retryable(), "HTTP {status} no se reintenta");
        assert!(taxonomy.requires_user_action());
        // El status viaja textual: el worker lo re-clasifica escaneando el mensaje.
        assert!(
            taxonomy.ui_message().contains(&status.to_string()),
            "el mensaje conserva el HTTP {status}: {}",
            taxonomy.ui_message()
        );
    }

    // 429: rate limit, reintentable, sin Retry-After conocido en este punto.
    let rate_limited = classify_qobuz_http_failure(StatusCode::TOO_MANY_REQUESTS, "item-1");
    assert!(matches!(
        rate_limited,
        ErrorTaxonomy::RateLimited {
            retry_after_sec: None,
            ..
        }
    ));
    assert!(rate_limited.is_retryable());
    assert_eq!(rate_limited.max_attempts(), 3);

    // 5xx y 408: fallo temporal de red, reintentable con 3 intentos.
    for status in [
        StatusCode::INTERNAL_SERVER_ERROR,
        StatusCode::BAD_GATEWAY,
        StatusCode::SERVICE_UNAVAILABLE,
        StatusCode::GATEWAY_TIMEOUT,
        StatusCode::REQUEST_TIMEOUT,
    ] {
        let taxonomy = classify_qobuz_http_failure(status, "item-1");
        assert!(
            matches!(taxonomy, ErrorTaxonomy::TemporaryNetworkFailure { .. }),
            "HTTP {status} debe ser TemporaryNetworkFailure, fue {taxonomy:?}"
        );
        assert!(taxonomy.is_retryable(), "HTTP {status} es reintentable");
        assert_eq!(taxonomy.max_attempts(), 3);
        assert!(
            taxonomy.ui_message().contains(&status.to_string()),
            "el mensaje conserva el HTTP {status}: {}",
            taxonomy.ui_message()
        );
    }
}

#[test]
fn other_http_statuses_are_unavailable_from_provider_and_keep_the_item() {
    for status in [
        StatusCode::NOT_FOUND,
        StatusCode::BAD_REQUEST,
        StatusCode::GONE,
        StatusCode::UNPROCESSABLE_ENTITY,
    ] {
        let taxonomy = classify_qobuz_http_failure(status, "queue-item-42");
        match &taxonomy {
            ErrorTaxonomy::UnavailableFromProvider {
                provider, item_id, ..
            } => {
                assert_eq!(provider, "qobuz");
                assert_eq!(item_id, "queue-item-42");
            }
            other => panic!("HTTP {status} esperaba UnavailableFromProvider, fue {other:?}"),
        }
        assert!(!taxonomy.is_retryable(), "HTTP {status} es terminal");
        assert!(taxonomy.ui_message().contains("queue-item-42"));
        assert!(taxonomy.ui_message().contains(&status.to_string()));
    }
}

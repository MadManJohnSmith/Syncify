//! Regresión: "reintentar fallidos" no debe reencolar lo que no se puede reintentar.
//!
//! Existían dos comandos con el mismo nombre para el usuario. `retry_failed`
//! (queue.rs) clasifica cada fallo con la taxonomía y se salta los terminales
//! y los que requieren acción del usuario. `retry_failed_downloads`
//! (download.rs) hacía un UPDATE sin clasificar: `WHERE status = 'failed'`.
//!
//! La UI llamaba al segundo desde App.vue y DownloadsView.vue, así que un clic
//! del usuario devolvía a la cola descargas con un token caducado o una
//! credencial revocada, y las reintentaba sin límite (el UPDATE tampoco
//! miraba `retry_count`). Este test fija el comportamiento correcto.
//!
//! No hace falta montar la app: se replica el criterio que aplica
//! `perform_retry_all_failed` y se comprueba sobre mensajes reales de cada
//! categoría de la taxonomía.

use syncify_core_domain::errors::ErrorTaxonomy;
use syncify_tauri_lib::services::operation_recovery::classify_operation_error;
use syncify_tauri_lib::worker::download_operation_type;

fn classify(service: &str, error: &str) -> ErrorTaxonomy {
    classify_operation_error(download_operation_type(Some(service)), service, error)
}

/// Lo que decide el reencolado: terminal o requiere accion del usuario -> no entra.
fn retryable(service: &str, error: &str) -> bool {
    let taxonomy = classify(service, error);
    !taxonomy.is_terminal() && !taxonomy.requires_user_action()
}

#[test]
fn retryable_follows_the_error_taxonomy() {
    // (servicio, error, ¿se reencola?) Los errores de red vuelven a la cola,
    // que es justo lo que arregla un reintento; una credencial caducada o
    // revocada no se arregla reintentando y exige intervención del usuario.
    for (service, error, expected) in [
        ("tidal", "connection reset by peer", true),
        ("qobuz", "request timeout", true),
        ("spotify", "invalid_grant", false),
        ("tidal", "The access token expired", false),
    ] {
        assert_eq!(retryable(service, error), expected, "{service}: '{error}'");
    }
}

#[test]
fn status_digits_inside_item_ids_are_not_auth_rejections() {
    for (service, error) in [
        ("qobuz", "Qobuz API error (500): track 4012345 failed"),
        (
            "tidal",
            "Tidal API error 500 Internal Server Error: item 4012345",
        ),
        ("spotify", "Failed to import item 4012345"),
    ] {
        assert!(
            !matches!(classify(service, error), ErrorTaxonomy::AuthInvalid { .. }),
            "'{}' must not be classified as an auth rejection",
            error
        );
    }

    for (service, error) in [
        ("qobuz", "Qobuz API error (401 Unauthorized): token expired"),
        ("tidal", "Tidal API error 401 Unauthorized: token expired"),
        ("spotify", "RequiresAuth: session expired"),
    ] {
        assert!(
            matches!(classify(service, error), ErrorTaxonomy::AuthInvalid { .. }),
            "'{}' must be classified as an auth rejection",
            error
        );
    }
}

#[test]
fn terminal_classes_still_block_automatic_retry() {
    // ADR-0022: la clase terminal gobierna el reintento AUTOMÁTICO, no el
    // botón del usuario. La taxonomía sigue siendo la fuente del primer
    // veredicto; el reintento manual se permite siempre.
    for (service, error) in [
        ("spotify", "invalid_grant"),
        ("tidal", "RejectedQuality: downgrade rejected"),
        ("qobuz", "AmbiguousSource: multiple editions"),
    ] {
        assert!(
            !retryable(service, error),
            "'{error}' no debe reencolarse automáticamente"
        );
    }
}

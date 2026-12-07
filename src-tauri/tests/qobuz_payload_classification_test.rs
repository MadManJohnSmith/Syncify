//! Regresión: distinguir preview/entitlement parcial de payload corrupto.
//!
//! Evidencia de campo (log `syncify-dev.log`, DB `download_queue`):
//!   - ~85 filas `error_message` = "Qobuz download failed: Downloaded audio failed
//!     bit-perfect FLAC magic verification", todas con `retry_count = 99`.
//!     El mensaje caía al `MalformedProviderPayload` por defecto (TERMINAL), así que
//!     el orquestador NUNCA intentaba el fallback a Tidal y el usuario no recibía
//!     ninguna explicación útil.
//!   - Los payloads que fallan miden exactamente ~1.200.588 B: 30 s a 320 kbps.
//!     Es el preview MP3 que Qobuz devuelve para `format_id=6` (FLAC) cuando la
//!     cuenta no tiene derecho a la versión completa.
//!
//! Tres clases distintas, tres veredictos distintos —este test los fija:
//!   1. `QobuzPreviewPayload`   → entitlement parcial, reintentable en otro
//!      proveedor/cuenta (`is_retryable`, `max_attempts() == 1`).
//!   2. `AudioValidationFailed` → payload corrupto (no es audio), TERMINAL: la
//!      misma URL devuelve los mismos bytes.
//!   3. `TemporaryNetworkFailure`/`RateLimited`/`Timeout` → fallo de red, reintentable.
//!
//! SIN app en marcha: se llama a `classify_operation_error` (pública) con los
//! mensajes reales de los productores, y se comprueba `is_terminal()`.

use syncify_core_domain::errors::ErrorTaxonomy;
use syncify_tauri_lib::services::operation_recovery::classify_operation_error;
use syncify_tauri_lib::worker::download_operation_type;

fn classify_qobuz(error: &str) -> ErrorTaxonomy {
    classify_operation_error(download_operation_type(Some("qobuz")), "qobuz", error)
}

/// Los mensajes EXACTOS que emiten los productores, copiados de los sitios de
/// error. Si uno cambia, este test falla y obliga a mantener el marcador.
mod producers {
    /// `download/qobuz.rs::validate_qobuz_audio_payload`, rama MP3.
    pub const PREVIEW_MP3_INSTEAD_OF_FLAC: &str = "QobuzPreviewPayload: Qobuz delivered MP3 instead of requested FLAC format_id=6: stream URL returned lossy audio, not a full lossless track";

    /// Misma función, rama "FLAC demasiado corto según STREAMINFO".
    pub const PREVIEW_SHORT_FLAC: &str = "QobuzPreviewPayload: Qobuz delivered short FLAC instead of requested FLAC format_id=6: FLAC STREAMINFO is shorter than the catalogued full track";

    /// Misma función, rama por defecto: los bytes no son audio en absoluto.
    pub const CORRUPT_NO_FLAC_MAGIC: &str =
        "InvalidAudioPayload: Qobuz FLAC format_id=6 stream has no FLAC magic";

    /// Ídem para el formato MP3 solicitado.
    pub const CORRUPT_NO_MP3_MAGIC: &str =
        "InvalidAudioPayload: Qobuz format_id=5 stream has no MP3 magic";

    /// Marcador histórico previo a la taxonomía (commit 3982dcf). Quedan filas
    /// en `download_queue` con este texto, así que debe clasificar igual.
    pub const CORRUPT_LEGACY_BIT_PERFECT: &str =
        "Qobuz download failed: Downloaded audio failed bit-perfect FLAC magic verification";
}

#[derive(Clone, Copy)]
enum ExpectedKind {
    Preview,
    AudioValidationFailed,
}

struct MessageCase {
    msg: &'static str,
    expected_kind: Option<ExpectedKind>,
    retryable: Option<bool>,
    terminal: Option<bool>,
    max_attempts: Option<u32>,
    requires_user_action: Option<bool>,
    /// El veredicto de audio NO debe secuestrar este mensaje.
    not_audio_validation: bool,
}

#[test]
fn classification_table_by_message() {
    let cases = [
        MessageCase {
            msg: producers::PREVIEW_MP3_INSTEAD_OF_FLAC,
            expected_kind: Some(ExpectedKind::Preview),
            retryable: Some(true),
            terminal: Some(false),
            max_attempts: Some(1),
            requires_user_action: Some(false),
            not_audio_validation: false,
        },
        MessageCase {
            msg: producers::PREVIEW_SHORT_FLAC,
            expected_kind: Some(ExpectedKind::Preview),
            retryable: Some(true),
            terminal: Some(false),
            max_attempts: Some(1),
            requires_user_action: Some(false),
            not_audio_validation: false,
        },
        MessageCase {
            // El orquestador concatena el diagnóstico del fallback después del
            // fallo original (ver `handle_qobuz_fallback`); el marcador debe seguir
            // ganando para que el error original no quede enterrado.
            msg: "QobuzPreviewPayload: Qobuz delivered MP3 instead of requested FLAC format_id=6: stream URL returned lossy audio, not a full lossless track; Tidal equivalent download failed: no confirmed equivalent Tidal edition found",
            expected_kind: Some(ExpectedKind::Preview),
            retryable: Some(true),
            terminal: Some(false),
            max_attempts: Some(1),
            requires_user_action: Some(false),
            not_audio_validation: false,
        },
        MessageCase {
            msg: producers::CORRUPT_NO_FLAC_MAGIC,
            expected_kind: Some(ExpectedKind::AudioValidationFailed),
            retryable: Some(false),
            terminal: Some(true),
            max_attempts: None,
            requires_user_action: Some(false),
            not_audio_validation: false,
        },
        MessageCase {
            msg: producers::CORRUPT_NO_MP3_MAGIC,
            expected_kind: Some(ExpectedKind::AudioValidationFailed),
            retryable: Some(false),
            terminal: Some(true),
            max_attempts: None,
            requires_user_action: Some(false),
            not_audio_validation: false,
        },
        MessageCase {
            msg: producers::CORRUPT_LEGACY_BIT_PERFECT,
            expected_kind: Some(ExpectedKind::AudioValidationFailed),
            retryable: Some(false),
            terminal: Some(true),
            max_attempts: None,
            requires_user_action: Some(false),
            not_audio_validation: false,
        },
        // Los fallos de transporte NUNCA deben reinterpretarse como veredicto de
        // audio: son reintentables. El escáner de corrupción no debe secuestrarlos.
        MessageCase {
            msg: "NetworkExhausted: Qobuz network stream exhausted retries: connection reset by peer",
            expected_kind: None,
            retryable: Some(true),
            terminal: Some(false),
            max_attempts: None,
            requires_user_action: None,
            not_audio_validation: true,
        },
        MessageCase {
            msg: "request timeout",
            expected_kind: None,
            retryable: Some(true),
            terminal: Some(false),
            max_attempts: None,
            requires_user_action: None,
            not_audio_validation: true,
        },
        MessageCase {
            msg: "Qobuz returned HTTP 503",
            expected_kind: None,
            retryable: Some(true),
            terminal: Some(false),
            max_attempts: None,
            requires_user_action: None,
            not_audio_validation: true,
        },
        MessageCase {
            msg: "Qobuz returned HTTP 429",
            expected_kind: None,
            retryable: Some(true),
            terminal: Some(false),
            max_attempts: None,
            requires_user_action: None,
            not_audio_validation: true,
        },
    ];

    for case in cases {
        let t = classify_qobuz(case.msg);
        if let Some(kind) = case.expected_kind {
            match kind {
                ExpectedKind::Preview => assert!(
                    matches!(t, ErrorTaxonomy::QobuzPreviewPayload { .. }),
                    "un preview debe clasificarse como QobuzPreviewPayload, fue {:?} para: {}",
                    t,
                    case.msg
                ),
                ExpectedKind::AudioValidationFailed => assert!(
                    matches!(t, ErrorTaxonomy::AudioValidationFailed { .. }),
                    "bytes no-audio deben ser AudioValidationFailed, fue {:?} para: {}",
                    t,
                    case.msg
                ),
            }
        }
        if let Some(retryable) = case.retryable {
            assert_eq!(
                t.is_retryable(),
                retryable,
                "is_retryable inesperado ({:?}) para: {}",
                t,
                case.msg
            );
        }
        if let Some(terminal) = case.terminal {
            assert_eq!(
                t.is_terminal(),
                terminal,
                "is_terminal inesperado ({:?}) para: {}",
                t,
                case.msg
            );
        }
        if let Some(max_attempts) = case.max_attempts {
            assert_eq!(
                t.max_attempts(),
                max_attempts,
                "max_attempts inesperado ({:?}) para: {}",
                t,
                case.msg
            );
        }
        if let Some(requires_user_action) = case.requires_user_action {
            assert_eq!(
                t.requires_user_action(),
                requires_user_action,
                "requires_user_action inesperado ({:?}) para: {}",
                t,
                case.msg
            );
        }
        if case.not_audio_validation {
            assert!(
                !matches!(t, ErrorTaxonomy::AudioValidationFailed { .. }),
                "un corte de red no es payload corrupto: {}",
                case.msg
            );
        }
    }
}

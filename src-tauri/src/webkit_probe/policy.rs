//! Modelo de la política de composición: precedencia, recuperación y corte del bucle.
//!
//! El orden de decisión es override explícito > preferencia persistida > sonda >
//! fallback compatible. Un intento acelerado que no llega a la UI deja un
//! marcador por clave de fingerprint; mientras siga ahí, `Automático` no vuelve
//! a intentarlo. Nada de este módulo crea el webview: el cableado llama a
//! [`decide`] antes de construir Tauri.
//!
//! La política no recibe marca ni modelo de GPU, ni asume que X11 y Wayland
//! compartan comportamiento: solo consume el veredicto abstracto de la sonda,
//! la completitud de su fingerprint y el marcador de fallo por clave.
//!
//! # Recuperación fuera de la UI
//!
//! Si la ventana queda negra o WebKit aborta antes de que la UI sea operable, la
//! ruta compatible se fuerza desde la terminal, sin tocar ajustes ni la base de
//! datos. Hay tres formas, de mayor a menor prioridad:
//!
//! 1. `--syncify-compatible`: bandera de emergencia; gana esté donde esté.
//! 2. `--syncify-composition-mode=<compatible|auto|accelerated>` (también con
//!    espacio en vez de `=`): modo explícito de este arranque.
//! 3. `SYNCIFY_COMPOSITION_MODE=<compatible|auto|accelerated>`: lo mismo para un
//!    script, un lanzador o una AppImage que no permite argumentos.
//!
//! ```text
//! syncify --syncify-compatible
//! syncify --syncify-composition-mode=compatible
//! SYNCIFY_COMPOSITION_MODE=compatible syncify
//! ./Syncify_amd64.AppImage --syncify-compatible
//! ```
//!
//! Reglas:
//!
//! - La bandera y los argumentos mandan sobre la variable; la variable manda
//!   sobre la preferencia persistida.
//! - Un valor presente pero no reconocido (incluido vacío) resuelve
//!   `Compatible`: una errata en la recuperación nunca acelera por accidente.
//! - Los valores son los de [`CompositionMode::as_str`]; `acelerado` no es un
//!   alias. El modo explícito vale solo para ese arranque y no reescribe la
//!   preferencia persistida.
//! - El modo se decide antes de crear WebKit/Tauri, así que funciona aunque la
//!   UI no llegue a pintar. `Compatible` no consulta sonda ni marcador:
//!   prevalece sobre cualquier auto-detección.
//!
//! [`recovery_override`] es puro y recibe los argumentos y el valor de entorno;
//! [`launch_override`] es el único adaptador que lee el proceso actual.

use std::ffi::{OsStr, OsString};

use serde::{Deserialize, Serialize};

use super::report::Verdict;

/// Variable de entorno equivalente a [`COMPOSITION_MODE_ARG`].
pub const COMPOSITION_MODE_ENV: &str = "SYNCIFY_COMPOSITION_MODE";

/// Argumento con el modo explícito de este arranque.
pub const COMPOSITION_MODE_ARG: &str = "--syncify-composition-mode";

/// Bandera de emergencia: fuerza `Compatible` sin valor.
pub const COMPATIBLE_ARG: &str = "--syncify-compatible";

/// Preferencia de composición solicitada.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompositionMode {
    /// Fuerza la ruta sin EGL que la app usa desde el workaround de Iris Xe.
    Compatible,
    /// Solo acelera con sonda positiva, fingerprint completo y sin fallo previo.
    Auto,
    /// Opt-in explícito: no consulta la sonda ni el marcador de fallo.
    Accelerated,
}

impl CompositionMode {
    /// Acepta los valores persistidos y de override; cualquier otra cosa es `None`
    /// para que el llamante conserve la preferencia almacenada.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "compatible" => Some(Self::Compatible),
            "auto" => Some(Self::Auto),
            "accelerated" => Some(Self::Accelerated),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compatible => "compatible",
            Self::Auto => "auto",
            Self::Accelerated => "accelerated",
        }
    }
}

impl Default for CompositionMode {
    /// Sin preferencia guardada: `Automático` en Linux (decisión del dueño,
    /// 2026-11-30, tras el smoke del Latitude 5420). Solo acelera con sonda
    /// positiva y marcador de intento escrito; un fallo vuelve a compatible.
    /// En el resto de plataformas no hay ruta WebKitGTK que elegir.
    fn default() -> Self {
        if cfg!(target_os = "linux") {
            Self::Auto
        } else {
            Self::Compatible
        }
    }
}

/// Un valor de recuperación mal escrito no puede dejar al usuario en la ruta
/// que intenta abandonar: la incertidumbre resuelve compatible.
fn recovery_value(value: &str) -> CompositionMode {
    CompositionMode::parse(value).unwrap_or(CompositionMode::Compatible)
}

/// Resuelve el override de recuperación sin leer el proceso.
///
/// `--syncify-compatible` gana sobre todo lo demás y no depende de su posición.
/// Si no está, manda el último `--syncify-composition-mode`; sin argumentos, el
/// valor de `SYNCIFY_COMPOSITION_MODE`. `None` significa «sin override»: el
/// llamante conserva la preferencia persistida.
#[must_use]
pub fn recovery_override(
    args: impl IntoIterator<Item = OsString>,
    env_value: Option<&OsStr>,
) -> Option<CompositionMode> {
    let mut args = args.into_iter();
    let mut mode = None;
    while let Some(arg) = args.next() {
        let Some(text) = arg.to_str() else {
            continue;
        };
        if text == COMPATIBLE_ARG {
            return Some(CompositionMode::Compatible);
        }
        if let Some(value) = text
            .strip_prefix(COMPOSITION_MODE_ARG)
            .and_then(|rest| rest.strip_prefix('='))
        {
            mode = Some(recovery_value(value));
        } else if text == COMPOSITION_MODE_ARG {
            // Sin valor también es una petición de recuperación: compatible.
            mode = Some(args.next().map_or(CompositionMode::Compatible, |value| {
                recovery_value(&value.to_string_lossy())
            }));
        }
    }
    mode.or_else(|| env_value.map(|value| recovery_value(&value.to_string_lossy())))
}

/// Override de recuperación del proceso actual.
///
/// Debe llamarse antes de construir Tauri/WebKit. El hijo de la sonda no lo
/// hereda porque reconstruye su entorno con una allowlist.
#[must_use]
pub fn launch_override() -> Option<CompositionMode> {
    recovery_override(
        std::env::args_os().skip(1),
        std::env::var_os(COMPOSITION_MODE_ENV).as_deref(),
    )
}

/// Ruta de render efectiva que el arranque debe aplicar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RenderingRoute {
    Compatible,
    Accelerated,
}

impl RenderingRoute {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compatible => "compatible",
            Self::Accelerated => "accelerated",
        }
    }
}

/// Resultado de la sonda de arranque, ya sin datos de evidencia.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProbeOutcome {
    Supported,
    Unsupported,
    Inconclusive,
    Skipped,
}

impl ProbeOutcome {
    /// Traduce el veredicto de la sonda a los términos de la política. El
    /// resultado real se expone mediante `ProbeReport::outcome`.
    pub(crate) fn from_verdict(verdict: Verdict) -> Self {
        match verdict {
            Verdict::Supported => Self::Supported,
            Verdict::Unsupported => Self::Unsupported,
            Verdict::Inconclusive => Self::Inconclusive,
            Verdict::Skipped => Self::Skipped,
        }
    }
}

/// Marcador persistible de un arranque acelerado que no llegó a la UI.
///
/// Solo bloquea la clave de fingerprint que falló: una actualización de driver,
/// WebKitGTK, Mesa o el cambio de sesión produce otra clave y permite un intento
/// nuevo. Un arranque acelerado completo lo borra; un cierre de energía no lo
/// borra, que es el lado conservador. El marcador guarda la clave, nunca datos
/// del equipo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptLedger {
    failed_fingerprint: Option<String>,
}

impl AttemptLedger {
    pub fn blocks_auto_acceleration(&self, fingerprint: &str) -> bool {
        self.failed_fingerprint.as_deref() == Some(fingerprint)
    }

    /// Idempotente: repetir el mismo fallo no acumula intentos ni estado.
    pub fn record_failure(&mut self, fingerprint: &str) {
        self.failed_fingerprint = Some(fingerprint.to_string());
    }

    pub fn record_success(&mut self) {
        self.failed_fingerprint = None;
    }

    pub fn failed_fingerprint(&self) -> Option<&str> {
        self.failed_fingerprint.as_deref()
    }
}

/// Entradas de la decisión. El override ya viene parseado: el nombre del
/// argumento o variable que lo expone pertenece a la recuperación de #54.
#[derive(Debug, Clone, Copy)]
pub struct PolicyInput<'a> {
    pub override_mode: Option<CompositionMode>,
    pub preference: CompositionMode,
    pub probe: ProbeOutcome,
    pub fingerprint_complete: bool,
    pub fingerprint: &'a str,
    pub ledger: &'a AttemptLedger,
}

/// Decisión registrable: modo solicitado, ruta efectiva y razón estable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub mode: CompositionMode,
    pub route: RenderingRoute,
    pub reason: &'static str,
}

fn auto_decision(input: &PolicyInput<'_>) -> Decision {
    if input.ledger.blocks_auto_acceleration(input.fingerprint) {
        return Decision {
            mode: CompositionMode::Auto,
            route: RenderingRoute::Compatible,
            reason: "previous-failure-fingerprint",
        };
    }
    if !input.fingerprint_complete {
        return Decision {
            mode: CompositionMode::Auto,
            route: RenderingRoute::Compatible,
            reason: "fingerprint-incomplete",
        };
    }
    match input.probe {
        ProbeOutcome::Supported => Decision {
            mode: CompositionMode::Auto,
            route: RenderingRoute::Accelerated,
            reason: "probe-supported",
        },
        ProbeOutcome::Unsupported => Decision {
            mode: CompositionMode::Auto,
            route: RenderingRoute::Compatible,
            reason: "probe-unsupported",
        },
        ProbeOutcome::Inconclusive => Decision {
            mode: CompositionMode::Auto,
            route: RenderingRoute::Compatible,
            reason: "probe-inconclusive",
        },
        ProbeOutcome::Skipped => Decision {
            mode: CompositionMode::Auto,
            route: RenderingRoute::Compatible,
            reason: "probe-skipped",
        },
    }
}

/// Única puerta de la política. Un override explícito manda sobre la preferencia;
/// la preferencia manda sobre la sonda; la sonda solo puede acelerar en `Auto`.
#[must_use]
pub fn decide(input: &PolicyInput<'_>) -> Decision {
    let overridden = input.override_mode.is_some();
    match input.override_mode.unwrap_or(input.preference) {
        CompositionMode::Compatible => Decision {
            mode: CompositionMode::Compatible,
            route: RenderingRoute::Compatible,
            reason: if overridden {
                "override-compatible"
            } else {
                "preference-compatible"
            },
        },
        CompositionMode::Accelerated => Decision {
            mode: CompositionMode::Accelerated,
            route: RenderingRoute::Accelerated,
            reason: if overridden {
                "override-accelerated"
            } else {
                "preference-accelerated"
            },
        },
        CompositionMode::Auto => auto_decision(input),
    }
}

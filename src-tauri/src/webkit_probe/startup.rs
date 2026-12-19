//! #54: aplica la política de composición antes de crear Tauri/WebKit.
//!
//! Hasta aquí `main.rs` forzaba siempre la ruta compatible (cairo, sin
//! composición acelerada) y la preferencia de Settings → Composición no se
//! leía. Este módulo junta las entradas de [`policy::decide`] —override de
//! recuperación, preferencia persistida, veredicto de la sonda y marcador de
//! intento— y aplica la ruta resultante al entorno del proceso.
//!
//! El marcador (`AttemptLedger`) se escribe ANTES de un arranque acelerado y
//! solo se borra cuando la página principal termina de cargar
//! ([`StartupRendering::mark_ui_reached`]). Si WebKit aborta o la máquina se
//! apaga a medias, el marcador queda y `Automático` vuelve a compatible en el
//! siguiente arranque para esa misma clave de entorno.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sqlx::sqlite::SqliteConnectOptions;
use sqlx::Connection;

use super::policy::{
    self, AttemptLedger, CompositionMode, Decision, PolicyInput, ProbeOutcome, RenderingRoute,
};

/// Identificador de `tauri.conf.json`: Tauri resuelve con él
/// `app_local_data_dir`, que aquí todavía no existe (no hay AppHandle).
pub const APP_IDENTIFIER: &str = "com.syncify.app";

/// Fichero del marcador, junto a la BD.
pub const LEDGER_FILE: &str = "webkit-composition-attempt.json";

/// Último veredicto concluyente de la sonda, por clave de fingerprint.
pub const PROBE_CACHE_FILE: &str = "webkit-probe-cache.json";

/// Un `Unsupported` cacheado caduca: algo fuera del fingerprint (un paquete
/// instalado, un arreglo de la propia sonda) puede haberlo cambiado. Un
/// `Supported` no caduca; si deja de serlo, el marcador de intento lo corta.
pub const UNSUPPORTED_CACHE_TTL_SECS: u64 = 7 * 24 * 60 * 60;

/// Clave KV de la preferencia (misma que `commands::composition`).
const COMPOSITION_MODE_SETTING_KEY: &str = "composition_mode";

/// Variables que dejan WebKitGTK en cairo sin tocar EGL (ver `main.rs`).
pub const COMPATIBLE_ENV: [&str; 2] = [
    "WEBKIT_DISABLE_DMABUF_RENDERER",
    "WEBKIT_DISABLE_COMPOSITING_MODE",
];

/// Límite suave objetivo de descriptores de fichero para procesos GUI y sus
/// subprocesos WebKitGTK (systemd suele fijar 1024 por defecto).
pub const TARGET_NOFILE_SOFT_LIMIT: u64 = 65_536;

/// Nuevo límite suave de `RLIMIT_NOFILE` si conviene subirlo sin bajarlo nunca.
#[must_use]
pub fn desired_nofile_soft_limit(current_soft: u64, hard_limit: u64, target: u64) -> Option<u64> {
    if current_soft >= target || current_soft >= hard_limit {
        return None;
    }
    Some(target.min(hard_limit))
}

/// Eleva el límite suave de `RLIMIT_NOFILE` antes de lanzar subprocesos.
pub fn raise_nofile_soft_limit() -> Option<(u64, u64)> {
    let mut rlim = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut rlim) } != 0 {
        return None;
    }
    let current_soft = if rlim.rlim_cur == libc::RLIM_INFINITY {
        u64::MAX
    } else {
        rlim.rlim_cur as u64
    };
    let hard_limit = if rlim.rlim_max == libc::RLIM_INFINITY {
        u64::MAX
    } else {
        rlim.rlim_max as u64
    };
    let next = desired_nofile_soft_limit(current_soft, hard_limit, TARGET_NOFILE_SOFT_LIMIT)?;
    rlim.rlim_cur = next as libc::rlim_t;
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &rlim) } == 0 {
        Some((current_soft, next))
    } else {
        None
    }
}

/// `app_local_data_dir` de Tauri en Linux: `$XDG_DATA_HOME/<identifier>`.
#[must_use]
pub fn app_local_data_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|dir| dir.join(APP_IDENTIFIER))
}

/// Preferencia persistida, en SOLO LECTURA y sin migrar (como los ajustes de
/// log). Ausente, ilegible o desconocida: `None`, y la política usa su default.
pub async fn read_persisted_mode(db_path: &Path) -> Option<CompositionMode> {
    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .read_only(true);
    let mut connection = sqlx::SqliteConnection::connect_with(&options).await.ok()?;
    let row = sqlx::query_as::<_, (String,)>("SELECT value FROM settings WHERE key = ? LIMIT 1")
        .bind(COMPOSITION_MODE_SETTING_KEY)
        .fetch_optional(&mut connection)
        .await
        .ok()
        .flatten();
    connection.close().await.ok();
    row.and_then(|(raw,)| CompositionMode::parse(&raw))
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ProbeCacheEntry {
    fingerprint: String,
    outcome: ProbeOutcome,
    recorded_at_unix: u64,
}

/// Veredicto reutilizable para esta clave: solo concluyentes, de la misma
/// clave y, si es negativo, sin caducar. Cualquier otra cosa: sondear.
#[must_use]
pub fn cached_probe_outcome(path: &Path, fingerprint: &str, now_unix: u64) -> Option<ProbeOutcome> {
    let entry: ProbeCacheEntry = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if entry.fingerprint != fingerprint {
        return None;
    }
    match entry.outcome {
        ProbeOutcome::Supported => Some(ProbeOutcome::Supported),
        ProbeOutcome::Unsupported
            if now_unix.saturating_sub(entry.recorded_at_unix) < UNSUPPORTED_CACHE_TTL_SECS =>
        {
            Some(ProbeOutcome::Unsupported)
        }
        _ => None,
    }
}

/// Guarda un veredicto concluyente; los inconclusos y omitidos no se cachean.
pub fn store_probe_outcome(
    path: &Path,
    fingerprint: &str,
    outcome: ProbeOutcome,
    now_unix: u64,
) -> std::io::Result<()> {
    if !matches!(outcome, ProbeOutcome::Supported | ProbeOutcome::Unsupported) {
        return Ok(());
    }
    let entry = ProbeCacheEntry {
        fingerprint: fingerprint.to_string(),
        outcome,
        recorded_at_unix: now_unix,
    };
    std::fs::write(
        path,
        serde_json::to_vec(&entry).map_err(std::io::Error::other)?,
    )
}

/// Segundos UNIX actuales; un reloj roto cuenta como 0 (caché caducada).
#[must_use]
pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Modo que pedirá la política antes de mirar la sonda. Solo `Automático`
/// consulta la sonda: en los otros dos sus ~4 s de arranque no deciden nada.
#[must_use]
pub fn requested_mode(
    override_mode: Option<CompositionMode>,
    preference: Option<CompositionMode>,
) -> CompositionMode {
    override_mode.or(preference).unwrap_or_default()
}

/// Un marcador ilegible no nombra ninguna clave: no bloquea.
#[must_use]
pub fn load_ledger(path: &Path) -> AttemptLedger {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Sin clave fallida no queda fichero.
pub fn save_ledger(path: &Path, ledger: &AttemptLedger) -> std::io::Result<()> {
    if ledger.failed_fingerprint().is_none() {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let bytes = serde_json::to_vec(ledger).map_err(std::io::Error::other)?;
    std::fs::write(path, bytes)
}

/// Entradas de la decisión ya leídas del proceso.
#[derive(Debug, Clone)]
pub struct StartupInputs {
    pub override_mode: Option<CompositionMode>,
    pub preference: Option<CompositionMode>,
    pub probe: ProbeOutcome,
    pub fingerprint_complete: bool,
    pub fingerprint: String,
    /// `None` cuando no hay directorio de datos (primer arranque).
    pub ledger_path: Option<PathBuf>,
}

/// Ruta decidida para este arranque y el marcador pendiente de confirmar.
#[derive(Debug)]
pub struct StartupRendering {
    pub decision: Decision,
    fingerprint: String,
    ledger_path: Option<PathBuf>,
    attempt_pending: AtomicBool,
    runtime_failure_recorded: AtomicBool,
}

impl StartupRendering {
    /// Decide la ruta y, si es acelerada, deja escrito el marcador de intento.
    #[must_use]
    pub fn resolve(inputs: StartupInputs) -> Self {
        let mut ledger = inputs
            .ledger_path
            .as_deref()
            .map(load_ledger)
            .unwrap_or_default();
        let mut decision = policy::decide(&PolicyInput {
            override_mode: inputs.override_mode,
            preference: inputs.preference.unwrap_or_default(),
            probe: inputs.probe,
            fingerprint_complete: inputs.fingerprint_complete,
            fingerprint: &inputs.fingerprint,
            ledger: &ledger,
        });

        let mut attempt_pending = false;
        if decision.mode == CompositionMode::Auto && decision.route == RenderingRoute::Accelerated {
            ledger.record_failure(&inputs.fingerprint);
            attempt_pending = inputs
                .ledger_path
                .as_deref()
                .is_some_and(|path| save_ledger(path, &ledger).is_ok());
            // `Automático` acelera solo con la salida de un fallo asegurada: sin
            // marcador escrito, un abort se repetiría en cada arranque. Un
            // `Acelerado` explícito es opt-in, no consulta la sonda y no toca
            // el marcador de `Automático` (su salida es el override).
            if !attempt_pending {
                decision = Decision {
                    mode: CompositionMode::Auto,
                    route: RenderingRoute::Compatible,
                    reason: "attempt-marker-unavailable",
                };
            }
        }

        Self {
            decision,
            fingerprint: inputs.fingerprint,
            ledger_path: inputs.ledger_path,
            attempt_pending: AtomicBool::new(attempt_pending),
            runtime_failure_recorded: AtomicBool::new(false),
        }
    }

    /// Solo los arranques acelerados en `Automático` (donde el fingerprint es
    /// completo y real) escriben o limpian el marcador de fallo. Un `Acelerado`
    /// explícito omite la sonda (usa un fingerprint mínimo) y no debe pisar el
    /// historial de `Automático`.
    #[must_use]
    pub fn tracks_auto_fallback(&self) -> bool {
        self.decision.mode == CompositionMode::Auto
            && self.decision.route == RenderingRoute::Accelerated
    }

    /// Variables que el arranque debe fijar, salvo que el operador ya lo hiciera.
    #[must_use]
    pub fn environment(&self) -> &'static [&'static str] {
        match self.decision.route {
            RenderingRoute::Compatible => &COMPATIBLE_ENV,
            RenderingRoute::Accelerated => &[],
        }
    }

    /// `--syncify-compatible` es la salida de recuperación: impone sus variables
    /// aunque el entorno traiga otro valor (`WEBKIT_DISABLE_COMPOSITING_MODE=0`
    /// no desactiva la composición y dejaría la ventana negra).
    #[must_use]
    pub fn forces_environment(&self) -> bool {
        self.decision.reason == "override-compatible"
    }

    /// Aplica la ruta al proceso. Debe correr antes de construir el webview: el
    /// proceso UI de WebKit hereda el entorno al lanzarse. Fuera del override de
    /// recuperación, un valor explícito del operador prevalece.
    pub fn apply_environment(&self) {
        let forced = self.forces_environment();
        for var in self.environment() {
            if forced || std::env::var_os(var).is_none() {
                std::env::set_var(var, "1");
            }
        }
    }

    /// La página principal cargó: el arranque acelerado llegó a la UI y el
    /// marcador se borra. Idempotente; solo actúa la primera vez y nunca pisa
    /// un fallo de ejecución ya registrado en esta sesión.
    pub fn mark_ui_reached(&self) {
        if self.runtime_failure_recorded.load(Ordering::SeqCst) {
            return;
        }
        if !self.attempt_pending.swap(false, Ordering::SeqCst) {
            return;
        }
        let Some(path) = self.ledger_path.as_deref() else {
            return;
        };
        let mut ledger = load_ledger(path);
        ledger.record_success();
        if let Err(error) = save_ledger(path, &ledger) {
            tracing::warn!(%error, "Could not clear the accelerated-start marker");
        }
    }

    /// Registra un fallo o bloqueo del WebProcess en ejecución para que el
    /// siguiente arranque en `Automático` caiga a la ruta compatible.
    pub fn record_runtime_failure(&self, reason: &str) -> bool {
        if !self.tracks_auto_fallback() {
            return false;
        }
        self.attempt_pending.store(false, Ordering::SeqCst);
        if self.runtime_failure_recorded.swap(true, Ordering::SeqCst) {
            return false;
        }
        let Some(path) = self.ledger_path.as_deref() else {
            self.runtime_failure_recorded.store(false, Ordering::SeqCst);
            tracing::warn!(
                reason,
                "WebKit runtime failure occurred without ledger path"
            );
            return false;
        };
        let mut ledger = load_ledger(path);
        ledger.record_failure(&self.fingerprint);
        match save_ledger(path, &ledger) {
            Ok(()) => {
                tracing::error!(
                    reason,
                    fingerprint = %self.fingerprint,
                    "WebKit runtime failure recorded; next auto launch will use compatible mode"
                );
                true
            }
            Err(error) => {
                self.runtime_failure_recorded.store(false, Ordering::SeqCst);
                tracing::warn!(
                    %error,
                    reason,
                    "Could not record WebKit runtime failure marker"
                );
                false
            }
        }
    }
}

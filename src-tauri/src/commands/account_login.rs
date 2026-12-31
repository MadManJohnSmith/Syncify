//! Login dentro de la app por cuenta (issue #84, implementa #62; perfiles
//! persistentes cifrados: issue #86).
//!
//! Contrato: ADR-0007, decisión 5 — webview con descriptor por proveedor,
//! lectura SOLO del artefacto necesario (cookie o clave de almacenamiento),
//! cancelación limpia al cerrar la ventana y ningún dato del formulario
//! (contraseña ni correo) capturado, guardado o registrado.
//!
//! Cada proveedor declara un [`LoginDescriptor`]. La ventana de webview se
//! abre con un `profile_key` por intento (directorio de perfil provisional
//! bajo `login-profiles/`), el bucle de captura sondea el artefacto y, al
//! capturarlo, lo entrega AL CAMINO EXISTENTE de guardado
//! ([`crate::commands::auth::save_auth_result`]). Al terminar el intento el
//! texto plano del perfil desaparece SIEMPRE (criterio del issue #86): si el
//! login COMPLETÓ, el directorio se CIFRA al archivo del perfil
//! ([`crate::commands::account_profiles::archive_attempt_profile`]) y se
//! vincula a la cuenta en `account_profiles` (migración 0111); si falló o se
//! canceló, el perfil provisional se borra. La sesión se recuerda mediante el
//! artefacto cifrado en la BD, nunca mediante cookies en texto plano en disco.
//!
//! Los puentes Python dejan de lanzar navegadores EN ESTE CAMINO: aquí no se
//! invoca ningún flujo de Playwright; el único puente involucrado es el
//! device-code de Tidal (sus tokens no viven en el webview) dividido en
//! `login_start`/`login_poll`, y solo con `SYNCIFY_TIDAL_DEVICE_LOGIN=1`.
//! Playwright sigue en el camino histórico (`start_auth_and_save`) hasta la
//! migración completa (#62).
//!
//! Tidal (#800, sustituye a #765): el login PKCE se abre por defecto en el
//! navegador del sistema y Cuentas pide pegar la dirección final; la ventana
//! propia se congelaba dentro de WebKitGTK («Verifying the device…»). Solo
//! `SYNCIFY_TIDAL_WINDOW_LOGIN=1` la devuelve, con el navegador como respaldo
//! pasados [`TIDAL_FALLBACK_AFTER`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde_json::Value;
use tauri::{Emitter, Manager};

use super::auth::run_auth_bridge_subprocess;

/// Directorio base de los perfiles provisionales de intento, relativo al
/// app_local_data_dir. Cada intento crea `<base>/<profile_key>` y lo borra al
/// cerrar la ventana.
pub const LOGIN_PROFILE_BASE: &str = "login-profiles";

/// Prefijo que delimita el eco del artefacto en `document.title`: el bucle de
/// captura sondea JavaScript con `eval` y recoge el eco que el manejador de
/// cambio de título guarda en memoria ([`note_document_title`]); una página
/// honesta nunca produce este prefijo, así que un título propio del proveedor
/// no puede falsear un artefacto. El eco NUNCA llega al título nativo de la
/// ventana (#764): sería visible en la barra de tareas y en capturas.
pub const ARTIFACT_TITLE_PREFIX: &str = "SYNCIFY_ARTIFACT::";

/// Ventana abierta durante el sondeo de cookies/JS. También marca el ritmo con
/// el que el runner PKCE de Spotify detecta que su ventana se cerró (#661).
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Eco del artefacto vía título: espera entre `eval` y lectura del título.
const EVAL_ECHO_INTERVAL: Duration = Duration::from_millis(300);

// ==============================================
// DESCRIPTORES POR PROVEEDOR
// ==============================================

/// Qué artefacto captura el webview y cómo.
pub enum ArtifactSpec {
    /// Una cookie del jar nativo del webview (WebKitGTK/WebView2/WKWebView).
    /// Las HttpOnly no son legibles desde JavaScript: se leen del jar, como la
    /// sonda de Deezer (`debug_deezer_cookie_probe`).
    Cookie {
        name: &'static str,
        scope_url: &'static str,
        min_len: usize,
    },
    /// Valor capturado por JavaScript: un script de inicialización engancha
    /// `fetch`/`XMLHttpRequest` (cabeceras de autorización) y el script de
    /// sondeo también mira el `localStorage` del proveedor. El resultado viaja
    /// por el eco del título ([`ARTIFACT_TITLE_PREFIX`]).
    JavaScript {
        /// Hook de inicialización. `None` = la página no recibe ningún script
        /// nuestro (SoundCloud, #763: un `fetch` envuelto es una señal de bot).
        init_script: Option<&'static str>,
        poll_script: &'static str,
    },
    /// Cookie requerida del jar nativo más un valor opcional capturado por
    /// JavaScript (Apple Music: la cookie `media-user-token` es el artefacto;
    /// el developer token del reproductor viaja si está disponible).
    CookieWithJavaScript {
        init_script: &'static str,
        cookie_name: &'static str,
        scope_url: &'static str,
        min_len: usize,
        poll_script: &'static str,
    },
    /// Tidal: OAuth PKCE con el cliente Android (#546). La ventana corta la
    /// navegación al redirect y el código se canjea en Rust; el artefacto son
    /// los tokens. `SYNCIFY_TIDAL_DEVICE_LOGIN=1` vuelve al device code del
    /// puente, que solo da AAC (vía de escape si Tidal bloquea el login web).
    TidalPkce,
    /// Spotify: OAuth PKCE dentro del webview (`commands::auth`); el artefacto
    /// es el código de autorización intercambiado por tokens de refresco.
    PkceOAuth,
}

/// Lo que la app controla del webview de un proveedor frente a un muro
/// anti-bot o a un flujo con ventanas emergentes (#763, #764).
pub struct WebviewTraits {
    /// User agent coherente con el motor ([`engine_user_agent`]): el de
    /// WebKitGTK sin ajustar anuncia un `Version/` inexistente.
    pub engine_user_agent: bool,
    /// Perfil de dispositivo persistente por servicio, cifrado en reposo: los
    /// intentos que NO completan lo conservan para que el reintento no parezca
    /// un equipo nuevo; completar lo descarta (la sesión vive en el perfil de
    /// la cuenta, #86) para que «añadir otra cuenta» no herede la anterior.
    pub device_profile: bool,
    /// Dominios (y subdominios) cuyas ventanas emergentes se permiten; vacío =
    /// ninguna. MusicKit abre su autorización con `window.open` (#764).
    pub popup_hosts: &'static [&'static str],
}

impl WebviewTraits {
    pub const PLAIN: Self = Self {
        engine_user_agent: false,
        device_profile: false,
        popup_hosts: &[],
    };
}

/// Descriptor de login de un proveedor (issue #62, decisión de implementación).
pub struct LoginDescriptor {
    pub service: &'static str,
    pub window_title: &'static str,
    /// URL de entrada del login. Para `TidalPkce` es la URL de autorización
    /// base: la completa (con el desafío PKCE) se arma por intento.
    pub entry_url: &'static str,
    pub artifact: ArtifactSpec,
    pub webview: WebviewTraits,
}

/// User agent de WebKitGTK tal como lo anuncia Safari de escritorio. Sin
/// ajuste, WebKitGTK lleva un `Version/` que ningún Safari real ha tenido
/// (p. ej. 60.5) y los muros anti-bot lo leen como motor embebido (#763).
pub const LINUX_WEBKIT_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

/// Ídem para WKWebView, que de serie omite `Version/` y `Safari/`.
pub const MACOS_WEBKIT_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

/// User agent a fijar en los webviews que lo piden, o `None` si el motor ya
/// anuncia el suyo (WebView2 manda el Edge real y fijar una versión de
/// Chromium lo desincronizaría de sus Client Hints).
pub fn engine_user_agent() -> Option<&'static str> {
    if cfg!(target_os = "linux") {
        Some(LINUX_WEBKIT_USER_AGENT)
    } else if cfg!(target_os = "macos") {
        Some(MACOS_WEBKIT_USER_AGENT)
    } else {
        None
    }
}

/// Script de inicialización compartido: engancha `fetch` y
/// `XMLHttpRequest.setRequestHeader` para capturar cabeceras de autorización.
/// NO lee ningún campo del formulario: ni contraseñas ni correos pasan por
/// aquí, solo el artefacto resultante de la sesión ya iniciada.
const AUTH_HEADER_HOOK_INIT: &str = r#"(() => {
    if (window.__syncifyCapture) return;
    const cap = (window.__syncifyCapture = { token: null, devToken: null });
    const raw = (v) => (typeof v === 'string' && v.trim() ? v.trim() : null);
    // Qobuz manda el token también como `user_auth_token` en la query.
    const noteUrl = (u) => {
        try {
            const t = new URL(u, location.href).searchParams.get('user_auth_token');
            if (t && t.trim().length >= 16) cap.token = t.trim();
        } catch (e) {}
    };
    const note = (k, v) => {
        if (!v) return;
        if (k === 'authorization' && v.startsWith('Bearer eyJ')) cap.devToken = v.slice(7);
        if (k === 'authorization' && v.startsWith('OAuth ')) cap.token = v;
        if (k === 'media-user-token') cap.token = v;
        if (k === 'x-user-auth-token') cap.token = v;
    };
    try {
        const origFetch = window.fetch;
        if (origFetch) {
            window.fetch = function (resource, init) {
                try {
                    const headers = (init && init.headers) || (resource && resource.headers) || null;
                    if (headers && typeof headers.forEach === 'function' && !Array.isArray(headers)) {
                        headers.forEach((value, key) => note(String(key).toLowerCase(), raw(value)));
                    } else if (Array.isArray(headers)) {
                        headers.forEach((pair) => note(String(pair[0]).toLowerCase(), raw(pair[1])));
                    } else if (headers && typeof headers === 'object') {
                        Object.keys(headers).forEach((key) => note(key.toLowerCase(), raw(headers[key])));
                    }
                    const url = typeof resource === 'string' ? resource : (resource && resource.url);
                    if (url) noteUrl(url);
                } catch (e) {}
                return origFetch.apply(this, arguments);
            };
        }
    } catch (e) {}
    try {
        const origOpen = XMLHttpRequest.prototype.open;
        if (origOpen) {
            XMLHttpRequest.prototype.open = function (method, url) {
                try { noteUrl(String(url)); } catch (e) {}
                return origOpen.apply(this, arguments);
            };
        }
    } catch (e) {}
    try {
        const origSet = XMLHttpRequest.prototype.setRequestHeader;
        if (origSet) {
            XMLHttpRequest.prototype.setRequestHeader = function (name, value) {
                try { note(String(name).toLowerCase(), raw(value)); } catch (e) {}
                return origSet.apply(this, arguments);
            };
        }
    } catch (e) {}
})();"#;

/// Sondeo Qobuz: token de la API capturado de las peticiones o del
/// `localStorage` del reproductor web. Sin cookies de sesión ni formularios.
const QOBUZ_POLL_SCRIPT: &str = r#"(() => {
    try {
        const cap = window.__syncifyCapture || {};
        // Espejo de `is_viable_qobuz_token_auth`: los JWT `eyJ…` del reproductor
        // (consentimiento, analítica) no son el token de la API (#612).
        const viable = (v) => typeof v === 'string' && v.trim().length >= 16 && !/\s/.test(v.trim())
            && !v.includes('{') && !v.trim().startsWith('[') && !v.trim().startsWith('eyJ');
        let tok = viable(cap.token) ? cap.token.trim() : null;
        const fromObject = (o) => {
            if (!o || typeof o !== 'object') return null;
            for (const k of ['user_auth_token', 'auth_token', 'token']) {
                if (viable(o[k])) return o[k].trim();
            }
            if (o.user && typeof o.user === 'object') return fromObject(o.user);
            return null;
        };
        if (!tok && window.localStorage) {
            // Como el puente anterior: cualquier clave con pinta de token, y los
            // valores JSON del reproductor (p. ej. el usuario guardado con su token).
            for (let i = 0; i < localStorage.length && !tok; i++) {
                const key = localStorage.key(i) || '';
                const v = localStorage.getItem(key);
                if (typeof v !== 'string') continue;
                const lk = key.toLowerCase();
                if ((lk === 'user_auth_token' || lk.endsWith('_token') || lk === 'userauthtoken') && viable(v)) {
                    tok = v.trim();
                } else if (v.trim().startsWith('{')) {
                    try { tok = fromObject(JSON.parse(v)); } catch (e) {}
                }
            }
        }
        if (viable(tok)) {
            document.title = 'SYNCIFY_ARTIFACT::' + JSON.stringify({ user_auth_token: tok });
        }
    } catch (e) {}
})();"#;

/// Sondeo SoundCloud: token OAuth del `localStorage` del reproductor
/// (`V2::oauth::token`) o de la cookie `oauth_token` legible por la página. No
/// hay hook de red (#763): `fetch` envuelto sería detectable.
const SOUNDCLOUD_POLL_SCRIPT: &str = r#"(() => {
    try {
        let tok = null;
        if (window.localStorage) {
            const raw = localStorage.getItem('V2::oauth::token');
            if (raw) {
                try {
                    const parsed = JSON.parse(raw);
                    if (parsed && typeof parsed.access_token === 'string') tok = parsed.access_token;
                } catch (e) {}
            }
        }
        if (!tok && typeof document.cookie === 'string') {
            const m = document.cookie.match(/(?:^|;\s*)oauth_token=([^;]+)/);
            if (m) {
                try { tok = decodeURIComponent(m[1]); } catch (e) { tok = m[1]; }
            }
        }
        if (tok) {
            tok = tok.trim();
            if (tok.startsWith('OAuth ')) tok = tok.slice(6).trim();
            if (tok.length >= 20 && !/\s/.test(tok)) {
                document.title = 'SYNCIFY_ARTIFACT::' + JSON.stringify({ oauth_token: 'OAuth ' + tok, access_token: tok });
            }
        }
    } catch (e) {}
})();"#;

/// Sondeo Apple Music (complementario a la cookie `media-user-token`): solo el
/// developer token del reproductor, opcional. El artefacto requerido es la
/// cookie y se lee del jar nativo, no de aquí.
const APPLE_POLL_SCRIPT: &str = r#"(() => {
    try {
        const cap = window.__syncifyCapture || {};
        const dev = cap.devToken;
        if (dev && dev.length > 40) {
            document.title = 'SYNCIFY_ARTIFACT::' + JSON.stringify({ developer_token: dev });
        }
    } catch (e) {}
})();"#;

/// Los seis descriptores (mismo gesto para todos los servicios; solo cambia
/// qué se lee). Contrato probado por
/// `tests/account_login_descriptor_test.rs`.
pub const SERVICE_DESCRIPTORS: &[LoginDescriptor] = &[
    LoginDescriptor {
        service: "spotify",
        window_title: "Connect Spotify",
        entry_url: "https://accounts.spotify.com/authorize",
        artifact: ArtifactSpec::PkceOAuth,
        webview: WebviewTraits::PLAIN,
    },
    LoginDescriptor {
        service: "qobuz",
        window_title: "Connect Qobuz",
        entry_url: "https://play.qobuz.com/login",
        artifact: ArtifactSpec::JavaScript {
            init_script: Some(AUTH_HEADER_HOOK_INIT),
            poll_script: QOBUZ_POLL_SCRIPT,
        },
        webview: WebviewTraits::PLAIN,
    },
    LoginDescriptor {
        service: "tidal",
        window_title: "Connect Tidal",
        entry_url: crate::services::tidal_pkce::AUTHORIZE_URL,
        artifact: ArtifactSpec::TidalPkce,
        webview: WebviewTraits {
            engine_user_agent: true,
            ..WebviewTraits::PLAIN
        },
    },
    LoginDescriptor {
        service: "deezer",
        window_title: "Connect Deezer",
        entry_url: "https://www.deezer.com/login",
        artifact: ArtifactSpec::Cookie {
            name: "arl",
            scope_url: "https://www.deezer.com/",
            min_len: 101,
        },
        webview: WebviewTraits::PLAIN,
    },
    LoginDescriptor {
        service: "soundcloud",
        window_title: "Connect SoundCloud",
        entry_url: "https://soundcloud.com/signin",
        // #763: sin script de inicialización (nada detectable en la página),
        // user agent del motor y perfil de dispositivo entre intentos.
        artifact: ArtifactSpec::JavaScript {
            init_script: None,
            poll_script: SOUNDCLOUD_POLL_SCRIPT,
        },
        webview: WebviewTraits {
            engine_user_agent: true,
            device_profile: true,
            popup_hosts: &[],
        },
    },
    LoginDescriptor {
        service: "apple_music",
        window_title: "Connect Apple Music",
        entry_url: "https://music.apple.com/",
        artifact: ArtifactSpec::CookieWithJavaScript {
            init_script: AUTH_HEADER_HOOK_INIT,
            cookie_name: "media-user-token",
            scope_url: "https://music.apple.com/",
            min_len: 20,
            poll_script: APPLE_POLL_SCRIPT,
        },
        // #764: la autorización de MusicKit abre `authorize.music.apple.com`
        // con `window.open`; sin ventana emergente la web muestra
        // «Authorization failed».
        webview: WebviewTraits {
            popup_hosts: &["apple.com"],
            ..WebviewTraits::PLAIN
        },
    },
];

/// Descriptor canónico de un servicio (`service` en minúsculas, p. ej.
/// `apple_music`). `None` para un servicio desconocido: la UI nunca abre una
/// ventana de login sin descriptor.
pub fn login_descriptor(service: &str) -> Option<&'static LoginDescriptor> {
    let lowered = service.trim().to_ascii_lowercase();
    SERVICE_DESCRIPTORS.iter().find(|d| d.service == lowered)
}

// ==============================================
// VALIDACIÓN DEL ARTEFACTO (ARTEFACTO FALSO EN TESTS)
// ==============================================

/// Validez mínima del artefacto capturado. Los tests usan valores falsos que
/// pasan por estas mismas reglas (sin red, sin webview real).
pub fn valid_artifact_value(service: &str, value: &str) -> bool {
    let value = value.trim();
    match service {
        "deezer" => {
            // La regla histórica del puente: ARL largo (típicamente ~192 chars).
            value.len() > 100
        }
        "apple_music" => value.len() >= 20,
        "soundcloud" => value.len() >= 20 && !value.chars().any(char::is_whitespace),
        // Misma regla que usa `save_auth_result`: si la captura aceptara algo que
        // el guardado rechaza (p. ej. un JWT `eyJ…` del reproductor), la ventana
        // se cerraría y la cuenta fallaría sin token (#612).
        "qobuz" => crate::commands::auth::is_viable_qobuz_token_auth(value),
        _ => false,
    }
}

// ==============================================
// ARTEFACTO -> PAYLOAD DEL CAMINO EXISTENTE
// ==============================================

/// Traduce el artefacto capturado al payload que el puente habría devuelto en
/// `AuthResult.data`. SOLO claves de artefacto: nunca `password`, nunca el
/// correo del formulario (criterio 5 de #84).
pub fn artifact_payload(service: &str, artifact: &Value) -> Result<Value, String> {
    match service {
        "deezer" => {
            let arl = artifact
                .get("arl")
                .and_then(Value::as_str)
                .ok_or("Deezer artifact missing 'arl'")?;
            Ok(serde_json::json!({
                "message": "Connected to Deezer",
                "arl": arl,
                // La compatibilidad histórica usa ARL como access_token.
                "access_token": arl,
            }))
        }
        "qobuz" => {
            let token = artifact
                .get("user_auth_token")
                .and_then(Value::as_str)
                .ok_or("Qobuz artifact missing 'user_auth_token'")?;
            Ok(serde_json::json!({
                "user_auth_token": token,
                "auth_token": token,
            }))
        }
        "soundcloud" => {
            let raw = artifact
                .get("oauth_token")
                .and_then(Value::as_str)
                .ok_or("SoundCloud artifact missing 'oauth_token'")?;
            let prefixed = if raw.starts_with("OAuth ") {
                raw.to_string()
            } else {
                format!("OAuth {}", raw.trim())
            };
            Ok(serde_json::json!({
                "oauth_token": prefixed,
                "access_token": prefixed.trim_start_matches("OAuth ").to_string(),
            }))
        }
        "apple_music" => {
            let music_user_token = artifact
                .get("music_user_token")
                .and_then(Value::as_str)
                .ok_or("Apple Music artifact missing 'music_user_token'")?;
            let mut payload = serde_json::json!({
                "message": "Connected to Apple Music",
                "music_user_token": music_user_token,
            });
            if let Some(dev) = artifact.get("developer_token").and_then(Value::as_str) {
                payload["developer_token"] = Value::String(dev.to_string());
            }
            Ok(payload)
        }
        other => Err(format!(
            "service '{}' does not map webview artifacts to bridge payloads",
            other
        )),
    }
}

// ==============================================
// REGISTRO DE INTENTOS Y LIMPIEZA
// ==============================================

/// Registro vivo de intentos. Un intento: ventana abierta con perfil
/// provisional y captura en curso. La entrada se RETIRA al finalizar
/// (completado, fallo o cancelación); la retirada atómica garantiza que la
/// limpieza y el evento solo ocurren una vez aunque la cancelación por comando
/// y el bucle de captura compitan.
static ATTEMPTS: LazyLock<Mutex<HashMap<String, AttemptRecord>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Desenlaces terminales recientes por `profile_key` (#576): el evento de un
/// intento que termina antes de que Cuentas escuche no se repite, así que su
/// resultado queda aquí para [`account_login_outcome`]. Acotado: solo importan
/// los intentos que la vista acaba de lanzar.
static FINISHED_ATTEMPTS: LazyLock<Mutex<std::collections::VecDeque<(String, Value)>>> =
    LazyLock::new(|| Mutex::new(std::collections::VecDeque::new()));
const FINISHED_ATTEMPTS_KEPT: usize = 16;

fn remember_outcome(profile_key: &str, outcome: &str, payload: &Value) {
    if let Ok(mut finished) = FINISHED_ATTEMPTS.lock() {
        if finished.len() >= FINISHED_ATTEMPTS_KEPT {
            finished.pop_front();
        }
        finished.push_back((
            profile_key.to_string(),
            serde_json::json!({ "outcome": outcome, "payload": payload }),
        ));
    }
}

/// Intentos PKCE de Tidal en curso, por `profile_key`: el enlace de autorización
/// y el canal por el que llega la redirección. La ventana de la app empuja ahí
/// su navegación; [`submit_tidal_login_redirect`] empuja la dirección que el
/// usuario pega tras iniciar sesión en cualquier navegador (también en otro
/// dispositivo). El reto anti-bot de Tidal se resuelve igual en ambos.
static TIDAL_PKCE_LINKS: LazyLock<Mutex<HashMap<String, TidalPkceLink>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct TidalPkceLink {
    authorize_url: String,
    redirects: tokio::sync::mpsc::UnboundedSender<crate::services::tidal_pkce::RedirectOutcome>,
    /// El respaldo del navegador ya se ofreció (#765): Cuentas lo consulta al
    /// ponerse a escuchar porque el evento no se repite.
    fallback_offered: bool,
}

/// Retira el enlace al terminar el intento, por cualquier camino.
struct TidalPkceLinkGuard(String);

impl Drop for TidalPkceLinkGuard {
    fn drop(&mut self) {
        if let Ok(mut links) = TIDAL_PKCE_LINKS.lock() {
            links.remove(&self.0);
        }
    }
}

/// Enlace de autorización del intento PKCE de Tidal en curso, para abrirlo en
/// cualquier navegador.
#[tauri::command]
pub fn get_tidal_login_link(profile_key: String) -> Result<String, String> {
    TIDAL_PKCE_LINKS
        .lock()
        .map_err(|e| format!("Tidal login registry poisoned: {e}"))?
        .get(&profile_key)
        .map(|link| link.authorize_url.clone())
        .ok_or_else(|| format!("No active Tidal login for profile_key '{profile_key}'"))
}

/// `true` si el respaldo del navegador ya se ofreció en este intento (#765).
/// Cuentas lo pregunta nada más ponerse a escuchar: con la ventana sin crear
/// la oferta sale al instante y su evento llegaría antes que los oyentes.
#[tauri::command]
pub fn tidal_login_fallback_offered(profile_key: String) -> bool {
    TIDAL_PKCE_LINKS
        .lock()
        .is_ok_and(|links| links.get(&profile_key).is_some_and(|l| l.fallback_offered))
}

/// Completa el intento PKCE con la dirección final que el usuario pega
/// (`https://tidal.com/android/login/auth?code=…`). El canje y el guardado son
/// los mismos que cuando la redirección llega por la ventana de la app.
#[tauri::command]
pub fn submit_tidal_login_redirect(
    profile_key: String,
    redirect_url: String,
) -> Result<(), String> {
    use crate::services::tidal_pkce::{authorization_code_from_redirect, RedirectOutcome};
    let url = tauri::Url::parse(redirect_url.trim()).map_err(|_| {
        "That is not a web address. Paste the full address from the browser bar.".to_string()
    })?;
    let outcome = authorization_code_from_redirect(&url);
    if matches!(outcome, RedirectOutcome::Continue) {
        return Err(
            "That is not the final Tidal address: it must start with https://tidal.com/android/login/auth?code="
                .into(),
        );
    }
    // Sin `code` ni `error` es un pegado incompleto: se pide corregirlo sin
    // cerrar el intento. Un `error` explícito de Tidal sí termina el login.
    let provider_error = url.query_pairs().any(|(k, _)| k == "error");
    if matches!(outcome, RedirectOutcome::Denied(_)) && !provider_error {
        return Err(
            "The address is incomplete: copy the whole address, including the part after ?code="
                .into(),
        );
    }
    let links = TIDAL_PKCE_LINKS
        .lock()
        .map_err(|e| format!("Tidal login registry poisoned: {e}"))?;
    let link = links
        .get(&profile_key)
        .ok_or_else(|| "This Tidal login is no longer active. Start it again.".to_string())?;
    link.redirects
        .send(outcome)
        .map_err(|_| "This Tidal login is no longer active. Start it again.".to_string())
}

struct AttemptRecord {
    window_label: String,
    profile_dir: PathBuf,
    /// Archivo cifrado donde el perfil se conservará si el login completa
    /// (issue #86): `profile-archives/<profile_key>.syncprof`.
    archive_path: PathBuf,
    service_id: i64,
    /// Archivo cifrado del perfil de dispositivo del servicio (#763), si su
    /// descriptor lo pide: ver [`WebviewTraits::device_profile`].
    device_archive: Option<PathBuf>,
    /// El intento es dueño de su escritura en BD (`login_attempts`,
    /// `account_profiles`): `cancel_account_login` no necesita `State`.
    db: sqlx::SqlitePool,
    /// El runner entró a guardar credenciales: desde aquí «Cancel» ya no puede
    /// ganar, y se rechaza en vez de informar una cancelación que no ocurrió.
    committing: bool,
    /// «Cancel» ya reclamó la cancelación: un runner que llegue después no
    /// puede reclamar el guardado a espaldas de esa cancelación (#661).
    cancelling: bool,
    /// Cuenta que el usuario pidió reconectar; `None` al añadir una.
    target_account_id: Option<i64>,
}

/// Directorio base de los perfiles de intento para esta instalación.
fn login_profiles_base(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    app.path()
        .app_local_data_dir()
        .map(|dir| dir.join(LOGIN_PROFILE_BASE))
        .map_err(|e| format!("Failed to resolve app local data dir: {}", e))
}

/// Crea el perfil provisional de un intento, registra la fila 'pending' en
/// `login_attempts` (migración 0111) y lo apunta en el registro vivo.
/// Devuelve el `profile_key`, el directorio del perfil y el label de la
/// ventana.
async fn begin_attempt(
    app: &tauri::AppHandle,
    db: &sqlx::SqlitePool,
    service_id: i64,
    device_archive: Option<PathBuf>,
    target_account_id: Option<i64>,
) -> Result<(String, PathBuf, String), String> {
    {
        let attempts = ATTEMPTS
            .lock()
            .map_err(|e| format!("Login attempt registry poisoned: {}", e))?;
        if !attempts.is_empty() {
            return Err(
                "A login window is already open. Close it or cancel the attempt first.".to_string(),
            );
        }
    }

    let profile_key = uuid::Uuid::new_v4().simple().to_string();
    let base = login_profiles_base(app)?;
    let profile_dir = base.join(&profile_key);
    tokio::fs::create_dir_all(&profile_dir)
        .await
        .map_err(|e| format!("Failed to create login profile directory: {}", e))?;

    let archives_base = super::account_profiles::profile_bases(app)?.1;
    let archive_path = super::account_profiles::profile_archive_path(&archives_base, &profile_key);

    // La fila del intento nace 'pending'; cancelar la BORRA (spec #83) y
    // completar/fallar la cierra en [`finalize_attempt`].
    super::account_profiles::record_login_attempt(db, service_id, &profile_key).await?;

    let window_label = format!("login-{}", &profile_key[..12]);
    ATTEMPTS
        .lock()
        .map_err(|e| format!("Login attempt registry poisoned: {}", e))?
        .insert(
            profile_key.clone(),
            AttemptRecord {
                window_label: window_label.clone(),
                profile_dir: profile_dir.clone(),
                archive_path,
                service_id,
                device_archive,
                db: db.clone(),
                committing: false,
                cancelling: false,
                target_account_id,
            },
        );
    Ok((profile_key, profile_dir, window_label))
}

/// Directorio base de los perfiles de dispositivo, relativo al
/// app_local_data_dir. Separado de `profile-archives/`: la higiene de arranque
/// borra ahí todo archivo sin fila en `account_profiles`.
pub const DEVICE_PROFILE_BASE: &str = "device-profiles";

fn device_profile_path(app: &tauri::AppHandle, service: &str) -> Result<PathBuf, String> {
    app.path()
        .app_local_data_dir()
        .map(|dir| {
            dir.join(DEVICE_PROFILE_BASE).join(format!(
                "{service}.{}",
                super::account_profiles::PROFILE_ARCHIVE_EXT
            ))
        })
        .map_err(|e| format!("Failed to resolve app local data dir: {}", e))
}

/// Siembra el perfil provisional de un intento con el perfil de dispositivo del
/// servicio. `true` si se restauró algo. Un archivo que no descifra se borra:
/// el intento sigue con un perfil limpio, nunca falla por esto.
fn seed_device_profile(archive: &std::path::Path, dest: &std::path::Path, key: &[u8; 32]) -> bool {
    if !archive.is_file() {
        return false;
    }
    match super::account_profiles::restore_profile_dir_from_file(archive, dest, key) {
        Ok(files) => files > 0,
        Err(e) => {
            tracing::warn!(
                "Device profile {} is unreadable and is discarded: {}",
                archive.display(),
                e
            );
            let _ = std::fs::remove_file(archive);
            false
        }
    }
}

/// Fin de un intento con perfil de dispositivo: el que no completó lo conserva
/// cifrado; el que completó lo descarta (la sesión ya vive en el perfil de la
/// cuenta). Best-effort: un fallo se registra y no cambia el desenlace.
fn settle_device_profile(record: &AttemptRecord, outcome: AttemptOutcome) {
    let Some(archive) = &record.device_archive else {
        return;
    };
    if matches!(outcome, AttemptOutcome::Completed) {
        match std::fs::remove_file(archive) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::warn!(
                "Failed to remove device profile {}: {}",
                archive.display(),
                e
            ),
        }
        return;
    }
    if !record.profile_dir.is_dir() {
        return;
    }
    let stored = crate::crypto::key().and_then(|key| {
        super::account_profiles::archive_profile_dir_to_file(&record.profile_dir, archive, key)
    });
    if let Err(e) = stored {
        tracing::warn!("Failed to keep the device profile: {}", e);
    }
}

/// Borra el perfil provisional de un intento. Best-effort: un fallo de borrado
/// se registra (nunca silencioso), pero no deshace el final del intento.
fn cleanup_profile_dir(dir: &std::path::Path) {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(
            "Failed to remove temporary login profile directory {}: {}",
            dir.display(),
            e
        ),
    }
}

/// Versión asíncrona de [`cleanup_profile_dir`] que descarga el borrado
/// recursivo del directorio temporal al pool bloqueante de Tokio.
async fn cleanup_profile_dir_blocking(dir: PathBuf) {
    if let Err(e) = tokio::task::spawn_blocking(move || cleanup_profile_dir(&dir)).await {
        tracing::warn!("Failed to join login profile cleanup task: {}", e);
    }
}

/// Borra la fila 'pending' del intento cuando el arranque falló ANTES de
/// abrir la ventana: no hay ventana ni evento que emitir, solo limpieza
/// (el perfil provisional ya se borró por su cuenta).
async fn discard_attempt_row(db: &sqlx::SqlitePool, profile_key: &str) {
    if let Err(e) = super::account_profiles::cancel_login_attempt(db, profile_key).await {
        tracing::warn!("Failed to discard login attempt {}: {}", profile_key, e);
    }
}

/// «Auto-import library» tras el login, en segundo plano: la importación no
/// retrasa ni puede deshacer la conexión. Sin app (tests) no se lanza.
fn spawn_auto_import(db: sqlx::SqlitePool, account_id: i64) {
    let Some(app) = super::get_global_app_handle() else {
        return;
    };
    tauri::async_runtime::spawn(async move {
        if let Err(e) = super::perform_auto_import_after_login(&db, account_id, Some(app)).await {
            tracing::warn!(account_id, "Auto-import after login failed: {}", e);
        }
    });
}

/// Cierra un intento: retira el registro (transición única), resuelve el
/// perfil provisional según el resultado y emite el evento. Devuelve `true`
/// solo si ESTA llamada hizo la transición.
///
/// El texto plano del perfil desaparece SIEMPRE (issue #86): al COMPLETAR se
/// cifra al archivo del perfil y se vincula a la cuenta en
/// `account_profiles`; al cancelar se borra junto con la fila del intento
/// (spec #83); al fallar se borra y el intento queda 'failed'.
async fn finalize_attempt(
    profile_key: &str,
    outcome: AttemptOutcome,
    saved: Option<&Value>,
    error: Option<&str>,
) -> bool {
    // `saved` es el `AuthResult.data` del camino de guardado: trae la cuenta
    // destino y si el login la reconectó o la añadió (ADR-0007, decisión 13).
    let account_id = saved
        .and_then(|d| d.get("account_id"))
        .and_then(Value::as_i64);
    let Some(record) = take_attempt(profile_key) else {
        // Otro camino ya finalizó (p. ej. cancel_account_login).
        return false;
    };

    // La fila del intento y el perfil cifrado son contabilidad del intento: un
    // fallo se registra y no deshace el resultado del login (la cuenta y el
    // artefacto ya están por el camino existente).
    match outcome {
        AttemptOutcome::Completed => {
            if let Some(account_id) = account_id {
                match super::account_profiles::archive_attempt_profile(
                    &record.db,
                    account_id,
                    record.service_id,
                    profile_key,
                    &record.profile_dir,
                    &record.archive_path,
                )
                .await
                {
                    Ok(_) => {}
                    Err(e) => {
                        // El login SÍ completó (cuenta creada y artefacto
                        // guardado): la pérdida es del perfil del webview, no
                        // de la sesión. Nunca queda texto plano: el temporal
                        // se borra abajo.
                        tracing::warn!(
                            "Failed to archive webview profile for attempt {}: {}",
                            profile_key,
                            e
                        );
                    }
                }
            } else {
                // Sin `account_id` no hay a quién vincular el perfil: se
                // descarta con el temporal (el camino de guardado devuelve
                // account_id en `result.data` en los seis servicios).
                tracing::warn!(
                    "Login attempt {} completed without an account_id; the provisional webview profile is discarded",
                    profile_key
                );
            }
            if let Err(e) =
                super::account_profiles::finish_login_attempt(&record.db, profile_key, "completed")
                    .await
            {
                tracing::warn!("Failed to record login attempt {}: {}", profile_key, e);
            }
            if let Some(account_id) = account_id {
                spawn_auto_import(record.db.clone(), account_id);
            }
        }
        AttemptOutcome::Cancelled => {
            // La cancelación borra el intento y su perfil (spec #83).
            if let Err(e) =
                super::account_profiles::cancel_login_attempt(&record.db, profile_key).await
            {
                tracing::warn!("Failed to record cancelled attempt {}: {}", profile_key, e);
            }
        }
        AttemptOutcome::Failed => {
            if let Err(e) =
                super::account_profiles::finish_login_attempt(&record.db, profile_key, "failed")
                    .await
            {
                tracing::warn!("Failed to record login attempt {}: {}", profile_key, e);
            }
        }
    }

    clear_title_echo(&record.window_label);
    if let Err(e) = tokio::task::spawn_blocking(move || {
        settle_device_profile(&record, outcome);
        cleanup_profile_dir(&record.profile_dir);
    })
    .await
    {
        tracing::warn!(
            "Failed to join profile cleanup task for attempt {}: {}",
            profile_key,
            e
        );
    }

    let mut payload = serde_json::json!({
        "profile_key": profile_key,
    });
    if let Some(id) = account_id {
        payload["account_id"] = Value::from(id);
    }
    if let Some(saved) = saved {
        for key in [
            "account_outcome",
            "matched_by",
            "identified",
            "display_name",
        ] {
            if let Some(value) = saved.get(key).filter(|v| !v.is_null()) {
                payload[key] = value.clone();
            }
        }
    }
    if let Some(err) = error {
        // Redactado por la misma regla que el resto del auth: el error puede
        // citar la salida del puente y no debe llevar tokens.
        payload["error"] = Value::String(crate::commands::auth::redact_auth_payload(err));
    }
    let (event, outcome_name) = match outcome {
        AttemptOutcome::Completed => ("account-login-completed", "completed"),
        AttemptOutcome::Cancelled => ("account-login-cancelled", "cancelled"),
        AttemptOutcome::Failed => ("account-login-failed", "failed"),
    };
    // #576: antes del evento, para que quien no llegó a escucharlo lo consulte.
    remember_outcome(profile_key, outcome_name, &payload);
    if let Some(app) = super::get_global_app_handle() {
        let _ = app.emit(event, &payload);
    }
    true
}

/// Lanza el runner de un intento. #660 (F13): si entra en pánico, el intento se
/// cierra como fallido; antes seguía registrado y ningún login podía empezar
/// hasta reiniciar la app.
fn spawn_attempt(
    app: tauri::AppHandle,
    window_label: String,
    profile_key: String,
    runner: impl std::future::Future<Output = ()> + Send + 'static,
) {
    tokio::spawn(async move {
        if let Some(message) = attempt_panic(runner).await {
            tracing::error!(%profile_key, "{message}");
            close_attempt_window(&app, &window_label);
            finalize_attempt(&profile_key, AttemptOutcome::Failed, None, Some(&message)).await;
        }
    });
}

/// Mensaje del pánico con el que terminó `runner`, o `None` si acabó bien.
async fn attempt_panic(runner: impl std::future::Future<Output = ()>) -> Option<String> {
    use futures::FutureExt;
    std::panic::AssertUnwindSafe(runner)
        .catch_unwind()
        .await
        .err()
        .map(|payload| {
            format!(
                "Sign-in stopped because of an internal error: {}",
                crate::worker::panic_message(payload.as_ref())
            )
        })
}

/// `true` mientras el intento siga registrado (nadie lo canceló ni finalizó).
fn attempt_is_registered(profile_key: &str) -> bool {
    ATTEMPTS.lock().is_ok_and(|a| a.contains_key(profile_key))
}

/// Cuenta que el intento debe reconectar, si se abrió desde su ficha.
pub(crate) fn reauth_target(profile_key: &str) -> Option<i64> {
    ATTEMPTS
        .lock()
        .ok()
        .and_then(|a| a.get(profile_key).and_then(|r| r.target_account_id))
}

/// Reserva el guardado del intento frente a `cancel_account_login`: `true` si
/// el intento sigue vivo y nadie lo canceló; a partir de aquí Cancel se rechaza.
/// La marca `cancelling` la pone `cancel_account_login` bajo el mismo candado:
/// o gana la cancelación o gana el guardado, nunca ambos (#661).
fn claim_commit(profile_key: &str) -> bool {
    let Ok(mut attempts) = ATTEMPTS.lock() else {
        return false;
    };
    match attempts.get_mut(profile_key) {
        Some(record) if !record.committing && !record.cancelling => {
            record.committing = true;
            true
        }
        _ => false,
    }
}

/// Reclama el guardado de un intento de Spotify antes del canje del token
/// (#661). `None` es el camino histórico sin intento en Cuentas: no hay nada
/// que reclamar. `false` = la cancelación ganó y el runner no debe guardar.
pub(crate) fn claim_spotify_commit(profile_key: Option<&str>) -> bool {
    match profile_key {
        Some(profile_key) => claim_commit(profile_key),
        None => true,
    }
}

/// Retira el registro del intento (transición atómica); `None` si ya no existe.
fn take_attempt(profile_key: &str) -> Option<AttemptRecord> {
    let mut attempts = ATTEMPTS.lock().ok()?;
    attempts.remove(profile_key)
}

#[derive(Clone, Copy)]
enum AttemptOutcome {
    Completed,
    Cancelled,
    Failed,
}

/// Fin clasificado de un runner PKCE de Spotify (#661).
#[derive(Debug, PartialEq, Eq)]
enum SpotifyAttemptEnd {
    Completed,
    Cancelled,
    Failed(Option<String>),
}

/// Clasifica el final del runner PKCE SOLO por su resultado (#661): que la
/// ventana ya esté cerrada no convierte un fallo real (canje del token, upsert
/// en BD, timeout) en una cancelación silenciosa.
fn classify_spotify_attempt(
    result: &Result<crate::commands::auth::AuthResult, crate::commands::auth::SpotifyPkceFailure>,
) -> SpotifyAttemptEnd {
    use crate::commands::auth::SpotifyPkceFailure;
    match result {
        Ok(result) if result.success => SpotifyAttemptEnd::Completed,
        Ok(result) => SpotifyAttemptEnd::Failed(result.error.clone()),
        Err(SpotifyPkceFailure::Cancelled) => SpotifyAttemptEnd::Cancelled,
        Err(SpotifyPkceFailure::Failed(message)) => {
            SpotifyAttemptEnd::Failed(Some(message.clone()))
        }
    }
}

/// `true` si la ventana del intento sigue abierta y visible. Una ventana
/// oculta cuenta como cerrada: el usuario ya no puede completar el login en
/// ella (#486).
pub(crate) fn window_is_open(app: &tauri::AppHandle, label: &str) -> bool {
    use tauri::Manager;
    app.get_webview_window(label)
        .is_some_and(|window| window.is_visible().unwrap_or(true))
}

/// Plazo máximo de una captura por webview. Vencido, la ventana se cierra y
/// el intento termina como cancelado: el registro de intentos nunca queda
/// ocupado para siempre (#486).
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// `true` mientras el intento puede seguir esperando: ventana abierta y plazo
/// sin vencer. Al vencer cierra la ventana.
/// Cookies de la ventana de un intento, sin arriesgar un pánico.
///
/// `cookies_for_url` de tauri-runtime-wry espera la respuesta del hilo
/// principal con `unwrap()`: si la ventana se destruye mientras tanto (el
/// usuario pulsa Cancel o la cierra), el canal se cierra y la tarea entra en
/// pánico con `RecvError`. Lo encontró el explorador e2e (`explore_random`,
/// semilla 1: Cancel en Accounts durante el login de Apple Music). Se vuelve a
/// buscar la ventana justo antes de leer y la llamada queda aislada: una
/// ventana que desaparece a mitad cuenta como «sin cookies todavía».
pub(crate) fn read_cookies(
    app: &tauri::AppHandle,
    label: &str,
    url: &tauri::Url,
) -> Option<Vec<tauri::webview::Cookie<'static>>> {
    let window = app.get_webview_window(label)?;
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        window.cookies_for_url(url.clone())
    }))
    .ok()?
    .ok()
}

fn attempt_alive(app: &tauri::AppHandle, label: &str, deadline: tokio::time::Instant) -> bool {
    if !window_is_open(app, label) {
        return false;
    }
    if tokio::time::Instant::now() >= deadline {
        tracing::warn!(
            window = label,
            "login capture timed out; closing the window"
        );
        close_attempt_window(app, label);
        return false;
    }
    true
}

/// Cierra la ventana de un intento y sus ventanas emergentes si siguen abiertas.
fn close_attempt_window(app: &tauri::AppHandle, label: &str) {
    use tauri::Manager;
    let popup_prefix = format!("{label}-popup-");
    for (candidate, window) in app.webview_windows() {
        if candidate == label || candidate.starts_with(&popup_prefix) {
            let _ = window.close();
        }
    }
}

// ==============================================
// BUCLES DE CAPTURA
// ==============================================

/// Eco del título: los ecos del artefacto, por etiqueta de ventana. Los escribe
/// el manejador de cambio de `document.title` y los lee el sondeo; el título
/// nativo de la ventana no interviene (#764).
static TITLE_ECHOES: LazyLock<Mutex<HashMap<String, Value>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Registra el eco si `document_title` lo es. Nunca devuelve un título nativo:
/// el título de la ventana no cambia con el artefacto.
fn note_document_title(label: &str, document_title: &str) {
    let Some(raw) = document_title.strip_prefix(ARTIFACT_TITLE_PREFIX) else {
        return;
    };
    let Ok(echo) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    if let Ok(mut echoes) = TITLE_ECHOES.lock() {
        echoes.insert(label.to_string(), echo);
    }
}

fn title_echo(label: &str) -> Option<Value> {
    TITLE_ECHOES.lock().ok()?.get(label).cloned()
}

fn clear_title_echo(label: &str) {
    if let Ok(mut echoes) = TITLE_ECHOES.lock() {
        echoes.remove(label);
    }
}

/// Manejador de cambio de título de las ventanas de login (#599, #764): sin
/// manejador Tauri no enseña el `document.title` a Rust y el sondeo no ve el
/// eco. Lo guarda en memoria y deja el título nativo como estaba.
fn on_login_title_changed<R: tauri::Runtime>(
    window: tauri::WebviewWindow<R>,
    document_title: String,
) {
    note_document_title(window.label(), &document_title);
}

/// Eco del título: ejecuta el script de sondeo y lee el resultado si apareció.
async fn poll_js_artifact(window: &tauri::WebviewWindow, poll_script: &str) -> Option<Value> {
    window.eval(poll_script).ok()?;
    tokio::time::sleep(EVAL_ECHO_INTERVAL).await;
    title_echo(window.label())
}

/// Captura de una cookie del jar nativo. `None` = la ventana se cerró antes de
/// capturar (cancelación por parte del usuario).
async fn capture_cookie(
    app: &tauri::AppHandle,
    window_label: &str,
    scope_url: tauri::Url,
    name: &str,
    min_len: usize,
    validate: impl Fn(&str) -> bool,
) -> Option<String> {
    let deadline = tokio::time::Instant::now() + CAPTURE_TIMEOUT;
    loop {
        if !attempt_alive(app, window_label, deadline) {
            return None;
        }
        if let Some(cookies) = read_cookies(app, window_label, &scope_url) {
            if let Some(cookie) = cookies.iter().find(|c| c.name() == name) {
                let value = cookie.value();
                if value.len() >= min_len && validate(value) {
                    return Some(value.to_string());
                }
            }
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// Captura por JavaScript (eco del título). `None` = ventana cerrada.
async fn capture_js(
    app: &tauri::AppHandle,
    window_label: &str,
    poll_script: &str,
    validate: impl Fn(&Value) -> bool,
) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + CAPTURE_TIMEOUT;
    loop {
        if !attempt_alive(app, window_label, deadline) {
            return None;
        }
        if let Some(window) = app.get_webview_window(window_label) {
            if let Some(value) = poll_js_artifact(&window, poll_script).await {
                if validate(&value) {
                    return Some(value);
                }
            }
        }
        tokio::time::sleep(EVAL_ECHO_INTERVAL).await;
    }
}

/// `true` mientras el intento siga registrado (nadie lo finalizó).
fn attempt_is_pending(profile_key: &str) -> bool {
    ATTEMPTS
        .lock()
        .map(|attempts| attempts.contains_key(profile_key))
        .unwrap_or(false)
}

/// Watcher de un intento sin ventana propia: termina cuando alguien lo
/// finaliza, en la práctica `cancel_account_login` desde Cuentas.
async fn wait_attempt_finished(profile_key: &str) {
    while attempt_is_pending(profile_key) {
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// Watcher para `tokio::select!`: vuelve cuando el intento deja de estar
/// registrado (cancelado desde Cuentas o finalizado por otro camino).
async fn wait_attempt_gone(profile_key: String) {
    while attempt_is_registered(&profile_key) {
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

// ==============================================
// FLUJOS POR DESCRIPTOR
// ==============================================

/// Clave obligatoria del artefacto JS por servicio.
fn artifact_key(service: &str) -> &'static str {
    match service {
        "qobuz" => "user_auth_token",
        "soundcloud" => "oauth_token",
        _ => "music_user_token",
    }
}

/// Ejecuta el intento completo para un descriptor cookie/JS: captura, cierre de
/// ventana, guardado por el camino existente y finalización.
async fn run_web_artifact_attempt(
    app: tauri::AppHandle,
    db: sqlx::SqlitePool,
    descriptor: &'static LoginDescriptor,
    profile_key: String,
    window_label: String,
) {
    let service = descriptor.service;

    let artifact = match &descriptor.artifact {
        ArtifactSpec::Cookie {
            name,
            scope_url,
            min_len,
            ..
        } => {
            let Ok(scope) = tauri::Url::parse(scope_url) else {
                finalize_attempt(
                    &profile_key,
                    AttemptOutcome::Failed,
                    None,
                    Some(&format!("invalid cookie scope URL: {}", scope_url)),
                )
                .await;
                return;
            };
            capture_cookie(&app, &window_label, scope, name, *min_len, |v| {
                valid_artifact_value(service, v)
            })
            .await
            .map(|value| {
                let mut artifact = serde_json::Map::new();
                artifact.insert((*name).to_string(), Value::String(value));
                Value::Object(artifact)
            })
        }
        ArtifactSpec::JavaScript { poll_script, .. } => {
            capture_js(&app, &window_label, poll_script, |value| {
                value
                    .get(artifact_key(service))
                    .and_then(Value::as_str)
                    .is_some_and(|v| valid_artifact_value(service, v))
            })
            .await
        }
        ArtifactSpec::CookieWithJavaScript {
            cookie_name,
            scope_url,
            min_len,
            poll_script,
            ..
        } => {
            capture_cookie_with_js(
                &app,
                &window_label,
                scope_url,
                cookie_name,
                *min_len,
                poll_script,
            )
            .await
        }
        ArtifactSpec::TidalPkce | ArtifactSpec::PkceOAuth => {
            // Manejados por run_account_login; este brazo no se alcanza.
            return;
        }
    };

    // La ventana cumplió su propósito en cuanto el artefacto se capturó.
    close_attempt_window(&app, &window_label);

    let Some(artifact) = artifact else {
        // El usuario cerró la ventana: cancelación limpia, sin cuenta ni perfil
        // a medias.
        finalize_attempt(&profile_key, AttemptOutcome::Cancelled, None, None).await;
        return;
    };

    let payload = match artifact_payload(service, &artifact) {
        Ok(payload) => payload,
        Err(e) => {
            finalize_attempt(&profile_key, AttemptOutcome::Failed, None, Some(e.as_str())).await;
            return;
        }
    };

    if !claim_commit(&profile_key) {
        // «Cancel» ganó: no se guarda nada.
        return;
    }
    let target = reauth_target(&profile_key);
    match crate::commands::auth::save_auth_result_for(service, payload, &db, target).await {
        Ok(result) => {
            if result.success {
                finalize_attempt(
                    &profile_key,
                    AttemptOutcome::Completed,
                    result.data.as_ref(),
                    None,
                )
                .await;
            } else {
                finalize_attempt(
                    &profile_key,
                    AttemptOutcome::Failed,
                    None,
                    result.error.as_deref(),
                )
                .await;
            }
        }
        Err(e) => {
            finalize_attempt(&profile_key, AttemptOutcome::Failed, None, Some(e.as_str())).await;
        }
    }
}

/// Artefacto de Apple Music: el valor de la cookie `media-user-token` viaja con
/// el nombre que lee [`artifact_payload`].
fn apple_artifact(cookie_value: &str, developer_token: Option<&str>) -> Value {
    let mut artifact = serde_json::json!({ (artifact_key("apple_music")): cookie_value });
    if let Some(dev) = developer_token {
        artifact["developer_token"] = Value::String(dev.to_string());
    }
    artifact
}

/// Apple Music: cookie `media-user-token` requerida del jar nativo más el
/// developer token opcional capturado por JS. `None` = ventana cerrada.
async fn capture_cookie_with_js(
    app: &tauri::AppHandle,
    window_label: &str,
    scope_url: &str,
    cookie_name: &str,
    min_len: usize,
    poll_script: &str,
) -> Option<Value> {
    let Ok(scope) = tauri::Url::parse(scope_url) else {
        return None;
    };
    let mut developer_token: Option<String> = None;
    let deadline = tokio::time::Instant::now() + CAPTURE_TIMEOUT;
    loop {
        if !attempt_alive(app, window_label, deadline) {
            return None;
        }
        if let Some(window) = app.get_webview_window(window_label) {
            // El developer token es opcional: mejor esfuerzo en cada vuelta.
            if developer_token.is_none() {
                if let Some(value) = poll_js_artifact(&window, poll_script).await {
                    developer_token = value
                        .get("developer_token")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                }
            }
            // `poll_js_artifact` espera: la ventana puede haberse cerrado entre medias.
            if let Some(cookies) = read_cookies(app, window_label, &scope) {
                if let Some(cookie) = cookies.iter().find(|c| c.name() == cookie_name) {
                    let value = cookie.value();
                    if value.len() >= min_len && valid_artifact_value("apple_music", value) {
                        return Some(apple_artifact(value, developer_token.as_deref()));
                    }
                }
            }
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/// El login PKCE de Tidal se abre por defecto en el navegador del sistema
/// (#800): la ventana propia se congelaba. `SYNCIFY_TIDAL_WINDOW_LOGIN=1` es la
/// vía de escape que la devuelve (solo diagnóstico).
fn tidal_window_login_enabled(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "1")
}

fn tidal_window_login_requested() -> bool {
    tidal_window_login_enabled(std::env::var("SYNCIFY_TIDAL_WINDOW_LOGIN").ok().as_deref())
}

/// `SYNCIFY_TIDAL_DEVICE_LOGIN=1` devuelve Tidal al device code del puente.
fn tidal_device_login_requested() -> bool {
    std::env::var("SYNCIFY_TIDAL_DEVICE_LOGIN").is_ok_and(|v| v.trim() == "1")
}

/// Tiempo máximo de un intento PKCE de Tidal, como el del device code.
const TIDAL_PKCE_TIMEOUT: Duration = Duration::from_secs(300);

/// Cuánto espera la ventana propia de Tidal a capturar el redirect antes de
/// ofrecer el navegador del sistema (#765, decisión del dueño 2026-12-11). La
/// ventana sigue viva: es una oferta, no un cambio forzado.
pub const TIDAL_FALLBACK_AFTER: Duration = Duration::from_secs(60);

/// Evento con el que el backend ofrece el respaldo del navegador del sistema.
const TIDAL_FALLBACK_EVENT: &str = "account-login-fallback";

/// Decisión de navegación de la ventana de Tidal: el redirect del cliente
/// Android se CORTA (no se carga) y su resultado viaja por `redirects`; todo lo
/// demás navega con normalidad.
fn tidal_navigation_allowed(
    url: &tauri::Url,
    redirects: &tokio::sync::mpsc::UnboundedSender<crate::services::tidal_pkce::RedirectOutcome>,
) -> bool {
    use crate::services::tidal_pkce::{authorization_code_from_redirect, RedirectOutcome};
    match authorization_code_from_redirect(url) {
        RedirectOutcome::Continue => true,
        outcome => {
            let _ = redirects.send(outcome);
            false
        }
    }
}

/// Cómo terminó la espera del redirect de Tidal.
#[derive(Debug, PartialEq, Eq)]
enum TidalWaitEnd {
    /// Llegó un resultado (`None` = el canal se cerró sin resultado).
    Redirect(Option<crate::services::tidal_pkce::RedirectOutcome>),
    /// El intento dejó de estar registrado (cancelado desde Cuentas).
    AttemptGone,
    TimedOut,
}

/// Espera el redirect de Tidal sea cual sea su origen (ventana propia o
/// dirección pegada). Pasado `offer_after` sin resultado llama UNA vez a
/// `offer` y sigue esperando: el respaldo se ofrece, la ventana no se cierra.
async fn wait_for_tidal_redirect(
    redirects: &mut tokio::sync::mpsc::UnboundedReceiver<
        crate::services::tidal_pkce::RedirectOutcome,
    >,
    gone: impl std::future::Future<Output = ()>,
    deadline: tokio::time::Instant,
    offer_after: Duration,
    mut offer: impl FnMut(),
) -> TidalWaitEnd {
    let offer_at = tokio::time::Instant::now() + offer_after;
    let mut offered = false;
    tokio::pin!(gone);
    loop {
        tokio::select! {
            outcome = redirects.recv() => return TidalWaitEnd::Redirect(outcome),
            _ = &mut gone => return TidalWaitEnd::AttemptGone,
            _ = tokio::time::sleep_until(deadline) => return TidalWaitEnd::TimedOut,
            _ = tokio::time::sleep_until(offer_at), if !offered => {
                offered = true;
                offer();
            }
        }
    }
}

/// Marca el respaldo como ofrecido y lo anuncia a Cuentas.
fn emit_login_fallback(service: &str, profile_key: &str) {
    if let Ok(mut links) = TIDAL_PKCE_LINKS.lock() {
        if let Some(link) = links.get_mut(profile_key) {
            link.fallback_offered = true;
        }
    }
    if let Some(app) = super::get_global_app_handle() {
        let _ = app.emit(
            TIDAL_FALLBACK_EVENT,
            serde_json::json!({ "service": service, "profile_key": profile_key }),
        );
    }
}

/// Tidal por PKCE (#546, #800): la URL de autorización (`login.tidal.com/authorize`
/// con el desafío PKCE) se abre en el navegador del sistema y Cuentas ofrece
/// de inmediato el campo para pegar la dirección final del redirect del
/// cliente Android, que se canjea aquí. Ningún campo del formulario pasa por la
/// app: solo el código del redirect.
///
/// Con `SYNCIFY_TIDAL_WINDOW_LOGIN=1` (diagnóstico) la ventana propia abre la
/// URL, corta la navegación al redirect y entrega el código sola; si en
/// [`TIDAL_FALLBACK_AFTER`] no avanza, Cuentas ofrece el navegador del sistema.
/// Ambos caminos alimentan el mismo canal. Sin ventana (el valor por defecto o
/// un error al crearla) el navegador se abre ya y el respaldo se ofrece de
/// inmediato.
async fn run_tidal_pkce_attempt(
    app: tauri::AppHandle,
    db: sqlx::SqlitePool,
    profile_key: String,
    window_label: String,
    profile_dir: PathBuf,
) {
    use crate::services::tidal_pkce::{PkceAttempt, RedirectOutcome};

    let attempt = PkceAttempt::generate();
    let url = match attempt.authorize_url() {
        Ok(url) => url,
        Err(e) => {
            finalize_attempt(&profile_key, AttemptOutcome::Failed, None, Some(&e)).await;
            return;
        }
    };

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<RedirectOutcome>();
    if let Ok(mut links) = TIDAL_PKCE_LINKS.lock() {
        links.insert(
            profile_key.clone(),
            TidalPkceLink {
                authorize_url: url.to_string(),
                redirects: tx.clone(),
                fallback_offered: false,
            },
        );
    }
    let _link_guard = TidalPkceLinkGuard(profile_key.clone());

    let mut has_window = false;
    if tidal_window_login_requested() {
        let redirects = tx.clone();
        let mut builder = tauri::WebviewWindowBuilder::new(
            &app,
            &window_label,
            tauri::WebviewUrl::External(url.clone()),
        )
        .title("Connect Tidal")
        // El reto anti-bot de Tidal (deslizador) queda bajo los 700 px: con una
        // ventana fija de 500×700 parecía congelada. Más alta y redimensionable.
        .inner_size(520.0, 980.0)
        .resizable(true)
        .closable(true)
        .data_directory(profile_dir.clone())
        .on_navigation(move |nav| tidal_navigation_allowed(nav, &redirects));
        if let Some(user_agent) = engine_user_agent() {
            builder = builder.user_agent(user_agent);
        }
        match builder.build() {
            Ok(window) => {
                present_login_window(&window);
                has_window = true;
            }
            Err(e) => {
                tracing::warn!("Could not create the Tidal login window: {e}");
            }
        }
    }
    if !has_window {
        open_tidal_link_in_browser(&url);
    }
    emit_login_started("tidal", &profile_key);
    let deadline = tokio::time::Instant::now() + TIDAL_PKCE_TIMEOUT;

    // Cerrar la ventana NO cancela: el usuario puede terminar en otro navegador
    // y pegar la dirección. El intento termina con «Cancel» en Cuentas o al
    // vencer el plazo.
    let offer_after = if has_window {
        TIDAL_FALLBACK_AFTER
    } else {
        Duration::ZERO
    };
    let end = wait_for_tidal_redirect(
        &mut rx,
        wait_attempt_gone(profile_key.clone()),
        deadline,
        offer_after,
        || emit_login_fallback("tidal", &profile_key),
    )
    .await;
    if has_window {
        close_attempt_window(&app, &window_label);
    }
    match end {
        TidalWaitEnd::Redirect(outcome) => {
            finish_tidal_pkce_attempt(&db, &profile_key, &attempt, outcome, deadline).await;
        }
        TidalWaitEnd::AttemptGone => {}
        TidalWaitEnd::TimedOut => {
            finalize_attempt(
                &profile_key,
                AttemptOutcome::Failed,
                None,
                Some("Tidal login timed out"),
            )
            .await;
        }
    }
}

/// Abre el enlace de autorización en el navegador del sistema. Sin navegador el
/// intento sigue vivo: Cuentas muestra el enlace para copiarlo a mano.
fn open_tidal_link_in_browser(url: &tauri::Url) {
    if let Err(error) = opener::open_browser(url.as_str()) {
        tracing::warn!("Could not open the system browser for the Tidal login: {error}");
    }
}

/// Abre en el navegador del sistema el login de Tidal en curso (el respaldo que
/// Cuentas ofrece pasado [`TIDAL_FALLBACK_AFTER`]). El enlace es el del propio
/// intento, así que el redirect que llegue por ahí lo recibe el mismo canal.
#[tauri::command]
pub fn open_tidal_login_in_browser(profile_key: String) -> Result<(), String> {
    open_tidal_login_with(&profile_key, |url| {
        opener::open_browser(url.as_str())
            .map_err(|e| format!("Could not open the system browser: {e}"))
    })
}

fn open_tidal_login_with(
    profile_key: &str,
    open: impl FnOnce(&tauri::Url) -> Result<(), String>,
) -> Result<(), String> {
    let link = get_tidal_login_link(profile_key.to_string())?;
    let url = tauri::Url::parse(&link).map_err(|e| format!("Invalid Tidal login link: {e}"))?;
    if !is_tidal_browser_url(&url) {
        return Err("The Tidal login link is not an https tidal.com address".into());
    }
    open(&url)
}

/// Parte común de las dos vías del login PKCE: canjear el código recibido
/// (ventana propia o dirección pegada) y guardar, o terminar el intento.
async fn finish_tidal_pkce_attempt(
    db: &sqlx::SqlitePool,
    profile_key: &str,
    attempt: &crate::services::tidal_pkce::PkceAttempt,
    outcome: Option<crate::services::tidal_pkce::RedirectOutcome>,
    deadline: tokio::time::Instant,
) {
    use crate::services::tidal_pkce::{exchange_code, RedirectOutcome, API_BASE, AUTH_BASE};
    let code = match outcome {
        Some(RedirectOutcome::Code(code)) => code,
        Some(RedirectOutcome::Denied(reason)) => {
            let message = format!("Tidal authorization denied: {reason}");
            finalize_attempt(profile_key, AttemptOutcome::Failed, None, Some(&message)).await;
            return;
        }
        Some(RedirectOutcome::Continue) | None => {
            finalize_attempt(profile_key, AttemptOutcome::Cancelled, None, None).await;
            return;
        }
    };

    let client = reqwest::Client::new();
    // El plazo del intento sigue corriendo durante el canje y `/sessions`.
    let exchanged = tokio::time::timeout_at(
        deadline,
        exchange_code(&client, attempt, &code, AUTH_BASE, API_BASE),
    )
    .await
    .unwrap_or_else(|_| Err("Tidal login timed out while exchanging the code".into()));
    let payload = match exchanged {
        Ok(payload) => payload,
        Err(e) => {
            finalize_attempt(profile_key, AttemptOutcome::Failed, None, Some(&e)).await;
            return;
        }
    };
    if !claim_commit(profile_key) {
        // «Cancel» ganó durante el canje: el resultado se descarta sin guardar.
        return;
    }
    let target = reauth_target(profile_key);
    match crate::commands::auth::save_auth_result_for("tidal", payload, db, target).await {
        Ok(saved) if saved.success => {
            finalize_attempt(
                profile_key,
                AttemptOutcome::Completed,
                saved.data.as_ref(),
                None,
            )
            .await;
        }
        Ok(saved) => {
            finalize_attempt(
                profile_key,
                AttemptOutcome::Failed,
                None,
                saved.error.as_deref(),
            )
            .await;
        }
        Err(e) => {
            finalize_attempt(profile_key, AttemptOutcome::Failed, None, Some(e.as_str())).await;
        }
    }
}

/// #672 B3: el navegador del sistema solo abre la verificación de Tidal; la
/// URL llega de un subproceso y `opener` abriría cualquier esquema.
fn is_tidal_browser_url(url: &tauri::Url) -> bool {
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| host == "tidal.com" || host.ends_with(".tidal.com"))
}

/// Tidal: el puente inicia el device code (`login_start`), la URL de
/// verificación completa se abre en el NAVEGADOR DEL SISTEMA y el puente sondea
/// los tokens (`login_poll`). El artefacto son los tokens del puente.
///
/// La página de verificación de Tidal se congela dentro de WebKitGTK con
/// cualquier ruta de pintado (prueba del 2026-12-01; enmienda de ADR-0007), y
/// en el navegador del sistema funciona. Sin ventana propia, el intento se
/// cancela desde Cuentas (`cancel_account_login`) o vence con el sondeo.
async fn run_tidal_device_code_attempt(
    app: tauri::AppHandle,
    db: sqlx::SqlitePool,
    profile_key: String,
    window_label: String,
) {
    // 1. El puente pide el device code. Sin navegador: solo HTTP.
    let started = match run_auth_bridge_subprocess("tidal", "login_start", None).await {
        Ok(result) if result.success => result,
        Ok(result) => {
            close_attempt_window(&app, &window_label);
            finalize_attempt(
                &profile_key,
                AttemptOutcome::Failed,
                None,
                result.error.as_deref(),
            )
            .await;
            return;
        }
        Err(e) => {
            close_attempt_window(&app, &window_label);
            finalize_attempt(&profile_key, AttemptOutcome::Failed, None, Some(e.as_str())).await;
            return;
        }
    };

    let Some(start_data) = started.data else {
        close_attempt_window(&app, &window_label);
        finalize_attempt(
            &profile_key,
            AttemptOutcome::Failed,
            None,
            Some("Tidal device code flow returned no data"),
        )
        .await;
        return;
    };

    let verification_url = start_data
        .get("verification_url")
        .and_then(Value::as_str)
        .unwrap_or("https://link.tidal.com/");
    let device_code = start_data
        .get("device_code")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    // 2. La URL de verificación completa (lleva el código) en el navegador
    //    del sistema.
    let Ok(url) = tauri::Url::parse(verification_url) else {
        close_attempt_window(&app, &window_label);
        finalize_attempt(
            &profile_key,
            AttemptOutcome::Failed,
            None,
            Some(&format!(
                "invalid Tidal verification URL: {}",
                verification_url
            )),
        )
        .await;
        return;
    };
    if !is_tidal_browser_url(&url) {
        close_attempt_window(&app, &window_label);
        finalize_attempt(
            &profile_key,
            AttemptOutcome::Failed,
            None,
            Some("Tidal verification URL is not an https tidal.com address"),
        )
        .await;
        return;
    }
    if let Err(error) = opener::open_browser(url.as_str()) {
        let message = format!("Could not open the system browser for Tidal: {error}");
        finalize_attempt(&profile_key, AttemptOutcome::Failed, None, Some(&message)).await;
        return;
    }
    emit_login_started("tidal", &profile_key);

    // 3. Sondeo del puente en paralelo con la cancelación desde Cuentas:
    //    cancelar aborta el puente (kill_on_drop) y termina limpio.
    let poll_payload = serde_json::json!({ "device_code": device_code }).to_string();
    tokio::select! {
        bridge = run_auth_bridge_subprocess("tidal", "login_poll", Some(&poll_payload)) => {
            close_attempt_window(&app, &window_label);
            match bridge {
                Ok(result) if result.success => {
                    let payload = result.data.clone().unwrap_or(Value::Null);
                    if !claim_commit(&profile_key) {
                        return;
                    }
                    let target = reauth_target(&profile_key);
                    match crate::commands::auth::save_auth_result_for("tidal", payload, &db, target).await {
                        Ok(saved) if saved.success => {
                            finalize_attempt(&profile_key, AttemptOutcome::Completed, saved.data.as_ref(), None).await;
                        }
                        Ok(saved) => {
                            finalize_attempt(
                                &profile_key,
                                AttemptOutcome::Failed,
                                None,
                                saved.error.as_deref(),
                            ).await;
                        }
                        Err(e) => {
                            finalize_attempt(&profile_key, AttemptOutcome::Failed, None, Some(e.as_str())).await;
                        }
                    }
                }
                Ok(result) => {
                    finalize_attempt(
                        &profile_key,
                        AttemptOutcome::Failed,
                        None,
                        result.error.as_deref(),
                    ).await;
                }
                Err(e) => {
                    finalize_attempt(&profile_key, AttemptOutcome::Failed, None, Some(e.as_str())).await;
                }
            }
        }
        _ = wait_attempt_finished(&profile_key) => {
            // `cancel_account_login` ya finalizó el intento: el futuro del
            // puente se cancela aquí y no hay nada más que registrar.
        }
    }
}

/// Spotify: el runner PKCE existente, con la ventana y el perfil del intento.
async fn run_spotify_attempt(
    app: tauri::AppHandle,
    db: sqlx::SqlitePool,
    profile_key: String,
    window_label: String,
    profile_dir: PathBuf,
) {
    let spec = crate::commands::auth::SpotifyAuthWindowSpec {
        label: window_label,
        title: "Connect Spotify",
        data_directory: Some(profile_dir),
        profile_key: Some(profile_key.clone()),
    };
    emit_login_started("spotify", &profile_key);

    let result = crate::commands::auth::run_spotify_pkce_login(app, db, spec).await;
    let saved = result
        .as_ref()
        .ok()
        .filter(|r| r.success)
        .and_then(|r| r.data.clone());
    match classify_spotify_attempt(&result) {
        SpotifyAttemptEnd::Completed => {
            finalize_attempt(
                &profile_key,
                AttemptOutcome::Completed,
                saved.as_ref(),
                None,
            )
            .await;
        }
        SpotifyAttemptEnd::Cancelled => {
            finalize_attempt(&profile_key, AttemptOutcome::Cancelled, None, None).await;
        }
        SpotifyAttemptEnd::Failed(error) => {
            finalize_attempt(&profile_key, AttemptOutcome::Failed, None, error.as_deref()).await;
        }
    }
}

// ==============================================
// VENTANA DE LOGIN
// ==============================================

/// Tamaño inicial de las ventanas de login: las webs de Qobuz, Deezer o Apple
/// sirven su versión de escritorio por encima de ~800 px de ancho (#486), y el
/// reproductor de Qobuz (`play.qobuz.com`) se niega a funcionar por debajo de
/// 1024 px («Qobuz needs a screen size at least 1024 pixels wide»): con 960 px
/// el login de Qobuz no tenía formulario. Lo midió el escenario e2e
/// `live_login_pages`.
pub(crate) const LOGIN_WINDOW_WIDTH: f64 = 1120.0;
pub(crate) const LOGIN_WINDOW_HEIGHT: f64 = 820.0;

/// Trae al frente la ventana de login recién creada (#600): algunos gestores de
/// ventanas la abren detrás de la app y el usuario cree que el botón falló.
pub(crate) fn present_login_window(window: &tauri::WebviewWindow) {
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

/// `true` si `url` es https y cuelga de alguno de `hosts` (el propio dominio o
/// un subdominio).
fn popup_allowed(hosts: &[&str], url: &tauri::Url) -> bool {
    url.scheme() == "https"
        && url.host_str().is_some_and(|host| {
            hosts
                .iter()
                .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
        })
}

static POPUP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Abre la ventana de webview del intento con su perfil provisional.
fn build_login_window(
    app: &tauri::AppHandle,
    label: &str,
    title: &str,
    url: &tauri::Url,
    data_directory: &std::path::Path,
    init_script: Option<&str>,
    traits: &WebviewTraits,
) -> Result<tauri::WebviewWindow, String> {
    let mut builder =
        tauri::WebviewWindowBuilder::new(app, label, tauri::WebviewUrl::External(url.clone()))
            .title(title)
            .inner_size(LOGIN_WINDOW_WIDTH, LOGIN_WINDOW_HEIGHT)
            .min_inner_size(420.0, 560.0)
            .resizable(true)
            .closable(true)
            .data_directory(data_directory.to_path_buf())
            // El eco del artefacto viaja por `document.title`; sin este
            // manejador Rust nunca se entera del cambio (#599). El título
            // nativo no se toca: el artefacto no puede verse en la barra de
            // tareas (#764).
            .on_document_title_changed(on_login_title_changed);
    if let Some(script) = init_script {
        builder = builder.initialization_script(script);
    }
    if traits.engine_user_agent {
        if let Some(user_agent) = engine_user_agent() {
            builder = builder.user_agent(user_agent);
        }
    }
    if !traits.popup_hosts.is_empty() {
        let hosts = traits.popup_hosts;
        let app = app.clone();
        let owner = label.to_string();
        let popup_title = title.to_string();
        builder = builder.on_new_window(move |url, features| {
            if !popup_allowed(hosts, &url) {
                return tauri::webview::NewWindowResponse::Deny;
            }
            let seq = POPUP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let popup = tauri::WebviewWindowBuilder::new(
                &app,
                format!("{owner}-popup-{seq}"),
                // La emergente nace en blanco: el motor la navega a `url` (o
                // le envía el formulario) y conserva `window.opener`.
                tauri::WebviewUrl::External("about:blank".parse().expect("about:blank es una URL")),
            )
            .window_features(features)
            .title(popup_title.as_str())
            .build();
            match popup {
                Ok(window) => tauri::webview::NewWindowResponse::Create { window },
                Err(e) => {
                    tracing::warn!("Could not open the provider's popup window: {}", e);
                    tauri::webview::NewWindowResponse::Deny
                }
            }
        });
    }
    let window = builder
        .build()
        .map_err(|e| format!("Failed to create login window: {}", e))?;
    present_login_window(&window);
    Ok(window)
}

fn emit_login_started(service: &str, profile_key: &str) {
    if let Some(app) = super::get_global_app_handle() {
        let _ = app.emit(
            "account-login-started",
            serde_json::json!({ "service": service, "profile_key": profile_key }),
        );
    }
}

// ==============================================
// COMANDOS IPC
// ==============================================

/// Inicia el login dentro de la app para un servicio: abre la ventana de
/// webview con un `profile_key` por intento y lanza la captura del artefacto.
/// Devuelve enseguida; el resultado llega por los eventos
/// `account-login-completed` / `account-login-failed` /
/// `account-login-cancelled`.
///
/// El artefacto capturado entra al camino existente de guardado
/// (`commands::auth::save_auth_result`): cifrado, upsert por identidad y
/// re-encola de descargas idénticos a los del puente.
#[tauri::command]
pub async fn start_account_login(
    service: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
) -> Result<Value, String> {
    begin_login_for_service(&service, app, state, None).await
}

/// Reautentica UNA cuenta concreta desde su ficha (87b, #449).
///
/// Es el mismo webview del login (ADR-0007, decisión 4), pero resolviendo el
/// servicio desde la fila de la cuenta: la vista no tiene que adivinar qué
/// servicio corresponde y la acción queda acotada a esa cuenta. Al completar,
/// las credenciales van a ESA fila, o a ninguna si el login es de otra
/// persona; las hermanas conservan su pausa y su biblioteca.
#[tauri::command]
pub async fn reauthenticate_account(
    account_id: i64,
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
) -> Result<Value, String> {
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT s.name FROM accounts a JOIN services s ON s.id = a.service_id WHERE a.id = ?",
    )
    .bind(account_id)
    .fetch_optional(&state.db)
    .await
    .map_err(|e| format!("Failed to resolve account {account_id}: {e}"))?;
    let (service,) = row.ok_or_else(|| format!("Account {account_id} not found"))?;

    let mut started = begin_login_for_service(&service, app, state, Some(account_id)).await?;
    if let Some(object) = started.as_object_mut() {
        object.insert(
            "account_id".to_string(),
            serde_json::Value::from(account_id),
        );
    }
    Ok(started)
}

/// Body shared by both login entry points: opens the attempt for `service`.
async fn begin_login_for_service(
    service: &str,
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    target_account_id: Option<i64>,
) -> Result<Value, String> {
    let Some(descriptor) = login_descriptor(service) else {
        return Err(format!(
            "No login descriptor for service '{}': in-app login is only available for the six integrated services",
            service
        ));
    };
    let service_static = descriptor.service;
    let service_id = super::account_profiles::resolve_service_id(&state.db, service_static).await?;
    let device_archive = if descriptor.webview.device_profile {
        Some(device_profile_path(&app, service_static)?)
    } else {
        None
    };
    let (profile_key, profile_dir, window_label) = begin_attempt(
        &app,
        &state.db,
        service_id,
        device_archive.clone(),
        target_account_id,
    )
    .await?;
    if let Some(archive) = &device_archive {
        // #763: el reintento de un intento que no completó vuelve con las
        // cookies del dispositivo, no como un equipo nuevo.
        match crate::crypto::key() {
            Ok(key) => {
                let archive = archive.clone();
                let dest = profile_dir.clone();
                if let Err(e) =
                    tokio::task::spawn_blocking(move || seed_device_profile(&archive, &dest, key))
                        .await
                {
                    tracing::warn!("Failed to join device profile restore task: {}", e);
                }
            }
            Err(e) => tracing::warn!("Device profile not restored: {}", e),
        }
    }
    let db = state.db.clone();

    match &descriptor.artifact {
        ArtifactSpec::PkceOAuth => {
            // El runner PKCE abre su propia ventana con el perfil del intento.
            spawn_attempt(
                app.clone(),
                window_label.clone(),
                profile_key.clone(),
                run_spotify_attempt(app, db, profile_key.clone(), window_label, profile_dir),
            );
        }
        ArtifactSpec::TidalPkce if tidal_device_login_requested() => {
            // Vía de escape: el puente pide el device code ANTES de abrir la
            // ventana; si falla, el intento termina limpio sin ventana. Sin
            // webview: el perfil provisional no se usa y se borra al finalizar
            // el intento como el de cualquier otro.
            spawn_attempt(
                app.clone(),
                window_label.clone(),
                profile_key.clone(),
                run_tidal_device_code_attempt(app, db, profile_key.clone(), window_label),
            );
        }
        ArtifactSpec::TidalPkce => {
            spawn_attempt(
                app.clone(),
                window_label.clone(),
                profile_key.clone(),
                run_tidal_pkce_attempt(app, db, profile_key.clone(), window_label, profile_dir),
            );
        }
        ArtifactSpec::Cookie { .. }
        | ArtifactSpec::JavaScript { .. }
        | ArtifactSpec::CookieWithJavaScript { .. } => {
            let Ok(url) = tauri::Url::parse(descriptor.entry_url) else {
                let message = format!("Invalid login entry URL for {}", service);
                cleanup_profile_dir_blocking(profile_dir.clone()).await;
                take_attempt(&profile_key);
                discard_attempt_row(&db, &profile_key).await;
                return Err(message);
            };
            let init_script = match &descriptor.artifact {
                ArtifactSpec::JavaScript { init_script, .. } => *init_script,
                ArtifactSpec::CookieWithJavaScript { init_script, .. } => Some(*init_script),
                _ => None,
            };
            if let Err(e) = build_login_window(
                &app,
                &window_label,
                descriptor.window_title,
                &url,
                &profile_dir,
                init_script,
                &descriptor.webview,
            ) {
                cleanup_profile_dir_blocking(profile_dir.clone()).await;
                take_attempt(&profile_key);
                discard_attempt_row(&db, &profile_key).await;
                return Err(e);
            }
            emit_login_started(service_static, &profile_key);

            spawn_attempt(
                app.clone(),
                window_label.clone(),
                profile_key.clone(),
                run_web_artifact_attempt(app, db, descriptor, profile_key.clone(), window_label),
            );
        }
    }

    Ok(serde_json::json!({
        "service": service_static,
        "profile_key": profile_key,
    }))
}

/// `true` mientras el intento siga vivo en el registro (nadie lo finalizó).
///
/// La vista lo consulta en cuanto instala sus oyentes de desenlace: un intento
/// puede terminar y emitir su evento ANTES de que esos oyentes estén puestos, y
/// el evento no se repite. Saber que ya no existe es lo que retira «Cancel» de
/// la pantalla en vez de dejarlo sobre un intento terminado (#565).
#[tauri::command]
pub fn account_login_active(profile_key: String) -> bool {
    attempt_is_registered(&profile_key)
}

/// Desenlace terminal de un intento ya cerrado (#576), o `None` si sigue vivo,
/// nunca existió o salió de la ventana de [`FINISHED_ATTEMPTS_KEPT`]. La vista
/// lo pide cuando `account_login_active` dice que el intento ya no está: así un
/// fallo de arranque emitido antes de que escuchara no se pierde con su evento.
#[tauri::command]
pub fn account_login_outcome(profile_key: String) -> Option<Value> {
    FINISHED_ATTEMPTS.lock().ok().and_then(|finished| {
        finished
            .iter()
            .find(|(key, _)| *key == profile_key)
            .map(|(_, outcome)| outcome.clone())
    })
}

/// Cancela un intento de login: cierra la ventana, borra el perfil provisional
/// y emite `account-login-cancelled`. Sin cuenta ni perfil a medias.
#[tauri::command]
pub async fn cancel_account_login(profile_key: String) -> Result<Value, String> {
    let record = {
        let mut attempts = ATTEMPTS
            .lock()
            .map_err(|e| format!("Login attempt registry poisoned: {}", e))?;
        match attempts.get_mut(&profile_key) {
            None => None,
            Some(record) if record.committing => {
                return Err(
                    "The login is already being saved; it can no longer be cancelled".into(),
                );
            }
            Some(record) => {
                // Reclamo atómico frente a `claim_commit`: el runner que llegue
                // ahora no puede guardar a espaldas de esta cancelación (#661).
                record.cancelling = true;
                Some(record.window_label.clone())
            }
        }
    };

    let Some(window_label) = record else {
        // #565: «Cancel» puede llegar sobre un intento que ya terminó (su
        // evento se emitió antes de que la vista lo escuchara, o el usuario
        // pulsó tarde). No queda cuenta ni perfil a medias y no hay nada que
        // deshacer: la vista solo necesita saber que ya no está vivo.
        return Ok(serde_json::json!({
            "cancelled": false,
            "profile_key": profile_key,
        }));
    };

    if let Some(app) = super::get_global_app_handle() {
        close_attempt_window(app, &window_label);
    }
    // La transición atómica garantiza un solo evento: si el bucle de captura
    // ya finalizó el intento al ver la ventana cerrada, esto no duplica nada.
    finalize_attempt(&profile_key, AttemptOutcome::Cancelled, None, None).await;

    Ok(serde_json::json!({ "cancelled": true, "profile_key": profile_key }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #672 B3: la URL de verificación viene del puente; solo https de Tidal.
    #[test]
    fn el_navegador_solo_abre_verificaciones_https_de_tidal() {
        let parse = |raw: &str| tauri::Url::parse(raw).expect("url");
        for ok in ["https://link.tidal.com/ABCDE", "https://tidal.com/login"] {
            assert!(is_tidal_browser_url(&parse(ok)), "{ok}");
        }
        for bad in [
            "http://link.tidal.com/ABCDE",
            "file:///etc/passwd",
            "https://tidal.com.evil.example/x",
            "https://eviltidal.com/x",
            "smb://link.tidal.com/x",
        ] {
            assert!(!is_tidal_browser_url(&parse(bad)), "{bad}");
        }
    }

    // ── Descriptores ────────────────────────────────────────────────────────

    #[test]
    fn descriptores_de_artefacto_contra_el_proveedor() {
        // Deezer: cookie ARL del jar nativo (la HttpOnly de la sonda #63).
        let deezer = &login_descriptor("deezer").unwrap().artifact;
        match deezer {
            ArtifactSpec::Cookie { name, min_len, .. } => {
                assert_eq!(*name, "arl");
                assert!(*min_len > 100);
            }
            _ => panic!("deezer debe capturar la cookie arl"),
        }
        // Apple Music: cookie media-user-token + developer token opcional.
        let apple = &login_descriptor("apple_music").unwrap().artifact;
        match apple {
            ArtifactSpec::CookieWithJavaScript { cookie_name, .. } => {
                assert_eq!(*cookie_name, "media-user-token");
            }
            _ => panic!("apple_music debe capturar cookie + js"),
        }
        // Qobuz y SoundCloud: clave por JavaScript.
        for service in ["qobuz", "soundcloud"] {
            let spec = &login_descriptor(service).unwrap().artifact;
            match spec {
                ArtifactSpec::JavaScript {
                    init_script,
                    poll_script,
                } => {
                    // Qobuz captura cabeceras de red; SoundCloud no instala nada
                    // en la página (#763): ver `soundcloud_...` más abajo.
                    assert_eq!(init_script.is_some(), service == "qobuz", "{service}");
                    assert!(poll_script.contains("SYNCIFY_ARTIFACT::"));
                }
                _ => panic!("{} debe capturar por JavaScript", service),
            }
        }
        // Tidal: PKCE con el cliente Android (#546); el device code da AAC.
        assert!(matches!(
            login_descriptor("tidal").unwrap().artifact,
            ArtifactSpec::TidalPkce
        ));
        // Spotify: PKCE dentro del webview.
        assert!(matches!(
            login_descriptor("spotify").unwrap().artifact,
            ArtifactSpec::PkceOAuth
        ));
    }

    // ── Criterio 5: sin contraseña ni correo ────────────────────────────────

    /// Los scripts de captura nunca leen formularios: ni `password`, ni campos
    /// de email, ni ningún sondeo de inputs.
    #[test]
    fn los_scripts_de_captura_no_leen_credenciales_del_formulario() {
        let scripts = [
            AUTH_HEADER_HOOK_INIT,
            QOBUZ_POLL_SCRIPT,
            SOUNDCLOUD_POLL_SCRIPT,
            APPLE_POLL_SCRIPT,
        ];
        for script in scripts {
            let lowered = script.to_ascii_lowercase();
            assert!(!lowered.contains("password"), "script lee password");
            assert!(
                !lowered.contains("input"),
                "el script no debe tocar campos del formulario"
            );
            assert!(
                !lowered.contains("queryselector"),
                "no sondeo el DOM del formulario"
            );
        }
    }

    // ── Artefacto falso -> payload del camino existente ────────────────────

    /// Ejecuta `QOBUZ_POLL_SCRIPT` con un `localStorage` y una captura falsos
    /// (node) y devuelve el título que publicaría (#612).
    fn qobuz_poll_title(local_storage: &[(&str, &str)], captured: Option<&str>) -> String {
        let storage: Vec<(String, String)> = local_storage
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let harness = format!(
            "const items = {items};\n\
             const window = {{ localStorage: {{ get length() {{ return items.length; }},\n\
               key: (i) => items[i][0], getItem: (k) => (items.find((p) => p[0] === k) || [])[1] }},\n\
               __syncifyCapture: {{ token: {captured} }} }};\n\
             const document = {{ title: '' }};\n\
             const localStorage = window.localStorage;\n\
             {script}\n\
             process.stdout.write(document.title);",
            items = serde_json::to_string(&storage).unwrap(),
            captured = serde_json::to_string(&captured).unwrap(),
            script = QOBUZ_POLL_SCRIPT,
        );
        let out = std::process::Command::new("node")
            .args(["-e", &harness])
            .output()
            .expect("node debe estar disponible para probar el script de sondeo");
        assert!(
            out.status.success(),
            "node falló: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    #[test]
    fn el_sondeo_de_qobuz_ignora_jwt_y_espera_al_token_real() {
        let jwt = format!("eyJ{}", "a".repeat(40));
        let array_like = format!("[\"{}\"]", "a".repeat(20));
        let real = "r".repeat(32);
        let user = format!("{{\"user\":{{\"user_auth_token\":\"{real}\"}}}}");

        // (localStorage, capturado, título publicado)
        let poll_cases: Vec<(Vec<(&str, &str)>, Option<&str>, String)> = vec![
            // Solo hay un JWT en `*_token` y otro capturado de una petición: no se publica nada.
            (
                vec![("consent_token", jwt.as_str())],
                Some(jwt.as_str()),
                String::new(),
            ),
            // Un valor con forma de array tampoco es un token: no se elige antes del real.
            (
                vec![("consent_token", array_like.as_str())],
                None,
                String::new(),
            ),
            // Un JWT capturado no tapa el token real que ya está en el reproductor.
            (
                vec![("consent_token", jwt.as_str()), ("user", user.as_str())],
                Some(jwt.as_str()),
                format!("SYNCIFY_ARTIFACT::{{\"user_auth_token\":\"{real}\"}}"),
            ),
        ];
        for (storage, captured, expected) in poll_cases {
            assert_eq!(qobuz_poll_title(&storage, captured), expected);
        }

        // #612: la captura no puede aceptar lo que `save_auth_result` rechaza. Un
        // JWT del reproductor cerraba la ventana y la cuenta fallaba sin token.
        let valid_token = "q".repeat(20);
        let artifact_cases = [
            (jwt.as_str(), false),
            ("browser_cookies", false),
            (valid_token.as_str(), true),
        ];
        for (value, expected) in artifact_cases {
            assert_eq!(valid_artifact_value("qobuz", value), expected, "{value}");
        }
        assert!(!crate::commands::auth::is_viable_qobuz_token_auth(&jwt));
    }

    #[test]
    fn artefacto_falso_soundcloud_normaliza_el_prefijo_oauth() {
        assert!(valid_artifact_value("soundcloud", &"s".repeat(30)));
        assert!(!valid_artifact_value("soundcloud", &"s".repeat(10)));
        let payload = artifact_payload(
            "soundcloud",
            &serde_json::json!({ "oauth_token": "c".repeat(30) }),
        )
        .unwrap();
        assert_eq!(payload["oauth_token"], format!("OAuth {}", "c".repeat(30)));
        assert_eq!(payload["access_token"], "c".repeat(30));
        // Ya prefijado no se duplica.
        let payload = artifact_payload(
            "soundcloud",
            &serde_json::json!({ "oauth_token": format!("OAuth {}", "c".repeat(30)) }),
        )
        .unwrap();
        assert_eq!(payload["oauth_token"], format!("OAuth {}", "c".repeat(30)));
    }

    /// La captura y la traducción deben usar el mismo nombre de clave: se
    /// prueba el camino entero, no un artefacto escrito a mano.
    #[test]
    fn el_artefacto_capturado_de_apple_music_llega_al_payload() {
        let cookie = "m".repeat(25);
        let payload = artifact_payload("apple_music", &apple_artifact(&cookie, Some("dev")))
            .expect("the captured artifact must be accepted");
        assert_eq!(payload["music_user_token"], cookie.as_str());
        assert_eq!(payload["developer_token"], "dev");
    }

    #[test]
    fn ningun_payload_lleva_password_ni_correo() {
        for (service, artifact) in [
            ("deezer", serde_json::json!({ "arl": "x".repeat(150) })),
            (
                "qobuz",
                serde_json::json!({ "user_auth_token": "q".repeat(20) }),
            ),
            (
                "soundcloud",
                serde_json::json!({ "oauth_token": "c".repeat(30) }),
            ),
            (
                "apple_music",
                serde_json::json!({ "music_user_token": "m".repeat(25) }),
            ),
        ] {
            let payload = artifact_payload(service, &artifact).unwrap();
            let text = payload.to_string().to_ascii_lowercase();
            assert!(
                !text.contains("password"),
                "{}: payload con password",
                service
            );
            assert!(!text.contains("email"), "{}: payload con email", service);
        }
        // Un servicio sin builder explícito se rechaza: nada de passthrough.
        assert!(artifact_payload("no_existe", &serde_json::json!({})).is_err());
    }

    // ── Cancelación y limpieza con fixture ─────────────────────────────────

    /// #661: la clasificación del runner mira SOLO su resultado. Un fallo de
    /// canje, de BD o un timeout con la ventana ya cerrada es `Failed` con su
    /// motivo, nunca una cancelación silenciosa.
    #[test]
    fn un_fallo_real_tras_cerrar_la_ventana_sigue_siendo_failed() {
        use crate::commands::auth::{AuthResult, SpotifyPkceFailure};
        let cases: Vec<(Result<AuthResult, SpotifyPkceFailure>, SpotifyAttemptEnd)> = vec![
            (
                Ok(AuthResult {
                    success: true,
                    data: Some(serde_json::json!({ "account_id": 7 })),
                    error: None,
                }),
                SpotifyAttemptEnd::Completed,
            ),
            (
                Ok(AuthResult {
                    success: false,
                    data: None,
                    error: Some("upsert rejected".to_string()),
                }),
                SpotifyAttemptEnd::Failed(Some("upsert rejected".into())),
            ),
            (
                Err(SpotifyPkceFailure::Cancelled),
                SpotifyAttemptEnd::Cancelled,
            ),
            (
                Err(SpotifyPkceFailure::Failed(
                    "Token exchange failed: 400".into(),
                )),
                SpotifyAttemptEnd::Failed(Some("Token exchange failed: 400".into())),
            ),
            (
                Err(SpotifyPkceFailure::Failed("Authorization timed out".into())),
                SpotifyAttemptEnd::Failed(Some("Authorization timed out".into())),
            ),
        ];
        for (result, expected) in cases {
            assert_eq!(classify_spotify_attempt(&result), expected);
        }
    }

    /// Registro de intento mínimo para probar el reclamo atómico sin abrir
    /// ventana ni tocar la BD real (el pool es perezoso y sus escrituras
    /// fallan y solo se registran, como en el camino de limpieza).
    fn insert_attempt_for_test(profile_key: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(profile_key);
        std::fs::create_dir_all(&dir).unwrap();
        let db = sqlx::SqlitePool::connect_lazy("sqlite::memory:").expect("lazy pool");
        ATTEMPTS.lock().unwrap().insert(
            profile_key.to_string(),
            AttemptRecord {
                window_label: format!("login-{}", &profile_key[..12]),
                profile_dir: dir.clone(),
                archive_path: dir.join("profile.syncprof"),
                service_id: 1,
                device_archive: None,
                db,
                committing: false,
                cancelling: false,
                target_account_id: None,
            },
        );
        dir
    }

    struct AttemptRegistryGuard(String);

    impl Drop for AttemptRegistryGuard {
        fn drop(&mut self) {
            if let Ok(mut attempts) = ATTEMPTS.lock() {
                attempts.remove(&self.0);
            }
        }
    }

    /// #661: el runner de Spotify reclama el guardado antes del canje del
    /// token. Una cancelación que llega después se rechaza y el desenlace real
    /// del intento se conserva (antes se aceptaba y el runner guardaba igual).
    #[tokio::test]
    async fn cancelar_tras_el_reclamo_del_guardado_no_pierde_el_desenlace() {
        let profile_key = format!("pkce-commit-{}", uuid::Uuid::new_v4().simple());
        let dir = insert_attempt_for_test(&profile_key);
        let _guard = AttemptRegistryGuard(profile_key.clone());

        assert!(
            claim_spotify_commit(Some(&profile_key)),
            "el runner reclama el guardado antes del canje"
        );
        let error = cancel_account_login(profile_key.clone())
            .await
            .expect_err("cancelar ya no puede ganar");
        assert!(error.contains("already being saved"), "{error}");
        assert!(
            attempt_is_registered(&profile_key),
            "el intento sigue vivo para guardar su desenlace"
        );

        // El desenlace real del runner (completed) no se pierde: finaliza el
        // intento y limpia su perfil provisional.
        assert!(
            finalize_attempt(
                &profile_key,
                AttemptOutcome::Completed,
                Some(&serde_json::json!({ "service": "spotify" })),
                None,
            )
            .await
        );
        assert!(!attempt_is_registered(&profile_key));
        assert!(
            !dir.exists(),
            "el perfil provisional se limpia al finalizar"
        );
    }

    /// #661: si la cancelación reclama primero, el runner no puede guardar; y
    /// el camino histórico (sin intento en Cuentas) no tiene nada que reclamar.
    #[tokio::test]
    async fn si_la_cancelacion_gana_el_runner_no_reclama_el_guardado() {
        let profile_key = format!("pkce-cancel-{}", uuid::Uuid::new_v4().simple());
        insert_attempt_for_test(&profile_key);
        let _guard = AttemptRegistryGuard(profile_key.clone());

        cancel_account_login(profile_key.clone())
            .await
            .expect("la cancelación gana");
        assert!(!attempt_is_registered(&profile_key));
        assert!(
            !claim_spotify_commit(Some(&profile_key)),
            "un intento cancelado no se puede guardar"
        );
        assert!(
            claim_spotify_commit(None),
            "el camino histórico no reclama nada"
        );
    }

    /// #576: un intento que falla al arrancar (p. ej. la ventana PKCE no se
    /// crea) emite `account-login-failed` antes de que Cuentas escuche. El
    /// desenlace queda consultable por `profile_key` con su motivo, en vez de
    /// perderse con el evento.
    #[tokio::test]
    async fn un_fallo_de_arranque_queda_consultable_aunque_el_evento_se_pierda() {
        let profile_key = format!("start-fail-{}", uuid::Uuid::new_v4().simple());
        insert_attempt_for_test(&profile_key);
        let _guard = AttemptRegistryGuard(profile_key.clone());
        assert_eq!(
            account_login_outcome(profile_key.clone()),
            None,
            "vivo: sin desenlace"
        );

        assert!(
            finalize_attempt(
                &profile_key,
                AttemptOutcome::Failed,
                None,
                Some("Failed to create Spotify auth window"),
            )
            .await
        );

        let outcome = account_login_outcome(profile_key.clone()).expect("desenlace guardado");
        assert_eq!(outcome["outcome"], "failed");
        assert_eq!(outcome["payload"]["profile_key"], profile_key.as_str());
        assert_eq!(
            outcome["payload"]["error"],
            "Failed to create Spotify auth window"
        );
    }

    /// #565: «Cancel» puede llegar cuando el intento ya terminó (el evento se
    /// emitió antes de que la vista lo escuchara, o el usuario pulsó tarde).
    /// No es un error, y `account_login_active` es lo que permite a la vista
    /// retirar el botón sin esperar un evento que ya no va a llegar.
    #[tokio::test]
    async fn cancelar_un_intento_ya_terminado_no_es_error_y_la_vivacidad_lo_dice() {
        let profile_key = format!("cancel-gone-{}", uuid::Uuid::new_v4().simple());
        assert!(!account_login_active(profile_key.clone()));

        let result = cancel_account_login(profile_key.clone())
            .await
            .expect("cancelar un intento terminado no es un error");
        assert_eq!(result["cancelled"], Value::Bool(false));
        assert_eq!(result["profile_key"], profile_key);

        let dir = insert_attempt_for_test(&profile_key);
        let _guard = AttemptRegistryGuard(profile_key.clone());
        assert!(
            account_login_active(profile_key.clone()),
            "un intento registrado sigue vivo"
        );

        let result = cancel_account_login(profile_key.clone())
            .await
            .expect("cancelar el intento vivo funciona");
        assert_eq!(result["cancelled"], Value::Bool(true));
        assert!(
            !account_login_active(profile_key.clone()),
            "tras cancelar ya no queda intento vivo"
        );
        assert!(!dir.exists(), "el perfil provisional se borra al cancelar");
    }

    #[test]
    fn cleanup_borra_el_perfil_provisional_y_tolera_doble_llamada() {
        let dir = std::env::temp_dir().join(format!("syncify-a84-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cookies"), b"fixture").unwrap();

        cleanup_profile_dir(&dir);
        assert!(!dir.exists(), "el perfil provisional se borra al cancelar");

        // Segunda llamada (ya inexistente) no falla ni hace ruido.
        cleanup_profile_dir(&dir);
        assert!(!dir.exists());
    }

    /// #764: el eco del artefacto (developer token de Apple, token de Qobuz…)
    /// llega al sondeo por la memoria de Rust. El título nativo de la ventana
    /// —visible en la barra de tareas y en capturas— no interviene: antes el
    /// manejador de título publicaba el eco con `set_title`.
    #[test]
    fn el_eco_del_artefacto_llega_al_sondeo_por_memoria() {
        let app = tauri::test::mock_app();
        let window = tauri::WebviewWindowBuilder::new(
            &app,
            "login-echo-test",
            tauri::WebviewUrl::External("https://music.apple.com/".parse().unwrap()),
        )
        .title("Connect Apple Music")
        .build()
        .expect("ventana falsa");
        let secret = "d".repeat(60);
        let artifact = format!(
            "{}{{\"developer_token\":\"{}\"}}",
            ARTIFACT_TITLE_PREFIX, secret
        );

        on_login_title_changed(window.clone(), artifact);
        let echo = title_echo("login-echo-test").expect("el sondeo ve el eco");
        assert_eq!(echo["developer_token"], secret.as_str());

        // Un título honesto de la página no se registra; un prefijo con un
        // cuerpo que no es JSON tampoco falsea un artefacto.
        clear_title_echo("login-echo-test");
        on_login_title_changed(window.clone(), "Apple Music — Web Player".into());
        on_login_title_changed(window, format!("{ARTIFACT_TITLE_PREFIX}no es json"));
        assert_eq!(title_echo("login-echo-test"), None);
    }

    /// #764: el título nativo no se puede observar en la ventana falsa, así que
    /// la garantía es estructural: ninguna ruta de producción de este módulo
    /// escribe un título nativo, porque el único dato que cambia de título es
    /// el eco del artefacto.
    #[test]
    fn ninguna_ruta_de_produccion_escribe_el_titulo_nativo() {
        let source = include_str!("account_login.rs");
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("código de producción");
        assert!(
            !production.contains(".set_title("),
            "el título nativo de las ventanas de login no se toca: el eco del \
             artefacto saldría en la barra de tareas (#764)"
        );
    }

    #[test]
    fn pasted_tidal_redirect_reaches_the_running_attempt() {
        use crate::services::tidal_pkce::RedirectOutcome;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let key = "pkce-paste-test".to_string();
        TIDAL_PKCE_LINKS.lock().unwrap().insert(
            key.clone(),
            TidalPkceLink {
                authorize_url: "https://login.tidal.com/authorize?x=1".into(),
                redirects: tx,
                fallback_offered: false,
            },
        );
        let _guard = TidalPkceLinkGuard(key.clone());

        assert_eq!(
            get_tidal_login_link(key.clone()).unwrap(),
            "https://login.tidal.com/authorize?x=1"
        );
        assert!(submit_tidal_login_redirect(key.clone(), "no es una url".into()).is_err());
        assert!(
            submit_tidal_login_redirect(key.clone(), "https://tidal.com/browse".into()).is_err(),
            "una dirección que no es la redirección no se acepta"
        );
        assert!(
            submit_tidal_login_redirect(key.clone(), "https://tidal.com/android/login/auth".into())
                .unwrap_err()
                .contains("incomplete"),
            "un pegado sin ?code= se rechaza sin cerrar el intento"
        );
        assert!(
            rx.try_recv().is_err(),
            "el pegado incompleto no llega al intento"
        );
        submit_tidal_login_redirect(
            key.clone(),
            "  https://tidal.com/android/login/auth?code=abc123&lang=EN \n".into(),
        )
        .unwrap();
        assert!(matches!(rx.try_recv(), Ok(RedirectOutcome::Code(code)) if code == "abc123"));
    }

    // ── #763: SoundCloud no instala nada detectable y no parece un equipo nuevo ──

    /// Contrato del descriptor: si alguien vuelve a poner un hook en la página
    /// de SoundCloud, o quita el user agent del motor o el perfil de
    /// dispositivo, esto falla (el parche anti-bot del login Python se perdió
    /// una vez al cambiar de mecanismo).
    #[test]
    fn soundcloud_declara_su_configuracion_anti_bot() {
        let descriptor = login_descriptor("soundcloud").unwrap();
        assert!(
            matches!(
                descriptor.artifact,
                ArtifactSpec::JavaScript {
                    init_script: None,
                    ..
                }
            ),
            "SoundCloud no recibe ningún script de inicialización"
        );
        assert!(descriptor.webview.engine_user_agent);
        assert!(descriptor.webview.device_profile);
        assert!(descriptor.webview.popup_hosts.is_empty());
        // Los demás servicios con JavaScript siguen con su hook (Qobuz).
        assert!(matches!(
            login_descriptor("qobuz").unwrap().artifact,
            ArtifactSpec::JavaScript {
                init_script: Some(_),
                ..
            }
        ));
        // Tidal comparte el user agent del motor; ninguno más persiste perfil.
        assert!(login_descriptor("tidal").unwrap().webview.engine_user_agent);
        for descriptor in SERVICE_DESCRIPTORS {
            assert_eq!(
                descriptor.webview.device_profile,
                descriptor.service == "soundcloud",
                "{}",
                descriptor.service
            );
        }
    }

    /// El user agent fijado se parece al de un navegador real de ese motor y no
    /// delata a la app ni al automatizador.
    #[test]
    fn el_user_agent_del_motor_es_el_de_un_safari_real() {
        for ua in [LINUX_WEBKIT_USER_AGENT, MACOS_WEBKIT_USER_AGENT] {
            assert!(ua.starts_with("Mozilla/5.0 ("), "{ua}");
            assert!(
                ua.contains("AppleWebKit/605.1.15 (KHTML, like Gecko)"),
                "{ua}"
            );
            assert!(ua.contains("Version/26.0 Safari/605.1.15"), "{ua}");
            let lowered = ua.to_ascii_lowercase();
            for tell in [
                "syncify",
                "tauri",
                "wry",
                "headless",
                "playwright",
                "electron",
            ] {
                assert!(!lowered.contains(tell), "{ua} contiene {tell}");
            }
        }
        if cfg!(target_os = "linux") {
            assert_eq!(engine_user_agent(), Some(LINUX_WEBKIT_USER_AGENT));
        } else if cfg!(target_os = "macos") {
            assert_eq!(engine_user_agent(), Some(MACOS_WEBKIT_USER_AGENT));
        } else {
            assert_eq!(engine_user_agent(), None);
        }
    }

    /// Ejecuta `SOUNDCLOUD_POLL_SCRIPT` con un `localStorage` y una cookie
    /// falsos (node) y devuelve el título que publicaría.
    fn soundcloud_poll_title(local_storage: &[(&str, &str)], cookie: &str) -> String {
        let storage: Vec<(String, String)> = local_storage
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let harness = format!(
            "const items = {items};\n\
             const localStorage = {{ getItem: (k) => (items.find((p) => p[0] === k) || [])[1] ?? null }};\n\
             const window = {{ localStorage }};\n\
             const document = {{ title: '', cookie: {cookie} }};\n\
             {script}\n\
             process.stdout.write(document.title);",
            items = serde_json::to_string(&storage).unwrap(),
            cookie = serde_json::to_string(cookie).unwrap(),
            script = SOUNDCLOUD_POLL_SCRIPT,
        );
        let out = std::process::Command::new("node")
            .args(["-e", &harness])
            .output()
            .expect("node debe estar disponible para probar el script de sondeo");
        assert!(
            out.status.success(),
            "node falló: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    #[test]
    fn el_sondeo_de_soundcloud_lee_localstorage_o_cookie_sin_hook_de_red() {
        let token = "t".repeat(30);
        let stored = format!("{{\"access_token\":\"{token}\"}}");
        let expected = format!(
            "SYNCIFY_ARTIFACT::{{\"oauth_token\":\"OAuth {token}\",\"access_token\":\"{token}\"}}"
        );
        // localStorage del reproductor.
        assert_eq!(
            soundcloud_poll_title(&[("V2::oauth::token", stored.as_str())], ""),
            expected
        );
        // Cookie `oauth_token` (con prefijo OAuth ya puesto o sin él).
        assert_eq!(
            soundcloud_poll_title(&[], &format!("a=1; oauth_token={token}; b=2")),
            expected
        );
        assert_eq!(
            soundcloud_poll_title(&[], &format!("oauth_token=OAuth%20{token}")),
            expected
        );
        // Nada, o un valor demasiado corto: no se publica nada.
        assert_eq!(soundcloud_poll_title(&[], "a=1"), "");
        assert_eq!(soundcloud_poll_title(&[], "oauth_token=corto"), "");
        // El script no envuelve `fetch` ni `XMLHttpRequest`.
        for hook in ["fetch", "XMLHttpRequest", "__syncifyCapture"] {
            assert!(
                !SOUNDCLOUD_POLL_SCRIPT.contains(hook),
                "el sondeo de SoundCloud no debe tocar {hook}"
            );
        }
    }

    /// #763: el perfil de dispositivo sobrevive a un intento que no completa,
    /// se restaura en el siguiente y desaparece al completar.
    #[tokio::test]
    async fn el_perfil_de_dispositivo_sobrevive_a_un_intento_fallido_y_cae_al_completar() {
        let _ = crate::crypto::init_crypto([7u8; 32]);
        let root = std::env::temp_dir().join(format!("syncify-device-{}", uuid::Uuid::new_v4()));
        let archive = root.join("device-profiles").join("soundcloud.syncprof");

        let attempt = |archive: &PathBuf| {
            let profile_key = format!("device-{}", uuid::Uuid::new_v4().simple());
            let dir = insert_attempt_for_test(&profile_key);
            ATTEMPTS
                .lock()
                .unwrap()
                .get_mut(&profile_key)
                .unwrap()
                .device_archive = Some(archive.clone());
            (profile_key, dir)
        };

        // Intento 1: deja cookies de dispositivo y falla (el muro).
        let (key1, dir1) = attempt(&archive);
        std::fs::write(dir1.join("cookies"), b"datadome=fixture").unwrap();
        assert!(finalize_attempt(&key1, AttemptOutcome::Failed, None, Some("wall")).await);
        assert!(
            archive.is_file(),
            "el perfil de dispositivo se conserva cifrado"
        );
        assert!(!dir1.exists(), "el texto plano desaparece siempre");
        let raw = std::fs::read(&archive).unwrap();
        assert!(
            !raw.windows(8).any(|w| w == b"datadome"),
            "el archivo no contiene texto plano"
        );

        // Intento 2: arranca sembrado con las cookies del 1.
        let (key2, dir2) = attempt(&archive);
        std::fs::remove_dir_all(&dir2).unwrap();
        assert!(seed_device_profile(
            &archive,
            &dir2,
            crate::crypto::key().unwrap()
        ));
        assert_eq!(
            std::fs::read(dir2.join("cookies")).unwrap(),
            b"datadome=fixture"
        );

        // Cancelar tampoco lo pierde; completar lo descarta (la sesión vive en
        // el perfil de la cuenta y «añadir otra cuenta» no hereda esta).
        assert!(finalize_attempt(&key2, AttemptOutcome::Cancelled, None, None).await);
        assert!(archive.is_file());
        let (key3, _dir3) = attempt(&archive);
        assert!(
            finalize_attempt(
                &key3,
                AttemptOutcome::Completed,
                Some(&serde_json::json!({ "service": "soundcloud" })),
                None
            )
            .await
        );
        assert!(
            !archive.exists(),
            "completar descarta el perfil de dispositivo"
        );

        // Un archivo ilegible no bloquea el intento: se descarta y se sigue limpio.
        std::fs::create_dir_all(archive.parent().unwrap()).unwrap();
        std::fs::write(&archive, b"basura").unwrap();
        let clean = root.join("clean");
        assert!(!seed_device_profile(
            &archive,
            &clean,
            crate::crypto::key().unwrap()
        ));
        assert!(!archive.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    // ── #764: ventanas emergentes de MusicKit ──────────────────────────────────

    #[test]
    fn apple_music_permite_la_ventana_de_autorizacion_y_nada_mas() {
        let hosts = login_descriptor("apple_music").unwrap().webview.popup_hosts;
        assert!(!hosts.is_empty(), "MusicKit autoriza con window.open");
        let parse = |raw: &str| tauri::Url::parse(raw).expect("url");
        for ok in [
            "https://authorize.music.apple.com/woa?a=1",
            "https://idmsa.apple.com/appleauth/auth/signin",
            "https://apple.com/",
        ] {
            assert!(popup_allowed(hosts, &parse(ok)), "{ok}");
        }
        for bad in [
            "http://authorize.music.apple.com/woa",
            "https://apple.com.evil.example/woa",
            "https://evilapple.com/woa",
            "https://example.com/",
            "file:///etc/passwd",
        ] {
            assert!(!popup_allowed(hosts, &parse(bad)), "{bad}");
        }
        // Los demás servicios siguen sin ventanas emergentes.
        for descriptor in SERVICE_DESCRIPTORS {
            if descriptor.service != "apple_music" {
                assert!(descriptor.webview.popup_hosts.is_empty());
            }
        }
    }

    // ── #765: Tidal con ventana propia y respaldo del navegador ─────────────────

    #[test]
    fn la_ventana_de_tidal_corta_el_redirect_y_deja_pasar_lo_demas() {
        use crate::services::tidal_pkce::RedirectOutcome;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let parse = |raw: &str| tauri::Url::parse(raw).expect("url");

        for page in [
            "https://login.tidal.com/authorize?client_id=x",
            "https://login.tidal.com/challenge",
            "https://tidal.com/browse",
        ] {
            assert!(tidal_navigation_allowed(&parse(page), &tx), "{page}");
        }
        assert!(rx.try_recv().is_err(), "nada llegó al intento");

        let redirect = "https://tidal.com/android/login/auth?code=abc123&lang=EN";
        assert!(
            !tidal_navigation_allowed(&parse(redirect), &tx),
            "el redirect no se carga"
        );
        assert!(matches!(rx.try_recv(), Ok(RedirectOutcome::Code(c)) if c == "abc123"));

        assert!(!tidal_navigation_allowed(
            &parse("https://tidal.com/android/login/auth?error=access_denied"),
            &tx
        ));
        assert!(matches!(rx.try_recv(), Ok(RedirectOutcome::Denied(_))));
    }

    #[test]
    fn el_respaldo_de_tidal_se_ofrece_a_los_60_segundos() {
        // Decisión del dueño (#765, 2026-12-11).
        assert_eq!(TIDAL_FALLBACK_AFTER, Duration::from_secs(60));
        assert!(TIDAL_FALLBACK_AFTER < TIDAL_PKCE_TIMEOUT);
    }

    /// Plazo largo de los tests: nunca debe vencer; cada test fija su propio
    /// `offer_after` corto en lugar de esperar 60 s reales.
    fn far_deadline() -> tokio::time::Instant {
        tokio::time::Instant::now() + Duration::from_secs(300)
    }

    #[tokio::test]
    async fn si_la_ventana_de_tidal_captura_a_tiempo_no_se_ofrece_el_respaldo() {
        use crate::services::tidal_pkce::RedirectOutcome;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        tx.send(RedirectOutcome::Code("abc".into())).unwrap();
        let mut offers = 0;
        let end = wait_for_tidal_redirect(
            &mut rx,
            std::future::pending::<()>(),
            far_deadline(),
            Duration::from_secs(30),
            || offers += 1,
        )
        .await;
        assert_eq!(
            end,
            TidalWaitEnd::Redirect(Some(RedirectOutcome::Code("abc".into())))
        );
        assert_eq!(offers, 0, "con redirect a tiempo no hay oferta");
    }

    #[tokio::test]
    async fn si_la_ventana_de_tidal_no_avanza_se_ofrece_el_respaldo_una_vez() {
        use crate::services::tidal_pkce::RedirectOutcome;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let offers = std::sync::atomic::AtomicU32::new(0);
        let seen = || offers.load(std::sync::atomic::Ordering::SeqCst);
        let waiting = wait_for_tidal_redirect(
            &mut rx,
            std::future::pending::<()>(),
            far_deadline(),
            Duration::from_millis(40),
            || {
                offers.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            },
        );
        tokio::pin!(waiting);
        // La oferta sale y la espera sigue viva: el respaldo no cierra el intento.
        let mut waited = Duration::ZERO;
        while seen() == 0 {
            tokio::select! {
                _ = &mut waiting => panic!("la oferta no cierra el intento"),
                _ = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
            waited += Duration::from_millis(10);
            assert!(waited < Duration::from_secs(10), "la oferta nunca salió");
        }
        // Pasado un buen rato más no se repite.
        tokio::select! {
            _ = &mut waiting => panic!("sigue esperando"),
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
        assert_eq!(seen(), 1);
        // La dirección pegada (navegador del sistema) termina el intento.
        tx.send(RedirectOutcome::Code("pegado".into())).unwrap();
        assert_eq!(
            waiting.await,
            TidalWaitEnd::Redirect(Some(RedirectOutcome::Code("pegado".into())))
        );
        assert_eq!(seen(), 1);
    }

    #[tokio::test]
    async fn la_espera_de_tidal_termina_por_cancelacion_o_plazo() {
        let (_tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        assert_eq!(
            wait_for_tidal_redirect(
                &mut rx,
                std::future::ready(()),
                far_deadline(),
                Duration::from_secs(30),
                || {}
            )
            .await,
            TidalWaitEnd::AttemptGone
        );
        assert_eq!(
            wait_for_tidal_redirect(
                &mut rx,
                std::future::pending::<()>(),
                tokio::time::Instant::now() + Duration::from_millis(30),
                Duration::from_secs(30),
                || {}
            )
            .await,
            TidalWaitEnd::TimedOut
        );
    }

    /// #800: el login de Tidal abre el navegador del sistema por defecto; la
    /// ventana propia (que se congelaba) solo existe con la variable explícita.
    #[test]
    fn tidal_no_abre_su_ventana_propia_salvo_peticion_explicita() {
        assert!(!tidal_window_login_enabled(None));
        assert!(!tidal_window_login_enabled(Some("")));
        assert!(!tidal_window_login_enabled(Some("0")));
        assert!(tidal_window_login_enabled(Some("1")));
        assert!(tidal_window_login_enabled(Some(" 1 ")));
    }

    /// La oferta del respaldo es consultable: su evento puede salir antes de
    /// que Cuentas escuche (ventana sin crear → oferta inmediata).
    #[test]
    fn la_oferta_del_respaldo_queda_consultable_aunque_el_evento_se_pierda() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let key = format!("offer-flag-{}", uuid::Uuid::new_v4().simple());
        assert!(!tidal_login_fallback_offered(key.clone()), "sin intento");
        TIDAL_PKCE_LINKS.lock().unwrap().insert(
            key.clone(),
            TidalPkceLink {
                authorize_url: "https://login.tidal.com/authorize".into(),
                redirects: tx,
                fallback_offered: false,
            },
        );
        let _guard = TidalPkceLinkGuard(key.clone());
        assert!(!tidal_login_fallback_offered(key.clone()));
        emit_login_fallback("tidal", &key);
        assert!(tidal_login_fallback_offered(key.clone()));
    }

    #[test]
    fn el_respaldo_abre_el_enlace_del_propio_intento_y_solo_de_tidal() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let key = format!("open-fallback-{}", uuid::Uuid::new_v4().simple());
        // Sin intento vivo no se abre nada.
        let mut opened: Vec<String> = Vec::new();
        assert!(open_tidal_login_with(&key, |u| {
            opened.push(u.to_string());
            Ok(())
        })
        .is_err());
        assert!(opened.is_empty());

        TIDAL_PKCE_LINKS.lock().unwrap().insert(
            key.clone(),
            TidalPkceLink {
                authorize_url: "https://login.tidal.com/authorize?code_challenge=x".into(),
                redirects: tx.clone(),
                fallback_offered: false,
            },
        );
        let _guard = TidalPkceLinkGuard(key.clone());
        open_tidal_login_with(&key, |u| {
            opened.push(u.to_string());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            opened,
            vec!["https://login.tidal.com/authorize?code_challenge=x".to_string()]
        );
        // El error del abridor llega a la vista.
        assert_eq!(
            open_tidal_login_with(&key, |_| Err("sin navegador".into())).unwrap_err(),
            "sin navegador"
        );

        // Un enlace que no es de Tidal no se abre nunca.
        let evil = format!("open-fallback-evil-{}", uuid::Uuid::new_v4().simple());
        TIDAL_PKCE_LINKS.lock().unwrap().insert(
            evil.clone(),
            TidalPkceLink {
                authorize_url: "file:///etc/passwd".into(),
                redirects: tx,
                fallback_offered: false,
            },
        );
        let _evil_guard = TidalPkceLinkGuard(evil.clone());
        let before = opened.len();
        assert!(open_tidal_login_with(&evil, |u| {
            opened.push(u.to_string());
            Ok(())
        })
        .is_err());
        assert_eq!(opened.len(), before);
    }

    /// #660 (F13): el pánico de un runner cierra su intento; si no, el registro
    /// seguía ocupado y ningún login podía empezar.
    #[tokio::test]
    async fn a_runner_that_panics_frees_the_sign_in() {
        let profile_key = format!("panic-{}", uuid::Uuid::new_v4().simple());
        insert_attempt_for_test(&profile_key);
        let _guard = AttemptRegistryGuard(profile_key.clone());

        let message = attempt_panic(async { panic!("boom") }).await.unwrap();
        assert!(message.ends_with("internal error: boom"), "{message}");
        finalize_attempt(&profile_key, AttemptOutcome::Failed, None, Some(&message)).await;

        assert!(!attempt_is_registered(&profile_key));
        assert_eq!(attempt_panic(async {}).await, None);
    }
}

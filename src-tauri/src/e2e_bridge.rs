//! Puente de automatización para pruebas de extremo a extremo.
//!
//! Solo existe con la feature `e2e` (nunca en un build de release) y solo
//! arranca si el entorno trae `SYNCIFY_E2E_TOKEN`. Escucha en loopback un
//! protocolo de líneas JSON:
//!
//! ```text
//! → {"id": 1, "token": "…", "cmd": "eval", "args": {"script": "return document.title"}}
//! ← {"id": 1, "ok": true, "value": "Syncify"}
//! ```
//!
//! Comandos: `ping`, `windows`, `eval` (cuerpo de una función async; el valor
//! devuelto viaja como JSON), `screenshot` (PNG de la vista web), `set_size`,
//! `close` (cierra la ventana como el botón ✕: pasa por `CloseRequested`) y
//! `quit`. El cliente, la sesión aislada y los escenarios viven en
//! `scripts/e2e/`; `tools/e2e.sh` los lanza.
//!
//! El puerto lo elige el sistema salvo que se fije `SYNCIFY_E2E_PORT`; si
//! existe `SYNCIFY_E2E_PORT_FILE`, se escribe ahí cuando el socket ya acepta.

use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

const PROTOCOL_VERSION: u32 = 1;
const DEFAULT_TIMEOUT_MS: u64 = 30_000;

#[derive(Debug, Deserialize)]
struct Request {
    #[serde(default)]
    id: Value,
    #[serde(default)]
    token: String,
    cmd: String,
    #[serde(default)]
    args: Value,
}

/// Arranca el puente si el entorno lo pide. Sin `SYNCIFY_E2E_TOKEN` no hace nada.
pub fn start_from_env(app: AppHandle) {
    let Ok(token) = std::env::var("SYNCIFY_E2E_TOKEN") else {
        return;
    };
    if token.len() < 16 {
        tracing::error!("e2e bridge: SYNCIFY_E2E_TOKEN debe tener al menos 16 caracteres");
        return;
    }
    let port: u16 = std::env::var("SYNCIFY_E2E_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);
    let port_file = std::env::var_os("SYNCIFY_E2E_PORT_FILE");
    tauri::async_runtime::spawn(async move {
        let listener = match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => l,
            Err(e) => {
                tracing::error!(error = %e, "e2e bridge: no se pudo abrir el puerto");
                return;
            }
        };
        let bound = listener.local_addr().map(|a| a.port()).unwrap_or(port);
        tracing::warn!(port = bound, "e2e bridge activo (build de pruebas)");
        if let Some(path) = port_file {
            if let Err(e) = std::fs::write(&path, bound.to_string()) {
                tracing::error!(error = %e, "e2e bridge: no se pudo escribir el fichero de puerto");
            }
        }
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let app = app.clone();
                    let token = token.clone();
                    tauri::async_runtime::spawn(serve(stream, app, token));
                }
                Err(e) => tracing::warn!(error = %e, "e2e bridge: accept falló"),
            }
        }
    });
}

async fn serve(stream: TcpStream, app: AppHandle, token: String) {
    let (read, mut write) = stream.into_split();
    let mut lines = BufReader::new(read).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let response = match serde_json::from_str::<Request>(&line) {
            Err(e) => {
                json!({"id": Value::Null, "ok": false, "error": format!("JSON inválido: {e}")})
            }
            Ok(req) if req.token != token => {
                json!({"id": req.id, "ok": false, "error": "token inválido"})
            }
            Ok(req) => {
                let id = req.id.clone();
                match dispatch(&app, req).await {
                    Ok(value) => json!({"id": id, "ok": true, "value": value}),
                    Err(error) => json!({"id": id, "ok": false, "error": error}),
                }
            }
        };
        let mut bytes = response.to_string().into_bytes();
        bytes.push(b'\n');
        if write.write_all(&bytes).await.is_err() {
            break;
        }
    }
}

async fn dispatch(app: &AppHandle, req: Request) -> Result<Value, String> {
    let args = &req.args;
    match req.cmd.as_str() {
        "ping" => Ok(json!({"protocol": PROTOCOL_VERSION, "pid": std::process::id()})),
        "windows" => Ok(Value::Array(
            app.webview_windows()
                .into_iter()
                .map(|(label, w)| {
                    let size = w.inner_size().ok();
                    json!({
                        "label": label,
                        "visible": w.is_visible().unwrap_or(false),
                        "focused": w.is_focused().unwrap_or(false),
                        "minimized": w.is_minimized().unwrap_or(false),
                        "title": w.title().ok(),
                        "width": size.map(|s| s.width),
                        "height": size.map(|s| s.height),
                        "url": w.url().map(|u| u.to_string()).ok(),
                    })
                })
                .collect(),
        )),
        "eval" => {
            let script = str_arg(args, "script")?;
            let window = window(app, args)?;
            #[cfg(target_os = "linux")]
            if std::env::var_os("SYNCIFY_E2E_PORTABLE_EVAL").is_none() {
                return platform::eval(window, script.to_owned(), timeout(args)).await;
            }
            portable::eval(window, script.to_owned(), timeout(args)).await
        }
        "screenshot" => {
            let path = str_arg(args, "path")?;
            let window = window(app, args)?;
            platform::screenshot(window, path.into(), timeout(args)).await?;
            Ok(json!({"path": path}))
        }
        "set_size" => {
            let window = window(app, args)?;
            let width = args
                .get("width")
                .and_then(Value::as_u64)
                .ok_or("falta width")?;
            let height = args
                .get("height")
                .and_then(Value::as_u64)
                .ok_or("falta height")?;
            window.unmaximize().map_err(|e| e.to_string())?;
            window
                .set_size(tauri::LogicalSize::new(width as f64, height as f64))
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "close" => {
            window(app, args)?.close().map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "quit" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                app.exit(0);
            });
            Ok(Value::Null)
        }
        other => Err(format!("comando desconocido: {other}")),
    }
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("falta el argumento {key}"))
}

fn timeout(args: &Value) -> Duration {
    Duration::from_millis(
        args.get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_TIMEOUT_MS),
    )
}

fn window(app: &AppHandle, args: &Value) -> Result<tauri::WebviewWindow, String> {
    let label = args.get("window").and_then(Value::as_str).unwrap_or("main");
    app.get_webview_window(label)
        .ok_or_else(|| format!("no existe la ventana {label}"))
}

/// Envuelve el cuerpo del escenario en una función async y serializa su valor:
/// así el resultado cruza como cadena aunque sea un objeto o `undefined`.
#[cfg(any(target_os = "linux", test))]
fn wrap_script(body: &str) -> String {
    format!(
        "const __v = await (async () => {{\n{body}\n}})();\n\
         return JSON.stringify(__v === undefined ? null : __v);"
    )
}

#[cfg(target_os = "linux")]
mod platform {
    use super::wrap_script;
    use javascriptcore::ValueExt;
    use serde_json::Value;
    use std::path::PathBuf;
    use std::time::Duration;
    use tokio::sync::oneshot;
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};

    pub async fn eval(
        window: tauri::WebviewWindow,
        body: String,
        timeout: Duration,
    ) -> Result<Value, String> {
        let (tx, rx) = oneshot::channel::<Result<String, String>>();
        let script = wrap_script(&body);
        window
            .with_webview(move |webview| {
                webview.inner().call_async_javascript_function(
                    &script,
                    None,
                    None,
                    None,
                    None::<&webkit2gtk::gio::Cancellable>,
                    move |result| {
                        let _ = tx.send(
                            result
                                .map(|v| v.to_str().to_string())
                                .map_err(|e| e.to_string()),
                        );
                    },
                );
            })
            .map_err(|e| e.to_string())?;
        let text = tokio::time::timeout(timeout, rx)
            .await
            .map_err(|_| format!("eval superó {} ms", timeout.as_millis()))?
            .map_err(|_| "la vista web descartó la respuesta".to_string())??;
        serde_json::from_str(&text).map_err(|e| format!("resultado no JSON ({e}): {text}"))
    }

    pub async fn screenshot(
        window: tauri::WebviewWindow,
        path: PathBuf,
        timeout: Duration,
    ) -> Result<(), String> {
        let (tx, rx) = oneshot::channel::<Result<(), String>>();
        window
            .with_webview(move |webview| {
                webview.inner().snapshot(
                    SnapshotRegion::Visible,
                    SnapshotOptions::NONE,
                    None::<&webkit2gtk::gio::Cancellable>,
                    move |result| {
                        let written = result.map_err(|e| e.to_string()).and_then(|surface| {
                            let image = cairo::ImageSurface::try_from(surface)
                                .map_err(|_| "la captura no es una superficie de imagen")?;
                            let mut file =
                                std::fs::File::create(&path).map_err(|e| e.to_string())?;
                            image.write_to_png(&mut file).map_err(|e| e.to_string())
                        });
                        let _ = tx.send(written);
                    },
                );
            })
            .map_err(|e| e.to_string())?;
        tokio::time::timeout(timeout, rx)
            .await
            .map_err(|_| format!("captura superó {} ms", timeout.as_millis()))?
            .map_err(|_| "la vista web descartó la captura".to_string())?
    }
}

/// `eval` sin API nativa de la vista web: vale en cualquier plataforma (es la
/// de Windows/WebView2). El script corre con `WebviewWindow::eval` y devuelve
/// su resultado como el evento `e2e:result` (permiso `core:event:allow-emit`),
/// que un único listener reparte por id. En Linux se prueba con
/// `SYNCIFY_E2E_PORTABLE_EVAL=1`.
mod portable {
    use serde_json::Value;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;
    use tauri::{Listener, Manager};
    use tokio::sync::oneshot;

    type Pending = Mutex<HashMap<u64, oneshot::Sender<Result<String, String>>>>;

    static PENDING: OnceLock<Pending> = OnceLock::new();
    static LISTENING: OnceLock<()> = OnceLock::new();
    static NEXT: AtomicU64 = AtomicU64::new(1);

    fn pending() -> &'static Pending {
        PENDING.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn ensure_listener(app: &tauri::AppHandle) {
        LISTENING.get_or_init(|| {
            tracing::info!("e2e bridge: eval portable (evento e2e:result)");
            app.listen_any("e2e:result", |event| {
                let Ok(payload) = serde_json::from_str::<Value>(event.payload()) else {
                    return;
                };
                let Some(id) = payload.get("id").and_then(Value::as_u64) else {
                    return;
                };
                let result = if payload.get("ok").and_then(Value::as_bool) == Some(true) {
                    Ok(payload
                        .get("value")
                        .and_then(Value::as_str)
                        .unwrap_or("null")
                        .to_owned())
                } else {
                    Err(payload
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("error sin mensaje")
                        .to_owned())
                };
                if let Some(tx) = pending().lock().ok().and_then(|mut p| p.remove(&id)) {
                    let _ = tx.send(result);
                }
            });
        });
    }

    pub async fn eval(
        window: tauri::WebviewWindow,
        body: String,
        timeout: Duration,
    ) -> Result<Value, String> {
        ensure_listener(window.app_handle());
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        pending()
            .lock()
            .map_err(|_| "registro de evals envenenado".to_string())?
            .insert(id, tx);
        let script = format!(
            "(async () => {{ let r; try {{ const v = await (async () => {{\n{body}\n}})();\n\
             r = {{ ok: true, value: v === undefined ? 'null' : JSON.stringify(v) }}; }}\n\
             catch (e) {{ r = {{ ok: false, error: String((e && e.stack) || e) }}; }}\n\
             window.__TAURI_INTERNALS__.invoke('plugin:event|emit',\n\
             {{ event: 'e2e:result', payload: {{ id: {id}, ...r }} }}); }})();"
        );
        window.eval(&script).map_err(|e| e.to_string())?;
        let outcome = tokio::time::timeout(timeout, rx).await;
        let text = match outcome {
            Ok(Ok(result)) => result?,
            Ok(Err(_)) => return Err("el listener de e2e:result descartó la respuesta".into()),
            Err(_) => {
                if let Ok(mut p) = pending().lock() {
                    p.remove(&id);
                }
                return Err(format!("eval superó {} ms", timeout.as_millis()));
            }
        };
        serde_json::from_str(&text).map_err(|e| format!("resultado no JSON ({e}): {text}"))
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use std::path::PathBuf;
    use std::time::Duration;

    pub async fn screenshot(
        _: tauri::WebviewWindow,
        _: PathBuf,
        _: Duration,
    ) -> Result<(), String> {
        Err("screenshot aún no está implementado en esta plataforma".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_script_returns_json_of_the_body_value() {
        let wrapped = wrap_script("return 1 + 1");
        assert!(wrapped.contains("return 1 + 1"));
        assert!(wrapped.contains("JSON.stringify"));
    }

    #[test]
    fn request_without_args_parses() {
        let req: Request = serde_json::from_str(r#"{"id":3,"token":"t","cmd":"ping"}"#).unwrap();
        assert_eq!(req.cmd, "ping");
        assert!(req.args.is_null());
    }
}

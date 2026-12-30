use std::process::Stdio;
use std::time::Duration;

use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use super::envelope::BridgeEnvelope;
use super::error::BridgeError;

/// A single NDJSON frame emitted by a streaming bridge (`--stream`).
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BridgeStreamFrame {
    Progress {
        current: u64,
        total: u64,
        #[serde(default)]
        message: Option<String>,
    },
    Track {
        track: serde_json::Value,
    },
    Summary {
        success: bool,
        #[serde(default)]
        data: Option<serde_json::Value>,
        #[serde(default)]
        error: Option<String>,
    },
    Error {
        #[serde(default)]
        error: Option<String>,
    },
}

/// Presupuesto de una llamada a un puente.
///
/// El timeout es obligatorio a propósito: cada call site declara cuánto puede
/// tardar su puente y ningún sitio nuevo hereda en silencio un valor pensado
/// para otro. `stdin` solo lo usa el refresco de credenciales de auth.
pub struct CallOptions<'a> {
    pub timeout: Duration,
    pub stdin: Option<&'a [u8]>,
}

impl<'a> CallOptions<'a> {
    pub fn with_timeout(timeout: Duration) -> Self {
        Self {
            timeout,
            stdin: None,
        }
    }
}

/// Presupuesto para escribir la carga de stdin antes de cerrar el pipe.
pub const STDIN_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// S222/Q6: a partir de aquí una captura deja `warn` (que sobrevive a
/// `RUST_LOG=info`, el nivel de `prueba-limpia.sh`). Una captura normal
/// (arranque de Python + HTTP del proveedor) va por debajo del segundo; varios
/// segundos por captura es la firma de tormenta que congelaba el runtime.
const SLOW_CAPTURE_WARN_MS: u64 = 2_000;

/// Salida cruda de un puente: para los call sites que interpretan su propio
/// payload (auth tiene su envelope histórico con campos extra).
#[derive(Debug)]
pub struct RawBridgeOutput {
    pub stdout: String,
    pub stderr: String,
    pub status: std::process::ExitStatus,
}

impl RawBridgeOutput {
    pub fn exit_ok(&self) -> bool {
        self.status.success()
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.status.code()
    }
}

/// Cliente único para lanzar los puentes Python.
///
/// Resuelve intérprete, directorio de scripts y entorno por llamada, igual que
/// hacían los tres lanzadores anteriores, y fija el entorno Python compartido
/// (UTF-8, unbuffered, PYTHONPATH) con `cmd_utils::create_python_tokio_command`.
/// `script` es un nombre dentro de `scripts/`; una ruta absoluta también vale
/// (los tests escriben fixtures en un directorio temporal).
pub struct BridgeClient;

impl BridgeClient {
    async fn spawn_bridge(
        script: &str,
        args: &[&str],
        options: &CallOptions<'_>,
    ) -> Result<tokio::process::Child, BridgeError> {
        let project_root = crate::commands::get_project_root();
        let python_cmd = crate::commands::get_python_executable();
        let scripts_dir = crate::cmd_utils::find_scripts_dir(&project_root);
        let script_path = scripts_dir.join(script);

        tracing::debug!(
            "Running bridge: {} {:?} (cwd: {:?})",
            script,
            args,
            project_root
        );

        let mut cmd =
            crate::cmd_utils::create_python_tokio_command(&python_cmd, Some(scripts_dir.as_path()));
        cmd.arg(&script_path);
        for arg in args {
            cmd.arg(arg);
        }
        // El contrato anterior corría con cwd=project_root; el helper fija
        // cwd=scripts para PYTHONPATH: se sobreescribe aquí (el último
        // current_dir gana) para no cambiar la resolución de rutas.
        cmd.current_dir(&project_root);
        cmd.kill_on_drop(true);
        match options.stdin {
            Some(_) => {
                cmd.stdin(Stdio::piped());
            }
            None => {
                cmd.stdin(Stdio::null());
            }
        }
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let mut child = cmd.spawn().map_err(|e| BridgeError::Spawn {
            script: script.to_string(),
            source: e,
        })?;

        if let Some(payload) = options.stdin {
            let Some(mut stdin) = child.stdin.take() else {
                return Err(BridgeError::StdinWrite {
                    script: script.to_string(),
                    source: std::io::Error::other("stdin pipe unavailable"),
                });
            };
            tokio::time::timeout(STDIN_WRITE_TIMEOUT, stdin.write_all(payload))
                .await
                .map_err(|_| BridgeError::StdinTimeout {
                    script: script.to_string(),
                })?
                .map_err(|e| BridgeError::StdinWrite {
                    script: script.to_string(),
                    source: e,
                })?;
            let _ = stdin.flush().await;
            drop(stdin); // EOF para el hijo
        }

        Ok(child)
    }

    /// Lanza el puente y devuelve su salida decodificada, sin interpretarla.
    pub async fn capture(
        script: &str,
        args: &[&str],
        options: CallOptions<'_>,
    ) -> Result<RawBridgeOutput, BridgeError> {
        let capture_start = std::time::Instant::now();
        let child = Self::spawn_bridge(script, args, &options).await?;

        let output = tokio::time::timeout(options.timeout, child.wait_with_output())
            .await
            .map_err(|_| BridgeError::Timeout {
                script: script.to_string(),
                timeout: options.timeout,
            })?
            .map_err(|e| BridgeError::Wait {
                script: script.to_string(),
                source: e,
            })?;

        let capture_elapsed_ms = capture_start.elapsed().as_millis() as u64;
        tracing::debug!(
            script = %script,
            elapsed_ms = capture_elapsed_ms,
            "S222: bridge capture completado"
        );
        if capture_elapsed_ms >= SLOW_CAPTURE_WARN_MS {
            tracing::warn!(
                script = %script,
                elapsed_ms = capture_elapsed_ms,
                "S222: bridge capture lento"
            );
        }
        Ok(RawBridgeOutput {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            status: output.status,
        })
    }

    /// Lanza un puente en modo streaming NDJSON y lee stdout línea a línea con
    /// `BufReader`, aplicando `options.timeout` como timeout de inactividad por línea.
    pub async fn call_stream<F>(
        script: &str,
        args: &[&str],
        options: CallOptions<'_>,
        mut on_frame: F,
    ) -> Result<BridgeEnvelope<serde_json::Value>, BridgeError>
    where
        F: FnMut(&BridgeStreamFrame),
    {
        let stream_start = std::time::Instant::now();
        let mut child = Self::spawn_bridge(script, args, &options).await?;

        let stdout = child.stdout.take().ok_or_else(|| BridgeError::Wait {
            script: script.to_string(),
            source: std::io::Error::other("stdout pipe unavailable"),
        })?;
        let stderr = child.stderr.take();

        let stderr_task = tokio::spawn(async move {
            let mut buf = Vec::new();
            if let Some(mut err_pipe) = stderr {
                let _ = err_pipe.read_to_end(&mut buf).await;
            }
            String::from_utf8_lossy(&buf).into_owned()
        });

        let mut lines = BufReader::new(stdout).lines();
        let mut streamed_tracks: Vec<serde_json::Value> = Vec::new();
        let mut final_envelope: Option<BridgeEnvelope<serde_json::Value>> = None;

        loop {
            let maybe_line = tokio::time::timeout(options.timeout, lines.next_line())
                .await
                .map_err(|_| BridgeError::Timeout {
                    script: script.to_string(),
                    timeout: options.timeout,
                })?
                .map_err(|e| BridgeError::Wait {
                    script: script.to_string(),
                    source: e,
                })?;

            let Some(line) = maybe_line else {
                break;
            };
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }

            let frame = match serde_json::from_str::<BridgeStreamFrame>(trimmed) {
                Ok(frame) => frame,
                Err(_) => {
                    drop(lines);
                    drop(child);
                    let raw_stderr = stderr_task.await.unwrap_or_default();
                    let trimmed_stderr = raw_stderr.trim().to_string();
                    if !trimmed_stderr.is_empty() {
                        tracing::warn!("Bridge {} stderr: {}", script, trimmed_stderr);
                    }
                    return Err(BridgeError::Parse {
                        script: script.to_string(),
                        stdout: trimmed.to_string(),
                        stderr: trimmed_stderr,
                    });
                }
            };

            on_frame(&frame);

            match frame {
                BridgeStreamFrame::Progress { .. } => {}
                BridgeStreamFrame::Track { track } => {
                    streamed_tracks.push(track);
                }
                BridgeStreamFrame::Summary {
                    success,
                    data,
                    error,
                } => {
                    final_envelope = Some(BridgeEnvelope {
                        success,
                        data,
                        error,
                    });
                }
                BridgeStreamFrame::Error { error } => {
                    final_envelope = Some(BridgeEnvelope {
                        success: false,
                        data: None,
                        error,
                    });
                }
            }
        }

        drop(lines);
        let status = tokio::time::timeout(options.timeout, child.wait())
            .await
            .map_err(|_| BridgeError::Timeout {
                script: script.to_string(),
                timeout: options.timeout,
            })?
            .map_err(|e| BridgeError::Wait {
                script: script.to_string(),
                source: e,
            })?;

        let raw_stderr = stderr_task.await.unwrap_or_default();
        let trimmed_stderr = raw_stderr.trim();
        if !trimmed_stderr.is_empty() {
            tracing::warn!("Bridge {} stderr: {}", script, trimmed_stderr);
        }

        tracing::debug!(
            script = %script,
            elapsed_ms = stream_start.elapsed().as_millis() as u64,
            "bridge stream completed"
        );

        if let Some(mut envelope) = final_envelope {
            if !streamed_tracks.is_empty() {
                if let Some(serde_json::Value::Object(map)) = envelope.data.as_mut() {
                    map.insert(
                        "tracks".to_string(),
                        serde_json::Value::Array(streamed_tracks),
                    );
                }
            }
            return Ok(envelope);
        }

        if !status.success() {
            return Err(BridgeError::ExitFailure {
                script: script.to_string(),
                stderr: trimmed_stderr.to_string(),
                status,
            });
        }

        Err(BridgeError::Parse {
            script: script.to_string(),
            stdout: String::new(),
            stderr: trimmed_stderr.to_string(),
        })
    }

    /// Lanza el puente y deserializa el envelope `{success, data, error}`.
    ///
    /// Semántica heredada del lanzador genérico, byte a byte: se parsea stdout
    /// aunque el exit sea distinto de cero (un fallo de dominio llega con su
    /// envelope y exit 1); solo stdout vacío con exit fallido es `ExitFailure`.
    pub async fn call<T: DeserializeOwned>(
        script: &str,
        args: &[&str],
        options: CallOptions<'_>,
    ) -> Result<BridgeEnvelope<T>, BridgeError> {
        let raw = Self::capture(script, args, options).await?;

        if !raw.stderr.is_empty() {
            tracing::warn!("Bridge {} stderr: {}", script, raw.stderr);
        }

        let trimmed_stdout = raw.stdout.trim();
        let trimmed_stderr = raw.stderr.trim();

        if !raw.exit_ok() && trimmed_stdout.is_empty() {
            return Err(BridgeError::ExitFailure {
                script: script.to_string(),
                stderr: trimmed_stderr.to_string(),
                status: raw.status,
            });
        }

        serde_json::from_str::<BridgeEnvelope<T>>(trimmed_stdout).map_err(|_| BridgeError::Parse {
            script: script.to_string(),
            stdout: trimmed_stdout.to_string(),
            stderr: trimmed_stderr.to_string(),
        })
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use std::io::Write;

    fn write_script(dir: &std::path::Path, name: &str, body: &str) -> String {
        let path = dir.join(name);
        let mut file = std::fs::File::create(&path).expect("create test script");
        file.write_all(body.as_bytes()).expect("write test script");
        path.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn call_stream_parses_progress_track_and_summary_frames() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = write_script(
            dir.path(),
            "stream_ok.py",
            r#"import json
print(json.dumps({"type": "progress", "current": 1, "total": 2, "message": "Scanning 1/2"}), flush=True)
print(json.dumps({"type": "track", "track": {"file_name": "a.mp3", "file_size": 1024}}), flush=True)
print(json.dumps({"type": "track", "track": {"file_name": "b.flac", "file_size": 2048}}), flush=True)
print(json.dumps({"type": "progress", "current": 2, "total": 2, "message": "Scanning 2/2"}), flush=True)
print(json.dumps({"type": "summary", "success": True, "data": {"directory": "/tmp", "total_files": 2, "skipped_small_files": 0, "tracks": [], "errors": None}}), flush=True)
"#,
        );

        let mut progress_events = Vec::new();
        let envelope = BridgeClient::call_stream(
            &path,
            &[],
            CallOptions::with_timeout(Duration::from_secs(10)),
            |frame| {
                if let BridgeStreamFrame::Progress {
                    current,
                    total,
                    message,
                } = frame
                {
                    progress_events.push((*current, *total, message.clone()));
                }
            },
        )
        .await
        .expect("call_stream should succeed");

        assert!(envelope.success);
        assert_eq!(progress_events.len(), 2);
        assert_eq!(progress_events[0].0, 1);
        assert_eq!(progress_events[1].0, 2);

        let data = envelope.data.expect("summary data");
        assert_eq!(data["total_files"], 2);
        let tracks = data["tracks"].as_array().expect("tracks array");
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0]["file_name"], "a.mp3");
        assert_eq!(tracks[1]["file_name"], "b.flac");
    }

    #[tokio::test]
    async fn call_stream_resets_inactivity_timeout_on_each_line_and_times_out_on_stall() {
        let dir = tempfile::tempdir().expect("tempdir");

        // Active stream: 4 frames spaced 500ms apart (~2s total) with a 1.5s inactivity timeout.
        // The first wait also covers starting the interpreter, slow on a loaded Windows runner.
        // Would fail a wall-clock timeout, but succeeds with a per-line inactivity timeout.
        let active_path = write_script(
            dir.path(),
            "stream_active.py",
            r#"import json, time
for i in range(1, 4):
    time.sleep(0.5)
    print(json.dumps({"type": "progress", "current": i, "total": 3, "message": f"{i}/3"}), flush=True)
time.sleep(0.5)
print(json.dumps({"type": "summary", "success": True, "data": {"total_files": 3, "tracks": []}}), flush=True)
"#,
        );

        let mut seen = 0usize;
        let env = BridgeClient::call_stream(
            &active_path,
            &[],
            CallOptions::with_timeout(Duration::from_millis(1500)),
            |frame| {
                if matches!(frame, BridgeStreamFrame::Progress { .. }) {
                    seen += 1;
                }
            },
        )
        .await
        .expect("active stream should not hit inactivity timeout");
        assert!(env.success);
        assert_eq!(seen, 3);

        // Stalled stream: emits one progress line then hangs past inactivity timeout.
        let stall_path = write_script(
            dir.path(),
            "stream_stall.py",
            r#"import json, time
print(json.dumps({"type": "progress", "current": 1, "total": 10}), flush=True)
time.sleep(5)
"#,
        );
        let started = std::time::Instant::now();
        let err = BridgeClient::call_stream(
            &stall_path,
            &[],
            CallOptions::with_timeout(Duration::from_millis(250)),
            |_| {},
        )
        .await
        .expect_err("stalled stream must time out");
        assert!(
            matches!(err, BridgeError::Timeout { .. }),
            "expected Timeout, got {err:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn call_stream_handles_error_frame_and_invalid_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let err_frame_path = write_script(
            dir.path(),
            "stream_err.py",
            r#"import json, sys
print(json.dumps({"type": "error", "success": False, "error": "Directory not found"}), flush=True)
sys.exit(1)
"#,
        );

        let env = BridgeClient::call_stream(
            &err_frame_path,
            &[],
            CallOptions::with_timeout(Duration::from_secs(10)),
            |_| {},
        )
        .await
        .expect("domain error frame should return envelope");
        assert!(!env.success);
        assert_eq!(env.error.as_deref(), Some("Directory not found"));

        let bad_json_path = write_script(
            dir.path(),
            "stream_bad.py",
            "print('not valid json', flush=True)\n",
        );
        let err = BridgeClient::call_stream(
            &bad_json_path,
            &[],
            CallOptions::with_timeout(Duration::from_secs(10)),
            |_| {},
        )
        .await
        .expect_err("invalid JSON frame must fail");
        assert!(
            matches!(err, BridgeError::Parse { .. }),
            "expected Parse, got {err:?}"
        );
    }
}

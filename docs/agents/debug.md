# Depurar un fallo reportado

Guía para el agente que recibe solo la descripción de un problema («la
descarga sale en AAC», «el login se queda colgado») y tiene que llegar a la
raíz. Creada el 2026-11-30 tras la prueba manual del AppImage 0.6.2 (registro
`Errores-Pruebas-2026-11-30.md` de `docs/historico/`, llega con el PR #500;
issues #486–#496).

## 1. Obtener los datos

Dos herramientas. Solo `tools/debug-snapshot.sh` es de **solo lectura** y
redacta correos, tokens, cookies y firmas de URL. `tools/debug-run.sh` arranca
la app real contra el directorio de datos real
(`~/.local/share/com.syncify.app`): aplica migraciones y escribe en la BD
mientras se usa. Reproduce los flujos destructivos (reset, borrados, fusiones)
solo con un directorio de datos desechable, por ejemplo con un `HOME`
temporal. Su `terminal.log` y los logs nativos de `run-<fecha>/` van **sin
redactar**; solo `snapshot/` está redactado.

| Situación | Comando | Resultado |
|---|---|---|
| El fallo se puede reproducir | `tools/debug-run.sh --problem "<descripción>"` (añade `--appimage <ruta>` para probar un binario empaquetado) | Arranca la app con `RUST_LOG=syncify=debug` (todos los crates del workspace), guarda `terminal.log` y los logs nativos en `~/.local/state/syncify-debug/run-<fecha>/` y, al cerrar la app, genera la instantánea en `snapshot/` |
| Solo hay que mirar el estado actual | `tools/debug-snapshot.sh --problem "<descripción>" [--since 3d] [--copy-db]` | Instantánea en `~/.local/state/syncify-debug/<fecha>/` |

La lógica vive en `scripts/debug_snapshot.py` (tests en
`scripts/tests/test_debug_snapshot.py`). Contenido de la instantánea:

- `SUMMARY.md`: problema, titulares y el índice. **Empieza aquí.**
- `environment.md`: distro, kernel, sesión (X11/Wayland), escritorio, GPU,
  WebKitGTK, GStreamer y el commit del checkout.
- `logs.md` y `logs/`: las líneas WARN/ERROR agrupadas por mensaje (con
  recuento y un ejemplo), y la cola redactada de cada log de la ventana.
- `db.md` y `db.json`: migración aplicada, recuentos por tabla, cuentas sin
  credenciales (estado, suscripción, último error de auth), cola por estado y
  por `failure_class`, últimas 30 filas de la cola con calidad
  pedida/entregada, jobs, `sync_runs` y sus errores, journal de operaciones,
  revisiones de identidad y anomalías de álbumes (3+ artistas, stubs vacíos,
  título + artista repetidos).
- `media.md` y `media.json`: censo de las descargas de la ventana: códec, bits,
  frecuencia, tags obligatorios ausentes, portada, letra embebida y sidecar con
  su tipo (`word-synced`, `line-synced`, `plain`) y créditos en las primeras
  líneas.
- `syncify-redacted.db` (con `--copy-db`): copia de la BD con las columnas de
  secretos anuladas y la identidad enmascarada, para consultas ad hoc con
  `sqlite3`. Es la forma de mirar datos reales sin abrir la BD viva.

Reglas: no se versiona ni se pega en un issue (el repo es público) sin
revisarlo; el agente no escribe nunca en `~/.local/share/com.syncify.app`, la
biblioteca ni las descargas (AGENTS.md, «Minas»), y `debug-run.sh` con los
datos reales solo se usa para flujos que no los modifican.

## 2. Del síntoma al código

| Síntoma | Dónde mirar primero | Target de log |
|---|---|---|
| Ventana de login que no cierra, «A login window is already open», login no captado | `src-tauri/src/commands/account_login.rs` (registro de intentos y bucles de captura), `on_window_event` en `src-tauri/src/main.rs`, `src-tauri/src/tray.rs` | `syncify_tauri_lib::commands::account_login` |
| Sesión o suscripción «expirada» | `src-tauri/src/commands/account_refresh.rs`, `src-tauri/src/services/tidal_pipeline.rs`, cuentas en `db.md` (`subscription_status`, `last_auth_error`) | `syncify_tauri_lib::commands::account_refresh` |
| Descarga que no se encola o job incoherente | `src-tauri/src/download/jobs.rs`, `src-tauri/src/commands/enqueue.rs` (`enqueue_downloads`), `src-tauri/src/commands/queue.rs`, `download_jobs` en `db.md` | `syncify_tauri_lib::download` |
| Calidad equivocada (AAC/MP3 en vez de FLAC) | `src-tauri/src/download/orchestrator.rs`, `src-tauri/src/download/qobuz.rs`, `crates/syncify-tidal-downloader/src/lib.rs` (cascada de endpoints y `quality_attempt_sequence`); columnas `requested_quality`/`effective_format` de la cola | `syncify_tidal_downloader`, `syncify_tauri_lib::download::qobuz` |
| Etiquetas, portada o letras de los ficheros | `media.md`; `crates/syncify-flac-writer`, `crates/syncify-lyrics-engine` | `syncify_lyrics_engine` |
| Reproducción: no avanza, se queda en carga, espera entre pistas | `src-tauri/src/services/playback_advance.rs`, `src-tauri/src/services/streaming.rs`, `src-tauri/src/services/stream_cache.rs`, `ui/src/composables/usePlayer.ts` | `syncify_tauri_lib::services::playback_advance`, `syncify_player` |
| Biblioteca vacía, paginación, filas que no cargan | `src-tauri/src/commands/library_query.rs`, `ui/src/composables/useTrackBrowser.ts`, `ui/src/composables/useVirtualWindow.ts`, `ui/src/views/LibraryView.vue` | `syncify_tauri_lib::commands::library_query` |
| Álbumes mezclados, duplicados o sin pistas | `src-tauri/src/import_cache.rs` (`find_album_candidates`), `src-tauri/src/commands/favorites.rs`; anomalías de álbumes en `db.md` | — |
| Reset que deja restos | `perform_reset_database` en `src-tauri/src/commands/library.rs`; recuentos en `db.md` | — |
| Sync: progreso, cortes, reanudación | `src-tauri/src/commands/service.rs` (grande: tests de caracterización antes de tocarlo), `src-tauri/src/sync_scheduler.rs`, `sync_runs` en `db.md` | `syncify_tauri_lib::commands::service` |
| Recuperación tras cierre inesperado | `src-tauri/src/services/operation_recovery.rs`, journal en `db.md` | `syncify_tauri_lib::services::operation_recovery` |
| Lag, ventana negra, modo de render | `src-tauri/src/main.rs` (variables WebKit), `src-tauri/src/webkit_probe/`, `src-tauri/src/commands/composition.rs`; `environment.md` y el veredicto de la sonda en `logs.md` | `syncify_tauri_lib::webkit_probe` |

## 3. Trampas conocidas (2026-11-30)

- **Logs incompletos.** El filtro por defecto (`effective_target_filter` en
  `src-tauri/src/services/logging.rs`) deja en INFO solo `syncify_tauri*`; el
  resto de crates del workspace queda en WARN. Para ver qué respondió cada
  endpoint de Tidal hay que lanzar con `tools/debug-run.sh`, que fija
  `RUST_LOG=syncify=debug`. #506 cambia el valor por defecto.
- **Cerrar a bandeja.** Hasta #498, cerrar cualquier ventana (también las de
  login) la oculta en vez de destruirla.
- **Modo de render.** `main.rs` ya no fuerza siempre el camino sin aceleración:
  la política decide (override de recuperación > preferencia de Settings >
  sonda) y por defecto sigue el camino compatible (#54). Un arranque acelerado
  deja un marcador que se borra cuando la página principal carga.
- **Migraciones al arrancar.** Corren antes de pintar la ventana: un primer
  arranque tras actualizar puede quedarse en negro decenas de segundos.

## 4. De la raíz al arreglo

1. Confirma la hipótesis con datos de la instantánea (línea de log, fila de
   la BD, fichero), no con el relato.
2. Escribe un test que falle con el código actual, sobre BD `:memory:` o una
   copia en un directorio temporal, nunca sobre la BD real.
3. Arregla, anota problemas vecinos de la misma zona y sigue el protocolo de
   PR de `docs/agents/wiki/protocolo-pr.md`.

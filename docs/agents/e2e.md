# Pruebas e2e sobre la app real

Guía para el agente que quiere comprobar un cambio en la app de escritorio sin
que nadie la abra: arrancarla, hacer clic, leer lo que pinta, capturar la
ventana y mirar la BD. Creada el 2026-12-01.

## Ejecutar

```bash
tools/e2e.sh                      # compila con --features e2e y corre todos los escenarios
tools/e2e.sh --tag smoke          # los que corren en cada PR
tools/e2e.sh navigate_all_views   # uno concreto
tools/e2e.sh --no-build --list
```

Cada escenario arranca la app en una sesión aislada (`scripts/e2e/session.py`):

- HOME y XDG_* desechables;
- Xvfb;
- un bus D-Bus privado que no activa servicios del sistema;
- un namespace sin red (`--online` lo quita).

No toca `~/.local/share/com.syncify.app`, la biblioteca, el audio ni el
escritorio del usuario. `session.launch()` no devuelve hasta que la splash de
arranque se retira: mientras siga el overlay, la barra lateral está en el DOM
pero tapada, y la navegación de inicio de la app (cero cuentas → `/accounts`)
puede pisar la primera navegación del escenario (#592). En un perfil
sin cuentas también salta el asistente de bienvenida, que tapa toda la app;
`session.onboarding_shown` dice si salió. El informe `REPORT.md`
queda en el directorio de salida (por defecto
`~/.cache/syncify-e2e/<fecha>/`). Por cada escenario hay:

- capturas numeradas;
- `terminal.log` y `logs/`;
- si falló: `traceback.txt`, `failure-dom.txt`, `failure-route.txt`, la
  captura del fallo, la instantánea de `scripts/debug_snapshot.py` en
  `snapshot/` y el árbol `sandbox/` con la BD tal como quedó.

Las pruebas son deterministas: asserts, logs y medidas, sin un modelo en el
bucle. Un agente las lanza y lee la última línea; solo abre `REPORT.md` y los
artefactos si algo falló.

CI: `.github/workflows/e2e.yml` emite `E2E (Linux · Xvfb · sin red)` y
`E2E (Windows · WebView2)` como checks requeridos en `main` (`strict=true`).
El job `changed` (`scripts/ci/e2e_scope.py`) corre `smoke` cuando el PR toca
código de la app o `scripts/e2e/` (todo cada noche y en `push` a `main`), y
cierra ambos jobs en verde rápido sin compilar cuando el PR no toca esas rutas.
Sube los artefactos al ejecutar escenarios.

## Cómo funciona

`src-tauri/src/e2e_bridge.rs` solo existe con la feature `e2e`, que release no
activa. Además, solo arranca si el entorno trae `SYNCIFY_E2E_TOKEN`. Escucha en
loopback un protocolo de líneas JSON con estos comandos:

| Comando | Qué hace |
|---|---|
| `ping` | Responde el protocolo y el PID |
| `windows` | Lista las ventanas |
| `eval` | Ejecuta el cuerpo de una función async en la vista web; el valor vuelve como JSON y una excepción vuelve como error |
| `screenshot` | Guarda un PNG de la vista web, tomado por WebKit |
| `set_size` | Cambia el tamaño de la ventana |
| `quit` | Cierra la app |

Hoy `eval` y `screenshot` solo están en Linux. No se registra ningún comando
IPC ni evento, así que las puertas de `dead_commands_hygiene_test.rs` y de
simetría de eventos no lo ven.

`scripts/e2e/client.py` envuelve el protocolo. Cada `eval` lleva delante
`scripts/e2e/dom.js`, que instala `window.__e2e` con:

- búsqueda por selector o por texto visible;
- clic, escritura y teclas;
- errores de consola;
- `layoutIssues()`: desbordes de la ventana, texto recortado y controles
  tapados por otro elemento en su centro.

## Maquetación y diff visual

Hay dos comprobaciones visuales y ninguna necesita a una persona ni a un
modelo.

- **`layout_responsive`**: recorre todas las vistas a 1280×800, 1600×1000 y
  1920×1080 y falla con cualquiera de estos problemas geométricos:
  - un control cuyo centro pertenece a otro elemento, incluso después de
    desplazarlo a la vista;
  - un elemento que sale de la ventana sin un contenedor con scroll;
  - scroll horizontal en la página;
  - un icono de Material Symbols sin glifo en la fuente.

  El texto recortado sin elipsis queda en `layout.json` como aviso.
- **`--baseline <ejecución anterior>`**: compara cada captura con la del mismo
  nombre (`scripts/e2e/visual_diff.py`, `compare -metric AE` de ImageMagick).
  Escribe una imagen de diferencias y el informe `VISUAL.md` (en la carpeta `visual-diff` de la salida), y falla si una
  captura cambia más del umbral (0,5 % por defecto). Antes de cada captura se
  congelan las animaciones. Solo es fiable entre ejecuciones de la misma
  máquina y con el mismo tamaño de ventana.

  ```bash
  git stash; tools/e2e.sh --tag visual --out /tmp/antes; git stash pop
  tools/e2e.sh --tag visual --baseline /tmp/antes   # ¿mi cambio tocó otras vistas?
  ```

## Audio

Un escenario con `AUDIO = True` arranca, dentro de la sesión, un PipeWire y un
WirePlumber propios (`scripts/e2e/audio.py`):

- tienen un único sink nulo y ningún monitor de hardware;
- la app suena ahí (rodio → ALSA → pipewire-alsa) y nada llega a los altavoces
  ni al audio del usuario;
- `session.audio.start_recording()` graba el monitor del sink;
- `audio.analyze()` devuelve la línea de tiempo de tonos y silencios (Goertzel
  en ventanas de 20 ms).

Las pistas son FLAC sintéticos de un tono cada una
(`audio.make_tone_flac`) y se siembran ya descargadas con
`fixtures.seed_local_library`. Así se mide lo que antes solo comprobaba quien
escuchaba:

- qué pista sonó y en qué orden;
- la latencia de arranque;
- el hueco entre pistas;
- si una pausa calla la salida y si al reanudar se pierde o repite audio.

`audio_playback` deja sus medidas en `audio.json`.

## MPRIS y bandeja

Usan el D-Bus privado de la sesión y `scripts/e2e/desktop.py` (jeepney, en
`scripts/e2e/requirements.in`; `tools/e2e.sh` lo instala si falta).

- **`mpris_control`**: comprueba que `org.mpris.MediaPlayer2.syncify` publica
  estado y metadatos, y que `Pause`, `Play` y `Next` desde fuera mandan sobre
  el audio grabado y sobre la UI. Es el contrato que usan las teclas
  multimedia: la app no las captura, el escritorio las traduce a MPRIS.
- **`tray_menu`** (`DESKTOP = True`): la sesión arranca un
  StatusNotifierWatcher falso antes que la app, en el papel de plasmashell.
  El escenario comprueba:
  - que el icono se registra;
  - qué ofrece su menú (com.canonical.dbusmenu);
  - que cerrar la ventana la oculta sin terminar la app y «Open Syncify» la
    devuelve;
  - que «Quit Syncify» sale con código 0.

Lo que queda fuera es cómo dibuja la bandeja un escritorio concreto y si las
teclas físicas llegan al demonio del escritorio. Eso va en la lista de
comprobaciones por release.

## Rendimiento

Los escenarios con `PERF = True` dejan `perf.json`: métrica → valor, donde
menos es mejor. Las unidades van en el sufijo: `_ms`, `_s`, `_mb`.

- **`perf_startup`**: primer arranque con BD nueva, mediana de tres arranques
  en caliente y memoria en reposo (RSS de la app y de sus procesos de WebKit).
- **`perf_library_20k`**: biblioteca sintética de 20 000 pistas
  (`fixtures.seed_bulk_library`). Mide:
  - primeras filas de Library;
  - scroll hasta el final;
  - filtro;
  - vistas Albums y Artists;
  - memoria después de recorrerlo todo.

  Los tiempos se toman dentro de la página (`App.measure`: `performance.now()`
  hasta que la condición se cumple y el frame siguiente está pintado), así
  que no incluyen viajes por el puente.

- **`perf_ui_jank`** (#753): tirones con descargas activas. Con la cola
  pausada y tres filas `downloading`, emite `syncify:download_progress` al ritmo
  del backend (3 descargas × 4 Hz) y mide en Downloads y en Ajustes → Backup el
  retraso de un temporizador de 10 ms (lo que tarda en atenderse una pulsación),
  el hueco entre fotogramas y el coste por paso de scroll. Corre en la ruta de
  pintado por CPU (`render-lite`), la del reporte. Con 30 000 pistas:
  el paso de scroll medía 148 ms y quedó en 29 ms al quitar las sombras de
  Tailwind en `render-lite`. Etiqueta `perf`, no `smoke`.

Hay dos puertas, las dos deterministas:

1. **Presupuestos** (`scripts/e2e/perf_budgets.json`): un techo absoluto por
   métrica, unas 3 veces lo medido en Gallifrey. Lo comprueba el runner en
   cada PR (son `smoke`). Atrapa regresiones grandes (una consulta sin índice,
   un render sin virtualizar), no ruido. Subir un presupuesto exige explicar
   por qué en el PR.
2. **`--baseline`**: compara cada métrica con la de una ejecución anterior y
   señala lo que empeora más de un 30 % y además más de un mínimo absoluto
   (50 ms, 0,25 s, 25 MB). Escribe `PERF.md` y falla si hay regresiones.

   ```bash
   git stash; tools/e2e.sh --tag perf --out /tmp/antes; git stash pop
   tools/e2e.sh --tag perf --baseline /tmp/antes
   ```

Dos ejecuciones seguidas en Gallifrey varían menos de un 5 % en las métricas
que pasan de 100 ms.

## Accesibilidad y teclado

- **`accessibility_views`**: ejecuta axe-core (devDependency de `ui/`, versión
  fijada) con las reglas WCAG 2.1 A/AA en cada vista. `scripts/e2e/a11y_baseline.json`
  es un techo que solo baja: una regla nueva o más nodos de los que había en
  una vista hacen fallar el escenario.

  Cuando algo mejora, el escenario lo dice en `a11y-better.txt` y el techo se
  baja con `cd scripts && python -m e2e.a11y --lower-baseline <ruta absoluta de la ejecución>`, que nunca sube
  una cifra. Se cuentan elementos distintos, no nodos: N filas iguales de una
  lista son un solo defecto. Al adoptarlo (2026-12-01) quedan 43 elementos
  con `color-contrast` en las 12 vistas y 1 con `scrollable-region-focusable`.
- **`keyboard_shortcuts`**: comprueba que Ctrl+1…8 llevan a su vista, que «?»
  abre la ayuda y Escape la cierra, y que Ctrl+K deja el foco en el campo de
  búsqueda.

  Las teclas son eventos sintéticos: el recorrido con Tab del navegador
  (acción por defecto de un evento de confianza) no se prueba así.

## Fallos duros

Etiqueta `failures`: corren cada noche, salvo `crash_recovery_queue` y
`disk_full`, que van también en `smoke`.

| Escenario | Qué provoca | Qué exige |
|---|---|---|
| `crash_recovery_queue` | Arranque con descargas en `downloading` y un journal abierto, y una fila corrupta que apunta a un fichero de la biblioteca | Ninguna fila queda colgada, el journal se cierra y **no se borra nada fuera del staging** |
| `recovery_no_freeze` | Recuperación de una cola grande (120 filas, 340 ficheros de staging, FIFO que retiene `open()`) mientras suena un álbum, con `TOKIO_WORKER_THREADS=1` | El hueco máximo entre `player:tick` es < 2 s, el audio grabado sigue y la recuperación termina limpia (#222) |
| `redownload_offline_local_kept` | «Re-download» de una pista ya descargada sin red ni credenciales | La fila y el fichero de `downloads` sobreviven y `player_load_track` sigue sonando en local (#563) |
| `kill9_mid_write` | SIGKILL en mitad de `reset_database` sobre 20 000 pistas | `integrity_check` ok; la operación quedó entera o no quedó |
| `db_locked_at_start` | Otro proceso con `BEGIN EXCLUSIVE` 8 s durante el arranque | La app espera y funciona al liberarse |
| `db_corrupt_at_start` | Páginas de la BD sobrescritas | La app no se cae en silencio y conserva el fichero (#559) |
| `disk_full` | Carpeta de datos en un tmpfs lleno (`DATA_TMPFS_KB`; `tools/e2e.sh` corre bajo `unshare -rnm`) | Avisa del disco lleno con la ruta de la BD, sale con 0 y la BD queda intacta (#559) |
| `second_instance` | Otra instancia sobre el mismo perfil | No quedan dos procesos escribiendo la misma BD (#560) |

`KNOWN_ISSUE = "#NNN"` marca un escenario cuyo fallo tiene issue abierto:

- el informe lo muestra como `xfail` (🟡) y no tumba la ejecución;
- si empieza a pasar sale `xpass`, que sí la tumba, para quitar la marca y
  cerrar el issue.

## Exploración

`scripts/e2e/explore.py` encadena acciones válidas y vigila que nada se
rompa. El que elige la acción y el que juzga son piezas distintas.

- **Quién elige**:
  - `explore_random` (etiqueta `explore`, cada noche): aleatorio con semilla
    (`SYNCIFY_EXPLORE_SEED`; por defecto la fecha). 150 acciones;
  - `explore_jev` (`explore-jev`): Jev (`jev-act`) recorre objetivos con
    sentido, del tipo «abre un álbum y reprodúcelo».
    - Ruta única: OpenCode System One con `jev-1.13-free`
      (`scripts/jev_systemone.py`), coste 0. Recibe solo rutas y etiquetas de
      la UI del sandbox.
    - Clave: `OPENCODE_API_KEY` o `~/.config/opencode/oc_key.txt`. Sin clave,
      o con `SYNCIFY_JEV_DISABLE=1`, el escenario se salta.
    - Un fallo del servicio o una elección sin confianza cierran ese objetivo
      como needs_review (`jev.json`), sin caer a otro elector.
- **Qué ve**: solo los controles a la vista y sin tapar. Nunca pulsa nada que
  borre, reinicie, desconecte o salga (`DENY`), ni enlaces externos.
- **Quién juzga**: el oráculo determinista de siempre, nunca el que elige.
  Cuenta como fallo un error nuevo en la consola o en el log (ERROR/pánico),
  la app caída o la UI colgada.

  No cuentan los fallos de comando que el sandbox provoca a propósito
  (`EXPECTED_COMMAND_ERRORS`: cuenta sin credenciales, sin red, clave opcional
  sin configurar).
- **Hallazgos conocidos**: `scripts/e2e/explore_known.json` asocia una regex
  a un issue abierto. Al coincidir se anota y la exploración sigue; algo nuevo
  la detiene. La entrada se quita al cerrar el issue.
- **Repetición**: cada paso queda en `trace.json`. Ante un fallo nuevo se
  escribe `replay.py`, un escenario que repite la traza sin elegir nada: base
  de la regresión.

Primera ronda (2026-12-01, 13 semillas). El explorador encontró:

- un pánico al cancelar un login web (arreglado en `read_cookies`);
- `previous()` sin pista cargada (arreglado);
- #563, #564, #565 y #566.

## Escribir un escenario

Un módulo en `scripts/e2e/scenarios/` con:

```python
"""Qué comprueba, en una línea (sale en el informe)."""
TAGS = {"smoke"}                      # smoke entra en cada PR

def seed(session):                    # opcional: BD antes del primer arranque
    fixtures.build_db(session.db_path, "v0.6.0")   # esquema de un tag + upgrade real

def run(session, app):
    app.click(selector="nav a[href='/library']")
    app.wait_route("/library")
    app.wait_text("Upgrade Probe One")
    app.screenshot("library")
    assert ...
```

Para arranques que se detienen antes de crear el puente (p. ej. el diálogo
nativo de BD dañada, #559), declara `UNBRIDGED = True` (solo Linux); `run`
recibe `app=None` y observa el proceso, su log y los ficheros:

```python
"""Qué comprueba sin puente e2e (solo Linux)."""
TAGS = {"failures"}
PLATFORMS = {"linux"}
UNBRIDGED = True

def run(session, app):
    assert app is None
    assert session.app_running()
    assert ...
```

- `session.restart()` cierra y reabre la app sobre el mismo HOME.
- `session.db_path` permite leer la BD (ábrela en solo lectura mientras la app
  vive).
- `fixtures.insert(conn, tabla, valores)` rellena las columnas obligatorias que
  el escenario no nombra.

El escenario falla con un `assert` o un `StepFailure`, con cualquier error en
la consola de la vista web o con cualquier línea ERROR/panic del log de la app.
Si una línea ERROR es la conducta esperada, el escenario la declara en
`ALLOWED_LOG_ERRORS` con una regex y un comentario que diga por qué.

## Reproducir un fallo reportado

1. Traduce el informe del humano a un escenario. Siembra el estado en `seed` y
   escribe los pasos en `run`, con el `assert` que hoy falla.
2. `tools/e2e.sh <escenario>` lo reproduce. Los artefactos del fallo son el
   punto de partida de `docs/agents/debug.md` §2.
3. Arregla y repite hasta que pase. El escenario se queda como regresión.

## Límites

- **Clics sintéticos.** `dom.js` despacha los eventos en JS (`isTrusted` es
  falso). Un manejador que exija un evento de confianza no se prueba así.
- **Diálogos nativos.** Los de GTK (elegir carpeta) no se manejan desde el
  puente: siembra el ajuste en la BD.
- **Windows**: `eval` va por el camino portable del puente. El script corre
  con `WebviewWindow::eval` y su valor vuelve como el evento `e2e:result`; en
  Linux se prueba con `SYNCIFY_E2E_PORTABLE_EVAL=1`.
  - No hay capturas todavía: `App.screenshot` devuelve `None` y el escenario
    sigue.
  - No hay HOME desechable, porque Tauri resuelve la carpeta con
    `SHGetKnownFolderPath`: la sesión borra `%LOCALAPPDATA%\com.syncify.app`
    y por eso solo corre en CI o con `SYNCIFY_E2E_ALLOW_REAL_PROFILE=1`.
  - Los escenarios que dependen de Linux lo declaran con `PLATFORMS = {"linux"}`
    y fuera se saltan. Por qué, con cada uno:

    | Motivo | Escenarios |
    |---|---|
    | Audio en un PipeWire privado | `audio_playback`, `fullscreen_player`, `mpris_control` (y D-Bus), `recovery_no_freeze` (y `os.mkfifo`), `redownload_offline_local_kept` |
    | D-Bus de escritorio (StatusNotifierItem) | `tray_menu` |
    | Diálogo GTK conducido por X11 | `db_corrupt_at_start`, `db_migration_failed_at_start`, `disk_full` (y tmpfs en un namespace de montaje), `dashboard_export_cancel_no_file` |
    | Sin HOME desechable en Windows | `db_locked_at_start`, `kill9_mid_write`, `second_instance` |
    | Ventanas bajo Xvfb o motor WebKitGTK | `login_window_front`, `login_provider_windows` |
    | FLAC sintéticos con el ffmpeg del sistema | `crash_recovery_queue` |
    | BD escrita desde fuera con la app abierta | `library_rows_during_reload` |
    | Medidas por `/proc`, captura o pintado por CPU | `perf_library_20k`, `perf_startup`, `perf_ui_jank`, `downloads_view_idle_cost` |
    | No corren en CI (datos locales o nocturno del mantenedor) | `library_real_data`, `explore_random`, `explore_jev` |

    Esos recorridos no están cubiertos en Windows: su CI solo prueba los demás.
  - El job `windows` de `.github/workflows/e2e.yml` corre como la pata Windows
    de CI (`scripts/ci/e2e_scope.py`): en `main`, cada noche, a mano y en PRs
    con base `main` (terminando en verde rápido si no hay cambios de app/e2e).
- **Pendiente**: la prueba nocturna contra servicios reales.

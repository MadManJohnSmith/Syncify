# Guía de ejecución del checklist de salida de beta

Acompaña a [CHECKLIST_SALIDA_BETA.md](CHECKLIST_SALIDA_BETA.md) sin cambiar su
contenido: el checklist decide qué se comprueba y esta guía dice cómo. El
criterio y la congelación están en
[ADR-0002, enmienda 2026-12-02](adr/0002-alcance-beta.md).

La recorre el propietario en su escritorio sobre una candidata compilada
(AppImage). Un punto que falla y **rompe un recorrido** es un bloqueante del
milestone «Beta exit»; cualquier otra observación se abre como issue
`post-beta` y no frena la candidata.

## 0. Preparación de la sesión

1. **Anota la candidata antes de empezar.** En la cabecera del checklist:
   commit (`git rev-parse --short HEAD`) o nombre del AppImage, y la fecha.
   Cada punto que falla debe llevar esa misma referencia.
2. **Arranca con captura de logs.** Desde el repo:

   ```bash
   tools/prueba-limpia.sh
   ```

   Deja `terminal-<fecha>.log` y los logs nativos en
   `~/.local/state/syncify-manual-test/`, con `RUST_LOG=info` y
   `RUST_BACKTRACE=1`. Cerrar la app termina la captura. No compartas ni
   versiones esos logs: pueden contener cuentas y biblioteca.
3. **Si algo falla, saca una instantánea** (solo lectura, redactada):

   ```bash
   tools/debug-snapshot.sh --problem "<qué falló>" [--since 3d] [--copy-db]
   ```

   Empieza por `SUMMARY.md`; los detalles de `logs.md`, `db.md`, `media.md` y
   sus JSON están documentados en [docs/agents/debug.md](agents/debug.md) §1.
4. **Si hace falta reproducir con más traza:**

   ```bash
   tools/debug-run.sh --problem "<qué falló>"
   ```

   Arranca la app real con `RUST_LOG=syncify=debug` y deja la instantánea al
   cerrar. Su `terminal.log` y los logs de `run-<fecha>/` van **sin redactar**;
   solo `snapshot/` está redactado. No lo uses para flujos destructivos sobre
   los datos reales.
5. **Cuentas reales.** Usa solo cuentas propias. La lectura (ver estado,
   suscripción, contadores) es libre. Cualquier escritura sobre una cuenta
   (conectar, desconectar, reconectar, lanzar sync o descarga) la ejecuta el
   propietario o requiere su **OK explícito** antes de hacerla.

### Leyenda de evidencia

| Marca | Significado |
|---|---|
| 🤖 **Automático** | Hay un escenario e2e o test en el repo que cubre el mecanismo. El humano solo confirma lo visual. |
| 🤝 **Parcial** | Lo automático cubre una parte (maquetación, contrato, recuperación sintética); lo que queda (cuenta real, audio audible, GUI) es humano. |
| 👤 **Solo humano** | Necesita cuentas reales, audio audible, teclas físicas o juicio visual; no hay e2e que lo sustituya. |

Los escenarios salen de `scripts/e2e/scenarios/` y se lanzan con
`tools/e2e.sh` (detalle en [docs/agents/e2e.md](agents/e2e.md)). Los que
necesitan red o credenciales reales quedan fuera de CI y son precisamente los
que esta guía deja al humano.

### Qué mirar en cada fallo

| Señal | Dónde |
|---|---|
| Error en vivo | `terminal-<fecha>.log` de `tools/prueba-limpia.sh`, pestaña Logs de la app (`ui/src/views/LogsView.vue`) |
| Estado de BD, cuentas, cola | `db.md` / `db.json` de la instantánea |
| Calidad, tags, portada, letra del fichero | `media.md` / `media.json` de la instantánea |
| Árbol de síntoma → código | [docs/agents/debug.md](agents/debug.md) §2 |

### Cómo abrir el issue

En `MadManJohnSmith/Syncify` (GitHub Issues). Incluye: candidata y fecha,
sección y punto del checklist, esperado/obtenido, captura, y el fragmento
relevante del log o el `SUMMARY.md` **revisado** (el repo es público).
Milestone **«Beta exit»** si rompe el recorrido; si no, etiqueta `post-beta`.

---

## 1. Conectar las cuentas

Pantalla: **Accounts** en la barra lateral → cabecera «Import & Connections»
(`ui/src/views/AccountsView.vue`). «Add Connection» abre «Connect New Service»
(`ui/src/components/ServiceConnectionModal.vue`); cada tarjeta de servicio
tiene su botón «Connect».

Precondiciones: red; cuenta propia; para Tidal, un navegador de sistema.

### 1.1 Spotify: conectar; la tarjeta queda «Connected»

- **Evidencia:** 👤 Solo humano (el login real no se automatiza).
- **Pasos:** Accounts → «Add Connection» → «Spotify» (o «Connect» en la
  tarjeta de Spotify) → completa el login → vuelve a la app.
- **Esperado:** el pill de la tarjeta dice **«Connected»** y aparece el bloque
  de estadísticas («Total Imported», «Playlists», «Favorites», «Last synced»).
- **Anotar/mirar:** estado de la tarjeta; si falla, `terminal-<fecha>.log` y
  `db.md` (cuentas, `last_auth_error`).
- **Si falla:** issue con milestone «Beta exit» si impide conectar; si el login
  funciona pero un detalle visual no, `post-beta`.

### 1.2 Qobuz: conectar; «Connected» y la suscripción se ve tal cual

- **Evidencia:** 🤝 Parcial. `login_window_front.py` (#599/#600) cubre que la
  webview de login de Qobuz abre al frente y el eco del token llega al título
  nativo. El estado real de la cuenta y la suscripción son humanos.
- **Pasos:** Accounts → «Connect» en la tarjeta de Qobuz → completa el login.
- **Esperado:** pill **«Connected»**; en la fila de la cuenta aparece la línea
  de suscripción (`account-subscription-<id>`) con el estado que devuelve el
  backend, sin inventar fecha si no hay fila. Si la cuenta no tiene streaming,
  debe verse el aviso «No streaming on this plan — downloads may be 30-second
  previews».
- **Anotar/mirar:** texto de suscripción y aviso; `db.md` (suscripción, último
  error de auth).
- **Si falla:** igual que 1.1; un login que no cierra o no se capta es
  bloqueante (ver [docs/agents/debug.md](agents/debug.md) §2).

### 1.3 Tidal: conectar (navegador del sistema y pegar la dirección final)

- **Evidencia:** 👤 Solo humano.
- **Pasos:** Accounts → «Connect» en Tidal. Se abre el navegador; tras el
  login aterrizas en una página «Page not found» (es esperado). Copia esa
  dirección (empieza por `https://tidal.com/android/login/auth`) y pégala en el
  campo «Address after signing in» → «Finish». El bloque se guía por el texto
  de la propia tarjeta.
- **Esperado:** la tarjeta queda **«Connected»**. Para una segunda cuenta,
  ábrela en ventana privada.
- **Anotar/mirar:** dirección pegada (sin el `code`), error del campo, log de
  `account_login`.
- **Si falla:** si no se puede completar el login, bloqueante; si solo es un
  texto confuso, `post-beta`.

### 1.4 Desconectar y volver a conectar: los botones responden («Working…»)

- **Evidencia:** 👤 Solo humano (usa una cuenta real).
- **Pasos:** en la fila de cuenta, «Disconnect» → confirma → «Reconnect» (o
  «Connect» en la tarjeta).
- **Esperado:** mientras la operación corre, la fila muestra **«Working…»** y
  las acciones quedan deshabilitadas; al terminar, la cuenta vuelve a
  «Active»/«Connected».
- **Anotar/mirar:** que «Working…» aparezca y desaparezca; que no queden dos
  filas de la misma cuenta; `db.md` (cuentas duplicadas o sin credenciales).
- **Si falla:** si un botón no responde o duplica la cuenta, bloqueante.

---

## 2. Sincronizar la biblioteca

Pantalla: Accounts (botón **«Sync»** de cada tarjeta, que pasa a
**«Syncing...»**) y la barra de estado inferior **«Background Processes»**
(`ui/src/components/StatusBar.vue`).

Precondiciones: cuentas conectadas; red.

### 2.1 Sync de cada cuenta termina sin error y los contadores suben

- **Evidencia:** 🤝 Parcial. `library_rows_during_reload.py` (#266) cubre que
  una recarga durante la importación no deja la lista en la primera página;
  `upgrade_from_v0_6_0.py` cubre una BD con biblioteca que migra sin perder
  filas. El sync contra proveedores reales es humano.
- **Pasos:** una cuenta → «Sync» → espera a que termine. Repite por cuenta.
- **Esperado:** «Syncing...» vuelve a «Sync», sin toast de error; suben «Total
  Imported», «Playlists» y/o «Favorites» y se actualiza «Last synced». El
  proceso aparece en «Background Processes».
- **Anotar/mirar:** contadores antes/después; `terminal-<fecha>.log`; `db.md`
  (`sync_runs` y sus errores, cuentas con último error de auth).
- **Si falla:** si un sync no termina o deja la cuenta en error, bloqueante;
  si un contador concreto no cuadra, anótalo y decide por recorrido.

### 2.2 Cerrar y abrir la app: los contadores se conservan

- **Evidencia:** 🤝 Parcial. `relaunch_is_clean.py` cubre que cerrar y reabrir
  sale con código 0 y no ve trabajo a medias; la persistencia de contadores con
  datos reales es humana.
- **Pasos:** anota los contadores, cierra la app (incluida la bandeja si
  procede) y vuelve a abrir.
- **Esperado:** los contadores y «Last synced» siguen iguales.
- **Anotar/mirar:** captura antes/después; `db.md` (recuentos por tabla).
- **Si falla:** contadores que se pierden = bloqueante.

---

## 3. Explorar la biblioteca

Pantalla: **Library** → pestañas **Tracks**, **Albums**, **Artists**,
**Duplicates** (`ui/src/components/LibraryTabs.vue`;
`ui/src/composables/libraryUrlState.ts`). Filtro con placeholder «Filter by
title, artist, album, genre...» (`ui/src/views/LibraryView.vue`).

Precondiciones: biblioteca importada (sección 2).

### 3.1 Library muestra filas en pocos segundos

- **Evidencia:** 🤖 Automático. `perf_library_20k.py` (20 000 pistas
  sintéticas, primeras filas y presupuestos en `scripts/e2e/perf_budgets.json`)
  y `library_real_data.py` (copia redactada de una BD real, no la viva). El
  humano confirma que se ve bien.
- **Pasos:** abre Library.
- **Esperado:** filas visibles en pocos segundos, sin spinner infinito.
- **Anotar/mirar:** tiempo percibido; `perf.json` si lanzas el escenario.
- **Si falla:** si no carga, bloqueante; lento pero carga, anota cifra.

### 3.2 El scroll pasa de la pista 100 y llega al final

- **Evidencia:** 🤖 Automático (`perf_library_20k.py` mide scroll hasta el
  final). La sensación de fluidez es humana.
- **Pasos:** baja hasta más allá de la fila 100 y hasta el final.
- **Esperado:** las filas se van pintando sin huecos ni saltos, y se llega al
  final.
- **Anotar/mirar:** que no aparezcan filas en blanco permanentes; memoria si
  lanzas el escenario.
- **Si falla:** si no se puede llegar al final, bloqueante.

### 3.3 Filtrar por texto y abrir Albums y Artists funciona

- **Evidencia:** 🤖 Automático. `perf_library_20k.py` mide filtro y las vistas
  Albums y Artists; `navigate_all_views.py` recorre las entradas de la barra
  lateral; `layout_responsive.py` y `accessibility_views.py` cubren su
  maquetación y accesibilidad.
- **Pasos:** escribe en el filtro; cambia a Albums y a Artists; abre un álbum y
  un artista.
- **Esperado:** la lista se filtra al escribir; Albums y Artists pintan y sus
  detalles abren.
- **Anotar/mirar:** que el filtro no deje la lista vacía sin motivo; consola sin
  errores.
- **Si falla:** si una vista no abre, bloqueante.

---

## 4. Descargar en la mejor calidad

Pantallas: Library (botón **descargar** por fila, pills de estado,
selector de **hilos**), Downloads (`ui/src/views/DownloadsView.vue`) y
Settings → **Audio Quality** / **Folder Structure**
(`ui/src/views/settings/SettingsQuality.vue`,
`ui/src/views/settings/SettingsDownloads.vue`).

Precondiciones: cuenta con derechos de descarga; carpeta de destino
configurada en Settings → Folder Structure («Library & Download Location»).

### 4.1 Una pista Hi-Res de Tidal baja en FLAC 24 bits

### 4.2 Una pista de calidad CD de Tidal baja en FLAC 16 bits (no AAC)

### 4.3 Una pista de Qobuz baja en la calidad de la suscripción o se informa por qué no

- **Evidencia:** 👤 Solo humano (descarga real). La inspección del fichero se
  apoya en `media.md` de la instantánea.
- **Pasos:** con el techo global en «No ceiling» (Settings → Audio Quality) o
  el adecuado, descarga una pista conocida de cada tipo. En Downloads, abre la
  fila y mira la calidad pedida/entregada.
- **Esperado:** 4.1 FLAC 24 bits; 4.2 FLAC 16 bits (no AAC); 4.3 la calidad de
  la suscripción, o un motivo explícito si no se puede.
- **Anotar/mirar:** badge de calidad de la fila (Library) y «Delivered» en
  Downloads; después `media.md` (códec, bits, frecuencia, tags, portada).
  Para Tidal, el detalle de cascada de endpoints está en
  [docs/agents/debug.md](agents/debug.md) §2.
- **Si falla:** calidad equivocada = bloqueante si rompe el recorrido; anota
  pedida/entregada y servicio.

### 4.4 Las activas nunca superan los hilos elegidos y no quedan filas fantasma

- **Evidencia:** 🤝 Parcial. El `ConcurrencyManager`
  (`src-tauri/src/services/concurrency_manager.rs`) tiene tests de su guarda;
  `crash_recovery_queue.py` exige que ninguna fila quede colgada y que la
  recuperación no borre fuera del staging; `downloads_view_idle_cost.py` mide
  el coste de Downloads en reposo. La observación en vivo es humana.
- **Pasos:** fija 2 hilos en el selector «Threads», lanza varias descargas y
  vigila «Active» en Downloads/Library.
- **Esperado:** «Active» nunca pasa de 2; al terminar no quedan filas en
  «Queued»/«Active» que no correspondan a nada real («Clean rows without file» en
  Downloads limpia las completadas cuyo fichero ya no existe, sin tocar el
  disco ni el ledger).
- **Anotar/mirar:** pico de «Active»; panel de detalles de cola (icono `tune`)
  con reconciliación y telemetría.
- **Si falla:** exceso de hilos o filas fantasma = bloqueante si impide
  descargar.

### 4.5 El fichero está en la carpeta de descargas con portada y etiquetas

- **Evidencia:** 🤝 Parcial. `media.md` de la instantánea comprueba códec,
  bits, frecuencia, tags obligatorios, portada, letra y sidecar. La ubicación
  física la confirma el humano.
- **Pasos:** abre la carpeta configurada; inspecciona el fichero.
- **Esperado:** el audio está bajo la raíz configurada, con portada y etiquetas.
- **Anotar/mirar:** `media.md` / `media.json`; ruta del fichero.
- **Si falla:** fichero fuera de la carpeta o sin tags/portada = bloqueante si
  rompe el recorrido de descarga.

---

## 5. Reproducir

Pantalla: botón **Now Playing** de la barra lateral → reproductor
(`ui/src/components/player/FullscreenPlayer.vue`). Controles: **Previous
track**, **Play/Pause**, **Next track**, **Shuffle**, **Repeat mode**, **Mute**,
**Volume**, y la cola.

Precondiciones: al menos una pista descargada; audio del sistema funcionando.

### 5.1 Reproducir una pista descargada; pausa, siguiente y anterior

- **Evidencia:** 🤖 Automático. `audio_playback.py` mide que tres pistas
  locales suenan en orden, el hueco entre ellas y que la pausa calla la salida
  (audio sintético, sink nulo). El oído y la salida real son humanos.
- **Pasos:** reproduce una pista descargada; pausa; siguiente; anterior.
- **Esperado:** suena; pausa calla; siguiente y anterior cambian de pista
  respetando la cola.
- **Anotar/mirar:** que el tiempo avance y no se repita audio al reanudar;
  `audio.json` si lanzas el escenario; log `syncify_player`.
- **Si falla:** si no suena o los controles no responden, bloqueante.

### 5.2 La cola avanza sola al terminar una pista

- **Evidencia:** 🤖 Automático (`audio_playback.py`, orden y hueco entre
  pistas).
- **Pasos:** deja terminar una pista con la cola llena.
- **Esperado:** pasa a la siguiente sin intervención.
- **Anotar/mirar:** hueco audible; log de `playback_advance`.
- **Si falla:** si se queda parado al final de la pista, bloqueante.

### 5.3 Teclas multimedia o el applet de MPRIS controlan la reproducción

- **Evidencia:** 🤝 Parcial. `mpris_control.py` comprueba en un D-Bus privado
  que `org.mpris.MediaPlayer2.syncify` publica estado y metadatos y que
  `Pause`/`Play`/`Next` desde fuera mandan sobre audio y UI. Las teclas físicas
  dependen del escritorio y son humanas.
- **Pasos:** pulsa play/pause y siguiente desde el teclado multimedia o el
  applet MPRIS del escritorio.
- **Esperado:** la reproducción cambia igual que desde la UI.
- **Anotar/mirar:** escritorio y teclas probadas; log de `mpris`.
- **Si falla:** anota si es MPRIS (app) o el mapeo de teclas (escritorio).

---

## 6. Arrancar y cerrar sin perder nada

### 6.1 Arrancar tras una actualización: avisa si migra y no se queda muda

- **Evidencia:** 🤝 Parcial. `upgrade_from_v0_6_0.py` migra una BD real de
  v0.6.0 sin perder filas; `boot_empty.py` cubre el primer arranque;
  `perf_startup.py` mide el arranque. La ventana de aviso es visual/humana.
- **Pasos:** instala la candidata sobre una instalación anterior y ábrela.
- **Esperado:** si hay migraciones pendientes, se avisa. En Linux
  `src-tauri/src/migration_splash.rs` pinta una ventana GTK «Updating the
  database… N migration(s)» cuando el trabajo pasa de 300 ms; después la
  pantalla de carga web (`ui/src/components/SplashScreen.vue`) muestra progreso.
  Una ventana en negro unos segundos es una trampa conocida
  ([docs/agents/debug.md](agents/debug.md) §3), no un cuelgue, si acaba
  abriendo.
- **Anotar/mirar:** tiempo hasta la UI; log de arranque (migraciones
  aplicadas); `db.md` (migración aplicada).
- **Si falla:** si se queda muda o pierde datos, bloqueante.

### 6.2 Cerrar con descargas en curso y volver a abrir: la cola se recupera

- **Evidencia:** 🤖 Automático en lo sintético. `crash_recovery_queue.py`
  arranca con descargas en `downloading` y un journal abierto y exige que
  ninguna fila quede colgada, que el journal se cierre y que no se borre nada
  fuera del staging. `relaunch_is_clean.py` cubre el relanzamiento limpio. El
  cierre real con la X es humano.
- **Pasos:** lanza descargas, cierra la app con ellas en curso, vuelve a abrir.
- **Esperado:** la cola se recupera; ninguna fila queda «downloading» para
  siempre; no se pierden ficheros ya bajados.
- **Anotar/mirar:** estado de la cola al reabrir; `db.md` (journal, cola por
  estado); log de `operation_recovery`.
- **Si falla:** pérdida de descargas o filas colgadas = bloqueante.

### 6.3 Una segunda instancia no abre el mismo perfil

- **Evidencia:** 🤖 Automático. `second_instance.py` exige que no queden dos
  procesos escribiendo la misma BD (#560).
- **Pasos:** con la app abierta, lánzala otra vez.
- **Esperado:** no hay dos ventanas/procesos sobre el mismo perfil; la segunda
  instancia enfoca la existente y sale.
- **Anotar/mirar:** número de procesos; log de arranque.
- **Si falla:** dos procesos sobre la misma BD = bloqueante.

---

## Resumen de evidencia automática por recorrido

| Recorrido | Escenarios/tests que ya lo cubren | Queda humano |
|---|---|---|
| 1. Cuentas | `login_window_front.py` (ventana de login de Qobuz) | Login real de Spotify/Qobuz/Tidal, suscripción, desconectar/reconectar |
| 2. Sync | `library_rows_during_reload.py`, `upgrade_from_v0_6_0.py`, `relaunch_is_clean.py` | Sync real por cuenta y persistencia de contadores |
| 3. Explorar | `perf_library_20k.py`, `library_real_data.py`, `navigate_all_views.py`, `layout_responsive.py`, `accessibility_views.py` | Fluidez percibida |
| 4. Descargar | `crash_recovery_queue.py`, `downloads_view_idle_cost.py`, `ConcurrencyManager` | Calidad real por proveedor, hilos en vivo, fichero/portada/tags |
| 5. Reproducir | `audio_playback.py`, `mpris_control.py` | Audio audible, teclas físicas del escritorio |
| 6. Arrancar/cerrar | `upgrade_from_v0_6_0.py`, `boot_empty.py`, `perf_startup.py`, `crash_recovery_queue.py`, `relaunch_is_clean.py`, `second_instance.py` | Aviso de migración visible, cierre real con la X |

Los vacíos de arriba coinciden con lo que el README declara no verificado
(§«Verification and limitations»): sesión gráfica real, rutas de red vivas,
tests `#[ignore]` que piden red o credenciales, y Windows de escritorio.

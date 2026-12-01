# Pruebas manuales AppImage 0.6.2 — 2026-11-30

**Fuente:** relato del dueño (≈45 observaciones), 17 capturas y el log de
terminal del primer arranque del AppImage 0.6.2 en la máquina de pruebas
(Iris Xe, KDE Wayland, WebKitGTK 2.50.4). **Alcance de este registro:**
diagnóstico estático contra `main` en `95818e9e`, más una BD desechable con
todas las migraciones aplicadas para comparar tablas. No se ejecutó la GUI, no
se leyeron logs nativos de la app y no se tocó ninguna BD ni biblioteca
personal. Las descargas de la prueba viven en la máquina de pruebas, así que la
auditoría de metadatos y letras queda **pendiente** (ver §5).

Estados: **confirmado** (la causa se lee en el código citado), **hipótesis**
(hay mecanismo plausible, falta reproducir) y **feature** (petición nueva).

## 1. Causas raíz confirmadas (por impacto)

### PT-01 · Rendimiento: la composición acelerada nunca se activa — confirmado, P0

- `src-tauri/src/main.rs:78-85` exporta siempre `WEBKIT_DISABLE_DMABUF_RENDERER=1`
  y `WEBKIT_DISABLE_COMPOSITING_MODE=1`. El selector Compatible/Automático/
  Acelerado se guarda (`src-tauri/src/commands/composition.rs`,
  `ui/src/views/settings/SettingsComposition.vue`), pero nada lo lee al
  arrancar. Por eso «todos los modos van igual»: son el mismo modo. El
  comentario de `main.rs` lo admite: la sonda «todavía no cambia la política
  Compatible (#54)».
- Con cairo (software), cada `backdrop-filter`/`blur` y cada animación continua
  se repinta en CPU. Hay 23 `backdrop-blur`, 14 `blur-*`, 56 `shadow-2xl` y 151
  `animate-pulse|spin|ping` en `ui/src`. El spinner de «background processes»
  de la barra de estado y el fondo difuminado del reproductor completo están
  visibles casi siempre.
- La sonda WebKit (`src-tauri/src/webkit_probe/`) corre con `block_on` antes de
  construir Tauri: en el log tardó 3.255 ms y murió por señal 5 con
  `verdict="unsupported"`. Esos 3,3 s se suman a **cada** arranque.
- Vecino: aunque se cablee la política (#54), en este hardware la sonda dice
  «unsupported», así que el modo Automático también caerá a cairo. El arreglo
  realista en Iris Xe es abaratar el CSS en modo Compatible (sin blur, sin
  animaciones infinitas fuera de foco) y medirlo.

### PT-02 · Primer arranque de ~40 s con ventana negra — confirmado, P1

El log muestra migraciones lentas antes de `Database initialized` (0107 rebuild
FTS, 0108, 0112, 0125, 0130): de 15:52:54 a 15:53:34. Corren en `setup`, antes
de que la UI pinte nada, sin pantalla de progreso. Hace falta una ventana de
arranque o splash con «Actualizando base de datos…».

### PT-03 · Ventanas de login: cerrar no cancela y el bloqueo es eterno — confirmado, P0

- `src-tauri/src/main.rs:965-971`: el `on_window_event` global oculta **toda**
  ventana al cerrar si «cerrar a bandeja» está activo (valor por defecto `true`,
  `src-tauri/src/tray.rs:25`). La ventana de login no se destruye: se oculta.
- La captura detecta la cancelación por ausencia de la ventana
  (`src-tauri/src/commands/account_login.rs:601-605`, `:640-653`). Como la
  ventana oculta sigue existiendo, el bucle no termina nunca (no tiene timeout)
  y el registro `ATTEMPTS` queda ocupado. De ahí el mensaje permanente «A login
  window is already open» (`account_login.rs:408-414`), en Qobuz, Deezer y
  SoundCloud.
- Todas las ventanas de login usan `inner_size(500, 700)` y
  `resizable(false)` (`account_login.rs:1062-1066`). Por eso Qobuz abre «del
  tamaño de Spotify» y su web móvil queda cortada (captura 5).
- Hipótesis, a reproducir: el congelamiento del navegador tras unos segundos y
  el login de Apple no captado. El sondeo hace `eval` y reescribe el título
  cada 300 ms + 500 ms (`account_login.rs:617-625`) sobre WebKit sin
  composición.

### PT-04 · «Download All» de artista, álbum y playlist siempre falla — confirmado, P0

`ArtistDetailView`, `AlbumDetailView` y `PlaylistView` llaman a
`addBatchToQueue` con `jobKind` `artist`/`album`/`playlist`.
`enqueue_eligible_batch` (`src-tauri/src/commands/queue.rs:2213-2227`) crea el
job con ese `kind`, pero solo rellena `track_ids`. `validate` en
`src-tauri/src/download/jobs.rs:244-253` exige `artist_id`/`album_id`/
`playlist_id` y rechaza. Salen los toasts «artist_id is required for
kind=artist» y «playlist_id is required». Vecinos: la puerta IPC
(`dead_commands_hygiene_test.rs`) no detecta incoherencias semánticas de
payload, y no hay test que cubra `jobKind ≠ selection` en este comando.

### PT-05 · Álbumes mezclados, duplicados y «No tracks indexed» — confirmado, P0

Tres caminos de identidad de álbum casan **por título sin artista ni edición**:

1. `src-tauri/src/commands/favorites.rs:1266-1270`: un álbum favorito sin UPC
   hace `SELECT id FROM albums WHERE title = ? LIMIT 1` (cualquier artista) y
   luego añade su artista a `album_artists`. Así acaba «The Best Of» con
   Radiohead, N.E.R.D, Rick Astley, Joy Division… y pistas ajenas (capturas 12
   y 14).
2. `src-tauri/src/import_cache.rs:70-80`: si el álbum es compilación, casa con
   `aa.artist_id = ? OR a.is_compilation = 1` por título. Spotify marca como
   `compilation` los «best of» de **un solo** artista, así que todos los «The
   Best Of» compilados se funden en una fila `va:`.
3. `favorites.rs:1235-1264`: con UPC busca solo `albums.upc`. El álbum que creó
   la importación (`import_cache.rs:283`) no guarda UPC, así que el favorito
   crea un **stub** nuevo (`is_stub=1`) sin pistas. Eso explica «Facade ×3»,
   «Lithium ×2» con 0 pistas, «No tracks indexed» y el contador que no cuadra
   con el detalle.

Pendiente de leer: por qué «Refresh Album» no rellena el stub. Relacionado: ED-01..04
(`docs/DECISION_SELECCION_EDICION.md`) y #118.

### PT-06 · Reset de biblioteca incompleto y mudo — confirmado, P1

- `perform_reset_database` (`src-tauri/src/commands/library.rs:1599-1700`)
  borra 18 tablas a mano. Con `PRAGMA foreign_keys=ON` las cascadas limpian
  muchas hijas, pero quedan sin FK hacia lo borrado, entre otras:
  `download_jobs` (el «selection job #1» que seguía en Downloads, captura 7),
  `sync_runs` y `sync_run_collections` (cursores y cobertura de sync),
  `library_items`, `edition_releases`, `edition_provider_items`,
  `edition_recordings`, `track_identity_reviews` (con `SET NULL` quedan
  revisiones huérfanas), `track_merges`, `track_merge_items`,
  `mb_library_index`, `service_album_availability`, `sync_quarantine`,
  `playlist_canonicals` y `operation_journal`. Lista medida aplicando las 128
  migraciones a una BD desechable.
- La UI (`ui/src/views/settings/SettingsGeneral.vue:165-180`) llama `invoke`
  **directo desde la vista** (lo prohíbe AGENTS.md), sin estado de carga. El
  backend no emite ningún evento, así que Downloads y Library no se invalidan.
  Borrar ~23k pistas dispara los triggers FTS fila a fila: tarda y no avisa.
- Falta un test que compare «todas las tablas de dominio» contra lo que borra
  el reset, para que cada migración nueva no lo deje atrás.

### PT-07 · Iconos que salen como texto — confirmado, P2

- `side_pane` (`ui/src/views/LibraryView.vue:826`, `:1185`) no existe en la
  fuente Material Symbols vendorizada: de los 174 nombres usados en `ui/src`
  es el **único** sin ligadura (medido con fontTools sobre
  `ui/public/fonts/`).
- La cabecera del modal de servicio pinta `{{ selectedService?.icon }}` sin la
  clase `material-symbols-outlined` (`ui/src/views/AccountsView.vue:857-859`):
  sale «library_music» y pisa el título («rary_muSpotify Settings»).
- Vecino: un test que cruce los nombres usados con las ligaduras de la fuente
  evitaría la recaída.

### PT-08 · Filas de Library que se solapan y botón de letras descuadrado — confirmado, P2

`ROW_HEIGHT = 56` (`LibraryView.vue:2543`) supone dos líneas. El botón «Known
origins» (`LibraryView.vue:1074`) añade una tercera, así que título y chip de
letras desbordan sobre la fila vecina (capturas 2 y 3). La ventana virtual
calcula alturas sobre 56 px, por lo que el scroll y el número de filas visibles
también quedan desalineados.

### PT-09 · El auto-avance falla en silencio — confirmado el mecanismo, P1

`spawn_auto_advance` y `spawn_gapless_advance`
(`src-tauri/src/services/playback_advance.rs:396-425`) solo hacen
`tracing::warn!` si el avance falla («Jamás escala»). Si la siguiente pista de
streaming no resuelve, la reproducción se para y la UI no recibe nada: ni error
ni salida del estado de carga. Encaja con «el cambio de pista no tiene efecto»
en Tidal y con el mini reproductor atascado en *loading*. La causa concreta del
fallo de resolución requiere el log nativo de esa sesión.

### PT-10 · Qobuz: suscripción vencida que se sigue enrutando — confirmado, P1

La tarjeta dice «Expired · Ended 2026-09-03 — downloads are no longer routed to
this account» (captura 4). Sin embargo, el log resuelve las tres primeras
descargas a la cuenta Qobuz con `HI_RES_LOSSLESS`, recibe MP3 de preview y
produce los 86 fallos de la captura 1. El texto promete un corte de enrutado
que no existe (#90). Además, «Reconnect» confunde **suscripción** vencida con
**sesión** caducada. Por eso el usuario lee «sesión expirada» mientras el sync
funciona: la sesión es válida, la suscripción no.

### PT-11 · Tidal entrega AAC y la UI lo etiqueta «lossless» — confirmado, P1

- Log: el endpoint oficial devuelve 404 para `HI_RES_LOSSLESS` y la cuenta
  queda en `requested_lossless_but_received_aac`. Falta averiguar si el
  `client_id` usado tiene derecho a hi-res o si hay que degradar a `LOSSLESS`
  antes de rendirse.
- Captura 16: «Bambú» se completó en AAC 320 con *fallback* de calidad, pero
  la UI muestra la insignia verde «Downloaded lossless» y «Provider: Unknown».
  Etiqueta falsa de calidad y procedencia perdida.

### PT-12 · Otros defectos vistos en las capturas — confirmado visualmente

- Job «selection job #1» en estado **COMPLETED** con 10 %, 0 completadas y 10
  omitidas de 100 (captura 7): el estado terminal no cuadra con sus contadores.
- La vista Albums muestra correos **sin enmascarar** y chips de cuenta
  amontonados (captura 10). Es un fallo de privacidad además de layout: el
  resto de la app enmascara.
- La barra de acciones de Library se parte en dos filas al seleccionar pistas
  (captura 3).
- El error «could not decode audio file: An IO error occurred» se dispara sobre
  el álbum mezclado de PT-05 (captura 12). Puede ser consecuencia de PT-05.

## 2. Necesitan reproducción (hipótesis)

| Síntoma | Pista para empezar |
|---|---|
| Library muestra 100 filas y dice «Showing all 15,293» | El backend calcula bien `has_more` (`src-tauri/src/commands/library_query.rs:1164`). Probar primero con PT-08 corregido: la ventana virtual con alturas falsas puede no disparar `maybeLoadMore`. Relacionado con #266 |
| Library pasa a 0 pistas un rato y vuelve | Reiniciar no lo arregló, así que no es caché de UI. Candidatos: un `BEGIN IMMEDIATE` largo del sync que bloquea las lecturas y vence, o un `query_library` que falla y la vista pinta vacío. Ver #222 |
| Mini reproductor en *loading* con audio sonando; progreso de Spotify sin actualizar; espera larga entre pistas; clics repetidos que cambian de pista a mitad | `ui/src/composables/usePlayer.ts` (`isLoadingSource`, transiciones abortadas) y PT-09 |
| Premium de la segunda cuenta Spotify no detectado («Not checked yet») | #267 en curso |
| Descargar desde Library: «no hay pistas elegibles» | preflight de `enqueue_eligible_batch`. Probable efecto de PT-10: la única cuenta lossless que el preflight ve es Qobuz vencida |
| Álbum de favoritos: encola solo la primera pista | `estimate`/candidatos del job `album` con `albumId` de un álbum mezclado o stub (PT-05) |
| El estado del álbum no se actualiza tras descargar | invalidación por evento de job; revisar junto con PT-12 |
| La pestaña activa de la barra lateral a veces no se marca | `ui/src/App.vue` (`routePath`): rutas hijas como `/album/:id` no casan con `/library` |
| Revisiones: solo 3 candidatos | ver §4 |

## 3. Peticiones nuevas (feature)

- Barra de progreso global por fases: total previsto de pistas, álbumes y
  artistas en vez de reiniciarse en cada fase. No debe retroceder.
- Reanudar el sync tras un cierre inesperado. `sync_runs` ya registra cobertura
  por colección (0106), así que falta el checkpoint de cursor por página.
- Botón de login con estado «Conectando… · Cancelar», que llame a
  `cancel_account_login`. Ventanas de login redimensionables y de tamaño por
  servicio.
- Dropdowns con el estilo de la app en lugar del `<select>` nativo.
- Reproductor completo: más contraste en los controles, botón «Limpiar cola» y
  auto-fetch de letras al abrir. #190 cubre la importación, no esto.
- «Reproducir álbum completo» desde un álbum de favoritos.
- Mini reproductor de la barra de navegación sincronizado con el estado real y
  como control principal.
- Gestos de dos dedos (izquierda/derecha) para atrás/adelante.
- Foto de artista siempre presente, con fallback entre proveedores al importar.
- Vistas Albums y Artists: colapsar las cuentas en un contador o *tooltip*.
- Streaming: precarga de la siguiente pista, *debounce* de clics y cancelación
  de cargas obsoletas.
- Grid de Library sin scroll horizontal.
- *Tooltip* explicativo en el «Conflict mode» de playlists.
- Animación de entrada y salida del panel lateral.
- Feedback de progreso del reset (PT-06).

## 4. Respuestas a las preguntas del reporte

- **¿Estado de cancelar en el botón de conexión?** Sí, pero como complemento.
  La causa del bloqueo es PT-03: cerrar la ventana tiene que cancelar el
  intento, y el bucle necesita un timeout real. Con eso arreglado, el botón
  «Cancelar» es la salida explícita, y el comando `cancel_account_login`
  (`account_login.rs:1229`) ya existe.
- **¿Solo 3 revisiones de identidad son correctas?** Plausible. Solo se abre una
  revisión cuando **varias** pistas locales casan en artista, título y
  duración. En la captura 11 los dos candidatos de «cLOUDs» tienen ISRC
  distintos (…2001 y …2000): son grabaciones distintas, probablemente
  explícita y limpia, y la revisión es legítima. Para confirmarlo hay que
  contar en la BD de la máquina de pruebas los grupos ambiguos que la
  importación resolvió sola.

## 5. Pendiente: auditoría de metadatos y letras de las descargas nuevas

No ejecutable desde la máquina de desarrollo: allí la carpeta de descargas
está vacía y la BD no tiene pistas. Hay que correrla en la máquina de pruebas,
**en solo lectura**, sobre los ficheros descargados el 2026-11-30: tags
obligatorios, MBID, portada, `LYRICS`/sidecar, tipo de letra (sílaba, línea o
plana) y restos de intros o créditos en la letra. Mismo método que el censo
MF-MEDIA-07 de `Errores-Pruebas-2026-10-13-flujo-limpio.md`.

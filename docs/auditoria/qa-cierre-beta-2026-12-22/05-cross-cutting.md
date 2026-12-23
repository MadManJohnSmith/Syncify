# Auditoría 5/5 · Piezas transversales de Syncify

Búsqueda (Ctrl+F, Ctrl+K y búsquedas de cada vista), menús contextuales, barra de selección, avisos y banner de tareas, navegación, atajos y foco, y diseño adaptable (380 / 768 / 1280 px, Cozy y Compact).

- **Rama auditada:** `claude/beta-close-fixes` (PR borrador #938, commit `9c37818`, 22 dic 2026). Se compararon con `main` solo donde hacía falta.
- **Cómo se verificó:** solo lectura de código (UI en `ui/src`, backend en `src-tauri/src`). No se ejecutó la app ni los tests: instalar los paquetes de la UI necesita el visto bueno del usuario. Los hallazgos marcados *(confirmar en la app)* dependen del motor de render. Los hallazgos X-01, X-02, X-16, X-26, X-29 y X-35 los volví a leer línea por línea.
- **Ya conocidos, no repetidos:** pendientes de #938 (4 responsive, 9/10, 14/15, 22, 23, 26 búsqueda unificada, 30, 47, 49 menú central, 58 Metadata) e issues #895, #884, #882, #883, #885, #660, #626, #656. Cuando un hallazgo amplía uno de ellos lo dice («amplía #N»).
- **Rutas:** relativas a `ui/src` salvo que empiecen por `src-tauri/`.

**Resumen:** 81 hallazgos. 2 bloqueantes, 51 mayores, 24 menores, 4 de pulido.

Severidad: **blocker** = flujo principal roto o datos en riesgo · **major** = no hace lo que dice o incumple una regla acordada · **minor** = incoherencia o caso límite · **polish** = cosmético.

---

## Bloqueantes

### X-01 · Atajos de Library activos en toda la app (Ctrl+F marca favorito, Space rompe el editor de sincronía)
- **Área:** Atajos / Selección · **blocker**
- **Qué falla:** LibraryView vive en KeepAlive y pone `window.addEventListener('keydown', handleKeydown)` al montarse (`views/LibraryView.vue:4704`); solo lo quita al desmontarse (`:4853`), no en `onDeactivated` (`:4833`). El handler (`:4334-4387`) no mira `viewActive`, la ruta ni Ctrl/Meta/Alt.
- **Efectos:**
  - Ctrl+F abre la búsqueda (`App.vue:393`) y además Library cambia el favorito de la pista seleccionada (`:4357-4363`).
  - Ctrl+V cambia lista/cuadrícula; Ctrl+D/Ctrl+Q abren la descarga masiva.
  - En Dashboard, Settings, Downloads o el reproductor completo, D, Q, N, F, V y Escape actúan sobre la selección oculta de Library: D abre el diálogo de descarga encima de otra pantalla; Escape borra la selección.
  - Editor de sincronía de Lyrics: Library recibe Space antes que el editor y llama a `togglePlayback()` (`:4364-4375`). Cada Space marca línea **y** pausa/reanuda, así que sincronizar es imposible.
  - Con un ConfirmDialog de borrado abierto, Escape vacía la selección detrás. Tras confirmar, las pistas se borran pero siguen en la lista (`:3778-3805`, filtro en `:3797`).
- **Pasos:** Library → marcar una pista → Ctrl+F. O: marcar una pista en Library → Lyrics → editor de sincronía → Space.
- **Arreglo:** registrar y quitar el listener en `onActivated`/`onDeactivated` (o salir si `!viewActive`). Salir con Ctrl/Meta/Alt, con `defaultPrevented`, en SELECT y con `isPlaybackShortcutsBlocked()`. Mejor aún, pasar D/Q/N/F/V al registro común con una condición de ruta.
- **Vistas:** todas.

### X-02 · Lyrics: «Delete» borra letras y ficheros sin confirmar, incluidas pistas ocultas por el filtro
- **Área:** Barra de selección · **blocker**
- **Qué falla:**
  - `deleteSelectedLyrics` (`views/LyricsView.vue:2617-2630`) recorre la selección con `deleteLyrics` sin confirmar.
  - `delete_lyrics` (`src-tauri/src/commands/lyrics.rs:1650-1690`) borra las filas y los `.lrc`/`.txt` junto al audio.
  - Cambiar búsqueda o filtro no limpia la selección: el watch de `:1549` solo resetea el scroll y el filtro es de cliente (`:1474`). Las pistas ocultas siguen contadas y se borran.
- **Pasos:** seleccionar 3 → filtro «Synced» (desaparecen) → la barra sigue en 3 → Delete.
- **Arreglo:** ConfirmDialog con el número de pistas; actuar solo sobre las visibles o limpiar la selección al filtrar; informar de fallos parciales.
- **Vistas:** Lyrics.

---

## Mayores

### Búsqueda

**X-03 · Ctrl+F devuelve 50 pistas en orden alfabético, con un conteo engañoso**
- `searchTracks(query, 0, 50)` (`views/SearchView.vue:828`), cabecera «Tracks (N)» con `tracks.length` (`:96`), sin «50 de N» ni cargar más.
- El backend ordena por `t.title ASC` (`src-tauri/src/commands/library.rs:2164`), no por relevancia (Library usa bm25, `library_query.rs:925`).
- El placeholder promete «tracks, artists, albums» (`:22`, `components/shell/AppHeader.vue:94`), pero solo hay pistas.
- Existe `search_library` (`src-tauri/src/commands/search.rs:79`, `searchLibrary` en `api/library.ts:1196`) con los 4 tipos y totales, sin usar. Ver X-60.
- **Arreglo:** total, paginación, bm25 y secciones de álbum y artista (rama de búsqueda unificada).
- **Vistas:** búsqueda global.

**X-04 · Ctrl+F puede mostrar resultados que no corresponden a lo escrito**
- `performSearch` (`SearchView.vue:823-838`) no guarda número de petición (la pestaña Providers sí lo tiene, `catalogRequestId`). Tres casos:
  - una respuesta lenta pisa a la nueva;
  - `clearSearch` (`:791-797`) no cancela el debounce, así que escribir y pulsar X antes de 500 ms trae de vuelta los resultados viejos con la caja vacía;
  - `switchTab` (`:375-387`) solo vuelve a buscar si la lista está vacía: «abc» en Library → Providers → «xyz» → volver muestra «abc».
- **Arreglo:** id de petición, cancelar el timer y recordar a qué consulta pertenecen los resultados.

**X-05 · Ctrl+F dice «Enter to play» pero no se navega con teclado**
- Pie en `SearchView.vue:229`. Ni Enter ni las flechas tienen manejador (`onKeydown`, `:874`, solo Escape). Las filas son `<div @click>` sin foco (`:103-108`).
- **Arreglo:** selección con flechas y Enter como la paleta.

**X-06 · Ctrl+F no usa las reglas de Library**
- `search_tracks_inner` (`library.rs:2046-2196`) no aplica el filtro de pertenencia viva ni de cuarentena de `query_library` (`library_query.rs:130-149`). Devuelve pistas que Library oculta.
- `title LIKE '%q%'` con `format!` sin escapar (`:2063`): `_` coincide con todo y `100%` con cualquier «100».
- Los errores del conteo se tragan como 0 (`:2075`).
- **Arreglo:** pasar por `filter_where` y el orden de Library, o escapar el LIKE (`ESCAPE`) y añadir el predicado de pertenencia.

**X-07 · Ctrl+K rompe tildes y signos; «@ Artists» y «# Tags» no filtran**
- `w.replace(/[^\w]/g,'') + '*'` (`components/CommandPalette.vue:313-319`): «Sigur Rós» se convierte en `Rs*`, «Björk» en `Bjrk*` y «AC/DC» en `ACDC*`, sin resultados; el texto no latino queda vacío. En Ctrl+F esas mismas búsquedas funcionan.
- `@` solo quita el prefijo (`:303-305`) y `#` busca en todo (`:405`).
- **Arreglo:** mandar el texto crudo (el backend ya escapa) y que `@`/`#` usen las columnas FTS `artist:`/`genre:`.

**X-08 · Elegir una pista en Ctrl+K no la enfoca en Library y borra sus filtros**
- `selectTrack` empuja `/library?track=ID` (`CommandPalette.vue:566-570`), pero `focusTrackFromQuery` solo corre al crear la vista (`LibraryView.vue:4723`). Library está en caché, así que tras la primera visita no salta.
- El watcher de ruta aplica una URL sin filtros y borra la búsqueda del usuario (`:4771-4782`, `:2588-2594`).
- **Arreglo:** llamar `focusTrackFromQuery` desde el watcher y en `onActivated`; conservar filtros si solo cambia `track`.

**X-09 · Metadata pierde resultados válidos por filtrar dos veces**
- Primero FTS en el servidor (`views/MetadataView.vue:1782-1800`), luego subcadena en cliente sin tildes (`:2096-2103`). Se pierden «beyonce» → «Beyoncé», consultas de dos campos («queen bohemian»), género e ISRC.
- `if (isLoadingTracks) return` (`:1813`) descarta una búsqueda hecha mientras otra carga.
- **Arreglo:** quitar el filtro de texto en cliente cuando ya filtró el servidor; secuencia de petición como `tracksLoadSeq` de Lyrics.

**X-10 · Lyrics filtra dos veces y su etiqueta promete álbum**
- Servidor más cliente solo por título y artista (`views/LyricsView.vue:1477-1482`), aunque la etiqueta dice «title, artist or album» (`:34`).
- **Arreglo:** el mismo que X-09.

**X-11 · Metadata y Lyrics dicen «No tracks in library» cuando la búsqueda no encuentra nada** (amplía #895)
- `MetadataView.vue:141-147` y `LyricsView.vue:163-169`.
- **Pasos:** escribir «zzzz».
- **Arreglo:** estado «sin resultados» cuando hay texto o filtro.

**X-12 · Filtros de tipo de Metadata solo miran páginas cargadas**
- Downloaded, needs work, low quality y no art se calculan en cliente sobre páginas de 500 (`:2105-2125`). Si la primera página no tiene coincidencias, sale «No tracks match» sin seguir cargando. Lyrics sí carga más automáticamente (`:1555-1558`).
- **Arreglo:** filtrar en el servidor, o cargar más automáticamente como Lyrics.

**X-13 · Favorites busca solo en las 100 primeras pistas y luego no deja cargar más**
- `views/FavoritesView.vue:235-246` (PAGE_SIZE 100 en `:56`). El estado vacío sustituye al botón «Load more» (`:653-660` vs `:714`). El conteo `100+` ignora el filtro. Albums y Artists no tienen búsqueda.
- **Arreglo:** `query_library` con `favoritesOnly`, y búsqueda en las otras dos pestañas.

**X-14 · Migrate (emparejamiento manual) muestra resultados de la búsqueda anterior o «No results» cuando falló**
- `composables/useMigration.ts:370-383` solo registra el error y deja `searchResults` como estaban; la lista vieja sigue con botones «Use this match» (`views/MigrationView.vue:1226-1248`).
- Enter sin bloqueo ni número de petición (`:1206`). El título del estado vacío lee la caja en vivo (`:1257`).
- **Arreglo:** limpiar al empezar, mostrar el error, id de petición y bloquear Enter.

### Menús contextuales y selección

**X-15 · Los menús actúan sobre una sola pista aunque haya varias seleccionadas** (amplía #49, #57, #58)
- En Library, todos los handlers usan `contextMenu.track` (`LibraryView.vue:3167`, `3172`, `905`, `3690`, `3742`). La cola (`components/player/FullscreenPlayer.vue:1067-1080`) y Metadata hacen lo mismo.
- **Pasos:** seleccionar 10 → clic derecho en una → Add to Playlist añade una.
- **Arreglo:** si la fila pulsada está en la selección, actuar sobre toda la selección y titular el menú «N tracks»; si no, solo sobre esa fila. Definirlo en el registro central.

**X-16 · Library «Add to Playlist › New Playlist...» no funciona**
- `@click="libraryApi.createPlaylist(1, 'New Playlist'); loadPlaylists()"` (`LibraryView.vue:896`): no pide nombre, no añade la pista, no espera la creación, no avisa y el menú no se cierra. Cada clic crea otro duplicado.
- **Arreglo:** diálogo de nombre, `await`, añadir las pistas, recargar, toast y cerrar el menú.

**X-17 · La lista de playlists de Library se queda vieja y ofrece playlists inteligentes**
- `loadPlaylists()` solo corre al crear la vista (`:3055`). Las playlists creadas, renombradas o borradas en Playlists no aparecen en el submenú ni en «Playlist…» de la barra (`:602-604`). Elegir una borrada falla con un mensaje en español del backend (`src-tauri/src/services/library_actions.rs:1778-1791`).
- `apply_add_to_playlist` (`:1691-1730`) no comprueba `is_smart`.
- **Arreglo:** recargar al activar la vista y con eventos de playlists; ocultar las inteligentes y rechazarlas en el backend.

**X-18 · Los submenús Download y Add to Playlist solo abren con el ratón encima**
- `LibraryView.vue:840-910`: con teclado o táctil no se llega a las calidades ni a las playlists («Add to Playlist» no tiene click).
- El submenú de Tidal (`:859-875`) se abre al pasar por cualquier grupo padre.
- `openSubmenuLeft` no cuenta el segundo nivel, que se sale por la derecha.
- **Arreglo:** abrir con clic, flecha derecha o Enter, con `aria-haspopup`/`aria-expanded` y grupos de hover con nombre propio.

**X-19 · Metadata: «Edit in Modal» edita otra pista o ninguna** (amplía #58)
- `MetadataView.vue:1409` abre el modal sin seleccionar la pista pulsada; el modal recibe `currentTrack` (`:1238-1242`, `:2204-2209`). Las filas no tienen clic derecho, solo el botón ⋯ (`:226`).
- **Arreglo:** seleccionar o pasar la pista antes de abrir; añadir clic derecho a las filas.

**X-20 · Barra de selección de Metadata: acciones que ignoran la selección** (amplía #58)
- «Fetch Art» llama a `fetchMissingCoverArt(100)` sobre toda la biblioteca (`:2495-2508`); «Reconcile MB» también es global (`:2512-2527`). Ambas aparecen bajo «N tracks selected».
- Auto-Fix y Export incluyen filas ocultas por el filtro (`:2538-2543`, `:2612-2621`); Auto-Fix reescribe sin vista previa ni confirmación (`:2587-2606`).
- «Select All» solo marca lo cargado (`:2828-2830`), mientras que en Library marca todo lo filtrado (`:3900-3909`).
- **Arreglo:** que actúen sobre los ids seleccionados, o sacar las acciones globales de la barra con su propia etiqueta. Vista previa y confirmación en Auto-Fix.

**X-21 · El menú de la cola probablemente sale desplazado y recortado** *(confirmar en la app)*
- `position: fixed` con coordenadas del cursor (`FullscreenPlayer.vue:586-603`, `:1052-1058`), dentro de un panel con `backdrop-blur-md`, `overflow-hidden` y animación con transform (`:463-604`, `:1870-1879`). En Chromium o WebView eso convierte al panel en la referencia del `fixed`. El foco salta al primer botón aunque esté invisible, y Enter ejecutaría «Play now».
- **Arreglo:** teleport a `body` y `clampContextMenuPosition`.

**X-22 · Escape no cierra solo la capa de arriba** (amplía #57)
- Menú de la cola: `@keydown.esc` sin `.stop` (`FullscreenPlayer.vue:593`), así que el handler del reproductor (`:1549-1554`) también lo cierra todo.
- BaseModal `persistent`, que incluye todos los ConfirmDialog de peligro (`components/ui/BaseModal.vue:97-102`): no consume Escape, que llega a SearchView, Library (ver X-01), el reproductor y App. Además Escape no cancela el diálogo de peligro.
- PopoverPanel (`components/ui/PopoverPanel.vue:41-46`), los split buttons y los menús de Library tampoco lo paran.
- **Arreglo:** una pila de capas común en la que solo la capa superior atiende Escape. Como mínimo: `.stop` en la cola, comprobar `defaultPrevented` en el reproductor y que BaseModal persistente pare la propagación y emita cancel.

**X-23 · Filas que ni reproducen ni tienen menú** (amplía #49)
- Álbum (`views/AlbumDetailView.vue:135-170`): solo Show Metadata y Download. Artista (`views/ArtistDetailView.vue:205-247`): solo Download. No se puede reproducir una pista desde esas filas.
- Sin menú en ningún sitio:
  - cuadrícula de Library, Albums y Artists;
  - Favorites: no hay forma de quitar un favorito (`FavoritesView.vue:690-710`);
  - resultados de búsqueda;
  - filas de una playlist: `selectedTracks` es estado muerto (`views/PlaylistView.vue:1058`);
  - mini reproductor y reproductor completo: sin favorito ni añadir a playlist;
  - Lyrics y Downloads.
- No hay pulsación larga táctil.
- **Arreglo:** menú central por entidad en todos esos sitios y acción de reproducir en todas las filas.

### Avisos y banner de tareas

**X-24 · La excepción acordada para `/downloads` (errores de autenticación) nunca salta**
- Solo deja pasar el grupo `download:auth` (`composables/useNotificationListener.ts:319-323`), pero las descargas con `requires_auth` caen en `download:failed` (`:124-137`).
- **Arreglo:** dar a `status === 'requires_auth'` la clave `download:auth`, con test.
- **Vistas:** Downloads.

**X-25 · Un aviso agrupado sustituye un error por un éxito, y el error desaparece**
- Las claves `sync:completed` (`:258`), `system:worker` (`:268`, `:416`) y `tray:notice` no incluyen el tipo. La fusión (`composables/useToast.ts:195-211`) cambia título y tipo y arranca el temporizador del tipo nuevo, sin recalcular `autoDismiss`/`duration`.
- Consecuencias:
  - «Download worker crashed» lo sustituye el siguiente aviso de sistema y se cierra a los 3-4 s;
  - aviso de advertencia seguido de error fatal: al quitar el ratón, `resumeToast` (`:379-385`) cierra el error fatal al instante.
- **Arreglo:** el tipo en todas las claves, no fusionar un aviso menos grave sobre uno más grave, y recalcular al fusionar.

**X-26 · Los errores persistentes se desalojan con avisos normales**
- Con más de 3 avisos visibles se quita el más viejo sea cual sea su tipo (`useToast.ts:250-253`, `:294-298`). Los errores duran más, así que son los más viejos: un error seguido de tres éxitos desaparece.
- El historial guarda 50 filas (`:146`): en una descarga de 200 pistas, el primer fallo sale del historial.
- **Arreglo:** no desalojar errores (quitar primero el éxito más viejo o poner en cola); prioridad o más espacio para errores en el historial.

**X-27 · Un aviso agrupado se cierra bajo el cursor**
- La fusión llama a `startTimer` sin mirar `paused` (`useToast.ts:208-211`). Pasa justo con el «completed» de descargas mientras siguen terminando pistas.
- **Arreglo:** si está en pausa, solo actualizar `timerRemaining`.

**X-28 · Los fallos de sincronización desde la bandeja no se muestran**
- `planSyncNotification` fija `critical: false` (`useNotificationListener.ts:257`) y la preferencia `sync` viene apagada (`useToast.ts:34`). «Sync failed» y «Reconnect required» van al historial en silencio, con la acción «Go to playlists».
- **Arreglo:** `critical` para error y advertencia; reautenticar debe llevar a `/accounts`.

**X-29 · El reproductor completo tapa los avisos y los modales**
- Reproductor `z-[200]` (`FullscreenPlayer.vue:15`), avisos 100 y modales 60 (`styles/tokens.css:85-86`). Los errores con el reproductor abierto no se ven.
- `?`, Ctrl+K y Ctrl+F abren modales detrás y la trampa de foco (`composables/useFocusTrap.ts:35`) mete el foco en el modal invisible: el usuario escribe en una paleta que no ve.
- **Arreglo:** capa de avisos por encima del reproductor; cerrar el reproductor al abrir paleta, búsqueda o ayuda, o subir esos modales.

**X-30 · Errores fuera del aviso sin «Copy» ni texto seleccionable**
- Lyrics tiene su propio banner: se cierra a los 5 s, no tiene cerrar, rol ni Copy, y no es seleccionable (`LyricsView.vue:1325-1333`, `:360-363`). Lleva unos 30 mensajes de error.
- Centro de notificaciones (`AppHeader.vue:178-205`): título truncado, descripción a 2 líneas, sin expandir ni Copy, filas `<div @click>` sin teclado y sin Escape.
- Popover de tareas (`components/StatusBar.vue:104`) y `ShellBanner tone="error"` (`components/ui/ShellBanner.vue:41-50`).
- Unos 20 párrafos de error hechos a mano: `DownloadJobPanel.vue:50`, `MigrationView.vue:1111,1172`, `OnboardingWizard.vue:167`, `SettingsDownloads.vue:32`, etc.
- **Arreglo:** pasar Lyrics a `useToast`; Copy, expandir y `select-text` en el historial; modo copiable en ShellBanner o `ErrorMessage variant="inline"`.

**X-31 · El indicador de tareas en segundo plano se queda en rojo; «Retry Sync» no reintenta**
- Solo se quitan las tareas que acaban bien (`composables/useGlobalTasks.ts:286-296`), y `clearFailed` (`:325`) no tiene llamadas.
- Cancelar se cuenta como fallo (`LyricsView.vue:1985-1986`).
- El mensaje es genérico para lo que no es sync (`utils/statusTelemetry.ts:131`).
- «Retry Sync» solo navega a `/downloads` (`StatusBar.vue:105`, `:927-930`).
- **Arreglo:** estado `cancelled`, botón para descartar fallos, el error propio de cada tarea y un reintento real o una etiqueta honesta («Open Downloads»). Amplía #885.

### Atajos y foco

**X-32 · Space y las flechas se capturan en toda la app, también sobre botones e interruptores**
- `isTypingTarget` solo exime INPUT, TEXTAREA, SELECT y contenteditable (`composables/useKeyboardShortcuts.ts:129-136`), y `dispatchBinding` hace `preventDefault` (`:161`).
- Space sobre un interruptor de Settings (`components/settings/BaseToggle.vue:8`) o sobre un botón de ConfirmDialog pausa la música en vez de activarlo. Las flechas en un `menuitem` avanzan o retroceden la pista. M, S y R funcionan con modales abiertos. *(confirmar en WebKitGTK/WebView2)*
- **Arreglo:** saltar los atajos de reproducción sobre botones, enlaces y roles interactivos, y dentro de `[aria-modal]`.

**X-33 · La hoja de atajos está incompleta y tiene errores**
- Faltan Ctrl+F (que el onboarding promete, `OnboardingWizard.vue:595`), Space, las flechas, M, S, R, D/Q/N/F/V de Library y Ctrl+S de Lyrics.
- Ctrl+R dice «Reload the current view» pero recarga toda la ventana (`components/KeyboardShortcuts.vue:211-215`) y funciona mientras se escribe.
- Ctrl+1..8 no sigue el orden del sidebar; Ctrl+7 va a `/queue`, que redirige a Downloads igual que Ctrl+2 (`:153-162`, `main.ts:37`).
- Library tiene una segunda hoja propia (`LibraryView.vue:980-1011`).
- Hay claves repetidas en el `v-for` (`:42`).
- **Arreglo:** que la hoja lea del registro común; Ctrl+R que recargue datos o etiqueta honesta; Ctrl+1..9 en el orden del sidebar.

**X-34 · El menú contextual de Library no se puede usar con teclado** (amplía #49)
- Enter en ⋯ lo abre en la esquina (0,0) (`LibraryView.vue:3631-3640`). No hay foco dentro ni `role="menu"`, y en el orden del DOM va antes que las filas. Las filas no tienen tabindex ni Enter para reproducir (`:1161-1168`). El de Metadata, igual (`MetadataView.vue:1393`).
- **Arreglo:** anclar al botón cuando `event.detail === 0`, foco al primer elemento y devolverlo al cerrar, roles y flechas.

### Navegación

**X-35 · El detalle de álbum no se recarga al pasar de un álbum a otro**
- `const albumId = Number(route.params.id)` (`AlbumDetailView.vue:205`) se carga solo en `onMounted` (`:345`). Ir de `/album/1` a `/album/2` (búsqueda, reproductor completo, atrás o adelante) deja el álbum viejo. Artista ya lo resuelve con un watch (`ArtistDetailView.vue:625-627`).
- **Arreglo:** id calculado más un watch.

**X-36 · Downloads ignora `?filter=failed` después de la primera visita**
- Solo se lee en `onMounted` (`views/DownloadsView.vue:2128-2130`); `onActivated` no lo vuelve a leer (`:2142-2155`). «Go to failed downloads» del Dashboard (`DashboardView.vue:1337`) y los enlaces de los avisos abren con el último filtro usado.
- **Arreglo:** watch de `route.query.filter` y escribir el filtro de vuelta en la URL.

**X-37 · Albums y Artists pierden el scroll (o se ven vacíos) al volver de un detalle**
- `useScrollMemory` guarda en `onBeforeUnmount` (`composables/useScrollMemory.ts:129-143`), pero esas vistas se desactivan, no se desmontan, así que nunca se guarda nada.
- `useVirtualWindow` conserva un `scrollTop` viejo: es el síntoma de #602 que Tracks ya resolvió (`LibraryView.vue:2916-2932`).
- **Arreglo:** guardar en `onDeactivated` y reponer el DOM y la ventana virtual al activar.

**X-38 · Los botones «Back» del detalle no hacen nada tras un enlace directo o una recarga**
- `router.back()` a secas (`AlbumDetailView.vue:289-291`, `ArtistDetailView.vue:544-546`).
- **Arreglo:** si `!history.state?.back`, ir a `/library/albums` o `/library/artists`.

**X-39 · Playlists no recuerda la playlist abierta ni deja enlazarla**
- `selectedPlaylist` es un ref suelto (`PlaylistView.vue:1057`). Al volver de un álbum o desde «Go to playlists» sale «Select a Playlist» (`:256-264`).
- **Arreglo:** el id en la URL, restaurarlo al montar y conservar el scroll.

**X-40 · La bandeja única de Reviews se salta, y su pestaña no va en la URL** (difiere del diseño acordado)
- Pestaña en un ref suelto (`views/IdentityReviewsView.vue:55,70-76`).
- «Review N» del Dashboard lleva a `/library/duplicates` o `/metadata` (`DashboardView.vue:1322-1328`); «Review tracks» del aviso lleva a Downloads (`useNotificationListener.ts:204`).
- «Resolve in…» sale sin contexto y Back vuelve con la pestaña reiniciada.
- **Arreglo:** `?tab=` en `/reviews`, todas las entradas apuntando allí y el id del elemento al resolver fuera.

**X-41 · Los accesos a ajustes de Lyrics y Downloads abren paneles laterales, no Settings** (difiere del diseño acordado)
- «Sources» de Lyrics abre un panel (`LyricsView.vue:18,828-934`) y la configuración de proveedores solo existe ahí (`:2908-2960`). «Download Settings» abre otro panel (`DownloadsView.vue:47,341-410`). El aviso «Download settings» lleva a `/settings` sin pestaña (`useNotificationListener.ts:128`).
- **Arreglo:** mover el panel de proveedores a Settings › Lyrics como componente compartido (sin quitar nada) y enlazar a `/settings?tab=…`.

### Diseño adaptable y densidad (amplía el pendiente 4 de #938)

**X-42 · Los cortes de diseño usan el ancho de la ventana, no el del contenido**
- Entre 1024 y 1279 px con el sidebar abierto, el contenido es más estrecho que en una tableta y aun así recibe el diseño de escritorio:
  - PageHeader (`components/ui/PageHeader.vue:149`);
  - las 12 columnas del Dashboard (`DashboardView.vue:207`);
  - las columnas DL/Quality de Library (`LibraryView.vue:2174-2175`).
- La barra inferior móvil empieza en md (`StatusBar.vue:444`) y el cajón en lg (`App.vue:311`), así que de 768 a 1023 px no hay ninguna de las dos.
- `src-tauri/tauri.conf.json:15-22` no fija tamaño mínimo de ventana.
- **Arreglo:** container queries sobre `#page-content` (`App.vue:89-94`), un único juego de cortes y `minWidth`/`minHeight` en la ventana.

**X-43 · La cabecera de página no se parte y el título desaparece**
- `.page-header` sin salto de línea y acciones con `flex-shrink:0` (`PageHeader.vue:65-77,142-148`); las pestañas nunca llegan a desplazarse (`styles/filters.css:176-187`).
- Anchos aproximados de las acciones:
  - Accounts ≈955 px: se rompe a 1280 con sidebar (`views/AccountsView.vue:17-59`);
  - Logs ≈800, Reviews ≈770, Favorites ≈725, Settings ≈670: se rompen a 768.
- Settings y Reviews ponen sus pestañas en las acciones y no en `.page-tabs`. El título truncado no tiene tooltip.
- **Arreglo:** pestañas en `.page-tabs`, menú «More» para las acciones secundarias, salto de línea por ancho de contenido y `:title` en el h1.

**X-44 · Playlists no se puede usar a 380 px**
- Lista fija `w-80 shrink-0` al lado del detalle (`PlaylistView.vue:61,64`); columnas de pistas de unos 496 px (`:633-641`); Play solo al pasar el ratón (`:687-688`).
- **Arreglo:** lista y detalle en pasos con Back, ocultar columnas y Play siempre visible en táctil.

**X-45 · Settings no se puede usar a 380 px**
- La navegación es `w-64 flex-shrink-0` (`views/SettingsView.vue:50`): quedan unos 76 px para el contenido.
- **Arreglo:** selector o chips de categoría en ancho estrecho.

**X-46 · Lyrics y Metadata no se pueden usar a 380 px**
- Divisiones fijas 35/65 (`LyricsView.vue:86,242`) y 40/60 (`MetadataView.vue:87,237`). Los botones de la tira de Lyrics miden unos 22 px.
- **Arreglo:** lista y detalle apilados.

**X-47 · Downloads no se puede usar a 380 px**
- Las 4 tarjetas de métricas `shrink-0` se apilan encima de la cola y casi no le dejan alto (`DownloadsView.vue:101`).
- La cuadrícula necesita unos 600 px (`:2180-2186`) y su cabecera queda fuera del scroll.
- El panel de detalle es fijo de 340 px (`components/DownloadDetailPanel.vue:3`) y las acciones solo salen con el ratón (`:2193-2199`).
- **Arreglo:** métricas que se desplazan con la lista o en una línea, filas apiladas, detalle como cajón y acciones visibles en táctil.

**X-48 · Detalle de álbum y de artista roto a 380 px**
- La portada `w-48 h-48` va al lado del texto (`AlbumDetailView.vue:40-46`, `ArtistDetailView.vue:40-46`); en Artista la cabecera `shrink-0` (`:38`) casi no deja sitio a la lista; las filas de artista se desbordan (`:229`).
- **Arreglo:** portada encima del texto, la cabecera que se desplace con la lista y ocultar la columna de fuentes.

**X-49 · Filas de Tracks desbordadas a 380 px; recortadas en Compact** (amplía #23)
- Las celdas fijas suman 312 px más los huecos, contra unos 324 disponibles; el título tiene a la vez `min-w-[200px]` y `min-w-0` (`LibraryView.vue:1201`); la cabecera queda fuera del scroll (`:1107-1149`).
- En Compact la fila mide 40 px, no los 38 acordados (`design/system.ts:17`), con `py-1` y dos líneas: la segunda se corta (`:1175`, `:1208-1232`). Los textos truncados no tienen tooltip.
- **Arreglo:** fila móvil con título y ⋯, Compact de una línea a 38 px y `:title`.

**X-50 · Filas de Albums y Artists con un ancho mínimo muy grande; Albums se desborda en vertical en Compact** (amplía #9/#10)
- Albums ≈916 px de mínimo (`LibraryAlbumsView.vue:479-527`) y Artists ≈720 px (`LibraryArtistsView.vue:441-465`).
- La columna de estados de descarga apila 2 líneas en una fila virtual fija de 58 px (`design/system.ts:19`) y pisa la fila siguiente.
- **Arreglo:** el estilo de lista de Tracks con columnas que se ocultan y un chip de resumen.

**X-51 · Barra inferior móvil muy alta, botones diminutos y los avisos la tapan**
- A 380 px se parte en unas 3 filas más las pestañas (≈170 px) (`StatusBar.vue:19-43`, `:228-339`); los controles del reproductor ofrecen unos 18 px de toque (`:265-296`).
- La posición de los avisos usa el valor fijo `--shell-status-h: 48px` (`tokens.css:70`), no el alto medido `--status-bar-h` (`StatusBar.vue:953-958`).
- **Arreglo:** chip de tareas solo con icono, mini reproductor en una fila con botones de 40-44 px y `var(--status-bar-h)` para los avisos.

**X-52 · Con el sidebar plegado no queda ningún botón de play/pause**
- Los controles del dock solo salen con el sidebar abierto (`components/shell/SidebarPlayerDock.vue:39-41`); el riel plegado muestra solo la portada (`components/player/NowPlayingNavButton.vue:21-28`); los de la barra inferior son `lg:hidden` (`StatusBar.vue:264`).
- **Arreglo:** play/pause bajo la portada en el riel, o mostrar los de la barra cuando el sidebar está plegado.

**X-53 · La cabecera del reproductor completo ocupa 3-4 filas a 380 px**
- `FullscreenPlayer.vue:30-160`: «Back to Library», Up next, 4 pestañas con texto largo y controles.
- **Arreglo:** pestañas solo con icono y ocultar Up next en ancho estrecho.

---

## Menores

| Id | Área | Qué falla y dónde | Arreglo |
|---|---|---|---|
| X-54 | Búsqueda | MusicBrainz muestra «No results» cuando la búsqueda falló; acepta campos de solo espacios; Enter lanza dos búsquedas (`components/MusicBrainzMatchModal.vue:198,213-214`) | Estado de error, recortar espacios, bloquear Enter |
| X-55 | Búsqueda | Los filtros en cliente no ignoran tildes («beyonce» ≠ «Beyoncé») y recortan espacios de forma distinta: Downloads, Favorites, Playlists (`PlaylistView.vue:1328`), Logs (`LogsView.vue:429-430`), hoja de atajos | Un helper común: trim, minúsculas, NFD sin diacríticos |
| X-56 | Búsqueda | Playlists: los conteos de sección ignoran la búsqueda; sin estado «sin resultados» (`PlaylistView.vue:104,155,210`) | Conteos filtrados y estado vacío |
| X-57 | Búsqueda | Downloads dice «No tracks match» mientras aún carga el historial (`DownloadsView.vue:1616-1634`, `:1033`) | «Searching history…» |
| X-58 | Búsqueda | Un texto de solo signos o emojis (`!!!`, `%`) se trata como «sin búsqueda»: lista todo bajo el chip (`library_query.rs:458-463`) | LIKE escapado de respaldo o aviso claro |
| X-59 | Búsqueda / Navegación | Ctrl+F desde el reproductor completo navega detrás de él (`SearchView.vue:860-870`) | Cerrar el reproductor al navegar |
| X-60 | Búsqueda | El `search_library` sin usar tiene sus propios fallos: LIKE sin escapar, solo pliega mayúsculas ASCII, no filtra cuarentena, traga errores, orden por título (`src-tauri/src/commands/search.rs`) | Aviso para la rama 26: montarla sobre `filter_where`, FTS y bm25 |
| X-61 | Búsqueda | En Albums y Artists el texto filtra por pistas: «love» en Artists lista a cualquiera con una canción «love» (`library_albums.rs:172-181`, `library_artists.rs:214-216`) | Búsqueda con ámbito de nombre, como el modelo de Ctrl+F |
| X-62 | Búsqueda | La búsqueda se pierde al navegar (Favorites, Playlists, Metadata, Lyrics y Logs no la guardan; Library la borra al volver por el sidebar); el modal de Ctrl+F no se refresca durante una sincronización | Una política: `q` por vista en la URL; escuchar `onLibraryPagesInvalidated` |
| X-63 | Selección | Cinco barras de selección distintas; `components/ui/SelectionBar.vue` sin uso (solo se exporta en `ui/index.ts:16`); clic simple con reglas distintas; Ctrl+A en ningún sitio; la barra de Library invade el sidebar y el mini reproductor (`LibraryView.vue:548`) | Un SelectionBar común, reglas de clic y teclado únicas, posición dentro del contenido |
| X-64 | Menú | La protección de playlists inteligentes mira `playlist.smart`, pero el backend manda `is_smart`: Rename activo en inteligentes (`PlaylistView.vue:2432-2435,1856,1209-1212`); el menú sale en la esquina de la tarjeta; Delete cambia de playlist antes de confirmar | Comprobar `is_smart`, abrir en el cursor, confirmar antes |
| X-65 | Menú | Menú de Library sin alto máximo ni scroll (`:809`); no se cierra al desplazar la lista ni con otro clic derecho; quitar una pista deja su id seleccionado; la cola calcula la posición por su cuenta | Un componente ContextMenu común |
| X-66 | Menú | F y N actúan solo sobre la primera seleccionada; el desplegable «Fetch Lyrics» cambia en silencio el ajuste global (`LyricsView.vue:2463-2476`); «View on Spotify/Qobuz» con `window.open` *(confirmar)*; el refresco de Metadata pierde la selección; el «More» de Downloads no se cierra con un clic fuera; bloquear el menú nativo impide copiar texto de error | Ver cada punto |
| X-67 | Atajos | El registro guarda un atajo por combinación: un segundo Escape pisa al primero (`useKeyboardShortcuts.ts:81,112-115`); Cmd no vale por Ctrl; Ctrl+1..8 no funciona en AZERTY (`:48`); Ctrl+K tiene dos dueños | Array por combinación; Ctrl o Meta; `event.code` |
| X-68 | Foco | La paleta se queda el Tab; el onboarding no atrapa el foco y Escape salta todo el asistente; el editor de sincronía no tiene rol de diálogo; las píldoras de la barra no responden a Enter ni Space; los popovers no cierran con Escape (amplía #882) | Ver cada punto |
| X-69 | Foco | La barra de progreso de 4 px es una parada de Tab invisible (`App.vue:30-56`); no hay «saltar al contenido»; los diálogos de peligro enfocan el botón destructivo (`ConfirmDialog.vue:73-76`) | Enfocar Cancel cuando es de peligro; enlace para saltar al contenido |
| X-70 | Avisos | Con un modal abierto no se llega a los avisos; sin deduplicación de errores idénticos; el contador de grupo va desfasado en uno y aparece dos veces (`useToast.ts:114-117`); un fallo al copiar no avisa; 31 avisos de error sin la causa (p. ej. `DownloadsView.vue:850`, amplía #660) | Ver cada punto |
| X-71 | Avisos | Ruido en `/downloads` («Queue order updated», Paused/Resumed, «Concurrency Updated»: `DownloadsView.vue:847,1349,1823,1838`); los «success» del backend se muestran como info (`useNotificationListener.ts:328-331`) | Mostrarlo en la propia vista; mapear success → success |
| X-72 | Navegación | Las pestañas de Library son pantallas con su propia cabecera; migas, sidebar y títulos no coinciden (Dashboard «Overview», Logs «System», Settings «Workspace»; sin miga «Tracks»); el detalle siempre resalta Library (`navigation.ts:38,94-100`) | Una cabecera común; la línea superior derivada de `locate()`; recordar la sección de origen |
| X-73 | Navegación | La pestaña de artista se reinicia; el watch de artista se dispara al salir; «Back to Library» solo cierra el reproductor; la búsqueda se pierde con Back; «More» del móvil nunca se marca activo; la paleta y Ctrl+1..8 no siguen el sidebar; el cajón móvil no tiene fondo ni trampa de foco | Ver cada punto |
| X-74 | Densidad | Compact no usa los 38 px: track 40, playlist 44, artistTrack 48, lyrics/metadata 50, album/artist 58 (`design/system.ts:16-26`); `--density-row-height` solo lo usa `SkeletonRows`; rellenos fijos (`AlbumDetailView.vue:137`, `FavoritesView.vue:669`, búsqueda, Logs; cola a 56 px) | Alturas derivadas de los tokens |
| X-75 | Adaptable | Botones de menos de 40 px (`AppHeader.vue:36,47`, `AppSidebar.vue:37`, `LibraryView.vue:1334-1345`, etc.) y acciones que solo salen con el ratón (Playlists, Downloads, búsqueda) | `target-min` y mostrar en `(hover: none)` |
| X-76 | Adaptable | Ocultos en ancho estrecho: densidad, chip de almacenamiento con «Change Location» (sin confirmar que Settings lo cubra), insignia de calidad, columnas DL/Quality | Comprobar que cada uno tiene alternativa |
| X-77 | Adaptable | La huella AcoustID sin cortar ensancha la tabla de Duplicates (`LibraryDuplicatesView.vue:496`) | Truncar con `title` |

## Pulido

| Id | Qué |
|---|---|
| X-78 | Cajas de búsqueda distintas: placeholders, botón de limpiar (no lo hay en Albums, Artists ni Favorites), Library con `type="text"`, sin aria-label, anchos y debounce de 0, 200, 250 o 500 ms; «⌘F» en todos los sistemas (`AppHeader.vue:95`); Library «N Tracks» sin «de M» |
| X-79 | Iconos y textos de menú: el mismo icono para la cola y para playlist, mayúsculas mezcladas («Play Now» / «Play now»), la cola sin iconos, «Delete audio» en descargas fallidas |
| X-80 | La barra de cuenta atrás del aviso no se anima; clase `.toast-progress` duplicada; regiones vivas anidadas; cálculo de progreso duplicado en App y StatusBar con `useGlobalProgressBar` sin uso; el «Pro tip» no respeta su retardo |
| X-81 | Rutas desconocidas redirigen al Dashboard en silencio; en el riel plegado, el nombre accesible es la ligadura del icono (`AppSidebar.vue:81-85`); geometría fija `top-[68px]` |

---

## Orden de trabajo sugerido

1. **Arreglos baratos y aislados de alto impacto:** X-01, X-02, X-16, X-26, X-25, X-27, X-24, X-29, X-35, X-36, X-38, el offset de X-51 y la propagación de Escape de X-22.
2. **Búsqueda unificada (rama 26):** X-03 a X-14 y X-55 a X-62 como lista de comprobación.
3. **Menú central (49):** X-15, X-17 a X-23, X-34, X-63 a X-66.
4. **Diseño adaptable (4):** X-42 y X-43 primero (arreglan de golpe la columna de tableta y 1024 px con sidebar); luego las vistas en este orden: Downloads, Playlists, Lyrics/Metadata, Settings, detalles, filas de Library; X-74 junto con #23.
5. **Alineación con el diseño acordado:** X-40, X-41, X-72.

---

## Confirmación con la app instalada (22 dic, 22:30Z)

- **Dónde:** cabeza nueva de #938, `9c6f0c6`, que ya trae los arreglos de la auditoría. Paquetes de la UI instalados desde `ui/package-lock.json` en la máquina en la nube (con el sí del usuario).
- **Suite de la UI:** 236 ficheros y 1722 tests, todos en verde (vitest, jsdom). El build y Rust no se corrieron.
- **Pruebas de reproducción:** tests desechables, guardados en `audit/repro-05/` para que el hilo de arreglos los convierta en tests de regresión. Cada uno pasa mientras el fallo sigue presente. Se borraron del clon: no hay cambios en el repo.

| Id | Resultado en `9c6f0c6` | Cómo |
|---|---|---|
| X-01 | **Arreglado** en el código (commit `8107b8d`: sale si la vista no está activa, con Ctrl/Meta/Alt, en SELECT y en diálogos o menús) | Lectura; no se probó en ejecución |
| X-02 | **Arreglado** en el código (`8107b8d`: confirmación, solo filas visibles, informa de fallos parciales) | Lectura |
| X-16 | **Arreglado** en el código (`7f555c6`: `createPlaylistWithTrack` crea y añade) | Lectura |
| X-03 | **Reproducido:** pide `(0, 50)` y no muestra el total aunque el backend diga 900 | `search.spec.ts` |
| X-04 | **Reproducido**, dos variantes: (1) borrar la caja con una petición en vuelo deja «Stale Hit» bajo la caja vacía; (2) una respuesta vieja que llega tarde pisa a la nueva | `search.spec.ts` |
| X-07 | **Reproducido:** Ctrl+K envía `Sigur* Rs*`, `Bjrk*`, `ACDC*`, y con «坂本龍一» no envía nada | `palette.spec.ts` |
| X-24 | **Reproducido:** un fallo `requires_auth` va al grupo `download:failed` y `downloadPopupAllowed(plan, '/downloads')` da `false` | `toasts.spec.ts` |
| X-25 | **Reproducido:** un error agrupado (`system:worker`) lo sustituye un info y desaparece a los 6 s; aviso de advertencia seguido de error: con entrar y salir el ratón, el error se cierra al instante | `toasts.spec.ts` |
| X-26 | **Reproducido:** un error y luego tres éxitos dejan el error fuera de la pantalla. Ojo: un test del repo (`useToast.spec.ts`, «keeps history unread when auto-evicted…») da este desalojo por bueno, lo que choca con la regla de errores persistentes. Hace falta decidir y cambiar ese test | `toasts.spec.ts` |
| X-27 | **Reproducido:** con el aviso en pausa, un evento nuevo del mismo grupo lo cierra a los 5 s | `toasts.spec.ts` |
| X-28 | **Reproducido:** `planSyncNotification().critical === false` | `toasts.spec.ts` |
| X-29 | Sigue igual en el código: reproductor `z-[200]`, avisos 100, modales 60 | Lectura (jsdom no calcula capas) |
| X-35 | Sigue igual en el código: `const albumId = Number(route.params.id)` sin watch | Lectura |
| X-21, X-32 | Sin confirmar: dependen del motor de render (WebKitGTK o WebView2) | Pendiente de prueba en el portátil |

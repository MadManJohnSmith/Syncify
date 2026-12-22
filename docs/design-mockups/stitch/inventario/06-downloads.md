# 06 · Downloads — inventario

Diseño: `06-downloads.html` ("06b · Downloads — Interactive & States"). Código: `ui/src/views/DownloadsView.vue` (ruta `/downloads`, `/queue` redirige), `components/Download*.vue`, `QualitySplitButton.vue`, `utils/downloadRow.ts`, `utils/downloadFailure.ts`.

## 1. Estructura
- Page header card (`rounded-2xl bg-surface border px-5 py-3.5 min-h-[84px]`): icono `download` (filled) en caja `w-10 h-10 rounded-xl bg-accent/60 border-primary/40`; eyebrow `SYNC & TRANSFER`; título `Downloads`; subtítulo "High-speed FLAC queue, batch workers, metadata enrichment & failure recovery"; acción primaria `Download favorites` (icono `favorite`).
- Barra de filtros (ver Estándar de filtros).
- Tira KPI (grid 2/3/5 col): Parallel Downloads (stepper −/+ "16" + "48.2 MB/s"), Pending Queue ("30,000 · ~142 GB est."), Completed Today ("1,420 · 99.6% FLAC"), Failed Items ("6 · Inspect →" que salta a Failed), Estimated ETA ("51m 14s · 1.84 TB free").
- Tabla/lista: cabecera `bg-neutral/40` con título dinámico ("All Queue Items" → etiqueta de pestaña), chip "8 shown", acciones contextuales por pestaña; filas `px-4 py-3` con portada/icono de estado 40px, título, chip de servicio, chip de calidad, artista · álbum, columna de progreso (w-44) y acciones; lista `max-h-[400px]` con degradado inferior.
- Shell estándar (breadcrumb `Sync & Transfer › Downloads`, ⌘F, Cozy/Compact); status bar ("All workers online · 48.2 MB/s · 16 concurrent FLAC streams", "Queue: 30,016 tracks", `v2.4.0`).

## 2. Sub-vistas/pestañas
- All Queue (30,016) · Active (16) · Queued (30,000) · Completed (1,420) · Failed (6). Cambian el título de la tabla y la botonera: All = Pause active, Clear queue, Clear completed, Retry all, Clear failed; Active = Pause active; Queued = Clear queue; Completed = Clear completed; Failed = Retry all, Clear failed.

## 3. Filtros
### Estándar de filtros (componente compartido)
Sección "CATEGORY SELECTOR & CONTROL BAR". Clases literales:
- Card: `rounded-xl bg-surface border border-border px-3 py-2 flex flex-wrap items-center justify-between gap-2`
- Grupo de píldoras (`role="tablist"`): `inline-flex flex-wrap items-center gap-1.5 p-1 rounded-full bg-neutral border border-border`
- Píldora activa: `px-3.5 py-1 rounded-full border bg-primary border-primary text-on-primary font-bold text-center shadow-sm text-[11px] inline-flex items-center justify-center gap-1.5 transition-colors`
- Píldora inactiva: `px-3.5 py-1 rounded-full border bg-transparent border-border text-text-secondary font-bold text-center hover:text-text-primary hover:border-primary/40 text-[11px] inline-flex items-center justify-center gap-1.5 transition-colors`
- Icono de píldora: `material-symbols-outlined text-[14px]` (layers, downloading, schedule, check_circle, error_outline).
- Recuento: dentro de la etiqueta, entre paréntesis y con separador de miles: `All Queue (30,016)`. Sin `<strong>` aparte.
- Grupo derecho: `flex flex-wrap items-center gap-2`.
- Búsqueda: wrapper `relative w-48`; icono `material-symbols-outlined text-[14px] text-text-secondary absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none` (`filter_list`); input `w-full h-7 pl-7 pr-2.5 rounded-lg bg-neutral border border-border text-[11px] text-text-primary placeholder:text-text-secondary focus:outline-none focus:border-primary focus-visible:ring-2 focus-visible:ring-primary`, placeholder "Filter queue...".
- Select: `h-7 px-2.5 rounded-lg bg-neutral border border-border text-[11px] text-text-primary focus:outline-none focus:border-primary focus-visible:ring-2 focus-visible:ring-primary`; opciones All Services, Qobuz, Tidal, Deezer.
- Comportamiento: píldora + texto + select se combinan (AND); el chip "N shown" refleja el resultado.

### Filtros reales de la app que el estándar debe absorber
- Píldoras `filterTabs` (All/Active/Queued/Failed/Done) con dot activo y `<strong>` de recuento (`DownloadsView.vue` ~l.104, clases `filterPill*` en `utils/uiClasses.ts`).
- Búsqueda "Filter queue: title, artist, album or error" con botón limpiar.
- Selects `Job: all` (por job) y `Service: all` (servicios presentes en la cola, no lista fija).
- Píldora `Show history / Hide history` (solo en All).
- Chips de causa "Problems" (`DownloadFailureGroups.vue`): Sign-in expired, Account problem, No certain match, Quality not available, No source, Network, Timed out, Failed verification, Folder or tags, Unexpected (`utils/downloadFailure.ts`).
- Clic en un job del panel Jobs = filtro por job.

## 4. Estados
- Mostrados: filas Downloading · NN% + MB/s y barra; Queued · #17; Completed · 2m ago (+ "Verified SHA-256", tamaño); Failed "HTTP 404 Not Found / Retry 3/3 exhausted"; Failed "Region Restricted / Fallback: Qobuz available"; status bar "All workers online".
- No dibujados (aunque el script referencia `dl-state-metadata`, `dl-state-booklet`, `dl-modal-details`): vacío, carga, error de carga, cola en pausa, filtrado sin resultados.

## 5. Modales/menús/toasts
- Ninguno dibujado. Botones "Metadata", "Booklet", "Inspect tags", "Open Modal", `more_horiz` apuntan a tarjetas de estado inexistentes.

## 6. Iconos
Shell (común a todas): graphic_eq, chevron_left, chevron_right, search, notifications, dock_to_left, dashboard, library_music, queue_music, favorite, rate_review, download, sync_alt, manage_accounts, sell, lyrics, skip_previous, play_arrow, skip_next.
Página: download, favorite, layers, downloading, schedule, check_circle, error_outline, filter_list, bolt, remove, add, queue, task_alt, error, timer, pause, delete_sweep, cleaning_services, refresh, playlist_remove, more_horiz, gpp_bad.

## 7. Datos
Diseño: título, servicio, calidad (24-bit / 96kHz, FLAC 16/44.1), artista · álbum, %, velocidad, posición en cola, tamaño, hace cuánto, código de error, reintentos, fallback.

**Falta en el diseño** (existe en código):
- Columnas reales: Status, Track, Album, Service, Requested, Delivered, Progress / what to do; badge Delivered en ámbar si es inferior a lo pedido (`belowRequest`).
- Estados Skipped y Cancelled (`utils/downloadRow.ts` STATUS_LABEL).
- Panel Jobs (`DownloadJobPanel.vue`): nombre #id, cuenta, calidad, barra %, contadores completed/requested · active · queued · failed · skipped, velocidad, estado, Cancel pending, Retry failed, Clear finished; banner "The queue is paused. Nothing new downloads until you resume." + Resume.
- Grupos de fallo con detalle "what / todo" y acciones (Retry these (N), Retry network failures, Retry all failed, Open Accounts, Search library, Review matches, Settings).
- Panel lateral de detalle (`DownloadDetailPanel.vue`): What happened / What you can do, Quality and provider (Requested, Original source, Provider, Received, Result, Reason), Job/Source/Account/Asked for/Delivered/Attempts, Phase timings, Timeline, Technical detail, Copy report, Show in folder, Remove from list.
- Pause/Resume de toda la cola, menú More (Download Settings, Clean rows without file, Queue report, Refresh, Cancel queued downloads, Clear failed), QualitySplitButton (Default/Follow Settings + calidades), reordenar Queued arrastrando, atajos de teclado.
- Queue report (Selected, Eligible, Missing sources, Already queued or downloaded, Cancelled, Physical files, Success rate, Source locked, Stale / 404, Audio, LRC, Covers, Booklets).
- Drawer Download Settings (Concurrent downloads, Download location + Browse, Staging, Free, estado de ruta Valid/Missing/Read-Only/Unavailable) y modal "Create Download Job" (`DownloadFavoritesModal.vue`: source, destination, account, type, quality, límite 5/25/50/100/All, High queue priority, Sync cloud favorites first).
- Estados vacío/carga/filtrado/error: "Could not load the download queue" + Retry; vacíos por pestaña; "Clear All Filters", "Download Favorites", "Browse Library" (`DownloadsEmptyState.vue`).
- "Show more done/failed (N remaining)".

**Sobra en el diseño**: ~142 GB est., 99.6% FLAC, "Completed Today" (los contadores son totales), Verified SHA-256 por fila, "Fallback: Qobuz available" / Switch Source, botones Metadata/Booklet/Inspect tags por fila, Prioritize (en código es arrastrar), "Pause active" por fila, stepper hasta 32 (código 1–10), status bar con workers.

**Nombres distintos**: Completed → Done; All Queue → All; Clear queue → Cancel queued downloads; Retry all → Retry all failed; Download favorites → Download Favorites; Parallel Downloads → "N parallel"; Pause active → Pause/Resume; Failed Items/Inspect → chips Problems.

## 8. Recomendación
- Mantener header card, Estándar de filtros, filas con chips y la botonera contextual por pestaña.
- Añadir: pestañas de causa (como segunda fila de píldoras), selects Job/Service, panel Jobs + banner de pausa, panel de detalle, More menu, split de calidad, vacíos/error.
- Cortar o sustituir por datos reales los KPI sin dato (GB est., % FLAC, Today) y las acciones por fila inexistentes; ETA y velocidad sí existen (`formattedThroughput`, `formattedEta`), espacio libre solo en settings.

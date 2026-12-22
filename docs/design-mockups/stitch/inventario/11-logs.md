# 11 · Logs — inventario

Diseño: `11-logs.html`. Código: ruta `/logs` → `ui/src/views/LogsView.vue`, `composables/useLogs.ts`, `api/logs.ts`. Logs no está en la sidebar: es un destino de la status bar (`components/shell/navigation.ts`, `UTILITY_ITEMS`).

## 1. Estructura
- Page header card: icono `terminal` filled; eyebrow `SYSTEM TELEMETRY` + chip verde "Streaming Live"; título `System Logs` + chip del nivel activo ("All Levels"); subtítulo "4,812 structured diagnostic events across workers, sync engines, and audio output"; acciones `Export JSON` (download, secundaria) y `Clear logs` (delete_sweep, estilo peligro `bg-error/15 border-error/30 text-red-300`).
- Barra de filtros (niveles + búsqueda + módulo).
- Stream a ancho completo: cabecera `bg-neutral/40` "All Levels Stream" + "7 entries shown"; filas monoespaciadas `p-3.5` con hora (ms), badge de nivel, chip de módulo, contexto a la derecha (worker_id=04, device=WASAPI, job=delta_sync…), mensaje y, en algunas, bloque `<pre>` (stack trace o JSON) siempre visible; `max-h` con degradado inferior.
- Status bar: "Log collector active · 4,812 total entries · 1 error in last hour", "Retention: 30 days", v2.4.0.

## 2. Sub-vistas/pestañas
- Niveles como pestañas: All Levels · Errors (1) · Warnings (1) · Info & Sync (3) · Success (1) · Debug (1). Cambian el chip del título y la cabecera del stream.

## 3. Filtros (reemplazar por el Estándar de filtros de 06-downloads)
- Píldoras de nivel sin contenedor (`flex flex-wrap items-center gap-1.5`), con dot de color en vez de icono. → grupo de píldoras estándar con contenedor; icono 14px por nivel (p. ej. error, warning, info, check_circle, bug_report) y recuento `(N)`.
- Búsqueda `relative w-44`, placeholder "Search message or module...". → input estándar.
- Select módulo: All Modules, QobuzWorker, AudioEngine, SyncScheduler, MetadataTag. → select estándar con las opciones reales (ver Datos).
- Faltan en el diseño: rango de fechas (dos `input type=date`) para el historial en disco.

## 4. Estados
- Dibujados: filas por nivel (fila ERROR con fondo `bg-error/5`), "Streaming Live", contador de visibles.
- No dibujados: carga ("Loading system logs..."), vacío ("No system logs recorded" / "Native events and operations will appear here in real-time."), filtrado sin resultados ("No audit logs match the current filter or search criteria."), cargando historial, auto-scroll pausado, detalle plegado.
- `resetLogFilters()` existe en el script pero no hay botón.

## 5. Modales/menús/toasts
- Ninguno dibujado ("Clear logs" apunta a `log-modal-clear`, inexistente).
- En código no hay confirmación al limpiar; hay toasts: "Logs Cleared", "Copied (N log lines…)", "Copy Failed", "Export Successful", "Export Failed", "History Loaded", "History Load Failed", "Path Copied" (`useLogs.ts`, `LogsView.vue`).

## 6. Iconos
graphic_eq, chevron_left, chevron_right, search, notifications, dock_to_left, dashboard, library_music, queue_music, favorite, manage_accounts, skip_previous, play_arrow, skip_next, terminal, download, delete_sweep, settings.

## 7. Datos
Diseño: timestamp con ms, nivel (ERROR, WARN, INFO, SUCCESS, DEBUG), módulo, contexto clave=valor, mensaje, payload `<pre>`, total de eventos, errores última hora, retención.

**Falta en el diseño** (existe en código):
- Nivel TRACE (`api/logs.ts` `SystemLogLevel`; select de `LogsView.vue`), con nota de que SUCCESS solo vive en memoria y no filtra Load History/Export.
- Módulos reales del select: Spotify, Qobuz, Tidal, Deezer, Apple Music, SoundCloud, MusicBrainz, Last.fm, Downloads, Lyrics, Enrichment, Worker, Database, Filesystem, Security, Library, System.
- Badge de proveedor + `[category]` (módulo) por fila (`useLogs.ts` l.255).
- Estado de enrichment: "Enrichment Active/Paused", "Pending: N | Done: N", botón Pause Worker / Resume Worker.
- "File Logging Active" (ruta del archivo en tooltip; en dev botón con nombre del archivo que copia la ruta).
- Contador "(filtrados / total logs)".
- Historial en disco: rango de fechas, Load History, Load Older (N of M).
- Acciones: Auto-scroll (vertical_align_bottom), Copy displayed logs (content_copy), Export (texto `.txt`, historial en disco con diálogo), Clear (delete).
- Detalle expandible por fila (expand_more/expand_less) con JSON redactado; no siempre visible.
- `LoggingStatus` (`api/logs.ts`): `retention_days`, `buffer_count`, `log_level`, `max_file_size_mb`, `log_dir` (la status bar del diseño puede usar retention y buffer reales).

**Sobra en el diseño**: Export JSON (el export real es texto plano sanitizado), "Streaming Live" como estado (no hay indicador de stream; lo más cercano es File Logging Active), "1 error in last hour", módulos tipo QobuzWorker/AudioEngine/SyncScheduler/MetadataTag, contexto clave=valor en columna propia (los `fields` van al detalle), stack traces formateados, categoría "Info & Sync".

**Nombres distintos**: System Logs ↔ "Audit & System Logs"; Errors/Warnings/Info & Sync/Success/Debug ↔ ERROR/WARN/INFO/SUCCESS/DEBUG/TRACE; Export JSON ↔ Export (download, .txt); Clear logs ↔ botón icono "Clear system and console logs"; Search message or module... ↔ "Search logs & events...".

## 8. Recomendación
- Mantener header card, stream de ancho completo y badges de nivel; pasar los niveles al Estándar de filtros (con TRACE) y el select de módulos a la lista real.
- Añadir: rango de fechas + Load History/Load Older, auto-scroll, copiar, estado de enrichment con Pause/Resume Worker, File Logging Active, detalle plegable, estados carga/vacío/sin resultados.
- Renombrar Export JSON a Export (.txt); añadir confirmación a Clear (hoy no existe en código: decisión de producto). Status bar con datos de `getLoggingStatus()`.

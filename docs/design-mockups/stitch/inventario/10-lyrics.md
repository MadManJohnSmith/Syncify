# 10 · Lyrics — inventario (diseño vs código)

Diseño: `stripped/10-lyrics.html`. Código: `ui/src/views/LyricsView.vue` (3.3k líneas), `components/LyricsTypeBadge.vue`, `utils/lyricsType.ts`, `api/lyrics.ts`, `composables/useLyricsSettings.ts`, `useLyricsAutoScroll.ts`.

## 1. Estructura
- Header card: icono `lyrics`, eyebrow `ENRICHMENT` + pill `30,084 Tracks`, título `Lyrics`, subtítulo "Find, sync, and embed time-coded lyrics and LRC sidecars across your library". Acciones: `Quality Report` (`assessment`), `Tools` (`build`), `Fetch Lyrics (1,804)` (primario, `auto_awesome`).
- Barra de filtros (pills + búsqueda + select de idioma).
- Franja de sync activo: "Syncing · LRCLIB + Musixmatch 67%", "Synced 24,870", "Unsynced 3,410", "1,804 missing", `Review missing`, `Pause`.
- 2 paneles: izq. tabla (checkbox, #, Track, Src, Sync, Status) + barra de selección (`Scan disk`, `Re-check`, `Export`, `Embed`) + "5 of 30,084 tracks shown"; der. editor (título, badge `Synced`, "LRCLIB · Line-synced · LRC sidecar", `Save`, 3 pestañas).
- Barra de estado: "Lyrics engine ready", "24,870 synced · 3,410 unsynced", "1,804 missing lyrics", `v2.4.0`.
- Código: sin header card; toolbar con búsqueda, select, iconos (`analytics`, `tune`), franja de stats (synced / unsynced / no lyrics / embedded) y botones `Scan disk`, `Re-check all (Karaoke)`, `Sidecars .lrc`, `Cover sidecars` (`LyricsView.vue` l.20–80).

## 2. Sub-vistas
- Editor: `Visual` · `LRC Text` · `Versions & Tools`.
- Código: toggle `Visual` / `LRC Text` solo en modo edición (l.376–390) con `Cancel` / `Save Changes`; versiones en modal "Saved Versions"; editor de tokens (word-level) y "Advanced Sync Editor" aparte.

## 3. Filtros (→ componente compartido)
- Pills: `All`, `Synced`, `Unsynced`, `No lyrics`.
- Búsqueda: "Filter tracks..." (código "Search tracks...").
- Select idioma: `All Languages`, `English`, `Instrumental`, `Japanese`.
- Código (l.22–30) select: `All Tracks`, `Synced Lyrics`, `Unsynced Lyrics`, `No Lyrics`, `Downloaded Only`, `Timestamp Issues`. → Pills: All / Synced / Unsynced / No lyrics / Downloaded / Timestamp issues. El select de idioma no tiene dato por pista (idioma solo es preferencia de proveedor y campo de versión), quitarlo o sustituir por select de tipo (`Synced/Timed/Plain`).

## 4. Estados
- Diseño: filas `Synced`, `Embedded`, `Unsynced`, `No lyrics` ("Missing .lrc"); niveles `Line`, `Word`, `Plain`, `None`; sync en curso; versión `Pinned`.
- Faltan en diseño (código): "No tracks in library / Import music from streaming services to get started", "No results for this filter.", "Select a Track / Choose a track from the list to view and edit its lyrics", "No Lyrics Available / This track doesn't have any lyrics yet" (+ `Search for Lyrics`, asociar archivo `attach_file`), "No provider returned results for this track.", resultado `Instrumental`, embed deshabilitado "The track must be downloaded to disk to embed its lyrics", progreso por lote (Progress n/m, éxito/fallo), "Process cancelled by the user.", "Ctrl+S / Cmd+S saves changes.".

## 5. Modales / overlays
- Diseño: ninguno dibujado; herramientas inline en `Versions & Tools` (`Search LRCLIB` "Fetch synced candidates", `Karaoke upgrade` "Aim for word-level sync", "Saved versions · 2 stored", `Pin version`, `Play downloaded track`, `Embed into FLAC`).
- Código (sin diseño): "Search for Lyrics" (resultados por fuente con preview y aplicar), "Lyrics Quality Report" (Sync Level Breakdown: Syllable/Word/Line-level, Embedded in file; Issues Found; Recommendations, `Run`), "Lyrics Sources" (prioridad ▲▼, probar proveedor, Preferences: Preferred language, Minimum sync level, Storage format, Retry failures, "Fetch lyrics automatically on import", "Retry tracks whose search failed"), "Advanced Sync Editor" (marcar con Space, atajos), "Saved Versions" (`Pinned`, `Current`, fuente/formato/nivel/idioma/fecha), "Re-check lyrics (Karaoke)" (Checked, Upgraded to word, Other improvements, Filled, Already optimal, Rejected as worse, Failed, No FLAC embed; continuar en segundo plano), "Delete track lyrics?" (conserva audio).
- Menús: Fetch Lyrics (`Prefer synced` / `Unsynced OK` / `Synced only`), Export (`LRC Format` / `TTML Format` / `Plain TXT`).

## 6. Iconos
add, assessment, auto_awesome, build, chevron_left, chevron_right, dashboard, dock_to_left, download, favorite, graphic_eq, library_music, lyrics, manage_accounts, my_location, notifications, play_arrow, play_circle, queue_music, rate_review, schedule, search, sell, skip_next, skip_previous, sync_alt

## 7. Datos
**Falta en el diseño**
- Acciones por pista: `Edit`, asociar `.lrc/.txt`, exportar en formato nativo, versiones (`history`), borrar letra; tiempo actual/total en el editor; `-0.5` / `+0.5` / set-from-player / insertar / borrar verso (el diseño tiene casi todo menos borrar verso).
- Lote: `Fetch Lyrics` con modo, `Export` LRC/TTML/TXT, `Upgrade`, `Embed`, `Clear`.
- Herramientas globales: `Sidecars .lrc`, `Cover sidecars`, `Re-check all (Karaoke)`.
- Stat `embedded`; tipo `Timed` y `Unknown` (`utils/lyricsType.ts`); nivel `Syllable`.
- Ajustes de proveedores y preferencias (también en Ajustes › Lyrics).

**Sobra en el diseño**
- `Pause` y franja "Syncing · LRCLIB + Musixmatch": no hay trabajo global pausable; los lotes muestran progreso y se cancelan. Musixmatch como proveedor: verificar contra la lista real de proveedores (se carga de la base de datos, "No providers configured in the database.").
- `Validate timing`, `Clear timestamps`, `Review missing` y `Sync timestamps` como botones (el código lo cubre con filtro "Timestamp Issues" y Advanced Sync Editor).
- Filtro de idioma por pista y opción `Instrumental` como idioma.
- Barra de estado propia (`v2.4.0`, "Lyrics engine ready").

**Nombres distintos**
- `Quality Report` vs "Lyrics Quality Report"; `Tools` (no existe; equivale a "Lyrics sources and preferences" `tune` + botones de sidecars); `Fetch Lyrics (1,804)` vs `Fetch Lyrics` (solo en lote); `Re-check` vs `Re-check all (Karaoke)`; `Karaoke upgrade` vs `Upgrade`/Karaoke Re-check; `Save` vs `Save Changes`; `Hide times` vs "Hide timestamps"; `Add new verse` vs "Insert verse below"; `Embed into FLAC` vs "Embed lyrics into the FLAC file"; `Line/Word/Plain/None` vs badge `Synced/Timed/Plain/Unknown`.

## 8. Recomendación
- Mantener: header card, tabla + editor, pestañas del editor (unifican edición y modales de versiones), controles de verso.
- Ajustar: pills a los 6 filtros reales; cambiar `Pause` por progreso + `Cancel` o quitar la franja; `Tools` como menú con Sidecars .lrc / Cover sidecars / Re-check all (Karaoke) / Lyrics sources.
- Añadir: estados vacíos y "No Lyrics Available", modales Search for Lyrics, Quality Report, Re-check (Karaoke), Delete, menús Fetch/Export, badge `Timed`.

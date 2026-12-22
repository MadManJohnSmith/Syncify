# 02 · Library — inventario

Fuente: `stitch/final/02-library.html`. Código: `ui/src/views/LibraryView.vue`, `LibraryAlbumsView.vue`, `LibraryArtistsView.vue`, `LibraryDuplicatesView.vue`, `components/LibraryTabs.vue`, `components/LibraryCatalogDedup.vue`, `AlbumDetailView.vue`, `ArtistDetailView.vue`.

## 1. Estructura
- Header card: icono `library_music`, eyebrow `LIBRARY`, título `Tracks` (cambia con la pestaña), badge `28,315 Tracks`, subtítulo `Your unified music collection · 18,248 albums · 8,912 artists`. Acciones: solo el tablist de pestañas (derecha).
- Pestaña Tracks: tira de filtros/toolbar → fila "Download State" → tabla de pistas (fade inferior).
- Albums / Artists: barra de control → grid (por defecto) o lista.
- Duplicates: barra de control → lista (por defecto) o grid.
- Una columna, sin inspector ni panel lateral.

## 2. Sub-vistas
- Tabs `Tracks · Albums · Artists · Duplicates` (pill group dentro del header). Código: `LIBRARY_TABS` en `composables/libraryUrlState.ts` (mismos 4 nombres; en código son rutas `/library/*` que conservan filtros compatibles).
- Toggle List/Grid por pestaña (Albums, Artists, Duplicates; Tracks también).

## 3. Filtros (reemplazar por el filter card de Downloads)
- Tracks: search `Filter by title, artist...`; pills `All · Favorites · Hi-Res · Lossy · In Playlist`; chips con contador `Downloaded 14`, `Quarantine 0`, `Duplicates 114`; select `Hide quarantined / Show all`; select `No grouping / Group by Album / Group by Artist`; toggle list/grid; botón sort `Date Added ↓`; botón `Export / Download`.
- Fila "Download State": pills `Queued · Downloading · Failed · Not Downloaded` (estilo distinto: `bg-surface`, sin estado activo).
- Albums: search `Filter albums, artists...`; selects `All accounts`, `All services`; sort `Date Added`; grid/list.
- Artists: search `Filter artists...`; selects accounts/services; sort `Name`; grid/list.
- Duplicates: search `Filter duplicate pairs...`; selects accounts/services; botón primario `Auto-Keep Highest Quality`; grid/list.
- Hay 3 estilos de pill distintos (pill primario del tablist, filter-pill, pill de Download State): unificar en el componente compartido.

## 4. Estados
- En la pantalla: solo selección (`0 selected` oculto, checkboxes, select-all), fila resaltada (album card con borde `primary/50`), play overlay en hover.
- Faltan aquí y están en `states-modals.html`: 4.1 skeleton, 4.2 `Loading albums & artists…`, 4.3 `Your library is empty`, 4.4 `No tracks match your filters`, 4.5 `No tracks indexed for this album yet`, 4.6 `Couldn't load your library`, 4.7 drop target, 4.8 offline/partial, 3.6 bulk bar, 5.3 drill-in.

## 5. Modales / menús
- Ninguno en esta pantalla (sólo botón `More` por fila). Menú contextual, bulk bar y quality menu viven en la galería (3.4–3.6).

## 6. Iconos
account_tree, arrow_downward, check, check_circle, chevron_left, chevron_right, content_copy, dashboard, dock_to_left, download, favorite, filter_list_off, graphic_eq, grid_view, hard_drive, help, library_music, lyrics, manage_accounts, more_vert, notifications, open_in_full, play_arrow, queue_music, rate_review, search, sell, settings, skip_next, skip_previous, sort, sync_alt, terminal, timer, view_list, volume_up.

## 7. Datos
Tabla Tracks: checkbox, `#`/play, Title (cover, título, `artista · álbum`, `account_tree`, contador `queue_music N`), Time, Services (S/Q/T), Meta (score circular), Lyrics (lyrics/timer/help), DL, Quality, Actions (`Show in folder`, `Favorite`, `Download`, `More`). Album card: título, `artista · año`, `N tracks · N downloaded`, servicios, calidad. Album list: progreso %, `1 queued`, cuenta. Artist: `N tracks · N albums · N collaborations`, cuenta, servicios. Duplicate: `Qobuz FLAC 24-bit vs Spotify Ogg 320k`, `Keep Qobuz`, `98% match`, `Keep/Archive`.

**Falta en el diseño** (existe en código):
- Chips `Albums`/`Artists` con contador en el header (`LibraryView.vue` l.27-45).
- Quick filter `Downloaded` como filtro; status chips con estado `disabled` y "—" mientras carga el contador.
- Quarantine: tercer modo `Only quarantined`; badge `Quarantined` en la fila.
- Group by `Genre` y `Quality`.
- Sort: `Title, Artist, Album, Date Added, Quality, Metadata Score, Duration` + `Reverse`; orden al pulsar cabecera de columna; columnas reordenables (drag) y `Reset columns`.
- Botón `Queue N · N queued` con panel de reconciliación (Active/Queued/Completed/Failed/Selected, Threads 1-n, Eligible/Excluded Preflight/Pending/Cancelled).
- Menú `More actions`: `Enrich Metadata` (progreso `Enriching x/y`), `MB Catalog` (import mbdump), `Download Favorites`, `Download complete library (unavailable)`, `Reset columns`, `Keyboard shortcuts`.
- Barra `Active filters` con chips removibles y `Clear all filters`.
- Bulk bar: `Download` (QualitySplitButton), `Favorite`, `Unfavorite`, `Edit metadata`, `Playlist…`+`Add`, `Remove`, `Clear Selection`, `Select the loaded page instead`, progreso por bloques; diálogo de vista previa `N of M selected tracks are eligible`; modal `Edit metadata` por lotes (Title…Explicit, preview/omisiones/resumen).
- Fila: BPM, estado DL `stale` (`warning`), icono del servicio de descarga, servicios `+N` y `Unchecked`, letra `notes` (Plain), fila en reproducción (`equalizer`), `Loading more tracks...`, `Showing all N tracks`.
- Panel lateral `Track detail` (Sources, Accounts & collections, Download, Quarantine + `Restore from quarantine`, Duplicates, acciones Play/Download/Favorite/`Abrir ficha`/Add to playlist/Delete audio) y popover `Known origins`.
- Estados reales: `Syncing your music collection...`, `Your library is empty` (`Scan Local Files`, `Connect Services`), `No tracks match your filters`, `Could not load your library`.
- Albums: filtro `Any coverage / Complete / Partial / Not downloaded`; contadores downloading/failed/not downloaded; `Loading more albums…`.
- Duplicates real: propuestas `Same recording, separate rows`, grupos por ISRC/fingerprint, `Compare fields`, `Merge manually…`, `Merge record` con `Undo merge…`, sección `Albums and artists` (LibraryCatalogDedup).

**Sobra en el diseño**:
- `Auto-Keep Highest Quality`, `Keep Qobuz`, `Archive`, `98% match`: el código fusiona filas (merge) y nunca borra audio; no hay % ni "keep service" → quitar.
- Grid en Albums/Artists/Duplicates: el código sólo tiene lista (decidir si se añade o se quita).
- Botón `Export / Download` de la toolbar: sin comando equivalente → quitar (o mapear a `Download Favorites`).
- Play por fila: retirado por decisión del dueño (`LibraryView.vue` l.1192); `Show in folder` sólo aplica a descargadas (menú contextual).
- Select `Hide quarantined` duplicado con chip `Quarantine` (en código el chip aplica `only` y el select los modos).
- Selects de cuenta/servicio en Duplicates: el código no filtra duplicados por cuenta.

**Nombres distintos**:
- `Filter by title, artist...` → `Filter by title, artist, album, genre...`
- `Group by Album/Artist` → `By Album/By Artist`; `Download State` → `Download state`
- Albums `Date Added` → `Date added`; acción fila `Show in folder` → `Track detail` (icono `right_panel_open`).
- Subtítulo: `Your unified music collection from all services` (sin conteos; los conteos son chips).

## 8. Recomendación
- Mantener header, tabs, tabla y columnas (coinciden con código). Unificar todos los filtros en el filter card de Downloads; mover Download State a pills del mismo grupo.
- Rehacer Duplicates con el modelo real (propuestas + grupos + merge record), sin "Keep/Archive".
- Añadir Queue/More actions, barra de filtros activos y panel Track detail; conectar estados de la galería (4.1–4.6).

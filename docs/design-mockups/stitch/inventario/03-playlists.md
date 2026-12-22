# 03 · Playlists — inventario

Fuente: `stitch/final/03-playlists.html`. Código: `ui/src/views/PlaylistView.vue`, `components/PlaylistCover.vue`, `PlaylistConflictModeDialog.vue`, `PlaylistConflictReviewsDialog.vue`, `PlaylistDuplicatesDialog.vue`, `components/playlists/SmartPlaylistBuilder.vue`, `SmartRuleGroupEditor.vue`, `api/types/playlists.ts`, `utils/smartPlaylistRules.ts`.

## 1. Estructura
- Header card: icono `queue_music`, eyebrow `COLLECTION`, título `Playlists`, badge `46 Playlists`, subtítulo `Local, smart, and synced service playlists`. Acciones: `Sync All` (`sync`), `Import Playlist` (`download`), split primario `Create Playlist` (`add`) + `arrow_drop_down` (`Create Smart Playlist`).
- Filter & control bar (pills + search + sort).
- Workspace 2 columnas: izquierda 288px (Favorites, `My Playlists 18`, `Smart Playlists 4`, `Services` Spotify 12 / Qobuz 8 / Tidal 4, colapsables) · derecha detalle.
- Detalle: cabecera (mosaico 2×2, nombre editable, `Add description...`, `84 tracks · 5h 42m · 612 MB · last sync 4 min ago`, chip `Imported from Spotify (@user)`), control bar (`Play All`, `Shuffle`, `Download`, `Add Tracks`, pill `Push: Synced`, `Refresh`, `More`), avisos `3 conflicts need review.` + `Review conflicts`, `1 possible duplicate · Review and merge`, tabla de pistas, pie `Showing all 84 tracks`.

## 2. Sub-vistas
- Ninguna pestaña; la selección de playlist en la columna izquierda cambia el detalle.

## 3. Filtros (reemplazar por el filter card de Downloads)
- Pills `All (46) · Local (18) · Smart (6) · Synced (22)`.
- Search `Search playlists...`.
- Select `Sort: Recently updated / Sort: Name / Sort: Track count`.
- Código: sólo search `Search playlists...` (`PlaylistView.vue` l.23-27); sin pills ni sort.

## 4. Estados
- Playlist seleccionada (fila resaltada), icono de sync por playlist: `cloud_done` (`Synced with Spotify`), `sync_problem` (`Sync error`, ámbar), playlist sin portada (`music_note`), smart (`auto_awesome`).
- Avisos de conflictos y duplicados. No hay vacíos, carga ni error. En galería: 1.9 Playlist Inspector, 1.10 Conflict Mode (`Editable · Preserves local edits`, `Keep local`), 1.11 Possible Duplicates (`82 of 84 tracks in common`, `Not a duplicate`, `Merge`), 1.12 Playlist Conflicts, 1.2 Add to playlist.

## 5. Modales / menús
- Ninguno abierto en la pantalla; `More` de cabecera y por fila sin menú dibujado.

## 6. Iconos
add, arrow_drop_down, auto_awesome, chevron_left, chevron_right, close, cloud_done, dashboard, dock_to_left, download, drag_indicator, expand_more, favorite, graphic_eq, library_music, lyrics, manage_accounts, more_horiz, more_vert, music_note, notifications, play_arrow, queue_music, rate_review, refresh, search, sell, settings, shuffle, skip_next, skip_previous, sync, sync_alt, sync_problem, terminal.

## 7. Datos
Tabla: `#` + `drag_indicator`, Title (título/artista), Album, Added (`12 Mar 2024`), Duration, Plays (`12 plays`), acciones `Remove` (`close`) y `More`.

**Falta en el diseño** (existe en código):
- Botón global `Playlist conflicts (N)` (`report`) en la columna izquierda.
- Grupos reales: `Favorites`, `My Playlists (n)`, `Imported from {service} (n)` (con `Synced` si `last_synced`), `Smart Playlists (n)` con `· Auto-updates`; play y `more_vert` por fila; arrastre de playlists.
- Menú de playlist: `Play`, `Open`, `Edit rules` (smart), `Rename`, `Delete`.
- Etiqueta de tipo sobre el nombre: `Smart Playlist` / `Imported from X` / `Playlist`; badges de servicios enlazados (`Synced with {service}`).
- Select `Conflict mode`: `Provider wins / Editable (review conflicts) / Local wins` (sólo remotas) + diálogo `Keep your local changes?`.
- `Edit rules` (smart), `Refresh from provider` (sólo remotas), `Delete playlist`.
- Panel `Push to provider`: toggle playlist On/Off, aviso read-only (`Provider wins is read-only…`), por fuente `servicio · cuenta`, estado, `last sync`, `waiting for the sync worker`, error, `Retry`, toggle por fuente.
- Avisos: `Your local values were preserved.`, `Nothing was merged.`, `Merged with N near-duplicate(s)`.
- Resultado de descarga: `M3U exported · x/y tracks verified → ruta`, `Missing (n)` con razones, `n skipped`.
- Estados: `Select a Playlist` (vacío sin selección + `Create Playlist`), `Loading tracks…`, `Could not load tracks` + `Try Again`, `This playlist is empty` (`Drag tracks here or click Add Tracks`), `Loading more tracks…`, error de carga + `Retry`.
- Modales: `Create Playlist` (Name, Description, `Make playlist public`), `Create/Edit Smart Playlist` (SmartPlaylistBuilder: AND/OR, campos Genre, Audio quality, Artist, Album, Title, Service, Release year, Duration, Play count, Date added, Last played, Has lyrics, Favorite, Downloaded), `Import Playlist` (Playlist URL; Spotify/Qobuz/Tidal/Deezer), `Download Playlist` (`Only the ones I already have` → .m3u, `Download missing tracks`), `Possible duplicates`, `Playlist conflicts` (`Keep local` / `Use provider`).
- Reorden de pistas por arrastre (sí existe) y quitar pista (`remove_circle`) sólo si la playlist es editable.

**Sobra en el diseño**:
- Columna `Plays`: `PlaylistTrack` no tiene conteo de reproducciones → quitar.
- `Added` con fecha: el código muestra un placeholder `Recently` (`PlaylistView.vue` l.1268); no hay fecha → quitar o pedir dato.
- `5h 42m · 612 MB` en cabecera: el código lee campos inexistentes (`duration`/`size` caen a `0m`/`0 MB`) → quitar o calcular.
- `Imported from Spotify (@user)`: no hay handle de cuenta en `Playlist` (hay `owner_name`, `account_id`) → usar `owner_name` o quitar.
- Pill `Push: Synced`: el estado real es el panel Push por fuente; resumir sólo si se deriva de `pushStatusLabel`.
- `Add Tracks` en la control bar: en código sólo aparece en el estado vacío y abre un prompt `Add Tracks by ID` (IDs separados por comas, `PlaylistView.vue` l.1912) → mantener sólo si se conecta ese prompt (o el picker de la galería 1.2).
- Icono `Sync error` por playlist: no hay estado de error por playlist en la lista.
- Pills `Local/Smart/Synced` y sort: sin datos de filtro/orden en el backend (se puede filtrar en cliente por `is_smart`/`source_service`).
- `Shuffle` existe (botón con icono); OK.

**Nombres distintos**:
- `Create Playlist` (split) → `New`; `Create Smart Playlist` → `Smart`.
- `Import Playlist` (icono `download`) → `Import URL` (icono `link`).
- `Download` → `Download Playlist`; `Refresh` → `Refresh from provider`.
- `Services` (grupo) → `Imported from {service}`.
- Conteo cabecera `46 Playlists` → `{n} playlists`.

## 8. Recomendación
- Mantener el layout 2 columnas y la cabecera del detalle; añadir selector `Conflict mode`, panel `Push to provider` y botón global de conflictos.
- Filtros al filter card de Downloads (search + pills tipo si se filtra en cliente; sin sort hasta tener backend).
- Quitar `Plays`, fecha `Added`, duración/tamaño ficticios. Añadir estados `Select a Playlist`, carga, error y vacío, y el menú de playlist real.

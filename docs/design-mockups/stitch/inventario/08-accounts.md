# 08 · Accounts — inventario (diseño vs código)

Diseño: `stripped/08-accounts.html`. Código: `ui/src/views/AccountsView.vue` (3.7k líneas), `composables/useAccountsStatus.ts`, `components/AccountSyncProfile.vue`, `SpotifyApiConfigCard.vue`, `TidalLoginPanel.vue`, `LocalLibrarySyncModal.vue`.

## 1. Estructura
- Header card: icono `manage_accounts` (relleno), eyebrow `SYNC & TRANSFER` + pill `3 / 6 Online`, título `Accounts` + badge de sub-vista (`Services`), subtítulo "Linked services, imports, local library paths & live account states". Acciones: `Spotify credentials` (secundario), `Add connection` (primario, `add`).
- Barra de control (card `rounded-xl`): tablist de 4 pills + botón `Sync all` (`sync`).
- Services: card "Connected accounts" con chips `10 accts`, `3 / 4 active`; grid 3 col (scroll máx. 460px con fade). Tile por servicio: monograma de color, nombre, pill de estado, badge de calidad (`Hi-Res FLAC`, `Max 24-bit`, `Metadata & ISRC`), 3 stats (TOTAL IMPORTED + "+124 new", PLAYLISTS, FAVORITES), "Last synced: …", fila de cuenta (`verified_user`, email, `ACTIVE`/`EXPIRED`, `Details`), pie de acciones (`Sync`, `Purchases` solo Qobuz, `Disconnect`, `Add account`).
- Barra "Selected: Tidal (user@example.com) · Playlists 19 · Favorites 410" con `Sync now` y `Disconnect` (rojo).
- Card "Available to connect": Deezer, Apple Music, SoundCloud.
- Import: "Import from URL" (input + `Import`) y "Import from file" (dropzone `upload_file`).
- Local Library Paths: `Add library path` (`create_new_folder`), filas con ruta, "12,480 tracks · Watching for changes", `Rescan`, `Remove`.
- Recent Account Activity: tabla Time / Service / Action / Status.

## 2. Sub-vistas
- Pills `Services (4)`, `Import`, `Local Library (2)`, `Activity` (transiciones dentro de la pantalla; el badge del título cambia). En código no hay pestañas: las cuatro secciones van apiladas en scroll (`AccountsView.vue` l.40–665).

## 3. Filtros
- La tablist usa ya el estilo pill del filtro estándar (activo `bg-primary text-on-primary`), pero es navegación de sub-vistas: no reemplazar por el componente de filtro, solo reutilizar su estilo de pills.
- Activity: chip estático `Last 24 hours` → sustituir por select de rango del filtro compartido (el código no filtra por tiempo; el log es de sesión, `activityLog` en `AccountsView.vue` ~l.3204).
- No hay búsqueda ni selects propios (el buscador y `Cozy/Compact` son del shell).

## 4. Estados
- Servicio: `Connected`, `Token expired` (ámbar, botón `Reconnect`), `Syncing 33%` (barra "Enriching release metadata… 412 / 1,240", botón `Syncing…`), `Not Connected` ("No account connected yet."), `Connecting…` ("Authorizing OAuth session…", botón deshabilitado `hourglass_top`), `Unavailable` ("Provider API temporarily offline.", `link_off`).
- Cuenta: `ACTIVE`, `EXPIRED`. Selección: tile Tidal resaltado + barra Selected.
- Actividad: `Completed`, `Action required`.
- Faltan en diseño: vacío de cero cuentas, vacío de rutas, vacío de actividad, carga.

## 5. Modales / overlays
- Referenciados pero NO dibujados: `acct-modal-add`, `acct-modal-disconnect`, `acct-modal-signin`.
- Código tiene (todos sin diseño): "Add New Service" (l.1117), "{Service} Settings" con pestañas `Import Preferences` / `Account` (l.678, 3263), "Add Local Library Path" (campo Folder Path, Include subfolders, Watch for changes, Skip files under 1 MB), `LocalLibrarySyncModal`, "Remove “…”?" con checkbox de borrar audio (l.1220), Account details (l.1262), "Spotify API Credentials" (`SpotifyApiConfigCard`), `TidalLoginPanel` (pegar URL tras login).

## 6. Iconos
add, album, check_circle, chevron_left, chevron_right, create_new_folder, dashboard, dock_to_left, download, favorite, fingerprint, graphic_eq, hourglass_top, info, library_music, link, link_off, lyrics, manage_accounts, music_note, notifications, play_arrow, queue_music, rate_review, refresh, search, sell, settings, skip_next, skip_previous, sync, sync_alt, terminal, upload_file, verified_user, warning

## 7. Datos
**Falta en el diseño**
- Estados de cuenta reales: `Archived`, `Disabled`, `Reauth`, `Session Expiring`, `Reconnect Required`, "Subscription expired", "No streaming on this plan — downloads may be 30-second previews", pausa/backoff con "Retry …" (`AccountsView.vue` l.2201–2215, 1330–1400).
- Acciones de cuenta: `Enable`, `Use this account`, `Disable`, `Archive`, `Remove`, renombrar cuenta, `Cancel` del login activo, sync por alcance (`Whole account / Favorites only / Playlists only / Albums only / Artists only`, l.2422), sync desde cero.
- SyncRun en vivo: "N seen of M · K imported", gaps, historial de 20 corridas, cobertura por colección; `AccountSyncProfile` (Mode, Collections, Interval (hours), "Sync now still works while paused").
- "Reported favorites" vs imported; aviso Apple Music "Sync Library" con enlace; aviso de login resuelto ("Existing account reconnected" / "New account added", `Open account`).
- Preferencias de import por servicio: Favorite tracks/albums/artists, Playlists, Purchases, History / Library tracks, Appearances.
- Ruta local: estado `Healthy` / `Needs Scan`, "Last scan: …"; botón "Import local library from a folder" (FLAC, MP3, M4A).
- Actividad: columna `Result`; ayuda de formatos M3U/CSV/TXT.

**Sobra en el diseño**
- MusicBrainz como cuenta (enriched/queued/ISRC match): no es un servicio de `useAccountsStatus.ts` (solo spotify, apple_music, qobuz, tidal, deezer, soundcloud); vive en Metadata/Settings.
- Estado `Unavailable` de proveedor, `Sync all`, contador `3 / 6 Online` y `10 accts`, "+124 new", badge de calidad por servicio, barra Selected, "Watching for changes" (es opción del diálogo, no se muestra en la fila).
- "Import from URL" que importa playlists y lista Apple Music: el código solo acepta URLs de pista de Spotify/Qobuz/Tidal/Deezer y las manda a la cola de descargas.

**Nombres distintos**
- `Accounts` vs "Import & Connections"; `Add connection` vs `Add Connection`; `Spotify credentials` vs `Spotify Credentials`; "Connected accounts" vs "Connected Services"; "Import Playlists & Tracks" vs "Import Tools"; "Local Library Paths" vs "Local Library"; `Add library path` vs `Add Library Path`; "Recent Account Activity" vs "Recent Activity"; `Token expired`/`EXPIRED` vs `Session Expiring`/`Reconnect Required`/`Reauth`; "Drop playlist file or browse" vs "Drag file here or click to browse".

## 8. Recomendación
- Mantener: header card, tiles 3 col, pills de sub-vista, fila compacta de cuenta + `Details`.
- Quitar: tile MusicBrainz, `Unavailable`, barra Selected (el código usa el modal Account details), "+N new" y badges de calidad salvo que se añadan datos.
- Añadir: modal Account details con sus estados/acciones, diálogos Add service / Add path / Remove, vacíos y carga, estados Archived/Disabled/no streaming/pausa, columna Result, chip de alcance de sync. Unificar nombres con el código o renombrar el código (decisión del usuario).

# States & Modals — catálogo de patrones compartidos

Fuente: `states-modals.html` (23 modales, 5 grupos de toasts, 6 popovers/menús, 6 estados de reproductor, 20 estados, 3 previews). Clases de Stitch → tokens de código: `bg-neutral`→`bg-shell`/`bg-base`, `bg-surface`→`bg-surface`, `surface-container`→`bg-elevated`, `text-text-primary`→`text-ink`, `text-text-secondary`→`text-ink-2`, `primary`→`accent`, `border-border`→`border-line`.

Reglas del diseño: modales z-60, 420–640px, foco atrapado, Esc o clic en fondo (salvo destructivo), foco vuelve al disparador · toasts z-50, 360px, abajo-derecha, máx. 3, info/success 4 s, persisten en error o con "Undo" · popovers z-40/50, 224–360px, a 8px con volteo, ↑↓ ↵ · ritmo `p-4 gap-4`.

## 1 Patrones (receta + copy)

**Modal de formulario** — tarjeta `rounded-xl bg-surface border p-4 shadow-xl space-y-4`; título `h3 text-sm font-semibold` + sub `text-xs text-ink-2 mt-0.5`; cierre `p-1 rounded-md` `close` 16px (`aria-label="Close modal"`); opciones `grid-cols-2 gap-2`, elegida `border-primary bg-primary/15`; pie `flex justify-end gap-2`. Ej. 1.1 "Download all favorites / 324 tracks · Estimated size 2.8 GB", "Audio quality": "FLAC Lossless · 24-bit · 2.8 GB" / "AAC 320 kbps · High · 640 MB", "Cancel" / "Start download". También: 1.2 Add to playlist (buscador `pl-8 py-1.5 rounded-lg text-xs`, filas checkbox `px-2.5 py-2 rounded-lg`, "New playlist", "Done"); 1.6 Batch download ("Change", "Organize by Artist / Album folders", "Queue batch"); 1.15 Manual track search ("Bind"); 1.16 "Save Preset"; 1.17 Add new service ("Connect"); 1.19 Sync profile (Favorites, Albums, Artists, Purchases); 1.5/1.9 inspectores ("Edit tags"); 1.18 código de dispositivo `font-mono text-[15px] tracking-widest` "K9W4-M2PQ", "Enter device code at link.tidal.com", "Waiting for authorization…"; 1.7 wizard "Step 2 / 3 · Connect music sources · 66%".

**Confirmación destructiva** — tile `w-9 h-9 rounded-lg bg-error/15 border-error/30 text-red-300` + icono 18px (`delete`); cuerpo `text-xs leading-relaxed`; "Cancel" + botón `bg-red-600 text-white hover:bg-red-500`. Copy: 1.3 "Remove 14 tracks from library? / Local files on disk will remain untouched, but cached downloads and playlist links will be removed." → "Remove tracks"; 1.20 "Remove Spotify account?" + checkbox "Also delete audio files this account downloaded" → "Remove"; 1.21 "Clear 4,812 log entries? / This permanently removes local diagnostic history. Export JSON first if you need a backup." → "Clear 4,812 entries"; 1.22 "Reset Database? / Delete all library data while keeping service accounts and preferences." → "Reset database".
**Confirmación no destructiva** — 1.8 "Keep running in the background? / Active downloads and library sync will continue in the system tray if you close this window." + "Don't ask again" → "Quit" / "Keep running"; 1.13 "Merge tracks? Keep Midnight Resonance (FLAC)" → "Merge tracks"; 1.10 "Editable · Preserves local edits" → "Keep local"; 1.11 "82 of 84 tracks in common" → "Not a duplicate" / "Merge".
**Drawer / panel** — no hay drawer lateral; 1.12 Playlist Conflicts es tarjeta de dos columnas (`p-2.5 rounded-lg bg-neutral`, "+ Looped" verde / "- Drawn" rojo) → "Keep Syncify's" / "Merge".

**Toasts** — base `rounded-lg bg-surface border px-3 py-2.5 flex items-center justify-between gap-2 text-xs`, icono 16px, cierre `close` 14px. Success `check_circle text-success` "Playlist synced (142 tracks)". Warning borde `amber-500/40`, acción de texto "Refresh" ("Spotify token expires in 2 days"). Error borde `error/40`, "Retry" ("Download failed · Network timeout"). Info + "Undo" (`px-2 py-0.5 rounded bg-primary/20`) con barra de tiempo `h-0.5 bg-primary` ("Track removed from playlist"); neutro `download` "Queued 12 tracks for offline download". Error largo: 2.4 `bg-error/15 border-error/40`, `p text-[11px] text-red-300 leading-snug` "EACCES: permission denied '/Volumes/LockedDrive/Syncify'" + "Copy error"; 2.5 `p-3 space-y-2.5` "AudioDeviceError: Failed to initialize exclusive WASAPI stream (0x8889000A)" + "Copy" (`h-7 px-2.5 rounded-lg bg-neutral border`) + "Details" (tonal error). 2.4 "Preferences synced" + "Undo".
- Duraciones: info/success 4 s; error y Undo persisten. Pausa al hover: **no documentada**.
- Copy solo en 2.3–2.5 (no en 2.1); se llama "Copy"/"Copy error", no "Copy full message". Ningún texto `select-text`; "Details" sin expansión dibujada.

**Banners persistentes** — `rounded-lg px-3 py-2 text-[11px] flex gap-2`, icono 15px. Provider `bg-error/10 border-error/30 text-red-200` "One or more tracks have no available streaming provider source." + "Copy"; offline `wifi_off text-amber-400` "You're offline. Local files still play."; `cloud_off text-error` "Streaming services can't be reached right now."; 4.8 "Offline mode · 312 local tracks"; parcial "Bulk download: 18/20 complete · 2 failed" → "Retry failed (2)".

**Popovers y menús** — popover `rounded-xl bg-surface border shadow-xl`, cabecera `px-3 py-2 border-b`, tabs `px-2 py-0.5 rounded` (activo `bg-primary`): "All" / "Unread (2)" / "Mark all read"; ítem `p-2 rounded-lg bg-neutral/70` + punto `w-2 h-2 bg-primary` ("Library scan complete · 42 new FLAC tracks indexed · 4m ago"). 3.1 search (grupos Tracks/Albums, "Show all 18 results ↵"); 3.3 "System & Playback Status". Menú `w-56 rounded-xl p-1.5 text-xs`, ítem `px-2.5 py-1.5 rounded-lg gap-2.5` icono 16px: Play next, Add to queue, Add to playlist, Inspect metadata, Remove from library. 3.4 calidad: FLAC Lossless ✓ / AAC 320 kbps / Opus 160 kbps (MB / track).
**Barra de selección** — `rounded-xl bg-surface border-primary/40 px-3.5 py-2.5 shadow-xl`, contador `w-5 h-5 rounded-full bg-primary` "12 selected", "Play" "Playlist" "Download", `close` "Clear selection".

**Vacíos** — `text-center space-y-2.5 max-w-[240px]`; tile `w-11 h-11 rounded-xl bg-surface border` + icono 22px; título `text-xs font-semibold`; texto `text-[11px]`; botón `px-3 py-1.5 rounded-lg text-[11px]`. 4.3 `library_music` "Your library is empty / Add a local music folder or connect a streaming account to start." → "Add folder"; 4.4 `search_off` "No tracks match your filters / Try clearing active quality or source filters." → "Clear filters"; 4.5 `album` "No tracks indexed for this album yet"; 4.10 `check_circle` "All caught up / No pending playlist conflicts or duplicate track reviews."; 4.16 `inbox` "No system logs recorded"; 4.17 "No entries match active filters"; P.2 "No lyrics available for this track" → "Search for lyrics now"; P.4 "Playback queue is idle" → "Open Library"; 4.7 `upload_file` "Drop to add to Library / Supports FLAC, WAV, MP3, AAC & M4A".

**Carga / skeleton** — fila `flex gap-3 p-2 rounded-lg bg-surface/50`: miniatura `w-9 h-9 rounded-md`, líneas `h-3 w-2/3` y `h-2.5 w-1/3`, duración `h-3 w-10`, todo `bg-surface animate-pulse`; grid `aspect-square rounded-lg` y avatares `w-10 h-10 rounded-full` ("Loading albums & artists…"). Textos: "Loading system logs...", "Loading quality preferences...", "Loading audio settings...", "Loading scheduler state…", "Signing in to Deezer…", "Buffering 24-bit / 96kHz FLAC stream...".

**Errores** — 4.6 como vacío con tile `bg-error/15 border-error/30 text-red-300` `error`: "Couldn't load your library / Database index is locked by another process." → "Retry" + "Diagnostics"; 4.18 tarjeta `border-error/30 p-4` "History Load Failed / SQLite WAL journal locked by background indexer. Retry in a few seconds."; 4.14 "Could not reach provider" (`truncate`) + "Retry"; 1.14 "HTTP 404 Not Found / CDN segment /tracks/294810/stream returned 404 after 3 retries." → "Retry" / "Remove". **Ninguno tiene Copy, texto seleccionable ni Details** (4.14 corta con `truncate`): incumple "Copyable errors" de Tinta.

**Progreso** — `h-1.5 rounded-full bg-neutral` + relleno `bg-primary`, etiqueta y % `text-secondary`: "Syncing Spotify library… 72%", "Scanning folders… 64%"; pausa con punto `bg-amber-400` "Paused · resumes 14:32 · API limit"; hecho "Transfer Complete · 1,245 / 1,248 tracks written to Qobuz" → "View Report"; "API Burst Limit", "OAuth Scopes Verified", "Composition Saved".

**Badges** — `text-[10px] font-medium px-1.5 py-0.5 rounded border`: neutro `bg-surface text-ink-2`; error `bg-error/15 text-red-300 border-error/30`; éxito `bg-success/15 text-emerald-300`; primario `bg-primary/20 border-primary/30`. Servicio `.badge-qobuz/tidal/spotify/deezer` (fondo 14 %, borde 35 %).

**Botones** — primario `px-3.5 py-1.5 rounded-lg text-xs font-medium bg-primary text-on-primary`; secundario `px-3 py-1.5 rounded-lg bg-neutral border hover:bg-surface-container`; destructivo `bg-red-600 text-white`; tonal error `bg-error/15 border-error/30 text-red-300`; texto `text-[11px] text-secondary hover:underline`; icono `p-1 rounded-md`; compacto `h-7 px-2.5 text-[11px]`; todos `focus-visible:ring-2`.

## 2 Mapa a código
| Patrón | Código hoy | Acción |
|---|---|---|
| Modal | 13 carcasas propias + diálogos en vistas | **Crear `BaseModal.vue`** |
| Confirmación | `useDialog` (`composables/useToast.ts`) en `ToastNotifications.vue` (info/warning/danger, prompt); confirmaciones propias en `LibraryDuplicatesView.vue:617/664/702`, `IdentityReviewsView.vue:413`, `LibraryCatalogDedup.vue:203` | Convertir en **`ConfirmDialog.vue`** (tile, checkbox opcional, destructivo sólido) |
| Toast | `ToastNotifications.vue` + `useToast.ts` | Rehacer estilo y reglas |
| Banner | `StatusBar.vue` detecta `networkOffline` (l.617), sin banner | **Crear `ShellBanner.vue`** |
| Vacío | `DownloadsEmptyState.vue` (icono 72px, `text-xl`), `__prototype__/ProtoEmpty.vue` (filtered/empty) | **Crear `EmptyState.vue`** desde ProtoEmpty |
| Skeleton | `animate-pulse` suelto en 7 archivos | **Crear `SkeletonRows`/`SkeletonGrid`** |
| Error inline | ad hoc (`font-mono break-all` en modales de repair) | **Crear `ErrorMessage.vue`** (Copy + Details) |
| Copiar | `navigator.clipboard` repetido (`DownloadsView.vue:1299`, `LogsView.vue:300`, `SettingsBackup.vue:474`, `TidalLoginPanel.vue:136`) | **Crear `CopyButton.vue`/`useCopy`** |
| Progreso | barra global `App.vue:26-58`, toast progress | Crear `ProgressBar.vue` |
| Badge | `StatusPill.vue` (clases grises antiguas), `LyricsTypeBadge.vue`, `utils/serviceBadges.ts` | Crear `Badge.vue`; migrar StatusPill a tokens |
| Botones | `utils/uiClasses.ts` (`px-5 py-2.5 rounded-xl text-sm shadow-lg`), `ProtoButton.vue` | Ajustar `uiClasses.ts` a la receta |
| Popover/menú | `AppHeader.vue` (`w-96`), `StatusBar.vue` (`w-72`), `AccountsSummary.vue`, menús en Playlist/Metadata/Lyrics | Crear `PopoverPanel` + `MenuList` (296px) |
| Selección | propia en Library, Metadata, Lyrics | Crear `SelectionBar.vue` |

### Modales actuales → carcasa
- `BaseModal xl` (revisión, max-w-4xl): `DisambiguationRepairReviewModal.vue`, `RepairHistoryModal.vue`, `TidalRepairReviewModal.vue`, `UuidRenameRevertModal.vue`, `MusicBrainzMatchModal.vue`.
- `BaseModal md/lg`: `DownloadFavoritesModal.vue`, `LocalLibrarySyncModal.vue`, `MetadataEditModal.vue`, `ServiceConnectionModal.vue`, `UserReportsModal.vue`, `PlaylistConflictReviewsDialog.vue`, `PlaylistDuplicatesDialog.vue`.
- `ConfirmDialog`: `PlaylistConflictModeDialog.vue`, `useDialog`, confirmaciones de vistas citadas.
- En vistas: `AccountsView.vue` (details l.1272, settings l.668, "Add New Service" l.1111, "Add Local Library Path" l.1149), `DownloadsView.vue` ("Download Settings" l.317), `LibraryView.vue` ("Known track origins" l.1571, "Track detail" l.1594), `LyricsView.vue` ("Search for Lyrics" l.587, karaoke, cover sweep), `MetadataView.vue` ("Choose Album Art" l.965, "Metadata Quality Report" l.1004, "Compare Sources" l.1125), `MigrationView.vue` (details l.1045, manual match l.1184, "Save as Preset" l.1279), `PlaylistView.vue` ("Create Playlist" l.734, smart l.779, "Import Playlist" l.829).
- Pantalla completa (solo foco atrapado compartido): `CommandPalette.vue`, `KeyboardShortcuts.vue`, `OnboardingWizard.vue`, `SearchView.vue`, `player/FullscreenPlayer.vue`.
z-index hoy dispares (50, 60, 200, 210, 300): unificar con la pila del diseño.

## 3 Reglas de producto
- Error persistente: diseño sí · código **no** (`useToast.ts` `error: 8000`; `completeProgress` de fallo 8 s).
- "Copy full message": diseño parcial · código **no**.
- Texto seleccionable/expandible: diseño **no** · código solo el título (`ToastNotifications.vue`; la descripción no tiene `select-text`), y un clic en el cuerpo cierra el toast (`handleToastClick`).
- Pausa al hover: código **sí** (mouseenter/leave; falta foco) · diseño no lo dice.
- Forma: diseño 360px abajo-derecha, máx. 3, plano · código `w-80` `top-4 right-4 z-[100]`, máx. 5, degradados.

## Marco (shell)
La galería no tiene marco; receta de `13-global-overlays.html`.
| Pieza | 13 (Stitch) | Código | Tinta / `tokens.css` |
|---|---|---|---|
| Header | `h-12` (48px) `px-4`; marca `w-6`; flechas `w-6` icono 16; migas 12px; densidad `p-0.5 text-[11px]`; búsqueda `w-64 h-7` + "⌘F"; campana `w-7` con punto; avatar | `AppHeader.vue` `h-16 px-4 md:px-6`, marca `w-7`, flechas `w-8` icono 20, migas 13px, búsqueda `h-9 md:w-64…xl:w-96`, badge numérico; sin densidad ni avatar | 64px, búsqueda 256px |
| Progreso | `h-1`, degradado `#8069bf→#cdc0e8` | `App.vue` `h-1`, `bg-accent` | 4px |
| Sidebar | `w-52` (208px) `p-2.5`; ítems `px-2.5 py-1.5 text-[12px]` icono 16; activo `bg-accent/60 border-primary/50`; contador Reviews "8"; `dock_to_left` | `AppSidebar.vue` `w-64`/`w-[72px]`, `top-[68px]`, ítems `px-3 py-2 text-[13px]` icono 20, activo `bg-accent-soft ring-line-strong`; sin contador | 256/72px, ítems 8×12px, icono nav 18px |
| Dock | `rounded-xl p-2.5`, línea de letra, portada `w-9`, botones `w-7` (play `bg-primary`), tiempo mono | `SidebarPlayerDock.vue`: botones `w-8`, play `rounded-full bg-accent-soft`, anillo de progreso; sin letra | — |
| Status bar | `h-11` (44px); pills `h-7 rounded-full bg-surface border text-[11px]`: "4 active", "3 / 6 Providers", calidad, Logs, Settings, "42.8 / 100 GB" | `StatusBar.vue` `min-h-12 h-auto`, pills `h-8 border-transparent`, reproductor central, sin pill de calidad, popovers `w-72` | 48px, popover 296px |

Conclusión: el código ya sigue Tinta (64/4/256/72/48, Master Skeleton). No adoptar 48/208/44 ni textos 11–12px de esta pantalla. Sí aprovechar: contador en Reviews, pill de calidad (si hay datos), popovers a `--popover-w`, icono nav 18px (hoy 20px) y pills con `bg-surface border` visibles en reposo.

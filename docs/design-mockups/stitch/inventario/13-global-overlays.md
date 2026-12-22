# 13 · Global Overlays — inventario

Fuente: `13-global-overlays.html` (Stitch). Código: `ui/src/components/ToastNotifications.vue`, `composables/useToast.ts`, `OnboardingWizard.vue`, `CommandPalette.vue`, `KeyboardShortcuts.vue`, `SplashScreen.vue`, `components/shell/AppHeader.vue`, `components/StatusBar.vue`, `App.vue`, `api/notifications.ts`.

## 1 Estructura
- Marco completo (header, barra de progreso, sidebar con dock, status bar; recetas en `states-modals.md › Marco`).
- Page header "Global Overlays" + 4 KPI (Total Tracks 30,084 · Albums 2,412 · Artists 1,180 · Playlists 46) + botones "Reset Layout" / "Sync Library" (relleno de galería, no son parte del producto).
- Galería de 12 marcos: 01 Predictive search (⌘F) · 02 Notifications popover · 03 Status bar popovers (296px: Processes, Network, Playback, Storage) · 04 Global progress bar states · 05 Toasts (360px) · 06 Onboarding wizard (560px) · 07 Keyboard shortcuts sheet · 08 Splash · 09 Shell banners & dialogs · 10 Dropdowns & split menus · 11 Sticky headers & batch bars · 12 Context menus (224px).
- Pie: pila de z-index (z-10 sticky tabla · z-20 dropdowns · z-40 top bar y popovers · z-50 context y toasts · z-60 modales). Cierre: Esc o clic fuera, el foco vuelve al disparador.

## 2 Estados (copy)
- Search: "Predictive Results · 4 matches" (filas Track / Album / View / Settings con chip de tipo), "Searching…", "No matching tracks", "Unavailable" + "Retry", pie "↵ Select · ↑↓ Navigate · ESC Close", "Show all in Library".
- Notifications: grupos "Today"/"Yesterday"; "Library sync complete · 1,240 tracks · 2m"; "8 tracks need review" + enlace "Review"; "Qobuz batch · FLAC 24-bit · 1d"; vacío "No notifications" (`notifications_off`).
- Progress bar: Syncing 64% · Downloading 42% · Paused (atenuada) · Error "Failed" · Complete 100% · Partial 99% "Synced 1,240 of 1,248 · 8 need review".
- Splash: "Loading library · 40%"; error "Start-up failed" + "Retry" / "Open logs".
- Banners: "You're offline. Local files still play." (`wifi_off`), "Your services can't be reached." (`cloud_off`), drop "Drop to add to Library".

## 3 Modales / popovers / toasts
- **Toasts** (`rounded-xl bg-surface border px-3.5 py-2.5`, icono 18px, título 12px semibold + línea 11px, ambos `truncate`, cierre `close` 15px): success "Playlist synced / Late Night Ambient"; warning "Spotify token expires soon / Re-authenticate in Accounts"; error "Download failed · 2 tracks / Check network connection"; info "Track removed from playlist / Library scan started" + "Undo" y barra de tiempo `h-1 bg-primary`. El error NO tiene Copy, ni texto seleccionable/expandible.
- **Notifications popover**: tabs "All"/"Unread", "Mark read", `close`; pie "Clear all" / "Open Reviews".
- **Status bar popovers**: Processes ("Syncing Qobuz 64% · 792 / 1,240 · ETA 1m 12s", "Pause all"); Network ("48.2 MB/s", Qobuz Online, Deezer "Offline", "Manage Providers"); Playback (Source Qobuz · Format FLAC 24/96 · Output WASAPI Excl. · Gapless On); Storage (Used 42.8 GB · Free 57.2 GB · ruta).
- **Onboarding wizard**: "Step 2 of 5", puntos de paso; "Connect your services / Link streaming accounts to sync your library."; filas Qobuz "Connected", Tidal "Connecting…", Spotify "Failed · Retry"; campo carpeta + "Browse"; segmentado "Lossless / Hi-Res / High"; "Skip for now" · "Back" · "Continue".
- **Keyboard shortcuts sheet**: ⌘F Predictive Search · Space Play/Pause · ⌘S Sync Library · Ctrl+B Toggle Sidebar · ? Shortcuts Help.
- **Exit dialog**: "Keep running in the background?" + checkbox "Don't ask again" + "Quit" / "Keep running".
- **Split / dropdown**: "Create Playlist" + `arrow_drop_down` (New Local · Smart Rule · Import M3U); "Sort: Score"; Download Quality (FLAC 24/96 ✓ · FLAC 16/44.1 · MP3 320 kbps).
- **Context menus**: Track Row (Play Next ↵ · Add to Playlist › · Inspect Metadata · Re-download FLAC · Remove); Playlist/Logs (Sync Now · Export M3U / CSV · Copy Trace ID · Filter by Source · Clear Entry).
- **Batch bar**: contador "3", "Playlist", "Download".

## 4 Iconos (52)
add, album, arrow_drop_down, auto_awesome, check, check_circle, chevron_left, chevron_right, close, cloud_done, cloud_off, content_copy, dashboard, delete, delete_sweep, dock_to_left, download, download_done, downloading, error, expand_more, favorite, filter_list, graphic_eq, hard_drive, info, ios_share, label, layers, library_music, lyrics, manage_accounts, music_note, notifications, notifications_off, pause, playlist_add, playlist_play, progress_activity, queue_music, rate_review, search, sell, settings, skip_next, skip_previous, swap_horiz, sync, terminal, upload_file, warning, wifi_off.
(Tinta pide `left_panel_close` para plegar el sidebar; el diseño usa `dock_to_left`.)

## 5 Datos vs código
### (a) Falta en el diseño
- **Command palette** (`CommandPalette.vue`, Ctrl+K): prefijos `/` acciones, `>` ajustes, `@` artistas, `#` géneros; "Recent Searches" (5, localStorage); vacíos "No results found" / "Search for tracks, actions, or settings"; acciones "Go to …" con Ctrl+1…8. El diseño solo tiene el popover ⌘F.
- **Search ⌘F** en código abre un modal (`SearchView`, `App.vue:353`), no un popover anclado.
- **Toast progress** (`type: 'progress'`, % y tiempo restante), **toasts agrupados** ("N events merged · history keeps each one", `batchKey`), acciones múltiples por toast (`ToastAction[]`, primary/secundaria).
- **Diálogos internos** alert / confirm / prompt (`useDialog`, variantes info / warning / danger) en `ToastNotifications.vue`.
- Onboarding real (6 pantallas): Welcome · Download Location · Connect (6 servicios, incl. Apple Music y SoundCloud) · Audio quality · Import (Favorites, Playlists, Saved Albums, Followed Artists; sin servicio: carpeta o URL) · "You're all set!" con tour de 5 pasos y errores de guardado.
- Splash: "Your Unified Music Library", "Retry Initialization", estado, versión.
- Status bar: reproductor central (transporte, mute, Fullscreen), "More"; popovers Background Processes, Network Status (Download Speed, Services), Storage Details (Library Size, Available Space, Breakdown).
- Shortcuts reales: Ctrl+1…8 (Library … Settings), Ctrl+K, Ctrl+, , Ctrl+/ y Ctrl+H, Esc, Ctrl+R (`KeyboardShortcuts.vue:156-215`).
### (b) Sobra en el diseño
- Popover **Playback** (Output WASAPI Excl., Gapless) sin datos en StatusBar; no hay comando de dispositivo de salida.
- **Density toggle** Cozy/Compact (no hay en `AppHeader.vue`; Tinta lo pide, pendiente).
- Atajos ⌘S Sync Library, Ctrl+B Toggle Sidebar, Space global (Space solo existe en Library, `LibraryView.vue:4295`).
- **Exit dialog** "Keep running…": no existe; solo el ajuste `close_to_tray` (`SettingsGeneral.vue:19`).
- **Drop target** "Drop to add to Library": no hay drag & drop de archivos.
- Global progress "Paused/Error/Partial": `App.vue:26-58` solo pinta indeterminado o % (`useGlobalProgressBar`).
- "Pause all", "Manage Providers", "Copy Trace ID", "Re-download FLAC", "Open Reviews": sin verificar, revisar uno a uno.
- Línea de letra en el dock del sidebar: `SidebarPlayerDock.vue` no la tiene. KPI y "Reset Layout": relleno de galería.
### (c) Nombres distintos
- "Mark read" / "Clear all" (diseño) vs "Mark all as read" / "Clear All" (`AppHeader.vue:194-197`).
- Placeholder "Search tracks, artists..." vs "Search tracks, artists, albums…" (código) vs Tinta "Search tracks, artists, or jump to...".
- "Skip for now" vs "Skip Setup" / "Skip for Now"; "Step 2 of 5" vs "Step N of 4".
- Calidad "Lossless / Hi-Res / High" vs "Maximum / High / Good Quality".
- Toast warning "Spotify token expires soon" vs ejemplo de `states-modals` "…in 2 days" + "Refresh".

## 6 Recomendación
1. **Toasts primero** (regla de producto): fondo plano `bg-surface` con borde de color en vez del degradado (`ToastNotifications.vue` estilos `.toast-*`); 360px abajo a la derecha, máx. 3; error persistente (`useToast.ts` `defaultDurations.error: 8000` → 0 y `completeProgress` de fallo también 0); botón "Copy" (`content_copy`, tooltip "Copy error", "Copied" 2 s); descripción `select-text` (hoy solo el título lo es) y "Details" para expandir en lugar de `truncate`; quitar el cierre al hacer clic en el cuerpo (`handleToastClick`), que impide seleccionar; pausa también con foco (hoy solo hover).
2. Fusionar diseño de search: popover ⌘F anclado al campo del header con tipos Track/Album/View/Settings; mantener Command palette Ctrl+K como está (añadirla al diseño o documentarla).
3. Onboarding: adoptar la tarjeta 560px y el segmentado, pero con los 6 pasos y textos reales.
4. No implementar Playback popover, exit dialog, drop target ni ⌘S/Ctrl+B hasta que exista backend; marcar en el diseño.
5. Shell: ignorar las medidas 48/208/44 de esta pantalla; manda Tinta (64/256/48, ver `states-modals.md`).

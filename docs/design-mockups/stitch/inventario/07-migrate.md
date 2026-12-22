# 07 · Migrate — inventario

Diseño: `07-migrate.html`. Código: ruta `/migration` → `ui/src/views/MigrationView.vue` (2.782 líneas), `components/MigrationPreviewPanel.vue`, `MigrationReviewPanel.vue`, `MigrationTransferPanel.vue`, `MigrationPreviewIndicator.vue`, `composables/useMigration.ts`, `api/migration.ts`, `api/types/migration.ts`.

## 1. Estructura
- Page header card: icono `swap_horiz` filled (la sidebar del diseño usa `sync_alt`; el código usa `swap_horiz` en `components/shell/navigation.ts`); eyebrow `SYNC & TRANSFER`; título `Migrate`; subtítulo "Configure multi-source routes, live ISRC matching, and discrepancy resolution"; acciones `Save preset` (secundaria) y `Run Live Transfer` (primaria, play_arrow).
- Barra de pestañas de flujo + resumen "Route: Spotify + Tidal → Qobuz".
- Un panel por pestaña (solo se ve el seleccionado):
  1. Stage 1 · Multi-Source Selection & Route: cabecera con "2 Services · 3 Accounts", Select all connected, Clear selection, "Preset: Weekly Discover Sync"; barra interna (píldoras de servicio, "6 accounts", badge Ready, Quick toggle Tracks/Playlists/Favorites); grid 8/4: tarjetas de servicio 2×2 (checkbox maestro, logo, "N accounts connected", Source/Available, filas de cuenta con checkbox, conteos y badge de plan, STAGED ITEMS, checkboxes Tracks/Playlists/Favorites) | Selected Manifest (items, Tracks/Playlists/Favorites, "Deduplicate ISRC across combined sources") + Destination Target (opciones Qobuz/Tidal con email, Target/Ready, "Preflight passed").
  2. Stage 2 · Active Transfer Progress: badge "Live Signal", "67% Complete", "Jump to Review (3) →"; patchbay con cables SVG: Source Node (Spotify, 1,248 queued) → Matcher Node "ISRC & Metadata Matcher" (Matching, Live Matching Progress 842/1,248, Avg. Confidence 98%, Matched 839, Doubtful 3, Skipped 0, Review Doubtful (3), Pause) → Destination (Qobuz, Writing Hi-Res).
  3. Stage 3 · Review & Confidence Resolution: segmentado de umbral; tarjetas por pista con % confidence, "Suggested on Qobuz: …", motivo (Duration Δ +0:04, ISRC mismatch, Album unverified), Use suggestion / Search manually / Skip; pie "3 discrepancies remaining" + Finalize Migration.
  4. Saved Route Presets & Transfer History: "+ New Preset"; filas de preset con última ejecución y Run again / Load route.
- Status bar: "Spotify → Qobuz · 98% avg confidence", "842 / 1,248 tracks", v2.4.0.

## 2. Sub-vistas/pestañas
- 1 · Setup & Route · 2 · Live Transfer · 3 · Review & Resolve (3) · Presets & History.

## 3. Filtros (reemplazar por el Estándar de filtros de 06-downloads)
- Pestañas de flujo: píldoras sin contenedor (`flex flex-wrap items-center gap-1.5`), con icono 14px (tune, cable, rule, history). → grupo de píldoras estándar (con contenedor `rounded-full bg-neutral border p-1`). Son pasos, no filtros: valorar que el estándar sirva solo como tabs.
- Píldoras de servicio "All Services (4)" / "Selected Only" con dot. → píldoras estándar o select.
- Quick toggle Tracks/Playlists/Favorites (botones). → píldoras estándar (multi).
- Umbral Strict ≥95% / Balanced ≥85% / Permissive ≥70% (`thresh-btn px-2.5 py-0.5 rounded-full bg-accent border-primary/50`). → píldoras estándar.
- Sin búsqueda ni select en la barra.

## 4. Estados
- Dibujados: servicio seleccionado vs disponible; cuenta marcada/desmarcada; "Ready", "Preflight passed"; transferencia en vivo; tarjetas de review con 3 niveles de confianza.
- No dibujados: sin servicios conectados, carga/error de preview, preflight bloqueado, transferencia completa, fallo de arranque, historial vacío, presets vacíos.

## 5. Modales/menús/toasts
- Ninguno dibujado (el script referencia `mig-modal-preset` y `mig-state-preflight`, que no existen).

## 6. Iconos
Shell (común a todas): graphic_eq, chevron_left, chevron_right, search, notifications, dock_to_left, dashboard, library_music, queue_music, favorite, rate_review, download, sync_alt, manage_accounts, sell, lyrics, skip_previous, play_arrow, skip_next.
Página: play_arrow, swap_horiz, tune, cable, rule, history, memory, check_circle.

## 7. Datos
**Falta en el diseño** (existe en código):
- Dos modos (`MigrationView.vue` l.~150): "Service → Service" (pasos Source, Destination, Review, Migrate) y "Transfer Wizard" (Source, Content, Destination, Preview, Transfer), con stepper numerado.
- Contenido real: Favorites & Tracks, Playlists, Favorite Albums, Followed Artists; deshabilitado si ningún destino lo declara ("Not available on any migration destination"); chips de capacidad por destino.
- Un servicio origen + selector de cuenta (`svc-source-account`); varios destinos con selector de cuenta por destino ("a separate migration runs for each").
- Preview real: Total Items / Matched / Without Match, previews de playlists, pills All / Matched / Needs Review / Not Found, "Skip all tracks with no match found"; Paged preview con paginación, cancelar, conteos por colección y destino; "Migration blocked by preflight" + motivos.
- Revisión (`MigrationReviewPanel.vue`): "Review doubtful matches", "Only items without a match or below the 80% threshold enter review." (umbral fijo `match_threshold: 0.80`, `api/migration.ts`), % o "No match", Accepted/Skipped, Use suggestion, Search manually (input "Search {service} for this track..."), Skip, Clear, scan more.
- Transferencia (`MigrationTransferPanel.vue`): "Ready to transfer"/Start Transfer con motivo de deshabilitado, "Transferring...", "Please keep this window open until complete", Activity Log, Transferred/Failed/Skipped, Cancel Transfer, "Transfer complete!", ver fallidos; banner "Active Migration in Progress" (%, ETA, velocidad, View Transfer); "Batch writes are disabled…" + confirmación de seguridad.
- Cabecera: Recent migrations (dropdown), Saved presets, Database check (resultado de esquema, tablas faltantes, credenciales legacy).
- Migration History (tabla Date, Migration, Content, Status, Success Rate, Actions: Details, Re-run, "Load More (N remaining)") y modal de detalle (Total/Successful/Failed/Skipped, pistas fallidas y omitidas, journal "Created on the destination", "Undo created (N)" con resultado).
- Modal Manual Match ("Find a match for “X”"), modal "Save as Preset" (Preset Name), "How migration works".

**Sobra en el diseño**: varios orígenes y varias cuentas a la vez, "Select all connected", conteos por cuenta (tracks/playlists/favs) y badges de plan (Personal, HiFi Plus, ALAC), STAGED ITEMS, Deduplicate ISRC, umbral seleccionable, Avg. Confidence, "Writing Hi-Res", patchbay/Live Signal, Pause de la migración (solo hay Cancel), Finalize Migration, motivos "ISRC mismatch / Album unverified" (no existen como campo), Apple Music como servicio conectado.

**Nombres distintos**: Run Live Transfer ↔ Start Transfer; Save preset ↔ Save as Preset; Presets & History ↔ Saved Migration Presets + Migration History; Review Doubtful ↔ Review doubtful matches; Destination Target ↔ Transfer to...; Favorites ↔ Favorites & Tracks; Load route / Run again ↔ Apply Preset / Re-run (Re-run reintenta los fallidos del job).

## 8. Recomendación
- Mantener header card, pestañas como pasos y la tarjeta de revisión (encaja con `MigrationReviewPanel`).
- Rehacer Setup como origen único + cuenta, contenido (4 tipos con capacidad), destinos múltiples con cuenta; añadir preview real, preflight, historial con detalle/undo, modales Manual Match y Save as Preset, banner en curso.
- Cortar multi-origen, umbral, patchbay, Pause y Finalize, o etiquetarlos como funciones nuevas. Pestañas con el contenedor del Estándar de filtros.

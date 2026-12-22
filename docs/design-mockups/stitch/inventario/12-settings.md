# 12 · Settings — inventario (diseño vs código)

Diseño: `stripped/12-settings.html`. Código: `ui/src/views/SettingsView.vue` + `views/settings/Settings*.vue` + `components/settings/*`; datos en `composables/use*Settings.ts`, `useTheme.ts`, `api/composition.ts`, `api/lyricsCredentials.ts`.

## 1. Estructura
- Header card: icono `settings`, eyebrow `WORKSPACE` + pill `12 Categories`, título `Settings`, subtítulo "Preferences save automatically across all services and local storage", acción `Reset to defaults`.
- Barra: búsqueda "Filter settings or categories...", pills de grupo, enlace `States Gallery` (`bolt`, apunta a `#states-gallery`, que no existe en el HTML).
- Layout: columna izquierda "Categories" (1–12, nombre + descripción, anclas) + grid 2 col (`xl`) con las 12 cards de categoría visibles a la vez.
- Código: sidebar propio con título `Settings`, 11 categorías, `Reset to Defaults` e indicador de guardado; panel derecho muestra **una** categoría a la vez con su título y descripción (`SettingsView.vue` l.1–75). Sin header card.

## 2. Sub-vistas
- Ninguna en diseño (todo en una página con anclas). El código usa la categoría activa como sub-vista (`?tab=` en la ruta). La navegación de categorías no es filtro.

## 3. Filtros (→ componente compartido)
- Búsqueda "Filter settings or categories..." (filtra por `data-search`).
- Pills: `All Categories`, `Core & UI`, `Media & Audio`, `Sync & System`.
- Ninguno existe en código. Si se mantiene la página de una categoría a la vez, la búsqueda tiene sentido; los grupos solo si se adopta el grid.

## 4. Estados
- Diseño: casi ninguno. Solo cuenta "Reconnect required", "Active", "Flat response: no band is filtering the audio.", "Next turn 04:00 · retry 1", badges de card (`Core`, `A11y`, `3 Connected`, `Hi-Res`, `MusicBrainz`, `LRCLIB`, `-14 LUFS`, `Templates`, `Auto 04:00`, `Integrity`, `Diagnostics`).
- Código, sin diseño: "Loading settings..." (global), "Saving…" / "Changes saved" / "Could not save: …" (`SettingsView.vue` l.33–37), cargas por sección ("Loading services...", "Loading quality preferences...", "Loading scoring settings...", "Loading lyrics providers...", "Loading audio settings...", "Loading sync settings…"), validación de ruta (✓/⚠ + mensaje, `PathSelector.vue`), errores inline (sidecar, delay, scheduler), "No providers configured in the database.", resultados de diagnóstico (ok/error + ms), progreso de enriquecimiento (Phase, %, modificadas), informe DryRun/Applied.

## 5. Modales / diálogos
- Diseño: ninguno.
- Código: confirmaciones "Reset to Defaults", "Reset Database" (`Resetting…`), "Vacuum Database", "Reset Defaults" (Advanced), "Restore the library from this backup?" (`Yes, Restore Now`), autorización explícita para DeleteRecord; `UserReportsModal` (Report a bug / Send feedback); modales de reparación desde Metadata (Repair History, Review Repair Plan, Review Renames).

## 6. Iconos
bolt, chevron_left, chevron_right, dashboard, dock_to_left, download, drag_indicator, favorite, graphic_eq, library_music, lyrics, manage_accounts, notifications, pause, queue_music, rate_review, search, sell, settings, skip_next, skip_previous, sync_alt, terminal
(El código usa además por categoría: tune, palette, hub, high_quality, tag, folder_open, sync, backup; y description, wifi, bug_report, chat en Advanced.)

## 7. Datos — por categoría
**Categorías**: diseño 12 = General, Appearance, **Accessibility**, Services & Priorities, Audio Quality, Metadata & Tags, Lyrics, Audio Processing, Folder Structure, Sync & Scheduling, Backup & Restore, Advanced. Código 11 (sin Accessibility; Composition dentro de Appearance; Duplicates oculta, `SettingsView.vue` l.166).

### Falta en el diseño
- **General**: `Browse...` + "Reset to Default Path" y validación de ruta; descripción larga de Start on boot.
- **Appearance**: tarjetas con descripción y mini paleta, `Use this theme`/`Active theme`; los 6 temas de servicio (Spotify, Apple Music, Tidal, Qobuz, Deezer, SoundCloud; diseño solo Tidal/Qobuz/Deezer); Composition = `Compatible` / `Automatic` / `Accelerated` con resumen (`api/composition.ts`).
- **Services**: lista de cuentas de **cada** servicio; "Preferred download account"; tarjetas de servicio disponible con toggle de auto-import ("Import this service's favorite tracks as soon as you connect an account"); texto de Download Priority.
- **Audio Quality**: "Per-service quality presets" (`Max Quality Target`: Inherit the global ceiling / Hi-Res Lossless / Lossless CD Quality / High Quality), "Service & Quality Fallback Policy" (Try the next available service or a lower quality / Skip the track) (`QualityPresetSection.vue`, `FallbackPolicySection.vue`); caps para todos los servicios conectados.
- **Metadata**: bloque "Library enrichment" (modos `Only Incomplete` / `Revalidate All` / `Current Selection`, Eligible Tracks, Complete (Skipped), Precedence Protected, Available Sources, `Start Incremental Enrichment`, `Cancel Job`, Phase/progreso); simulación de score ("Sample track simulation…", Resulting score); "Tidal Metadata & Path Repair" (`Repair History`, `Review Repair Plan`); "Track Version Disambiguation Repair"; "Files Renamed With a MusicBrainz ID" (`Review Renames`, `Find Renamed Files`); `Analyze Library BPM`/`Cancel`; toggle "Analyze BPM & tempo during download".
- **Lyrics**: opciones reales — Minimum sync level `Any (including unsynced)` / Line / Word / Syllable; Preferred language `Original language (any)` / English / `Match track language` / `Multi-language`; Storage `LRC file + embedded in tags` / `Embedded in tags only` / `Database only`; Retry frequency `Never` / `Hourly` / `Daily` / `Weekly` (`useLyricsSettings.ts` l.190–216); reordenar fuentes; credenciales con nombre de fuente (`Spotify (color lyrics)`, `Musixmatch`, `api/lyricsCredentials.ts`).
- **Processing**: textos de ayuda de ReplayGain y Playback gain; Target loudness editable.
- **Folder Structure**: "Download sidecars" (Lyrics (.lrc), Cover artwork sidecar, Animated cover sidecar, Booklet, Artist sidecars; Skip the .lrc/cover when embedded; `SettingsDownloads.vue` l.203–221); 13 presets (Audiophile, MusicBrainz-friendly, Label-centric, Alphabetized, Quality-Sorted, Source-Based, Genre-Based, Compilation-Safe, Classical Music, Multi-Disc, Plex/Jellyfin Compatible, Minimalist, Archival); variables por grupo (Track Metadata, Audio Quality, Identifiers, Source).
- **Sync**: 6 servicios en Per-Service (diseño no nombra servicio); "Download concurrency" 1–10 con botones; "Scheduler status" y errores; cuenta/servicio/ID por fila.
- **Backup**: sección "Import Library Backup" (`Restore Backup`) separada de Export; `Mode` `DryRun (Audit)` / `Apply (Execute)`; "Staging Policy"; autorización DeleteRecord; botón `Audit Library Integrity` / `Apply Reversible Reconciliation`; resultados (Verified Total, Missing Files, Exact Relinked, Ambiguous Orphans, acciones propuestas/ejecutadas); ayuda "How does physical file synchronization work?".
- **Advanced**: sección Network (`Retries` 0–10, `Delay` 1–60 s); `Vacuum Database`; niveles `Trace` y `Error` (`useAdvancedSettings.ts` l.135–139); textos de Report a bug / Send feedback ("Saved locally, never uploaded").
- Indicador de guardado y estados de §4.

### Sobra en el diseño
- Categoría **Accessibility** (Reduce motion, High contrast hairlines, Keyboard focus ring): no hay ajustes; el movimiento sigue al sistema (`composables/useReducedMotion.ts`).
- Temas `System` y `Tinta Light` (código: Ink, Chameleon, Console, Riso, `useTheme.ts` l.16–19).
- Composition `Hardware` / `Software` y texto "Stored: Auto".
- Audio Processing: subtítulo implícito de transcodificación (oculta en código, `SettingsProcessing.vue` l.15).
- `Diagnostic overlay`, `12-column guides` (no existen; Deezer probe solo en build dev), `States Gallery`, búsqueda y pills de grupo, "Effective download ceiling: FLAC 24-bit · 192kHz" como resultado calculado (en código es el nombre del select global).
- Backup: select "Moved files" separado y "Orphans" con `Purge Safe Residuals` (en código Purge es Staging Policy).

### Nombres distintos
- `Tinta` vs `Ink`; `Composition mode` (Auto/Hardware/Software) vs "Rendering composition" (Automatic/Compatible/Accelerated); `Max Quality` (global) vs "Effective download ceiling"; `Tag mode` vs "ReplayGain mode"; `Preferred account` vs "Preferred download account"; `Add account for Deezer` vs tarjeta "Not Connected"; `Auto-fetch lyrics on import` (igual) vs prefs del modal de Lyrics "Fetch lyrics automatically on import"; `Retry frequency: Every 24 hours` vs `Daily`; `.lrc sidecar` vs "LRC file + embedded in tags"; `Concurrent downloads (1 to 5)` vs "Download concurrency (1 - 10)"; `EXPORT LIBRARY BACKUP` vs `Export Backup File`; `Missing files` vs "Missing File Policy"; `Moved files` vs "Orphan Policy"; `Reset Defaults` (Advanced, igual); `Reset to defaults` vs `Reset to Defaults`; `Warn` vs `Warning`; variables `{album_artist}`, `{track_number}` vs `{AlbumArtist}`, `{TrackNumber:pad2}`; "Preview:" vs "Generated Path Preview"; `Personal · Alex` (nombre de cuenta) vs `display_name`/email real.

## 8. Recomendación
- Mantener: header card (nuevo en código), lista de categorías con descripción, estilo de cards por categoría.
- Decidir: grid de todas las categorías (diseño) vs una categoría a la vez (código, ruta `?tab=`). Recomiendo una a la vez + búsqueda opcional; quitar pills de grupo y `States Gallery`.
- Quitar o marcar como futuro: Accessibility, System/Tinta Light, overlay/guides, Hardware/Software.
- Añadir: indicador de guardado, cargas/errores, Library enrichment, repairs, presets+fallback de calidad, sidecars, Network, Vacuum, Restore + Mode/resultados de integridad, opciones reales de Lyrics y variables reales de plantilla.

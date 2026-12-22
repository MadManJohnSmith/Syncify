# 05 · Reviews — inventario

Diseño: `05-reviews.html` (variante 3 aprobada: chips segmentados + lista agrupada). Código: ruta `/reviews` → `ui/src/views/IdentityReviewsView.vue` (`main.ts` l.25, sidebar `components/shell/navigation.ts` l.39), `api/trackIdentityReviews.ts`, `api/metadataReviews.ts`, `components/PlaylistConflictReviewsDialog.vue`.

## 1. Estructura
- Page header card (`rounded-2xl ... min-h-[84px]`): icono `rate_review` filled; eyebrow `COLLECTION`; título `Reviews` + chip "150 Pending"; subtítulo "Everything that needs your decision, in one place"; acciones secundarias `Export` (ios_share) y `Refresh`.
- Barra de filtros (tipo + servicio + búsqueda + orden).
- Split pane grid 12: izquierda (5 col) bandeja con barra de selección y grupos; derecha (7 col) panel de revisión activo con pie de acciones.
- Shell: breadcrumb, sidebar (Reviews en Collection), status bar ("4 active", "3 / 6 Providers", "Qobuz · FLAC 24-bit · 96kHz", Logs, Settings, "42.8 / 100 GB").

## 2. Sub-vistas/pestañas
- All (150) · Identities (12) · Playlist conflicts (3) · Duplicates (128) · Metadata (7). El panel derecho cambia según el tipo (solo se dibuja Identity).

## 3. Filtros (reemplazar por el Estándar de filtros de 06-downloads)
- Píldoras de tipo (tablist, la activa lleva dot `w-1.5 h-1.5 bg-on-primary`; el estándar no lleva dot ni icono). → grupo de píldoras estándar con icono 14px y recuento `(N)`.
- Segundo grupo de píldoras de servicio: All, Spotify, Tidal, Qobuz, MusicBrainz (sin contenedor). → select estándar "All Services".
- Búsqueda `relative w-40`, icono `search`, placeholder "Filter queue..." (copiado de Downloads; debería ser p. ej. "Filter reviews..."). → input estándar.
- Select de orden "Newest / By type" (`pr-7`). → select estándar.

## 4. Estados
- Dibujados: selección múltiple ("3 selected", checkboxes, Accept suggestions / Skip / Clear); item activo resaltado (`border-primary/60 bg-accent/50`); dot ámbar de pendiente; candidato elegido (borde primary) con "94% match" vs "78% match".
- No dibujados: carga, error, vacío, guardando, confirmación de merge, aviso de resultado, item sin track enlazado, review sin candidatos.

## 5. Modales/menús/toasts
- Ninguno. El merge se ejecuta directo con "Merge into selected track".

## 6. Iconos
Shell (común a todas): graphic_eq, chevron_left, chevron_right, search, notifications, dock_to_left, dashboard, library_music, queue_music, favorite, rate_review, download, sync_alt, manage_accounts, sell, lyrics, skip_previous, play_arrow, skip_next.
Página: rate_review, search, ios_share, refresh, album, terminal, settings.

## 7. Datos
Diseño: bandeja (portada/icono, título, artista · servicio, "Playlist · 48 tracks · Tidal", hace cuánto), panel Identity (badge tipo, "Compare incoming service item against local candidates", "ID #REV-4092", Service Item: Title, Artist, Album, Duration, ISRC; Local Candidates: título, artista · álbum · duración, % match), acciones Merge into selected track / They are different / Dismiss evidence.

**Falta en el diseño** (`IdentityReviewsView.vue`, `api/trackIdentityReviews.ts`):
- Cuenta del servicio (`service · account_name`) e "item {service_track_id}"; badge "pending"; `reason` ("Several local tracks match artist, title and duration. Nothing is merged until you confirm it.").
- En candidato: `track #id`, delta de duración ("exact duration", "±1.2 s", "duration not published"), ISRC del candidato; "N local candidates" en la bandeja.
- Nota "Imported as track #N. A merge folds that row into the track you choose." / "This item is no longer linked to a library track; only “Keep separate” or “Dismiss” can close it."
- Confirmación en línea (alertdialog): "Merge into track #N?" + "The imported track will be removed after its sources, library memberships, favorites and playlist entries move to the chosen track. This cannot be undone from this view." + Confirm merge / Cancel.
- Avisos: éxito ("Merged “X” into track #N. N source(s) and N membership(s) moved." / "Review #N closed as separate. No track was changed." / "Review #N dismissed..."), error "Select the canonical track this item belongs to.", "Saving…".
- Estados: "Loading identity reviews…", "The review queue could not be loaded." + Retry, vacío "No ambiguous identities" + texto.
- Metadata reviews (`api/metadataReviews.ts`): campo, Local value / Provider value, Keep local / Accept provider / Dismiss, filtro pending/closed/all; hoy viven en `MetadataView.vue` (l.1328–1436).
- Playlist conflicts (`PlaylistConflictReviewsDialog.vue`, abierto desde `PlaylistView.vue`): Name conflict / Membership conflict, Your local value / Provider value, Keep local / Use provider.
- Duplicados viven en `LibraryDuplicatesView.vue` (`/library/duplicates`).

**Sobra en el diseño** (sin comando): "% match" (no hay score; solo delta de duración e ISRC), selección múltiple y "Accept suggestions"/"Skip"/"Resolve all" (no hay resolución en lote para identidades; sí existe `resolveMetadataReviews` en lote para metadata), Export, orden "By type", filtro por servicio, "hace cuánto" (hay `created_at` pero la vista no lo muestra), ID con formato "#REV-4092" (real: "#4092"), una bandeja única de 4 tipos (hoy `/reviews` solo lista identidades).

**Nombres distintos**: Reviews ↔ "Identity reviews" (título real); Service Item ↔ "Provider item"; Local Candidates ↔ "Local candidates"; They are different ↔ en el texto del código se llama “Keep separate”, el botón dice "They are different" (coincide); "150 Pending" ↔ "N pending".

## 8. Recomendación
- Mantener header, split pane y panel de comparación; sustituir los filtros por el estándar (píldoras de tipo + select servicio + búsqueda + select orden).
- Añadir del código: cuenta, reason, delta de duración, track #id, confirmación de merge, avisos, carga/error/vacío.
- Cortar % match, Export y acciones en lote hasta que exista backend; o marcar la bandeja unificada como trabajo nuevo (agregar metadata y playlist conflicts a `/reviews` requiere cablear `listMetadataReviews` y las conflict reviews en esta vista).
- Diseñar paneles derechos para Metadata (local vs provider, 3 acciones), Playlist conflict (2 acciones) y Duplicates (o enlazar a `/library/duplicates`).

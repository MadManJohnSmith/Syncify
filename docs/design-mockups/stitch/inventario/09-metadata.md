# 09 · Metadata — inventario (diseño vs código)

Diseño: `stripped/09-metadata.html`. Código: `ui/src/views/MetadataView.vue` (3.5k líneas), `components/MetadataEditModal.vue`, `TidalRepairReviewModal.vue`, `RepairHistoryModal.vue`, `api/metadata.ts`, `api/metadataReviews.ts`, `api/enrichment.ts`.

## 1. Estructura
- Header card: icono `sell`, eyebrow `ENRICHMENT` + pill `30,084 Tracks`, título `Metadata`, subtítulo "Score, fix, and verify catalog tags, identifiers, and embedded file metadata". Acciones: `Analyze Quality` (`analytics`), `Animated Covers` (`motion_photos_on`), `Auto-fix (142)` (primario, `auto_fix_high`).
- Barra de filtros: pills + búsqueda + select de orden.
- Franja de enriquecimiento activo: "Enriching · MusicBrainz + AcoustID 68%", "Avg Score 92%", "Missing MBID 142", "7 contradictions", `Review contradictions`, `Pause`.
- Layout 2 paneles: izquierda tabla (checkbox, #, Track, Src, Meta %, Status) con barra de selección (`Fetch art`, `Reconcile MB`) y pie "5 of 30,084 tracks shown"; derecha inspector de pista (título, %, "Kiasmos · Blurred Hills (2024)", "FLAC 24-bit / 96kHz · ISRC …", `Save`, 3 pestañas).
- Barra de estado: "Roundtrip FLAC verified", "Tag engine ready", "30,084 tracks indexed · 92% avg score", "142 missing MBID", `v2.4.0`.
- Código: no hay header card; dos paneles directos (izq. 35–40 %, `MetadataView.vue` l.1–420) con toolbar de iconos.

## 2. Sub-vistas
- Inspector: `Tag Editor` · `Audio & File Tags` · `Auto-fix & Reviews` (tablist).
- Código: sin pestañas; secciones apiladas `Basic Info` (l.536), `Audio Analysis` (l.618), `Identifiers` (l.685), `Audio Info`, `File Tags` (l.836), más menú desplegable `Auto-fix` (l.933). Modo lote "Editing N tracks" (l.435) sin equivalente en diseño.

## 3. Filtros (→ componente compartido)
- Pills: `All`, `Needs work`, `<70%`, `No art`.
- Búsqueda: "Filter tracks..." (código: "Search tracks...").
- Select orden: `Metadata score`, `Title`, `Artist`, `Missing fields`.
- Código (`MetadataView.vue` l.20–36): select de filtro `All Tracks`, `Needs Work`, `Downloaded Only`, `Low Quality (<70%)`, `Missing Metadata`, `No Album Art`; orden `Title`, `Artist`, `Album`, `Metadata Score`, `Date Added`. → Pills del componente: All / Needs work / Downloaded / Low quality / Missing metadata / No art; select de orden con las 5 opciones reales (sin "Missing fields").
- Modal de contradicciones: pestañas `Pending` / `Closed` / `All` (l.1312) → también pill group.

## 4. Estados
- Diseño: estados de fila `Verified`, `Year conflict`, `Needs ID`, `ISRC OK`, `No MBID`; fila sin carátula ("Missing album art"); selección múltiple; enriquecimiento en curso; contradicción "1 of 7".
- Faltan en diseño (existen en código): "Loading tracks...", vacío "No tracks in library / Import music from streaming services to get started", "No tracks match current filters", "Select a Track / Choose a track from the list…", lote "Changes will apply to all selected tracks", "No local file (streaming only)", "Roundtrip FAILED", "Country/region tags are already correct — nothing to repair.", progreso por herramienta ("Identifying n/m…", "Fetching from Last.fm…").

## 5. Modales / overlays
- Diseño: solo panel inline de contradicción (`Keep local`, `Accept provider`, `Revert changes`). No dibuja modales.
- Código (sin diseño): "Choose Album Art" (Image URL), "Metadata Quality Report" (Overall Quality, Issues Found, Recommendations, `Run`), "Compare Sources" (Field / Database (editable) / File Tags (FLAC)), "Animated Covers" (Progress, Albums, Already animated, Downloaded, No animation available, Source unavailable, Failures, opción "Re-download even if cover.webp already exists"), "Metadata contradiction reviews" (Local value / Provider value, `Keep local` / `Accept provider` / `Dismiss`), `MetadataEditModal` "Edit Metadata", Tidal Repair Dry-Run, Applied Repairs History.

## 6. Iconos
album, analytics, auto_fix_high, chevron_left, chevron_right, dashboard, dock_to_left, download, favorite, graphic_eq, library_music, lyrics, manage_accounts, motion_photos_on, notifications, play_arrow, queue_music, rate_review, search, sell, skip_next, skip_previous, sync_alt

## 7. Datos
**Falta en el diseño**
- Campos de edición: Album Artist, Disc #, Subgenre, Composer, Label, Release Type (Single/Compilation/Live), Explicit Content, Musical Key (24 tonos), Energy, Danceability, Mood (Valence), MusicBrainz Track ID, UPC (Album Barcode), Copyright, `Change Art`.
- Procedencia: Historical Import Source, Effective Download Provider, Linked Provider Sources (con disponibilidad).
- Audio: Quality, Duration, Sample Rate, File Path + `Open Folder`.
- File tags: `Read file tags`, `Write to file (roundtrip)` con "Roundtrip verified · cover: present · lyrics: yes", "All raw facets (N keys)", reparación de país (RELEASECOUNTRY/RELEASEREGION, `Repair in File`).
- Herramientas Auto-Fix: MusicBrainz Lookup, AcoustID Fingerprint, Last.fm Tags (+ campo "Last.fm API key"), Album Art Search, Fix Common Issues (numeración, capitalizar, quitar basura, estandarizar feat.).
- Barra de lote: `Auto-Fix`, `Fetch Art`, `Reconcile MB`, `Export`, `Select All`, `Clear`.
- Franja de stats real: ISRC %, MBID %, Album Art %, Genre %, Year %, "Average completeness" (`get_metadata_stats`).
- Botones toolbar: Tidal Repair Dry-Run (`build_circle`), Applied Repairs History (`history_edu`), contradicciones con contador (`rule`).

**Sobra en el diseño**
- `Pause` del enriquecimiento: la API solo tiene cancelar (`cancelLibraryEnrichment`, `api/enrichment.ts` l.92) y ese trabajo se lanza desde Ajustes (`SettingsMetadata.vue` vía `useIncrementalEnrichment`), no desde Metadata.
- `Auto-fix (142)` como acción global con contador; columna `Src` por pista; estados de fila nombrados (`Year conflict`, `ISRC OK`…): el código muestra % + número de issues.
- Campo combinado "BPM / Key"; "Genre" On-disk vs Catalog como tabla fija (el código lo hace en "Compare Sources").
- Barra de estado propia con `v2.4.0` y "Tag engine ready".

**Nombres distintos**
- `Analyze Quality` (igual, pero en código es solo icono); `Animated Covers` vs aria "Animated covers"; `Review contradictions` vs "Metadata contradiction reviews"; `Save` vs `Save Changes`; `Revert changes` (igual en función `revertChanges`, en contradicción el código usa `Dismiss`); `Fetch art` vs `Fetch Art`; "MusicBrainz lookup / Match canonical IDs" vs "MusicBrainz Lookup / Fetch canonical metadata using ISRC"; "AcoustID fingerprint / Identify audio waveform" vs "AcoustID Fingerprint / Identify tracks using audio fingerprint"; `Fetch via ISRC` vs botón de `fetchFromMusicBrainz` junto a ISRC.

## 8. Recomendación
- Mantener: header card (nuevo en el código), tabla + inspector, pestañas del inspector (agrupan las secciones apiladas actuales).
- Repartir por pestaña: Tag Editor = Basic Info + Identifiers + procedencia; Audio & File Tags = Audio Info + Audio Analysis + File Tags/roundtrip; Auto-fix & Reviews = herramientas + contradicciones.
- Cambiar `Pause` por `Cancel` o quitar la franja (o enlazar a Ajustes › Metadata). Sustituir estados de fila por % + issues reales o definir su regla.
- Añadir: vacíos/carga, modo lote, barra de selección completa, modales listados en §5, filtro `Downloaded`.

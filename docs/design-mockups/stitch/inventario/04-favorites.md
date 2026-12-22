# 04 · Favorites — inventario

Fuente: `stitch/final/04-favorites.html`. Código: `ui/src/views/FavoritesView.vue`, `api/library.ts` (`FavoriteAlbumItem`, `FavoriteArtistItem`, `getFavoritesAlbums/Artists`, `syncFavorites`), `components/DownloadFavoritesModal.vue`, `components/QualitySplitButton.vue`.

## 1. Estructura
- Header card: eyebrow `COLLECTION`, título `Favorites`, badge `300 Items`, subtítulo `30,084 tracks · 2,412 albums · 1,180 artists`. Acciones: tablist, botón `Sync favorites` (`sync`), split button primario `Download favorites` + `expand_more` (`Choose quality`).
- Control bar común (pills de servicio + sort).
- Secciones apiladas: Tracks (con su propia toolbar y tabla estilo Library) → Albums (grid) → Artists (grid). Las pestañas ocultan/enseñan secciones.
- Comentario `DOWNLOAD STATUS STRIP` vacío (no dibujado). Sin inspector.

## 2. Sub-vistas
- Tabs `Tracks (312) · Albums (214) · Artists (86)`.
- Código: sólo `Albums` y `Artists` con contador (`FavoritesView.vue` l.166-167); pestaña en la URL. Decisión previa del usuario: Favorites = álbumes + artistas, sin pistas.

## 3. Filtros (reemplazar por el filter card de Downloads)
- Pills de servicio: `All services · Local · Qobuz · Tidal · Spotify` (pill primario activo).
- Select sort `Recently favorited / Title (A–Z) / Artist (A–Z) / Release year`.
- Toolbar de Tracks: search `Filter by title, artist...`; pills `All · Hi-Res · Lossy · Downloaded`; list/grid; sort `Date Favorited ↓`.
- Código: un único select `Filter by service` (`All services`, `Local`, servicios de `getServices()`); sin sort ni search.

## 4. Estados
- Selección (`0 selected`, checkboxes con aria-label), album cover sin imagen (icono `album`), artista sin foto (icono `person`), album con overlay hover (Play/Queue), album `Service offline` (`cloud_off`, portada al 60%).
- No hay vacíos, carga ni error. En galería: 1.1 modal Download favorites, 3.4 menú de calidad, 3.6 bulk bar.

## 5. Modales / menús
- Ninguno abierto. `qualityMenuToggle` sin menú dibujado (ver galería 3.4: `FLAC Lossless ~32 MB / track`, `AAC 320 kbps`, `Opus 160 kbps`).

## 6. Iconos
account_tree, album, arrow_downward, check_circle, chevron_left, chevron_right, cloud_off, dashboard, dock_to_left, download, expand_more, favorite, graphic_eq, grid_view, library_music, lyrics, manage_accounts, more_vert, notifications, person, play_arrow, playlist_add, queue_music, rate_review, search, sell, settings, skip_next, skip_previous, sort, sync, sync_alt, terminal, view_list.

## 7. Datos
- Tabla Tracks: igual que Library (`#`, Title, Time, Services, Meta, Lyrics, DL, Quality, Actions: `Show in Library`, `Favorited`, `Download`, `More`).
- Album card: portada, título, artista, servicios (badge Q/T/S/D), badge `FLAC`. Artist card: foto circular, nombre, `N albums`.

**Falta en el diseño** (existe en código):
- Estados: `Loading favorite albums…` / `Loading favorite artists…`; `Could not load favorite albums/artists` + `Try again`; vacíos `No favorite albums match this filter.` (`Favorite albums from your library or sync them from a service.`) y `No favorite artists match this filter.`
- Paginación: `Load more albums` / `Load more artists` (`Loading more…`) y contador honesto `100+` cuando la página está llena (no hay total del backend).
- Album: `· N tracks` o `· Tracklist not expanded` (stub importado), etiqueta de servicio en texto (`local` por defecto), botón `Download album` (QualitySplitButton por álbum, spinner mientras encola).
- Lista de trabajos de descarga (`DownloadJobStatusList`) y error de descarga en la propia vista.
- Artista: etiqueta de servicio.

**Sobra en el diseño**:
- Sección y pestaña Tracks completas (tabla, toolbar, pills, sort): fuera por decisión del usuario (aunque existe `getFavoritesTracks` en `api/library.ts`, no se usa en la vista) → quitar.
- Badge `300 Items` y subtítulo con totales de pistas: no hay total; usar `{n} albums · {n} artists` (con `+`).
- `Sync favorites`: el comando existe (`syncFavorites`) pero hoy se lanza desde Accounts y desde `DownloadFavoritesModal`; en Favorites no hay botón → decidir si se añade (tiene datos) o se quita.
- `Download favorites` + menú de calidad global: el modal `DownloadFavoritesModal` vive en Library (More actions) y Downloads, no aquí; en Favorites la descarga es por álbum. Mantener sólo si se conecta el modal.
- `artists · N albums`: `FavoriteArtistItem` no trae conteo de álbumes → quitar o decorativo.
- Badge de calidad `FLAC` en álbum: `FavoriteAlbumItem` no trae calidad → quitar.
- Estado `Service offline` en álbum: no hay ese dato por álbum → quitar.
- Sort: el backend no ordena favoritos (sin parámetro) → quitar o pedir comando.
- Pill `Local` sí existe; `Qobuz/Tidal/Spotify` deben salir de `getServices()`, no fijos.

**Nombres distintos**:
- Subtítulo diseño (conteos) → código `Albums and artists you marked as favorites in your library and services`; línea de conteo `{n} albums · {n} artists`.
- `Download favorites` → modal real `Create Download Job`.
- Pills de servicio → select `Filter by service`.
- Hover album: `Queue album` → `Queue album for playback`.

## 8. Recomendación
- Quitar Tracks; dejar Albums/Artists como pestañas (no secciones apiladas), con conteo `n`/`n+`.
- Filtro de servicio con el filter card de Downloads (pills dinámicas). Sin sort/search mientras no haya backend.
- Añadir botón Download por álbum, `Load more`, estados de carga/error/vacío y la lista de jobs. Decidir `Sync favorites` (recomendado: sí, comando existe).

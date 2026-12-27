# Navegador de pistas — comportamiento de las listas

**Estado de revisión:** 2026-11-19 (L14, issue #109: cinco estados de
descarga y calidad efectiva en la fila; filtros de estado y calidad; cobertura
de álbum compartida con L07; acciones de encolar, re-descargar y borrar audio
sobre la cola existente. Previo: L13, issue #110: caché de páginas,
virtualización de grid y grupos, invalidación por evento).

Una sola maquinaria sirve las listas de pistas de la UI. Este documento dice cómo
se comporta una lista; las vistas solo declaran su fuente.

## Piezas

- **`ui/src/composables/useVirtualWindow.ts`** — kernel de ventana virtual usado
  por las tres vistas grandes. Configuración explícita por vista; no hay copias.
- **`ui/src/composables/useTrackBrowser.ts`** — composable de las listas basadas
  en biblioteca (`LibraryView`, `MetadataView`): fuente declarada, mapeo inyectado,
  paginación offset/limit + `has_more`, búsqueda FTS con paginador propio y
  **selección por ids**.
- **`DownloadsView`** usa el kernel directamente: su cola muta filas en vivo con
  eventos de progreso y reordena por drag, y no comparte tipo de fila con las otras
  dos, así que no entra al contrato del composable.
- **`ui/src/composables/usePagedQueryCache.ts`** — caché de páginas por clave,
  deduplicación en vuelo y token de secuencia (L13, #110).
- **`ui/src/composables/libraryCacheInvalidation.ts`** y
  **`useLibraryCacheInvalidation.ts`** — señal síncrona de invalidación y matriz
  de eventos que la dispara.

## Fuentes declaradas

| Vista | Fuente | Paginación | Selección |
|---|---|---|---|
| `LibraryView` | `query_library` (L01, issue #98: filtros, orden, búsqueda y contadores EN SERVIDOR; módulo `commands/library_query.rs`) | offset/limit 100 (máx 200) + `has_more` + contadores en la primera página | ids |
| `LibraryAlbumsView` | `query_library_albums` (L07, issue #104: una fila por álbum vivo, cobertura, cuentas y servicios; módulo `commands/library_albums.rs`) | offset/limit 100 (máx 200) + `has_more` en servidor | sin selección |
| `LibraryArtistsView` | `query_library_artists` (L08, issue #105: una fila por artista vivo, pistas, álbumes, colaboraciones, cuentas y servicios; módulo `commands/library_artists.rs`) | offset/limit 100 (máx 200) + `has_more` en servidor | sin selección |
| `ArtistDetailView` | `get_artist` (cabecera y primera página = `top_tracks`, 5, sin contador de pistas propio: solo `tracks_total`) + `query_library_artist_tracks` (L08: todas las pistas vivas, paginadas con colaboradores y fuentes). `Download All` y `Shuffle Play` enumeran la colección completa paginando esa misma consulta (#336), no `top_tracks` | offset/limit 100 (máx 200) + `has_more` en servidor; la acción por lotes pagina a 200 | sin selección |
| `MetadataView` | `get_library(0,500)` o `get_tracks_needing_metadata(500)` según `filterType` | página única, sin `has_more` | ids |
| `DownloadsView` | `get_queue` completa (activas y en cola) + historial `complete`/`failed` en ventana de 250 | lista única virtualizada; el historial se amplía con `show-more-*` | fila seleccionada (panel lateral), sin selección múltiple |

**Por qué el detalle pagina y no usa el runner por lotes (L05, #336):**
`LibrarySelection` en modo `filter` viaja como `LibraryQuery`, que no tiene
dimensión de artista por id; usar el runner para «todo el artista» habría exigido un
campo nuevo en el contrato de filtros. La colección completa se obtiene
paginando `query_library_artist_tracks` a bloque lleno (200), la misma consulta
que alimenta la lista.

La optimización de prefijo ordenado de `LibraryView` (`sortedPrefix`/`mergeSorted`)
se retiró con L01: el orden lo fija el servidor y el renderer solo concatena
páginas. `search_tracks` sigue existiendo para la búsqueda global (CommandPalette,
SearchView); ya no sustituye la lista de la biblioteca.

## Selección por ids

Los ids seleccionados viven en el composable, nunca en las filas. `toggle` muta in
situ, `selectOnly` reemplaza si no está, `selectAll` reemplaza con las filas
visibles, y `preserve` mantiene solo ids vivos tras cada recarga. El contador es
derivado: no hay contadores incrementales paralelos.

**L05 (#102, 2026-11-18):** `LibraryView` añade un segundo modo, «todo el filtro»
+ exclusiones. La casilla de cabecera selecciona el total del servidor (no la
página cargada) y el contador se deriva de ese total menos las exclusiones; los
ids explícitos siguen siendo el otro modo. El modo filtro vive en la vista porque
`useTrackBrowser` no conoce filtros de biblioteca y `selectAll` conserva su
semántica de ids para `MetadataView`. Las acciones por lotes pasan por
`preview_library_action` + `run_library_action` (bloques de 500, eventos
agregados).

## Paridad congelada (deuda de homogenización)

La extracción preservó el comportamiento exacto de cada clon. Las divergencias son
configuración visible, no bugs nuevos: OVERSCAN 10/5/10, footer de 48 px solo en
`LibraryView` cuando no hay más páginas, throttle de scroll de 120 ms solo en
`LibraryView`, reset de viewport vacío distinto por vista, y `scrollToOffset` sin
recorte. Homogenizarlas es un cambio de una línea por vista y una decisión propia.

## Backend de las filas

Las tres fuentes de biblioteca computan `quality_bucket` en SQL con la misma
expresión CASE (test de paridad contra los literales del dashboard por fuente). El
filtro de calidad de `LibraryView` compara el bucket en las tres. Deuda: el
`metadata_score` de `search_tracks` no excluye `NOT_FOUND`/`MISMATCH` ni exige
`release_year > 0` — diverge del de `get_library`.

## Descargas y calidad (L14, #109)

La fila de `LibraryView` muestra cinco estados de descarga —`downloaded`,
`queued`, `downloading`, `failed`, `not_downloaded`— y la **calidad
efectiva** del fichero (`FLAC 24/96`, `MP3`). Ambos campos llegan en la misma
consulta de página (`query_library`), con subescalares sobre `downloads` y
`download_queue`: no hay una consulta por pista. `downloads.file_path` manda
sobre la cola; `cancelled`/`complete` sin ledger no se presentan como
descargados. El badge expone `data-download-status` para que la etiqueta sea
verificable; el icono y el tooltip conservan el estado.

Los filtros de la lista traducen cada estado a `download_statuses` del
contrato y los tres buckets de calidad a `quality_buckets` (los mismos del
deep-link FE-10 del dashboard). `Not Downloaded` significa ausencia de
descarga y de cola, no un cajón que mezcle los otros estados. La URL conserva
los cinco valores en `dl=`; el deep-link legacy `filter=notDownloaded` se
expande a los cuatro estados sin fichero.

La cobertura de álbum (`query_library_albums`, L07) usa la MISMA expresión
`DOWNLOAD_STATUS_SQL` de `commands/library_query.rs`: la regla de estados no
se duplica. Cada fila de álbum expone `downloadedCount`, `queuedCount`,
`downloadingCount`, `failedCount` y `notDownloadedCount`; la cobertura sigue
siendo `downloadedCount / trackCount` y es `null` cuando el total es cero (no
se inventa un porcentaje). Cola, descarga en curso y fallo no cuentan como
cobertura.

Acciones: encolar y re-descargar entran por `enqueue_downloads` (único comando
de la cola, #741; la UI lo llama solo desde `ui/src/api/downloadEnqueue.ts`).
Encolar pasa por el preflight y su guardrail de deduplicación; re-descargar
(`target: "redownload"`) limpia las filas de cola de esa pista y la vuelve a
encolar, no una segunda ruta. La fila y el fichero de `downloads` anteriores se conservan
hasta que la entrega nueva se promueve: un fallo o cancelación deja la pista
reproducible en local (#563). Borrar audio elimina el
Download, sus entradas de cola y el fichero, pero conserva Track, TrackSource,
pertenencia y evidencia de edición; es por pista y pide confirmación
(`delete_track_audio`, L04). La biblioteca no decide calidad ni fallback de
edición: solo encola, muestra estado y borra audio.

## Duplicados (107b, #447; #779)

`/library/duplicates` muestra dos cosas, y las dos alimentan el filtro
`duplicates` de `query_library` y el chip de la cabecera. La UI no reimplementa
la identidad.

**Misma grabación en filas separadas** (#779). La puerta de identidad
(`services/identity_duplicates.rs`) propone grupos: mismo título y artista,
duración a ±5 s y al menos una fila sin ISRC; dos ISRC distintos son dos
grabaciones, y dos posiciones del mismo álbum son dos pistas. La vista dice qué
filas se unen y cuál queda; se aplica por grupo o en conjunto, solo al
confirmar (`apply_track_merge_proposals`, una transacción: todo o nada). La fila
que queda recibe fuentes, favorito, cuentas, playlists, escuchas, cola,
descargas, letras, créditos, ledger de ediciones y los metadatos que le
faltaban. La fila plegada se conserva para deshacer, pero no se lista, no se
descarga y el sync no vuelve a enlazar con ella; su álbum sigue listando y
descargando la pista (`track_album_links`).

**La misma canción en otro lanzamiento** (#814). Dos filas con ISRC distinto,
mismo título comparable y artista, duración a ±2 s y que no sean dos posiciones
del mismo álbum (`find_same_song_groups`). El sencillo y el álbum, el deluxe, la
recopilación, el máster nuevo. «Live», «Remix» y «Acoustic» siguen en el título
comparable y separan; una versión explícita y una limpia tampoco se juntan. Un
ISRC distinto puede ser otra mezcla, así que la vista marca estas propuestas
(`rule: same_song`) para revisarlas y entran por el mismo
`apply_track_merge_proposals`. La fila plegada conserva su ISRC (para deshacer);
el sync que traiga ese código enlaza con la fila que quedó, no con la plegada.

**Álbumes y artistas repetidos** (#815, #816). La sección «Albums and artists» de
la misma vista pide `preview_library_dedup` (no escribe) y aplica con
`apply_library_dedup` (una transacción; vuelve a detectar y rechaza lo que ya no
es lo que se mostró). Álbumes: mismo UPC (sin ceros a la izquierda), o título
comparable (sin Deluxe, Remastered, [Explicit], - EP ni año), artista principal
y mismo número de pistas; un UPC o un id de proveedor distinto, una compilación o
un título «Live» nunca se proponen. Artistas: nombres que solo difieren en
mayúsculas, puntos o espacios **con evidencia** (id externo compartido, una pista
con los dos, una grabación o un álbum del mismo título); un id externo
contradictorio lo impide, así «Air» y «A.I.R.» no se fusionan sin evidencia. La
fusión pasa pistas, créditos, pertenencias de cuenta, favorito e ids de
proveedor a la fila que queda y no borra ninguna pista ni descarga. No hay
deshacer para álbumes y artistas.

**Álbumes vacíos y ISRC** (0151, #817). Los álbumes sin pista propia ni enlazada
quedan marcados `is_stub` y no cuentan en los totales del dashboard (los
favoritos sí); `purge_orphan_empty_albums` ya no borra favoritos ni álbumes que
solo conservan pistas por `track_album_links`. El ISRC se guarda en mayúsculas y
sin guiones por disparador, sea cual sea la ruta de importación, y un disparador
descarta el segundo crédito del mismo artista (variante de puntos o mayúsculas)
en una pista.

**Clústeres de clave fuerte.** ISRC canónico o huella acústica (vista
`track_duplicate_clusters` de 0131), con motivos, claves, pistas, diff campo a
campo, fuentes, cuentas, descarga y calidad. La fusión es manual: se elige
origen y destino, se revisa el diff, se confirma en un diálogo y solo entonces
se llama a `merge_track_duplicates`.

Deshacer consulta antes `get_track_merge_undo_blockers`; si hay cambios
posteriores la vista los muestra y no fuerza la restauración. Las fusiones
encadenadas sobre una misma fila se deshacen de la última a la primera. El
registro (`get_track_merges`) conserva origen, destino, motivo y lo
movido/absorbido/kept.

## Rutas

Las vistas leen la ruta y pocas la escriben: el deep-link de `LibraryView`
consume `?track=<id>` con `router.replace` paginando hasta 50 páginas;
`?filter=quality&quality=<bucket>` y `?filter=duplicates` (Library),
`?filter=needs_work` y `?trackId=` (Metadata), `?filter=failed` (Downloads, solo
en mount). `LibraryAlbumsView` y `LibraryArtistsView` comparten `q`, `sort` y
`dir` con la pestaña de pistas y los reescriben al cambiar texto u orden; cuenta,
servicio y cobertura (álbumes) o cuenta y servicio (artistas) son estado local de
cada lista.

## Caché de páginas e invalidación (L13, #110)

`ui/src/composables/usePagedQueryCache.ts` guarda páginas por clave de consulta
(sin `offset`, con `limit`) y deduplica peticiones en vuelo: dos cargas
simultáneas de la misma clave y página comparten una sola consulta. Cada
`invalidate()` incrementa una generación; una respuesta que empezó antes del
evento no se guarda y llega marcada con la generación vieja, para que la vista
la descarte. No hay TTL: la invalidación es explícita.

`ui/src/composables/libraryCacheInvalidation.ts` es la señal síncrona que
recorren los wrappers de la API después de confirmar una mutación (favorito,
playlist, metadatos, descarga, acción por lotes, importación de catálogo).
`ui/src/composables/useLibraryCacheInvalidation.ts` traduce los eventos de la app:
`library-updated`, `import-complete`, `sync-complete`, `sync-run-finished`,
`favorites_sync_completed` y `download_progress` SOLO cuando el estado es
terminal. La cuarentena (#72/L09) usa esa misma vía: la restauración por pista
invalida con `invalidateLibraryPages('quarantine')` y la retirada de la marca
por la conciliación llega en el siguiente `library-updated` o refresco, sin
reimportar. El chip de cuarentena cuenta el conjunto `only` con el filtro
actual (también en el modo por defecto `exclude`) y su selector permite
`exclude`, `only` e `include`; bajo `only`/`include` las filas marcadas llevan
badge y el panel dice qué cuenta o playlist ya no devuelve la pista.

`useTrackBrowser` añade un token de secuencia de carga: una recarga descarta la
página de `loadMore` que estaba en vuelo, en vez de concatenarla a la consulta
nueva. En las pestañas de álbumes (L07) y artistas (L08) la misma caché envuelve
`query_library_albums` / `query_library_artists`; una invalidación invalida y
relee con debounce de 350 ms.

La cabecera de `LibraryView` conserva los contadores de la primera página: al
paginar (`offset > 0`) el servidor responde `counts: null` y la vista no los
toca. Los cambios de filtro y orden se coalescen en un microtask (una ráfaga de
clics deja una consulta) y la búsqueda mantiene el debounce de 250 ms.

## Agrupación

Agrupar por artista/álbum/género/calidad es de `LibraryView`, no vive en el
composable y no filtra ni ordena: los grupos aparecen en el orden en que el
servidor devuelve las filas y las pistas conservan ese orden (sin
`localeCompare` ni comparador de «fecha añadida»). Los grupos se aplanan en
cabeceras (64 px) y pistas (52 px) y se virtualizan con el modo variable de
`useVirtualWindow`; el grid se virtualiza por filas de baldosas y solo pinta la
ventana visible con overscan. Los grupos solo son completos cuando acabó la
paginación, pero el scroll pide la página siguiente cerca del final como en la
lista.

## Pruebas

- `ui/src/__tests__/composables/useVirtualWindow.spec.ts` — caracterización de las
  tres configs (índices, footer, throttle, reset, viewport vacío).
- `ui/src/__tests__/composables/useTrackBrowser.spec.ts` — caracterización de
  paginación, fuentes, FTS y selección.
- `ui/src/__tests__/composables/usePagedQueryCache.spec.ts` — caché por clave,
  deduplicación en vuelo y token de secuencia.
- `ui/src/__tests__/views/LibraryViewPerformance.spec.ts` — regresión del caso
  319 llamadas: un scroll de 4 minutos pide una página por límite, una ráfaga
  de filtros deja una consulta, la caché evita repetir una clave visitada, los
  contadores no se recalculan al paginar, grid/grupos renderizan solo la
  ventana y el panel consulta una vez al abrirse.
- `ui/src/__tests__/views/LibraryViewDownloads.spec.ts` — cinco estados,
  calidad efectiva, filtros de estado/calidad, encolar y re-descargar por las
  rutas existentes, borrado de audio con confirmación y una sola consulta de
  página (sin N+1).
- Los specs de vistas (`ui/src/__tests__/views/`) cubren el comportamiento de
  mount; `DownloadsViewQueue.spec.ts` fija R11 (la cola no es ref profundo).

## Álbum completo y ediciones mezcladas (decisión del 2026-12-25, antes de cerrar la beta)

Decidido por Alan en llamada el 2026-12-25; se construye antes de cerrar la beta.

### Álbum completo bajo pedido

- La vista de álbum siempre muestra el álbum entero. Las pistas que el usuario no tiene salen atenuadas, pero se pueden seleccionar (no se bloquean).
- La lista se pide al servicio al abrir el álbum, no se importa por adelantado; caché corta. Las pistas propias se ven al instante y las que faltan llegan después, sin bloquear la pantalla.
- Sin conexión: solo las pistas propias y un aviso pequeño de que no se pudo traer el resto.
- Cada pista que falta indica de qué servicio viene (Qobuz o Tidal).
- «Play all» reproduce solo las pistas propias.
- Una pista agregada se enciende en el momento, sin nueva sincronización. El corazón en una pista atenuada también la agrega a la biblioteca.
- Las pistas propias se reconocen aunque vengan de otra edición del álbum.
- Cada pista que falta se puede escuchar (stream o preview) o agregar directamente desde su fila.
- La cabecera del álbum tiene un botón «Add all missing».
- La lista completa se carga sola al abrir el álbum, sin depender de «Refresh Album»; «Refresh Album» se queda para forzar la recarga a mano (no se quita ninguna función).
- La misma vista de catálogo completo bajo pedido se extiende a la discografía de un artista (`ArtistDetailView.vue`).
- No aprobado todavía: edición estándar por defecto (la edición más completa sigue siendo la de por defecto).

### Ediciones mezcladas, por pista

El usuario puede tener, por ejemplo, la 1 y la 3 de la edición normal, la 2 y la 5 de la explícita y la 7 y la 9 de la deluxe.

- Un solo álbum en pantalla; cada pista conserva su edición y lleva una etiqueta que lo dice. En cada pista se puede cambiar a otra versión.
- Por álbum se elige una edición, una mezcla o ver las ediciones como álbumes separados. La regla aprobada el 2026-12-22 (deluxe del mismo máster se junta, se prefiere la explícita, en vivo y regrabaciones aparte) solo hace la primera sugerencia; el usuario la cambia sin que se borre ningún archivo.
- La elección por álbum se guarda y se respeta en cada sincronización.
- Reconocer la misma canción entre ediciones: primero el ISRC y luego título, duración y huella de audio, porque la explícita y la limpia casi siempre traen ISRC distintos. Los casos dudosos van a Reviews y nunca se juntan solos.
- Explícita contra limpia: nunca se cambia sola; preferencia en Ajustes.
- Exportación (otro reproductor, p. ej. Symfonium): por defecto juntas, sin quedar regadas. Una carpeta, mismas etiquetas de álbum y artista del álbum, numeración tomada de la edición más completa con número de disco, y lo que no esté en ella va al final. Separar por edición queda como opción del usuario.
- Una portada, la de la edición base; la calidad se queda por pista.
- Antes de mover archivos se muestra cómo quedan carpetas y numeración, con opción de deshacer.
- El formato .m3u8 de las playlists no cambia.

### Estado de la construcción

Hecho (`src-tauri/src/commands/full_album.rs` y `full_artist.rs`; vistas `AlbumDetailView.vue`
y `ArtistDetailView.vue`):
- La lista completa se pide sola a Qobuz y Tidal al abrir o cambiar de álbum; se elige la
  edición más completa del mismo título base y artista, y con biblioteca explícita no se pasa a
  una edición limpia: si solo existe la limpia, no se muestra ni se añade nada de ella y el aviso lo
  dice. La lista del servicio se guarda 10 minutos en memoria (no si un servicio conectado falló);
  «Refresh Album» la vuelve a pedir. Lo propio se relee en cada consulta. «Mismo título base»
  ignora solo calificadores de edición conocidos (Deluxe, Remaster, Explicit, EP…), no cualquier
  paréntesis.
- Pistas propias al instante; las que faltan llegan después, atenuadas y con su servicio.
- Pistas propias reconocidas por ISRC y luego por título y duración (±3 s; una explícita y una
  limpia no se toman la una por la otra, y del título solo se ignoran remaster, deluxe o bonus), también desde
  otra edición del álbum, con una etiqueta que dice de cuál.
- Sin conexión: solo las propias y un aviso pequeño con Retry.
- En cada pista que falta: Play (desde el servicio, sin importarla), Add (la enlaza a este
  álbum) y el corazón (la añade y la marca favorita; avisa si el servicio no la aceptó).
- «Add all missing (N)» añade las que faltan y dice cuántas entraron, cuántas ya estaban y
  cuáles fallaron con su motivo.
- «Play Album» reproduce solo las propias.
- La ficha del artista muestra, atenuados, los lanzamientos que faltan (casados por UPC, id del
  proveedor o título base y año), con «Add» y «Add & open». Se miran como mucho 300 resultados por
  servicio y la vista avisa si quedaron más.

Ediciones mezcladas y exportación (0167; `services/album_editions.rs`,
`services/album_export.rs`, `commands/album_editions.rs`):
- Las ediciones de un álbum son las filas con el mismo título base y artista. La elección por
  álbum se guarda por ese par (no por id de fila), así que un sync la respeta: «Combined
  (automatic)» (por defecto), «Single edition» (con su edición base), «Mixed editions» y
  «Separate albums». Elegir no borra ni mueve ningún fichero. En «Single edition» y «Separate
  albums» la lista del servicio es la de esa edición (título exacto), no la más completa.
- En cada fila con más de una copia propia hay un selector de versión; la elegida ocupa ese hueco
  y el álbum pasa a mezcla. Con «Separate albums» no se cruzan ediciones. Explícita y limpia
  nunca se cambian solas; la otra solo se ofrece para elegirla a mano.
- Dos copias de ediciones distintas se juntan solas únicamente por ISRC, o por huella acústica
  guardada (`acoustid_fingerprint`, comparación exacta) con el mismo título y duración (±3 s).
  Con el mismo título y duración sin esa confirmación, o con señales que se contradicen, van a
  Reviews (`track_identity_reviews`) al abrir el álbum; una revisión cerrada no se reabre. La
  cola identifica por ítem de proveedor: un par en el que ninguna copia tiene fuente no llega a
  Reviews y sigue separado.
- «Export / organize…» enseña carpetas, nombres, disco y pista y cambios de etiquetas antes de
  tocar nada, y solo aplica ese mismo plan. «One folder» junta las ediciones en
  `{AlbumArtist}/{álbum base}` con ALBUM y ALBUMARTIST iguales; la numeración sale de la lista
  del servicio de la edición base elegida o, sin elegir, de la más completa, y lo que no está en
  ella va al final del último disco. Si esa lista no se puede traer, la vista previa lo avisa y
  numera con la que haya (sin ninguna, con las pistas propias de la base). «Separate folder per edition» deja una carpeta por edición con su numeración.
- Los ficheros son `NN - Título` (`D-NN - Título` con varios discos); no usan `file_template`.
  Se mueven también las letras `.lrc`, se copia una portada a la carpeta y se reescriben los
  `.m3u8` de la biblioteca (mismo formato). Se reetiquetan FLAC, M4A y MP3 (solo álbum, artista
  del álbum, pista y disco; el audio no cambia); otros formatos solo se mueven. No se tocan los
  ficheros fuera de la carpeta de la biblioteca ni los que tienen una descarga en curso, y una
  carpeta enlazada fuera de ella no recibe ninguno. Las rutas conservan la forma configurada
  (una biblioteca detrás de un enlace no se resuelve). El total de «4/12» se conserva si el
  número no cambia; la versión de ID3 y los demás artistas de álbum vuelven al deshacer.
- «Undo last export» devuelve rutas y etiquetas, también tras un corte a medias. Si un fichero
  cambió de sitio después, no se deshace nada y se dice cuál.

No cubierto: la preferencia de explícita o limpia en Ajustes (no existe el ajuste; rige la regla
de ADR-0027: la explícita si la hay), la portada incrustada de cada fichero y los
`MUSICBRAINZ_ALBUMID`, que se quedan como estaban; las descargas nuevas siguen usando
`folder_template`. No probado en un reproductor real (Symfonium).

### Cómo está hoy (2026-12-25)

Así quedan los ficheros recién descargados, antes de usar «Export / organize…»:

- La carpeta sale de `folder_template` (por defecto `{AlbumArtist}/{Album}`) con el título del álbum de cada edición, así que «Album» y «Album (Deluxe)» quedan en carpetas distintas.
- El nombre de archivo usa `{TrackNumber:pad2} - {Title}` con el número de cada edición, de modo que al juntar ediciones pueden chocar números (la 2 de la normal y la 2 de la deluxe).

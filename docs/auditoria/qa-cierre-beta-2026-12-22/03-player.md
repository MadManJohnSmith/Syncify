# Auditoría 3 de 5: reproductores, cola, Lyrics y Metadata

Rama auditada: `claude/beta-close-fixes` (PR borrador #938), commit `9c37818`, 22 dic 2026.
Solo informe: no se tocó código ni se abrió PR.

## Cómo se verificó

- **Ejecutado:** suite de UI completa (`vitest run`): 235 ficheros, 1716 tests, todo verde. `vue-tsc --noEmit` sin errores. `eslint` sobre los ficheros del alcance sin avisos.
- **Lectura de código:** todo lo demás. El backend Rust no compila aquí y la app no puede abrirse sin el backend de Tauri, así que ningún hallazgo se reprodujo en pantalla. Los tests verdes no cubren ninguno de los hallazgos de abajo.
- **Revisado a mano por segunda vez** (marcado ✔): PL-01, PL-02, PL-03, PL-20, PL-26, PL-27, PL-28, PL-36.
- Se excluyó lo ya conocido en #938 y en las issues abiertas (avance de cola #48, cola interactiva #57, letras dobles #55, tarjeta de letras por botón #34, créditos #31, cambio de servicio #36, portadas animadas #52, reglas de letras #45, trabajo pendiente de Metadata #58, #884, #882, #886, #885, #852, #777).

## Recuento

| Severidad | N.º |
|---|---|
| Bloqueante | 3 |
| Mayor | 32 |
| Menor | 29 |
| Pulido | 5 |
| **Total** | **69** |

## Los 5 primeros

1. **PL-01** Guardar en Metadata deja la pista como «Unknown Artist» en toda la app y borra los artistas invitados; el segundo guardado falla.
2. **PL-02** Guardar en Metadata vuelve a enlazar el álbum solo por título: puede mover la pista al álbum de otro artista o crear un álbum vacío con fecha 2024.
3. **PL-03** «Edit in Modal» abre con artista, álbum, año y tonalidad vacíos y, al guardar, deja la pista sin álbum y borra la tonalidad.
4. **PL-20** «Repeat one» no repite mientras haya pistas en la cola: suena la siguiente.
5. **PL-36** La vista sincronizada de Lyrics sigue el reloj de la pista que suena, no de la seleccionada; tocar una línea mueve la pista que suena.

---

## Metadata

### PL-01 · Guardar cambia el rol del artista y lo borra del resto de la app ✔
- **Vista:** Metadata (backend) · **Severidad:** bloqueante
- **Qué falla:** `saveTrackMetadata` envía siempre `artistName`, aunque no cambie. `update_track_metadata` borra **todas** las filas de `track_artists` de la pista e inserta una con rol `'main'`. El resto de la app lee rol `'primary'` (55 consultas, entre ellas `get_library`). Tras guardar el género de una pista: Library y Metadata la muestran como «Unknown Artist», se pierden los invitados (feat.), y el siguiente guardado envía «Unknown Artist», que el backend rechaza («El artista no puede llamarse…»), así que la pista ya no se puede guardar. «Capitalize artist names» provoca lo mismo.
- **Evidencia:** `ui/src/views/MetadataView.vue:2864`; `src-tauri/src/commands/metadata.rs:239-246`; `src-tauri/src/commands/library.rs:535-539`.
- **Arreglo:** enviar `artistName` solo si cambió; en Rust escribir `'primary'` y sustituir solo la fila principal, sin tocar las de invitados. Revisar si ya hay filas `'main'` en bases reales y migrarlas.
- **Entre vistas:** Library, Album, Artist, reproductores y búsqueda pierden el artista.

### PL-02 · Guardar vuelve a enlazar el álbum por título ✔
- **Vista:** Metadata (backend) · **Severidad:** bloqueante
- **Qué falla:** se envía siempre `albumName`. El backend hace `SELECT id FROM albums WHERE title = ?` sin artista, edición ni `ORDER BY`. Una pista de «Greatest Hits», «Live» o un álbum homónimo puede pasar al álbum de otro artista, o a un stub vacío, solo por guardar su género. Una pista sin álbum envía `''` y se enlaza o crea un álbum con título vacío. Los álbumes nuevos reciben `release_date` inventada `2024-01-01`.
- **Evidencia:** `MetadataView.vue:2865`; `metadata.rs:257-283` (búsqueda en 258, `2024` en 266).
- **Arreglo:** enviar el álbum solo si cambió y no está vacío; resolverlo por título + artista del álbum (o renombrar el álbum actual); no inventar el año.
- **Entre vistas:** cambia la portada, el recuento de pistas y la ficha de álbum.

### PL-03 · «Edit in Modal» abre con campos vacíos y los borra al guardar ✔
- **Vista:** Metadata · **Severidad:** bloqueante
- **Qué falla:** la vista pasa su propio objeto (`artist`, `album`, `year`, `musicalKey`) a `MetadataEditModal`, que lee campos de Library (`artist_name`, `album_name`, `release_year`, `musical_key`). Artista, Álbum, Año y Tonalidad abren vacíos; al guardar se envía `albumName: ''` (dispara PL-02) y `musicalKey: ''` (borra la tonalidad). Además el botón Save está fuera del `<form>` y los `required` no se aplican.
- **Evidencia:** `MetadataView.vue:1238-1242`, `1715-1735`; `MetadataEditModal.vue:150-161, 190-203, 222-232`.
- **Arreglo:** pasar la fila de Library o mapear los campos, y enviar solo lo que el usuario cambió.

### PL-04 · El menú ⋮ edita otra pista; un menú viejo secuestra «Fetch from MusicBrainz»
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** «Edit in Modal» desde el ⋮ de una fila abre la pista seleccionada, no la de la fila (o ninguna si hay 0 o varias seleccionadas). `contextMenu.track` nunca se limpia: después de abrir un ⋮, el botón «Fetch from MusicBrainz» del editor vuelve a seleccionar aquella pista.
- **Evidencia:** `MetadataView.vue:1409`, `2988-2999`, `3033-3035`.
- **Arreglo:** seleccionar la pista del menú antes de abrir el modal y poner `contextMenu.track = null` al cerrar.
- **Entre vistas:** encaja con el registro central del menú contextual (#49).

### PL-05 · «Fix Selected» siempre falla y dice que tuvo éxito
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** la UI llama a `enrich_metadata` con `{ trackId }`; el comando Rust espera `track`, `artist`, `isrc?`, `album?`, así que falla siempre. Aunque se llamara bien, no guarda nada. Aun así sale un aviso verde «Enriched 0 tracks successfully», y los resultados `success: false` cuentan como enriquecidos.
- **Evidencia:** `ui/src/api/metadata.ts:224`; `src-tauri/src/commands/tools.rs:25-30`; `MetadataView.vue:2945-2972`.
- **Arreglo:** usar `start_library_enrichment` en modo selección con los ids elegidos e informar los fallos.

### PL-06 · El modal de coincidencias de MusicBrainz nunca aplica y sus puntuaciones son fijas
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** `MetadataMatch` llega en camelCase (`recordingId`) y el modal lee `recording_id`: Apply envía `undefined`, falla y el error solo va a consola. Todas las tarjetas comparten clave `undefined` y se resaltan a la vez. El backend fija `score: 90` y `release_date: None`.
- **Evidencia:** `metadata.rs:54-63, 485`; `MusicBrainzMatchModal.vue:77, 80, 116, 213, 227-231`.
- **Arreglo:** normalizar la respuesta en `metadata.ts`, calcular una puntuación real (u ocultarla), recargar la pista tras aplicar y mostrar el error en el modal.

### PL-07 · La lista por defecto no carga el MBID; AcoustID en lote puede pisar MBID y título
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** `get_library` no selecciona `t.musicbrainz_id` (siempre null); la búsqueda (`query_library`) sí. Sin búsqueda: el campo MBID sale vacío, todas las pistas marcan «Missing: MusicBrainz ID», y el filtro «No MBID» y el Quality Report cuentan todas. Por eso AcoustID en lote se lanza sobre pistas que ya tienen MBID y les sobrescribe MBID **y título** con el primer resultado, sin umbral.
- **Evidencia:** `library.rs:585-601`; `MetadataView.vue:1734, 2384-2399, 2409-2434`.
- **Arreglo:** añadir `musicbrainz_id` a `get_library` (o usar `query_library` también sin búsqueda); exigir puntuación mínima y no tocar el título en lote.

### PL-08 · Campos del editor que nunca se cargan, nunca se guardan o ambas
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** Album Artist muestra el artista de la pista y no se guarda. Subgenre, Composer, Release Type (siempre «Album»), MB Release ID, UPC y Copyright no se guardan (el backend los ignora). Label se guarda pero no se carga. Energy/Danceability/Valence están fijos a null. «Compare Sources» marca Composer y Label como distintos en todas las pistas.
- **Evidencia:** `MetadataView.vue:1724, 1732, 1749-1753, 2671-2692, 2862-2876, 3340-3343`; `metadata.rs:31-37`.
- **Arreglo:** conectarlos a columnas reales y al guardado, o mostrarlos como solo lectura hasta #58 (sin quitarlos).

### PL-09 · Label, Composer, Release Type y MB Release ID pasan a la siguiente pista
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** el watcher de selección y `revertChanges` no reinician esos cuatro campos. Un sello escrito en la pista A sigue en el formulario de B y se guarda en B.
- **Evidencia:** `MetadataView.vue:2698-2716, 2891-2910`.
- **Arreglo:** reiniciar todos los campos al cambiar de selección.

### PL-10 · Tras guardar, la fila se sustituye por datos incompletos
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** `update_track_metadata` devuelve `get_track_details`, con `file_path`, `download_status`, `imported_from` y `downloaded_from` a NULL, sin `musicbrainz_id` ni `display_title`, y rol `'main'`. Una pista descargada pasa a «Not Downloaded» / «No local file» / «Library Import» y sale del filtro Downloaded.
- **Evidencia:** `metadata.rs:514-575`; `MetadataView.vue:2913-2926`.
- **Arreglo:** devolver la misma fila que `get_library`/`query_library` o volver a pedirla.

### PL-11 · Los refrescos en segundo plano borran ediciones sin guardar
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** `loadTracks()` cambia la lista por la página 1 tras eventos de enriquecimiento (temporizadores de 500 ms / 15 s), Fetch Art, Last.fm, AcoustID, Apply Fixes y guardado en lote. El watcher de `currentTrack` vuelve a rellenar el formulario y se pierde lo escrito; si la pista estaba más allá de la página 1, el editor vuelve a «Select a Track». No hay aviso de cambios sin guardar.
- **Evidencia:** `MetadataView.vue:1811-1838, 1967-1997, 2698-2725`; `useTrackBrowser.ts:288-307`.
- **Arreglo:** refrescar filas por id en su sitio, no rellenar el formulario si el id no cambió y avisar antes de descartar.
- **Entre vistas:** Lyrics tiene el mismo patrón (PL-45).

### PL-12 · Audio Info repite un valor y tres campos nunca se llenan
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** «Format» y «Quality» muestran lo mismo («FLAC»); para pistas no descargadas es el formato de una fuente cualquiera. Bitrate, Sample Rate y File Size están fijos a null. `downloads.bit_depth`, `sample_rate` y `download_quality` existen y no se usan.
- **Evidencia:** `MetadataView.vue:793-818, 1755-1759`; `library.rs:560`.
- **Arreglo:** proyectar formato, bits, frecuencia, bitrate y tamaño del archivo descargado y mostrar `download_quality`, como Library.

### PL-13 · Filtros, orden, recuentos y Quality Report solo miran las páginas cargadas
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** los filtros (Needs work, Downloaded, Low quality, No art/ISRC/MBID/genre/year) y el orden corren en el navegador sobre las páginas de 500 ya cargadas. «Date Added» no tiene rama y ordena por título. El orden por puntuación reordena al añadir páginas. Si un filtro deja pocas filas, no hay scroll y no se cargan más páginas: el resultado parece completo y no lo es. El Quality Report y los contadores de Auto-Fix usan filas cargadas; la tira de estadísticas usa `get_metadata_stats` con otra fórmula: dos «completeness» distintos en pantalla.
- **Evidencia:** `MetadataView.vue:2092-2152, 2170-2177, 2384-2399, 3288-3308` frente a `123-134`.
- **Arreglo:** filtros y orden en servidor con `query_library`; todos los recuentos del servidor.

### PL-14 · El filtro «Missing metadata» se corta en 100 y devuelve filas rotas
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** `get_tracks_needing_metadata` limita a 100; su `LEFT JOIN track_sources` sin `GROUP BY` repite la misma pista (claves duplicadas en la lista virtual, total inflado); devuelve `file_path`/`download_status` NULL y usa rol `'main'` (artista desconocido). Define «missing» como «sin MBID» y la vista además filtra `issues > 2`.
- **Evidencia:** `metadata.rs:388-450`; `MetadataView.vue:1769-1778, 2116-2117`.
- **Arreglo:** `query_library` con un predicado «missing» en servidor y una fila por pista.

### PL-15 · «Fix Common Issues» estropea nombres y puede aplicarse a toda la lista
- **Vista:** Metadata · **Severidad:** mayor
- **Qué falla:** «Capitalize artist names» (activo por defecto) convierte `BJÖRK` en `BjÖRk`, `AC/DC` en `Ac/Dc`, `deadmau5` en `Deadmau5`, y además dispara PL-01. «Standardize feat.» deja «feat.. X». La expresión de títulos basura quita «(Official Remix)», «(Video Edit)», «(Audio Mix)». El panel sigue abierto si se vacía la selección y «Apply Fixes» escribe en toda la lista filtrada sin confirmar. (Comprobado con node por el revisor.)
- **Evidencia:** `MetadataView.vue:2538-2584`; panel en 97.
- **Arreglo:** mayúsculas con Unicode y respetar nombres estilizados, arreglar la regex de `ft.`, acotar la de basura, exigir selección y vista previa del cambio.

### PL-16 · Los errores de AcoustID se ocultan tras «Could not identify track»
- **Vista:** Metadata · **Severidad:** menor
- **Qué falla:** el puente devuelve `{success:false, error}` sin lanzar; `identifyAudio` ignora `error`.
- **Evidencia:** `metadata.ts:489-492`; `bridges/client.rs:164-192`; `scripts/fingerprint_bridge.py:100-150`.
- **Arreglo:** lanzar `envelope.error` cuando `success` es false.

### PL-17 · Acciones de la barra de selección que ignoran la selección
- **Vista:** Metadata · **Severidad:** menor
- **Qué falla:** Fetch Art, Reconcile MB y Fetch Tags corren sobre toda la biblioteca (Fetch Art hasta 100 álbumes); «Find All Missing» se corta en 100; «Fix Selected» se habilita según filas cargadas; AcoustID en lote para en 25 sin decirlo.
- **Evidencia:** `MetadataView.vue:101-108, 264-266, 2414, 2495-2527`.
- **Arreglo:** limitarlas a la selección, o sacarlas de esa barra y rotularlas como de toda la biblioteca con sus límites reales.

### PL-18 · Los campos no se pueden vaciar y el total de «Track #» se pierde
- **Vista:** Metadata · **Severidad:** menor
- **Qué falla:** vacío se envía como `undefined` y el backend lo salta: Genre, ISRC, Year, BPM, Key y MBID no se pueden borrar; el guardado dice éxito y el campo vuelve. BPM 0 no se puede poner. «Track #»/«Disc #» sugieren «3 / 12» pero `parseInt` se queda con el primero. En File Tags tampoco se puede quitar una etiqueta.
- **Evidencia:** `MetadataView.vue:1567-1572, 2866-2875`; escritor de tags (`is_valid_tag_val`).
- **Arreglo:** enviar `null` explícito para vaciar; campos separados número/total.

### PL-19 · Escribir rápido en la búsqueda deja resultados de la consulta anterior
- **Vista:** Metadata · **Severidad:** menor
- **Qué falla:** `loadTracks` sale si ya hay una carga en curso, así que la recarga de la búsqueda (250 ms) se pierde.
- **Evidencia:** `MetadataView.vue:1811-1814, 2193-2202`.
- **Arreglo:** usar el guard de secuencia de `useTrackBrowser` o encolar una recarga final.

### PL-46 · Acciones de File Tags ofrecidas donde solo pueden fallar
- **Vista:** Metadata · **Severidad:** menor
- **Qué falla:** «Read file tags» y «Review country/region» activos en pistas solo de streaming (error en español). «Write to file» se ofrece para MP3/M4A leídos con ffprobe, que la propia ayuda llama solo lectura. «Compare Sources» dice «File Tags (FLAC)» y busca claves FLAC; con otros contenedores salen diferencias falsas.
- **Evidencia:** `MetadataView.vue:837-898, 3336-3348`; `tags.rs:59-61, 241-260`.
- **Arreglo:** desactivarlas sin `filePath`, ocultar Write fuera de FLAC, mapear claves por contenedor.

### PL-47 · Texto en español en Metadata
- **Vista:** Metadata · **Severidad:** menor
- **Qué falla:** errores del backend mostrados tal cual («El track N no tiene archivo local descargado», «No se pudo leer el archivo FLAC», «La reparación de país/región solo admite FLAC», «No se pudo ejecutar ffprobe», «El artista no puede llamarse…»). El modal incrusta `EdicionesDePista`, entero en español («Ediciones», «Confirmar», «Descartar», «Cargando…»).
- **Evidencia:** `tags.rs:42-45, 67, 120-130, 448-452`; `metadata.rs:101`; `EdicionesDePista.vue:10-64`.
- **Arreglo:** traducir los mensajes de cara al usuario y el componente.
- **Entre vistas:** igual en reproductores (PL-30).

### PL-48 · Los fallos de guardado pierden el mensaje del backend
- **Vista:** Metadata · **Severidad:** menor
- **Qué falla:** «Failed to save metadata», «Failed to save album art», «Failed to enrich metadata» y «Batch edit failed» descartan el texto del error, así que «Copy full message» no tiene qué copiar. Los fallos por pista en lote solo se cuentan.
- **Evidencia:** `MetadataView.vue:2849-2850, 2882-2884, 2978-2980, 3108-3110, 3124-3126`.
- **Arreglo:** pasar `error.message` al aviso persistente.

### PL-49 · Guardar escribe el título de presentación en el título canónico
- **Vista:** Metadata · **Severidad:** menor (confianza media)
- **Qué falla:** el formulario carga `display_title || title` y guarda en `tracks.title`; en pistas desambiguadas (0056) el título de edición pasa a ser el canónico.
- **Evidencia:** `MetadataView.vue:1721, 2700, 2863`.
- **Arreglo:** editar `title` y `display_title` por separado.

### PL-50 · La escritura manual de tags no toma el bloqueo del archivo
- **Vista:** Metadata (backend) · **Severidad:** menor (confianza media, carrera no reproducida)
- **Qué falla:** `write_track_tags` y `apply_country_tag_repair` reescriben el FLAC sin el gestor de concurrencia que usan el enriquecimiento y las descargas.
- **Evidencia:** `tags.rs:241-290, 368-420`.
- **Arreglo:** tomar el mismo bloqueo por archivo/pista.

### PL-51 · El ajuste «Enable AcoustID» no lo lee nadie
- **Vista:** Metadata / Settings · **Severidad:** menor
- **Qué falla:** `enable_acoustid` se guarda pero ningún código lo consulta; las acciones de AcoustID corren igual. Puede solaparse con #886.
- **Evidencia:** solo aparece en `settings_defaults.rs`, `models.rs`, `settings.rs`.
- **Arreglo:** comprobarlo antes de identificar (arreglar, no quitar).

### PL-52 · Valores largos que desbordan o no se pueden leer
- **Vista:** Metadata · **Severidad:** pulido
- **Qué falla:** el título del editor no tiene `min-w-0`/`break-words` (CJK o cadenas sin espacios se salen); la ruta del archivo se corta sin tooltip ni copiar; la barra de selección no hace `flex-wrap`; la lista solo muestra el artista principal.
- **Evidencia:** `MetadataView.vue:93-117, 513-515, 823`.
- **Arreglo:** `min-w-0 break-words`, `:title` y copiar en la ruta, `flex-wrap`.

### PL-53 · Diferencias con el sistema de diseño en Metadata
- **Vista:** Metadata · **Severidad:** pulido
- **Qué falla:** filas Compact de 50 px (objetivo aprobado 38 px; Library usa 40); barra de scroll con `rgba(128,128,128,…)` fijo; «Low quality (<70%)» usa el icono de calidad de audio pero mide la puntuación de metadatos; 64 iconos `material-symbols` sueltos en vez de `AppIcon`.
- **Evidencia:** `design/system.ts:17,24`; `MetadataView.vue:1591, 3443-3449`.

---

## Reproductores y cola

### PL-20 · «Repeat one» no repite si hay pistas en la cola ✔
- **Vista:** motor (se ve en ambos reproductores) · **Severidad:** mayor
- **Qué falla:** al acabar una pista, el backend reproduce la cabeza de la cola antes de mirar el modo; `one` solo repite cuando la cola está vacía. Con un álbum o playlist sonando, el botón «Repeat one» no hace nada. El chip «Up next» también muestra `queue[0]`.
- **Evidencia:** `src-tauri/src/services/playback_advance.rs:165-188` (el comentario lo dice: «`one` sólo repite cuando la cola se agotó»).
- **Arreglo:** en `decide_auto_advance`, comprobar `repeat == "one"` primero; el Next manual sigue saltando. El precargado gapless no debe encadenar la siguiente con repeat one.
- **Entre vistas:** MPRIS y bandeja siguen la misma decisión.

### PL-21 · Shuffle solo baraja la primera ventana de «Play from here»
- **Vista:** cola · **Severidad:** mayor
- **Qué falla:** `replaceQueueAndPlay` baraja solo la primera ventana; `topUpFromFeeder` añade las siguientes páginas al final en el orden de la consulta, aunque shuffle esté activo. En una biblioteca grande el aleatorio pasa a secuencial tras la primera ventana.
- **Evidencia:** `ui/src/composables/usePlayer.ts:1426`, `410-438` (línea 433).
- **Arreglo:** barajar cada ventana entrante con shuffle activo y persistir con `playbackQueueReorder`; para aleatorio de toda la biblioteca, orden aleatorio desde el backend.

### PL-22 · Pistas del catálogo muestran «Provider item 123456…» tras un avance automático o al reiniciar
- **Vista:** mini reproductor / pantalla completa · **Severidad:** mayor
- **Qué falla:** en el avance desde el backend se encuentra `knownTrack` (con título, artista y portada) pero se usa `providerProjection(nextEntry)`, que lo ignora. Mini reproductor, pantalla completa, MPRIS y el tinte Camaleón muestran «Provider item <id>» sin artista ni portada. Al reiniciar pasa lo mismo con la pista actual del catálogo. (No es el placeholder ya conocido de la cola: es la pista actual.)
- **Evidencia:** `usePlayer.ts:798-799`, `848-853`, `181-189`, `1712`.
- **Arreglo:** `knownTrack ?? providerProjection(nextEntry)` y guardar los datos de presentación de las entradas de catálogo.

### PL-23 · «Previous» cambia la UI antes de cargar; si la carga falla, UI y audio no coinciden
- **Vista:** motor · **Severidad:** mayor
- **Qué falla:** `previous()` cambia `currentEntry`, cola e historial y los guarda en el backend antes de `resolveAndPlay`, cuyo resultado ignora. Si la carga falla (sin red, sin fuente), el motor sigue con la pista anterior: la UI muestra título, portada y letras de otra pista sobre el audio que suena.
- **Evidencia:** `usePlayer.ts:1480-1520`; `src-tauri/src/services/playback_session.rs:594-608`.
- **Arreglo:** cambiar el estado solo tras `'played'`, como ya hace `advanceFromHead`, o deshacer al fallar.

### PL-24 · Pulsar Next varias veces seguidas salta solo una pista
- **Vista:** motor (botones, Ctrl+→, teclas multimedia) · **Severidad:** mayor
- **Qué falla:** `advanceFromHead` toma siempre `queue[0]` y lo quita solo cuando carga. Cada pulsación durante la carga cancela la anterior y vuelve a cargar la misma cabeza: N pulsaciones = 1 salto y N descargas del stream. No hay audio equivocado (los tickets del backend lo evitan).
- **Evidencia:** `usePlayer.ts:1012-1046` (1014), `1474-1478`.
- **Arreglo:** contador de saltos pendientes, o quitar la cabeza en el Next manual y reponerla si falla.

### PL-25 · La pantalla completa de la ventana se queda activa al cerrar el reproductor ✔
- **Vista:** pantalla completa · **Severidad:** mayor
- **Qué falla:** el único control de pantalla completa de ventana está dentro del reproductor. Escape cierra el reproductor (no sale de pantalla completa), igual que «Back to Library» y los enlaces de artista/álbum. La ventana queda a pantalla completa sin forma de salir: no hay F11 ni otra llamada a `setFullscreen`. El icono no se actualiza si el gestor de ventanas cambia el estado.
- **Evidencia:** `FullscreenPlayer.vue:1529-1547`, `1549-1554`; `setFullscreen` solo en `FullscreenPlayer.vue:1536`.
- **Arreglo:** salir de pantalla completa al cerrar (o que el primer Escape salga de ella), F11 global, y escuchar el evento de la ventana para el icono.

### PL-26 · Los avisos quedan detrás del reproductor de pantalla completa ✔
- **Vista:** pantalla completa · **Severidad:** mayor
- **Qué falla:** el reproductor usa `z-[200]` fijo; los avisos usan `--z-toast` = 100. Con el reproductor abierto no se ven «Playback stopped», «Skipped N tracks» ni «Could not continue to the next track»; los informativos se cierran solos sin verse. El 200 no está en la escala de tokens (modal 60, toast 100, dialog 300).
- **Evidencia:** `FullscreenPlayer.vue:15`; `ToastNotifications.vue:239-243`; `ui/src/styles/tokens.css:85-87`.
- **Arreglo:** un token de capa para el reproductor entre modal y toast (p. ej. 90).
- **Entre vistas:** revisar paleta de comandos (Ctrl+K), modal de búsqueda y hoja de atajos sobre el reproductor.

### PL-27 · La calidad de un archivo descargado muestra la de la mejor fuente de streaming
- **Vista:** pantalla completa · **Severidad:** mayor
- **Qué falla:** en reproducción local, `qualityBadge` usa `metadata.sources[0]` (ordenado por `quality_score DESC`) antes que el formato del archivo. Un FLAC 16/44.1 o un MP3 con fuente Qobuz 24/192 muestra «FLAC · 24-bit / 192kHz» en dorado con el logo de Qobuz.
- **Evidencia:** `FullscreenPlayer.vue:1199-1225` (1203 frente a 1215), `1259`; `src-tauri/src/commands/library.rs:220`.
- **Arreglo:** sin stream y con `file_format`, mostrar el formato del archivo con «Local file»; las fuentes solo si no hay archivo.
- **Entre vistas:** el dock de ventana estrecha repite la insignia (`FullscreenPlayer.vue:781-789`).

### PL-28 · Botón de reproducción de pantalla completa sin estados de carga, búfer o error ✔
- **Vista:** pantalla completa · **Severidad:** menor
- **Qué falla:** el mini reproductor muestra spinner, «Source unavailable» o icono de error; el de pantalla completa solo alterna play/pause.
- **Evidencia:** `FullscreenPlayer.vue:838-848` frente a `SidebarPlayerDock.vue:69-88`.
- **Arreglo:** reutilizar el mismo `statusView`.

### PL-29 · Tras un Next/Prev fallido en streaming, la pista vieja sigue y la UI se congela con error
- **Vista:** mini reproductor / motor · **Severidad:** menor (confianza media)
- **Qué falla:** el backend sube `seq` antes de que el nuevo stream esté listo y cancela el anterior; si falla, el motor sigue con la vieja pero sus ticks llevan el `seq` nuevo, que la UI descarta: barra y tiempo congelados con audio. El error no se limpia con los ticks, y el botón sigue diciendo «Playback error».
- **Evidencia:** `playback_session.rs:617-630`, `903-920`; `usePlayer.ts:336-340`, `609-633`.
- **Arreglo:** que el backend devuelva el `seq` vivo al fallar y limpiar `error` con un tick `playing`.

### PL-30 · Texto en español en los reproductores
- **Vista:** reproductores · **Severidad:** menor
- **Qué falla:** chip «por metadatos»; tooltip «Streaming desde … · calidad obtenida (stream verificado)»; error «La entrada no tiene metadatos para reproducir»; errores del backend en el tooltip y en el aviso («El buffer dejó de avanzar…», «Tiempo de espera agotado…»). Efecto: `UNAVAILABLE_PATTERN` no reconoce «El buffer dejó de avanzar», así que un corte de red sale como «Playback error» genérico.
- **Evidencia:** `FullscreenPlayer.vue:1237, 1239, 1241, 1248`; `usePlayer.ts:956`; `playback_session.rs:86-94, 915, 919`; `playerPlaybackStatus.ts:39-40`.
- **Arreglo:** traducir y mapear errores del backend a códigos en la frontera IPC.

### PL-31 · Escape cierra el reproductor cuando solo debía cerrar una capa encima
- **Vista:** pantalla completa / cola · **Severidad:** menor
- **Qué falla:** `handleKeydown` cierra con cualquier Escape sin mirar `defaultPrevented`; cerrar el menú contextual de la cola o la hoja de atajos con Esc cierra también el reproductor.
- **Evidencia:** `FullscreenPlayer.vue:593`, `1549-1554`; `useKeyboardShortcuts.ts:161`.
- **Arreglo:** salir antes si `e.defaultPrevented` o hay menú abierto.

### PL-32 · El volumen no responde mientras está en silencio
- **Vista:** pantalla completa · **Severidad:** menor
- **Qué falla:** con mute, mover el control cambia `volume` pero mantiene `muted`: no suena nada. El atajo de teclado sí quita el silencio. Cada movimiento manda dos IPC.
- **Evidencia:** `FullscreenPlayer.vue:886, 1318-1321`; `usePlayer.ts:1607-1621`.
- **Arreglo:** quitar mute al subir el volumen y limitar la escritura persistente.

### PL-33 · Repeat-one de una pista parpadea a «Nothing playing» y cierra la tarjeta de letras fijada
- **Vista:** mini reproductor / pantalla completa · **Severidad:** menor
- **Qué falla:** al repetir, `knownTrack` no busca en `currentEntry`; `current` queda null hasta que llegan los metadatos. El mini reproductor pasa un instante a reposo y su watcher cierra la tarjeta de letras en cada vuelta (rompe «fija hasta cerrarla»); parpadea el tinte.
- **Evidencia:** `usePlayer.ts:798-799, 854-859`; `SidebarPlayerDock.vue:156-158`.
- **Arreglo:** buscar también en la entrada actual.

### PL-34 · El botón de letras del mini reproductor no da respuesta sin letras o mientras busca
- **Vista:** mini reproductor · **Severidad:** menor
- **Qué falla:** la tarjeta solo se pinta con `open && hasLyrics`; el botón pasa a «Hide lyrics» y no aparece nada. Igual al cambiar a una pista sin letras con la tarjeta fijada.
- **Evidencia:** `SidebarLyricsPeek.vue:51-52`; `SidebarPlayerDock.vue:47-58, 148-150`.
- **Arreglo:** estado compacto «Searching for lyrics…» / «No lyrics for this track» dentro de la tarjeta.

### PL-35 · Pantalla completa sin nada sonando ofrece buscar letras con un botón que no hace nada
- **Vista:** pantalla completa · **Severidad:** menor
- **Qué falla:** se puede abrir sin pista; muestra «No lyrics available» con «Search for lyrics now», que sale sin hacer nada (`current` null). Transporte activo sin efecto.
- **Evidencia:** `FullscreenPlayer.vue:736-743, 1403-1406`.
- **Arreglo:** EmptyState «Nothing playing» con acción a Library y transporte desactivado.

### PL-54 · La barra de progreso busca en cada paso del arrastre; las flechas mueven 0.1 s
- **Vista:** reproductores · **Severidad:** menor
- **Qué falla:** `SeekBar` emite `seek` en `@input`: cada paso del arrastre llama a `player_seek` y persiste; en streaming provoca búferes; un tick puede devolver el mando atrás. Con la barra enfocada, ←/→ globales se saltan y el control nativo usa `step="0.1"`.
- **Evidencia:** `ui/src/components/ui/SeekBar.vue:13, 19, 50-53`; `usePlayer.ts:1583-1597`; `useKeyboardShortcuts.ts:129-136`.
- **Arreglo:** buscar al soltar (`change`) y paso de 5 s con teclado.

### PL-55 · Tocar una fila de la cola con shuffle pierde el orden original
- **Vista:** cola · **Severidad:** menor
- **Qué falla:** «Play now» es `moveEntry(id, 0)` + `next()`, y `moveEntry` reescribe `baseOrder` como si fuera un reordenado manual; al quitar shuffle no vuelve el orden original.
- **Evidencia:** `FullscreenPlayer.vue:986-989`; `usePlayer.ts:1461-1472`.
- **Arreglo:** `playEntryNow(id)` que cargue la entrada sin tocar `baseOrder`.

### PL-56 · La cola solo funciona con ratón; botones con etiquetas fijas
- **Vista:** cola / pantalla completa · **Severidad:** menor (nuevo respecto a #882)
- **Qué falla:** filas `div` sin `tabindex`, rol ni teclas: «Play now», selección, reordenar y menú no llegan por teclado. Pestañas con `role="tab"` sin paneles ni flechas. Mute siempre «Mute» sin `aria-pressed`; Repeat siempre «Repeat mode».
- **Evidencia:** `FullscreenPlayer.vue:529-552, 586-603, 63-133, 873, 817`.
- **Arreglo:** listbox con Enter/Espacio/Supr/Shift+F10, foco itinerante en pestañas, etiquetas dinámicas.

### PL-57 · Diferencias con el sistema de diseño en mini reproductor y cola
- **Vista:** mini reproductor / cola · **Severidad:** pulido
- **Qué falla:** iconos `material-symbols` sueltos en vez de `AppIcon`; tamaños en px (`text-[10px]`…`[13px]`) en vez de tokens de tipo; filas de cola fijas a 56 px (Compact no les afecta); menú de cola con `shadow-xl` y `rounded-[12px]` propios; relojes sin horas (75 min = «75:12»).
- **Evidencia:** `SidebarPlayerDock.vue:43, 57, 67, 85, 97`; `FullscreenPlayer.vue:589, 943, 1311-1316`.
- **Arreglo:** `AppIcon`, tokens, altura desde `--density-row-height`, popover compartido, `formatDurationLabel`.

---

## Lyrics

### PL-36 · La vista sincronizada de Lyrics sigue la pista que suena, no la seleccionada ✔
- **Vista:** Lyrics · **Severidad:** mayor
- **Qué falla:** línea activa, scroll, tiempo y barra leen `player.positionSec` sin comprobar que suena la pista seleccionada. Tocar una línea o mover la barra busca en la pista **que suena** con los tiempos de la seleccionada. El editor de sincronía marca tiempos con ese mismo reloj.
- **Evidencia:** `ui/src/views/LyricsView.vue:1338, 1624-1627, 1643-1653, 1699-1708, 3115-3119`.
- **Pasos:** reproducir A, seleccionar B (sincronizada): B se resalta con el reloj de A; tocar una línea de B mueve A.
- **Arreglo:** condicionar a `playerTrackId === selectedTrackId`; si no, «Play this track to sync» y que tocar una línea reproduzca B.

### PL-37 · La vista elige el formato por el `lyrics_type` viejo de la biblioteca y queda en blanco
- **Vista:** Lyrics · **Severidad:** mayor
- **Qué falla:** el estado viene de la fila de Library; el texto solo se parsea si `format === 'lrc'`. En blanco: TTML sincronizado, tras fijar una versión plana sobre una sincronizada, instrumentales, y tras pasar letras planas por el editor de sincronía.
- **Evidencia:** `LyricsView.vue:523, 542, 566-569, 1587, 1595-1609, 3028-3030, 3307-3311`.
- **Arreglo:** derivar la vista de `buildLyricsDocument(activeLyrics)`, el mismo modelo del reproductor (idealmente con `LyricsPane`).

### PL-38 · Carrera al cambiar de selección: las letras de otra pista se muestran y se pueden guardar en la nueva
- **Vista:** Lyrics · **Severidad:** mayor (confianza media-alta)
- **Qué falla:** `loadTrackLyrics` asigna `currentLyrics`/`editableLyrics` tras `await` sin comprobar que la selección sigue igual, y corre dos veces por clic. Edit, Export, Delete y Save usan `currentLyrics`; `saveLyricsEdit` escribe en la pista seleccionada.
- **Evidencia:** `LyricsView.vue:1566-1570, 1811-1840, 2240-2242, 2284-2310`.
- **Pasos:** seleccionar una pista descargada sin letras (sondeo de disco lento) y enseguida otra.
- **Arreglo:** token de secuencia, limpiar al cambiar y quitar la llamada duplicada.

### PL-39 · Guardar conserva el `format` y `sync_level` viejos
- **Vista:** Lyrics (y la insignia en todas) · **Severidad:** mayor
- **Qué falla:** letras planas sincronizadas en el editor se guardan como `sync_level 'none'` (insignia «Plain», panel en blanco); palabra re-sincronizada a línea mantiene `'word'`. El modo visual reescribe el texto y quita `[ar:]`, `[offset:]` y las líneas en blanco entre estrofas.
- **Evidencia:** `LyricsView.vue:2152-2169, 2291, 2301, 2307, 3236-3243`; `src-tauri/src/commands/lyrics.rs:1328-1346`.
- **Arreglo:** derivar formato y nivel del contenido guardado; conservar cabeceras y líneas vacías.

### PL-40 · Guardar en el editor de sincronía borra las líneas no marcadas
- **Vista:** Lyrics · **Severidad:** mayor (el texto sigue en Historial)
- **Qué falla:** el contenido se construye solo con `markedSyncEntries`. Con LRC por palabra, los `<mm:ss.xx>` quedan dentro del texto y «Shift all» no los mueve.
- **Evidencia:** `LyricsView.vue:3075-3081, 3097-3099, 3133-3139, 3227-3235`.
- **Arreglo:** conservar las no marcadas (o bloquear Save) y mover las marcas internas con la línea.

### PL-41 · Una edición manual puede perder frente a la versión del proveedor
- **Vista:** Lyrics (backend) y reproductores · **Severidad:** mayor (confianza media)
- **Qué falla:** se guarda con `source: 'manual'`; `'manual'` no está en la prioridad de fuentes (`i64::MAX`) y pierde el desempate con lrclib al mismo nivel. La pestaña muestra lo guardado; el reproductor y una nueva selección muestran la versión vieja.
- **Evidencia:** `LyricsView.vue:3241, 3244`; `src-tauri/src/services/lyrics_versions.rs:257-266, 815-845`.
- **Arreglo:** fijar automáticamente las ediciones manuales o darles la máxima prioridad.

### PL-42 · Reanudar o tocar la cola vuelve a pedir letras y sube el scroll arriba
- **Vista:** letras en pantalla completa y mini reproductor · **Severidad:** mayor
- **Qué falla:** `useNowPlayingPreload` vigila `[isPlaying ? current : null, queue[0]]`; pausa/reanudar o editar la cola relee `get_lyrics` y devuelve un objeto nuevo; `LyricsPane` pone `scrollTop = 0`. Se pierde la posición si el usuario se había desplazado. Al cambiar de pista hay un segundo reinicio.
- **Evidencia:** `ui/src/composables/useNowPlayingExtras.ts:87-108, 163-175`; `LyricsPane.vue:173-176`; `FullscreenPlayer.vue:1398-1402, 1558-1562`.
- **Arreglo:** vigilar la identidad del contenido (id + texto), no la del objeto.

### PL-43 · «Refresh lyrics» y «Search for lyrics now» no fuerzan una búsqueda
- **Vista:** letras en pantalla completa · **Severidad:** mayor
- **Qué falla:** con fila guardada solo relee `get_lyrics`; sin fila pasa por la caché negativa y puede no consultar ninguna fuente.
- **Evidencia:** `FullscreenPlayer.vue:736-743, 1473-1475`; `useNowPlayingExtras.ts:65-72`; `lyrics_negative_cache.rs:209-223`.
- **Arreglo:** camino con `force` que salte la caché negativa.

### PL-44 · Los modos de «Fetch Lyrics» en lote reescriben el nivel mínimo global, con el significado cambiado
- **Vista:** Lyrics · **Severidad:** mayor
- **Qué falla:** «Prefer synced» guarda mínimo `'line'` (rechaza planas: en realidad es «solo sincronizadas»); «Synced only» guarda `'word'` (rechaza las de línea). Queda guardado tras la corrida.
- **Evidencia:** `LyricsView.vue:2463-2476`.
- **Arreglo:** pasar el modo como parámetro de la corrida y corregir las etiquetas.

### PL-45 · Tras guardar, buscar o importar, una pista seleccionada más allá de las 500 primeras desaparece del panel
- **Vista:** Lyrics · **Severidad:** mayor
- **Qué falla:** `loadTracks()` deja solo la página 0; `currentTrack` queda null, la cabecera en blanco y el panel muestra el contenido crudo (LRC incluido). Se pierde el scroll.
- **Evidencia:** `LyricsView.vue:1574-1576, 1745-1751` (llamado desde 1830, 2025, 2316, 2411, 3248).
- **Arreglo:** refrescar la fila en su sitio. **Entre vistas:** mismo patrón que PL-11.

### PL-58 · El filtro del cliente descarta resultados de la búsqueda en servidor
- **Vista:** Lyrics · **Severidad:** mayor (defecto nuevo en el trabajo de búsqueda en servidor)
- **Qué falla:** `query_library` busca en título, artista o álbum, sin acentos; `filteredTracks` vuelve a filtrar por título y artista con `includes`, y quita coincidencias por álbum o por acento.
- **Evidencia:** `LyricsView.vue:34, 1477-1483, 1720-1739`.
- **Arreglo:** no filtrar texto en cliente con búsqueda en servidor activa.

### PL-59 · Se descartan los tiempos de fin de línea y palabra: no hay pausa instrumental y la última palabra se rellena durante todo el hueco
- **Vista:** backend de letras y reproductores · **Severidad:** mayor (tiempos erróneos)
- **Qué falla:** el LRC guardado nunca lleva marcas de fin aunque la fuente las tenga (KRC, Musixmatch `end_ms`, LyricsPlus `duration`; `to_lrc_string` solo escribe inicios). En la UI, la última palabra termina donde empieza la línea siguiente y el parser descarta una marca final vacía. Tras un solo de 20 s, la última palabra tarda 20 s en llenarse y no salen los puntos de pausa.
- **Evidencia:** `crates/syncify-lyrics-engine/src/sources/kugou.rs:83-100`, `musixmatch.rs:316-325`, `lyricsplus.rs:277, 364-369`, `client.rs:571-577`; `ui/src/utils/lyricsPresentation.ts:97-101, 128-136`; `ui/src/utils/lrcParser.ts:87, 158-162, 235-251`.
- **Arreglo:** escribir una marca `<fin>` final o una línea vacía de cierre, y que el parser la use como `endSec`. Relacionado con el «…» pendiente (#45), pero es distinto.

### PL-60 · El recuento «N tracks» de la cabecera es el de filas cargadas
- **Vista:** Lyrics · **Severidad:** menor
- **Evidencia:** `LyricsView.vue:11, 1750-1752` (`result.total` no se guarda).
- **Arreglo:** mostrar `result.total`.

### PL-61 · Las instrumentales salen distinto en cada vista: sin letras, «Plain» o «Unknown»
- **Vista:** todas · **Severidad:** menor
- **Qué falla:** el motor guarda `format 'instrumental'` (no está en el tipo TS). Pantalla completa: «No lyrics available» con botón de buscar. Lista de Lyrics: «Plain». Seleccionada: «Unknown» y párrafo vacío. El diálogo de búsqueda las guarda como `[Instrumental]` plano.
- **Evidencia:** `commands/lyrics.rs:701`; `ui/src/api/types/lyrics.ts:34`; `FullscreenPlayer.vue:736-743`; `lyrics_versions.rs:928`; `ui/src/utils/lyricsType.ts:48`; `LyricsView.vue:2386-2393`.
- **Arreglo:** un único estado «Instrumental» en todas las vistas.

### PL-62 · Las etiquetas de tipo de sincronía se contradicen entre vistas
- **Vista:** entre vistas · **Severidad:** menor
- **Qué falla:** la insignia dice «Synced» para palabra/sílaba y «Timed» para línea; el filtro «Synced» incluye línea; el diálogo llama «Synced» a línea; las estadísticas cuentan cualquier versión, no la activa; el tooltip del reproductor dice «Synchronized (LRC)» / «Karaoke (word)»; la pestaña usa `sync_level` guardado y el reproductor la calidad derivada del contenido; las pistas de catálogo siempre salen `'line'`.
- **Evidencia:** `lyricsType.ts`; `LyricsView.vue:640, 1486-1487, 3308`; `commands/lyrics.rs:950-952`; `FullscreenPlayer.vue:1177-1183`; `useNowPlayingExtras.ts:48-63`.
- **Arreglo:** un solo juego (Plain / Line / Word / Syllable) desde una función, alimentada por el contenido.

### PL-63 · Un segundo diálogo «Lyrics Sources» duplica Settings > Lyrics con valores incompatibles
- **Vista:** Lyrics · **Severidad:** menor
- **Qué falla:** idiomas `''/en/es/any` frente a `original/en/match/multi`; reintentos `always` frente a `hourly`; valores por defecto distintos. Un valor guardado en uno sale en blanco en el otro y se pisa. Va contra la decisión de que el ajuste de Lyrics sea un atajo a Settings.
- **Evidencia:** `LyricsView.vue:878-883, 906, 2902-2904`; `useLyricsSettings.ts:33-35, 197-202`.
- **Arreglo:** que el botón lleve a Settings > Lyrics (manteniendo todas las opciones allí).

### PL-64 · El Quality Report de letras cuenta versiones, no pistas, y tiene tope
- **Vista:** Lyrics · **Severidad:** menor
- **Evidencia:** `commands/lyrics.rs:839-847`; `LyricsView.vue:1800, 2753, 2776-2790`.
- **Arreglo:** agregar en el backend sobre la versión activa de cada pista.

### PL-65 · Letras de derecha a izquierda alineadas y rellenadas al revés
- **Vista:** reproductores y Lyrics · **Severidad:** menor
- **Qué falla:** `text-align: left`, `transform-origin: left`, degradado a `90deg` fijo, sin `dir`. Árabe o hebreo quedan a la izquierda y el karaoke se llena contra el sentido de lectura.
- **Evidencia:** `LyricsPane.vue:54-55, 71-73, 274, 283, 357-361`.
- **Arreglo:** `dir="auto"` por línea, `text-align: start` y dirección del degradado según el texto.

### PL-66 · La etiqueta LRC `[offset:]` se conserva pero no se aplica
- **Vista:** reproductores y Lyrics · **Severidad:** menor
- **Evidencia:** `crates/syncify-lyrics-domain/src/header.rs:45, 556-561`; `lrcParser.ts:117-192`; `LyricsView.vue:1372-1393`.
- **Arreglo:** aplicarla en los parsers o normalizar los tiempos al importar.

### PL-67 · Con dos líneas en el mismo instante, la primera nunca está activa
- **Vista:** reproductores · **Severidad:** menor
- **Evidencia:** `lyricsPresentation.ts:145-152`.
- **Arreglo:** tratar las líneas con el mismo inicio como un grupo activo.

### PL-68 · El relleno vertical de la tarjeta del mini reproductor depende del ancho
- **Vista:** mini reproductor · **Severidad:** pulido (confianza media)
- **Qué falla:** `padding: 42% …` toma el porcentaje del ancho; con la tarjeta a su alto máximo en una barra estrecha, las primeras líneas no llegan al centro.
- **Evidencia:** `LyricsPane.vue:457-459`; `SidebarLyricsPeek.vue:82`.
- **Arreglo:** usar unidades de contenedor por alto.

### PL-69 · Controles sin estilo o simulados en Lyrics
- **Vista:** Lyrics · **Severidad:** pulido
- **Qué falla:** inputs del editor de tokens sin tokens de superficie; el editor no valida el orden de las marcas (el reproductor cae en silencio a resaltado por línea); la «forma de onda» del editor de sincronía son senos inventados; líneas LRC vacías salen como «…» clicables; botones `bg-info` que pasan a acento al pasar el ratón; barra de scroll gris fija.
- **Evidencia:** `LyricsView.vue:98, 423-424, 560, 3072, 3376, 3381`; `ui/src/api/lyricTokens.ts:46-58`.
- **Arreglo:** tokens, validar el orden y rotular la onda como decorativa o quitarla en favor de una real.

---

## Comprobado y bien

- Todos los comandos que llaman `api/player.ts`, `api/playbackQueue.ts` y `api/lyrics.ts` existen en Rust y están registrados (`src-tauri/src/main.rs:1403-1425`). La excepción es `enrich_metadata` (PL-05).
- Respuestas fuera de orden: cada carga lleva `seq` y el backend rechaza cargas reemplazadas; no queda audio equivocado.
- Seek limitado a [0, duración]; Previous reinicia tras más de 3 s y va al historial antes de 3 s.
- Fin de cola: `player:queue-ended` y la recuperación de #48 funcionan; una URL de stream caducada se vuelve a resolver una vez antes de dar error.
- La animación compartida mini→pantalla completa tiene tiempo de seguridad: cerrar o cambiar de pista a mitad no deja nada oculto ni fantasmas.
- Atrapado de foco en el reproductor con retorno al cerrar; títulos largos truncados con tooltip; enlaces de artista/álbum solo con ids reales.
- Letras: sin letras de la pista anterior al cambiar (claves por pista y deduplicación); un solo bucle de animación; clic para buscar en líneas y palabras; scroll automático que se pausa con rueda, toque y teclado y vuelve a los 4 s; movimiento reducido respetado; líneas largas con `overflow-wrap: anywhere`; CJK por carácter; marcas fuera de orden ordenadas.
- Metadata: filtro con la tarjeta estándar `FilterBar`; estados de carga, vacío y vacío por filtro; botones de guardar desactivados mientras guardan; el escritor FLAC solo toca lo que recibe y lo relee; reparación de país/región bien conectada; enlace «Show metadata» que pagina hasta encontrar la pista.
- No hay clases grises antiguas en `MetadataView` ni `MetadataEditModal`; el texto propio de las tres pestañas está en inglés (el español llega de backend y de `EdicionesDePista`).

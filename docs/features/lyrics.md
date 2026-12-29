# Letras

> **Idioma:** español. Los títulos de sección van en inglés y el cuerpo sigue
> en español; no hay traducción de este documento. El índice que marca su
> estado está en `docs/README.en.md`.

**Estado de revisión:** 2026-11-26 — alta del documento al cerrar LY16 (#194),
contrastado contra el árbol de `dev` en `21b968b`. Describe lo que el motor,
las rutas de adquisición, el almacenamiento y el reproductor **hacen hoy**; el
modelo de versiones con pin de ADR-0018 todavía no está implementado y se
declara como tal en §9. La evidencia de red de las Fuentes no se re-ejecutó en
esta revisión: se cita la del spike LY00 (`docs/LYRICS_PROVIDER_MATRIX.md` §4,
2026-11-14) y se mantienen sus límites. Sin sesión gráfica real ni red viva.

**Último cambio:** 2026-12-29 — voces y coros (ADR-0031), saneado único y tiempos
coherentes (§2.8), motivo por Fuente también en las descargas (§2.5) y limpieza
de lo ya guardado (§2.10). Antes, 2026-12-24 — cierre de LY16 (#194): el auto-fetch y los
reintentos (#190, #191) están en el árbol desde #761; el barrido informa de
cuántas pistas quedan en Ajustes → Letras y §9 deja solo lo que falta. Antes,
2026-12-23 — reglas del dueño para elegir y limpiar la letra
(ADR-0027 §3 y §4, #852): coincidencia y texto sin censura en la elección
(§2.3), cabeceras, descensura y pausas (§2.8), karaoke e instrumentales (§2.9).
Probado con fixtures, sin red viva. Antes, 2026-12-19 — maximización de cobertura por sílaba
(detección de sílabas en Kugou KRC, NetEase YRC y Spotify Color Lyrics,
reintento con título simplificado y álbum en LyricsPlus V2, y carga de
credenciales cifradas desde SQLite para Spotify/Musixmatch). Antes,
2026-12-11 — #792: la cascada automática pasa a perseguir la
calidad (§2.3), el idioma por defecto es `original` (§2.4), las Fuentes sin
camino público no se contactan (§2.2) y la BD guarda la mejor versión
sincronizada con cualquier `storage_format` (§2.6). Evidencia de red de ese día
en `docs/LYRICS_PROVIDER_MATRIX.md` §4.4. Antes, 2026-11-26: LY16/#194 crea la
especificación de comportamiento y fija el estado real de cada pieza del flujo
LETRAS. Antes todavía:
decisiones en `docs/adr/0017-motor-de-letras-v2.md` y
`docs/adr/0018-modelo-de-versiones-de-letras.md`; catálogo y evidencia en
`docs/LYRICS_PROVIDER_MATRIX.md`.

**Leer antes de modificar:** `docs/LYRICS_PROVIDER_MATRIX.md`,
`docs/adr/0017-motor-de-letras-v2.md`,
`docs/adr/0018-modelo-de-versiones-de-letras.md`, `GLOSSARY.md` (§Letras).

**Archivos core:**

- `crates/syncify-lyrics-engine/src/lib.rs` — frontera del motor v2 (un módulo
  por Fuente de letras, política, selección, pipeline y caché de identidad).
- `crates/syncify-lyrics-engine/src/client.rs` — despacho de las 13 Fuentes,
  política de contenido, cascada y búsqueda interactiva.
- `crates/syncify-lyrics-domain/src/selection.rs` — selección secuencial con
  mejora (módulo puro).
- `crates/syncify-lyrics-engine/src/config.rs` — `LyricsEngineConfig`,
  `LyricsSourceSetting` y `LYRICS_SOURCE_IDS`.
- `crates/syncify-lyrics-engine/src/failures.rs` — clasificación y redacción de
  fallos por Fuente para la caché negativa.
- `crates/syncify-lyrics-engine/src/flac.rs` — embargo y verificación de letras
  en FLAC.
- `crates/syncify-lyrics-engine/src/native.rs` — candidato nativo de Tidal.
- `crates/syncify-lyrics-engine/src/pipeline.rs` — integración con los
  pipelines de descarga y competición con el candidato nativo.
- `src-tauri/src/download/lyrics.rs` — fachada fina del núcleo: inyecta el
  cliente HTTP, el limitador global y el token de Apple Music.
- `src-tauri/src/commands/lyrics.rs` — comandos IPC: resolución, lectura,
  guardado, borrado, búsqueda, lotes, sonda local, cosecha y re-fetch karaoke.
- `crates/syncify-lyrics-domain/src/cleanup.rs` — saneado único de una letra,
  nueva o guardada.
- `src-tauri/src/services/lyrics_cleanup.rs` — limpieza de lo ya guardado.
- `src-tauri/src/services/lyrics_negative_cache.rs` — caché negativa persistente
  sobre `lyrics_resolution_failures`.
- `src-tauri/src/commands/settings.rs` — ajustes de Fuentes y configuración
  global; incluye `test_lyrics_provider`, que delega en la sonda del motor.
- `src-tauri/src/settings_defaults.rs` — defaults únicos de la configuración de
  letras y reset que invalida la caché negativa.
- `src-tauri/migrations/0013_lyrics_provider_settings.sql`,
  `src-tauri/migrations/0014_lyrics_config.sql`,
  `src-tauri/migrations/0100_lyrics_provider_catalog.sql` — catálogo y ajustes.
- `src-tauri/migrations/0098_lyrics_manual_deletion.sql` — Marcas de borrado y
  formatos restaurados.
- `src-tauri/migrations/0114_lyrics_resolution_failures.sql` — caché negativa.
- `ui/src/views/LyricsView.vue` — editor, historial de versiones almacenadas y
  diálogos de lote.
- `ui/src/views/settings/SettingsLyrics.vue` y
  `ui/src/composables/useLyricsSettings.ts` — ajustes de Fuentes y preferencias.
- `ui/src/components/player/FullscreenPlayer.vue` y
  `ui/src/utils/lrcParser.ts` — karaoke palabra a palabra en pantalla completa.
- `ui/src/api/lyrics.ts` y `ui/src/api/settings.ts` — únicos wrappers IPC de la
  UI para este dominio.

---

## 1. Vocabulario operativo

El vocabulario canónico está en `GLOSSARY.md` (§Letras). Resumen de los
términos que este documento usa con precisión:

- **Fuente de letras**: origen independiente identificado por `provider_id`
  (LRCLIB, Kugou, Apple Music TTML, …). No es un servicio de música.
- **Nivel de sincronía**: granularidad que garantiza una letra — por sílaba,
  por palabra, por línea o sin marcas. Ordena la calidad: más fino, mejor.
- **Enhanced LRC (ELRC)**: LRC con marcas de tiempo por palabra o sílaba dentro
  de la línea; es lo que permite el karaoke.
- **Sidecar**: fichero `.lrc` hermano del audio. Es una proyección de la letra
  guardada, no su almacén canónico.
- **Marca de borrado**: intención persistente del usuario de que una pista no
  tenga letra, por formato o completa. No es caché: solo una acción explícita
  la anula.
- **Caché negativa**: registro de que una Fuente no resolvió una pista, con
  motivo y caducidad. No es una Marca de borrado.
- **Sonda**: comprobación puntual de que una Fuente responde, sin resolver una
  letra.
- **Versión de letra / Pin de versión**: vocabulario del modelo de ADR-0018.
  La migración 0121 (#404) crea `lyrics_versions`, con varias versiones por
  (pista, Fuente, idioma, formato) y un Pin por pista; la lectura en unión y la
  regla de versión activa son #411 (§3.1).

## 2. Motor y resolución

### 2.1 Frontera

La lógica vive en dos crates:

- `syncify-lyrics-engine`: fetchers por Fuente, política de contenido,
  clasificación de fallos, caché de identidad en memoria, embargo FLAC,
  candidato nativo y servicio de integración.
- `syncify-lyrics-domain`: contrato puro (tipos de resolución, parseo de
  TTML/UltraStar/LRC, detección de nivel e idioma) y `native_candidate_wins`.
  No conoce Tauri, HTTP ni la base de datos.

`src-tauri/src/download/lyrics.rs` es la fachada fina: conecta el motor con el
cliente HTTP central, el limitador global de peticiones y la caché del token de
Apple Music mediante `EngineHooks`. Los comandos y los pipelines de descarga
consumen la fachada, no el crate directamente.

### 2.2 Catálogo y despacho

`LYRICS_SOURCE_IDS` declara 13 Fuentes y `fetch_source` despacha exactamente 13
brazos: no hay fetchers huérfanos ni ids sin brazo. El catálogo, el mecanismo de
cada Fuente, su credencial y la evidencia de red están en
`docs/LYRICS_PROVIDER_MATRIX.md` (§2–§4); este documento no los duplica.

`ordered_sources` retiene solo las Fuentes **habilitadas y presentes en el
catálogo** y las ordena por prioridad y luego por `provider_id`. Un id
desconocido en los ajustes se descarta y nunca se contacta. Tampoco se contacta
una Fuente de `UNAVAILABLE_SOURCES`
(`crates/syncify-lyrics-engine/src/config.rs`): hoy `apple_music_ttml` y
`ultrastar`, sin camino público (`docs/LYRICS_PROVIDER_MATRIX.md`, §4.4). Siguen
visibles y habilitadas en Ajustes, pero no cuestan tiempo por pista.

### 2.3 Cascada por calidad

La descarga automática (`fetch_all_sources`) persigue siempre la mejor
**calidad**: sílaba > palabra > línea > plano. Ya no se detiene en
`min_sync_level`: con el valor por defecto (`line`) la cascada paraba en LRCLIB
y las Fuentes de palabra y sílaba nunca se sondeaban (#792). La lógica pura vive
en `crates/syncify-lyrics-engine/src/quality.rs`:

- El orden de sondeo es el **techo** de cada Fuente (`source_best_quality`:
  sílaba para `apple_music_ttml`, `ultrastar` y `spotify_color`; palabra para
  `musixmatch_richsync`, `kugou`, `lyricsplus`, `qqmusic` y `netease_synced`;
  línea para `lrclib_synced`; plano el resto) y, dentro del mismo techo, la
  prioridad del usuario. El techo es una propiedad nominal de la Fuente, no
  se detecta del contenido: el paso de TTML a Enhanced LRC une las sílabas y
  pierde sus límites.
- Una candidata vale su **calidad entregada** (`delivered_quality`): una carga
  de palabra de una Fuente con techo de sílaba cuenta como sílaba; una Fuente
  que solo entrega líneas cuenta como línea y no detiene nada.
- Cada candidata lleva también su **porcentaje de coincidencia** con la pista
  (título, artista y duración que declara la Fuente,
  `crates/syncify-lyrics-domain/src/matching.rs`). Por debajo de 50 % se rechaza
  como letra de otra canción; por debajo de 70 % solo gana si no hay ninguna de
  confianza. Una Fuente que no dice de qué canción es la letra no se penaliza. Dos partes
  distintas de una canción («Pt. 1» y «Pt. 2») son canciones distintas.
- El orden de elección (`CandidateScore`) es: de confianza, calidad entregada,
  coincidencia exacta (90 % o más), **voces** (varios cantantes o coros,
  ADR-0031), texto **sin censura** (explícito, neutro,
  censurado) y, al final, la **prioridad del usuario**. Nunca manda el orden de
  sondeo. Una Fuente se salta cuando no puede ganar por calidad, coincidencia,
  censura ni prioridad (`QualitySelection::can_improve`). Un texto neutro (sin
  palabras tapadas ni explícitas) no obliga a seguir buscando uno explícito: casi
  siempre es que la canción no las lleva.
- Dentro de una Fuente que devuelve varios resultados se elige el que mejor
  coincide, no el primero.
- Solo se detiene antes de agotar la lista al obtener **sílaba** de la canción
  exacta y sin palabras tapadas. Si esa letra no distingue voces, se pregunta
  también a las Fuentes de sílaba que pueden traerlas (`unison`, `lyricsplus`).
- Una Fuente de letra plana entrega letra plana: no se le inventan tiempos.
- Tope de tiempo (`CASCADE_LIMITS`): 45 s de presupuesto total y 20 s por
  Fuente. Una Fuente colgada, o a la que no llega el turno sin que haya letra,
  se registra como fallo de esa Fuente (`… request
  timed out after Ns`, clasificado como `source_unavailable`) y no bloquea al
  resto; al agotar el presupuesto se conserva la mejor candidata ya obtenida.
- Las Fuentes con un fallo vigente en la caché negativa (§2.5) se registran como
  saltadas, en orden de prioridad, y el resto compite.
- Un error, rate-limit, rechazo de política o idioma de una Fuente solo la
  salta: nunca aborta la cascada. Sin candidatas, error.

`SequentialSelection` (`crates/syncify-lyrics-domain/src/selection.rs`) conserva
su contrato y sus tests, pero el motor ya no la usa.

La búsqueda interactiva (`search_all_providers`) comparte la política de
contenido e idioma y es el único consumidor de `min_sync_level`: mantiene el
filtro estricto y devuelve **todas** las candidatas aceptadas que alcanzan el
objetivo, no una sola.

### 2.4 Política de contenido e idioma

Antes de aceptar una candidata, el motor:

1. Rechaza placeholders (solo el título, o cabeceras de autoría sin contenido).
2. Aplica `preferred_language`: vacío, `original`, `any`, `match` o `multi` (sin
   distinguir mayúsculas) aceptan cualquier idioma; otro valor exige que la
   detección heurística coincida. El valor por defecto es `original`: el antiguo
   `en` descartaba como `policy_rejected` las letras de una biblioteca
   multilingüe. La migración
   `src-tauri/migrations/0150_lyrics_language_original_default.sql` lleva a
   `original` la fila que aún tuviera `en`, y no puede distinguirla de una
   elección deliberada de inglés (esa persona debe volver a elegirlo).
3. Ordena por calidad según §2.3; el nivel no se usa para descartar una
   candidata válida de la cascada automática, solo para elegir entre ellas.

### 2.5 Caché negativa persistente

`src-tauri/src/services/lyrics_negative_cache.rs` traduce los fallos que
devuelve el motor (que no conoce la base de datos) a la tabla
`lyrics_resolution_failures` (migración 0114):

- Al resolver, las Fuentes con un fallo **vigente** para esa pista se saltan.
- Un fallo nuevo se registra con caducidad; un fallo repetido refresca la fila.
- La caducidad sigue `retry_frequency`: `always` no suprime (`0 h`), `hourly`
  1 h, `daily` 24 h, `weekly` y los valores desconocidos 168 h (una semana).
- Un resultado positivo **no** se guarda aquí: limpia toda la evidencia
  negativa de la pista.
- Un fallo **temporal** (`rate_limited`, `source_unavailable`) no dice nada de la
  pista: solo aparta a la Fuente diez minutos, y el barrido la reintenta a las
  seis horas sin esperar a `retry_frequency`. Ese reintento salta las Fuentes con
  un «no hay» vigente. Un 404 es una respuesta (`not_found`), no un fallo temporal.
- Las **descargas** también anotan qué contestó cada Fuente
  (`DownloadLyricsAttempt`), cuando ya se sabe la pista. La caché de identidad en
  memoria olvida a los diez minutos un resultado vacío con fallos temporales.
- Una Marca de borrado vigente no se registra como fallo: la voluntad del
  usuario y la evidencia del proveedor no se mezclan.
- Si la lectura o la escritura de la caché falla, se registra un `warn` y la
  resolución continúa; la caché es derivada, no una puerta de corrección.
- Cambiar ajustes de Fuentes o el reset completo invalidan la caché
  (`clear_all`).

### 2.6 Persistencia de una resolución

`process_and_persist_resolution` (`src-tauri/src/commands/lyrics.rs`) es el
único punto que convierte una `LyricsResolution` en fila, sidecar y tag:

- Formato: palabra/línea → `lrc`; plana → `plain`; instrumental →
  `instrumental`.
- Contenido (`resolution_content`): una resolución sincronizada guarda siempre
  su **mejor versión sincronizada**: el Enhanced LRC si la carga trae palabra o
  sílaba, el LRC de línea si no, y solo cae al texto plano si no hay otra cosa.
  Esto vale con cualquier `storage_format`; el formato solo decide qué
  **ficheros** se escriben (§6).
- `sync_level`: palabra → `word`; línea → `line`; plano/instrumental → `none`.
- El idioma se detecta heurísticamente del contenido cuando hay texto.
- La escritura SQL está condicionada en el mismo `INSERT` por las Marcas de
  borrado: un formato marcado no se escribe aunque la resolución sea positiva.
- Con `file_path`, escribe el sidecar `.lrc` si la letra es sincronizada y
  embebe en FLAC con **re-lectura obligatoria**; si la verificación falla, la
  resolución se devuelve como error y no se persiste la fila.
- Un mutex de fichero serializa escrituras automáticas y borrados entre rutas.
- `ON CONFLICT(track_id, format)` mantiene la fila histórica y la misma
  observación se registra en `lyrics_versions` con su Fuente canónica e idioma
  (§3.1): las escrituras nuevas ya distinguen versión y la UI las lista y fija
  con Pin desde #439.

### 2.7 Entradas on-demand

| Comando | Qué hace | Respeta Marcas |
| :--- | :--- | :--- |
| `resolve_track_lyrics` | Resuelve con la configuración persistida; opcionalmente escribe sidecar/FLAC y persiste si hay `track_id` | Sí, antes de fichero y fila |
| `fetch_and_save_lyrics` | Adquisición automática de una pista: resuelve y guarda sin borrar Marcas | Sí, al guardar |
| `search_lyrics` | Búsqueda interactiva; devuelve todas las candidatas aceptadas | No escribe |
| `probe_track_lyrics` | Sonda **local**: tag FLAC embebido y sidecar `.lrc`/`.txt`; persiste lo hallado | Sí |
| `harvest_missing_lyrics` | Barrido local de pistas descargadas sin filas de letras | Sí |

`probe_track_lyrics` y `harvest_missing_lyrics` no hacen red: son la vía para
incorporar letras que ya estaban en disco. La cosecha es manual y limitada.

### 2.8 Limpieza de la letra elegida

`crates/syncify-lyrics-engine/src/refine.rs` aplica las funciones puras de
`syncify-lyrics-domain` a cada letra recién resuelta, venga de la Fuente que
venga. Los puntos 1 a 3 son el saneado (`cleanup.rs`), el mismo que usa la acción
de §2.10 con las letras ya guardadas.

1. **Entidades HTML**: `&apos;`, `&amp;#39;` y las demás pasan a su carácter.
2. **Cabeceras** (`song_header.rs`): fuera las líneas de título, artista y
   créditos del principio, también en las sincronizadas. Los tiempos del resto no
   se mueven.
   - «Título - Artista» cuenta aunque lleve paréntesis, «feat.» o una versión
     entre guiones, pero cada lado tiene que ser el nombre **entero**.
   - Un crédito es una etiqueta hecha solo de oficios («Mixing Engineer: X»,
     «录音师：X») o un aviso legal.
   - Una línea que no se reconoce se queda y no tapa los créditos que siguen; con
     dos ha empezado la canción y ya no se borra nada. «Boy: …» o «X - Y» solo son
     cabecera si justo debajo hay un crédito.
3. **Tiempos**: una línea con las palabras fuera de orden (más de 100 ms hacia
   atrás) pierde sus marcas de palabra. Con más de una de cada diez así, la letra
   pasa a ser por línea y compite como tal. Si la última línea empieza más de 8 s
   después del final del audio, los tiempos son de otra grabación: queda el texto.
   En los dos casos gana cualquier otra Fuente con buenos tiempos.
4. **Descensura** (`censorship.rs`): una palabra tapada (`f**k`, `****`, `[__]`)
   se rellena solo si otra Fuente trae la misma línea sin tapar y lo visible
   encaja. Nunca se adivina ni se usa diccionario; sin fuente que la traiga, la
   letra se queda como está. Si la mejor sigue tapada se consulta a las demás
   Fuentes solo por esas palabras.
5. **Pausas** (`pauses.rs`): en letra por palabra o sílaba, si tras acabar la
   última palabra pasan 5 s o más hasta la línea siguiente, se escribe una línea
   `[mm:ss.xx]…` en ese punto. El fin de la última palabra viaja como una marca
   final sin texto (`<mm:ss.xx>`). La copia plana no lleva los «…».

### 2.9 Karaoke e instrumentales

La versión se lee de los calificativos del título, o del campo de versión de
Qobuz y Tidal en una descarga (`recording.rs`):

- **Karaoke:** busca la letra de la original, con el artista que nombre el
  título («Originally Performed by …»). Conserva los tiempos solo si las
  duraciones difieren 2 s o menos; si no, o si la Fuente no dice la duración, la
  guarda como letra plana. Eso se decide antes de elegir: una por línea que
  dura lo mismo gana a una por sílaba de otra duración.
- **Instrumental:** no se contacta a ninguna Fuente ni se anota un fallo; la
  respuesta lleva `is_instrumental`.

### 2.10 Limpiar las letras guardadas

`clean_stored_lyrics` (`src-tauri/src/services/lyrics_cleanup.rs`) aplica el
saneado de §2.8 a lo ya guardado, sin red. Está en Lyrics → Quality Report
(«Clean saved lyrics») y es el primer paso de «Auto-Fix All». Va en lotes de 200
pistas.

- Cambia `lyrics`, `lyrics_versions` (también el TTML), el `.lrc` y las etiquetas
  del FLAC. Las etiquetas de un M4A no se reescriben.
- No toca una pista cuya letra activa editó o fijó el usuario, ni un fichero cuyo
  texto no sea el guardado.
- Escribe antes los ficheros que la base: si uno falla, la pista cuenta como
  fallida y la siguiente pasada la repite.
- Una letra con tiempos más allá del final pasa a plana y su `.lrc` se borra. La
  duración es la mayor entre la de la base y la del propio FLAC.
- Una letra que solo tenía créditos se deja como está y se cuenta.

## 3. Almacenamiento y lectura

### 3.1 Tabla `lyrics` (vigente)

Una fila por `(track_id, format)`; las escrituras nuevas usan `lrc`, `plain` o
`instrumental`, y pueden quedar filas históricas en `ttml`. La fila guarda
`sync_level`, `source` (la Fuente que la entregó), `language`,
`embedded_in_file` y `content`.

**Lectura en unión y Versión activa (#411).** Los consumidores leen la unión de
`lyrics_versions` y las filas históricas de `lyrics`, que no se migran. La
**Versión activa** de una pista la resuelve `services/lyrics_versions.rs`: el
**Pin** gana siempre; sin Pin decide el **Nivel de sincronía** más fino, luego
el **idioma preferido**, luego si **distingue voces** (ADR-0031) y luego la
**prioridad de Fuente**. El formato deja de ordenar, así que desaparece la anomalía `lrc > plain > ttml`. `get_lyrics`,
`embed_lyrics`, el re-fetch karaoke, la búsqueda de faltantes y la cosecha usan
esa resolución; `get_lyrics_stats`, el snapshot del Dashboard, los filtros de
playlist y las vistas de biblioteca leen la unión.

Una fila de `lyrics_versions` se identifica por (pista, Fuente canónica, idioma,
formato) más la huella SHA-256 de su contenido: dentro de ese hueco conviven
varias versiones. `provider_id` es el id del catálogo
(`lyrics_provider_settings.provider_id`), `language` usa `und` cuando no hay
evidencia, y `pinned_at` marca como mucho una versión por pista mediante un
índice parcial. Las observaciones dual-escritas (fila histórica + versión) se
presentan una sola vez en la unión. `vocal_ttml` (migración 0174) guarda el TTML
canónico de esa versión, con cantantes, coros y crédito; `content` sigue siendo el
LRC, y es lo único que llega a los ficheros. La tabla antigua sigue recibiendo escritura
dual aunque la UI ya liste y fije las versiones del almacén nuevo (#439).

### 3.2 Lo que la UI llama «Saved Versions»

`LyricsView.vue` titula «Saved Versions» al historial de la pista. Desde #439
ese historial es el listado persistido de la unión (`get_lyrics_versions`):
muestra la Fuente, el idioma y el formato reales de cada versión, marca la
activa y la fijada, y permite fijar o afijar el **Pin** (`pin_lyrics_version`,
`unpin_lyrics_version`). El badge de versión actual se lee del mismo listado
persistido, no de una fila elegida en la sesión; afijar devuelve la decisión a
la regla. «Use this version» desaparece: elegir la activa es fijar el Pin.

El editor permite editar contenido, ajustar timestamps, importar `.lrc`/`.txt`
(confinado a las carpetas permitidas y con límite de 1 MB), exportar en su
formato nativo y borrar la letra sin tocar el audio.

### 3.3 Tipo de letra en la biblioteca

Las consultas de biblioteca derivan `lyrics_type` del Nivel de sincronía de la
**Versión activa** leída de la unión: `synced` para `syllable`/`word`, `timed`
para `line`, `plain` con contenido, `instrumental` (formato `instrumental` o el
texto `[Instrumental]`) y `none` sin fila. El Pin se respeta y, sin Pin, la
edición manual gana. En pantalla los nombres son Syllable, Word, Line, Plain e
Instrumental. No es un placeholder en esas rutas. La vista de letras y la
columna de biblioteca traducen ese valor con `ui/src/utils/lyricsType.ts`: si no
hay Versión activa muestran `Unknown`, nunca `None` ni un tipo inventado. La
ruta de `src-tauri/src/commands/metadata.rs` todavía devuelve `CAST(NULL as TEXT)`
para ese campo (#193 pendiente).

### 3.4 Marcas de borrado

`delete_lyrics(track_id, format?)` (migración 0098):

- `format = None` escribe la marca total `'*'`; con formato, la marca de ese
  formato.
- Borra las filas afectadas y, en disco, los sidecars y los tags
  `LYRICS`/`UNSYNCEDLYRICS` del FLAC.
- Un guardado **explícito** (`save_lyrics`, `import_lyrics_file`) borra solo la
  marca del formato guardado y, si había marca total, registra ese formato como
  restaurado; los demás formatos siguen bloqueados.
- Ninguna ruta automática anula una Marca: ni la resolución on-demand, ni el
  lote, ni la búsqueda de faltantes, ni la cosecha, ni el re-fetch karaoke, ni
  los pipelines de descarga. Es la corrección de LY-12b, no una política nueva.

### 3.5 Sidecar y embargo

El sidecar `.lrc` se escribe junto al audio cuando la letra tiene timings; es
una proyección para reproductores externos y se puede regenerar desde la fila.
El embargo **verificado** de la ruta de comandos (`embed_lyrics` y
`batch_embed_lyrics`) es **solo FLAC** en prebeta: Vorbis comments `LYRICS`,
`UNSYNCEDLYRICS` y `SYNCIFY_LYRICS_SOURCE`, con verificación por re-lectura; un
formato de audio distinto se rechaza con error. En descargas MP3 la letra vive
en la base y en el sidecar. `batch_embed_lyrics` devuelve contadores honestos de
embebidas, omitidas y fallidas.

## 4. Rutas de adquisición y cancelación

| Ruta | Alcance | Progreso | Cancelación | Marcas |
| :--- | :--- | :--- | :--- | :--- |
| `fetch_and_save_lyrics` | Una pista | No | No | Total y de formato |
| `batch_fetch_lyrics` | Lista de ids | No | No | Total al omitir, formato al guardar; salta pistas que ya tienen fila |
| `batch_fetch_lyrics_with_progress` | Lista de ids | Evento `lyrics-fetch-progress` | `cancel_batch_fetch_lyrics` | Total al omitir, formato al guardar; salta pistas que ya tienen fila |
| `fetch_missing_lyrics` | Pistas sin fila, límite 100 por defecto | Hereda el lote sin progreso | No | Total al listar, formato al guardar |
| `harvest_missing_lyrics` | Pistas descargadas sin fila, límite 500 (1–5000) | No | No | Total al listar, formato al guardar |
| `refetch_karaoke_lyrics` | Descargadas o ids, límite 2000 (1–20000) | Evento propio; estados por pista | `cancel_karaoke_refetch` | Total por pista, formato al guardar |
| `batch_embed_lyrics` | Pistas con letra guardada | No (contadores al volver) | No | No aplica |
| `clean_stored_lyrics` | Pistas con letra guardada, en lotes de 200 | Totales por lote | No; se puede repetir | No escribe un formato marcado |

Detalles que importan:

- El lote con progreso admite **una ejecución a la vez**: un segundo arranque
  se rechaza. El flag de cancelación se limpia al arrancar, de modo que una
  cancelación anterior no aborta la ejecución nueva.
- La cancelación se observa **entre pistas**: la pista en vuelo termina y la
  siguiente no llama al proveedor. El evento final es `cancelled`; los estados
  intermedios son `started`, `found`, `skipped`, `not_found`, `error` y
  `completed`. `BatchLyricsResult` solo lleva `fetched`/`failed`/`skipped`; el
  estado `cancelled` viaja solo por el evento (follow-up #378).
- En el lote y en el re-fetch karaoke, una pista con marca total se omite
  **antes** de gastar una llamada. Una pista que ya tiene cualquier fila se
  salta como `AlreadyPresent` y no consume la pausa de cortesía entre pistas.
- El re-fetch karaoke solo aplica una resolución **estrictamente mejor** que la
  guardada, o del mismo nivel si añade voces (ADR-0031). Una letra manual o
  fijada se cuenta como `kept` sin preguntar a nadie. Los demás empates y los
  resultados peores se conservan y se cuentan como
  `kept`/`downgraded_rejected`. También escribe sidecar y, en FLAC, embebe con
  verificación.
- Ninguna de estas rutas borra Marcas. La búsqueda de faltantes y la cosecha
  excluyen en SQL las pistas con marca total; las marcas por formato se aplican
  en la puerta de guardado.

## 5. Reproductor

`FullscreenPlayer.vue` parsea la letra guardada con `ui/src/utils/lrcParser.ts`:

- Si el contenido tiene timings inline por palabra (ELRC dentro de la línea),
  pinta **karaoke palabra a palabra**: cada palabra se ilumina al llegar su
  marca; el estilo de «cantándose» usa un wipe proporcional. El indicador dice
  «Karaoke (word)».
- Sin timings de palabra, cae a resaltado por línea y el indicador dice
  «Synchronized (LRC)». La caída es automática, nunca rompe la sincronía.
- Pulsar una palabra o una línea busca esa posición en la pista.
- La sílaba se trata como el nivel más fino en el motor; la UI pinta el mismo
  karaoke por palabra.
- La última palabra se llena hasta su marca de fin; sin ella, hasta la línea
  siguiente. Una línea que es solo «…» o vacía se pinta como los puntos de
  pausa. En letra por línea, si la Fuente da el fin y quedan 5 s o más hasta la
  siguiente, se guarda como línea vacía con su marca.
- `[offset:±ms]` se aplica al leer (positivo: la letra sale antes). Las líneas
  del mismo instante están activas juntas, y las de derecha a izquierda se
  alinean y rellenan en su sentido.
- Si la versión trae `vocal_ttml` con voces, las líneas salen de él
  (`ui/src/utils/ttmlParser.ts`): cada cantante en su lado y los coros en una
  sublínea a su propio tiempo (`docs/design-system.md`). El crédito va al final.
- La cobertura de karaoke es **solo pantalla completa**. Mini reproductor,
  dashboard y editor quedan fuera de alcance.
- Una **Letra instrumental** es un resultado válido: se muestra como tal, no
  como ausencia ni como fallo.

El pipeline conserva los timings de palabra/sílaba de TTML y UltraStar al
convertirlos a LRC; si se pierden, el reproductor degrada a línea.

## 6. Ajustes

Dos tablas y una capa de comandos:

- `lyrics_provider_settings` (0013, recatalogada en 0100): `provider_id`,
  `enabled`, `priority`, `sync_level`. La UI permite activar/desactivar y
  reordenar prioridad; «Test» solo aparece en fuentes que el backend puede
  sondear (ids legacy, #564).
- `lyrics_config` (0014, singleton `id = 1`): `min_sync_level`,
  `preferred_language`, `storage_format`, `auto_fetch_on_import`,
  `retry_failed`, `retry_frequency`, y desde 0144 `tidal_native_enabled`.
- `load_lyrics_engine_config` monta el `LyricsEngineConfig` desde ambas tablas,
  con los defaults de `src-tauri/src/settings_defaults.rs` cuando faltan filas.
- UI: `SettingsLyrics.vue` y el modal de Fuentes de `LyricsView.vue`, sobre
  `useLyricsSettings.ts`; los wrappers viven en `ui/src/api/settings.ts`.

Estado real de las credenciales y las sondas de Fuente:

- Spotify (`sp_dc`) y Musixmatch (`usertoken`, opcional) tienen credencial en
  ajustes (`SettingsLyricsCredentials.vue`, #419), con la variable de entorno de
  respaldo. Las demás Fuentes no la necesitan.
- La prueba de una Fuente es la sonda Rust del motor
  (`crates/syncify-lyrics-engine/src/probe.rs`). La usan `test_lyrics_source`
  (Ajustes) y `test_lyrics_provider` (diálogo de Fuentes de Lyrics).
  `get_lyrics_providers` marca `test_supported` solo en las Fuentes que declaran
  sonda (#564). El puente Python de letras se retiró en #188.
- Los tres ajustes que antes solo se guardaban tienen efecto desde #761:
  - `storage_format` decide qué se escribe en los ficheros. En los pipelines de
    descarga y en la resolución on-demand con fichero de audio, `lrc` escribe el
    sidecar `.lrc` y embebe en tags (comportamiento histórico; `ttml` y valores
    desconocidos se tratan como `lrc`), `embedded` solo embebe y `database` no
    toca ningún fichero. Al guardar o buscar la letra de una pista ya
    descargada, `lrc` escribe solo el `.lrc` (letra sincronizada, respetando
    `dl_generate_lyrics_lrc`), `embedded` escribe los tags del FLAC y
    `database` nada; los guardados automáticos no sobrescriben lo que ya hay en
    disco. La BD guarda la letra en los tres casos. Embed e Import no
    cambian. La BD guarda la mejor versión sincronizada (Enhanced LRC si la
    hay) también con `embedded` y `database`; antes la letra de línea de una
    resolución on-demand quedaba como texto plano y, con esos dos formatos, la
    de línea del pipeline no se guardaba (#792).
  - `auto_fetch_on_import` y `retry_failed` los consume el barrido de fondo
    `services/lyrics_sweep.rs` (primer tick a los 2 minutos del arranque y cada
    30 minutos, o cada minuto mientras quede cola; pista a pista, 25 por
    categoría y tick; cede ante un lote del usuario; se cancela apagando el
    ajuste, y Ajustes → Letras muestra cuántas pistas quedan con el evento
    `lyrics-sweep-progress`). Auto-fetch: toda pista
    nunca buscada (sin letra, sin fallo registrado y sin Marca de borrado
    total), las más recientes primero; no hay ventana de antigüedad, así que
    una biblioteca existente se va rellenando al ritmo del tope por tick.
    Reintentos: pistas sin letra cuyos fallos de la caché negativa ya
    caducaron todos (`retry_frequency`; `never` lo apaga) o con alguno temporal
    de hace más de seis horas (§2.5), la más antigua primero.
  - La caché negativa sigue usando `retry_frequency` para su caducidad. Cambiar
    idioma, nivel mínimo, frecuencia o las Fuentes la borra (y con ella la
    lista de reintentos); los interruptores y el formato no.

## 7. Descargas

Los pipelines nativos resuelven letras con la configuración persistida
(`pipeline_from_db`):

- Qobuz (`src-tauri/src/download/qobuz.rs`) y Tidal
  (`src-tauri/src/services/tidal_pipeline.rs`) escriben el sidecar y embeben en
  FLAC durante el staging, antes de publicar el fichero. El flujo M4A de Tidal
  escribe sidecar y entrega la letra a su escritor MP4
  (`src-tauri/src/services/mp4_writer.rs`), fuera de la ruta de embargo
  verificado descrita en §3.5.
- Los pipelines aplican las Marcas de borrado antes de escribir: una pista con
  marca total no deja que la letra resuelta llegue al tag ni al sidecar, y una
  marca de formato descarta ese formato. Tidal además omite la resolución cuando
  la marca total ya está vigente antes de llamar al motor.
- La descarga FLAC verifica el tag tras escribirlo, igual que la ruta de
  comandos.

**Candidato nativo de Tidal (#762).** Los pipelines FLAC y M4A de Tidal
llaman a `resolve_lyrics_and_sidecar_with_tidal`: pide
`GET https://api.tidal.com/v1/tracks/{id}/lyrics?countryCode=…` con el token de
la cuenta que descarga y compite con el motor genérico (`compete_with_native`):
pasa la misma política y solo gana con un Nivel de sincronía **estrictamente**
más fino; en empate conserva la Fuente genérica. Un fallo, un 404 o un timeout
(10 s) dejan el resultado genérico intacto. No es una Fuente del catálogo ni
tiene prioridad: Ajustes → Letras → Tidal solo lo activa o desactiva
(`tidal_native_enabled`, activo por defecto). **No se ha verificado con una
cuenta real** (#182): la forma del payload sigue siendo la documentada por
clientes públicos, y no hay evidencia de sincronía por sílaba en Tidal, así que
la UI no la anuncia. El re-enriquecimiento de ficheros no consulta Tidal.

## 8. Evidencia, sondas y tests

- **Evidencia de red**: el spike LY00 (#178) re-verificó contra endpoints vivos
  el estado de las 12 Fuentes el 2026-11-14, con peticiones reales y sin
  credenciales. El resultado por Fuente —verificado, fallo de red, pendiente de
  credenciales— está en `docs/LYRICS_PROVIDER_MATRIX.md` §4; #792 la
  re-verificó el 2026-12-11 para LyricsPlus, Apple Music, UltraStar y Musixmatch
  (§4.4 de la matriz). Lo que no se sondeó (Spotify `sp_dc`, Musixmatch
  usertoken, Apple Music `media-user-token`) sigue sin verificar, y el endpoint
  nativo de Tidal no tiene confirmación (#182).
- **Sonda local**: `probe_track_lyrics` inspecciona tags FLAC y sidecars de una
  pista; no es una sonda de red.
- **Test en vivo de Tidal**: `src-tauri/tests/tidal_native_lyrics_live_test.rs`
  queda tras `#[ignore]` porque exige token, pista y país reales.
- **Tests offline que cubren este documento**:
  `src-tauri/tests/lyrics_pipeline_test.rs`,
  `src-tauri/tests/lyrics_negative_cache_test.rs`,
  `src-tauri/tests/lyrics_cleanup_test.rs`,
  `src-tauri/tests/batch_cache_optimization_and_parity_test.rs`, los tests del
  crate `syncify-lyrics-domain`, y en la UI
  `ui/src/__tests__/views/LyricsView.spec.ts` y
  `ui/src/__tests__/views/LyricsViewS202.spec.ts`. La cascada por calidad, la
  política de idioma y los parsers de #792 se prueban sin red en
  `crates/syncify-lyrics-engine/src/tests.rs` y
  `crates/syncify-lyrics-engine/src/quality.rs`; la migración 0150 en
  `src-tauri/tests/lyrics_tidal_native_migration_test.rs`, y el contenido
  guardado con cada `storage_format` en `src-tauri/src/commands/lyrics.rs`. La
  sonda real de LyricsPlus es un test `#[ignore]`.

## 9. Diseñado y todavía no implementado

ADR-0017 (motor v2) está implementado en lo esencial: crate, fachada,
selección con mejora, caché negativa, marcas de borrado, karaoke y candidato
nativo caracterizado. ADR-0018 (modelo de versiones con pin) tiene esquema
(0121, #404), lectura en unión, regla de Versión activa y consumidores (#411),
y la UI del listado y del Pin (#439). Para que nadie lea las ADRs como
comportamiento actual:

| Ticket | Qué falta hoy en el árbol |
| :--- | :--- |
| #182 (LY13) | Verificación del endpoint nativo de Tidal con una cuenta real: la petición está cableada (#762) pero solo probada con fixtures; sigue en `ready-for-human`. |
| #852 | Marcar en la vista Lyrics la letra que sigue censurada porque ninguna Fuente trajo la palabra. El motor ya lo distingue (`censored_word_count`). |

Consecuencia para el modelo de datos: el almacén de versiones existe desde la
migración 0121 (#404) y desde #411 lo leen la consulta de letra, las
estadísticas, el dedup ISRC, los filtros de biblioteca y los pipelines, en
unión con las filas históricas. No se migran ni se reescriben filas existentes
(ADR-0018); el Pin se resuelve en la lectura y su UI es #439.

## 10. Invariantes que no se relajan

1. **La Marca de borrado es voluntad, no caché.** Solo una acción explícita del
   usuario la anula, y solo para el formato que guarda.
2. **Ninguna ruta automática borra Marcas**, ni re-descarga lo borrado.
3. **Un resultado positivo limpia la caché negativa** de la pista; un fallo no
   se registra si hay una Marca de borrado vigente.
4. **El formato es propiedad del contenido**, no la identidad de la versión; la
   identidad objetivo es (pista, Fuente, idioma). Mientras no exista el
   almacén nuevo, la clave real es `(track_id, format)`.
5. **El embargo verificado de la ruta de comandos es solo FLAC en prebeta**; el
   sidecar `.lrc` es una proyección y se puede regenerar.
6. **Los timings de palabra/sílaba no se degradan**: si la Fuente los entrega,
   se conservan en LRC; sin ellos, el reproductor cae a línea sin romper la
   sincronía.
7. **Sin escrituras silenciosas**: una ruta nueva propaga el error o registra
   con `tracing::warn!`; no se añade un `let _ =` en este dominio.
8. **La UI no llama a `invoke` directamente**: usa `ui/src/api/lyrics.ts` y
   `ui/src/api/settings.ts`.

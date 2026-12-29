# Matriz de resolución de letras: 13 fuentes configurables sobre 11 redes

**Estado:** vigente — reescrito contra el árbol.
**Última revisión:** 2026-12-29 (ADR-0030: se añade `unison` y LyricsPlus se busca por ISRC). La
anterior es del 2026-12-11 (#792: la cascada automática persigue la calidad en lugar de parar
en `min_sync_level`, idioma por defecto `original`, LyricsPlus reparada contra su API V2 y
fuentes sin camino público declaradas no disponibles; §2.1–2.2, §3 y §4.4). La revisión
anterior (2026-11-26, LY14/#192) fue la de la competición del candidato nativo de Tidal y el
estado sin confirmar del spike LY13/#182 (§4.3); la de LY02/#183 introdujo la selección
secuencial con mejora, hoy sustituida por la cascada por calidad de §2.1.
La revisión de red es del 2026-11-14 (spike LY00, issue #178: sondeos de los endpoints de
las 12 fuentes; evidencia fechada en §4). Catálogo y despacho en
`src-tauri/src/download/lyrics.rs`, migraciones `src-tauri/migrations/0013_lyrics_provider_settings.sql`,
`src-tauri/migrations/0014_lyrics_config.sql` y `src-tauri/migrations/0100_lyrics_provider_catalog.sql`,
capa de ajustes (`src-tauri/src/commands/lyrics.rs`, `src-tauri/src/commands/settings.rs`) y UI
(`ui/src/composables/useLyricsSettings.ts`). El comportamiento del flujo
—resolución, almacenamiento, rutas de adquisición y reproductor— vive en
`docs/features/lyrics.md`. Resumen: el motor ya no es una cascada fija de 16
estrategias sino un catálogo de **13 fuentes configurables por el usuario**; la prioridad y el
habilitado/deshabilitado por fuente se documentan como capa propia (§2.3); se corrige la cita de un
test que no existía (§5); los endpoints citados se contrastan con el código vigente y las
discrepancias quedan anotadas (§4); la evidencia de red fue **re-verificada con sondeos en vivo el 2026-11-14**
(§4); la medición de 2026-10-05 se conserva como histórico en §4.1. Nota de trazabilidad: este documento se llamaba
LYRICS_16_PROVIDER_MATRIX.md; el «16» del título antiguo describía una arquitectura que ya no
existe (§6).

## 1. Alcance

Este documento describe el motor de letras del núcleo Rust (`src-tauri/src/download/lyrics.rs`).
El prototipo experimental que la auditoría original citaba junto al motor no está en este
repositorio: vivía bajo `workspace/`, que `.gitignore` excluye, de modo que ningún checkout ni
ningún job de CI lo ha contenido nunca; ese directorio no existe hoy en el árbol y nada aquí debe
leerse como describiéndolo. Tampoco existe la ruta legacy/syncify-cli que mencionaron documentos
tempranos (§6).

La unidad del motor ya no es la «estrategia numerada» de la versión anterior sino la **fuente**:
una variante identificable por `provider_id`, con un fetcher concreto, que el usuario puede
activar/desactivar y reordenar. La fuente de verdad del catálogo es la constante
`LYRICS_SOURCE_IDS` (13 entradas) y `fetch_source` despacha exactamente 13 brazos: no hay fetchers
huérfanos ni ids sin brazo. Las 13 fuentes cubren 11 redes: Apple Music, Spotify, Musixmatch,
UltraStar USDB, Kugou, QQ Music, NetEase, LyricsPlus, Unison, LRCLIB y Tekstowo.pl.

## 2. Arquitectura vigente

### 2.1 Catálogo y despacho

- `LYRICS_SOURCE_IDS`, en este orden: `apple_music_ttml`, `spotify_color`,
  `musixmatch_richsync`, `ultrastar`, `kugou`, `qqmusic`, `netease_synced`, `lyricsplus`,
  `unison`, `lrclib_synced`, `musixmatch_plain`, `lrclib_plain`, `tekstowo_plain`.
- `LyricsSourceSetting` (`provider_id`, `enabled`, `priority`): estado por fuente que llega de la
  configuración (§2.3).
- `ordered_sources`: retiene solo las fuentes habilitadas **y** presentes en el catálogo (un id
  desconocido en los ajustes se descarta y nunca se contacta) y que **no** figuren en
  `UNAVAILABLE_SOURCES` (`crates/syncify-lyrics-engine/src/config.rs`, §4.4: sin camino público
  hoy, así que no cuestan tiempo por pista aunque sigan habilitadas en ajustes); ordena por
  (`priority`, `provider_id`).
- `fetch_source(id, artist, track, release, duration)`: match de los 13 `provider_id` contra su fetcher;
  un id desconocido devuelve error.
- `fetch_all_sources`: descarga automática — **cascada por calidad** (#792,
  `crates/syncify-lyrics-engine/src/quality.rs`). La calidad que persigue es siempre
  `sílaba > palabra > línea > plano`; ya no se detiene en `min_sync_level` (con el valor por
  defecto `line` la cascada paraba en LRCLIB, prioridad 2, y las fuentes de palabra y sílaba
  nunca se sondeaban). El orden de sondeo es el **techo de calidad** de cada fuente
  (`source_best_quality`: sílaba para `apple_music_ttml`, `ultrastar`, `spotify_color`,
  `lyricsplus`, `unison`, `kugou` y `netease_synced`; palabra para `musixmatch_richsync` y `qqmusic`;
  línea para `lrclib_synced`; plano el resto) y, dentro de un mismo techo, la prioridad del usuario.
  En `lyricsplus`, `spotify_color`, `kugou` y `netease_synced` (`yrc`), el payload decide si es
  sílaba (`KARAOKE_SYLLABLE_SYNCED`) o palabra (`KARAOKE_WORD_SYNCED`) para que un payload de
  palabra no detenga la cascada mientras quede otra fuente de sílaba. Una
  fuente solo se salta si, en el mejor de los casos, empataría y perdería por prioridad
  (`QualitySelection::can_improve`); la mejor candidata gana por calidad entregada
  (`delivered_quality`) y, a igual calidad, la que distingue voces (ADR-0030) y después por
  **prioridad del usuario**, no por orden de sondeo. La cascada solo se detiene antes de agotar la
  lista al obtener **sílaba**; si esa letra no distingue voces, aún pregunta a `unison` y
  `lyricsplus`. Tope de
  tiempo: 45 s de presupuesto total y 20 s por fuente (`CASCADE_LIMITS`); una fuente colgada
  cuenta como fallo de esa fuente (`… request timed out after Ns`) y no bloquea al resto, y al
  agotar el presupuesto se conserva la mejor candidata ya obtenida. Un error, rate-limit o
  rechazo de una fuente solo la salta: nunca aborta la cascada. Si ninguna fuente entrega
  contenido válido, error.
- `search_all_providers`: búsqueda interactiva — misma política de contenido e idioma, filtra por
  el objetivo `min_sync_level` (es su único uso hoy) y devuelve **todas** las aceptadas (líneas
  ordenadas por `start_time_ms`). Ambas entradas se invocan desde comandos de
  `src-tauri/src/commands/lyrics.rs`.
- `orchestrate_resolution` envuelve `fetch_all_sources` y mide tiempos. Su doc-comment dice
  «(16 tiers)»: es un comentario residual erróneo; el despacho real tiene 13 brazos.

### 2.2 Política de contenido (`content_matches_policy`) y objetivo de sincronía

1. `is_valid_lyrics`: rechaza placeholders (solo el título, o cabeceras 作词/作曲 sin contenido).
2. `preferred_language`: vacío, `original`, `any`, `match` o `multi` (sin distinguir mayúsculas)
   aceptan cualquier idioma —son las elecciones que no nombran idioma, incluidas las que ofrece la
   UI—; otro valor exige que `detect_language_heuristic` detecte ese idioma. El valor por defecto
   es `original` (`LyricsConfig::default()`); la migración
   `src-tauri/migrations/0150_lyrics_language_original_default.sql` lleva a `original` la fila
   que aún tuviera el antiguo `en`, que descartaba como `policy_rejected` buena parte de una
   biblioteca multilingüe. LRCLIB aplica el mismo criterio al puntuar: esas cinco elecciones no
   dan bonificación de idioma.
3. `min_sync_level` filtra la **búsqueda interactiva** (`search_all_providers`): `word`/`syllable`
   exige el rango más fino (elrc no vacío o sync type `KARAOKE_WORD_SYNCED`/`WORD_SYNCED`), `line`
   rango de línea (`LINE_SYNCED` o líneas con contenido) y cualquier otro valor plano. La
   cascada automática **no** lo usa como parada (§2.1): persigue la mejor calidad disponible con
   independencia de él.

### 2.3 Configuración de usuario (prioridad y habilitado por fuente)

La prioridad y el habilitado/deshabilitado son **ajustes de usuario**, no constantes del código:

- Tabla `lyrics_provider_settings` (creada en 0013, recatalogada en 0100): `provider_id` único,
  `enabled`, `priority`, `sync_level`.
- Tabla `lyrics_config` singleton (0014): `min_sync_level`, `preferred_language`,
  `storage_format`, `auto_fetch_on_import`, `retry_failed`, `retry_frequency`.
- `load_lyrics_engine_config` (`src-tauri/src/commands/lyrics.rs`) monta el `LyricsEngineConfig`
  desde ambas tablas: el formato se normaliza a `lrc` (CFGL-03) y el idioma vacío u «original» se
  trata como original (CFGL-02). Si no hay fila, rige `Default for LyricsEngineConfig`, que usa el
  catálogo completo habilitado con prioridades 1..13 en el orden de `LYRICS_SOURCE_IDS`.
- Persistencia por fuente: comandos en `src-tauri/src/commands/settings.rs` (listado ordenado por
  prioridad, actualización de `enabled`/`priority`, reordenación).
- UI: `ui/src/composables/useLyricsSettings.ts` (cargar ajustes, activar/desactivar fuente,
  subir/bajar prioridad, probar fuente, editar la configuración global) consumido por la vista de
  ajustes `ui/src/views/settings/SettingsLyrics.vue` (y `ui/src/views/SettingsView.vue`); los
  wrappers IPC viven en `ui/src/api/settings.ts`. Una fuente deshabilitada nunca se contacta.

### 2.4 Catálogo por defecto en la base de datos

| `provider_id` | priority | sync_level | Origen |
| :--- | :---: | :---: | :--- |
| `apple_music_ttml` | 1 | syllable | 0013 (como `apple_music`), renombrado en 0100 |
| `lyricsplus` | 2 | syllable | 0100, promovida en 0153 |
| `netease_synced` | 3 | syllable | 0013 (como `netease`), renombrado en 0100, `yrc` en 0153 |
| `unison` | 4 | syllable | 0174; ocupa el hueco de `genius`, retirado en 0100 |
| `spotify_color` | 5 | syllable | 0100, actualizado en 0153 |
| `musixmatch_richsync` | 6 | word | 0100 |
| `ultrastar` | 7 | syllable | 0100 |
| `kugou` | 8 | syllable | 0100, actualizado en 0153 |
| `qqmusic` | 9 | line | 0100 |
| `lrclib_synced` | 10 | line | 0013 (como `lrclib`), renombrado en 0100, movida en 0153 |
| `musixmatch_plain` | 11 | none | 0100 |
| `lrclib_plain` | 12 | none | 0100 |
| `tekstowo_plain` | 13 | none | 0100 |

La migración 0100 preserva las decisiones del usuario en las filas existentes (los renombres son
`UPDATE`, no borrados) y declara su criterio en la cabecera: «retire Genius (no fetcher)». La
migración 0153 intercambia `lyricsplus` (2) y `lrclib_synced` (10) solo cuando siguen en sus
valores de fábrica anteriores, para no pisar reordenaciones manuales del usuario.

La 0174 añade `unison` en el hueco 4; si el usuario lo ocupa, va al final, y si apagó todas las
fuentes entra apagada.

La columna `sync_level` es solo informativa (la muestra la UI): el motor no la lee. El techo de
calidad con el que ordena el sondeo vive en `source_best_quality`
(`crates/syncify-lyrics-engine/src/quality.rs`, §2.1). `qqmusic` figura en la tabla como `line`
y el motor la trata como palabra porque entrega marcaje por palabra cuando el proveedor lo tiene.

## 3. Las 13 fuentes

Mecanismos verificados en el código vigente (2026-10-25; contrastados de nuevo
contra el árbol el 2026-11-14 y con la forma de respuesta documentada):

| Fuente (`provider_id`) | Fetcher | Red | Mecanismo | Credencial | Entrega |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `apple_music_ttml` | `fetch_apple_music_ttml` | Apple Music | búsqueda por storefront (`gb`, `us`, `de`, `fr`, `mx`) en `https://amp-api.music.apple.com/v1/catalog/{sf}/search` (`types=songs`) y letra en `/v1/catalog/{sf}/songs/{id}/lyrics`; TTML → elrc (`parse_ttml_to_elrc`) | token Bearer WebPlayKid extraído dinámicamente (`extract_apple_music_token`, caché de sesión centralizada en `src-tauri/src/services/animated_cover.rs`) | `KARAOKE_WORD_SYNCED` + elrc |
| `spotify_color` | `fetch_spotify_lyrics` | Spotify | cookie sp_dc (`lyrics_source_spotify_sp_dc` en BD o `SPOTIFY_SP_DC` en entorno, BD > entorno) → token web player vía `open.spotify.com/get_access_token` → búsqueda en `api.spotify.com/v1/search` → `https://spclient.wg.spotify.com/color-lyrics/v2/track/{id}?format=json&market=from_token` | `sp_dc` | `KARAOKE_SYLLABLE_SYNCED` si hay tokens pegados sin espacio; `KARAOKE_WORD_SYNCED` si solo palabras; si no `LINE_SYNCED`; elrc si sílabas/palabras |
| `musixmatch_richsync` | `fetch_musixmatch_richsync` | Musixmatch | usertoken desktop auto (`token.get`, caché de 10 min) + `track.search` (artista/título) + `track.richsync.get` en `apic-desktop.musixmatch.com` (por `commontrack_id`) | usertoken auto | `KARAOKE_WORD_SYNCED` + elrc |
| `ultrastar` | `fetch_ultrastar_karaoke` | UltraStar USDB | `https://usdb.animux.de/api/v1/songs` (búsqueda) + `index.php?link=gettxt` (TXT); TXT → elrc (`parse_ultrastar_to_elrc`) | ninguna | `KARAOKE_WORD_SYNCED` + elrc |
| `kugou` | `fetch_kugou_karaoke` | Kugou | `http://lyrics.kugou.com/search` + `http://lyrics.kugou.com/download` (`fmt=krc`); valida título/duración (±8 s) con reintento simplificado; KRC descifrado con clave embebida + zlib | ninguna | `KARAOKE_SYLLABLE_SYNCED` si parte palabras, si no `KARAOKE_WORD_SYNCED` + elrc |
| `qqmusic` | `fetch_qqmusic_lyrics` | QQ Music | búsqueda en `https://c.y.qq.com/soso/fcgi-bin/client_search_cp` (valida título/duración ±8 s, con reintento simplificado) + letra en `https://c.y.qq.com/lyric/fcgi-bin/fcg_query_lyric_new.fcg` (por `songmid`) | ninguna | `KARAOKE_WORD_SYNCED` si karaoke; si no `LINE_SYNCED`; elrc si karaoke |
| `netease_synced` | `fetch_netease_lyrics` | NetEase | búsqueda en `https://music.163.com/api/search/get` (con reintento simplificado) + **una sola** llamada a `https://music.163.com/api/song/lyric?id={}&lv=-1&kv=-1&tv=-1&yv=-1`; prefiere `yrc` (sílaba/palabra), luego `klyric` y si no `lrc` | ninguna (Referer `music.163.com`) | `KARAOKE_SYLLABLE_SYNCED` si `yrc` parte palabras; `KARAOKE_WORD_SYNCED` si karaoke; si no `LINE_SYNCED` |
| `lyricsplus` | `fetch_lyricsplus` | LyricsPlus (backend de YouLy+) | **API V2 (#792):** `GET {servidor}/v2/lyrics/get?title=&artist=&album=&isrc=&duration=` (duración en segundos, `album` e `isrc` opcionales y reintento sin ellos tras fallo limpio; rate limiter `lyricsplus` a 18 req/10 s) contra `https://lyricsplus.binimum.org` y, si no responde (error de red, timeout, 5xx o 404 sin cuerpo JSON), los espejos `lyricsplus.prjktla.my.id` y `lyricsplus.prjktla.workers.dev`; 8 s por servidor. Un 404 **con** `{"error": …}` es un fallo definitivo de la pista y no prueba más servidores; 429 penaliza el limitador global y se informa como rate-limit. La respuesta (`type` `Word`/`Line`/`None`, `lyrics[].syllabus[]` con tiempos absolutos en ms) pasa a elrc en `parse_lyricsplus_v2`; se rechaza si la duración que reporta el servidor difiere más de 8 s de la pedida y exige ≥ 4 líneas. Agrega Apple, Spotify, Deezer, QQ y Musixmatch, de modo que cubre en la práctica el hueco de `apple_music_ttml` | ninguna | `KARAOKE_SYLLABLE_SYNCED` + elrc si `type` es `Word` y alguna línea tiene dos tokens pegados sin espacio (`es`+`press`+`o`, letras de Apple por sílaba, #818); `KARAOKE_WORD_SYNCED` + elrc si son palabras completas; si no `LINE_SYNCED`. Su techo en la cascada es sílaba, pero solo la marca de sílaba detiene la cascada |
| `unison` | `fetch_unison` | Unison (Better Lyrics) | `GET https://unison.betterlyrics.org/lyrics` por `isrc` y, si no hay resultado, por título, artista, álbum y duración; solo acepta `format: ttml`, con la misma validación de título, artista y duración (±8 s; ±2 s si la letra cuelga de un vídeo); timeout de 6 s y límite de 2 req/s | ninguna; exige atribución visible (ADR-0030) | sílaba, palabra o línea, con cantantes y coros |
| `lrclib_synced` | `search_lyrics` | LRCLIB | **una sola búsqueda puntuada** en `https://lrclib.net/api/search?q=` (rate-limit `LRCLIB_LIMITER`, definido en `src-tauri/src/download/http_client.rs`): +100 sincronizada, +30 título exacto, duración (±3 s fuerte, ±8 s débil, fuera de tolerancia descartada), +60 idioma preferido; elrc si la letra sincronizada trae marcaje por palabra | ninguna | `KARAOKE_WORD_SYNCED` / `LINE_SYNCED` (o `UNSYNCED` si solo hay texto) |
| `musixmatch_plain` | `fetch_musixmatch_plain` | Musixmatch | `track.search` (artista/título) + `track.lyrics.get` en `apic-desktop.musixmatch.com`; dos llamadas | usertoken auto | `UNSYNCED` |
| `lrclib_plain` | `fetch_lrclib_plain` | LRCLIB | `https://lrclib.net/api/get?artist_name={}&track_name={}`; una llamada | ninguna | `UNSYNCED` |
| `tekstowo_plain` | `fetch_tekstowo_plain` | Tekstowo.pl | `https://www.tekstowo.pl/szukaj,wykonawca,{},tytul,{}.html` + página de la canción (scraping); extrae tanto el formato nuevo `/artysta/tytul` (`class="title"`) como el antiguo `/piosenka,` | ninguna | `UNSYNCED` |

Estado a 2026-12-11 (§4.4): `lyricsplus` **reparada**; `apple_music_ttml` y `ultrastar`
**no disponibles** (en `UNAVAILABLE_SOURCES`: nunca se sondean); `musixmatch_richsync` y
`musixmatch_plain` fallan en una sola comprobación local como `requires_auth` mientras el usertoken
anónimo sea un marcador de posición (se puede aportar uno real con la variable de entorno
`MUSIXMATCH_USER_TOKEN`); `spotify_color` sigue pendiente de `sp_dc`, sin cambios.

Notas de despacho: las «estrategias dobles» de la versión anterior ya no son pasos separados.
`netease_synced`, `lyricsplus` y `qqmusic` deciden palabra/línea dentro de una sola respuesta;
`lrclib_synced` es una búsqueda puntuada (no «exact + simplified»); `musixmatch_plain` y
`lrclib_plain` son una llamada cada uno.

## 4. Evidencia de red re-verificada (spike LY00, 2026-11-14)

Sondeos sin credenciales del **2026-11-14** contra cada endpoint en su forma
documentada (§3), con peticiones reales (`curl`) y cabeceras equivalentes a las del
motor; se comprueba estado HTTP y la respuesta mínima esperada (campo clave del
cuerpo). Vocabulario de esta sección: **verificado sin credenciales** (la cadena
completa respondió en la forma documentada), **fallo de red** (endpoint vivo pero
no entrega en la forma documentada; se cita el fallo exacto), **pendiente de
credenciales** (requiere credencial de cuenta; no se sondeó, regla dura del spike
#178). Los sondeos prueban disponibilidad del endpoint, no política de aceptación
del motor.

| Fuente | Estado (2026-11-14) | Evidencia |
| :--- | :--- | :--- |
| `apple_music_ttml` | búsqueda **verificada sin credenciales**; letra **pendiente de credenciales** | extracción del token WebPlayKid verificada (1 token en el bundle `index~B8RKPfmaCI.js` de `music.apple.com`); `search` storefront `us`: **200** con 5 resultados correctos; `GET /v1/catalog/us/songs/{id}/lyrics`: **404** con `code 40403` «No related resources found for lyrics» en dos pistas (una sin letra y una con letra conocida en el app, 1468058171); mismo 404 con `?extend=lyrics`, en el host `amp-api-edge` y en su storefront propio; sin `Origin`, 401. El token web ya no da letras: hace falta `media-user-token` de cuenta Apple Music |
| `spotify_color` | **pendiente de credenciales** | no sondeado (regla dura del spike): el flujo exige cookie `sp_dc` de cuenta real para el token y para color-lyrics |
| `musixmatch_richsync` | **fallo de red** + **pendiente de credenciales** | `token.get`: **200** pero devuelve el usertoken dummy (56× «0»); `track.search` con ese token: **200** pero resultados irrelevantes a la consulta (5 pistas ajenas a lo buscado); `track.richsync.get`: **404** (HTTP y `status_code` JSON, sin `body`). La entrega karaoke no opera hoy sin usertoken real |
| `ultrastar` | **fallo de red** (búsqueda) + **pendiente de credenciales** (descarga) | `GET /api/v1/songs`: **404** (API retirada; el sitio `usdb.animux.de` sigue vivo, HTML 200); `index.php?link=gettxt`: página de login con «ERROR: You are not logged in. Login to use this function.» — el TXT exige cuenta USDB |
| `kugou` | **verificado sin credenciales** | `lyrics.kugou.com/search`: **200** (10 candidatos con keyword en chino; 0 con keywords latinos pese a responder 200: la búsqueda occidental puede no devolver candidatos); `download` con `id`+`accesskey` del candidato: **200**, `fmt=krc`, contenido KRC de 4744 caracteres |
| `qqmusic` | **verificado sin credenciales** | `client_search_cp`: **200** con 5 resultados correctos (`songmid` de «I Will Survive»); `fcg_query_lyric_new.fcg`: **200** con `lyric` base64 que decodifica a LRC completo (5336 caracteres en base64) |
| `netease_synced` | **verificado sin credenciales** | `api/search/get`: **200** con resultados correctos; `api/song/lyric?id={}&lv=-1&kv=-1&tv=-1`: **200** con `lrc.lyric` (2374 caracteres) y estructura `klyric`/`tlyric` presente (`klyric` vacía para la pista probada) |
| `lyricsplus` | **fallo de red total** (2026-11-14; **reparada el 2026-12-11, §4.4**) | `lyricsplus-api.vercel.app` (raíz y `/v1/search`): **404** `DEPLOYMENT_NOT_FOUND` de Vercel — el deployment fue eliminado; sin host alternativo documentado. Impacto: fuente muerta hoy; consume un intento por prioridad por defecto antes de caer a las fuentes siguientes |
| `lrclib_synced` | **verificado sin credenciales** | `api/search?q=`: **200** con resultados correctos (duración 195 s, `plainLyrics` y letra sincronizada en cuerpo) |
| `musixmatch_plain` | letra **responde**; cadena degradada + **pendiente de credenciales** | mismo `token.get`/`track.search` degradados que `musixmatch_richsync`; `track.lyrics.get` por `commontrack_id` conocido: **200** con `lyrics_body` (3437 caracteres) incluso con el token dummy. Verificación end-to-end exige usertoken real |
| `lrclib_plain` | **verificado sin credenciales** | `api/get?artist_name=&track_name=`: **200** con objeto completo (`plainLyrics` presente) |
| `tekstowo_plain` | **fallo documentado** (sitio vivo; scraping del motor roto) | búsqueda: **200** tras 301 al formato nuevo `/szukaj/wykonawca,...` (el cliente sigue redirects por defecto); página de resultados con **0** enlaces `/piosenka,` — los enlaces de canción son hoy `/artysta/tytul` (p. ej. `/gloria-gaynor/i-will-survive`); la URL antigua `piosenka,...html` redirige 301 a la página nueva y esta conserva el bloque `inner-text`. La regex `href="(/piosenka,[^"]+)"` del motor no encuentra canción: fuente inoperante tal como está documentada, con la página de letra alcanzable una vez corregido el patrón de extracción |

Correcciones aplicadas en la matriz en esta revisión (2026-11-14):

- **Tekstowo**: enlaces de canción documentados ahora como `/artysta/tytul` y la
  búsqueda con su 301 (§3 corregido). La regex del fetcher queda señalada como
  inoperante; la corrección de código queda fuera de este ticket de evidencia.
- **Musixmatch**: los dos fetchers hacen `track.search` antes del endpoint de
  letra; `musixmatch_plain` son dos llamadas, no una (§3 corregido).
- **Spotify**: el flujo incluye la búsqueda en `api.spotify.com/v1/search` antes
  de color-lyrics (§3 corregido).
- **Apple Music**: la letra exige hoy credencial de cuenta (`media-user-token`);
  la extracción del token web y la búsqueda siguen sin credencial.

Impacto en la prioridad por defecto (§2.4) según este sondeo:

- **Karaoke/sílabo**: `apple_music_ttml` (prioridad 1) exige credencial Apple;
  `musixmatch_richsync` (6) y `ultrastar` (7) no entregan hoy. El único camino a
  `KARAOKE_WORD_SYNCED` sin credenciales es `kugou` (8) y, condicionado a que la
  búsqueda devuelva la pista, `qqmusic` (9).
- **Línea**: operativas sin credenciales `lrclib_synced` (2), `netease_synced` (3)
  y `qqmusic` (9); `lyricsplus` (10) muerta.
- **Plano**: `lrclib_plain` (12) operativa; `musixmatch_plain` (11) responde pero
  su búsqueda está degradada; `tekstowo_plain` (13) con scraping roto.

### 4.1 Medición heredada de 2026-10-05 (histórico, no vigente)

Estados heredados de la revisión anterior de este documento (última edición
versionada: commit f2bfb8a, 2026-10-05). Se mantuvieron sin re-verificar en la
revisión de 2026-10-25 y quedaron sustituidos por la medición de §4 el
2026-11-14; se conservan aquí como fotografía histórica. Vocabulario heredado:
`available` (endpoint público devolviendo letras), `requires_auth` (necesita
credencial del usuario), `source_unavailable` (endpoint caído o limitado);
`parser_tested`/`fixture_tested` (test offline de parseo) y
`network_tested`/`untested_network` (endpoint ejercitado o no en pruebas con red).

| Fuente (catálogo actual) | Estado heredado | Red heredada | Filas de la matriz antigua que absorbe |
| :--- | :--- | :--- | :--- |
| `apple_music_ttml` | `available` | `network_tested` | 1 |
| `spotify_color` | `requires_auth` (cookie sp_dc) | `untested_network`, `fixture_tested` | 2 |
| `musixmatch_richsync` | `available` | `network_tested` | 3 |
| `ultrastar` | `available` | `network_tested` | 4 |
| `kugou` | `available` | `network_tested` | 5 |
| `qqmusic` | `available` | `network_tested` | 6 |
| `netease_synced` | `available` | `network_tested` | 7 (klyric) y 11 (línea) |
| `lyricsplus` | `available` | `network_tested` | 8 (palabra) y 8b (línea) |
| `lrclib_synced` | `available` | `network_tested` | 9 y 10 («exact»/«simplified») |
| `musixmatch_plain` | `available` | `network_tested` | 12 y 14 («exact»/«simplified») |
| `lrclib_plain` | `available` | `network_tested` | 13 y 15 («exact»/«simplified») |
| `tekstowo_plain` | `available` | `network_tested` | 16 |

Correcciones que la revisión de 2026-10-25 introdujo sobre esa medición (contraste con el código vigente):

- **UltraStar**: el mecanismo real es `usdb.animux.de/api/v1/songs` + `index.php?link=gettxt`; la
  fila antigua citaba `/api/v1/txt`.
- **Kugou**: el mecanismo real es `lyrics.kugou.com` (search/download); la fila antigua citaba
  `krcs.kugou.com`.
- **NetEase**: los parámetros reales del endpoint de letra son `lv=-1&kv=-1&tv=-1`; la fila
  antigua citaba `os=pc`.
- **Apple Music**: el endpoint de letra real es `/v1/catalog/{sf}/songs/{id}/lyrics`; la fila
  antigua citaba `syllable-lyrics`.
- **LRCLIB synced**: no hay variante «simplified»: un brazo (`lrclib_synced`), una búsqueda
  puntuada, una llamada.

### 4.2 Caso de validación con descarga real (heredado)

Prueba de descarga real contra Qobuz registrada en la revisión anterior:

- **Pista**: Gloria Gaynor — I Will Survive
- **Fuente que respondió**: NetEase (hoy `netease_synced`), `fetch_netease_lyrics`
- **Formato**: `LINE_SYNCED` (53 líneas)
- **Fichero**: `downloads_real_test\Gloria Gaynor\[1978] Love Tracks\05 - I Will Survive.flac`
  (346,55 MB, FLAC 192 kHz/24 bit, verificado con `ffprobe`)
- **Carátula**: bloque `CoverFront`, JPEG 600x600 embebido en el flujo FLAC
- **Layout**: almacenado plano según `LibraryLayout`, sin subdirectorios artificiales
  (`raw`, `enriched`, `processed`, `final`)

Esta validación puntual demuestra la ejecución end-to-end de esa fuente en el pipeline vivo en su
momento; **no** es prueba de disponibilidad de red de las 12 fuentes.

### 4.3 Letra nativa de Tidal (LY13/#182 y LY14/#192) — **cableada, sin verificar con cuenta real**

| Elemento | Valor |
| :--- | :--- |
| Endpoint candidato | `GET https://api.tidal.com/v1/tracks/{track_id}/lyrics?countryCode={ISO-3166}` |
| Credencial | OAuth Bearer de la cuenta Tidal (el mismo `access_token` que usan búsqueda y playback); `X-Tidal-SessionId` opcional, tomado de `GET /v1/sessions` |
| Entrega esperada | JSON con `subtitles` (LRC, con marcaje `<mm:ss.xx>` si el proveedor entrega palabras) y `lyrics` (texto o LRC) |
| Estado | **Sin confirmar.** El spike LY13/#182 está en `ready-for-human`: exige credenciales reales del dueño y un agente AFK no puede ejecutarlo |

La sonda ejecutable queda en `src-tauri/tests/tidal_native_lyrics_live_test.rs`, tras `#[ignore]`:

```bash
SYNCIFY_TIDAL_ACCESS_TOKEN='...' SYNCIFY_TIDAL_TRACK_ID=24167 \
SYNCIFY_TIDAL_COUNTRY_CODE=MX \
cargo test --locked --test live tidal_native_lyrics_live_test:: -- --ignored --nocapture
```

Imprime status, claves del payload y primeras líneas, y falla con el status y el cuerpo exactos si el
endpoint responde otra cosa: así el spike cierra también con conclusión negativa razonada. El parser
del payload vive en `crates/syncify-lyrics-engine/src/native.rs` y es defensivo: un campo ausente o
vacío no fabrica una versión.

**Comportamiento vigente (#762):** los pipelines FLAC y M4A de Tidal piden este endpoint con el
token de la cuenta que descarga (`fetch_tidal_native_lyrics`, 10 s de timeout; un fallo deja el
resultado genérico intacto) salvo que el usuario lo apague en Ajustes → Letras → Tidal. El endpoint
sigue **sin verificarse con una cuenta real**: la petición solo se prueba con un servidor local de
fixtures. El catálogo de fuentes configurables sigue teniendo 12 entradas; el candidato nativo no
tiene prioridad propia. La competición por Nivel de sincronía
ya existe y está probada con gateway falso
(`LyricsPipelineService::resolve_lyrics_and_sidecar_competing` y `compete_with_native`): solo gana un
candidato nativo estrictamente más fino, y un empate conserva la fuente genérica. Falta cablearla
cuando el spike confirme el endpoint y cuando #411 conecte el almacén de versiones de LY08 (#404 ya
creó la tabla `lyrics_versions`; ningún pipeline escribe en ella todavía y el ganador se guarda en la
fila única por formato que ya escribe el pipeline).

### 4.4 Re-verificación de #792 (2026-12-11): fuentes que no entregaban sílaba ni palabra

Origen: en una biblioteca real de 89 pistas resueltas el 2026-12-11 no había ninguna letra por
sílaba; 435 versiones eran de LRCLIB (línea), 29 de QQ, 19 de NetEase y 21 de Kugou KRC (palabra).
`lyrics_resolution_failures` mostraba `lyricsplus` con HTTP 404 en el 100 % de las pistas,
`apple_music_ttml`, `musixmatch_richsync` y `musixmatch_plain` con `not_found` en el 100 %,
`ultrastar` con «USDB search JSON parse failed» en el 100 % y muchos `policy_rejected` por el
idioma `en` por defecto. Sondeos con `curl` y solo APIs públicas, sin ninguna cuenta:

| Fuente | Estado (2026-12-11) | Evidencia y decisión |
| :--- | :--- | :--- |
| `lyricsplus` | **reparada** | El backend de la extensión YouLy+ (repositorio público `ibratabian17/LyricsPlus` en GitHub, documento de endpoints) sigue vivo en `GET https://lyricsplus.binimum.org/v2/lyrics/get?title=&artist=&duration=` (segundos): **200** con `{"type":"Word"\|"Line"\|"None","metadata":…,"lyrics":[{"time","duration","text","syllabus":[{"time","duration","text","isBackground"?}],"element"}],"processingTime":{"winnerSource","selectedSongMetadata":{"duration"}}}`, tiempos absolutos en ms; una pista sin letra es **404** con `{"error":…}`; límite de 20 peticiones por 10 s y por IP. De los servidores que lista la extensión, solo `lyricsplus.binimum.org` respondía: `lyricsplus.prjktla.my.id` devolvía Cloudflare 1033/530, `lyricsplus.prjktla.workers.dev` 404 «error code: 1042» y `lyricsplus.atomix.one` tenía un certificado TLS inválido. El servidor no impone la duración enviada, así que el parser la contrasta con la que reporta. `parse_lyricsplus_v2` y los tres servidores en `crates/syncify-lyrics-engine/src/sources/lyricsplus.rs`; la sonda real es el test `#[ignore]` `lyricsplus_live_backend_returns_synced_lyrics` |
| `apple_music_ttml` | **no disponible** (en `UNAVAILABLE_SOURCES`) | La extracción del token web (WebPlayKid) y la búsqueda siguen funcionando sin cuenta (esta última con 429 intermitentes), pero `/v1/catalog/{sf}/songs/{id}/lyrics` y `/syllable-lyrics` responden **404** `code 40403` «No related resources found for lyrics» con un id de canción conocido. Hace falta el `media-user-token` de una cuenta con suscripción, que este carril no puede ni debe usar. LyricsPlus agrega los datos de Apple |
| `ultrastar` | **no disponible** (en `UNAVAILABLE_SOURCES`) | `GET /api/v1/songs`: **404** (API retirada); la búsqueda y `gettxt` exigen sesión iniciada. No hay endpoint público que sustituya al retirado |
| `musixmatch_richsync` / `musixmatch_plain` | **sin camino anónimo**; fallo rápido | `token.get` devuelve un usertoken marcador (56 caracteres idénticos) y `track.search` con él devuelve pistas ajenas a la consulta. `is_placeholder_usertoken` lo detecta (`crates/syncify-lyrics-engine/src/sources/musixmatch.rs`) y las dos fuentes fallan en la comprobación local como `requires_auth` (sin red por pista; el marcador se cachea 10 min). Un usertoken real guardado en Ajustes → Letras (`lyrics_source_musixmatch_usertoken`) se inyecta con precedencia sobre la variable de entorno `MUSIXMATCH_USER_TOKEN` vía `lyrics_client_from_db` |
| `spotify_color` | sin cambios | `requires_auth` (cookie `sp_dc`); la credencial guardada en Ajustes → Letras (`lyrics_source_spotify_sp_dc`) se inyecta con precedencia sobre `SPOTIFY_SP_DC` vía `lyrics_client_from_db` |

`UNAVAILABLE_SOURCES` (`crates/syncify-lyrics-engine/src/config.rs`) lo consulta
`ordered_sources`, por la que pasan la cascada automática y la búsqueda interactiva: una
fuente no disponible sigue visible y habilitada en Ajustes, pero ninguna de las dos la contacta
ni gasta tiempo por pista (la sonda de credenciales de Ajustes, `probe_source`, solo cubre
Spotify y Musixmatch y no se ve afectada). Cuando exista un camino público o el usuario aporte
credenciales, basta con sacarla de la lista.

Migración `src-tauri/migrations/0150_lyrics_language_original_default.sql`: lleva
`preferred_language` de `'en'` a `'original'` y borra de `lyrics_resolution_failures` los
`policy_rejected` y los fallos de `lyricsplus`, evidencia que dejó de ser cierta (sin ello la
caché negativa semanal seguiría descartando esas fuentes hasta 7 días). Limitación conocida: la
migración no distingue a quien eligió `en` a propósito de quien conserva el valor por defecto; esa
persona debe volver a elegirlo en Ajustes → Letras.

## 5. Preservación de Enhanced LRC (sección corregida)

Cuando `elrc_content` está presente (marcaje por palabra tipo `<00:10.00>I <00:10.50>wish
<00:11.00>you`), el motor impone preservación estricta:

1. **Sidecar `.lrc`**: se escribe junto al audio con el contenido exacto
   (`resolution.generate_sidecar_lrc()` en `src-tauri/src/commands/lyrics.rs`; un fallo de
   escritura se registra con `tracing::warn!`, no aborta).
2. **FLAC VorbisComment `LYRICS`**: si el contenido es LRC (formato `lrc` o contiene `[`), la
   cadena Enhanced LRC se escribe literal (vía `metaflac`).
3. **FLAC VorbisComment `UNSYNCEDLYRICS`**: texto plano derivado con `strip_lrc_timestamps` y,
   encima, `strip_lyrics_header` (regla LY-02: la cabecera de créditos se limpia solo de la copia
   plana; `LYRICS` queda verbatim). Nunca se escribe un `UNSYNCEDLYRICS` vacío: en la rama LRC la
   etiqueta se omite si el limpiador no deja nada; en la rama de texto plano se conserva el
   contenido original como último recurso.
4. **Verificación por relectura**: tras escribir las etiquetas, el fichero se relee para
   confirmarlas.
5. **Test real**: `test_enhanced_lrc_word_synced_preservation_strict`
   (`src-tauri/src/download/lyrics.rs`): una respuesta con elrc conserva
   `sync_type = KaraokeWordSynced` y el contenido sincronizado literal. Lo complementan
   `test_cascade_priority_karaoke_over_linesynced` y `test_cascade_priority_linesynced_over_plain`
   (el orden karaoke > línea > plano que aplica la política de aceptación).

Cita errónea corregida: la revisión anterior citaba
`test_enhanced_lrc_word_level_degradation_negative`, que no existe en el árbol (0 coincidencias).
`strip_lrc_timestamps` está definida en `crates/syncify-lyrics-domain/src/lib.rs` (con una copia en
`crates/syncify-flac-writer/src/lib.rs`); `src-tauri/src/download/lyrics.rs` la re-exporta junto
al resto del contrato de dominio.

## 6. Lo que ya no existe

- **La cascada fija de 16 estrategias.** No hay lista de 16: hay un catálogo de 13 fuentes
  (`LYRICS_SOURCE_IDS`) y un despacho de 13 brazos. Las 16 filas antiguas se contraen así: las
  variantes palabra/línea de NetEase (7 y 11), LyricsPlus (8 y 8b) y LRCLIB synced (9 y 10), y las
  variantes «exact/simplified» de Musixmatch plain (12 y 14) y LRCLIB plain (13 y 15) son hoy una
  fuente cada una; las filas 1-6 y 16 se corresponden una a una. El comentario «(16 tiers)» del
  doc-comment de `orchestrate_resolution` es residual y erróneo frente a los 13 brazos.
- **Genius.** Retirado explícitamente en `src-tauri/migrations/0100_lyrics_provider_catalog.sql`
  («retire Genius (no fetcher)»): sin brazo en `fetch_source`, sin id en `LYRICS_SOURCE_IDS`,
  `DELETE` de su fila y hueco en la prioridad 4 del catálogo por defecto.
- **La ruta del prototipo `workspace/`.** La revisión anterior ya advertía que el prototipo citado
  vivía bajo `workspace/`, excluido por `.gitignore` y jamás versionado. El directorio no existe
  hoy en el árbol.
- **Rutas tipo legacy/syncify-cli.** No existe ningún directorio `legacy/` ni fichero versionado
  con esa ruta (0 coincidencias en el índice de git). Cualquier fuente externa que la cite está
  desactualizada.
- **El test `test_enhanced_lrc_word_level_degradation_negative`.** No existe; el test real es el
  citado en §5.

# ADR-0009 — Descargas nativas por servicio: alcance de destinos en beta

**Estado:** propuesto · **Fecha:** 2026-11-05
**Origen:** ronda de grilling del flujo de descargas. Amplía el alcance del ADR-0005:
«todos los servicios» significa todos los que declaran descarga, con adaptador nativo
en Rust.
**Spec:** #111 · **Tickets:** #112–#128.

## Contexto

El seed de servicios declara descarga para `qobuz`, `tidal`, `deezer` y `soundcloud`;
`spotify` y `apple_music` quedan en `supports_download = 0`
(`src-tauri/migrations/0002_normalize_schema.sql:261-266`). La migración 0064 fija
SoundCloud en `lossy` (`0064_pipeline_hardening_and_integrity.sql:193-194`).

En el árbol solo Qobuz, Tidal y Amazon tienen adaptador Rust
(`src-tauri/src/download/qobuz.rs`, `tidal.rs`, `amazon.rs`). Amazon no aparece en el
seed y su adaptador usa la API de terceros DoubleDouble, que fija `bit_depth: 24` y
`sample_rate: 48000` sin validar la entrega (`amazon.rs:57-60`, `:244-257`). Deezer y
SoundCloud solo tienen puentes Python (`scripts/services/deezer_service.py`,
`soundcloud_service.py`) que el camino de descarga no invoca; `download_bridge.py` no
se usa desde Rust.

La beta necesita descargar cualquier pista de la biblioteca, no solo las que tienen
fuente Qobuz o Tidal. El propietario decidió ampliar los destinos y portar los puentes
Python a Rust, sin dejar dos implementaciones vivas.

El orquestador, sin embargo, trata Deezer y SoundCloud como *catalog-only*
(`orchestrator.rs:2824-2833`) mientras la cola filtra por `supports_download = 1`
(`queue.rs:1292-1300`): la capacidad declarada y la real no coinciden. El puerto Python
tampoco es una base fiable: la ruta SoundCloud de `download_bridge` no llama
`authenticate()` y falla con `session=None`; Deezer no tiene tests de descarga. Ambos se
usan como especificación, no como comportamiento correcto que copiar.

## Decisión

- Los destinos de descarga de beta son **Qobuz, Tidal, Deezer, SoundCloud y Amazon**,
  todos con adaptador nativo en Rust.
- Deezer y SoundCloud se portan desde los servicios Python. Los caminos de descarga
  Python se retiran; se conservan auth, metadata y fingerprint.
- Amazon se mantiene como adaptador Rust, pero debe validar el payload y declarar la
  calidad realmente entregada. Si no puede, el ítem falla la verificación.
- Spotify y Apple Music **no** son destinos de descarga: aportan identidad, biblioteca
  y disponibilidad. Una pista solo de Spotify se enruta por SongLink a un destino con
  adaptador; si no hay, se marca «sin proveedor».
- Cada adaptador declara su matriz de formatos y calidades. La verificación física
  (formato, bit depth, sample rate, duración) manda sobre lo anunciado.
- La preferencia de destino del job ordena; no encierra. Si el destino preferido no
  puede, se pasa al siguiente según evidencia (ADR-0005).
- El piso de bitrate es por proveedor: SoundCloud 128, Deezer 320 (128 en cuentas free)
  y la matriz de cada destino. El piso global de 320 no se aplica en duro y la caída se
  declara; nunca se etiqueta lossless un MP3 de 128.
- MP3 se etiqueta con un escritor ID3v2 + portada compartido; FLAC sigue con
  `syncify-flac-writer`. Sin escritor MP3 no se cumple la promesa de ficheros exportables.
- `services.supports_download` refleja el adaptador real: Deezer y SoundCloud pasan a 1
  cuando su adaptador aterriza; hasta entonces, la cola no los ofrece como descargables.

## Consecuencias

- La beta crece: cinco adaptadores que mantener, con auth y cuotas distintas.
- Deezer y SoundCloud requieren investigación de API y auth; el puente Python es la
  especificación de comportamiento, no una dependencia de ejecución.
- Amazon deja de ser un camino opaco: su calidad se valida o no se acepta.
- El resolver necesita la capacidad por servicio (formatos y calidad) además del
  derecho por cuenta.
- Cada adaptador debe cubrir en tests:  payload inválido, downgrade de calidad, auth
  caducada y rate limit.
- Dependencias nuevas: `blowfish` y parser HLS (`m3u8` o equivalente), más un escritor
  ID3; el workspace hoy solo tiene `aes-gcm`, `md5` y escritor FLAC.
- Deezer es el camino crítico por `license_token`, `TRACK_TOKEN` y Blowfish-CBC;
  SoundCloud lo es por HLS y la normalización de OAuth.

## Actualización 2026-11-26 — D14 (#126): retirada de los caminos Python

Los caminos de descarga de `scripts/services/` se retiraron: `download_track`,
la resolución de URL/stream y el volcado a disco de Qobuz, Tidal, Deezer y
SoundCloud. Los servicios conservan auth, búsqueda, metadatos y calidad
declarada; no queda ninguna implementación Python que pueda descargar, ni ningún
fuente de producción de `src-tauri/src/` nombra `download_bridge.py` ni
construye un comando Python desde `src-tauri/src/download/`.

`scripts/download_bridge.py` sobrevive como **tombstone**, no como puente: falla
con un envelope JSON y exit 1. Dos suites Rust siguen exigiendo su presencia y
su contrato histórico de override por entorno
(`src-tauri/tests/python_module_hygiene_test.rs` y
`src-tauri/tests/qobuz_credentials_leak_test.rs`); borrarlo exige tocar
`src-tauri/**`, fuera del alcance Python/docs de D14. La deuda queda registrada
como D-13 en `docs/Deuda_Tecnica_y_UX.md`.

Dos precisiones que el puente Python nunca aportó como referencia de
comportamiento:

- La ruta SoundCloud no autenticaba: `get_soundcloud_service` construía el
  servicio sin credenciales y `download_track` fallaba con `session=None`. No
  era un camino funcional y no se usa como especificación.
- El prefijo `OAuth ` duplicado (`OAuth OAuth ...`) es un bug del cliente Rust
  que construye la cabecera, no del puente. Se corrige en D12 (#124).

El puerto nativo de Deezer y SoundCloud (D11 #123 / D12 #124) sigue pendiente;
su contrato vive en esos tickets y en el historial de git, no en una segunda
implementación viva. Deezer conserva `resolve_blowfish_key` y la clave pública
como contrato de seguridad que el puerto reutiliza.

## Enmienda 2026-12-24 — La descarga de Deezer sale del plan

**Decisión del dueño** (llamada, 2026-12-24 08:05 UTC): se quita del plan la
descarga desde Deezer; se quedan la importación y el catálogo de Deezer.
Queda pospuesta, no descartada: «quizás después lo agreguemos». El ticket del
adaptador, D11 (#123), se cierra como *not planned* y se puede reabrir.
SoundCloud (D12, #124) sigue en el plan, y este cambio no toca código: Deezer
ya no ofrecía descarga y `services.supports_download` sigue en 0 para él.

**Motivo.** El dueño había fijado que Deezer se quedaba solo si aportaba
música que no está en otro servicio. Su agente lo midió en solo lectura sobre
su biblioteca, contra Qobuz y Tidal con sus sesiones y la API pública de
Deezer:

- **Medido:** 23,668 pistas; 10,380 sin fuente de Qobuz ni Tidal. En una
  muestra aleatoria de 500 de esas 10,380: 486 (97.2 %) sí están en Qobuz o
  Tidal, 4 (0.8 %) solo aparecen en Deezer, 8 (1.6 %) no están en ninguno de
  los tres y 2 quedaron sin comprobar por un error 400 de Tidal. Las 4 son de
  4 álbumes y 4 artistas distintos.
- **Control:** 50 pistas con fuente conocida de Qobuz o Tidal; las 50 se
  encontraron.
- **Extrapolado:** unas 83 pistas exclusivas de Deezer en las 10,380 (IC 95 %
  de 32 a 212), un 0.35 % de la biblioteca.
- **Precisiones:** el informe pone las 4 en el grupo de coincidencia por
  título, artista y duración, pero tres coinciden por ISRC exacto, así que
  serían del grupo de ISRC; el total no cambia. Un control de 50 aciertos no
  descarta que la búsqueda falle hasta en cerca de un 6 % de los casos, así que
  las 4 son exclusivas probables, no confirmadas.
- **Límite:** mide la biblioteca del dueño, no el catálogo completo de Deezer.

**Pendiente, no decidido:** marcar como «Only on Deezer» las pistas que solo
existan ahí, para conseguirlas por otra vía, y enlazar a Qobuz o Tidal las
unas 10,000 pistas sin fuente que la muestra indica que sí están ahí. Ninguna
de las dos se ha pedido todavía.

## Actualización 2026-12-25 — D12 (#124, #460, #467): adaptador de SoundCloud

**Pedido del dueño** (2026-12-24 19:20 y 19:25 UTC): implementar lo pendiente de
descargas, incluido SoundCloud, y fusionarlo en `main`.

**Qué se baja.** El original de `/tracks/{id}/download` cuando el autor activó la
descarga, se pide lossless y el fichero es FLAC o WAV; si no, el transcoding
`hls`/`progressive` sin cifrar (AAC 160 en fMP4, o MP3 128).

**Qué no.** Transcodings `*-encrypted-hls`, playlists con `EXT-X-KEY`,
previsualizaciones (`snipped`, `policy=SNIP`) y pistas `BLOCK`. No se rompe
ninguna protección y no se extrae el `client_id` de la web de SoundCloud.

**Riesgo conocido.** Los términos de SoundCloud prohíben copiar contenido salvo
cuando quien lo subió permite la descarga. Guardar el stream de una pista sin
descarga activada queda fuera de ese permiso y puede costar la cuenta.

**Enrutado.** Con lossless pedido se intentan antes las fuentes lossless vía
SongLink; SoundCloud queda de último y solo entrega con pérdida si se permite
degradar. La migración 0156 pone `supports_download = 1`.

**Spike (#460), sin cuenta real.** Probado solo con servidores locales:

| Incógnita | Estado |
|---|---|
| ¿Basta OAuth, o hace falta `client_id`/`app_version`? | **Desconocido.** Se envía OAuth (como la importación) y el `client_id` solo si las credenciales lo traen. |
| Prefijo `OAuth OAuth` | Resuelto: el token se normaliza en descarga, importación y catálogo. |
| Forma del m3u8 | **Desconocido** contra el servicio; se aceptan maestra y de medios, URIs relativas o absolutas. |
| Cuántas pistas solo tienen stream protegido | **Desconocido.** |
| Formatos de `/download` | **Desconocido**; se comprueba la cabecera del fichero. |

## Preguntas abiertas

- Matriz exacta de formatos y calidades de Deezer; la fija el puerto.
- ¿El último chunk parcial de Deezer va cifrado? ¿`gw-light` exige `input` y `cid`?
- ¿Amazon se queda en beta o detrás de un flag si la verificación no es fiable?
- Orden por defecto de destinos: prioridad configurada, con Qobuz y Tidal delante.

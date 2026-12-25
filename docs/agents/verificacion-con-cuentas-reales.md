# Verificación con cuentas reales en la máquina del dueño

Guía para el agente local del dueño. Cubre los cinco issues que ningún agente en
la nube puede cerrar porque necesitan las cuentas, las credenciales o la
biblioteca del dueño: #56, #57, #182, #192 y #496. Cada sección dice qué
comprobar, cómo hacerlo y qué pegar de vuelta.

## Reglas para todas las comprobaciones

1. **Solo lectura.** La base se abre siempre con `sqlite3 -readonly`. Nada de
   `INSERT`, `UPDATE`, `DELETE`, `VACUUM` ni `PRAGMA` que escriba. No se
   reescriben etiquetas de ficheros, no se borra ni se mueve nada de la
   biblioteca ni de las descargas.
2. **La única escritura permitida es la que hace la propia app** cuando el dueño
   conecta una cuenta o pulsa sincronizar, como haría en un uso normal.
3. **Sin secretos en ningún sitio.** Tokens, cookies, ARL, `client_id`,
   developer tokens y similares no se escriben en el repo, en un fichero de
   prueba, en el informe ni en el chat. Si un comando necesita un token, va en
   una variable de entorno de esa misma terminal y se borra al terminar
   (`unset`). Antes de pegar cualquier salida, revisa que no lleve un token, un
   correo o una ruta personal completa.
4. **No se sube nada de la biblioteca al repo.** El informe lleva conteos,
   estados HTTP, nombres de claves y como mucho tres ejemplos de título y artista
   por grupo, nunca listados completos.
5. **Mide, no supongas.** Lee el esquema real (`.schema <tabla>`) antes de cada
   consulta; si una columna no existe, dilo y sigue sin ella. Separa en el
   informe lo comprobado de lo inferido.
6. Si algo falla, el informe dice en qué paso, con el mensaje de error exacto
   (sin secretos). Una conclusión negativa razonada también cierra un issue.

**Rutas habituales en Linux:** base en `~/.local/share/com.syncify.app/syncify.db`
y log en `~/.local/share/com.syncify.app/logs/syncify.log` (el log a fichero
solo existe si está activo en Settings). Si no están ahí, busca dentro de
`~/.local/share/com.syncify.app/` y di cuál usaste. Para una instantánea
redactada del estado (logs, base en solo lectura y censo de descargas) existe
`tools/debug-snapshot.sh`.

**Copia de trabajo.** Para las consultas largas, copia antes la base a una
carpeta temporal fuera del repo (`sqlite3 -readonly <base> ".backup /tmp/syncify_check.db"`)
y consulta la copia.

## #56 — SoundCloud contra la API real

Qué se busca: que los likes de SoundCloud se importen de punta a punta con la
cuenta real (registro D-01 de `docs/Deuda_Tecnica_y_UX.md`).

1. En la app, conecta SoundCloud en Accounts si no está conectado. El dueño hace
   el inicio de sesión; el agente no teclea credenciales.
2. Apunta la hora y pulsa «Sync now» en la cuenta de SoundCloud. Espera a que
   termine.
3. Consulta en solo lectura (ajusta nombres tras leer el esquema):
   - número de pistas con fuente de SoundCloud: filas de `track_sources` cuyo
     `service_id` es el de `services.name = 'soundcloud'`;
   - cuántas de esas tienen artista, álbum, portada y fecha de alta del like;
   - cuántas se añadieron desde la hora apuntada.
4. Compara con el número de likes que muestra SoundCloud en su web para esa
   cuenta.
5. Busca en el log, desde la hora apuntada, las líneas de la sincronización de
   SoundCloud con error o aviso.

**Pegar de vuelta:** fecha y versión de la app; likes en SoundCloud; pistas con
fuente SoundCloud antes y después; cuántas con artista, álbum, portada y fecha;
errores del log por etapa (autenticación, listado, enriquecimiento, guardado);
veredicto «pasa» o «falla en la etapa X».

## #57 — Apple Music contra la API real

Qué se busca: que canciones, álbumes y playlists se importen con el storefront
de la cuenta, recorriendo toda la paginación, y que una migración funcione con
la cuenta real (registro D-01).

1. Conecta Apple Music en Accounts como lo hace el dueño normalmente. Si la app
   pide un developer token, se queda en la app: no se copia a ningún otro lado.
2. Apunta la hora y sincroniza la cuenta de Apple Music.
3. Consulta en solo lectura: pistas, álbumes y playlists con fuente de Apple
   Music antes y después, y el storefront que quedó guardado para la cuenta.
4. Compara con los totales que muestra la app Música o la web de Apple Music
   para esa cuenta (canciones, álbumes, playlists).
5. En el log, busca las peticiones paginadas: cuántas páginas se pidieron y si
   la última no traía `next`.
6. **Migración:** solo si el dueño lo aprueba en el momento, prueba una migración
   pequeña (por ejemplo, una playlist de prueba de 5 pistas) desde Apple Music a
   otro servicio suyo, con vista previa. No migres la biblioteca entera.

**Pegar de vuelta:** storefront; totales en Apple frente a totales importados
(canciones, álbumes, playlists); páginas recorridas y si la última cerró sin
`next`; resultado de la migración pequeña si se hizo; errores del log; veredicto.

## #182 y #192 — Letras nativas de Tidal

Qué se busca: confirmar si el endpoint nativo de letras de Tidal entrega letra,
idealmente sincronizada, con el token de una cuenta real. Su forma esperada y
el estado están en `docs/LYRICS_PROVIDER_MATRIX.md` (§4.3). #192 depende de
este resultado: si el endpoint funciona, la competición por nivel de sincronía
ya está cableada y solo falta confirmarla con una descarga real.

1. El dueño da el `access_token` de su cuenta de Tidal solo para esta terminal.
   Nunca lo pegues en el informe.
2. Corre la sonda que ya está en el repo, con una pista conocida que tenga letra
   y el país de la cuenta:

   ```bash
   export SYNCIFY_TIDAL_ACCESS_TOKEN='…'
   SYNCIFY_TIDAL_TRACK_ID=24167 SYNCIFY_TIDAL_COUNTRY_CODE=MX \
   cargo test --locked --test tidal_native_lyrics_live_test -- --ignored --nocapture
   unset SYNCIFY_TIDAL_ACCESS_TOKEN
   ```

   La sonda vive en `src-tauri/tests/tidal_native_lyrics_live_test.rs`.
   Repite con dos pistas más: una con letra sincronizada conocida en otras
   fuentes y una instrumental.
3. **Solo para #192:** con Ajustes → Letras → Tidal activado, descarga desde
   Tidal una pista cuya letra nativa haya salido sincronizada en el paso 2.
   Después, en solo lectura, mira qué fuente y qué nivel de sincronía quedaron
   guardados para esa pista, y si el `.lrc` y la etiqueta del fichero coinciden.

**Pegar de vuelta:** por cada pista probada, el status HTTP, las claves del
payload (`subtitles`, `lyrics`, otras) y si la letra venía por línea, por
palabra o plana, más las dos primeras líneas como máximo; para #192, la fuente
y el nivel guardados y si ganó la nativa. Si el endpoint falla, el status y el
mensaje exactos (sin el token).

## #496 — Metadatos y letras de las descargas del 2026-11-30

Qué se busca: el censo en solo lectura de las pistas descargadas el 2026-11-30
(registro en `docs/historico/Errores-Pruebas-2026-11-30.md`, §5), con el mismo
método que el censo MF-MEDIA-07 de
`docs/historico/Errores-Pruebas-2026-10-13-flujo-limpio.md`.

1. En la copia de la base, lista las rutas de las filas de `downloads` con
   `downloaded_at` del 2026-11-30 (comprueba el nombre de la columna en el
   esquema) y cuenta cuántas son y cuántos ficheros siguen existiendo.
2. Para cada FLAC, lee las etiquetas sin escribir (`metaflac --export-tags-to=- <fichero>`
   y `metaflac --list --block-type=PICTURE <fichero>`), y para cada MP3 o M4A
   con `ffprobe -hide_banner <fichero>`.
3. Cuenta, sobre el total:
   - presencia de TITLE, ARTIST, ALBUM, ALBUMARTIST, TRACKNUMBER, DISCNUMBER,
     ISRC y fecha (DATE, YEAR u ORIGINALDATE);
   - `MUSICBRAINZ_ALBUMID` y `MUSICBRAINZ_TRACKID`;
   - portada embebida;
   - `LYRICS`, `UNSYNCEDLYRICS` y sidecar `.lrc` junto al fichero;
   - tipo de letra en el `.lrc`: por sílaba o palabra (marcas `<mm:ss.xx>`
     dentro de la línea), por línea (`[mm:ss.xx]` solo al inicio) o plana;
   - letras que empiezan con restos de cabecera o créditos (título, artista,
     «Provided to…», «Written by…», compositores).
4. Para las letras, compara la fuente y el nivel guardados en la base con lo que
   hay en el fichero.

**Pegar de vuelta:** una tabla con cada campo y su conteo «presente / total»;
el reparto de tipos de letra; cuántas letras traen restos de cabecera, con tres
ejemplos de primera línea como máximo; diferencias entre base y fichero. Nunca
digas «todas» si el conteo no es completo.

## Cómo se cierran

Con el informe pegado en el chat de Syncify, un agente con acceso al repo
registra la evidencia fechada (sin datos personales) en el issue y en el
documento que corresponda: D-01 para #56 y #57, `docs/LYRICS_PROVIDER_MATRIX.md`
para #182 y #192, y el registro de pruebas del 2026-11-30 para #496. Si algo
falla, se abre el defecto con su repro y el issue queda abierto.

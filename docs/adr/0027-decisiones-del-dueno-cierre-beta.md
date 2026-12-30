# ADR-0027 — Decisiones del dueño en la prueba de cierre de beta

**Estado:** aceptado (decisiones del dueño; la implementación va por partes, ver
«Consecuencias») · **Fecha:** 2026-12-22

Este ADR guarda, con fecha y origen, las reglas de producto que el dueño fijó
el 2026-12-22 mientras probaba la 0.6.6 en su portátil y respondía a la
auditoría de calidad. Hasta hoy solo vivían en el chat de trabajo; desde el
2026-12-22 la regla del dueño es que ninguna decisión ni contexto se quede solo
fuera del repo.

Las reglas de diseño visual de la misma sesión (pestañas, títulos, pastillas,
errores y avisos) están en `docs/design-system.md`, sección «Reglas de diseño
acordadas con el dueño». La auditoría completa está en
`docs/auditoria/qa-cierre-beta-2026-12-22/README.md`.

## Contexto

- El dueño probó la 0.6.6 y reportó fallos uno por uno. La sesión de cierre los
  numeró del 1 al 58 («informe N» en este documento; **no** son números de
  issue de GitHub) y los fue corrigiendo en el PR borrador #938
  (`claude/beta-close-fixes`). Lo que necesita Rust y no se pudo compilar en la
  sesión se agrupa en un PR de Rust aparte, junto con #939.
- Las horas son UTC. «Llamada» indica que el dueño lo dijo por voz; el
  reconocimiento de voz puede haber cambiado alguna palabra, por eso se cita el
  sentido y no siempre la frase literal.
- Las decisiones se tomaron como respuesta a una propuesta concreta. Cuando el
  dueño delegó la elección («elige la mejor opción»), se indica.

## 1. Importación e identidad de pistas (informe 44)

Origen: llamada, 21:10–21:16.

1. **Recopilatorios y bandas sonoras:** se importa la pista del álbum original,
   no la del recopilatorio. Ejemplo del dueño: «Angels» de Robbie Williams se
   importa de *Life Thru a Lens*, no de *Better Man*. Es una preferencia de
   importación activada por defecto. Si la versión del recopilatorio es otra
   grabación (en vivo, regrabada, otro edit), esa se queda tal cual.
2. **Sencillos:** si el usuario guardó solo la pista del sencillo, se enlaza a
   la pista del álbum para que no quede suelta. Si guardó **las dos** (sencillo
   y pista del álbum), se quedan las dos.
3. **Grabaciones distintas** (en vivo, regrabada, radio edit) siempre aparte.
4. **Original y remaster:** si suenan distinto, separadas; si son idénticas o
   solo cambian cosas mínimas, se unen. En la práctica: mismo ISRC = misma
   grabación; ISRC distinto se queda separado salvo evidencia fuerte; la duda
   va a Reviews en lugar de unirse sola.
5. **Explícita y clean:** siempre la explícita, de preferencia; la clean solo si
   es la única. Aplica a importar, descargar y migrar. Hallazgo de la sesión:
   la marca de explícita de Qobuz hoy solo se lee al descargar, no al importar;
   el PR de Rust tiene que añadirla.
6. **En vivo:** si el usuario tiene guardada la versión en vivo, se importa como
   en vivo. Nunca se cambia por la de estudio ni se une con ella. La regla 1 no
   toca pistas en vivo.

## 2. Ediciones (11 reglas)

Origen: el dueño pidió investigar a fondo los casos de ediciones deluxe
(llamada, 21:14–21:15) y aprobó la lista completa con «Sí, así» (21:17:58).
Base: según la IFPI, el mismo ISRC identifica la misma grabación en cualquier
lanzamiento y formato, y una mezcla, edición o duración distinta lleva ISRC
nuevo; el remaster es la excepción, porque a veces conserva el código, así que
el ISRC solo no basta para decidirlo.

1. **Deluxe con el mismo máster** (mismo ISRC, duración ±2 s): una sola pista,
   bajo el álbum que guardó el usuario.
2. **Deluxe remasterizada:** sigue la regla de remaster (sección 1.4): si suena
   distinto, aparte; si hay duda, a Reviews.
3. **Versión extendida o más larga:** siempre aparte.
4. **Extras** (tomas alternas, demos, remezclas nuevas, disco en vivo): pistas
   propias de la deluxe, nunca unidas a la de estudio.
5. **Ediciones por país con otras pistas:** las pistas comunes una sola vez y
   las extra solo en esa edición.
6. **Reedición con otro sello y el mismo ISRC:** se unen.
7. **Regrabaciones del artista** (como las «Taylor's Version»): aparte, nunca
   sustituyen a la original.
8. **Mono y estéreo:** aparte.
9. **Versión en otro idioma:** aparte.
10. **Feat nuevo o remix:** aparte.
11. **Hi-res y calidad CD con el mismo ISRC:** una sola pista, con la mejor
    calidad.

Qobuz y Tidal traen la edición en un campo propio; Spotify solo en el título,
así que con Spotify la regla 2 dependerá más de Reviews.

## 3. Instrumentales y karaoke

Origen: el dueño pidió «elige la mejor opción» (21:20). Elección:

- Siempre aparte de la original, nunca unidas.
- La de karaoke toma la letra de la original: sincronizada solo si la duración
  coincide; si no, la letra sin tiempos.
- La instrumental pura no busca letra.

## 4. Letras

**Elección y limpieza (informe 45).** Origen: llamada, 21:17:58; umbral
confirmado a las 21:19:07.

1. **Elegir la letra:** primero la calidad (nivel de sincronía) y el porcentaje
   de coincidencia; a igualdad, la explícita.
2. **Cabeceras fuera:** se quitan las líneas de título, artista y similares
   también de las letras sincronizadas, no solo de la copia plana.
3. **Descensurar:** la palabra censurada (como «f**k») se restaura desde otra
   fuente sin censura que coincida en esa misma línea. Nunca se adivina; si
   ninguna fuente la trae, se queda como está.
4. **Pausas:** en letras sincronizadas por sílaba o palabra, si después de la
   última palabra de una línea hay un hueco largo, se inserta «…» como pausa
   instrumental. Umbral de 5 s.

Los puntos 1 a 4 y la sección 3 están en el motor desde el 2026-12-23 (#852);
el detalle vive en `docs/features/lyrics.md`, §2.3, §2.8 y §2.9.

**Visualización (informe 56).** Origen: llamada, 21:32–21:33.

- Tres estados de línea: las ya cantadas apagadas, la actual nítida y
  resaltada, las siguientes en tono intermedio.
- Progreso dentro de la línea: relleno tipo karaoke que avanza por palabra o
  sílaba, y lo demás atenuado. Además, un brillo suave en la sílaba (o palabra)
  que suena.
- Avance entre líneas más suave y fluido. Con «reducir movimiento» no hay
  barrido ni brillo.
- Nunca dos letras dibujándose a la vez (informe 55): la tarjeta del mini
  reproductor se cierra al abrir la pantalla completa.

## 5. Duplicados

**Pantalla de duplicados (informe 46).** Origen: el dueño pidió investigar
primero y traer opciones (21:22) y eligió «lado a lado» (21:27).

- Cada grupo muestra sus versiones lado a lado con calidad, duración, ISRC,
  álbum, servicio y si está descargada.
- La versión que se queda viene preseleccionada según las reglas de las
  secciones 1 y 2 (álbum original, explícita, mejor calidad), y el usuario
  puede cambiarla.
- Tres acciones: **unir**, **dejar separadas** (esa propuesta no vuelve a
  salir nunca) o **mandar a Reviews**.
- Unir sigue sin borrar audio y se puede deshacer, como hoy.

**Conteo (decisión de la auditoría, 22:17).** Los duplicados se cuentan por
grupos en todas las vistas (Dashboard, Reviews, Duplicates), y cada grupo se
puede desplegar por separado para ver sus pistas.

## 6. Álbumes repetidos y vacíos (informes 42 y 43)

- El dueño quiere integrar las ediciones de un mismo álbum que reparten pistas
  distintas (ejemplo: *1* de The Beatles aparece tres veces: Remastered 2015,
  Remastered y a secas) (llamada, 21:08).
- **Antes de quitar nada hay que investigar por qué se muestran y si deberían
  estar vacíos** (llamada, 21:09). Nada se borra ni se oculta sin su decisión.
- La consulta de solo lectura que corrió el agente del dueño (22:30) contó
  8,364 álbumes sin pistas, todos marcados como stub: 8,184 no favoritos y 180
  favoritos.
- **Criterio de borrado** (dueño, 22:35, por el canal principal): primero
  corregir lo que los crea y respaldar la base; después borrar solo los que no
  tienen pistas, ni UPC, ni ningún ID de servicio o de MusicBrainz, ni son
  favoritos ni pertenecen a una colección. Los que tienen UPC o ID se ligan a
  su álbum real o van a Reviews.
- **Conteo exacto** (segunda consulta de solo lectura del agente del dueño,
  23:57): 2,988 álbumes cumplen ese criterio. Todos tienen artista y portada, y
  todos se crearon el 2026-12-11, igual que 27,750 de los álbumes de la base,
  así que la fecha no distingue nada. Fuera de ese conjunto, entre los álbumes
  sin pistas hay 191 favoritos, 5,384 con UPC, 156 con algún ID de servicio o
  de MusicBrainz y 47 con pertenencia a una colección.
- **Causa:** la hipótesis de la sesión es que la importación crea el álbum
  nuevo cuando la pista ya estaba en otro, y la pista se queda en el anterior.
  Encaja con los números (artista y portada en todos) y #938 añade un test que
  reproduce esa ruta, pero sigue siendo una inferencia sobre la base del dueño.
  #938 también corrige la creación: si la pista ya existía, la importación la
  liga a la edición nueva (`track_album_links`) en vez de dejar ese álbum
  vacío, y si la nueva es el álbum original y la pista estaba en un sencillo o
  una recopilación, la pasa al original (reglas del informe 44, probado en los
  dos órdenes). Además, cada importación y cada arranque descartan los álbumes
  vacíos sin identidad que hayan quedado (el dueño eligió «en cada arranque»,
  2026-12-23 00:09). El detalle técnico está en ADR-0028.
- **Aprobado** (dueño, 23:58: «Si», a la pregunta de añadir la limpieza con
  respaldo): la limpieza de los 2,988 va en #938, y en el portátil Syncify hace
  primero una copia completa de la base y luego borra solo los que cumplen el
  criterio. Solo corre cuando #938 esté en `main` y el dueño actualice; ese
  merge se le pregunta aparte.
- Los 5,384 álbumes sin pistas con UPC no se borran: se ligan a su álbum o van
  a Reviews.

## 7. Decisiones de la auditoría

Origen: llamada, 22:16–22:22, respondiendo a las seis preguntas de
`docs/auditoria/qa-cierre-beta-2026-12-22/00-fix-list.md`.

1. **Corazón de álbum y artista:** el cambio llega también al servicio cuando
   su API lo permita. Donde no se pueda, se queda en Syncify con la etiqueta
   «Local favorite», y la siguiente sincronización no lo deshace.
2. **Conteo de duplicados:** por grupos, cada grupo desplegable (sección 5).
3. **Pistas de un álbum:** cuando difieren, se muestran las dos cifras, las del
   usuario y las del lanzamiento, como «8 of 12».
4. **Calidad en Library:** el filtro se separa en dos, **Hi-Res** y
   **Lossless**. La pastilla que «es muy intrusiva» es la insignia de calidad
   de cada pista, en la columna de calidad de la lista de pistas (la que
   muestra el formato y los bits, p. ej. «FLAC 16/44.1»), no el filtro (dueño,
   en llamada, 2026-12-23, por el canal principal). Esa insignia queda más
   pequeña con los mismos colores (#938, c3999ad: 10 px y alto de línea de
   16 px, antes 11 px con relleno vertical).
5. **Exportar M3U:** a cualquier carpeta que el usuario elija, manteniendo las
   comprobaciones de extensión y de carpetas del sistema.
6. **Título de Library:** «Library», con las pestañas dentro de la tarjeta de
   cabecera. Regla general en `docs/design-system.md`.

Además, el dueño pidió buscar en toda la app los mismos cuatro tipos de fallo
que salieron en Playlists (22:20): descargas que ignoran el límite de calidad,
avisos de éxito cuando no se hizo nada, botones sin acción y carpetas que el
sistema elige y el backend luego rechaza.

## 8. Funciones de la interfaz pedidas en la prueba

| Informe | Decisión | Origen |
|---|---|---|
| 26 | Búsqueda unificada en toda la app, con el modelo de la búsqueda global Ctrl+F (acotar por artista, pista o álbum) y siempre sobre todos los datos, no sobre lo cargado en pantalla | sesión del 2026-12-22, registro del cierre |
| 28, 29 | Reproductor completo: artista y álbum llevan a su vista; sin la píldora sobre la portada | sesión del 2026-12-22 |
| 31 | Panel de créditos por rol como en Qobuz y Tidal, y los mismos créditos escritos en las etiquetas de los ficheros descargados | sesión del 2026-12-22 |
| 34 | Letras del mini reproductor: **sin** aparecer al pasar el cursor; un botón abre una tarjeta que sube desde el mini reproductor y se queda fija hasta cerrarla. Sustituye al diseño por hover del 2026-12-18 | sesión del 2026-12-22 |
| 35 | «Up next» junto a «Back to Library»; si no hay siguiente, «End of queue» en el mismo sitio | sesión del 2026-12-22 |
| 36 | Poder elegir el servicio desde el que se reproduce una pista (hoy solo Qobuz y Tidal reproducen en la app): abrirla en el servicio elegido buscando por ISRC y seguir desde el mismo segundo | sesión del 2026-12-22 |
| 38 | Migrate con la misma cobertura en todos los destinos (Qobuz → Qobuz como referencia): buscar álbumes y artistas en el destino aunque no estén en local, playlists en Spotify y Apple Music, compras de Qobuz como álbumes favoritos | sesión del 2026-12-22 |
| 40 | Accounts: botón partido «Sync now» con «Sync all accounts», como el selector de calidad de las descargas | llamada, 21:04 |
| 41 | Vista Account del modal de servicio ordenada (cuenta y estado arriba, detalles, botones juntos con Disconnect aparte), igual en todos los servicios y sin scroll horizontal | llamada, 21:05–21:06 |
| 47 | La insignia «en N playlists» va centrada en la fila y al tocarla muestra las playlists, cada una abre su vista | llamada, 21:23 |
| 48 | La reproducción no se detiene al final de una pista si queda cola | llamada, 21:23 |
| 49 | Menú contextual: primero comprobar que cada acción funcione y esté ligada a comportamiento real; después definirlo en un solo lugar y llevarlo a toda la app (cola, reproductores, búsqueda, playlists, tarjetas de álbum y artista) | llamada, 21:24 |
| 50 | Temas de servicio con la paleta real de cada marca | llamada, 21:26 |
| 51 | Settings: Appearance una sola vez; revisar que cada ajuste tenga efecto real y arreglar los que no, sin quitar ninguno (incluye los ajustes ocultos sin lector) | llamada, 21:27–21:28 |
| 52 | Investigar por qué no salen portadas animadas en el reproductor completo | llamada, 21:28 |
| 53, 54 | Vista de artista: «Play all» y aleatorio con todas sus pistas; «Download All» con selector de calidad (por defecto el límite configurado), y lo mismo en todos los botones de «descargar todo» | llamada, 21:29 |
| 57 | Cola interactiva: tocar para reproducir, seleccionar varias, arrastrar para reordenar, quitar, vaciar y menú contextual | llamada, 21:32 |
| 58 | Metadata: editar según si la pista está descargada (se escribe en el fichero y en la biblioteca) o no (se guarda en la biblioteca y se aplica al descargar), con la misma selección y menú que el resto de la app; además edición múltiple, completar desde el servicio o MusicBrainz con vista previa, cambiar portada, volver al original y editar créditos | llamada, 21:33 |

## 9. Reglas de trabajo

- **Arreglar, no quitar** (llamada, 21:28: «No, no los quites, arréglalos, no
  quites nada»). Una auditoría o un arreglo repara funciones rotas; no las
  elimina. Lo único que sale es lo repetido (como el Appearance duplicado).
- **Cada función ligada a comportamiento real** (21:24 y 21:28): antes de
  centralizar o propagar algo, se comprueba que haga lo que dice.
- **Auditoría por partes** (llamada, 21:35): revisión manual de cada vista
  (congruencia de datos, diseño, que la función exista y funcione, casos
  límite), repartida en partes y con una pasada final que cruza vistas. El
  resultado está en `docs/auditoria/qa-cierre-beta-2026-12-22/README.md`.
- **Merge a `main` en cuanto el CI está en verde y sin conflictos**, sin
  preguntar cada vez (llamada del 2026-12-23: «Quiero que siempre vayas
  fusionando todo en main para irlo probando»). Sustituye a la regla anterior,
  que pedía un sí por cada merge.
- **Decisiones y contexto al repo de inmediato** (regla del dueño del
  2026-12-22 para todos sus proyectos): nada se queda solo en el chat de
  trabajo.

## Consecuencias

- La limpieza de la sección 6 va en #938. Las secciones 1 a 3, la parte de
  elección y limpieza de la sección 4, las acciones de «dejar separadas» y
  elegir cuál queda de la sección 5, el enlace o envío a Reviews de los
  álbumes vacíos con UPC (sección 6), el corazón (7.1) y los informes 31, 36,
  38 y 51 (ajustes ocultos) necesitan Rust. Van en un PR de Rust aparte, que comprueba el CI.
- Lo que ya está hecho en #938 lo dice la tabla de ese PR; este ADR no lleva la
  cuenta del avance. El relevo del día está en
  `docs/historico/HANDOFF-2026-12-22.md`.
- `docs/adr/0003-seleccion-de-edicion.md` y `docs/adr/0017-motor-de-letras-v2.md`
  remiten aquí con una enmienda de una línea: las reglas viven en un solo
  sitio.

## Enmienda 2026-12-23 — Enviar playlists a las cuentas (#888)

«Agrégalo.» (llamada, 23:17 UTC), en respuesta a si Syncify debía poder enviar
playlists a las cuentas de Spotify, Tidal o Qobuz «siempre con vista previa y tu
confirmación antes de cada envío». Entra antes de cerrar la beta. Las reglas del
envío están en la enmienda de `docs/adr/0012-playlists-entidad-y-escritura.md`.

## Enmienda 2026-12-25 — Cierre de beta: Plexamp, álbum completo y decisiones deterministas

- **Decisiones tipadas (A1).** Aprobados los cuatro cambios mínimos de la
  auditoría de `docs/features/decisiones-tipadas.md`. `DT-B` y `DT-C` entran
  antes de cerrar la beta; `DT-P1` y el puerto del modelo siguen siendo
  post-beta.
- **Álbum completo (A2).** Aprobados: escuchar o agregar cada pista que falta
  desde su fila, «Add all missing» en la cabecera del álbum, carga automática de
  la lista completa al abrir («Refresh Album» se queda como recarga manual) y la
  misma vista para la discografía de un artista. La edición más completa sigue
  siendo la de por defecto. El detalle está en
  `docs/features/track-browser.md`.
- **Ganancia de reproducción (A3).** `PlaybackGainSettings` (ReplayGain y AGC)
  se conecta al motor de audio nativo dentro de #1008, junto con autoplay, radio
  de pista y ecualizador de 10 bandas.
- **Orden y merges (A4).** Cada PR se fusiona a `main` cuando su CI está en
  verde y su revisión independiente está publicada, en este orden: PR de estas
  decisiones → #1008 → #1009/ediciones → corazones y UPC → auditoría QA
  (WP-9..25) → instalador Linux → limpieza de ramas remotas al final, solo con
  aprobación explícita del dueño.

## Sesión caducada y cuenta bloqueada (2026-12-29)

- Un 401 es un veredicto sobre la cuenta: se comprueba una vez en el endpoint
  de usuario y, confirmado, no sale ninguna petición más con esa sesión, ni
  las de descargas ya en vuelo. Las filas prueban otro servicio si
  `allow_fallback` lo permite o esperan la reconexión sin gastar reintentos.
- `USER_BLOCKED` de Qobuz es un veredicto propio: reconectar no lo arregla. No
  se envía nada más con esa cuenta, no se rota a otra del mismo servicio y la
  cola de Qobuz se para entera (tampoco se vuelca a Tidal). Solo se vuelve a
  comprobar cuando la persona lo pide.
- Al reconectar no se re-encola nada sin que la comprobación de la cuenta haya
  salido bien.
- Un 403 sin ese código sigue siendo ambiguo: no marca la cuenta ni corta el
  paso al otro servicio.
- Nada de esto sube los límites de ritmo ni añade comportamiento pensado para
  pasar desapercibido.
- Toda petición con la credencial de una cuenta de Qobuz o Tidal sale por un
  único punto (`syncify_core_domain::account_http::send`), que se niega antes de
  enviar y juzga la respuesta. Ningún otro código escribe esa cabecera.
- Tres 401 seguidos sin ningún éxito pausan el servicio aunque el endpoint de
  usuario responda bien. Una comprobación no concluyente (red, 5xx, 429, 403)
  también lo pausa. La espera crece hasta un tope y se reanuda sola.
- Un login que no se pudo comprobar deja la cuenta en espera («Checking
  account») y se reintenta solo. Si la cuenta estaba bloqueada, sigue
  bloqueada: solo la libera una comprobación con éxito pedida por la persona,
  sin reintentos automáticos ni uso de otra cuenta.
- Un lote (migración, deshacer, envío de playlist) se corta en el primer
  rechazo y lo que falta queda pendiente, no fallido.

> Notas de la versión 0.6.7 (tag `v0.6.7`, 2026-12-29). Histórico; las
> limitaciones vigentes del proyecto se declaran en `README.md`
> §"Verification and limitations". **Retirada el mismo 2026-12-29** por decisión
> del dueño: ante una cuenta rechazada por el servicio, la app seguía pidiendo
> cada canción de la cola.

Syncify v0.6.7 — descargas completas y letras con todas las voces

Antes de publicar esta versión se revisaron más de cuatro mil descargas reales
y sus registros, y se corrigió la causa de cada fallo encontrado. Trae 25
migraciones, de la 0154 a la 0180. Se aplican solas al arrancar.

## Lo primero al actualizar

- **Reintenta las descargas fallidas.** «Retry failed» las pasa por los arreglos
  nuevos.
- **Busca las canciones recortadas** en Settings › Downloads › «Find trimmed
  songs». Las versiones anteriores podían cortar el final o el fundido. Se
  vuelven a bajar solo si lo confirmas, y el fichero actual se conserva hasta
  verificar el nuevo.
- **Completa las etiquetas** con Settings › Metadata › «Revalidate All».
- **Limpia las letras guardadas** con Lyrics › Quality Report › «Clean saved
  lyrics».
- **Sincroniza tus playlists** para rellenar la fecha en que se añadió cada
  canción.

## Descargas

- **Muchas descargas de Qobuz fallaban sin motivo.** Una segunda cuenta con la
  sesión caducada ocultaba que la canción ya no estaba con ese identificador.
  Ahora se busca de nuevo y, si lo permites, se prueba en otro servicio.
- **El audio se guarda tal como llega.** Recortar silencios es un ajuste, viene
  apagado y solo quita silencio digital.
- **Menos rechazos por error:** un apóstrofo distinto o un sufijo de edición ya
  no descartan una canción correcta, y se prueban las demás opciones antes de
  mandarla a Reviews.
- **Una duración muy distinta ya no se acepta** sin que lo decidas tú.
- **Etiquetas completas en Tidal:** sello, código de barras, total de pistas y
  género. Los FLAC llevan también suma de verificación y tabla de búsqueda.
- **Los álbumes que solo comparten título ya no se mezclan**, como los «Greatest
  Hits» de artistas distintos.

## Letras

- **Duetos y coros.** El segundo cantante aparece al otro lado y los coros en una
  línea más pequeña. Vienen de LyricsPlus y de Unison, una fuente nueva. El
  `.lrc` y la etiqueta siguen siendo estándar.
- **Letras más limpias:** sin «Título - Artista» al principio, créditos ni
  símbolos sueltos.
- **Las letras por línea tienen el mismo tamaño** que las de palabra.

## Portadas animadas

- **Un error temporal ya no deja un álbum sin portada animada:** se reintenta y
  se añade después.
- **Tú eliges cómo conviven:** la animada dentro del audio y la estática en la
  carpeta, que es lo normal, o las dos dentro.
- **El botón animado/estático de la barra superior funciona** y sustituye al que
  había bajo la portada.

## Playlists y migración

- **La columna Added muestra la fecha real** con Spotify, Tidal, Deezer y Apple
  Music. Qobuz y SoundCloud no la ofrecen.
- **«Copies in your accounts» ocupa una sola línea.**
- **Clonar, unir, dividir, ordenar y exportar** playlists a CSV, JSON y TXT.
- **Migraciones programadas**, que solo añaden lo que falta.

## Reproductor y aplicación

- **Scrobbling** a Last.fm y ListenBrainz.
- **Elige la salida de audio** desde el reproductor o la barra de estado.
- **Teclas multimedia en Windows**, sin confirmar todavía en un equipo real.
- **Menos consumo en reposo** mientras se completan metadatos.
- **Bibliotecas grandes más ágiles** en favoritos, búsqueda, registros e
  importaciones.
- **El correo de la cuenta de Tidal ya no se escribe en el registro** al
  descargar.

## Limitaciones conocidas

- Los álbumes que una versión anterior mezcló siguen mezclados (#1258).
- «Find trimmed songs» puede no encontrar alguna canción si el servicio no da su
  duración o la da mal.
- Con el ajuste normal de portadas, un fichero ya descargado se queda sin
  animación si añadirla supone perder su portada estática.
- La interfaz, el audio, la bandeja y MPRIS solo se han probado en Linux.
- Deezer, SoundCloud y Apple Music siguen sin verificarse con cuentas reales.
- Musixmatch y Spotify necesitan sus credenciales para dar letra; sin ellas se
  usan las demás fuentes.

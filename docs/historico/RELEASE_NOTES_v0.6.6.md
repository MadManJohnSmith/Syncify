> Notas de la versión 0.6.6 (tag `v0.6.6`, 2026-12-21). Histórico; las
> limitaciones vigentes del proyecto se declaran en `README.md`
> §"Verification and limitations".

Syncify v0.6.6 — interfaz nueva, letra y portadas animadas al instante

Esta versión estrena el rediseño completo de la interfaz y corrige lo que falló
en su primera prueba de escritorio. Trae dos migraciones, la 0152 y la 0153. Se
aplican solas al arrancar y ninguna borra música, favoritos ni historial.

## Interfaz

- **Todas las pantallas comparten el mismo esqueleto.** Cabecera, pestañas,
  filtros y contenido están siempre en el mismo sitio: al cambiar de pantalla
  solo cambia el contenido.
- **Cozy y Compact funcionan en toda la app.** Antes solo cambiaban las filas
  de Biblioteca, Álbumes y Artistas.
- **El asistente de bienvenida se abre en el primer arranque** si no hay
  cuentas. Usa el mismo inicio de sesión que Cuentas y se puede saltar.
- **Once temas** y los logos oficiales de cada servicio.
- **Dashboard, Reviews, Accounts, Migrate y Settings** están rediseñados con
  datos reales.

## Reproductor

- **La portada y los datos de la canción ya no desaparecen** al abrir Track
  Metadata, Playback Queue o Booklet: bajan a la esquina inferior izquierda, los
  controles se corren a la derecha y la letra no se mueve. Al volver, suben.
- **Abrir el reproductor completo tiene animación.** La barra superior, la letra
  y los controles entran a la vez que la portada llega desde la barra lateral.
- **El servicio se muestra con su logo**, no con una etiqueta de texto.
- **La cola ya no se salta canciones** cuando la que termina suena por
  streaming y la siguiente aún está cargando.
- **La siguiente canción se prepara mientras suena la actual:** audio, letra y
  portada animada.

## Letras y portadas animadas

- **La letra aparece aunque la canción no esté descargada.** El reproductor
  pregunta a todas las fuentes activas a la vez y la pinta en cuanto llega.
- **Escuchar sin conexión ya no deja una canción sin letra una semana.** Una
  fuente que no respondió se vuelve a intentar a los diez minutos.
- **Las portadas animadas cargan mucho antes** y también se ven en canciones sin
  descargar, si las portadas dinámicas están activadas en Settings.

## Cuentas y sincronización

- **Conectar un servicio importa también las playlists**, no solo los favoritos.
- **Las ventanas de inicio de sesión de Deezer, SoundCloud y Apple Music** ya no
  deberían congelarse en el AppImage: faltaban componentes multimedia.
- **Los álbumes y artistas favoritos se guardan por cuenta** (#887).
- **Migrate** transfiere favoritos, playlists, álbumes y artistas, con una
  simulación previa por cada origen (#873).

## Descargas

- **Ya no se rechaza una descarga buena por su duración** cuando la biblioteca
  guardaba la duración que daba otro servicio para la misma grabación (mismo
  ISRC).
- **Qobuz reanuda una descarga cortada** en vez de empezar de cero (#808).
- **Descargar una playlist escribe su `.m3u8`** en `Playlists/` (#874).
- **Las canciones de una compilación** encuentran mejor el lanzamiento original
  del artista (#860, #871, #881).

## Otros arreglos

- Los botones «Copy» tienen una segunda vía cuando el sistema rechaza la copia,
  y avisan si tampoco funciona.

## Limitaciones conocidas

- La interfaz, el audio, la bandeja y MPRIS solo se han probado en Linux: en
  sesiones virtuales automáticas y en el escritorio del mantenedor.
- Deezer, SoundCloud y Apple Music siguen sin verificarse con cuentas reales y
  no descargan por sí mismos.
- Musixmatch y Spotify necesitan sus credenciales para dar letra; sin ellas se
  usan las demás fuentes.

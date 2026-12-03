> Notas de la versión 0.6.3 (tag `v0.6.3`, 2026-12-03). Histórico; las
> limitaciones vigentes del proyecto se declaran en `README.md`
> §"Verification and limitations".

Syncify v0.6.3 — camino a la salida de beta: cuentas, descargas y biblioteca

Versión pequeña de cara al usuario (sin funciones nuevas grandes) que recoge el
trabajo desde la 0.6.2 y, sobre todo, los arreglos que salieron de probar la
app de punta a punta con cuentas reales.

## Antes de actualizar

- **Haz una copia de `~/.local/share/com.syncify.app`** (en Windows, la carpeta
  de perfil de la app). Dos migraciones tocan tu base de datos: la `0133`
  **repara álbumes que estaban fundidos por título** (reparte sus pistas sin
  perder ninguna y conserva favoritos y descargas) y la `0134` añade el plan de
  suscripción a las cuentas. Se aplican solas al primer arranque.
- Un arranque con la base dañada ya no se cierra en silencio: muestra un
  diálogo, ofrece recuperar y, si no se puede, explica por qué.

## Cuentas

- **Tidal entrega FLAC también en calidad CD y Hi-Res.** El login usa el flujo
  PKCE: se abre en el navegador del sistema y se pega la dirección final.
- **Qobuz detecta de nuevo el inicio de sesión.** La ventana de login publicaba
  el token donde la app no lo veía.
- **Las ventanas de login piden pasar al frente.** Antes podían quedar detrás y
  el botón parecía no hacer nada; con qué gestores de ventanas funciona no está
  verificado.
- **Spotify** avisa de que necesita tu Client ID y Client Secret (y de dónde se
  ingresan) en vez de no hacer nada, y la ficha muestra tu plan (Premium/Free).
- Una suscripción de Qobuz con fecha de fin pasada deja de figurar como activa y
  el aviso «sin cuenta utilizable» es reintentable.
- Reconectar una cuenta existente no la duplica.

## Descargas

- **Favoritos y Búsqueda piden la calidad máxima permitida** (antes siempre
  `lossless`, así que nunca se pedía Hi-Res).
- **El verificador ya no rechaza ficheros buenos** por sufijos como
  «- Remastered 2012», por artistas con varios créditos o por títulos como
  «★»/«Blackstar»; sigue rechazando otra grabación (Live, Remix) y otro artista.
- **La portada se reintenta** y, si falla y la incrustación está activa, la
  descarga se reintenta en vez de entregar un FLAC sin portada.
- **Descargar mientras se sincroniza ya no da «base de datos bloqueada
  (código 5)»**: la descarga vuelve a la cola, se reanuda al terminar el sync y
  el aviso lo explica.
- Re-descargar conserva el fichero local si la nueva descarga no llega a
  completarse; un fichero por pista con mejora de calidad.
- La cola se lee por estados con ventana de historial: abrir Downloads con 38 000
  filas pasa de ~3,9 s a ~0,8 s.

## Biblioteca

- **Las filas dejan de desaparecer al cambiar de ventana y volver**, y la lista
  ya no se queda atascada en 100 filas al recargar durante una importación.
- **Volver desde un álbum o artista recupera el scroll.**
- La identidad de álbum por título deja de mezclar álbumes (migración `0133`).

## Arranque y estabilidad

- Segunda instancia y recuperación de la cola ya no congelan la interfaz (~83 s
  con audio sonando).
- Migraciones pendientes antes de abrir la ventana, con aviso, y modo de pintado
  Automático por defecto en Linux.

## Resto del trabajo acumulado

Desde la 0.6.2: búsqueda en catálogos de Tidal, Spotify, Deezer, SoundCloud y
Apple Music; playlists en la biblioteca; cuarentena con restauración; edición de
metadatos por lotes y revisión de metadatos; detección y fusión de duplicados;
gapless, crossfade, AGC y ecualizador en el motor; vigencia de suscripción por
cuenta; y un banco de pruebas de extremo a extremo sobre la app real (audio,
MPRIS, bandeja, rendimiento, fallos duros).

## Limitaciones conocidas

- Los logins de Deezer, SoundCloud y Apple Music no se han vuelto a comprobar con
  cuentas reales en esta versión; Deezer, SoundCloud y Apple Music siguen sin
  descargar (ver `README.md`).
- Los logins de Tidal y Spotify son los menos pulidos (Tidal pide pegar la
  dirección; Spotify exige tus propias credenciales de API); se rediseñarán
  después de la beta.
- El token de login pasa un instante por el título de la ventana de login
  (aplazado, #610).

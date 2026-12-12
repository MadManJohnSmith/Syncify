> Notas de la versión 0.6.5 (tag `v0.6.5`, 2026-12-11). Histórico; las
> limitaciones vigentes del proyecto se declaran en `README.md`
> §"Verification and limitations".

Syncify v0.6.5 — descargas fiables, letras por sílaba y una biblioteca sin duplicados

Esta es la versión más grande desde la 0.6.0. Reúne seis lotes de arreglos
sobre la 0.6.4, salidos de las pruebas del mantenedor con su biblioteca real
en Linux. Trae migraciones nuevas, de la 0135 a la 0151. Se aplican solas al
arrancar y ninguna borra música, favoritos ni historial.

## Descargas

- **La prioridad de proveedores se respeta.** Antes de descargar de un
  proveedor de menor prioridad, la app busca la misma grabación en los de
  mayor prioridad, primero por ISRC y después por metadatos estrictos (#829).
- **Las compilaciones se descargan del lanzamiento original del artista**,
  con preferencia por álbum, luego EP y luego sencillo. «Various Artists»
  queda solo para lo que no tiene original (#830).
- **La puerta de entrega es más justa.** Acepta sufijos de versión
  (Deluxe, Remastered), puntuación, acentos, varios artistas y ediciones con
  ISRC distinto de la misma grabación. Sigue rechazando una duración fuera de
  tolerancia, una versión en vivo distinta o un ISRC distinto con otro álbum
  (#796, #831).
- **La concurrencia se sostiene.** Un hueco libre se repone al momento, en
  vez de esperar a que termine la ola (#827).
- **Borrar ficheros y volver a descargar funciona.** «Ya descargada» comprueba
  que el fichero existe. Volver a descargar no pisa una descarga en curso. Un
  bloqueo ocupado reintenta en vez de fallar (#828).
- **Pestaña Descargas rediseñada.** Tiene el aspecto de Biblioteca, agrupa
  los fallos por motivo y explica qué hacer con cada uno. Muestra velocidad y
  tiempo restante, el historial se puede plegar y hay atajos de teclado. También
  permite elegir la calidad por trabajo (#785, #795, #826).

## Reproductor

- **Las pistas suenan a su velocidad.** Encadenar pistas a 44,1, 48 y 96 kHz
  ya no las acelera ni las ralentiza (#820).
- **El mini reproductor muestra el estado real.** Ya no se queda en
  «Buffering», cambia de pista sin retraso y vuelve a resolver un stream de
  caché que falte (#799, #821).
- **«Reproducir desde aquí»** en Biblioteca salta las pistas que no se pueden
  reproducir (#798).
- **El botón Now Playing** muestra carátula, título y artista (#799).
- **Reproductor completo:** las letras están rediseñadas, con relleno fluido
  por sílaba o palabra y la mejor versión primero. La pestaña Booklet solo
  aparece si la pista tiene booklet (#793, #822, #823).

## Letras

- **La búsqueda persigue la calidad**, en este orden: sílaba, palabra, línea y
  texto plano. LyricsPlus vuelve a funcionar y trae letras por sílaba sin
  sesión. El idioma por defecto es el original, así que las canciones en otros
  idiomas ya no se descartan (#792, #818).

## Biblioteca

- **Fusión de duplicados con vista previa.** Une la misma canción en otro
  lanzamiento, el mismo álbum repetido entre servicios y las variantes del
  nombre de un artista («Jr» y «Jr.»), sin perder favoritos, créditos ni ids de
  proveedor (#779, #814, #815, #816).
- **Limpieza de datos.** Los ISRC pasan a mayúsculas. Los álbumes vacíos se
  marcan sin borrarse, y los favoritos se conservan (#817).
- **La selección se conserva** al llegar una notificación o refrescarse la
  lista. La selección con Shift es uniforme (#794, #825).
- **Favoritos recuerda la posición** al volver de un álbum o un artista (#797).

## Apariencia, Ajustes y Cuentas

- **Colores dinámicos en todos los temas**, con acento ajustado por contraste.
  Funcionan también con carátulas locales y con carátulas de dos colores
  (#791, #824).
- **Ajustes.** Services & Priorities usa tarjetas por servicio. Los ajustes
  que no tenían efecto ya funcionan y se guardan solos (#782, #790).
- **Cuentas.** La vista es compacta, con los detalles en un modal. El login
  de Tidal se abre en el navegador del sistema (#800, #801).

## Seguridad y robustez

- Se cerraron los hallazgos de la auditoría del 2026-12-08 (#667–#672).
- La segunda instancia ya no migra la base de datos.
- Los jobs ya no se quedan en «running».
- Los favoritos de Qobuz se sincronizan completos (#729, #731, #732).

## Limitaciones conocidas

- La interfaz, el audio, la bandeja y MPRIS solo se han probado en el
  escritorio del mantenedor, en Linux (ver `README.md`).
- Qobuz reinicia la descarga desde cero tras un corte de red (#808, post-beta).
- Deezer, SoundCloud y Apple Music siguen sin verificarse con cuentas reales
  ni descargar.
- Las letras ya guardadas como «palabra» no suben solas a «sílaba».

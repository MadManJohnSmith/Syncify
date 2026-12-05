> Notas de la versión 0.6.4 (tag `v0.6.4`, 2026-12-05). Histórico; las
> limitaciones vigentes del proyecto se declaran en `README.md`
> §"Verification and limitations".

Syncify v0.6.4 — Qobuz vuelve a iniciar sesión y la cola de reproducción escala

Versión pequeña sobre la 0.6.3: un arreglo de login que la propia 0.6.3 no
resolvía del todo y tres mejoras de la cola y las descargas. No hay migraciones
nuevas.

## Cuentas

- **Qobuz inicia sesión de nuevo.** En la 0.6.3 la ventana de login podía
  capturar un valor que no era el token de la API (un JWT de la página), darse
  por terminada al abrirse la pestaña de términos y condiciones, y la cuenta
  fallaba con «did not provide API token». Ahora la ventana descarta los
  valores que no tienen forma de token (JSON, JWT, vacíos o demasiado cortos) y
  espera a uno que sí la tenga; no comprueba por sí misma que el token sea
  válido. Verificado con una cuenta real de Qobuz en Linux: el login completa
  y la sincronización arranca (#612, #613).

## Reproductor

- **Reordenar una cola grande ya no se cuelga.** Con 30 000 pistas el reorden
  dejaba de ser cuadrático: ~0,8 s (#615).
- **El panel de cola del reproductor a pantalla completa pinta solo las filas
  visibles**, así que abrirlo con colas de decenas de miles de pistas no
  congela la interfaz (#616). Las cifras y lo que sigue pendiente de una sesión
  gráfica real están en
  `docs/historico/EVIDENCIA_149_REPRODUCTOR_2026-12-04.md`.

## Descargas

- **Limpiar filas completadas sin fichero.** Si el fichero de una descarga
  completada ya no existe en disco, Descargas ofrece una acción explícita para
  retirar esas filas, sin tocar tu biblioteca de música (#618). «Reintentar
  fallidas» sigue reencolando solo las descargas que fallaron, no estas filas
  completadas sin fichero.

## Limitaciones conocidas

- **Las descargas de Qobuz no se han vuelto a comprobar con una cuenta real
  en esta versión** (funcionaban en versiones anteriores).
- Deezer, SoundCloud y Apple Music siguen sin verificarse con cuentas reales ni
  descargar (ver `README.md`).
- El token de login pasa un instante por el título de la ventana de login
  (aplazado, #610).

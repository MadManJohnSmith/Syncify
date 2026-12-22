# ADR-0007 — Cuentas múltiples, sesiones aisladas y ciclo de vida

**Estado:** propuesto · **Fecha:** 2026-11-04
**Origen:** ronda de grilling del flujo de cuentas e inicio de sesión, con la instalación
real de 14 cuentas.
**Spec:** [#62](https://github.com/MadManJohnSmith/Syncify/issues/62) · **Sonda:**
[#63](https://github.com/MadManJohnSmith/Syncify/issues/63).
**Spec de cuentas:** [#83](https://github.com/MadManJohnSmith/Syncify/issues/83) · **Tickets:** [#84](https://github.com/MadManJohnSmith/Syncify/issues/84)–[#95](https://github.com/MadManJohnSmith/Syncify/issues/95).

## Contexto

La app ya soporta varias cuentas por servicio en la base (14 en la instalación medida),
pero la interfaz sigue asumiendo una cuenta activa por servicio: `is_active` decide qué
biblioteca y qué contadores se muestran, y la consulta de estado filtra por ella. La
spec #62 resolvió el login dentro del webview con un perfil por proveedor; con varias
cuentas del mismo servicio, un perfil compartido mezcla cookies y puede leer el
artefacto de la cuenta equivocada. Quitar una cuenta hoy es una operación destructiva
sin diálogo de consecuencias, y una credencial caducada no tiene un camino claro de
reautenticación: la cuenta queda marcada, pero el usuario no siempre sabe qué hacer.

## Decisión

1. **Varias cuentas por servicio, todas visibles.** No hay cuenta activa. La biblioteca
   es una vista agregada con una fila por pista canónica y filtros explícitos por
   servicio y cuenta. Cada cuenta conserva sus contadores; la cabecera añade un total de
   pistas canónicas distintas, nunca la suma de entradas.
2. **Un perfil de webview por cuenta.** El directorio de datos se identifica por la
   cuenta, o por un id de intento de login antes de que la cuenta exista. Añadir una
   segunda cuenta no comparte el cookie jar con la primera y el artefacto leído
   pertenece siempre a la cuenta correcta. El perfil se conserva cifrado en reposo con
   la misma clave que las credenciales, se descifra solo mientras la ventana de login
   está abierta y se borra al cerrar sesión o al eliminar la cuenta.
3. **Ciclo de vida explícito.** Una cuenta puede estar habilitada, desactivada,
   archivada o eliminada. Desactivar detiene sync y descargas y conserva todo; archivar
   la oculta y conserva todo; eliminar quita la cuenta y sus entradas de biblioteca,
   pero conserva las pistas canónicas y los archivos descargados. Borrar audio es una
   casilla aparte, nunca implícita. El diálogo de quitar cuenta presenta las opciones con
   sus consecuencias.
4. **Reautenticación con aviso y un clic.** Cuando el proveedor rechaza la credencial, la
   cuenta se marca, su sync y sus descargas se detienen y la ficha ofrece el mismo
   webview para reautenticar sin perder la biblioteca. No hay reintentos silenciosos en
   bucle.
5. **Login dentro de la app, sin capturar contraseñas.** Se mantiene lo decidido en #62:
   webview con descriptor por proveedor, lectura solo del artefacto necesario (cookie o
   clave de almacenamiento), cancelación limpia si se cierra la ventana y sesión
   recordada mediante el artefacto cifrado. La app no guarda la contraseña ni el correo
   del formulario.
6. **Re-login reutiliza la cuenta.** Un nuevo login del mismo usuario actualiza la cuenta
   existente: primero por `external_user_id`, después por email normalizado. Nunca crea
   una cuenta duplicada.

7. **La etiqueta distingue cuentas y el correo se enmascara.** La ficha muestra el nombre
   del proveedor y una etiqueta editable; el correo se muestra enmascarado y se usa solo
   para identidad, nunca en logs.
8. **Suscripción y vigencia visibles.** La ficha muestra si la cuenta puede transmitir y
   descargar y hasta cuándo; se refresca en cada sync (24 h por defecto) y al reautenticar.
   Si caduca, avisa y deja de enrutar descargas a esa cuenta.
9. **Cerrar sesión es una acción de seguridad distinta de desactivar.** Borra credenciales
   y perfil, conserva cuenta y biblioteca, deja la cuenta «sin sesión» y detiene sync y
   descargas hasta reautenticar.


10. **Si la clave no está o la base viene de otra máquina, se pide reautenticar.** Las
    credenciales indescifrables se detectan, la cuenta y la biblioteca se conservan, el
    estado pasa a «sin sesión» y la ficha ofrece reautenticar. Nunca se inventan
    credenciales ni se falla en silencio.
11. **El backup no contiene secretos.** Incluye biblioteca, ajustes y cuentas, pero no
    credenciales ni perfiles de webview; tras restaurar se reautentica.
12. **Una caída del proveedor no es una credencial inválida.** Un 5xx o un fallo de red se
    muestra como «proveedor no disponible», la cuenta sigue habilitada y se reintenta con
    backoff; solo un 401/403 marca reautenticación.
13. **Reconectar una cuenta existente la actualiza, no la duplica.** El login detecta la
    cuenta ya conectada, avisa y ofrece reautenticar o abrir su ficha; si el artefacto es
    de otra cuenta, se añade como nueva.

### Reglas derivadas

- El toggle de participación del ADR-0006 y el estado «desactivada» del ciclo de vida son
  el mismo estado; no hay dos interruptores.
- Archivar implica deshabilitar y ocultar; eliminar borra el perfil de webview, desactivar
  y archivar lo conservan.
- Una cuenta con sesión cerrada no sincroniza ni descarga hasta reautenticar.


14. **Refresco proactivo cuando hay vencimiento y reactivo al 401.** Si el proveedor
    publica la expiración, se refresca antes; si no, se reacciona al primer 401/403. Un
    fallo de refresco marca la cuenta para reautenticar.
15. **Cero cuentas es un estado vacío, no un wizard.** La pantalla de cuentas muestra las
    seis tarjetas con «conectar» y el estado de cada servicio; no hay flujo de bienvenida
    separado.
16. **Las cuentas se ordenan por servicio y etiqueta.** Agrupadas por servicio y
    alfabéticas dentro, con la etiqueta editable como criterio; el orden es estable y no
    cambia con el uso.


## Consecuencias

- `is_active` deja de significar «cuenta visible para la interfaz»; se sustituye por el
  estado del ciclo de vida y por el toggle de participación en sync y descargas. La
  migración debe preservar la cuenta que hoy está activa como habilitada.
- La biblioteca agregada necesita consultas e índices por pista canónica y filtros por
  cuenta; los contadores por cuenta no se suman.
- Eliminar una cuenta debe borrar su directorio de webview; archivar y desactivar lo
  conservan.
- La spec #62 se amplía con el perfil por cuenta; la sonda #63 sigue siendo el caso de
  Deezer.

## Preguntas abiertas

No quedan decisiones de contrato. Nombres de comandos, migraciones, textos y
disposición exacta pertenecen a la spec y a los tickets.

## Enmienda 2026-12-01: Tidal verifica en el navegador del sistema

La decisión 5 se mantiene para cinco servicios. Para Tidal, la página de
verificación del device code se congela dentro de WebKitGTK al segundo de
abrirse, con la ruta de pintado acelerada y con la compatible
(`--syncify-compatible`); en el navegador del sistema el mismo flujo completa
(prueba en escritorio del propietario, 2026-12-01). El login de Tidal desde
Cuentas abre por eso la URL de verificación completa en el navegador del
sistema y sondea los tokens como antes:

- La app sigue sin ver contraseña ni correo: el artefacto son los tokens que
  entrega el puente.
- No hay webview propio; el intento se cancela con «Cancel» en Cuentas o vence
  con el sondeo del puente.
- Observación de #546 (no garantía para toda cuenta o pista): con el device
  code, una copia de calidad CD llegó en AAC; con el cliente Android por PKCE,
  la misma copia llegó en FLAC. Por eso hay un segundo flujo (abajo).

## Enmienda 2026-12-02: PKCE es el login por defecto de Tidal, en el navegador del sistema

Sin `SYNCIFY_TIDAL_DEVICE_LOGIN=1`, Tidal usa el login PKCE del cliente
Android y Rust canjea el código. La página de Tidal se queda en «Verifying the
device…» dentro de WebKitGTK (escritorio del propietario, dos veces el
2026-12-01), así que el login se abre en el navegador del sistema: el usuario
inicia sesión, llega a una página «Page not found» de
`https://tidal.com/android/login/auth?code=…` y pega esa dirección en Cuentas.
Cuentas muestra también el enlace por si no se abrió ningún navegador. El
intento se cancela con «Cancel» en Cuentas y vence a los cinco minutos.

Excepción a la decisión 2 en esta vía: el navegador del sistema conserva su
propia sesión de Tidal. Si ya tiene abierta la cuenta A, al añadir la cuenta B
puede devolver el código de A, y el guardado reconecta A en vez de crear B
(nunca mezcla credenciales: casa por identidad). Para añadir otra cuenta, el
enlace se abre en una ventana privada o tras cerrar sesión en tidal.com; Cuentas
lo indica junto al enlace.

`SYNCIFY_TIDAL_WEBVIEW_LOGIN=1` vuelve a la ventana propia, que captura el
redirect sin pegar nada donde la página sí carga. Con
`SYNCIFY_TIDAL_DEVICE_LOGIN=1` vuelve la vía de la enmienda anterior (device
code en el navegador del sistema, sondeo del puente).

## Enmienda 2026-12-11: hasta la 1.0, una cuenta activa por servicio

La decisión 1 («no hay cuenta activa») no se cumple en el código ni se va a
cumplir antes de la 1.0, y la decisión original se conserva tal cual como
destino. Hasta la 1.0 rige esto (decisión del propietario, #666):

- **Un servicio tiene una cuenta activa.** Guardar un login deja activa la cuenta
  guardada y desactiva a sus hermanas (`commands/auth.rs`); la resolución de
  credenciales para sync, importaciones y descargas solo lee la cuenta activa
  (`commands/service.rs`, `commands/queue.rs`). `is_active` sigue significando
  «cuenta con la que opera el servicio».
- **Las cuentas hermanas se conservan.** Siguen visibles en Cuentas con su
  biblioteca y su ciclo de vida (decisión 3); lo que no hacen hasta reactivarse es
  sincronizar ni descargar. Reconectar una cuenta existente la actualiza (decisiones
  6 y 13).
- **Se posponen**: la biblioteca agregada sin cuenta activa con filtros por cuenta
  (decisión 1) y la consecuencia de sustituir `is_active` por el ciclo de vida más
  el toggle de participación. Entran después de la 1.0 con su propia spec.
- **No cambian** las decisiones 2 a 16: perfil de webview por cuenta, ciclo de vida,
  reautenticación con aviso, backup sin secretos y el resto siguen vigentes y se
  aplican a la cuenta activa y a las hermanas por igual.

Esto no afecta al checklist de salida de beta, que parte de una cuenta por
servicio (`docs/CHECKLIST_SALIDA_BETA.md`).

## Enmienda 2026-12-11: ventanas de login (#763, #764, #765)

- **Tidal** (decisión del dueño en #765): el login PKCE vuelve a la ventana
  propia, que corta el redirect y captura el código sola. Si en 60 s no avanza,
  Cuentas ofrece el navegador del sistema con el pegado de la dirección; la
  ventana sigue viva. `SYNCIFY_TIDAL_BROWSER_LOGIN=1` salta la ventana;
  `SYNCIFY_TIDAL_WEBVIEW_LOGIN` (enmienda 2026-12-02) ya no existe.
- **SoundCloud**: un intento que no completa conserva su perfil de webview
  cifrado (`device-profiles/`) para que el reintento no parezca un equipo
  nuevo; al completar se descarta, y «añadir otra cuenta» no hereda la sesión.
- **Apple Music**: se permiten las ventanas emergentes de `apple.com`, porque
  MusicKit autoriza con `window.open`.

## Enmienda 2026-12-11 (b): Tidal en el navegador del sistema (#800)

La ventana propia de Tidal (#765) se sigue congelando en WebKitGTK. El login
PKCE abre ahora la URL de autorización en el navegador del sistema, y Cuentas
muestra de inmediato el campo para pegar la dirección final con «Finish»
(«Copy» conserva el enlace). La ventana propia solo vuelve con
`SYNCIFY_TIDAL_WINDOW_LOGIN=1` (diagnóstico); `SYNCIFY_TIDAL_BROWSER_LOGIN` ya
no existe porque es el comportamiento por defecto.

## Enmienda 2026-12-21: el primer arranque sin cuentas abre el asistente

Por petición del dueño tras la prueba de escritorio de la 0.6.5 (abrió la app
limpia y no vio ningún onboarding), cambia la decisión 15; el texto original se
conserva arriba.

- Con cero cuentas y el asistente nunca terminado ni saltado, el arranque abre el
  asistente de bienvenida. Al cerrarlo sin cuentas se aterriza en la pantalla de
  cuentas.
- Con el asistente ya terminado o saltado, cero cuentas sigue siendo el estado
  vacío de la pantalla de cuentas. Con un recuento que no se pudo leer no se abre
  ni se navega.
- El asistente conecta servicios con el mismo login dentro de la app que la
  pantalla de cuentas, y se puede saltar o cerrar con Escape.

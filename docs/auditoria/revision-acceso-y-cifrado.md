# Revisión del acceso a cuentas y del cifrado

Revisión automática de `account_login.rs`, `auth.rs` y `crypto.rs`
(2026-12-24). Diez hallazgos, contrastados uno a uno con `main`: los diez
describían un fallo real; uno ya estaba arreglado cuando se comprobó.

| # | Hallazgo | Resultado |
|---|----------|-----------|
| 1 | El acceso de Apple Music desde la app no podía completarse | Arreglado |
| 2 | La cuenta de SoundCloud se guardaba sin id de usuario | Arreglado |
| 3 | Un fallo al leer la clave de cifrado creaba otra encima | Arreglado |
| 4 | El fichero de clave se borraba sin compararlo con la del llavero | Arreglado |
| 5 | Un login sin identidad podía ir a la cuenta equivocada | Arreglado |
| 6 | Reconectar una cuenta podía actualizar otra | Arreglado |
| 7 | Un nuevo login borraba el email o el id guardados | Arreglado |
| 8 | «Cancel» podía ganar mientras la cuenta ya se guardaba | Arreglado |
| 9 | Spotify pedía menos permisos de los necesarios | Ya arreglado (#888) |
| 10 | La limpieza de tokens en el log no cubría todas las claves | Arreglado |

## Comportamiento que cambia

- Si el llavero del sistema no se puede leer (bloqueado o sin arrancar) y hay
  credenciales guardadas sin fichero de clave, Syncify no arranca. Antes creaba
  una clave nueva. Se resuelve desbloqueando el llavero.
- Si el fichero de clave está dañado, Syncify no arranca ni lo sustituye.
- Si hay dos claves distintas (llavero y fichero), se conservan las dos y se usa
  la que abre más credenciales guardadas.
- Un login sin identidad añade una cuenta nueva salvo que la única que hay
  tampoco la tenga (en Apple Music, que nunca la da, se reutiliza la única).
- Reconectar desde la ficha de una cuenta solo actualiza esa cuenta. Un login de
  otro usuario se rechaza sin cambiar nada.

## Lo que no corrige

- Las cuentas de SoundCloud guardadas sin id siguen así hasta reconectarlas
  desde su ficha.
- Los logs escritos antes de este cambio no se limpian. Conviene borrarlos o no
  compartirlos si se conectó Qobuz con el formulario del puente.
- El arranque detenido por el llavero solo se explica en el log, sin ventana.
- El paso de «Cancel» (hallazgo 8) no tiene prueba propia: necesita una ventana
  real. La reserva que usa sí está probada.

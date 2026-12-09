## Biblioteca

**Pertenencia**:
La relación entre una **cuenta**, un **Track** y una **colección de origen** que la
biblioteca registra como una fila de `library_memberships` (migración 0112), con el
ítem del proveedor que la produjo y el `added_at` crudo. Una pista puede tener varias
pertenencias; la cuenta de una pista sale SOLO de sus pertenencias — no se infiere ni
se rellena con la cuenta activa.
_Evitar_: llamar «LibraryItem» a la pertenencia de `library_items` (0067); inferir la
cuenta por el servicio de una fuente.

**Colección de origen**:
La colección del proveedor que dio la pertenencia: favorito, álbum, playlist o
artista, con el id LOCAL de la colección cuando tiene fila (playlists/albums/artists).
El favorito no tiene fila propia y no se expande por release: la misma grabación
produce una pertenencia por cuenta y colección, nunca una por release.
_Evitar_: usar el id de proveedor como identidad de la colección cuando existe fila
local; crear una pertenencia por edición.

**Pertenencia viva**:
Pertenencia que sostiene la visibilidad: una pista aparece en la biblioteca solo si
tiene al menos una (`library_entries`, `playlist_tracks` o `library_memberships`). Una
fila de `tracks` sin ninguna pertenencia viva no aparece.
_Evitar_: mostrar el catálogo residual como biblioteca; usar `is_active` de la cuenta
para decidir visibilidad.

**Fecha de añadido**:
`tracks.library_added_at`, materialización del máximo `added_at` no nulo y distinto de
`1970-01-01` sobre las pertenencias vivas de la pista, con `tracks.created_at` como
respaldo. La mantienen el sync y el importador en cada escritura de pertenencia
(`services/library_membership.rs`).
_Evitar_: recalcular el máximo en runtime en la vista; normalizar el `added_at` de la
pertenencia (se guarda crudo).

**library_items**:
Espejo del flujo de migración mbdump: una fila por Track con la mejor fuente (0067,
triggers 0086/0087). NO es la pertenencia por cuenta y ningún código la lee como tal.
_Evitar_: mezclar su semántica («mejor fuente») con la de la pertenencia; añadirle
`account_id` para reconvertirla.

## Puentes Python

**Puente**:
Proceso Python que la app lanza para hablar con un proveedor o una herramienta
externa (`scripts/*.py`). Todos comparten el mismo contrato de envelope JSON por
stdout, el mismo intérprete resuelto y el mismo presupuesto de timeout declarado en
cada llamada (`docs/adr/0021-contrato-unico-de-puentes-python.md`).
_Evitar_: «script» para referirse a un puente cuando se habla de su contrato.

**Envelope de puente**:
Sobre JSON `{success, data, error}` que todo puente escribe por stdout. `success` es
obligatorio; `data` y `error` llegan según el desenlace. Un fallo de dominio viaja
como envelope con `success: false` y exit 1; un bug del puente es traceback en stderr
sin envelope.
_Evitar_: llamar «resultado» al envelope cuando se habla del shape del contrato.

**BridgeClient**:
Única vía Rust para lanzar un puente e interpretar su envelope
(`src-tauri/src/bridges/`). `capture` devuelve la salida cruda; `call<T>` deserializa
el envelope tipado.
_Evitar_: construir `Command` para un puente fuera de este módulo.
## Letras

**Fuente de letras**:
Uno de los orígenes independientes de los que Syncify resuelve una letra (LRCLIB,
Apple Music TTML, Kugou, …). No es un proveedor de música: sirve letras para
cualquier pista, venga o no de su biblioteca.
_Evitar_: 'proveedor' a secas, reservado a los servicios de música.

**Nivel de sincronía**:
Granularidad temporal que garantiza una letra: por sílaba, por palabra, por línea o
sin marcas (plain). Ordena la calidad entre versiones: más fino, mejor.
_Evitar_: 'calidad' a secas; 'tipo de letra' para el nivel.

**Enhanced LRC (ELRC)**:
LRC con marcas de tiempo por palabra o sílaba dentro de la línea. Es el formato de
preservación de la sincronía fina; degradarlo a LRC de línea es pérdida.
_Evitar_: 'LRC mejorado', 'karaoke LRC'.

**Sidecar**:
Fichero `.lrc` hermano del audio que entrega la letra a reproductores externos. Es
una proyección de la letra guardada, no su origen.
_Evitar_: 'fichero de letra' para el almacenamiento canónico.

**Versión de letra**:
Una letra concreta que una **Fuente de letras** produjo para un idioma y formato
dados. Varias versiones pueden convivir para la misma pista; el formato es una
propiedad del contenido, no su identidad.
_Evitar_: 'formato' para la versión.

**Versión activa**:
La versión de letra que la reproducción y la UI muestran de una pista. La fija un
**Pin de versión** del usuario o, en su ausencia, la regla de selección (nivel de
sincronía, idioma preferido, prioridad de fuente).
_Evitar_: 'letra actual' sin más; el badge de UI no persiste la elección.

**Pin de versión**:
Elección explícita del usuario que fija la **Versión activa**. La resolución
automática, los reintentos y el re-fetch karaoke no la degradan: solo la acción del
usuario la cambia.
_Evitar_: 'favorito', 'seleccionada' como estado efímero.

**Marca de borrado**:
Intención persistente del usuario de que una pista no tenga letra, por formato o
completa. La resolución automática la respeta; solo guardar o restaurar
explícitamente ese formato la anula.
_Evitar_: tratarla como caché de la resolución: es voluntad del usuario, no un
resultado.

**Caché negativa**:
Registro persistente de que una **Fuente de letras** no resolvió una pista, con
su motivo y caducidad. La consultan la resolución y los barridos para no volver
a sondear esa fuente hasta que expire; el resultado positivo no se guarda aquí.
_Evitar_: confundirla con la **Marca de borrado**, que es voluntad del usuario,
no evidencia de resolución.

**Cosecha**:
Barrido del disco local que incorpora letras ya presentes en ficheros (tags
embebidos o sidecars) a la biblioteca. No resuelve en red.
_Evitar_: 'escaneo' genérico; 'descarga', que no toca.

**Letra instrumental**:
Resultado válido de resolución que declara que la pista no tiene letra cantada. No
es un fallo ni ausencia: se muestra como tal.
_Evitar_: 'sin letra', que sugiere que falta resolverla.

**Sonda**:
Comprobación puntual de que una fuente responde con su endpoint, sin resolver una
pista concreta. Distingue falta de credencial de fuente caída.
_Evitar_: 'test de proveedor'; 'ping'.

## Ajustes y backup

**Ajuste**:
Una preferencia del usuario con nombre, valor y superficie de persistencia (tabla
tipada o KV genérica). Persistido no significa consumido: un ajuste sin lector no
es una preferencia, es una promesa falsa.
_Evitar_: 'opción' para el ajuste sin lector; 'config' a secas.

**Ajuste huérfano**:
Ajuste visible o persistido que ningún código lee para decidir comportamiento. No
es deuda menor: miente en la UI. Su destino es cablearse u ocultarse, nunca
quedarse.
_Evitar_: 'ajuste decorativo'; 'dead setting'.

**Superficie de ajustes**:
El almacén atómico de un grupo de ajustes: una tabla tipada (singleton o por fila)
o la KV genérica. Cada valor vive en una sola superficie; la duplicación entre
superficies es un defecto, no un patrón.
_Evitar_: 'tabla de ajustes' para la KV genérica.

**Consumidor**:
El código que lee un ajuste para decidir comportamiento. Es lo que acredita que el
ajuste existe de verdad: escribirlo no basta.
_Evitar_: 'persistido' como sinónimo de consumido.

**Defaults**:
Valores de fábrica de una superficie. Viven en un solo sitio y de ahí comen
arranque, reset y seed; las copias de defaults en la UI están prohibidas.
_Evitar_: 'seed' para el valor leído en runtime.

**Reset**:
Restaurar una o todas las superficies a sus defaults. Es una operación del backend
sobre los almacenes, no una compensación que la UI hace en cliente.
_Evitar_: confundirlo con el borrado de biblioteca; 'factory reset' si solo toca
ajustes.

**Manifest de backup**:
El JSON de exportación con checksum y versionado de esquema que lleva biblioteca y
ajustes, nunca secretos. Restaurarlo en otra máquina reproduce biblioteca y
ajustes; las cuentas piden reautenticar.
_Evitar_: llamar 'backup' a la copia pre-mutación interna.

**Copia pre-mutación**:
Snapshot interno de la BD que una operación peligrosa deja antes de escribir. No es
un backup de usuario: no sale del equipo, no se programa y no se lista en la UI.
_Evitar_: 'backup automático'.

**Navegador de pistas**:
La maquinaria común de las listas de pistas de la UI: una ventana virtual compartida
y, para las listas basadas en biblioteca, un solo composable de mapeo, paginación y
selección. Cada vista declara su fuente de filas; el comportamiento de lista no se
copia entre vistas.
_Evitar_: llamar 'navegador' al explorador de ficheros del sistema; decir 'vista'
al composable.

**Ventana virtual**:
Técnica de render que solo pinta las filas visibles de una lista larga dentro de un
spacer con la altura total. Una sola implementación sirve a todas las vistas; alturas
y holgura son configuración por vista, no copias.
_Evitar_: confundirla con la paginación (que es server-side, de datos; la ventana es
de render).

**Selección por ids**:
La única convención de selección de pistas de la UI: los ids seleccionados viven
fuera de las filas y las acciones masivas los consumen. Las filas no llevan estado
de selección propio.
_Evitar_: 'seleccionado' como flag dentro de la fila; contadores paralelos al array
de ids.

## Publicación

**Puerta de publicación**:
Las tres reglas que deciden si un tag puede existir: formato vX.Y.Z, CI verde para
el SHA exacto a publicar, y tag no movible (nunca se mueve ni borra uno existente,
salvo que apunte exactamente al mismo SHA). Es un módulo único que los workflows de
build invocan; nadie la reimplementa.
_Evitar_: «gating» a secas; «check de release», que suena opcional; reimplementarla
en un workflow.

## Empaquetado

**Proveedor de binarios**:
El módulo único que descarga, verifica por SHA-256 y coloca los binarios externos
(ffmpeg, ffprobe, fpcalc) y el runtime Python empaquetado. Es la única fuente de
pines: CI y build local consumen la misma tabla.
_Evitar_: «dependency manager» (nombre de implementación); «instalador de
dependencias»; una segunda tabla de pines.

## Playlists

**Playlist local**:
Playlist sin cuenta: es del usuario, no de un proveedor (borrar la cuenta no puede
borrarla). Su identidad estable es el `local_uuid`, nunca el nombre ni el
`service_playlist_id` heredado (`local_<nombre>`, que sí puede repetirse).
_Evitar_: «playlist de la cuenta 1» (modelo retirado por PL00); identificar una
local por su nombre.

**local_uuid**:
Identificador textual UUID v4 de una playlist local, generado al crearla y asignado
por la migración 0110 a las locales existentes. Es la clave de identidad que la UI,
el export y el push citan; sobrevive a renombrados y a borrados de cuenta.
_Evitar_: usar `service_playlist_id` como identidad de una local.

**Tombstone de playlist**:
Marca de borrado (`playlists.deleted_at`) que oculta una playlist de todas las
lecturas sin borrar su fila: es lo que impide que el siguiente sync la recree.
`delete_playlist` (`commands/playlists.rs`) ya escribe el tombstone de las
playlists importadas (las locales se borran de verdad) y las lecturas filtran
por `deleted_at IS NULL`.
_Evitar_: «borrado lógico» a secas; filtrar por «existe fila» en lugar de por
`deleted_at IS NULL`.

## Decisiones tipadas

**Motor de decisiones**:
Lo que responde las preguntas tipadas de ADR-0026: ninguno (por defecto), local,
un endpoint en la red del usuario o una API alojada con key. Todos reciben el mismo
estado y las mismas preguntas.
_Evitar_: llamarlo «la IA» o «el LLM»; el motor no genera texto ni decide.

**Familia de preguntas**:
Un conjunto versionado de preguntas tipadas sobre un mismo tipo de estado (p. ej.
`DT-00`, duplicados en zona gris), con su `question_hash`. Se calibra y se adopta
por separado.
_Evitar_: mezclar dominios en un solo estado.

**Señal**:
La respuesta del motor: probabilidades por pregunta, con su motor, modelo resuelto
y `question_hash`. Ordena o propone; nunca fusiona, descarga, borra ni confirma
identidad.
_Evitar_: «decisión del modelo»; la decisión es de una regla o de una persona.

**Decisión humana**:
Una resolución guardada en una cola de revisión (identidad, metadatos, ediciones,
conflictos de playlists, fusiones y descartes de duplicados). Es la etiqueta con
la que se calibra una familia.
_Evitar_: confundirla con la **Marca de borrado** de letras.

**Modo sombra**:
Una familia corre y registra sus señales sin mostrar nada, hasta que supera su
línea base determinista sobre decisiones humanas.


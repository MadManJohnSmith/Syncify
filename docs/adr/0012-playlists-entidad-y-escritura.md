# ADR-0012 — Playlists: entidad local, fuentes remotas y escritura bidireccional

**Estado:** propuesto · **Fecha:** 2026-11-05
**Origen:** ronda de grilling del flujo PLAYLISTS.
**Spec:** #152 · **Tickets:** #153–#163.

## Contexto

Hoy `playlists.account_id` es NOT NULL y las playlists locales cuelgan de la cuenta 1
(`src-tauri/src/commands/library.rs`), con `service_playlist_id = local_<nombre>`:
renombrar cambia la identidad. `playlist_tracks` impone `UNIQUE(playlist_id, track_id)`
y no admite la misma pista dos veces.

El borrado de una cuenta hace CASCADE sobre sus playlists; la importación rehace la
pertenencia y deja posiciones del proveedor (Apple). `playlist_sources.snapshot_id`
está muerto. La gestión vive en `ui/src/views/PlaylistView.vue` y
`src-tauri/src/commands/playlists.rs`.

Solo Qobuz y Tidal tienen crear/añadir playlist en Rust; ningún proveedor tiene
update, remove ni reorder. La canonicalización y los modos de conflicto están en
#74-#76 (flujo de sync), no implementados.

## Decisión

1. **La playlist es una entidad local canónica.** `account_id` pasa a nullable; las
   locales no pertenecen a ninguna cuenta y llevan un UUID estable, así que renombrar
   no cambia su identidad. Las fuentes remotas viven en `playlist_sources`.

2. **Se permiten pistas repetidas.** Se reconstruye `playlist_tracks` con unicidad por
   `(playlist_id, position)`; la posición local es canónica 0..n-1 y la del proveedor
   queda como evidencia. Quitar una pista quita una ocurrencia.

3. **Borrado con tombstone.** Borrar una playlist importada la marca `deleted_at` para
   que el sync no la recree; el borrado local es duro tras confirmar. Al borrar una
   cuenta se borran sus playlists importadas; las locales nunca.

4. **Escritura bidireccional opt-in para Qobuz y Tidal.** Crear, añadir, actualizar,
   quitar y reordenar donde la API lo permita; si una operación no existe, se muestra
   como no disponible. El push ocurre al guardar, con cola de reintentos y estado
   visible; nunca hay escritura silenciosa. *(Sustituido por la enmienda del
   2026-12-23: nada se escribe al guardar.)*

5. **El push respeta los modos de #76.** Solo se empuja en `editable` o `gana local`;
   `gana proveedor` es solo lectura. La canonicalización y la fusión son de #74-#76.

6. **El borrado remoto no se propaga por defecto.** Una acción explícita con
   confirmación puede borrar en el proveedor. Si el proveedor hace desaparecer la
   playlist, la local queda huérfana: se conserva, se avisa y no se empuja.

7. **Publicar una playlist local.** En Qobuz/Tidal crea la remota, enlaza la fuente y
   conserva la identidad local; a partir de ahí puede ser bidireccional.

8. **El pull ocurre en el sync de cuenta y en el refresco manual.** Sin watcher
   periódico.

9. **Un mix de Tidal es una playlist de solo lectura** (enmienda, 2026-12-24).
   Entra por URL a petición del dueño. Importarlo otra vez pone al día la misma
   playlist, y solo cambia cuando el usuario lo pide. Detalle en
   `docs/features/playlist-system.md`, «Mixes de Tidal».

## Consecuencias

- La migración reconstruye `playlists` y `playlist_tracks`; no se edita ninguna
  migración aplicada.
- Depende de #74-#76 para canónicas y modos; los tickets de push quedan bloqueados.
- Qobuz/Tidal pueden no exponer update/remove/reorder; la UI lo declara.
- Las pistas repetidas pueden colapsar al empujar; se avisa.
- El export M3U conserva orden y repeticiones.
- Las smart playlists no guardan pertenencia; no les afecta el modelo de duplicados.

## Alternativas descartadas

- **Mantener las locales en la cuenta 1.** Mezcla datos de usuario con una cuenta real.
- **Mantener `UNIQUE(playlist_id, track_id)`.** Una playlist real puede repetir pista.
- **Solo importar.** El propietario pidió bidireccional.
- **Push sin los modos de #76.** Dos fuentes de verdad y conflictos silenciosos.
- **Borrar el remoto al borrar el local.** Un clic local no debe destruir catálogo.

## Enmienda 2026-12-23 — Se envía con vista previa y confirmación (#888)

El dueño aprobó #888 en estos términos: Syncify puede enviar playlists a sus
cuentas de Spotify, Tidal o Qobuz, **siempre con vista previa y su confirmación
antes de cada envío** (llamada del 2026-12-23, 23:17 UTC: «Agrégalo.»). Cambia
los puntos 4, 5 y 7; el resto sigue igual.

1. **Nada se escribe al guardar.** El punto 4 preveía un push automático con cola
   de reintentos. Existían el interruptor, la cola y el cálculo de esperas, pero
   ningún proceso los vaciaba: la interfaz prometía un envío que nunca ocurría.
   Se retira la parte automática. El interruptor se conserva y ahora solo marca
   las cuentas a las que les faltan los últimos cambios.
2. **El envío tiene dos pasos.** Preparar lee la playlist del servicio, busca cada
   pista en su catálogo y no escribe nada. Confirmar ejecuta esa vista previa y
   ninguna otra: cada una vale una vez, caduca a los 30 minutos y se rechaza si
   la playlist cambió mientras tanto. El plan se queda en el backend; la
   interfaz solo devuelve su identificador.
3. **Spotify entra.** El punto 4 lo dejaba fuera. Necesita los permisos
   `playlist-modify-private` y `playlist-modify-public`, que las sesiones
   anteriores no tienen: hay que reconectar la cuenta una vez.
4. **Solo suma.** Enviar crea la playlist (privada), añade lo que falta y, en
   Spotify, cambia el nombre. No quita ni reordena nada en el servicio. Lo que
   solo está allí se queda, y en modo `editable` lo que el usuario quitó allí no
   se vuelve a añadir. La vista previa dice las dos cosas.
5. **`gana proveedor` sigue siendo de solo lectura** para su propia fuente (punto
   5), porque el siguiente sync desharía el cambio. Esa misma playlist sí puede
   enviarse a otra cuenta.
6. **Una copia no es una fuente.** Publicar una playlist local enlaza la fuente
   como decía el punto 7, en `gana local`. Enviar una importada a otra cuenta solo
   apunta la copia en `playlist_sends`: el sync no la lee, así que no puede
   cambiar la original.

**Descartado:** seguir con el push al guardar y añadir solo un aviso. Un servicio
no siempre distingue un reintento de un alta nueva, y el dueño pidió ver cada
envío antes de que ocurra.

# Migración: colecciones transferidas y lo que falta (#873)

Estado de la migración entre servicios por colección. La matriz de
capacidades (`migration_capability_matrix!` en
`src-tauri/src/commands/migration.rs`) decide qué colecciones acepta cada
destino; esta página dice qué hace el motor con ellas y qué no hace todavía.

## Qué hace hoy

- **Por defecto** el asistente y el modo servicio → servicio transfieren pistas,
  álbumes, artistas y playlists, con «crear playlists» activado. El asistente
  recorta la selección a lo que declara el destino mientras el usuario no la
  haya tocado a mano; el modo servicio envía las colecciones que el destino
  declara.
- **Registro por colección.** Cada elemento queda en `migration_items` con su
  `kind` (`track`, `album`, `artist`, `playlist`), su estado y su error. Las
  playlists se registran al terminar su fase (una fila por playlist: id de la
  playlist de origen, id de la playlist creada en el destino) y suman al total
  del job.
- **Búsqueda remota en Qobuz.** Si el espejo local no conoce el id de destino,
  el álbum se busca por artista + título y el artista por nombre, ambos con
  normalización exacta (sin mayúsculas, signos ni espacios sobrantes). Una
  coincidencia por nombre se guarda con método `search` y confianza 0,95. Es una
  petición por elemento no resuelto, sobre el cliente existente y su límite de
  peticiones.
- **Playlists.** Se crean en el destino con sus pistas en el orden del origen
  (solo Qobuz y Tidal escriben playlists).

## Lo que la migración todavía no hace

| Destino | Colección | Pendiente |
|---|---|---|
| Qobuz | álbumes | Sin desempate por nº de pistas ni UPC: el origen no los guarda. Otra edición («Deluxe») no coincide y el ítem queda sin match. |
| Qobuz | artistas | Solo nombre exacto normalizado; homónimos no se distinguen. |
| Tidal | álbumes, artistas | Sin búsqueda remota: solo resuelve lo que el espejo local ya conoce. El cliente no expone búsqueda de álbumes ni de artistas. |
| Spotify, Deezer, SoundCloud, Apple Music | álbumes, artistas | Igual que Tidal: solo espejo local. |
| Spotify, Deezer, SoundCloud, Apple Music | playlists | No se crean playlists remotas. |
| Todos | playlists | Solo se replican las playlists con al menos una pista transferida; una playlist sin pistas no deja fila. |
| Todos | playlists | «Reintentar» no vuelve a ejecutar una playlist fallida: el ítem queda `failed` con su error. |
| Todos | playlists | Las playlists no viajan solas: exigen `tracks` en la misma petición. |
| Todos | vista previa y resumen | La vista previa sigue contando solo pistas; el resumen final no desglosa por colección. |
| Todos | álbumes, artistas | La lectura de origen sale del espejo de favoritos: un favorito que nunca se sincronizó no se migra. |

Pruebas: `src-tauri/tests/migration_collections_items_test.rs` (cuatro `kind`
en un job, álbum y artista resueltos por búsqueda remota, playlist con pistas en
orden y reanudación con ítems de playlist) y
`ui/src/__tests__/views/MigrationDefaultCollections.spec.ts`.

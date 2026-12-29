# Migración: colecciones transferidas y lo que falta (#873)

Estado de la migración entre servicios por colección. La matriz de
capacidades (`migration_capability_matrix!` en
`src-tauri/src/commands/migration.rs`) decide qué colecciones acepta cada
destino; esta página dice qué hace el motor con ellas y qué no hace todavía.

## Qué hace hoy

- **Un solo asistente.** El modo Single-source (Source → Destination → Preview →
  Transfer) reúne los antiguos «Service → Service» y «Transfer Wizard»: un
  origen, un destino por transferencia. Multi-source sigue aparte. Un preset
  antiguo con varios destinos se abre con el primero.
- **Por defecto** transfiere pistas, álbumes, artistas y playlists, con «crear
  playlists» activado. Al elegir destino, la selección pasa a ser todo lo que
  ese destino declara; lo demás sale desactivado.
- **Registro por colección.** Cada elemento queda en `migration_items` con su
  `kind` (`track`, `album`, `artist`, `playlist`), su estado y su error. Las
  playlists se registran al terminar su fase (una fila por playlist: id de la
  playlist de origen, id de la playlist creada en el destino) y suman al total
  del job.
- **Búsqueda remota en Qobuz, Tidal y Spotify.** Si el espejo local no conoce el
  id de destino, el motor consulta el catálogo del destino en una página acotada
  (`REMOTE_SEARCH_LIMIT`). Para álbumes prioriza coincidencia exacta por UPC
  normalizado (método `upc`, confianza 0,99) —incluyendo consultas `upc:` en
  Spotify— y, en su defecto, artista + título normalizados con desempate por nº
  de pistas (método `search`, confianza 0,95); si ningún candidato coincide, el
  álbum queda sin match en lugar de guardar una edición equivocada. Para
  artistas busca por nombre exacto normalizado (`search`, confianza 0,95). Todas
  las búsquedas reutilizan la autenticación, el limitador de tasa y los
  reintentos 429/backoff existentes de cada cliente.
- **Playlists.** Se crean en el destino con sus pistas en el orden del origen
  (Qobuz, Tidal y Spotify escriben playlists) y pueden transferirse de forma
  independiente sin incluir pistas favoritas.

## Lo que la migración todavía no hace

| Destino | Colección | Pendiente |
|---|---|---|
| Qobuz, Tidal, Spotify | álbumes | Sin UPC en el origen, una edición con sufijo distinto («Deluxe») no coincide y el ítem queda sin match para evitar falsos positivos. |
| Qobuz, Tidal, Spotify | artistas | Solo nombre exacto normalizado; homónimos no se distinguen. |
| Deezer, SoundCloud, Apple Music | álbumes, artistas | Sin búsqueda remota ni escritura de colecciones: solo transfieren pistas. |
| Deezer, SoundCloud, Apple Music | playlists | No se crean playlists remotas. |
| Todos | playlists | Solo se replican las playlists con al menos una pista transferida o emparejada; una playlist sin pistas no deja fila. |
| Todos | playlists | «Reintentar» no vuelve a ejecutar una playlist fallida: el ítem queda `failed` con su error. |
| Todos | vista previa y resumen | La vista previa sigue contando solo pistas; el resumen final no desglosa por colección. |
| Todos | álbumes, artistas | La lectura de origen sale del espejo de favoritos: un favorito que nunca se sincronizó no se migra. |

Pruebas: `src-tauri/tests/migration_collections_items_test.rs` (cuatro `kind`
en un job, álbum y artista resueltos por búsqueda remota, playlist con pistas en
orden y reanudación con ítems de playlist) y
`ui/src/__tests__/views/MigrationDefaultCollections.spec.ts`.

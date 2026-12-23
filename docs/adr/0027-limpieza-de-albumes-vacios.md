# ADR-0027 — Limpieza de álbumes vacíos sin identidad

**Estado:** aceptado · **Fecha:** 2026-12-22
**Origen:** cierre de la beta, reportes 42 y 43. Decisiones del propietario el
22 de diciembre («Sí, hazla así»; «Si» a la limpieza con copia previa) y el
23 de diciembre («En cada arranque»).
**Código:** `src-tauri/src/services/orphan_albums.rs` y los importadores de cada servicio;
pruebas en `src-tauri/tests/orphan_albums_import_test.rs`.

## Contexto

La biblioteca del propietario tenía 8,364 álbumes sin pistas. Una consulta de
solo lectura sobre su base (22 dic) encontró que 2,988 no tienen pistas por
ningún camino, ni UPC, ni ID de servicio o de MusicBrainz, ni pertenencia a
una colección, y no son favoritos. Todos tienen artista y portada.

Causa comprobada en el código: las importaciones crean la fila del álbum con
el título que trae el servicio antes de saber si la pista ya existe. Si la
pista ya estaba (por ID de servicio o ISRC), el UPSERT hace
`album_id = COALESCE(album_id, ?)` y la pista se queda en su álbum de siempre.
El álbum nuevo queda vacío. Pasa con singles, recopilaciones y ediciones con
otro título. Que los 2,988 vengan de esta ruta es una inferencia fuerte: la
base se creó entera el 11 de diciembre y no hay corridas de sincronización
registradas esos días.

`is_stub` no sirve para distinguirlos: la migración 0151 marcó como stub todos
los álbumes vacíos. Los únicos stubs hechos a propósito son los de favoritos.

## Decisión

0. **Corregir la causa** (`settle_imported_track_album`): justo después de
   resolver la pista con el álbum que trae el servicio, cada importador
   (Spotify, Qobuz, Apple Music, Deezer y Tidal) decide su lugar:
   - Si la pista ya está en ese álbum, nada cambia.
   - Reglas #44, caso inverso: si llega el disco original (tipo `album`, no
     recopilación) y la pista está en su sencillo (álbum con solo esa pista y
     su mismo título) o en una recopilación, la pista pasa al original y el
     anterior se le liga en `track_album_links`.
   - Si no, la pista se queda donde estaba (el sencillo y la recopilación no le
     quitan el disco original) y la edición que llegó se le liga. Así ningún
     álbum creado por la importación queda vacío y se conserva la relación con
     lo que el usuario guardó; si guardó el sencillo y el disco, quedan los dos.
   - Una pista sin álbum (Apple Music la crea así) se queda en el que llegó.
1. **Criterio único** (`ORPHAN_ALBUM_SQL`): sin pistas (`tracks` ni
   `track_album_links`), sin pertenencia de colección `album`, sin UPC, sin
   `musicbrainz_id`, `musicbrainz_release_group_id`, `spotify_id`, `tidal_id`
   ni `qobuz_id`, y no favorito. No mira `is_stub`.
2. **Limpieza única al arrancar**: copia completa con `VACUUM INTO` junto a la
   base, verificada con `quick_check` y el mismo número de álbumes. Solo si la
   copia es buena, borra en una transacción lo que cumple el criterio y guarda
   en `settings` (`orphan_albums_cleanup_v1`) la fecha, el conteo y la ruta de
   la copia. Si encuentra más de 3,500 o la base no es un archivo, no borra.
3. **Barrido en cada arranque y al cerrar cada importación**: quita, con el
   mismo criterio y sin copia, los álbumes creados desde el último barrido
   (`orphan_albums_swept_at`) o desde el inicio de la corrida. No corre si hay
   una sincronización en marcha. Si encuentra más de 1,000, no borra y lo deja
   en el registro. Siempre registra el conteo.
4. **Los vacíos con UPC o ID** no se borran: se ligan al álbum real cuando es
   seguro o van a Reviews.

## Consecuencias

- Una importación ya no deja álbumes vacíos sin identidad de forma duradera,
  incluidas las rutas que no abren `sync_runs`.
- La copia de la limpieza única queda junto a la base
  (`syncify_before_empty_album_cleanup_<fecha>.db.bak`).
- Las limpiezas quedan como red de seguridad, como eligió el propietario, para
  rutas que no reconozcan la pista con las mismas claves.

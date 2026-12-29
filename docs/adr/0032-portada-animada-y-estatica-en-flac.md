# ADR-0032 — Coexistencia de portada animada y estática en FLAC

**Estado:** aceptado · **Fecha:** 2026-12-29

## Contexto

Cuando el usuario activa la incrustación de portadas animadas en FLAC
(`dl_embed_animated_cover`), el archivo necesita decidir cómo conviven la
portada animada (`image/webp`) y la portada estática (`cover.jpg`). En pruebas
reales con Symfonium, si un FLAC lleva cualquier imagen estática incrustada —sin
importar el `PictureType`—, Symfonium prioriza la estática y oculta la
animación. Por otra parte, cuando `dl_skip_cover_when_embedded` estaba activo,
`ArtifactPolicy::without_embedded_duplicates` contaba el WebP animado incrustado
como si ya hubiese portada estática dentro del FLAC y suprimía `cover.jpg` en
el 100 % de las carpetas con `cover.webp`.

## Decisión

Se introduce el ajuste KV `dl_animated_cover_coexistence` (clave de usuario en
`SETTINGS_KV_KEYS`) con dos modos cuando existe portada animada y
`dl_embed_animated_cover` está activo:

1. **`animated_in_static_out` (por defecto):**
   - El FLAC contiene **solo** el WebP animado como `CoverFront` (tipo `3`),
     eliminando cualquier bloque `PICTURE` estático secundario.
   - La portada estática se guarda fuera como `cover.jpg` en la carpeta del
     álbum. `dl_skip_cover_when_embedded` no suprime `cover.jpg` cuando lo
     incrustado es solo la portada animada.
   - Si el usuario desactiva `dl_generate_cover_art`, se respeta y no se escribe
     `cover.jpg` (la UI explica esta interacción).

2. **`both_embedded`:**
   - El FLAC contiene el WebP animado como `CoverFront` (tipo `3`) y la portada
     estática como bloque `PICTURE` adicional de tipo `Other` (tipo `0`) con
     descripción canónica `Syncify Static Cover`.
   - Como la portada estática sí vive dentro del audio,
     `dl_skip_cover_when_embedded` puede omitir `cover.jpg`.

## Invariantes

- **MIME y dimensiones:** cada bloque `PICTURE` escrito o saneado declara el
  `mime_type` y las dimensiones reales (`width`, `height`) correspondientes a
  sus bytes (VP8X para WebP animado, JPEG/PNG para estática).
- **Lectores de Syncify:** biblioteca/reproductor (`resolve_track_sidecars`),
  editor de etiquetas (`read_track_tags`), verificación (`verify_flac_tags`),
  extractor (`extract_cover_picture` / `extract_static_cover_picture`) y
  MPRIS/SMTC (`resolve_static_art_url`) seleccionan la imagen adecuada en ambos
  modos sin confundir un WebP animado con una portada estática.
- **Reescritura de tags:** editar etiquetas o re-etiquetar desde enriquecimiento
  nunca pierde ninguno de los dos bloques `PICTURE`.
- **Aplicación bajo demanda:** `sweep_animated_covers` aplica el modo vigente a
  los álbumes ya descargados que tengan portada animada (incluso si `cover.webp`
  ya existía en disco).
- **Solo los ficheros del álbum:** se reescriben los que `downloads` anota para
  ese álbum, nunca el resto de la carpeta. Los importados (`local`) solo con
  `write_enriched_tags_to_external`.
- **Ninguna portada estática se pierde:** se quita de un FLAC solo si los mismos
  bytes quedan dentro de él o en un `cover.jpg`/`cover.png` de su carpeta. Si ya
  hay un `cover.jpg` distinto, o no se permite crearlo, el fichero se deja como
  está.
- **Carpetas compartidas:** si la carpeta guarda música de varios álbumes, no
  recibe `cover.webp`, `cover.jpg` ni asociación en la base.
- **Escritura:** sobre una copia en la misma carpeta, con el audio comprobado,
  que sustituye al original.

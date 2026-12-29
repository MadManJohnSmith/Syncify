# Metadatos de las descargas: campo → etiqueta

> **Idioma:** español. Sin traducción todavía; el índice que marca su estado
> está en `docs/README.en.md`.

**Estado de revisión:** 2026-12-12 — contrastado contra el árbol al cerrar #851
(créditos por rol, `ARTISTS_TAGS`, `COPYRIGHT`) y #857 (créditos de Tidal en
FLAC y M4A, IDs de MusicBrainz en el re-etiquetado). No verificado en vivo: lo
que Qobuz, Tidal y MusicBrainz devuelven hoy (la respuesta de
`tracks/{id}/credits` de Tidal se probó con un fixture, no con la API); las
columnas «se obtiene» salen de lo que el código deserializa, no de una captura
de la API.
**Leer antes de modificar:** `crates/syncify-flac-writer/src/lib.rs`,
`crates/syncify-core-domain/src/credit_tags.rs`, `src-tauri/src/services/enrichment.rs`

Este documento responde a una pregunta: **¿qué dato del proveedor acaba en qué
etiqueta del fichero?** Cada campo cae en una de tres clases:

- **Escrito**: llega a una etiqueta del fichero descargado.
- **Obtenido y no escrito**: el código lo deserializa o lo calcula, pero no
  sale a ninguna etiqueta (puede ir a la BD o usarse solo para emparejar).
- **No obtenido**: ni siquiera se lee de la respuesta del proveedor.

Para el flujo de enriquecimiento (MusicBrainz, Last.fm, AcoustID) y el worker
de fondo, ver `docs/features/metadata-enrichment.md`; para el orquestador de
descargas, `docs/features/download-pipeline.md`.

## Rutas de código

| Pieza | Dónde |
|---|---|
| Escritor FLAC (claves Vorbis, lista de claves gestionadas, verificación) | `crates/syncify-flac-writer/src/lib.rs` (`apply_flac_tags_with_options`, `MANAGED_VORBIS_KEYS`, `verify_flac_tags`) |
| Reparto de créditos por rol | `crates/syncify-core-domain/src/credit_tags.rs` (`credit_tags_from_string`) sobre `parse_credits_string` de `crates/syncify-core-domain/src/metadata.rs` |
| Aviso de copyright repetido | `dedupe_copyright` en `crates/syncify-core-domain/src/metadata.rs` |
| Escritor M4A | `src-tauri/src/services/mp4_writer.rs` |
| Política de qué etiquetas se emiten (`write_*`) | `src-tauri/src/services/tag_writer.rs` (`apply_tag_policy`) |
| Descarga Qobuz (FLAC) | `src-tauri/src/download/qobuz.rs` |
| Descarga Tidal (FLAC y M4A) | `src-tauri/src/services/tidal_pipeline.rs` (`fetch_tidal_credit_string`) |
| Créditos de Tidal (petición y cadena de créditos) | `get_track_credits_with_country` en `crates/syncify-tidal-downloader/src/lib.rs`; `credit_string_from_tidal_json` en `crates/syncify-core-domain/src/credit_tags.rs` |
| Enriquecimiento (fusión de candidatos de proveedor y MusicBrainz) | `src-tauri/src/services/enrichment.rs` (`EnrichmentEngine`) |
| Re-etiquetado desde la BD tras enriquecer | `src-tauri/src/services/enriched_file_tags.rs` (`retag_file_from_db`, `sync_after_enrichment`) |

## Créditos por rol (#851)

El proveedor sirve los créditos como una cadena (Qobuz) o como una lista de
`{type, contributors}` (Tidal, ver abajo; `credit_string_from_tidal_json` la
convierte a la misma cadena). Qobuz usa el formato
«nombre primero»: `Nombre, Rol, Rol - Nombre, Rol`, con ` - ` entre personas y
comas entre una persona y sus roles. `parse_credits_string` la trocea por
persona y rol (también hacia `track_credits` en la BD); `credit_tags_from_string`
reparte cada rol en una etiqueta estándar y el escritor FLAC las emite.

| Rol del proveedor (se ignora mayúsculas, espacios y guiones) | Etiqueta Vorbis |
|---|---|
| `Producer`, `CoProducer`, `ExecutiveProducer`, … (todo lo que contiene «producer») | `PRODUCER` |
| `Mixer`, `MixingEngineer`, `Mixed…` | `MIXER` |
| `Engineer`, `RecordingEngineer`, `MasteringEngineer`, `Mastering…`, `Masterer` | `ENGINEER` |
| `Lyricist`, `Lyrics`, `ComposerLyricist` (cuenta también como compositor) | `LYRICIST` |
| `Arranger`, `Orchestrator` | `ARRANGER` |
| `Conductor` | `CONDUCTOR` |
| `Remixer` | `REMIXER` |
| `Composer`, `ComposerLyricist`, `Songwriter`, `Writer` | `COMPOSER` solo desde el compositor del proveedor (ver abajo) |
| Cualquier otro rol de interpretación (`Guitar`, `Vocals`, `BackgroundVocals`, …) | `PERFORMER` = `Nombre (instrumento)`, una entrada por persona y rol |
| `MainArtist`, `FeaturedArtist`, `AssociatedPerformer`, `StudioPersonnel`, … | nada: el artista ya va en `ARTIST` |
| `Publisher`, `Label`, `RecordLabel`, `A&R`, `Photographer`, … | nada |

Reglas del escritor:

- Una persona con varios roles aparece en cada etiqueta que le toque; los
  repetidos se escriben una vez.
- Un re-etiquetado **sustituye** las etiquetas de rol (`PRODUCER`, `MIXER`,
  `ENGINEER`, `LYRICIST`, `ARRANGER`, `CONDUCTOR`, `REMIXER`, `PERFORMER`) en
  bloque: las claves están en `MANAGED_VORBIS_KEYS` y el escritor borra las del
  reparto anterior antes de escribir.
- `PERFORMER` deja de llevar la cadena cruda cuando hay créditos con rol. Una
  lista plana sin roles de autoría ni el separador ` - ` (`Nombre, Nombre`)
  se sigue escribiendo tal cual en `PERFORMER`.
- `COMPOSER` sigue saliendo solo del compositor que da el proveedor
  (`composer`): lo gobierna el ajuste `write_work_composer`, y los créditos no
  deben saltárselo. Tidal no da compositor aparte de los créditos: el pipeline
  usa el de los créditos (`composer_from_credit_string`) cuando el
  enriquecimiento no aporta otro.
- El escritor M4A reparte la misma cadena (`Mp4Metadata::credits`) en átomos
  libres `----:com.apple.iTunes:PRODUCER`, `MIXER`, `ENGINEER`, `LYRICIST`,
  `ARRANGER`, `CONDUCTOR`, `REMIXER` y `PERFORMER`, una entrada de datos por
  persona; un re-etiquetado sustituye esas claves en bloque. `©wrt` (compositor)
  toma el de los créditos solo si no hay otro.
- `verify_flac_tags` espera las etiquetas repartidas, no la cadena cruda.

## Qobuz → FLAC

Origen: `QobuzTrack` y `QobuzAlbum` en `src-tauri/src/download/qobuz.rs`; las
etiquetas salen del bloque `FlacMetadata` de esa misma descarga, completado con
lo que devuelve el motor de enriquecimiento.

| Campo de Qobuz | Estado | Etiqueta Vorbis |
|---|---|---|
| `title` | Escrito | `TITLE` (las marcas «feat.» pasan a `ARTIST`) |
| artista de la pista | Escrito | `ARTIST` (multivalor) |
| `album.title` | Escrito | `ALBUM` |
| `album.artist` | Escrito | `ALBUMARTIST` |
| `composer.name` | Escrito | `COMPOSER` (sujeto a `write_work_composer`) |
| `performers` (cadena de créditos) | Escrito, repartido | `PRODUCER`, `MIXER`, `ENGINEER`, `LYRICIST`, `ARRANGER`, `CONDUCTOR`, `REMIXER`, `PERFORMER` (sección anterior) |
| `work` | Escrito | `WORK` (sujeto a `write_work_composer`) |
| `track_number`, `album.tracks_count` | Escrito | `TRACKNUMBER`, `TRACKTOTAL` |
| `media_number`, `album.media_count` | Escrito | `DISCNUMBER`, `DISCTOTAL`, `TOTALDISCS` |
| `isrc` | Escrito | `ISRC` |
| `album.release_date_original` | Escrito | `DATE`/`YEAR`, `RELEASEDATE`, `ORIGINALDATE` |
| `copyright` (de la pista) | Escrito, sin repetición | `COPYRIGHT` (`dedupe_copyright` en el origen y en el escritor) |
| `album.label.name` | Escrito | `LABEL`, `RECORDLABEL`, `ORGANIZATION` (sujeto a `write_label`) |
| `album.upc` | Escrito | `BARCODE`, `UPC` |
| `parental_warning` | Escrito | `EXPLICIT` |
| `album.genre.name` | Escrito | `GENRE` (el enriquecimiento puede ampliarlo) |
| `bpm` | Escrito | `BPM` |
| `album.release_type` | Obtenido, solo clasifica | decide el tipo de edición (`release_kind`); `RELEASETYPE` sale del enriquecimiento, no de este campo |
| `version` | Escrito | `VERSION`; además va entre paréntesis en `TITLE` si es un remaster o si el catálogo nombra esa versión (`download/tag_title.rs`) |
| `album.released_at` | Obtenido, no escrito | — |
| `album.goodies` (folleto PDF) | Obtenido, no etiqueta | el PDF se guarda aparte |
| `album.image` | Obtenido | portada incrustada (`METADATA_BLOCK_PICTURE`), no una etiqueta de texto |
| `copyright` del álbum | No obtenido | `QobuzAlbum` no lo deserializa |
| lista completa de artistas del álbum, `performer` distinto del artista | No obtenido / sin uso | — |

Etiquetas de Syncify que se añaden siempre que el ajuste correspondiente lo
permite: `BITDEPTH`, `SAMPLINGRATE`, `COMMENT`, `SYNCIFY_AUDIO_SOURCE`,
`SYNCIFY_DOWNLOAD_DATE`, `SYNCIFY_QUALITY_SCORE`, `SYNCIFY_LYRICS_SOURCE`,
`SYNCIFY_COVER_SOURCE`.

## Tidal → FLAC y M4A

Origen: `TidalTrack` y `TidalAlbum` en `crates/syncify-core-domain/src/metadata.rs`.
La descarga rellena `FlacMetadata` en `src-tauri/src/services/tidal_pipeline.rs`
y `tidal_origin_metadata` pasa al enriquecimiento lo que Tidal aporta
(`bpm`, `explicit`, `copyright`, `upc`, sello del álbum).

| Campo de Tidal | Estado | Etiqueta |
|---|---|---|
| `title`, `artist`/`artists`, `album.title`, `album.artist` | Escrito | `TITLE`, `ARTIST`, `ALBUM`, `ALBUMARTIST` |
| `trackNumber`, `volumeNumber`, `album.numberOfTracks`, `album.numberOfVolumes` | Escrito | `TRACKNUMBER`, `DISCNUMBER`, `TRACKTOTAL`, `DISCTOTAL` |
| `isrc` | Escrito | `ISRC` |
| `album.releaseDate` | Escrito | `DATE`, `RELEASEDATE`, `YEAR` y `ORIGINALDATE` (salvo que el enriquecimiento dé otra); sin fecha del proveedor ni del catálogo no se escribe ninguna |
| `copyright` (pista, o el del álbum si falta) | Escrito, sin repetición | `COPYRIGHT` (FLAC) / `cprt` (M4A), ambos con `dedupe_copyright` |
| `album.label` | Escrito | `LABEL`, `RECORDLABEL`, `ORGANIZATION` |
| `album.upc` | Escrito | `BARCODE`, `UPC` |
| `explicit` | Escrito | `EXPLICIT` |
| `bpm` | Escrito | `BPM` |
| `audioQuality`, `mediaMetadata` | Obtenido | calidad del flujo → `BITDEPTH`, `SAMPLINGRATE`, `COMMENT` |
| `version` | Escrito | como en Qobuz: `VERSION` (FLAC) y, si procede, en el título |
| `album.type` | Obtenido, solo clasifica | detección de recopilación (`COMPILATION`) |
| Créditos por rol (compositor, letrista, productor, ingeniero, …) | Escrito, repartido (#857) | `PRODUCER`, `MIXER`, `ENGINEER`, `LYRICIST`, `ARRANGER`, `CONDUCTOR`, `REMIXER`, `PERFORMER` (FLAC) y los mismos átomos libres de iTunes (M4A); `COMPOSER`/`©wrt` si falta compositor |

El álbum incrustado en la pista viene sin total, UPC ni sello: se completa con
`GET /v1/albums/{id}` y, si tampoco los da, con lo que la biblioteca sabe de ese
mismo álbum. El género, que Tidal no sirve, sale de la biblioteca.

### Créditos de Tidal (#857)

Cada descarga nueva de Tidal pide `GET /v1/tracks/{id}/credits`
(`TidalDownloader::get_track_credits_with_country`) justo antes de etiquetar,
tanto en FLAC como en M4A. La respuesta es una lista de
`{"type": "Producer", "contributors": [{"name": "…"}]}` (también se acepta
`{"items": [...]}`). `credit_string_from_tidal_json` agrupa por persona y
la convierte en la cadena `Nombre, Rol, Rol - Nombre, Rol` que ya reparte
`credit_tags_from_string`, de modo que Qobuz y Tidal comparten el mapeo de roles
(`Producer`, `Mixing Engineer`, `Mastering Engineer`, `Engineer`, `Lyricist`,
`Composer`, `Arranger`, `Remixer`, `Vocals`, `Guitar`, …). Una coma o un ` - ` dentro
de un nombre no parte la lista.

Un fallo de la consulta (red, autenticación, 404, cuerpo ilegible, diez segundos
sin respuesta) **nunca** falla la descarga: se registra con `warn!` y la pista
sale como antes, con `PERFORMER` igual al artista.

## Contenedor FLAC y fila de `downloads`

Vale para todos los servicios. Antes del gate, `services/flac_container.rs`
rellena el MD5 de `STREAMINFO` y el `SEEKTABLE` que falten; un audio cuyas
muestras no cuadran con `STREAMINFO` se deja sin certificar. Con la descarga ya
registrada, y tras cada enriquecimiento, `refresh_download_record` calcula
`metadata_completeness` con los pesos del usuario y rellena `file_hash`, por el
que la biblioteca reconoce un fichero movido.

Volver a enriquecer una pista aplica lo mismo a su fichero ya descargado, y
además recorta espacios, quita las editoriales de `PERFORMER` y normaliza el
género. En los ficheros importados solo rellena lo que falta.

## MusicBrainz (enriquecimiento)

El motor (`EnrichmentEngine::resolve_track_metadata`) funde los candidatos del
proveedor con los de MusicBrainz y devuelve, por campo, el valor y su fuente.
Las descargas de Qobuz lo aplican al `FlacMetadata` antes de escribir.

| Dato | Estado | Etiqueta |
|---|---|---|
| ID de grabación | Escrito | `MUSICBRAINZ_TRACKID`, `MUSICBRAINZ_RELEASETRACKID` |
| ID de lanzamiento | Escrito | `MUSICBRAINZ_ALBUMID`, `MUSICBRAINZ_RELEASEID` |
| ID de artista, de artista del álbum | Escrito | `MUSICBRAINZ_ARTISTID`, `MUSICBRAINZ_ALBUMARTISTID` |
| ID de release group, de obra | Escrito | `MUSICBRAINZ_RELEASEGROUPID`, `MUSICBRAINZ_WORKID` |
| sello, nº de catálogo, código de barras | Escrito | `LABEL`…, `CATALOGNUMBER`, `BARCODE`/`UPC` |
| tipo, estado y país del lanzamiento | Escrito | `RELEASETYPE`, `RELEASESTATUS`, `RELEASECOUNTRY`/`COUNTRY`/`RELEASEREGION` |
| idioma | Escrito | `LANGUAGE` |
| géneros, etiquetas de grabación | Escrito | `GENRE`, `STYLE`, `TAGS`/`ALBUMTAGS`, `MOOD` |
| etiquetas de artista | Escrito | `ARTISTS_TAGS` (ver abajo) |
| huella y AcoustID | Escrito | `ACOUSTID_FINGERPRINT`, `ACOUSTID_ID` |
| relaciones de la grabación (productor, ingeniero, mezcla, …) | **No obtenido** | la consulta usa `inc=genres+isrcs` (`src-tauri/src/services/musicbrainz.rs`), sin `artist-rels` |

Los IDs de MusicBrainz están sujetos a `write_musicbrainz_ids`.

### `ARTISTS_TAGS`

Antes caía al género de la pista cuando el proveedor no daba etiquetas de
artista: un FLAC de Qobuz llevaba `ARTISTS_TAGS=Alternativa & Indie`, el
género. Ahora solo lleva etiquetas que el proveedor da como del artista (hoy:
las etiquetas de la grabación de MusicBrainz y las del origen); sin ellas, la
etiqueta no se escribe. El género va en `GENRE`.

### `COPYRIGHT`

Qobuz sirve a veces el aviso repetido (`2020 Sello 2020 Sello`).
`dedupe_copyright` deja una copia cuando el texto entero es la misma frase
repetida (también separada por ` / `, ` | `, `; ` o `, `); dos avisos distintos
se conservan.

## Si MusicBrainz está ocupado durante la descarga

Cuando MusicBrainz responde ocupado (503 o consultas en pausa) en la descarga,
ese FLAC sale sin `MUSICBRAINZ_*`. El reintento existe y **sí** escribe en el
fichero: `EnrichmentWorker::process_next_track` (`src-tauri/src/enrichment_worker.rs`)
guarda el ID de grabación en `tracks.musicbrainz_id` y llama a
`sync_after_enrichment`, que llega a `retag_file_from_db`
(`src-tauri/src/services/enriched_file_tags.rs`). Esa ruta solo rellena huecos
—no pisa lo que el fichero ya tiene—, escribe en un temporal, comprueba que el
audio no cambió y respeta `write_enriched_tags_to_downloads` y
`write_musicbrainz_ids`.

Lo que cubre y lo que no:

| Etiqueta | Re-etiquetado tras enriquecer |
|---|---|
| `MUSICBRAINZ_TRACKID` (y `…RELEASETRACKID`) | Sí, desde `tracks.musicbrainz_id` |
| `MUSICBRAINZ_ALBUMID` (y `…RELEASEID`) | Sí, si `albums.musicbrainz_id` está relleno |
| `MUSICBRAINZ_ARTISTID` | Sí, desde `artists.musicbrainz_id` del artista principal de la pista |
| `MUSICBRAINZ_ALBUMARTISTID` | Sí, desde `artists.musicbrainz_id` del artista principal del álbum (`album_artists`) |
| `MUSICBRAINZ_RELEASEGROUPID` | Sí, desde `albums.musicbrainz_release_group_id` |
| `MUSICBRAINZ_WORKID` | Sí, desde `tracks.musicbrainz_work_id` |

Los cuatro IDs (#857) siguen la misma regla que el resto: solo se escriben si el
fichero no los tiene, si el valor es un UUID (no `NOT_FOUND`/`MISMATCH`) y si
`write_musicbrainz_ids` está activo. En M4A van como `MusicBrainz Artist Id`,
`MusicBrainz Album Artist Id`, `MusicBrainz Release Group Id` y
`MusicBrainz Work Id`.

El release group y la obra no tenían columna: la migración
`0152_musicbrainz_release_group_and_work_ids.sql` añade
`albums.musicbrainz_release_group_id` y `tracks.musicbrainz_work_id`, y el
worker de enriquecimiento (`persist_release_group_and_work_ids` en
`src-tauri/src/enrichment_worker.rs`) los rellena —solo si están vacíos— con lo
que resolvió MusicBrainz, antes de llamar a `sync_after_enrichment`. Un fichero
descargado con MusicBrainz ocupado, y enriquecido después, ya los recibe. Las
filas enriquecidas antes de la migración no tienen release group ni obra hasta
que se vuelvan a enriquecer.

## Huecos conocidos

Registrados aquí porque están fuera del arreglo de #851 y #857 (congelación de
beta: solo lo que rompe un recorrido):

1. **MusicBrainz sin relaciones.** Productores e ingenieros de MusicBrainz no se
   consultan (`inc=genres+isrcs` en `src-tauri/src/services/musicbrainz.rs`, sin
   `artist-rels`); los créditos solo vienen del proveedor (Qobuz y Tidal).
2. **Qobuz: `version`, `released_at` y el copyright del álbum** no llegan a
   ninguna etiqueta.
3. **Filas enriquecidas antes de #857** sin release group ni obra en la BD: los
   reciben al volver a enriquecerse.

# Metadatos de las descargas: campo → etiqueta

> **Idioma:** español. Sin traducción todavía; el índice que marca su estado
> está en `docs/README.en.md`.

**Estado de revisión:** 2026-12-12 — contrastado contra el árbol al cerrar #851
(créditos por rol, `ARTISTS_TAGS`, `COPYRIGHT`). No verificado en vivo: lo que
Qobuz, Tidal y MusicBrainz devuelven hoy; las columnas «se obtiene» salen de lo
que el código deserializa, no de una captura de la API.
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
| Descarga Tidal (FLAC y M4A) | `src-tauri/src/services/tidal_pipeline.rs` |
| Enriquecimiento (fusión de candidatos de proveedor y MusicBrainz) | `src-tauri/src/services/enrichment.rs` (`EnrichmentEngine`) |
| Re-etiquetado desde la BD tras enriquecer | `src-tauri/src/services/enriched_file_tags.rs` (`retag_file_from_db`, `sync_after_enrichment`) |

## Créditos por rol (#851)

El proveedor sirve los créditos como una cadena. Qobuz usa el formato
«nombre primero»: `Nombre, Rol, Rol - Nombre, Rol`, con ` - ` entre personas y
comas entre una persona y sus roles. `parse_credits_string` la trocea por
persona y rol (también hacia `track_credits` en la BD); `credit_tags_from_string`
reparte cada rol en una etiqueta estándar y el escritor FLAC las emite.

| Rol del proveedor (se ignora mayúsculas, espacios y guiones) | Etiqueta Vorbis |
|---|---|
| `Producer`, `CoProducer`, `ExecutiveProducer`, … (todo lo que contiene «producer») | `PRODUCER` |
| `Mixer`, `MixingEngineer`, `Mixed…` | `MIXER` |
| `Engineer`, `RecordingEngineer`, `MasteringEngineer`, `Mastering…` | `ENGINEER` |
| `Lyricist`, `Lyrics`, `ComposerLyricist` (cuenta también como compositor) | `LYRICIST` |
| `Arranger`, `Orchestrator` | `ARRANGER` |
| `Conductor` | `CONDUCTOR` |
| `Remixer` | `REMIXER` |
| `Composer`, `ComposerLyricist` | `COMPOSER` solo desde el compositor del proveedor (ver abajo) |
| Cualquier otro rol de interpretación (`Guitar`, `Vocals`, `BackgroundVocals`, …) | `PERFORMER` = `Nombre (instrumento)`, una entrada por persona y rol |
| `MainArtist`, `FeaturedArtist`, `AssociatedPerformer`, `StudioPersonnel`, … | nada: el artista ya va en `ARTIST` |
| `Publisher`, `Label`, `A&R`, `Photographer`, … | nada |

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
  deben saltárselo.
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
| `version` | Obtenido, no escrito | solo se añade al título del candidato al emparejar el catálogo; el `TITLE` escrito es `title` |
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
| `album.releaseDate` | Escrito | fecha y año; `ORIGINALDATE` se fija a `AAAA-01-01` salvo que el enriquecimiento dé otra |
| `copyright` (pista, o el del álbum si falta) | Escrito, sin repetición | `COPYRIGHT` (FLAC) / `cprt` (M4A), ambos con `dedupe_copyright` |
| `album.label` | Escrito | `LABEL`, `RECORDLABEL`, `ORGANIZATION` |
| `album.upc` | Escrito | `BARCODE`, `UPC` |
| `explicit` | Escrito | `EXPLICIT` |
| `bpm` | Escrito | `BPM` |
| `audioQuality`, `mediaMetadata` | Obtenido | calidad del flujo → `BITDEPTH`, `SAMPLINGRATE`, `COMMENT` |
| `version` | Obtenido, no escrito | — |
| `album.type` | Obtenido, solo clasifica | detección de recopilación (`COMPILATION`) |
| Créditos por rol (compositor, letrista, productor, ingeniero, …) | **No obtenido** | Ver «Huecos» |

`PERFORMER` en Tidal es hoy el nombre del artista (`flac_meta.performers` se
fija al artista): sin créditos del proveedor no hay nada que repartir.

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
| `MUSICBRAINZ_ARTISTID`, `…ALBUMARTISTID`, `…RELEASEGROUPID`, `…WORKID` | **No**: el re-etiquetado no los lee de la BD, así que un fichero descargado con MusicBrainz ocupado no los recibe después |

## Huecos conocidos

Registrados aquí porque están fuera del arreglo de #851 (congelación de beta:
solo lo que rompe un recorrido):

1. **Créditos de Tidal.** Tidal no entrega créditos por rol al pipeline: no hay
   llamada a su recurso de créditos por pista (el propio #851 lo cita como
   `/tracks/{id}/credits`; no verificado contra la API desde este árbol). Una
   descarga de Tidal no lleva `PRODUCER`/`MIXER`/`ENGINEER`/… hasta que se
   obtengan. El reparto de `credit_tags_from_string` serviría tal cual si el
   pipeline formara la cadena `Nombre, Rol - Nombre, Rol`.
2. **Etiquetas de rol en M4A.** El escritor M4A no emite `PRODUCER` & co.
   (`src-tauri/src/services/mp4_writer.rs`): su único proveedor es Tidal, que
   hoy no aporta créditos.
3. **MusicBrainz sin relaciones.** Productores e ingenieros de MusicBrainz no se
   consultan; los créditos solo vienen del proveedor.
4. **IDs de artista, release group y obra tras un fallo de MusicBrainz**: ver
   la tabla anterior.
5. **Qobuz: `version`, `released_at` y el copyright del álbum** no llegan a
   ninguna etiqueta.

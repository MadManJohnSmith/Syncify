//! Escribe en el fichero las etiquetas que el enriquecimiento dejó en la BD (#673).
//!
//! Antes el enriquecimiento actualizaba `tracks` pero el fichero conservaba lo que trajo
//! la descarga: género 93/100 en BD y 21/100 en ficheros, ReplayGain calculado y no
//! persistido. Este módulo cierra ese hueco con tres garantías:
//!
//! * **Solo rellena huecos.** Un valor que el fichero ya tiene no se pisa (el género
//!   multivalor del proveedor no se degrada al género primario de la BD).
//! * **Atómico y sin tocar el audio.** Las etiquetas se escriben en una copia temporal
//!   del mismo directorio, se releen, se comprueba que el hash del audio no cambió y
//!   solo entonces la copia sustituye al original. Cualquier fallo deja el original
//!   intacto.
//! * **Gobernado por ajustes.** `write_enriched_tags_to_downloads` (fábrica: activado)
//!   para lo que descargó Syncify; `write_enriched_tags_to_external` (fábrica: apagado)
//!   para ficheros importados (`downloads.effective_service = 'local'`). Los flags
//!   `write_*` de `metadata_preferences` siguen filtrando qué etiquetas se emiten.
//!
//! FLAC, M4A y MP3 (#777). En MP3, sin BPM, tonalidad ni ReplayGain.

use crate::download::id3_writer::{patch_and_verify_mp3_tags, read_mp3_tags, Mp3Tags};
use crate::download::identity::same_release_title;
use crate::models::MetadataPreferences;
use crate::services::mp4_writer::{apply_and_verify_mp4_tags, Mp4Metadata};
use crate::services::repair_guardrail::{
    compute_bytes_sha256, extract_audio_content_hash_from_bytes,
};
use crate::services::tag_writer::{
    apply_flac_tags_with_options, apply_tag_policy, clean_tag_text, load_tag_policy,
    verify_flac_tags, FlacMetadata, TagWriteOptions,
};
use sqlx::{Row, SqlitePool};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use syncify_metadata_domain::scoring::{
    calculate_metadata_score, ScoringWeights, TrackMetadataScoreInput,
};
use tracing::{debug, info, warn};

/// Qué pasó con el fichero de una pista.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetagOutcome {
    /// Se escribieron estas etiquetas (nombres lógicos, no claves del contenedor).
    Written { fields: Vec<&'static str> },
    /// El fichero ya tenía todo lo que la BD podía aportar.
    AlreadyUpToDate,
    /// No se tocó el fichero; el motivo es estable para tests y logs.
    Skipped(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Container {
    Flac,
    Mp4,
    Mp3,
}

/// Valores que la BD aporta, ya saneados (sin centinelas ni vacíos).
#[derive(Debug, Clone, Default)]
struct DbValues {
    genre: Option<String>,
    label: Option<String>,
    /// Álbum al que pertenecen `album_label`, `barcode` y `track_total`.
    album: Option<String>,
    album_label: Option<String>,
    barcode: Option<String>,
    track_total: Option<u32>,
    year: Option<i32>,
    isrc: Option<String>,
    track_mbid: Option<String>,
    album_mbid: Option<String>,
    artist_mbid: Option<String>,
    albumartist_mbid: Option<String>,
    release_group_mbid: Option<String>,
    work_mbid: Option<String>,
    bpm: Option<u32>,
    key: Option<String>,
    energy: Option<f64>,
    loudness: Option<f64>,
    rg_track_gain: Option<String>,
    rg_track_peak: Option<String>,
    rg_album_gain: Option<String>,
    rg_album_peak: Option<String>,
}

impl DbValues {
    /// El fichero puede venir de otra edición que la que la biblioteca tiene como
    /// álbum de la pista: entonces el sello, el código de barras y el total de
    /// pistas de esa edición no son los suyos.
    fn for_file_album(mut self, file_album: Option<&str>) -> Self {
        let same_release = self
            .album
            .as_deref()
            .zip(file_album)
            .is_some_and(|(ours, file)| same_release_title(ours, file));
        if same_release {
            self.label = self.label.or(self.album_label.take());
        } else {
            self.barcode = None;
            self.track_total = None;
        }
        self
    }
}

fn clean(value: Option<String>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// El MBID de la BD solo vale si es un UUID: `NOT_FOUND`/`MISMATCH` son centinelas.
fn clean_mbid(value: Option<String>) -> Option<String> {
    clean(value).filter(|v| {
        crate::services::uuid_rename_revert::is_canonical_uuid(v)
            && v != "00000000-0000-0000-0000-000000000000"
    })
}

pub(crate) fn container_of(path: &Path) -> Option<Container> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("flac") => Some(Container::Flac),
        Some("m4a") | Some("mp4") => Some(Container::Mp4),
        Some("mp3") => Some(Container::Mp3),
        _ => None,
    }
}

struct TrackFile {
    download_id: i64,
    path: PathBuf,
    external: bool,
    values: DbValues,
}

async fn load_track_file(db: &SqlitePool, track_id: i64) -> Result<Option<TrackFile>, String> {
    let row = sqlx::query(
        "SELECT d.id AS download_id, d.file_path, d.effective_service,
                t.genre, t.record_label, t.release_year, t.isrc, t.musicbrainz_id,
                al.title AS album, al.label AS album_label, al.upc AS barcode,
                al.declared_total_tracks AS track_total,
                al.musicbrainz_id AS album_mbid,
                al.musicbrainz_release_group_id AS release_group_mbid,
                t.musicbrainz_work_id AS work_mbid,
                (SELECT a.musicbrainz_id FROM track_artists ta
                 JOIN artists a ON a.id = ta.artist_id
                 WHERE ta.track_id = t.id
                 ORDER BY (ta.role IN ('main', 'primary')) DESC, a.id LIMIT 1) AS artist_mbid,
                (SELECT a.musicbrainz_id FROM album_artists aa
                 JOIN artists a ON a.id = aa.artist_id
                 WHERE aa.album_id = t.album_id
                 ORDER BY aa.is_primary DESC, a.id LIMIT 1) AS albumartist_mbid,
                t.bpm, t.musical_key, t.energy, t.loudness,
                t.replaygain_track_gain, t.replaygain_track_peak,
                t.replaygain_album_gain, t.replaygain_album_peak
         FROM downloads d
         JOIN tracks t ON t.id = d.track_id
         LEFT JOIN albums al ON al.id = t.album_id
         WHERE d.track_id = ? AND d.file_path IS NOT NULL AND TRIM(d.file_path) != ''
         ORDER BY d.id DESC LIMIT 1",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read track #{track_id} for tag write: {e}"))?;
    let Some(row) = row else { return Ok(None) };

    let get_s =
        |col: &str| -> Option<String> { row.try_get::<Option<String>, _>(col).ok().flatten() };
    let get_f = |col: &str| -> Option<f64> { row.try_get::<Option<f64>, _>(col).ok().flatten() };
    let service = get_s("effective_service");
    let values = DbValues {
        // Un valor que no es un género («Varios», «Sexy») no se copia al fichero.
        genre: clean(get_s("genre"))
            .filter(|raw| !syncify_metadata_domain::fuse_genres(&[raw]).is_empty()),
        label: clean(get_s("record_label")),
        album: clean(get_s("album")),
        album_label: clean(get_s("album_label")),
        barcode: clean(get_s("barcode")),
        track_total: row
            .try_get::<Option<i64>, _>("track_total")
            .ok()
            .flatten()
            .and_then(|total| u32::try_from(total).ok())
            .filter(|total| *total > 0),
        year: row
            .try_get::<Option<i32>, _>("release_year")
            .ok()
            .flatten()
            .filter(|y| *y > 0),
        isrc: clean(get_s("isrc")),
        track_mbid: clean_mbid(get_s("musicbrainz_id")),
        album_mbid: clean_mbid(get_s("album_mbid")),
        artist_mbid: clean_mbid(get_s("artist_mbid")),
        albumartist_mbid: clean_mbid(get_s("albumartist_mbid")),
        release_group_mbid: clean_mbid(get_s("release_group_mbid")),
        work_mbid: clean_mbid(get_s("work_mbid")),
        bpm: get_f("bpm").filter(|b| *b > 0.0).map(|b| b.round() as u32),
        key: clean(get_s("musical_key")),
        energy: get_f("energy"),
        loudness: get_f("loudness"),
        rg_track_gain: clean(get_s("replaygain_track_gain")),
        rg_track_peak: clean(get_s("replaygain_track_peak")),
        rg_album_gain: clean(get_s("replaygain_album_gain")),
        rg_album_peak: clean(get_s("replaygain_album_peak")),
    };
    Ok(Some(TrackFile {
        download_id: row.get("download_id"),
        path: PathBuf::from(row.get::<String, _>("file_path")),
        external: service
            .as_deref()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("local")),
        values,
    }))
}

/// ReplayGain real (ffmpeg EBU R128) cuando la BD no lo tiene. Sin medición no se
/// inventa nada: el campo queda vacío.
async fn ensure_replaygain(db: &SqlitePool, track_id: i64, path: &Path, values: &mut DbValues) {
    if values.rg_track_gain.is_some() {
        return;
    }
    let analysis =
        match crate::services::enrichment::AudioAnalyzer::calculate_replaygain(path).await {
            Ok(a) => a,
            Err(error) => {
                debug!(track_id, %error, "ReplayGain analysis unavailable; leaving it empty");
                return;
            }
        };
    let (Some(gain), Some(peak)) = (clean(analysis.track_gain), clean(analysis.track_peak)) else {
        return;
    };
    let persisted = sqlx::query(
        "UPDATE tracks SET replaygain_track_gain = ?, replaygain_track_peak = ?,
                loudness = COALESCE(loudness, ?) WHERE id = ?",
    )
    .bind(&gain)
    .bind(&peak)
    .bind(analysis.loudness_lufs)
    .bind(track_id)
    .execute(db)
    .await;
    if let Err(error) = persisted {
        warn!(track_id, %error, "Could not persist the measured ReplayGain");
        return;
    }
    values.rg_track_gain = Some(gain);
    values.rg_track_peak = Some(peak);
    values.loudness = values.loudness.or(analysis.loudness_lufs);
}

fn has_any(keys: &HashSet<String>, names: &[&str]) -> bool {
    names.iter().any(|n| keys.contains(*n))
}

/// Claves Vorbis con valor no vacío que el fichero ya tiene.
fn flac_keys(tag: &metaflac::Tag) -> HashSet<String> {
    let mut keys = HashSet::new();
    if let Some(vorbis) = tag.vorbis_comments() {
        for (key, values) in &vorbis.comments {
            if values.iter().any(|v| !v.trim().is_empty()) {
                keys.insert(key.to_ascii_uppercase());
            }
        }
    }
    keys
}

/// Parche FLAC con solo lo que el fichero no tiene. Devuelve también los nombres lógicos.
fn flac_patch(values: &DbValues, existing: &HashSet<String>) -> (FlacMetadata, Vec<&'static str>) {
    let mut meta = FlacMetadata::default();
    let mut fields = Vec::new();
    if let Some(v) = &values.genre {
        if !has_any(existing, &["GENRE"]) {
            meta.genre = Some(v.clone());
            fields.push("genre");
        }
    }
    if let Some(v) = &values.label {
        if !has_any(existing, &["LABEL", "RECORDLABEL", "ORGANIZATION"]) {
            meta.label = Some(v.clone());
            fields.push("label");
        }
    }
    if let Some(v) = &values.barcode {
        if !has_any(existing, &["BARCODE", "UPC"]) {
            meta.barcode = Some(v.clone());
            fields.push("barcode");
        }
    }
    if let Some(v) = values.track_total {
        if !has_any(existing, &["TRACKTOTAL", "TOTALTRACKS"]) {
            meta.track_total = v;
            fields.push("track_total");
        }
    }
    if let Some(v) = values.year {
        if !has_any(existing, &["YEAR", "DATE", "RELEASEDATE"]) {
            meta.release_year = Some(v.to_string());
            fields.push("year");
        }
    }
    if let Some(v) = &values.isrc {
        if !has_any(existing, &["ISRC"]) {
            meta.isrc = Some(v.clone());
            fields.push("isrc");
        }
    }
    if let Some(v) = &values.track_mbid {
        if !has_any(
            existing,
            &["MUSICBRAINZ_TRACKID", "MUSICBRAINZ_RECORDINGID"],
        ) {
            meta.musicbrainz_track_id = Some(v.clone());
            fields.push("musicbrainz_track_id");
        }
    }
    if let Some(v) = &values.album_mbid {
        if !has_any(existing, &["MUSICBRAINZ_ALBUMID"]) {
            meta.musicbrainz_album_id = Some(v.clone());
            fields.push("musicbrainz_album_id");
        }
    }
    if let Some(v) = &values.artist_mbid {
        if !has_any(existing, &["MUSICBRAINZ_ARTISTID"]) {
            meta.musicbrainz_artist_id = Some(v.clone());
            fields.push("musicbrainz_artist_id");
        }
    }
    if let Some(v) = &values.albumartist_mbid {
        if !has_any(existing, &["MUSICBRAINZ_ALBUMARTISTID"]) {
            meta.musicbrainz_albumartist_id = Some(v.clone());
            fields.push("musicbrainz_albumartist_id");
        }
    }
    if let Some(v) = &values.release_group_mbid {
        if !has_any(existing, &["MUSICBRAINZ_RELEASEGROUPID"]) {
            meta.musicbrainz_release_group_id = Some(v.clone());
            fields.push("musicbrainz_release_group_id");
        }
    }
    if let Some(v) = &values.work_mbid {
        if !has_any(existing, &["MUSICBRAINZ_WORKID"]) {
            meta.musicbrainz_work_id = Some(v.clone());
            fields.push("musicbrainz_work_id");
        }
    }
    if let Some(v) = values.bpm {
        if !has_any(existing, &["BPM", "TEMPO", "TBPM"]) {
            meta.bpm = Some(v);
            fields.push("bpm");
        }
    }
    if let Some(v) = &values.key {
        if !has_any(existing, &["INITIALKEY", "KEY"]) {
            meta.initial_key = Some(v.clone());
            fields.push("initial_key");
        }
    }
    if let Some(v) = values.energy {
        if !has_any(existing, &["ENERGY"]) {
            meta.energy = Some(v);
            fields.push("energy");
        }
    }
    if let Some(v) = values.loudness {
        if !has_any(existing, &["LOUDNESS"]) {
            meta.loudness = Some(v);
            fields.push("loudness");
        }
    }
    // `REPLAYGAIN_REFERENCE_LOUDNESS` marca un fichero etiquetado al descargar
    // (`download_replaygain`), referido a otro objetivo que la BD: no se le
    // rellenan huecos de ReplayGain.
    let download_tagged = has_any(existing, &["REPLAYGAIN_REFERENCE_LOUDNESS"]);
    if let Some(v) = values.rg_track_gain.as_ref().filter(|_| !download_tagged) {
        if !has_any(existing, &["REPLAYGAIN_TRACK_GAIN"]) {
            meta.replaygain_track_gain = Some(v.clone());
            fields.push("replaygain_track_gain");
        }
    }
    if let Some(v) = values.rg_track_peak.as_ref().filter(|_| !download_tagged) {
        if !has_any(existing, &["REPLAYGAIN_TRACK_PEAK"]) {
            meta.replaygain_track_peak = Some(v.clone());
            fields.push("replaygain_track_peak");
        }
    }
    if let Some(v) = values.rg_album_gain.as_ref().filter(|_| !download_tagged) {
        if !has_any(existing, &["REPLAYGAIN_ALBUM_GAIN"]) {
            meta.replaygain_album_gain = Some(v.clone());
            fields.push("replaygain_album_gain");
        }
    }
    if let Some(v) = values.rg_album_peak.as_ref().filter(|_| !download_tagged) {
        if !has_any(existing, &["REPLAYGAIN_ALBUM_PEAK"]) {
            meta.replaygain_album_peak = Some(v.clone());
            fields.push("replaygain_album_peak");
        }
    }
    (meta, fields)
}

/// `DATE` de un fichero que solo lleva la fecha en `RELEASEDATE` o `YEAR`, como
/// los que escribía Syncify.
fn fill_missing_date(
    tag: &metaflac::Tag,
    existing: &HashSet<String>,
    meta: &mut FlacMetadata,
    fields: &mut Vec<&'static str>,
) {
    if has_any(existing, &["DATE"]) {
        return;
    }
    if let Some(date) = first_vorbis_value(tag, "RELEASEDATE") {
        meta.release_date = Some(date);
        fields.push("date");
    } else if let Some(year) = first_vorbis_value(tag, "YEAR") {
        meta.release_year = Some(year);
        fields.push("date");
    }
}

fn first_vorbis_value(tag: &metaflac::Tag, key: &str) -> Option<String> {
    let values = tag.vorbis_comments()?.get(key)?;
    clean(values.first().cloned())
}

/// Defectos que el propio escritor dejaba en las descargas: espacios y retornos de
/// carro sobrantes, editoriales como intérpretes y géneros en el idioma de la
/// cuenta. Un género que no lo es («Varios») solo se quita si la biblioteca tiene
/// con qué sustituirlo (`has_genre`). Devuelve los campos corregidos.
fn tidy_flac_comments(tag: &mut metaflac::Tag, has_genre: bool) -> Vec<&'static str> {
    if tag.vorbis_comments().is_none() {
        return Vec::new();
    }
    let comments = &mut tag.vorbis_comments_mut().comments;
    let mut fields = Vec::new();
    for (key, field) in [
        ("ALBUM", "album"),
        ("ALBUMARTIST", "album_artist"),
        ("COMPOSER", "composer"),
        ("LABEL", "label"),
        ("RECORDLABEL", "label"),
        ("ORGANIZATION", "label"),
        ("PERFORMER", "performer"),
        ("GENRE", "genre"),
    ] {
        let Some(values) = comments.get(key) else {
            continue;
        };
        let mut tidied: Vec<String> = values.iter().map(|v| clean_tag_text(v)).collect();
        if key == "PERFORMER" {
            tidied.retain(|v| !v.to_lowercase().ends_with("publisher)"));
        }
        if key == "GENRE" {
            let raw: Vec<&str> = tidied.iter().map(String::as_str).collect();
            let fused = syncify_metadata_domain::fuse_genres(&raw);
            if !fused.is_empty() || has_genre {
                tidied = fused;
            }
        }
        if tidied == *values {
            continue;
        }
        if tidied.is_empty() {
            comments.remove(key);
        } else {
            comments.insert(key.to_string(), tidied);
        }
        if !fields.contains(&field) {
            fields.push(field);
        }
    }
    fields
}

/// Los `write_*` de preferencias filtran el parche igual que en una descarga.
fn flac_fields_after_policy(meta: &FlacMetadata, fields: Vec<&'static str>) -> Vec<&'static str> {
    fields
        .into_iter()
        .filter(|f| match *f {
            "label" => meta.label.is_some(),
            "musicbrainz_track_id" => meta.musicbrainz_track_id.is_some(),
            "musicbrainz_album_id" => meta.musicbrainz_album_id.is_some(),
            "musicbrainz_artist_id" => meta.musicbrainz_artist_id.is_some(),
            "musicbrainz_albumartist_id" => meta.musicbrainz_albumartist_id.is_some(),
            "musicbrainz_release_group_id" => meta.musicbrainz_release_group_id.is_some(),
            "musicbrainz_work_id" => meta.musicbrainz_work_id.is_some(),
            _ => true,
        })
        .collect()
}

/// Rellena, corrige y completa el FLAC `path`. Solo a lo que descargó Syncify
/// (`own_download`) se le corrigen valores: un fichero importado conserva los suyos.
fn retag_flac(
    path: &Path,
    values: DbValues,
    prefs: &MetadataPreferences,
    own_download: bool,
) -> Result<RetagOutcome, String> {
    let mut tag = metaflac::Tag::read_from_path(path)
        .map_err(|e| format!("Failed to read FLAC tags from {path:?}: {e}"))?;
    let tidied = if own_download {
        tidy_flac_comments(&mut tag, values.genre.is_some())
    } else {
        Vec::new()
    };
    let existing = flac_keys(&tag);
    let values = values.for_file_album(first_vorbis_value(&tag, "ALBUM").as_deref());
    let (mut meta, mut fields) = flac_patch(&values, &existing);
    fill_missing_date(&tag, &existing, &mut meta, &mut fields);
    apply_tag_policy(&mut meta, prefs);
    let mut fields = flac_fields_after_policy(&meta, fields);

    if !fields.is_empty() || !tidied.is_empty() {
        // Enriquecer nunca borra etiquetas ajenas, diga lo que diga el ajuste.
        let options = TagWriteOptions {
            preserve_custom_tags: true,
        };
        replace_atomically(path, |tmp| {
            if !tidied.is_empty() {
                tag.write_to_path(tmp)
                    .map_err(|e| format!("Failed to write FLAC tags to {tmp:?}: {e}"))?;
            }
            apply_flac_tags_with_options(tmp, &meta, &options)?;
            let verification = verify_flac_tags(tmp, &meta)?;
            if !verification.tags_match {
                return Err(format!(
                    "FLAC re-read verification failed: {:?}",
                    verification.mismatches
                ));
            }
            Ok(())
        })?;
        fields.extend(
            tidied
                .into_iter()
                .filter(|f| !fields.contains(f))
                .collect::<Vec<_>>(),
        );
    }

    let container = crate::services::flac_container::complete_blocking(path);
    if container.md5 {
        fields.push("streaminfo_md5");
    }
    if container.seektable {
        fields.push("seektable");
    }
    Ok(if fields.is_empty() {
        RetagOutcome::AlreadyUpToDate
    } else {
        RetagOutcome::Written { fields }
    })
}

fn mp4_has(tag: &mp4ameta::Tag, name: &str) -> bool {
    let ident = mp4ameta::FreeformIdent::new_borrowed("com.apple.iTunes", name);
    let found = tag.strings_of(&ident).any(|s| !s.trim().is_empty());
    found
}

/// Parche M4A. `Mp4Metadata` no tiene energía ni loudness: solo lo que el contenedor
/// puede llevar de verdad.
fn mp4_patch(
    values: &DbValues,
    path: &Path,
    prefs: &MetadataPreferences,
) -> Result<(Mp4Metadata, Vec<&'static str>), String> {
    let tag = mp4ameta::Tag::read_from_path(path)
        .map_err(|e| format!("Failed to read MP4 tags from {path:?}: {e}"))?;
    let values = &values.clone().for_file_album(tag.album());
    let mut meta = Mp4Metadata {
        multi_value_separator: Some(prefs.multi_value_separator.clone()),
        ..Default::default()
    };
    let mut fields = Vec::new();
    if let Some(v) = &values.genre {
        if tag.genre().is_none_or(|g| g.trim().is_empty()) {
            meta.genre = Some(v.clone());
            fields.push("genre");
        }
    }
    if let Some(v) = &values.label {
        if prefs.write_label && !mp4_has(&tag, "LABEL") && !mp4_has(&tag, "RECORDLABEL") {
            meta.label = Some(v.clone());
            fields.push("label");
        }
    }
    if let Some(v) = &values.barcode {
        if !mp4_has(&tag, "BARCODE") && !mp4_has(&tag, "UPC") {
            meta.barcode = Some(v.clone());
            fields.push("barcode");
        }
    }
    if let Some(v) = values.track_total {
        if tag.total_tracks().is_none_or(|total| total == 0) {
            meta.track_total = v;
            fields.push("track_total");
        }
    }
    if let Some(v) = values.year {
        // ©day es un único campo y puede llevar la fecha completa: solo si está vacío.
        if tag.year().is_none_or(|y| y.trim().is_empty()) {
            meta.release_year = Some(v.to_string());
            fields.push("year");
        }
    }
    if let Some(v) = &values.isrc {
        if !mp4_has(&tag, "ISRC") {
            meta.isrc = Some(v.clone());
            fields.push("isrc");
        }
    }
    if prefs.write_musicbrainz_ids {
        if let Some(v) = &values.track_mbid {
            if !mp4_has(&tag, "MusicBrainz Track Id") {
                meta.musicbrainz_track_id = Some(v.clone());
                fields.push("musicbrainz_track_id");
            }
        }
        if let Some(v) = &values.album_mbid {
            if !mp4_has(&tag, "MusicBrainz Album Id") {
                meta.musicbrainz_album_id = Some(v.clone());
                fields.push("musicbrainz_album_id");
            }
        }
        if let Some(v) = &values.artist_mbid {
            if !mp4_has(&tag, "MusicBrainz Artist Id") && !mp4_has(&tag, "MUSICBRAINZ_ARTISTID") {
                meta.musicbrainz_artist_id = Some(v.clone());
                fields.push("musicbrainz_artist_id");
            }
        }
        if let Some(v) = &values.albumartist_mbid {
            if !mp4_has(&tag, "MusicBrainz Album Artist Id") {
                meta.musicbrainz_albumartist_id = Some(v.clone());
                fields.push("musicbrainz_albumartist_id");
            }
        }
        if let Some(v) = &values.release_group_mbid {
            if !mp4_has(&tag, "MusicBrainz Release Group Id") {
                meta.musicbrainz_release_group_id = Some(v.clone());
                fields.push("musicbrainz_release_group_id");
            }
        }
        if let Some(v) = &values.work_mbid {
            if !mp4_has(&tag, "MusicBrainz Work Id") {
                meta.musicbrainz_work_id = Some(v.clone());
                fields.push("musicbrainz_work_id");
            }
        }
    }
    if let Some(v) = values.bpm {
        if tag.bpm().is_none() {
            meta.bpm = Some(v);
            fields.push("bpm");
        }
    }
    if let Some(v) = &values.key {
        if !mp4_has(&tag, "INITIALKEY") && !mp4_has(&tag, "KEY") {
            meta.initial_key = Some(v.clone());
            fields.push("initial_key");
        }
    }
    let download_tagged = mp4_has(&tag, "replaygain_reference_loudness");
    if let Some(v) = values.rg_track_gain.as_ref().filter(|_| !download_tagged) {
        if !mp4_has(&tag, "replaygain_track_gain") {
            meta.replaygain_track_gain = Some(v.clone());
            fields.push("replaygain_track_gain");
        }
    }
    if let Some(v) = values.rg_track_peak.as_ref().filter(|_| !download_tagged) {
        if !mp4_has(&tag, "replaygain_track_peak") {
            meta.replaygain_track_peak = Some(v.clone());
            fields.push("replaygain_track_peak");
        }
    }
    if let Some(v) = values.rg_album_gain.as_ref().filter(|_| !download_tagged) {
        if !mp4_has(&tag, "replaygain_album_gain") {
            meta.replaygain_album_gain = Some(v.clone());
            fields.push("replaygain_album_gain");
        }
    }
    if let Some(v) = values.rg_album_peak.as_ref().filter(|_| !download_tagged) {
        if !mp4_has(&tag, "replaygain_album_peak") {
            meta.replaygain_album_peak = Some(v.clone());
            fields.push("replaygain_album_peak");
        }
    }
    Ok((meta, fields))
}

/// Parche MP3 con solo lo que el fichero no tiene.
fn mp3_patch(
    values: &DbValues,
    path: &Path,
    prefs: &MetadataPreferences,
) -> Result<(Mp3Tags, Vec<&'static str>), String> {
    let existing = read_mp3_tags(path).map_err(|e| e.to_string())?;
    let values = &values.clone().for_file_album(existing.album.as_deref());
    let mut tags = Mp3Tags::default();
    let mut fields = Vec::new();
    let mbids = prefs.write_musicbrainz_ids;
    let mut fill = |name: &'static str,
                    value: &Option<String>,
                    present: &Option<String>,
                    target: &mut Option<String>,
                    allowed: bool| {
        if allowed && present.as_deref().is_none_or(|v| v.trim().is_empty()) && value.is_some() {
            target.clone_from(value);
            fields.push(name);
        }
    };
    let genre = values.genre.as_deref().map(|raw| {
        crate::services::tag_writer::join_multi_value_genre(raw, &prefs.multi_value_separator)
    });
    fill("genre", &genre, &existing.genre, &mut tags.genre, true);
    let label = values.label.as_deref().map(|raw| {
        crate::services::tag_writer::join_multi_value_label(raw, &prefs.multi_value_separator)
    });
    fill(
        "label",
        &label,
        &existing.label,
        &mut tags.label,
        prefs.write_label,
    );
    fill("isrc", &values.isrc, &existing.isrc, &mut tags.isrc, true);
    fill(
        "musicbrainz_track_id",
        &values.track_mbid,
        &existing.musicbrainz_recording_id,
        &mut tags.musicbrainz_recording_id,
        mbids,
    );
    fill(
        "musicbrainz_album_id",
        &values.album_mbid,
        &existing.musicbrainz_album_id,
        &mut tags.musicbrainz_album_id,
        mbids,
    );
    fill(
        "musicbrainz_artist_id",
        &values.artist_mbid,
        &existing.musicbrainz_artist_id,
        &mut tags.musicbrainz_artist_id,
        mbids,
    );
    fill(
        "musicbrainz_albumartist_id",
        &values.albumartist_mbid,
        &existing.musicbrainz_album_artist_id,
        &mut tags.musicbrainz_album_artist_id,
        mbids,
    );
    fill(
        "musicbrainz_release_group_id",
        &values.release_group_mbid,
        &existing.musicbrainz_release_group_id,
        &mut tags.musicbrainz_release_group_id,
        mbids,
    );
    fill(
        "musicbrainz_work_id",
        &values.work_mbid,
        &existing.musicbrainz_work_id,
        &mut tags.musicbrainz_work_id,
        mbids,
    );
    // `TRCK` lleva número y total juntos: sin número no hay dónde poner el total.
    if existing.track_total.is_none() {
        if let (Some(number), Some(total)) = (existing.track_number, values.track_total) {
            tags.track_number = Some(number);
            tags.track_total = Some(total);
            fields.push("track_total");
        }
    }
    if existing.year.is_none() {
        if let Some(year) = values.year.filter(|y| (1000..=9999).contains(y)) {
            tags.year = Some(year);
            fields.push("year");
        }
    }
    Ok((tags, fields))
}

#[derive(Debug, Clone, Copy)]
struct Mp3AudioHashOptions {
    /// Exige al menos un byte tras la cabecera ID3v2 de 10 bytes (`len > 10` frente a `len >= 10`).
    require_bytes_after_id3v2_header: bool,
    /// Descarta los bytes `0x00` de relleno entre la cabecera ID3v2 y el primer frame.
    skip_leading_zero_padding: bool,
    /// Rechaza un payload vacío en vez de devolver el SHA-256 de `&[]`.
    reject_empty_payload: bool,
    /// Mensaje de error cuando el tamaño declarado de ID3v2 supera el tamaño del buffer.
    truncated_id3v2_error: &'static str,
}

fn mp3_audio_hash_with_options(
    bytes: &[u8],
    options: Mp3AudioHashOptions,
) -> Result<String, String> {
    let mut audio = bytes;
    let has_id3v2_header = if options.require_bytes_after_id3v2_header {
        audio.len() > 10
    } else {
        audio.len() >= 10
    };
    if has_id3v2_header && audio.starts_with(b"ID3") {
        let size = audio[6..10]
            .iter()
            .fold(0usize, |acc, b| (acc << 7) | usize::from(b & 0x7F));
        let footer = if audio[5] & 0x10 != 0 { 10 } else { 0 };
        audio = audio
            .get(10 + size + footer..)
            .ok_or_else(|| options.truncated_id3v2_error.to_string())?;
    }
    if options.skip_leading_zero_padding {
        while let Some((&0, rest)) = audio.split_first() {
            audio = rest;
        }
    }
    if audio.len() >= 128 && audio[audio.len() - 128..].starts_with(b"TAG") {
        audio = &audio[..audio.len() - 128];
    }
    if options.reject_empty_payload && audio.is_empty() {
        return Err("MP3 file has no audio payload".to_string());
    }
    Ok(compute_bytes_sha256(audio))
}

/// Hash del audio de un MP3: el fichero sin ID3v2 al principio ni ID3v1 al final.
pub(crate) fn mp3_audio_hash(bytes: &[u8]) -> Result<String, String> {
    mp3_audio_hash_with_options(
        bytes,
        Mp3AudioHashOptions {
            require_bytes_after_id3v2_header: false,
            skip_leading_zero_padding: false,
            reject_empty_payload: false,
            truncated_id3v2_error: "truncated ID3v2 tag",
        },
    )
}

/// Hash de los frames MPEG para ReplayGain: omite el relleno `0x00` tras ID3v2 y
/// exige que quede payload de audio no vacío.
pub(crate) fn mp3_audio_hash_non_empty(bytes: &[u8]) -> Result<String, String> {
    mp3_audio_hash_with_options(
        bytes,
        Mp3AudioHashOptions {
            require_bytes_after_id3v2_header: true,
            skip_leading_zero_padding: true,
            reject_empty_payload: true,
            truncated_id3v2_error: "MP3 file has no audio payload",
        },
    )
}

/// Tamaño y hash SHA-256 de un fichero tras reescribir sus etiquetas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileFingerprint {
    pub size_bytes: i64,
    pub sha256: String,
}

/// Escribe `apply` sobre una copia del fichero y la intercambia por el original solo si
/// el audio salió idéntico. El original nunca queda a medias.
fn replace_atomically(
    path: &Path,
    apply: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<FileFingerprint, String> {
    replace_atomically_checking(path, extract_audio_content_hash_from_bytes, apply)
}

/// Igual que [`replace_atomically`], con el hash de audio que entienda el
/// contenedor. Devuelve el tamaño y SHA-256 completos del fichero resultante
/// calculados en memoria antes del renombrado para evitar una tercera lectura.
pub(crate) fn replace_atomically_checking(
    path: &Path,
    audio_hash: impl Fn(&[u8]) -> Result<String, String>,
    apply: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<FileFingerprint, String> {
    let before = std::fs::read(path).map_err(|e| format!("Failed to read {path:?}: {e}"))?;
    let audio_before = audio_hash(&before)?;
    drop(before);

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{path:?} has no file name"))?;
    let tmp = path.with_file_name(format!(".{file_name}.syncify-retag"));
    let outcome = (|| {
        std::fs::copy(path, &tmp)
            .map_err(|e| format!("Failed to stage a copy of {path:?}: {e}"))?;
        apply(&tmp)?;
        let after = std::fs::read(&tmp).map_err(|e| format!("Failed to re-read {tmp:?}: {e}"))?;
        if audio_hash(&after)? != audio_before {
            return Err("the audio payload changed while tagging; discarded".to_string());
        }
        let fingerprint = FileFingerprint {
            size_bytes: after.len() as i64,
            sha256: compute_bytes_sha256(&after),
        };
        drop(after);
        // En disco antes de sustituir al original: un corte no deja un fichero vacío.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&tmp)
            .and_then(|file| file.sync_all())
            .map_err(|e| format!("Failed to flush {tmp:?}: {e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("Failed to replace {path:?}: {e}"))?;
        Ok(fingerprint)
    })();
    if outcome.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    outcome
}

/// Persiste en el ledger el tamaño y hash ya calculados del fichero reescrito.
pub(crate) async fn persist_file_fingerprint(
    db: &SqlitePool,
    download_id: i64,
    fingerprint: &FileFingerprint,
) {
    let result = sqlx::query(
        "UPDATE downloads SET file_size_bytes = ?,
             file_hash = CASE WHEN file_hash IS NULL OR file_hash = '' THEN file_hash ELSE ? END
         WHERE id = ?",
    )
    .bind(fingerprint.size_bytes)
    .bind(&fingerprint.sha256)
    .bind(download_id)
    .execute(db)
    .await;
    if let Err(error) = result {
        warn!(download_id, %error, "Could not refresh the ledger after retagging");
    }
}

fn compute_file_fingerprint_streaming(path: &Path) -> std::io::Result<FileFingerprint> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        total += read as u64;
    }
    Ok(FileFingerprint {
        size_bytes: total as i64,
        sha256: format!("{:x}", hasher.finalize()),
    })
}

/// Tras escribir, el ledger describe el fichero nuevo (tamaño y hash).
/// Calcula el SHA-256 en streaming dentro de `spawn_blocking` para no bloquear
/// hilos del ejecutor Tokio ni cargar el fichero entero en memoria.
pub(crate) async fn refresh_file_fingerprint(db: &SqlitePool, download_id: i64, path: &Path) {
    let path = path.to_path_buf();
    let Ok(Ok(fingerprint)) =
        tokio::task::spawn_blocking(move || compute_file_fingerprint_streaming(&path)).await
    else {
        return;
    };
    persist_file_fingerprint(db, download_id, &fingerprint).await;
}

/// Reescribe en el fichero de `track_id` lo que la BD sabe y el fichero no.
pub async fn retag_file_from_db(db: &SqlitePool, track_id: i64) -> Result<RetagOutcome, String> {
    let prefs = load_tag_policy(db).await;
    if !prefs.write_enriched_tags_to_downloads && !prefs.write_enriched_tags_to_external {
        return Ok(RetagOutcome::Skipped("disabled"));
    }
    let Some(mut file) = load_track_file(db, track_id).await? else {
        return Ok(RetagOutcome::Skipped("no_download"));
    };
    let allowed = if file.external {
        prefs.write_enriched_tags_to_external
    } else {
        prefs.write_enriched_tags_to_downloads
    };
    if !allowed {
        return Ok(RetagOutcome::Skipped(if file.external {
            "external_disabled"
        } else {
            "disabled"
        }));
    }
    // El mismo guard que letras y portadas: un solo escritor por fichero.
    let _guard = crate::commands::lyrics::acquire_lyrics_file_guard(
        Some(track_id),
        Some(&file.path),
        "retag_file_from_db",
    )
    .await?;
    let Some(container) = container_of(&file.path) else {
        return Ok(RetagOutcome::Skipped("unsupported_format"));
    };
    if !file.path.is_file() {
        return Ok(RetagOutcome::Skipped("file_missing"));
    }

    if container != Container::Mp3 {
        ensure_replaygain(db, track_id, &file.path, &mut file.values).await;
    }

    let path = file.path.clone();
    let values = file.values.clone();
    let own_download = !file.external;
    let write_prefs = prefs.clone();
    let outcome = tokio::task::spawn_blocking(move || -> Result<RetagOutcome, String> {
        match container {
            Container::Flac => retag_flac(&path, values, &write_prefs, own_download),
            Container::Mp4 => {
                let (meta, fields) = mp4_patch(&values, &path, &write_prefs)?;
                if fields.is_empty() {
                    return Ok(RetagOutcome::AlreadyUpToDate);
                }
                replace_atomically(&path, |tmp| {
                    apply_and_verify_mp4_tags(tmp, &meta).map(|_| ())
                })?;
                Ok(RetagOutcome::Written { fields })
            }
            Container::Mp3 => {
                let (tags, fields) = mp3_patch(&values, &path, &write_prefs)?;
                if fields.is_empty() {
                    return Ok(RetagOutcome::AlreadyUpToDate);
                }
                replace_atomically_checking(&path, mp3_audio_hash, |tmp| {
                    patch_and_verify_mp3_tags(tmp, &tags)
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                })?;
                Ok(RetagOutcome::Written { fields })
            }
        }
    })
    .await
    .map_err(|e| format!("Tag write task failed: {e}"))??;

    if matches!(outcome, RetagOutcome::Written { .. }) {
        refresh_file_fingerprint(db, file.download_id, &file.path).await;
    }
    Ok(outcome)
}

/// `metadata_completeness` medida con la fórmula ponderada del dominio, en vez del 100
/// binario que escribían los pipelines. Los ficheros importados (`local`) conservan la
/// puntuación que calculó su escaneo.
pub async fn refresh_download_completeness(db: &SqlitePool, track_id: i64) -> Result<(), String> {
    let row = sqlx::query(
        "SELECT t.title, t.isrc, t.musicbrainz_id, t.release_year, t.genre,
                al.title AS album, al.cover_art_url,
                (SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id
                 WHERE ta.track_id = t.id ORDER BY (ta.role IN ('main','primary')) DESC, a.id
                 LIMIT 1) AS artist
         FROM tracks t LEFT JOIN albums al ON al.id = t.album_id WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read track #{track_id} for completeness: {e}"))?;
    let Some(row) = row else { return Ok(()) };
    let get = |col: &str| row.try_get::<Option<String>, _>(col).ok().flatten();

    let weights = sqlx::query_as::<_, (i64, i64, i64, i64, i64, i64)>(
        "SELECT weight_album, weight_isrc, weight_mb_id, weight_cover, weight_year, weight_genre
         FROM metadata_preferences WHERE id = 1",
    )
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .map(
        |(weight_album, weight_isrc, weight_mb_id, weight_cover, weight_year, weight_genre)| {
            ScoringWeights {
                weight_album,
                weight_isrc,
                weight_mb_id,
                weight_cover,
                weight_year,
                weight_genre,
            }
        },
    )
    .unwrap_or_default();

    let input = TrackMetadataScoreInput {
        title: get("title"),
        artist: get("artist"),
        album: get("album"),
        isrc: get("isrc"),
        musicbrainz_id: get("musicbrainz_id"),
        cover_art_url: get("cover_art_url"),
        release_year: row.try_get::<Option<i32>, _>("release_year").ok().flatten(),
        genre: get("genre"),
        file_path: None,
        is_local: false,
    };
    let score = calculate_metadata_score(&weights, &input).min(100) as i64;
    sqlx::query(
        "UPDATE downloads SET metadata_completeness = ?
         WHERE track_id = ? AND LOWER(COALESCE(effective_service, '')) != 'local'",
    )
    .bind(score)
    .bind(track_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to update completeness: {e}"))?;
    Ok(())
}

/// Rellena `file_hash` donde falta. La reconciliación de la biblioteca reconoce por
/// él un fichero que el usuario movió o renombró.
async fn fill_missing_file_hash(db: &SqlitePool, track_id: i64) -> Result<(), String> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT id, file_path FROM downloads
         WHERE track_id = ? AND COALESCE(file_hash, '') = '' AND COALESCE(file_path, '') != ''",
    )
    .bind(track_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read the downloads of track #{track_id}: {e}"))?;
    for (download_id, path) in rows {
        let path = PathBuf::from(path);
        if !path.is_file() {
            continue;
        }
        let fingerprint =
            tokio::task::spawn_blocking(move || compute_file_fingerprint_streaming(&path))
                .await
                .map_err(|e| format!("Hash task failed: {e}"))?
                .map_err(|e| format!("Failed to hash download #{download_id}: {e}"))?;
        sqlx::query("UPDATE downloads SET file_hash = ?, file_size_bytes = ? WHERE id = ?")
            .bind(&fingerprint.sha256)
            .bind(fingerprint.size_bytes)
            .bind(download_id)
            .execute(db)
            .await
            .map_err(|e| format!("Failed to store the hash of download #{download_id}: {e}"))?;
    }
    Ok(())
}

/// Pone al día la fila de `downloads` de una pista: completitud y hash. Se llama
/// al terminar cada descarga, sea cual sea el servicio, y tras enriquecer.
pub async fn refresh_download_record(db: &SqlitePool, track_id: i64) {
    if let Err(error) = refresh_download_completeness(db, track_id).await {
        warn!(track_id, %error, "Could not refresh metadata_completeness");
    }
    if let Err(error) = fill_missing_file_hash(db, track_id).await {
        warn!(track_id, %error, "Could not fill file_hash");
    }
}

/// Gancho de los flujos de enriquecimiento: nunca falla el enriquecimiento por una
/// etiqueta que no se pudo escribir; el fallo queda en el log y el fichero intacto.
pub async fn sync_after_enrichment(db: &SqlitePool, track_id: i64) {
    match retag_file_from_db(db, track_id).await {
        Ok(RetagOutcome::Written { fields }) => {
            info!(track_id, ?fields, "Enriched tags written to the file");
        }
        Ok(other) => debug!(track_id, ?other, "No enriched tags written"),
        Err(error) => warn!(track_id, %error, "Could not write enriched tags to the file"),
    }
    refresh_download_record(db, track_id).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentinels_and_blanks_are_not_values() {
        assert_eq!(clean_mbid(Some("NOT_FOUND".into())), None);
        assert_eq!(clean_mbid(Some("MISMATCH".into())), None);
        assert_eq!(clean_mbid(Some("  ".into())), None);
        assert_eq!(
            clean_mbid(Some("00000000-0000-0000-0000-000000000000".into())),
            None
        );
        assert_eq!(
            clean_mbid(Some(" 5441c29d-3602-4898-b1a1-b77fa23b8e50 ".into())).as_deref(),
            Some("5441c29d-3602-4898-b1a1-b77fa23b8e50")
        );
    }

    #[test]
    fn existing_values_are_never_overwritten() {
        let values = DbValues {
            genre: Some("Rock".into()),
            label: Some("RCA".into()),
            ..Default::default()
        };
        let existing: HashSet<String> = ["GENRE".to_string()].into();
        let (meta, fields) = flac_patch(&values, &existing);
        assert_eq!(fields, vec!["label"]);
        assert_eq!(meta.genre, None);
        assert_eq!(meta.label.as_deref(), Some("RCA"));
    }

    /// El separador elegido también vale para el sello del MP3 (`TPUB`).
    #[test]
    fn mp3_labels_use_the_chosen_separator() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("t.mp3");
        std::fs::write(&path, [0xFFu8, 0xFB, 0x90, 0x00]).unwrap();
        let values = DbValues {
            label: Some("Label A; Label B".into()),
            ..Default::default()
        };
        let prefs = MetadataPreferences {
            multi_value_separator: "|".to_string(),
            ..Default::default()
        };
        let (tags, _) = mp3_patch(&values, &path, &prefs).unwrap();
        assert_eq!(tags.label.as_deref(), Some("Label A|Label B"));
    }

    /// #777: el MP3 solo recibe lo que le falta y el audio no cambia.
    #[test]
    fn mp3_gaps_are_filled_without_touching_the_audio() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("t.mp3");
        let audio = [0xFFu8, 0xFB, 0x90, 0x00, 1, 2, 3, 4];
        std::fs::write(&path, audio).unwrap();
        let first = Mp3Tags {
            genre: Some("Jazz".into()),
            ..Default::default()
        };
        patch_and_verify_mp3_tags(&path, &first).unwrap();

        let values = DbValues {
            genre: Some("Rock".into()),
            label: Some("RCA".into()),
            track_mbid: Some("5441c29d-3602-4898-b1a1-b77fa23b8e50".into()),
            ..Default::default()
        };
        let (tags, fields) = mp3_patch(&values, &path, &Default::default()).unwrap();
        assert_eq!(fields, vec!["label", "musicbrainz_track_id"]);
        replace_atomically_checking(&path, mp3_audio_hash, |tmp| {
            patch_and_verify_mp3_tags(tmp, &tags)
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
        .unwrap();

        let written = read_mp3_tags(&path).unwrap();
        assert_eq!(written.genre.as_deref(), Some("Jazz"));
        assert_eq!(written.label.as_deref(), Some("RCA"));
        assert_eq!(
            mp3_audio_hash(&std::fs::read(&path).unwrap()).unwrap(),
            mp3_audio_hash(&audio).unwrap()
        );
    }

    #[test]
    fn containers_follow_the_extension() {
        assert_eq!(container_of(Path::new("a/b.FLAC")), Some(Container::Flac));
        assert_eq!(container_of(Path::new("a/b.m4a")), Some(Container::Mp4));
        assert_eq!(container_of(Path::new("a/b.mp3")), Some(Container::Mp3));
        assert_eq!(container_of(Path::new("a/b.ogg")), None);
    }

    #[test]
    fn mp3_audio_hash_exact_10_byte_id3v2_header_differs_by_mode() {
        let empty_tag = b"ID3\x03\x00\x00\x00\x00\x00\x00";
        assert_eq!(
            mp3_audio_hash(empty_tag).unwrap(),
            compute_bytes_sha256(&[])
        );
        assert_eq!(
            mp3_audio_hash_non_empty(empty_tag).unwrap(),
            compute_bytes_sha256(empty_tag)
        );

        let nonzero_size_header = b"ID3\x03\x00\x00\x00\x00\x00\x04";
        assert_eq!(
            mp3_audio_hash(nonzero_size_header),
            Err("truncated ID3v2 tag".to_string())
        );
        assert_eq!(
            mp3_audio_hash_non_empty(nonzero_size_header).unwrap(),
            compute_bytes_sha256(nonzero_size_header)
        );
    }

    #[test]
    fn mp3_audio_hash_leading_zero_padding_differs_by_mode() {
        let audio = [0xFFu8, 0xFB, 0x90, 0x00, 1, 2, 3, 4];
        let mut padded_payload = vec![0u8, 0, 0];
        padded_payload.extend_from_slice(&audio);

        let mut tagged = b"ID3\x03\x00\x00\x00\x00\x00\x04abcd".to_vec();
        tagged.extend_from_slice(&padded_payload);

        assert_eq!(
            mp3_audio_hash(&tagged).unwrap(),
            compute_bytes_sha256(&padded_payload)
        );
        assert_ne!(
            mp3_audio_hash(&tagged).unwrap(),
            compute_bytes_sha256(&audio)
        );
        assert_eq!(
            mp3_audio_hash_non_empty(&tagged).unwrap(),
            compute_bytes_sha256(&audio)
        );
    }

    #[test]
    fn mp3_audio_hash_empty_payload_differs_by_mode() {
        let empty_sha = compute_bytes_sha256(&[]);
        assert_eq!(mp3_audio_hash(&[]).unwrap(), empty_sha);
        assert_eq!(
            mp3_audio_hash_non_empty(&[]),
            Err("MP3 file has no audio payload".to_string())
        );

        let id3v2_only = b"ID3\x03\x00\x00\x00\x00\x00\x04abcd";
        assert_eq!(mp3_audio_hash(id3v2_only).unwrap(), empty_sha);
        assert_eq!(
            mp3_audio_hash_non_empty(id3v2_only),
            Err("MP3 file has no audio payload".to_string())
        );

        let mut padding_and_id3v1 = b"ID3\x03\x00\x00\x00\x00\x00\x04abcd\x00\x00".to_vec();
        padding_and_id3v1.extend_from_slice(b"TAG");
        padding_and_id3v1.extend_from_slice(&[0u8; 125]);
        assert_eq!(
            mp3_audio_hash(&padding_and_id3v1).unwrap(),
            compute_bytes_sha256(&[0u8, 0])
        );
        assert_eq!(
            mp3_audio_hash_non_empty(&padding_and_id3v1),
            Err("MP3 file has no audio payload".to_string())
        );
    }

    #[test]
    fn mp3_audio_hash_truncated_id3v2_differs_by_mode() {
        let truncated_body = b"ID3\x03\x00\x00\x00\x00\x00\x20abcd";
        assert_eq!(
            mp3_audio_hash(truncated_body),
            Err("truncated ID3v2 tag".to_string())
        );
        assert_eq!(
            mp3_audio_hash_non_empty(truncated_body),
            Err("MP3 file has no audio payload".to_string())
        );

        let truncated_footer = b"ID3\x04\x00\x10\x00\x00\x00\x00abcd";
        assert_eq!(
            mp3_audio_hash(truncated_footer),
            Err("truncated ID3v2 tag".to_string())
        );
        assert_eq!(
            mp3_audio_hash_non_empty(truncated_footer),
            Err("MP3 file has no audio payload".to_string())
        );
    }

    #[test]
    fn replace_atomically_checking_returns_post_rewrite_fingerprint() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("fp.mp3");
        let audio = [0xFFu8, 0xFB, 0x90, 0x00, 1, 2, 3, 4];
        std::fs::write(&path, audio).unwrap();

        let tags = Mp3Tags {
            genre: Some("Electronic".into()),
            ..Default::default()
        };
        let fingerprint = replace_atomically_checking(&path, mp3_audio_hash, |tmp| {
            patch_and_verify_mp3_tags(tmp, &tags)
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
        .unwrap();

        let disk_bytes = std::fs::read(&path).unwrap();
        assert_eq!(fingerprint.size_bytes, disk_bytes.len() as i64);
        assert_eq!(fingerprint.sha256, compute_bytes_sha256(&disk_bytes));
    }

    #[tokio::test]
    async fn refresh_file_fingerprint_updates_ledger_via_streaming_hash() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE downloads (
                id INTEGER PRIMARY KEY,
                file_size_bytes INTEGER,
                file_hash TEXT
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO downloads (id, file_size_bytes, file_hash) VALUES (1, 0, 'old'), (2, 0, '')")
            .execute(&pool)
            .await
            .unwrap();

        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("payload.bin");
        let payload = vec![0xABu8; 150_000]; // larger than 64 KiB chunk size
        std::fs::write(&path, &payload).unwrap();
        let expected_hash = compute_bytes_sha256(&payload);

        refresh_file_fingerprint(&pool, 1, &path).await;
        refresh_file_fingerprint(&pool, 2, &path).await;

        let (size1, hash1): (i64, String) =
            sqlx::query_as("SELECT file_size_bytes, file_hash FROM downloads WHERE id = 1")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(size1, payload.len() as i64);
        assert_eq!(hash1, expected_hash);

        let (size2, hash2): (i64, String) =
            sqlx::query_as("SELECT file_size_bytes, file_hash FROM downloads WHERE id = 2")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(size2, payload.len() as i64);
        assert_eq!(hash2, "");
    }
}

//! FLAC Metadata DTO & Tag Writer — source-agnostic VorbisComment tagging
//! with non-destructive METADATA_BLOCK_PICTURE and animated WebP preservation.

use serde::{Deserialize, Serialize};
use std::path::Path;
use tracing::{debug, info};

pub use syncify_core_domain::byte_validators::{
    ImageByteValidator, ImageDimensions, WebpByteValidator,
};
pub use syncify_core_domain::cover_rules::{
    CoverPreservationPolicy, CoverType, CoverUpdateDecision,
};
pub use syncify_core_domain::metadata::{
    clean_title_and_extract_featured, extract_featured_artists,
};

/// Maximum recommended size for embedded FLAC PICTURE metadata block (800 KB / 819,200 bytes).
pub const MAX_EMBEDDED_PICTURE_BYTES: usize = 800 * 1024;

/// Hard ceiling for FLAC PICTURE metadata block (1 MB / 1,048,576 bytes).
pub const HARD_CEILING_PICTURE_BYTES: usize = 1024 * 1024;

/// Opt-in ceiling for an animated WebP CoverFront embedded in FLAC (#623):
/// 8 MB / 8,388,608 bytes. Only applies when the user enabled
/// `dl_embed_animated_cover`; the default static cover keeps the 800 KB contract.
pub const MAX_EMBEDDED_ANIMATED_WEBP_BYTES: usize = 8 * 1024 * 1024;

/// Canonical description used by Syncify when a static cover coexists with an
/// animated `CoverFront` inside the same FLAC (`both_embedded` mode, ADR-0032).
pub const SECONDARY_STATIC_COVER_DESCRIPTION: &str = "Syncify Static Cover";

/// True when a FLAC PICTURE block is a secondary static cover (non-`CoverFront`
/// static image, such as `PictureType::Other` with [`SECONDARY_STATIC_COVER_DESCRIPTION`]).
pub fn is_secondary_static_picture(pic: &metaflac::block::Picture) -> bool {
    pic.picture_type != metaflac::block::PictureType::CoverFront
        && !pic.mime_type.to_ascii_lowercase().contains("webp")
        && !is_embedded_animated_webp(&pic.data)
}

/// A `std::process::Command` with the shared console-subsystem policy applied.
/// No local copy of the Windows flag or configuration logic is needed.
pub fn hidden_std_command<S: AsRef<std::ffi::OsStr>>(program: S) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    syncify_core_domain::process::configure_hidden(&mut cmd);
    cmd
}

/// Pure metadata DTO for FLAC tagging.
/// Constructed by service-specific builders or enrichment engines,
/// applied by `apply_flac_tags`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlacMetadata {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: Option<String>,
    pub composer: Option<String>,
    pub performers: Option<String>,
    pub work: Option<String>,
    pub genre: Option<String>,
    pub style: Option<String>,
    pub mood: Option<String>,
    pub release_type: Option<String>,
    pub release_status: Option<String>,
    pub release_country: Option<String>,
    pub release_region: Option<String>,
    pub language: Option<String>,
    pub copyright: Option<String>,
    pub label: Option<String>,
    pub barcode: Option<String>,
    pub catalog_number: Option<String>,
    pub original_date: Option<String>,
    pub track_number: u32,
    pub track_total: u32,
    pub disc_number: u32,
    pub disc_total: u32,
    pub total_discs: Option<u32>,
    pub disc_track_total: Option<u32>,
    pub disc_subtitle: Option<String>,
    pub isrc: Option<String>,
    pub release_year: Option<String>,
    pub release_date: Option<String>,
    pub explicit: Option<bool>,
    pub bpm: Option<u32>,
    pub initial_key: Option<String>,
    pub energy: Option<f64>,
    pub danceability: Option<f64>,
    pub loudness: Option<f64>,
    pub replaygain_track_gain: Option<String>,
    pub replaygain_track_peak: Option<String>,
    pub replaygain_album_gain: Option<String>,
    pub replaygain_album_peak: Option<String>,
    pub replaygain_reference_loudness: Option<String>,
    pub r128_track_gain: Option<String>,
    pub comment: Option<String>,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<f64>,
    pub musicbrainz_track_id: Option<String>,
    pub musicbrainz_artist_id: Option<String>,
    pub musicbrainz_album_id: Option<String>,
    pub musicbrainz_albumartist_id: Option<String>,
    pub musicbrainz_release_group_id: Option<String>,
    pub musicbrainz_work_id: Option<String>,
    pub acoustid_id: Option<String>,
    pub acoustid_fingerprint: Option<String>,
    pub lyrics_lrc: Option<String>,
    pub cover_data: Option<Vec<u8>>,
    /// #623: opt-in. When true and `cover_data` is a valid animated WebP within
    /// [`MAX_EMBEDDED_ANIMATED_WEBP_BYTES`], it is embedded verbatim as the
    /// CoverFront block instead of being converted to a static JPEG.
    pub embed_animated_cover: bool,
    /// ADR-0032: optional static cover embedded alongside an animated WebP
    /// `CoverFront` as `PictureType::Other` (`Syncify Static Cover`) in `both_embedded` mode.
    pub secondary_static_cover_data: Option<Vec<u8>>,
    /// ADR-0032: when true, remove any secondary static PICTURE block from the
    /// FLAC so only the animated `CoverFront` remains inside the audio file
    /// (`animated_in_static_out` mode, required by Symfonium).
    pub clear_secondary_static_cover: bool,
    pub lyrics_source: Option<String>,
    pub cover_source: Option<String>,
    pub audio_source: Option<String>,
    pub compilation: Option<bool>,
    pub grouping: Option<String>,
    pub tags: Option<String>,
    pub artist_tags: Option<Vec<String>>,
    /// Discrete artist list for independent multi-value VorbisComment `ARTIST` blocks (TASK-67).
    /// Used by Symfonium to index multiple artists per track.
    pub artists: Option<Vec<String>>,
    pub media_type: Option<String>,
    /// SB03 (#198): provenance extras. Written only when the caller populates
    /// them AND the corresponding `write_*` flag is on (see `apply_tag_policy`
    /// on the app side); absent values write nothing.
    pub download_date: Option<String>,
    pub only_available_on: Option<String>,
    pub not_available_streaming: Option<bool>,
    pub quality_score: Option<String>,
}

impl FlacMetadata {
    /// Return the effective total tracks for the specific disc.
    /// In multidisc releases, TRACKTOTAL must reflect the local disc track count,
    /// preferring `disc_track_total` if set, otherwise falling back to `track_total`.
    pub fn effective_track_total(&self) -> u32 {
        self.disc_track_total
            .filter(|&t| t > 0)
            .unwrap_or(self.track_total)
    }

    /// Return the effective disc total for the release.
    /// Prefers `total_discs` if set, otherwise falling back to `disc_total`.
    pub fn effective_disc_total(&self) -> u32 {
        self.total_discs
            .filter(|&d| d > 0)
            .unwrap_or(self.disc_total)
    }

    /// Checks if this track belongs to a compilation release.
    ///
    /// Returns true if:
    /// - `compilation` is explicitly `Some(true)`
    /// - OR `album_artist` is "Various Artists" or "Various" (case-insensitive)
    /// - OR `release_type` or `media_type` indicates "compilation" or "soundtrack" (unless `compilation == Some(false)`)
    pub fn is_compilation(&self) -> bool {
        if let Some(comp) = self.compilation {
            if comp {
                return true;
            }
            if let Some(ref aa) = self.album_artist {
                if syncify_core_domain::metadata::is_various_artists_variant(aa) {
                    return true;
                }
            }
            return false;
        }

        if let Some(ref aa) = self.album_artist {
            if syncify_core_domain::metadata::is_various_artists_variant(aa) {
                return true;
            }
        }

        if let Some(ref rt) = self.release_type {
            let t = rt.trim();
            if t.eq_ignore_ascii_case("compilation") || t.eq_ignore_ascii_case("soundtrack") {
                return true;
            }
        }

        if let Some(ref mt) = self.media_type {
            let t = mt.trim();
            if t.eq_ignore_ascii_case("compilation") || t.eq_ignore_ascii_case("soundtrack") {
                return true;
            }
        }

        false
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct TagVerification {
    pub file_exists: bool,
    pub flac_valid: bool,
    pub tags_match: bool,
    pub cover_present: bool,
    pub cover_size_bytes: Option<usize>,
    pub cover_mime: Option<String>,
    pub cover_width: Option<u32>,
    pub cover_height: Option<u32>,
    pub lyrics_present: bool,
    pub synced_lyrics_present: bool,
    pub unsynced_lyrics_present: bool,
    pub bpm_present: bool,
    pub duration_sec: Option<f64>,
    pub mismatches: Vec<(String, String, String)>,
    pub streaminfo_md5: Option<String>,
    pub streaminfo_md5_valid: bool,
}

/// Strip LRC timestamps [mm:ss.xx] or <mm:ss.xx> for clean UNSYNCEDLYRICS plain text
pub fn strip_lrc_timestamps(lrc: &str) -> String {
    syncify_lyrics_domain::strip_lrc_timestamps(lrc)
}

/// Validate tag value to reject empty and placeholder strings ("Unknown", "N/A", "null", "none", "???")
pub fn is_valid_tag_val(val: &str) -> bool {
    let t = val.trim();
    !t.is_empty()
        && !t.eq_ignore_ascii_case("unknown")
        && !t.eq_ignore_ascii_case("unknown artist")
        && !t.eq_ignore_ascii_case("unknown album")
        && !t.eq_ignore_ascii_case("unknown track")
        && !t.eq_ignore_ascii_case("n/a")
        && !t.eq_ignore_ascii_case("null")
        && !t.eq_ignore_ascii_case("none")
        && t != "???"
}

/// Resolves individual artists for discrete VorbisComment `ARTIST` blocks (TASK-67).
///
/// Deduplicates entries case-insensitively and filters out placeholders / empty strings.
pub fn resolve_flac_artists(
    artist: &str,
    artists: Option<&[String]>,
    featured_from_title: &[String],
) -> Vec<String> {
    let mut resolved: Vec<String> = Vec::new();

    fn add_artist(resolved: &mut Vec<String>, name: &str) {
        let trimmed = name.trim();
        if is_valid_tag_val(trimmed)
            && !resolved
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(trimmed))
        {
            resolved.push(trimmed.to_string());
        }
    }

    if let Some(list) = artists {
        for a in list {
            add_artist(&mut resolved, a);
        }
    }

    if resolved.is_empty() && is_valid_tag_val(artist) {
        if artist.contains(';') {
            for part in artist.split(';') {
                let (cleaned, feats) = clean_title_and_extract_featured(part);
                if !cleaned.is_empty() {
                    add_artist(&mut resolved, &cleaned);
                }
                for f in feats {
                    add_artist(&mut resolved, &f);
                }
            }
        } else {
            let (cleaned, feats) = clean_title_and_extract_featured(artist);
            if !cleaned.is_empty() {
                add_artist(&mut resolved, &cleaned);
            }
            for f in feats {
                add_artist(&mut resolved, &f);
            }
        }
    }

    for feat in featured_from_title {
        add_artist(&mut resolved, feat);
    }

    resolved
}

/// Detects whether a collection of tracks forming an album represents a compilation.
///
/// An album is considered a compilation if:
/// 1. Any track has `compilation == Some(true)`, or
/// 2. Any track has `album_artist` equal to "Various Artists" or "Various" (case-insensitive), or
/// 3. Any track has `release_type` or `media_type` indicating "compilation" or "soundtrack", or
/// 4. The tracks possess multiple divergent primary artists (more than 1 distinct non-empty artist name).
pub fn detect_album_is_compilation(tracks: &[FlacMetadata]) -> bool {
    if tracks.is_empty() {
        return false;
    }

    let mut distinct_artists = std::collections::HashSet::new();

    for t in tracks {
        if t.is_compilation() {
            return true;
        }
        let clean_artist = t.artist.trim();
        if is_valid_tag_val(clean_artist) {
            distinct_artists.insert(clean_artist.to_lowercase());
        }
    }

    distinct_artists.len() > 1
}

/// Unifies metadata for a collection of tracks belonging to the same album.
///
/// If the album is detected as a compilation (or has multiple divergent artists):
/// - Sets `compilation = Some(true)` on all tracks.
/// - Guarantees that `album_artist` is set to `"Various Artists"` (or the specified `compilation_artist` override,
///   or preserves any existing shared compilation artist).
///
/// If the album is a mono-artist release:
/// - Preserves the individual artist as `album_artist` (if `album_artist` is unset, defaults to the common artist).
/// - Ensures `compilation` is not set to `true`.
pub fn unify_album_compilation_metadata(
    tracks: &mut [FlacMetadata],
    compilation_artist: Option<&str>,
) {
    if tracks.is_empty() {
        return;
    }

    let is_comp = detect_album_is_compilation(tracks);

    if is_comp {
        let effective_comp_artist = compilation_artist
            .filter(|s| is_valid_tag_val(s))
            .map(syncify_core_domain::metadata::normalize_compilation_artist)
            .or_else(|| {
                // If any track already had a non-divergent album artist other than track artist
                tracks
                    .iter()
                    .filter_map(|t| t.album_artist.as_deref())
                    .find(|aa| is_valid_tag_val(aa) && !aa.eq_ignore_ascii_case("unknown"))
                    .map(syncify_core_domain::metadata::normalize_compilation_artist)
            })
            .unwrap_or_else(|| {
                syncify_core_domain::metadata::CANONICAL_VARIOUS_ARTISTS.to_string()
            });

        for t in tracks.iter_mut() {
            t.compilation = Some(true);
            if t.album_artist
                .as_deref()
                .map(|aa| !is_valid_tag_val(aa))
                .unwrap_or(true)
                || t.album_artist.as_deref() == Some(&t.artist)
            {
                t.album_artist = Some(effective_comp_artist.clone());
            }
        }
    } else {
        // Mono-artist: find the common artist if album_artist is missing
        let common_artist = tracks
            .iter()
            .find(|t| is_valid_tag_val(&t.artist))
            .map(|t| t.artist.clone());

        for t in tracks.iter_mut() {
            if t.album_artist.is_none() && common_artist.is_some() {
                t.album_artist = common_artist.clone();
            }
        }
    }
}

/// SB03 (#198): writer-level policy knobs. Factory default preserves the
/// historical behavior exactly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagWriteOptions {
    /// When `false`, Vorbis comments the writer does not manage (see
    /// `MANAGED_VORBIS_KEYS`) are stripped before the managed set is written.
    pub preserve_custom_tags: bool,
}

impl Default for TagWriteOptions {
    fn default() -> Self {
        Self {
            preserve_custom_tags: true,
        }
    }
}

/// Vorbis comment keys this writer owns (sets or rewrites). Anything outside
/// this set counts as a custom tag and survives only when
/// `TagWriteOptions::preserve_custom_tags` is `true`.
const MANAGED_VORBIS_KEYS: &[&str] = &[
    "TITLE",
    "ARTIST",
    "ALBUM",
    "ALBUMARTIST",
    "COMPOSER",
    "PERFORMER",
    "LYRICIST",
    "PRODUCER",
    "MIXER",
    "ENGINEER",
    "ARRANGER",
    "CONDUCTOR",
    "REMIXER",
    "WORK",
    "GENRE",
    "STYLE",
    "ALBUMSTYLE",
    "TRACKSTYLE",
    "MOOD",
    "ALBUMMOOD",
    "TRACKMOOD",
    "TAGS",
    "ALBUMTAGS",
    "ARTISTS_TAGS",
    "RELEASETYPE",
    "RELEASESTATUS",
    "RELEASECOUNTRY",
    "RELEASEREGION",
    "LANGUAGE",
    "COPYRIGHT",
    "LABEL",
    "RECORDLABEL",
    "ORGANIZATION",
    "BARCODE",
    "UPC",
    "CATALOGNUMBER",
    "ORIGINALDATE",
    "TRACKNUMBER",
    "TRACKTOTAL",
    "DISCNUMBER",
    "DISCTOTAL",
    "TOTALDISCS",
    "DISCSUBTITLE",
    "ISRC",
    "YEAR",
    "DATE",
    "RELEASEDATE",
    "EXPLICIT",
    "MUSICTYPE",
    "MEDIA",
    "BPM",
    "TBPM",
    "TEMPO",
    "KEY",
    "INITIALKEY",
    "ENERGY",
    "DANCEABILITY",
    "LOUDNESS",
    "REPLAYGAIN_TRACK_GAIN",
    "REPLAYGAIN_TRACK_PEAK",
    "REPLAYGAIN_ALBUM_GAIN",
    "REPLAYGAIN_ALBUM_PEAK",
    "REPLAYGAIN_REFERENCE_LOUDNESS",
    "R128_TRACK_GAIN",
    "COMMENT",
    "BITDEPTH",
    "SAMPLINGRATE",
    "LYRICS",
    "UNSYNCEDLYRICS",
    "MUSICBRAINZ_TRACKID",
    "MUSICBRAINZ_RELEASETRACKID",
    "MUSICBRAINZ_ARTISTID",
    "MUSICBRAINZ_ALBUMID",
    "MUSICBRAINZ_ALBUMARTISTID",
    "MUSICBRAINZ_RELEASEGROUPID",
    "MUSICBRAINZ_RELEASEID",
    "MUSICBRAINZ_WORKID",
    "ACOUSTID_ID",
    "ACOUSTID_FINGERPRINT",
    "COMPILATION",
    "GROUPING",
    "SYNCIFY_LYRICS_SOURCE",
    "SYNCIFY_COVER_SOURCE",
    "SYNCIFY_AUDIO_SOURCE",
    "SYNCIFY_DOWNLOAD_DATE",
    "SYNCIFY_ONLY_AVAILABLE_ON",
    "SYNCIFY_NOT_AVAILABLE_STREAMING",
    "SYNCIFY_QUALITY_SCORE",
];

/// Apply FLAC tags directly into the FLAC file using metaflac for complete Symfonium compatibility.
///
/// Uses VorbisComments (XiphComment) for FLAC files following exact Symfonium tag naming rules.
/// Preserves unrelated tags, frame boundaries, and padding cleanly.
pub fn apply_flac_tags(
    file_path: &Path,
    metadata: &FlacMetadata,
) -> std::result::Result<(), String> {
    apply_flac_tags_with_options(file_path, metadata, &TagWriteOptions::default())
}

/// SB03 (#198): same as [`apply_flac_tags`] with the writer policy made
/// explicit (`preserve_custom_tags`).
pub fn apply_flac_tags_with_options(
    file_path: &Path,
    metadata: &FlacMetadata,
    options: &TagWriteOptions,
) -> std::result::Result<(), String> {
    use metaflac::block::PictureType;

    if !file_path.exists() {
        return Err(format!("File does not exist: {:?}", file_path));
    }

    let file_meta = std::fs::metadata(file_path)
        .map_err(|e| format!("Failed to read metadata for {:?}: {}", file_path, e))?;
    if file_meta.len() == 0 {
        return Err(format!("File is empty (0 bytes): {:?}", file_path));
    }

    let mut tag = metaflac::Tag::read_from_path(file_path)
        .map_err(|e| format!("Failed to open audio file for tagging: {}", e))?;

    // TASK-132: Capture original STREAMINFO MD5 signature to ensure it is never reset or lost
    let original_streaminfo_md5: Option<[u8; 16]> = tag.get_streaminfo().and_then(|info| {
        if info.md5.len() == 16 && info.md5.iter().any(|&b| b != 0) {
            let mut arr = [0u8; 16];
            arr.copy_from_slice(&info.md5);
            Some(arr)
        } else {
            None
        }
    });

    let comments = tag.vorbis_comments_mut();

    // SB03 (#198): when the policy says custom tags are not preserved, strip
    // everything the writer does not manage before writing the managed set.
    if !options.preserve_custom_tags {
        for key in comments.comments.keys().cloned().collect::<Vec<_>>() {
            if !MANAGED_VORBIS_KEYS.contains(&key.as_str()) {
                comments.remove(&key);
            }
        }
    }

    let (cleaned_title, feat_from_title) = clean_title_and_extract_featured(&metadata.title);
    let title_to_write = if !cleaned_title.is_empty() {
        &cleaned_title
    } else {
        &metadata.title
    };

    if is_valid_tag_val(title_to_write) {
        comments.set_title(vec![title_to_write.clone()]);
    }

    let artists_to_write = resolve_flac_artists(
        &metadata.artist,
        metadata.artists.as_deref(),
        &feat_from_title,
    );
    if !artists_to_write.is_empty() {
        comments.set_artist(artists_to_write);
    } else if is_valid_tag_val(&metadata.artist) {
        comments.set_artist(vec![metadata.artist.clone()]);
    }
    if is_valid_tag_val(&metadata.album) {
        comments.set_album(vec![metadata.album.clone()]);
    }

    let is_comp = metadata.is_compilation();

    if let Some(ref album_artist) = metadata.album_artist {
        if is_valid_tag_val(album_artist) {
            comments.set("ALBUMARTIST", vec![album_artist.clone()]);
        } else if is_comp {
            comments.set("ALBUMARTIST", vec!["Various Artists".to_string()]);
        }
    } else if is_comp {
        comments.set("ALBUMARTIST", vec!["Various Artists".to_string()]);
    }

    // #851: la cadena de créditos del proveedor ("Nombre, Producer - …") se
    // reparte en etiquetas por rol (PRODUCER, MIXER, ENGINEER, LYRICIST, …) y
    // `PERFORMER` pasa a ser `Nombre (instrumento)`. Sin créditos con rol, la
    // cadena se escribe como siempre.
    let credit_tags = metadata
        .performers
        .as_deref()
        .filter(|p| is_valid_tag_val(p))
        .map(syncify_core_domain::credit_tags_from_string)
        .unwrap_or_default();
    let has_structured_credits = !credit_tags.is_empty();
    if has_structured_credits {
        for key in syncify_core_domain::CREDIT_VORBIS_KEYS
            .iter()
            .filter(|key| **key != "COMPOSER")
        {
            comments.remove(key);
        }
    }

    // `COMPOSER` solo sale del compositor que da el proveedor: lo gobierna el
    // ajuste `write_work_composer` (`apply_tag_policy` lo vacía), y los créditos
    // no deben saltárselo.
    if let Some(ref composer) = metadata.composer {
        if is_valid_tag_val(composer) {
            comments.set("COMPOSER", vec![composer.clone()]);
        }
    }

    if has_structured_credits {
        for (key, values) in credit_tags.entries() {
            if values.is_empty() || key == "COMPOSER" {
                continue;
            }
            comments.set(key, values.clone());
        }
    } else if let Some(ref performers) = metadata.performers {
        if is_valid_tag_val(performers) {
            comments.set("PERFORMER", vec![performers.clone()]);
        }
    }

    if let Some(ref work) = metadata.work {
        if is_valid_tag_val(work) {
            comments.set("WORK", vec![work.clone()]);
        }
    }

    if let Some(ref genre) = metadata.genre {
        if is_valid_tag_val(genre) {
            let genres = syncify_metadata_domain::fuse_genres(&[genre.as_str()]);
            if !genres.is_empty() {
                comments.set("GENRE", genres);
            } else {
                let fallback: Vec<String> = genre
                    .split([';', '/'])
                    .map(|s| s.trim())
                    .filter(|s| is_valid_tag_val(s))
                    .map(|s| s.to_string())
                    .collect();
                if !fallback.is_empty() {
                    comments.set("GENRE", fallback);
                } else {
                    comments.set("GENRE", vec![genre.trim().to_string()]);
                }
            }
        }
    }

    if let Some(ref style) = metadata.style {
        if is_valid_tag_val(style) {
            // Facets split on ';' only: slash-joined compounds ("Glam Rock / Berlin Trilogy")
            // must survive as a single value instead of being torn into secondary blocks.
            let styles = syncify_metadata_domain::fuse_genres_semicolon_only(&[style.as_str()]);
            if !styles.is_empty() {
                comments.set("STYLE", styles.clone());
                comments.set("ALBUMSTYLE", styles.clone());
                comments.set("TRACKSTYLE", styles);
            } else {
                comments.set("STYLE", vec![style.clone()]);
                comments.set("ALBUMSTYLE", vec![style.clone()]);
                comments.set("TRACKSTYLE", vec![style.clone()]);
            }
        }
    }

    if let Some(ref mood) = metadata.mood {
        if is_valid_tag_val(mood) {
            let moods = syncify_metadata_domain::fuse_genres_semicolon_only(&[mood.as_str()]);
            if !moods.is_empty() {
                comments.set("MOOD", moods.clone());
                comments.set("ALBUMMOOD", moods.clone());
                comments.set("TRACKMOOD", moods);
            } else {
                comments.set("MOOD", vec![mood.clone()]);
                comments.set("ALBUMMOOD", vec![mood.clone()]);
                comments.set("TRACKMOOD", vec![mood.clone()]);
            }
        }
    }

    if let Some(ref tags) = metadata.tags {
        if is_valid_tag_val(tags) {
            let split_tags = syncify_metadata_domain::fuse_genres(&[tags.as_str()]);
            if !split_tags.is_empty() {
                comments.set("TAGS", split_tags.clone());
                comments.set("ALBUMTAGS", split_tags);
            } else {
                comments.set("TAGS", vec![tags.clone()]);
                comments.set("ALBUMTAGS", vec![tags.clone()]);
            }
        }
    }

    if let Some(ref artist_tags) = metadata.artist_tags {
        let valid_tags: Vec<String> = artist_tags
            .iter()
            .flat_map(|t| syncify_metadata_domain::fuse_genres(&[t.as_str()]))
            .filter(|t| is_valid_tag_val(t))
            .collect();
        if !valid_tags.is_empty() {
            comments.set("ARTISTS_TAGS", valid_tags);
        }
    }

    if let Some(ref media_type) = metadata.media_type {
        if is_valid_tag_val(media_type) {
            comments.set("MEDIA", vec![media_type.clone()]);
            comments.set("MUSICTYPE", vec![media_type.clone()]);
        }
    }

    if let Some(ref release_type) = metadata.release_type {
        if is_valid_tag_val(release_type) {
            comments.set("RELEASETYPE", vec![release_type.clone()]);
        }
    }

    if let Some(ref release_status) = metadata.release_status {
        if is_valid_tag_val(release_status) {
            comments.set("RELEASESTATUS", vec![release_status.clone()]);
        }
    }

    if let Some(ref release_country) = metadata.release_country {
        if is_valid_tag_val(release_country) {
            // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183.
            // COUNTRY & RELEASECOUNTRY carry the canonical English name whenever the value
            // resolves to a sovereign country ("US"/"United States" -> "United States").
            // Regions keep RELEASEREGION semantics and unrecognized values are written
            // verbatim (never invented). Write & verify share ONE domain helper
            // (wire_country_value / wire_region_value) so divergence is impossible.
            let wire_country = syncify_metadata_domain::wire_country_value(release_country);
            comments.set("RELEASECOUNTRY", vec![wire_country.clone()]);
            comments.set("COUNTRY", vec![wire_country]);
            if let Some(region_val) = syncify_metadata_domain::wire_region_value(release_country) {
                comments.set("RELEASEREGION", vec![region_val]);
            }
        }
    }

    if let Some(ref release_region) = metadata.release_region {
        if is_valid_tag_val(release_region) {
            comments.set("RELEASEREGION", vec![release_region.clone()]);
        }
    }

    if let Some(ref language) = metadata.language {
        if is_valid_tag_val(language) {
            // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183.
            // LANGUAGE carries the English display name ("eng" -> "English"); the SAME
            // wire_language_value helper backs verification below.
            let norm_lang = syncify_metadata_domain::wire_language_value(language);
            comments.set("LANGUAGE", vec![norm_lang]);
        }
    }

    if is_comp {
        comments.set("COMPILATION", vec!["1".to_string()]);
    }

    if let Some(ref grp) = metadata.grouping {
        if is_valid_tag_val(grp) {
            comments.set("GROUPING", vec![grp.clone()]);
        }
    }

    if let Some(ref copyright) = metadata.copyright {
        if is_valid_tag_val(copyright) {
            comments.set(
                "COPYRIGHT",
                vec![syncify_core_domain::dedupe_copyright(copyright)],
            );
        }
    }

    if let Some(ref label) = metadata.label {
        if is_valid_tag_val(label) {
            comments.set("LABEL", vec![label.clone()]);
            comments.set("RECORDLABEL", vec![label.clone()]);
            comments.set("ORGANIZATION", vec![label.clone()]);
        }
    }

    if let Some(ref barcode) = metadata.barcode {
        if is_valid_tag_val(barcode) {
            comments.set("BARCODE", vec![barcode.clone()]);
            comments.set("UPC", vec![barcode.clone()]);
        }
    }

    if let Some(ref cn) = metadata.catalog_number {
        if is_valid_tag_val(cn) {
            comments.set("CATALOGNUMBER", vec![cn.clone()]);
        }
    }

    if let Some(ref od) = metadata.original_date {
        if is_valid_tag_val(od) {
            comments.set("ORIGINALDATE", vec![od.clone()]);
        }
    }

    if metadata.track_number > 0 {
        comments.set_track(metadata.track_number);
    }

    let effective_track_total = metadata.effective_track_total();
    if effective_track_total > 0 {
        comments.set("TRACKTOTAL", vec![effective_track_total.to_string()]);
    }

    let effective_disc_number = if metadata.disc_number > 0 {
        metadata.disc_number
    } else if metadata.effective_disc_total() > 1 {
        1
    } else {
        0
    };
    if effective_disc_number > 0 {
        comments.set("DISCNUMBER", vec![effective_disc_number.to_string()]);
    }

    let effective_disc_total = metadata.effective_disc_total();
    if effective_disc_total > 0 {
        let disc_total_str = effective_disc_total.to_string();
        comments.set("DISCTOTAL", vec![disc_total_str.clone()]);
        comments.set("TOTALDISCS", vec![disc_total_str]);
    }

    if let Some(ref disc_sub) = metadata.disc_subtitle {
        if !disc_sub.trim().is_empty() {
            comments.set("DISCSUBTITLE", vec![disc_sub.clone()]);
        }
    }

    if let Some(ref isrc) = metadata.isrc {
        if !isrc.trim().is_empty() {
            comments.set("ISRC", vec![isrc.clone()]);
        }
    }

    if let Some(ref year) = metadata.release_year {
        if !year.trim().is_empty() {
            comments.set("YEAR", vec![year.clone()]);
        }
    }

    if let Some(ref date) = metadata.release_date {
        if !date.trim().is_empty() {
            comments.set("RELEASEDATE", vec![date.clone()]);
        }
    }

    if metadata.explicit == Some(true) {
        comments.set("EXPLICIT", vec!["1"]);
    }

    if let Some(bpm) = metadata.bpm {
        if bpm > 0 {
            let bpm_str = bpm.to_string();
            comments.set("BPM", vec![bpm_str.clone()]);
            comments.set("TEMPO", vec![bpm_str.clone()]);
            comments.set("TBPM", vec![bpm_str]);
        }
    }

    if let Some(ref key) = metadata.initial_key {
        if !key.trim().is_empty() {
            comments.set("KEY", vec![key.clone()]);
            comments.set("INITIALKEY", vec![key.clone()]);
        }
    }

    if let Some(ref rg_gain) = metadata.replaygain_track_gain {
        if !rg_gain.trim().is_empty() {
            comments.set("REPLAYGAIN_TRACK_GAIN", vec![rg_gain.clone()]);
        }
    }

    if let Some(ref rg_peak) = metadata.replaygain_track_peak {
        if !rg_peak.trim().is_empty() {
            comments.set("REPLAYGAIN_TRACK_PEAK", vec![rg_peak.clone()]);
        }
    }

    if let Some(ref rg_again) = metadata.replaygain_album_gain {
        if !rg_again.trim().is_empty() {
            comments.set("REPLAYGAIN_ALBUM_GAIN", vec![rg_again.clone()]);
        }
    }

    if let Some(ref rg_apeak) = metadata.replaygain_album_peak {
        if !rg_apeak.trim().is_empty() {
            comments.set("REPLAYGAIN_ALBUM_PEAK", vec![rg_apeak.clone()]);
        }
    }

    if let Some(ref ref_loudness) = metadata.replaygain_reference_loudness {
        if !ref_loudness.trim().is_empty() {
            comments.set("REPLAYGAIN_REFERENCE_LOUDNESS", vec![ref_loudness.clone()]);
        }
    }

    if let Some(ref r128) = metadata.r128_track_gain {
        if !r128.trim().is_empty() {
            comments.set("R128_TRACK_GAIN", vec![r128.clone()]);
        }
    }

    if let Some(energy) = metadata.energy {
        comments.set("ENERGY", vec![format!("{:.2}", energy)]);
    }

    if let Some(danceability) = metadata.danceability {
        comments.set("DANCEABILITY", vec![format!("{:.2}", danceability)]);
    }

    if let Some(loudness) = metadata.loudness {
        comments.set("LOUDNESS", vec![format!("{:.1}", loudness)]);
    }

    if let Some(ref comment) = metadata.comment {
        if !comment.trim().is_empty() {
            comments.set("COMMENT", vec![comment.clone()]);
        }
    }

    if let Some(ref l_src) = metadata.lyrics_source {
        comments.set("SYNCIFY_LYRICS_SOURCE", vec![l_src.clone()]);
    }

    if let Some(ref c_src) = metadata.cover_source {
        comments.set("SYNCIFY_COVER_SOURCE", vec![c_src.clone()]);
    }

    if let Some(ref a_src) = metadata.audio_source {
        comments.set("SYNCIFY_AUDIO_SOURCE", vec![a_src.clone()]);
    }

    // SB03 (#198): provenance extras, gated by presence only — the write_*
    // flag filter runs on the caller side before this point.
    if let Some(ref d_date) = metadata.download_date {
        comments.set("SYNCIFY_DOWNLOAD_DATE", vec![d_date.clone()]);
    }

    if let Some(ref avail) = metadata.only_available_on {
        comments.set("SYNCIFY_ONLY_AVAILABLE_ON", vec![avail.clone()]);
    }

    if let Some(no_stream) = metadata.not_available_streaming {
        comments.set(
            "SYNCIFY_NOT_AVAILABLE_STREAMING",
            vec![no_stream.to_string()],
        );
    }

    if let Some(ref q_score) = metadata.quality_score {
        comments.set("SYNCIFY_QUALITY_SCORE", vec![q_score.clone()]);
    }

    if let Some(depth) = metadata.bit_depth {
        comments.set("BITDEPTH", vec![depth.to_string()]);
    }

    if let Some(rate) = metadata.sample_rate {
        comments.set("SAMPLINGRATE", vec![rate.to_string()]);
    }

    if let Some(ref lyrics) = metadata.lyrics_lrc {
        if !lyrics.trim().is_empty() {
            comments.set("LYRICS", vec![lyrics.clone()]);
            let clean_plain = strip_lrc_timestamps(lyrics);
            // LY-02: the header of a derived payload is not lyrics. `LYRICS` above keeps
            // the provider's bytes verbatim; only the unsynced copy passes the
            // boundary cleaner, whose default policy removes LRC id tags and
            // provider credit blocks and nothing else.
            let clean_plain = syncify_lyrics_domain::strip_lyrics_header(&clean_plain);
            if !clean_plain.trim().is_empty() {
                comments.set("UNSYNCEDLYRICS", vec![clean_plain]);
            }
        }
    }

    if let Some(ref mbid) = metadata.musicbrainz_track_id {
        if !mbid.trim().is_empty() {
            comments.set("MUSICBRAINZ_TRACKID", vec![mbid.clone()]);
            comments.set("MUSICBRAINZ_RELEASETRACKID", vec![mbid.clone()]);
        }
    }

    if let Some(ref mbid) = metadata.musicbrainz_artist_id {
        let t = mbid.trim();
        if !t.is_empty() {
            comments.set("MUSICBRAINZ_ARTISTID", vec![t.to_string()]);
        }
    }

    if let Some(ref mbid) = metadata.musicbrainz_album_id {
        if !mbid.trim().is_empty() {
            comments.set("MUSICBRAINZ_ALBUMID", vec![mbid.clone()]);
            comments.set("MUSICBRAINZ_RELEASEID", vec![mbid.clone()]);
        }
    }

    if let Some(ref mbid) = metadata.musicbrainz_albumartist_id {
        if !mbid.trim().is_empty() {
            comments.set("MUSICBRAINZ_ALBUMARTISTID", vec![mbid.clone()]);
        }
    }

    if let Some(ref mbid) = metadata.musicbrainz_release_group_id {
        if !mbid.trim().is_empty() {
            comments.set("MUSICBRAINZ_RELEASEGROUPID", vec![mbid.clone()]);
        }
    }

    if let Some(ref mbid) = metadata.musicbrainz_work_id {
        if !mbid.trim().is_empty() {
            comments.set("MUSICBRAINZ_WORKID", vec![mbid.clone()]);
        }
    }

    if let Some(ref aid) = metadata.acoustid_id {
        let t = aid.trim();
        if !t.is_empty() {
            comments.set("ACOUSTID_ID", vec![t.to_string()]);
        }
    }

    if let Some(ref afp) = metadata.acoustid_fingerprint {
        let t = afp.trim();
        if !t.is_empty() {
            comments.set("ACOUSTID_FINGERPRINT", vec![t.to_string()]);
        }
    }

    // Embed cover art adhering to Symfonium invariant & robust mobile memory limits:
    // 1. Validate dimensions (width > 0 && height > 0) to avoid 0x0 crash/empty art.
    // 2. Bound buffer size to <= MAX_EMBEDDED_PICTURE_BYTES (800 KB) to prevent OOM.
    // 3. For WebP sources (or oversized/animated), extract/convert static frame to JPEG.
    // 4. Preserve existing valid animated WebP (dims > 0 && size <= 1 MB) per Symfonium invariant;
    //    force overwrite/repair if existing picture is corrupt (0x0) or oversized (> 1 MB).
    if let Some(ref cover_bytes) = metadata.cover_data {
        if !cover_bytes.is_empty() {
            let prepared_pic =
                prepare_flac_picture_with_options(cover_bytes, metadata.embed_animated_cover)?;

            let existing_pic = tag
                .pictures()
                .find(|p| p.picture_type == PictureType::CoverFront);

            // Determine actual physical dimensions of existing picture block (TASK-131)
            let (existing_w, existing_h) = existing_pic
                .map(|p| {
                    if p.width > 0 && p.height > 0 {
                        (p.width, p.height)
                    } else {
                        extract_image_dimensions(&p.data)
                    }
                })
                .unwrap_or((0, 0));

            // #623: a valid animated WebP CoverFront gets the opt-in 8 MB ceiling
            // instead of the 1 MB hard ceiling, so a legitimate animated embed is
            // never treated as oversized and overwritten by the static fallback.
            let existing_is_valid_animated_webp = existing_pic
                .map(|p| is_embedded_animated_webp(&p.data))
                .unwrap_or(false);
            let existing_ceiling = if existing_is_valid_animated_webp {
                MAX_EMBEDDED_ANIMATED_WEBP_BYTES
            } else {
                HARD_CEILING_PICTURE_BYTES
            };

            let existing_is_corrupt_or_oversized = existing_pic
                .map(|p| (existing_w == 0 || existing_h == 0) || p.data.len() > existing_ceiling)
                .unwrap_or(false);

            let existing_front_type = existing_pic
                .map(|p| WebpByteValidator::detect_cover_type(&p.data))
                .unwrap_or(CoverType::None);

            let incoming_type = WebpByteValidator::detect_cover_type(&prepared_pic.data);

            let decision = if existing_is_corrupt_or_oversized {
                CoverUpdateDecision::Overwrite
            } else {
                CoverPreservationPolicy::evaluate(existing_front_type, incoming_type)
            };

            if decision == CoverUpdateDecision::Overwrite {
                tag.remove_picture_type(PictureType::CoverFront);
                tag.push_block(metaflac::Block::Picture(prepared_pic));
            } else {
                // Symfonium invariant: preserving existing valid animated WebP CoverFront.
                // If it had legacy 0x0 block dimensions, assign its real physical dimensions (TASK-131).
                if let Some(mut existing) = existing_pic.cloned() {
                    if (existing.width == 0 || existing.height == 0)
                        && existing_w > 0
                        && existing_h > 0
                    {
                        existing.width = existing_w;
                        existing.height = existing_h;
                        tag.remove_picture_type(PictureType::CoverFront);
                        tag.push_block(metaflac::Block::Picture(existing));
                        debug!(
                            "Preserved and healed legacy 0x0 animated WebP CoverFront with real dimensions {}x{} in {:?}",
                            existing_w, existing_h, file_path
                        );
                    } else {
                        debug!("Preserving existing valid animated image/webp CoverFront block against static JPEG/PNG incoming payload in {:?}", file_path);
                    }
                }
            }
        }
    }

    // ADR-0032: manage optional secondary static PICTURE block without ever
    // dropping an existing block during ordinary tag rewrites.
    if metadata.clear_secondary_static_cover {
        let kept: Vec<_> = tag
            .pictures()
            .filter(|p| !is_secondary_static_picture(p))
            .cloned()
            .collect();
        if kept.len() != tag.pictures().count() {
            tag.remove_blocks(metaflac::BlockType::Picture);
            for pic in kept {
                tag.push_block(metaflac::Block::Picture(pic));
            }
        }
    } else if let Some(ref static_bytes) = metadata.secondary_static_cover_data {
        if !static_bytes.is_empty() {
            let secondary = prepare_secondary_static_picture(static_bytes)?;
            let mut kept: Vec<_> = tag
                .pictures()
                .filter(|p| !is_secondary_static_picture(p))
                .cloned()
                .collect();
            kept.push(secondary);
            tag.remove_blocks(metaflac::BlockType::Picture);
            for pic in kept {
                tag.push_block(metaflac::Block::Picture(pic));
            }
        }
    }

    // Ensure all PICTURE blocks in the FLAC container declare real physical dimensions
    // and MIME matching their actual bytes (TASK-131, ADR-0032).
    let pictures: Vec<_> = tag.pictures().cloned().collect();
    let mut picture_meta_healed = false;
    let mut updated_pictures = Vec::new();
    for mut pic in pictures {
        let (real_w, real_h) = extract_image_dimensions(&pic.data);
        if real_w > 0 && real_h > 0 && (pic.width != real_w || pic.height != real_h) {
            pic.width = real_w;
            pic.height = real_h;
            picture_meta_healed = true;
        }
        if let Ok(parsed) = ImageByteValidator::parse_dimensions(&pic.data) {
            if !pic.mime_type.eq_ignore_ascii_case(parsed.mime_type) {
                pic.mime_type = parsed.mime_type.to_string();
                picture_meta_healed = true;
            }
        }
        updated_pictures.push(pic);
    }
    if picture_meta_healed {
        tag.remove_blocks(metaflac::BlockType::Picture);
        for pic in updated_pictures {
            tag.push_block(metaflac::Block::Picture(pic));
        }
    }

    // TASK-132: Guarantee STREAMINFO MD5 signature is preserved and never reset to zeros
    if let Some(orig_md5) = original_streaminfo_md5 {
        let needs_restore = match tag.get_streaminfo() {
            Some(curr) => curr.md5.as_slice() != orig_md5,
            None => true,
        };
        if needs_restore {
            if let Some(mut curr) = tag.get_streaminfo().cloned() {
                curr.md5 = orig_md5.to_vec();
                tag.set_streaminfo(curr);
            }
        }
    }

    tag.write_to_path(file_path)
        .map_err(|e| format!("Failed to save FLAC tags: {}", e))?;

    // TASK-132: Post-save verification to guarantee physical disk integrity of STREAMINFO MD5
    if let Some(orig_md5) = original_streaminfo_md5 {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(file_path)
            .and_then(|mut file| ensure_streaminfo_md5(&mut file, &orig_md5))
            .map_err(|e| format!("Failed to verify the FLAC audio signature (STREAMINFO MD5) after saving tags: {e}"))?;
    }

    info!(
        "Symfonium-compatible VorbisComments tags written to {:?}",
        file_path
    );
    Ok(())
}

/// Leaves `expected` as the STREAMINFO MD5 of `flac`, rewriting it if the saved
/// header lost it. Any failure is returned: a file handed over with another
/// signature reads as corrupt audio to every later verification (#660).
fn ensure_streaminfo_md5<F: std::io::Read + std::io::Write + std::io::Seek>(
    flac: &mut F,
    expected: &[u8; 16],
) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind, SeekFrom};
    const MD5_OFFSET: u64 = 26;

    let mut header = [0u8; 42];
    flac.read_exact(&mut header)?;
    if &header[0..4] != b"fLaC" || (header[4] & 0x7F) != 0 {
        return Err(Error::new(
            ErrorKind::InvalidData,
            "the saved file does not start with a STREAMINFO block",
        ));
    }
    if header[26..42] == expected[..] {
        return Ok(());
    }
    flac.seek(SeekFrom::Start(MD5_OFFSET))?;
    flac.write_all(expected)?;
    flac.flush()?;
    let mut written = [0u8; 16];
    flac.seek(SeekFrom::Start(MD5_OFFSET))?;
    flac.read_exact(&mut written)?;
    if &written != expected {
        return Err(Error::other("the signature read back is not the original"));
    }
    Ok(())
}

/// Convert or extract a static frame to JPEG format using ffmpeg.
///
/// Ensures the resulting image has valid dimensions and fits within the target constraint.
pub fn convert_or_extract_to_jpeg(
    bytes: &[u8],
    max_dim: Option<u32>,
    quality: u32,
) -> Result<Vec<u8>, String> {
    use std::io::Write;
    use std::process::Stdio;

    let scale_filter = if let Some(dim) = max_dim {
        format!("scale='min({},iw)':-1", dim)
    } else {
        "scale='min(1200,iw)':-1".to_string()
    };

    let q_str = quality.to_string();

    let mut child = hidden_std_command("ffmpeg")
        .args([
            "-y",
            "-i",
            "pipe:0",
            "-vframes",
            "1",
            "-vf",
            &scale_filter,
            "-q:v",
            &q_str,
            "-f",
            "image2",
            "-c:v",
            "mjpeg",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn ffmpeg: {}", e))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(bytes);
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Failed to wait on ffmpeg: {}", e))?;

    if !output.status.success() || output.stdout.is_empty() {
        let err_msg = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "ffmpeg image conversion failed: {}",
            err_msg.lines().next().unwrap_or("unknown error")
        ));
    }

    Ok(output.stdout)
}

/// D-03 recovery route (1/2 — re-encode on the host): salvage a static JPEG out of a
/// cover payload that the strict [`prepare_flac_picture`] path rejects.
///
/// `convert_or_extract_to_jpeg` feeds the payload to ffmpeg over a pipe, so ffmpeg has
/// to probe the container from the bytes alone and aborts on a damaged one. This route
/// is deliberately more tolerant:
///
/// 1. the payload is staged on disk under the extension that matches its magic bytes,
///    so the demuxer is selected from the container instead of guessed from content;
/// 2. `-err_detect ignore_err -fflags +discardcorrupt` tells ffmpeg to emit whatever
///    frame it can decode instead of failing the whole file on a damaged packet;
/// 3. the result is bounded to the embedding contract, re-compressing if needed.
///
/// Returns the JPEG bytes, which the caller still has to run through
/// [`prepare_flac_picture`] to obtain a contract-compliant `Picture` block. Returns
/// `Err` when even the tolerant decode produces nothing usable.
pub fn salvage_cover_to_jpeg(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Write;
    use std::process::Stdio;

    if bytes.is_empty() {
        return Err("salvage rejected an empty payload".to_string());
    }

    let extension = cover_payload_extension(bytes).ok_or_else(|| {
        "salvage rejected a payload with no recognized image container".to_string()
    })?;

    let temp_path = std::env::temp_dir().join(format!(
        "syncify-cover-salvage-{}-{}.{}",
        std::process::id(),
        unique_salvage_token(),
        extension
    ));
    let mut staged = std::fs::File::create(&temp_path)
        .map_err(|e| format!("salvage could not stage the payload: {}", e))?;
    if let Err(e) = staged.write_all(bytes) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!("salvage could not stage the payload: {}", e));
    }
    if let Err(e) = staged.sync_all() {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!("salvage could not flush the staged payload: {}", e));
    }
    drop(staged);

    let scale_filter = "scale='min(1200,iw)':-1";
    let child = match hidden_std_command("ffmpeg")
        .args([
            "-y",
            "-err_detect",
            "ignore_err",
            "-fflags",
            "+discardcorrupt",
            "-i",
            temp_path.to_str().unwrap_or_default(),
            "-vframes",
            "1",
            "-vf",
            scale_filter,
            "-q:v",
            "6",
            "-f",
            "image2",
            "-c:v",
            "mjpeg",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_path);
            return Err(format!("salvage could not spawn ffmpeg: {}", e));
        }
    };

    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(e) => {
            let _ = std::fs::remove_file(&temp_path);
            return Err(format!("salvage could not wait on ffmpeg: {}", e));
        }
    };
    let _ = std::fs::remove_file(&temp_path);

    if !output.status.success() || output.stdout.is_empty() {
        let err_msg = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "ffmpeg salvage decode produced no frame: {}",
            err_msg.lines().next().unwrap_or("unknown error")
        ));
    }

    let mut jpeg = output.stdout;
    for (max_dim, quality) in [(1000u32, 4u32), (800, 2)] {
        if jpeg.len() <= MAX_EMBEDDED_PICTURE_BYTES {
            break;
        }
        match convert_or_extract_to_jpeg(&jpeg, Some(max_dim), quality) {
            Ok(recompressed) => jpeg = recompressed,
            Err(_) => break,
        }
    }
    if jpeg.len() > MAX_EMBEDDED_PICTURE_BYTES {
        return Err(format!(
            "salvaged image is still {} bytes, above the {} byte embedding limit",
            jpeg.len(),
            MAX_EMBEDDED_PICTURE_BYTES
        ));
    }
    let dims = ImageByteValidator::parse_dimensions(&jpeg)
        .ok_or_else(|| "salvaged image has no readable header".to_string())?;
    if dims.width == 0 || dims.height == 0 {
        return Err("salvaged image has invalid dimensions (0x0)".to_string());
    }
    Ok(jpeg)
}

/// Monotonic-ish token so two salvage runs in the same process never share a temp path.
fn unique_salvage_token() -> u128 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    nanos.wrapping_mul(1_000_003).wrapping_add(seq as u128)
}

/// File extension that matches the container of an image payload, used so the salvage
/// route hands ffmpeg a path whose demuxer matches the bytes.
fn cover_payload_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.starts_with(b"\xFF\xD8\xFF") {
        return Some("jpg");
    }
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("png");
    }
    None
}

/// Validate, sanitize, and construct a FLAC `metaflac::block::Picture` block.
///
/// Adheres strictly to the following contracts:
/// 1. Verifies physical dimensions: `width > 0 && height > 0`. Rejects images with dimensions 0x0.
/// 2. If the payload is WebP (animated or static without dimensions, or oversized > 800 KB):
///    extracts the first static frame to JPEG.
/// 3. Bounds the picture buffer size to `<= MAX_EMBEDDED_PICTURE_BYTES` (800 KB).
/// 4. Populates all fields of `metaflac::block::Picture` (`width`, `height`, `depth`, `mime_type`, `data`).
pub fn prepare_flac_picture(cover_bytes: &[u8]) -> Result<metaflac::block::Picture, String> {
    if cover_bytes.is_empty() {
        return Err("Picture payload is empty".to_string());
    }

    let initial_dims = ImageByteValidator::parse_dimensions(cover_bytes);
    let incoming_type = WebpByteValidator::detect_cover_type(cover_bytes);

    // Reject 0x0 dimensions immediately if parsed from headers
    if let Some(ref dims) = initial_dims {
        if dims.width == 0 || dims.height == 0 {
            // Attempt conversion/repair via ffmpeg; if decoding fails or still 0x0, reject!
            match convert_or_extract_to_jpeg(cover_bytes, Some(1000), 85) {
                Ok(converted) => {
                    let conv_dims = ImageByteValidator::parse_dimensions(&converted)
                        .ok_or_else(|| "Converted image has unrecognized header".to_string())?;
                    if conv_dims.width == 0 || conv_dims.height == 0 {
                        return Err("Cover image rejected: dimensions are 0x0".to_string());
                    }
                    return build_picture_block(converted, conv_dims);
                }
                Err(_) => {
                    return Err("Cover image rejected: dimensions are 0x0".to_string());
                }
            }
        }
    }

    let is_animated_webp = incoming_type.is_animated()
        || WebpByteValidator::validate_animated_webp(cover_bytes)
            .map(|w| w.is_animated)
            .unwrap_or(false);

    let needs_conversion = incoming_type.is_webp()
        || is_animated_webp
        || cover_bytes.len() > MAX_EMBEDDED_PICTURE_BYTES
        || initial_dims.is_none();

    let (final_bytes, final_dims) = if needs_conversion {
        let mut jpeg_bytes = convert_or_extract_to_jpeg(cover_bytes, Some(1200), 85)?;

        if jpeg_bytes.len() > MAX_EMBEDDED_PICTURE_BYTES {
            if let Ok(recomp) = convert_or_extract_to_jpeg(&jpeg_bytes, Some(1000), 75) {
                jpeg_bytes = recomp;
            }
        }
        if jpeg_bytes.len() > MAX_EMBEDDED_PICTURE_BYTES {
            if let Ok(recomp) = convert_or_extract_to_jpeg(&jpeg_bytes, Some(800), 65) {
                jpeg_bytes = recomp;
            }
        }
        if jpeg_bytes.len() > MAX_EMBEDDED_PICTURE_BYTES {
            return Err(format!(
                "Picture buffer size ({} bytes) exceeds maximum limit ({} bytes) after compression",
                jpeg_bytes.len(),
                MAX_EMBEDDED_PICTURE_BYTES
            ));
        }

        let dims = ImageByteValidator::parse_dimensions(&jpeg_bytes)
            .ok_or_else(|| "Failed to parse dimensions of converted JPEG cover".to_string())?;
        if dims.width == 0 || dims.height == 0 {
            return Err("Converted cover has invalid dimensions (0x0)".to_string());
        }
        (jpeg_bytes, dims)
    } else {
        let dims = initial_dims.unwrap();
        if dims.width == 0 || dims.height == 0 {
            return Err("Cover image rejected: dimensions are 0x0".to_string());
        }
        (cover_bytes.to_vec(), dims)
    };

    build_picture_block(final_bytes, final_dims)
}

/// True when `data` is a structurally valid animated WebP with a real canvas.
///
/// Used to decide whether an existing CoverFront block is a legitimate animated
/// embed (#623) that deserves the 8 MB ceiling and sanitizer preservation
/// instead of the static 1 MB/800 KB contract.
pub fn is_embedded_animated_webp(data: &[u8]) -> bool {
    WebpByteValidator::validate_animated_webp(data)
        .map(|info| info.is_animated && info.canvas_width > 0 && info.canvas_height > 0)
        .unwrap_or(false)
}

/// #623: build a CoverFront PICTURE for FLAC honouring the opt-in animated-cover
/// setting.
///
/// - `embed_animated_cover == true` and a valid animated WebP within
///   [`MAX_EMBEDDED_ANIMATED_WEBP_BYTES`]: the payload is embedded verbatim as
///   `image/webp` with the real canvas dimensions.
/// - otherwise (setting off, not animated, invalid, or above the 8 MB limit):
///   falls back to [`prepare_flac_picture`], which converts to a bounded JPEG.
///   An oversized animated cover is logged with `tracing::warn!`.
pub fn prepare_flac_picture_with_options(
    cover_bytes: &[u8],
    embed_animated_cover: bool,
) -> Result<metaflac::block::Picture, String> {
    if embed_animated_cover && !cover_bytes.is_empty() {
        if let Ok(info) = WebpByteValidator::validate_animated_webp(cover_bytes) {
            if info.is_animated && info.canvas_width > 0 && info.canvas_height > 0 {
                if cover_bytes.len() > MAX_EMBEDDED_ANIMATED_WEBP_BYTES {
                    tracing::warn!(
                        size = cover_bytes.len(),
                        limit = MAX_EMBEDDED_ANIMATED_WEBP_BYTES,
                        "Animated WebP cover exceeds the 8 MB embed limit; falling back to static JPEG"
                    );
                } else {
                    let depth = ImageByteValidator::parse_dimensions(cover_bytes)
                        .map(|dims| dims.depth)
                        .filter(|depth| *depth > 0)
                        .unwrap_or(24);
                    let mut pic = metaflac::block::Picture::new();
                    pic.picture_type = metaflac::block::PictureType::CoverFront;
                    pic.mime_type = "image/webp".to_string();
                    pic.description = "Front Cover".to_string();
                    pic.width = info.canvas_width;
                    pic.height = info.canvas_height;
                    pic.depth = depth;
                    pic.num_colors = 0;
                    pic.data = cover_bytes.to_vec();
                    return Ok(pic);
                }
            }
        }
    }
    prepare_flac_picture(cover_bytes)
}

/// ADR-0032: build the secondary static cover PICTURE block (`PictureType::Other`,
/// description [`SECONDARY_STATIC_COVER_DESCRIPTION`]) with verified MIME and
/// real pixel dimensions matching the actual bytes.
pub fn prepare_secondary_static_picture(
    cover_bytes: &[u8],
) -> Result<metaflac::block::Picture, String> {
    let mut pic = prepare_flac_picture(cover_bytes)?;
    pic.picture_type = metaflac::block::PictureType::Other;
    pic.description = SECONDARY_STATIC_COVER_DESCRIPTION.to_string();
    Ok(pic)
}

fn build_picture_block(
    data: Vec<u8>,
    mut dims: ImageDimensions,
) -> Result<metaflac::block::Picture, String> {
    if data.len() > MAX_EMBEDDED_PICTURE_BYTES {
        return Err(format!(
            "Picture buffer size ({} bytes) exceeds maximum limit ({} bytes)",
            data.len(),
            MAX_EMBEDDED_PICTURE_BYTES
        ));
    }

    let (ext_w, ext_h) = extract_image_dimensions(&data);
    if ext_w > 0 && ext_h > 0 {
        dims.width = ext_w;
        dims.height = ext_h;
    }

    if dims.width == 0 || dims.height == 0 {
        return Err("Picture dimensions must be > 0".to_string());
    }

    let mut pic = metaflac::block::Picture::new();
    pic.picture_type = metaflac::block::PictureType::CoverFront;
    pic.mime_type = dims.mime_type.to_string();
    pic.description = "Front Cover".to_string();
    pic.width = dims.width;
    pic.height = dims.height;
    pic.depth = dims.depth;
    pic.num_colors = 0;
    pic.data = data;
    Ok(pic)
}

/// Extract physical image dimensions (width, height) from raw image bytes (TASK-131).
///
/// Supports JPEG (SOF0/SOF1/SOF2 markers), WebP (VP8X canvas, VP8 keyframe, VP8L),
/// and PNG (IHDR chunk).
///
/// Returns `(width, height)` in pixels.
/// Defensively falls back to `(0, 0)` if the format is unrecognized, truncated, or invalid.
pub fn extract_image_dimensions(data: &[u8]) -> (u32, u32) {
    if data.is_empty() {
        return (0, 0);
    }

    // 1. PNG: 8-byte magic "\x89PNG\r\n\x1a\n" followed by IHDR chunk
    if data.starts_with(b"\x89PNG\r\n\x1a\n") && data.len() >= 24 && &data[12..16] == b"IHDR" {
        let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
        let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
        return (width, height);
    }

    // 2. WebP: RIFF container with WEBP fourcc
    if data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        let mut offset = 12;
        while offset + 8 <= data.len() {
            let chunk_fourcc = &data[offset..offset + 4];
            let chunk_len = u32::from_le_bytes([
                data[offset + 4],
                data[offset + 5],
                data[offset + 6],
                data[offset + 7],
            ]) as usize;
            let payload_start = offset + 8;

            if chunk_fourcc == b"VP8X" {
                // VP8X canvas dimensions:
                // payload bytes 4..7: Canvas width - 1 (24 bits LE)
                // payload bytes 7..10: Canvas height - 1 (24 bits LE)
                if payload_start + 10 <= data.len() {
                    let w_raw = data[payload_start + 4] as u32
                        | ((data[payload_start + 5] as u32) << 8)
                        | ((data[payload_start + 6] as u32) << 16);
                    let h_raw = data[payload_start + 7] as u32
                        | ((data[payload_start + 8] as u32) << 8)
                        | ((data[payload_start + 9] as u32) << 16);
                    return (1 + w_raw, 1 + h_raw);
                }
            } else if chunk_fourcc == b"VP8 " {
                // Lossy VP8 keyframe:
                // payload byte 0: frame tag (bit 0 must be 0 for keyframe)
                // payload bytes 3..6: start code 0x9D 0x01 0x2A
                // payload bytes 6..8: 14-bit width LE
                // payload bytes 8..10: 14-bit height LE
                if payload_start + 10 <= data.len()
                    && (data[payload_start] & 0x01) == 0
                    && data[payload_start + 3..payload_start + 6] == [0x9D, 0x01, 0x2A]
                {
                    let width = (data[payload_start + 6] as u32
                        | ((data[payload_start + 7] as u32) << 8))
                        & 0x3FFF;
                    let height = (data[payload_start + 8] as u32
                        | ((data[payload_start + 9] as u32) << 8))
                        & 0x3FFF;
                    return (width, height);
                }
            } else if chunk_fourcc == b"VP8L" {
                // Lossless VP8L:
                // payload byte 0: 0x2F signature
                // payload bytes 1..5: 14 bits width-1, 14 bits height-1
                if payload_start + 5 <= data.len() && data[payload_start] == 0x2F {
                    let b1 = data[payload_start + 1] as u32;
                    let b2 = data[payload_start + 2] as u32;
                    let b3 = data[payload_start + 3] as u32;
                    let b4 = data[payload_start + 4] as u32;
                    let width = 1 + ((b1 | (b2 << 8)) & 0x3FFF);
                    let height = 1 + (((b2 >> 6) | (b3 << 2) | (b4 << 10)) & 0x3FFF);
                    return (width, height);
                }
            }

            // RIFF chunks are 2-byte aligned
            let padded_len = chunk_len + (chunk_len & 1);
            offset = match payload_start.checked_add(padded_len) {
                Some(next) => next,
                None => break,
            };
        }
    }

    // 3. JPEG: Starts with SOI marker 0xFF 0xD8
    if data.starts_with(&[0xFF, 0xD8]) {
        let mut offset = 2;
        while offset < data.len() {
            if data[offset] != 0xFF {
                offset += 1;
                continue;
            }
            while offset < data.len() && data[offset] == 0xFF {
                offset += 1;
            }
            if offset >= data.len() {
                break;
            }
            let marker = data[offset];
            offset += 1;

            // Standalone markers without payload
            if (0xD0..=0xD7).contains(&marker) || marker == 0xD8 || marker == 0x01 {
                continue;
            }
            // EOI (0xD9) or SOS (0xDA) terminates header scan
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            if offset + 2 > data.len() {
                break;
            }
            let segment_len = u16::from_be_bytes([data[offset], data[offset + 1]]) as usize;
            if segment_len < 2 {
                break;
            }
            // Start Of Frame markers: SOF0..SOF3, SOF5..SOF7, SOF9..SOF11, SOF13..SOF15
            let is_sof = matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF);
            if is_sof && segment_len >= 7 && offset + 7 <= data.len() {
                let height = u16::from_be_bytes([data[offset + 3], data[offset + 4]]) as u32;
                let width = u16::from_be_bytes([data[offset + 5], data[offset + 6]]) as u32;
                return (width, height);
            }

            offset = match offset.checked_add(segment_len) {
                Some(next) => next,
                None => break,
            };
        }
    }

    (0, 0)
}

/// Outcome of a [`sanitize_flac_pictures`] run.
///
/// `dropped_unrepairable_blocks` is what used to be invisible: a PICTURE block
/// that cannot be repaired is removed from the file, and until SYNC-AUD-066 that
/// data loss was only a `tracing::warn` plus a bare `Ok(true)`, so neither the
/// pipeline nor the user learned that the cover art was gone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlacPictureSanitizeReport {
    /// True when the file on disk was rewritten.
    pub modified: bool,
    /// Blocks replaced by a repaired copy.
    pub repaired_blocks: usize,
    /// Blocks restored by the caller-supplied recovery route instead of being
    /// removed (D-03). Counted separately from `repaired_blocks` because the
    /// payload only left the file if the recovery route itself failed.
    pub recovered_blocks: usize,
    /// One entry per block removed without a replacement (block kind, size, cause).
    pub dropped_unrepairable_blocks: Vec<String>,
}

impl FlacPictureSanitizeReport {
    /// True when embedded art was lost instead of repaired.
    pub fn dropped_cover_art(&self) -> bool {
        !self.dropped_unrepairable_blocks.is_empty()
    }
}

/// Recovery route consulted for a PICTURE block that violates the compatibility
/// contract and that [`prepare_flac_picture`] cannot repair (D-03).
///
/// The callback receives the raw bytes of the offending block and the block
/// itself, and returns a replacement block that already satisfies the embedding
/// contract (`width`/`height` > 0, `<= MAX_EMBEDDED_PICTURE_BYTES`, non-WebP
/// payload). Returning `Err` means "no replacement was produced": the block is
/// then dropped exactly as before, with the returned cause in the report.
pub type FlacPictureRecovery<'a> =
    &'a mut dyn FnMut(&[u8], &metaflac::block::Picture) -> Result<metaflac::block::Picture, String>;

/// Inspect a FLAC file and sanitize any embedded PICTURE blocks that violate
/// the compatibility contract (dimensions 0x0, size > 800 KB, or oversized/corrupt WebP).
///
/// Returns the run report: `modified` tells whether the file was rewritten,
/// `repaired_blocks` how many blocks were fixed and `dropped_unrepairable_blocks`
/// which ones had to be discarded because no valid replacement exists. Callers
/// must surface the drops: the block is gone from the file either way (SYNC-AUD-066).
pub fn sanitize_flac_pictures(file_path: &Path) -> Result<FlacPictureSanitizeReport, String> {
    sanitize_flac_pictures_with_recovery(file_path, None)
}

/// Same as [`sanitize_flac_pictures`], but consults `recovery` before dropping a
/// block that [`prepare_flac_picture`] cannot repair (D-03).
///
/// A block the recovery route returns is written back with its original
/// `picture_type` and counted in `recovered_blocks`; a block the route also
/// rejects lands in `dropped_unrepairable_blocks` with the recovery cause, so the
/// caller never loses the evidence of what happened to the cover art.
///
/// #635: a `CoverFront` WebP whose `PICTURE` header says 0x0 but whose payload is a
/// valid animated WebP within [`MAX_EMBEDDED_ANIMATED_WEBP_BYTES`] keeps its payload
/// byte for byte; only `width`/`height` are cured from the VP8X canvas and the block
/// counts in `repaired_blocks`, instead of being flattened to a static JPEG.
pub fn sanitize_flac_pictures_with_recovery(
    file_path: &Path,
    mut recovery: Option<FlacPictureRecovery<'_>>,
) -> Result<FlacPictureSanitizeReport, String> {
    let mut tag = metaflac::Tag::read_from_path(file_path)
        .map_err(|e| format!("Failed to read FLAC file: {}", e))?;

    let pictures: Vec<_> = tag.pictures().cloned().collect();
    if pictures.is_empty() {
        return Ok(FlacPictureSanitizeReport::default());
    }

    let mut report = FlacPictureSanitizeReport::default();
    let mut sanitized_blocks = Vec::new();

    for mut pic in pictures {
        // #623: a valid animated WebP CoverFront (real dimensions, <= 8 MB) is the
        // opt-in embed contract, not a violation. Preserve it verbatim even when the
        // setting that produced it was later turned off.
        if pic.picture_type == metaflac::block::PictureType::CoverFront
            && pic.mime_type.to_lowercase().contains("webp")
            && pic.width > 0
            && pic.height > 0
            && pic.data.len() <= MAX_EMBEDDED_ANIMATED_WEBP_BYTES
            && is_embedded_animated_webp(&pic.data)
        {
            sanitized_blocks.push(pic);
            continue;
        }

        let (real_w, real_h) = extract_image_dimensions(&pic.data);
        let parsed_mime = ImageByteValidator::parse_dimensions(&pic.data)
            .ok()
            .map(|d| d.mime_type);
        let dims_mismatch = pic.width == 0
            || pic.height == 0
            || (real_w > 0 && (pic.width != real_w || pic.height != real_h));
        let mime_mismatch = parsed_mime.is_some_and(|m| !pic.mime_type.eq_ignore_ascii_case(m));

        // #635 / ADR-0032: an animated WebP CoverFront with mismatched header
        // dims or MIME is healed directly from the bytes rather than flattened.
        if (dims_mismatch || mime_mismatch)
            && pic.picture_type == metaflac::block::PictureType::CoverFront
            && pic.data.len() <= MAX_EMBEDDED_ANIMATED_WEBP_BYTES
        {
            if let Ok(info) = WebpByteValidator::validate_animated_webp(&pic.data) {
                pic.width = info.canvas_width;
                pic.height = info.canvas_height;
                pic.mime_type = "image/webp".to_string();
                sanitized_blocks.push(pic);
                report.repaired_blocks += 1;
                report.modified = true;
                continue;
            }
        }

        let is_oversized = pic.data.len() > MAX_EMBEDDED_PICTURE_BYTES;
        let is_webp = pic.mime_type.to_lowercase().contains("webp")
            || parsed_mime.is_some_and(|m| m.eq_ignore_ascii_case("image/webp"));

        if dims_mismatch || mime_mismatch || is_oversized || is_webp {
            match prepare_flac_picture(&pic.data) {
                Ok(mut clean_pic) => {
                    clean_pic.picture_type = pic.picture_type;
                    if !pic.description.is_empty() {
                        clean_pic.description = pic.description.clone();
                    }
                    sanitized_blocks.push(clean_pic);
                    report.repaired_blocks += 1;
                    report.modified = true;
                }
                Err(prepare_err) => {
                    // D-03: the normal repair path gave up. Give the caller its
                    // recovery route a turn before the block leaves the file.
                    let mut recovery_cause = None;
                    let recovered = match recovery.as_deref_mut() {
                        Some(route) => match route(&pic.data, &pic) {
                            Ok(mut salvaged) => {
                                salvaged.picture_type = pic.picture_type;
                                Some(salvaged)
                            }
                            Err(route_err) => {
                                recovery_cause = Some(route_err);
                                None
                            }
                        },
                        None => None,
                    };
                    if let Some(salvaged) = recovered {
                        sanitized_blocks.push(salvaged);
                        report.recovered_blocks += 1;
                        report.modified = true;
                    } else {
                        // The block is removed, but the loss is now an explicit part
                        // of the result instead of a log line nobody reads.
                        let cause = recovery_cause.unwrap_or(prepare_err);
                        tracing::error!(
                            "Removing unrepairable picture block ({:?}, {} bytes) from {:?}: {}",
                            pic.picture_type,
                            pic.data.len(),
                            file_path,
                            cause
                        );
                        report.dropped_unrepairable_blocks.push(format!(
                            "{:?} ({} bytes, {}): {}",
                            pic.picture_type,
                            pic.data.len(),
                            pic.mime_type,
                            cause
                        ));
                        report.modified = true;
                    }
                }
            }
        } else {
            sanitized_blocks.push(pic);
        }
    }

    if report.modified {
        let orig_md5: Option<[u8; 16]> = tag.get_streaminfo().and_then(|info| {
            if info.md5.len() == 16 && info.md5.iter().any(|&b| b != 0) {
                let mut arr = [0u8; 16];
                arr.copy_from_slice(&info.md5);
                Some(arr)
            } else {
                None
            }
        });

        tag.remove_blocks(metaflac::BlockType::Picture);
        for p in sanitized_blocks {
            tag.push_block(metaflac::Block::Picture(p));
        }

        if let Some(orig_hash) = orig_md5 {
            if let Some(mut curr) = tag.get_streaminfo().cloned() {
                if curr.md5.as_slice() != orig_hash {
                    curr.md5 = orig_hash.to_vec();
                    tag.set_streaminfo(curr);
                }
            }
        }

        tag.write_to_path(file_path)
            .map_err(|e| format!("Failed to write sanitized FLAC tags: {}", e))?;
    }

    Ok(report)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureBlockSummary {
    pub picture_type: String,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub data_len: usize,
    pub data_md5: String,
    pub has_vp8x: bool,
    pub has_anim: bool,
    pub anmf_frames: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlacPictureAuditReport {
    pub stage: String,
    pub file_path: String,
    pub picture_count: usize,
    pub pictures: Vec<PictureBlockSummary>,
    pub sidecar_cover_webp_exists: bool,
    pub sidecar_folder_webp_exists: bool,
    pub sidecar_animated_webp_exists: bool,
    pub sidecar_cover_jpg_exists: bool,
}

/// Audit internal METADATA_BLOCK_PICTURE blocks and sidecars at any pipeline stage.
pub fn audit_flac_stage(
    stage_name: &str,
    file_path: &Path,
) -> Result<FlacPictureAuditReport, String> {
    let tag = metaflac::Tag::read_from_path(file_path)
        .map_err(|e| format!("Failed to read FLAC at stage '{}': {}", stage_name, e))?;

    let pictures: Vec<_> = tag.pictures().collect();
    let mut pic_summaries = Vec::new();

    for pic in &pictures {
        let md5_hex = format!("{:x}", md5::compute(&pic.data));

        let (has_vp8x, has_anim, anmf_frames) =
            match WebpByteValidator::validate_animated_webp(&pic.data) {
                Ok(info) => (info.is_extended, info.is_animated, info.anmf_frame_count),
                Err(_) => {
                    let _is_webp = pic.data.starts_with(b"RIFF")
                        && pic.data.len() > 12
                        && &pic.data[8..12] == b"WEBP";
                    (false, false, 0)
                }
            };

        pic_summaries.push(PictureBlockSummary {
            picture_type: format!("{:?}", pic.picture_type),
            mime_type: pic.mime_type.clone(),
            width: pic.width,
            height: pic.height,
            data_len: pic.data.len(),
            data_md5: md5_hex,
            has_vp8x,
            has_anim,
            anmf_frames,
        });
    }

    let parent = file_path.parent();
    let sidecar_cover_webp = parent
        .map(|p| p.join("cover.webp").exists())
        .unwrap_or(false);
    let sidecar_folder_webp = parent
        .map(|p| p.join("folder.webp").exists())
        .unwrap_or(false);
    let sidecar_animated_webp = parent
        .map(|p| p.join("animated.webp").exists())
        .unwrap_or(false);
    let sidecar_cover_jpg = parent
        .map(|p| p.join("cover.jpg").exists())
        .unwrap_or(false);

    let report = FlacPictureAuditReport {
        stage: stage_name.to_string(),
        file_path: file_path.to_string_lossy().to_string(),
        picture_count: pictures.len(),
        pictures: pic_summaries,
        sidecar_cover_webp_exists: sidecar_cover_webp,
        sidecar_folder_webp_exists: sidecar_folder_webp,
        sidecar_animated_webp_exists: sidecar_animated_webp,
        sidecar_cover_jpg_exists: sidecar_cover_jpg,
    };

    info!(
        "[Audit::Stage: {}] FLAC: {:?} | Pictures: {} | CoverWebP: {} | FolderWebP: {} | AnimatedWebP: {} | CoverJpg: {}",
        report.stage, file_path.file_name().unwrap_or_default(), report.picture_count,
        report.sidecar_cover_webp_exists, report.sidecar_folder_webp_exists, report.sidecar_animated_webp_exists, report.sidecar_cover_jpg_exists
    );
    for (i, p) in report.pictures.iter().enumerate() {
        info!(
            "  -> Picture #{}: Type={}, MIME={}, Size={}B, MD5={}, VP8X={}, ANIM={}, ANMF_frames={}",
            i + 1, p.picture_type, p.mime_type, p.data_len, p.data_md5,
            p.has_vp8x, p.has_anim, p.anmf_frames
        );
    }

    Ok(report)
}

/// Re-read FLAC file, verify structure, compare persisted tags against expected metadata, and return TagVerification.
pub fn verify_flac_tags(
    file_path: &Path,
    expected: &FlacMetadata,
) -> Result<TagVerification, String> {
    let mut verification = TagVerification {
        file_exists: file_path.exists(),
        flac_valid: false,
        tags_match: false,
        cover_present: false,
        cover_size_bytes: None,
        cover_mime: None,
        cover_width: None,
        cover_height: None,
        lyrics_present: false,
        synced_lyrics_present: false,
        unsynced_lyrics_present: false,
        bpm_present: false,
        duration_sec: None,
        mismatches: Vec::new(),
        streaminfo_md5: None,
        streaminfo_md5_valid: false,
    };

    if !verification.file_exists {
        return Err(format!("File does not exist: {:?}", file_path));
    }

    let tag = metaflac::Tag::read_from_path(file_path)
        .map_err(|e| format!("Failed to parse FLAC file for verification: {}", e))?;

    verification.flac_valid = true;

    // Check STREAMINFO for duration and MD5 signature (TASK-132)
    let streaminfo = tag.get_streaminfo();
    if let Some(info) = streaminfo {
        if info.sample_rate > 0 {
            verification.duration_sec = Some(info.total_samples as f64 / info.sample_rate as f64);
        }
        if info.md5.len() == 16 {
            let is_valid = info.md5.iter().any(|&b| b != 0);
            verification.streaminfo_md5_valid = is_valid;
            verification.streaminfo_md5 = Some(
                info.md5
                    .iter()
                    .map(|b| format!("{:02x}", b))
                    .collect::<String>(),
            );
        }
    }

    // Check Cover Art (prefer CoverFront so secondary static pictures in
    // `both_embedded` mode never shadow the primary CoverFront block).
    let primary_pic = tag
        .pictures()
        .find(|p| p.picture_type == metaflac::block::PictureType::CoverFront)
        .or_else(|| tag.pictures().next());
    if let Some(pic) = primary_pic {
        verification.cover_present = true;
        verification.cover_size_bytes = Some(pic.data.len());
        verification.cover_mime = Some(pic.mime_type.clone());
        verification.cover_width = Some(pic.width);
        verification.cover_height = Some(pic.height);
    }

    // Check VorbisComments
    if let Some(comments) = tag.vorbis_comments() {
        let read_val =
            |key: &str| -> Option<String> { comments.get(key).and_then(|v| v.first().cloned()) };

        if let Some(lrc) = comments.get("LYRICS") {
            verification.synced_lyrics_present = !lrc.is_empty();
            verification.lyrics_present = true;
        }
        if let Some(un) = comments.get("UNSYNCEDLYRICS") {
            verification.unsynced_lyrics_present = !un.is_empty();
            verification.lyrics_present = true;
        }
        if comments.get("BPM").is_some()
            || comments.get("TEMPO").is_some()
            || comments.get("TBPM").is_some()
        {
            verification.bpm_present = true;
        }

        let mut mismatches = Vec::new();

        fn check_field(
            mismatches: &mut Vec<(String, String, String)>,
            key: &str,
            expected_val: Option<&str>,
            actual_val: Option<String>,
        ) {
            if let Some(exp) = expected_val {
                if !exp.trim().is_empty() {
                    let actual = actual_val.unwrap_or_default();
                    if actual != exp {
                        mismatches.push((key.to_string(), exp.to_string(), actual));
                    }
                }
            }
        }

        let (cleaned_expected_title, feat_from_exp_title) =
            clean_title_and_extract_featured(&expected.title);
        let exp_title = if !cleaned_expected_title.is_empty() {
            &cleaned_expected_title
        } else {
            &expected.title
        };
        let actual_title = read_val("TITLE").unwrap_or_default();
        if is_valid_tag_val(&expected.title)
            && actual_title != expected.title
            && actual_title != *exp_title
        {
            mismatches.push(("TITLE".to_string(), exp_title.to_string(), actual_title));
        }

        let actual_artists = comments.get("ARTIST").cloned().unwrap_or_default();
        if let Some(ref exp_artists) = expected.artists {
            let exp_resolved = resolve_flac_artists(
                &expected.artist,
                Some(exp_artists.as_slice()),
                &feat_from_exp_title,
            );
            if actual_artists != exp_resolved {
                mismatches.push((
                    "ARTIST".to_string(),
                    exp_resolved.join("; "),
                    actual_artists.join("; "),
                ));
            }
        } else {
            let exp_resolved = resolve_flac_artists(&expected.artist, None, &feat_from_exp_title);
            let first_actual = actual_artists.first().map(|s| s.as_str()).unwrap_or("");
            if is_valid_tag_val(&expected.artist)
                && !actual_artists.contains(&expected.artist)
                && first_actual != expected.artist
                && (exp_resolved.is_empty() || actual_artists != exp_resolved)
            {
                mismatches.push((
                    "ARTIST".to_string(),
                    expected.artist.clone(),
                    first_actual.to_string(),
                ));
            }
        }
        check_field(
            &mut mismatches,
            "ALBUM",
            Some(&expected.album),
            read_val("ALBUM"),
        );
        let expected_album_artist = if let Some(ref aa) = expected.album_artist {
            if is_valid_tag_val(aa) {
                Some(aa.as_str())
            } else if expected.is_compilation() {
                Some("Various Artists")
            } else {
                None
            }
        } else if expected.is_compilation() {
            Some("Various Artists")
        } else {
            None
        };
        check_field(
            &mut mismatches,
            "ALBUMARTIST",
            expected_album_artist,
            read_val("ALBUMARTIST"),
        );
        check_field(
            &mut mismatches,
            "COMPOSER",
            expected.composer.as_deref(),
            read_val("COMPOSER"),
        );
        // #851: la cadena de créditos se escribe repartida por rol, no cruda.
        let expected_credits = expected
            .performers
            .as_deref()
            .filter(|p| is_valid_tag_val(p))
            .map(syncify_core_domain::credit_tags_from_string)
            .unwrap_or_default();
        if expected_credits.is_empty() {
            check_field(
                &mut mismatches,
                "PERFORMER",
                expected.performers.as_deref(),
                read_val("PERFORMER"),
            );
        } else {
            for (key, values) in expected_credits.entries() {
                if values.is_empty() || key == "COMPOSER" {
                    continue;
                }
                let actual = comments.get(key).cloned().unwrap_or_default();
                if actual != *values {
                    mismatches.push((key.to_string(), values.join("; "), actual.join("; ")));
                }
            }
        }
        if expected.track_number > 0 {
            check_field(
                &mut mismatches,
                "TRACKNUMBER",
                Some(&expected.track_number.to_string()),
                read_val("TRACKNUMBER"),
            );
        }
        let effective_track_total = expected.effective_track_total();
        if effective_track_total > 0 {
            check_field(
                &mut mismatches,
                "TRACKTOTAL",
                Some(&effective_track_total.to_string()),
                read_val("TRACKTOTAL"),
            );
        }
        let effective_disc_number = if expected.disc_number > 0 {
            expected.disc_number
        } else if expected.effective_disc_total() > 1 {
            1
        } else {
            0
        };
        if effective_disc_number > 0 {
            check_field(
                &mut mismatches,
                "DISCNUMBER",
                Some(&effective_disc_number.to_string()),
                read_val("DISCNUMBER"),
            );
        }
        let effective_disc_total = expected.effective_disc_total();
        if effective_disc_total > 0 {
            check_field(
                &mut mismatches,
                "DISCTOTAL",
                Some(&effective_disc_total.to_string()),
                read_val("DISCTOTAL"),
            );
            check_field(
                &mut mismatches,
                "TOTALDISCS",
                Some(&effective_disc_total.to_string()),
                read_val("TOTALDISCS"),
            );
        }
        fn check_multi_field(
            mismatches: &mut Vec<(String, String, String)>,
            key: &str,
            expected_val: Option<&str>,
            actual_vals: Vec<String>,
        ) {
            if let Some(exp) = expected_val {
                if !exp.trim().is_empty() {
                    let exp_list = syncify_metadata_domain::fuse_genres(&[exp]);
                    let matches = if actual_vals.len() > 1 && exp_list.len() > 1 {
                        actual_vals == exp_list
                    } else {
                        actual_vals.first().map(|s| s.as_str()) == Some(exp)
                            || actual_vals.join("; ") == exp
                            || actual_vals.join(";") == exp
                            || actual_vals == exp_list
                    };
                    if !matches {
                        mismatches.push((key.to_string(), exp.to_string(), actual_vals.join("; ")));
                    }
                }
            }
        }

        check_multi_field(
            &mut mismatches,
            "GENRE",
            expected.genre.as_deref(),
            comments.get("GENRE").cloned().unwrap_or_default(),
        );
        check_multi_field(
            &mut mismatches,
            "STYLE",
            expected.style.as_deref(),
            comments.get("STYLE").cloned().unwrap_or_default(),
        );
        check_multi_field(
            &mut mismatches,
            "MOOD",
            expected.mood.as_deref(),
            comments.get("MOOD").cloned().unwrap_or_default(),
        );
        check_multi_field(
            &mut mismatches,
            "TAGS",
            expected.tags.as_deref(),
            comments.get("TAGS").cloned().unwrap_or_default(),
        );
        if let Some(ref artist_tags) = expected.artist_tags {
            let actual_artist_tags = comments.get("ARTISTS_TAGS").cloned().unwrap_or_default();
            let exp_flat: Vec<String> = artist_tags
                .iter()
                .flat_map(|t| syncify_metadata_domain::fuse_genres(&[t.as_str()]))
                .collect();
            if !exp_flat.is_empty() && actual_artist_tags != exp_flat {
                mismatches.push((
                    "ARTISTS_TAGS".to_string(),
                    exp_flat.join("; "),
                    actual_artist_tags.join("; "),
                ));
            }
        }
        check_field(
            &mut mismatches,
            "MEDIA",
            expected.media_type.as_deref(),
            read_val("MEDIA"),
        );
        check_field(
            &mut mismatches,
            "MUSICTYPE",
            expected.media_type.as_deref(),
            read_val("MUSICTYPE"),
        );
        check_field(
            &mut mismatches,
            "GROUPING",
            expected.grouping.as_deref(),
            read_val("GROUPING"),
        );
        if expected.is_compilation() {
            check_field(
                &mut mismatches,
                "COMPILATION",
                Some("1"),
                read_val("COMPILATION"),
            );
        } else if expected.compilation == Some(false) {
            if let Some(actual) = read_val("COMPILATION") {
                mismatches.push(("COMPILATION".to_string(), "None".to_string(), actual));
            }
        }
        check_field(
            &mut mismatches,
            "RELEASETYPE",
            expected.release_type.as_deref(),
            read_val("RELEASETYPE"),
        );
        check_field(
            &mut mismatches,
            "RELEASESTATUS",
            expected.release_status.as_deref(),
            read_val("RELEASESTATUS"),
        );
        // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183.
        // The verifier computes the expected wire value with the SAME shared domain
        // helper apply_flac_tags uses (wire_country_value), so it validates against the
        // exact value that was written — canonical English names for sovereign countries.
        let norm_country = expected
            .release_country
            .as_deref()
            .map(syncify_metadata_domain::wire_country_value);
        check_field(
            &mut mismatches,
            "RELEASECOUNTRY",
            norm_country
                .as_deref()
                .or(expected.release_country.as_deref()),
            read_val("RELEASECOUNTRY"),
        );
        check_field(
            &mut mismatches,
            "COUNTRY",
            norm_country
                .as_deref()
                .or(expected.release_country.as_deref()),
            read_val("COUNTRY"),
        );
        check_field(
            &mut mismatches,
            "RELEASEREGION",
            expected.release_region.as_deref(),
            read_val("RELEASEREGION"),
        );
        let norm_lang = expected
            .language
            .as_deref()
            .map(syncify_metadata_domain::wire_language_value);
        check_field(
            &mut mismatches,
            "LANGUAGE",
            norm_lang.as_deref().or(expected.language.as_deref()),
            read_val("LANGUAGE"),
        );
        check_field(
            &mut mismatches,
            "LABEL",
            expected.label.as_deref(),
            read_val("LABEL"),
        );
        check_field(
            &mut mismatches,
            "BARCODE",
            expected.barcode.as_deref(),
            read_val("BARCODE"),
        );
        check_field(
            &mut mismatches,
            "CATALOGNUMBER",
            expected.catalog_number.as_deref(),
            read_val("CATALOGNUMBER"),
        );
        check_field(
            &mut mismatches,
            "ORIGINALDATE",
            expected.original_date.as_deref(),
            read_val("ORIGINALDATE"),
        );
        check_field(
            &mut mismatches,
            "ISRC",
            expected.isrc.as_deref(),
            read_val("ISRC"),
        );
        check_field(
            &mut mismatches,
            "YEAR",
            expected.release_year.as_deref(),
            read_val("YEAR"),
        );
        check_field(
            &mut mismatches,
            "RELEASEDATE",
            expected.release_date.as_deref(),
            read_val("RELEASEDATE"),
        );
        if let Some(bpm) = expected.bpm {
            check_field(
                &mut mismatches,
                "BPM",
                Some(&bpm.to_string()),
                read_val("BPM"),
            );
        }
        check_field(
            &mut mismatches,
            "INITIALKEY",
            expected.initial_key.as_deref(),
            read_val("INITIALKEY"),
        );
        check_field(
            &mut mismatches,
            "REPLAYGAIN_TRACK_GAIN",
            expected.replaygain_track_gain.as_deref(),
            read_val("REPLAYGAIN_TRACK_GAIN"),
        );
        check_field(
            &mut mismatches,
            "REPLAYGAIN_TRACK_PEAK",
            expected.replaygain_track_peak.as_deref(),
            read_val("REPLAYGAIN_TRACK_PEAK"),
        );
        check_field(
            &mut mismatches,
            "REPLAYGAIN_ALBUM_GAIN",
            expected.replaygain_album_gain.as_deref(),
            read_val("REPLAYGAIN_ALBUM_GAIN"),
        );
        check_field(
            &mut mismatches,
            "REPLAYGAIN_ALBUM_PEAK",
            expected.replaygain_album_peak.as_deref(),
            read_val("REPLAYGAIN_ALBUM_PEAK"),
        );
        check_field(
            &mut mismatches,
            "REPLAYGAIN_REFERENCE_LOUDNESS",
            expected.replaygain_reference_loudness.as_deref(),
            read_val("REPLAYGAIN_REFERENCE_LOUDNESS"),
        );
        check_field(
            &mut mismatches,
            "R128_TRACK_GAIN",
            expected.r128_track_gain.as_deref(),
            read_val("R128_TRACK_GAIN"),
        );
        if let Some(loudness) = expected.loudness {
            check_field(
                &mut mismatches,
                "LOUDNESS",
                Some(&format!("{:.1}", loudness)),
                read_val("LOUDNESS"),
            );
        }
        check_field(
            &mut mismatches,
            "MUSICBRAINZ_TRACKID",
            expected.musicbrainz_track_id.as_deref(),
            read_val("MUSICBRAINZ_TRACKID"),
        );
        check_field(
            &mut mismatches,
            "MUSICBRAINZ_ARTISTID",
            expected.musicbrainz_artist_id.as_deref(),
            read_val("MUSICBRAINZ_ARTISTID"),
        );
        check_field(
            &mut mismatches,
            "MUSICBRAINZ_ALBUMID",
            expected.musicbrainz_album_id.as_deref(),
            read_val("MUSICBRAINZ_ALBUMID"),
        );
        check_field(
            &mut mismatches,
            "MUSICBRAINZ_ALBUMARTISTID",
            expected.musicbrainz_albumartist_id.as_deref(),
            read_val("MUSICBRAINZ_ALBUMARTISTID"),
        );
        check_field(
            &mut mismatches,
            "ACOUSTID_ID",
            expected.acoustid_id.as_deref(),
            read_val("ACOUSTID_ID"),
        );
        check_field(
            &mut mismatches,
            "ACOUSTID_FINGERPRINT",
            expected.acoustid_fingerprint.as_deref(),
            read_val("ACOUSTID_FINGERPRINT"),
        );

        verification.mismatches = mismatches;
    }

    verification.tags_match = verification.mismatches.is_empty();
    Ok(verification)
}

/// Helper that applies FLAC tags and performs instant re-read validation.
pub fn apply_and_verify_flac_tags(
    file_path: &Path,
    metadata: &FlacMetadata,
) -> std::result::Result<TagVerification, String> {
    apply_and_verify_flac_tags_with_options(file_path, metadata, &TagWriteOptions::default())
}

/// SB03 (#198): apply with explicit [`TagWriteOptions`] and verify in one step.
pub fn apply_and_verify_flac_tags_with_options(
    file_path: &Path,
    metadata: &FlacMetadata,
    options: &TagWriteOptions,
) -> std::result::Result<TagVerification, String> {
    apply_flac_tags_with_options(file_path, metadata, options)?;
    verify_flac_tags(file_path, metadata)
}

/// Detailed report of FLAC physical stream integrity verification (TASK-132).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlacIntegrityReport {
    /// MD5 signature stored in STREAMINFO block (hex-encoded, or None if missing/all zeros).
    pub streaminfo_md5: Option<String>,
    /// Whether STREAMINFO contains a valid, non-zero 16-byte MD5 checksum.
    pub streaminfo_md5_valid: bool,
    /// Mode used for integrity verification: `"streaminfo_md5"` (bit-exact match) or `"decode_check"`.
    pub check_mode: String,
    /// Whether the audio stream passed integrity verification.
    pub verified: bool,
    /// Bit-exact MD5 checksum computed from the unencoded raw PCM audio samples.
    pub computed_md5: String,
}

/// Computes the bit-exact unencoded PCM audio stream MD5 checksum according to the FLAC specification (TASK-132).
///
/// Decodes the audio stream to raw, interleaved little-endian signed PCM samples and streams
/// them directly into an MD5 hash context. Tries `flac` CLI first (`flac -s -d -c --force-raw-format
/// --endian=little --sign=signed`), and falls back to `ffmpeg` with the exact PCM format
/// (`s16le`, `s24le`, `s32le`, `s8`).
pub fn compute_pcm_stream_md5(flac_path: &Path) -> Result<[u8; 16], String> {
    use std::io::Read;
    use std::process::Stdio;

    if !flac_path.is_file() {
        return Err(format!(
            "File does not exist or is not a file: {:?}",
            flac_path
        ));
    }

    let (bits_per_sample, total_samples) = if let Ok(tag) = metaflac::Tag::read_from_path(flac_path)
    {
        if let Some(si) = tag.get_streaminfo() {
            (si.bits_per_sample, si.total_samples)
        } else {
            (16, 0)
        }
    } else {
        (16, 0)
    };

    // 1. Try `flac` CLI decoder first (preserves native bit-exact sample formatting per FLAC specification)
    let flac_spawn = hidden_std_command("flac")
        .args([
            "-s",
            "-d",
            "-c",
            "--force-raw-format",
            "--endian=little",
            "--sign=signed",
        ])
        .arg(flac_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();

    if let Ok(mut child) = flac_spawn {
        // G-06b: `flac` is spawned with stderr piped, so an unread pipe would
        // fill up and block the child mid-decode. Drain it concurrently with
        // this read of stdout; join after `wait()` never before.
        let drain = syncify_core_domain::process::spawn_stderr_drain(&mut child);
        let mut stdout = match child.stdout.take() {
            Some(stdout) => stdout,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                let drain_report = syncify_core_domain::process::join_stderr_drain(drain);
                return Err(format!(
                    "Failed to capture flac CLI stdout for PCM MD5 (stderr bytes drained: {})",
                    drain_report.bytes_read
                ));
            }
        };
        let mut ctx = md5::Context::new();
        let mut buffer = [0u8; 65536];
        let mut bytes_read = 0usize;
        let mut read_err = false;

        loop {
            match stdout.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    ctx.consume(&buffer[..n]);
                    bytes_read += n;
                }
                Err(e) => {
                    debug!("flac stream read error: {}", e);
                    let _ = child.kill();
                    read_err = true;
                    break;
                }
            }
        }

        // Joined on every path, including the error ones above: the child may
        // still hold the write end and the reader must not outlive this scope.
        let stderr_report = syncify_core_domain::process::join_stderr_drain(drain);
        let status = child.wait().map_err(|e| {
            format!(
                "Failed to wait for flac: {} (stderr bytes drained: {})",
                e, stderr_report.bytes_read
            )
        })?;
        if !read_err && status.success() && (bytes_read > 0 || total_samples == 0) {
            let digest = ctx.finalize();
            return Ok(digest.0);
        }
        debug!(
            "flac CLI decoding was not successful (status: {:?}, bytes: {}, stderr_bytes: {}, stderr_read_error: {}); trying ffmpeg fallback",
            status, bytes_read, stderr_report.bytes_read, stderr_report.read_error
        );
    }

    // 2. Fallback to `ffmpeg` decoder
    let pcm_format = match bits_per_sample {
        1..=8 => "s8",
        9..=16 => "s16le",
        17..=24 => "s24le",
        25..=32 => "s32le",
        other => {
            return Err(format!(
                "Unsupported bits_per_sample for PCM MD5: {}",
                other
            ))
        }
    };

    let mut child = hidden_std_command("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(flac_path)
        .args(["-f", pcm_format, "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn ffmpeg for PCM MD5 computation: {}", e))?;

    // G-06b: drain the piped stderr concurrently with the stdout read below.
    let drain = syncify_core_domain::process::spawn_stderr_drain(&mut child);
    let mut stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            let drain_report = syncify_core_domain::process::join_stderr_drain(drain);
            return Err(format!(
                "Failed to capture ffmpeg stdout (stderr bytes drained: {})",
                drain_report.bytes_read
            ));
        }
    };
    let mut ctx = md5::Context::new();
    let mut buffer = [0u8; 65536];
    let mut bytes_read = 0usize;

    loop {
        match stdout.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                ctx.consume(&buffer[..n]);
                bytes_read += n;
            }
            Err(e) => {
                let _ = child.kill();
                let report = syncify_core_domain::process::join_stderr_drain(drain);
                return Err(format!(
                    "Error reading PCM stream from ffmpeg: {} (stderr bytes drained: {})",
                    e, report.bytes_read
                ));
            }
        }
    }

    let stderr_report = syncify_core_domain::process::join_stderr_drain(drain);
    let status = child.wait().map_err(|e| {
        format!(
            "Failed to wait for ffmpeg: {} (stderr bytes drained: {})",
            e, stderr_report.bytes_read
        )
    })?;
    if !status.success() || (bytes_read == 0 && total_samples > 0) {
        return Err(format!(
            "ffmpeg failed to decode PCM stream (status: {:?}, bytes: {}, stderr bytes drained: {}, read error: {})",
            status, bytes_read, stderr_report.bytes_read, stderr_report.read_error
        ));
    }

    let digest = ctx.finalize();
    Ok(digest.0)
}

/// Populates the MD5 signature in the FLAC STREAMINFO metadata block (TASK-132).
///
/// If the file already has a valid non-zero MD5 signature, it is preserved and returned as-is.
/// If the MD5 signature is missing or all zeros (000...0), the unencoded PCM stream MD5
/// is computed bit-for-bit and written back into the STREAMINFO block without re-encoding audio.
pub fn populate_streaminfo_md5(flac_path: &Path) -> Result<[u8; 16], String> {
    if !flac_path.is_file() {
        return Err(format!("File does not exist: {:?}", flac_path));
    }

    // 1. Check if STREAMINFO already has a valid non-zero MD5
    let tag = metaflac::Tag::read_from_path(flac_path)
        .map_err(|e| format!("Failed to read FLAC tags from {:?}: {}", flac_path, e))?;

    let streaminfo = tag
        .get_streaminfo()
        .ok_or_else(|| format!("FLAC file missing STREAMINFO block: {:?}", flac_path))?;

    let is_valid_md5 = streaminfo.md5.len() == 16 && streaminfo.md5.iter().any(|&b| b != 0);
    if is_valid_md5 {
        let mut existing = [0u8; 16];
        existing.copy_from_slice(&streaminfo.md5);
        debug!(
            "STREAMINFO already contains valid MD5: {:x}",
            md5::Digest(existing)
        );
        return Ok(existing);
    }

    // 2. Compute the bit-exact unencoded PCM stream MD5
    let computed_md5 = compute_pcm_stream_md5(flac_path)?;

    // 3. Fast in-place write if standard FLAC layout (header offset 26..42)
    let mut in_place_success = false;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(flac_path)
    {
        use std::io::{Read, Seek, SeekFrom, Write};
        let mut magic_header = [0u8; 8];
        if file.read_exact(&mut magic_header).is_ok() {
            let is_streaminfo_first =
                &magic_header[0..4] == b"fLaC" && (magic_header[4] & 0x7F) == 0;
            let block_len = ((magic_header[5] as u32) << 16)
                | ((magic_header[6] as u32) << 8)
                | (magic_header[7] as u32);
            if is_streaminfo_first
                && block_len == 34
                && file.seek(SeekFrom::Start(26)).is_ok()
                && file.write_all(&computed_md5).is_ok()
            {
                let _ = file.flush();
                in_place_success = true;
            }
        }
    }

    // 4. Fallback to metaflac block replacement
    if !in_place_success {
        let mut tag = metaflac::Tag::read_from_path(flac_path)
            .map_err(|e| format!("Failed to read FLAC tags for MD5 update: {}", e))?;
        if let Some(mut si) = tag.get_streaminfo().cloned() {
            si.md5 = computed_md5.to_vec();
            tag.set_streaminfo(si);
            tag.write_to_path(flac_path)
                .map_err(|e| format!("Failed to write updated STREAMINFO: {}", e))?;
        }
    }

    info!(
        "Populated STREAMINFO MD5 for {:?}: {:x}",
        flac_path,
        md5::Digest(computed_md5)
    );
    Ok(computed_md5)
}

/// Inspects and verifies the physical FLAC stream integrity (TASK-132).
///
/// Returns a detailed `FlacIntegrityReport` indicating whether the check was performed
/// via bit-exact STREAMINFO MD5 comparison or decode-check mode.
pub fn inspect_and_verify_flac_stream(flac_path: &Path) -> Result<FlacIntegrityReport, String> {
    if !flac_path.is_file() {
        return Err(format!("File does not exist: {:?}", flac_path));
    }

    let tag = metaflac::Tag::read_from_path(flac_path)
        .map_err(|e| format!("Failed to read FLAC tags from {:?}: {}", flac_path, e))?;

    let streaminfo = tag
        .get_streaminfo()
        .ok_or_else(|| format!("FLAC file missing STREAMINFO block: {:?}", flac_path))?;

    let streaminfo_has_valid_md5 =
        streaminfo.md5.len() == 16 && streaminfo.md5.iter().any(|&b| b != 0);
    let streaminfo_md5_hex = if streaminfo.md5.len() == 16 {
        Some(
            streaminfo
                .md5
                .iter()
                .map(|b| format!("{:02x}", b))
                .collect::<String>(),
        )
    } else {
        None
    };

    // Compute the bit-exact raw PCM stream MD5
    let computed_raw = compute_pcm_stream_md5(flac_path)?;
    let computed_hex = computed_raw
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect::<String>();

    if streaminfo_has_valid_md5 {
        let matches = streaminfo.md5.as_slice() == &computed_raw[..];
        Ok(FlacIntegrityReport {
            streaminfo_md5: streaminfo_md5_hex,
            streaminfo_md5_valid: true,
            check_mode: "streaminfo_md5".to_string(),
            verified: matches,
            computed_md5: computed_hex,
        })
    } else {
        // MD5 was unset in STREAMINFO; verify using decode-check
        let mut crc_verified = true;
        if let Ok(status) = hidden_std_command("flac")
            .args(["-t", "-s"])
            .arg(flac_path)
            .status()
        {
            crc_verified = status.success();
        }

        Ok(FlacIntegrityReport {
            streaminfo_md5: streaminfo_md5_hex,
            streaminfo_md5_valid: false,
            check_mode: "decode_check".to_string(),
            verified: crc_verified,
            computed_md5: computed_hex,
        })
    }
}

/// Verifies the physical integrity of a FLAC audio stream (TASK-132).
///
/// If STREAMINFO contains a non-zero MD5 signature:
/// Verifies that the computed PCM stream MD5 matches the STREAMINFO MD5 bit-for-bit.
///
/// If STREAMINFO has MD5 = 000...0:
/// Performs a decode-check (verifying that all audio frames decode cleanly without errors).
///
/// Returns `Ok(true)` if valid, or `Err(String)` if corrupted or failing verification.
pub fn verify_flac_integrity_stream(flac_path: &Path) -> Result<bool, String> {
    let report = inspect_and_verify_flac_stream(flac_path)?;
    if report.verified {
        Ok(true)
    } else {
        Err(format!(
            "FLAC integrity verification failed (mode: {}) for {:?}: computed MD5 {}, expected STREAMINFO MD5 {:?}",
            report.check_mode, flac_path, report.computed_md5, report.streaminfo_md5
        ))
    }
}

// ============================================================================
// TASK-76: Lossless dead-silence edge trimming (lead-in / lead-out)
// ============================================================================

/// Report of the STREAMINFO finalization performed after a stream-copy remux (TASK-76).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlacStreaminfoFinalization {
    /// Corrected unencoded-sample count written back into STREAMINFO.
    pub total_samples: u64,
    /// Bit-exact unencoded PCM stream MD5 written back into STREAMINFO (hex-encoded).
    pub md5_hex: String,
    /// How the patch was applied: `"in_place"` (raw byte patch of a standard layout)
    /// or `"metaflac_rewrite"` (full metadata section rewrite fallback).
    pub patch_mode: String,
}

/// Inner decode loop shared by the PCM MD5 + sample-count measurement (TASK-76).
/// Streams the decoder's raw PCM stdout into an MD5 context while counting bytes.
///
/// Callers spawn the decoder with `stderr(Stdio::piped())`, so this function
/// also drains that pipe concurrently (G-06b): a decoder that fills stderr
/// would otherwise block forever once nobody reads it. The join happens after
/// the stdout loop and after a `kill()` on the read-error path, never while
/// the child could still hold the write end open.
fn measure_pcm_stream(child: &mut std::process::Child) -> Result<([u8; 16], u64), String> {
    use std::io::Read;

    let drain = syncify_core_domain::process::spawn_stderr_drain(child);
    let mut stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            let drain_report = syncify_core_domain::process::join_stderr_drain(drain);
            return Err(format!(
                "Failed to capture decoder stdout for PCM measurement (stderr bytes drained: {})",
                drain_report.bytes_read
            ));
        }
    };
    let mut ctx = md5::Context::new();
    let mut buffer = [0u8; 65536];
    let mut total_bytes = 0usize;

    loop {
        match stdout.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                ctx.consume(&buffer[..n]);
                total_bytes += n;
            }
            Err(e) => {
                let _ = child.kill();
                let stderr_report = syncify_core_domain::process::join_stderr_drain(drain);
                return Err(format!(
                    "Error reading PCM stream from decoder: {} (stderr bytes drained: {})",
                    e, stderr_report.bytes_read
                ));
            }
        }
    }

    let status = match child.wait() {
        Ok(status) => status,
        Err(e) => {
            let drain_report = syncify_core_domain::process::join_stderr_drain(drain);
            return Err(format!(
                "Failed to wait for decoder process: {} (stderr bytes drained: {})",
                e, drain_report.bytes_read
            ));
        }
    };
    let stderr_report = syncify_core_domain::process::join_stderr_drain(drain);
    if !status.success() {
        return Err(format!(
            "Decoder exited with non-zero status ({:?}) during PCM measurement (stderr bytes drained: {}, read error: {})",
            status, stderr_report.bytes_read, stderr_report.read_error
        ));
    }

    Ok((ctx.finalize().0, total_bytes as u64))
}

/// Computes the bit-exact unencoded PCM stream MD5 and the total sample count in a
/// single decoding pass (TASK-76).
///
/// Mirrors `compute_pcm_stream_md5` (flac CLI first, ffmpeg fallback) but additionally
/// reports the decoded PCM byte count so callers can derive the true sample count of a
/// remuxed stream. Sample count = pcm_bytes / (channels * ceil(bits_per_sample / 8)),
/// matching the FLAC specification's MD5 byte packing.
pub fn compute_pcm_stream_md5_and_sample_count(
    flac_path: &Path,
) -> Result<([u8; 16], u64), String> {
    use std::process::Stdio;

    if !flac_path.is_file() {
        return Err(format!(
            "File does not exist or is not a file: {:?}",
            flac_path
        ));
    }

    let (bits_per_sample, num_channels, stored_total_samples) =
        if let Ok(tag) = metaflac::Tag::read_from_path(flac_path) {
            if let Some(si) = tag.get_streaminfo() {
                (
                    si.bits_per_sample as u32,
                    si.num_channels as u32,
                    si.total_samples,
                )
            } else {
                (16, 2, 0)
            }
        } else {
            (16, 2, 0)
        };

    let bytes_per_sample = (bits_per_sample.div_ceil(8).max(1)) as u64;
    let bytes_per_frame = (bytes_per_sample * (num_channels.max(1) as u64)).max(1);

    // 1. Try the `flac` CLI decoder first (native bit-exact sample formatting).
    if let Ok(mut child) = hidden_std_command("flac")
        .args([
            "-s",
            "-d",
            "-c",
            "--force-raw-format",
            "--endian=little",
            "--sign=signed",
        ])
        .arg(flac_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        match measure_pcm_stream(&mut child) {
            Ok((md5, pcm_bytes)) => {
                if pcm_bytes > 0 || stored_total_samples == 0 {
                    return Ok((md5, pcm_bytes / bytes_per_frame));
                }
            }
            Err(e) => {
                debug!(
                    "flac CLI PCM measurement failed ({}); trying ffmpeg fallback",
                    e
                );
            }
        }
    }

    // 2. Fallback to the `ffmpeg` decoder with the exact PCM format.
    let pcm_format = match bits_per_sample {
        1..=8 => "s8",
        9..=16 => "s16le",
        17..=24 => "s24le",
        25..=32 => "s32le",
        other => {
            return Err(format!(
                "Unsupported bits_per_sample for PCM measurement: {}",
                other
            ))
        }
    };

    let mut child = hidden_std_command("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(flac_path)
        .args(["-f", pcm_format, "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn ffmpeg for PCM measurement: {}", e))?;

    let (md5, pcm_bytes) = measure_pcm_stream(&mut child)?;
    if pcm_bytes == 0 && stored_total_samples > 0 {
        return Err("ffmpeg failed to decode PCM stream (0 bytes decoded)".to_string());
    }

    Ok((md5, pcm_bytes / bytes_per_frame))
}

/// Patches STREAMINFO `total_samples` and MD5 in a FLAC file (TASK-76).
///
/// Uses a fast in-place byte patch when the file uses the standard FLAC layout
/// (fLaC magic + 34-byte STREAMINFO first block); falls back to a metaflac full
/// metadata rewrite otherwise. Returns the patch mode used.
fn patch_flac_streaminfo_fields(
    flac_path: &Path,
    total_samples: u64,
    md5: [u8; 16],
) -> Result<&'static str, String> {
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(flac_path)
    {
        use std::io::{Read, Seek, SeekFrom, Write};

        let mut header = [0u8; 8];
        if file.read_exact(&mut header).is_ok() {
            let is_streaminfo_first = &header[0..4] == b"fLaC" && (header[4] & 0x7F) == 0;
            let block_len =
                ((header[5] as u32) << 16) | ((header[6] as u32) << 8) | (header[7] as u32);
            if is_streaminfo_first && block_len == 34 {
                // STREAMINFO body starts at file offset 8. The 64-bit big-endian field at
                // body offset 10..18 (file offset 18..26) packs:
                //   sample_rate (20 bits) | channels (3) | bps (5) | total_samples (36).
                // Preserve the top 28 bits and rewrite the low 36-bit sample count,
                // then overwrite the MD5 signature at file offset 26..42.
                let mut field = [0u8; 8];
                if file.seek(SeekFrom::Start(18)).is_ok() && file.read_exact(&mut field).is_ok() {
                    let current = u64::from_be_bytes(field);
                    let preserved = current & !0x0F_FFFF_FFFF; // clear low 36 bits
                    let updated = preserved | (total_samples & 0x0F_FFFF_FFFF);
                    if file.seek(SeekFrom::Start(18)).is_ok()
                        && file.write_all(&updated.to_be_bytes()).is_ok()
                        && file.seek(SeekFrom::Start(26)).is_ok()
                        && file.write_all(&md5).is_ok()
                    {
                        let _ = file.flush();
                        return Ok("in_place");
                    }
                }
            }
        }
    }

    // Fallback: full metadata rewrite via metaflac.
    let mut tag = metaflac::Tag::read_from_path(flac_path)
        .map_err(|e| format!("Failed to read FLAC tags for STREAMINFO patch: {}", e))?;
    let mut si = tag
        .get_streaminfo()
        .cloned()
        .ok_or_else(|| format!("FLAC file missing STREAMINFO block: {:?}", flac_path))?;
    si.total_samples = total_samples;
    si.md5 = md5.to_vec();
    tag.set_streaminfo(si);
    tag.write_to_path(flac_path)
        .map_err(|e| format!("Failed to write patched STREAMINFO: {}", e))?;
    Ok("metaflac_rewrite")
}

/// Finalizes STREAMINFO after a lossless stream-copy remux (TASK-76).
///
/// `ffmpeg -c copy` remuxing carries over the SOURCE STREAMINFO header, leaving a
/// stale `total_samples` and a stale (now wrong) MD5 signature in the trimmed file.
/// This recomputes both fields from a full decode pass and patches them in place.
/// The decode pass doubles as an integrity verification: on decode failure this
/// function errors and the caller must keep the original (untrimmed) file.
pub fn finalize_flac_streaminfo_after_remux(
    flac_path: &Path,
) -> Result<FlacStreaminfoFinalization, String> {
    let (bits_per_sample, num_channels) = if let Ok(tag) = metaflac::Tag::read_from_path(flac_path)
    {
        if let Some(si) = tag.get_streaminfo() {
            (si.bits_per_sample as u32, si.num_channels as u32)
        } else {
            return Err(format!(
                "FLAC file missing STREAMINFO block: {:?}",
                flac_path
            ));
        }
    } else {
        return Err(format!("Failed to read FLAC STREAMINFO: {:?}", flac_path));
    };

    if bits_per_sample == 0 || num_channels == 0 {
        return Err(format!(
            "Invalid STREAMINFO (bps={}, channels={}) for {:?}",
            bits_per_sample, num_channels, flac_path
        ));
    }

    // `compute_pcm_stream_md5_and_sample_count` already returns the true sample count
    // derived from the decoded PCM byte count and the STREAMINFO sample geometry.
    let (md5, total_samples) = compute_pcm_stream_md5_and_sample_count(flac_path)?;

    let patch_mode = patch_flac_streaminfo_fields(flac_path, total_samples, md5)?;
    let md5_hex = md5.iter().map(|b| format!("{:02x}", b)).collect::<String>();
    info!(
        path = %flac_path.display(),
        total_samples,
        md5 = %md5_hex,
        patch_mode,
        "Finalized STREAMINFO after stream-copy remux"
    );
    Ok(FlacStreaminfoFinalization {
        total_samples,
        md5_hex,
        patch_mode: patch_mode.to_string(),
    })
}

/// Sufijo de los ficheros temporales del recorte de silencio. Un crash durante
/// el recorte los deja huérfanos junto al FLAC final (#848).
pub const SILENCE_TRIM_TMP_SUFFIX: &str = ".silencetrim.tmp.flac";

/// Performs a lossless FLAC lead-in/lead-out trim via stream-copy remux (TASK-76).
///
/// Copies the FLAC frames covering `[start_seconds, end_seconds)` verbatim into a
/// sibling temp file: no decode/re-encode occurs, so the retained audio is bit-identical
/// to the source. Boundary accuracy is FLAC frame granular (~4096 samples); callers keep
/// an edge guard (see services::silence_trimmer) so real audio is never clipped.
///
/// Metadata blocks are intentionally NOT copied (`-map_metadata -1`): callers must
/// restore them with `restore_flac_metadata_blocks` and then fix the stale STREAMINFO
/// with `finalize_flac_streaminfo_after_remux`. Returns the temp file path; the caller
/// is responsible for promoting (rename) or removing it.
pub fn trim_flac_stream_copy(
    input_path: &Path,
    start_seconds: Option<f64>,
    end_seconds: Option<f64>,
) -> Result<std::path::PathBuf, String> {
    let parent = input_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| format!("FLAC trim input has no parent directory: {:?}", input_path))?;
    let file_stem = input_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("FLAC trim input has invalid file name: {:?}", input_path))?;

    let tmp_path = parent.join(format!("{}{}", file_stem, SILENCE_TRIM_TMP_SUFFIX));
    let _ = std::fs::remove_file(&tmp_path);

    let mut cmd = hidden_std_command("ffmpeg");
    cmd.args(["-v", "error", "-y", "-i"]).arg(input_path);
    if let Some(ss) = start_seconds {
        cmd.args(["-ss", &format!("{:.6}", ss.max(0.0))]);
    }
    if let Some(to) = end_seconds {
        cmd.args(["-to", &format!("{:.6}", to.max(0.0))]);
    }
    cmd.args([
        "-map",
        "0:a:0",
        "-c",
        "copy",
        "-map_metadata",
        "-1",
        "-map_chapters",
        "-1",
        "-f",
        "flac",
    ]);
    cmd.arg(&tmp_path);

    let output = cmd
        .output()
        .map_err(|e| format!("Failed to spawn ffmpeg for FLAC stream-copy trim: {}", e))?;

    if !output.status.success() {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "ffmpeg FLAC stream-copy trim failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }

    let tmp_size = std::fs::metadata(&tmp_path).map(|m| m.len()).unwrap_or(0);
    if tmp_size == 0 {
        let _ = std::fs::remove_file(&tmp_path);
        return Err("ffmpeg FLAC stream-copy trim produced an empty file".to_string());
    }

    debug!(
        input = %input_path.display(),
        tmp = %tmp_path.display(),
        start = ?start_seconds,
        end = ?end_seconds,
        "FLAC stream-copy trim remux completed"
    );
    Ok(tmp_path)
}

/// Restores VorbisComment / PICTURE / other metadata blocks from a source FLAC onto a
/// remuxed (trimmed) FLAC, preserving the trimmed file's fresh STREAMINFO (TASK-76).
///
/// Restored: VORBIS_COMMENT (all tags written by the download pipeline), PICTURE
/// (CoverFront animated WebP 0x03 and friends), APPLICATION and UNKNOWN blocks.
/// Dropped: the source STREAMINFO (stale sample count/MD5 — the remuxed one is kept),
/// SEEKTABLE (frame offsets of the untrimmed stream), PADDING (rewritten) and CUESHEET
/// (absolute sample positions invalidated by the trim).
///
/// Returns the number of restored metadata blocks.
pub fn restore_flac_metadata_blocks(
    trimmed_path: &Path,
    source_path: &Path,
) -> Result<usize, String> {
    let source_tag = metaflac::Tag::read_from_path(source_path)
        .map_err(|e| format!("Failed to read source FLAC metadata for restore: {}", e))?;
    let mut target_tag = metaflac::Tag::read_from_path(trimmed_path)
        .map_err(|e| format!("Failed to read trimmed FLAC metadata for restore: {}", e))?;

    // Drop the remuxer's own (vendor-only) VorbisComment and any picture blocks so the
    // restored ones are the only instances — `vorbis_comments()` / `pictures()` read the
    // FIRST matching block.
    target_tag.remove_blocks(metaflac::block::BlockType::VorbisComment);
    target_tag.remove_blocks(metaflac::block::BlockType::Picture);

    let mut restored = 0usize;
    for block in source_tag.blocks() {
        match block {
            metaflac::Block::VorbisComment(_)
            | metaflac::Block::Picture(_)
            | metaflac::Block::Application(_)
            | metaflac::Block::Unknown(_) => {
                target_tag.push_block(block.clone());
                restored += 1;
            }
            metaflac::Block::StreamInfo(_)
            | metaflac::Block::SeekTable(_)
            | metaflac::Block::Padding(_)
            | metaflac::Block::CueSheet(_) => {
                // Intentionally not restored (see doc comment).
            }
        }
    }

    target_tag
        .save()
        .map_err(|e| format!("Failed to write restored FLAC metadata: {}", e))?;
    Ok(restored)
}

/// Reads FLAC tags and StreamInfo from an audio file into a structured `FlacMetadata`.
/// F-01/F-02: Local library scanning and metadata extraction.
pub fn read_flac_metadata(file_path: &Path) -> Result<FlacMetadata, String> {
    if !file_path.is_file() {
        return Err(format!("File does not exist: {:?}", file_path));
    }
    let tag = metaflac::Tag::read_from_path(file_path)
        .map_err(|e| format!("Failed to read FLAC metadata from {:?}: {}", file_path, e))?;

    let mut meta = FlacMetadata::default();

    if let Some(streaminfo) = tag.get_streaminfo() {
        if streaminfo.sample_rate > 0 {
            meta.sample_rate = Some(streaminfo.sample_rate as f64);
        }
        if streaminfo.bits_per_sample > 0 {
            meta.bit_depth = Some(streaminfo.bits_per_sample as i32);
        }
    }

    if let Some(vorbis) = tag.vorbis_comments() {
        let get_first = |keys: &[&str]| -> Option<String> {
            for &k in keys {
                if let Some(vals) = vorbis.get(k) {
                    if let Some(v) = vals.first() {
                        let trimmed = v.trim();
                        if !trimmed.is_empty() {
                            return Some(trimmed.to_string());
                        }
                    }
                }
            }
            None
        };

        if let Some(t) = get_first(&["TITLE"]) {
            meta.title = t;
        }
        if let Some(a) = get_first(&["ARTIST"]) {
            meta.artist = a;
        }
        if let Some(alb) = get_first(&["ALBUM"]) {
            meta.album = alb;
        }
        meta.album_artist = get_first(&["ALBUMARTIST", "ALBUM ARTIST"]);
        meta.composer = get_first(&["COMPOSER"]);
        meta.performers = get_first(&["PERFORMER"]);
        meta.genre = get_first(&["GENRE"]);
        meta.isrc = get_first(&["ISRC"]);
        meta.release_year =
            get_first(&["DATE", "YEAR"]).map(|d| if d.len() >= 4 { d[..4].to_string() } else { d });
        meta.release_date = get_first(&["DATE", "ORIGINALDATE", "YEAR"]);
        meta.musicbrainz_track_id = get_first(&["MUSICBRAINZ_TRACKID", "MUSICBRAINZ_RECORDINGID"]);
        meta.musicbrainz_artist_id = get_first(&["MUSICBRAINZ_ARTISTID"]);
        meta.musicbrainz_album_id = get_first(&["MUSICBRAINZ_ALBUMID"]);
        meta.initial_key = get_first(&["INITIALKEY", "KEY"]);
        meta.comment = get_first(&["COMMENT", "DESCRIPTION"]);
        meta.lyrics_lrc = get_first(&["LYRICS", "UNSYNCEDLYRICS"]);

        if let Some(tn) = get_first(&["TRACKNUMBER"]) {
            let part = tn.split('/').next().unwrap_or(&tn);
            if let Ok(num) = part.parse::<u32>() {
                meta.track_number = num;
            }
        }
        if let Some(tt) = get_first(&["TRACKTOTAL", "TOTALTRACKS"]) {
            if let Ok(num) = tt.parse::<u32>() {
                meta.track_total = num;
            }
        }
        if let Some(dn) = get_first(&["DISCNUMBER"]) {
            let part = dn.split('/').next().unwrap_or(&dn);
            if let Ok(num) = part.parse::<u32>() {
                meta.disc_number = num;
            }
        }
        if let Some(dt) = get_first(&["DISCTOTAL", "TOTALDISCS"]) {
            if let Ok(num) = dt.parse::<u32>() {
                meta.disc_total = num;
                meta.total_discs = Some(num);
            }
        }
        if let Some(bpm_str) = get_first(&["BPM", "TEMPO", "TBPM"]) {
            if let Ok(bpm) = bpm_str.parse::<f64>() {
                meta.bpm = Some(bpm.round() as u32);
            }
        }
        if let Some(exp_str) = get_first(&["EXPLICIT"]) {
            meta.explicit = Some(exp_str == "1" || exp_str.eq_ignore_ascii_case("true"));
        }
        if let Some(comp_str) = get_first(&["COMPILATION"]) {
            meta.compilation = Some(comp_str == "1" || comp_str.eq_ignore_ascii_case("true"));
        }
    }

    // Cover art extraction
    if let Some(pic) = tag.pictures().next() {
        meta.cover_data = Some(pic.data.clone());
    }

    // Fallbacks if title or artist are missing
    if meta.title.is_empty() {
        if let Some(stem) = file_path.file_stem().and_then(|s| s.to_str()) {
            meta.title = stem.to_string();
        }
    }
    if meta.artist.is_empty() {
        meta.artist = "Unknown Artist".to_string();
    }
    if meta.album.is_empty() {
        meta.album = "Unknown Album".to_string();
    }

    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    struct TestFlacFile {
        path: PathBuf,
    }

    impl Drop for TestFlacFile {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }

    /// A file whose writes go nowhere: `fails` decides whether they say so.
    struct UnwritableFlac {
        content: std::io::Cursor<Vec<u8>>,
        fails: bool,
    }

    impl std::io::Read for UnwritableFlac {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.content.read(buf)
        }
    }

    impl std::io::Seek for UnwritableFlac {
        fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
            self.content.seek(to)
        }
    }

    impl std::io::Write for UnwritableFlac {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.fails {
                return Err(std::io::Error::other("disk error"));
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn flac_header(md5: [u8; 16]) -> Vec<u8> {
        let mut header = b"fLaC\x80\x00\x00\x22".to_vec();
        header.resize(26, 0);
        header.extend_from_slice(&md5);
        header
    }

    /// #660 (F5): the restore is written, or its failure reaches the caller.
    #[test]
    fn a_signature_that_cannot_be_restored_is_an_error() {
        let original = [7u8; 16];

        let mut healthy = std::io::Cursor::new(flac_header([0; 16]));
        ensure_streaminfo_md5(&mut healthy, &original).unwrap();
        assert_eq!(healthy.into_inner(), flac_header(original));

        for (fails, cause) in [(true, "disk error"), (false, "read back")] {
            let mut file = UnwritableFlac {
                content: std::io::Cursor::new(flac_header([0; 16])),
                fails,
            };
            let error = ensure_streaminfo_md5(&mut file, &original).unwrap_err();
            assert!(error.to_string().contains(cause), "{error}");
        }

        let mut truncated = std::io::Cursor::new(b"fLaC".to_vec());
        assert!(ensure_streaminfo_md5(&mut truncated, &original).is_err());
    }

    fn create_test_flac_file() -> TestFlacFile {
        // Created exclusively under a random name: a name built from the clock
        // let two tests running at once share (and delete) the same file.
        let path = tempfile::Builder::new()
            .prefix("test_flac_writer_")
            .suffix(".flac")
            .tempfile()
            .expect("Failed to create a temporary FLAC file")
            .into_temp_path()
            .keep()
            .expect("Failed to keep the temporary FLAC file");
        let mut flac_bytes = Vec::new();
        flac_bytes.extend_from_slice(b"fLaC");
        flac_bytes.extend_from_slice(&[
            0x80, 0x00, 0x00, 0x22, // Last metadata block (STREAMINFO), length 34
            0x10, 0x00, 0x10, 0x00, // min/max block size
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // min/max frame size
            0x0A, 0xC4, 0x42, 0xF0, // 44.1kHz, 2 channels, 16 bits, 0 samples
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        ]);
        std::fs::write(&path, &flac_bytes).expect("Failed to write initial FLAC bytes");
        TestFlacFile { path }
    }

    /// Minimal valid animated WebP container (16x16 canvas) with a chosen ANMF
    /// payload length, used to exercise the #623 opt-in embed without a decoder.
    fn animated_webp_with_payload(payload_len: usize) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(b"WEBP");
        data.extend_from_slice(b"VP8X");
        data.extend_from_slice(&10u32.to_le_bytes());
        data.push(0x02); // animation bit
        data.extend_from_slice(&[0, 0, 0]);
        data.extend_from_slice(&[0x0F, 0x00, 0x00]); // canvas width 16
        data.extend_from_slice(&[0x0F, 0x00, 0x00]); // canvas height 16
        data.extend_from_slice(b"ANMF");
        data.extend_from_slice(&(payload_len as u32).to_le_bytes());
        // Frame header of 16 bytes + a VP8L sub-chunk that fills the rest (>= 24 bytes).
        let mut frame = vec![0u8; payload_len];
        if payload_len >= 24 {
            frame[16..20].copy_from_slice(b"VP8L");
            frame[20..24].copy_from_slice(&((payload_len - 24) as u32).to_le_bytes());
        }
        data.extend_from_slice(&frame);
        data
    }

    fn tiny_jpeg() -> Vec<u8> {
        vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x00, 0x00, 0x00]
    }

    #[test]
    fn setting_off_keeps_the_static_jpeg_contract() {
        let pic = prepare_flac_picture_with_options(&tiny_jpeg(), false).unwrap();
        assert_eq!(pic.mime_type, "image/jpeg");
        assert!(pic.data.len() <= MAX_EMBEDDED_PICTURE_BYTES);

        let animated = animated_webp_with_payload(3_500_000);
        match prepare_flac_picture_with_options(&animated, false) {
            Ok(converted) => {
                assert_ne!(converted.mime_type, "image/webp");
                assert!(converted.data.len() <= MAX_EMBEDDED_PICTURE_BYTES);
            }
            Err(err) => assert!(
                err.to_lowercase().contains("ffmpeg"),
                "animated cover with opt-in off must only fail if ffmpeg is missing: {err}"
            ),
        }
    }

    /// #623: a 3.5 MB animated WebP is embedded verbatim as the single CoverFront
    /// `image/webp` block with the real canvas dimensions.
    #[test]
    fn animated_cover_is_embedded_verbatim_when_opted_in() {
        let temp_file = create_test_flac_file();
        let animated = animated_webp_with_payload(3_500_000);
        let meta = FlacMetadata {
            title: "Animated".to_string(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            cover_data: Some(animated.clone()),
            embed_animated_cover: true,
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &meta).expect("apply_flac_tags failed");

        let tag = metaflac::Tag::read_from_path(&temp_file.path).unwrap();
        let pics: Vec<_> = tag.pictures().cloned().collect();
        assert_eq!(pics.len(), 1, "exactly one CoverFront block");
        assert_eq!(
            pics[0].picture_type,
            metaflac::block::PictureType::CoverFront
        );
        assert_eq!(pics[0].mime_type, "image/webp");
        assert_eq!((pics[0].width, pics[0].height), (16, 16));
        assert_eq!(pics[0].data, animated, "payload must be byte-identical");
    }

    /// #623: re-tagging with a static cover and the setting OFF preserves an
    /// already embedded 3.5 MB animated CoverFront (exceeding the legacy 1 MB ceiling).
    #[test]
    fn retag_with_static_cover_preserves_the_animated_embed() {
        let temp_file = create_test_flac_file();
        let animated = animated_webp_with_payload(3_500_000);
        apply_flac_tags(
            &temp_file.path,
            &FlacMetadata {
                cover_data: Some(animated.clone()),
                embed_animated_cover: true,
                ..Default::default()
            },
        )
        .unwrap();

        apply_flac_tags(
            &temp_file.path,
            &FlacMetadata {
                cover_data: Some(tiny_jpeg()),
                embed_animated_cover: false,
                ..Default::default()
            },
        )
        .unwrap();

        let tag = metaflac::Tag::read_from_path(&temp_file.path).unwrap();
        let pics: Vec<_> = tag.pictures().cloned().collect();
        assert_eq!(pics.len(), 1);
        assert_eq!(pics[0].mime_type, "image/webp");
        assert_eq!(pics[0].data, animated);
    }

    /// #623: the sanitizer leaves a valid 3.5 MB animated WebP CoverFront untouched.
    #[test]
    fn sanitizer_preserves_a_valid_animated_cover() {
        let temp_file = create_test_flac_file();
        let animated = animated_webp_with_payload(3_500_000);
        apply_flac_tags(
            &temp_file.path,
            &FlacMetadata {
                cover_data: Some(animated.clone()),
                embed_animated_cover: true,
                ..Default::default()
            },
        )
        .unwrap();

        let report = sanitize_flac_pictures(&temp_file.path).unwrap();
        assert!(!report.modified, "valid animated cover is not a violation");
        let tag = metaflac::Tag::read_from_path(&temp_file.path).unwrap();
        let pics: Vec<_> = tag.pictures().cloned().collect();
        assert_eq!(pics.len(), 1);
        assert_eq!(pics[0].mime_type, "image/webp");
        assert_eq!(pics[0].data, animated);
    }

    /// #623: an animated cover above the 8 MB opt-in ceiling is never embedded as
    /// WebP; it falls back to the static path (or fails only if ffmpeg is absent).
    #[test]
    fn oversized_animated_cover_is_never_embedded_as_webp() {
        let oversized = animated_webp_with_payload(MAX_EMBEDDED_ANIMATED_WEBP_BYTES);
        assert!(oversized.len() > MAX_EMBEDDED_ANIMATED_WEBP_BYTES);
        match prepare_flac_picture_with_options(&oversized, true) {
            Ok(pic) => {
                assert_ne!(pic.mime_type, "image/webp");
                assert!(pic.data.len() <= MAX_EMBEDDED_PICTURE_BYTES);
            }
            Err(err) => assert!(
                err.to_lowercase().contains("ffmpeg"),
                "oversized animated cover must not fail for another reason: {err}"
            ),
        }
    }

    #[test]
    fn test_explicit_tag_written_only_when_true() {
        let cases: [(Option<bool>, Option<&str>); 3] =
            [(None, None), (Some(false), None), (Some(true), Some("1"))];

        for (explicit, expected) in cases {
            let temp_file = create_test_flac_file();
            let path = &temp_file.path;

            let meta = FlacMetadata {
                title: "Track".to_string(),
                artist: "Artist".to_string(),
                album: "Album".to_string(),
                explicit,
                ..Default::default()
            };
            apply_flac_tags(path, &meta).expect("apply_flac_tags failed");

            let read_tag = metaflac::Tag::read_from_path(path).expect("Failed to read FLAC tag");
            let comments = read_tag.vorbis_comments().expect("No vorbis comments");
            match expected {
                None => assert!(
                    comments.get("EXPLICIT").is_none(),
                    "EXPLICIT tag should be omitted when explicit == {explicit:?}"
                ),
                Some(value) => assert_eq!(
                    comments.get("EXPLICIT"),
                    Some(&vec![value.to_string()]),
                    "EXPLICIT tag should be written when explicit == {explicit:?}"
                ),
            }
        }
    }

    #[test]
    fn test_work_tag_whitespace_omitted() {
        let temp_file = create_test_flac_file();
        let path = &temp_file.path;

        let meta_empty_work = FlacMetadata {
            title: "Non-classical Track".to_string(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            work: Some("   ".to_string()),
            ..Default::default()
        };
        apply_flac_tags(path, &meta_empty_work).expect("apply_flac_tags failed");

        let read_tag = metaflac::Tag::read_from_path(path).expect("Failed to read FLAC tag");
        let comments = read_tag.vorbis_comments().expect("No vorbis comments");
        assert!(
            comments.get("WORK").is_none(),
            "WORK tag should be omitted when string is empty or whitespace"
        );
    }

    #[test]
    fn test_catalog_number_and_original_date_written() {
        let temp_file = create_test_flac_file();
        let path = &temp_file.path;

        let meta = FlacMetadata {
            title: "Track".to_string(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            catalog_number: Some("CAT-12345".to_string()),
            original_date: Some("1973-03-01".to_string()),
            ..Default::default()
        };
        apply_flac_tags(path, &meta).expect("apply_flac_tags failed");

        let read_tag = metaflac::Tag::read_from_path(path).expect("Failed to read FLAC tag");
        let comments = read_tag.vorbis_comments().expect("No vorbis comments");
        assert_eq!(
            comments.get("CATALOGNUMBER"),
            Some(&vec!["CAT-12345".to_string()])
        );
        assert_eq!(
            comments.get("ORIGINALDATE"),
            Some(&vec!["1973-03-01".to_string()])
        );
    }

    /// LY-02: the derived UNSYNCEDLYRICS copy is the only thing that passes through
    /// the boundary header cleaner. LYRICS must stay byte-identical to the provider
    /// payload, and UltraStar-style `-` / `#` lines must survive the cleanup. A
    /// payload with no removable header keeps the plain timestamp stripping.
    #[test]
    fn test_apply_flac_tags_unsynced_lyrics_for_payloads() {
        let cases = [
            (
                "[ti:Song]\n[by:Someone]\n[00:10.00] First verse\n[00:20.00]- gap marker\n[00:30.00] #BPM: 120",
                "First verse\n- gap marker\n#BPM: 120",
            ),
            (
                "[00:10.00] First verse\n[00:20.00] Second verse",
                "First verse\nSecond verse",
            ),
        ];

        for (payload, expected_unsynced) in cases {
            let temp_file = create_test_flac_file();
            let path = &temp_file.path;

            let meta = FlacMetadata {
                title: "Track".to_string(),
                artist: "Artist".to_string(),
                album: "Album".to_string(),
                lyrics_lrc: Some(payload.to_string()),
                ..Default::default()
            };

            apply_flac_tags(path, &meta).expect("apply_flac_tags failed");

            let comments = metaflac::Tag::read_from_path(path)
                .expect("Failed to read FLAC tag")
                .vorbis_comments()
                .expect("No vorbis comments")
                .clone();

            assert_eq!(
                comments.get("LYRICS").map(|v| v.as_slice()),
                Some([payload.to_string()].as_slice()),
                "LYRICS must preserve the synced original verbatim for {payload:?}"
            );
            assert_eq!(
                comments.get("UNSYNCEDLYRICS").map(|v| v.as_slice()),
                Some([expected_unsynced.to_string()].as_slice()),
                "UNSYNCEDLYRICS mismatch for {payload:?}"
            );
        }
    }

    #[test]
    fn test_apply_and_verify_flac_tags_full_roundtrip() {
        let temp_file = create_test_flac_file();
        let path = &temp_file.path;

        let meta = FlacMetadata {
            title: "Verified Track".to_string(),
            artist: "Verified Artist".to_string(),
            album: "Verified Album".to_string(),
            genre: Some("Rock".to_string()),
            style: Some("Hard Rock".to_string()),
            mood: Some("energetic".to_string()),
            bpm: Some(120),
            lyrics_lrc: Some("[00:10.00] Line 1\n[00:20.00] Line 2".to_string()),
            ..Default::default()
        };

        let ver =
            apply_and_verify_flac_tags(path, &meta).expect("apply_and_verify_flac_tags failed");

        assert!(ver.file_exists);
        assert!(ver.flac_valid);
        assert!(ver.tags_match);
        assert!(ver.bpm_present);
        assert!(ver.lyrics_present);
        assert!(ver.synced_lyrics_present);
        assert!(ver.unsynced_lyrics_present);
        assert!(ver.mismatches.is_empty());
    }

    /// #709: `apply_flac_tags` writes the explicit artist list plus the
    /// featured artist extracted from the title, so the verifier must compare
    /// against that same resolved list, not the raw list.
    #[test]
    fn issue_709_verification_accepts_featured_artist_from_title() {
        let temp_file = create_test_flac_file();
        let meta = FlacMetadata {
            title: "Song (feat. Guest)".to_string(),
            artist: "Lead".to_string(),
            artists: Some(vec!["Lead".to_string()]),
            album: "Album".to_string(),
            ..Default::default()
        };

        let verification = apply_and_verify_flac_tags(&temp_file.path, &meta)
            .expect("apply_and_verify_flac_tags failed");

        let read_tag = metaflac::Tag::read_from_path(&temp_file.path).expect("Failed to read FLAC");
        let comments = read_tag.vorbis_comments().expect("No vorbis comments");
        assert_eq!(
            comments.get("ARTIST"),
            Some(&vec!["Lead".to_string(), "Guest".to_string()]),
            "the writer adds the title feature to the explicit list"
        );
        assert!(
            verification.tags_match,
            "verifier rejects the writer's own ARTIST values: {:?}",
            verification.mismatches
        );
    }

    /// TASK-75: relational acoustic identifiers must survive the physical
    /// write/verify round-trip on FLAC — `ACOUSTID_ID`, `ACOUSTID_FINGERPRINT`
    /// and `MUSICBRAINZ_ARTISTID` Vorbis comments readable by Symfonium.
    #[test]
    fn test_acoustid_and_musicbrainz_artistid_roundtrip() {
        let temp_file = create_test_flac_file();
        let path = &temp_file.path;

        let meta = FlacMetadata {
            title: "Acoustic Identity Track".to_string(),
            artist: "Identity Artist".to_string(),
            album: "Identity Album".to_string(),
            musicbrainz_track_id: Some("11111111-2222-3333-4444-555555555555".to_string()),
            musicbrainz_artist_id: Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".to_string()),
            musicbrainz_album_id: Some("66666666-7777-8888-9999-000000000000".to_string()),
            acoustid_id: Some("0e0a8a5c-8d93-4ce5-8b0a-1f2e3d4c5b6a".to_string()),
            acoustid_fingerprint: Some("AQAA0bmSQIhQJEAiFBCSEceE5McJ8kieBE-OP9qBo0C0".to_string()),
            ..Default::default()
        };

        let ver =
            apply_and_verify_flac_tags(path, &meta).expect("apply_and_verify_flac_tags failed");
        assert!(ver.tags_match, "Tags must match: {:?}", ver.mismatches);

        let read_tag = metaflac::Tag::read_from_path(path).expect("Failed to read FLAC tag");
        let comments = read_tag.vorbis_comments().expect("No vorbis comments");

        assert_eq!(
            comments.get("ACOUSTID_ID"),
            Some(&vec!["0e0a8a5c-8d93-4ce5-8b0a-1f2e3d4c5b6a".to_string()]),
            "ACOUSTID_ID must be physically present for Symfonium smart radio"
        );
        assert_eq!(
            comments.get("ACOUSTID_FINGERPRINT"),
            Some(&vec![
                "AQAA0bmSQIhQJEAiFBCSEceE5McJ8kieBE-OP9qBo0C0".to_string()
            ])
        );
        assert_eq!(
            comments.get("MUSICBRAINZ_ARTISTID"),
            Some(&vec!["aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".to_string()]),
            "MUSICBRAINZ_ARTISTID must be physically present for MusicBrainz discography navigation"
        );
        assert_eq!(
            comments.get("MUSICBRAINZ_TRACKID"),
            Some(&vec!["11111111-2222-3333-4444-555555555555".to_string()])
        );
        assert_eq!(
            comments.get("MUSICBRAINZ_RELEASEID"),
            Some(&vec!["66666666-7777-8888-9999-000000000000".to_string()])
        );
    }

    #[test]
    fn test_multidisc_flac_tags_disctotal_totaldiscs_tracktotal() {
        let temp_file = create_test_flac_file();
        let path = &temp_file.path;

        let meta = FlacMetadata {
            title: "Disc 2 Track 3".to_string(),
            artist: "Multidisc Artist".to_string(),
            album: "Complete Anthology (Box Set)".to_string(),
            track_number: 3,
            track_total: 41,            // Total tracks in box set
            disc_track_total: Some(14), // Total tracks on Disc 2 specifically
            disc_number: 2,
            total_discs: Some(3), // 3-CD box set
            ..Default::default()
        };

        let ver =
            apply_and_verify_flac_tags(path, &meta).expect("apply_and_verify_flac_tags failed");
        assert!(ver.tags_match, "Tags must match: {:?}", ver.mismatches);

        let read_tag = metaflac::Tag::read_from_path(path).expect("Failed to read FLAC tag");
        let comments = read_tag.vorbis_comments().expect("No vorbis comments");

        assert_eq!(comments.get("DISCNUMBER"), Some(&vec!["2".to_string()]));
        assert_eq!(comments.get("DISCTOTAL"), Some(&vec!["3".to_string()]));
        assert_eq!(comments.get("TOTALDISCS"), Some(&vec!["3".to_string()]));
        assert_eq!(comments.get("TRACKNUMBER"), Some(&vec!["3".to_string()]));
        // TRACKTOTAL must reflect local disc total (14), NOT box set total (41)
        assert_eq!(comments.get("TRACKTOTAL"), Some(&vec!["14".to_string()]));
    }

    #[test]
    fn test_album_artist_and_compilation_tag_matrix() {
        // (album_artist, compilation, artist) -> (ALBUMARTIST, COMPILATION)
        let cases = [
            (
                None,
                Some(true),
                "Soloist Artist",
                "Various Artists",
                Some("1"),
            ),
            (
                Some("Various Artists"),
                Some(true),
                "Dick Dale",
                "Various Artists",
                Some("1"),
            ),
            (Some("Pink Floyd"), None, "Pink Floyd", "Pink Floyd", None),
        ];

        for (album_artist, compilation, artist, expected_album_artist, expected_compilation) in
            cases
        {
            let temp_file = create_test_flac_file();
            let path = &temp_file.path;

            let meta = FlacMetadata {
                title: "Track".to_string(),
                artist: artist.to_string(),
                album: "Album".to_string(),
                compilation,
                album_artist: album_artist.map(str::to_string),
                ..Default::default()
            };

            let ver =
                apply_and_verify_flac_tags(path, &meta).expect("apply_and_verify_flac_tags failed");
            assert!(ver.tags_match, "Tags must match: {:?}", ver.mismatches);

            let read_tag = metaflac::Tag::read_from_path(path).expect("Failed to read FLAC tag");
            let comments = read_tag.vorbis_comments().expect("No vorbis comments");

            assert_eq!(
                comments.get("ALBUMARTIST"),
                Some(&vec![expected_album_artist.to_string()]),
                "ALBUMARTIST mismatch for album_artist={album_artist:?} compilation={compilation:?}"
            );
            match expected_compilation {
                Some(value) => assert_eq!(
                    comments.get("COMPILATION"),
                    Some(&vec![value.to_string()]),
                    "COMPILATION mismatch for album_artist={album_artist:?} compilation={compilation:?}"
                ),
                None => assert!(
                    comments.get("COMPILATION").is_none(),
                    "COMPILATION tag must NOT be present on mono-artist album"
                ),
            }
            assert_eq!(
                comments.get("ARTIST"),
                Some(&vec![artist.to_string()]),
                "ARTIST must be preserved"
            );
        }
    }

    #[test]
    fn test_unify_album_compilation_metadata_by_artist_set() {
        // (artists, is_compilation) -> expected album_artist
        let cases: [(&[&str], bool, &str); 2] = [
            (&["Artist A", "Artist B"], true, "Various Artists"),
            (&["Solo Artist", "Solo Artist"], false, "Solo Artist"),
        ];

        for (artists, is_compilation, expected_album_artist) in cases {
            let mut tracks: Vec<FlacMetadata> = artists
                .iter()
                .enumerate()
                .map(|(i, artist)| FlacMetadata {
                    title: format!("Track {}", i + 1),
                    artist: artist.to_string(),
                    album: "Album".to_string(),
                    album_artist: None,
                    compilation: None,
                    ..Default::default()
                })
                .collect();

            assert_eq!(
                detect_album_is_compilation(&tracks),
                is_compilation,
                "detect_album_is_compilation mismatch for artists {artists:?}"
            );
            unify_album_compilation_metadata(&mut tracks, None);

            for t in &tracks {
                if is_compilation {
                    assert_eq!(t.compilation, Some(true));
                } else {
                    assert_ne!(t.compilation, Some(true));
                }
                assert_eq!(t.album_artist, Some(expected_album_artist.to_string()));
            }
        }
    }

    #[test]
    fn compilation_detection_and_unification_cover_each_trigger() {
        // Empty input: no compilation, and unification is a no-op.
        let empty: Vec<FlacMetadata> = Vec::new();
        assert!(!detect_album_is_compilation(&empty));
        let mut empty = empty;
        unify_album_compilation_metadata(&mut empty, None);

        // Explicit compilation flag.
        let flagged = vec![FlacMetadata {
            artist: "Solo".to_string(),
            compilation: Some(true),
            ..Default::default()
        }];
        assert!(detect_album_is_compilation(&flagged));

        // Various-artists album artist.
        let various = vec![FlacMetadata {
            artist: "Solo".to_string(),
            album_artist: Some("Various".to_string()),
            ..Default::default()
        }];
        assert!(detect_album_is_compilation(&various));

        // Release/media type marker.
        for meta in [
            FlacMetadata {
                artist: "Solo".to_string(),
                release_type: Some("Compilation".to_string()),
                ..Default::default()
            },
            FlacMetadata {
                artist: "Solo".to_string(),
                media_type: Some("Soundtrack".to_string()),
                ..Default::default()
            },
        ] {
            assert!(detect_album_is_compilation(std::slice::from_ref(&meta)));
        }

        // One distinct artist is not a compilation; two are.
        let mono = vec![FlacMetadata {
            artist: "Solo".to_string(),
            ..Default::default()
        }];
        assert!(!detect_album_is_compilation(&mono));
        let duo = vec![
            FlacMetadata {
                artist: "A".to_string(),
                ..Default::default()
            },
            FlacMetadata {
                artist: "B".to_string(),
                ..Default::default()
            },
        ];
        assert!(detect_album_is_compilation(&duo));

        // A valid, shared album artist survives even with an explicit override.
        let mut shared = vec![
            FlacMetadata {
                artist: "A".to_string(),
                album_artist: Some("Shared Compiler".to_string()),
                ..Default::default()
            },
            FlacMetadata {
                artist: "B".to_string(),
                album_artist: Some("Shared Compiler".to_string()),
                ..Default::default()
            },
        ];
        unify_album_compilation_metadata(&mut shared, Some("Override Artist"));
        for t in &shared {
            assert_eq!(t.compilation, Some(true));
            assert_eq!(t.album_artist.as_deref(), Some("Shared Compiler"));
        }

        // Missing album_artist is filled, and the explicit override wins.
        let mut missing = vec![
            FlacMetadata {
                artist: "X".to_string(),
                ..Default::default()
            },
            FlacMetadata {
                artist: "Y".to_string(),
                ..Default::default()
            },
        ];
        unify_album_compilation_metadata(&mut missing, Some("Various Artists"));
        for t in &missing {
            assert_eq!(t.album_artist.as_deref(), Some("Various Artists"));
        }

        // Mono-artist albums inherit the common artist when album_artist is absent.
        let mut mono = vec![FlacMetadata {
            artist: "Solo".to_string(),
            ..Default::default()
        }];
        unify_album_compilation_metadata(&mut mono, None);
        assert_eq!(mono[0].album_artist.as_deref(), Some("Solo"));
        assert_ne!(mono[0].compilation, Some(true));
    }

    /// A disc-local count wins over the release-wide one, but zero means
    /// "unknown", not "this disc has no tracks": it falls back instead.
    #[test]
    fn effective_totals_prefer_the_disc_values_and_treat_zero_as_unknown() {
        let local = FlacMetadata {
            track_total: 9,
            disc_track_total: Some(1),
            disc_total: 3,
            total_discs: Some(5),
            ..Default::default()
        };
        assert_eq!(
            (local.effective_track_total(), local.effective_disc_total()),
            (1, 5)
        );

        let zero_local = FlacMetadata {
            track_total: 9,
            disc_track_total: Some(0),
            disc_total: 3,
            total_discs: Some(0),
            ..Default::default()
        };
        assert_eq!(
            (
                zero_local.effective_track_total(),
                zero_local.effective_disc_total()
            ),
            (9, 3)
        );

        let empty = FlacMetadata::default();
        assert_eq!(
            (empty.effective_track_total(), empty.effective_disc_total()),
            (0, 0)
        );
    }

    #[test]
    fn resolve_flac_artists_dedupes_filters_and_splits() {
        let provided: Vec<String> = ["A", "a", "Unknown", " B "].map(String::from).to_vec();
        // Discrete list: trimmed, placeholders dropped, deduplicated without
        // regard to case (first spelling wins); the primary artist is not added.
        assert_eq!(
            resolve_flac_artists("Primary", Some(&provided), &[]),
            ["A", "B"]
        );
        // No list: the primary artist is split on ';' and its features extracted.
        assert_eq!(
            resolve_flac_artists("X; Y feat. Z", None, &[]),
            ["X", "Y", "Z"]
        );
        // Featured artists from the title come after the primary artist.
        assert_eq!(
            resolve_flac_artists("Solo", None, &["Guest".to_string()]),
            ["Solo", "Guest"]
        );
        assert!(resolve_flac_artists("Unknown", None, &[]).is_empty());
    }

    /// Compilation: the first real album artist found on the tracks becomes the
    /// compilation artist of every track whose album artist is a placeholder,
    /// missing, or just repeats its own artist. Mono-artist: an album artist
    /// already set is kept.
    #[test]
    fn unify_album_compilation_metadata_spreads_the_shared_album_artist() {
        let mut compilation = vec![
            FlacMetadata {
                artist: "A".to_string(),
                album_artist: Some("N/A".to_string()),
                ..Default::default()
            },
            FlacMetadata {
                artist: "B".to_string(),
                album_artist: Some("Label Mix".to_string()),
                ..Default::default()
            },
            FlacMetadata {
                artist: "C".to_string(),
                album_artist: Some("C".to_string()),
                ..Default::default()
            },
            FlacMetadata {
                artist: "D".to_string(),
                ..Default::default()
            },
        ];
        unify_album_compilation_metadata(&mut compilation, None);
        for t in &compilation {
            assert_eq!(t.album_artist.as_deref(), Some("Label Mix"), "{}", t.artist);
            assert_eq!(t.compilation, Some(true), "{}", t.artist);
        }

        let mut mono = vec![FlacMetadata {
            artist: "Solo".to_string(),
            album_artist: Some("Solo & Friends".to_string()),
            ..Default::default()
        }];
        unify_album_compilation_metadata(&mut mono, None);
        assert_eq!(mono[0].album_artist.as_deref(), Some("Solo & Friends"));
    }

    /// Vorbis comments the writer does not manage survive a retag by default and
    /// are stripped when `preserve_custom_tags` is off; the managed set is
    /// written either way.
    #[test]
    fn custom_vorbis_comments_survive_only_when_preserved() {
        for preserve_custom_tags in [true, false] {
            let temp_file = create_test_flac_file();
            let mut tag = metaflac::Tag::read_from_path(&temp_file.path).unwrap();
            tag.vorbis_comments_mut().set("MY_RATING", vec!["5"]);
            tag.write_to_path(&temp_file.path).unwrap();

            let meta = FlacMetadata {
                title: "Track".to_string(),
                artist: "Artist".to_string(),
                album: "Album".to_string(),
                ..Default::default()
            };
            let options = TagWriteOptions {
                preserve_custom_tags,
            };
            apply_flac_tags_with_options(&temp_file.path, &meta, &options).unwrap();

            let tag = metaflac::Tag::read_from_path(&temp_file.path).unwrap();
            let comments = tag.vorbis_comments().expect("vorbis comments");
            assert_eq!(
                comments.get("MY_RATING").is_some(),
                preserve_custom_tags,
                "preserve_custom_tags = {preserve_custom_tags}"
            );
            assert_eq!(comments.get("TITLE"), Some(&vec!["Track".to_string()]));
        }
    }

    /// Values of one Vorbis comment key, as a reader of the file sees them.
    fn vorbis_values(path: &Path, key: &str) -> Option<Vec<String>> {
        let tag = metaflac::Tag::read_from_path(path).unwrap();
        tag.vorbis_comments().and_then(|c| c.get(key).cloned())
    }

    const QOBUZ_CREDITS: &str = "Ana Prueba, MainArtist, Composer, Producer - \
        Beto Ejemplo, MixingEngineer, MasteringEngineer - \
        Carla Muestra, Lyricist - \
        Dario Falso, Guitar, Vocals - \
        Elena Nadie, Arranger";

    fn strs(values: &[&str]) -> Option<Vec<String>> {
        Some(values.iter().map(|v| v.to_string()).collect())
    }

    /// #851: la cadena de Qobuz se reparte en etiquetas por rol y `PERFORMER`
    /// deja de ser la cadena cruda.
    #[test]
    fn credit_string_is_written_as_per_role_tags() {
        let temp_file = create_test_flac_file();
        let meta = FlacMetadata {
            title: "Song".to_string(),
            artist: "Ana Prueba".to_string(),
            performers: Some(QOBUZ_CREDITS.to_string()),
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &meta).unwrap();

        let path = &temp_file.path;
        assert_eq!(vorbis_values(path, "PRODUCER"), strs(&["Ana Prueba"]));
        assert_eq!(vorbis_values(path, "MIXER"), strs(&["Beto Ejemplo"]));
        assert_eq!(vorbis_values(path, "ENGINEER"), strs(&["Beto Ejemplo"]));
        assert_eq!(vorbis_values(path, "LYRICIST"), strs(&["Carla Muestra"]));
        assert_eq!(vorbis_values(path, "ARRANGER"), strs(&["Elena Nadie"]));
        assert_eq!(
            vorbis_values(path, "PERFORMER"),
            strs(&["Dario Falso (guitar)", "Dario Falso (vocals)"]),
            "PERFORMER carries `Name (instrument)`, never the raw provider string"
        );
        assert_eq!(vorbis_values(path, "CONDUCTOR"), None);
        assert_eq!(vorbis_values(path, "REMIXER"), None);
    }

    /// `COMPOSER` solo lo da el compositor del proveedor (lo gobierna
    /// `write_work_composer`); la cadena de créditos no lo escribe.
    #[test]
    fn composer_comes_only_from_the_provider_composer() {
        let credits_only = create_test_flac_file();
        let meta = FlacMetadata {
            title: "Song".to_string(),
            artist: "Ana Prueba".to_string(),
            performers: Some(QOBUZ_CREDITS.to_string()),
            ..Default::default()
        };
        apply_flac_tags(&credits_only.path, &meta).unwrap();
        assert_eq!(vorbis_values(&credits_only.path, "COMPOSER"), None);

        let with_composer = create_test_flac_file();
        let meta = FlacMetadata {
            composer: Some("Fulano Autor".to_string()),
            ..meta
        };
        apply_flac_tags(&with_composer.path, &meta).unwrap();
        assert_eq!(
            vorbis_values(&with_composer.path, "COMPOSER"),
            strs(&["Fulano Autor"])
        );
    }

    /// Re-etiquetar con otros créditos sustituye las etiquetas por rol; no
    /// deja las del reparto anterior.
    #[test]
    fn retagging_replaces_the_previous_role_tags() {
        let temp_file = create_test_flac_file();
        let first = FlacMetadata {
            title: "Song".to_string(),
            artist: "Ana Prueba".to_string(),
            performers: Some(QOBUZ_CREDITS.to_string()),
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &first).unwrap();

        let second = FlacMetadata {
            performers: Some("Gael Otro, Producer - Hugo Tercero, Conductor".to_string()),
            ..first
        };
        apply_flac_tags(&temp_file.path, &second).unwrap();

        let path = &temp_file.path;
        assert_eq!(vorbis_values(path, "PRODUCER"), strs(&["Gael Otro"]));
        assert_eq!(vorbis_values(path, "CONDUCTOR"), strs(&["Hugo Tercero"]));
        for stale in ["MIXER", "ENGINEER", "LYRICIST", "ARRANGER", "PERFORMER"] {
            assert_eq!(vorbis_values(path, stale), None, "{stale} must not survive");
        }
    }

    /// Las claves de rol son del escritor: el re-etiquetado las gestiona.
    #[test]
    fn role_keys_are_managed_tags() {
        for key in [
            "PRODUCER",
            "MIXER",
            "ENGINEER",
            "LYRICIST",
            "ARRANGER",
            "CONDUCTOR",
            "REMIXER",
        ] {
            assert!(MANAGED_VORBIS_KEYS.contains(&key), "{key} must be managed");
        }
        for key in syncify_core_domain::CREDIT_VORBIS_KEYS {
            assert!(MANAGED_VORBIS_KEYS.contains(key), "{key} must be managed");
        }
    }

    /// Una lista plana sin roles de autoría se sigue escribiendo cruda.
    #[test]
    fn a_flat_performer_list_is_still_written_verbatim() {
        let temp_file = create_test_flac_file();
        let meta = FlacMetadata {
            title: "Song".to_string(),
            artist: "Ana Prueba".to_string(),
            performers: Some("Ana Prueba, Beto Ejemplo".to_string()),
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &meta).unwrap();
        assert_eq!(
            vorbis_values(&temp_file.path, "PERFORMER"),
            strs(&["Ana Prueba, Beto Ejemplo"])
        );
        assert_eq!(vorbis_values(&temp_file.path, "PRODUCER"), None);
    }

    /// La verificación espera lo que el escritor escribió, no la cadena cruda.
    #[test]
    fn verification_accepts_the_per_role_credit_tags() {
        let temp_file = create_test_flac_file();
        let meta = FlacMetadata {
            title: "Song".to_string(),
            artist: "Ana Prueba".to_string(),
            performers: Some(QOBUZ_CREDITS.to_string()),
            ..Default::default()
        };
        let report = apply_and_verify_flac_tags(&temp_file.path, &meta).unwrap();
        assert!(report.tags_match, "mismatches: {:?}", report.mismatches);
    }

    /// #851: un aviso repetido («2020 Sello 2020 Sello») se escribe una vez.
    #[test]
    fn a_repeated_copyright_notice_is_written_once() {
        let temp_file = create_test_flac_file();
        let meta = FlacMetadata {
            title: "Song".to_string(),
            artist: "Ana Prueba".to_string(),
            copyright: Some("2020 Sello Ejemplo 2020 Sello Ejemplo".to_string()),
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &meta).unwrap();
        assert_eq!(
            vorbis_values(&temp_file.path, "COPYRIGHT"),
            strs(&["2020 Sello Ejemplo"])
        );
    }

    /// #851: `ARTISTS_TAGS` solo lleva lo que el llamador da como etiquetas del
    /// artista; el género va en `GENRE` y nunca se copia ahí.
    #[test]
    fn genre_is_not_written_to_artists_tags() {
        let temp_file = create_test_flac_file();
        let meta = FlacMetadata {
            title: "Song".to_string(),
            artist: "Ana Prueba".to_string(),
            genre: Some("Alternative; Indie".to_string()),
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &meta).unwrap();
        assert!(vorbis_values(&temp_file.path, "GENRE").is_some());
        assert_eq!(vorbis_values(&temp_file.path, "ARTISTS_TAGS"), None);
    }

    /// #875: el género localizado por la cuenta de Qobuz se escribe en su forma
    /// canónica en inglés, y el mismo género llegado en inglés no se duplica.
    #[test]
    fn localized_genres_are_written_in_their_english_form() {
        let temp_file = create_test_flac_file();
        let meta = FlacMetadata {
            title: "Song".to_string(),
            artist: "Ana Prueba".to_string(),
            genre: Some("Alternativa & Indie; Electrónica; Electronic".to_string()),
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &meta).unwrap();
        assert_eq!(
            vorbis_values(&temp_file.path, "GENRE"),
            Some(vec![
                "Alternative & Indie".to_string(),
                "Electronic".to_string()
            ])
        );

        // La verificación compara contra la misma forma canónica.
        let verified = verify_flac_tags(&temp_file.path, &meta).unwrap();
        assert!(verified.tags_match, "{:?}", verified.mismatches);
    }

    /// #875: `LANGUAGE` solo se escribe cuando el llamador lo conoce; sin valor
    /// no se inventa uno.
    #[test]
    fn language_is_written_only_when_known() {
        let temp_file = create_test_flac_file();
        let known = FlacMetadata {
            title: "Song".to_string(),
            artist: "Ana Prueba".to_string(),
            language: Some("es".to_string()),
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &known).unwrap();
        assert_eq!(
            vorbis_values(&temp_file.path, "LANGUAGE"),
            Some(vec!["Spanish".to_string()])
        );

        let unknown_file = create_test_flac_file();
        let unknown = FlacMetadata {
            title: "Song".to_string(),
            artist: "Ana Prueba".to_string(),
            ..Default::default()
        };
        apply_flac_tags(&unknown_file.path, &unknown).unwrap();
        assert_eq!(vorbis_values(&unknown_file.path, "LANGUAGE"), None);
    }

    /// A genre made only of terms the genre fusion rejects (moods here) is not
    /// lost: it is written as given, split on its separators.
    #[test]
    fn a_genre_the_fusion_rejects_entirely_is_kept_split() {
        let temp_file = create_test_flac_file();
        let meta = FlacMetadata {
            genre: Some("Energetic; Fun".to_string()),
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &meta).unwrap();
        assert_eq!(
            vorbis_values(&temp_file.path, "GENRE"),
            Some(vec!["Energetic".to_string(), "Fun".to_string()])
        );
    }

    /// Every non-blank text field lands under its Vorbis keys: titles lose the
    /// featured credit (which joins the artists), list fields are split and
    /// normalised by the genre fusion, and the rest is written verbatim.
    #[test]
    fn provided_text_fields_are_written_under_their_vorbis_keys() {
        let temp_file = create_test_flac_file();
        let meta = FlacMetadata {
            title: "Song (feat. Guest)".to_string(),
            artist: "Lead".to_string(),
            artists: Some(vec!["Lead".to_string(), "Second".to_string()]),
            genre: Some("electronic; techno".to_string()),
            style: Some("dream pop; shoegaze".to_string()),
            mood: Some("dreamy; nocturnal".to_string()),
            tags: Some("indie; synthwave".to_string()),
            artist_tags: Some(vec!["ambient".to_string()]),
            disc_subtitle: Some("Side B".to_string()),
            release_year: Some("1999".to_string()),
            release_date: Some("1999-03-01".to_string()),
            initial_key: Some("8A".to_string()),
            replaygain_track_gain: Some("-7.20 dB".to_string()),
            replaygain_track_peak: Some("0.988".to_string()),
            replaygain_album_gain: Some("-6.90 dB".to_string()),
            replaygain_album_peak: Some("0.999".to_string()),
            replaygain_reference_loudness: Some("89.0 dB".to_string()),
            r128_track_gain: Some("-512".to_string()),
            comment: Some("From the vinyl".to_string()),
            musicbrainz_albumartist_id: Some("aa-id".to_string()),
            musicbrainz_release_group_id: Some("rg-id".to_string()),
            musicbrainz_work_id: Some("work-id".to_string()),
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &meta).unwrap();

        let expected: &[(&str, &[&str])] = &[
            ("TITLE", &["Song"]),
            ("ARTIST", &["Lead", "Second", "Guest"]),
            ("GENRE", &["Electronic", "Techno"]),
            ("STYLE", &["Dream Pop", "Shoegaze"]),
            ("ALBUMSTYLE", &["Dream Pop", "Shoegaze"]),
            ("TRACKSTYLE", &["Dream Pop", "Shoegaze"]),
            ("MOOD", &["Dreamy", "Nocturnal"]),
            ("ALBUMMOOD", &["Dreamy", "Nocturnal"]),
            ("TRACKMOOD", &["Dreamy", "Nocturnal"]),
            ("TAGS", &["Indie", "Synthwave"]),
            ("ALBUMTAGS", &["Indie", "Synthwave"]),
            ("ARTISTS_TAGS", &["Ambient"]),
            ("DISCSUBTITLE", &["Side B"]),
            ("YEAR", &["1999"]),
            ("RELEASEDATE", &["1999-03-01"]),
            ("KEY", &["8A"]),
            ("INITIALKEY", &["8A"]),
            ("REPLAYGAIN_TRACK_GAIN", &["-7.20 dB"]),
            ("REPLAYGAIN_TRACK_PEAK", &["0.988"]),
            ("REPLAYGAIN_ALBUM_GAIN", &["-6.90 dB"]),
            ("REPLAYGAIN_ALBUM_PEAK", &["0.999"]),
            ("REPLAYGAIN_REFERENCE_LOUDNESS", &["89.0 dB"]),
            ("R128_TRACK_GAIN", &["-512"]),
            ("COMMENT", &["From the vinyl"]),
            ("MUSICBRAINZ_ALBUMARTISTID", &["aa-id"]),
            ("MUSICBRAINZ_RELEASEGROUPID", &["rg-id"]),
            ("MUSICBRAINZ_WORKID", &["work-id"]),
        ];
        for (key, values) in expected {
            assert_eq!(
                vorbis_values(&temp_file.path, key),
                Some(values.iter().map(|v| v.to_string()).collect()),
                "{key}"
            );
        }
    }

    /// Zero is "unknown" for every number, so nothing is written for it; a
    /// release with more than one disc and no disc number is tagged as disc 1.
    #[test]
    fn zero_numbers_are_omitted_and_multidisc_defaults_to_disc_one() {
        struct Case {
            track_number: u32,
            disc_number: u32,
            disc_total: u32,
            bpm: Option<u32>,
            expected: [(&'static str, Option<&'static str>); 5],
        }
        let cases = [
            Case {
                track_number: 0,
                disc_number: 0,
                disc_total: 0,
                bpm: Some(0),
                expected: [
                    ("TRACKNUMBER", None),
                    ("TRACKTOTAL", None),
                    ("DISCNUMBER", None),
                    ("DISCTOTAL", None),
                    ("BPM", None),
                ],
            },
            Case {
                track_number: 0,
                disc_number: 0,
                disc_total: 1,
                bpm: None,
                expected: [
                    ("TRACKNUMBER", None),
                    ("TRACKTOTAL", None),
                    ("DISCNUMBER", None),
                    ("DISCTOTAL", Some("1")),
                    ("BPM", None),
                ],
            },
            Case {
                track_number: 0,
                disc_number: 0,
                disc_total: 2,
                bpm: None,
                expected: [
                    ("TRACKNUMBER", None),
                    ("TRACKTOTAL", None),
                    ("DISCNUMBER", Some("1")),
                    ("DISCTOTAL", Some("2")),
                    ("BPM", None),
                ],
            },
            Case {
                track_number: 3,
                disc_number: 2,
                disc_total: 2,
                bpm: Some(128),
                expected: [
                    ("TRACKNUMBER", Some("3")),
                    ("TRACKTOTAL", None),
                    ("DISCNUMBER", Some("2")),
                    ("DISCTOTAL", Some("2")),
                    ("BPM", Some("128")),
                ],
            },
        ];
        for case in cases {
            let temp_file = create_test_flac_file();
            let meta = FlacMetadata {
                title: "Track".to_string(),
                track_number: case.track_number,
                disc_number: case.disc_number,
                disc_total: case.disc_total,
                bpm: case.bpm,
                ..Default::default()
            };
            apply_flac_tags(&temp_file.path, &meta).unwrap();
            for (key, expected) in case.expected {
                assert_eq!(
                    vorbis_values(&temp_file.path, key),
                    expected.map(|v| vec![v.to_string()]),
                    "{key} for track {} disc {}/{} bpm {:?}",
                    case.track_number,
                    case.disc_number,
                    case.disc_total,
                    case.bpm
                );
            }
        }
    }

    /// A static WebP (no animation bit) with a `width`×`height` canvas and
    /// exactly `len` bytes; the tail is an unknown RIFF chunk.
    fn static_webp(width: u32, height: u32, len: usize) -> Vec<u8> {
        let mut data = Vec::with_capacity(len);
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&((len - 8) as u32).to_le_bytes());
        data.extend_from_slice(b"WEBPVP8X");
        data.extend_from_slice(&10u32.to_le_bytes());
        data.extend_from_slice(&[0, 0, 0, 0]); // flags (no animation) + reserved
        data.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
        data.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
        data.extend_from_slice(b"JUNK");
        data.extend_from_slice(&((len - data.len() - 4) as u32).to_le_bytes());
        data.resize(len, 0);
        data
    }

    /// A PNG whose IHDR declares `width`×`height` RGB at 8 bits, padded with
    /// zeros to exactly `len` bytes: enough for the header readers, not for a
    /// decoder.
    fn synthetic_png(width: u32, height: u32, len: usize) -> Vec<u8> {
        let mut data = b"\x89PNG\r\n\x1a\n".to_vec();
        data.extend_from_slice(&13u32.to_be_bytes());
        data.extend_from_slice(b"IHDR");
        data.extend_from_slice(&width.to_be_bytes());
        data.extend_from_slice(&height.to_be_bytes());
        data.extend_from_slice(&[8, 2, 0, 0, 0]);
        data.resize(len, 0);
        data
    }

    /// An uncompressed 24-bit grey BMP: a format the header readers do not
    /// parse, so a cover in it always goes through the ffmpeg conversion.
    fn grey_bmp(width: u32, height: u32) -> Vec<u8> {
        let pixels = (width * 3).div_ceil(4) * 4 * height;
        let mut data = b"BM".to_vec();
        data.extend_from_slice(&(54 + pixels).to_le_bytes());
        data.extend_from_slice(&[0; 4]);
        data.extend_from_slice(&54u32.to_le_bytes());
        data.extend_from_slice(&40u32.to_le_bytes());
        data.extend_from_slice(&width.to_le_bytes());
        data.extend_from_slice(&height.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&24u16.to_le_bytes());
        data.extend_from_slice(&[0; 4]); // BI_RGB
        data.extend_from_slice(&pixels.to_le_bytes());
        data.extend_from_slice(&[0; 16]); // resolution and palette counts
        data.resize(54 + pixels as usize, 0x80);
        data
    }

    /// Adds a picture block of the given type, MIME type and declared size.
    fn seed_picture(
        path: &Path,
        picture_type: metaflac::block::PictureType,
        mime_type: &str,
        (width, height): (u32, u32),
        data: &[u8],
    ) {
        let mut tag = metaflac::Tag::read_from_path(path).unwrap();
        let mut pic = metaflac::block::Picture::new();
        pic.picture_type = picture_type;
        pic.mime_type = mime_type.to_string();
        pic.width = width;
        pic.height = height;
        pic.data = data.to_vec();
        tag.push_block(metaflac::Block::Picture(pic));
        tag.write_to_path(path).unwrap();
    }

    /// Writes `data` into the file as its WebP CoverFront block, declaring `size`.
    fn seed_front_cover(path: &Path, data: &[u8], size: (u32, u32)) {
        let front = metaflac::block::PictureType::CoverFront;
        seed_picture(path, front, "image/webp", size, data);
    }

    fn front_covers(path: &Path) -> Vec<metaflac::block::Picture> {
        let tag = metaflac::Tag::read_from_path(path).unwrap();
        tag.pictures()
            .filter(|p| p.picture_type == metaflac::block::PictureType::CoverFront)
            .cloned()
            .collect()
    }

    /// A real 8×6 lossless WebP, as a provider could serve it.
    const TINY_WEBP: [u8; 40] = [
        0x52, 0x49, 0x46, 0x46, 0x20, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x4C, 0x14, 0x00, 0x00, 0x00, 0x2F, 0x07, 0x40, 0x01, 0x00, 0x07, 0x10, 0xF5, 0x8F, 0xFE,
        0x07, 0x00, 0x82, 0xF0, 0xBF, 0x6D, 0x22, 0xA2, 0xFF, 0x21,
    ];

    /// The salvage route names the staged payload after its container so ffmpeg
    /// picks the demuxer from the bytes; anything else is refused.
    #[test]
    fn cover_payload_extension_follows_the_container_magic() {
        let cases: [(&[u8], Option<&str>); 8] = [
            (b"RIFF\0\0\0\0WEBP", Some("webp")),
            (b"RIFF\0\0\0\0WAVE", None),
            (b"riff\0\0\0\0WEBP", None),
            (b"RIFF", None),
            (b"\xFF\xD8\xFF", Some("jpg")),
            (b"\x89PNG\r\n\x1a\n", Some("png")),
            (b"\x89PNG\r\n\x1a", None),
            (b"GIF89a\0\0", None),
        ];
        for (bytes, expected) in cases {
            assert_eq!(cover_payload_extension(bytes), expected, "{bytes:?}");
        }
    }

    /// Two salvage runs in one process never stage their payloads at one path.
    #[test]
    fn salvage_tokens_differ_between_calls() {
        assert_ne!(unique_salvage_token(), unique_salvage_token());
    }

    /// Only a structurally valid animated WebP is an animated embed: a static
    /// WebP, a JPEG or junk stays under the static 1 MiB rules.
    #[test]
    fn only_an_animated_container_counts_as_an_animated_embed() {
        assert!(is_embedded_animated_webp(&animated_webp_with_payload(24)));
        for not_animated in [static_webp(32, 32, 64), tiny_jpeg(), b"junk".to_vec()] {
            assert!(!is_embedded_animated_webp(&not_animated));
        }
    }

    /// #623: the opt-in ceiling is inclusive (an animated cover of exactly 8 MiB
    /// is still embedded verbatim) and the block carries the canvas colour depth,
    /// 32 bits when it has alpha.
    #[test]
    fn opted_in_animated_cover_is_embedded_up_to_the_ceiling() {
        let header_len = animated_webp_with_payload(0).len();
        let at_limit = animated_webp_with_payload(MAX_EMBEDDED_ANIMATED_WEBP_BYTES - header_len);
        assert_eq!(at_limit.len(), MAX_EMBEDDED_ANIMATED_WEBP_BYTES);
        let pic = prepare_flac_picture_with_options(&at_limit, true).unwrap();
        assert_eq!((pic.mime_type.as_str(), pic.depth), ("image/webp", 24));
        assert!(pic.data == at_limit, "payload must be byte-identical");

        let mut with_alpha = animated_webp_with_payload(24);
        with_alpha[20] |= 0x10;
        let pic = prepare_flac_picture_with_options(&with_alpha, true).unwrap();
        assert_eq!((pic.mime_type.as_str(), pic.depth), ("image/webp", 32));
    }

    /// A PNG cover with readable dimensions is embedded byte for byte, without a
    /// re-encode, up to and including the 800 KiB limit.
    #[test]
    fn a_static_cover_within_the_limit_is_embedded_verbatim() {
        for len in [4096, MAX_EMBEDDED_PICTURE_BYTES] {
            let png = synthetic_png(640, 480, len);
            let pic = prepare_flac_picture(&png).unwrap();
            assert_eq!(
                (pic.mime_type.as_str(), pic.width, pic.height, pic.depth),
                ("image/png", 640, 480, 24),
                "{len} bytes"
            );
            assert!(
                pic.data == png,
                "{len} bytes: payload must be byte-identical"
            );
        }
    }

    /// A payload that is no image at all is refused with an error, not a panic.
    #[test]
    fn a_payload_that_is_not_an_image_is_rejected() {
        assert!(prepare_flac_picture(b"definitely not an image").is_err());
    }

    /// A converted cover keeps its size up to 1200 px: the 1000 and 800 px
    /// passes only run while the JPEG is still above the embedding limit.
    #[test]
    fn a_converted_cover_is_scaled_down_only_while_it_is_too_big() {
        let pic = prepare_flac_picture(&grey_bmp(1100, 40)).expect("ffmpeg converts a BMP");
        assert_eq!(
            (pic.mime_type.as_str(), pic.width, pic.height),
            ("image/jpeg", 1100, 40)
        );
        assert!(pic.data.len() <= MAX_EMBEDDED_PICTURE_BYTES);
    }

    /// Every WebP cover is re-encoded: a static one is embedded as a JPEG of the
    /// same size, never as `image/webp`.
    #[test]
    fn a_static_webp_cover_is_embedded_as_a_jpeg() {
        let pic = prepare_flac_picture(&TINY_WEBP).expect("ffmpeg converts a static WebP");
        assert_eq!(
            (pic.mime_type.as_str(), pic.width, pic.height),
            ("image/jpeg", 8, 6)
        );
        assert!(pic.data.starts_with(b"\xFF\xD8\xFF"));
    }

    /// D-03: the salvage route turns a decodable payload into a JPEG that fits
    /// the embedding contract and keeps the real size: below the limit there is
    /// no second, smaller pass.
    #[test]
    fn salvage_returns_a_jpeg_with_the_real_dimensions() {
        let jpeg = salvage_cover_to_jpeg(&TINY_WEBP).expect("ffmpeg salvages a WebP");
        assert!(jpeg.starts_with(b"\xFF\xD8\xFF"));
        assert_eq!(extract_image_dimensions(&jpeg), (8, 6));
        assert!(jpeg.len() <= MAX_EMBEDDED_PICTURE_BYTES);

        let wide_jpeg = convert_or_extract_to_jpeg(&grey_bmp(1100, 40), None, 85).unwrap();
        let wide = salvage_cover_to_jpeg(&wide_jpeg).expect("ffmpeg salvages a JPEG");
        assert_eq!(extract_image_dimensions(&wide), (1100, 40));
    }

    /// An existing WebP cover beats an incoming static JPEG up to the 1 MiB hard
    /// ceiling; past it the block counts as oversized and is replaced.
    #[test]
    fn an_existing_webp_cover_is_kept_up_to_the_hard_ceiling() {
        // The ceiling is the documented 1 MiB, not whatever the constant says.
        const ONE_MIB: usize = 1 << 20;
        for (existing_len, kept) in [(ONE_MIB, true), (ONE_MIB + 2, false)] {
            let temp_file = create_test_flac_file();
            let existing = static_webp(32, 32, existing_len);
            seed_front_cover(&temp_file.path, &existing, (32, 32));
            let meta = FlacMetadata {
                cover_data: Some(tiny_jpeg()),
                ..Default::default()
            };
            apply_flac_tags(&temp_file.path, &meta).unwrap();

            let covers = front_covers(&temp_file.path);
            assert_eq!(covers.len(), 1, "{existing_len} bytes");
            let expected = if kept { existing } else { tiny_jpeg() };
            assert!(
                covers[0].data == expected,
                "{existing_len} bytes: existing kept = {kept}"
            );
        }
    }

    /// An existing cover whose payload measures zero on one side is as broken as
    /// a 0×0 one: it is replaced, not preserved.
    #[test]
    fn an_existing_cover_measuring_zero_on_one_side_is_replaced() {
        // A lossy VP8 keyframe header declaring a 0×32 frame.
        let mut zero_wide = b"RIFF\x16\0\0\0WEBPVP8 \x0A\0\0\0".to_vec();
        zero_wide.extend_from_slice(&[0x00, 0x00, 0x00, 0x9D, 0x01, 0x2A, 0x00, 0x00, 0x20, 0x00]);
        assert_eq!(extract_image_dimensions(&zero_wide), (0, 32));

        let temp_file = create_test_flac_file();
        seed_front_cover(&temp_file.path, &zero_wide, (0, 0));
        let meta = FlacMetadata {
            cover_data: Some(tiny_jpeg()),
            ..Default::default()
        };
        apply_flac_tags(&temp_file.path, &meta).unwrap();

        let covers = front_covers(&temp_file.path);
        assert_eq!(covers.len(), 1);
        assert_eq!(covers[0].data, tiny_jpeg());
    }

    /// TASK-131: a picture block that declares 0 on either side gets its real
    /// size from the payload, whether the retag brings a cover (the animated
    /// embed is preserved) or none.
    #[test]
    fn a_picture_block_missing_a_dimension_is_measured_from_its_payload() {
        let animated = animated_webp_with_payload(24);
        for declared in [(0, 0), (16, 0), (0, 16)] {
            for incoming in [None, Some(tiny_jpeg())] {
                let case = format!(
                    "declared {declared:?}, incoming cover {}",
                    incoming.is_some()
                );
                let temp_file = create_test_flac_file();
                seed_front_cover(&temp_file.path, &animated, declared);
                let meta = FlacMetadata {
                    cover_data: incoming,
                    ..Default::default()
                };
                apply_flac_tags(&temp_file.path, &meta).unwrap();

                let covers = front_covers(&temp_file.path);
                assert_eq!(covers.len(), 1, "{case}");
                assert!(covers[0].data == animated, "{case}");
                assert_eq!((covers[0].width, covers[0].height), (16, 16), "{case}");
            }
        }
    }

    /// A 42-byte FLAC whose STREAMINFO declares `sample_rate`, two channels,
    /// 16 bits, `total_samples` and `md5`.
    fn flac_with_streaminfo(sample_rate: u32, total_samples: u64, md5: [u8; 16]) -> TestFlacFile {
        let temp_file = create_test_flac_file();
        let packed: u64 = (u64::from(sample_rate) << 44)
            | (1 << 41)
            | (15 << 36)
            | (total_samples & 0xF_FFFF_FFFF);
        let mut bytes = fs::read(&temp_file.path).unwrap();
        bytes[18..26].copy_from_slice(&packed.to_be_bytes());
        bytes[26..42].copy_from_slice(&md5);
        fs::write(&temp_file.path, bytes).unwrap();
        temp_file
    }

    /// Replaces (or, with no values, removes) one Vorbis comment in the file.
    fn set_vorbis(path: &Path, key: &str, values: &[&str]) {
        let mut tag = metaflac::Tag::read_from_path(path).unwrap();
        let comments = tag.vorbis_comments_mut();
        if values.is_empty() {
            comments.remove(key);
        } else {
            comments.set(key, values.to_vec());
        }
        tag.write_to_path(path).unwrap();
    }

    fn mismatched_keys(path: &Path, expected: &FlacMetadata) -> Vec<String> {
        let verification = verify_flac_tags(path, expected).unwrap();
        assert_eq!(verification.tags_match, verification.mismatches.is_empty());
        verification
            .mismatches
            .into_iter()
            .map(|(key, _, _)| key)
            .collect()
    }

    /// SYNC-AUD-066 / D-03: the sanitizer keeps the blocks that meet the
    /// contract (a PNG of exactly 800 KiB included), repairs the ones it can (a
    /// PNG declaring a 0 side), offers the rest to the recovery route (a junk
    /// WebP, an oversized PNG, an animated WebP that is not the front cover) and
    /// reports each block the route gives up on.
    #[test]
    fn sanitizer_repairs_recovers_and_reports_each_violating_block() {
        use metaflac::block::PictureType;
        let temp_file = create_test_flac_file();
        let path = &temp_file.path;
        let at_limit = synthetic_png(64, 48, MAX_EMBEDDED_PICTURE_BYTES);
        let half_sized = synthetic_png(32, 16, 1024);
        let not_an_image = b"not an image at all".to_vec();
        let oversized = synthetic_png(640, 480, MAX_EMBEDDED_PICTURE_BYTES + 2);
        let animated = animated_webp_with_payload(24);
        seed_picture(
            path,
            PictureType::CoverFront,
            "image/png",
            (64, 48),
            &at_limit,
        );
        seed_picture(path, PictureType::Artist, "image/png", (32, 0), &half_sized);
        seed_picture(
            path,
            PictureType::CoverBack,
            "image/webp",
            (100, 100),
            &not_an_image,
        );
        seed_picture(
            path,
            PictureType::Media,
            "image/png",
            (640, 480),
            &oversized,
        );
        seed_picture(
            path,
            PictureType::Illustration,
            "image/webp",
            (16, 16),
            &animated,
        );

        let rescued = synthetic_png(8, 8, 256);
        let mut offered = Vec::new();
        let mut route = |bytes: &[u8], _: &metaflac::block::Picture| {
            offered.push(bytes.len());
            if bytes == not_an_image.as_slice() {
                let mut pic = prepare_flac_picture(&rescued)?;
                pic.picture_type = PictureType::Other;
                Ok(pic)
            } else {
                Err("no replacement".to_string())
            }
        };
        let report = sanitize_flac_pictures_with_recovery(path, Some(&mut route)).unwrap();

        assert!(report.modified);
        assert_eq!((report.repaired_blocks, report.recovered_blocks), (1, 1));
        let dropped = &report.dropped_unrepairable_blocks;
        assert_eq!(dropped.len(), 2, "{dropped:?}");
        assert!(dropped[0].starts_with("Media") && dropped[0].ends_with("no replacement"));
        assert!(dropped[1].starts_with("Illustration") && dropped[1].ends_with("no replacement"));
        assert!(report.dropped_cover_art());
        assert_eq!(
            offered,
            [not_an_image.len(), oversized.len(), animated.len()]
        );

        let tag = metaflac::Tag::read_from_path(path).unwrap();
        let pictures: Vec<_> = tag
            .pictures()
            .map(|p| (p.picture_type, p.width, p.height, p.data.clone()))
            .collect();
        assert!(
            pictures
                == [
                    (PictureType::CoverFront, 64, 48, at_limit),
                    (PictureType::Artist, 32, 16, half_sized),
                    (PictureType::CoverBack, 8, 8, rescued),
                ],
            "{:?}",
            pictures
                .iter()
                .map(|(kind, w, h, data)| (kind, w, h, data.len()))
                .collect::<Vec<_>>()
        );
    }

    fn zero_sized_front_cover_with(path: &Path, payload: &[u8]) {
        seed_picture(
            path,
            metaflac::block::PictureType::CoverFront,
            "image/webp",
            (0, 0),
            payload,
        );
    }

    fn picture_summary(path: &Path) -> Vec<(String, u32, u32, usize)> {
        metaflac::Tag::read_from_path(path)
            .unwrap()
            .pictures()
            .map(|p| (p.mime_type.clone(), p.width, p.height, p.data.len()))
            .collect()
    }

    /// #635: the application route cures a 0x0 header over a valid animated WebP
    /// from its VP8X canvas, keeps the payload byte for byte and is idempotent.
    #[test]
    fn sanitizer_heals_a_zero_sized_animated_front_cover_from_its_canvas() {
        let temp_file = create_test_flac_file();
        let path = &temp_file.path;
        let animated = animated_webp_with_payload(64); // canvas 16x16
        zero_sized_front_cover_with(path, &animated);

        let report = sanitize_flac_pictures_with_recovery(path, None).unwrap();
        assert!(report.modified);
        assert_eq!((report.repaired_blocks, report.recovered_blocks), (1, 0));
        assert!(report.dropped_unrepairable_blocks.is_empty(), "{report:?}");
        let tag = metaflac::Tag::read_from_path(path).unwrap();
        let pics: Vec<_> = tag.pictures().collect();
        assert_eq!(pics.len(), 1);
        assert_eq!(pics[0].mime_type, "image/webp");
        assert_eq!((pics[0].width, pics[0].height), (16, 16));
        assert!(
            pics[0].data == animated,
            "the payload must not be re-encoded"
        );

        let again = sanitize_flac_pictures_with_recovery(path, None).unwrap();
        assert_eq!(again, FlacPictureSanitizeReport::default());
    }

    /// One side at zero is as broken as 0x0, and the canvas fills both.
    #[test]
    fn sanitizer_heals_an_animated_front_cover_with_only_one_zero_side() {
        let temp_file = create_test_flac_file();
        let path = &temp_file.path;
        let animated = animated_webp_with_payload(64);
        seed_picture(
            path,
            metaflac::block::PictureType::CoverFront,
            "image/webp",
            (16, 0),
            &animated,
        );
        let report = sanitize_flac_pictures_with_recovery(path, None).unwrap();
        assert_eq!(report.repaired_blocks, 1);
        assert_eq!(
            picture_summary(path),
            [("image/webp".to_string(), 16, 16, animated.len())]
        );
    }

    /// The 8 MiB ceiling is inclusive: an animated cover of exactly 8 MiB is healed.
    #[test]
    fn sanitizer_heals_an_animated_front_cover_of_exactly_the_ceiling() {
        let header_len = animated_webp_with_payload(0).len();
        let at_limit = animated_webp_with_payload(MAX_EMBEDDED_ANIMATED_WEBP_BYTES - header_len);
        assert_eq!(at_limit.len(), MAX_EMBEDDED_ANIMATED_WEBP_BYTES);
        let temp_file = create_test_flac_file();
        zero_sized_front_cover_with(&temp_file.path, &at_limit);

        let report = sanitize_flac_pictures_with_recovery(&temp_file.path, None).unwrap();
        assert_eq!(report.repaired_blocks, 1);
        assert_eq!(
            picture_summary(&temp_file.path),
            [("image/webp".to_string(), 16, 16, at_limit.len())]
        );
    }

    /// What #635 does not heal keeps the static contract: an animated WebP that is
    /// not the front cover, one above the ceiling and a corrupt container are never
    /// kept as a 0x0 WebP; they are transcoded or dropped.
    #[test]
    fn sanitizer_does_not_heal_what_is_not_a_valid_animated_front_cover() {
        use metaflac::block::PictureType;
        let animated = animated_webp_with_payload(64);
        let oversized = animated_webp_with_payload(MAX_EMBEDDED_ANIMATED_WEBP_BYTES);
        let mut corrupt = animated.clone();
        corrupt.truncate(animated.len() - 1);
        let cases: [(PictureType, &[u8]); 3] = [
            (PictureType::CoverBack, &animated),
            (PictureType::CoverFront, &oversized),
            (PictureType::CoverFront, &corrupt),
        ];
        for (kind, payload) in cases {
            let temp_file = create_test_flac_file();
            seed_picture(&temp_file.path, kind, "image/webp", (0, 0), payload);
            let report = sanitize_flac_pictures_with_recovery(&temp_file.path, None).unwrap();
            assert!(report.modified, "{kind:?} {} bytes", payload.len());
            for (mime, width, height, _) in picture_summary(&temp_file.path) {
                assert!(
                    mime != "image/webp" && width > 0 && height > 0,
                    "{kind:?} {} bytes stayed as {mime} {width}x{height}",
                    payload.len()
                );
            }
        }
    }

    /// Without a recovery route a block that cannot be repaired leaves the file,
    /// and the report says so; a file without violations is not rewritten.
    #[test]
    fn sanitizer_without_a_recovery_route_drops_and_reports() {
        use metaflac::block::PictureType;
        let temp_file = create_test_flac_file();
        let path = &temp_file.path;
        let zero_sized = synthetic_png(32, 16, 1024);
        seed_picture(
            path,
            PictureType::CoverFront,
            "image/png",
            (0, 0),
            &zero_sized,
        );
        seed_picture(
            path,
            PictureType::CoverBack,
            "image/webp",
            (100, 100),
            b"junk",
        );

        let report = sanitize_flac_pictures(path).unwrap();
        assert!(report.modified);
        assert_eq!((report.repaired_blocks, report.recovered_blocks), (1, 0));
        assert_eq!(report.dropped_unrepairable_blocks.len(), 1);
        assert!(report.dropped_unrepairable_blocks[0].starts_with("CoverBack"));
        let tag = metaflac::Tag::read_from_path(path).unwrap();
        let sizes: Vec<_> = tag.pictures().map(|p| (p.width, p.height)).collect();
        assert_eq!(sizes, [(32, 16)]);

        let clean = sanitize_flac_pictures(path).unwrap();
        assert_eq!(clean, FlacPictureSanitizeReport::default());
        assert!(!clean.dropped_cover_art());
    }

    /// The verifier accepts what the writer wrote, whatever form the expected
    /// values take: a featured credit in the title, an explicit artist list,
    /// lower-case genres, a release counted in discs without a disc number.
    #[test]
    fn verification_accepts_what_the_writer_wrote() {
        let full = FlacMetadata {
            title: "Song (feat. Guest)".to_string(),
            artist: "Lead".to_string(),
            album: "Album".to_string(),
            album_artist: Some("Lead".to_string()),
            composer: Some("Writer".to_string()),
            performers: Some("Band".to_string()),
            track_number: 3,
            track_total: 12,
            disc_total: 2,
            genre: Some("electronic; techno".to_string()),
            style: Some("dream pop".to_string()),
            mood: Some("dreamy".to_string()),
            tags: Some("indie; synthwave".to_string()),
            artist_tags: Some(vec!["ambient".to_string()]),
            media_type: Some("Digital Media".to_string()),
            grouping: Some("Set A".to_string()),
            release_type: Some("album".to_string()),
            release_status: Some("official".to_string()),
            release_country: Some("US".to_string()),
            language: Some("eng".to_string()),
            label: Some("Label".to_string()),
            barcode: Some("0123456789012".to_string()),
            catalog_number: Some("CAT-1".to_string()),
            original_date: Some("1999".to_string()),
            isrc: Some("USABC1234567".to_string()),
            release_year: Some("1999".to_string()),
            release_date: Some("1999-03-01".to_string()),
            bpm: Some(128),
            initial_key: Some("8A".to_string()),
            replaygain_track_gain: Some("-7.20 dB".to_string()),
            replaygain_track_peak: Some("0.988".to_string()),
            replaygain_album_gain: Some("-6.90 dB".to_string()),
            replaygain_album_peak: Some("0.999".to_string()),
            replaygain_reference_loudness: Some("89.0 dB".to_string()),
            r128_track_gain: Some("-512".to_string()),
            loudness: Some(-8.04),
            musicbrainz_track_id: Some("track-id".to_string()),
            musicbrainz_artist_id: Some("artist-id".to_string()),
            musicbrainz_album_id: Some("album-id".to_string()),
            musicbrainz_albumartist_id: Some("aa-id".to_string()),
            acoustid_id: Some("acoustid".to_string()),
            acoustid_fingerprint: Some("fingerprint".to_string()),
            lyrics_lrc: Some("[00:01.00] La".to_string()),
            cover_data: Some(tiny_jpeg()),
            ..Default::default()
        };
        let listed = FlacMetadata {
            title: "Plain".to_string(),
            artist: "Lead".to_string(),
            artists: Some(vec!["Lead".to_string(), "Second".to_string()]),
            album: "Album".to_string(),
            disc_total: 1,
            genre: Some("rock".to_string()),
            compilation: Some(false),
            ..Default::default()
        };
        for meta in [full, listed] {
            let temp_file = create_test_flac_file();
            let verification = apply_and_verify_flac_tags(&temp_file.path, &meta).unwrap();
            assert!(verification.tags_match, "{:?}", verification.mismatches);
        }
    }

    /// The verifier names each field the file contradicts, a missing one
    /// included; the expected artist anywhere in the artist list is enough.
    #[test]
    fn verification_names_each_field_the_file_contradicts() {
        let meta = FlacMetadata {
            title: "Song".to_string(),
            artist: "Lead".to_string(),
            album: "Album".to_string(),
            track_number: 3,
            track_total: 12,
            disc_total: 2,
            genre: Some("Rock".to_string()),
            artist_tags: Some(vec!["ambient".to_string()]),
            compilation: Some(false),
            ..Default::default()
        };
        let cases: &[(&str, &[&str], &[&str])] = &[
            ("TITLE", &["Other"], &["TITLE"]),
            ("ARTIST", &["Someone"], &["ARTIST"]),
            ("ARTIST", &["Other", "Lead"], &[]),
            ("ALBUM", &[], &["ALBUM"]),
            ("TRACKNUMBER", &["4"], &["TRACKNUMBER"]),
            ("TRACKTOTAL", &["11"], &["TRACKTOTAL"]),
            ("DISCNUMBER", &["2"], &["DISCNUMBER"]),
            ("DISCTOTAL", &["3"], &["DISCTOTAL"]),
            ("GENRE", &["Jazz"], &["GENRE"]),
            ("ARTISTS_TAGS", &["Jazz"], &["ARTISTS_TAGS"]),
            ("COMPILATION", &["1"], &["COMPILATION"]),
        ];
        for (key, values, expected) in cases {
            let temp_file = create_test_flac_file();
            apply_flac_tags(&temp_file.path, &meta).unwrap();
            assert!(mismatched_keys(&temp_file.path, &meta).is_empty());
            set_vorbis(&temp_file.path, key, values);
            assert_eq!(
                mismatched_keys(&temp_file.path, &meta),
                *expected,
                "{key} = {values:?}"
            );
        }
    }

    /// A multi-value field matches the fused list, or a single value equal to
    /// the expected text (first of several, or the whole text); when both sides
    /// hold several values only the fused list will do.
    #[test]
    fn multi_value_fields_match_the_fused_list_or_the_raw_text() {
        let cases: &[(&str, &[&str], bool)] = &[
            ("electronic; techno", &["Electronic", "Techno"], true),
            ("rock", &["Rock"], true),
            ("Rock; Pop", &["Rock; Pop"], true),
            ("Rock", &["Rock", "Pop"], true),
            ("rock; pop", &["rock", "pop"], false),
            ("Rock", &["Jazz"], false),
            ("Rock", &[], false),
        ];
        for (expected, in_file, matches) in cases {
            let temp_file = create_test_flac_file();
            set_vorbis(&temp_file.path, "GENRE", in_file);
            let meta = FlacMetadata {
                genre: Some(expected.to_string()),
                ..Default::default()
            };
            assert_eq!(
                mismatched_keys(&temp_file.path, &meta).is_empty(),
                *matches,
                "{expected:?} against {in_file:?}"
            );
        }
    }

    /// Duration is samples over rate (none without a rate) and the MD5 only
    /// counts as valid when it is not all zeros.
    #[test]
    fn verification_reads_duration_and_md5_from_streaminfo() {
        let md5: [u8; 16] = std::array::from_fn(|i| i as u8 + 1);
        let cases = [
            (
                44_100,
                md5,
                Some(2.0),
                "0102030405060708090a0b0c0d0e0f10",
                true,
            ),
            (0, [0; 16], None, "00000000000000000000000000000000", false),
        ];
        for (rate, md5, duration, hex, valid) in cases {
            let file = flac_with_streaminfo(rate, 88_200, md5);
            let v = verify_flac_tags(&file.path, &FlacMetadata::default()).unwrap();
            assert_eq!(
                (
                    v.duration_sec,
                    v.streaminfo_md5.as_deref(),
                    v.streaminfo_md5_valid
                ),
                (duration, Some(hex), valid),
                "sample rate {rate}"
            );
        }
    }

    /// BPM counts as present under any of the keys taggers use for it.
    #[test]
    fn bpm_is_present_under_any_of_its_keys() {
        for key in ["BPM", "TEMPO", "TBPM"] {
            let temp_file = create_test_flac_file();
            set_vorbis(&temp_file.path, key, &["120"]);
            let v = verify_flac_tags(&temp_file.path, &FlacMetadata::default()).unwrap();
            assert!(v.bpm_present, "{key}");
        }
    }

    /// Reading a file tagged elsewhere: the year is cut from a full date (a
    /// short one is kept whole), COMPILATION "1" marks a compilation, and a
    /// STREAMINFO without a sample rate reports none.
    #[test]
    fn read_flac_metadata_normalises_dates_flags_and_rates() {
        let file = flac_with_streaminfo(0, 0, [0; 16]);
        set_vorbis(&file.path, "DATE", &["2003-05-12"]);
        set_vorbis(&file.path, "COMPILATION", &["1"]);
        let meta = read_flac_metadata(&file.path).unwrap();
        assert_eq!(
            (meta.release_year.as_deref(), meta.release_date.as_deref()),
            (Some("2003"), Some("2003-05-12"))
        );
        assert_eq!((meta.compilation, meta.sample_rate), (Some(true), None));

        set_vorbis(&file.path, "DATE", &["99"]);
        let meta = read_flac_metadata(&file.path).unwrap();
        assert_eq!(meta.release_year.as_deref(), Some("99"));
    }

    /// TASK-76: the STREAMINFO patch rewrites only the 36-bit sample count and
    /// the MD5: in place on the standard layout, through a metadata rewrite when
    /// the first block is not STREAMINFO (never a blind byte patch there).
    #[test]
    fn streaminfo_patch_is_in_place_only_on_the_standard_layout() {
        let md5 = [0xA5; 16];
        let standard = flac_with_streaminfo(48_000, 0, [0; 16]);
        let padded = flac_with_streaminfo(48_000, 0, [0; 16]);
        let bytes = fs::read(&padded.path).unwrap();
        let mut layout = b"fLaC".to_vec();
        layout.extend_from_slice(&[0x01, 0, 0, 34]); // a 34-byte PADDING block first
        layout.extend_from_slice(&[0; 34]);
        layout.extend_from_slice(&bytes[4..]);
        fs::write(&padded.path, layout).unwrap();

        for (file, mode) in [(&standard, "in_place"), (&padded, "metaflac_rewrite")] {
            assert_eq!(
                patch_flac_streaminfo_fields(&file.path, 0x9_8765_4321, md5),
                Ok(mode)
            );
            let tag = metaflac::Tag::read_from_path(&file.path).unwrap();
            let si = tag.get_streaminfo().unwrap();
            assert_eq!(
                (
                    si.sample_rate,
                    si.num_channels,
                    si.bits_per_sample,
                    si.total_samples
                ),
                (48_000, 2, 16, 0x9_8765_4321),
                "{mode}"
            );
            assert_eq!(si.md5, md5, "{mode}");
        }
    }

    /// TASK-132: an MD5 already set in STREAMINFO is trusted as it is; populate
    /// does not decode the stream to second-guess it.
    #[test]
    fn populate_keeps_an_md5_that_is_already_set() {
        let file = flac_with_streaminfo(44_100, 0, [0xA5; 16]);
        assert_eq!(populate_streaminfo_md5(&file.path), Ok([0xA5; 16]));
    }

    /// TASK-132: a stream without audio frames has the MD5 of no samples and a
    /// count of zero when STREAMINFO declares none, whatever MD5 it stores, and
    /// is an error when STREAMINFO promises samples that no decoder delivers.
    #[test]
    fn pcm_md5_of_a_frameless_stream_depends_on_the_declared_samples() {
        const MD5_OF_NOTHING: [u8; 16] = [
            0xD4, 0x1D, 0x8C, 0xD9, 0x8F, 0x00, 0xB2, 0x04, 0xE9, 0x80, 0x09, 0x98, 0xEC, 0xF8,
            0x42, 0x7E,
        ];
        // A stored MD5 other than the MD5 of nothing makes the flac CLI fail its
        // own check, so that variant is decoded by the ffmpeg fallback.
        for stored in [[0; 16], [0xA5; 16]] {
            let declares_none = flac_with_streaminfo(44_100, 0, stored);
            assert_eq!(
                compute_pcm_stream_md5(&declares_none.path),
                Ok(MD5_OF_NOTHING),
                "{stored:?}"
            );
            assert_eq!(
                compute_pcm_stream_md5_and_sample_count(&declares_none.path),
                Ok((MD5_OF_NOTHING, 0)),
                "{stored:?}"
            );
        }
        let promises_samples = flac_with_streaminfo(44_100, 88_200, [0; 16]);
        assert!(compute_pcm_stream_md5(&promises_samples.path).is_err());
        assert!(compute_pcm_stream_md5_and_sample_count(&promises_samples.path).is_err());
    }

    #[test]
    fn test_read_flac_metadata_roundtrip() {
        let temp_file = create_test_flac_file();
        let path = &temp_file.path;

        let meta = FlacMetadata {
            title: "Local Track 1".to_string(),
            artist: "Local Artist".to_string(),
            album: "Local Album".to_string(),
            track_number: 5,
            track_total: 12,
            disc_number: 1,
            disc_total: 1,
            isrc: Some("USABC1234567".to_string()),
            genre: Some("Rock".to_string()),
            bpm: Some(128),
            explicit: Some(true),
            ..Default::default()
        };
        apply_flac_tags(path, &meta).expect("apply_flac_tags failed");

        let read_back = read_flac_metadata(path).expect("read_flac_metadata failed");
        assert_eq!(read_back.title, "Local Track 1");
        assert_eq!(read_back.artist, "Local Artist");
        assert_eq!(read_back.album, "Local Album");
        assert_eq!(read_back.track_number, 5);
        assert_eq!(read_back.track_total, 12);
        assert_eq!(read_back.isrc, Some("USABC1234567".to_string()));
        assert_eq!(read_back.genre, Some("Rock".to_string()));
        assert_eq!(read_back.bpm, Some(128));
        assert_eq!(read_back.explicit, Some(true));
        assert_eq!(read_back.sample_rate, Some(44100.0));
        assert_eq!(read_back.bit_depth, Some(16));
    }

    /// G-06b consumer-side regression for the four PCM decoder paths.
    ///
    /// Every one of them spawns a child with `stderr(Stdio::piped())` and then
    /// streams stdout without ever calling `wait_with_output`. That is exactly
    /// the shape that deadlocks when nobody reads stderr: the child fills the
    /// pipe, blocks on its next write, and only stops once the parent reads —
    /// which the parent never does, because it is blocked reading stdout. The
    /// `flac` CLI does not produce that much chatter on a normal file, so this
    /// test reproduces the hazard with a real chatty child and asserts that the
    /// shared drain from `syncify-core-domain` keeps the pattern completing.
    #[test]
    fn chatty_stderr_child_never_deadlocks_the_pcm_decode_pattern() {
        use std::io::Read;
        use std::process::Stdio;

        /// Mirror of the production spawn shape: `hidden_std_command`, piped
        /// stdout read with a streaming loop instead of `wait_with_output`, but
        /// with a chatty child instead of `flac`. If the drain is ever removed
        /// again, this test hangs instead of finishing.
        fn decode_like_the_pcm_paths() -> (String, bool, u64) {
            let mut child = hidden_std_command("sh")
                .args([
                    "-c",
                    "i=0; while [ \"$i\" -lt 20000 ]; do \
                     printf 'Authorization: Bearer [REDACTED:auth_header]\\n' 1>&2; \
                     i=$((i+1)); done; printf 'decoded'",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn chatty child");

            let drain = syncify_core_domain::process::spawn_stderr_drain(&mut child);
            let mut stdout = child.stdout.take().expect("piped stdout");
            let mut decoded = String::new();
            stdout.read_to_string(&mut decoded).expect("stdout");
            let status = child.wait().expect("wait");
            let report = syncify_core_domain::process::join_stderr_drain(drain);

            assert!(
                report.bytes_read > 4 * 1024,
                "the child emitted far more than one 4 KiB buffer of stderr, \
                 so the drain is only meaningful if it kept reading (got {} bytes)",
                report.bytes_read
            );
            assert!(
                !report.read_error,
                "the drain must not report a read error on a well-behaved pipe"
            );
            (decoded, status.success(), report.bytes_read)
        }

        let (decoded, success, drained) = decode_like_the_pcm_paths();
        assert_eq!(decoded, "decoded");
        assert!(success);
        // The child's stderr was discarded, not forwarded: the report carries
        // counts only, so no credential-shaped text can reach a log line.
        assert!(
            !decoded.contains("Authorization"),
            "secret-shaped text leaked"
        );
        assert!(
            drained > 0,
            "a chatty child must have produced drain counters"
        );
    }

    #[test]
    fn both_embedded_writes_animated_and_secondary_static_with_matching_mime_dims_and_survives_retag(
    ) {
        use image::{ImageBuffer, Rgb};

        let dir = tempfile::tempdir().unwrap();
        let flac_path = dir.path().join("both_embedded.flac");
        // Minimal valid FLAC header (fLaC + last STREAMINFO block).
        let mut flac = Vec::new();
        flac.extend_from_slice(b"fLaC");
        flac.push(0x80);
        flac.extend_from_slice(&[0x00, 0x00, 0x22]);
        let mut si = [0u8; 34];
        si[0] = 0x10;
        si[2] = 0x10;
        si[10] = 0x0A;
        si[11] = 0xC4;
        si[12] = 0x42;
        si[13] = 0xF0;
        si[18] = 0xAA; // non-zero MD5
        flac.extend_from_slice(&si);
        std::fs::write(&flac_path, flac).unwrap();

        // Synthetic 32x24 JPEG static cover.
        let img: ImageBuffer<Rgb<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(32, 24, Rgb([20, 80, 160]));
        let mut static_jpg = Vec::new();
        img.write_to(
            &mut std::io::Cursor::new(&mut static_jpg),
            image::ImageFormat::Jpeg,
        )
        .unwrap();

        // Synthetic 16x16 animated WebP.
        let mut anim_webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x02\0\0\0\x0f\0\0\x0f\0\0".to_vec();
        anim_webp.extend_from_slice(b"ANIM\x06\0\0\0\0\0\0\0\0\0");
        anim_webp.extend_from_slice(b"ANMF\x18\0\0\0");
        anim_webp.extend_from_slice(&[0u8; 16]);
        anim_webp.extend_from_slice(b"VP8L\0\0\0\0");
        let riff = (anim_webp.len() as u32 - 8).to_le_bytes();
        anim_webp[4..8].copy_from_slice(&riff);

        let meta = FlacMetadata {
            title: "Motion Track".to_string(),
            artist: "Test Artist".to_string(),
            album: "Test Album".to_string(),
            cover_data: Some(anim_webp.clone()),
            embed_animated_cover: true,
            secondary_static_cover_data: Some(static_jpg.clone()),
            ..Default::default()
        };
        apply_flac_tags(&flac_path, &meta).unwrap();

        let tag = metaflac::Tag::read_from_path(&flac_path).unwrap();
        let pics: Vec<_> = tag.pictures().collect();
        assert_eq!(pics.len(), 2, "must contain CoverFront + secondary static");

        let front = pics
            .iter()
            .find(|p| p.picture_type == metaflac::block::PictureType::CoverFront)
            .expect("CoverFront missing");
        assert_eq!(front.mime_type, "image/webp");
        assert_eq!((front.width, front.height), (16, 16));
        assert_eq!(front.data, anim_webp);

        let secondary = pics
            .iter()
            .find(|p| p.picture_type == metaflac::block::PictureType::Other)
            .expect("secondary static block missing");
        assert_eq!(secondary.description, SECONDARY_STATIC_COVER_DESCRIPTION);
        assert_eq!(secondary.mime_type, "image/jpeg");
        assert_eq!((secondary.width, secondary.height), (32, 24));
        assert_eq!(extract_image_dimensions(&secondary.data), (32, 24));

        // Rewriting Vorbis comments without cover fields must preserve BOTH pictures.
        let retag = FlacMetadata {
            title: "Motion Track".to_string(),
            artist: "Test Artist".to_string(),
            album: "Test Album".to_string(),
            genre: Some("Electronic".to_string()),
            ..Default::default()
        };
        apply_flac_tags(&flac_path, &retag).unwrap();
        let sanitize = sanitize_flac_pictures(&flac_path).unwrap();
        assert!(!sanitize.dropped_cover_art());

        let tag_after = metaflac::Tag::read_from_path(&flac_path).unwrap();
        assert_eq!(tag_after.pictures().count(), 2);
        assert!(tag_after.pictures().any(|p| p.picture_type
            == metaflac::block::PictureType::CoverFront
            && p.mime_type == "image/webp"));
        assert!(tag_after
            .pictures()
            .any(|p| p.picture_type == metaflac::block::PictureType::Other
                && p.description == SECONDARY_STATIC_COVER_DESCRIPTION
                && p.mime_type == "image/jpeg"));

        // Switching to animated_in_static_out strips the secondary static picture.
        let clear = FlacMetadata {
            title: "Motion Track".to_string(),
            artist: "Test Artist".to_string(),
            album: "Test Album".to_string(),
            clear_secondary_static_cover: true,
            ..Default::default()
        };
        apply_flac_tags(&flac_path, &clear).unwrap();
        let tag_cleared = metaflac::Tag::read_from_path(&flac_path).unwrap();
        let remaining: Vec<_> = tag_cleared.pictures().collect();
        assert_eq!(remaining.len(), 1);
        assert_eq!(
            remaining[0].picture_type,
            metaflac::block::PictureType::CoverFront
        );
        assert_eq!(remaining[0].mime_type, "image/webp");
    }
}

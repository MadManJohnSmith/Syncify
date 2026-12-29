//! Pure metadata models, extractors, candidate scoring, and matching rules.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// Case-insensitive search for an ASCII `needle` in `haystack`, returning a
/// byte offset that is guaranteed to be a char boundary of `haystack` itself.
///
/// Slicing the ORIGINAL string with an index found on `to_lowercase()` panics
/// when a character changes byte length in lowercase (U+212A KELVIN SIGN,
/// U+0130 'İ'); search the original instead. A match implies every compared
/// byte is ASCII (< 0x80), so the match start is always a char boundary.
pub fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    debug_assert!(needle.is_ascii(), "needle must be ASCII");
    if needle.is_empty() {
        return Some(0);
    }
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    if nb.len() > hb.len() {
        return None;
    }
    (0..=hb.len() - nb.len()).find(|&i| hb[i..i + nb.len()].eq_ignore_ascii_case(nb))
}

/// Provider-specific track identity payload.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ProviderTrackIdentity {
    pub service_id: i64,
    pub service_name: String,
    pub service_track_id: String,
    pub isrc: Option<String>,
    pub provider_album_id: Option<String>,
    pub provider_artist_id: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub track_number: Option<i32>,
    pub disc_number: Option<i32>,
    pub explicit: Option<bool>,
}

impl ProviderTrackIdentity {
    /// Validate if ISRC is syntactically valid; if not, returns None.
    pub fn sanitized_isrc(&self) -> Option<String> {
        self.isrc.as_deref().and_then(|c| {
            let clean = c.trim().replace('-', "");
            if is_valid_isrc(&clean) {
                Some(clean.to_uppercase())
            } else {
                None
            }
        })
    }
}

/// Strict international standard ISRC validator (12 alfanumeric characters: 2 letter country, 3 registrant, 2 year, 5 designation).
/// Never treat numeric provider IDs as ISRC.
pub fn is_valid_isrc(candidate: &str) -> bool {
    let trimmed = candidate.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() != 12 {
        return false;
    }
    // First 2: Country code (letters A-Z)
    if !chars[0].is_ascii_alphabetic() || !chars[1].is_ascii_alphabetic() {
        return false;
    }
    // Next 3: Registrant code (alphanumeric A-Z, 0-9)
    if !chars[2].is_ascii_alphanumeric()
        || !chars[3].is_ascii_alphanumeric()
        || !chars[4].is_ascii_alphanumeric()
    {
        return false;
    }
    // Next 2: Reference year (digits 0-9)
    if !chars[5].is_ascii_digit() || !chars[6].is_ascii_digit() {
        return false;
    }
    // Last 5: Designation code (digits 0-9)
    chars[7..12].iter().all(|c| c.is_ascii_digit())
}

/// Granular classification of metadata strings to separate legitimate catalog items from placeholders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetadataClassification {
    LegitimateCatalogName,
    ProviderPlaceholder,
    PartialMetadata,
    AmbiguousMetadata,
}

/// Check if a title is an uninformative placeholder.
pub fn is_placeholder_title(title: &str) -> bool {
    matches!(
        classify_title(Some(title)),
        MetadataClassification::ProviderPlaceholder | MetadataClassification::PartialMetadata
    )
}

/// Classify a track title into legitimate catalog name, placeholder, or partial metadata.
pub fn classify_title(title: Option<&str>) -> MetadataClassification {
    match title {
        None => MetadataClassification::PartialMetadata,
        Some(t) => {
            let trimmed = t.trim();
            if trimmed.is_empty() {
                return MetadataClassification::PartialMetadata;
            }
            let lower = trimmed.to_lowercase();
            if lower == "unknown"
                || lower == "unknown track"
                || lower == "n/a"
                || lower == "null"
                || lower == "none"
                || lower == "???"
                || lower == "??"
            {
                return MetadataClassification::ProviderPlaceholder;
            }
            if lower.starts_with("tidal track ")
                || lower.starts_with("qobuz track ")
                || lower.starts_with("spotify track ")
            {
                return MetadataClassification::ProviderPlaceholder;
            }
            if let Some(rest) = lower.strip_prefix("track ") {
                let rest_trimmed = rest.trim();
                if !rest_trimmed.is_empty() && rest_trimmed.chars().all(|c| c.is_ascii_digit()) {
                    return MetadataClassification::ProviderPlaceholder;
                }
            }
            MetadataClassification::LegitimateCatalogName
        }
    }
}

/// Canonical Various Artists marker.
pub const CANONICAL_VARIOUS_ARTISTS: &str = "Various Artists";

/// Detects if an artist string represents a known Various Artists / compilation indicator variant
/// (case-insensitive, trimmed).
///
/// Matches variants:
/// - "Various Artists", "Various Artist"
/// - "Various Interprets", "Various Interpret"
/// - "Verschiedene Interpreten"
/// - "Divers Interprètes", "Divers Interpretes"
/// - "V.A.", "VA", "V/A", "V / A"
/// - "Various"
pub fn is_various_artists_variant(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_lowercase();
    matches!(
        lower.as_str(),
        "various artists"
            | "various artist"
            | "various interprets"
            | "various interpret"
            | "verschiedene interpreten"
            | "divers interprètes"
            | "divers interpretes"
            | "v.a."
            | "va"
            | "v/a"
            | "v / a"
            | "various"
    )
}

/// Normalizes an artist name:
/// - If the name matches any Various Artists variant (e.g. "Various Interprets", "Various Interpret", "V.A.", "VA", "Various"),
///   normalizes to canonical "Various Artists".
/// - If `in_compilation_context` is true, also treats unknown/placeholder artist markers
///   ("Unknown Artist", "Unknown", "N/A", "None", "Null", "?", "??", "???", or empty)
///   as canonical "Various Artists".
/// - Otherwise sanitizes the artist name via `sanitize_artist_name`.
pub fn normalize_compilation_artist_name(name: &str, in_compilation_context: bool) -> String {
    let sanitized = sanitize_artist_name(name);
    if is_various_artists_variant(&sanitized) || is_various_artists_variant(name) {
        return CANONICAL_VARIOUS_ARTISTS.to_string();
    }
    if in_compilation_context {
        let lower = sanitized.trim().to_lowercase();
        if lower.is_empty()
            || lower == "unknown"
            || lower == "unknown artist"
            || lower == "n/a"
            || lower == "null"
            || lower == "none"
            || lower == "?"
            || lower == "??"
            || lower == "???"
        {
            return CANONICAL_VARIOUS_ARTISTS.to_string();
        }
    }
    sanitized
}

/// Normalizes a compilation artist name assuming compilation context:
/// Maps "Various Interprets", "Unknown Artist", "Unknown", "V.A.", etc., to "Various Artists".
pub fn normalize_compilation_artist(name: &str) -> String {
    normalize_compilation_artist_name(name, true)
}

/// Check if an artist name is an uninformative placeholder.
pub fn is_placeholder_artist(artist: &str) -> bool {
    matches!(
        classify_artist(Some(artist)),
        MetadataClassification::ProviderPlaceholder | MetadataClassification::PartialMetadata
    )
}

/// Classify an artist name into legitimate catalog name, placeholder, or partial metadata.
pub fn classify_artist(artist: Option<&str>) -> MetadataClassification {
    match artist {
        None => MetadataClassification::PartialMetadata,
        Some(a) => {
            let trimmed = a.trim();
            if trimmed.is_empty() {
                return MetadataClassification::PartialMetadata;
            }
            let lower = trimmed.to_lowercase();
            if lower == "unknown artist"
                || lower == "unknown"
                || is_various_artists_variant(trimmed)
                || lower == "n/a"
                || lower == "null"
                || lower == "none"
                || lower == "???"
                || lower == "??"
            {
                return MetadataClassification::ProviderPlaceholder;
            }
            MetadataClassification::LegitimateCatalogName
        }
    }
}

/// Check if an album title is an uninformative placeholder.
pub fn is_placeholder_album(album: &str) -> bool {
    matches!(
        classify_album(Some(album)),
        MetadataClassification::ProviderPlaceholder | MetadataClassification::PartialMetadata
    )
}

/// Classify an album title into legitimate catalog name, placeholder, or partial metadata.
pub fn classify_album(album: Option<&str>) -> MetadataClassification {
    match album {
        None => MetadataClassification::PartialMetadata,
        Some(alb) => {
            let trimmed = alb.trim();
            if trimmed.is_empty() {
                return MetadataClassification::PartialMetadata;
            }
            let lower = trimmed.to_lowercase();
            if lower == "unknown album"
                || lower == "unknown"
                || lower == "n/a"
                || lower == "null"
                || lower == "none"
                || lower == "???"
                || lower == "??"
            {
                return MetadataClassification::ProviderPlaceholder;
            }
            MetadataClassification::LegitimateCatalogName
        }
    }
}

/// Tidal track data model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TidalTrack {
    pub id: i64,
    pub title: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub isrc: Option<String>,
    pub duration: i32,
    #[serde(rename = "audioQuality", default)]
    pub audio_quality: Option<String>,
    #[serde(default)]
    pub album: Option<TidalAlbum>,
    #[serde(default)]
    pub artist: Option<TidalArtist>,
    #[serde(default)]
    pub artists: Option<Vec<TidalArtist>>,
    #[serde(rename = "trackNumber", default)]
    pub track_number: Option<i32>,
    #[serde(rename = "volumeNumber", default)]
    pub volume_number: Option<i32>,
    #[serde(rename = "mediaMetadata", default)]
    pub media_metadata: Option<TidalMediaMetadata>,
    #[serde(default)]
    pub bpm: Option<f64>,
    #[serde(default)]
    pub copyright: Option<String>,
    #[serde(default)]
    pub explicit: Option<bool>,
}

impl TidalTrack {
    /// Return track title cleanly formatted.
    pub fn clean_title(&self) -> String {
        sanitize_track_title(&self.title)
    }

    /// Return track artist name if present.
    pub fn artist_name(&self) -> Option<String> {
        self.artist.as_ref().map(|a| a.name.clone()).or_else(|| {
            self.artists
                .as_ref()
                .and_then(|arr| arr.first())
                .map(|a| a.name.clone())
        })
    }

    /// Return album title ONLY if album is present; NEVER fall back to track title!
    pub fn album_title(&self) -> Option<String> {
        self.album.as_ref().map(|a| sanitize_album_title(&a.title))
    }

    /// Return track number (default 1).
    pub fn get_track_number(&self) -> i32 {
        self.track_number.unwrap_or(1)
    }

    /// Return disc/volume number (default 1).
    pub fn get_disc_number(&self) -> i32 {
        self.volume_number.unwrap_or(1)
    }

    /// Returns true if Tidal's `mediaMetadata.tags` includes `"HIRES_LOSSLESS"`.
    pub fn is_hires_lossless(&self) -> bool {
        self.media_metadata
            .as_ref()
            .and_then(|m| m.tags.as_deref())
            .is_some_and(|tags| tags.iter().any(|t| t == "HIRES_LOSSLESS"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TidalAlbum {
    #[serde(default)]
    pub id: Option<i64>,
    pub title: String,
    #[serde(rename = "releaseDate", default)]
    pub release_date: Option<String>,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub artist: Option<TidalArtist>,
    #[serde(default)]
    pub artists: Option<Vec<TidalArtist>>,
    #[serde(rename = "numberOfTracks", default)]
    pub number_of_tracks: Option<u32>,
    #[serde(rename = "numberOfVolumes", default)]
    pub number_of_volumes: Option<u32>,
    #[serde(default)]
    pub copyright: Option<String>,
    #[serde(default)]
    pub upc: Option<String>,
    /// Record label as returned by Tidal's album resource. The track payload
    /// may omit it; the album endpoint carries it.
    #[serde(default)]
    pub label: Option<String>,
    #[serde(rename = "type", default)]
    pub album_type: Option<String>,
    /// Track listing shipped with the album payload. Needed for album-level
    /// decisions (compilation detection) that must not depend on which single
    /// track happens to be downloaded first.
    #[serde(rename = "tracks", default)]
    pub tracks: Option<Vec<TidalTrack>>,
}

impl TidalAlbum {
    /// Return the total number of discs/volumes for this album.
    pub fn total_discs(&self) -> Option<u32> {
        self.number_of_volumes
    }

    /// Artist that signs the release; "Various Artists" if any of them is.
    pub fn release_artist(&self) -> Option<String> {
        let all = || {
            self.artist
                .iter()
                .chain(self.artists.iter().flatten())
                .map(|a| a.name.as_str())
        };
        all()
            .find(|name| is_various_artists_variant(name))
            .or_else(|| all().next())
            .map(str::to_string)
    }

    /// Returns true if this album represents a compilation or multi-artist release.
    /// `album_type == "COMPILATION"` only counts if the album does not carry a single
    /// named artist: a single-artist "Best Of" is not Various Artists (#488).
    pub fn is_compilation(&self) -> bool {
        let single_named_artist = match (&self.artist, &self.artists) {
            (_, Some(list)) if !list.is_empty() => list.len() == 1,
            (Some(_), _) => true,
            _ => false,
        };
        (self
            .album_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("compilation"))
            .unwrap_or(false)
            && !single_named_artist)
            || self
                .artist
                .as_ref()
                .map(|a| is_various_artists_variant(&a.name))
                .unwrap_or(false)
            || self
                .artists
                .as_ref()
                .map(|list| {
                    list.len() > 1 || list.iter().any(|a| is_various_artists_variant(&a.name))
                })
                .unwrap_or(false)
    }

    pub fn cover_url(&self) -> Option<String> {
        self.cover_url_with_dimensions(1280, 1280)
    }

    pub fn cover_url_with_dimensions(&self, width: u32, height: u32) -> Option<String> {
        self.cover
            .as_deref()
            .map(|c| get_tidal_cover_url(c, width, height))
    }
}

/// Helper to construct a high-resolution Tidal cover image URL from an image ID or direct URL.
pub fn get_tidal_cover_url(cover_id_or_url: &str, width: u32, height: u32) -> String {
    if cover_id_or_url.starts_with("http") {
        cover_id_or_url.to_string()
    } else {
        format!(
            "https://resources.tidal.com/images/{}/{}x{}.jpg",
            cover_id_or_url.replace('-', "/"),
            width,
            height
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TidalArtist {
    #[serde(default)]
    pub id: Option<i64>,
    pub name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TidalMediaMetadata {
    #[serde(default)]
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TidalSearchResponse {
    #[serde(default)]
    pub tracks: Option<TidalSearchTracks>,
    #[serde(default)]
    pub items: Option<Vec<TidalTrack>>,
}

impl TidalSearchResponse {
    /// Extract track items regardless of whether the payload came from
    /// `/v1/search?types=TRACKS` (`{"tracks":{"items":[...]}}`) or
    /// `/v1/search/tracks` (`{"items":[...]}`).
    pub fn into_items(self) -> Vec<TidalTrack> {
        if let Some(tracks) = self.tracks {
            if !tracks.items.is_empty() {
                return tracks.items;
            }
        }
        self.items.unwrap_or_default()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct TidalSearchTracks {
    pub items: Vec<TidalTrack>,
    #[serde(rename = "totalNumberOfItems", default)]
    pub total: i32,
}

/// Canonical Album metadata structure with multidisc support.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Album {
    pub id: Option<i64>,
    pub title: String,
    pub artist: Option<String>,
    pub release_date: Option<String>,
    pub total_tracks: Option<u32>,
    pub total_discs: Option<u32>,
    pub upc: Option<String>,
    pub musicbrainz_id: Option<String>,
    pub cover_art_url: Option<String>,
}

impl Album {
    pub fn new(title: impl Into<String>, total_discs: Option<u32>) -> Self {
        Self {
            title: title.into(),
            total_discs,
            ..Default::default()
        }
    }
}

/// Generic Track/Audio Metadata structure with multidisc support.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Metadata {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_number: Option<u32>,
    pub track_total: Option<u32>,
    pub disc_number: Option<u32>,
    pub total_discs: Option<u32>,
    pub isrc: Option<String>,
    pub release_year: Option<String>,
    pub release_date: Option<String>,
}

impl Metadata {
    pub fn effective_track_total(&self) -> Option<u32> {
        self.track_total
    }

    pub fn effective_disc_total(&self) -> Option<u32> {
        self.total_discs
    }
}

pub type AlbumMetadata = Album;
pub type TrackMetadata = Metadata;

/// Candidate scoring for smart studio origin matching.
pub fn score_tidal_candidate(
    album_title: &str,
    _album_artist: &str,
    performer: &str,
    track_title: &str,
    version: &str,
    expected_artist: &str,
    is_hires: bool,
) -> i32 {
    let mut score = 0i32;
    let alb_lower = album_title.to_lowercase();
    let perf_lower = performer.to_lowercase();
    let exp_lower = expected_artist.to_lowercase();
    let ver_lower = version.to_lowercase();
    let trk_lower = track_title.to_lowercase();

    if perf_lower.contains(&exp_lower) || exp_lower.contains(&perf_lower) {
        score += 30;
    }

    if is_hires {
        score += 20;
    }

    let live_keywords = [
        "live",
        "en vivo",
        "in concert",
        "bbc sessions",
        "bootleg",
        "tour",
    ];
    let is_live_expected = live_keywords.iter().any(|k| trk_lower.contains(k));
    let is_live_album = live_keywords
        .iter()
        .any(|k| alb_lower.contains(k) || ver_lower.contains(k));

    if !is_live_expected && is_live_album {
        score -= 50;
    }

    let studio_keywords = [
        "remaster",
        "remastered",
        "deluxe",
        "expanded",
        "studio",
        "original",
    ];
    if studio_keywords
        .iter()
        .any(|k| alb_lower.contains(k) || ver_lower.contains(k))
    {
        score += 15;
    }

    score
}

pub fn clean_title(title: &str) -> String {
    let unescaped = decode_html_entities(title);
    let unmojibake = clean_mojibake(&unescaped);
    let mut clean = unmojibake;
    for suffix in &[
        " (Remaster",
        " (Deluxe",
        " - Remaster",
        " - Live",
        " (Live",
        " (remaster",
        " (deluxe",
        " - remaster",
        " - live",
        " (live",
    ] {
        if let Some(pos) = clean.find(suffix) {
            clean.truncate(pos);
        }
    }
    clean.trim().to_lowercase()
}

pub fn title_matches(expected: &str, candidate: &str) -> bool {
    let clean_exp = clean_title(expected).to_lowercase().replace(" & ", " and ");
    let clean_cand = clean_title(candidate)
        .to_lowercase()
        .replace(" & ", " and ");
    if clean_exp == clean_cand {
        return true;
    }

    // #515: la contención solo cuenta en límites de palabra. Si el fragmento
    // está rodeado de un carácter alfanumérico forma parte de otra palabra:
    // "Love" no casa con "Lovely" ni "One" con "Someone". En CJK tampoco hay
    // espacios que separen palabras, pero un ideograma incrustado sigue siendo
    // alfanumérico, así que "愛" no casa con "愛情".
    let contains_at_word_boundary = |haystack: &str, needle: &str| {
        needle.is_empty()
            // Todas las apariciones, también las solapadas: `match_indices` solo
            // da las disjuntas y en «ShaLa La La» saltaría la que sí vale.
            || haystack
                .char_indices()
                .filter(|(start, _)| haystack[*start..].starts_with(needle))
                .any(|(start, _)| {
                    let before = haystack[..start].chars().next_back();
                    let after = haystack[start + needle.len()..].chars().next();
                    !before.is_some_and(char::is_alphanumeric)
                        && !after.is_some_and(char::is_alphanumeric)
                })
    };

    contains_at_word_boundary(&clean_cand, &clean_exp)
        || contains_at_word_boundary(&clean_exp, &clean_cand)
}

/// Separadores de créditos multiartista. Incluye las formas de ancho completo
/// (`、`, `，`, `／`, `＆`) porque los catálogos japoneses usan ésas y no las
/// ASCII: el mismo crédito llega como "A, B", "A、B" o "A／B" según el proveedor.
pub const ARTIST_CREDIT_SEPARATORS: [char; 9] = [',', ';', '&', '/', '|', '、', '，', '／', '＆'];

/// Quita anotaciones de rol entre paréntesis del crédito de artista, del tipo
/// `田中 望(CV:赤﨑千夏)` o `NAME（CV：NAME）`.
///
/// Los singles de seiyuu llegan así desde Spotify y ningún proveedor repite la
/// anotación igual: Qobuz y Tidal publican `田中 望` o el crédito romanizado
/// sin ella. Comparar el crédito literal hacía imposible el match por
/// metadatos justo en ese repertorio. Sólo se quitan los grupos cuyo contenido
/// empieza por `CV`, para no tocar nombres con paréntesis legítimos; un
/// paréntesis sin cerrar se conserva tal cual en vez de tragárselo.
pub fn strip_artist_role_annotations(artist: &str) -> String {
    let mut out = String::with_capacity(artist.len());
    let mut depth = 0usize;
    let mut opener = '(';
    let mut group = String::new();

    for ch in artist.chars() {
        match ch {
            '(' | '（' => {
                if depth == 0 {
                    opener = ch;
                    group.clear();
                } else {
                    group.push(ch);
                }
                depth += 1;
            }
            ')' | '）' => {
                if depth == 0 {
                    // Cierre sin apertura: no es una anotación, se conserva.
                    out.push(ch);
                    continue;
                }
                depth -= 1;
                if depth > 0 {
                    group.push(ch);
                    continue;
                }
                if !is_role_annotation(&group) {
                    out.push(opener);
                    out.push_str(&group);
                    out.push(ch);
                }
            }
            _ => {
                if depth == 0 {
                    out.push(ch);
                } else {
                    group.push(ch);
                }
            }
        }
    }

    if depth > 0 {
        out.push(opener);
        out.push_str(&group);
    }

    out.trim().to_string()
}

/// ¿El contenido de un paréntesis es una anotación de rol (`CV: …`)?
fn is_role_annotation(inner: &str) -> bool {
    let head = inner.trim().to_lowercase();
    head == "cv"
        || head.starts_with("cv:")
        || head.starts_with("cv：")
        || head.starts_with("cv ")
        || head.starts_with("cv.")
}

pub fn artist_matches(expected: &str, candidate: &str) -> bool {
    let exp_low = strip_artist_role_annotations(expected).to_lowercase();
    let cand_low = strip_artist_role_annotations(candidate).to_lowercase();
    if exp_low.is_empty() || cand_low.is_empty() {
        // `contains("")` es siempre cierto: un crédito vacío no identifica nada.
        return false;
    }
    exp_low == cand_low
        || cand_low.contains(&exp_low)
        || exp_low.contains(&cand_low)
        || clean_artist_parts_match(&exp_low, &cand_low)
}

fn clean_artist_parts_match(expected_lower: &str, found_lower: &str) -> bool {
    if found_lower.contains(expected_lower) {
        return true;
    }
    for ep in expected_lower
        .split(ARTIST_CREDIT_SEPARATORS)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        for fp in found_lower
            .split(ARTIST_CREDIT_SEPARATORS)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if ep == fp {
                return true;
            }
        }
    }
    false
}

pub fn score_tidal_release(track: &TidalTrack, expected_artist: &str) -> i32 {
    let alb_title = track.album.as_ref().map(|a| a.title.as_str()).unwrap_or("");
    let perf_owned = track.artist_name().unwrap_or_default();
    let perf_name = perf_owned.as_str();
    let is_hires = track
        .audio_quality
        .as_deref()
        .is_some_and(|q| crate::quality::normalize_audio_quality(q) == "hires");

    score_tidal_candidate(
        alb_title,
        perf_name,
        perf_name,
        &track.title,
        "",
        expected_artist,
        is_hires,
    )
}

static FEAT_KEYWORD_PATTERN: &str = r"(?:\bfeaturing\b|\bfeat\b\.?|\bft\b\.?)";

static BRACKET_FEAT_REGEX: OnceLock<Regex> = OnceLock::new();
static BARE_FEAT_REGEX: OnceLock<Regex> = OnceLock::new();
static AS_FEATURED_REGEX: OnceLock<Regex> = OnceLock::new();
static SPLIT_SEPARATORS_REGEX: OnceLock<Regex> = OnceLock::new();

/// Extracts featured collaborating artists from a track title.
///
/// Detects patterns such as:
/// - `(feat. Artista)` or `[feat. Artista]` or `{feat. Artista}`
/// - `(ft. Artista)` or `[ft. Artista]`
/// - `(featuring Artista)` or `[featuring Artista]`
/// - `feat. Artista` at the end or before a trailing dash separator
///
/// Supports multiple artists separated by `,`, `&`, or `and` (e.g. `(feat. A, B & C)`).
/// Excludes false positives like `BIRDS OF A FEATHER` or `as featured in ...`.
pub fn extract_featured_artists(title: &str) -> Vec<String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    let as_featured = AS_FEATURED_REGEX
        .get_or_init(|| Regex::new(r"(?i)\bas\s+featured\s+in\b").expect("Valid regex"));
    if as_featured.is_match(trimmed) {
        return Vec::new();
    }

    let bracket_re = BRACKET_FEAT_REGEX.get_or_init(|| {
        Regex::new(&format!(
            r"(?i)[\(\[\{{](?:[^\)\]\}}]*?\b)?{}\s*([^\)\]\}}]+)[\)\]\}}]",
            FEAT_KEYWORD_PATTERN
        ))
        .expect("Valid regex")
    });

    let bare_re = BARE_FEAT_REGEX.get_or_init(|| {
        Regex::new(&format!(
            r"(?i)(?:^|[\s_]){}\s*([^\-]+?)(?:\s+-\s+.*|$)",
            FEAT_KEYWORD_PATTERN
        ))
        .expect("Valid regex")
    });

    let raw_capture = if let Some(caps) = bracket_re.captures(trimmed) {
        caps.get(1).map(|m| m.as_str())
    } else if let Some(caps) = bare_re.captures(trimmed) {
        caps.get(1).map(|m| m.as_str())
    } else {
        None
    };

    let raw_text = match raw_capture {
        Some(text) => text.trim(),
        None => return Vec::new(),
    };

    if raw_text.is_empty() {
        return Vec::new();
    }

    // Protect known multi-word artist names containing internal commas like "Tyler, The Creator"
    let protected = raw_text
        .replace("Tyler, The Creator", "Tyler__COMMA_SPACE__The Creator")
        .replace("Tyler, the Creator", "Tyler__COMMA_SPACE__The Creator")
        .replace("Tyler,THE CREATOR", "Tyler__COMMA_SPACE__The Creator");

    let split_re = SPLIT_SEPARATORS_REGEX.get_or_init(|| {
        Regex::new(r"(?i)\s*(?:,\s*(?:and\s+)?|\s+and\s+|\s*&\s*)\s*").expect("Valid regex")
    });

    let mut result = Vec::new();
    for token in split_re.split(&protected) {
        let restored = token.replace("__COMMA_SPACE__", ", ");
        let mut cleaned = restored.trim();

        // Strip leading "with " or "+ " if present
        if cleaned.to_lowercase().starts_with("with ") {
            cleaned = cleaned[5..].trim();
        } else if cleaned.starts_with('+') {
            cleaned = cleaned[1..].trim();
        }

        // Strip surrounding quotes or brackets
        let cleaned = cleaned.trim_matches(|c| c == '\'' || c == '"' || c == '“' || c == '”');
        let cleaned = cleaned.trim();

        if !cleaned.is_empty()
            && !result
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(cleaned))
        {
            result.push(cleaned.to_string());
        }
    }

    result
}

/// Canonical title sanitation and collaborator extraction (TASK-67).
///
/// Detects and extracts variants such as:
/// - `(feat. ...)`, `(ft. ...)`, `(featuring ...)`, `(feat ...)`
/// - `[feat. ...]`, `[ft. ...]`, `[featuring ...]`, `[feat ...]`
/// - `{feat. ...}`, `{ft. ...}`, `{featuring ...}`, `{feat ...}`
/// - `feat. ...`, `ft. ...`, `featuring ...` (bare, at end or before delimiter)
///
/// Returns `(cleaned_title, extracted_featured_artists)`.
/// If no collaboration pattern matches or if the title is a false positive (e.g. "BIRDS OF A FEATHER",
/// "as featured in ..."), the title is preserved and the artist vector is empty.
pub fn clean_title_and_extract_featured(title: &str) -> (String, Vec<String>) {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return (String::new(), Vec::new());
    }

    let artists = extract_featured_artists(trimmed);
    if artists.is_empty() {
        return (trimmed.to_string(), Vec::new());
    }

    let bracket_re = BRACKET_FEAT_REGEX.get_or_init(|| {
        Regex::new(&format!(
            r"(?i)[\(\[\{{](?:[^\)\]\}}]*?\b)?{}\s*([^\)\]\}}]+)[\)\]\}}]",
            FEAT_KEYWORD_PATTERN
        ))
        .expect("Valid regex")
    });

    let bare_re = BARE_FEAT_REGEX.get_or_init(|| {
        Regex::new(&format!(
            r"(?i)(?:^|[\s_]){}\s*([^\-]+?)(?:\s+-\s+.*|$)",
            FEAT_KEYWORD_PATTERN
        ))
        .expect("Valid regex")
    });

    let mut cleaned = trimmed.to_string();

    if let Some(caps) = bracket_re.captures(trimmed) {
        if let Some(mat) = caps.get(0) {
            let start = mat.start();
            let end = mat.end();
            let actual_start = if trimmed[..start].ends_with(' ') {
                start - 1
            } else {
                start
            };
            cleaned = format!("{}{}", &trimmed[..actual_start], &trimmed[end..]);
        }
    } else if let Some(caps) = bare_re.captures(trimmed) {
        if let (Some(full_mat), Some(art_mat)) = (caps.get(0), caps.get(1)) {
            let start = full_mat.start();
            let end = art_mat.end();
            cleaned = format!("{}{}", &trimmed[..start], &trimmed[end..]);
        }
    }

    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");

    let no_empty_brackets = clean_empty_parentheticals(&collapsed);

    let mut clean_title = no_empty_brackets.trim().to_string();
    let trimmed_end = clean_title.trim_end_matches([' ', '-', ',']);
    if !trimmed_end.is_empty() {
        clean_title = trimmed_end.to_string();
    }

    if clean_title.is_empty() {
        clean_title = trimmed.to_string();
    }

    (clean_title, artists)
}

/// Decode common HTML entities (both named and numeric).
pub fn decode_html_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }

    let mut result = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '&' {
            let mut entity = String::with_capacity(10);
            let mut found_semi = false;
            while let Some(&next_c) = chars.peek() {
                if next_c == ';' {
                    chars.next();
                    found_semi = true;
                    break;
                }
                if next_c == '&' || next_c == ' ' || entity.len() > 10 {
                    break;
                }
                entity.push(chars.next().unwrap());
            }

            if found_semi {
                let lower = entity.to_lowercase();
                if let Some(decoded) = match lower.as_str() {
                    "amp" => Some('&'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "nbsp" => Some(' '),
                    "ndash" => Some('–'),
                    "mdash" => Some('—'),
                    "hellip" => Some('…'),
                    "lsquo" => Some('‘'),
                    "rsquo" => Some('’'),
                    "ldquo" => Some('“'),
                    "rdquo" => Some('”'),
                    "copy" => Some('©'),
                    "reg" => Some('®'),
                    "trade" => Some('™'),
                    "aacute" => Some('á'),
                    "eacute" => Some('é'),
                    "iacute" => Some('í'),
                    "oacute" => Some('ó'),
                    "uacute" => Some('ú'),
                    "ntilde" => Some('ñ'),
                    "uuml" => Some('ü'),
                    "ouml" => Some('ö'),
                    "auml" => Some('ä'),
                    "ccedil" => Some('ç'),
                    _ => {
                        if let Some(dec_str) = entity.strip_prefix('#') {
                            if let Some(hex_str) = dec_str
                                .strip_prefix('x')
                                .or_else(|| dec_str.strip_prefix('X'))
                            {
                                u32::from_str_radix(hex_str, 16)
                                    .ok()
                                    .and_then(char::from_u32)
                            } else {
                                dec_str.parse::<u32>().ok().and_then(char::from_u32)
                            }
                        } else {
                            None
                        }
                    }
                } {
                    result.push(decoded);
                } else {
                    result.push('&');
                    result.push_str(&entity);
                    result.push(';');
                }
            } else {
                result.push('&');
                result.push_str(&entity);
            }
        } else {
            result.push(c);
        }
    }

    result
}

/// Clean mojibake caused by UTF-8 bytes misinterpreted as ISO-8859-1 or Windows-1252.
pub fn clean_mojibake(s: &str) -> String {
    if !s.contains('Ã')
        && !s.contains('Â')
        && !s.contains("â")
        && !s.contains('â')
        && !s.contains("àº")
        && !s.contains("Àº")
        && !s.contains("Êº")
        && !s.contains("Ê»")
        && !s.contains("Ê¼")
    {
        return s.to_string();
    }

    // Direct fix for typical sequences
    let mut fixed = s.to_string();
    let direct_replacements = [
        ("Â¿", "¿"),
        ("Â¡", "¡"),
        ("àº", "ú"),
        ("Àº", "Ú"),
        ("Êº", "”"),
        ("Ê»", "“"),
        ("Ê¼", "”"),
        ("Ã¡", "á"),
        ("Ã©", "é"),
        ("Ã\u{AD}", "í"),
        ("Ã³", "ó"),
        ("Ãº", "ú"),
        ("Ã±", "ñ"),
        ("Ã", "Á"),
        ("Ã", "É"),
        ("Ã", "Í"),
        ("Ã", "Ó"),
        ("Ã", "Ú"),
        ("Ã", "Ñ"),
        ("Ã¼", "ü"),
        ("Ã¶", "ö"),
        ("Ã¤", "ä"),
        ("Ã", "Ü"),
        ("Ã", "Ö"),
        ("Ã", "Ä"),
        ("â", "–"),
        ("â", "—"),
        ("â", "’"),
        ("â", "‘"),
        ("â", "“"),
        ("â", "”"),
        ("â¦", "…"),
    ];

    for (from, to) in direct_replacements {
        if fixed.contains(from) {
            fixed = fixed.replace(from, to);
        }
    }

    // General fallback: try decoding as UTF-8 if chars fit in 0..=255
    if (fixed.contains('Ã') || fixed.contains('Â')) && fixed.chars().all(|c| (c as u32) <= 255) {
        let bytes: Vec<u8> = fixed.chars().map(|c| c as u8).collect();
        if let Ok(utf8_decoded) = std::str::from_utf8(&bytes) {
            if !utf8_decoded.contains('\u{FFFD}') {
                return utf8_decoded.to_string();
            }
        }
    }

    fixed
}

/// Strict sanitization for artist names:
/// - Strips accidental Qobuz `"Role\r - Name"` or `"Role\n - Name"` prefix if present
/// - Decodes HTML entities (`&amp;` -> `&`, etc.)
/// - Cleans mojibake
/// - Strips all internal newlines/carriage returns
/// - Strictly trims leading and trailing whitespace
pub fn sanitize_artist_name(raw: &str) -> String {
    let unescaped = decode_html_entities(raw);
    let unmojibake = clean_mojibake(&unescaped);

    // If it contains a carriage return or newline, the prefix is typically a technical/performer role
    // E.g. "Piano\r - Glenn Gould", "Recording Engineer\r - Tony Castle", "Synthesizer\r - Daft Punk"
    let candidate = if let Some(nl_pos) = unmojibake.find('\r').or_else(|| unmojibake.find('\n')) {
        let after_nl = &unmojibake[nl_pos + 1..];
        let trimmed_leading = after_nl.trim_start_matches(|c: char| {
            c == '-'
                || c == '–'
                || c == '—'
                || c == ':'
                || c == ' '
                || c == '\t'
                || c == '\r'
                || c == '\n'
        });
        if !trimmed_leading.trim().is_empty() {
            trimmed_leading
        } else {
            let before_nl = unmojibake[..nl_pos].trim_end_matches(|c: char| {
                c == '-'
                    || c == '–'
                    || c == '—'
                    || c == ':'
                    || c == ' '
                    || c == '\t'
                    || c == '\r'
                    || c == '\n'
            });
            before_nl
        }
    } else {
        &unmojibake
    };

    // Remove any leftover control characters (\r, \n, \t, etc.), collapse whitespace, and trim
    let stripped: String = candidate
        .chars()
        .map(|c| {
            if c == '\r' || c == '\n' || c == '\t' || (c.is_control() && c != ' ') {
                ' '
            } else {
                c
            }
        })
        .collect();

    let mut cleaned = stripped
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();

    // TASK-68: Strip Qobuz technical role prefixes/suffixes if present
    // e.g. "Guitar - Juan Perez" -> "Juan Perez", "Producer: Quincy Jones" -> "Quincy Jones"
    if let Some((clean_name, role)) = split_technical_role_and_name(&cleaned) {
        if is_technical_role(&role) && !clean_name.is_empty() {
            cleaned = clean_name;
        }
    }

    if is_various_artists_variant(&cleaned) {
        return CANONICAL_VARIOUS_ARTISTS.to_string();
    }

    cleaned
}

/// Helper to clean empty parenthesis or brackets left behind after control characters or empty tags are stripped.
fn clean_empty_parentheticals(s: &str) -> String {
    let mut cleaned = s
        .replace("()", "")
        .replace("( )", "")
        .replace("[]", "")
        .replace("[ ]", "");
    while cleaned.contains("  ") {
        cleaned = cleaned.replace("  ", " ");
    }
    cleaned.trim().to_string()
}

/// Strict sanitization for album titles:
/// - Decodes HTML entities
/// - Cleans mojibake
/// - Strips leading/trailing whitespace and collapses internal consecutive whitespace (including tabs, newlines) to a single space
/// - Eliminates embedded control characters and cleans empty parentheticals left by stripped controls
pub fn sanitize_album_title(raw: &str) -> String {
    let unescaped = decode_html_entities(raw);
    let unmojibake = clean_mojibake(&unescaped);
    let no_controls: String = unmojibake
        .chars()
        .map(|c| {
            if c == '\r' || c == '\n' || c == '\t' || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let collapsed = no_controls.split_whitespace().collect::<Vec<_>>().join(" ");
    clean_empty_parentheticals(&collapsed)
}

/// Strict sanitization for track titles:
/// - Decodes HTML entities
/// - Cleans mojibake
/// - Strips leading/trailing whitespace and collapses internal consecutive whitespace (including tabs, newlines) to a single space
/// - Eliminates embedded control characters and cleans empty parentheticals left by stripped controls
pub fn sanitize_track_title(raw: &str) -> String {
    let unescaped = decode_html_entities(raw);
    let unmojibake = clean_mojibake(&unescaped);
    let no_controls: String = unmojibake
        .chars()
        .map(|c| {
            if c == '\r' || c == '\n' || c == '\t' || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let collapsed = no_controls.split_whitespace().collect::<Vec<_>>().join(" ");
    clean_empty_parentheticals(&collapsed)
}

/// Check if an album title contains remaster or special edition markers.
pub fn has_album_remaster_marker(album_title: &str) -> bool {
    let lower = album_title.to_ascii_lowercase();
    let markers = [
        "remaster",
        "remastered",
        "deluxe",
        "anniversary",
        "expanded",
        "reissue",
        "re-issue",
        "special edition",
        "collector's edition",
        "collectors edition",
    ];
    markers.iter().any(|m| lower.contains(m))
}

fn contains_remaster_keyword(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.contains("remaster") || lower.contains("anniversary") || lower.contains("deluxe")
}

fn strip_remaster_keywords(s: &str) -> String {
    static REMASTER_KEYWORD_REGEX: OnceLock<Regex> = OnceLock::new();
    let re = REMASTER_KEYWORD_REGEX.get_or_init(|| {
        Regex::new(r"(?i)\b(?:19\d\d|20\d\d|\d+(?:st|nd|rd|th))?\s*[-–—]?\s*(?:digital(?:ly)?\s+)?(?:remaster(?:ed|ing|s)?|anniversary|deluxe)(?:\s+(?:version|edition|mix))?\s*(?:19\d\d|20\d\d)?\b").unwrap()
    });
    re.replace_all(s, "").to_string()
}

fn clean_bracket_inner(inner: &str) -> String {
    static INNER_SPLIT_REGEX: OnceLock<Regex> = OnceLock::new();
    let split_regex =
        INNER_SPLIT_REGEX.get_or_init(|| Regex::new(r"\s*[/|;]\s*|\s*,\s*|\s+[-–—]\s+").unwrap());

    let parts: Vec<&str> = split_regex.split(inner).collect();
    let mut kept_parts: Vec<String> = Vec::new();

    for part in parts {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if contains_remaster_keyword(trimmed) {
            let stripped = strip_remaster_keywords(trimmed);
            let cleaned = stripped
                .trim_matches(|c: char| c.is_whitespace() || "/-–—,;|".contains(c))
                .trim();
            if !cleaned.is_empty() {
                kept_parts.push(cleaned.to_string());
            }
        } else {
            kept_parts.push(trimmed.to_string());
        }
    }

    if kept_parts.is_empty() {
        String::new()
    } else {
        kept_parts.join(" / ")
    }
}

fn process_bracketed_remaster(title: &str) -> String {
    let mut result = String::with_capacity(title.len());
    let chars: Vec<char> = title.chars().collect();
    let n = chars.len();
    let mut i = 0;

    while i < n {
        let ch = chars[i];
        if ch == '(' || ch == '[' {
            let close_char = if ch == '(' { ')' } else { ']' };
            let mut depth = 1;
            let mut j = i + 1;
            while j < n && depth > 0 {
                if chars[j] == ch {
                    depth += 1;
                } else if chars[j] == close_char {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                j += 1;
            }

            if depth == 0 && j < n {
                let inner: String = chars[i + 1..j].iter().collect();
                if contains_remaster_keyword(&inner) {
                    let cleaned = clean_bracket_inner(&inner);
                    if !cleaned.is_empty() {
                        result.push(ch);
                        result.push_str(&cleaned);
                        result.push(close_char);
                    }
                } else {
                    let slice: String = chars[i..=j].iter().collect();
                    result.push_str(&slice);
                }
                i = j + 1;
                continue;
            }
        }
        result.push(ch);
        i += 1;
    }

    result
}

fn process_hyphen_remaster(title: &str) -> String {
    static TRAILING_REMASTER_REGEX: OnceLock<Regex> = OnceLock::new();
    let re = TRAILING_REMASTER_REGEX.get_or_init(|| {
        Regex::new(r"(?i)\s+[-–—]\s+(?:(?:\d{4}\s+)?[-–—]?\s*(?:digital(?:ly)?\s+)?(?:remaster(?:ed|ing|s)?|anniversary|deluxe)(?:\s+(?:version|edition|mix))?(?:\s+\d{4})?)\s*$").unwrap()
    });

    let stripped = re.replace(title, "");
    if stripped.len() != title.len() {
        return stripped.trim().to_string();
    }

    if let Some(pos) = title.rfind(" - ") {
        let prefix = &title[..pos];
        let suffix = &title[pos + 3..];
        let trimmed_suffix = suffix.trim();

        if contains_remaster_keyword(trimmed_suffix) {
            let cleaned_suffix = clean_bracket_inner(trimmed_suffix);
            if cleaned_suffix.is_empty() {
                return prefix.trim().to_string();
            } else if cleaned_suffix != trimmed_suffix {
                return format!("{} - {}", prefix.trim(), cleaned_suffix);
            }
        }
    }

    title.to_string()
}

fn finalize_cleaned_title(title: &str) -> String {
    let collapsed = title.split_whitespace().collect::<Vec<_>>().join(" ");

    let mut result = collapsed.trim();
    while let Some(stripped) = result
        .strip_suffix(" -")
        .or_else(|| result.strip_suffix(" –"))
        .or_else(|| result.strip_suffix(" —"))
    {
        result = stripped.trim();
    }

    clean_empty_parentheticals(result)
}

/// Purges redundant remaster suffixes from `track_title` if `album_title`
/// already declares the remaster/edition.
///
/// Preserves legitimate variant markers such as `(Live)`, `(Acoustic)`,
/// `(Radio Edit)`, `(Remix)`, `(Extended Mix)`.
///
/// If `album_title` does not contain remaster markers, `track_title` is
/// preserved with its remaster suffix intact.
pub fn strip_redundant_remaster(track_title: &str, album_title: &str) -> String {
    let trimmed_track = track_title.trim();
    if trimmed_track.is_empty() {
        return String::new();
    }

    if !has_album_remaster_marker(album_title) {
        return trimmed_track.to_string();
    }

    let after_brackets = process_bracketed_remaster(trimmed_track);
    let after_hyphen = process_hyphen_remaster(&after_brackets);
    finalize_cleaned_title(&after_hyphen)
}

static CREDIT_ROLE_REGEX: OnceLock<Regex> = OnceLock::new();
static CREDIT_COLON_REGEX: OnceLock<Regex> = OnceLock::new();

/// Canonical list of known technical, musical, and production roles / instruments.
pub const KNOWN_TECHNICAL_ROLES: &[&str] = &[
    // Vocals
    "vocal",
    "vocals",
    "lead vocal",
    "lead vocals",
    "backing vocal",
    "backing vocals",
    "background vocal",
    "background vocals",
    "additional vocals",
    "guest vocals",
    "singer",
    "voice",
    "voices",
    "choir",
    "chorus",
    "soloist",
    "tenor",
    "soprano",
    "alto",
    "baritone",
    "bass vocals",
    "mezzo-soprano",
    "mezzo soprano",
    "countertenor",
    // Strings
    "guitar",
    "guitars",
    "electric guitar",
    "acoustic guitar",
    "classical guitar",
    "lead guitar",
    "rhythm guitar",
    "12-string guitar",
    "12 string guitar",
    "bass guitar",
    "bass",
    "basses",
    "upright bass",
    "double bass",
    "contrabass",
    "acoustic bass",
    "electric bass",
    "fretless bass",
    "violin",
    "violins",
    "viola",
    "violas",
    "cello",
    "cellos",
    "violoncello",
    "strings",
    "harp",
    "fiddle",
    "banjo",
    "mandolin",
    "ukulele",
    "lute",
    "sitar",
    "pedal steel",
    "pedal steel guitar",
    "lap steel",
    "lap steel guitar",
    "dulcimer",
    // Keyboards
    "piano",
    "pianos",
    "grand piano",
    "acoustic piano",
    "electric piano",
    "upright piano",
    "keyboard",
    "keyboards",
    "organ",
    "organs",
    "hammond organ",
    "pipe organ",
    "synthesizer",
    "synthesizers",
    "synth",
    "synths",
    "clavinet",
    "harpsichord",
    "celesta",
    "accordion",
    "rhodes",
    "fender rhodes",
    "mellotron",
    "wurlitzer",
    // Drums & Percussion
    "drums",
    "drum",
    "drum kit",
    "percussion",
    "percussions",
    "timpani",
    "cymbals",
    "snare",
    "snare drum",
    "bass drum",
    "hi-hat",
    "toms",
    "tambourine",
    "congas",
    "conga",
    "bongos",
    "bongo",
    "cajon",
    "djembe",
    "marimba",
    "vibraphone",
    "xylophone",
    "glockenspiel",
    "chimes",
    "shaker",
    "shakers",
    "triangle",
    "cowbell",
    "steel drums",
    "handclaps",
    // Brass
    "trumpet",
    "trumpets",
    "trombone",
    "trombones",
    "bass trombone",
    "tuba",
    "tubas",
    "french horn",
    "horn",
    "horns",
    "cornet",
    "brass",
    "flugelhorn",
    "euphonium",
    // Woodwinds
    "saxophone",
    "saxophones",
    "sax",
    "alto saxophone",
    "tenor saxophone",
    "baritone saxophone",
    "soprano saxophone",
    "alto sax",
    "tenor sax",
    "baritone sax",
    "soprano sax",
    "flute",
    "flutes",
    "clarinet",
    "clarinets",
    "bass clarinet",
    "oboe",
    "oboes",
    "english horn",
    "bassoon",
    "bassoons",
    "contrabassoon",
    "piccolo",
    "recorder",
    "woodwinds",
    "woodwind",
    "harmonica",
    "bagpipes",
    // Production & Engineering
    "producer",
    "producers",
    "co-producer",
    "executive producer",
    "associate producer",
    "additional producer",
    "produced by",
    "mixer",
    "mixers",
    "mixing",
    "mixing engineer",
    "mixed by",
    "sound engineer",
    "audio engineer",
    "recording engineer",
    "engineer",
    "engineers",
    "recording",
    "balance engineer",
    "tracking engineer",
    "assistant engineer",
    "studio engineer",
    "mastering engineer",
    "mastering",
    "mastered by",
    "remastering engineer",
    "remastering",
    "remastered by",
    "editing engineer",
    "editing",
    "editor",
    "audio editor",
    "programmer",
    "programming",
    "drum programming",
    "synth programming",
    "arranger",
    "arrangement",
    "arranged by",
    "orchestrator",
    "orchestration",
    "conductor",
    "conducted by",
    "director",
    "musical director",
    "orchestra director",
    "choir director",
    "composer",
    "composers",
    "composed by",
    "music by",
    "songwriter",
    "songwriters",
    "writer",
    "writers",
    "written by",
    "lyricist",
    "lyricists",
    "lyrics by",
    "author",
    "dj",
    "turntables",
    "sampler",
    "samples",
    "sound design",
    "sound designer",
    "ensemble",
    "orchestra",
    "performer",
    "performers",
];

const CORE_ROLE_NOUNS: &[&str] = &[
    "guitar",
    "guitars",
    "bass",
    "basses",
    "drum",
    "drums",
    "percussion",
    "percussions",
    "vocal",
    "vocals",
    "voice",
    "voices",
    "singer",
    "singers",
    "piano",
    "pianos",
    "keyboard",
    "keyboards",
    "organ",
    "organs",
    "synth",
    "synths",
    "synthesizer",
    "synthesizers",
    "violin",
    "violins",
    "viola",
    "violas",
    "cello",
    "cellos",
    "violoncello",
    "trumpet",
    "trumpets",
    "trombone",
    "trombones",
    "tuba",
    "tubas",
    "horn",
    "horns",
    "saxophone",
    "saxophones",
    "sax",
    "flute",
    "flutes",
    "clarinet",
    "clarinets",
    "oboe",
    "oboes",
    "bassoon",
    "bassoons",
    "strings",
    "brass",
    "woodwinds",
    "harp",
    "banjo",
    "mandolin",
    "producer",
    "producers",
    "engineer",
    "engineers",
    "mixer",
    "mixers",
    "arranger",
    "arrangers",
    "conductor",
    "conductors",
    "composer",
    "composers",
    "writer",
    "writers",
    "songwriter",
    "songwriters",
    "lyricist",
    "lyricists",
    "choir",
    "chorus",
    "orchestra",
    "ensemble",
    "director",
    "programmer",
    "performer",
    "performers",
];

fn is_single_technical_role(s: &str) -> bool {
    let trimmed = s.trim().to_lowercase();
    if trimmed.is_empty() {
        return false;
    }
    if KNOWN_TECHNICAL_ROLES.contains(&trimmed.as_str()) {
        return true;
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() >= 2 {
        if let Some(last_word) = words.last() {
            if CORE_ROLE_NOUNS.contains(last_word) {
                return true;
            }
        }
    }
    false
}

/// Checks if a string represents a known technical, musical, or production role.
pub fn is_technical_role(role: &str) -> bool {
    let trimmed = role.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_lowercase();

    if KNOWN_TECHNICAL_ROLES.contains(&lower.as_str()) {
        return true;
    }

    if lower.contains(',') || lower.contains('/') || lower.contains('&') || lower.contains(" and ")
    {
        let parts: Vec<&str> = lower
            .split([',', '/', '&'])
            .flat_map(|p| p.split(" and "))
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .collect();
        if !parts.is_empty() && parts.iter().all(|p| is_single_technical_role(p)) {
            return true;
        }
    }

    is_single_technical_role(&lower)
}

/// Attempts to split a technical role and clean artist name from strings like:
/// - `"Guitar - Juan Perez"` -> `Some(("Juan Perez", "Guitar"))`
/// - `"Choir - Coro de Praga"` -> `Some(("Coro de Praga", "Choir"))`
/// - `"Freddie Mercury - Vocals, Piano"` -> `Some(("Freddie Mercury", "Vocals, Piano"))`
/// - `"Guitar, Juan Perez"` -> `Some(("Juan Perez", "Guitar"))`
/// - `"Juan Perez, Guitar"` -> `Some(("Juan Perez", "Guitar"))`
/// - `"Producer: Quincy Jones"` -> `Some(("Quincy Jones", "Producer"))`
pub fn split_technical_role_and_name(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. Colon separator: "Producer: Quincy Jones"
    if let Some(pos) = trimmed.find(':') {
        let left = trimmed[..pos].trim();
        let right = trimmed[pos + 1..].trim();
        if is_technical_role(left) && !right.is_empty() {
            return Some((right.to_string(), left.to_string()));
        }
    }

    // 2. Dash separators with whitespace: " - ", " – ", " — "
    let dash_patterns = [" - ", " – ", " — "];
    for pattern in dash_patterns {
        if let Some(pos) = trimmed.find(pattern) {
            let left = trimmed[..pos].trim();
            let right = trimmed[pos + pattern.len()..].trim();
            if is_technical_role(left) && !right.is_empty() {
                return Some((right.to_string(), left.to_string()));
            } else if is_technical_role(right) && !left.is_empty() {
                return Some((left.to_string(), right.to_string()));
            }
        }
    }

    // 3. Comma separator: "Guitar, Juan Perez" or "Juan Perez, Guitar"
    // Only if single comma without semicolon or newline, and no dash pattern
    if !trimmed.contains(';')
        && !trimmed.contains('\n')
        && !trimmed.contains('\r')
        && !trimmed.contains(" - ")
        && !trimmed.contains(" – ")
        && !trimmed.contains(" — ")
    {
        let comma_count = trimmed.chars().filter(|&c| c == ',').count();
        if comma_count == 1 {
            if let Some(pos) = trimmed.find(',') {
                let left = trimmed[..pos].trim();
                let right = trimmed[pos + 1..].trim();
                if is_technical_role(left) && !right.is_empty() && !is_technical_role(right) {
                    return Some((right.to_string(), left.to_string()));
                } else if is_technical_role(right) && !left.is_empty() && !is_technical_role(left) {
                    return Some((left.to_string(), right.to_string()));
                }
            }
        }
    }

    None
}

/// Checks whether an artist candidate name starts with a known technical role prefix (e.g. "Guitar - ...").
pub fn has_technical_role_prefix(name: &str) -> bool {
    let trimmed = name.trim();
    if let Some((clean_name, role)) = split_technical_role_and_name(trimmed) {
        if is_technical_role(&role) && !clean_name.is_empty() {
            return true;
        }
    }
    false
}

fn clean_credit_role_helper(raw: &str, default_role: &str) -> String {
    let clean = decode_html_entities(raw)
        .chars()
        .map(|c| {
            if c == '\r' || c == '\n' || c == '\t' || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    if clean.is_empty() {
        default_role.to_string()
    } else {
        clean
    }
}

/// Extracts role and clean artist name from a credit entry segment.
///
/// Specifically parses formats like:
/// - `"Piano\r - Glenn Gould"` -> `("Glenn Gould", "Piano")`
/// - `"Guitar - Juan Perez"` -> `("Juan Perez", "Guitar")`
/// - `"Choir - Coro de Praga"` -> `("Coro de Praga", "Choir")`
/// - `"Producer: Quincy Jones"` -> `("Quincy Jones", "Producer")`
/// - `"Freddie Mercury - Vocals, Piano"` -> `("Freddie Mercury", "Vocals, Piano")`
/// - `"Guitar, Juan Perez"` -> `("Juan Perez", "Guitar")`
///
/// If no role format is found, returns `(sanitize_artist_name(raw), default_role)`.
pub fn parse_credit_role_and_name(raw: &str, default_role: &str) -> (String, String) {
    let re = CREDIT_ROLE_REGEX.get_or_init(|| {
        Regex::new(r"(?s)^([^\r\n]+?)[\r\n]+[\t ]*[-–—:]?[\t ]*(.+)$").expect("Valid regex")
    });
    let re_colon = CREDIT_COLON_REGEX
        .get_or_init(|| Regex::new(r"^([A-Za-z0-9 /&_-]+?):\s*(.+)$").expect("Valid regex"));

    let trimmed = raw.trim();
    if let Some(caps) = re.captures(trimmed) {
        let raw_role = caps.get(1).map(|m| m.as_str()).unwrap_or(default_role);
        let raw_name = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let clean_role = clean_credit_role_helper(raw_role, default_role);
        let clean_name = sanitize_artist_name(raw_name);
        (clean_name, clean_role)
    } else if let Some(caps) = re_colon.captures(trimmed) {
        let raw_role = caps.get(1).map(|m| m.as_str()).unwrap_or(default_role);
        let raw_name = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let clean_role = clean_credit_role_helper(raw_role, default_role);
        let clean_name = sanitize_artist_name(raw_name);
        (clean_name, clean_role)
    } else if let Some((clean_name, extracted_role)) = split_technical_role_and_name(trimmed) {
        let clean_role = clean_credit_role_helper(&extracted_role, default_role);
        let clean_name = sanitize_artist_name(&clean_name);
        (clean_name, clean_role)
    } else {
        let clean_default_role = clean_credit_role_helper(default_role, default_role);
        (sanitize_artist_name(raw), clean_default_role)
    }
}

/// Parses Qobuz's name-first credit list (`"Name, Role, Role - Name, Role"`).
///
/// Qobuz serializes `performers` in that shape (`scripts/services/qobuz_service.py`),
/// with `" - "` separating people and commas separating a person from their
/// roles. Returns `None` for any other shape so the generic splitter handles it.
fn parse_qobuz_credit_list(raw: &str, default_role: &str) -> Option<Vec<(String, String)>> {
    let segments: Vec<&str> = raw.split(" - ").collect();
    if segments.len() < 2 {
        return None;
    }

    let mut parsed = Vec::with_capacity(segments.len());
    for segment in segments {
        let mut fields = segment.split(',').map(str::trim);
        let name = fields.next().unwrap_or("");
        let roles: Vec<&str> = fields.filter(|field| !field.is_empty()).collect();
        // Role-first lists also contain " - " ("Guitar - Juan Perez, Choir
        // - Coro de Praga"); their first field is the role, not a person.
        if name.is_empty() || roles.is_empty() || is_technical_role(name) {
            return None;
        }

        let clean_name = sanitize_artist_name(&name.replace("__COMMA_SPACE__", ", "));
        if clean_name.is_empty() || matches!(clean_name.as_str(), "???" | "null" | "None") {
            continue;
        }
        parsed.push((
            clean_name,
            clean_credit_role_helper(&roles.join(", "), default_role),
        ));
    }

    Some(parsed)
}

/// Splits a raw credit string into individual entries, extracting their roles and clean names.
///
/// Handles multi-entry lists delimited by commas, semicolons, or entry-separating
/// newlines, Qobuz's name-first `"Name, Role - …"` lists, and serialized JSON
/// performer objects.
pub fn parse_credits_string(raw: &str, default_role: &str) -> Vec<(String, String)> {
    let trimmed_raw = raw.trim();
    if trimmed_raw.is_empty() {
        return Vec::new();
    }

    // Support JSON objects from Qobuz e.g. {"guitar":"Brian May","main":"Freddie Mercury - Vocals, Piano"}
    if trimmed_raw.starts_with('{') && trimmed_raw.ends_with('}') {
        if let Ok(serde_json::Value::Object(map)) =
            serde_json::from_str::<serde_json::Value>(trimmed_raw)
        {
            let mut result = Vec::new();
            for (key, val) in map {
                if let Some(s) = val.as_str() {
                    let fallback_role = if is_technical_role(&key) {
                        &key
                    } else {
                        default_role
                    };
                    let (name, role) = parse_credit_role_and_name(s, fallback_role);
                    let clean_name = sanitize_artist_name(&name);
                    if !clean_name.is_empty()
                        && clean_name != "???"
                        && clean_name != "null"
                        && clean_name != "None"
                    {
                        result.push((clean_name, role));
                    }
                }
            }
            if !result.is_empty() {
                return result;
            }
        }
    }

    let mut entries = Vec::new();

    // Protect "Tyler, The Creator" etc from naive comma split
    let protected = raw
        .replace("Tyler, The Creator", "Tyler__COMMA_SPACE__The Creator")
        .replace("Tyler, the Creator", "Tyler__COMMA_SPACE__The Creator")
        .replace("Tyler,THE CREATOR", "Tyler__COMMA_SPACE__The Creator");

    // Qobuz sends "Name, Role - Name, Role": split people before roles.
    if let Some(qobuz_credits) = parse_qobuz_credit_list(&protected, default_role) {
        return qobuz_credits;
    }

    // Split on commas, semicolons, or newlines that are NOT followed by "- " or ":"
    let mut current = String::new();
    let chars: Vec<char> = protected.chars().collect();
    let len = chars.len();
    let mut i = 0;

    while i < len {
        let c = chars[i];
        if c == ',' || c == ';' {
            if !current.trim().is_empty() {
                entries.push(current.trim().to_string());
                current.clear();
            }
            i += 1;
        } else if c == '\n' || c == '\r' {
            // Check if what follows is optional whitespace then '-' or ':'
            let mut j = i + 1;
            while j < len
                && (chars[j] == '\r' || chars[j] == '\n' || chars[j] == ' ' || chars[j] == '\t')
            {
                j += 1;
            }
            if j < len && (chars[j] == '-' || chars[j] == '–' || chars[j] == '—' || chars[j] == ':')
            {
                // This newline is part of "\r - ", keep it inside current entry
                current.push(c);
                i += 1;
            } else {
                // This newline separates distinct credit entries
                if !current.trim().is_empty() {
                    entries.push(current.trim().to_string());
                    current.clear();
                }
                i += 1;
            }
        } else {
            current.push(c);
            i += 1;
        }
    }

    if !current.trim().is_empty() {
        entries.push(current.trim().to_string());
    }

    // If exactly two parts and one is a technical role (e.g. "Guitar, Juan Perez" or "Juan Perez, Guitar"),
    // treat as a single credit rather than two separate artists.
    if entries.len() == 2 {
        if is_technical_role(&entries[0]) && !is_technical_role(&entries[1]) {
            let clean_name = sanitize_artist_name(&entries[1]);
            let role = clean_credit_role_helper(&entries[0], default_role);
            if !clean_name.is_empty()
                && clean_name != "???"
                && clean_name != "null"
                && clean_name != "None"
            {
                return vec![(clean_name, role)];
            }
        } else if is_technical_role(&entries[1]) && !is_technical_role(&entries[0]) {
            let clean_name = sanitize_artist_name(&entries[0]);
            let role = clean_credit_role_helper(&entries[1], default_role);
            if !clean_name.is_empty()
                && clean_name != "???"
                && clean_name != "null"
                && clean_name != "None"
            {
                return vec![(clean_name, role)];
            }
        }
    }

    let mut result = Vec::new();
    for entry in entries {
        let restored = entry.replace("__COMMA_SPACE__", ", ");
        let (name, role) = parse_credit_role_and_name(&restored, default_role);
        let clean_name = sanitize_artist_name(&name);
        if !clean_name.is_empty()
            && clean_name != "???"
            && clean_name != "null"
            && clean_name != "None"
        {
            result.push((clean_name, role));
        }
    }

    result
}

/// Quita la repetición de un aviso de copyright (#851): Qobuz sirve a veces
/// `"2020 Sello 2020 Sello"` o `"2020 Sello / 2020 Sello"`. Colapsa los
/// espacios y, si el texto entero es la misma frase repetida (sin distinguir
/// mayúsculas), deja una sola copia. Un aviso con dos textos distintos
/// ("℗ 2020 X © 2020 Y") se conserva tal cual.
pub fn dedupe_copyright(raw: &str) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");

    for separator in [" / ", " | ", "; ", ", "] {
        let parts: Vec<&str> = collapsed.split(separator).map(str::trim).collect();
        if parts.len() > 1
            && !parts[0].is_empty()
            && parts[1..].iter().all(|p| p.eq_ignore_ascii_case(parts[0]))
        {
            return parts[0].to_string();
        }
    }

    let words: Vec<&str> = collapsed.split(' ').collect();
    for copies in (2..=words.len()).rev() {
        if !words.len().is_multiple_of(copies) {
            continue;
        }
        let size = words.len() / copies;
        let first = &words[..size];
        let repeated = words.chunks(size).skip(1).all(|chunk| {
            chunk
                .iter()
                .zip(first)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        });
        if repeated {
            return first.join(" ");
        }
    }
    collapsed
}

#[cfg(test)]
mod copyright_dedupe_tests {
    use super::dedupe_copyright;

    #[test]
    fn a_phrase_repeated_back_to_back_is_kept_once() {
        assert_eq!(
            dedupe_copyright("2020 Sello Ejemplo 2020 Sello Ejemplo"),
            "2020 Sello Ejemplo"
        );
        assert_eq!(
            dedupe_copyright("℗ 2020 Sello ℗ 2020 Sello ℗ 2020 Sello"),
            "℗ 2020 Sello"
        );
        assert_eq!(dedupe_copyright("2020 SELLO  2020 sello"), "2020 SELLO");
    }

    #[test]
    fn a_phrase_repeated_around_a_separator_is_kept_once() {
        assert_eq!(dedupe_copyright("2020 Sello / 2020 Sello"), "2020 Sello");
        assert_eq!(dedupe_copyright("2020 Sello; 2020 Sello"), "2020 Sello");
    }

    #[test]
    fn distinct_notices_are_left_alone() {
        assert_eq!(dedupe_copyright("2020 Sello Ejemplo"), "2020 Sello Ejemplo");
        assert_eq!(
            dedupe_copyright("℗ 2020 Sello A © 2020 Sello B"),
            "℗ 2020 Sello A © 2020 Sello B"
        );
        assert_eq!(
            dedupe_copyright("2020 Sello / 2021 Sello"),
            "2020 Sello / 2021 Sello"
        );
        assert_eq!(dedupe_copyright("  2020   Sello  "), "2020 Sello");
        assert_eq!(dedupe_copyright(""), "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tidal_track_album_title_does_not_fallback_to_title() {
        let track_without_album = TidalTrack {
            id: 12345,
            title: "Standalone Single".to_string(),
            version: None,
            isrc: Some("US1234567890".to_string()),
            duration: 210,
            audio_quality: Some("HI_RES_LOSSLESS".to_string()),
            album: None,
            artist: Some(TidalArtist {
                id: Some(1),
                name: "Artist".to_string(),
            }),
            artists: None,
            track_number: Some(1),
            volume_number: Some(1),
            media_metadata: None,
            bpm: None,
            copyright: None,
            explicit: None,
        };

        // Must strictly return None, NOT "Standalone Single"!
        assert_eq!(track_without_album.album_title(), None);
        assert_eq!(track_without_album.clean_title(), "Standalone Single");
        assert_eq!(
            track_without_album.artist_name(),
            Some("Artist".to_string())
        );
    }

    #[test]
    fn test_clean_title_remaster_strip() {
        assert_eq!(clean_title("Heroes - Remastered"), "heroes");
        assert_eq!(clean_title("Heroes (Remastered 2017)"), "heroes");
        assert_eq!(clean_title("Apologize"), "apologize");
    }

    /// #515: la contención solo casa en límites de palabra. En latín "Love" no
    /// casa con "Lovely" ni "One" con "Someone"; en CJK no hay espacios que
    /// separen palabras, pero un ideograma suelto dentro de uno más largo
    /// tampoco casa porque el carácter vecino es alfanumérico.
    #[test]
    fn test_title_matches_rejects_containment_inside_a_longer_title() {
        let rejections = [
            ("Love", "Lovely"),
            ("Lovely", "Love"),
            ("One", "Someone"),
            ("Someone", "One"),
            ("愛", "愛情"),
            ("愛情", "愛"),
        ];

        for (expected, candidate) in rejections {
            assert!(
                !title_matches(expected, candidate),
                "{expected:?} no debe casar por contención con {candidate:?}"
            );
        }
    }

    #[test]
    fn test_scoring_studio_vs_live() {
        let studio_score = score_tidal_candidate(
            "Heroes (Deluxe Edition)",
            "David Bowie",
            "David Bowie",
            "Heroes",
            "",
            "David Bowie",
            true,
        );

        let live_score = score_tidal_candidate(
            "Live in Berlin 1978",
            "David Bowie",
            "David Bowie",
            "Heroes",
            "",
            "David Bowie",
            true,
        );

        assert!(
            studio_score > live_score,
            "Studio candidate should score higher than live album when studio expected"
        );
    }

    #[test]
    fn test_is_valid_isrc_and_numeric_rejection() {
        // Valid ISRCs
        assert!(is_valid_isrc("USRC17607839"));
        assert!(is_valid_isrc("GBAYE0601477"));
        assert!(is_valid_isrc("FR6V81200045"));

        // Invalid: Numeric Provider IDs (e.g. Tidal track ID treated as ISRC)
        assert!(!is_valid_isrc("134683067"));
        assert!(!is_valid_isrc("280721704"));
        assert!(!is_valid_isrc("123456789012")); // 12 digits but no country code letters

        // Invalid lengths / chars
        assert!(!is_valid_isrc(""));
        assert!(!is_valid_isrc("US-RC1-76-07839")); // dashes
        assert!(!is_valid_isrc("SHORT"));
    }

    #[test]
    fn test_placeholder_detection() {
        assert!(is_placeholder_title("Tidal Track 134683067"));
        assert!(is_placeholder_title("Unknown Track"));
        assert!(is_placeholder_title(""));
        assert!(!is_placeholder_title("Bohemian Rhapsody"));

        assert!(is_placeholder_artist("Unknown Artist"));
        assert!(is_placeholder_artist("Unknown"));
        assert!(is_placeholder_artist(""));
        assert!(!is_placeholder_artist("Queen"));

        assert!(is_placeholder_album("Unknown Album"));
        assert!(is_placeholder_album(""));
        assert!(!is_placeholder_album("A Night at the Opera"));
    }

    #[test]
    fn test_provider_track_identity_sanitization() {
        let ident = ProviderTrackIdentity {
            service_id: 3,
            service_name: "tidal".to_string(),
            service_track_id: "134683067".to_string(),
            isrc: Some("134683067".to_string()), // invalid numeric ISRC
            provider_album_id: Some("134683060".to_string()),
            provider_artist_id: Some("3567".to_string()),
            title: Some("Tidal Track 134683067".to_string()),
            artist: Some("Unknown Artist".to_string()),
            album: None,
            duration_ms: Some(210000),
            track_number: Some(1),
            disc_number: Some(1),
            explicit: Some(false),
        };

        assert_eq!(ident.sanitized_isrc(), None);
        // Placeholder title/artist must not count as minimum metadata.
        assert!(ident
            .title
            .as_deref()
            .map(is_placeholder_title)
            .unwrap_or(true));
        assert!(ident
            .artist
            .as_deref()
            .map(is_placeholder_artist)
            .unwrap_or(true));
    }

    #[test]
    fn test_strip_artist_role_annotations() {
        assert_eq!(
            strip_artist_role_annotations("田中 望(CV:赤﨑千夏)"),
            "田中 望"
        );
        assert_eq!(
            strip_artist_role_annotations("NOZOMU TANAKA（CV：CHINATSU AKASAKI）"),
            "NOZOMU TANAKA"
        );
        // Un paréntesis que no es de rol se conserva: son nombres legítimos.
        assert_eq!(strip_artist_role_annotations("Aiden (US)"), "Aiden (US)");
        assert_eq!(
            strip_artist_role_annotations("Eurythmics (Live)"),
            "Eurythmics (Live)"
        );
        // Sin cierre no se puede afirmar que sea anotación: se devuelve tal cual.
        assert_eq!(
            strip_artist_role_annotations("Artist (CV: X"),
            "Artist (CV: X"
        );
    }

    #[test]
    fn test_artist_matches_ignores_cv_annotation() {
        // El caso real: Spotify guarda la anotación de seiyuu, el proveedor no.
        assert!(artist_matches("田中 望(CV:赤﨑千夏)", "田中 望"));
        assert!(artist_matches("田中 望", "田中 望(CV:赤﨑千夏)"));
        // Crédito romanizado multiartista con separador y anotación de ancho completo.
        assert!(artist_matches(
            "NOZOMU TANAKA(CV:CHINATSU AKASAKI)、AKANE KIKUCHI(CV:HARUKA TOMATSU)",
            "nozomu tanaka"
        ));
        // Separadores de ancho completo en ambos lados.
        assert!(artist_matches("A、B", "B"));
        assert!(artist_matches("A／B", "a"));
        // Un crédito que queda vacío no identifica nada (antes `contains("")`
        // hacía que casara con cualquier artista).
        assert!(!artist_matches("", "Cualquiera"));
        assert!(!artist_matches("(CV: X)", "Cualquiera"));
        // Sigue distinguiendo artistas distintos.
        assert!(!artist_matches("田中 望", "赤﨑千夏"));
    }

    #[test]
    fn test_extract_featured_artists_patterns() {
        // Parentheses
        assert_eq!(
            extract_featured_artists("23 (feat. Sasha Dobson)"),
            vec!["Sasha Dobson"]
        );
        assert_eq!(
            extract_featured_artists("After The Storm (Ft. Tyler, The Creator)"),
            vec!["Tyler, The Creator"]
        );
        assert_eq!(
            extract_featured_artists("DARE (featuring Shaun Ryder and Rosie Wilson)"),
            vec!["Shaun Ryder", "Rosie Wilson"]
        );

        // Square brackets
        assert_eq!(
            extract_featured_artists("Ain't No Love [feat. Melanie Williams]"),
            vec!["Melanie Williams"]
        );
        assert_eq!(
            extract_featured_artists("Cobra (Rock Remix) [feat. Spiritbox]"),
            vec!["Spiritbox"]
        );

        // Multiple artists with comma, & and 'and'
        assert_eq!(
            extract_featured_artists("4 Minutes (feat. Justin Timberlake & Timbaland)"),
            vec!["Justin Timberlake", "Timbaland"]
        );
        assert_eq!(
            extract_featured_artists("Audio (feat. Sia, Diplo, and Labrinth)"),
            vec!["Sia", "Diplo", "Labrinth"]
        );
        assert_eq!(
            extract_featured_artists(
                "Downtown (feat. Melle Mel, Grandmaster Caz, Kool Moe Dee & Eric Nally)"
            ),
            vec!["Melle Mel", "Grandmaster Caz", "Kool Moe Dee", "Eric Nally"]
        );

        // Bare feat. at end or before dash
        assert_eq!(
            extract_featured_artists("Burn My Shadow feat. Ian Astbury"),
            vec!["Ian Astbury"]
        );
        assert_eq!(
            extract_featured_artists("Fly By Day feat. JU!iE"),
            vec!["JU!iE"]
        );
        assert_eq!(
            extract_featured_artists("202 feat. 泉まくら - New Mix"),
            vec!["泉まくら"]
        );
        assert_eq!(extract_featured_artists("GIRL feat.呂布"), vec!["呂布"]);

        // Complex with/feat patterns
        assert_eq!(
            extract_featured_artists("Feel The Fiyaaaah (with A$AP Rocky & feat. Takeoff)"),
            vec!["Takeoff"]
        );
        assert_eq!(
            extract_featured_artists("Too Many Nights (feat. Don Toliver & with Future)"),
            vec!["Don Toliver", "Future"]
        );

        // Exclusions / False positives
        assert!(extract_featured_artists("BIRDS OF A FEATHER").is_empty());
        assert!(extract_featured_artists("Feather").is_empty());
        assert!(extract_featured_artists("Bloodfeather").is_empty());
        assert!(extract_featured_artists("Funny Feathers").is_empty());
        assert!(extract_featured_artists("Light as a Feather").is_empty());
        assert!(extract_featured_artists(
            "Sexy Rouge (as featured in \"Sky Rojo\") (Remix) (Original TV Series Soundtrack)"
        )
        .is_empty());
        assert!(extract_featured_artists("").is_empty());
    }

    #[test]
    fn test_credit_extraction_and_sanitization() {
        // 1. "Piano\r - Glenn Gould" splits into artist "Glenn Gould" and role "Piano"
        let (artist, role) = parse_credit_role_and_name("Piano\r - Glenn Gould", "performer");
        assert_eq!(artist, "Glenn Gould");
        assert_eq!(role, "Piano");

        // Variants with \n, \r\n, spaces
        let (artist_n, role_n) = parse_credit_role_and_name("Piano\n - Glenn Gould", "performer");
        assert_eq!(artist_n, "Glenn Gould");
        assert_eq!(role_n, "Piano");

        let (artist_rn, role_rn) =
            parse_credit_role_and_name("Composer\r\n - Johann Sebastian Bach", "composer");
        assert_eq!(artist_rn, "Johann Sebastian Bach");
        assert_eq!(role_rn, "Composer");

        // 2. "SNEAKER KIDS &amp; Eli Noir" normalizes to "SNEAKER KIDS & Eli Noir"
        let artist_amp = sanitize_artist_name("SNEAKER KIDS &amp; Eli Noir");
        assert_eq!(artist_amp, "SNEAKER KIDS & Eli Noir");

        // 3. Artists with spaces " Oasis " trim to "Oasis"
        let artist_spaces = sanitize_artist_name(" Oasis ");
        assert_eq!(artist_spaces, "Oasis");

        // Additional validations: mojibake cleaning & HTML decoding in clean_title
        assert_eq!(
            clean_mojibake("Â¿Y TÃº QuÃ© Has Hecho?"),
            "¿Y Tú Qué Has Hecho?"
        );
        assert_eq!(clean_title("Tom &amp; Jerry (Remastered)"), "tom & jerry");

        // Multi-entry credits parsing
        let parsed = parse_credits_string(
            "Piano\r - Glenn Gould, Violin\r - Yehudi Menuhin",
            "performer",
        );
        assert_eq!(
            parsed,
            vec![
                ("Glenn Gould".to_string(), "Piano".to_string()),
                ("Yehudi Menuhin".to_string(), "Violin".to_string()),
            ]
        );

        let plain = parse_credits_string("David Bowie, Robert Fripp", "performer");
        assert_eq!(
            plain,
            vec![
                ("David Bowie".to_string(), "performer".to_string()),
                ("Robert Fripp".to_string(), "performer".to_string()),
            ]
        );

        // TASK-133: Technical credits separation and carriage return purging
        let (artist_eng, role_eng) =
            parse_credit_role_and_name("Recording Engineer\r - Tony Castle", "engineer");
        assert_eq!(artist_eng, "Tony Castle");
        assert_eq!(role_eng, "Recording Engineer");

        let (artist_synth, role_synth) =
            parse_credit_role_and_name("Synthesizer\r - Daft Punk", "performer");
        assert_eq!(artist_synth, "Daft Punk");
        assert_eq!(role_synth, "Synthesizer");

        let (artist_colon, role_colon) =
            parse_credit_role_and_name("Producer: Quincy Jones", "producer");
        assert_eq!(artist_colon, "Quincy Jones");
        assert_eq!(role_colon, "Producer");

        let (artist_no_dash, role_no_dash) =
            parse_credit_role_and_name("Mastering Engineer\rTony Castle", "engineer");
        assert_eq!(artist_no_dash, "Tony Castle");
        assert_eq!(role_no_dash, "Mastering Engineer");

        assert_eq!(
            sanitize_artist_name("Recording Engineer\r - Tony Castle"),
            "Tony Castle"
        );
        assert_eq!(
            sanitize_artist_name("Synthesizer\r - Daft Punk"),
            "Daft Punk"
        );
        assert_eq!(
            sanitize_artist_name("Vocoder\r - Daft Punk\r\n"),
            "Daft Punk"
        );
        assert_eq!(sanitize_artist_name("Tony Castle\t \r\n"), "Tony Castle");

        // TASK-68: Qobuz technical role prefixes and credit extraction
        let (artist_gt, role_gt) = parse_credit_role_and_name("Guitar - Juan Perez", "performer");
        assert_eq!(artist_gt, "Juan Perez");
        assert_eq!(role_gt, "Guitar");

        let (artist_ch, role_ch) = parse_credit_role_and_name("Choir - Coro de Praga", "performer");
        assert_eq!(artist_ch, "Coro de Praga");
        assert_eq!(role_ch, "Choir");

        let (artist_comp, role_comp) =
            parse_credit_role_and_name("Composer - Beethoven", "composer");
        assert_eq!(artist_comp, "Beethoven");
        assert_eq!(role_comp, "Composer");

        let (artist_prod, role_prod) =
            parse_credit_role_and_name("Producer - Quincy Jones", "producer");
        assert_eq!(artist_prod, "Quincy Jones");
        assert_eq!(role_prod, "Producer");

        let (artist_voc, role_voc) = parse_credit_role_and_name("Vocals - John Doe", "performer");
        assert_eq!(artist_voc, "John Doe");
        assert_eq!(role_voc, "Vocals");

        let (artist_comma1, role_comma1) =
            parse_credit_role_and_name("Guitar, Juan Perez", "performer");
        assert_eq!(artist_comma1, "Juan Perez");
        assert_eq!(role_comma1, "Guitar");

        let (artist_comma2, role_comma2) =
            parse_credit_role_and_name("Juan Perez, Guitar", "performer");
        assert_eq!(artist_comma2, "Juan Perez");
        assert_eq!(role_comma2, "Guitar");

        let (artist_rev, role_rev) =
            parse_credit_role_and_name("Freddie Mercury - Vocals, Piano", "performer");
        assert_eq!(artist_rev, "Freddie Mercury");
        assert_eq!(role_rev, "Vocals, Piano");

        assert_eq!(sanitize_artist_name("Guitar - Juan Perez"), "Juan Perez");
        assert_eq!(
            sanitize_artist_name("Choir - Coro de Praga"),
            "Coro de Praga"
        );
        assert_eq!(sanitize_artist_name("Composer - Beethoven"), "Beethoven");
        assert_eq!(
            sanitize_artist_name("Producer - Quincy Jones"),
            "Quincy Jones"
        );
        assert_eq!(sanitize_artist_name("Vocals - John Doe"), "John Doe");
        assert_eq!(sanitize_artist_name("Guitar Wolf"), "Guitar Wolf");
        assert_eq!(sanitize_artist_name("Jean-Luc Ponty"), "Jean-Luc Ponty");

        assert!(has_technical_role_prefix("Guitar - Juan Perez"));
        assert!(has_technical_role_prefix("Choir - Coro de Praga"));
        assert!(has_technical_role_prefix("Composer - Beethoven"));
        assert!(has_technical_role_prefix("Producer - Quincy Jones"));
        assert!(has_technical_role_prefix("Vocals - John Doe"));
        assert!(!has_technical_role_prefix("Guitar Wolf"));
        assert!(!has_technical_role_prefix("Jean-Luc Ponty"));
        assert!(!has_technical_role_prefix("Juan Perez"));

        let multi_credits =
            parse_credits_string("Guitar - Juan Perez, Choir - Coro de Praga", "performer");
        assert_eq!(
            multi_credits,
            vec![
                ("Juan Perez".to_string(), "Guitar".to_string()),
                ("Coro de Praga".to_string(), "Choir".to_string()),
            ]
        );

        let json_credits = parse_credits_string(
            r#"{"guitar": "Brian May", "main": "Freddie Mercury - Vocals, Piano"}"#,
            "performer",
        );
        assert!(json_credits
            .iter()
            .any(|(n, r)| n == "Brian May" && r == "guitar"));
        assert!(json_credits
            .iter()
            .any(|(n, r)| n == "Freddie Mercury" && r == "Vocals, Piano"));
    }

    #[test]
    fn test_whitespace_sanitization_album_and_track() {
        // 1. Album trailing and leading whitespace
        assert_eq!(sanitize_album_title("Neon Golden "), "Neon Golden");
        assert_eq!(sanitize_album_title("  Neon Golden   "), "Neon Golden");
        // 2. Album internal multiple whitespace and tabs/newlines
        assert_eq!(sanitize_album_title("Neon   Golden \t\r\n"), "Neon Golden");
        assert_eq!(
            sanitize_album_title("The   Dark  \n Side   of the \t Moon"),
            "The Dark Side of the Moon"
        );
        // 3. Track title double spaces and tabs/newlines
        assert_eq!(
            sanitize_track_title("Sept pièces lyriques op. 47,  No. 3 : Mélodie"),
            "Sept pièces lyriques op. 47, No. 3 : Mélodie"
        );
        assert_eq!(
            sanitize_track_title("  Track \t\t Title \r\n (Remix)  "),
            "Track Title (Remix)"
        );
        // 4. HTML entities and mojibake preserved/cleaned
        assert_eq!(
            sanitize_album_title("Tom &amp; Jerry  Album"),
            "Tom & Jerry Album"
        );

        // 5. TASK-144: Mojibake and control characters sanitization
        assert_eq!(
            clean_mojibake("Â¿Y Tàº Qué Has Hecho?"),
            "¿Y Tú Qué Has Hecho?"
        );
        assert_eq!(clean_mojibake("Â¡Hola mundo!"), "¡Hola mundo!");
        assert_eq!(clean_mojibake("ÊºDouble QuoteÊº"), "”Double Quote”");
        assert_eq!(
            sanitize_album_title("Attack Decay Sustain Release (\n\t)"),
            "Attack Decay Sustain Release"
        );
        assert_eq!(
            sanitize_track_title("Â¿Y Tàº Qué Has Hecho?"),
            "¿Y Tú Qué Has Hecho?"
        );
        assert_eq!(
            sanitize_track_title("Track \r\n\t Title (\n\t)"),
            "Track Title"
        );
    }

    #[test]
    fn test_strip_redundant_remaster() {
        // 1. Redundant remaster removed when album has Remaster/Deluxe/Anniversary
        assert_eq!(
            strip_redundant_remaster(
                "Dziewczyna Szamana (2021 Remaster)",
                "Dziewczyna Szamana (2021 Remaster)"
            ),
            "Dziewczyna Szamana"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (Remastered)", "Heroes (Deluxe Edition)"),
            "Heroes"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes - 2011 Remaster", "Heroes (2011 Remaster)"),
            "Heroes"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes [2011 Remaster]", "Heroes [Remastered]"),
            "Heroes"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (2021 Remastered Version)", "Heroes (Remastered)"),
            "Heroes"
        );
        assert_eq!(
            strip_redundant_remaster(
                "Heroes - 2009 Digital Remaster",
                "Heroes (30th Anniversary)"
            ),
            "Heroes"
        );

        // 2. Remaster suffix PRESERVED when album does NOT declare remaster/edition
        assert_eq!(
            strip_redundant_remaster("Dziewczyna Szamana (2021 Remaster)", "Dziewczyna Szamana"),
            "Dziewczyna Szamana (2021 Remaster)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (Remastered)", "Heroes"),
            "Heroes (Remastered)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes - 2011 Remaster", "Heroes"),
            "Heroes - 2011 Remaster"
        );

        // 3. Legitimate variants intact: (Live), (Remix), (Radio Edit), (Acoustic), (Extended Mix)
        assert_eq!(
            strip_redundant_remaster("Heroes (Live)", "Heroes (Remastered)"),
            "Heroes (Live)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (Remix)", "Heroes (Deluxe Edition)"),
            "Heroes (Remix)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (Radio Edit)", "Heroes (20th Anniversary)"),
            "Heroes (Radio Edit)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (Acoustic)", "Heroes (Remastered)"),
            "Heroes (Acoustic)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (Extended Mix)", "Heroes (Deluxe)"),
            "Heroes (Extended Mix)"
        );

        // 4. Complex combination: (Live / 2011 Remaster) -> (Live)
        assert_eq!(
            strip_redundant_remaster("Heroes (Live / 2011 Remaster)", "Heroes (2011 Remaster)"),
            "Heroes (Live)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (2011 Remaster / Live)", "Heroes (2011 Remaster)"),
            "Heroes (Live)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (Live - 2011 Remaster)", "Heroes (2011 Remaster)"),
            "Heroes (Live)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (Live, 2011 Remaster)", "Heroes (2011 Remaster)"),
            "Heroes (Live)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes [Live / 2011 Remaster]", "Heroes [Remastered]"),
            "Heroes [Live]"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (Live) - 2011 Remaster", "Heroes (2011 Remaster)"),
            "Heroes (Live)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes (Live) (2011 Remaster)", "Heroes (2011 Remaster)"),
            "Heroes (Live)"
        );
        assert_eq!(
            strip_redundant_remaster("Heroes - Live / 2011 Remaster", "Heroes (2011 Remaster)"),
            "Heroes - Live"
        );
    }

    #[test]
    fn various_artists_variants_are_detected_and_canonicalized() {
        let variants = [
            "Various Artists",
            "various artists",
            "Various Artist",
            "Various Interprets",
            "various interprets",
            "Various Interpret",
            "Verschiedene Interpreten",
            "Divers Interprètes",
            "Divers Interpretes",
            "V.A.",
            "v.a.",
            "VA",
            "va",
            "V/A",
            "v / a",
            "Various",
        ];
        for variant in variants {
            assert!(is_various_artists_variant(variant), "{variant}");
            assert_eq!(
                sanitize_artist_name(variant),
                "Various Artists",
                "{variant}"
            );
            assert_eq!(
                normalize_compilation_artist_name(variant, false),
                "Various Artists",
                "{variant}"
            );
        }
        for name in ["Queen", "Tony Castle", "Unknown Mortal Orchestra", ""] {
            assert!(!is_various_artists_variant(name), "{name}");
        }
    }

    #[test]
    fn placeholder_artists_are_various_only_in_compilation_context() {
        for placeholder in [
            "",
            "  ",
            "unknown",
            "Unknown Artist",
            "n/a",
            "N/A",
            "null",
            "none",
            "?",
            "??",
            "???",
        ] {
            assert_eq!(
                normalize_compilation_artist_name(placeholder, true),
                "Various Artists",
                "{placeholder:?}"
            );
        }
        assert_eq!(
            normalize_compilation_artist_name("Unknown Artist", false),
            "Unknown Artist"
        );
        assert_eq!(normalize_compilation_artist_name("Queen", true), "Queen");
        assert_eq!(normalize_compilation_artist_name("Queen", false), "Queen");
        // normalize_compilation_artist assumes the compilation context.
        assert_eq!(normalize_compilation_artist("Unknown"), "Various Artists");
        assert_eq!(normalize_compilation_artist("V.A."), "Various Artists");
        assert_eq!(normalize_compilation_artist("Queen"), "Queen");

        assert!(is_placeholder_artist("Unknown Artist"));
        assert!(!is_placeholder_artist("Queen"));
    }

    #[test]
    fn clean_title_and_extract_featured_handles_bracket_bare_and_false_positive_forms() {
        let cases: &[(&str, &str, &[&str])] = &[
            ("23 (feat. Sasha Dobson)", "23", &["Sasha Dobson"]),
            (
                "After The Storm (Ft. Tyler, The Creator)",
                "After The Storm",
                &["Tyler, The Creator"],
            ),
            (
                "Ain't No Love [feat. Melanie Williams]",
                "Ain't No Love",
                &["Melanie Williams"],
            ),
            (
                "4 Minutes (feat. Justin Timberlake & Timbaland)",
                "4 Minutes",
                &["Justin Timberlake", "Timbaland"],
            ),
            (
                "202 feat. 泉まくら - New Mix",
                "202 - New Mix",
                &["泉まくら"],
            ),
            (
                "Burn My Shadow feat. Ian Astbury",
                "Burn My Shadow",
                &["Ian Astbury"],
            ),
            ("Song(feat. X)", "Song", &["X"]),
            ("BIRDS OF A FEATHER", "BIRDS OF A FEATHER", &[]),
            ("", "", &[]),
        ];
        for (input, title, artists) in cases {
            let (clean, featured) = clean_title_and_extract_featured(input);
            assert_eq!(clean, *title, "{input:?}");
            assert_eq!(
                featured,
                artists.iter().map(|s| (*s).to_string()).collect::<Vec<_>>(),
                "{input:?}"
            );
        }
    }

    #[test]
    fn sanitize_artist_name_strips_roles_controls_entities_and_canonicalizes_various() {
        let cases = [
            ("Piano\r - Glenn Gould", "Glenn Gould"),
            ("Piano\n - Glenn Gould", "Glenn Gould"),
            ("SNEAKER KIDS &amp; Eli Noir", "SNEAKER KIDS & Eli Noir"),
            (" Oasis ", "Oasis"),
            ("Various Interprets", "Various Artists"),
        ];
        for (input, expected) in cases {
            assert_eq!(sanitize_artist_name(input), expected, "{input:?}");
        }
    }

    /// `animated_cover` corta el nombre de la portada en el primer sufijo que
    /// encuentra: el desplazamiento tiene que ser el de la primera aparición y
    /// un límite de carácter de la cadena original.
    #[test]
    fn find_ascii_case_insensitive_returns_the_first_match_offset() {
        assert_eq!(find_ascii_case_insensitive("Song (LIVE)", "(live"), Some(5));
        // La coincidencia puede ocupar la cadena entera o caer al final.
        assert_eq!(find_ascii_case_insensitive("FEAT", "feat"), Some(0));
        assert_eq!(find_ascii_case_insensitive("Song Feat", "feat"), Some(5));
        assert_eq!(find_ascii_case_insensitive("ft ft", "FT"), Some(0));
        assert_eq!(find_ascii_case_insensitive("Song", "remix"), None);
        assert_eq!(find_ascii_case_insensitive("Song (Remix)", "live"), None);
        assert_eq!(find_ascii_case_insensitive("ft", "feat"), None);
        assert_eq!(find_ascii_case_insensitive("Song", ""), Some(0));
        // KELVIN SIGN ocupa 3 bytes y en minúsculas es 'k' (1 byte): el índice
        // sale de la cadena original, no de su `to_lowercase()`.
        let haystack = "\u{212A}ing feat. X";
        let at = find_ascii_case_insensitive(haystack, "FEAT").expect("match");
        assert_eq!(&haystack[at..], "feat. X");
    }

    #[test]
    fn sanitized_isrc_trims_drops_dashes_and_uppercases_a_valid_code() {
        let ident = ProviderTrackIdentity {
            isrc: Some(" usrc1-76-07839 ".to_string()),
            ..Default::default()
        };
        assert_eq!(ident.sanitized_isrc().as_deref(), Some("USRC17607839"));
        assert_eq!(ProviderTrackIdentity::default().sanitized_isrc(), None);
    }

    /// CC-XXX-YY-NNNNN: país (letras), registrante (alfanumérico), año y
    /// designación (dígitos). Cada caso estropea UNA posición de un ISRC válido.
    #[test]
    fn is_valid_isrc_checks_every_position_of_the_code() {
        assert!(is_valid_isrc("USRC17607839"));
        assert!(
            is_valid_isrc("usrc17607839"),
            "minúsculas: siguen siendo letras"
        );
        let one_bad_position = [
            "1SRC17607839",
            "U1RC17607839",
            "US-C17607839",
            "USR-17607839",
            "USRC-7607839",
            "USRC1X607839",
            "USRC17X07839",
            "USRC176X7839",
            "USRC1760783X",
        ];
        for candidate in one_bad_position {
            assert!(!is_valid_isrc(candidate), "{candidate:?}");
        }
    }

    #[test]
    fn classify_title_flags_every_provider_placeholder_form() {
        let placeholders = [
            "unknown",
            "Unknown Track",
            "N/A",
            "null",
            "NONE",
            "???",
            "??",
            "Tidal Track 134683067",
            "Qobuz track 1",
            "Spotify Track 4uLU6hMCjMI75M1A2tKUQC",
            "Track 07",
        ];
        for title in placeholders {
            assert_eq!(
                classify_title(Some(title)),
                MetadataClassification::ProviderPlaceholder,
                "{title:?}"
            );
        }
        for partial in [None, Some(""), Some("   ")] {
            assert_eq!(
                classify_title(partial),
                MetadataClassification::PartialMetadata,
                "{partial:?}"
            );
        }
        // «Track» seguido de algo que no es solo un número es un título real.
        for legit in ["Track Seven", "Track 7b", "Unknown Pleasures"] {
            assert_eq!(
                classify_title(Some(legit)),
                MetadataClassification::LegitimateCatalogName,
                "{legit:?}"
            );
        }
    }

    #[test]
    fn classify_artist_and_album_flag_every_placeholder_form() {
        let artists = [
            "Unknown Artist",
            "unknown",
            "V.A.",
            "n/a",
            "NULL",
            "None",
            "???",
            "??",
        ];
        for artist in artists {
            assert_eq!(
                classify_artist(Some(artist)),
                MetadataClassification::ProviderPlaceholder,
                "{artist:?}"
            );
        }
        assert_eq!(
            classify_artist(Some("The Unknown")),
            MetadataClassification::LegitimateCatalogName
        );

        let albums = [
            "Unknown Album",
            "UNKNOWN",
            "N/A",
            "null",
            "none",
            "???",
            "??",
        ];
        for album in albums {
            assert_eq!(
                classify_album(Some(album)),
                MetadataClassification::ProviderPlaceholder,
                "{album:?}"
            );
        }
        assert_eq!(
            classify_album(Some("Unknown Pleasures")),
            MetadataClassification::LegitimateCatalogName
        );
    }

    fn tidal_track_json(extra: serde_json::Value) -> TidalTrack {
        let mut payload = serde_json::json!({ "id": 1, "title": "Heroes", "duration": 371 });
        payload
            .as_object_mut()
            .expect("object")
            .extend(extra.as_object().expect("object").clone());
        serde_json::from_value(payload).expect("TidalTrack")
    }

    fn tidal_album_titled(title: &str) -> TidalAlbum {
        serde_json::from_value(serde_json::json!({ "title": title })).expect("TidalAlbum")
    }

    fn tidal_artist(name: &str) -> TidalArtist {
        TidalArtist {
            id: None,
            name: name.to_string(),
        }
    }

    #[test]
    fn tidal_track_numbers_default_to_one_and_album_title_is_sanitized() {
        let bare = tidal_track_json(serde_json::json!({}));
        assert_eq!((bare.get_track_number(), bare.get_disc_number()), (1, 1));

        let full = tidal_track_json(serde_json::json!({
            "trackNumber": 7,
            "volumeNumber": 2,
            "album": { "title": "Heroes  &amp; Villains" },
        }));
        assert_eq!((full.get_track_number(), full.get_disc_number()), (7, 2));
        assert_eq!(full.album_title().as_deref(), Some("Heroes & Villains"));
    }

    #[test]
    fn tidal_album_reads_volumes_and_builds_the_cover_url_from_the_uuid() {
        let album: TidalAlbum = serde_json::from_value(serde_json::json!({
            "title": "Heroes",
            "numberOfVolumes": 2,
            "cover": "1f2e3d4c-5b6a-7980-a1b2-c3d4e5f60718",
        }))
        .expect("TidalAlbum");
        assert_eq!(album.total_discs(), Some(2));
        let base = "https://resources.tidal.com/images/1f2e3d4c/5b6a/7980/a1b2/c3d4e5f60718";
        assert_eq!(album.cover_url(), Some(format!("{base}/1280x1280.jpg")));
        assert_eq!(
            album.cover_url_with_dimensions(640, 320),
            Some(format!("{base}/640x320.jpg"))
        );

        let absolute = TidalAlbum {
            cover: Some("https://cdn.example/cover.jpg".to_string()),
            ..album.clone()
        };
        assert_eq!(
            absolute.cover_url_with_dimensions(80, 80).as_deref(),
            Some("https://cdn.example/cover.jpg")
        );
        assert_eq!(tidal_album_titled("Heroes").cover_url(), None);
    }

    #[test]
    fn tidal_album_is_a_compilation_by_type_various_artists_or_several_artists() {
        let plain = tidal_album_titled("Heroes");
        assert!(!plain.is_compilation());
        let single = TidalAlbum {
            album_type: Some("ALBUM".to_string()),
            artists: Some(vec![tidal_artist("David Bowie")]),
            ..plain.clone()
        };
        assert!(!single.is_compilation());

        let compilations = [
            TidalAlbum {
                album_type: Some("COMPILATION".to_string()),
                ..plain.clone()
            },
            TidalAlbum {
                artist: Some(tidal_artist("Various Artists")),
                ..plain.clone()
            },
            TidalAlbum {
                artists: Some(vec![tidal_artist("V.A.")]),
                ..plain.clone()
            },
            TidalAlbum {
                artists: Some(vec![tidal_artist("David Bowie"), tidal_artist("Brian Eno")]),
                ..plain.clone()
            },
        ];
        for album in compilations {
            assert!(album.is_compilation(), "{album:?}");
        }
    }

    #[test]
    fn tidal_album_single_artist_compilation_is_not_various_artists() {
        let plain = tidal_album_titled("Best of Bowie");

        let via_artist = TidalAlbum {
            album_type: Some("COMPILATION".to_string()),
            artist: Some(tidal_artist("David Bowie")),
            ..plain.clone()
        };
        assert!(!via_artist.is_compilation());

        let via_artists = TidalAlbum {
            album_type: Some("COMPILATION".to_string()),
            artists: Some(vec![tidal_artist("David Bowie")]),
            ..plain.clone()
        };
        assert!(!via_artists.is_compilation());

        let va_compilation = TidalAlbum {
            album_type: Some("COMPILATION".to_string()),
            artist: Some(tidal_artist("Various Artists")),
            ..plain.clone()
        };
        assert!(va_compilation.is_compilation());

        let multi_artist_compilation = TidalAlbum {
            album_type: Some("COMPILATION".to_string()),
            artists: Some(vec![tidal_artist("David Bowie"), tidal_artist("Queen")]),
            ..plain
        };
        assert!(multi_artist_compilation.is_compilation());
    }

    #[test]
    fn tidal_track_is_hires_lossless_checks_media_metadata_tags() {
        let lossless: TidalTrack = serde_json::from_value(serde_json::json!({
            "id": 1,
            "title": "Heroes",
            "duration": 215,
            "mediaMetadata": { "tags": ["LOSSLESS"] }
        }))
        .expect("TidalTrack");
        assert!(!lossless.is_hires_lossless());

        let hires: TidalTrack = serde_json::from_value(serde_json::json!({
            "id": 2,
            "title": "Heroes",
            "duration": 215,
            "mediaMetadata": { "tags": ["LOSSLESS", "HIRES_LOSSLESS"] }
        }))
        .expect("TidalTrack");
        assert!(hires.is_hires_lossless());

        let missing: TidalTrack = serde_json::from_value(serde_json::json!({
            "id": 3,
            "title": "Heroes",
            "duration": 215
        }))
        .expect("TidalTrack");
        assert!(!missing.is_hires_lossless());
    }

    /// `/v1/search?types=TRACKS` anida la lista en `tracks.items` y
    /// `/v1/search/tracks` la deja en `items`: las dos formas dan pistas.
    #[test]
    fn tidal_search_response_reads_items_from_both_search_endpoints() {
        let ids = |payload: serde_json::Value| -> Vec<i64> {
            let response: TidalSearchResponse =
                serde_json::from_value(payload).expect("TidalSearchResponse");
            response.into_items().iter().map(|t| t.id).collect()
        };
        let track = |id: i64| serde_json::json!({ "id": id, "title": "T", "duration": 1 });

        assert_eq!(
            ids(serde_json::json!({ "tracks": { "items": [track(1), track(2)] } })),
            [1, 2]
        );
        assert_eq!(ids(serde_json::json!({ "items": [track(3)] })), [3]);
        assert_eq!(
            ids(serde_json::json!({ "tracks": { "items": [] }, "items": [track(4)] })),
            [4]
        );
        assert!(ids(serde_json::json!({})).is_empty());
    }

    #[test]
    fn metadata_effective_totals_are_the_declared_totals() {
        let meta = Metadata {
            track_total: Some(12),
            total_discs: Some(2),
            ..Default::default()
        };
        assert_eq!(meta.effective_track_total(), Some(12));
        assert_eq!(meta.effective_disc_total(), Some(2));
    }

    #[test]
    fn score_tidal_candidate_adds_and_subtracts_each_signal_exactly() {
        let score = |album: &str, performer: &str, track: &str, version: &str, hires: bool| {
            score_tidal_candidate(album, "", performer, track, version, "David Bowie", hires)
        };
        // +30 si el intérprete coincide, contiene al esperado o está contenido en él.
        assert_eq!(score("Heroes", "David Bowie", "Heroes", "", false), 30);
        assert_eq!(
            score("Heroes", "David Bowie & Brian Eno", "Heroes", "", false),
            30
        );
        assert_eq!(score("Heroes", "Bowie", "Heroes", "", false), 30);
        assert_eq!(score("Heroes", "Brian Eno", "Heroes", "", false), 0);
        // +20 por hi-res.
        assert_eq!(score("Heroes", "David Bowie", "Heroes", "", true), 50);
        // −50 si el álbum o la versión son en directo y la pista esperada no.
        assert_eq!(
            score("Live in Berlin", "David Bowie", "Heroes", "", false),
            -20
        );
        assert_eq!(
            score("Heroes", "David Bowie", "Heroes", "Live at Wembley", false),
            -20
        );
        assert_eq!(
            score("Live in Berlin", "David Bowie", "Heroes (Live)", "", false),
            30
        );
        // +15 por marca de estudio en el álbum o en la versión.
        assert_eq!(
            score("Heroes (2017 Remaster)", "David Bowie", "Heroes", "", false),
            45
        );
        assert_eq!(
            score("Heroes", "David Bowie", "Heroes", "Remastered", true),
            65
        );
    }

    #[test]
    fn score_tidal_release_reads_album_performer_and_hires_from_the_track() {
        let mut track = tidal_track_json(serde_json::json!({
            "artist": { "name": "David Bowie" },
            "album": { "title": "Heroes (2017 Remaster)" },
            "audioQuality": "LOSSLESS",
        }));
        assert_eq!(score_tidal_release(&track, "David Bowie"), 45);
        track.audio_quality = Some("HI_RES_LOSSLESS".to_string());
        assert_eq!(score_tidal_release(&track, "David Bowie"), 65);
        track.album = Some(tidal_album_titled("Live in Berlin"));
        track.audio_quality = None;
        assert_eq!(score_tidal_release(&track, "David Bowie"), -20);
    }

    #[test]
    fn title_matches_accepts_equal_cleaned_titles_and_bounded_containment() {
        // Iguales tras limpiar: mayúsculas, sufijo de remaster y «&» frente a «and».
        assert!(title_matches("Heroes", "HEROES"));
        assert!(title_matches("Heroes", "Heroes (Remastered 2017)"));
        assert!(title_matches("Rock & Roll", "Rock and Roll"));
        // Contención en límite de palabra, en las dos direcciones.
        assert!(title_matches("Heroes", "Heroes - Single Version"));
        assert!(title_matches("Heroes - Single Version", "Heroes"));
        // Basta una aparición válida aunque otra, solapada, caiga dentro de una palabra.
        assert!(title_matches("La La", "ShaLa La La"));
        assert!(!title_matches("Heroes", "Changes"));
    }

    #[test]
    fn strip_artist_role_annotations_handles_nesting_and_every_cv_form() {
        let cases = [
            ("Name (CV)", "Name"),
            ("Name (CV X)", "Name"),
            ("Name (cv. X)", "Name"),
            ("Name（CV：X）", "Name"),
            // Una palabra que solo empieza por «cv» no es anotación.
            ("Name (CVX)", "Name (CVX)"),
            // Anidado: el grupo exterior se conserva o se quita entero.
            ("Orchestra (Live (2001))", "Orchestra (Live (2001))"),
            ("田中 望(CV:赤﨑千夏 (Akasaki))", "田中 望"),
            // Un cierre sin apertura no es anotación.
            ("Name) X", "Name) X"),
        ];
        for (input, expected) in cases {
            assert_eq!(strip_artist_role_annotations(input), expected, "{input:?}");
        }
    }

    #[test]
    fn artist_matches_by_containment_either_way_or_by_a_shared_credit() {
        // El esperado contiene al candidato (crédito más corto en el proveedor).
        assert!(artist_matches("David Bowie", "Bowie"));
        // Ninguno contiene al otro, pero comparten un artista del crédito.
        assert!(artist_matches(
            "Daft Punk, Pharrell Williams",
            "Pharrell Williams & Nile Rodgers"
        ));
        assert!(artist_matches("YOASOBI／幾田りら", "幾田りら＆Ayase"));
        assert!(!artist_matches(
            "Daft Punk, Pharrell Williams",
            "Justice & Busy P"
        ));
    }

    #[test]
    fn extract_featured_artists_strips_any_kind_of_surrounding_quote() {
        for title in [
            "Song (feat. 'Artist')",
            "Song (feat. \"Artist\")",
            "Song (feat. “Artist”)",
        ] {
            assert_eq!(extract_featured_artists(title), ["Artist"], "{title:?}");
        }
    }

    #[test]
    fn extract_featured_artists_lists_each_artist_once_and_skips_empty_slots() {
        // El repetido cuenta una vez aunque cambien las mayúsculas.
        assert_eq!(
            extract_featured_artists("Song (feat. Drake & DRAKE)"),
            ["Drake"]
        );
        assert_eq!(
            extract_featured_artists("Song (feat. Drake, , Future)"),
            ["Drake", "Future"]
        );
    }

    #[test]
    fn clean_title_and_extract_featured_drops_the_separator_left_behind() {
        for title in ["Song - feat. X", "Song, feat. X"] {
            assert_eq!(
                clean_title_and_extract_featured(title),
                ("Song".to_string(), vec!["X".to_string()]),
                "{title:?}"
            );
        }
    }

    #[test]
    fn decode_html_entities_maps_every_named_entity_and_numeric_references() {
        let named = [
            ("amp", "&"),
            ("quot", "\""),
            ("apos", "'"),
            ("lt", "<"),
            ("gt", ">"),
            ("nbsp", " "),
            ("ndash", "–"),
            ("mdash", "—"),
            ("hellip", "…"),
            ("lsquo", "‘"),
            ("rsquo", "’"),
            ("ldquo", "“"),
            ("rdquo", "”"),
            ("copy", "©"),
            ("reg", "®"),
            ("trade", "™"),
            ("aacute", "á"),
            ("eacute", "é"),
            ("iacute", "í"),
            ("oacute", "ó"),
            ("uacute", "ú"),
            ("ntilde", "ñ"),
            ("uuml", "ü"),
            ("ouml", "ö"),
            ("auml", "ä"),
            ("ccedil", "ç"),
        ];
        for (name, decoded) in named {
            assert_eq!(
                decode_html_entities(&format!("a&{name};b")),
                format!("a{decoded}b"),
                "&{name};"
            );
        }
        assert_eq!(decode_html_entities("Rock &#38; Roll"), "Rock & Roll");
        assert_eq!(decode_html_entities("Don&#x27;t &#X2019;"), "Don't ’");
        // Lo que no se reconoce vuelve tal cual.
        for verbatim in ["&foo;", "&#xZZ;", "&#1114112;", "AT&T", "5 & 6"] {
            assert_eq!(decode_html_entities(verbatim), verbatim);
        }
        // Un «&» suelto no se traga la entidad que viene detrás.
        assert_eq!(decode_html_entities("R&B &amp; Soul"), "R&B & Soul");
    }

    #[test]
    fn clean_mojibake_repairs_each_marker_family_on_its_own() {
        let cases = [
            ("CafÃ©", "Café"),
            ("Tàº y yo", "Tú y yo"),
            ("Àºltimo", "Último"),
            ("Ê»Hola", "“Hola"),
            ("AdiósÊ¼", "Adiós”"),
            // Fuera de la tabla directa: reinterpretar latin-1 como UTF-8.
            ("FranÃ§ais", "Français"),
            // Texto correcto con «â» no se toca.
            ("Château", "Château"),
            // Con caracteres fuera de latin-1 no se reinterpreta: truncarlos a
            // un byte inventaría texto.
            ("FranÃ§ais ♪", "FranÃ§ais ♪"),
        ];
        for (broken, fixed) in cases {
            assert_eq!(clean_mojibake(broken), fixed, "{broken:?}");
        }
    }

    #[test]
    fn sanitize_artist_name_cuts_any_separator_around_the_line_break() {
        let cases = [
            // Rol delante del salto: el nombre va detrás, tras cualquier separador.
            ("Piano\r – Glenn Gould", "Glenn Gould"),
            ("Piano\r — Glenn Gould", "Glenn Gould"),
            ("Piano\r: Glenn Gould", "Glenn Gould"),
            ("Piano\r\t- Glenn Gould", "Glenn Gould"),
            ("Piano\r\n- Glenn Gould", "Glenn Gould"),
            // Nada detrás del salto: el nombre es lo de delante, sin el separador.
            ("Tony Castle -\r", "Tony Castle"),
            ("Tony Castle –\r\n", "Tony Castle"),
            ("Tony Castle —\r", "Tony Castle"),
            ("Tony Castle:\r\n", "Tony Castle"),
            ("Tony Castle - \r", "Tony Castle"),
            ("Tony Castle -\t\r", "Tony Castle"),
            // Un carácter de control suelto separa palabras.
            ("Tony\u{0}Castle", "Tony Castle"),
        ];
        for (raw, expected) in cases {
            assert_eq!(sanitize_artist_name(raw), expected, "{raw:?}");
        }
    }

    #[test]
    fn sanitize_titles_turn_stray_control_characters_into_spaces() {
        assert_eq!(sanitize_album_title("Abbey\u{0}Road"), "Abbey Road");
        assert_eq!(sanitize_track_title("Come\u{1b}Together"), "Come Together");
    }

    #[test]
    fn strip_redundant_remaster_handles_every_keyword_and_keeps_other_groups() {
        let cases = [
            // Cualquier palabra de la familia basta: deluxe o aniversario.
            ("Heroes (Deluxe Edition)", "Heroes (Deluxe)", "Heroes"),
            (
                "Heroes (50th Anniversary Edition)",
                "Heroes (Remastered)",
                "Heroes",
            ),
            (
                "Heroes - 50th Anniversary Edition",
                "Heroes (Remastered)",
                "Heroes",
            ),
            // Del grupo solo se va la marca; el resto de la variante queda.
            (
                "Heroes (Remastered Single Version)",
                "Heroes (Remastered)",
                "Heroes (Single Version)",
            ),
            // Un grupo sin marca se conserva tal cual, comas incluidas.
            (
                "Heroes (Live, Acoustic)",
                "Heroes (Remastered)",
                "Heroes (Live, Acoustic)",
            ),
            // Corchetes detrás de un título con comas.
            (
                "Symphony No. 5, Op. 67 [2011 Remaster]",
                "Symphonies (Remastered)",
                "Symphony No. 5, Op. 67",
            ),
            // Sin cierre no hay grupo: se conserva.
            ("Heroes (Live", "Heroes (Remastered)", "Heroes (Live"),
            // El guion que queda colgando al quitar el grupo se va con él.
            ("Heroes - (Remastered)", "Heroes (Remastered)", "Heroes"),
        ];
        for (track, album, expected) in cases {
            assert_eq!(
                strip_redundant_remaster(track, album),
                expected,
                "{track:?} / {album:?}"
            );
        }
    }

    #[test]
    fn is_technical_role_reads_role_lists_and_qualified_instruments() {
        // Un instrumento con calificativo es un rol aunque no esté en la tabla.
        assert!(is_technical_role("Prepared Piano"));
        // Listas de roles con cualquier separador. «Harpsichord» no es un
        // sustantivo de rol: sin trocear la lista no se reconocería.
        for list in [
            "Piano, Harpsichord",
            "Piano/Harpsichord",
            "Piano & Harpsichord",
            "Piano and Harpsichord",
        ] {
            assert!(is_technical_role(list), "{list:?}");
        }
        // Un grupo con «&» o comas no es una lista de roles.
        assert!(!is_technical_role("Simon & Garfunkel"));
        assert!(!is_technical_role("Earth, Wind & Fire"));
    }

    #[test]
    fn split_technical_role_and_name_needs_exactly_one_role_and_one_name() {
        assert_eq!(
            split_technical_role_and_name("Producer: Quincy Jones"),
            Some(("Quincy Jones".to_string(), "Producer".to_string()))
        );
        for raw in [
            // Dos puntos tras algo que no es un rol, o un rol sin nombre.
            "Kraftwerk: Live",
            "Producer:",
            // Dos nombres a los lados de un guion.
            "Ella Fitzgerald - Louis Armstrong",
            // Dos roles, o un nombre con coma, no son un par nombre/rol.
            "Vocals, Piano",
            "Tyler, The Creator",
            // La coma solo empareja una entrada suelta, no un bloque de
            // varias líneas o separado por punto y coma.
            "Guitar, Juan Perez\nJohn Doe",
            "Guitar, Juan Perez; John Doe",
        ] {
            assert_eq!(split_technical_role_and_name(raw), None, "{raw:?}");
        }
    }

    #[test]
    fn credit_role_drops_any_control_character() {
        // No solo \r, \n o \t: cualquier carácter de control.
        assert_eq!(
            parse_credit_role_and_name("Piano\u{0}\r - Glenn Gould", "performer"),
            ("Glenn Gould".to_string(), "Piano".to_string())
        );
    }

    #[test]
    fn parse_credits_string_splits_entries_and_pairs_a_lone_role_with_its_name() {
        let credits = |raw: &str| parse_credits_string(raw, "performer");
        let pair = |name: &str, role: &str| (name.to_string(), role.to_string());

        // Dos entradas con un solo rol son un único crédito, en cualquier orden.
        assert_eq!(
            credits("Guitar, Juan Perez"),
            vec![pair("Juan Perez", "Guitar")]
        );
        assert_eq!(
            credits("Juan Perez, Guitar"),
            vec![pair("Juan Perez", "Guitar")]
        );

        // Punto y coma y salto de línea separan entradas; el salto final no
        // deja una entrada vacía.
        let bowie_fripp = vec![
            pair("David Bowie", "performer"),
            pair("Robert Fripp", "performer"),
        ];
        assert_eq!(credits("David Bowie; Robert Fripp"), bowie_fripp);
        assert_eq!(credits("David Bowie\nRobert Fripp\n"), bowie_fripp);

        // Un salto seguido de guion (de cualquier tipo) o de dos puntos sigue
        // en la misma entrada, también con CRLF.
        assert_eq!(
            credits("Piano\r\n - Glenn Gould\r\nViolin\r\n - Yehudi Menuhin"),
            vec![
                pair("Glenn Gould", "Piano"),
                pair("Yehudi Menuhin", "Violin")
            ]
        );
        assert_eq!(
            credits("Piano\r – Glenn Gould\nViolin\r — Yehudi Menuhin\nProducer\n: Quincy Jones"),
            vec![
                pair("Glenn Gould", "Piano"),
                pair("Yehudi Menuhin", "Violin"),
                pair("Quincy Jones", "Producer"),
            ]
        );
    }

    #[test]
    fn parse_credits_string_never_credits_a_placeholder_name() {
        let json = r#"{"guitar": "Brian May", "bass": "None", "drums": "???"}"#;
        for raw in [
            "David Bowie, ???, None, null",
            "Guitar, ???",
            "???, Guitar",
            json,
        ] {
            let credits = parse_credits_string(raw, "performer");
            assert!(
                !credits
                    .iter()
                    .any(|(name, _)| matches!(name.as_str(), "???" | "null" | "None")),
                "{raw:?} -> {credits:?}"
            );
        }
        // Los nombres reales de la misma lista se conservan.
        assert_eq!(
            parse_credits_string("David Bowie, ???, None, null", "performer"),
            vec![("David Bowie".to_string(), "performer".to_string())]
        );
        assert_eq!(
            parse_credits_string(json, "performer"),
            vec![("Brian May".to_string(), "guitar".to_string())]
        );
    }

    /// #714: Qobuz serializa `performers` como "Nombre, Rol - Nombre, Rol".
    /// Trocear por comas antes que por " - " convierte cada rol en artista y
    /// desplaza el rol a la persona anterior; un "/" en el nombre no separa.
    #[test]
    fn parse_credits_string_keeps_qobuz_name_first_roles_with_their_names() {
        let pair = |name: &str, role: &str| (name.to_string(), role.to_string());

        let parsed = parse_credits_string(
            "Michael Jackson, Vocal - Vincent Price, Speaker",
            "performer",
        );
        assert_eq!(
            parsed,
            vec![
                pair("Michael Jackson", "Vocal"),
                pair("Vincent Price", "Speaker")
            ],
            "roles must not become artists and must stay with their person"
        );

        let parsed = parse_credits_string(
            "Michael Jackson, MainArtist, Composer, Lyricist - Quincy Jones, Producer",
            "performer",
        );
        assert_eq!(
            parsed,
            vec![
                pair("Michael Jackson", "MainArtist, Composer, Lyricist"),
                pair("Quincy Jones", "Producer")
            ]
        );

        assert_eq!(
            parse_credits_string("AC/DC", "performer"),
            vec![pair("AC/DC", "performer")],
            "a '/' inside an artist name is not a list separator"
        );
    }
}

/// Regresión #715: `finalize_cleaned_title` recortaba `len() - 2` bytes para
/// quitar " -", pero " –" y " —" ocupan 4, así que el índice caía dentro de
/// la raya y el slice entraba en pánico.
#[cfg(test)]
mod issue_715_remaster_dash_tests {
    use super::*;

    #[test]
    fn trailing_en_and_em_dashes_are_removed_without_panicking() {
        for title in ["Song – (Remastered)", "Song — (Remastered)", "Song –"] {
            assert_eq!(
                strip_redundant_remaster(title, "Album (Remastered)"),
                "Song",
                "{title:?}"
            );
        }
    }
}

/// Regresión #659: `is_valid_isrc` medía BYTES con `len()` y luego indexaba
/// `chars[..]`, así que un candidato multi-byte de 12 bytes entraba en pánico.
#[cfg(test)]
mod issue_659_isrc_tests {
    use super::*;

    #[test]
    fn multibyte_candidates_are_rejected_without_panicking() {
        // 12 bytes, 6 chars: la comprobación por bytes pasaba y `chars[6]` paniqueaba.
        assert!(!is_valid_isrc("éééééé"));
        // 12 chars, 24 bytes.
        assert!(!is_valid_isrc("éééééééééééé"));
        // 18 bytes, 6 chars.
        assert!(!is_valid_isrc("日本語日本語"));
        // 9 bytes ASCII + un carácter de 3 bytes = 12 bytes, 10 chars.
        assert!(!is_valid_isrc("USRC17607日"));
    }

    #[test]
    fn ascii_isrcs_still_validate() {
        assert!(is_valid_isrc("USRC17607839"));
        assert!(is_valid_isrc("GBAYE0601477"));
        assert!(is_valid_isrc("FR6V81200045"));
        assert!(!is_valid_isrc("USRC1760783"));
        assert!(!is_valid_isrc("USRC1760783X"));
    }

    #[test]
    fn arbitrary_unicode_never_panics() {
        for candidate in [
            "",
            "é",
            "éééééé",
            "日本語日本語",
            "КиноКиноКино",
            "🇯🇵🇯🇵🇯🇵",
            "USRC17607839 ",
        ] {
            let _ = is_valid_isrc(candidate);
        }
    }
}

/// Robustez de la capa de metadatos ante UTF-8 externo arbitrario (nombres de
/// proveedor, créditos, ISRC). No es un fuzzer abierto: un generador sembrado y
/// acotado mantiene el barrido reproducible y barato.
#[cfg(test)]
mod hostile_input_tests {
    use super::*;
    use crate::hostile_input::strings;

    const HOSTILE: &[&str] = &[
        "",
        " ",
        "\0",
        "\u{FFFD}",
        "&",
        "&;",
        "&#x110000;",
        "&#xD800;",
        "&#x1F600;",
        "&amp",
        "Ã",
        "Â",
        "Ã©",
        "İ",
        "ı",
        "𝄞",
        "\u{10FFFF}",
        "a\r\n-b",
        "Guitar\r - ",
        " - ",
        ":",
        ",",
        "[]()",
        "{}",
        "{\"guitar\":\"Brian May\",\"main\":\"Freddie Mercury - Vocals, Piano\"}",
        "USRC17607839",
        "usrc17607839",
        "134683067",
        "日本語日本語",
        "🇯🇵🇯🇵🇯🇵",
        "a\u{200F}b\u{202E}c",
        "\u{0301}\u{0301}\u{0301}",
    ];

    fn corpus() -> Vec<String> {
        let mut all: Vec<String> = HOSTILE.iter().map(|s| (*s).to_string()).collect();
        all.extend(strings(256, 40));
        all
    }

    fn has_layout_control(text: &str) -> bool {
        text.contains(['\r', '\n', '\t'])
    }

    #[test]
    fn isrc_validation_only_accepts_twelve_ascii_chars() {
        for candidate in corpus() {
            if is_valid_isrc(&candidate) {
                let trimmed = candidate.trim();
                assert_eq!(trimmed.chars().count(), 12, "ISRC aceptado: {candidate:?}");
                assert!(trimmed.is_ascii(), "ISRC no ASCII aceptado: {candidate:?}");
            }
        }
    }

    #[test]
    fn name_sanitizers_return_trimmed_control_free_text() {
        for raw in corpus() {
            let artist = sanitize_artist_name(&raw);
            let album = sanitize_album_title(&raw);
            let track = sanitize_track_title(&raw);
            for out in [&artist, &album, &track] {
                assert_eq!(
                    out.trim(),
                    out.as_str(),
                    "salida sin recortar: {raw:?} -> {out:?}"
                );
                assert!(
                    !has_layout_control(out),
                    "control sin limpiar: {raw:?} -> {out:?}"
                );
            }
        }
    }

    #[test]
    fn metadata_parsers_are_total_on_hostile_utf8() {
        for raw in corpus() {
            let _ = decode_html_entities(&raw);
            let _ = clean_mojibake(&raw);
            let _ = strip_artist_role_annotations(&raw);
            let _ = extract_featured_artists(&raw);
            let _ = clean_title_and_extract_featured(&raw);
            let _ = classify_title(Some(&raw));
            let _ = classify_artist(Some(&raw));
            let _ = classify_album(Some(&raw));
            let _ = normalize_compilation_artist_name(&raw, true);
            let _ = normalize_compilation_artist_name(&raw, false);
            let _ = strip_redundant_remaster(&raw, &raw);
            let _ = title_matches(&raw, &raw);
            let _ = artist_matches(&raw, &raw);
            let _ = split_technical_role_and_name(&raw);
            let _ = has_technical_role_prefix(&raw);

            let (name, role) = parse_credit_role_and_name(&raw, "performer");
            assert!(!has_layout_control(&name) && !has_layout_control(&role));

            for (name, role) in parse_credits_string(&raw, "performer") {
                assert!(!name.is_empty(), "crédito sin nombre: {raw:?}");
                assert!(!has_layout_control(&name) && !has_layout_control(&role));
            }
        }
    }

    #[test]
    fn ascii_case_insensitive_search_stays_on_char_boundaries() {
        const NEEDLES: &[&str] = &["", "a", "[", "Guitar", " - ", "USRC", "zzz", ":"];
        for haystack in corpus() {
            for needle in NEEDLES {
                if let Some(pos) = find_ascii_case_insensitive(&haystack, needle) {
                    assert!(pos <= haystack.len(), "{haystack:?} / {needle:?}");
                    assert!(
                        haystack.is_char_boundary(pos),
                        "índice fuera de frontera: {haystack:?} / {needle:?} -> {pos}"
                    );
                }
            }
        }
    }
}

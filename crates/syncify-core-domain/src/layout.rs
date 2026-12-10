//! Library Layout Engine & Path Sanitization for Syncify
//!
//! Provides deterministic folder structure generation, file naming template substitution,
//! Windows-safe sanitization, and sidecar path resolution.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Sanitizes a string for use as a directory or file name across Windows, Linux, and macOS.
///
/// Rules applied:
/// 1. Replaces Windows forbidden characters: `< > : " / \ | ? *` with `_`
/// 2. Replaces ASCII control characters (0..31) with `_`
/// 3. Collapses multiple consecutive spaces into a single space
/// 4. Trims leading and trailing whitespace and dots (which Windows prohibits on directories/files)
/// 5. Protects against reserved Windows device names: `CON, PRN, AUX, NUL, COM1..9, LPT1..9`
pub fn sanitize_filename(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();

    // Collapse consecutive whitespace/spaces into a single space
    let mut collapsed = String::with_capacity(s.len());
    let mut prev_is_space = false;
    for c in s.chars() {
        if c == ' ' {
            if !prev_is_space {
                collapsed.push(c);
                prev_is_space = true;
            }
        } else {
            collapsed.push(c);
            prev_is_space = false;
        }
    }

    let trimmed = collapsed.trim_matches(&[' ', '.'][..]);
    if trimmed.is_empty() {
        return "Unknown".to_string();
    }

    // Windows reserved device names check
    let upper = trimmed.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );

    if is_reserved {
        format!("{}_", trimmed)
    } else {
        trimmed.to_string()
    }
}

/// Detects if an artist string represents Various Artists / compilation indicators.
pub fn is_various_artists(artist: &str) -> bool {
    crate::metadata::is_various_artists_variant(artist)
}

/// Nombre del directorio de cuarentena de entregas rechazadas.
///
/// Única fuente de verdad para el gate D05 (`worker::quarantine_rejected_file`)
/// y para el escáner de biblioteca: un rechazo se aparta a
/// `<raíz de la biblioteca>/.syncify-quarantine/<ruta relativa>/` (o, fuera de
/// la biblioteca, a `<directorio de la entrega>/.syncify-quarantine/`) y la
/// biblioteca no debe indexarlo jamás, a cualquier profundidad.
pub const REJECTION_QUARANTINE_DIR_NAME: &str = ".syncify-quarantine";

/// Directorio de cuarentena hermano de `parent`.
pub fn rejection_quarantine_dir(parent: &Path) -> PathBuf {
    parent.join(REJECTION_QUARANTINE_DIR_NAME)
}

/// `true` si algún componente de `path` es el directorio de cuarentena de
/// rechazos, a cualquier profundidad y tanto para el propio directorio como
/// para los ficheros que contiene.
pub fn is_rejection_quarantine(path: &Path) -> bool {
    path.components()
        .any(|component| component.as_os_str() == REJECTION_QUARANTINE_DIR_NAME)
}

/// Calculates the canonical album folder name: `[{Year}] {Album}` when year is valid (1900..=2100).
pub fn canonical_album_name(album: &str, year: Option<i32>) -> String {
    let safe_album = sanitize_filename(album);
    match year {
        Some(y) if (1900..=2100).contains(&y) => format!("[{}] {}", y, safe_album),
        _ => safe_album,
    }
}

/// Configuration options for folder and file templates (matching `folder_settings` table in SQLite)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FolderFileTemplateConfig {
    pub folder_template: String,
    pub file_template: String,
    pub artist_separator: String,
    pub replace_spaces_with: Option<String>,
    pub max_path_length: usize,
}

impl Default for FolderFileTemplateConfig {
    fn default() -> Self {
        Self {
            folder_template: "{AlbumArtist}/[{Year}] {Album}".to_string(),
            file_template: "{TrackNumber:pad2} - {Title}".to_string(),
            artist_separator: ", ".to_string(),
            replace_spaces_with: None,
            max_path_length: 255,
        }
    }
}

/// Metadata context passed to template substitution
#[derive(Debug, Clone, Default)]
pub struct TrackLayoutContext<'a> {
    pub artist: &'a str,
    pub album_artist: Option<&'a str>,
    pub album: &'a str,
    pub title: &'a str,
    pub year: Option<i32>,
    pub original_date: Option<&'a str>,
    pub track_number: u32,
    pub track_total: Option<u32>,
    pub disc_number: u32,
    pub total_discs: u32,
    pub format: &'a str,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<f64>,
    /// Servicio que sirvió el audio (`Qobuz`, `Tidal`, ...). Nunca la cuenta.
    pub source: Option<&'a str>,
    pub isrc: Option<&'a str>,
    pub mb_track_id: Option<&'a str>,
    pub mb_release_id: Option<&'a str>,
    pub barcode: Option<&'a str>,
    pub catalog_number: Option<&'a str>,
    pub label: Option<&'a str>,
    pub genre: Option<&'a str>,
    pub release_type: Option<&'a str>,
    pub media: Option<&'a str>,
    pub composer: Option<&'a str>,
    pub work: Option<&'a str>,
}

/// Resultado de resolver una ruta con las plantillas configuradas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackPathResolution {
    pub path: PathBuf,
    /// Placeholders que el renderer no reconoce. Se retiran de la ruta para no
    /// dejar llaves literales; el llamador puede avisar con esta lista.
    pub unknown_variables: Vec<String>,
}

/// Structured Library Layout Engine
#[derive(Debug, Clone)]
pub struct LibraryLayout {
    pub base_dir: PathBuf,
    pub config: FolderFileTemplateConfig,
}

impl LibraryLayout {
    pub fn new(base_dir: impl AsRef<Path>) -> Self {
        Self {
            base_dir: base_dir.as_ref().to_path_buf(),
            config: FolderFileTemplateConfig::default(),
        }
    }

    pub fn with_config(base_dir: impl AsRef<Path>, config: FolderFileTemplateConfig) -> Self {
        Self {
            base_dir: base_dir.as_ref().to_path_buf(),
            config,
        }
    }

    /// Effective album artist (defaults to track artist if absent)
    pub fn effective_album_artist<'a>(&self, ctx: &TrackLayoutContext<'a>) -> &'a str {
        ctx.album_artist
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(ctx.artist)
    }

    /// Path to Artist Directory: `{base_dir}/{AlbumArtist}`
    pub fn artist_dir(&self, artist: &str) -> PathBuf {
        let safe_artist = if is_various_artists(artist) {
            "Various Artists".to_string()
        } else {
            let s = sanitize_filename(artist);
            self.apply_space_replacement(&s)
        };
        self.base_dir.join(safe_artist)
    }

    /// Canonical Path to Album Directory: `{base_dir}/{AlbumArtist}/[{Year}] {Album}`
    pub fn canonical_album_dir(&self, artist: &str, album: &str, year: Option<i32>) -> PathBuf {
        let safe_artist = if is_various_artists(artist) {
            "Various Artists".to_string()
        } else {
            let s = sanitize_filename(artist);
            self.apply_space_replacement(&s)
        };

        let folder_name = canonical_album_name(album, year);
        let safe_folder = self.apply_space_replacement(&folder_name);

        self.base_dir.join(safe_artist).join(safe_folder)
    }

    /// Path to Album Directory: `{base_dir}/{AlbumArtist}/[{Year}] {Album}`
    pub fn album_dir(&self, artist: &str, album: &str, year: Option<i32>) -> PathBuf {
        self.canonical_album_dir(artist, album, year)
    }

    /// Path to Disc Directory (if multi-disc): `{AlbumDir}/Disc {DiscNumber}`
    pub fn disc_dir(
        &self,
        artist: &str,
        album: &str,
        year: Option<i32>,
        disc_number: u32,
        total_discs: u32,
    ) -> PathBuf {
        let alb_dir = self.canonical_album_dir(artist, album, year);
        if total_discs > 1 {
            alb_dir.join(format!("Disc {}", disc_number))
        } else {
            alb_dir
        }
    }

    /// Canonical Path to Track File using standard canonical layout:
    /// Standard: `{TargetDir}/{TrackNumber:02} - {Title}.{ext}`
    /// Various Artists: `{TargetDir}/{TrackNumber:02} - {TrackArtist} - {Title}.{ext}`
    #[allow(clippy::too_many_arguments)]
    pub fn canonical_track_path(
        &self,
        album_artist: &str,
        track_artist: &str,
        album: &str,
        year: Option<i32>,
        disc_number: u32,
        total_discs: u32,
        track_number: u32,
        title: &str,
        ext: &str,
    ) -> PathBuf {
        let target_dir = self.disc_dir(album_artist, album, year, disc_number, total_discs);
        let safe_title = sanitize_filename(title);
        let safe_title = self.apply_space_replacement(&safe_title);
        let ext_clean = ext.trim_start_matches('.');

        let file_name = if is_various_artists(album_artist) {
            let safe_track_artist = sanitize_filename(track_artist);
            let safe_track_artist = self.apply_space_replacement(&safe_track_artist);
            if safe_track_artist.is_empty() || is_various_artists(&safe_track_artist) {
                format!("{:02} - {}.{}", track_number, safe_title, ext_clean)
            } else {
                format!(
                    "{:02} - {} - {}.{}",
                    track_number, safe_track_artist, safe_title, ext_clean
                )
            }
        } else {
            format!("{:02} - {}.{}", track_number, safe_title, ext_clean)
        };

        target_dir.join(file_name)
    }

    /// Path to Track File using standard canonical layout:
    /// `{TargetDir}/{TrackNumber:02} - {Title}.{ext}`
    /// (For Various Artists: `{TrackNumber:02} - {TrackArtist} - {Title}.{ext}`)
    #[allow(clippy::too_many_arguments)]
    pub fn track_path(
        &self,
        album_artist: &str,
        track_artist: &str,
        album: &str,
        year: Option<i32>,
        disc_number: u32,
        total_discs: u32,
        track_number: u32,
        title: &str,
        ext: &str,
    ) -> PathBuf {
        self.canonical_track_path(
            album_artist,
            track_artist,
            album,
            year,
            disc_number,
            total_discs,
            track_number,
            title,
            ext,
        )
    }

    /// Path to Track File resolved dynamically from template configuration.
    ///
    /// Los placeholders desconocidos se retiran de la ruta en lugar de quedar
    /// literales. [`Self::resolve_track_path_report`] expone cuáles fueron para
    /// que el llamador pueda avisar.
    pub fn resolve_track_path(&self, ctx: &TrackLayoutContext) -> PathBuf {
        self.resolve_track_path_report(ctx).path
    }

    /// Igual que [`Self::resolve_track_path`], devolviendo también los
    /// placeholders desconocidos retirados de las plantillas.
    pub fn resolve_track_path_report(&self, ctx: &TrackLayoutContext) -> TrackPathResolution {
        let album_artist = self.effective_album_artist(ctx);
        let safe_artist = sanitize_filename(ctx.artist);
        let safe_album_artist = if is_various_artists(album_artist) {
            "Various Artists".to_string()
        } else {
            sanitize_filename(album_artist)
        };
        let safe_album = sanitize_filename(ctx.album);
        let safe_title = sanitize_filename(ctx.title);
        let ext_clean = ctx.format.trim_start_matches('.');

        let year_str = ctx
            .year
            .map(|y| y.to_string())
            .or_else(|| {
                ctx.original_date
                    .and_then(|d| d.get(..4).map(|s| s.to_string()))
            })
            .unwrap_or_default();

        let orig_date_str = ctx.original_date.unwrap_or(&year_str);

        let quality = match (ctx.bit_depth, ctx.sample_rate) {
            (Some(bit_depth), Some(sample_rate)) => {
                format!("{}-{}", bit_depth, (sample_rate / 1000.0).round() as i64)
            }
            _ => String::new(),
        };
        let sample_rate_str = ctx
            .sample_rate
            .map(|rate| (rate.round() as i64).to_string())
            .unwrap_or_default();
        let bit_depth_str = ctx
            .bit_depth
            .map(|depth| depth.to_string())
            .unwrap_or_default();
        let first_letter = album_artist
            .chars()
            .find(|c| c.is_alphanumeric())
            .map(|c| c.to_string())
            .unwrap_or_default();
        let first_letter_upper = first_letter.to_uppercase();

        let values: Vec<(&str, String)> = vec![
            ("AlbumArtist", safe_album_artist),
            ("Artist", safe_artist),
            ("Album", safe_album),
            ("Year", year_str.clone()),
            ("OriginalDate", orig_date_str.to_string()),
            ("Date", orig_date_str.to_string()),
            ("Title", safe_title),
            ("TrackNumber:pad2", format!("{:02}", ctx.track_number)),
            ("TrackNumber", ctx.track_number.to_string()),
            ("DiscNumber:pad2", format!("{:02}", ctx.disc_number)),
            ("DiscNumber", ctx.disc_number.to_string()),
            ("Format:lower", ext_clean.to_lowercase()),
            ("Format", ext_clean.to_string()),
            ("Quality", quality),
            ("SampleRate", sample_rate_str),
            ("BitDepth", bit_depth_str),
            ("Source", sanitized_template_value(ctx.source)),
            ("ISRC", sanitized_template_value(ctx.isrc)),
            ("MBTrackID", sanitized_template_value(ctx.mb_track_id)),
            ("MBReleaseID", sanitized_template_value(ctx.mb_release_id)),
            ("Barcode", sanitized_template_value(ctx.barcode)),
            (
                "CatalogNumber",
                sanitized_template_value(ctx.catalog_number),
            ),
            ("Label", sanitized_template_value(ctx.label)),
            ("Genre", sanitized_template_value(ctx.genre)),
            ("ReleaseType", sanitized_template_value(ctx.release_type)),
            ("Media", sanitized_template_value(ctx.media)),
            ("Composer", sanitized_template_value(ctx.composer)),
            ("Work", sanitized_template_value(ctx.work)),
            ("FirstLetter", first_letter),
            ("FirstLetter:upper", first_letter_upper.clone()),
            ("ArtistInitial", first_letter_upper),
        ];

        // 1. Substitute Folder Template
        let mut folder_template = self.config.folder_template.clone();
        if year_str.is_empty() {
            folder_template = folder_template
                .replace("[{Year}] ", "")
                .replace("[{Year}]", "")
                .replace("{Year} - ", "")
                .replace("{Year} ", "");
        }
        let (folder_rel, mut unknown_variables) = render_template(&folder_template, &values);

        // Clean folder parts and apply space replacements
        let mut folder_parts: Vec<String> = folder_rel
            .split('/')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| {
                let s = sanitize_filename(p);
                self.apply_space_replacement(&s)
            })
            .collect();

        let max_len = if self.config.max_path_length > 0 {
            self.config.max_path_length
        } else {
            255
        };

        let mut target_dir = self.base_dir.clone();
        let base_len = target_dir.to_string_lossy().len();
        let budget_for_folders_and_file = if max_len > base_len + 15 {
            max_len - base_len
        } else {
            30
        };
        let part_budget = (budget_for_folders_and_file / (folder_parts.len().max(1) + 1)).max(10);

        for part in &mut folder_parts {
            if part.len() > part_budget && max_len < 260 {
                // part_budget es un presupuesto en BYTES: recortar directo
                // panicaría partiend un carácter multi-byte ("Кино" con
                // presupuesto impar).
                let trimmed =
                    truncate_at_char_boundary(part, part_budget).trim_end_matches(&[' ', '.'][..]);
                *part = trimmed.to_string();
            }
            target_dir.push(&*part);
        }

        // Multi-disc subfolder if not already specified in folder_template
        if ctx.total_discs > 1 && !self.config.folder_template.contains("{DiscNumber") {
            target_dir.push(format!("Disc {}", ctx.disc_number));
        }

        // 2. Substitute File Template
        let is_va = album_artist.eq_ignore_ascii_case("Various Artists")
            || album_artist.eq_ignore_ascii_case("VA")
            || album_artist.eq_ignore_ascii_case("Various");

        let mut file_template = self.config.file_template.clone();

        // If template doesn't specify track artist for Various Artists, inject artist for clarity
        if is_va && !file_template.contains("{Artist}") && !file_template.contains("{AlbumArtist}")
        {
            file_template = "{TrackNumber:pad2} - {Artist} - {Title}".to_string();
        }

        let (file_base, file_unknown_variables) = render_template(&file_template, &values);
        for variable in file_unknown_variables {
            if !unknown_variables.contains(&variable) {
                unknown_variables.push(variable);
            }
        }

        let safe_file_base = sanitize_filename(&file_base);
        let safe_file_base = self.apply_space_replacement(&safe_file_base);

        let file_name = if safe_file_base.ends_with(&format!(".{}", ext_clean)) {
            safe_file_base
        } else {
            format!("{}.{}", safe_file_base, ext_clean)
        };

        let mut final_path = target_dir.join(&file_name);

        // Truncate stem if max_path_length is exceeded
        let path_len = final_path.to_string_lossy().len();
        if path_len > max_len {
            let overflow = path_len - max_len;
            let ext_suffix = format!(".{}", ext_clean);
            let stem = file_name.trim_end_matches(&ext_suffix);
            if stem.len() > overflow + 1 {
                let truncated_stem = truncate_at_char_boundary(stem, stem.len() - overflow);
                let truncated_file_name = format!(
                    "{}{}",
                    truncated_stem.trim_end_matches(&[' ', '.'][..]),
                    ext_suffix
                );
                final_path = target_dir.join(truncated_file_name);
            }
        }

        TrackPathResolution {
            path: final_path,
            unknown_variables,
        }
    }

    /// Path to Lyrics File (`.lrc`): matching the exact base name and folder of the track
    pub fn lyrics_path_for_track(&self, track_path: &Path) -> PathBuf {
        track_path.with_extension("lrc")
    }

    /// Helper to resolve collisions if destination file already exists
    pub fn resolve_unique_path(&self, target_path: &Path) -> PathBuf {
        if !target_path.exists() {
            return target_path.to_path_buf();
        }

        let stem = target_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("file");
        let ext = target_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let parent = target_path.parent().unwrap_or_else(|| Path::new(""));

        for idx in 1..1000 {
            let candidate_name = if ext.is_empty() {
                format!("{} ({})", stem, idx)
            } else {
                format!("{} ({}).{}", stem, idx, ext)
            };
            let candidate_path = parent.join(candidate_name);
            if !candidate_path.exists() {
                return candidate_path;
            }
        }

        target_path.to_path_buf()
    }

    /// Disambiguated path for collision resolution when two distinct tracks share title/artist:
    /// Injects source/edition context deterministically.
    pub fn resolve_disambiguated_track_path(
        &self,
        ctx: &TrackLayoutContext,
        disambiguator: Option<&str>,
    ) -> PathBuf {
        let base_path = self.resolve_track_path(ctx);
        if let Some(dis) = disambiguator {
            if !dis.trim().is_empty() {
                return self.with_disambiguator(&base_path, dis);
            }
        }
        self.resolve_unique_path(&base_path)
    }

    /// Inserta `[disambiguator]` entre el nombre y la extensión de `path`,
    /// saneado igual que el resto de la ruta. Es puro: no mira el disco, así
    /// que el mismo desambiguador produce siempre la misma ruta (#459).
    pub fn with_disambiguator(&self, path: &Path, disambiguator: &str) -> PathBuf {
        let parent = path.parent().unwrap_or_else(|| Path::new(""));
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("track");
        let safe_dis = self.apply_space_replacement(&sanitize_filename(disambiguator.trim()));
        let file_name = match path.extension().and_then(|e| e.to_str()) {
            Some(ext) if !ext.is_empty() => format!("{} [{}].{}", stem, safe_dis, ext),
            _ => format!("{} [{}]", stem, safe_dis),
        };
        parent.join(file_name)
    }

    fn apply_space_replacement(&self, text: &str) -> String {
        if let Some(ref repl) = self.config.replace_spaces_with {
            if !repl.is_empty() {
                return text.replace(' ', repl);
            }
        }
        text.to_string()
    }
}

/// Sanea un valor opcional de plantilla. Un valor ausente o vacío se resuelve
/// a cadena vacía (el token desaparece), no a `Unknown`.
fn sanitized_template_value(value: Option<&str>) -> String {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(sanitize_filename)
        .unwrap_or_default()
}

/// Sustituye los placeholders `{Nombre}` de `template`.
///
/// Un placeholder no reconocido se retira y se devuelve en la lista para que
/// el llamador avise; nunca queda literal en la ruta. Los valores ya vienen
/// saneados y no se vuelven a interpretar como plantilla.
fn render_template(template: &str, values: &[(&str, String)]) -> (String, Vec<String>) {
    let mut output = String::with_capacity(template.len());
    let mut unknown_variables = Vec::new();
    let mut rest = template;

    while let Some(open) = rest.find('{') {
        output.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            output.push_str(&rest[open..]);
            return (output, unknown_variables);
        };
        let name = &after_open[..close];
        if let Some((_, value)) = values.iter().find(|(key, _)| *key == name) {
            output.push_str(value);
        } else if !unknown_variables.iter().any(|seen| seen == name) {
            unknown_variables.push(name.to_string());
        }
        rest = &after_open[close + 1..];
    }

    output.push_str(rest);
    (output, unknown_variables)
}

/// Recorta `s` a lo sumo `max_bytes` sin partir un carácter UTF-8 multi-byte.
///
/// `&s[..max_bytes]` panicaría si el corte cae dentro de un carácter: los
/// presupuestos de longitud son en BYTES y los títulos/artistas vienen de
/// tags Unicode arbitrarios (cirílico, CJK).
fn truncate_at_char_boundary(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes || s.is_char_boundary(max_bytes) {
        return &s[..max_bytes.min(s.len())];
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_truncate_at_char_boundary_never_splits_utf8() {
        // Presupuesto en bytes sobre texto multi-byte: el corte debe caer en
        // frontera de carácter, nunca dentro de uno.
        assert_eq!(truncate_at_char_boundary("кинокино", 5), "ки");
        assert_eq!(truncate_at_char_boundary("日本語の曲", 4), "日");
        assert_eq!(truncate_at_char_boundary("abcdef", 3), "abc");
        assert_eq!(truncate_at_char_boundary("abc", 10), "abc");
        assert_eq!(truncate_at_char_boundary("", 4), "");
    }

    #[test]
    fn test_track_path_long_cyrillic_album_does_not_panic() {
        // Regresión clase-genre: el presupuesto de longitud es en BYTES y el
        // corte directo panicaba con álbumes multi-byte ("byte index N is not
        // a char boundary").
        let album = "ОченьДлинноеНазваниеАльбомаКотороеПревышаетВсякийБюджет".repeat(2);
        let layout = LibraryLayout::new("/Music");
        let p = layout.track_path(
            "Кино",
            "Кино",
            &album,
            Some(2020),
            1,
            1,
            1,
            "Звезда",
            "flac",
        );
        let s = p.to_string_lossy().to_string();
        assert!(s.contains("Кино"), "ruta generada: {}", s);
    }

    #[test]
    fn test_sanitize_filename_forbidden_chars_collapse_and_trim() {
        // Prohibidos en Windows, colapso de espacios y recorte de puntos/espacios.
        let cases = [
            ("AC/DC", "AC_DC"),
            ("What? Move!", "What_ Move!"),
            ("Artist : Album <Deluxe>", "Artist _ Album _Deluxe_"),
            (r#"Song "Quotes" | Remix"#, "Song _Quotes_ _ Remix"),
            ("Asterisk*", "Asterisk_"),
            ("Album  Title   Extra", "Album Title Extra"),
            ("Artist : Title ?", "Artist _ Title _"),
            ("  Leading and   Trailing.  ", "Leading and Trailing"),
            ("Double   Space: In/Path*", "Double Space_ In_Path_"),
        ];
        for (input, expected) in cases {
            assert_eq!(sanitize_filename(input), expected, "input: {input:?}");
        }
    }

    #[test]
    fn test_sanitize_filename_windows_reserved_names() {
        assert_eq!(sanitize_filename("CON"), "CON_");
        assert_eq!(sanitize_filename("aux"), "aux_");
        assert_eq!(sanitize_filename("Nul"), "Nul_");
        assert_eq!(sanitize_filename("COM1"), "COM1_");
        assert_eq!(sanitize_filename("LPT9"), "LPT9_");
    }

    #[test]
    fn test_sanitize_filename_trim_dots_and_spaces() {
        assert_eq!(sanitize_filename("  Trim. "), "Trim");
        assert_eq!(sanitize_filename("...Hidden..."), "Hidden");
        assert_eq!(sanitize_filename("   "), "Unknown");
        assert_eq!(sanitize_filename(""), "Unknown");
    }

    #[test]
    fn test_cli_compatible_track_layout_by_disc_count_and_artist() {
        let layout = LibraryLayout::new("/Music");
        // (artist, album_artist, album, year, disc, total_discs, track, title, esperado)
        let cases = [
            (
                "Queen",
                "Queen",
                "A Night at the Opera",
                Some(1975),
                1,
                1,
                4,
                "Bohemian Rhapsody",
                PathBuf::from("/Music")
                    .join("Queen")
                    .join("[1975] A Night at the Opera")
                    .join("04 - Bohemian Rhapsody.flac"),
            ),
            (
                "Pink Floyd",
                "Pink Floyd",
                "The Wall",
                Some(1979),
                2,
                2,
                1,
                "Hey You",
                PathBuf::from("/Music")
                    .join("Pink Floyd")
                    .join("[1979] The Wall")
                    .join("Disc 2")
                    .join("01 - Hey You.flac"),
            ),
            (
                "Various Artists",
                "Daft Punk",
                "Now That's What I Call Music!",
                Some(2024),
                1,
                1,
                1,
                "Get Lucky",
                PathBuf::from("/Music")
                    .join("Various Artists")
                    .join("[2024] Now That's What I Call Music!")
                    .join("01 - Daft Punk - Get Lucky.flac"),
            ),
        ];
        for (artist, album_artist, album, year, disc, total_discs, track, title, expected) in cases
        {
            let track_path = layout.track_path(
                artist,
                album_artist,
                album,
                year,
                disc,
                total_discs,
                track,
                title,
                "flac",
            );
            assert_eq!(
                track_path, expected,
                "artist: {artist:?}, album: {album:?}, disc: {disc}/{total_discs}"
            );
        }
    }

    #[test]
    fn test_template_substitution_custom() {
        let config = FolderFileTemplateConfig {
            folder_template: "{Artist}/{Album}".to_string(),
            file_template: "{TrackNumber} - {Title}".to_string(),
            artist_separator: ", ".to_string(),
            replace_spaces_with: None,
            max_path_length: 255,
        };

        let layout = LibraryLayout::with_config("/Music", config);
        let ctx = TrackLayoutContext {
            artist: "David Bowie",
            album_artist: Some("David Bowie"),
            album: "Heroes",
            title: "Heroes",
            year: Some(1977),
            original_date: Some("1977-10-14"),
            track_number: 3,
            track_total: Some(10),
            disc_number: 1,
            total_discs: 1,
            format: "flac",
            bit_depth: Some(24),
            sample_rate: Some(96000.0),
            ..Default::default()
        };

        let resolved = layout.resolve_track_path(&ctx);
        let expected = PathBuf::from("/Music")
            .join("David Bowie")
            .join("Heroes")
            .join("3 - Heroes.flac");

        assert_eq!(resolved, expected);
    }

    #[test]
    fn test_sidecar_paths() {
        // Sidecars always live in the album directory under their fixed names
        // (the contract the tag writers and sidecar pipelines rely on).
        let layout = LibraryLayout::new("/Music");
        let album_dir = layout.album_dir("Linkin Park", "From Zero", Some(2024));

        assert_eq!(
            album_dir,
            PathBuf::from("/Music")
                .join("Linkin Park")
                .join("[2024] From Zero")
        );
        assert_eq!(
            album_dir.join("cover.jpg"),
            PathBuf::from("/Music")
                .join("Linkin Park")
                .join("[2024] From Zero")
                .join("cover.jpg")
        );
    }

    #[test]
    fn test_folder_template_resolves_the_album_directory() {
        // The folder_template contract is honored by `resolve_track_path`: the track
        // must land inside `{AlbumArtist}/{Album}` when that template is configured.
        let config = FolderFileTemplateConfig {
            folder_template: "{AlbumArtist}/{Album}".to_string(),
            file_template: "{TrackNumber:pad2} - {Title}".to_string(),
            artist_separator: ", ".to_string(),
            replace_spaces_with: None,
            max_path_length: 255,
        };
        let layout = LibraryLayout::with_config("/Music", config);
        let ctx = TrackLayoutContext {
            artist: "Daft Punk",
            album_artist: Some("Daft Punk"),
            album: "Discovery",
            title: "One More Time",
            year: Some(2001),
            original_date: None,
            track_number: 1,
            track_total: Some(14),
            disc_number: 1,
            total_discs: 1,
            format: "flac",
            bit_depth: Some(16),
            sample_rate: Some(44100.0),
            ..Default::default()
        };
        let track_path = layout.resolve_track_path(&ctx);
        let dir = track_path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        assert_eq!(
            dir,
            PathBuf::from("/Music").join("Daft Punk").join("Discovery")
        );
    }

    fn extended_template_config(
        folder_template: &str,
        file_template: &str,
    ) -> FolderFileTemplateConfig {
        FolderFileTemplateConfig {
            folder_template: folder_template.to_string(),
            file_template: file_template.to_string(),
            artist_separator: ", ".to_string(),
            replace_spaces_with: None,
            max_path_length: 255,
        }
    }

    fn extended_template_context() -> TrackLayoutContext<'static> {
        TrackLayoutContext {
            artist: "Daft Punk",
            album_artist: Some("Daft Punk"),
            album: "Discovery",
            title: "One More Time",
            year: Some(2001),
            original_date: Some("2001-03-12"),
            track_number: 1,
            track_total: Some(14),
            disc_number: 1,
            total_discs: 1,
            format: "flac",
            bit_depth: Some(24),
            sample_rate: Some(96000.0),
            source: Some("Qobuz"),
            isrc: Some("GBDUW0000059"),
            mb_track_id: Some("9f4e7d18-3c2b-4b5f-9a02-6d1f3b8c7e10"),
            mb_release_id: Some("1e0eee38-a9f6-49bf-84de-e53f85bc47b7"),
            barcode: Some("0724354265828"),
            catalog_number: Some("CDP 7 46001 2"),
            label: Some("Parlophone"),
            genre: Some("Electronic"),
            release_type: Some("Album"),
            media: Some("CD"),
            composer: Some("Thomas Bangalter"),
            work: Some("Discovery"),
        }
    }

    #[test]
    fn test_template_placeholders_render_expected_paths() {
        // (folder_template, file_template, ruta esperada)
        let cases = [
            (
                "{AlbumArtist}/[{Year}] {Album} [{Quality}] [{Source}] [{Label}] [{CatalogNumber}]",
                "{TrackNumber:pad2} - {Title} [{ISRC}] [{MBReleaseID}].{Format:lower}",
                PathBuf::from("/Music")
                    .join("Daft Punk")
                    .join("[2001] Discovery [24-96] [Qobuz] [Parlophone] [CDP 7 46001 2]")
                    .join("01 - One More Time [GBDUW0000059] [1e0eee38-a9f6-49bf-84de-e53f85bc47b7].flac"),
            ),
            (
                "{Quality}/{SampleRate}/{BitDepth}",
                "{TrackNumber:pad2} - {Title}.{Format:lower}",
                PathBuf::from("/Music")
                    .join("24-96")
                    .join("96000")
                    .join("24")
                    .join("01 - One More Time.flac"),
            ),
            (
                "{FirstLetter:upper}/{ArtistInitial}/{AlbumArtist}/{Album}",
                "{TrackNumber:pad2} - {Title}.{Format:lower}",
                PathBuf::from("/Music")
                    .join("D")
                    .join("D")
                    .join("Daft Punk")
                    .join("Discovery")
                    .join("01 - One More Time.flac"),
            ),
        ];
        for (folder_template, file_template, expected) in cases {
            let layout = LibraryLayout::with_config(
                "/Music",
                extended_template_config(folder_template, file_template),
            );
            let resolution = layout.resolve_track_path_report(&extended_template_context());
            assert!(
                resolution.unknown_variables.is_empty(),
                "plantilla {folder_template:?}: {:?}",
                resolution.unknown_variables
            );
            assert_eq!(resolution.path, expected, "plantilla {folder_template:?}");
        }
    }

    #[test]
    fn test_unknown_template_variable_is_removed_and_reported() {
        let config = extended_template_config(
            "{AlbumArtist}/{UnknownFolder}/{Album}",
            "{TrackNumber:pad2} - {Title}{UnknownSuffix}.{Format:lower}",
        );
        let layout = LibraryLayout::with_config("/Music", config);

        let resolution = layout.resolve_track_path_report(&extended_template_context());

        assert_eq!(
            resolution.unknown_variables,
            vec!["UnknownFolder".to_string(), "UnknownSuffix".to_string()]
        );
        assert_eq!(
            resolution.path,
            PathBuf::from("/Music")
                .join("Daft Punk")
                .join("Discovery")
                .join("01 - One More Time.flac")
        );
        assert!(!resolution.path.to_string_lossy().contains('{'));
    }

    #[test]
    fn test_each_unknown_template_variable_is_reported_once_in_order() {
        let config = extended_template_config(
            "{AlbumArtist}/{Mood}/{Era}/{Mood}/{Album}",
            "{TrackNumber:pad2} - {Title}.{Format:lower}",
        );
        let layout = LibraryLayout::with_config("/Music", config);

        let resolution = layout.resolve_track_path_report(&extended_template_context());

        assert_eq!(resolution.unknown_variables, ["Mood", "Era"]);
    }

    #[test]
    fn test_missing_optional_metadata_never_leaves_placeholder_or_account() {
        let config = extended_template_config(
            "{AlbumArtist}/{Composer}/{Work}/{AccountEmail}",
            "{TrackNumber:pad2} - {Title}{Composer}.{Format:lower}",
        );
        let layout = LibraryLayout::with_config("/Music", config);
        let mut ctx = extended_template_context();
        ctx.composer = None;
        ctx.work = None;

        let resolution = layout.resolve_track_path_report(&ctx);

        assert_eq!(
            resolution.unknown_variables,
            vec!["AccountEmail".to_string()]
        );
        let rendered = resolution.path.to_string_lossy();
        assert!(
            !rendered.contains('{') && !rendered.contains('}'),
            "{rendered}"
        );
        assert!(!rendered.contains('@'), "{rendered}");
        assert_eq!(
            resolution.path,
            PathBuf::from("/Music")
                .join("Daft Punk")
                .join("01 - One More Time.flac")
        );
    }

    #[test]
    fn test_sanitize_filename_space_collapse_and_illegal_chars() {
        assert_eq!(
            sanitize_filename("Album  Title   Extra"),
            "Album Title Extra"
        );
        assert_eq!(sanitize_filename("Artist : Title ?"), "Artist _ Title _");
        assert_eq!(
            sanitize_filename("  Leading and   Trailing.  "),
            "Leading and Trailing"
        );
        assert_eq!(
            sanitize_filename("Double   Space: In/Path*"),
            "Double Space_ In_Path_"
        );
    }

    #[test]
    fn test_canonical_album_and_va_normalization() {
        assert_eq!(
            canonical_album_name("Random Access Memories", Some(2013)),
            "[2013] Random Access Memories"
        );
        assert_eq!(
            canonical_album_name("Unknown Year Album", None),
            "Unknown Year Album"
        );

        assert!(is_various_artists("Various Artists"));
        assert!(is_various_artists("VA"));
        assert!(is_various_artists("Various"));
        assert!(is_various_artists("v.a."));
        assert!(!is_various_artists("Vampire Weekend"));

        let layout = LibraryLayout::new("/Music");
        let alb_dir = layout.canonical_album_dir("VA", "Top Hits 2020", Some(2020));
        assert_eq!(
            alb_dir,
            PathBuf::from("/Music")
                .join("Various Artists")
                .join("[2020] Top Hits 2020")
        );

        let trk_path = layout.canonical_track_path(
            "VA",
            "The Weeknd",
            "Top Hits 2020",
            Some(2020),
            1,
            1,
            1,
            "Blinding Lights",
            "flac",
        );
        assert_eq!(
            trk_path,
            PathBuf::from("/Music")
                .join("Various Artists")
                .join("[2020] Top Hits 2020")
                .join("01 - The Weeknd - Blinding Lights.flac")
        );
    }

    /// #370: la cuarentena de rechazos es un nombre de layout, no una cadena
    /// suelta en cada call site. El componente debe reconocerse a cualquier
    /// profundidad y no confundirse con un directorio de nombre parecido.
    #[test]
    fn test_rejection_quarantine_layout_is_recognized() {
        assert_eq!(REJECTION_QUARANTINE_DIR_NAME, ".syncify-quarantine");

        let quarantine = rejection_quarantine_dir(Path::new("/Music/Album"));
        assert_eq!(
            quarantine,
            PathBuf::from("/Music/Album").join(".syncify-quarantine")
        );
        assert!(is_rejection_quarantine(&quarantine));
        assert!(is_rejection_quarantine(
            &quarantine.join("01 - Track.rejected-q7.flac")
        ));
        assert!(is_rejection_quarantine(Path::new(
            "/Music/Album/.syncify-quarantine/nested/track.flac"
        )));
        assert!(!is_rejection_quarantine(Path::new(
            "/Music/Album/01 - Track.flac"
        )));
        assert!(!is_rejection_quarantine(Path::new(
            "/Music/Album/.syncify-quarantine-copy/01 - Track.flac"
        )));
    }

    #[test]
    fn test_sanitize_filename_replaces_control_characters() {
        assert_eq!(sanitize_filename("Intro\tOutro"), "Intro_Outro");
        assert_eq!(sanitize_filename("A\u{0}B\u{1b}C"), "A_B_C");
    }

    #[test]
    fn test_canonical_album_name_only_prefixes_plausible_years() {
        assert_eq!(canonical_album_name("Album", Some(1900)), "[1900] Album");
        assert_eq!(canonical_album_name("Album", Some(2100)), "[2100] Album");
        // Los proveedores mandan 0 como «sin año»; tampoco valen años absurdos.
        for year in [0, 1899, 2101] {
            assert_eq!(canonical_album_name("Album", Some(year)), "Album", "{year}");
        }
    }

    #[test]
    fn test_album_artist_and_artist_dir_fall_back_and_sanitize() {
        let layout = LibraryLayout::new("/Music");
        let ctx = |album_artist| TrackLayoutContext {
            artist: "Freddie Mercury",
            album_artist,
            ..Default::default()
        };
        assert_eq!(layout.effective_album_artist(&ctx(Some("Queen"))), "Queen");
        assert_eq!(
            layout.effective_album_artist(&ctx(Some("  "))),
            "Freddie Mercury"
        );
        assert_eq!(layout.artist_dir("AC/DC"), PathBuf::from("/Music/AC_DC"));
        assert_eq!(
            layout.artist_dir("V.A."),
            PathBuf::from("/Music/Various Artists")
        );
    }

    #[test]
    fn test_various_artists_track_named_various_is_not_repeated() {
        let layout = LibraryLayout::new("/Music");
        let path = layout.canonical_track_path(
            "Various Artists",
            "VA",
            "Hits",
            Some(2020),
            1,
            1,
            3,
            "Song",
            "flac",
        );
        assert_eq!(
            path,
            PathBuf::from("/Music/Various Artists/[2020] Hits/03 - Song.flac")
        );
    }

    fn layout_with_budget(max_path_length: usize) -> LibraryLayout {
        LibraryLayout::with_config(
            "/Music",
            FolderFileTemplateConfig {
                max_path_length,
                ..Default::default()
            },
        )
    }

    fn album_component(layout: &LibraryLayout, album: &str) -> String {
        let ctx = TrackLayoutContext {
            artist: "Artist",
            album_artist: Some("Artist"),
            album,
            title: "Title",
            year: Some(2020),
            track_number: 1,
            disc_number: 1,
            total_discs: 1,
            format: "flac",
            ..Default::default()
        };
        let path = layout.resolve_track_path(&ctx);
        let parent = path.parent().expect("album dir");
        parent
            .file_name()
            .expect("name")
            .to_string_lossy()
            .into_owned()
    }

    /// Presupuesto por componente = (máximo − longitud de la base) / (número
    /// de carpetas más el fichero). Con «/Music» y la plantilla por defecto
    /// (dos carpetas): (255 − 6) / 3 = 83 bytes. Solo se recorta por debajo
    /// de 260 (MAX_PATH).
    #[test]
    fn test_folder_components_are_cut_to_their_share_of_the_path_budget() {
        let album = "x".repeat(120);
        let full = format!("[2020] {album}");

        assert_eq!(
            album_component(&layout_with_budget(255), &album),
            full[..83]
        );
        // 0 significa «sin configurar»: se aplica el mismo 255.
        assert_eq!(album_component(&layout_with_budget(0), &album), full[..83]);
        // Desde 260 no se recortan carpetas.
        assert_eq!(album_component(&layout_with_budget(260), &album), full);
        assert_eq!(album_component(&layout_with_budget(300), &album), full);
        // Presupuesto corto: (60 − 6) / 3 = 18 bytes, sin el espacio final.
        assert_eq!(
            album_component(&layout_with_budget(60), "Album Name That Is Long"),
            "[2020] Album Name"
        );
    }

    #[test]
    fn test_file_stem_is_never_cut_down_to_a_single_byte() {
        // «/Music/A/B/abcdef.flac» mide 22 bytes: con 18 sobran 4 y el nombre
        // queda en 2 bytes; con 17 tendría que quedarse en 1 y no se recorta.
        let resolve = |max_path_length: usize| {
            let layout = LibraryLayout::with_config(
                "/Music",
                FolderFileTemplateConfig {
                    folder_template: "{AlbumArtist}/{Album}".to_string(),
                    file_template: "{Title}".to_string(),
                    max_path_length,
                    ..Default::default()
                },
            );
            let ctx = TrackLayoutContext {
                artist: "A",
                album_artist: Some("A"),
                album: "B",
                title: "abcdef",
                format: "flac",
                track_number: 1,
                disc_number: 1,
                total_discs: 1,
                ..Default::default()
            };
            layout.resolve_track_path(&ctx)
        };
        assert_eq!(resolve(18), PathBuf::from("/Music/A/B/ab.flac"));
        assert_eq!(resolve(17), PathBuf::from("/Music/A/B/abcdef.flac"));
    }

    fn track_ctx(album_artist: &str, total_discs: u32) -> TrackLayoutContext<'_> {
        TrackLayoutContext {
            artist: "Daft Punk",
            album_artist: Some(album_artist),
            album: "Discovery",
            title: "One More Time",
            year: Some(2001),
            track_number: 1,
            disc_number: 2,
            total_discs,
            format: "flac",
            ..Default::default()
        }
    }

    fn layout_with_templates(folder: &str, file: &str) -> LibraryLayout {
        LibraryLayout::with_config(
            "/Music",
            FolderFileTemplateConfig {
                folder_template: folder.to_string(),
                file_template: file.to_string(),
                ..Default::default()
            },
        )
    }

    #[test]
    fn test_multi_disc_subfolder_unless_the_template_places_the_disc() {
        let default = LibraryLayout::new("/Music");
        assert_eq!(
            default.resolve_track_path(&track_ctx("Daft Punk", 2)),
            PathBuf::from("/Music/Daft Punk/[2001] Discovery/Disc 2/01 - One More Time.flac")
        );
        assert_eq!(
            default.resolve_track_path(&track_ctx("Daft Punk", 1)),
            PathBuf::from("/Music/Daft Punk/[2001] Discovery/01 - One More Time.flac")
        );
        let with_disc = layout_with_templates(
            "{AlbumArtist}/{Album}/CD{DiscNumber}",
            "{TrackNumber:pad2} - {Title}",
        );
        assert_eq!(
            with_disc.resolve_track_path(&track_ctx("Daft Punk", 2)),
            PathBuf::from("/Music/Daft Punk/Discovery/CD2/01 - One More Time.flac")
        );
    }

    #[test]
    fn test_various_artists_file_name_gains_the_track_artist_unless_templated() {
        let default = LibraryLayout::new("/Music");
        for album_artist in ["Various Artists", "VA", "various"] {
            let path = default.resolve_track_path(&track_ctx(album_artist, 1));
            assert_eq!(
                path.file_name().expect("file"),
                "01 - Daft Punk - One More Time.flac",
                "{album_artist}"
            );
        }
        // Una plantilla que ya nombra a un artista se respeta.
        let artist_first = layout_with_templates("{AlbumArtist}", "{Artist} - {Title}");
        let path = artist_first.resolve_track_path(&track_ctx("Various Artists", 1));
        assert_eq!(
            path.file_name().expect("file"),
            "Daft Punk - One More Time.flac"
        );
        let album_artist = layout_with_templates("{AlbumArtist}", "{Title} ({AlbumArtist})");
        let path = album_artist.resolve_track_path(&track_ctx("Various Artists", 1));
        assert_eq!(
            path.file_name().expect("file"),
            "One More Time (Various Artists).flac"
        );
    }

    #[test]
    fn test_sidecar_and_disambiguated_paths() {
        let layout = LibraryLayout::new("/Music");
        assert_eq!(
            layout.lyrics_path_for_track(Path::new("/Music/A/01 - X.flac")),
            PathBuf::from("/Music/A/01 - X.lrc")
        );
        assert_eq!(
            layout.with_disambiguator(Path::new("/Music/A/01 - X.flac"), " Qobuz: 24/96 "),
            PathBuf::from("/Music/A/01 - X [Qobuz_ 24_96].flac")
        );
        assert_eq!(
            layout.with_disambiguator(Path::new("/Music/A/notes"), "v2"),
            PathBuf::from("/Music/A/notes [v2]")
        );

        let ctx = track_ctx("Daft Punk", 1);
        let base = layout.resolve_track_path(&ctx);
        assert_eq!(
            layout.resolve_disambiguated_track_path(&ctx, Some("Tidal")),
            base.with_file_name("01 - One More Time [Tidal].flac")
        );
        // En blanco no desambigua: queda la ruta base, libre en disco.
        assert_eq!(
            layout.resolve_disambiguated_track_path(&ctx, Some("  ")),
            base
        );
    }

    #[test]
    fn test_resolve_unique_path_appends_the_first_free_counter() {
        let dir =
            std::env::temp_dir().join(format!("syncify-layout-unique-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let layout = LibraryLayout::new(&dir);

        let song = dir.join("song.flac");
        assert_eq!(layout.resolve_unique_path(&song), song);
        std::fs::write(&song, b"").expect("song");
        std::fs::write(dir.join("song (1).flac"), b"").expect("song (1)");
        assert_eq!(layout.resolve_unique_path(&song), dir.join("song (2).flac"));

        let notes = dir.join("notes");
        std::fs::write(&notes, b"").expect("notes");
        assert_eq!(layout.resolve_unique_path(&notes), dir.join("notes (1)"));

        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn test_space_replacement_applies_only_with_a_non_empty_replacement() {
        let ctx = track_ctx("Daft Punk", 1);
        let resolve = |replacement: Option<&str>| {
            LibraryLayout::with_config(
                "/Music",
                FolderFileTemplateConfig {
                    replace_spaces_with: replacement.map(str::to_string),
                    ..Default::default()
                },
            )
            .resolve_track_path(&ctx)
        };
        assert_eq!(
            resolve(Some("_")),
            PathBuf::from("/Music/Daft_Punk/[2001]_Discovery/01_-_One_More_Time.flac")
        );
        assert_eq!(
            resolve(None),
            PathBuf::from("/Music/Daft Punk/[2001] Discovery/01 - One More Time.flac")
        );
        assert_eq!(resolve(Some("")), resolve(None));
    }

    #[test]
    fn test_repeated_unknown_variable_is_reported_once() {
        let layout = layout_with_templates("{AlbumArtist}", "{Title} {Mood} {Mood}");
        let resolution = layout.resolve_track_path_report(&track_ctx("Daft Punk", 1));
        assert_eq!(resolution.unknown_variables, ["Mood"]);
    }
}

/// Regresión #659: el recorte del nombre de fichero por `max_path_length` cortaba
/// en BYTES y podía caer dentro de un carácter UTF-8 multi-byte.
#[cfg(test)]
mod issue_659_truncation_tests {
    use super::*;

    fn layout_with_max_len(max_path_length: usize) -> LibraryLayout {
        LibraryLayout::with_config(
            "/Music",
            FolderFileTemplateConfig {
                folder_template: "{AlbumArtist}/{Album}".to_string(),
                file_template: "{Title}".to_string(),
                artist_separator: ", ".to_string(),
                replace_spaces_with: None,
                max_path_length,
            },
        )
    }

    fn context(title: &str) -> TrackLayoutContext<'_> {
        TrackLayoutContext {
            artist: "A",
            album_artist: Some("A"),
            album: "B",
            title,
            format: "flac",
            track_number: 1,
            disc_number: 1,
            total_discs: 1,
            ..Default::default()
        }
    }

    #[test]
    fn multibyte_title_truncation_stays_on_a_char_boundary_and_fits() {
        for unit in ["日本語…", "Кино…"] {
            for max_len in 50..=55 {
                let title = unit.repeat(30);
                let resolution =
                    layout_with_max_len(max_len).resolve_track_path_report(&context(&title));
                let rendered = resolution.path.to_string_lossy();
                assert!(
                    rendered.len() <= max_len,
                    "max_len {max_len}: {} bytes en {rendered:?}",
                    rendered.len()
                );
                let file_name = resolution
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .expect("nombre UTF-8");
                let stem = file_name.strip_suffix(".flac").expect("extensión .flac");
                assert!(
                    title.starts_with(stem),
                    "max_len {max_len}: {stem:?} no es prefijo de {title:?}"
                );
            }
        }
    }

    #[test]
    fn ascii_title_truncation_keeps_the_byte_arithmetic() {
        let title = "abcdefghijklmnopqrstuvwxyz".repeat(10);
        let max_len = 80;
        let resolution = layout_with_max_len(max_len).resolve_track_path_report(&context(&title));

        let prefix_len = "/Music/A/B/".len();
        let path_len = prefix_len + title.len() + ".flac".len();
        let overflow = path_len - max_len;
        let expected_stem = &title[..title.len() - overflow];
        assert_eq!(
            resolution.path,
            PathBuf::from("/Music/A/B/").join(format!("{expected_stem}.flac"))
        );
    }
}

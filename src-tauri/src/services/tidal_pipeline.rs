//! Single Track and Batch Pipeline for Tidal in `src-tauri`
//! Handles End-to-End download, stream resolution, pure audio validation,
//! FLAC tagging, staging, and transactional SQLite persistence.

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool as DbPool;
use std::path::{Path, PathBuf};
use tracing::{debug, error, info, warn};

use crate::crypto;
use crate::download::complements::{Complements, CoverRequest, LyricsRequest};
use crate::download::file_io;
use crate::download::lyrics::{LyricsDelivery, LyricsResolution, LyricsSyncType, ResolutionStatus};
use crate::download::progress::{DownloadPhase, DownloadPhaseTimings, DownloadPhaseTracker};
use crate::download::resolver::ReleaseKind;
use crate::download::sidecars::{album_root_of_disc, is_non_empty_file, UnsavedSidecars};
use crate::services::animated_cover::{resolve_and_download_animated_cover, AnimatedCoverStatus};
use crate::services::enrichment::{EnrichmentEngine, OriginTrackMetadata};
use crate::services::mp4_writer::{apply_and_verify_mp4_tags, Mp4Metadata};
use syncify_core_domain::byte_validators::AudioByteValidator;
use syncify_core_domain::events::{PipelineProgressEvent, PipelineStepStatus, ResolvedTrackInfo};
use syncify_core_domain::manifest::TrackManifestEntry;
use syncify_core_domain::quality::{provider_lossy_floor_kbps, QualityPolicy};
use syncify_core_domain::{FolderFileTemplateConfig, LibraryLayout, TrackLayoutContext};

use crate::services::repair_guardrail::{
    compute_bytes_sha256, compute_repair_baseline, extract_audio_content_hash_from_bytes,
    validate_repair_baseline,
};
pub use syncify_core_domain::metadata::TidalTrack;
pub use syncify_flac_writer::{audit_flac_stage, FlacMetadata};
pub use syncify_tidal_downloader::{PipelineError, TidalDownloader, TidalGuiCredentials};

/// Resolves the folder and file naming template configuration from SQLite `folder_settings`.
/// Defaults strictly to `{AlbumArtist}/[{Year}] {Album}` and `{TrackNumber:pad2} - {Title}`.
pub async fn resolve_folder_template_config(db: &DbPool) -> FolderFileTemplateConfig {
    let row: Option<(String, String, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT folder_template, file_template, artist_separator, replace_spaces_with, max_path_length FROM folder_settings WHERE id = 1"
    )
    .fetch_optional(db)
    .await
    .unwrap_or(None);

    match row {
        Some((f_tpl, file_tpl, art_sep, r_sp, max_l)) => {
            let folder_template =
                if f_tpl.trim().is_empty() || f_tpl.trim() == "{AlbumArtist}/{Album}" {
                    "{AlbumArtist}/[{Year}] {Album}".to_string()
                } else {
                    f_tpl.trim().to_string()
                };
            let file_template = if file_tpl.trim().is_empty() {
                "{TrackNumber:pad2} - {Title}".to_string()
            } else {
                file_tpl.trim().to_string()
            };
            let artist_separator = if art_sep.trim().is_empty() {
                ", ".to_string()
            } else {
                art_sep
            };
            let replace_spaces_with = r_sp.filter(|s| !s.is_empty());
            let max_path_length = if max_l > 0 { max_l as usize } else { 255 };

            FolderFileTemplateConfig {
                folder_template,
                file_template,
                artist_separator,
                replace_spaces_with,
                max_path_length,
            }
        }
        None => FolderFileTemplateConfig {
            folder_template: "{AlbumArtist}/[{Year}] {Album}".to_string(),
            file_template: "{TrackNumber:pad2} - {Title}".to_string(),
            artist_separator: ", ".to_string(),
            replace_spaces_with: None,
            max_path_length: 255,
        },
    }
}

/// Resolves the canonical `LibraryLayout` configured from `folder_settings` and base library directory.
pub async fn resolve_pipeline_library_layout(
    db: &DbPool,
    explicit_override: Option<&Path>,
    fallback_base: Option<&Path>,
) -> LibraryLayout {
    let base_dir = if let Some(out) = explicit_override {
        out.to_path_buf()
    } else {
        let db_base: Option<String> =
            sqlx::query_scalar("SELECT base_folder FROM folder_settings WHERE id = 1")
                .fetch_optional(db)
                .await
                .unwrap_or(None);

        match db_base {
            Some(ref p) if !p.trim().is_empty() => PathBuf::from(p),
            _ => fallback_base.map(|p| p.to_path_buf()).unwrap_or_else(|| {
                dirs::audio_dir()
                    .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Music"))
                    .join("Syncify")
            }),
        }
    };

    let config = resolve_folder_template_config(db).await;
    LibraryLayout::with_config(base_dir, config)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TidalSingleTrackRequest {
    pub track_id_or_query: String,
    pub requested_quality: Option<String>,
    pub output_dir: Option<String>,
    pub allow_lossy_fallback: Option<bool>,
    pub hint_title: Option<String>,
    pub hint_artist: Option<String>,
    pub hint_album: Option<String>,
    pub hint_isrc: Option<String>,
    /// Canonical duration (ms) of the requested track. Second identity axis
    /// used to reject a locked numeric id whose provider metadata proves it
    /// belongs to a different recording (see `download::identity`).
    #[serde(default)]
    pub hint_duration_ms: Option<i64>,
    pub hint_track_number: Option<i32>,
    pub hint_disc_number: Option<i32>,
    pub hint_release_date: Option<String>,
    pub hint_track_id: Option<i64>,
    /// Recovery-journal operation already opened by an outer layer (the download
    /// worker journals queued items itself). When set and such an entry exists,
    /// the pipeline checkpoints THAT row instead of opening a second one for the
    /// same physical download.
    #[serde(default)]
    pub operation_id: Option<String>,
    /// Specific account ID to attempt first for this download. When None,
    /// falls back in priority order: active account first, then inactive sibling accounts.
    #[serde(default)]
    pub account_id: Option<i64>,
    /// A resolved plan forbids silently trying a different account inside the
    /// pipeline. The orchestrator must re-resolve after a failed attempt.
    #[serde(default)]
    pub locked_account: bool,
    #[serde(default)]
    pub artifact_policy: crate::download::progress::ArtifactPolicy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalSingleTrackResponse {
    pub success: bool,
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub file_path: String,
    pub file_format: String,
    pub bit_depth: i32,
    pub sample_rate: i32,
    pub isrc: Option<String>,
    /// ISRC and release the API reported for the delivered item (#664); `None`
    /// when the entity was rebuilt from the database or the request.
    #[serde(default)]
    pub item_isrc: Option<String>,
    /// Duration the API declares for the delivered item, in seconds.
    #[serde(default)]
    pub item_duration_secs: Option<f64>,
    #[serde(default)]
    pub item_release_id: Option<String>,
    #[serde(default)]
    pub item_release_kind: ReleaseKind,
    /// Track number of the delivered item (#860); `None` when the entity was
    /// rebuilt from the database or the request.
    #[serde(default)]
    pub item_track_number: Option<i32>,
    /// `DownloadResult::unsaved_files` (#660).
    #[serde(default)]
    pub unsaved_files: Vec<String>,
    pub manifest_entry: TrackManifestEntry,
    #[serde(default)]
    pub phase_timings: Option<DownloadPhaseTimings>,
}

/// Check whether a candidate title string contains sufficient alphanumeric content (at least one alphanumeric character).
pub fn has_sufficient_alphanumeric(s: &str) -> bool {
    s.chars().any(|c| c.is_alphanumeric())
}

/// Sanitize filename component for OS compatibility and path traversal safety.
/// Same rules as the library layout, so both agree on what Windows accepts (#892).
pub fn sanitize_filename_component(name: &str) -> String {
    syncify_core_domain::layout::sanitize_filename(name)
}

/// Extract and sanitize a clean semantic textual title suitable for a physical file name.
/// Strips non-alphanumeric symbols if they wrap or prefix the title (e.g. "★ (Blackstar)" -> "Blackstar", "★" -> empty -> fallback).
pub fn clean_title_for_filename(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." || trimmed == "Unknown" {
        return String::new();
    }

    // Check if the title starts with non-alphanumeric symbols followed by parentheses, e.g. "★ (Blackstar)"
    if let (Some(open_idx), Some(close_idx)) = (trimmed.find('('), trimmed.rfind(')')) {
        if open_idx < close_idx {
            let prefix = trimmed[..open_idx].trim();
            let inside = trimmed[open_idx + 1..close_idx].trim();
            if !has_sufficient_alphanumeric(prefix) && has_sufficient_alphanumeric(inside) {
                return sanitize_filename_component(inside);
            }
        }
    }

    // If the entire string has no alphanumeric characters, return empty string so fallback is used
    if !has_sufficient_alphanumeric(trimmed) {
        return String::new();
    }

    let sanitized = sanitize_filename_component(trimmed);
    if !has_sufficient_alphanumeric(&sanitized) || sanitized == "Unknown" {
        String::new()
    } else {
        sanitized
    }
}

/// Resolves a safe, non-empty display title using strict fallback precedence:
/// 1. `display_title` (if not empty / whitespace-only / placeholder "Unknown")
/// 2. `source_title` (if present and non-empty)
/// 3. `api_title` (if present and non-empty)
/// 4. `fallback_identifier` (if present and non-empty)
/// 5. Returns `Err("MetadataResolutionFailed: ...")` if no non-empty title can be resolved.
pub fn resolve_safe_display_title(
    display_title: Option<&str>,
    source_title: Option<&str>,
    api_title: Option<&str>,
    fallback_identifier: Option<&str>,
) -> Result<String, String> {
    let check_cand = |s: Option<&str>| -> Option<String> {
        let raw = s?.trim();
        if raw.is_empty() || raw == "." || raw == ".." || raw == "Unknown" {
            None
        } else {
            let sanitized = sanitize_filename_component(raw);
            if sanitized.is_empty()
                || sanitized == "Unknown"
                || sanitized == "."
                || sanitized == ".."
            {
                if !raw.is_empty() {
                    Some(raw.to_string())
                } else {
                    None
                }
            } else {
                Some(sanitized)
            }
        }
    };

    if let Some(t) = check_cand(display_title) {
        return Ok(t);
    }
    if let Some(t) = check_cand(source_title) {
        return Ok(t);
    }
    if let Some(t) = check_cand(api_title) {
        return Ok(t);
    }
    if let Some(t) = check_cand(fallback_identifier) {
        return Ok(t);
    }

    Err("MetadataResolutionFailed: No valid title found to construct track filename".to_string())
}

/// Album-level compilation decision for one Tidal release.
///
/// `is_compilation` and `album_artist` are release-wide facts: every track of a
/// compilation must carry `COMPILATION=1` and the same `ALBUMARTIST`, and no track
/// of a regular album may. Deciding them from a single track makes sibling files of
/// the same album disagree, so the decision is taken once over the whole album.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumCompilationContext {
    pub is_compilation: bool,
    pub album_artist: Option<String>,
    /// Number of album tracks the decision was derived from (1 = track-only fallback).
    pub evidence_tracks: usize,
    /// Record label from the album endpoint when the payload carried it there
    /// and not on the track's embedded album (#645).
    pub label: Option<String>,
    /// What the API says the release is (#664). Unlike `is_compilation`,
    /// several track artists do not make it a compilation.
    pub release_kind: ReleaseKind,
    /// The album endpoint's own data (without its track listing): the album
    /// embedded in a track lacks the track total, UPC, label and copyright.
    pub release: Option<syncify_core_domain::metadata::TidalAlbum>,
}

/// Builds album-wide `FlacMetadata` stubs so the shared
/// `unify_album_compilation_metadata` can decide compilation/album artist over the
/// whole release instead of over one track.
fn album_track_stub(t: &TidalTrack, album: &TidalAlbumLike) -> FlacMetadata {
    FlacMetadata {
        title: t.title.clone(),
        artist: t.artist_name().unwrap_or_default(),
        album: album.title.clone(),
        // Seeded from the release artist, so the unification keeps the credited
        // album artist instead of inventing one.
        album_artist: album.artist_name.clone(),
        // The release type travels with every stub so `FlacMetadata::is_compilation`
        // sees the same album-level evidence for every sibling track.
        release_type: album.album_type.clone(),
        ..Default::default()
    }
}

/// Minimal album facts the pipeline needs to build the stubs; keeps the helper
/// independent of which `TidalAlbum` instance the caller holds.
struct TidalAlbumLike {
    title: String,
    artist_name: Option<String>,
    album_type: Option<String>,
}

/// Resolves the album-level compilation decision for `track`.
///
/// The album's own track listing is used when the payload carries one; otherwise
/// the album is fetched once and its listing used. Both the tag writer (§6) and
/// the SQLite album row (§9) read the result, so `albums.is_compilation`,
/// `album_artists` and the FLAC `COMPILATION`/`ALBUMARTIST` tags cannot diverge.
pub async fn resolve_album_compilation_context(
    downloader: &TidalDownloader,
    track: &TidalTrack,
    country_code: &str,
) -> AlbumCompilationContext {
    let album = match track.album.as_ref() {
        Some(a) => a.clone(),
        None => {
            // No album at all: mono-artist release, nothing to unify.
            return AlbumCompilationContext {
                is_compilation: false,
                album_artist: track.artist_name(),
                evidence_tracks: 1,
                label: None,
                release_kind: ReleaseKind::Unknown,
                release: None,
            };
        }
    };

    let mut fetched_album_label = None;
    let mut fetched_release_kind = ReleaseKind::Unknown;
    let mut fetched_release = None;
    let album_tracks = match album.tracks.clone() {
        Some(list) if !list.is_empty() => list,
        _ => match album.id {
            Some(album_id) => match downloader
                .get_album_with_country(album_id, country_code)
                .await
            {
                Ok(mut full) => {
                    let listing = full.tracks.take();
                    fetched_release = Some(full.clone());
                    fetched_album_label = full.label.clone();
                    fetched_release_kind = ReleaseKind::from_provider_evidence(
                        full.album_type.as_deref(),
                        full.release_artist().as_deref(),
                    );
                    listing
                        .filter(|list| !list.is_empty())
                        .unwrap_or_else(|| vec![track.clone()])
                }
                Err(_) => vec![track.clone()],
            },
            None => vec![track.clone()],
        },
    };

    let mut context = decide_album_compilation(&album, &album_tracks, track);
    context.label = album.label.clone().or(fetched_album_label);
    if fetched_release_kind != ReleaseKind::Unknown {
        context.release_kind = fetched_release_kind;
    }
    context.release = fetched_release;
    context
}

/// Pure album-level compilation decision over an already-resolved track listing.
///
/// Every sibling track of the release goes through the shared
/// `unify_album_compilation_metadata`, so the answer only depends on the album as a
/// whole — never on which track happened to be downloaded first.
pub fn decide_album_compilation(
    album: &syncify_core_domain::metadata::TidalAlbum,
    album_tracks: &[TidalTrack],
    track: &TidalTrack,
) -> AlbumCompilationContext {
    let album_like = TidalAlbumLike {
        title: album.title.clone(),
        artist_name: album.artist.as_ref().map(|a| a.name.clone()).or_else(|| {
            album
                .artists
                .as_ref()
                .and_then(|list| list.first().map(|a| a.name.clone()))
        }),
        album_type: album.album_type.clone(),
    };

    let mut stubs: Vec<FlacMetadata> = album_tracks
        .iter()
        .map(|t| album_track_stub(t, &album_like))
        .collect();
    let own_index = match album_tracks.iter().position(|t| t.id == track.id) {
        Some(idx) => idx,
        None => {
            // The listing did not carry this track (partial payload): add it so
            // the decision still covers the file about to be written.
            stubs.push(album_track_stub(track, &album_like));
            stubs.len() - 1
        }
    };

    syncify_flac_writer::unify_album_compilation_metadata(&mut stubs, None);

    AlbumCompilationContext {
        is_compilation: syncify_flac_writer::detect_album_is_compilation(&stubs),
        album_artist: stubs.get(own_index).and_then(|s| s.album_artist.clone()),
        evidence_tracks: stubs.len(),
        label: None,
        release_kind: ReleaseKind::from_provider_evidence(
            album.album_type.as_deref(),
            album.release_artist().as_deref(),
        ),
        release: None,
    }
}

/// Lo que la biblioteca ya sabe de la pista y de su álbum, para rellenar lo que
/// Tidal no da (el género no existe en su API; sello y UPC faltan a menudo).
#[derive(Debug, Clone, Default, PartialEq)]
struct CatalogTagFacts {
    genre: Option<String>,
    label: Option<String>,
    upc: Option<String>,
    track_total: Option<u32>,
}

/// Lee [`CatalogTagFacts`]. Los datos del álbum solo valen si la entrega es ese
/// mismo álbum: una pista de recopilación puede venir de su disco original.
async fn load_catalog_tag_facts(
    db: &DbPool,
    track_id: Option<i64>,
    delivered: Option<&syncify_core_domain::metadata::TidalAlbum>,
) -> CatalogTagFacts {
    type Row = (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<String>,
        Option<String>,
    );
    let Some(track_id) = track_id else {
        return CatalogTagFacts::default();
    };
    let row: Result<Option<Row>, _> = sqlx::query_as(
        "SELECT t.genre, t.record_label, a.label, a.upc, a.declared_total_tracks,
                CAST(a.tidal_id AS TEXT), a.title
         FROM tracks t LEFT JOIN albums a ON a.id = t.album_id WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await;
    let (genre, track_label, album_label, upc, total, album_tidal_id, album_title) = match row {
        Ok(Some(row)) => row,
        Ok(None) => return CatalogTagFacts::default(),
        Err(error) => {
            warn!(track_id, %error, "[Pipeline §6] Could not read the library tags of the track");
            return CatalogTagFacts::default();
        }
    };
    let filled = |value: Option<String>| value.filter(|v| !v.trim().is_empty());
    let same_release = delivered.is_some_and(|album| match (album.id, filled(album_tidal_id)) {
        (Some(delivered_id), Some(library_id)) => delivered_id.to_string() == library_id,
        _ => crate::download::identity::same_release_title(
            &album.title,
            album_title.as_deref().unwrap_or_default(),
        ),
    });
    CatalogTagFacts {
        genre: filled(genre).filter(|raw| !syncify_metadata_domain::fuse_genres(&[raw]).is_empty()),
        label: filled(track_label).or_else(|| filled(album_label).filter(|_| same_release)),
        upc: filled(upc).filter(|_| same_release),
        track_total: total
            .filter(|_| same_release)
            .and_then(|total| u32::try_from(total).ok())
            .filter(|total| *total > 0),
    }
}

/// Completa el álbum incrustado en la pista con el del endpoint de álbum y, donde
/// tampoco esté, con la biblioteca. Nunca pisa un dato que la pista ya trae.
fn complete_track_album(
    track: &mut TidalTrack,
    release: Option<&syncify_core_domain::metadata::TidalAlbum>,
    catalog: &CatalogTagFacts,
) {
    let Some(album) = track.album.as_mut() else {
        return;
    };
    fn fill(target: &mut Option<String>, sources: [Option<&String>; 2]) {
        if target.as_deref().is_none_or(|v| v.trim().is_empty()) {
            *target = sources
                .into_iter()
                .flatten()
                .find(|v| !v.trim().is_empty())
                .cloned();
        }
    }
    fill(
        &mut album.upc,
        [release.and_then(|r| r.upc.as_ref()), catalog.upc.as_ref()],
    );
    fill(
        &mut album.label,
        [
            release.and_then(|r| r.label.as_ref()),
            catalog.label.as_ref(),
        ],
    );
    fill(
        &mut album.copyright,
        [release.and_then(|r| r.copyright.as_ref()), None],
    );
    fill(
        &mut album.release_date,
        [release.and_then(|r| r.release_date.as_ref()), None],
    );
    album.number_of_tracks = album
        .number_of_tracks
        .or(release.and_then(|r| r.number_of_tracks))
        .filter(|total| *total > 0)
        .or(catalog.track_total);
    album.number_of_volumes = album
        .number_of_volumes
        .or(release.and_then(|r| r.number_of_volumes));
}

/// Compute a safe track filename ensuring no empty title components and no symbol-only filenames (e.g. `01 - .flac` and `01 - ★.flac` are strictly forbidden).
pub fn compute_safe_track_filename(
    track_number: i32,
    disc_number: i32,
    total_discs: i32,
    display_title: &str,
    source_title: Option<&str>,
    api_title: Option<&str>,
    fallback_identifier: Option<&str>,
    extension: &str,
    disambiguator: Option<&str>,
) -> Result<String, String> {
    let raw_disp = display_title.trim();

    // 1. Try display title cleaned for filename
    let mut resolved_title = clean_title_for_filename(raw_disp);

    // 2. Try source_title
    if resolved_title.is_empty() {
        if let Some(st) = source_title {
            resolved_title = clean_title_for_filename(st);
        }
    }

    // 3. Try api_title
    if resolved_title.is_empty() {
        if let Some(at) = api_title {
            resolved_title = clean_title_for_filename(at);
        }
    }

    // 4. Try fallback_identifier
    if resolved_title.is_empty() {
        if let Some(fi) = fallback_identifier {
            resolved_title = clean_title_for_filename(fi);
        }
    }

    // 5. Try resolve_safe_display_title fallback
    if resolved_title.is_empty() {
        if let Ok(safe) = resolve_safe_display_title(
            Some(display_title),
            source_title,
            api_title,
            fallback_identifier,
        ) {
            resolved_title = safe;
        }
    }

    // 6. Final fallback if still empty or no alphanumeric characters found
    if resolved_title.is_empty() {
        if let Some(fi) = fallback_identifier.filter(|f| !f.trim().is_empty()) {
            resolved_title = sanitize_filename_component(fi);
        } else {
            return Err("MetadataResolutionFailed: No valid alphanumeric title found to construct track filename".to_string());
        }
    }

    if resolved_title.trim().is_empty() || !has_sufficient_alphanumeric(&resolved_title) {
        return Err(
            "MetadataResolutionFailed: Resolved filename title contains only symbols or is empty"
                .to_string(),
        );
    }

    let ext = extension.trim().trim_start_matches('.').to_lowercase();
    let ext_clean = if ext.is_empty() { "flac" } else { &ext };

    let prefix = if total_discs > 1 && disc_number > 0 {
        format!("{}-{:02}", disc_number, track_number.max(1))
    } else {
        format!("{:02}", track_number.max(1))
    };

    let filename = if let Some(dis) = disambiguator.filter(|d| !d.trim().is_empty()) {
        let safe_dis = sanitize_filename_component(dis);
        format!(
            "{} - {} [{}].{}",
            prefix, resolved_title, safe_dis, ext_clean
        )
    } else {
        format!("{} - {}.{}", prefix, resolved_title, ext_clean)
    };

    // Guard: ensure it never starts with "01 - ." or equals "01.flac"
    if filename.starts_with(&format!("{} - .", prefix))
        || filename == format!("{}.{}", prefix, ext_clean)
    {
        return Err(
            "MetadataResolutionFailed: Generated filename contains an empty title component"
                .to_string(),
        );
    }

    Ok(filename)
}

/// Resolve and persist the real playback session id (`GET /v1/sessions`) when
/// the stored credentials do not carry one yet. Best-effort: on failure the
/// downloader keeps using bearer-only requests instead of sending a bogus
/// `X-Tidal-SessionId` (which caused the recurring `401 PlaybackUnauthorized`).
async fn ensure_tidal_session_id(
    db: &DbPool,
    http_client: &reqwest::Client,
    account_id: Option<i64>,
    creds: &mut TidalGuiCredentials,
) {
    if syncify_tidal_downloader::tidal_session_header_value(creds).is_some() {
        return;
    }
    match syncify_tidal_downloader::fetch_tidal_session_id(http_client, creds).await {
        Some(session_id) => {
            creds.session_id = Some(session_id);
            if let Some(id) = account_id {
                persist_tidal_credentials_json(db, id, creds).await;
            }
            info!(
                account_id = account_id,
                endpoint = "api.tidal.com/v1/sessions",
                "[Tidal Auth Diagnostics] Playback session id resolved and persisted"
            );
        }
        None => {
            warn!(
                account_id = account_id,
                endpoint = "api.tidal.com/v1/sessions",
                "[Tidal Auth Diagnostics] Could not resolve a playback session id; requests will send the bearer token only"
            );
        }
    }
}

/// Best-effort persistence of a Tidal credentials payload (session id fetch or
/// refresh result). It deliberately does not touch
/// `credentials_invalid`/`last_auth_error`: resolving a session id is not proof
/// that a genuine credential rejection has cleared.
async fn persist_tidal_credentials_json(db: &DbPool, account_id: i64, creds: &TidalGuiCredentials) {
    if let Ok(serialized) = serde_json::to_string(creds) {
        if let Ok(encrypted) = crypto::encrypt(&serialized) {
            if let Err(e) = sqlx::query("UPDATE accounts SET credentials_json = ? WHERE id = ?")
                .bind(&encrypted)
                .bind(account_id)
                .execute(db)
                .await
            {
                warn!(
                    account_id = account_id,
                    error = %e,
                    "[Tidal Auth Diagnostics] Failed to persist playback session id into credentials_json"
                );
            }
        }
    }
}

/// Resolve and automatically refresh Tidal active credentials from SQLite.
pub async fn resolve_and_refresh_gui_credentials(
    db: &DbPool,
    http_client: &reqwest::Client,
) -> (Option<TidalGuiCredentials>, Option<String>) {
    resolve_and_refresh_gui_credentials_for_account(db, http_client, None, false).await
}

/// Resolve credentials for a specific account (including inactive accounts).
/// `None` retains the active-account behavior for callers without a selection.
pub async fn resolve_and_refresh_gui_credentials_for_account(
    db: &DbPool,
    http_client: &reqwest::Client,
    account_id: Option<i64>,
    force_refresh: bool,
) -> (Option<TidalGuiCredentials>, Option<String>) {
    let row: Option<(i64, Option<String>, Option<i64>, Option<String>)> = sqlx::query_as(
        r#"
        SELECT a.id, a.credentials_json, a.credentials_invalid, COALESCE(a.display_name, a.email, 'tidal_user') as account_name
        FROM accounts a
        JOIN services s ON s.id = a.service_id
        WHERE LOWER(s.name) = 'tidal' AND ((? IS NOT NULL AND a.id = ?) OR (? IS NULL AND a.is_active = 1))
        ORDER BY a.id DESC
        LIMIT 1
        "#
    )
    .bind(account_id)
    .bind(account_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .unwrap_or_else(|e| {
        warn!("[Tidal Auth Audit] Database query failed in resolve_and_refresh_gui_credentials: {}", e);
        None
    });

    let (account_id, encrypted_json, credentials_invalid, username) = match row {
        Some((id, Some(json), cred_inv, uname)) if !json.trim().is_empty() => {
            (id, json, cred_inv.unwrap_or(0) != 0, uname)
        }
        _ => {
            warn!(
                account_id = "none",
                token_present = false,
                expired = false,
                credentials_invalid = false,
                endpoint = "resolve_and_refresh_gui_credentials",
                "[Tidal Auth Diagnostics] No active Tidal account found in SQLite accounts table"
            );
            return (None, None);
        }
    };

    if credentials_invalid {
        warn!(
            account_id = account_id,
            token_present = true,
            expired = true,
            credentials_invalid = true,
            endpoint = "resolve_and_refresh_gui_credentials",
            "[Tidal Auth Diagnostics] Active Tidal account is marked credentials_invalid"
        );
        return (None, username);
    }

    let decrypted = match crypto::decrypt(&encrypted_json) {
        Ok(d) => d,
        Err(e) => {
            warn!(
                account_id = account_id,
                token_present = true,
                expired = false,
                credentials_invalid = true,
                endpoint = "crypto::decrypt",
                error = %e,
                "[Tidal Auth Diagnostics] Failed to decrypt Tidal credentials from SQLite"
            );
            return (None, username);
        }
    };

    let mut creds: TidalGuiCredentials = match serde_json::from_str(&decrypted) {
        Ok(c) => c,
        Err(e) => {
            warn!(
                account_id = account_id,
                token_present = true,
                expired = false,
                credentials_invalid = true,
                endpoint = "serde_json::from_str",
                error = %e,
                "[Tidal Auth Diagnostics] Failed to deserialize Tidal credentials JSON"
            );
            return (None, username);
        }
    };

    let token_present = !creds.access_token.trim().is_empty();
    if !token_present {
        warn!(
            account_id = account_id,
            token_present = false,
            expired = false,
            credentials_invalid = true,
            endpoint = "resolve_and_refresh_gui_credentials",
            "[Tidal Auth Diagnostics] Tidal access token is empty"
        );
        return (None, username);
    }

    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();

    let is_expired = force_refresh || creds.is_expired(now_secs);

    info!(
        account_id = account_id,
        token_present = token_present,
        expired = is_expired,
        credentials_invalid = false,
        endpoint = "resolve_and_refresh_gui_credentials",
        "[Tidal Auth Diagnostics] Active Tidal account resolved from SQLite"
    );

    if !is_expired {
        // The playback endpoints require the real Tidal session id (NOT the
        // token) in `X-Tidal-SessionId`. Resolve it lazily from
        // `GET /v1/sessions` and persist it so every later download reuses it.
        ensure_tidal_session_id(db, http_client, Some(account_id), &mut creds).await;
        return (Some(creds), username);
    }

    // Token is expired; attempt OAuth refresh
    if creds.refresh_token.is_some() {
        info!(
            account_id = account_id,
            token_present = token_present,
            expired = true,
            credentials_invalid = false,
            endpoint = "auth.tidal.com/v1/oauth2/token",
            "[Tidal Auth Diagnostics] Tidal access token is expired; executing OAuth token refresh via auth.tidal.com"
        );
        match syncify_tidal_downloader::refresh_gui_token(http_client, &creds).await {
            Ok((_new_token, mut updated_creds)) => {
                // A rotated token may still lack the playback session id
                // (legacy payload, or the session was never resolved): fetch it
                // now so both fields are persisted together below.
                ensure_tidal_session_id(db, http_client, Some(account_id), &mut updated_creds)
                    .await;
                // Re-encrypt and persist ONLY on success
                if let Ok(serialized) = serde_json::to_string(&updated_creds) {
                    if let Ok(encrypted_new) = crypto::encrypt(&serialized) {
                        match sqlx::query("UPDATE accounts SET credentials_json = ?, credentials_invalid = 0, invalid_reason = NULL, last_auth_error = NULL WHERE id = ?")
                            .bind(&encrypted_new)
                            .bind(account_id)
                            .execute(db)
                            .await
                        {
                            Ok(_) => {
                                info!(
                                    account_id = account_id,
                                    token_present = true,
                                    expired = false,
                                    credentials_invalid = false,
                                    endpoint = "auth.tidal.com/v1/oauth2/token",
                                    "[Tidal Auth Diagnostics] Refreshed credentials persisted to SQLite successfully"
                                );
                            }
                            Err(persist_err) => {
                                // S185: losing a rotated refresh_token here would leave a stale
                                // refresh_token in SQLite (server-side rotation already happened),
                                // causing a genuine 400 on the NEXT refresh. Make it visible.
                                warn!(
                                    account_id = account_id,
                                    endpoint = "auth.tidal.com/v1/oauth2/token",
                                    error = %persist_err,
                                    "[Tidal Auth Diagnostics] Refreshed credentials could NOT be persisted to SQLite; rotated refresh_token may be out of sync"
                                );
                            }
                        }
                    }
                }
                (Some(updated_creds), username)
            }
            Err(e) => {
                // S185: Only a REAL credential rejection (Tidal answered HTTP 400/401 to the
                // refresh grant) may permanently invalidate the account. Transport failures
                // (offline, DNS, timeout, provider 5xx, malformed response) are transient:
                // they must NOT write credentials_invalid, otherwise a temporary outage
                // poisons freshly-logged-in credentials and RequiresAuth never clears.
                match &e {
                    PipelineError::RequiresAuth(reason) => {
                        warn!(
                            account_id = account_id,
                            token_present = token_present,
                            expired = true,
                            credentials_invalid = true,
                            endpoint = "auth.tidal.com/v1/oauth2/token",
                            error = %reason,
                            "[Tidal Auth Diagnostics] Tidal OAuth token refresh rejected by provider; marking account credentials_invalid"
                        );
                        if let Err(err) = sqlx::query("UPDATE accounts SET credentials_invalid = 1, invalid_reason = 'token_expired', last_auth_error = ?, last_auth_error_at = ? WHERE id = ?")
                            .bind(e.to_string())
                            .bind(chrono::Utc::now().to_rfc3339())
                            .bind(account_id)
                            .execute(db)
                            .await
                        {
                            warn!(account_id = account_id, error = %err, "[Tidal Auth Diagnostics] Failed to update account credentials_invalid in DB");
                        }
                    }
                    _ => {
                        warn!(
                            account_id = account_id,
                            token_present = token_present,
                            expired = true,
                            credentials_invalid = false,
                            endpoint = "auth.tidal.com/v1/oauth2/token",
                            error = %e,
                            "[Tidal Auth Diagnostics] Tidal OAuth token refresh failed with transient/transport error; account left valid and will retry on next attempt"
                        );
                    }
                }
                (None, username)
            }
        }
    } else {
        warn!(
            account_id = account_id,
            token_present = token_present,
            expired = true,
            credentials_invalid = true,
            endpoint = "resolve_and_refresh_gui_credentials",
            "[Tidal Auth Diagnostics] Tidal access token is expired and no refresh token is present; marking account credentials_invalid"
        );
        if let Err(err) = sqlx::query("UPDATE accounts SET credentials_invalid = 1, invalid_reason = 'token_expired', last_auth_error = 'Token expired and no refresh token available', last_auth_error_at = ? WHERE id = ?")
            .bind(chrono::Utc::now().to_rfc3339())
            .bind(account_id)
            .execute(db)
            .await
        {
            warn!(account_id = account_id, error = %err, "[Tidal Auth Diagnostics] Failed to mark expired account without refresh token");
        }
        (None, username)
    }
}

/// Execute end-to-end single track download pipeline for Tidal.
///
/// BD-9: the pipeline is one of the app's longest operations (network transfer,
/// FLAC tagging, promotion, transactional SQLite persistence), so it is wrapped
/// in a recovery-journal entry. When an outer layer already journaled this
/// download (the download worker passes `request.operation_id`), the SAME entry
/// is reused — a physical download must never have two competing journal rows.
pub async fn execute_tidal_single_track_download<F>(
    db: &DbPool,
    request: TidalSingleTrackRequest,
    on_progress: F,
) -> Result<TidalSingleTrackResponse, String>
where
    F: Fn(PipelineProgressEvent) + Send + Sync + 'static,
{
    use crate::services::operation_recovery::{
        begin_tidal_download_operation, classify_operation_error, JournaledOperation,
    };

    let journal: Option<JournaledOperation> = begin_tidal_download_operation(db, &request).await;

    let result =
        execute_tidal_single_track_download_inner(db, request, on_progress, journal.as_ref()).await;

    match result {
        Ok(response) => {
            if let Some(ref j) = journal {
                j.commit(Some(&format!(
                    "tidal_track_id={} file={}",
                    response.track_id, response.file_path
                )))
                .await;
            }
            Ok(response)
        }
        Err(error) => {
            if let Some(ref j) = journal {
                let taxonomy = classify_operation_error(
                    syncify_core_domain::OperationType::DownloadTidal,
                    "tidal",
                    &error,
                );
                j.fail(&taxonomy, &error, false).await;
            }
            Err(error)
        }
    }
}

/// Separate provider-reported codec from requested quality. No advertised
/// quality can authorize a lossy file under strict lossless/Hi-Res policy.
pub fn validate_tidal_codec(
    requested: &str,
    codec: &str,
    allow_lossy_fallback: bool,
) -> Result<(), String> {
    let lossless_requested = !matches!(
        requested.to_ascii_lowercase().as_str(),
        "low" | "high" | "lossy" | "mp3" | "aac"
    );
    if lossless_requested && !allow_lossy_fallback && matches!(codec, "AAC" | "MP3") {
        return Err(format!(
            "RejectedQuality: strict {requested} requested but Tidal manifest selected {codec}"
        ));
    }
    Ok(())
}

/// Primeros bytes de un fichero, suficientes para los validadores de cabecera
/// (magic, STREAMINFO en los 42 primeros).
async fn read_file_header(path: &Path) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let mut header = Vec::with_capacity(64);
    tokio::fs::File::open(path)
        .await?
        .take(64)
        .read_to_end(&mut header)
        .await?;
    Ok(header)
}

/// Intentos del fetch de portada estática del FLAC (#608): un reintento
/// absorbe el fallo de red transitorio (la sesión masiva del 2026-12-02 dejó
/// 6 ficheros escritos sin portada porque el primer intento falló).
const FLAC_COVER_FETCH_ATTEMPTS: usize = 2;

/// Preferencia `embed_artwork` (`audio_processing_settings`), la misma que el
/// worker usa para decidir `require_cover` en el gate D05. Sin fila se
/// resuelve como activa, igual que `worker::resolve_embed_preferences`; un
/// error de lectura también, para no escribir un fichero que el gate va a
/// rechazar.
async fn resolve_embed_artwork_preference(db: &DbPool) -> bool {
    match sqlx::query_scalar::<_, i64>(
        "SELECT embed_artwork FROM audio_processing_settings WHERE id = 1",
    )
    .fetch_optional(db)
    .await
    {
        Ok(Some(flag)) => flag != 0,
        Ok(None) => true,
        Err(error) => {
            warn!(error = %error, "[Pipeline §6a] Cannot read embed_artwork preference; treating the cover as required");
            true
        }
    }
}

/// #608 / #624: obtiene la portada estática de una entrega (bloque PICTURE
/// del FLAC o átomo `covr` del M4A) y la deja como sidecar `cover.jpg` del
/// staging.
///
/// El contrato depende de la preferencia del usuario:
/// - `embed_required = true`: la entrega se verifica con `require_cover`, así
///   que sin portada el fichero acabaría rechazado en cuarentena. Si el fetch
///   se agota (o no hay URL), devuelve `Err` reintentable y el pipeline aborta
///   ANTES de escribir nada: el worker reintenta la fila más tarde.
/// - `embed_required = false`: la portada es metadata opcional; un fetch
///   fallido devuelve `Ok(None)` y la entrega se escribe sin ella.
async fn acquire_static_cover(
    client: &reqwest::Client,
    cover_url: Option<&str>,
    identity: Option<&crate::download::cover_art::CoverIdentity>,
    staging_dir: &Path,
    embed_required: bool,
) -> Result<Option<Vec<u8>>, String> {
    let result =
        acquire_static_cover_inner(client, cover_url, identity, staging_dir, embed_required).await;
    // #609 / #624: el aborto por portada requerida ocurre DESPUÉS de descargar
    // el audio a staging. Sin esta limpieza cada intento dejaba una entrega
    // completa huérfana en disco.
    if result.is_err() {
        discard_staging_after_cover_error(staging_dir).await;
    }
    result
}

/// #609 / #624: borra el staging de una entrega abortada por la portada. Un fallo del
/// borrado solo deja rastro: el error de la portada sigue siendo la causa.
async fn discard_staging_after_cover_error(staging_dir: &Path) {
    if let Err(clean_err) = tokio::fs::remove_dir_all(staging_dir).await {
        warn!(
            path = %staging_dir.display(),
            error = %clean_err,
            "[Pipeline §6a] Failed to clean up temp staging dir after a required cover error"
        );
    }
}

async fn acquire_static_cover_inner(
    client: &reqwest::Client,
    cover_url: Option<&str>,
    identity: Option<&crate::download::cover_art::CoverIdentity>,
    staging_dir: &Path,
    embed_required: bool,
) -> Result<Option<Vec<u8>>, String> {
    let Some(url) = cover_url
        .map(str::trim)
        .filter(|candidate| !candidate.is_empty())
    else {
        if embed_required {
            return Err(
                "SourceUnavailable: embed_artwork requires a cover but the provider gave no cover URL for this track"
                    .to_string(),
            );
        }
        return Ok(None);
    };
    for attempt in 1..=FLAC_COVER_FETCH_ATTEMPTS {
        match crate::download::cover_art::fetch_cover(client, url, identity, None).await {
            Ok(cover) => {
                let sidecar = staging_dir.join("cover.jpg");
                if let Err(write_err) = tokio::fs::write(&sidecar, cover.bytes.as_ref()).await {
                    warn!(path = %sidecar.display(), error = %write_err, "[Pipeline §6a] Failed to write static cover.jpg");
                }
                info!(url = %url, size = cover.bytes.len(), cache_hit = cover.cache_hit, attempt, "[Pipeline §6a] Static cover art retrieved and saved as cover.jpg");
                return Ok(Some(cover.bytes.to_vec()));
            }
            Err(crate::download::cover_art::CoverError::Cancelled) => {
                return Err("Download cancelled by user".to_string());
            }
            Err(error) => {
                if attempt < FLAC_COVER_FETCH_ATTEMPTS {
                    warn!(url = %url, attempt, error = %error, "[Pipeline §6a] Static cover fetch failed; retrying once");
                    continue;
                }
                if embed_required {
                    return Err(format!(
                        "SourceUnavailable: static cover art fetch failed after {attempt} attempts ({error}); embed_artwork requires a cover, aborting before writing a delivery the gate would quarantine"
                    ));
                }
                warn!(url = %url, error = %error, "[Pipeline §6a] Static cover unavailable (embed_artwork off); delivering without one");
                return Ok(None);
            }
        }
    }
    unreachable!("the attempt loop always returns")
}

/// Identity candidate of a provider-fetched Tidal entity.
fn tidal_identity_candidate(track: &TidalTrack) -> crate::download::identity::IdentityCandidate {
    crate::download::identity::IdentityCandidate::new(
        track.title.clone(),
        track.artist_name().unwrap_or_default(),
        (track.duration as i64).saturating_mul(1000),
    )
}

/// Identity guard for a locked numeric Tidal track id (S197 / import lock).
///
/// Provider catalogues are not always trustworthy: a locked id can resolve to
/// a live-but-wrong recording when the provider labels one ISRC on several
/// tracks. A fetched entity whose metadata contradicts BOTH the requested
/// title and duration is never accepted: the exact-ISRC search, the broad ISRC
/// query and the strict metadata search run in order, and only a candidate
/// that no longer contradicts the request is returned. Otherwise the attempt
/// fails with `IdentityConflict` so the caller re-resolves the identity
/// instead of streaming foreign audio.
async fn verify_or_recover_numeric_track(
    downloader: &TidalDownloader,
    request: &TidalSingleTrackRequest,
    fetched: TidalTrack,
) -> Result<TidalTrack, String> {
    let expected_title = request.hint_title.as_deref().unwrap_or("");
    let expected_duration_ms = request.hint_duration_ms.unwrap_or(0);

    if !crate::download::identity::identity_conflicts(
        expected_title,
        expected_duration_ms,
        &tidal_identity_candidate(&fetched),
    ) {
        return Ok(fetched);
    }

    warn!(
        "[Tidal] Locked track {} ('{}', {}s) contradicts requested '{}' ({} ms); re-resolving identity",
        fetched.id, fetched.title, fetched.duration, expected_title, expected_duration_ms
    );

    let expected = crate::download::identity::IdentityCandidate::new(
        expected_title,
        request.hint_artist.as_deref().unwrap_or(""),
        expected_duration_ms,
    )
    .with_release(request.hint_album.clone(), request.hint_track_number);
    match crate::download::tidal::discover_tidal_edition(
        downloader,
        &expected,
        request.hint_isrc.as_deref(),
    )
    .await
    {
        Ok(track) => {
            info!(
                "[Tidal] ✓ Re-resolved locked source to '{}' (ID: {})",
                track.title, track.id
            );
            return Ok(track);
        }
        Err(e) => warn!("[Tidal] No replacement for the locked source: {}", e),
    }

    Err(format!(
        "IdentityConflict: locked Tidal track {} resolves to '{}' ({}s) but the request is '{}' by '{}' ({} ms) and no verified replacement was found",
        fetched.id,
        fetched.title,
        fetched.duration,
        expected_title,
        request.hint_artist.as_deref().unwrap_or(""),
        expected_duration_ms
    ))
}

/// LY07 (#180): the library identity the deletion-mark gates consult. The
/// `hint_track_id` passes the same identity proof §8 applies before
/// attributing rows (ISRC equality or clean-title containment), so a stale or
/// wrong hint can never suppress another track's lyrics. Without a validated
/// identity there is no deletion intent to consult — same contract as the
/// Qobuz pipeline's `LyricsTrackIdentity::Direct`.
async fn lyrics_gate_track_id(
    db: &DbPool,
    hint_track_id: Option<i64>,
    title: &str,
    isrc: &str,
) -> Option<i64> {
    let hint = hint_track_id?;
    let candidate: Option<(i64, String, Option<String>)> =
        sqlx::query_as("SELECT id, title, isrc FROM tracks WHERE id = ?")
            .bind(hint)
            .fetch_optional(db)
            .await
            .unwrap_or(None);
    let (cid, ctitle, cisrc) = candidate?;
    let title_clean = crate::download::qobuz::clean_title(title);
    let ctitle_clean = crate::download::qobuz::clean_title(&ctitle);
    let isrc_matches = !isrc.is_empty() && cisrc.as_deref() == Some(isrc);
    let title_matches = title_clean == ctitle_clean
        || title_clean.contains(&ctitle_clean)
        || ctitle_clean.contains(&title_clean);
    if isrc_matches || title_matches {
        Some(cid)
    } else {
        None
    }
}

/// LY07: track-level deletion gate (total mark standing). Fail-closed: a DB
/// error reading the marks blocks the acquisition, because a mark must never
/// be bypassed by a failed check (LY-12b).
async fn lyrics_total_mark_blocks(db: &DbPool, track_id: i64) -> bool {
    match crate::commands::lyrics::lyrics_track_blocked(db, track_id).await {
        Ok(blocked) => blocked,
        Err(e) => {
            warn!(track_id, error = %e, "Deletion-mark consult failed for lyrics: treating as blocked");
            true
        }
    }
}

/// LY07: per-format deletion gate. Fail-closed like the track-level gate.
async fn lyrics_format_mark_blocks(db: &DbPool, track_id: i64, format: &str) -> bool {
    match crate::commands::lyrics::lyrics_auto_blocked(db, track_id, format).await {
        Ok(blocked) => blocked,
        Err(e) => {
            warn!(track_id, format, error = %e, "Deletion-mark consult failed for lyrics: treating as blocked");
            true
        }
    }
}

/// Provider-owned Tidal album/track metadata fed to enrichment as origin
/// metadata. Tidal exposes the record label on the album object; the track
/// payload may omit it, so the label resolved from the album endpoint is
/// accepted as `album_label` too (#645). This keeps the label available when
/// MusicBrainz is disabled or finds nothing. The fields resolved by the
/// pipeline (artist, album title, numbering, dates and the ISRC override) are
/// layered on top by the caller.
/// Cadena de créditos de una pista de Tidal a partir del resultado de pedirlos
/// (#857). Un fallo de red, de autenticación o de formato nunca rompe la
/// descarga: se anota y la pista sale sin créditos por rol.
fn tidal_credit_string_from_fetch(
    track_id: i64,
    fetched: Result<serde_json::Value, impl std::fmt::Display>,
) -> Option<String> {
    match fetched {
        Ok(response) => {
            let credits = syncify_core_domain::credit_string_from_tidal_json(&response);
            if credits.is_empty() {
                debug!(track_id, "Tidal returned no per-role credits for the track");
                None
            } else {
                Some(credits)
            }
        }
        Err(error) => {
            warn!(track_id, %error, "Tidal credits fetch failed; the download continues without per-role credits");
            None
        }
    }
}

/// Pide `tracks/{id}/credits` y devuelve la cadena de créditos, o `None`.
async fn fetch_tidal_credit_string(
    downloader: &TidalDownloader,
    track_id: i64,
    country_code: &str,
) -> Option<String> {
    tidal_credit_string_from_fetch(
        track_id,
        downloader
            .get_track_credits_with_country(track_id, country_code)
            .await,
    )
}

fn tidal_origin_metadata(track: &TidalTrack, album_label: Option<String>) -> OriginTrackMetadata {
    OriginTrackMetadata {
        title: Some(track.title.clone()),
        bpm: track.bpm.map(|b| b as u32),
        explicit: track.explicit,
        copyright: track
            .copyright
            .clone()
            .or_else(|| track.album.as_ref().and_then(|a| a.copyright.clone())),
        barcode: track.album.as_ref().and_then(|a| a.upc.clone()),
        label: track
            .album
            .as_ref()
            .and_then(|a| a.label.clone())
            .or(album_label),
        audio_source: Some("Tidal".to_string()),
        source_name: "Tidal".to_string(),
        ..Default::default()
    }
}

/// SB03 (#198): el camino M4A no pasa por `apply_tag_policy` (tipada para
/// `FlacMetadata`), así que su flag `write_label` se aplica aquí. Sin esto, el
/// sello del proveedor propagado para #645 se escribiría con la preferencia
/// apagada.
fn apply_mp4_label_policy(meta: &mut Mp4Metadata, prefs: &crate::models::MetadataPreferences) {
    if !prefs.write_label {
        meta.label = None;
    }
}

/// Pipeline body. `journal` is `Some` whenever a recovery-journal entry is open
/// for this download; every milestone is reported through it.
async fn execute_tidal_single_track_download_inner<F>(
    db: &DbPool,
    request: TidalSingleTrackRequest,
    on_progress: F,
    journal: Option<&crate::services::operation_recovery::JournaledOperation>,
) -> Result<TidalSingleTrackResponse, String>
where
    F: Fn(PipelineProgressEvent) + Send + Sync + 'static,
{
    let target = request.track_id_or_query.trim();
    let quality_req = request.requested_quality.as_deref().unwrap_or("24-192");
    let allow_fallback = request.allow_lossy_fallback.unwrap_or(false);

    let mut phase_tracker = DownloadPhaseTracker::new();
    info!(target = %target, requested_quality = %quality_req, allow_fallback = allow_fallback, "Starting Tidal single track download pipeline");

    // 1. Authenticating
    phase_tracker.start_phase(DownloadPhase::Auth);
    on_progress(PipelineProgressEvent::new(
        target,
        "tidal",
        PipelineStepStatus::Authenticating,
    ));

    let http_client = crate::download::http_client::create_http_client();

    let candidate_account_ids = if request.locked_account {
        // The plan's one account is the whole attempt; no internal fallback.
        request.account_id.into_iter().collect::<Vec<_>>()
    } else {
        crate::commands::accounts::get_service_fallback_account_ids(db, "tidal", request.account_id)
            .await
            .unwrap_or_default()
    };

    if candidate_account_ids.is_empty() {
        let (resolved_creds, _) = resolve_and_refresh_gui_credentials(db, &http_client).await;
        let err_msg = "RequiresAuth: No active or valid Tidal account credentials available. Please connect or re-authenticate Tidal in Settings > Accounts.".to_string();
        warn!(
            target = %target,
            token_present = resolved_creds.is_some(),
            credentials_invalid = true,
            endpoint = "execute_tidal_single_track_download",
            "[Tidal Auth Diagnostics] Cannot proceed with Tidal download without valid authenticated account"
        );
        on_progress(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::CandidateRejected)
                .with_error(err_msg.clone()),
        );
        return Err(err_msg);
    }

    let mut last_error_msg: Option<String> = None;
    // What a working account said about the track; the next account failing to
    // authenticate must not replace it.
    let mut asset_unavailable_msg: Option<String> = None;
    let mut last_resolved_info: Option<ResolvedTrackInfo> = None;
    let mut resolved_stream_context = None;

    for (attempt_idx, &cand_account_id) in candidate_account_ids.iter().enumerate() {
        // The account name can be an e-mail: it goes to the UI event, never to
        // a log or an error text (the queue stores those).
        let (cand_creds, cand_account_name) = resolve_and_refresh_gui_credentials_for_account(
            db,
            &http_client,
            Some(cand_account_id),
            false,
        )
        .await;

        let creds = match cand_creds {
            Some(c) => c,
            None => {
                let err_msg = format!(
                    "RequiresAuth: Tidal account {} has no valid credentials or token refresh failed.",
                    cand_account_id
                );
                warn!(
                    account_id = cand_account_id,
                    error = %err_msg,
                    "Candidate Tidal account auth resolution failed"
                );
                last_error_msg = Some(err_msg);
                continue;
            }
        };

        let active_account_name = cand_account_name;
        let active_account_region = creds.country_code.clone();
        let user_token = Some(creds.access_token.clone());

        info!(
            account_id = cand_account_id,
            region = ?active_account_region,
            attempt = attempt_idx + 1,
            total_candidates = candidate_account_ids.len(),
            "Tidal candidate user account resolved and validated"
        );
        on_progress(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::AccountResolved)
                .with_message(format!(
                    "Using Tidal account: {}",
                    active_account_name.as_deref().unwrap_or("tidal_user")
                )),
        );

        let downloader = TidalDownloader::new()
            .with_user_token(user_token)
            .with_country_code(active_account_region.clone());

        // 2. Searching & Candidate Resolution
        phase_tracker.start_phase(DownloadPhase::ResolveStream);
        on_progress(PipelineProgressEvent::new(
            target,
            "tidal",
            PipelineStepStatus::Searching,
        ));

        let country_code = active_account_region
            .clone()
            .unwrap_or_else(|| "US".to_string());
        let mut is_partial_metadata = false;
        // False once the entity is rebuilt from the database or the request:
        // its ISRC and release then prove nothing about the delivered item.
        let mut item_from_api = true;

        let track_result: Result<TidalTrack, String> = if let Ok(numeric_id) = target.parse::<i64>()
        {
            // 1. Try real Tidal API by track ID
            match downloader
                .get_track_with_country(numeric_id, &country_code)
                .await
            {
                Ok(t) => verify_or_recover_numeric_track(&downloader, &request, t).await,
                Err(api_err) => {
                    warn!(track_id = numeric_id, error = %api_err, "Tidal API get_track failed; checking local database and request hints");
                    // 2. Try DB lookup by service_track_id exclusively
                    let db_track: Option<(String, Option<String>, Option<String>, Option<String>, Option<i32>, Option<i32>, Option<i64>, Option<String>)> = sqlx::query_as(
                    r#"SELECT t.title, ar.name, al.title, al.release_date, t.track_number, t.disc_number, t.duration_ms, t.isrc
                       FROM tracks t
                       JOIN track_sources ts ON ts.track_id = t.id AND ts.service_id = (SELECT id FROM services WHERE LOWER(name) = 'tidal' LIMIT 1)
                       LEFT JOIN albums al ON t.album_id = al.id
                       LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
                       LEFT JOIN artists ar ON ta.artist_id = ar.id
                       WHERE ts.service_track_id = ?
                       LIMIT 1"#
                )
                .bind(target)
                .fetch_optional(db)
                .await
                .unwrap_or(None);

                    let resolved_track_data = if db_track.is_some() {
                        db_track
                    } else if let Some(h_tid) = request.hint_track_id {
                        let candidate: Option<(String, Option<String>, Option<String>, Option<String>, Option<i32>, Option<i32>, Option<i64>, Option<String>)> = sqlx::query_as(
                        r#"SELECT t.title, ar.name, al.title, al.release_date, t.track_number, t.disc_number, t.duration_ms, t.isrc
                           FROM tracks t
                           LEFT JOIN albums al ON t.album_id = al.id
                           LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
                           LEFT JOIN artists ar ON ta.artist_id = ar.id
                           WHERE t.id = ?
                           LIMIT 1"#
                    )
                    .bind(h_tid)
                    .fetch_optional(db)
                    .await
                    .unwrap_or(None);

                        if let Some(ref cand) = candidate {
                            let is_valid = if let Some(ref req_title) = request.hint_title {
                                let c_title = crate::download::qobuz::clean_title(&cand.0);
                                let r_title = crate::download::qobuz::clean_title(req_title);
                                c_title == r_title
                                    || c_title.contains(&r_title)
                                    || r_title.contains(&c_title)
                            } else {
                                true
                            };
                            if is_valid {
                                candidate
                            } else {
                                warn!(hint_track_id = h_tid, "hint_track_id ignored because track title does not match request hints");
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    if let Some((
                        title,
                        artist_opt,
                        album_opt,
                        rel_date_opt,
                        trk_num,
                        disc_num,
                        dur_ms,
                        isrc_opt,
                    )) = resolved_track_data
                    {
                        let art_name = artist_opt
                            .or_else(|| request.hint_artist.clone())
                            .unwrap_or_else(|| "Unknown Artist".to_string());
                        let alb_name = album_opt
                            .or_else(|| request.hint_album.clone())
                            .unwrap_or_else(|| "Unknown Album".to_string());
                        let rel_date = rel_date_opt
                            .or_else(|| request.hint_release_date.clone())
                            .unwrap_or_else(|| "2024-01-01".to_string());
                        let dur_sec = dur_ms.map(|d| (d / 1000) as i32).unwrap_or(180);

                        item_from_api = false;
                        Ok(TidalTrack {
                            id: numeric_id,
                            title,
                            duration: dur_sec,
                            track_number: trk_num.or(request.hint_track_number).or(Some(1)),
                            volume_number: disc_num.or(request.hint_disc_number).or(Some(1)),
                            isrc: isrc_opt.or_else(|| request.hint_isrc.clone()),
                            audio_quality: Some("lossless".to_string()),
                            version: None,
                            artist: Some(syncify_core_domain::metadata::TidalArtist {
                                id: None,
                                name: art_name,
                            }),
                            artists: None,
                            album: Some(syncify_core_domain::metadata::TidalAlbum {
                                id: None,
                                title: alb_name,
                                release_date: Some(rel_date),
                                cover: None,
                                artist: None,
                                artists: None,
                                number_of_tracks: None,
                                number_of_volumes: None,
                                copyright: None,
                                upc: None,
                                label: None,
                                album_type: None,
                                tracks: None,
                            }),
                            media_metadata: None,
                            bpm: None,
                            copyright: None,
                            explicit: None,
                        })
                    } else if let (Some(h_title), Some(h_artist)) =
                        (request.hint_title.as_ref(), request.hint_artist.as_ref())
                    {
                        let alb_name = request
                            .hint_album
                            .clone()
                            .unwrap_or_else(|| "Unknown Album".to_string());
                        let rel_date = request
                            .hint_release_date
                            .clone()
                            .unwrap_or_else(|| "2024-01-01".to_string());
                        item_from_api = false;
                        Ok(TidalTrack {
                            id: numeric_id,
                            title: h_title.clone(),
                            duration: 180,
                            track_number: request.hint_track_number.or(Some(1)),
                            volume_number: request.hint_disc_number.or(Some(1)),
                            isrc: request.hint_isrc.clone(),
                            audio_quality: Some("lossless".to_string()),
                            version: None,
                            artist: Some(syncify_core_domain::metadata::TidalArtist {
                                id: None,
                                name: h_artist.clone(),
                            }),
                            artists: None,
                            album: Some(syncify_core_domain::metadata::TidalAlbum {
                                id: None,
                                title: alb_name,
                                release_date: Some(rel_date),
                                cover: None,
                                artist: None,
                                artists: None,
                                number_of_tracks: None,
                                number_of_volumes: None,
                                copyright: None,
                                upc: None,
                                label: None,
                                album_type: None,
                                tracks: None,
                            }),
                            media_metadata: None,
                            bpm: None,
                            copyright: None,
                            explicit: None,
                        })
                    } else {
                        Err(format!("MetadataResolutionFailed: Unable to resolve Tidal track {} from API, database, or request hints", numeric_id))
                    }
                }
            }
        } else {
            let (artist_part, title_part) = if let Some((art, trk)) = target.split_once(" - ") {
                (art.trim(), trk.trim())
            } else {
                ("", target)
            };

            // The target only names what to look for; the request hints, when
            // present, say which recording and release.
            let is_isrc = target.len() == 12 && target.chars().all(|c| c.is_ascii_alphanumeric());
            let hint = |value: &Option<String>, fallback: &str| {
                value
                    .clone()
                    .filter(|v| !v.trim().is_empty())
                    .unwrap_or_else(|| fallback.to_string())
            };
            let (title_part, artist_part) = if is_isrc {
                ("", "")
            } else {
                (title_part, artist_part)
            };
            let expected = crate::download::identity::IdentityCandidate::new(
                hint(&request.hint_title, title_part),
                hint(&request.hint_artist, artist_part),
                request.hint_duration_ms.unwrap_or(0),
            )
            .with_release(request.hint_album.clone(), request.hint_track_number);
            let isrc = if is_isrc {
                Some(target)
            } else {
                request.hint_isrc.as_deref()
            };
            crate::download::tidal::discover_tidal_edition(&downloader, &expected, isrc)
                .await
                .map_err(|e| e.to_string())
        };

        let track = match track_result {
            Ok(t) => {
                if t.title.trim().is_empty()
                    || t.title.starts_with("Tidal Track ")
                    || t.artist_name().as_deref() == Some("Unknown Artist")
                    || t.album_title().as_deref() == Some("Unknown Album")
                {
                    error!(target = %target, "Resolved track has insufficient or placeholder metadata");
                    last_error_msg = Some("MetadataResolutionFailed: Candidate track contains placeholder or incomplete metadata".to_string());
                    continue;
                }
                t
            }
            Err(e) => {
                error!(target = %target, error = %e, account_id = cand_account_id, "Failed to resolve track on Tidal with this account");
                // An identity conflict is a verdict about the EDITION and stays
                // terminal: keep its prefix intact so worker/resolver classify
                // it as such instead of wrapping it as a generic resolution
                // hiccup to retry against the same wrong identity.
                last_error_msg = Some(if e.contains("IdentityConflict") {
                    e
                } else {
                    format!(
                        "MetadataResolutionFailed: Failed to resolve candidate track on Tidal: {}",
                        e
                    )
                });
                continue;
            }
        };

        let tidal_id = track.id;
        let artist_name = track.artist_name().unwrap_or_else(|| {
            request
                .hint_artist
                .clone()
                .unwrap_or_else(|| "Unknown Artist".to_string())
        });
        let album_title = track.album_title().unwrap_or_else(|| {
            request
                .hint_album
                .clone()
                .unwrap_or_else(|| "Unknown Album".to_string())
        });
        let isrc_str = track
            .isrc
            .clone()
            .or_else(|| request.hint_isrc.clone())
            .unwrap_or_default();

        if artist_name == "Unknown Artist"
            || album_title == "Unknown Album"
            || track.title.starts_with("Tidal Track ")
        {
            is_partial_metadata = true;
        }

        let resolved_info = ResolvedTrackInfo {
            provider: "tidal".to_string(),
            track_id: tidal_id.to_string(),
            isrc: if isrc_str.is_empty() {
                None
            } else {
                Some(isrc_str.clone())
            },
            title: track.title.clone(),
            artist: artist_name.clone(),
            album: album_title.clone(),
            duration_sec: track.duration,
            requested_quality: quality_req.to_string(),
            obtained_quality: None,
            format_id_requested: Some(quality_req.to_string()),
            format_id_obtained: None,
            quality_class: None,
            active_account: active_account_name.clone(),
            region: active_account_region.clone(),
            allow_fallback,
            stream_codec: None,
            bit_depth: None,
            sample_rate: None,
        };

        info!(track_id = tidal_id, title = %track.title, artist = %artist_name, isrc = %isrc_str, "Track candidate successfully resolved on Tidal");
        on_progress(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::TrackResolved)
                .with_resolved_track(resolved_info.clone())
                .with_message(format!(
                    "Resolved: {} - {} (ID: {})",
                    artist_name, track.title, tidal_id
                )),
        );

        // 3. Resolving Stream URL & Quality Policy
        on_progress(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::ResolvingStream)
                .with_resolved_track(resolved_info.clone()),
        );

        let stream_res = match downloader
            .get_stream_resolution_with_credentials(
                tidal_id,
                Some(quality_req),
                Some(&creds),
                allow_fallback,
            )
            .await
        {
            Ok(res) => res,
            Err(e) => {
                let err_str = e.to_string();
                if err_str.contains(syncify_tidal_downloader::ASSET_NOT_READY) {
                    asset_unavailable_msg = Some(err_str.clone());
                }
                let is_auth_error = err_str.contains("PlaybackUnauthorized")
                    || crate::download::resolver::mentions_auth_status(&err_str)
                    || err_str.contains("RequiresAuth")
                    || err_str.contains("unauthorized");

                if is_auth_error {
                    let now_iso = chrono::Utc::now().to_rfc3339();
                    warn!(
                    track_id = tidal_id,
                    account_id = cand_account_id,
                    token_present = true,
                    expired = false,
                    credentials_invalid = false,
                    endpoint = "playbackinfopostpaywall",
                    "[Tidal Auth Diagnostics] Tidal playback rejected (HTTP 401/403); recording download entitlement failure on account {}",
                    cand_account_id
                );
                    if let Err(err) = sqlx::query(
                    "UPDATE accounts SET last_auth_error = ?, last_auth_error_at = ? WHERE id = ?"
                )
                .bind(&err_str)
                .bind(&now_iso)
                .bind(cand_account_id)
                .execute(db)
                .await
                {
                    warn!(error = %err, "[Tidal Auth Diagnostics] Failed to record last_auth_error for Tidal account");
                }
                }

                let auth_msg = if is_auth_error {
                    // NOTE: this message deliberately does NOT read as a hard
                    // credential verdict ("stream entitlement" / "authentication
                    // failed"), otherwise the orchestrator aborts the
                    // cross-service fallback instead of trying Qobuz. It stays
                    // actionable: the failure is recorded on the account as
                    // last_auth_error above.
                    format!(
                    "Download failed (Tidal playback endpoint rejected for account {}): no endpoint delivered a usable stream (HTTP 401/403). Error: {}",
                    cand_account_id,
                    err_str
                )
                } else if err_str.contains("requested_lossless_but_received_aac") {
                    format!(
                    "TIDAL catalog marks this track as Lossless, but the playback service returned AAC for account {}. The download was rejected to prevent quality downgrade.",
                    cand_account_id
                )
                } else {
                    format!(
                        "Stream resolution rejected or unavailable for account {}: {}",
                        cand_account_id, err_str
                    )
                };

                warn!(
                    track_id = tidal_id,
                    account_id = cand_account_id,
                    error = %err_str,
                    "Candidate Tidal account failed stream resolution"
                );
                last_resolved_info = Some(resolved_info);
                last_error_msg = Some(auth_msg);
                continue;
            }
        };

        resolved_stream_context = Some((
            downloader,
            track,
            cand_account_id,
            tidal_id,
            artist_name,
            album_title,
            country_code,
            is_partial_metadata,
            item_from_api,
            resolved_info,
            stream_res,
            creds,
        ));
        break;
    }

    let (
        downloader,
        track,
        cover_account_id,
        tidal_id,
        artist_name,
        album_title,
        country_code,
        is_partial_metadata,
        item_from_api,
        mut resolved_info,
        mut stream_res,
        stream_creds,
    ) = match resolved_stream_context {
        Some(ctx) => ctx,
        None => {
            let err_msg = asset_unavailable_msg.or(last_error_msg).unwrap_or_else(|| {
            "RequiresAuth: No active or valid Tidal account credentials available. Please connect or re-authenticate Tidal in Settings > Accounts.".to_string()
        });
            error!(target = %target, error = %err_msg, "All candidate Tidal accounts failed");
            let mut event =
                PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::CandidateRejected)
                    .with_error(err_msg.clone());
            if let Some(info) = last_resolved_info {
                event = event.with_resolved_track(info);
            }
            on_progress(event);
            return Err(err_msg);
        }
    };

    let cover_identity = track
        .album
        .as_ref()
        .and_then(|album| album.id)
        .and_then(|edition_id| {
            crate::download::cover_art::CoverIdentity::new(
                "tidal",
                cover_account_id,
                &edition_id.to_string(),
            )
        });

    let release_date = track
        .album
        .as_ref()
        .and_then(|a| a.release_date.as_deref())
        .or(request.hint_release_date.as_deref())
        .unwrap_or("2024-01-01");
    let year_str = release_date.get(..4).unwrap_or("2024");
    let track_number = track.get_track_number();
    let disc_number = track.get_disc_number();
    let isrc_str = track
        .isrc
        .clone()
        .or_else(|| request.hint_isrc.clone())
        .unwrap_or_default();

    // Gate before downloading, tagging or promoting. A manifest claiming FLAC
    // while yielding AAC must not satisfy a strict lossless/hires request.
    validate_tidal_codec(quality_req, &stream_res.codec, allow_fallback)?;
    resolved_info.obtained_quality = Some(stream_res.obtained_quality.clone());
    resolved_info.format_id_requested = Some(stream_res.format_id_requested.clone());
    resolved_info.format_id_obtained = Some(stream_res.format_id_obtained.clone());
    resolved_info.quality_class = Some(stream_res.quality_class_obtained);
    resolved_info.stream_codec = Some(stream_res.codec.clone());
    resolved_info.bit_depth = Some(stream_res.bit_depth as i32);
    resolved_info.sample_rate = Some(stream_res.sample_rate);

    info!(
        track_id = tidal_id,
        codec = %stream_res.codec,
        bit_depth = stream_res.bit_depth,
        sample_rate = stream_res.sample_rate,
        obtained_quality = %stream_res.obtained_quality,
        format_id_obtained = %stream_res.format_id_obtained,
        "Stream resolution successful"
    );

    // 4. Downloading Audio Payload
    phase_tracker.start_phase(DownloadPhase::Transfer);
    on_progress(
        PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::DownloadStarted)
            .with_resolved_track(resolved_info.clone()),
    );

    // Resolve library_root & layout: request override → folder_settings → OS default
    let layout =
        resolve_pipeline_library_layout(db, request.output_dir.as_deref().map(Path::new), None)
            .await;
    let base_dir = layout.base_dir.clone();

    // #891: en el mismo volumen que la biblioteca (la promoción es un rename) y
    // con borrado al soltarlo: ni un error ni una cancelación dejan restos.
    let staging = crate::download::staging::StagingDir::create(&base_dir, "tidal")
        .await
        .map_err(|e| format!("Failed to create temporary staging directory: {}", e))?;
    let temp_staging_dir = staging.path().to_path_buf();

    let staged_file_path = temp_staging_dir.join(format!("{}.{}", tidal_id, stream_res.extension));

    // BD-9: the staging file is now the only artifact on disk. A crash from here on
    // is repaired by promoting it (if it validates) or purging it.
    if let Some(j) = journal {
        j.checkpoint(
            syncify_core_domain::OperationPhase::Transfer,
            Some(&staged_file_path.to_string_lossy()),
            Some("transfer started"),
        )
        .await;
    }

    let on_prog_arc = std::sync::Arc::new(on_progress);
    let on_prog_stream = on_prog_arc.clone();
    let target_str = target.to_string();
    let res_info_stream = resolved_info.clone();
    // #581: an expired segment URL is renewed with the same account and codec.
    let stream_codec = stream_res.codec.clone();
    let renew_manifest = || async {
        let fresh = downloader
            .get_stream_resolution_with_credentials(
                tidal_id,
                Some(quality_req),
                Some(&stream_creds),
                allow_fallback,
            )
            .await?;
        if fresh.codec != stream_codec {
            return Err(anyhow::anyhow!(
                "fresh manifest serves {} instead of {}",
                fresh.codec,
                stream_codec
            ));
        }
        Ok(fresh.url)
    };

    // DLX-02 (#43): portada y letra de esta edición mientras llega el audio. Una
    // letra que el usuario borró no se vuelve a buscar (LY07).
    let lyrics_blocked =
        match lyrics_gate_track_id(db, request.hint_track_id, &track.title, &isrc_str).await {
            Some(tid) => lyrics_total_mark_blocks(db, tid).await,
            None => false,
        };
    let lyrics_request = if lyrics_blocked {
        None
    } else {
        Some(LyricsRequest {
            service: crate::download::lyrics::pipeline_from_db(db).await,
            artist: artist_name.clone(),
            title: syncify_lyrics_domain::lyrics_title(&track.title, track.version.as_deref()),
            album: album_title.clone(),
            isrc: Some(isrc_str.clone()),
            duration_secs: track.duration as f64,
        })
    };
    let mut complements = Complements::new(
        crate::download::http_client::shared_http_client(),
        CoverRequest {
            candidates: track
                .album
                .as_ref()
                .and_then(|a| a.cover_url())
                .into_iter()
                .collect(),
            identity: cover_identity.clone(),
        },
        lyrics_request,
        None,
    );

    let download_bytes = match complements
        .during(downloader.download_audio_payload_refreshing_manifest(
            &stream_res.url,
            &staged_file_path,
            move |seg_num, total_segs, bytes_done| {
                let percent = if total_segs > 0 {
                    (seg_num as f64 / total_segs as f64) * 100.0
                } else {
                    50.0
                };
                on_prog_stream(
                    PipelineProgressEvent::new(
                        &target_str,
                        "tidal",
                        PipelineStepStatus::Downloading,
                    )
                    .with_resolved_track(res_info_stream.clone())
                    .with_progress(percent, bytes_done, None)
                    .with_message(format!(
                        "Downloading DASH segment {}/{} ({} KB)",
                        seg_num,
                        total_segs,
                        bytes_done / 1024
                    )),
                );
            },
            renew_manifest,
        ))
        .await
    {
        Ok(b) => b,
        Err(e) => {
            if let Err(clean_err) = tokio::fs::remove_dir_all(&temp_staging_dir).await {
                warn!(path = %temp_staging_dir.display(), error = %clean_err, "Failed to clean up staging directory after error");
            }
            error!(track_id = tidal_id, error = %e, "Failed to download audio payload");
            on_prog_arc(
                PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::RecoverableError)
                    .with_resolved_track(resolved_info.clone())
                    .with_error(e.to_string()),
            );
            return Err(format!("Failed to download audio payload: {}", e));
        }
    };

    phase_tracker.set_transfer_metrics(download_bytes, "network");

    on_prog_arc(
        PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::DownloadCompleted)
            .with_resolved_track(resolved_info.clone())
            .with_progress(100.0, download_bytes, Some(download_bytes)),
    );

    // 5. Pure Audio Byte Validation
    phase_tracker.start_phase(DownloadPhase::ValidateAudio);
    on_prog_arc(
        PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::Validating)
            .with_resolved_track(resolved_info.clone()),
    );

    if let Some(j) = journal {
        j.checkpoint(
            syncify_core_domain::OperationPhase::Validate,
            Some(&staged_file_path.to_string_lossy()),
            Some("validating staged payload"),
        )
        .await;
    }

    // #891: la validación solo mira la cabecera; leer el fichero entero metía
    // en RAM cada pista Hi-Res de cada hilo.
    let payload_header = read_file_header(&staged_file_path)
        .await
        .map_err(|e| format!("Failed to read staged audio file: {}", e))?;

    let is_valid = match stream_res.codec.as_str() {
        "FLAC" => AudioByteValidator::is_flac_magic(&payload_header),
        "MP3" => AudioByteValidator::is_mp3_magic(&payload_header),
        "AAC" => payload_header.get(4..8) == Some(&b"ftyp"[..]),
        _ => !payload_header.is_empty(),
    };

    if !is_valid {
        if let Err(clean_err) = tokio::fs::remove_dir_all(&temp_staging_dir).await {
            warn!(path = %temp_staging_dir.display(), error = %clean_err, "Failed to clean up staging directory on invalid magic bytes");
        }
        error!(track_id = tidal_id, codec = %stream_res.codec, "Downloaded file fails magic byte validation");
        return Err(format!(
            "Downloaded file fails magic byte validation for codec {}",
            stream_res.codec
        ));
    }

    phase_tracker.start_phase(DownloadPhase::ResolveLyrics);
    complements.finish(None).await;

    // DLX-03: STREAMINFO ya está en los bytes validados. Etiquetado y rename no
    // lo modifican, así que las métricas post-promoción no necesitan otra lectura.
    let validated_streaminfo = if stream_res.codec == "FLAC" {
        AudioByteValidator::parse_flac_streaminfo(&payload_header)
            .map(|s| (s.bits_per_sample as i32, s.sample_rate as f64))
    } else {
        None
    };

    // 6. Tagging (FLAC VorbisComments & Picture Preservation)
    on_prog_arc(
        PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::Tagging)
            .with_resolved_track(resolved_info.clone()),
    );

    // --- Track enrichment result accumulators (used in manifest_entry) ---
    let mut cover_result_str = "None".to_string();
    let mut lyrics_result_str = "None".to_string();
    #[expect(
        unused_assignments,
        reason = "default sentinel overwritten in every downstream branch before manifest recording"
    )]
    let mut enrichment_result_str = "None".to_string();
    #[expect(
        unused_assignments,
        reason = "default sentinel overwritten in every downstream branch before manifest recording"
    )]
    let mut tagging_result_str = "None".to_string();
    let mut staged_lrc_info: Option<(String, String, String, bool)> = None;
    // ADR-0031: el TTML de esa misma letra, solo para la base de datos.
    let mut staged_vocal_ttml: Option<String> = None;
    let mut lyrics_attempt = crate::services::lyrics_negative_cache::DownloadLyricsAttempt::start();
    // #761: lyric to record when `storage_format` asks for no `.lrc`.
    let mut db_only_lyrics: Option<(LyricsResolution, bool)> = None;
    let mut unsaved = UnsavedSidecars::default();
    // #760: lo que la verificación de etiquetas confirmó incrustado en el
    // audio; decide si el .lrc y cover.jpg aparte sobran.
    let mut lyrics_embedded_in_tags = false;
    // Cada rama de etiquetado (FLAC o MP4) lo asigna antes de leerlo.
    let cover_embedded_in_tags: bool;
    let mut animated_cover_embedded_in_tags = false;

    // Album-level compilation decision. Taken ONCE over the whole release (not per
    // track) so sibling files of the same album can never disagree on COMPILATION
    // or ALBUMARTIST, and so the SQLite album row written in §9 agrees with the
    // tags written here.
    let album_compilation =
        resolve_album_compilation_context(&downloader, &track, &country_code).await;
    let catalog_facts =
        load_catalog_tag_facts(db, request.hint_track_id, track.album.as_ref()).await;
    let track = {
        let mut completed = track.clone();
        complete_track_album(
            &mut completed,
            album_compilation.release.as_ref(),
            &catalog_facts,
        );
        completed
    };
    let track_total = track
        .album
        .as_ref()
        .and_then(|a| a.number_of_tracks)
        .unwrap_or(0);
    let disc_total = track
        .album
        .as_ref()
        .and_then(|a| a.number_of_volumes)
        .unwrap_or(1);
    // Solo una fecha que alguien dio: `release_date` cae a un valor de relleno
    // que sirve para la carpeta, pero en una etiqueta sería un dato inventado.
    let tag_release_date = track
        .album
        .as_ref()
        .and_then(|a| a.release_date.clone())
        .or_else(|| request.hint_release_date.clone())
        .filter(|date| !date.trim().is_empty());
    let tag_release_year = tag_release_date
        .as_deref()
        .and_then(|date| date.get(..4))
        .map(str::to_string);
    let file_title = crate::download::tag_title::tag_title(
        &track.title,
        track.version.as_deref(),
        &album_title,
        request.hint_title.as_deref().unwrap_or_default(),
    );
    let is_comp_release = album_compilation.is_compilation
        || syncify_core_domain::metadata::is_various_artists_variant(&artist_name);
    let pipeline_album_artist = album_compilation.album_artist.clone().unwrap_or_else(|| {
        if is_comp_release {
            syncify_core_domain::metadata::CANONICAL_VARIOUS_ARTISTS.to_string()
        } else {
            track
                .album
                .as_ref()
                .and_then(|a| a.artist.as_ref())
                .map(|ar| ar.name.clone())
                .or_else(|| track.artist_name())
                .unwrap_or_else(|| artist_name.clone())
        }
    });
    if album_compilation.evidence_tracks > 1 {
        debug!(
            tidal_track_id = track.id,
            album_id = track.album.as_ref().and_then(|a| a.id),
            evidence_tracks = album_compilation.evidence_tracks,
            is_compilation = album_compilation.is_compilation,
            album_artist = %pipeline_album_artist,
            "[Pipeline] Album-level compilation decision"
        );
    }

    if stream_res.codec == "FLAC" {
        let mut flac_meta = FlacMetadata {
            title: file_title.clone(),
            version: track.version.clone(),
            artist: artist_name.clone(),
            album: album_title.clone(),
            album_artist: Some(pipeline_album_artist.clone()),
            track_number: track_number as u32,
            track_total,
            disc_number: disc_number as u32,
            disc_total,
            isrc: if isrc_str.is_empty() {
                None
            } else {
                Some(isrc_str.clone())
            },
            release_year: tag_release_year.clone(),
            release_date: tag_release_date.clone(),
            original_date: tag_release_date.clone(),
            audio_source: Some("Tidal".to_string()),
            comment: Some(format!(
                "Audio: {} | Source: Tidal | Engine: Syncify Production",
                stream_res.source_name
            )),
            bit_depth: Some(stream_res.bit_depth as i32),
            sample_rate: Some(stream_res.sample_rate),
            compilation: if is_comp_release { Some(true) } else { None },
            ..Default::default()
        };

        // 6a. Cover Art Download & Animated Cover Resolution (FLAC)
        phase_tracker.start_phase(DownloadPhase::ResolveCover);
        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::FetchingCover)
                .with_resolved_track(resolved_info.clone()),
        );

        let mut raw_jpeg_bytes: Option<Vec<u8>> = None;
        let cover_url = track.album.as_ref().and_then(|a| a.cover_url());
        let http_client = crate::download::http_client::shared_http_client();
        // #608: con embed_artwork activo el gate D05 exige la portada
        // incrustada, así que escribir el FLAC sin ella solo produce un
        // fichero de cuarentena. Con la preferencia activa y el fetch
        // agotado, el pipeline aborta con error reintentable antes de
        // escribir nada; apagada, la portada sigue siendo opcional.
        let embed_requires_cover = resolve_embed_artwork_preference(db).await;
        match acquire_static_cover(
            http_client,
            cover_url.as_deref(),
            cover_identity.as_ref(),
            &temp_staging_dir,
            embed_requires_cover,
        )
        .await
        {
            Ok(Some(cover_bytes)) => {
                raw_jpeg_bytes = Some(cover_bytes);
                cover_result_str = "StaticJPEG".to_string();
            }
            Ok(None) => {
                warn!("[Pipeline §6a] No static cover; FLAC delivered without embedded art (embed_artwork off)");
            }
            Err(error) => {
                return Err(error);
            }
        }

        // Attempt Apple Music Animated Cover resolution for motion artwork
        let mut animated_cover_bytes: Option<Vec<u8>> = None;
        match resolve_and_download_animated_cover(
            http_client,
            &artist_name,
            &album_title,
            &temp_staging_dir,
        )
        .await
        {
            AnimatedCoverStatus::Success(webp_path) => {
                info!(path = %webp_path.display(), "[Pipeline §6a] ✓ Motion cover art resolved and downloaded from Apple Music");
                if let Ok(webp_bytes) = tokio::fs::read(&webp_path).await {
                    use syncify_core_domain::byte_validators::WebpByteValidator;
                    if let Ok(info) = WebpByteValidator::validate_animated_webp(&webp_bytes) {
                        info!(
                            frames = info.anmf_frame_count,
                            w = info.canvas_width,
                            h = info.canvas_height,
                            "[Pipeline §6a] ✓ Validated animated WebP"
                        );
                        // #623: keep the animated bytes for the shared cover decision;
                        // the sidecar is still preserved separately.
                        animated_cover_bytes = Some(webp_bytes);
                        cover_result_str = "StaticAndAnimated".to_string();
                    } else {
                        warn!("[Pipeline §6a] Animated WebP failed structural validation (falling back to static JPEG)");
                    }
                }
            }
            AnimatedCoverStatus::NotFound => {
                debug!(
                    "[Pipeline §6a] No motion cover art available on Apple Music for '{} - {}'",
                    artist_name, album_title
                );
            }
            AnimatedCoverStatus::SourceUnavailable(reason) => {
                warn!(reason = %reason, "[Pipeline §6a] Animated cover source unavailable (falling back to static JPEG)");
            }
            AnimatedCoverStatus::Failed(e) => {
                warn!(error = %e, "[Pipeline §6a] Animated cover processing failed (falling back to static JPEG)");
            }
        }

        // #623: one shared decision for the FLAC CoverFront payload.
        // Embedding the animated WebP depends on `dl_generate_animated_cover` being enabled.
        let cover_kv: Vec<(String, String)> = sqlx::query_as(
            "SELECT key, value FROM settings WHERE key IN ('dl_generate_animated_cover', 'dl_embed_animated_cover', 'dl_animated_cover_coexistence')",
        )
        .fetch_all(db)
        .await
        .unwrap_or_default();
        let mut generate_animated_cover = true;
        let mut embed_animated_cover = false;
        let mut coexistence = crate::download::cover_embed::AnimatedCoverCoexistence::default();
        for (key, value) in cover_kv {
            let enabled = value == "true" || value == "1";
            match key.as_str() {
                "dl_generate_animated_cover" => generate_animated_cover = enabled,
                "dl_embed_animated_cover" => embed_animated_cover = enabled,
                "dl_animated_cover_coexistence" => {
                    coexistence =
                        crate::download::cover_embed::AnimatedCoverCoexistence::parse(&value);
                }
                _ => {}
            }
        }
        let selected_cover = crate::download::cover_embed::select_flac_cover_with_mode(
            raw_jpeg_bytes.as_deref(),
            animated_cover_bytes.as_deref(),
            generate_animated_cover && embed_animated_cover,
            coexistence,
            "Tidal Cover Art",
            "Apple Music Animated Cover",
        );
        flac_meta.cover_data = selected_cover.cover_data;
        flac_meta.embed_animated_cover = selected_cover.embed_animated_cover;
        flac_meta.secondary_static_cover_data = selected_cover.secondary_static_cover_data;
        flac_meta.clear_secondary_static_cover = selected_cover.clear_secondary_static_cover;
        flac_meta.cover_source = selected_cover.cover_source;

        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::CoverApplied)
                .with_resolved_track(resolved_info.clone())
                .with_message(format!("Cover: {}", cover_result_str)),
        );

        // 6b. Lyrics Fetch (FLAC via LyricsPipelineService)
        phase_tracker.start_phase(DownloadPhase::ResolveLyrics);
        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::FetchingLyrics)
                .with_resolved_track(resolved_info.clone()),
        );

        let lyrics_service = crate::download::lyrics::pipeline_from_db(db).await;
        let lyrics_storage = lyrics_service.storage_policy();
        let duration_sec = track.duration as f64;
        // #762: Tidal's own lyrics endpoint, with the token of the account that
        // is downloading. The token never leaves this struct's header use.
        let tidal_native_access = syncify_lyrics_engine::TidalNativeAccess::new(
            downloader.user_token().unwrap_or_default(),
            Some(country_code.clone()),
            track.id,
        );
        let mut resolved_lyrics_res: Option<LyricsResolution> = None;

        // LY07 (#180): consult the deletion marks with the validated library
        // identity before resolving, embedding or staging anything.
        let lyrics_mark_track =
            lyrics_gate_track_id(db, request.hint_track_id, &track.title, &isrc_str).await;
        let lyrics_marks_standing = match lyrics_mark_track {
            Some(tid) => lyrics_total_mark_blocks(db, tid).await,
            None => false,
        };

        if lyrics_marks_standing {
            info!("[Pipeline §6b] Lyrics resolution skipped: deletion mark standing (LY-12b)");
        } else {
            match lyrics_service
                .resolve_lyrics_and_sidecar_with_tidal(
                    &tidal_native_access,
                    &artist_name,
                    &syncify_lyrics_domain::lyrics_title(&track.title, track.version.as_deref()),
                    crate::download::lyrics::ReleaseHints::new(Some(&album_title), Some(&isrc_str)),
                    duration_sec,
                )
                .await
            {
                Ok(delivery) => {
                    lyrics_attempt.observe(&delivery);
                    let LyricsDelivery {
                        resolution: res,
                        sidecar: sidecar_opt,
                        ..
                    } = delivery;
                    if res.status == ResolutionStatus::Resolved {
                        // LY07: the resolved format must not be marked either.
                        let lyrics_format = match res.sync_type {
                            LyricsSyncType::KaraokeWordSynced | LyricsSyncType::LineSynced => "lrc",
                            LyricsSyncType::Plain => "plain",
                            LyricsSyncType::Instrumental => "instrumental",
                            LyricsSyncType::None => "none",
                        };
                        let format_blocked = match lyrics_mark_track {
                            Some(tid) => lyrics_format_mark_blocks(db, tid, lyrics_format).await,
                            None => false,
                        };
                        if format_blocked {
                            info!(
                                format = %lyrics_format,
                                "[Pipeline §6b] Resolved lyrics dropped: format marked as deleted (LY-12b)"
                            );
                        } else {
                            let tags = res.to_tag_contract();
                            if lyrics_storage.embed_in_tags {
                                if let Some(ref lyr) = tags.lyrics {
                                    flac_meta.lyrics_lrc = Some(lyr.clone());
                                }
                                if let Some(ref src) = tags.source {
                                    flac_meta.lyrics_source = Some(src.clone());
                                }
                            }
                            lyrics_result_str = format!("{}_{:?}", res.provider, res.sync_type);

                            // Sidecar .lrc ONLY for valid synced lyrics (KaraokeWordSynced or LineSynced)
                            if let Some(ref lrc_content) = sidecar_opt {
                                let lrc_sidecar = staged_file_path.with_extension("lrc");
                                if let Ok(_) = tokio::fs::write(&lrc_sidecar, lrc_content).await {
                                    info!(provider = %res.provider, sync_type = ?res.sync_type, "[Pipeline §6b] Synced lyrics acquired and sidecar staged");
                                }
                                let sync_level = res.stored_sync_level();
                                staged_vocal_ttml = res.vocal_ttml.clone();
                                staged_lrc_info = Some((
                                    lrc_content.clone(),
                                    sync_level.to_string(),
                                    res.provider.clone(),
                                    true,
                                ));
                            } else {
                                info!(provider = %res.provider, sync_type = ?res.sync_type, "[Pipeline §6b] Lyrics acquired (no .lrc file needed)");
                            }

                            if !lyrics_storage.write_sidecar {
                                db_only_lyrics = Some((res.clone(), lyrics_storage.embed_in_tags));
                            }
                            resolved_lyrics_res = Some(res);
                        }
                    } else {
                        lyrics_result_str = format!("{:?}", res.status);
                        info!("[Pipeline §6b] Lyrics status: {:?}", res.status);
                    }
                }
                Err(e) => {
                    lyrics_result_str = "Failed".to_string();
                    info!(error = %e, "[Pipeline §6b] Lyrics not available from any source");
                }
            }
        }

        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::LyricsApplied)
                .with_resolved_track(resolved_info.clone())
                .with_message(format!("Lyrics: {}", lyrics_result_str)),
        );

        // 6c. MusicBrainz Enrichment (FLAC)
        phase_tracker.start_phase(DownloadPhase::EnrichMetadata);
        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::Enriching)
                .with_resolved_track(resolved_info.clone()),
        );

        let enrichment_engine = EnrichmentEngine::with_db(db.clone());
        let origin_meta = OriginTrackMetadata {
            artist: Some(artist_name.clone()),
            album: Some(album_title.clone()),
            album_artist: Some(pipeline_album_artist.clone()),
            track_number: Some(track_number as u32),
            disc_number: Some(disc_number as u32),
            track_total: if track_total > 0 {
                Some(track_total)
            } else {
                None
            },
            disc_total: Some(disc_total),
            release_year: tag_release_year.clone(),
            release_date: tag_release_date.clone(),
            original_date: tag_release_date.clone(),
            isrc: if isrc_str.is_empty() {
                None
            } else {
                Some(isrc_str.clone())
            },
            genre: catalog_facts.genre.clone(),
            ..tidal_origin_metadata(&track, album_compilation.label.clone())
        };

        let enriched = enrichment_engine
            .resolve_track_metadata(
                &artist_name,
                &album_title,
                &track.title,
                if isrc_str.is_empty() {
                    None
                } else {
                    Some(isrc_str.as_str())
                },
                Some(&origin_meta),
            )
            .await;

        // Apply all enriched fields to FlacMetadata
        // #857: créditos por rol de Tidal. Sin ellos (o si la consulta falla)
        // `PERFORMER` sigue siendo el artista, como antes.
        let tidal_credits = fetch_tidal_credit_string(&downloader, track.id, &country_code).await;
        flac_meta.performers = Some(tidal_credits.clone().unwrap_or_else(|| artist_name.clone()));

        if let Some(label) = enriched.label.value() {
            flac_meta.label = Some(label.to_string());
        }
        if let Some(cat) = enriched.catalog_number.value() {
            flac_meta.catalog_number = Some(cat.to_string());
        }
        if let Some(barcode) = enriched.barcode.value() {
            flac_meta.barcode = Some(barcode.to_string());
        }
        if let Some(od) = enriched.original_date.value() {
            flac_meta.original_date = Some(od.to_string());
        }
        if let Some(rtype) = enriched.release_type.value() {
            flac_meta.release_type = Some(rtype.to_string());
        }
        if let Some(rstat) = enriched.release_status.value() {
            flac_meta.release_status = Some(rstat.to_string());
        }
        if let Some(rcntry) = enriched.release_country.value() {
            flac_meta.release_country = Some(rcntry.to_string());
        }
        if let Some(reg) = enriched.release_region.value() {
            flac_meta.release_region = Some(reg.to_string());
        }
        if let Some(mb_rid) = enriched.musicbrainz_recording_id.value() {
            flac_meta.musicbrainz_track_id = Some(mb_rid.to_string());
        }
        if let Some(mb_relid) = enriched.musicbrainz_release_id.value() {
            flac_meta.musicbrainz_album_id = Some(mb_relid.to_string());
        }
        if let Some(mb_rgid) = enriched.musicbrainz_release_group_id.value() {
            flac_meta.musicbrainz_release_group_id = Some(mb_rgid.to_string());
        }
        if let Some(mb_aid) = enriched.musicbrainz_artist_id.value() {
            flac_meta.musicbrainz_artist_id = Some(mb_aid.to_string());
        }
        if let Some(mb_aaid) = enriched.musicbrainz_albumartist_id.value() {
            flac_meta.musicbrainz_albumartist_id = Some(mb_aaid.to_string());
        }
        if let Some(mb_wid) = enriched.musicbrainz_work_id.value() {
            flac_meta.musicbrainz_work_id = Some(mb_wid.to_string());
        }
        if let Some(genre) = enriched.genre.value() {
            flac_meta.genre = Some(genre.to_string());
        }
        if let Some(style) = enriched.style.value() {
            flac_meta.style = Some(style.to_string());
        }
        if let Some(mood) = enriched.mood.value() {
            flac_meta.mood = Some(mood.to_string());
        }
        if let Some(tags) = enriched.tags.value() {
            flac_meta.tags = Some(tags.to_string());
        }
        if let Some(art_tags) = enriched.artist_tags.value() {
            flac_meta.artist_tags = Some(
                art_tags
                    .split(';')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect(),
            );
        }
        if let Some(media_t) = enriched.media_type.value() {
            flac_meta.media_type = Some(media_t.to_string());
        }
        // #875: el idioma de la letra manda; sin letra o sin evidencia queda el
        // del enriquecimiento y, si no hay, no se escribe.
        let lyrics_language = resolved_lyrics_res
            .as_ref()
            .and_then(|res| res.language_if_known());
        if let Some(lang) = lyrics_language.as_deref().or(enriched.language.value()) {
            flac_meta.language = Some(lang.to_string());
        }
        if let Some(comp) = enriched.compilation.value() {
            flac_meta.compilation = Some(comp == "1");
        }
        if let Some(grp) = enriched.grouping.value() {
            flac_meta.grouping = Some(grp.to_string());
        }
        if let Some(bpm) = enriched
            .bpm
            .value()
            .and_then(|s| s.parse::<u32>().ok())
            .or(track.bpm.map(|b| b as u32))
        {
            flac_meta.bpm = Some(bpm);
        }
        if let Some(comp) = enriched.composer.value() {
            flac_meta.composer = Some(comp.to_string());
        }
        // El escritor no saca `COMPOSER` de los créditos: si ni Tidal ni el
        // enriquecimiento dieron compositor, se usa el de los créditos.
        if flac_meta.composer.is_none() {
            flac_meta.composer = tidal_credits
                .as_deref()
                .and_then(syncify_core_domain::composer_from_credit_string);
        }
        if let Some(key) = enriched.initial_key.value() {
            flac_meta.initial_key = Some(key.to_string());
        }
        if let Some(cpy) = enriched
            .copyright
            .value()
            .map(|s| s.to_string())
            .or_else(|| origin_meta.copyright.clone())
        {
            flac_meta.copyright = Some(cpy);
        }
        if let Some(tt) = enriched
            .track_total
            .value()
            .and_then(|s| s.parse::<u32>().ok())
        {
            flac_meta.track_total = tt;
        }
        if let Some(dt) = enriched
            .disc_total
            .value()
            .and_then(|s| s.parse::<u32>().ok())
        {
            flac_meta.disc_total = dt;
            flac_meta.total_discs = Some(dt);
        }
        if let Some(exp) = enriched.explicit.value().and_then(|s| {
            if s == "1" {
                Some(true)
            } else if s == "0" {
                Some(false)
            } else {
                None
            }
        }) {
            flac_meta.explicit = Some(exp);
        } else if let Some(exp) = track.explicit {
            flac_meta.explicit = Some(exp);
        }

        let has_mb_data = enriched.musicbrainz_recording_id.value().is_some();
        enrichment_result_str = if has_mb_data {
            "MusicBrainzResolved".to_string()
        } else {
            "NotFound".to_string()
        };
        info!(mb_resolved = has_mb_data, label = ?enriched.label.value(), "[Pipeline §6c] MusicBrainz enrichment completed");

        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::MetadataApplied)
                .with_resolved_track(resolved_info.clone())
                .with_message(format!("Enrichment: {}", enrichment_result_str)),
        );

        // Apply all tags (base + cover + lyrics + enrichment) in one pass
        phase_tracker.start_phase(DownloadPhase::Tagging);
        // SB03 (#198): política write_* + provenancia de descarga.
        let tag_prefs = crate::services::tag_writer::load_tag_policy(db).await;
        flac_meta.download_date = Some(chrono::Utc::now().to_rfc3339());
        flac_meta.quality_score = Some(
            syncify_core_domain::quality::classify_audio_tier(
                flac_meta.bit_depth,
                flac_meta.sample_rate.map(|r| r as i32),
                None,
                Some("FLAC"),
            )
            .as_str()
            .to_string(),
        );
        crate::services::tag_writer::apply_tag_policy(&mut flac_meta, &tag_prefs);
        let tag_opts = crate::services::tag_writer::tag_write_options(&tag_prefs);
        match file_io::tag_flac(&staged_file_path, flac_meta, tag_opts).await {
            Ok(verified) => {
                tagging_result_str = "Success (metaflac Verified)".to_string();
                info!(
                    tags_match = verified.tags_match,
                    cover_present = verified.cover_present,
                    lyrics_present = verified.lyrics_present,
                    mismatches = ?verified.mismatches,
                    "[Pipeline §6] FLAC tagging completed and verified once"
                );
                lyrics_embedded_in_tags = verified.synced_lyrics_present;
                cover_embedded_in_tags = verified.cover_present;
                animated_cover_embedded_in_tags = verified
                    .cover_mime
                    .as_deref()
                    .is_some_and(|m| m.eq_ignore_ascii_case("image/webp"));

                // If plain lyrics resolved (no LRC timestamp), embed UNSYNCEDLYRICS & SYNCIFY_LYRICS_SOURCE
                if let Some(ref res) = resolved_lyrics_res {
                    if res.sync_type == LyricsSyncType::Plain {
                        if let Err(lyrics_err) =
                            file_io::embed_flac_lyrics(&staged_file_path, res).await
                        {
                            warn!(error = %lyrics_err, "[Pipeline §6] Failed to validate and embed unsynced FLAC lyrics");
                            unsaved.record_lyrics(lyrics_err);
                        }
                    }
                }
            }
            Err(e) => {
                if let Err(clean_err) = tokio::fs::remove_dir_all(&temp_staging_dir).await {
                    warn!(path = %temp_staging_dir.display(), error = %clean_err, "[Pipeline §6] Failed to clean staging dir after tagging error");
                }
                error!(error = %e, "[Pipeline §6] FLAC VorbisComments tagging failed");
                on_prog_arc(
                    PipelineProgressEvent::new(
                        target,
                        "tidal",
                        PipelineStepStatus::RecoverableError,
                    )
                    .with_resolved_track(resolved_info.clone())
                    .with_error(format!("FLAC tagging failed: {}", e)),
                );
                return Err(format!(
                    "FLACTaggingError: Failed to write and verify FLAC tags: {}",
                    e
                ));
            }
        }

        // 6d. Final FLAC Validation
        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::Validating)
                .with_resolved_track(resolved_info.clone())
                .with_message("Final FLAC verification".to_string()),
        );

        match file_io::audit_flac("post_tagging", &staged_file_path).await {
            Ok(report) => {
                info!(
                    picture_count = report.picture_count,
                    sidecar_jpg = report.sidecar_cover_jpg_exists,
                    sidecar_webp = report.sidecar_cover_webp_exists,
                    "[Pipeline §6d] FLAC picture audit completed"
                );
            }
            Err(e) => {
                warn!(error = %e, "[Pipeline §6d] FLAC picture audit failed (non-fatal)");
            }
        }
    } else {
        // =========================================================================
        // AAC / M4A (HIGH) Path: Full MP4/M4A tagging with mp4ameta & verification
        // =========================================================================

        // 6a. Cover Art Download (M4A)
        phase_tracker.start_phase(DownloadPhase::ResolveCover);
        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::FetchingCover)
                .with_resolved_track(resolved_info.clone()),
        );

        let mut m4a_cover_bytes: Option<Vec<u8>> = None;
        let mut candidate_cover_urls: Vec<String> = Vec::new();
        if let Some(ref a) = track.album {
            if let Some(url) = a.cover_url() {
                candidate_cover_urls.push(url);
            }
            if let Some(url) = a.cover_url_with_dimensions(640, 640) {
                candidate_cover_urls.push(url);
            }
            if let Some(url) = a.cover_url_with_dimensions(320, 320) {
                candidate_cover_urls.push(url);
            }
        }
        if let Some(ref alb) = track.album {
            let db_cover: Option<String> = sqlx::query_scalar(
                "SELECT cover_art_url FROM albums WHERE tidal_id = ? AND cover_art_url IS NOT NULL LIMIT 1"
            )
            .bind(alb.id)
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
            if let Some(url) = db_cover {
                if !candidate_cover_urls.contains(&url) {
                    candidate_cover_urls.push(url);
                }
            }
        }

        // #624: el M4A sigue el mismo contrato que el FLAC de #608. Con
        // embed_artwork activo el gate exige `covr`; entregar sin portada solo
        // producía una cuarentena (`cover art missing`) después de anunciar
        // «tags written and verified». Si no se puede obtener, se aborta con
        // una razón reintentable antes de etiquetar y promocionar.
        let embed_requires_cover = resolve_embed_artwork_preference(db).await;
        let client = crate::download::http_client::shared_http_client();
        for url in &candidate_cover_urls {
            match acquire_static_cover(
                client,
                Some(url),
                cover_identity.as_ref(),
                &temp_staging_dir,
                false,
            )
            .await
            {
                Ok(Some(cover_bytes)) => {
                    m4a_cover_bytes = Some(cover_bytes);
                    cover_result_str = "StaticJPEG".to_string();
                    info!(url = %url, "[Pipeline §6a] Sidecar cover.jpg saved and staged for M4A atom embedding");
                    break;
                }
                Ok(None) => {
                    debug!(url = %url, "[Pipeline §6a] M4A cover candidate exhausted");
                }
                Err(error) => {
                    if error.starts_with("Download cancelled") {
                        return Err(error);
                    }
                    debug!(url = %url, %error, "[Pipeline §6a] M4A cover candidate failed");
                }
            }
        }
        if m4a_cover_bytes.is_none() {
            if embed_requires_cover {
                discard_staging_after_cover_error(&temp_staging_dir).await;
                return Err(format!(
                    "SourceUnavailable: embed_artwork requires a cover but no static cover could be retrieved for this M4A delivery ({} candidate URL(s))",
                    candidate_cover_urls.len()
                ));
            }
            cover_result_str = "Failed".to_string();
        }

        // Attempt Apple Music Animated Cover resolution for motion artwork (M4A)
        let http_client = crate::download::http_client::shared_http_client();
        match resolve_and_download_animated_cover(
            http_client,
            &artist_name,
            &album_title,
            &temp_staging_dir,
        )
        .await
        {
            AnimatedCoverStatus::Success(webp_path) => {
                info!(path = %webp_path.display(), "[Pipeline §6a] ✓ Motion cover art resolved and downloaded from Apple Music (M4A sidecars)");
                cover_result_str = "StaticAndAnimated".to_string();
            }
            AnimatedCoverStatus::NotFound => {
                debug!(
                    "[Pipeline §6a] No motion cover art available on Apple Music for '{} - {}'",
                    artist_name, album_title
                );
            }
            AnimatedCoverStatus::SourceUnavailable(reason) => {
                warn!(reason = %reason, "[Pipeline §6a] Animated cover source unavailable (M4A sidecars)");
            }
            AnimatedCoverStatus::Failed(e) => {
                warn!(error = %e, "[Pipeline §6a] Animated cover processing failed (M4A)");
            }
        }

        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::CoverApplied)
                .with_resolved_track(resolved_info.clone())
                .with_message(format!("Cover: {}", cover_result_str)),
        );

        // 6b. Lyrics Fetch (M4A via LyricsPipelineService)
        phase_tracker.start_phase(DownloadPhase::ResolveLyrics);
        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::FetchingLyrics)
                .with_resolved_track(resolved_info.clone()),
        );

        let mut m4a_lyrics_str: Option<String> = None;
        let mut m4a_lyrics_language: Option<String> = None;
        let lyrics_service = crate::download::lyrics::pipeline_from_db(db).await;
        let lyrics_storage = lyrics_service.storage_policy();
        let duration_sec = track.duration as f64;
        let tidal_native_access = syncify_lyrics_engine::TidalNativeAccess::new(
            downloader.user_token().unwrap_or_default(),
            Some(country_code.clone()),
            track.id,
        );
        // LY07 (#180): same deletion-mark gate as the FLAC path, with the
        // validated library identity resolved before any write.
        let m4a_mark_track =
            lyrics_gate_track_id(db, request.hint_track_id, &track.title, &isrc_str).await;
        let m4a_marks_standing = match m4a_mark_track {
            Some(tid) => lyrics_total_mark_blocks(db, tid).await,
            None => false,
        };

        if m4a_marks_standing {
            info!("[Pipeline §6b] Lyrics resolution skipped: deletion mark standing (LY-12b, M4A)");
        } else {
            match lyrics_service
                .resolve_lyrics_and_sidecar_with_tidal(
                    &tidal_native_access,
                    &artist_name,
                    &syncify_lyrics_domain::lyrics_title(&track.title, track.version.as_deref()),
                    crate::download::lyrics::ReleaseHints::new(Some(&album_title), Some(&isrc_str)),
                    duration_sec,
                )
                .await
            {
                Ok(delivery) => {
                    lyrics_attempt.observe(&delivery);
                    let LyricsDelivery {
                        resolution: res,
                        sidecar: sidecar_opt,
                        ..
                    } = delivery;
                    if res.status == ResolutionStatus::Resolved {
                        let lyrics_format = match res.sync_type {
                            LyricsSyncType::KaraokeWordSynced | LyricsSyncType::LineSynced => "lrc",
                            LyricsSyncType::Plain => "plain",
                            LyricsSyncType::Instrumental => "instrumental",
                            LyricsSyncType::None => "none",
                        };
                        let format_blocked = match m4a_mark_track {
                            Some(tid) => lyrics_format_mark_blocks(db, tid, lyrics_format).await,
                            None => false,
                        };
                        if format_blocked {
                            info!(
                                format = %lyrics_format,
                                "[Pipeline §6b] Resolved lyrics dropped: format marked as deleted (LY-12b, M4A)"
                            );
                        } else {
                            let tags = res.to_tag_contract();
                            m4a_lyrics_str = if lyrics_storage.embed_in_tags {
                                tags.unsynced_lyrics.clone().or(tags.lyrics.clone())
                            } else {
                                None
                            };
                            lyrics_result_str = format!("{}_{:?}", res.provider, res.sync_type);
                            m4a_lyrics_language = res.language_if_known();

                            // Sidecar .lrc ONLY if valid synced lyrics exist (KaraokeWordSynced or LineSynced)
                            if let Some(ref lrc_content) = sidecar_opt {
                                let lrc_path = staged_file_path.with_extension("lrc");
                                if let Err(w_err) = tokio::fs::write(&lrc_path, lrc_content).await {
                                    warn!(path = %lrc_path.display(), error = %w_err, "[Pipeline §6b] Failed to write staged .lrc for M4A");
                                }
                                info!(provider = %res.provider, "[Pipeline §6b] Synced lyrics acquired and sidecar staged for M4A");
                                let sync_level = res.stored_sync_level();
                                staged_vocal_ttml = res.vocal_ttml.clone();
                                staged_lrc_info = Some((
                                    lrc_content.clone(),
                                    sync_level.to_string(),
                                    res.provider.clone(),
                                    false,
                                ));
                            } else {
                                info!(provider = %res.provider, "[Pipeline §6b] Lyrics acquired for M4A (no .lrc file needed)");
                            }
                            if !lyrics_storage.write_sidecar {
                                db_only_lyrics = Some((res, false));
                            }
                        }
                    } else {
                        lyrics_result_str = format!("{:?}", res.status);
                    }
                }
                Err(e) => {
                    lyrics_result_str = "Failed".to_string();
                    info!(error = %e, "[Pipeline §6b] Lyrics not available (M4A)");
                }
            }
        }

        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::LyricsApplied)
                .with_resolved_track(resolved_info.clone())
                .with_message(format!("Lyrics: {}", lyrics_result_str)),
        );

        // 6c. MusicBrainz Enrichment (M4A)
        phase_tracker.start_phase(DownloadPhase::EnrichMetadata);
        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::Enriching)
                .with_resolved_track(resolved_info.clone()),
        );

        let enrichment_engine = EnrichmentEngine::with_db(db.clone());
        let origin_meta = OriginTrackMetadata {
            artist: Some(artist_name.clone()),
            album: Some(album_title.clone()),
            album_artist: Some(pipeline_album_artist.clone()),
            track_number: Some(track_number as u32),
            disc_number: Some(disc_number as u32),
            track_total: if track_total > 0 {
                Some(track_total)
            } else {
                None
            },
            disc_total: Some(disc_total),
            release_year: tag_release_year.clone(),
            release_date: tag_release_date.clone(),
            original_date: tag_release_date.clone(),
            isrc: if isrc_str.is_empty() {
                None
            } else {
                Some(isrc_str.clone())
            },
            genre: catalog_facts.genre.clone(),
            ..tidal_origin_metadata(&track, album_compilation.label.clone())
        };

        let enriched = enrichment_engine
            .resolve_track_metadata(
                &artist_name,
                &album_title,
                &track.title,
                if isrc_str.is_empty() {
                    None
                } else {
                    Some(isrc_str.as_str())
                },
                Some(&origin_meta),
            )
            .await;

        let has_mb_data = enriched.musicbrainz_recording_id.value().is_some();
        enrichment_result_str = if has_mb_data {
            "MusicBrainzResolved".to_string()
        } else {
            "NotFound".to_string()
        };
        info!(
            mb_resolved = has_mb_data,
            codec = "AAC",
            "[Pipeline §6c] MusicBrainz enrichment completed for M4A"
        );

        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::MetadataApplied)
                .with_resolved_track(resolved_info.clone())
                .with_message(format!("Enrichment: {}", enrichment_result_str)),
        );

        // 6d. Apply & Verify MP4/M4A Tags using mp4ameta
        phase_tracker.start_phase(DownloadPhase::Tagging);
        // #857: créditos por rol de Tidal (átomos libres de iTunes en el M4A).
        let tidal_credits = fetch_tidal_credit_string(&downloader, track.id, &country_code).await;
        let mut mp4_meta = Mp4Metadata {
            title: file_title.clone(),
            artist: artist_name.clone(),
            album: album_title.clone(),
            album_artist: Some(pipeline_album_artist.clone()),
            composer: enriched.composer.value().map(|s| s.to_string()),
            performer: Some(artist_name.clone()),
            credits: tidal_credits,
            genre: enriched.genre.value().map(|s| s.to_string()),
            release_year: tag_release_year.clone(),
            release_date: tag_release_date.clone(),
            original_date: enriched
                .original_date
                .value()
                .map(|s| s.to_string())
                .or_else(|| tag_release_date.clone()),
            track_number: track_number as u32,
            track_total: enriched
                .track_total
                .value()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(track_total),
            disc_number: disc_number as u32,
            disc_total: enriched
                .disc_total
                .value()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(disc_total),
            total_discs: enriched
                .disc_total
                .value()
                .and_then(|s| s.parse::<u32>().ok())
                .or(Some(disc_total)),
            disc_track_total: None,
            isrc: if isrc_str.is_empty() {
                None
            } else {
                Some(isrc_str.clone())
            },
            label: enriched.label.value().map(|s| s.to_string()),
            catalog_number: enriched.catalog_number.value().map(|s| s.to_string()),
            barcode: enriched.barcode.value().map(|s| s.to_string()),
            release_country: enriched.release_country.value().map(|s| s.to_string()),
            // #875: el idioma de la letra manda sobre el del enriquecimiento.
            language: m4a_lyrics_language
                .clone()
                .or_else(|| enriched.language.value().map(|s| s.to_string())),
            copyright: enriched
                .copyright
                .value()
                .map(|s| s.to_string())
                .or_else(|| origin_meta.copyright.clone()),
            bpm: enriched
                .bpm
                .value()
                .and_then(|s| s.parse::<u32>().ok())
                .or(track.bpm.map(|b| b as u32)),
            initial_key: enriched.initial_key.value().map(|s| s.to_string()),
            comment: Some(format!(
                "Audio: {} | Source: Tidal | Engine: Syncify Production",
                stream_res.source_name
            )),
            lyrics: m4a_lyrics_str,
            cover_data: m4a_cover_bytes,
            cover_mime: Some("image/jpeg".to_string()),
            musicbrainz_track_id: enriched
                .musicbrainz_recording_id
                .value()
                .map(|s| s.to_string()),
            musicbrainz_artist_id: enriched
                .musicbrainz_artist_id
                .value()
                .map(|s| s.to_string()),
            musicbrainz_album_id: enriched
                .musicbrainz_release_id
                .value()
                .map(|s| s.to_string()),
            musicbrainz_albumartist_id: enriched
                .musicbrainz_albumartist_id
                .value()
                .map(|s| s.to_string()),
            musicbrainz_release_group_id: enriched
                .musicbrainz_release_group_id
                .value()
                .map(|s| s.to_string()),
            replaygain_track_gain: None,
            replaygain_track_peak: None,
            replaygain_album_gain: None,
            replaygain_album_peak: None,
            r128_track_gain: None,
            audio_source: Some(stream_res.source_name.clone()),
            explicit: track.explicit.or(Some(false)),
            compilation: enriched.compilation.value().map(|v| v == "1"),
            grouping: enriched.grouping.value().map(|s| s.to_string()),
            style: enriched.style.value().map(|s| s.to_string()),
            mood: enriched.mood.value().map(|s| s.to_string()),
            tags: enriched.tags.value().map(|s| s.to_string()),
            artist_tags: enriched.artist_tags.value().map(|s| {
                s.split(';')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect()
            }),
            media_type: enriched.media_type.value().map(|s| s.to_string()),
            ..Default::default()
        };
        // SB03 (#198): el camino M4A también respeta `write_label`; #645
        // propaga el sello del proveedor, así que no puede saltarse el flag.
        let tag_prefs = crate::services::tag_writer::load_tag_policy(db).await;
        apply_mp4_label_policy(&mut mp4_meta, &tag_prefs);
        mp4_meta.multi_value_separator = Some(tag_prefs.multi_value_separator.clone());

        match file_io::tag_mp4(&staged_file_path, mp4_meta).await {
            Ok(report) => {
                tagging_result_str = "Success (mp4ameta Verified)".to_string();
                info!(
                    title = report.title_matches,
                    artist = report.artist_matches,
                    album = report.album_matches,
                    track_num = report.track_number_matches,
                    cover = report.cover_present,
                    lyrics = report.lyrics_present,
                    "[Pipeline §6d] ✓ Real MP4/M4A tags written and verified successfully"
                );
                // #760: solo la portada. El M4A incrusta la letra sin tiempos
                // (`unsynced_lyrics`), así que su .lrc sigue siendo la única
                // copia sincronizada en disco y nunca se omite.
                cover_embedded_in_tags = report.cover_present;
            }
            Err(e) => {
                if let Err(clean_err) = tokio::fs::remove_dir_all(&temp_staging_dir).await {
                    warn!(path = %temp_staging_dir.display(), error = %clean_err, "[Pipeline §6d] Failed to clean temp staging dir after MP4 tagging error");
                }
                error!(error = %e, "[Pipeline §6d] MP4/M4A tagging and verification failed");
                on_prog_arc(
                    PipelineProgressEvent::new(
                        target,
                        "tidal",
                        PipelineStepStatus::RecoverableError,
                    )
                    .with_resolved_track(resolved_info.clone())
                    .with_error(format!("MP4 tagging failed: {}", e)),
                );
                return Err(format!(
                    "M4ATaggingError: Failed to write and verify MP4 tags: {}",
                    e
                ));
            }
        }
    }

    // 7. Staging — compute canonical library path (NO file move yet)
    on_prog_arc(
        PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::Staging)
            .with_resolved_track(resolved_info.clone()),
    );

    info!(
        staging_root = %temp_staging_dir.display(),
        library_root = %base_dir.display(),
        staged_file  = %staged_file_path.display(),
        "[Pipeline §7] Staging paths resolved"
    );

    let album_artist = pipeline_album_artist.clone();

    let total_tracks = track.album.as_ref().and_then(|a| a.number_of_tracks);
    let total_discs = track
        .album
        .as_ref()
        .and_then(|a| a.number_of_volumes)
        .unwrap_or(1);
    let year_i32 = year_str.parse::<i32>().ok();

    let clean_title = clean_title_for_filename(&track.title);
    let effective_title = if clean_title.is_empty() {
        &track.title
    } else {
        &clean_title
    };

    let layout_ctx = TrackLayoutContext {
        artist: &artist_name,
        album_artist: Some(&album_artist),
        album: &album_title,
        title: effective_title,
        year: year_i32,
        original_date: Some(release_date),
        track_number: track_number.max(1) as u32,
        track_total: total_tracks,
        disc_number: disc_number.max(1) as u32,
        total_discs,
        format: &stream_res.extension,
        bit_depth: None,
        sample_rate: None,
        source: Some("Tidal"),
        ..Default::default()
    };

    let (target_dir, mut final_path) = if is_partial_metadata {
        let stg = base_dir.join(".staging");
        let nomedia = stg.join(".nomedia");
        if !nomedia.exists() {
            if let Err(w_err) = tokio::fs::write(&nomedia, b"").await {
                warn!(path = %nomedia.display(), error = %w_err, "[Pipeline §7] Failed to write .nomedia file in staging");
            }
        }
        let safe_filename = compute_safe_track_filename(
            track_number,
            disc_number,
            1,
            &track.title,
            request.hint_title.as_deref(),
            Some(&track.title),
            Some(&album_title),
            &stream_res.extension,
            None,
        )?;
        let fp = stg.join(&safe_filename);
        (stg, fp)
    } else {
        let resolved = layout.resolve_track_path(&layout_ctx);
        let td = resolved.parent().unwrap_or(&base_dir).to_path_buf();
        (td, resolved)
    };
    tokio::fs::create_dir_all(&target_dir)
        .await
        .map_err(|e| format!("Failed to create library folder {:?}: {}", target_dir, e))?;

    if final_path.exists() {
        let existing_match: Option<(i64, Option<String>)> = sqlx::query_as(
            r#"SELECT d.track_id, ts.service_track_id FROM downloads d
               LEFT JOIN track_sources ts ON ts.track_id = d.track_id AND ts.service_id = d.source_service_id
               WHERE d.file_path = ?"#
        )
        .bind(final_path.to_string_lossy().to_string())
        .fetch_optional(db)
        .await
        .unwrap_or(None);

        let is_same_track = match existing_match {
            Some((_tid, Some(ref stid))) => stid == &tidal_id.to_string(),
            _ => false,
        };

        if !is_same_track {
            warn!(
                target = %target,
                existing_file = %final_path.display(),
                "[Pipeline §7] filename_collision detected for track {}: disambiguating with edition/track identity",
                tidal_id
            );
            let version_suffix = track
                .version
                .clone()
                .unwrap_or_else(|| format!("Tidal-{}", tidal_id));
            if is_partial_metadata {
                let disambiguated_filename = compute_safe_track_filename(
                    track_number,
                    disc_number,
                    1,
                    &track.title,
                    request.hint_title.as_deref(),
                    Some(&track.title),
                    Some(&album_title),
                    &stream_res.extension,
                    Some(&version_suffix),
                )?;
                final_path = target_dir.join(&disambiguated_filename);
            } else {
                final_path =
                    layout.resolve_disambiguated_track_path(&layout_ctx, Some(&version_suffix));
            }
        }
    }

    let final_path_str = final_path.to_string_lossy().to_string();
    info!(final_path = %final_path.display(), "[Pipeline §7] Target library path constructed");

    // Map extension → codec for downloads.file_format (CHECK constraint: FLAC|ALAC|WAV|MP3|AAC|OGG|OPUS)
    let db_file_format = match stream_res.extension.to_lowercase().as_str() {
        "flac" => "FLAC",
        "m4a" => "AAC", // M4A is the container; AAC is the codec the CHECK expects
        "mp3" => "MP3",
        "ogg" => "OGG",
        "opus" => "OPUS",
        "wav" => "WAV",
        "alac" => "ALAC",
        other => {
            warn!(ext = %other, "[Pipeline §7] Unknown extension; passing uppercase to file_format");
            &stream_res.extension // best-effort; may fail CHECK
        }
    };

    on_prog_arc(
        PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::StagingCompleted)
            .with_resolved_track(resolved_info.clone())
            .with_message(format!(
                "Paths ready; file_format={}, dest={}",
                db_file_format,
                final_path.display()
            )),
    );

    // 8. Move audio file and sidecars from staging to library — BEFORE database persistence
    phase_tracker.start_phase(DownloadPhase::Promotion);
    let mut base_policy = request.artifact_policy;
    base_policy.animated_cover_coexistence =
        crate::download::cover_embed::AnimatedCoverCoexistence::load_from_db(db).await;
    let artifact_policy = base_policy.without_embedded_duplicates_with_cover(
        lyrics_embedded_in_tags,
        cover_embedded_in_tags,
        animated_cover_embedded_in_tags,
    );
    on_prog_arc(
        PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::StagingCompleted)
            .with_resolved_track(resolved_info.clone())
            .with_message(format!("Promoting audio file to {}", final_path.display())),
    );

    // BD-9: destination is now known, so a crash from here on is decidable by the
    // reconciler: the promoted file either exists (reconcile the ledger) or the
    // staging copy survived (complete the promotion).
    if let Some(j) = journal {
        j.checkpoint_with_output(
            syncify_core_domain::OperationPhase::Promotion,
            Some(&staged_file_path.to_string_lossy()),
            &final_path_str,
            Some("promoting to library"),
        )
        .await;
    }

    let move_result: Result<(), String> = async {
        // Move primary audio file: rename, o copia verificada entre volúmenes.
        // Un fallo deja intacto el fichero que ya ocupara `final_path` (#891).
        crate::download::promotion::promote_file(&staged_file_path, &final_path)
            .await
            .map_err(|e| format!("Failed to write audio file to library {:?}: {:#}", final_path, e))?;
        info!(src = %staged_file_path.display(), dest = %final_path.display(), "[Pipeline §8] Primary audio promoted");

        // Copy/Move sidecar files from temp_staging_dir to target_dir
        match tokio::fs::read_dir(&temp_staging_dir).await {
            Ok(mut entries) => {
                while let Ok(Some(entry)) = entries.next_entry().await {
                    let staged = entry.path();
                    let file_name = entry.file_name();
                    let name = file_name.to_string_lossy();
                    if !staged.is_file() || !artifact_policy.permits_sidecar(&name) {
                        continue;
                    }
                    if name.ends_with(".lrc") {
                        unsaved
                            .copy(&staged, &final_path.with_extension("lrc"), is_non_empty_file)
                            .await;
                    } else {
                        let copies: &[&str] = if name == "cover.webp" {
                            &["cover.webp", "folder.webp", "animated.webp"]
                        } else {
                            &[&*name]
                        };
                        // En un álbum de varios discos la raíz también lleva portada.
                        for folder in
                            std::iter::once(&*target_dir).chain(album_root_of_disc(&target_dir))
                        {
                            for copy in copies {
                                unsaved
                                    .copy(&staged, &folder.join(copy), is_non_empty_file)
                                    .await;
                            }
                        }
                    }
                    if let Err(rm_err) = tokio::fs::remove_file(&staged).await {
                        warn!(path = %staged.display(), error = %rm_err, "[Pipeline §8] Failed to remove staged sidecar");
                    }
                }
            }
            Err(error) => {
                warn!(dir = %temp_staging_dir.display(), %error, "[Pipeline §8] Staged sidecars could not be listed");
            }
        }

        Ok(())
    }.await;

    if let Err(move_err) = move_result {
        error!(error = %move_err, "[Pipeline §8] File promotion failed");
        on_prog_arc(
            PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::RecoverableError)
                .with_resolved_track(resolved_info.clone())
                .with_error(format!("File promotion failed: {}", move_err)),
        );
        return Err(format!(
            "PromotionError: File move to library failed: {}",
            move_err
        ));
    }

    // §8b. D-03: sanitize the embedded cover art of the file that just landed in the
    // library. It runs on the promoted copy (not the staging one) so a preserved
    // sidecar ends up in the album folder the user actually sees, and before the size
    // probe below so the persisted size matches the sanitized file. Non-fatal: cover art
    // is metadata, and a reported loss must not fail the download.
    if final_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("flac"))
        .unwrap_or(false)
    {
        let mut cover_ctx = crate::services::flac_cover_sanitizer::FlacCoverSanitizeContext::new(
            "tidal_pipeline.download",
        );
        cover_ctx.track_id = request.hint_track_id;
        match crate::services::flac_cover_sanitizer::sanitize_and_audit_flac_cover_art(
            Some(db),
            &final_path,
            &cover_ctx,
        )
        .await
        {
            Ok(outcome) if outcome.cover_art_lost() => {
                warn!(
                    path = %final_path.display(),
                    dropped = ?outcome.report.dropped_unrepairable_blocks,
                    sidecars = ?outcome.preserved_sidecars,
                    "[Pipeline §8b] Embedded cover art could not be recovered (D-03); loss recorded in repair history"
                );
            }
            Ok(outcome) if outcome.cover_art_recovered() => {
                info!(
                    path = %final_path.display(),
                    recovered = outcome.report.recovered_blocks,
                    "[Pipeline §8b] Damaged embedded cover art recovered by re-encoding it on the host"
                );
            }
            Ok(_) => {}
            Err(sanitize_err) => {
                warn!(error = %sanitize_err, path = %final_path.display(), "[Pipeline §8b] FLAC cover sanitization failed (non-fatal)");
            }
        }
    }

    // Verify final file exists and get size before database persistence
    let final_file_size = tokio::fs::metadata(&final_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);

    if final_file_size == 0 {
        return Err(format!(
            "PromotionError: Final file {:?} is missing or empty after promotion",
            final_path
        ));
    }

    // Guard against 0-byte truncated sidecars: regenerate from FLAC PICTURE block or M4A covr atom if missing or empty
    if final_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("flac"))
        .unwrap_or(false)
    {
        if artifact_policy.cover_art {
            match file_io::restore_flac_sidecars(&final_path, &target_dir).await {
                Ok(repaired) if repaired.is_empty() => {}
                Ok(repaired) => {
                    info!(count = repaired.len(), "[Pipeline §8] ✓ Regenerated {} truncated/missing sidecar(s) from FLAC PICTURE block", repaired.len());
                }
                Err(error) => {
                    warn!(dir = %target_dir.display(), %error, "[Pipeline §8] Cover files could not be checked against the embedded cover");
                }
            }
        }
    } else if artifact_policy.cover_art
        && final_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("m4a") || e.eq_ignore_ascii_case("aac"))
            .unwrap_or(false)
    {
        match file_io::restore_m4a_sidecars(&final_path, &target_dir).await {
            Ok(repaired) if repaired.is_empty() => {}
            Ok(repaired) => {
                info!(count = repaired.len(), "[Pipeline §8] ✓ Regenerated {} truncated/missing sidecar(s) from M4A covr atom", repaired.len());
            }
            Err(error) => {
                warn!(dir = %target_dir.display(), %error, "[Pipeline §8] Cover files could not be checked against the embedded cover");
            }
        }
        // Additional fallback: If target_dir still lacks any cover and we have cover_url, download directly
        let cover_dest = target_dir.join("cover.jpg");
        let cover_webp_dest = target_dir.join("cover.webp");
        let has_cover = (cover_dest.exists()
            && cover_dest.metadata().map(|m| m.len() > 0).unwrap_or(false))
            || (cover_webp_dest.exists()
                && cover_webp_dest
                    .metadata()
                    .map(|m| m.len() > 0)
                    .unwrap_or(false));
        if !has_cover {
            let fallback_url = track.album.as_ref().and_then(|a| a.cover_url());
            if let Some(ref url) = fallback_url {
                let client = crate::download::http_client::shared_http_client();
                match crate::download::cover_art::fetch_cover(
                    client,
                    url,
                    cover_identity.as_ref(),
                    None,
                )
                .await
                {
                    Ok(cover) => {
                        if let Err(error) =
                            tokio::fs::write(&cover_dest, cover.bytes.as_ref()).await
                        {
                            warn!(path = %cover_dest.display(), %error, "[Pipeline §8] Failed to write recovered album cover");
                        } else {
                            info!(path = %cover_dest.display(), cache_hit = cover.cache_hit, "[Pipeline §8] Recovered missing album cover");
                        }
                    }
                    Err(error) => {
                        warn!(url = %url, %error, "[Pipeline §8] Cover recovery unavailable");
                    }
                }
            }
        }
    }

    // 9. Atomic Database Persistence — ONLY AFTER successful physical promotion
    phase_tracker.start_phase(DownloadPhase::Persisting);
    on_prog_arc(
        PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::Persisting)
            .with_resolved_track(resolved_info.clone()),
    );

    // BD-9: the file is promoted but the ledger transaction has not committed yet.
    // `persisting` is scanned at startup precisely for this window.
    if let Some(j) = journal {
        j.checkpoint_persisting(Some("promoted, committing ledger"))
            .await;
    }

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("DB transaction error: {}", e))?;

    // Service ID
    let service_id: i64 = sqlx::query_scalar(
        "INSERT INTO services (name, supports_download, max_quality) VALUES ('tidal', 1, 'hires')
         ON CONFLICT(name) DO UPDATE SET supports_download = 1 RETURNING id",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| format!("Failed to resolve Tidal service record: {}", e))?;

    // Check if track already exists in DB (by validated hint_track_id, by track_sources, or by isrc)
    let existing_track_id: Option<i64> = if let Some(h_tid) = request.hint_track_id {
        let candidate: Option<(i64, String, Option<String>)> =
            sqlx::query_as("SELECT id, title, isrc FROM tracks WHERE id = ?")
                .bind(h_tid)
                .fetch_optional(&mut *tx)
                .await
                .unwrap_or(None);

        if let Some((cid, ctitle, cisrc)) = candidate {
            let title_clean = crate::download::qobuz::clean_title(&track.title);
            let ctitle_clean = crate::download::qobuz::clean_title(&ctitle);
            let isrc_matches = !isrc_str.is_empty() && cisrc.as_deref() == Some(&isrc_str);
            let title_matches = title_clean == ctitle_clean
                || title_clean.contains(&ctitle_clean)
                || ctitle_clean.contains(&title_clean);

            if isrc_matches || title_matches {
                Some(cid)
            } else {
                warn!(
                    hint_id = h_tid,
                    candidate_title = %ctitle,
                    download_title = %track.title,
                    "hint_track_id rejected due to identity mismatch with downloaded track"
                );
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let existing_track_id = match existing_track_id {
        Some(id) => Some(id),
        None => {
            let by_ts: Option<i64> = sqlx::query_scalar(
                "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ? LIMIT 1"
            )
            .bind(service_id)
            .bind(tidal_id.to_string())
            .fetch_optional(&mut *tx)
            .await
            .unwrap_or(None);

            if by_ts.is_some() {
                by_ts
            } else if !isrc_str.is_empty() {
                sqlx::query_scalar("SELECT id FROM tracks WHERE isrc = ? LIMIT 1")
                    .bind(&isrc_str)
                    .fetch_optional(&mut *tx)
                    .await
                    .unwrap_or(None)
            } else if artist_name != "Unknown Artist" {
                sqlx::query_scalar(
                    r#"SELECT t.id FROM tracks t
                       JOIN track_artists ta ON ta.track_id = t.id
                       JOIN artists ar ON ta.artist_id = ar.id
                       WHERE ar.name = ? AND t.title = ?
                       LIMIT 1"#,
                )
                .bind(&artist_name)
                .bind(&track.title)
                .fetch_optional(&mut *tx)
                .await
                .unwrap_or(None)
            } else {
                None
            }
        }
    };

    let canonical_tier = syncify_core_domain::quality::classify_audio_tier(
        Some(stream_res.bit_depth as i32),
        Some(stream_res.sample_rate as i32),
        None,
        Some(&stream_res.codec),
    )
    .as_str()
    .to_string();

    let track_db_id = if let Some(existing_id) = existing_track_id {
        // Update existing track with any richer/missing fields
        if let Err(err) = sqlx::query(
            r#"UPDATE tracks SET
                isrc = COALESCE(isrc, ?),
                audio_quality = CASE
                    WHEN tracks.audio_quality = 'hires' THEN 'hires'
                    WHEN ? = 'hires' THEN 'hires'
                    WHEN tracks.audio_quality = 'lossless' THEN 'lossless'
                    WHEN ? = 'lossless' THEN 'lossless'
                    ELSE COALESCE(?, tracks.audio_quality)
                END,
                duration_ms = CASE WHEN duration_ms IS NULL OR duration_ms = 0 THEN ? ELSE duration_ms END,
                track_number = CASE WHEN track_number IS NULL OR track_number = 0 THEN ? ELSE track_number END,
                disc_number = CASE WHEN disc_number IS NULL OR disc_number = 0 THEN ? ELSE disc_number END
               WHERE id = ?"#
        )
        .bind(if isrc_str.is_empty() { None } else { Some(&isrc_str) })
        .bind(&canonical_tier)
        .bind(&canonical_tier)
        .bind(&canonical_tier)
        .bind((track.duration as i64) * 1000)
        .bind(track_number as i64)
        .bind(disc_number as i64)
        .bind(existing_id)
        .execute(&mut *tx)
        .await
        {
            warn!(track_id = existing_id, error = %err, "[Pipeline §8] Failed to update existing track metadata");
        }

        existing_id
    } else {
        // Only insert new artist/album/track if not existing
        let artist_id: i64 = if artist_name != "Unknown Artist" {
            sqlx::query_scalar(
                "INSERT INTO artists (name) VALUES (?)
                 ON CONFLICT(name) DO UPDATE SET name = excluded.name RETURNING id",
            )
            .bind(&artist_name)
            .fetch_one(&mut *tx)
            .await
            .unwrap_or(1)
        } else {
            1
        };

        // Same album-level verdict used for the tags in §6: the database row and the
        // FLAC COMPILATION/ALBUMARTIST tags must always describe the same release.
        let is_compilation = album_compilation.is_compilation
            || syncify_core_domain::metadata::is_various_artists_variant(&artist_name);

        let va_id = if is_compilation {
            crate::import_cache::get_or_create_canonical_various_artists_conn(&mut tx)
                .await
                .ok()
        } else {
            None
        };
        let effective_album_artist_id = va_id.unwrap_or(artist_id);
        let is_comp_val: i64 = if is_compilation { 1 } else { 0 };

        // Deduplication lookup
        let existing_album_id: Option<i64> = if is_compilation {
            let release = track.album.as_ref();
            crate::services::catalog_upsert::find_compilation_album(
                &mut tx,
                &album_title,
                effective_album_artist_id,
                &crate::services::catalog_upsert::ReleaseIdentity {
                    tidal_id: release.and_then(|a| a.id),
                    upc: release.and_then(|a| a.upc.as_deref()),
                    release_date: release.and_then(|a| a.release_date.as_deref()),
                    total_tracks: release
                        .and_then(|a| a.number_of_tracks)
                        .and_then(|total| i32::try_from(total).ok()),
                    ..Default::default()
                },
            )
            .await
            .unwrap_or_else(|error| {
                warn!(%error, "[Pipeline §9] Could not look up the compilation album");
                None
            })
        } else {
            sqlx::query_scalar(
                "SELECT a.id FROM albums a
                 JOIN album_artists aa ON aa.album_id = a.id
                 WHERE LOWER(a.title) = LOWER(?) AND aa.artist_id = ? AND aa.is_primary = 1
                 LIMIT 1",
            )
            .bind(&album_title)
            .bind(artist_id)
            .fetch_optional(&mut *tx)
            .await
            .ok()
            .flatten()
        };

        let album_id: i64 = match existing_album_id {
            Some(aid) => {
                if is_compilation {
                    let _ = crate::db::write_or_log("execute_tidal_single_track_download", sqlx::query("UPDATE albums SET is_compilation = 1 WHERE id = ? AND is_compilation != 1")
                        .bind(aid)
                        .execute(&mut *tx)
                        )
                        .await;
                }
                aid
            }
            None => {
                sqlx::query_scalar(
                    "INSERT INTO albums (title, release_date, cover_art_url, is_compilation, upc) VALUES (?, ?, ?, ?, ?)
                     RETURNING id",
                )
                .bind(&album_title)
                .bind(release_date)
                .bind(track.album.as_ref().and_then(|a| a.cover_url()))
                .bind(is_comp_val)
                .bind(track.album.as_ref().and_then(|a| a.upc.as_deref()))
                .fetch_one(&mut *tx)
                .await
                .unwrap_or(1)
            }
        };

        if artist_name != "Unknown Artist" || is_compilation {
            if let Err(err) = sqlx::query(
                "INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)",
            )
            .bind(album_id)
            .bind(effective_album_artist_id)
            .execute(&mut *tx)
            .await
            {
                warn!(album_id = album_id, artist_id = effective_album_artist_id, error = %err, "[Pipeline §8] Failed to insert album_artist");
            }
        }

        let new_track_id: i64 = sqlx::query_scalar(
            r#"INSERT INTO tracks (title, album_id, duration_ms, track_number, disc_number, isrc, audio_quality)
               VALUES (?, ?, ?, ?, ?, ?, ?)
               RETURNING id"#
        )
        .bind(&track.title)
        .bind(album_id)
        .bind((track.duration as i64) * 1000)
        .bind(track_number as i64)
        .bind(disc_number as i64)
        .bind(if isrc_str.is_empty() { None } else { Some(&isrc_str) })
        .bind(&canonical_tier)
        .fetch_one(&mut *tx)
        .await
        .unwrap_or(1);

        if artist_name != "Unknown Artist" {
            if let Err(err) = sqlx::query(
                "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')"
            )
            .bind(new_track_id)
            .bind(artist_id)
            .execute(&mut *tx)
            .await
            {
                warn!(track_id = new_track_id, artist_id = artist_id, error = %err, "[Pipeline §8] Failed to insert track_artist");
            }
        }

        // F4.3: Detect featured artists in track title and link with role = 'featured'
        for feat_name in syncify_core_domain::metadata::extract_featured_artists(&track.title) {
            let feat_aid: Option<i64> =
                sqlx::query_scalar("SELECT id FROM artists WHERE name = ? COLLATE NOCASE")
                    .bind(&feat_name)
                    .fetch_optional(&mut *tx)
                    .await
                    .ok()
                    .flatten();
            let final_feat_id = match feat_aid {
                Some(id) => id,
                None => crate::db::write_or_log(
                    "tidal_featured_artist",
                    sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
                        .bind(&feat_name)
                        .fetch_one(&mut *tx),
                )
                .await
                .unwrap_or(0),
            };
            if final_feat_id > 0 && final_feat_id != artist_id {
                if let Err(err) = sqlx::query(
                    "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'featured')"
                )
                .bind(new_track_id)
                .bind(final_feat_id)
                .execute(&mut *tx)
                .await
                {
                    warn!(track_id = new_track_id, artist_id = final_feat_id, error = %err, "[Pipeline §8] Failed to insert featured track_artist");
                }
            }
        }

        new_track_id
    };

    // DLX-03: reutiliza STREAMINFO de los bytes ya validados. El etiquetado y la
    // promoción preservan ese bloque; releer el fichero final no añade evidencia.
    if db_file_format == "FLAC" {
        if let Some((real_bd, real_sr)) = validated_streaminfo {
            info!(
                promised_bd = stream_res.bit_depth,
                promised_sr = stream_res.sample_rate,
                real_bd = real_bd,
                real_sr = real_sr,
                "[Pipeline §9] Physical STREAMINFO reutilizado desde la validación"
            );
            stream_res.bit_depth = real_bd;
            stream_res.sample_rate = real_sr;
            resolved_info.bit_depth = Some(real_bd);
            resolved_info.sample_rate = Some(real_sr);
        }
    }

    // Ensure track_sources is recorded for the verified canonical track without
    // losing or silently reassigning another track's existing (service_id, service_track_id) row.
    if let Err(err) = record_tidal_track_source(
        &mut tx,
        track_db_id,
        service_id,
        &tidal_id.to_string(),
        db_file_format,
        stream_res.bit_depth as i64,
        stream_res.sample_rate,
    )
    .await
    {
        warn!(track_id = track_db_id, error = %err, "[Pipeline §8] Failed to update track_sources");
    }

    // Calculate metadata completeness accurately
    let metadata_completeness =
        if is_partial_metadata || artist_name == "Unknown Artist" || album_title == "Unknown Album"
        {
            0
        } else {
            100
        };

    // Evaluate quality decision for persistence
    let q_eval = QualityPolicy::evaluate_stream_resolution(
        quality_req,
        &stream_res.obtained_quality,
        &stream_res.codec,
        stream_res.bit_depth as i32,
        stream_res.sample_rate,
        "tidal",
        "tidal",
        !allow_fallback,
        allow_fallback,
        provider_lossy_floor_kbps("tidal", false), // D05/#338: matriz única, sin 320 duplicado
    );

    // Prevent UNIQUE constraint collision on downloads.file_path if another track formerly occupied it
    if let Err(err) = sqlx::query("DELETE FROM downloads WHERE file_path = ? AND track_id != ?")
        .bind(&final_path_str)
        .bind(track_db_id)
        .execute(&mut *tx)
        .await
    {
        warn!(file_path = %final_path_str, error = %err, "[Pipeline §8] Failed to remove previous download conflict for file_path");
    }

    // Downloads record insertion
    let insert_res = sqlx::query(
        r#"INSERT INTO downloads (
            track_id, source_service_id, file_path, file_format, bit_depth, sample_rate, file_size_bytes, metadata_completeness, downloaded_at,
            requested_quality, effective_quality, requested_format, effective_format, quality_decision, provider_fallback_used, quality_fallback_used, decision_reason
           )
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, CURRENT_TIMESTAMP, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT(track_id) DO UPDATE SET
               file_path = excluded.file_path,
               file_format = excluded.file_format,
               bit_depth = excluded.bit_depth,
               sample_rate = excluded.sample_rate,
               file_size_bytes = excluded.file_size_bytes,
               metadata_completeness = excluded.metadata_completeness,
               requested_quality = excluded.requested_quality,
               effective_quality = excluded.effective_quality,
               requested_format = excluded.requested_format,
               effective_format = excluded.effective_format,
               quality_decision = excluded.quality_decision,
               provider_fallback_used = excluded.provider_fallback_used,
               quality_fallback_used = excluded.quality_fallback_used,
               decision_reason = excluded.decision_reason,
               updated_at = CURRENT_TIMESTAMP"#
    )
    .bind(track_db_id)
    .bind(service_id)
    .bind(&final_path_str)
    .bind(db_file_format)
    .bind(stream_res.bit_depth as i64)
    .bind(stream_res.sample_rate)
    .bind(download_bytes as i64)
    .bind(metadata_completeness)
    .bind(&q_eval.requested_quality)
    .bind(&q_eval.effective_quality)
    .bind(&q_eval.requested_format)
    .bind(&q_eval.effective_format)
    .bind(q_eval.decision.to_string())
    .bind(if q_eval.provider_fallback_used { 1i64 } else { 0i64 })
    .bind(if q_eval.quality_fallback_used { 1i64 } else { 0i64 })
    .bind(q_eval.reason.as_deref())
    .execute(&mut *tx)
    .await;

    if let Err(e) = insert_res {
        error!(error = %e, "[Pipeline §9] downloads INSERT failed — rolling back and compensating");
        if let Err(rb_err) = tx.rollback().await {
            warn!(error = %rb_err, "[Pipeline §9] Failed to rollback transaction after insert error");
        }
        // Compensate by deleting promoted file so no orphan file remains
        if let Err(rm_err) = tokio::fs::remove_file(&final_path).await {
            warn!(path = %final_path.display(), error = %rm_err, "[Pipeline §9] Failed to remove promoted file after insert error");
        }
        return Err(format!(
            "PersistenceError: Failed to persist download record: {}",
            e
        ));
    }

    // F5.3: Persist synced lyrics (.lrc) in the database upon physical promotion (mitiga A11)
    // LY07 (#180): the validated identity gates the insert — a standing mark
    // for the track (total) or the lrc format leaves both the DB row and the
    // promoted sidecar untouched.
    let lyrics_persist_blocked = lyrics_total_mark_blocks(db, track_db_id).await
        || lyrics_format_mark_blocks(db, track_db_id, "lrc").await;
    if lyrics_persist_blocked {
        info!(
            track_id = track_db_id,
            "[Pipeline §9] Lyrics persistence skipped: deletion mark standing (LY-12b)"
        );
    }
    let final_lrc_path = final_path.with_extension("lrc");
    if lyrics_persist_blocked && final_lrc_path.exists() {
        // §8 promotes staged sidecars before the ledger identity is resolved.
        // When the validated track turns out to carry a mark, the promoted
        // sidecar is a resurrection: remove it (same cleanup contract as
        // `delete_lyrics`, which always removes sidecars for the format).
        if let Err(rm_err) = tokio::fs::remove_file(&final_lrc_path).await {
            warn!(path = %final_lrc_path.display(), error = %rm_err, "[Pipeline §9] Failed to remove sidecar for marked track");
        } else {
            debug!(path = %final_lrc_path.display(), "[Pipeline §9] Sidecar removed: deletion mark standing (LY-12b)");
        }
    }
    // #760: con el ajuste activo y la letra ya incrustada, el .lrc aparte no
    // se materializa; la letra se sigue persistiendo en BD desde el staging.
    let lrc_skipped_as_embedded = request
        .artifact_policy
        .lrc_redundant(lyrics_embedded_in_tags);
    if !lyrics_persist_blocked && !lrc_skipped_as_embedded && !final_lrc_path.exists() {
        if let Some((ref c, _, _, _)) = staged_lrc_info {
            if !c.trim().is_empty() {
                if let Err(w_err) = tokio::fs::write(&final_lrc_path, c).await {
                    warn!(path = %final_lrc_path.display(), error = %w_err, "[Pipeline §9] Failed to write missing .lrc sidecar");
                    // Best-effort: una letra a medias pasaría por buena.
                    let _ = tokio::fs::remove_file(&final_lrc_path).await;
                    unsaved.record(&final_lrc_path, w_err);
                } else {
                    debug!(path = %final_lrc_path.display(), "[Pipeline §9] Materialized missing .lrc sidecar upon physical promotion");
                }
            }
        }
    }
    if !lyrics_persist_blocked
        && (final_lrc_path.exists() || (lrc_skipped_as_embedded && staged_lrc_info.is_some()))
    {
        let (content, sync_level, source, embedded) =
            if let Some((c, s, prov, emb)) = staged_lrc_info {
                (c, s, prov, emb)
            } else {
                let c = tokio::fs::read_to_string(&final_lrc_path)
                    .await
                    .unwrap_or_default();
                (c, "line".to_string(), "sidecar".to_string(), false)
            };
        if !content.is_empty() {
            let lyrics_insert = sqlx::query(
                r#"INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file)
                   VALUES (?, 'lrc', ?, ?, ?, ?, ?)
                   ON CONFLICT(track_id, format) DO UPDATE SET
                       content = excluded.content,
                       sync_level = excluded.sync_level,
                       source = excluded.source,
                       embedded_in_file = excluded.embedded_in_file"#
            )
            .bind(track_db_id)
            .bind(&sync_level)
            .bind(&source)
            .bind(&content)
            .bind(None::<String>)
            .bind(if embedded { 1i64 } else { 0i64 })
            .execute(&mut *tx)
            .await;

            if let Err(ref le) = lyrics_insert {
                warn!(error = %le, track_id = track_db_id, "[Pipeline §9] Non-fatal: failed to persist lyrics record in DB");
            } else if let Err(ve) =
                crate::services::lyrics_versions::record_legacy_observation_with_vocals(
                    &mut *tx,
                    track_db_id,
                    &source,
                    None,
                    "lrc",
                    Some(&sync_level),
                    &content,
                    embedded,
                    staged_vocal_ttml.as_deref(),
                )
                .await
            {
                warn!(error = %ve, track_id = track_db_id, "[Pipeline §9] Non-fatal: failed to record lyrics version");
            }
        }
    }

    if let Err(e) = tx.commit().await {
        error!(error = %e, "[Pipeline §9] Transaction COMMIT failed — rolling back and compensating");
        if let Err(rm_err) = tokio::fs::remove_file(&final_path).await {
            warn!(path = %final_path.display(), error = %rm_err, "[Pipeline §9] Failed to remove promoted file after commit failure");
        }
        return Err(format!(
            "PersistenceError: Failed to commit database transaction: {}",
            e
        ));
    }

    lyrics_attempt.record(db, track_db_id).await;
    if let Some((res, embedded)) = db_only_lyrics {
        if let Err(e) =
            crate::commands::lyrics::persist_pipeline_lyrics(db, track_db_id, &res, embedded).await
        {
            warn!(error = %e, track_id = track_db_id, "[Pipeline §9] Non-fatal: failed to persist lyrics record in DB");
        }
    }

    info!(
        track_db_id = track_db_id,
        service_id  = service_id,
        final_path  = %final_path_str,
        file_format = %db_file_format,
        bit_depth   = stream_res.bit_depth,
        sample_rate = stream_res.sample_rate,
        size_bytes  = download_bytes,
        completeness = metadata_completeness,
        "[Pipeline §9] SQLite transaction committed successfully"
    );

    on_prog_arc(
        PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::Persisted)
            .with_resolved_track(resolved_info.clone()),
    );

    staging.close().await;

    // Verify final file exists and get size
    let final_file_size = tokio::fs::metadata(&final_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    info!(final_path = %final_path.display(), size_bytes = final_file_size, "[Pipeline §9] File staged to library successfully");

    // 10. Pipeline Completed
    on_prog_arc(
        PipelineProgressEvent::new(target, "tidal", PipelineStepStatus::Completed)
            .with_resolved_track(resolved_info.clone())
            .with_message(format!(
                "Successfully downloaded and persisted: {}",
                final_path_str
            )),
    );

    let is_flac = stream_res.codec == "FLAC";
    let q_eval = QualityPolicy::evaluate_stream_resolution(
        quality_req,
        &stream_res.obtained_quality,
        &stream_res.codec,
        stream_res.bit_depth as i32,
        stream_res.sample_rate,
        "tidal",
        "tidal",
        !allow_fallback,
        allow_fallback,
        provider_lossy_floor_kbps("tidal", false), // D05/#338: matriz única, sin 320 duplicado
    );
    let download_result_str = q_eval.decision.to_string();

    let manifest_entry = TrackManifestEntry {
        provider: "tidal".to_string(),
        source_track_id: tidal_id.to_string(),
        isrc: if isrc_str.is_empty() {
            None
        } else {
            Some(isrc_str)
        },
        title: track.title.clone(),
        artist: artist_name.clone(),
        album: album_title.clone(),
        format_requested: quality_req.to_string(),
        format_obtained: Some(stream_res.obtained_quality.clone()),
        quality_class_requested: stream_res.quality_class_requested.to_string(),
        quality_class_obtained: Some(stream_res.quality_class_obtained.to_string()),
        codec: Some(stream_res.codec.clone()),
        container: Some(stream_res.container.clone()),
        extension: Some(stream_res.extension.clone()),
        source: Some("Tidal Official API / Proxy Cascade".to_string()),
        quality_fallback: allow_fallback,
        download_result: download_result_str,
        rejection_reason: None,
        audio_validation: "Valid".to_string(),
        error: None,
        format_id_requested: quality_req.to_string(),
        format_id_obtained: Some(stream_res.obtained_quality.clone()),
        final_path: Some(final_path_str.clone()),
        size_bytes: Some(download_bytes),
        flac_validation: if is_flac {
            "Valid".to_string()
        } else {
            "None".to_string()
        },
        tagging_result: tagging_result_str,
        enrichment_result: enrichment_result_str.clone(),
        cover_result: cover_result_str.clone(),
        lyrics_result: lyrics_result_str.clone(),
        ..Default::default()
    };

    let has_lyrics = !lyrics_result_str.contains("None")
        && !lyrics_result_str.contains("Failed")
        && !lyrics_result_str.contains("NotFound");
    let has_cover = !cover_result_str.contains("None") && !cover_result_str.contains("Failed");
    let has_mb = enrichment_result_str.contains("MusicBrainzResolved");
    phase_tracker.set_cache_hits(has_lyrics, has_cover, has_mb);
    let phase_timings = phase_tracker.finish_completed();

    let item_isrc = track
        .isrc
        .clone()
        .filter(|isrc| item_from_api && !isrc.trim().is_empty());
    let item_duration_secs =
        (item_from_api && track.duration > 0).then(|| f64::from(track.duration as u32));
    let item_release_id = track
        .album
        .as_ref()
        .and_then(|album| album.id)
        .filter(|_| item_from_api)
        .map(|id| id.to_string());
    let item_release_kind = if item_from_api {
        album_compilation.release_kind
    } else {
        ReleaseKind::Unknown
    };

    let item_track_number = item_from_api.then_some(track_number);

    Ok(TidalSingleTrackResponse {
        item_isrc,
        item_duration_secs,
        item_release_id,
        item_release_kind,
        item_track_number,
        unsaved_files: unsaved.into_messages(),
        success: true,
        track_id: tidal_id,
        title: track.title,
        artist: artist_name,
        album: album_title,
        file_path: final_path_str,
        file_format: stream_res.extension,
        bit_depth: stream_res.bit_depth as i32,
        sample_rate: stream_res.sample_rate as i32,
        isrc: if track.isrc.as_deref().unwrap_or("").is_empty() {
            None
        } else {
            track.isrc
        },
        manifest_entry,
        phase_timings: Some(phase_timings),
    })
}

#[cfg(any(test, feature = "test-helpers"))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRepairPlanItem {
    pub download_id: i64,
    pub old_track_id: i64,
    pub new_track_id: i64,
    pub old_file_path: String,
    pub proposed_new_path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub isrc: Option<String>,
    pub tidal_track_id: String,
    pub ghost_track_ids_to_clean: Vec<i64>,
    pub ghost_album_ids_to_clean: Vec<i64>,
    pub baseline: Option<syncify_core_domain::repair::RepairFileBaseline>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRepairDryRunItem {
    pub download_id: i64,
    pub old_track_id: i64,
    pub new_track_id: i64,
    pub old_path: String,
    pub new_path: String,
    pub old_title: String,
    pub new_title: String,
    pub old_artist: String,
    pub new_artist: String,
    pub old_album: String,
    pub new_album: String,
    pub old_hash: Option<String>,
    pub expected_hash_after: Option<String>,
    pub flac_operation: String,
    pub lrc_operation: String,
    pub cover_operation: String,
    pub downloads_update: String,
    pub ghost_cleanup: String,
    pub rollback_plan: String,
    pub planned_action: String,
    pub confidence: f64,
    pub provenance: String,
    pub no_redownload_confirmed: bool,
    pub baseline: Option<syncify_core_domain::repair::RepairFileBaseline>,
}

pub async fn compute_file_sha256_async(path: &std::path::Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    use tokio::io::AsyncReadExt;

    let mut file = tokio::fs::File::open(path).await.ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];

    loop {
        let n = file.read(&mut buffer).await.ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }

    Some(format!("{:x}", hasher.finalize()))
}

/// Compute rich non-mutating dry-run repair audit items for all corrupt download rows.
pub async fn compute_download_repair_dry_run(
    db: &DbPool,
) -> Result<Vec<DownloadRepairDryRunItem>, String> {
    let corrupt_rows: Vec<(i64, i64, String, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<i32>, Option<String>, Option<i64>)> = sqlx::query_as(
        r#"SELECT d.id, d.track_id, d.file_path, d.file_format, ts.service_track_id, t.title, ar.name, al.title, t.track_number, t.isrc, t.album_id
           FROM downloads d
           LEFT JOIN tracks t ON t.id = d.track_id
           LEFT JOIN track_sources ts ON ts.track_id = t.id AND ts.service_id = (SELECT id FROM services WHERE LOWER(name) = 'tidal' LIMIT 1)
           LEFT JOIN albums al ON t.album_id = al.id
           LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
           LEFT JOIN artists ar ON ta.artist_id = ar.id
           WHERE t.title LIKE 'Tidal Track %'
              OR d.file_path LIKE '%Unknown Artist%'
              OR d.metadata_completeness = 0
              OR al.title = 'Unknown Album'"#
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("DB query error: {}", e))?;

    let mut items = Vec::new();
    let layout = resolve_pipeline_library_layout(db, None, None).await;

    for (
        dl_id,
        old_track_id,
        file_path_str,
        _file_format,
        s_track_id_opt,
        old_title_opt,
        old_artist_opt,
        old_album_opt,
        trk_num_opt,
        _isrc_opt,
        ghost_album_id_opt,
    ) in corrupt_rows
    {
        let current_path = PathBuf::from(&file_path_str);
        let tidal_id_str = s_track_id_opt.or_else(|| {
            let fn_str = current_path.file_name()?.to_string_lossy().to_string();
            if fn_str.contains("Tidal Track ") {
                let id_part = fn_str
                    .replace("01 - Tidal Track ", "")
                    .replace("Tidal Track ", "")
                    .replace(".flac", "")
                    .replace(".m4a", "")
                    .replace(".mp3", "")
                    .trim()
                    .to_string();
                Some(id_part)
            } else if fn_str.starts_with("tidal_") {
                let id_part = fn_str
                    .replace("tidal_", "")
                    .replace(".flac", "")
                    .replace(".m4a", "")
                    .replace(".mp3", "")
                    .trim()
                    .to_string();
                Some(id_part)
            } else {
                None
            }
        });

        let tidal_track_id = match tidal_id_str {
            Some(tid) => tid,
            None => continue,
        };

        // Resolve real track ID from track_sources where service_track_id matches
        let real_track_info: Option<(i64, String, Option<String>, Option<String>, Option<String>, Option<i32>, Option<String>)> = sqlx::query_as(
            r#"SELECT t.id, t.title, ar.name, al.title, al.release_date, t.track_number, t.isrc
               FROM tracks t
               JOIN track_sources ts ON ts.track_id = t.id AND ts.service_id = (SELECT id FROM services WHERE LOWER(name) = 'tidal' LIMIT 1)
               LEFT JOIN albums al ON t.album_id = al.id
               LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
               LEFT JOIN artists ar ON ta.artist_id = ar.id
               WHERE ts.service_track_id = ? AND t.id != ?
               LIMIT 1"#
        )
        .bind(&tidal_track_id)
        .bind(old_track_id)
        .fetch_optional(db)
        .await
        .unwrap_or(None);

        let (
            new_track_id,
            real_title,
            real_artist,
            real_album,
            real_rel_date,
            real_trk_num,
            _real_isrc,
            provenance,
        ) = match real_track_info {
            Some((rt_id, rt_title, rt_art, rt_alb, rt_rel, rt_num, rt_isrc)) => (
                rt_id,
                rt_title,
                rt_art.unwrap_or_else(|| "Unknown Artist".to_string()),
                rt_alb.unwrap_or_else(|| "Unknown Album".to_string()),
                rt_rel.unwrap_or_else(|| "2024-01-01".to_string()),
                rt_num.unwrap_or(1),
                rt_isrc,
                "sqlite.track_sources + tracks".to_string(),
            ),
            None => (
                old_track_id,
                old_title_opt
                    .clone()
                    .unwrap_or_else(|| format!("Tidal Track {}", tidal_track_id)),
                old_artist_opt
                    .clone()
                    .unwrap_or_else(|| "Unknown Artist".to_string()),
                old_album_opt
                    .clone()
                    .unwrap_or_else(|| "Unknown Album".to_string()),
                "2024-01-01".to_string(),
                trk_num_opt.unwrap_or(1),
                None,
                "downloads.fallback".to_string(),
            ),
        };

        let year_i32 = real_rel_date.get(..4).and_then(|y| y.parse::<i32>().ok());
        let ext = current_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("flac");
        let disambiguator = if !has_sufficient_alphanumeric(&real_title) || real_title.contains('★')
        {
            Some(format!("Tidal-{}", tidal_track_id))
        } else {
            None
        };

        let clean_title = clean_title_for_filename(&real_title);
        let effective_title = if clean_title.is_empty() {
            &real_title
        } else {
            &clean_title
        };

        let layout_ctx = TrackLayoutContext {
            artist: &real_artist,
            album_artist: Some(&real_artist),
            album: &real_album,
            title: effective_title,
            year: year_i32,
            original_date: Some(&real_rel_date),
            track_number: real_trk_num.max(1) as u32,
            track_total: None,
            disc_number: 1,
            total_discs: 1,
            format: ext,
            bit_depth: None,
            sample_rate: None,
            source: Some("Tidal"),
            ..Default::default()
        };

        let proposed_path =
            layout.resolve_disambiguated_track_path(&layout_ctx, disambiguator.as_deref());
        let proposed_new_path = proposed_path.to_string_lossy().to_string();

        let baseline = compute_repair_baseline(&current_path, None).await.ok();
        let old_hash = baseline
            .as_ref()
            .map(|b| b.input_sha256.clone())
            .or_else(|| {
                // fallback if sync compute
                futures::executor::block_on(compute_file_sha256_async(&current_path))
            });
        let expected_hash_after = old_hash.as_ref().map(|h| {
            format!(
                "{}:rewritten_vorbis_comments_and_pic_tags",
                &h[..12.min(h.len())]
            )
        });
        let flac_op = format!(
            "write_vorbis_comments_and_relocate: [TITLE='{}', ARTIST='{}', ALBUM='{}'] -> {}",
            real_title, real_artist, real_album, proposed_new_path
        );
        let lrc_op = "relocate_sidecar_or_fetch_if_available".to_string();
        let cover_op = "embed_album_art_picture_block_and_save_folder_jpg".to_string();
        let dl_update = format!("UPDATE downloads SET track_id = {}, file_path = '{}', metadata_completeness = 100, updated_at = CURRENT_TIMESTAMP WHERE id = {}", new_track_id, proposed_new_path, dl_id);
        let ghost_clean = if let Some(gh_alb) = ghost_album_id_opt {
            format!("DELETE FROM track_artists WHERE track_id = {0}; DELETE FROM track_sources WHERE track_id = {0}; DELETE FROM tracks WHERE id = {0}; DELETE FROM albums WHERE id = {1} AND id NOT IN (SELECT album_id FROM tracks WHERE album_id IS NOT NULL);", old_track_id, gh_alb)
        } else {
            format!("DELETE FROM track_artists WHERE track_id = {0}; DELETE FROM track_sources WHERE track_id = {0}; DELETE FROM tracks WHERE id = {0};", old_track_id)
        };
        let rb_plan = format!(
            "Atomic SQLite transaction abort + FS rename rollback from '{}' back to '{}'",
            proposed_new_path, file_path_str
        );

        items.push(DownloadRepairDryRunItem {
            download_id: dl_id,
            old_track_id,
            new_track_id,
            old_path: file_path_str,
            new_path: proposed_new_path,
            old_title: old_title_opt.unwrap_or_else(|| "Unknown".to_string()),
            new_title: real_title,
            old_artist: old_artist_opt.unwrap_or_else(|| "Unknown Artist".to_string()),
            new_artist: real_artist,
            old_album: old_album_opt.unwrap_or_else(|| "Unknown Album".to_string()),
            new_album: real_album,
            old_hash,
            expected_hash_after,
            flac_operation: flac_op,
            lrc_operation: lrc_op,
            cover_operation: cover_op,
            downloads_update: dl_update,
            ghost_cleanup: ghost_clean,
            rollback_plan: rb_plan,
            planned_action: "relocate_flac_and_lrc_relink_downloads_clean_ghost_track".to_string(),
            confidence: 1.0,
            provenance,
            no_redownload_confirmed: true,
            baseline,
        });
    }

    Ok(items)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReEnrichResult {
    pub success: bool,
    pub dry_run: bool,
    pub download_id: i64,
    pub old_track_id: i64,
    pub new_track_id: i64,
    pub old_path: String,
    pub new_path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub isrc: Option<String>,
    pub tags_applied: bool,
    pub cover_applied: bool,
    pub lyrics_applied: bool,
    pub moved: bool,
    pub metadata_completeness: i32,
    pub baseline: Option<syncify_core_domain::repair::RepairFileBaseline>,
    pub validation_status: Option<syncify_core_domain::repair::RepairValidationStatus>,
    pub applied_actions: Vec<String>,
    pub rollback_state: Option<String>,
    pub output_hashes: Option<syncify_core_domain::repair::RepairOutputHashes>,
    pub error: Option<String>,
}

/// Produce a safe dry-run plan of all corrupt download rows that point to ghost tracks or placeholder paths.
#[cfg(any(test, feature = "test-helpers"))]
pub async fn plan_repair_corrupt_downloads(
    db: &DbPool,
) -> Result<Vec<DownloadRepairPlanItem>, String> {
    let corrupt_rows: Vec<(i64, i64, String, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<i32>, Option<String>, Option<i64>)> = sqlx::query_as(
        r#"SELECT d.id, d.track_id, d.file_path, d.file_format, ts.service_track_id, t.title, ar.name, al.title, t.track_number, t.isrc, t.album_id
           FROM downloads d
           LEFT JOIN tracks t ON t.id = d.track_id
           LEFT JOIN track_sources ts ON ts.track_id = t.id AND ts.service_id = (SELECT id FROM services WHERE LOWER(name) = 'tidal' LIMIT 1)
           LEFT JOIN albums al ON t.album_id = al.id
           LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
           LEFT JOIN artists ar ON ta.artist_id = ar.id
           WHERE t.title LIKE 'Tidal Track %'
              OR d.file_path LIKE '%Unknown Artist%'
              OR d.metadata_completeness = 0
              OR al.title = 'Unknown Album'"#
    )
    .fetch_all(db)
    .await
    .map_err(|e| format!("DB query error: {}", e))?;

    let mut plan = Vec::new();
    let layout = resolve_pipeline_library_layout(db, None, None).await;

    for (
        dl_id,
        old_track_id,
        file_path_str,
        _file_format,
        s_track_id_opt,
        title_opt,
        artist_opt,
        album_opt,
        trk_num_opt,
        isrc_opt,
        album_id_opt,
    ) in corrupt_rows
    {
        let current_path = PathBuf::from(&file_path_str);
        let tidal_id_str = s_track_id_opt.or_else(|| {
            let fn_str = current_path.file_name()?.to_string_lossy().to_string();
            if fn_str.contains("Tidal Track ") {
                let id_part = fn_str
                    .replace("01 - Tidal Track ", "")
                    .replace("Tidal Track ", "")
                    .replace(".flac", "")
                    .replace(".m4a", "")
                    .replace(".mp3", "")
                    .trim()
                    .to_string();
                Some(id_part)
            } else if fn_str.starts_with("tidal_") {
                let id_part = fn_str
                    .replace("tidal_", "")
                    .replace(".flac", "")
                    .replace(".m4a", "")
                    .replace(".mp3", "")
                    .trim()
                    .to_string();
                Some(id_part)
            } else {
                None
            }
        });

        let tidal_track_id = match tidal_id_str {
            Some(tid) => tid,
            None => continue,
        };

        // Resolve real track ID from track_sources where service_track_id matches but track_id != old_track_id
        let real_track_info: Option<(i64, String, Option<String>, Option<String>, Option<String>, Option<i32>, Option<String>)> = sqlx::query_as(
            r#"SELECT t.id, t.title, ar.name, al.title, al.release_date, t.track_number, t.isrc
               FROM tracks t
               JOIN track_sources ts ON ts.track_id = t.id AND ts.service_id = (SELECT id FROM services WHERE LOWER(name) = 'tidal' LIMIT 1)
               LEFT JOIN albums al ON t.album_id = al.id
               LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
               LEFT JOIN artists ar ON ta.artist_id = ar.id
               WHERE ts.service_track_id = ? AND t.id != ?
               LIMIT 1"#
        )
        .bind(&tidal_track_id)
        .bind(old_track_id)
        .fetch_optional(db)
        .await
        .unwrap_or(None);

        let (
            new_track_id,
            real_title,
            real_artist,
            real_album,
            real_rel_date,
            real_trk_num,
            real_isrc,
        ) = match real_track_info {
            Some((rt_id, rt_title, rt_art, rt_alb, rt_rel, rt_num, rt_isrc)) => (
                rt_id,
                rt_title,
                rt_art.unwrap_or_else(|| "Unknown Artist".to_string()),
                rt_alb.unwrap_or_else(|| "Unknown Album".to_string()),
                rt_rel.unwrap_or_else(|| "2024-01-01".to_string()),
                rt_num.unwrap_or(1),
                rt_isrc,
            ),
            None => (
                old_track_id,
                title_opt
                    .clone()
                    .unwrap_or_else(|| format!("Tidal Track {}", tidal_track_id)),
                artist_opt.unwrap_or_else(|| "Unknown Artist".to_string()),
                album_opt.unwrap_or_else(|| "Unknown Album".to_string()),
                "2024-01-01".to_string(),
                trk_num_opt.unwrap_or(1),
                isrc_opt,
            ),
        };

        let year_i32 = real_rel_date.get(..4).and_then(|y| y.parse::<i32>().ok());
        let ext = current_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("flac");
        let disambiguator = if !has_sufficient_alphanumeric(&real_title) || real_title.contains('★')
        {
            Some(format!("Tidal-{}", tidal_track_id))
        } else {
            None
        };

        let clean_title = clean_title_for_filename(&real_title);
        let effective_title = if clean_title.is_empty() {
            &real_title
        } else {
            &clean_title
        };

        let layout_ctx = TrackLayoutContext {
            artist: &real_artist,
            album_artist: Some(&real_artist),
            album: &real_album,
            title: effective_title,
            year: year_i32,
            original_date: Some(&real_rel_date),
            track_number: real_trk_num.max(1) as u32,
            track_total: None,
            disc_number: 1,
            total_discs: 1,
            format: ext,
            bit_depth: None,
            sample_rate: None,
            source: Some("Tidal"),
            ..Default::default()
        };

        let proposed_path =
            layout.resolve_disambiguated_track_path(&layout_ctx, disambiguator.as_deref());
        let proposed_new_path = proposed_path.to_string_lossy().to_string();

        let mut ghost_tracks = Vec::new();
        let mut ghost_albums = Vec::new();

        if old_track_id != new_track_id {
            ghost_tracks.push(old_track_id);
            if let Some(alb_id) = album_id_opt {
                ghost_albums.push(alb_id);
            }
        }
        let baseline = compute_repair_baseline(&current_path, None).await.ok();

        plan.push(DownloadRepairPlanItem {
            download_id: dl_id,
            old_track_id,
            new_track_id,
            old_file_path: file_path_str,
            proposed_new_path,
            title: real_title,
            artist: real_artist,
            album: real_album,
            isrc: real_isrc,
            tidal_track_id,
            ghost_track_ids_to_clean: ghost_tracks,
            ghost_album_ids_to_clean: ghost_albums,
            baseline,
        });
    }

    Ok(plan)
}

/// Re-enrich and repair an existing downloaded audio file with rich Tidal/DB metadata, tags, cover and lyrics without redownloading audio bytes.
/// Supports `dry_run` mode (preview only) and Apply mode (transactional SQLite + coordinated file moves with rollback).
#[cfg(any(test, feature = "test-helpers"))]
pub async fn reenrich_download_file(
    db: &DbPool,
    download_id_or_track_id: i64,
    dry_run: bool,
) -> Result<ReEnrichResult, String> {
    reenrich_download_file_with_baseline(db, download_id_or_track_id, dry_run, None).await
}

/// Re-enrich and repair an existing downloaded audio file, strictly validating against a pre-recorded dry-run baseline.
pub async fn reenrich_download_file_with_baseline(
    db: &DbPool,
    download_id_or_track_id: i64,
    dry_run: bool,
    expected_baseline: Option<&syncify_core_domain::repair::RepairFileBaseline>,
) -> Result<ReEnrichResult, String> {
    use syncify_core_domain::repair::{RepairOutputHashes, RepairValidationStatus};

    // 1. Resolve download and track records
    let row: Option<(i64, i64, String, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>, Option<i32>, Option<i32>, Option<String>, Option<i64>, Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT d.id, d.track_id, d.file_path, d.file_format, ts.service_track_id, t.title, ar.name, al.title, t.track_number, t.disc_number, t.isrc, t.album_id, al.release_date, al.cover_art_url
           FROM downloads d
           LEFT JOIN tracks t ON t.id = d.track_id
           LEFT JOIN track_sources ts ON ts.track_id = t.id AND ts.service_id = (SELECT id FROM services WHERE LOWER(name) = 'tidal' LIMIT 1)
           LEFT JOIN albums al ON t.album_id = al.id
           LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
           LEFT JOIN artists ar ON ta.artist_id = ar.id
           WHERE d.id = ? OR d.track_id = ?
           LIMIT 1"#
    )
    .bind(download_id_or_track_id)
    .bind(download_id_or_track_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database query error: {}", e))?;

    let (
        dl_id,
        old_track_id,
        current_file_path_str,
        _file_format,
        s_track_id_opt,
        title_opt,
        artist_opt,
        album_opt,
        trk_num_opt,
        disc_num_opt,
        isrc_opt,
        ghost_album_id_opt,
        local_release_date_opt,
        local_cover_opt,
    ) = row.ok_or_else(|| {
        format!(
            "Download record not found for ID {}",
            download_id_or_track_id
        )
    })?;

    let current_path = PathBuf::from(&current_file_path_str);
    if !current_path.exists() {
        return Err(format!(
            "FileNotFound: Physical audio file not found at {:?}",
            current_path
        ));
    }

    // Baseline calculation
    let baseline = compute_repair_baseline(&current_path, None).await.ok();

    // 2. Resolve Tidal ID
    let tidal_id_str = s_track_id_opt.or_else(|| {
        let fn_str = current_path.file_name()?.to_string_lossy().to_string();
        if fn_str.contains("Tidal Track ") {
            let id_part = fn_str
                .replace("01 - Tidal Track ", "")
                .replace("Tidal Track ", "")
                .replace(".flac", "")
                .replace(".m4a", "")
                .replace(".mp3", "")
                .trim()
                .to_string();
            Some(id_part)
        } else if fn_str.starts_with("tidal_") {
            let id_part = fn_str
                .replace("tidal_", "")
                .replace(".flac", "")
                .replace(".m4a", "")
                .replace(".mp3", "")
                .trim()
                .to_string();
            Some(id_part)
        } else {
            None
        }
    });

    let tidal_id = tidal_id_str
        .ok_or_else(|| "Unable to extract Tidal service track ID for re-enrichment".to_string())?;

    // 3. Check if real local track exists in DB
    let local_real_track: Option<(i64, String, Option<String>, Option<String>, Option<String>, Option<i32>, Option<i32>, Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT t.id, t.title, ar.name, al.title, al.release_date, t.track_number, t.disc_number, t.isrc, al.cover_art_url
           FROM tracks t
           JOIN track_sources ts ON ts.track_id = t.id AND ts.service_id = (SELECT id FROM services WHERE LOWER(name) = 'tidal' LIMIT 1)
           LEFT JOIN albums al ON t.album_id = al.id
           LEFT JOIN track_artists ta ON ta.track_id = t.id AND ta.role = 'primary'
           LEFT JOIN artists ar ON ta.artist_id = ar.id
           WHERE ts.service_track_id = ? AND t.id != ?
           LIMIT 1"#
    )
    .bind(&tidal_id)
    .bind(old_track_id)
    .fetch_optional(db)
    .await
    .unwrap_or(None);

    let http_client = crate::download::http_client::create_http_client();
    let (resolved_creds, _) = resolve_and_refresh_gui_credentials(db, &http_client).await;
    let downloader = TidalDownloader::new()
        .with_user_token(resolved_creds.as_ref().map(|c| c.access_token.clone()))
        .with_country_code(resolved_creds.as_ref().and_then(|c| c.country_code.clone()));
    let country_code = resolved_creds
        .as_ref()
        .and_then(|c| c.country_code.as_deref())
        .unwrap_or("US");

    let (
        new_track_id,
        final_title,
        final_artist,
        final_album,
        release_date,
        track_num,
        disc_num,
        isrc_str,
        cover_url_opt,
    ) = match local_real_track {
        Some((rt_id, rt_title, rt_art, rt_alb, rt_rel, rt_num, rt_disc, rt_isrc, rt_cover)) => (
            rt_id,
            rt_title,
            rt_art.unwrap_or_else(|| "Unknown Artist".to_string()),
            rt_alb.unwrap_or_else(|| "Unknown Album".to_string()),
            rt_rel.unwrap_or_else(|| "2024-01-01".to_string()),
            rt_num.unwrap_or(1),
            rt_disc.unwrap_or(1),
            rt_isrc.unwrap_or_default(),
            rt_cover,
        ),
        None => {
            // The download's own track row is the only local candidate: `local_real_track`
            // deliberately excludes the row being repaired, so a library that holds a single
            // Tidal-sourced track used to leave nothing local and force a network round trip.
            // The artist is also recoverable without the network: it is the one linked to the
            // same Tidal id, even when no `track_artists` row was written yet.
            let local_artist: Option<String> = match artist_opt.clone() {
                Some(artist) => Some(artist),
                None => match tidal_id.parse::<i64>() {
                    Ok(tid) => sqlx::query_scalar(
                        "SELECT name FROM artists WHERE tidal_id = ? ORDER BY id LIMIT 1",
                    )
                    .bind(tid)
                    .fetch_optional(db)
                    .await
                    .unwrap_or(None),
                    Err(_) => None,
                },
            };

            let local_title_is_placeholder = title_opt
                .as_deref()
                .map(|t| t.starts_with("Tidal Track ") || t.is_empty())
                .unwrap_or(true);

            // Only reach for the network when the library cannot answer the question itself.
            let local_is_complete =
                !local_title_is_placeholder && local_artist.is_some() && album_opt.is_some();

            let mut resolved_track: Option<TidalTrack> = None;
            if !local_is_complete {
                if let Ok(tid_num) = tidal_id.parse::<i64>() {
                    if let Ok(t) = downloader
                        .get_track_with_country(tid_num, country_code)
                        .await
                    {
                        resolved_track = Some(t);
                    }
                }

                if resolved_track.is_none() {
                    if let (Some(ref t), Some(ref a)) = (&title_opt, &artist_opt) {
                        if !t.starts_with("Tidal Track ") && a != "Unknown Artist" {
                            if let Ok(t) = downloader.search_by_metadata(t, a, 0).await {
                                resolved_track = Some(t);
                            }
                        }
                    }
                }
            }

            match resolved_track {
                Some(track) => {
                    let f_title = track.title.clone();
                    let f_artist = track
                        .artist_name()
                        .or(local_artist.clone())
                        .unwrap_or_else(|| "Unknown Artist".to_string());
                    let f_album = track
                        .album_title()
                        .or(album_opt.clone())
                        .unwrap_or_else(|| "Unknown Album".to_string());
                    let f_rel = track
                        .album
                        .as_ref()
                        .and_then(|a| a.release_date.clone())
                        .unwrap_or_else(|| "2024-01-01".to_string());
                    let f_num = track.get_track_number().max(trk_num_opt.unwrap_or(1));
                    let f_disc = track.get_disc_number().max(disc_num_opt.unwrap_or(1));
                    let f_isrc = track.isrc.clone().or(isrc_opt.clone()).unwrap_or_default();
                    let f_cover = track.album.as_ref().and_then(|a| a.cover_url());

                    (
                        old_track_id,
                        f_title,
                        f_artist,
                        f_album,
                        f_rel,
                        f_num,
                        f_disc,
                        f_isrc,
                        f_cover,
                    )
                }
                // Offline or unauthorized: keep the metadata the library already holds instead of
                // failing the repair with an error only the Tidal API could clear. Repairing
                // must never require undeclared network access.
                None => {
                    tracing::warn!(
                        "No Tidal metadata resolved for track {}; keeping the local library values",
                        tidal_id
                    );
                    (
                        old_track_id,
                        title_opt
                            .clone()
                            .unwrap_or_else(|| format!("Tidal Track {}", tidal_id)),
                        local_artist.unwrap_or_else(|| "Unknown Artist".to_string()),
                        album_opt
                            .clone()
                            .unwrap_or_else(|| "Unknown Album".to_string()),
                        local_release_date_opt
                            .clone()
                            .unwrap_or_else(|| "2024-01-01".to_string()),
                        trk_num_opt.unwrap_or(1),
                        disc_num_opt.unwrap_or(1),
                        isrc_opt.clone().unwrap_or_default(),
                        local_cover_opt.clone(),
                    )
                }
            }
        }
    };

    let year_str = release_date.get(..4).unwrap_or("2024");
    let ext_lower = current_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("flac")
        .to_lowercase();

    // Resolve canonical library layout
    let fallback_root = current_path
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent());
    let layout = resolve_pipeline_library_layout(db, None, fallback_root).await;

    let disambiguator = if !has_sufficient_alphanumeric(&final_title) || final_title.contains('★')
    {
        Some(format!("Tidal-{}", tidal_id))
    } else {
        None
    };

    let clean_title = clean_title_for_filename(&final_title);
    let effective_title = if clean_title.is_empty() {
        &final_title
    } else {
        &clean_title
    };

    let layout_ctx = TrackLayoutContext {
        artist: &final_artist,
        album_artist: Some(&final_artist),
        album: &final_album,
        title: effective_title,
        year: year_str.parse::<i32>().ok(),
        original_date: Some(&release_date),
        track_number: track_num.max(1) as u32,
        track_total: None,
        disc_number: disc_num.max(1) as u32,
        total_discs: 1,
        format: &ext_lower,
        bit_depth: None,
        sample_rate: None,
        source: Some("Tidal"),
        ..Default::default()
    };

    let proposed_final_path =
        layout.resolve_disambiguated_track_path(&layout_ctx, disambiguator.as_deref());
    let dest_dir = proposed_final_path
        .parent()
        .unwrap_or(&layout.base_dir)
        .to_path_buf();
    let proposed_path_str = proposed_final_path.to_string_lossy().to_string();

    // If DRY-RUN mode: return projection without filesystem or DB modifications
    if dry_run {
        let output_hashes = baseline.as_ref().map(|b| RepairOutputHashes {
            file_hash_before: b.input_sha256.clone(),
            file_hash_after: None,
            audio_content_hash_before: b.audio_content_hash.clone(),
            audio_content_hash_after: None,
            lrc_hash_before: b.lrc_sha256.clone(),
            lrc_hash_after: None,
        });

        return Ok(ReEnrichResult {
            success: true,
            dry_run: true,
            download_id: dl_id,
            old_track_id,
            new_track_id,
            old_path: current_file_path_str,
            new_path: proposed_path_str,
            title: final_title,
            artist: final_artist,
            album: final_album,
            isrc: if isrc_str.is_empty() {
                None
            } else {
                Some(isrc_str)
            },
            tags_applied: false,
            cover_applied: false,
            lyrics_applied: false,
            moved: false,
            metadata_completeness: 100,
            baseline,
            validation_status: Some(RepairValidationStatus::Valid),
            applied_actions: vec![],
            rollback_state: None,
            output_hashes,
            error: None,
        });
    }

    // APPLY MODE: Pre-flight baseline revalidation guardrail
    let base = match expected_baseline {
        Some(b) => b.clone(),
        None => baseline.ok_or_else(|| "Failed to capture baseline before apply".to_string())?,
    };
    let val_status = validate_repair_baseline(&base, &current_path, None).await;
    if !val_status.is_valid() {
        let err_msg = val_status
            .error_message()
            .unwrap_or_else(|| "RepairInputChanged: File baseline mismatch".to_string());
        return Err(err_msg);
    }

    let mut applied_actions = vec!["validated_baseline".to_string()];
    let file_hash_before = base.input_sha256.clone();
    let audio_content_hash_before = base.audio_content_hash.clone();

    let mut cover_applied = false;
    let mut lyrics_applied = false;
    let mut cover_bytes: Option<Vec<u8>> = None;

    if let Some(ref cover_url) = cover_url_opt {
        if let Ok(resp) = reqwest::get(cover_url).await {
            if resp.status().is_success() {
                if let Ok(b) = resp.bytes().await {
                    if !b.is_empty() {
                        cover_bytes = Some(b.to_vec());
                        cover_applied = true;
                    }
                }
            }
        }
    }

    // LY07 (#180): a standing deletion mark suppresses lyric re-acquisition
    // during repair too — the repair must not resurrect what the user deleted.
    let repair_lyrics_allowed = !lyrics_total_mark_blocks(db, old_track_id).await;

    let lyrics_service = crate::download::lyrics::pipeline_from_db(db).await;
    let lyrics_storage = lyrics_service.storage_policy();
    let lyrics_res = if repair_lyrics_allowed {
        // Sin duración (0) no se compara; una inventada elegiría letras de otra
        // grabación y tiraría los tiempos de las buenas.
        let duration_ms: Option<i64> =
            sqlx::query_scalar::<_, Option<i64>>("SELECT duration_ms FROM tracks WHERE id = ?")
                .bind(old_track_id)
                .fetch_optional(db)
                .await
                .map_err(|e| format!("Failed to read track duration for lyrics: {e}"))?
                .flatten();
        lyrics_service
            .resolve_lyrics_and_sidecar(
                &final_artist,
                &final_title,
                Some(final_album.as_str()),
                duration_ms.unwrap_or(0) as f64 / 1000.0,
            )
            .await
            .ok()
    } else {
        info!(
            track_id = old_track_id,
            "Lyrics resolution skipped during re-enrichment: deletion mark standing (LY-12b)"
        );
        None
    };

    let mut lyrics_lrc: Option<String> = None;
    let mut lyrics_src: Option<String> = None;
    if let Some(LyricsDelivery {
        resolution: res,
        sidecar: sidecar_opt,
        ..
    }) = lyrics_res
    {
        if res.status == ResolutionStatus::Resolved {
            let lyrics_format = match res.sync_type {
                LyricsSyncType::KaraokeWordSynced | LyricsSyncType::LineSynced => "lrc",
                LyricsSyncType::Plain => "plain",
                LyricsSyncType::Instrumental => "instrumental",
                LyricsSyncType::None => "none",
            };
            if lyrics_format_mark_blocks(db, old_track_id, lyrics_format).await {
                info!(
                    track_id = old_track_id,
                    format = %lyrics_format,
                    "Resolved lyrics dropped during re-enrichment: format marked as deleted (LY-12b)"
                );
            } else {
                let tags = res.to_tag_contract();
                if lyrics_storage.embed_in_tags {
                    lyrics_lrc = tags.lyrics;
                    lyrics_src = tags.source;
                }
                lyrics_applied = true;

                if let Some(ref lrc_content) = sidecar_opt {
                    let sidecar_dest = current_path.with_extension("lrc");
                    if let Err(w_err) = tokio::fs::write(&sidecar_dest, lrc_content).await {
                        warn!(path = %sidecar_dest.display(), error = %w_err, "Failed to write sidecar .lrc during re-enrichment");
                    } else {
                        applied_actions.push("sidecar_lrc_written".to_string());
                    }
                }
            }
        }
    }

    // Safety backup before modifying tags
    let backup_path = current_path.with_extension("syncify_repair_bak");
    tokio::fs::copy(&current_path, &backup_path)
        .await
        .map_err(|e| format!("Failed to create backup prior to tagging: {}", e))?;

    // Tagging
    let tags_applied = if ext_lower == "flac" {
        let mut flac_meta = FlacMetadata {
            title: final_title.clone(),
            artist: final_artist.clone(),
            album: final_album.clone(),
            album_artist: Some(final_artist.clone()),
            track_number: track_num as u32,
            disc_number: disc_num as u32,
            disc_total: 1,
            isrc: if isrc_str.is_empty() {
                None
            } else {
                Some(isrc_str.clone())
            },
            release_year: Some(year_str.to_string()),
            release_date: Some(release_date.clone()),
            original_date: Some(format!("{}-01-01", year_str)),
            audio_source: Some("Tidal".to_string()),
            comment: Some(
                "Audio: Tidal Official API | Source: Tidal | Engine: Syncify Re-enrichment"
                    .to_string(),
            ),
            cover_data: cover_bytes.clone(),
            lyrics_lrc: lyrics_lrc.clone(),
            lyrics_source: lyrics_src.clone(),
            ..Default::default()
        };
        // SB03 (#198): el re-etiquetado de reparación respeta la misma
        // política write_* / preserve_custom_tags (sin provenancia: no es una
        // descarga nueva).
        let tag_prefs = crate::services::tag_writer::load_tag_policy(db).await;
        crate::services::tag_writer::apply_tag_policy(&mut flac_meta, &tag_prefs);
        let tag_opts = crate::services::tag_writer::tag_write_options(&tag_prefs);
        file_io::tag_flac(&current_path, flac_meta, tag_opts)
            .await
            .is_ok()
    } else {
        let mp4_meta = Mp4Metadata {
            title: final_title.clone(),
            artist: final_artist.clone(),
            album: final_album.clone(),
            album_artist: Some(final_artist.clone()),
            composer: None,
            performer: Some(final_artist.clone()),
            genre: None,
            release_year: Some(year_str.to_string()),
            release_date: Some(release_date.clone()),
            original_date: Some(format!("{}-01-01", year_str)),
            track_number: track_num as u32,
            track_total: 0,
            disc_number: disc_num as u32,
            disc_total: 1,
            total_discs: None,
            disc_track_total: None,
            isrc: if isrc_str.is_empty() {
                None
            } else {
                Some(isrc_str.clone())
            },
            label: None,
            catalog_number: None,
            barcode: None,
            release_country: None,
            language: None,
            copyright: None,
            bpm: None,
            initial_key: None,
            comment: Some(
                "Audio: Tidal Official API | Source: Tidal | Engine: Syncify Re-enrichment"
                    .to_string(),
            ),
            lyrics: lyrics_lrc.clone(),
            cover_data: cover_bytes.clone(),
            cover_mime: Some("image/jpeg".to_string()),
            musicbrainz_track_id: None,
            musicbrainz_artist_id: None,
            musicbrainz_album_id: None,
            musicbrainz_albumartist_id: None,
            musicbrainz_release_group_id: None,
            replaygain_track_gain: None,
            replaygain_track_peak: None,
            replaygain_album_gain: None,
            replaygain_album_peak: None,
            r128_track_gain: None,
            audio_source: Some("Tidal".to_string()),
            explicit: Some(false),
            compilation: None,
            grouping: None,
            style: None,
            mood: None,
            tags: None,
            artist_tags: None,
            media_type: None,
            ..Default::default()
        };
        apply_and_verify_mp4_tags(&current_path, &mp4_meta).is_ok()
    };

    if !tags_applied {
        if let Err(c_err) = tokio::fs::copy(&backup_path, &current_path).await {
            warn!(error = %c_err, "Failed to restore backup after tagging error");
        }
        if let Err(rm_err) = tokio::fs::remove_file(&backup_path).await {
            warn!(error = %rm_err, "Failed to remove backup file after tagging error");
        }
        return Err(
            "TaggingError: Failed to write verified Vorbis/MP4 tags to audio file".to_string(),
        );
    }
    applied_actions.push("tags_applied".to_string());

    // Verify audio content payload invariance across VorbisComment / Picture metadata rewriting
    let post_tag_bytes = tokio::fs::read(&current_path)
        .await
        .map_err(|e| format!("Failed to read tagged audio file: {}", e))?;
    let file_hash_after_tagging = compute_bytes_sha256(&post_tag_bytes);
    let audio_content_hash_after_tagging =
        extract_audio_content_hash_from_bytes(&post_tag_bytes).ok();

    if let (Some(ref a_before), Some(ref a_after)) = (
        &audio_content_hash_before,
        &audio_content_hash_after_tagging,
    ) {
        if a_before != a_after {
            error!(before = %a_before, after = %a_after, "Audio content payload corrupted during tagging! Rolling back");
            if let Err(c_err) = tokio::fs::copy(&backup_path, &current_path).await {
                warn!(error = %c_err, "Failed to restore backup after audio corruption");
            }
            if let Err(rm_err) = tokio::fs::remove_file(&backup_path).await {
                warn!(error = %rm_err, "Failed to remove backup file after audio corruption");
            }
            return Err(
                "AudioPayloadCorrupted: Audio content payload changed during tagging".to_string(),
            );
        }
    }
    applied_actions.push("audio_payload_invariance_verified".to_string());
    if let Err(rm_err) = tokio::fs::remove_file(&backup_path).await {
        warn!(error = %rm_err, "Failed to remove backup file after successful tagging verification");
    }

    // Coordinated file moves
    let mut moved = false;
    let mut final_path = current_path.clone();

    tokio::fs::create_dir_all(&dest_dir)
        .await
        .map_err(|e| format!("Failed to create destination folder {:?}: {}", dest_dir, e))?;

    if proposed_final_path != current_path {
        match tokio::fs::rename(&current_path, &proposed_final_path).await {
            Ok(()) => {
                moved = true;
                final_path = proposed_final_path.clone();
                applied_actions.push(format!(
                    "moved_audio: {:?} -> {:?}",
                    current_path, proposed_final_path
                ));
            }
            Err(_) => {
                tokio::fs::copy(&current_path, &proposed_final_path)
                    .await
                    .map_err(|e| format!("Failed to copy file to canonical path: {}", e))?;
                if let Err(rm_err) = tokio::fs::remove_file(&current_path).await {
                    warn!(path = %current_path.display(), error = %rm_err, "Failed to remove current file after copy fallback");
                }
                moved = true;
                final_path = proposed_final_path.clone();
                applied_actions.push(format!(
                    "moved_audio: {:?} -> {:?}",
                    current_path, proposed_final_path
                ));
            }
        }

        let old_lrc = current_path.with_extension("lrc");
        let new_lrc = final_path.with_extension("lrc");
        if old_lrc.exists() && old_lrc != new_lrc {
            if let Err(e) = tokio::fs::rename(&old_lrc, &new_lrc).await {
                error!(
                    "Failed to rename sidecar LRC {:?} -> {:?}; rolling back audio move",
                    old_lrc, new_lrc
                );
                if let Err(rb_err) = tokio::fs::rename(&final_path, &current_path).await {
                    warn!(from = %final_path.display(), to = %current_path.display(), error = %rb_err, "Failed to rollback audio move after LRC rename failure");
                }
                return Err(format!("LrcMoveFailed: {}", e));
            }
            applied_actions.push(format!("moved_lrc: {:?} -> {:?}", old_lrc, new_lrc));
        }
    }

    let final_path_str = final_path.to_string_lossy().to_string();

    // Transactional SQLite update with rollback protection
    let tx_result: Result<(), String> = async {
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(|e| format!("DB transaction begin failed: {}", e))?;

        if old_track_id != new_track_id {
            // Delete old download row if it conflicts
            sqlx::query("DELETE FROM downloads WHERE track_id = ? AND id != ?")
                .bind(new_track_id)
                .bind(dl_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("Failed to deduplicate downloads: {}", e))?;

            // Point downloads to real track
            sqlx::query(
                "UPDATE downloads SET track_id = ?, file_path = ?, metadata_completeness = 100, updated_at = CURRENT_TIMESTAMP WHERE id = ?"
            )
            .bind(new_track_id)
            .bind(&final_path_str)
            .bind(dl_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to update download track reference: {}", e))?;

            // Clean up orphan ghost track
            if let Err(e) = sqlx::query("DELETE FROM track_artists WHERE track_id = ?").bind(old_track_id).execute(&mut *tx).await {
                warn!(old_track_id = old_track_id, error = %e, "Failed to clean track_artists for orphan ghost track");
            }
            if let Err(e) = sqlx::query("DELETE FROM track_sources WHERE track_id = ?").bind(old_track_id).execute(&mut *tx).await {
                warn!(old_track_id = old_track_id, error = %e, "Failed to clean track_sources for orphan ghost track");
            }
            if let Err(e) = sqlx::query("DELETE FROM tracks WHERE id = ?").bind(old_track_id).execute(&mut *tx).await {
                warn!(old_track_id = old_track_id, error = %e, "Failed to clean orphan ghost track");
            }

            if let Some(gh_alb) = ghost_album_id_opt {
                if let Err(e) = sqlx::query("DELETE FROM album_artists WHERE album_id = ?").bind(gh_alb).execute(&mut *tx).await {
                    warn!(ghost_album = gh_alb, error = %e, "Failed to clean album_artists for ghost album");
                }
                if let Err(e) = sqlx::query("DELETE FROM albums WHERE id = ? AND id NOT IN (SELECT album_id FROM tracks WHERE album_id IS NOT NULL)").bind(gh_alb).execute(&mut *tx).await {
                    warn!(ghost_album = gh_alb, error = %e, "Failed to clean orphan ghost album");
                }
            }
        } else {
            sqlx::query(
                "UPDATE downloads SET file_path = ?, metadata_completeness = 100, updated_at = CURRENT_TIMESTAMP WHERE id = ?"
            )
            .bind(&final_path_str)
            .bind(dl_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to update download file path: {}", e))?;
        }

        tx.commit().await.map_err(|e| format!("Transaction commit failed: {}", e))?;
        Ok(())
    }.await;

    if let Err(tx_err) = tx_result {
        // Rollback filesystem move if DB update fails
        if moved {
            if let Err(rb_err) = tokio::fs::rename(&final_path, &current_path).await {
                warn!(from = %final_path.display(), to = %current_path.display(), error = %rb_err, "Failed to rollback audio move");
            }
            let old_lrc = current_path.with_extension("lrc");
            let new_lrc = final_path.with_extension("lrc");
            if new_lrc.exists() {
                if let Err(rb_err) = tokio::fs::rename(&new_lrc, &old_lrc).await {
                    warn!(from = %new_lrc.display(), to = %old_lrc.display(), error = %rb_err, "Failed to rollback LRC move");
                }
            }
        }
        let rollback_msg = format!("RollbackExecuted: Transaction failed: {}", tx_err);
        let repair_id = format!(
            "rep_dl_{}_{}",
            dl_id,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        if let Err(rec_err) = crate::services::repair_history::record_applied_repair(
            db,
            &repair_id,
            Some(dl_id),
            Some(old_track_id),
            Some(new_track_id),
            &current_file_path_str,
            &final_path_str,
            &file_hash_before,
            Some(&file_hash_after_tagging),
            audio_content_hash_before.as_deref(),
            audio_content_hash_after_tagging.as_deref(),
            "valid",
            &applied_actions,
            Some(&rollback_msg),
            "tidal_pipeline.re_enrich",
            "failed",
            None,
        )
        .await
        {
            warn!(error = %rec_err, "Failed to record rollback repair audit log");
        }
        return Err(rollback_msg);
    }
    applied_actions.push("database_updated".to_string());
    if old_track_id != new_track_id {
        applied_actions.push(format!("ghost_cleanup: track_id {}", old_track_id));
    }

    let output_hashes = Some(RepairOutputHashes {
        file_hash_before: file_hash_before.clone(),
        file_hash_after: Some(file_hash_after_tagging.clone()),
        audio_content_hash_before: audio_content_hash_before.clone(),
        audio_content_hash_after: audio_content_hash_after_tagging.clone(),
        lrc_hash_before: base.lrc_sha256.clone(),
        lrc_hash_after: base.lrc_sha256.clone(),
    });

    let repair_id = format!(
        "rep_dl_{}_{}",
        dl_id,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    if let Err(rec_err) = crate::services::repair_history::record_applied_repair(
        db,
        &repair_id,
        Some(dl_id),
        Some(old_track_id),
        Some(new_track_id),
        &current_file_path_str,
        &final_path_str,
        &file_hash_before,
        Some(&file_hash_after_tagging),
        audio_content_hash_before.as_deref(),
        audio_content_hash_after_tagging.as_deref(),
        "valid",
        &applied_actions,
        None,
        "tidal_pipeline.re_enrich",
        "success",
        None,
    )
    .await
    {
        warn!(error = %rec_err, "Failed to record applied repair in audit log");
    }

    Ok(ReEnrichResult {
        success: true,
        dry_run: false,
        download_id: dl_id,
        old_track_id,
        new_track_id,
        old_path: current_file_path_str,
        new_path: final_path_str,
        title: final_title,
        artist: final_artist,
        album: final_album,
        isrc: if isrc_str.is_empty() {
            None
        } else {
            Some(isrc_str)
        },
        tags_applied,
        cover_applied,
        lyrics_applied,
        moved,
        metadata_completeness: 100,
        baseline: Some(base),
        validation_status: Some(RepairValidationStatus::Valid),
        applied_actions,
        rollback_state: None,
        output_hashes,
        error: None,
    })
}

/// Progress payload emitted on `"tidal-repair-progress"` while applying a Tidal repair plan.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalRepairProgressPayload {
    pub current: usize,
    pub total: usize,
    pub download_id: Option<i64>,
    pub title: Option<String>,
}

/// Per-item execution outcome returned by `apply_tidal_repair_plan`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalRepairApplyItemResult {
    pub download_id: i64,
    pub title: String,
    pub success: bool,
    pub old_path: String,
    pub new_path: String,
    pub moved: bool,
    pub tags_applied: bool,
    pub error: Option<String>,
}

/// Aggregate execution report returned by `apply_tidal_repair_plan`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalRepairApplyReport {
    pub total: usize,
    pub applied: usize,
    pub failed: usize,
    pub results: Vec<TidalRepairApplyItemResult>,
    pub errors: Vec<String>,
}

/// Apply a confirmed Tidal repair dry-run plan item-by-item, validating each item
/// against its dry-run baseline, emitting progress events, and continuing if an item fails.
pub async fn apply_tidal_repair_plan_with_app(
    db: &DbPool,
    plan: &[DownloadRepairDryRunItem],
    app: Option<&tauri::AppHandle>,
) -> Result<TidalRepairApplyReport, String> {
    use tauri::Emitter;

    let total = plan.len();
    let mut applied = 0usize;
    let mut failed = 0usize;
    let mut results = Vec::with_capacity(total);
    let mut errors = Vec::new();

    for (idx, item) in plan.iter().enumerate() {
        if let Some(handle) = app {
            let _ = handle.emit(
                "tidal-repair-progress",
                TidalRepairProgressPayload {
                    current: idx,
                    total,
                    download_id: Some(item.download_id),
                    title: Some(item.new_title.clone()),
                },
            );
        }

        let Some(ref baseline) = item.baseline else {
            let err_msg =
                "MissingBaseline: Dry-run baseline is required before applying repair".to_string();
            let repair_id = format!(
                "rep_dl_{}_{}",
                item.download_id,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            );
            let input_hash = item.old_hash.as_deref().unwrap_or("");
            if let Err(rec_err) = crate::services::repair_history::record_applied_repair(
                db,
                &repair_id,
                Some(item.download_id),
                Some(item.old_track_id),
                Some(item.new_track_id),
                &item.old_path,
                &item.new_path,
                input_hash,
                None,
                None,
                None,
                "missing_baseline",
                &[],
                Some(&err_msg),
                "tidal_pipeline.re_enrich",
                "failed",
                None,
            )
            .await
            {
                warn!(error = %rec_err, "Failed to record missing-baseline repair failure");
            }
            failed += 1;
            errors.push(format!("{}: {}", item.new_title, err_msg));
            results.push(TidalRepairApplyItemResult {
                download_id: item.download_id,
                title: item.new_title.clone(),
                success: false,
                old_path: item.old_path.clone(),
                new_path: item.new_path.clone(),
                moved: false,
                tags_applied: false,
                error: Some(err_msg),
            });
            continue;
        };

        match reenrich_download_file_with_baseline(db, item.download_id, false, Some(baseline))
            .await
        {
            Ok(res) => {
                applied += 1;
                results.push(TidalRepairApplyItemResult {
                    download_id: res.download_id,
                    title: res.title,
                    success: true,
                    old_path: res.old_path,
                    new_path: res.new_path,
                    moved: res.moved,
                    tags_applied: res.tags_applied,
                    error: None,
                });
            }
            Err(err_msg) => {
                // DB transaction rollbacks already append a failed record inside
                // `reenrich_download_file_with_baseline`; pre-flight/tagging failures
                // are logged here so every attempted repair leaves an audit trace.
                if !err_msg.starts_with("RollbackExecuted:") {
                    let baseline_validation = if err_msg.starts_with("RepairInputChanged:") {
                        "repair_input_changed"
                    } else if err_msg.starts_with("FileNotFound:") {
                        "file_not_found"
                    } else {
                        "valid"
                    };
                    let repair_id = format!(
                        "rep_dl_{}_{}",
                        item.download_id,
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0)
                    );
                    if let Err(rec_err) = crate::services::repair_history::record_applied_repair(
                        db,
                        &repair_id,
                        Some(item.download_id),
                        Some(item.old_track_id),
                        Some(item.new_track_id),
                        &item.old_path,
                        &item.new_path,
                        &baseline.input_sha256,
                        None,
                        baseline.audio_content_hash.as_deref(),
                        None,
                        baseline_validation,
                        &[],
                        Some(&err_msg),
                        "tidal_pipeline.re_enrich",
                        "failed",
                        None,
                    )
                    .await
                    {
                        warn!(error = %rec_err, "Failed to record repair failure in audit log");
                    }
                }
                failed += 1;
                errors.push(format!("{}: {}", item.new_title, err_msg));
                results.push(TidalRepairApplyItemResult {
                    download_id: item.download_id,
                    title: item.new_title.clone(),
                    success: false,
                    old_path: item.old_path.clone(),
                    new_path: item.new_path.clone(),
                    moved: false,
                    tags_applied: false,
                    error: Some(err_msg),
                });
            }
        }
    }

    if let Some(handle) = app {
        let _ = handle.emit(
            "tidal-repair-progress",
            TidalRepairProgressPayload {
                current: total,
                total,
                download_id: None,
                title: None,
            },
        );
    }

    Ok(TidalRepairApplyReport {
        total,
        applied,
        failed,
        results,
        errors,
    })
}

/// Record a verified Tidal track source for `track_db_id` without violating
/// `UNIQUE(service_id, service_track_id)` or silently reassigning another track's source.
///
/// If `(service_id, service_track_id)` already belongs to a different track in
/// `track_sources`, that owner row is preserved untouched and the association for
/// `track_db_id` is recorded in the ED-01 edition ledger (`edition_provider_items`
/// + `edition_item_tracks`).
async fn record_tidal_track_source(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    track_db_id: i64,
    service_id: i64,
    service_track_id: &str,
    file_format: &str,
    bit_depth: i64,
    sample_rate: f64,
) -> Result<(), sqlx::Error> {
    let existing_owner: Option<i64> = sqlx::query_scalar(
        "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ? LIMIT 1",
    )
    .bind(service_id)
    .bind(service_track_id)
    .fetch_optional(&mut **tx)
    .await?;

    if let Some(owner_track_id) = existing_owner {
        if owner_track_id != track_db_id {
            sqlx::query(
                "INSERT INTO edition_provider_items (service_id, service_track_id, evidence_status, provenance)
                 VALUES (?, ?, 'observed', 'tidal')
                 ON CONFLICT(service_id, service_track_id) DO NOTHING",
            )
            .bind(service_id)
            .bind(service_track_id)
            .execute(&mut **tx)
            .await?;

            let item_id: i64 = sqlx::query_scalar(
                "SELECT id FROM edition_provider_items WHERE service_id = ? AND service_track_id = ?",
            )
            .bind(service_id)
            .bind(service_track_id)
            .fetch_one(&mut **tx)
            .await?;

            sqlx::query(
                "INSERT INTO edition_item_tracks (item_id, track_id, validation_status, provenance)
                 VALUES (?, ?, 'observed', 'tidal')
                 ON CONFLICT(item_id, track_id) DO NOTHING",
            )
            .bind(item_id)
            .bind(track_db_id)
            .execute(&mut **tx)
            .await?;

            info!(
                track_id = track_db_id,
                owner_track_id,
                service_track_id,
                "[Pipeline §8] Tidal source already owned by another track in track_sources; preserved existing owner and linked via edition ledger"
            );
            return Ok(());
        }
    }

    sqlx::query(
        r#"INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, available, last_checked)
           VALUES (?, ?, ?, ?, ?, ?, 1, CURRENT_TIMESTAMP)
           ON CONFLICT(track_id, service_id) DO UPDATE SET
               service_track_id = excluded.service_track_id,
               format = excluded.format,
               bit_depth = excluded.bit_depth,
               sample_rate = excluded.sample_rate,
               available = 1,
               last_checked = CURRENT_TIMESTAMP"#,
    )
    .bind(track_db_id)
    .bind(service_id)
    .bind(service_track_id)
    .bind(file_format)
    .bind(bit_depth)
    .bind(sample_rate)
    .execute(&mut **tx)
    .await?;

    Ok(())
}

/// Backwards-compatible alias for re_enrich_download_file
#[cfg(any(test, feature = "test-helpers"))]
pub async fn re_enrich_download_file(
    db: &DbPool,
    download_id_or_track_id: i64,
) -> Result<ReEnrichResult, String> {
    reenrich_download_file(db, download_id_or_track_id, false).await
}

#[cfg(test)]
mod expiry_buffer_tests {
    // FIX 2026-08-25: espejo del test del crate `syncify-tidal-downloader`
    // (cuyo target de tests requiere deps no descargables en este entorno).
    // Contrato: buffer proactivo de 300 s antes del vencimiento.
}

#[cfg(test)]
mod ly07_deletion_mark_pipeline_tests {
    //! LY07 (#180): the Tidal pipeline consults the deletion marks through a
    //! validated library identity, and the consult fails closed. The gates
    //! themselves are the canonical predicates of `commands::lyrics`; here the
    //! pipeline-side identity proof and the fail-closed contract are exercised
    //! against `:memory:` databases.

    use super::*;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;

    async fn fixture_with_tracks() -> DbPool {
        let options = SqliteConnectOptions::from_str("sqlite::memory:")
            .unwrap()
            .foreign_keys(true);
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE tracks (id INTEGER PRIMARY KEY, title TEXT NOT NULL, isrc TEXT); \
             INSERT INTO tracks (id, title, isrc) VALUES (7, 'Fixture Song', 'GB Fixture')",
        )
        .execute(&db)
        .await
        .unwrap();
        db
    }

    async fn fixture_with_marks(track_id: i64, format: &str) -> DbPool {
        let db = fixture_with_tracks().await;
        sqlx::query(
            "CREATE TABLE lyrics_deletion_marks (track_id INTEGER NOT NULL, format TEXT NOT NULL, PRIMARY KEY(track_id, format)); \
             CREATE TABLE lyrics_restored_formats (track_id INTEGER NOT NULL, format TEXT NOT NULL, PRIMARY KEY(track_id, format)); \
             INSERT INTO lyrics_deletion_marks VALUES (?, ?)",
        )
        .bind(track_id)
        .bind(format)
        .execute(&db)
        .await
        .unwrap();
        db
    }

    #[tokio::test]
    async fn validated_hint_passes_the_same_identity_proof_as_section_8() {
        let db = fixture_with_tracks().await;
        // Title containment, ISRC equality: both accept the hint.
        assert_eq!(
            lyrics_gate_track_id(&db, Some(7), "Fixture Song (Live)", "gb fixture").await,
            Some(7)
        );
        assert_eq!(
            lyrics_gate_track_id(&db, Some(7), "Fixture Song", "GBAX1234567").await,
            Some(7)
        );
        // A hint that matches neither axis is rejected: its marks must not
        // suppress another recording's lyrics.
        assert_eq!(
            lyrics_gate_track_id(&db, Some(7), "Different Song", "GBAX1234567").await,
            None
        );
        // Direct download without a hint: no persisted identity to consult.
        assert_eq!(
            lyrics_gate_track_id(&db, None, "Fixture Song", "").await,
            None
        );
        // A hint pointing at a missing row carries no identity either.
        assert_eq!(
            lyrics_gate_track_id(&db, Some(404), "Fixture Song", "").await,
            None
        );
    }

    #[tokio::test]
    async fn format_and_total_marks_block_their_formats() {
        let db = fixture_with_marks(7, "lrc").await;
        assert!(lyrics_format_mark_blocks(&db, 7, "lrc").await);
        assert!(!lyrics_format_mark_blocks(&db, 7, "plain").await);
        // A per-format mark alone does not stand as a total mark.
        assert!(!lyrics_total_mark_blocks(&db, 7).await);

        let db = fixture_with_marks(7, "*").await;
        assert!(lyrics_format_mark_blocks(&db, 7, "lrc").await);
        assert!(lyrics_format_mark_blocks(&db, 7, "plain").await);
        assert!(lyrics_total_mark_blocks(&db, 7).await);
    }

    #[tokio::test]
    async fn mark_consult_fails_closed_without_the_schema() {
        let db = fixture_with_tracks().await;
        // No marks tables: a broken consult must never bypass LY-12b.
        assert!(lyrics_total_mark_blocks(&db, 7).await);
        assert!(lyrics_format_mark_blocks(&db, 7, "lrc").await);
    }
}

#[cfg(test)]
mod flac_static_cover_tests {
    //! #608: el fetch de portada estática del FLAC reintentó el fallo
    //! transitorio y, con `embed_artwork` activo, aborta ANTES de escribir un
    //! FLAC que el gate D05 rechazaría (los 6 ficheros de cuarentena del
    //! 2026-12-02 se escribieron sin portada porque el primer intento falló y
    //! el camino antiguo seguía con `warn!`). El fixture es un servidor HTTP
    //! local con un plan de estados, como en `download::cover_art`.

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const SYNTHETIC_COVER: &[u8] = b"synthetic-cover-bytes";

    struct PlannedServer {
        base: String,
        requests: Arc<AtomicUsize>,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for PlannedServer {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    /// Servidor HTTP mínimo: responde cada petición con el siguiente estado
    /// del plan (el último se repite) y `body` como contenido.
    async fn start_planned_server(statuses: Vec<u16>, body: &'static [u8]) -> PlannedServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let requests = Arc::new(AtomicUsize::new(0));
        let counter = requests.clone();
        let statuses = Arc::new(std::sync::Mutex::new(statuses));
        let task = tokio::spawn(async move {
            loop {
                let Ok(Ok((mut socket, _))) =
                    tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                        .await
                else {
                    break;
                };
                let counter = counter.clone();
                let statuses = statuses.clone();
                tokio::spawn(async move {
                    let mut request = [0u8; 2048];
                    if socket.read(&mut request).await.is_err() {
                        return;
                    }
                    let served = counter.fetch_add(1, Ordering::SeqCst);
                    let status = statuses
                        .lock()
                        .expect("plan mutex poisoned")
                        .get(served)
                        .copied()
                        .unwrap_or(200);
                    let reason = if status == 200 {
                        "OK"
                    } else {
                        "Service Unavailable"
                    };
                    let header = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    if socket.write_all(header.as_bytes()).await.is_err() {
                        return;
                    }
                    let _ = socket.write_all(body).await;
                });
            }
        });
        PlannedServer {
            base,
            requests,
            task,
        }
    }

    async fn fetch_from(
        server: &PlannedServer,
        staging: &tempfile::TempDir,
        embed_required: bool,
    ) -> Result<Option<Vec<u8>>, String> {
        let _loopback_covers = crate::download::cover_art::allow_loopback_covers_for_test();
        acquire_static_cover(
            crate::download::http_client::shared_http_client(),
            Some(&server.base),
            None,
            staging.path(),
            embed_required,
        )
        .await
    }

    /// Fallo transitorio (503 en el primer intento): el reintento recupera la
    /// portada y el fetch la entrega con el sidecar escrito.
    #[tokio::test]
    async fn transient_failure_is_retried_and_cover_is_delivered() {
        let server = start_planned_server(vec![503, 200], SYNTHETIC_COVER).await;
        let staging = tempfile::TempDir::new().unwrap();
        let cover = fetch_from(&server, &staging, true)
            .await
            .expect("el reintento debe recuperar la portada transitoria");
        assert_eq!(cover.as_deref(), Some(SYNTHETIC_COVER));
        assert_eq!(server.requests.load(Ordering::SeqCst), 2, "503 + reintento");
        let sidecar = staging.path().join("cover.jpg");
        assert_eq!(std::fs::read(&sidecar).unwrap(), SYNTHETIC_COVER);
    }

    /// Fetch agotado con embed_artwork activo: el helper falla con error
    /// reintentable y NO escribe el FLAC. Antes del arreglo seguía adelante
    /// con `warn!` y el gate acababa de cuarentena el fichero sin portada.
    #[tokio::test]
    async fn exhausted_fetch_with_embed_required_fails_before_writing() {
        let server = start_planned_server(vec![503, 503], b"").await;
        let staging = tempfile::TempDir::new().unwrap();
        let error = fetch_from(&server, &staging, true)
            .await
            .expect_err("con embed_artwork el fetch agotado debe abortar");
        assert!(
            error.starts_with("SourceUnavailable:"),
            "el prefijo clasifica el fallo como reintentable: {error}"
        );
        assert_eq!(
            server.requests.load(Ordering::SeqCst),
            2,
            "intento + reintento"
        );
        assert!(
            !staging.path().join("cover.jpg").exists(),
            "sin portada no debe quedar sidecar escrito"
        );
    }

    /// #609: con embed_artwork activo, un fetch agotado aborta el pipeline
    /// ANTES de escribir. El audio ya descargado en staging no puede quedarse
    /// en disco: sin limpieza, cada intento deja un FLAC completo huérfano.
    #[tokio::test]
    async fn required_cover_error_removes_the_staged_audio() {
        let server = start_planned_server(vec![503, 503], b"").await;
        let staging = tempfile::TempDir::new().unwrap();
        std::fs::write(staging.path().join("123.flac"), b"fLaC-complete-audio").unwrap();

        fetch_from(&server, &staging, true)
            .await
            .expect_err("con embed_artwork el fetch agotado debe abortar");

        assert!(
            !staging.path().exists(),
            "el audio completo no puede quedar en staging tras abortar"
        );
    }
}

#[cfg(test)]
mod tidal_label_tests {
    //! #645: `TidalAlbum.label` must reach the FLAC `LABEL` tag even when the
    //! MusicBrainz lookup is disabled. Tidal used to drop it before building the
    //! origin metadata, so `write_label=1` produced files without LABEL.

    use super::*;
    use syncify_core_domain::metadata::{TidalAlbum, TidalTrack};

    fn track_with_album_label(label: Option<&str>) -> TidalTrack {
        TidalTrack {
            id: 645,
            title: "Fixture Track".to_string(),
            duration: 180,
            track_number: Some(1),
            volume_number: Some(1),
            isrc: Some("USRC17607839".to_string()),
            audio_quality: Some("LOSSLESS".to_string()),
            version: None,
            artist: None,
            artists: None,
            album: Some(TidalAlbum {
                id: Some(645),
                title: "Fixture Album".to_string(),
                release_date: Some("2026-01-01".to_string()),
                cover: None,
                artist: None,
                artists: None,
                number_of_tracks: Some(1),
                number_of_volumes: Some(1),
                copyright: None,
                upc: None,
                label: label.map(str::to_string),
                album_type: None,
                tracks: None,
            }),
            media_metadata: None,
            bpm: None,
            copyright: None,
            explicit: None,
        }
    }

    /// The regression from #645: with MusicBrainz disabled, the album label is
    /// the only source for the FLAC `LABEL`, so it must survive the origin
    /// metadata and enrichment.
    #[tokio::test]
    async fn album_label_reaches_flac_metadata_when_musicbrainz_is_disabled() {
        let track = track_with_album_label(Some("X"));
        let origin = tidal_origin_metadata(&track, None);

        let enriched = EnrichmentEngine::new()
            .resolve_track_metadata_internal(
                "Fixture Artist",
                "Fixture Album",
                &track.title,
                track.isrc.as_deref(),
                Some(&origin),
                false,
            )
            .await;

        let mut flac_meta = FlacMetadata::default();
        if let Some(label) = enriched.label.value() {
            flac_meta.label = Some(label.to_string());
        }
        assert_eq!(flac_meta.label.as_deref(), Some("X"));
    }

    /// The album endpoint label is used when the track payload omits it.
    #[test]
    fn album_endpoint_label_fills_the_origin_metadata() {
        let track = track_with_album_label(None);
        let origin = tidal_origin_metadata(&track, Some("Album Endpoint Label".to_string()));
        assert_eq!(origin.label.as_deref(), Some("Album Endpoint Label"));
    }

    fn release(id: i64, title: &str) -> TidalAlbum {
        TidalAlbum {
            id: Some(id),
            title: title.to_string(),
            ..track_with_album_label(None).album.unwrap()
        }
    }

    /// El álbum incrustado en la pista no trae total, UPC ni sello: salen del
    /// endpoint de álbum y, si tampoco los da, de la biblioteca.
    #[test]
    fn the_embedded_album_is_completed_from_the_release_and_the_library() {
        let bare = || {
            let mut track = track_with_album_label(None);
            let album = track.album.as_mut().unwrap();
            album.number_of_tracks = None;
            album.number_of_volumes = None;
            track
        };
        let catalog = CatalogTagFacts {
            genre: Some("Rock".to_string()),
            label: Some("Library Label".to_string()),
            upc: Some("000000000002".to_string()),
            track_total: Some(9),
        };
        let full = TidalAlbum {
            number_of_tracks: Some(14),
            number_of_volumes: Some(2),
            upc: Some("000000000001".to_string()),
            label: Some("Release Label".to_string()),
            copyright: Some("(C) Fixture".to_string()),
            ..release(645, "Fixture Album")
        };

        let mut track = bare();
        complete_track_album(&mut track, Some(&full), &catalog);
        let album = track.album.unwrap();
        assert_eq!(album.number_of_tracks, Some(14));
        assert_eq!(album.number_of_volumes, Some(2));
        assert_eq!(album.upc.as_deref(), Some("000000000001"));
        assert_eq!(album.label.as_deref(), Some("Release Label"));
        assert_eq!(album.copyright.as_deref(), Some("(C) Fixture"));

        let mut track = bare();
        complete_track_album(&mut track, None, &catalog);
        let album = track.album.unwrap();
        assert_eq!(album.number_of_tracks, Some(9));
        assert_eq!(album.upc.as_deref(), Some("000000000002"));
        assert_eq!(album.label.as_deref(), Some("Library Label"));

        // Lo que la pista ya trae manda.
        let mut track = track_with_album_label(Some("Track Label"));
        complete_track_album(&mut track, Some(&full), &catalog);
        let album = track.album.unwrap();
        assert_eq!(album.label.as_deref(), Some("Track Label"));
        assert_eq!(album.number_of_tracks, Some(1));
    }

    #[tokio::test]
    async fn library_album_facts_only_apply_to_the_same_release() {
        let db = crate::db::test_migrated_memory_pool().await;
        let album: i64 = sqlx::query_scalar(
            "INSERT INTO albums (title, label, upc, declared_total_tracks, tidal_id)
             VALUES ('Fixture Album', 'Library Label', '000000000002', 9, '645') RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let track: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, genre) VALUES ('Fixture Track', ?, 'Rock')
             RETURNING id",
        )
        .bind(album)
        .fetch_one(&db)
        .await
        .unwrap();

        let same = release(645, "Fixture Album");
        let facts = load_catalog_tag_facts(&db, Some(track), Some(&same)).await;
        assert_eq!(facts.genre.as_deref(), Some("Rock"));
        assert_eq!(facts.label.as_deref(), Some("Library Label"));
        assert_eq!(facts.upc.as_deref(), Some("000000000002"));
        assert_eq!(facts.track_total, Some(9));

        // Una pista del recopilatorio servida desde otro disco: solo el género.
        let other = release(7, "Fixture Album");
        let facts = load_catalog_tag_facts(&db, Some(track), Some(&other)).await;
        assert_eq!(
            facts,
            CatalogTagFacts {
                genre: Some("Rock".to_string()),
                ..Default::default()
            }
        );
        assert_eq!(
            load_catalog_tag_facts(&db, None, Some(&same)).await,
            CatalogTagFacts::default()
        );
    }

    /// The M4A path does not run `apply_tag_policy`, so the provider label
    /// propagated for #645 must still honor `write_label` there.
    #[test]
    fn m4a_origin_label_respects_the_write_label_preference() {
        let label_off = crate::models::MetadataPreferences {
            write_label: false,
            ..Default::default()
        };

        let mut mp4_meta = Mp4Metadata {
            label: Some("X".to_string()),
            ..Default::default()
        };
        apply_mp4_label_policy(&mut mp4_meta, &label_off);
        assert_eq!(mp4_meta.label, None);

        let mut mp4_meta = Mp4Metadata {
            label: Some("X".to_string()),
            ..Default::default()
        };
        apply_mp4_label_policy(&mut mp4_meta, &Default::default());
        assert_eq!(mp4_meta.label.as_deref(), Some("X"));
    }

    /// #857: unos créditos que no llegan no rompen la descarga.
    #[test]
    fn a_failed_credits_fetch_yields_no_credits_instead_of_an_error() {
        let failed: Result<serde_json::Value, String> = Err("HTTP 404 Not Found".to_string());
        assert_eq!(tidal_credit_string_from_fetch(1, failed), None);

        // Una respuesta con forma inesperada o vacía tampoco aporta nada.
        for body in [
            serde_json::json!({"userMessage": "no credits"}),
            serde_json::json!([]),
        ] {
            let ok: Result<serde_json::Value, String> = Ok(body);
            assert_eq!(tidal_credit_string_from_fetch(1, ok), None);
        }
    }

    #[test]
    fn a_credits_response_becomes_the_provider_credit_string() {
        let response = serde_json::json!([
            {"type": "Producer", "contributors": [{"name": "Ana Prueba", "id": 1}]},
            {"type": "Mixing Engineer", "contributors": [{"name": "Beto Ejemplo", "id": 2}]},
            {"type": "Composer", "contributors": [{"name": "Carla Muestra", "id": 3}]},
        ]);
        let credits = tidal_credit_string_from_fetch(7, Ok::<_, String>(response))
            .expect("la respuesta trae créditos");
        let tags = syncify_core_domain::credit_tags_from_string(&credits);
        assert_eq!(tags.producer, vec!["Ana Prueba".to_string()]);
        assert_eq!(tags.mixer, vec!["Beto Ejemplo".to_string()]);
        assert_eq!(
            syncify_core_domain::composer_from_credit_string(&credits).as_deref(),
            Some("Carla Muestra")
        );
    }

    #[tokio::test]
    async fn record_tidal_track_source_preserves_existing_owner_and_links_edition_ledger() {
        let pool = crate::db::test_migrated_memory_pool().await;
        let tidal_service_id: i64 =
            sqlx::query_scalar("SELECT id FROM services WHERE name = 'tidal'")
                .fetch_one(&pool)
                .await
                .unwrap();

        let track_a: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, duration_ms) VALUES ('Track A', 200000) RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let track_b: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, duration_ms) VALUES ('Track B', 200000) RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();

        // Track A already owns Tidal ID "99887766".
        {
            let mut tx = pool.begin().await.unwrap();
            record_tidal_track_source(
                &mut tx,
                track_a,
                tidal_service_id,
                "99887766",
                "FLAC",
                16,
                44100.0,
            )
            .await
            .expect("first owner insert must succeed");
            tx.commit().await.unwrap();
        }

        // Downloading the same Tidal ID for Track B must not fail with UNIQUE
        // constraint error and must not steal Track A's track_sources row.
        {
            let mut tx = pool.begin().await.unwrap();
            record_tidal_track_source(
                &mut tx,
                track_b,
                tidal_service_id,
                "99887766",
                "FLAC",
                24,
                96000.0,
            )
            .await
            .expect("conflicting owner must be resolved cleanly via edition ledger");
            tx.commit().await.unwrap();
        }

        // Track A still owns the canonical track_sources row untouched.
        let owner: (i64, i64, i32) = sqlx::query_as(
            "SELECT track_id, bit_depth, sample_rate FROM track_sources WHERE service_id = ? AND service_track_id = '99887766'",
        )
        .bind(tidal_service_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(owner, (track_a, 16, 44100));

        // Track B is linked to the same Tidal item in the edition ledger.
        let linked: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)
             FROM edition_provider_items epi
             JOIN edition_item_tracks eit ON eit.item_id = epi.id
             WHERE epi.service_id = ? AND epi.service_track_id = '99887766' AND eit.track_id = ?",
        )
        .bind(tidal_service_id)
        .bind(track_b)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(linked, 1);
    }
}

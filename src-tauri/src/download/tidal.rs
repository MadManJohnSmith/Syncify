//! Tidal Downloader for `src-tauri` — re-exported from `syncify-tidal-downloader`.

use crate::download::edition_gate::{
    coverage_of, prefer_catalog_isrc, rank_editions, CatalogEdition, CatalogProof,
};
use crate::download::file_io;
use crate::download::identity::IdentityCandidate;
use crate::download::progress::{
    DownloadProgress, DownloadRequest, DownloadResult, PROGRESS_TRACKER,
};
use crate::download::qobuz::derive_acoustid_id;
use crate::download::resolver::{DiscoveryCoverage, ReleaseKind};
use anyhow::{anyhow, Result};
use std::path::Path;
use syncify_flac_writer::FlacMetadata;
use tokio_util::sync::CancellationToken;

pub use syncify_tidal_downloader::*;

/// Validate the legacy plan at the adapter boundary before any network call.
/// The pipeline then receives exactly one account and one provider item.
pub fn planned_tidal_account(request: &DownloadRequest) -> Result<Option<i64>> {
    let Some(plan) = request.resolution_plan.as_ref() else {
        return Ok(None);
    };
    let primary = plan
        .primary()
        .ok_or_else(|| anyhow!("AmbiguousSource: empty Tidal plan"))?;
    if primary.service_name != "tidal"
        || request.service_track_id.as_deref() != Some(primary.service_track_id.as_str())
        || request.quality != plan.quality.effective
    {
        return Err(anyhow!(
            "AmbiguousSource: Tidal request differs from resolved plan"
        ));
    }
    primary
        .account
        .as_ref()
        .map(|a| a.account_id)
        .map(Some)
        .ok_or_else(|| anyhow!("RequiresAuth: Tidal plan has no selected account"))
}

/// Page size of the catalogue search; a full page may hide further copies.
const SEARCH_PAGE: usize = 50;

/// The copy among `tracks` that the identity and edition gate accepts (#664).
/// A text search with a known `catalog_isrc` puts the copies with that ISRC
/// first (#939 point 2).
fn pick_tidal_edition(
    expected: &IdentityCandidate,
    proof: CatalogProof,
    mut tracks: Vec<TidalTrack>,
    coverage: DiscoveryCoverage,
    catalog_isrc: Option<&str>,
) -> Option<TidalTrack> {
    let editions: Vec<CatalogEdition> = tracks
        .iter()
        .map(|track| {
            let mut identity = IdentityCandidate::new(
                track.title.clone(),
                track.artist_name().unwrap_or_default(),
                i64::from(track.duration).saturating_mul(1000),
            )
            .with_release(
                track.album.as_ref().map(|a| a.title.clone()),
                track.track_number,
            );
            // A text hit must show "Live" or "Acoustic" to the identity gate.
            if proof == CatalogProof::Text {
                if let Some(version) = track.version.as_deref().filter(|v| !v.trim().is_empty()) {
                    identity.title = format!("{} ({})", identity.title, version.trim());
                }
            }
            let album = track.album.as_ref();
            CatalogEdition {
                service_track_id: track.id.to_string(),
                identity,
                release_kind: ReleaseKind::from_provider_evidence(
                    album.and_then(|a| a.album_type.as_deref()),
                    album.and_then(|a| a.release_artist()).as_deref(),
                ),
            }
        })
        .collect();
    match rank_editions(expected, proof, &editions, coverage) {
        Ok(ranked) => {
            let ranked = match proof {
                CatalogProof::Text => {
                    prefer_catalog_isrc(ranked, catalog_isrc, |index| tracks[index].isrc.as_deref())
                }
                CatalogProof::Isrc => ranked,
            };
            ranked.first().map(|&index| tracks.swap_remove(index))
        }
        Err(reason) => {
            if !editions.is_empty() {
                tracing::warn!(
                    "[Tidal] {} hit(s) for '{}' but no edition can be chosen: {:?}",
                    editions.len(),
                    expected.title,
                    reason
                );
            }
            None
        }
    }
}

/// Exact `isrc` field and, when the duration is known, within 10 s of it.
fn exact_isrc_hits(tracks: Vec<TidalTrack>, isrc: &str, duration_ms: i64) -> Vec<TidalTrack> {
    tracks
        .into_iter()
        .filter(|track| {
            track
                .isrc
                .as_deref()
                .is_some_and(|found| found.eq_ignore_ascii_case(isrc))
                && (duration_ms <= 0
                    || (i64::from(track.duration) * 1000 - duration_ms).abs() <= 10_000)
        })
        .collect()
}

/// #664 / ADR-0003: the Tidal copy of a request without a usable locked item
/// that the identity and edition gate accepts: by exact `isrc` first, then by
/// title, artist and duration. There is no «first search result».
pub async fn discover_tidal_edition(
    downloader: &TidalDownloader,
    expected: &IdentityCandidate,
    isrc: Option<&str>,
) -> Result<TidalTrack> {
    let text = format!(
        "{} {}",
        syncify_core_domain::metadata::strip_artist_role_annotations(&expected.artist),
        expected.title
    );
    if let Some(isrc) = isrc.map(str::trim).filter(|s| !s.is_empty()) {
        let (mut raw, mut failed) = match downloader.search_candidates(isrc).await {
            Ok(raw) => (raw, false),
            Err(e) => {
                tracing::warn!("[Tidal] ISRC discovery failed: {}", e);
                (Vec::new(), true)
            }
        };
        let mut returned = raw.len();
        raw = exact_isrc_hits(raw, isrc, expected.duration_ms);
        // The bare ISRC is not indexed for every track: ask by text too.
        if raw.is_empty() && !expected.title.trim().is_empty() {
            let by_text = downloader.search_candidates(&text).await?;
            returned = by_text.len();
            failed = false;
            raw = exact_isrc_hits(by_text, isrc, expected.duration_ms);
        }
        let coverage = if failed {
            DiscoveryCoverage::Failed
        } else {
            coverage_of(returned, SEARCH_PAGE)
        };
        if let Some(track) =
            pick_tidal_edition(expected, CatalogProof::Isrc, raw, coverage, Some(isrc))
        {
            return Ok(track);
        }
    }

    if !expected.title.trim().is_empty() {
        let tracks = downloader.search_candidates(&text).await?;
        let coverage = coverage_of(tracks.len(), SEARCH_PAGE);
        if let Some(track) =
            pick_tidal_edition(expected, CatalogProof::Text, tracks, coverage, isrc)
        {
            return Ok(track);
        }
    }
    Err(anyhow!(
        "SourceIdentityMissing: no Tidal edition of '{} - {}' can be proven",
        expected.artist,
        expected.title
    ))
}

pub trait TidalOrchestratorExt {
    fn download_track(
        &self,
        request: &DownloadRequest,
        db_opt: Option<&sqlx::SqlitePool>,
        cancel_token: Option<&CancellationToken>,
    ) -> impl std::future::Future<Output = Result<DownloadResult>> + Send;
}

impl TidalOrchestratorExt for TidalDownloader {
    async fn download_track(
        &self,
        request: &DownloadRequest,
        db_opt: Option<&sqlx::SqlitePool>,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<DownloadResult> {
        let item_id = &request.item_id;
        PROGRESS_TRACKER.update(DownloadProgress::searching(item_id, "tidal"));

        // ED-04: an attached plan is an execution lock, not a hint. Fail
        // before network or DB side effects if dispatch disagrees with it.
        let planned = planned_tidal_account(request)?;
        if request.resolution_plan.is_some() && db_opt.is_none() {
            return Err(anyhow!(
                "AmbiguousSource: planned Tidal download requires database verification"
            ));
        }

        if let Some(db) = db_opt {
            let req = crate::services::tidal_pipeline::TidalSingleTrackRequest {
                track_id_or_query: if let Some(ref s_track_id) = request.service_track_id {
                    s_track_id.clone()
                } else if let Some(ref isrc) = request.isrc {
                    isrc.clone()
                } else {
                    format!("{} {}", request.track_name, request.artist_name)
                },
                requested_quality: Some(request.quality.clone()),
                output_dir: Some(request.output_dir.clone()),
                // Service fallback does not authorize a quality downgrade.
                allow_lossy_fallback: Some(request.allow_fallback && !request.strict_quality),
                hint_title: if request.track_name.is_empty() {
                    None
                } else {
                    Some(request.track_name.clone())
                },
                hint_artist: if request.artist_name.is_empty() {
                    None
                } else {
                    Some(request.artist_name.clone())
                },
                hint_album: if request.album_name.is_empty() {
                    None
                } else {
                    Some(request.album_name.clone())
                },
                hint_isrc: request.isrc.clone(),
                hint_duration_ms: if request.duration_ms > 0 {
                    Some(request.duration_ms)
                } else {
                    None
                },
                hint_track_number: if request.track_number > 0 {
                    Some(request.track_number)
                } else {
                    None
                },
                hint_disc_number: if request.disc_number > 0 {
                    Some(request.disc_number)
                } else {
                    None
                },
                hint_release_date: request.release_date.clone(),
                hint_track_id: request.canonical_track_id,
                // BD-9: the worker already opened a journal entry for this queued
                // download; hand its id over so the pipeline checkpoints the SAME row
                // instead of opening a competing second entry.
                operation_id: request.operation_id.clone(),
                account_id: planned,
                locked_account: planned.is_some(),
                artifact_policy: request.artifact_policy,
            };

            let item_id_clone = item_id.clone();
            let download_future =
                crate::services::tidal_pipeline::execute_tidal_single_track_download(
                    db,
                    req,
                    move |event| match event.status {
                        syncify_core_domain::events::PipelineStepStatus::Downloading => {
                            let speed_kbps = event
                                .speed_bytes_per_sec
                                .map(|s| s as f64 / 1024.0)
                                .unwrap_or(0.0);
                            PROGRESS_TRACKER.update(DownloadProgress::downloading_bytes(
                                &item_id_clone,
                                "tidal",
                                event.bytes_downloaded,
                                event.total_bytes,
                                speed_kbps,
                                speed_kbps,
                            ));
                        }
                        syncify_core_domain::events::PipelineStepStatus::Tagging => {
                            PROGRESS_TRACKER.update(DownloadProgress::finalizing(&item_id_clone));
                        }
                        _ => {}
                    },
                );

            // La descarga real ocurre dentro del pipeline (crate aparte). Al
            // abortar el futuro en el siguiente punto de await, el stream deja
            // de escribirse; el diario de recuperación reconcilia el staging.
            let res = match cancel_token {
                Some(token) => tokio::select! {
                    _ = token.cancelled() => {
                        PROGRESS_TRACKER.update(DownloadProgress::cancelled(item_id));
                        return Err(anyhow!("Download cancelled by user"));
                    }
                    res = download_future => res,
                },
                None => download_future.await,
            }
            .map_err(|e| anyhow!("Tidal pipeline failed: {}", e))?;

            return Ok(DownloadResult {
                file_path: res.file_path,
                bit_depth: res.bit_depth as i32,
                sample_rate: res.sample_rate as i32,
                title: res.title,
                artist: res.artist,
                album: res.album,
                release_date: request.release_date.clone(),
                // #860: la pista del ítem entregado (la que lleva el fichero), no
                // la de la petición; la verificación de un original refinado la
                // compara con la etiqueta.
                track_number: res.item_track_number.unwrap_or(request.track_number),
                disc_number: request.disc_number,
                // `isrc` etiqueta el fichero; el gate solo toma como evidencia
                // lo que la API dijo del ítem (#627, #664).
                isrc: res.isrc,
                item_isrc: res.item_isrc,
                item_duration_secs: res.item_duration_secs,
                item_release_id: res.item_release_id,
                item_release_kind: res.item_release_kind,
                // #939: el ítem que el pipeline bajó, que puede ser el
                // reemplazo verificado del fijado.
                item_service_track_id: (res.track_id > 0).then(|| res.track_id.to_string()),
                service: "tidal".to_string(),
                phase_timings: res.phase_timings,
                unsaved_files: res.unsaved_files,
                ..Default::default()
            });
        }

        // Fallback if no DB is attached
        let locked_id = request
            .service_track_id
            .as_deref()
            .and_then(|id| id.parse::<i64>().ok());
        let track_id = match locked_id {
            Some(id) => id,
            None => {
                let expected = IdentityCandidate::new(
                    request.track_name.clone(),
                    request.artist_name.clone(),
                    request.duration_ms,
                )
                .with_release(Some(request.album_name.clone()), Some(request.track_number));
                discover_tidal_edition(self, &expected, request.isrc.as_deref())
                    .await?
                    .id
            }
        };

        let stream_res = self
            .get_stream_resolution(
                track_id,
                Some(&request.quality),
                None,
                request.allow_fallback || !request.strict_quality,
            )
            .await?;

        let filename = format!(
            "{:02} - {}.{}",
            request.track_number,
            crate::services::tidal_pipeline::sanitize_filename_component(&request.track_name),
            stream_res.extension
        );
        let output_dir = Path::new(&request.output_dir);
        tokio::fs::create_dir_all(output_dir).await?;
        let output_path = output_dir.join(&filename);

        PROGRESS_TRACKER.update(DownloadProgress::downloading(item_id, "tidal", 0, 0));
        let download_future = self.download_audio_payload(&stream_res.url, &output_path);
        match cancel_token {
            Some(token) => tokio::select! {
                _ = token.cancelled() => {
                    let _ = tokio::fs::remove_file(&output_path).await;
                    PROGRESS_TRACKER.update(DownloadProgress::cancelled(item_id));
                    return Err(anyhow!("Download cancelled by user"));
                }
                res = download_future => res,
            },
            None => download_future.await,
        }?;

        let header_bytes = tokio::fs::read(&output_path).await.unwrap_or_default();
        if stream_res.codec == "FLAC"
            && !syncify_core_domain::byte_validators::AudioByteValidator::is_flac_magic(
                &header_bytes,
            )
            && !syncify_core_domain::byte_validators::AudioByteValidator::is_isobmff_container(
                &header_bytes,
            )
        {
            let _ = tokio::fs::remove_file(&output_path).await;
            return Err(anyhow!(
                "Downloaded audio failed FLAC/ISOBMFF magic verification"
            ));
        }

        // F3.4: Inspect STREAMINFO header from downloaded FLAC to extract true physical bit_depth and sample_rate
        let (real_bit_depth, real_sample_rate) = if stream_res.codec == "FLAC" {
            if let Some(info) =
                syncify_core_domain::byte_validators::AudioByteValidator::parse_flac_streaminfo(
                    &header_bytes,
                )
            {
                (info.bits_per_sample as i32, info.sample_rate as f64)
            } else if let Ok(tag) = metaflac::Tag::read_from_path(&output_path) {
                if let Some(info) = tag.get_streaminfo() {
                    (info.bits_per_sample as i32, info.sample_rate as f64)
                } else {
                    (stream_res.bit_depth as i32, stream_res.sample_rate)
                }
            } else {
                (stream_res.bit_depth as i32, stream_res.sample_rate)
            }
        } else {
            (stream_res.bit_depth as i32, stream_res.sample_rate)
        };

        if stream_res.codec == "FLAC" {
            PROGRESS_TRACKER.update(DownloadProgress::finalizing(item_id));
            let mut flac_meta = FlacMetadata {
                title: request.track_name.clone(),
                artist: request.artist_name.clone(),
                album: request.album_name.clone(),
                album_artist: request.album_artist.clone(),
                track_number: request.track_number as u32,
                track_total: request.total_tracks as u32,
                disc_number: request.disc_number as u32,
                disc_total: 1,
                isrc: request.isrc.clone(),
                release_date: request.release_date.clone(),
                // TASK-75: locked source identity + relational acoustic identifiers.
                musicbrainz_track_id: request.musicbrainz_recording_id.clone(),
                acoustid_fingerprint: request
                    .acoustid_fingerprint
                    .as_deref()
                    .map(str::trim)
                    .filter(|fp| !fp.is_empty())
                    .map(|fp| fp.to_string()),
                acoustid_id: request
                    .acoustid_fingerprint
                    .as_deref()
                    .and_then(derive_acoustid_id),
                audio_source: Some("Tidal".to_string()),
                bit_depth: Some(real_bit_depth),
                sample_rate: Some(real_sample_rate),
                download_date: Some(chrono::Utc::now().to_rfc3339()),
                quality_score: Some(
                    syncify_core_domain::quality::classify_audio_tier(
                        Some(real_bit_depth),
                        Some(real_sample_rate as i32),
                        None,
                        Some("FLAC"),
                    )
                    .as_str()
                    .to_string(),
                ),
                ..Default::default()
            };
            // SB03 (#198): política de write_*; sin BD en este brazo cae a los
            // defaults de fábrica (histórico).
            let tag_prefs = if let Some(db) = db_opt {
                crate::services::tag_writer::load_tag_policy(db).await
            } else {
                crate::models::MetadataPreferences::default()
            };
            crate::services::tag_writer::apply_tag_policy(&mut flac_meta, &tag_prefs);
            let tag_opts = crate::services::tag_writer::tag_write_options(&tag_prefs);
            let _ = file_io::tag_flac(&output_path, flac_meta, tag_opts).await;
            // D-03: this no-DB fallback is a FLAC write path too, so the cover art is
            // sanitized here as well. There is no ledger to record into on this branch,
            // which the service reports as an error log instead of swallowing the loss.
            let cover_ctx = crate::services::flac_cover_sanitizer::FlacCoverSanitizeContext {
                provenance: "tidal.downloader_fallback".to_string(),
                download_id: None,
                track_id: Some(track_id),
            };
            if let Err(sanitize_err) =
                crate::services::flac_cover_sanitizer::sanitize_and_audit_flac_cover_art(
                    None,
                    &output_path,
                    &cover_ctx,
                )
                .await
            {
                tracing::warn!(error = %sanitize_err, path = %output_path.display(), "[Tidal] FLAC cover sanitization failed (non-fatal)");
            }
        } else {
            PROGRESS_TRACKER.update(DownloadProgress::finalizing(item_id));
            let acoustid_fingerprint = request
                .acoustid_fingerprint
                .as_deref()
                .map(str::trim)
                .filter(|fp| !fp.is_empty())
                .map(|fp| fp.to_string());
            let mp4_meta = crate::services::mp4_writer::Mp4Metadata {
                title: request.track_name.clone(),
                artist: request.artist_name.clone(),
                album: request.album_name.clone(),
                album_artist: request.album_artist.clone(),
                track_number: request.track_number as u32,
                track_total: request.total_tracks as u32,
                disc_number: request.disc_number as u32,
                disc_total: 1,
                isrc: request.isrc.clone(),
                release_date: request.release_date.clone(),
                // TASK-75: locked source identity + relational acoustic identifiers.
                musicbrainz_track_id: request.musicbrainz_recording_id.clone(),
                acoustid_id: acoustid_fingerprint.as_deref().and_then(derive_acoustid_id),
                acoustid_fingerprint,
                audio_source: Some("Tidal".to_string()),
                ..Default::default()
            };
            let _ = file_io::tag_mp4(&output_path, mp4_meta).await;
        }

        Ok(DownloadResult {
            file_path: output_path.to_string_lossy().to_string(),
            bit_depth: real_bit_depth,
            sample_rate: real_sample_rate as i32,
            title: request.track_name.clone(),
            artist: request.artist_name.clone(),
            album: request.album_name.clone(),
            release_date: request.release_date.clone(),
            track_number: request.track_number,
            disc_number: request.disc_number,
            isrc: request.isrc.clone(),
            service: "tidal".to_string(),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    fn text_hit(id: i64, album: &str, track_number: i32, isrc: &str) -> super::TidalTrack {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "title": "Mr. Sandman",
            "duration": 150,
            "isrc": isrc,
            "artist": { "name": "The Chordettes" },
            "album": { "title": album },
            "trackNumber": track_number,
        }))
        .expect("tidal track")
    }

    /// #939 (punto 2): por texto, con el ISRC del catálogo conocido, la copia
    /// con ese ISRC gana a la que coincide por álbum y posición (otro
    /// recopilatorio con otra grabación). Sin ISRC, el álbum sigue mandando.
    #[test]
    fn text_discovery_prefers_the_catalog_isrc_over_album_and_position() {
        use crate::download::edition_gate::CatalogProof;
        use crate::download::identity::IdentityCandidate;
        use crate::download::resolver::DiscoveryCoverage;

        let expected = IdentityCandidate::new("Mr. Sandman", "The Chordettes", 150_000)
            .with_release(Some("Golden Memories".to_string()), Some(7));
        let hits = || {
            vec![
                text_hit(1, "Golden Memories", 7, "USA560790989"),
                text_hit(2, "Oldies Collection", 3, "ES64E2403644"),
            ]
        };

        let by_album = super::pick_tidal_edition(
            &expected,
            CatalogProof::Text,
            hits(),
            DiscoveryCoverage::Complete,
            None,
        )
        .expect("a copy without the isrc hint");
        assert_eq!(by_album.id, 1, "without an ISRC the album decides");

        let by_isrc = super::pick_tidal_edition(
            &expected,
            CatalogProof::Text,
            hits(),
            DiscoveryCoverage::Complete,
            Some("ES64E2403644"),
        )
        .expect("a copy with the isrc hint");
        assert_eq!(
            by_isrc.id, 2,
            "the catalog ISRC outranks album and position"
        );
    }

    #[tokio::test]
    async fn test_tidal_multi_account_fallback_priority_and_exclusivity() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("memory db");

        sqlx::query("CREATE TABLE services (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);")
            .execute(&pool)
            .await
            .unwrap();

        sqlx::query(
            "CREATE TABLE accounts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                service_id INTEGER NOT NULL REFERENCES services(id),
                display_name TEXT,
                email TEXT,
                is_active INTEGER DEFAULT 1,
                credentials_invalid INTEGER DEFAULT 0,
                invalid_reason TEXT,
                last_auth_error TEXT,
                last_auth_error_at TEXT,
                credentials_json TEXT,
                last_synced TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                streaming_entitled INTEGER NOT NULL DEFAULT -1,
                entitlement_checked_at TEXT,
                -- #85: ciclo de vida de cuenta; el fixture replica la migración 0107.
                state TEXT NOT NULL DEFAULT 'enabled',
                -- #443: vigencia de suscripción; el fixture replica la migración 0127.
                subscription_status TEXT NOT NULL DEFAULT 'unknown',
                subscription_valid_until TEXT,
                subscription_checked_at TEXT
            );",
        )
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query("INSERT INTO services (id, name) VALUES (1, 'tidal');")
            .execute(&pool)
            .await
            .unwrap();

        let _ = crate::crypto::init_crypto([42u8; 32]);
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();

        // Account 1: Active, but empty access token (invalid)
        let creds_active =
            crate::crypto::encrypt(r#"{"access_token":"","token_expiry":0.0}"#).unwrap();
        // Account 2: Inactive sibling, with valid non-expired access token
        let future_expiry = now_secs + 3600.0;
        let creds_sibling_json = format!(
            r#"{{"access_token":"tidal_valid_token_12345","token_expiry":{},"country_code":"US"}}"#,
            future_expiry
        );
        let creds_sibling = crate::crypto::encrypt(&creds_sibling_json).unwrap();

        sqlx::query(
            "INSERT INTO accounts (id, service_id, email, is_active, credentials_json) VALUES (1, 1, 'acc1@tidal.com', 1, ?);"
        )
        .bind(creds_active)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO accounts (id, service_id, email, is_active, credentials_json) VALUES (2, 1, 'acc2@tidal.com', 0, ?);"
        )
        .bind(creds_sibling)
        .execute(&pool)
        .await
        .unwrap();

        // 1. Fallback account order must prioritize active account first, then sibling account
        let fallback_ids =
            crate::commands::accounts::get_service_fallback_account_ids(&pool, "tidal", None)
                .await
                .expect("fallback ids");
        assert_eq!(fallback_ids, vec![1, 2]);

        // 2. resolve_and_refresh_gui_credentials_for_account with Some(2) successfully resolves the inactive sibling
        let http_client = reqwest::Client::new();
        let (resolved_creds, account_name) =
            crate::services::tidal_pipeline::resolve_and_refresh_gui_credentials_for_account(
                &pool,
                &http_client,
                Some(2),
                false,
            )
            .await;

        let creds = resolved_creds.expect("sibling credentials must be resolvable");
        assert_eq!(creds.access_token, "tidal_valid_token_12345");
        assert_eq!(creds.country_code.as_deref(), Some("US"));
        assert_eq!(account_name.as_deref(), Some("acc2@tidal.com"));

        // 3. Crucial invariant: is_active in SQLite must NEVER be altered by fallback resolution
        let (active_id,): (i64,) =
            sqlx::query_as("SELECT id FROM accounts WHERE service_id = 1 AND is_active = 1")
                .fetch_one(&pool)
                .await
                .expect("active account");
        assert_eq!(
            active_id, 1,
            "is_active exclusivity in SQLite must remain preserved"
        );

        let (inactive_id,): (i64,) =
            sqlx::query_as("SELECT id FROM accounts WHERE service_id = 1 AND is_active = 0")
                .fetch_one(&pool)
                .await
                .expect("inactive account");
        assert_eq!(inactive_id, 2, "sibling account remains inactive in SQLite");
    }
}

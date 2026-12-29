// Qobuz downloader - deterministic request signing, token resolution, and audio downloads

use crate::download::complements::{Complements, CoverRequest, LyricsRequest};
use crate::download::edition_gate::{coverage_of, rank_editions, CatalogEdition, CatalogProof};
use crate::download::file_io::{embed_flac_lyrics, restore_flac_sidecars, tag_flac};
use crate::download::http_client::{
    calculate_backoff_with_jitter, create_http_client, get_user_agent, parse_retry_after,
};
use crate::download::identity::{identity_conflicts, IdentityCandidate};
use crate::download::lyrics::{LyricsDelivery, LyricsResolution, LyricsSyncType, ResolutionStatus};
use crate::download::progress::{
    ByteStreamTracker, DownloadPhase, DownloadPhaseTracker, DownloadProgress, DownloadRequest,
    DownloadResult, PROGRESS_TRACKER,
};
use crate::download::promotion::promote_file;
use crate::download::resolver::{DiscoveryCoverage, ReleaseKind};
use crate::download::sidecars::{album_root_of_disc, is_non_empty_file, UnsavedSidecars};
use crate::download::tag_title::tag_title;
use crate::services::account_subscription::record_delivery;
use crate::services::animated_cover::{resolve_and_download_animated_cover, AnimatedCoverStatus};
use crate::services::enrichment::{EnrichmentEngine, OriginTrackMetadata};
use crate::services::qobuz::{qobuz_api_base, QOBUZ_APP_ID, QOBUZ_APP_SECRET};
use crate::services::rate_limiter::GLOBAL_RATE_LIMITER;
use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;
use syncify_core_domain::byte_validators::AudioByteValidator;
use syncify_core_domain::errors::ErrorTaxonomy;
use syncify_core_domain::layout::sanitize_filename;
use syncify_core_domain::library_signals::{impostor_markers, TrackText};
use syncify_core_domain::quality::FormatId;
use syncify_core_domain::{FolderFileTemplateConfig, LibraryLayout, TrackLayoutContext};
use syncify_flac_writer::FlacMetadata;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

/// Qobuz Authentication Status
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QobuzAuthStatus {
    RequiresAuth(String),
}

/// Stream URL Origin Source
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamUrlSource {
    QobuzOfficial,
    ProxyFallback(String),
}

/// Resolved Stream Info
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamResolution {
    pub url: String,
    pub source: StreamUrlSource,
    pub format_id: String,
}

/// Page size of every `track/search`; a full page may hide further copies.
const SEARCH_PAGE: usize = 50;

pub use crate::services::qobuz_wire::{
    build_request_signature, sign_api_request, QobuzAlbum, QobuzArtist, QobuzGenre, QobuzGoodie,
    QobuzImage, QobuzLabel, QobuzPerformer, QobuzSearchResponse, QobuzTrack, QobuzTracksContainer,
};

/// The shared models let the library sync read incomplete items. A download needs
/// these fields to tell which recording it got, so an answer without them fails.
fn require_fields(entity: &serde_json::Value, fields: &[(&str, &str)]) -> Result<()> {
    for (parent, field) in fields {
        let Some(parent_value) = entity.pointer(parent).filter(|value| !value.is_null()) else {
            continue;
        };
        if parent_value.get(field).is_none_or(|value| value.is_null()) {
            return Err(anyhow!(
                "error decoding Qobuz response: missing field `{parent}/{field}`"
            ));
        }
    }
    Ok(())
}

/// The sync needs the album id; for a download it is optional.
fn default_album_id(album: Option<&mut serde_json::Value>) {
    if let Some(album) = album.and_then(serde_json::Value::as_object_mut) {
        let id = album.entry("id").or_insert(serde_json::Value::Null);
        if id.is_null() {
            *id = "".into();
        }
    }
}

fn decode_track(mut track: serde_json::Value) -> Result<QobuzTrack> {
    require_fields(
        &track,
        &[
            ("", "title"),
            ("", "duration"),
            ("/performer", "name"),
            ("/composer", "name"),
            ("/album", "title"),
            ("/album/artist", "name"),
            ("/album/genre", "name"),
        ],
    )?;
    default_album_id(track.get_mut("album"));
    Ok(serde_json::from_value(track)?)
}

fn decode_album(mut album: serde_json::Value) -> Result<QobuzAlbum> {
    require_fields(
        &album,
        &[("", "title"), ("/artist", "name"), ("/genre", "name")],
    )?;
    default_album_id(Some(&mut album));
    Ok(serde_json::from_value(album)?)
}

fn decode_search(mut response: serde_json::Value) -> Result<QobuzSearchResponse> {
    let Some(tracks) = response
        .get_mut("tracks")
        .filter(|tracks| !tracks.is_null())
    else {
        return Ok(QobuzSearchResponse { tracks: None });
    };
    let Some(serde_json::Value::Array(items)) = tracks.get_mut("items").map(|i| i.take()) else {
        return Err(anyhow!(
            "error decoding Qobuz response: missing field `tracks/items`"
        ));
    };
    let items = items
        .into_iter()
        .map(decode_track)
        .collect::<Result<Vec<_>>>()?;
    let total = items.len() as i32;
    Ok(QobuzSearchResponse {
        tracks: Some(QobuzTracksContainer { items, total }),
    })
}

/// Download URL response from proxy API
#[derive(Debug, Deserialize)]
struct StreamResponse {
    url: Option<String>,
}

/// Map quality string to Qobuz format_id (deterministic cascade).
///
/// The tier table lives in `syncify_core_domain::quality::FormatId`, so this
/// wrapper only supplies the default: an unrecognized token asks for 16-bit /
/// 44.1 kHz FLAC.
pub fn map_quality_to_format_id(quality: &str) -> &'static str {
    FormatId::from_qobuz_quality_token(quality)
        .unwrap_or(FormatId::LosslessCd)
        .qobuz_format_id()
}

/// Map quality string to allowed Qobuz format_ids in cascade order (identical to CLI).
///
/// Unrecognized tokens start the cascade at the best tier the account may have,
/// so the official endpoint can still answer with whatever it holds.
pub fn map_quality_to_allowed_format_ids_with_lossy_fallback(
    quality: &str,
    allow_lossy_fallback: bool,
) -> &'static [&'static str] {
    FormatId::from_qobuz_quality_token(quality)
        .unwrap_or(FormatId::HiResLossless)
        .qobuz_cascade(allow_lossy_fallback)
}

/// Marks an audio link that Qobuz's file server refused.
const STREAM_REFUSED: &str = "Qobuz's audio server refused the link";

/// Classifies a failed audio transfer onto the shared error taxonomy, so the
/// retry decision (`is_retryable`), the retry budget (`max_attempts`), the wait
/// (`retry_delay_sec`) and the user-facing text (`ui_message`) all come from the
/// domain instead of being decided by hand here.
///
/// The audio link is signed and carries no session token, so a 401/403 here says
/// nothing about the account: a new link can still work. Rejected credentials
/// show up when that link is requested (`get_official_download_url`).
///
/// The HTTP status is kept verbatim in every message: the download worker and the
/// queue retry commands classify failures by scanning those messages.
pub fn classify_qobuz_http_failure(status: reqwest::StatusCode, item_id: &str) -> ErrorTaxonomy {
    let provider = "qobuz".to_string();
    if status == reqwest::StatusCode::UNAUTHORIZED || status == reqwest::StatusCode::FORBIDDEN {
        return ErrorTaxonomy::TemporaryNetworkFailure {
            endpoint: format!("qobuz stream (HTTP {})", status),
            message: format!("{} (HTTP {})", STREAM_REFUSED, status),
        };
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return ErrorTaxonomy::RateLimited {
            provider,
            retry_after_sec: None,
        };
    }
    if status.is_server_error() || status == reqwest::StatusCode::REQUEST_TIMEOUT {
        return ErrorTaxonomy::TemporaryNetworkFailure {
            endpoint: format!("qobuz stream (HTTP {})", status),
            message: format!("Qobuz returned HTTP {}", status),
        };
    }
    ErrorTaxonomy::UnavailableFromProvider {
        provider,
        item_id: item_id.to_string(),
        reason: format!("Qobuz returned HTTP {}", status),
    }
}

/// Read the first MPEG-1 Layer III frame bitrate, skipping a bounded ID3v2 tag.
/// An MP3 header alone does not establish the 320 kbps minimum quality floor.
fn mp3_first_frame_bitrate_kbps(header: &[u8]) -> Option<u32> {
    let start = if header.starts_with(b"ID3") && header.len() >= 10 {
        if header[6..10].iter().any(|byte| byte & 0x80 != 0) {
            return None;
        }
        let tag_len = ((header[6] as usize) << 21)
            | ((header[7] as usize) << 14)
            | ((header[8] as usize) << 7)
            | header[9] as usize;
        10 + tag_len + if header[5] & 0x10 != 0 { 10 } else { 0 }
    } else {
        0
    };
    const MPEG1_LAYER3_KBPS: [u32; 16] = [
        0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
    ];
    if start + 4 > header.len() {
        return None;
    }
    header[start..].windows(4).take(4096).find_map(|frame| {
        if frame[0] == 0xff && frame[1] & 0xfe == 0xfa {
            let bitrate = MPEG1_LAYER3_KBPS[(frame[2] >> 4) as usize];
            let sample_rate = (frame[2] >> 2) & 0x03;
            (bitrate > 0 && sample_rate != 0x03).then_some(bitrate)
        } else {
            None
        }
    })
}

/// Accept only bytes matching the resolved format. A successful getFileUrl response
/// does not prove that the URL carries the full track: Qobuz may serve an MP3
/// sample for a requested FLAC. Never promote that sample as a complete track.
fn validate_qobuz_audio_payload(
    format_id: &str,
    header: &[u8],
    bytes: u64,
    duration_ms: i64,
) -> Result<()> {
    if format_id != "5" {
        if AudioByteValidator::is_flac_magic(header) {
            // A real FLAC is not a preview just because its byte size is small:
            // compression varies widely. Only reject a demonstrably short stream
            // when STREAMINFO reports both sample count and sample rate.
            if let Some(info) = AudioByteValidator::parse_flac_streaminfo(header) {
                if info.sample_rate > 0
                    && info.total_samples > 0
                    && duration_ms >= 60_000
                    && (info.total_samples as u128) * 1_000
                        < (duration_ms as u128 / 2) * info.sample_rate as u128
                    && (info.total_samples as u128) * 1_000 <= 45_000 * info.sample_rate as u128
                {
                    return Err(anyhow!(ErrorTaxonomy::QobuzPreviewPayload {
                        requested_format: format!("FLAC format_id={}", format_id),
                        obtained_format: "short FLAC".to_string(),
                        reason: "FLAC STREAMINFO is shorter than the catalogued full track"
                            .to_string(),
                    }
                    .ui_message()));
                }
            }
            return Ok(());
        }
        if AudioByteValidator::is_mp3_magic(header) {
            return Err(anyhow!(ErrorTaxonomy::QobuzPreviewPayload {
                requested_format: format!("FLAC format_id={}", format_id),
                obtained_format: "MP3".to_string(),
                reason: "stream URL returned lossy audio, not a full lossless track".to_string(),
            }
            .ui_message()));
        }
        return Err(anyhow!(
            "InvalidAudioPayload: Qobuz FLAC format_id={} stream has no FLAC magic",
            format_id
        ));
    }

    if !AudioByteValidator::is_mp3_magic(header) {
        return Err(anyhow!(
            "InvalidAudioPayload: Qobuz format_id=5 stream has no MP3 magic"
        ));
    }
    // A short sample (including a 1.2 MB / ~30s preview) cannot be a full
    // 320 kbps track. Also require an actual 320 kbps frame: size alone could
    // otherwise let a lower-quality MP3 or large ID3 artwork through.
    // Leave a small allowance for Xing/LAME padding and metadata; real 320
    // kbps payloads need not have exactly 40 bytes per catalogued millisecond.
    if duration_ms <= 0
        || (bytes as u128) * 8 < (duration_ms as u128) * 300
        || mp3_first_frame_bitrate_kbps(header) != Some(320)
    {
        return Err(anyhow!(ErrorTaxonomy::QobuzPreviewPayload {
            requested_format: "MP3 320 format_id=5".to_string(),
            obtained_format: "MP3 short/under 320 kbps".to_string(),
            reason: "payload cannot cover the full track duration at the 320 kbps floor"
                .to_string(),
        }
        .ui_message()));
    }
    Ok(())
}

/// Read only a bounded prefix. The full staging file may be hundreds of MB.
async fn validate_staged_qobuz_payload(
    staging_path: &Path,
    format_id: &str,
    duration_ms: i64,
) -> Result<Vec<u8>> {
    let mut file = File::open(staging_path).await?;
    let bytes = file.metadata().await?.len();
    let mut header = vec![0u8; bytes.min(64 * 1024) as usize];
    file.read_exact(&mut header).await?;
    validate_qobuz_audio_payload(format_id, &header, bytes, duration_ms)?;
    Ok(header)
}

/// Punto 2: ¿el fallo de payload es evidencia sobre la CUENTA que sirvió el
/// stream (sample de 30 s, MP3 para un FLAC pedido, FLAC truncado) y no una
/// propiedad de la pista/edición?
///
/// Usa el mismo marcador que `classify_attempt_failure`
/// (`ReResolutionTrigger::QobuzPreview`): cuando el payload prueba que ESTA
/// cuenta sirvió un preview, otra cuenta candidata del plan (mismo servicio,
/// MISMA edición, entitlement distinto) puede entregar el flujo completo. Un
/// `InvalidAudioPayload` (sin magic reconocible) NO entra aquí: puede ser un
/// corte de red y no acredita nada contra la cuenta.
fn is_account_scoped_payload_failure(error: &anyhow::Error) -> bool {
    error.to_string().contains("QobuzPreviewPayload")
}

/// ¿El proveedor rechazó a la CUENTA (credenciales o 401/403) sin llegar a decir
/// nada de la pista?
fn is_account_rejection(error: &anyhow::Error) -> bool {
    let text = error.to_string();
    text.starts_with("RequiresAuth") || text.contains("HTTP 401") || text.contains("HTTP 403")
}

/// ¿El fallo del stream oficial es la sesión caducada o rechazada?
fn rejects_the_session(error: &str) -> bool {
    crate::services::session_verdict::is_blocked_response(error)
        || crate::services::session_verdict::expired_service(error).is_some()
        || error.contains("RequiresAuth")
        || crate::download::resolver::mentions_auth_status(error)
}

/// El cuerpo de una respuesta de error: si dice que la cuenta está bloqueada,
/// se anota y ese es el error.
async fn account_block(response: reqwest::Response, token: Option<&str>) -> Option<anyhow::Error> {
    let header = |name| {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
    };
    let encoding = header(reqwest::header::CONTENT_ENCODING);
    let kind = header(reqwest::header::CONTENT_TYPE);
    let bytes = response.bytes().await.ok()?;
    let body = crate::services::qobuz::format_qobuz_error_body(
        &bytes,
        encoding.as_deref(),
        kind.as_deref(),
    );
    if !crate::services::session_verdict::is_blocked_response(&body) {
        return None;
    }
    if let Some(token) = token {
        crate::services::session_verdict::report_blocked(token).await;
    }
    Some(anyhow!(crate::services::session_verdict::blocked_error(
        "qobuz"
    )))
}

/// Un token ya rechazado no se vuelve a enviar.
fn refuse_rejected_token(token: Option<&str>) -> Result<()> {
    match token.and_then(crate::services::session_verdict::refusal) {
        Some(refused) => Err(anyhow!(refused)),
        None => Ok(()),
    }
}

/// Guarda el fallo de una cuenta candidata. El rechazo de una cuenta no tapa lo
/// que otra ya dijo de la pista: un 404 seguido de un 403 sigue siendo un 404.
fn record_candidate_failure(last_error: &mut Option<anyhow::Error>, error: anyhow::Error) {
    let keeps_previous = is_account_rejection(&error)
        && last_error
            .as_ref()
            .is_some_and(|previous| !is_account_rejection(previous));
    if !keeps_previous {
        *last_error = Some(error);
    }
}

/// Quita las cuentas marcadas `credentials_invalid` mientras quede una sana. Si
/// todas están marcadas (o no se pudo leer la marca) la lista no cambia.
async fn without_rejected_accounts(pool: &sqlx::SqlitePool, ids: Vec<i64>) -> Vec<i64> {
    // Cambiar de cuenta ante un bloqueo sería esquivarlo.
    if crate::services::session_verdict::is_provider_blocked(pool, "qobuz").await {
        return Vec::new();
    }
    let rejected: Vec<i64> = match sqlx::query_scalar(
        "SELECT id FROM accounts WHERE IFNULL(credentials_invalid, 0) <> 0",
    )
    .fetch_all(pool)
    .await
    {
        Ok(rejected) => rejected,
        Err(e) => {
            warn!(error = %e, "Could not read which Qobuz accounts need to be reconnected");
            return ids;
        }
    };
    let healthy: Vec<i64> = ids
        .iter()
        .copied()
        .filter(|id| !rejected.contains(id))
        .collect();
    if healthy.is_empty() {
        ids
    } else {
        healthy
    }
}

/// Start offset of a `Content-Range: bytes <start>-<end>/<total>` header.
fn parse_content_range_start(value: &str) -> Option<u64> {
    let range = value.trim().strip_prefix("bytes")?.trim_start();
    let (start, _) = range.split_once('-')?;
    start.trim().parse().ok()
}

/// Qobuz downloader using official signed API with proxy fallback
pub struct QobuzDownloader {
    client: Client,
    app_id: String,
    app_secret: String,
}

impl QobuzDownloader {
    pub fn new() -> Self {
        let app_id = std::env::var("QOBUZ_APP_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| QOBUZ_APP_ID.to_string());

        let app_secret = std::env::var("QOBUZ_APP_SECRET")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && s != "05a4851e74ee47fda346f50cfdfc4f09")
            .unwrap_or_else(|| QOBUZ_APP_SECRET.to_string());

        Self {
            client: create_http_client(),
            app_id,
            app_secret,
        }
    }

    /// Resolve Qobuz user auth token exclusively from SQLite accounts table (same logic as service.rs)
    pub async fn resolve_token(
        &self,
        db_opt: Option<&sqlx::SqlitePool>,
    ) -> Result<String, QobuzAuthStatus> {
        let pool = match db_opt {
            Some(p) => p,
            None => {
                return Err(QobuzAuthStatus::RequiresAuth(
                    "No database pool provided to resolve Qobuz account. Please log in via Syncify.".to_string(),
                ));
            }
        };

        self.resolve_token_for_account(pool, None).await
    }

    /// Token para consultar el catálogo: el de la primera cuenta sana en el orden
    /// de descarga, o el de la cuenta activa si ninguna resuelve.
    pub async fn resolve_catalog_token(
        &self,
        db: Option<&sqlx::SqlitePool>,
    ) -> Result<String, QobuzAuthStatus> {
        if let Some(pool) = db {
            for account_id in Self::fallback_accounts(pool).await {
                if let Ok(token) = self.resolve_token_for_account(pool, Some(account_id)).await {
                    return Ok(token);
                }
            }
        }
        self.resolve_token(db).await
    }

    /// Cuentas que pueden descargar sin plan, en orden de preferencia.
    async fn fallback_accounts(pool: &sqlx::SqlitePool) -> Vec<i64> {
        let ids = crate::commands::accounts::get_service_fallback_account_ids(pool, "qobuz", None)
            .await
            .unwrap_or_default();
        without_rejected_accounts(pool, ids).await
    }

    /// Resolve Qobuz user auth token for a specific account ID or the active account if None.
    pub async fn resolve_token_for_account(
        &self,
        pool: &sqlx::SqlitePool,
        account_id: Option<i64>,
    ) -> Result<String, QobuzAuthStatus> {
        if crate::services::session_verdict::is_provider_blocked(pool, "qobuz").await {
            return Err(QobuzAuthStatus::RequiresAuth(
                crate::services::session_verdict::blocked_error("qobuz"),
            ));
        }
        // Query Qobuz account from SQLite
        let account: Result<(i64, String), _> = if let Some(aid) = account_id {
            sqlx::query_as(
                "SELECT a.id, a.credentials_json FROM accounts a
                 JOIN services s ON s.id = a.service_id
                 WHERE LOWER(s.name) = 'qobuz' AND a.id = ?
                 LIMIT 1",
            )
            .bind(aid)
            .fetch_one(pool)
            .await
        } else {
            sqlx::query_as(
                "SELECT a.id, a.credentials_json FROM accounts a
                 JOIN services s ON s.id = a.service_id
                 WHERE LOWER(s.name) = 'qobuz' AND a.is_active = 1
                 ORDER BY a.id DESC LIMIT 1",
            )
            .fetch_one(pool)
            .await
        };

        let (_account_id, encrypted_json) = match account {
            Ok(acc) => acc,
            Err(_) => {
                return Err(QobuzAuthStatus::RequiresAuth(
                    "Your Qobuz account is disconnected. Sign in again in Syncify (Settings > Accounts).".to_string(),
                ));
            }
        };

        // Decrypt using application Keychain crypto (same as service.rs / auth.rs)
        let decrypted = match crate::crypto::decrypt(&encrypted_json) {
            Ok(d) => d,
            Err(e) => {
                return Err(QobuzAuthStatus::RequiresAuth(format!(
                    "Failed to decrypt Qobuz credentials: {}. Please re-authenticate in Syncify.",
                    e
                )));
            }
        };

        let creds: serde_json::Value = match serde_json::from_str(&decrypted) {
            Ok(c) => c,
            Err(e) => {
                return Err(QobuzAuthStatus::RequiresAuth(format!(
                    "Invalid Qobuz credentials JSON: {}. Please re-authenticate in Syncify.",
                    e
                )));
            }
        };

        /// Validate that a Qobuz auth token is usable (filters browser cookie artifacts)
        fn is_viable_qobuz_token(token: &str) -> bool {
            let t = token.trim();
            if t.is_empty() || t == "browser_cookies" || t == "null" || t == "undefined" {
                return false;
            }
            if t.starts_with('{') || t.starts_with('[') || t.starts_with("eyJ") {
                return false;
            }
            if t.len() < 16 {
                return false;
            }
            !t.chars().any(|c| c.is_whitespace())
        }

        // Extract token matching service.rs logic
        let stored_token = creds["user_auth_token"]
            .as_str()
            .or_else(|| creds["auth_token"].as_str())
            .or_else(|| creds["access_token"].as_str());

        if let Some(token) = stored_token {
            if is_viable_qobuz_token(token) {
                return Ok(token.trim().to_string());
            }
        }

        // Check environment variable fallback
        if let Ok(env_token) = std::env::var("QOBUZ_USER_TOKEN") {
            if is_viable_qobuz_token(&env_token) {
                return Ok(env_token.trim().to_string());
            }
        }

        // If token is missing / browser_cookies, check if username and password exist to perform API login
        let username = creds["username"].as_str();
        let password = creds["password"].as_str();

        if let (Some(user), Some(pass)) = (username, password) {
            if !user.trim().is_empty() && !pass.trim().is_empty() {
                info!("[Qobuz] Performing direct login with stored username/password...");
                let client =
                    crate::services::QobuzClient::new(self.app_id.clone(), self.app_secret.clone());
                match client.login_with_streaming_entitlement(user, pass).await {
                    Ok((fresh_token, entitlement)) => {
                        if let Some(can_stream) = entitlement {
                            let value: i64 = if can_stream { 1 } else { 0 };
                            // Login already happened for a missing token. Record only
                            // evidence from that response; never demote on failure.
                            if let Err(e) = sqlx::query(
                                "UPDATE accounts SET streaming_entitled = ? WHERE id = ?",
                            )
                            .bind(value)
                            .bind(_account_id)
                            .execute(pool)
                            .await
                            {
                                warn!(account_id = _account_id, error = %e, "Could not persist Qobuz streaming entitlement");
                            }
                        }
                        return Ok(fresh_token);
                    }
                    Err(e) => {
                        return Err(QobuzAuthStatus::RequiresAuth(
                            format!("Qobuz auto-login failed: {}. Please re-authenticate in Settings > Accounts.", e),
                        ));
                    }
                }
            }
        }

        Err(QobuzAuthStatus::RequiresAuth(
            "No valid Qobuz auth token found in stored credentials. Please log in via Settings > Accounts.".to_string(),
        ))
    }

    /// Get available proxy APIs (decoded from base64)
    fn get_proxy_apis() -> Vec<String> {
        let encoded_apis = [
            "aHR0cHM6Ly9xb2J1ei5raW5vcGx1cy5vbmxpbmUvdHJhY2svZ2V0P2lkPQ==",
            "aHR0cHM6Ly9xb2J1ei1hcGkuYmluaW11bS5vcmcvdHJhY2svZ2V0P2lkPQ==",
            "ZGFiLnllZXQuc3UvYXBpL3N0cmVhbT90cmFja0lkPQ==", // dab.yeet.su
            "ZGFibXVzaWMueHl6L2FwaS9zdHJlYW0/dHJhY2tJZD0=", // dabmusic.xyz
        ];

        encoded_apis
            .iter()
            .filter_map(|encoded| {
                BASE64.decode(encoded).ok().and_then(|bytes| {
                    let s = String::from_utf8(bytes).ok()?;
                    if s.starts_with("http") {
                        Some(s)
                    } else {
                        Some(format!("https://{}", s))
                    }
                })
            })
            .collect()
    }

    /// Primary official Qobuz `track/getFileUrl` endpoint (requires valid user_auth_token)
    /// Tries allowed format IDs in cascade order (identical to CLI parity)
    pub async fn get_official_download_url(
        &self,
        track_id: i64,
        quality: &str,
        user_auth_token: &str,
        allow_fallback: bool,
    ) -> Result<StreamResolution> {
        if user_auth_token.trim().is_empty() {
            return Err(anyhow!(
                "Cannot query official Qobuz stream URL: user_auth_token is empty"
            ));
        }

        let allowed_formats =
            map_quality_to_allowed_format_ids_with_lossy_fallback(quality, allow_fallback);
        let track_id_str = track_id.to_string();
        let mut last_error = String::new();

        for format_id in allowed_formats {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs()
                .to_string();

            let sig = build_request_signature(format_id, &track_id_str, &ts, &self.app_secret);

            let get_url = format!(
                "{}/track/getFileUrl?format_id={}&intent=stream&track_id={}&request_ts={}&request_sig={}",
                qobuz_api_base(), format_id, track_id_str, ts, sig
            );

            debug!(
                "[Qobuz] Requesting stream URL for format_id={} track_id={}",
                format_id, track_id_str
            );

            refuse_rejected_token(Some(user_auth_token))?;
            let response = self
                .client
                .get(&get_url)
                .header("X-App-Id", &self.app_id)
                .header("X-User-Auth-Token", user_auth_token)
                .send()
                .await;

            match response {
                Ok(resp) => {
                    let status = resp.status();
                    if status == reqwest::StatusCode::UNAUTHORIZED
                        || status == reqwest::StatusCode::FORBIDDEN
                    {
                        let error_body = resp.text().await.unwrap_or_default();
                        if crate::services::session_verdict::is_blocked_response(&error_body) {
                            crate::services::session_verdict::report_blocked(user_auth_token).await;
                            return Err(anyhow!(crate::services::session_verdict::blocked_error(
                                "qobuz"
                            )));
                        }
                        warn!(
                            "[Qobuz] Token expired or unauthorized (HTTP {}): {}",
                            status, error_body
                        );
                        return Err(anyhow!("RequiresAuth: Qobuz token expired (HTTP {}). Please re-authenticate via Settings > Accounts.", status));
                    }

                    if status.is_success() {
                        if let Ok(resp_json) = resp.json::<serde_json::Value>().await {
                            if let Some(stream_url) = resp_json["url"].as_str() {
                                if !stream_url.trim().is_empty() {
                                    // A 200 with a URL is not proof of the requested
                                    // quality: an account without streaming entitlement
                                    // receives fmt=5 (MP3) URLs even for FLAC format
                                    // requests. Detect the mismatch HERE so the caller
                                    // can move to a sibling account instead of failing
                                    // only after the payload is already streaming.
                                    let delivered_mime =
                                        resp_json["mime_type"].as_str().unwrap_or("");
                                    let delivered_lossy =
                                        delivered_mime.to_ascii_lowercase().contains("mpeg")
                                            || stream_url.contains("fmt=5");
                                    if *format_id != "5" && delivered_lossy {
                                        warn!(
                                            "[Qobuz] Account delivered a lossy/preview stream for format_id={} (mime='{}'): per-account entitlement failure",
                                            format_id, delivered_mime
                                        );
                                        last_error = format!(
                                            "QobuzPreviewPayload: account delivered MP3 instead of the requested lossless stream (format_id={})",
                                            format_id
                                        );
                                        continue;
                                    }
                                    info!("[Qobuz] ✓ Acquired official Qobuz stream URL (format_id: {})", format_id);
                                    return Ok(StreamResolution {
                                        url: stream_url.to_string(),
                                        source: StreamUrlSource::QobuzOfficial,
                                        format_id: format_id.to_string(),
                                    });
                                }
                            }
                        }
                        // #689: sin esto el error final no daba causa. No
                        // pisa un veredicto anterior (preview o HTTP).
                        if last_error.is_empty() {
                            last_error = format!(
                                "HTTP 200 without a usable stream url (format_id={})",
                                format_id
                            );
                        }
                    } else {
                        let error_body = resp.text().await.unwrap_or_default();
                        last_error = format!("HTTP {} - {}", status, error_body);
                    }
                }
                Err(e) => {
                    last_error = e.to_string();
                }
            }
        }

        // Keep the taxonomy prefix when every allowed format failed for the
        // same classified reason (e.g. an account-limited preview), so callers
        // can tell a per-account entitlement failure from a generic one.
        if last_error.starts_with("QobuzPreviewPayload:") {
            return Err(anyhow!(last_error));
        }

        Err(anyhow!(
            "Qobuz official getFileUrl failed for all allowed formats: {}",
            last_error
        ))
    }

    /// Secondary proxy fallback stream endpoint (never receives user_auth_token)
    pub async fn get_proxy_download_url(
        &self,
        track_id: i64,
        quality: &str,
    ) -> Result<StreamResolution> {
        let format_id = map_quality_to_format_id(quality);
        let apis = Self::get_proxy_apis();

        for api in apis {
            let url = format!("{}{}&quality={}", api, track_id, format_id);

            let result = self
                .client
                .get(&url)
                .timeout(Duration::from_secs(15))
                .send()
                .await;
            if let Ok(resp) = result {
                if resp.status().is_success() {
                    if let Ok(stream_resp) = resp.json::<StreamResponse>().await {
                        if let Some(download_url) = stream_resp.url {
                            if !download_url.trim().is_empty()
                                && !download_url.to_lowercase().contains("error")
                            {
                                info!("[Qobuz] ✓ Acquired fallback stream URL via proxy {}", api);
                                return Ok(StreamResolution {
                                    url: download_url,
                                    source: StreamUrlSource::ProxyFallback(api),
                                    format_id: format_id.to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }
        Err(anyhow!("All Qobuz proxy fallback APIs failed"))
    }

    /// Resolve stream URL with official primary route and explicit proxy fallback
    pub async fn get_download_url(
        &self,
        track_id: i64,
        quality: &str,
        user_auth_token: Option<&str>,
        allow_fallback: bool,
    ) -> Result<StreamResolution> {
        // #689: un token en blanco es una cuenta desconectada, igual que `None`.
        let user_auth_token = user_auth_token.filter(|token| !token.trim().is_empty());
        if let Some(token) = user_auth_token {
            match self
                .get_official_download_url(track_id, quality, token, allow_fallback)
                .await
            {
                Ok(res) => return Ok(res),
                Err(e) => {
                    let err_str = e.to_string();
                    // If token is expired (RequiresAuth / 401 / 403), fail fast so user can re-authenticate
                    if rejects_the_session(&err_str) {
                        return Err(e);
                    }
                    // A per-account preview is also a verdict about THIS
                    // account, not about the track: skip the third-party
                    // proxy (which can serve wrong payloads and mask the
                    // problem) so the caller moves to a sibling account
                    // whose official stream really is lossless.
                    if err_str.starts_with("QobuzPreviewPayload:") {
                        return Err(e);
                    }
                    warn!(
                        "[Qobuz] Official stream resolution failed: {}. Falling back to proxy...",
                        e
                    );
                }
            }
        } else if !allow_fallback {
            return Err(anyhow!(
                "RequiresAuth: Your Qobuz account is disconnected. Sign in again in Syncify (Settings > Accounts)."
            ));
        }

        // Fallback to proxy
        match self.get_proxy_download_url(track_id, quality).await {
            Ok(res) => Ok(res),
            Err(e) => {
                if user_auth_token.is_none()
                    || user_auth_token.map(|t| t.trim().is_empty()).unwrap_or(true)
                {
                    Err(anyhow!(
                        "RequiresAuth: Your Qobuz account is disconnected. The backup proxy also failed: {}",
                        e
                    ))
                } else {
                    Err(e)
                }
            }
        }
    }

    /// Collect every exact-ISRC candidate that passes the `±10 s` duration
    /// filter. When a user token is available, `track/get` is verified so dead
    /// index ghosts (404 on retrieval, observed live on retired Trojan/Qobuz
    /// catalogue rows) are skipped in favour of a live sibling.
    async fn fetch_exact_isrc_candidates(
        &self,
        isrc: &str,
        expected_duration_sec: i32,
        user_auth_token: Option<&str>,
    ) -> Result<(Vec<QobuzTrack>, DiscoveryCoverage)> {
        GLOBAL_RATE_LIMITER.acquire("qobuz").await;

        let url = format!("{}/track/search", qobuz_api_base());
        let mut params = vec![
            ("app_id", self.app_id.clone()),
            ("limit", SEARCH_PAGE.to_string()),
            ("query", isrc.to_string()),
        ];
        sign_api_request("track/search", &mut params, &self.app_secret);

        debug!("[Qobuz] Searching by ISRC: {}", isrc);

        let mut req = self
            .client
            .get(&url)
            .header("User-Agent", get_user_agent())
            .header("X-App-Id", &self.app_id)
            .query(&params);

        if let Some(token) = user_auth_token {
            if !token.trim().is_empty() {
                req = req.header("X-User-Auth-Token", token);
            }
        }

        refuse_rejected_token(user_auth_token)?;
        let response = req.send().await?;

        let status = response.status();
        if !status.is_success() {
            if let Some(blocked) = account_block(response, user_auth_token).await {
                return Err(blocked);
            }
            return Err(anyhow!("Qobuz search failed: HTTP {}", status));
        }

        let result = decode_search(response.json().await?)?;
        let tracks = result
            .tracks
            .ok_or_else(|| anyhow!("No tracks in response"))?;

        let mut candidates = Vec::new();
        for track in &tracks.items {
            if !Self::isrc_matches_candidate(track, isrc, expected_duration_sec) {
                continue;
            }
            if let Some(tok) = user_auth_token.filter(|t| !t.trim().is_empty()) {
                if self.get_track_by_id(track.id, Some(tok)).await.is_err() {
                    debug!(
                        "[Qobuz] Skipping dead ISRC search candidate {} (404 on track/get)",
                        track.id
                    );
                    continue;
                }
            }
            candidates.push(track.clone());
        }

        if candidates.is_empty() {
            warn!(
                "[Qobuz] ISRC search produced no exact match (queried {}, {} candidates)",
                isrc,
                tracks.items.len()
            );
        }

        Ok((candidates, coverage_of(tracks.items.len(), SEARCH_PAGE)))
    }

    /// Search for a track by ISRC, catalogue order (legacy behavior). Prefer
    /// [`Self::search_by_isrc_verified`] whenever the expected title/artist are
    /// known: one ISRC can be labelled on several recordings.
    ///
    /// Kept as the catalogue-order compatibility arm; every identity-aware
    /// download/stream path now calls the verified variant, which degrades to
    /// exactly this behavior when no title/artist context exists.
    pub async fn search_by_isrc(
        &self,
        isrc: &str,
        expected_duration_sec: i32,
        user_auth_token: Option<&str>,
    ) -> Result<QobuzTrack> {
        let track = self
            .fetch_exact_isrc_candidates(isrc, expected_duration_sec, user_auth_token)
            .await?
            .0
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("No exact ISRC match found for: {}", isrc))?;
        info!(
            "[Qobuz] Found ISRC match: '{}' (ID: {}, duration verified)",
            track.title.as_deref().unwrap_or_default(),
            track.id
        );
        Ok(track)
    }

    /// Exact-ISRC lookup that disambiguates same-ISRC catalogue duplicates with
    /// the shared identity rules: a hit contradicted by the request metadata is
    /// never returned, and among the rest the best evidence (title agreement)
    /// wins instead of catalogue order.
    pub async fn search_by_isrc_verified(
        &self,
        isrc: &str,
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
        user_auth_token: Option<&str>,
    ) -> Result<QobuzTrack> {
        let (candidates, _) = self
            .fetch_exact_isrc_candidates(isrc, expected_duration_sec, user_auth_token)
            .await?;

        let identities: Vec<crate::download::identity::IdentityCandidate> = candidates
            .iter()
            .map(Self::qobuz_identity_candidate)
            .collect();

        match crate::download::identity::pick_identity_candidate(
            track_name,
            artist_name,
            (expected_duration_sec as i64).saturating_mul(1000),
            &identities,
        ) {
            Some(idx) => {
                let track = candidates[idx].clone();
                info!(
                    "[Qobuz] Found ISRC match: '{}' (ID: {}, identity-verified)",
                    track.title.as_deref().unwrap_or_default(),
                    track.id
                );
                Ok(track)
            }
            None => Err(anyhow!("No exact ISRC match found for: {}", isrc)),
        }
    }

    /// RSQ-01: pure exact-ISRC + duration (`±10 s`) check shared by direct and
    /// broad ISRC searches (case-insensitive, matching the S197 preflight).
    fn isrc_matches_candidate(track: &QobuzTrack, isrc: &str, expected_duration_sec: i32) -> bool {
        let Some(candidate_isrc) = track.isrc.as_deref() else {
            return false;
        };
        if !candidate_isrc.trim().eq_ignore_ascii_case(isrc.trim()) {
            return false;
        }
        if expected_duration_sec > 0 {
            let duration_diff = (track.duration - i64::from(expected_duration_sec)).abs();
            if duration_diff > 10 {
                warn!(
                    "[Qobuz] ISRC match but duration mismatch: expected {}s, got {}s",
                    expected_duration_sec, track.duration
                );
                return false;
            }
        }
        true
    }

    /// RSQ-01: pure selector over `track/search` candidates for unit testing
    /// without network access.
    #[cfg(test)]
    fn select_exact_isrc_match(
        tracks: &[QobuzTrack],
        isrc: &str,
        expected_duration_sec: i32,
    ) -> Option<QobuzTrack> {
        tracks
            .iter()
            .find(|track| Self::isrc_matches_candidate(track, isrc, expected_duration_sec))
            .cloned()
    }

    /// Exact-ISRC lookup with a broader query fallback.
    ///
    /// Qobuz's search index does not answer a bare-ISRC query for every ISRC:
    /// a streamable edition can return zero results while the very same ISRC
    /// resolves through an artist+title query (observed live on GBPVV1501060).
    /// An exact `isrc` field match is still exact identity, so when the direct
    /// query misses, retry with the standard artist+title query and accept
    /// only items whose ISRC equals the requested one, with the same duration
    /// verification the direct search applies.
    pub async fn search_by_isrc_broad(
        &self,
        isrc: &str,
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
        user_auth_token: Option<&str>,
    ) -> Result<QobuzTrack> {
        let tracks = self
            .fetch_metadata_candidates(track_name, artist_name, user_auth_token)
            .await?;

        let mut candidates = Vec::new();
        for track in &tracks {
            if !Self::isrc_matches_candidate(track, isrc, expected_duration_sec) {
                continue;
            }
            if let Some(tok) = user_auth_token.filter(|t| !t.trim().is_empty()) {
                if self.get_track_by_id(track.id, Some(tok)).await.is_err() {
                    debug!(
                        "[Qobuz] Skipping dead broad-ISRC candidate {} (404 on track/get)",
                        track.id
                    );
                    continue;
                }
            }
            candidates.push(track.clone());
        }

        // Same-ISRC duplicates can pass the duration filter together: prefer
        // the candidate whose identity agrees with the query instead of
        // trusting catalogue order.
        let identities: Vec<crate::download::identity::IdentityCandidate> = candidates
            .iter()
            .map(Self::qobuz_identity_candidate)
            .collect();

        match crate::download::identity::pick_identity_candidate(
            track_name,
            artist_name,
            (expected_duration_sec as i64).saturating_mul(1000),
            &identities,
        ) {
            Some(idx) => {
                let track = candidates[idx].clone();
                info!(
                    "[Qobuz] Found ISRC match via broad metadata query: '{}' (ID: {}, identity-verified)",
                    track.title.as_deref().unwrap_or_default(),
                    track.id
                );
                Ok(track)
            }
            None => Err(anyhow!(
                "No exact ISRC match found for: {} (broad query)",
                isrc
            )),
        }
    }

    /// Search for a track by metadata (artist + track name). Goes through the
    /// identity and edition gate: without a known duration nothing matches.
    pub async fn search_by_metadata(
        &self,
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
        user_auth_token: Option<&str>,
    ) -> Result<QobuzTrack> {
        let expected = IdentityCandidate::new(
            track_name,
            artist_name,
            i64::from(expected_duration_sec).saturating_mul(1000),
        );
        self.discover_edition(&expected, None, user_auth_token)
            .await
    }

    /// #664 / ADR-0003: the Qobuz copy of an unlocked request that the
    /// identity and edition gate accepts: by exact `isrc` first, then by title,
    /// artist and duration. There is no «first search result».
    pub async fn discover_edition(
        &self,
        expected: &IdentityCandidate,
        isrc: Option<&str>,
        user_auth_token: Option<&str>,
    ) -> Result<QobuzTrack> {
        let token = user_auth_token.filter(|t| !t.trim().is_empty());
        let duration_sec = (expected.duration_ms / 1000) as i32;
        if let Some(isrc) = isrc.map(str::trim).filter(|s| !s.is_empty()) {
            let (mut found, mut coverage) = self
                .fetch_exact_isrc_candidates(isrc, duration_sec, token)
                .await
                .unwrap_or_else(|e| {
                    warn!("[Qobuz] ISRC discovery failed: {}", e);
                    (Vec::new(), DiscoveryCoverage::Failed)
                });
            if found.is_empty() {
                // Some ISRCs only resolve through the artist+title query.
                let tracks = self
                    .fetch_metadata_candidates(&expected.title, &expected.artist, token)
                    .await?;
                coverage = coverage_of(tracks.len(), SEARCH_PAGE);
                found = tracks
                    .into_iter()
                    .filter(|t| Self::isrc_matches_candidate(t, isrc, duration_sec))
                    .collect();
            }
            if let Some(track) = self
                .pick_edition(
                    expected,
                    CatalogProof::Isrc,
                    found,
                    coverage,
                    token,
                    Some(isrc),
                )
                .await
            {
                return Ok(track);
            }
        }

        let tracks = self
            .fetch_metadata_candidates(&expected.title, &expected.artist, token)
            .await?;
        let coverage = coverage_of(tracks.len(), SEARCH_PAGE);
        self.pick_edition(expected, CatalogProof::Text, tracks, coverage, token, isrc)
            .await
            .ok_or_else(|| {
                anyhow!(
                    "SourceIdentityMissing: no Qobuz edition of '{} - {}' can be proven",
                    expected.artist,
                    expected.title
                )
            })
    }

    /// Best-ranked copy that is still retrievable (`track/get`). A text search
    /// with a known `catalog_isrc` tries the copies with that ISRC first (#939
    /// point 2).
    async fn pick_edition(
        &self,
        expected: &IdentityCandidate,
        proof: CatalogProof,
        tracks: Vec<QobuzTrack>,
        coverage: DiscoveryCoverage,
        token: Option<&str>,
        catalog_isrc: Option<&str>,
    ) -> Option<QobuzTrack> {
        let editions: Vec<CatalogEdition> = tracks
            .iter()
            .map(|track| {
                let mut identity = Self::qobuz_identity_candidate(track).with_release(
                    track.album.as_ref().and_then(|a| a.title.clone()),
                    track.track_number,
                );
                if proof == CatalogProof::Text {
                    if let Some(version) = track.version.as_deref().filter(|v| !v.trim().is_empty())
                    {
                        identity.title = format!("{} ({})", identity.title, version.trim());
                    }
                }
                CatalogEdition {
                    service_track_id: track.id.to_string(),
                    identity,
                    release_kind: Self::release_kind(track),
                }
            })
            .collect();
        let ranked = match rank_editions(expected, proof, &editions, coverage) {
            Ok(ranked) => ranked,
            Err(reason) => {
                if !editions.is_empty() {
                    warn!(
                        "[Qobuz] {} hit(s) for '{}' but no edition can be chosen: {:?}",
                        editions.len(),
                        expected.title,
                        reason
                    );
                }
                return None;
            }
        };
        let ranked = match proof {
            CatalogProof::Text => {
                crate::download::edition_gate::prefer_catalog_isrc(ranked, catalog_isrc, |i| {
                    tracks[i].isrc.as_deref()
                })
            }
            CatalogProof::Isrc => ranked,
        };
        for index in ranked {
            let track = &tracks[index];
            if let Some(tok) = token {
                if self.get_track_by_id(track.id, Some(tok)).await.is_err() {
                    debug!("[Qobuz] Skipping dead candidate {}", track.id);
                    continue;
                }
            }
            info!(
                "[Qobuz] Chosen edition: '{}' (ID: {}, {:?} proof)",
                track.title.as_deref().unwrap_or_default(),
                track.id,
                proof
            );
            return Some(track.clone());
        }
        None
    }

    /// What the API itself says about the release of `track`.
    fn release_kind(track: &QobuzTrack) -> ReleaseKind {
        let album = track.album.as_ref();
        ReleaseKind::from_provider_evidence(
            album.and_then(|a| a.release_type.as_deref()),
            album
                .and_then(|a| a.artist.as_ref())
                .and_then(|a| a.name.as_deref()),
        )
    }

    /// Strict title + artist + duration (±3s) match that must be UNIQUE (or
    /// resolve same-recording re-releases deterministically by studio-origin
    /// score after filtering dead 404 index ghosts).
    ///
    /// Authorized only after every identity-based rule (ISRC/MBID/AcoustID)
    /// failed. Never falls back to an arbitrary first result: a text-only match
    /// is only trusted when live catalog entries agree on the normalized title,
    /// artist and real catalog duration (±3s, so a genuine 30s track like
    /// "(Archive 76)" stays eligible).
    pub async fn search_by_metadata_strict(
        &self,
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
        user_auth_token: Option<&str>,
    ) -> Result<QobuzTrack> {
        self.search_by_metadata_strict_for_album(
            track_name,
            artist_name,
            expected_duration_sec,
            None,
            user_auth_token,
        )
        .await
    }

    /// [`Self::search_by_metadata_strict`] sabiendo el álbum que el catálogo da a
    /// la pista (#872): entre copias del mismo título, el álbum del catálogo va
    /// antes que el lanzamiento del artista, este antes que un directo y la
    /// compilación es el último recurso (`edition_gate::release_preference`).
    /// `catalog_album` es `None` si el álbum del catálogo es una compilación.
    pub async fn search_by_metadata_strict_for_album(
        &self,
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
        catalog_album: Option<&str>,
        user_auth_token: Option<&str>,
    ) -> Result<QobuzTrack> {
        let mut tracks = self
            .fetch_metadata_candidates(track_name, artist_name, user_auth_token)
            .await?;

        // #881: `title_matches`/`clean_title` pliegan «(Live)» sobre el título
        // base; la toma pedida se conserva aparte para no elegir el estudio
        // cuando el catálogo pidió un directo (o al revés). El ruido de
        // remaster no cuenta como otra toma.
        let expected_take = crate::download::verification::recording_take_key(track_name);
        let filter_strict = |items: Vec<QobuzTrack>| -> Vec<QobuzTrack> {
            items
                .into_iter()
                .filter(|track| {
                    let track_title = track.title.as_deref().unwrap_or_default();
                    if crate::download::verification::recording_take_key(track_title)
                        != expected_take
                    {
                        return false;
                    }
                    if !title_matches(track_name, track_title) {
                        return false;
                    }
                    if let Some(performer_name) =
                        track.performer.as_ref().and_then(|p| p.name.as_deref())
                    {
                        if !artist_matches(artist_name, performer_name) {
                            return false;
                        }
                    }
                    // DT-04 (#526): un impostor no se descarga solo.
                    let wanted = TrackText {
                        title: track_name,
                        artist: artist_name,
                        album: catalog_album,
                        version: None,
                    };
                    let candidate = TrackText {
                        title: track_title,
                        version: track.version.as_deref(),
                        artist: track
                            .performer
                            .as_ref()
                            .and_then(|p| p.name.as_deref())
                            .unwrap_or(""),
                        album: track.album.as_ref().and_then(|a| a.title.as_deref()),
                    };
                    let markers = impostor_markers(wanted, candidate);
                    if !markers.is_empty() {
                        warn!(
                            "[Qobuz] Candidate {} for '{}' skipped as possible impostor: {:?}",
                            track.id, track_name, markers
                        );
                        return false;
                    }
                    expected_duration_sec <= 0
                        || (track.duration - i64::from(expected_duration_sec)).abs() <= 3
                })
                .collect()
        };

        let matches = filter_strict(std::mem::take(&mut tracks));

        // Filter out dead search-index ghosts (404 on `track/get`) when a token
        // is present.
        let mut live_matches = Vec::new();
        if let Some(tok) = user_auth_token.filter(|t| !t.trim().is_empty()) {
            for cand in matches {
                if self.get_track_by_id(cand.id, Some(tok)).await.is_ok() {
                    live_matches.push(cand);
                } else {
                    debug!(
                        "[Qobuz] Skipping dead strict-metadata candidate {} (404 on track/get)",
                        cand.id
                    );
                }
            }
        } else {
            live_matches = matches;
        }

        // If the literal query only hit dead index ghosts (e.g. a retired
        // parenthetical variant like "(Poor Mi) Israelites" with a duplicated
        // artist credit), retry once with the primary artist and the title
        // stripped of a leading parenthetical alias.
        if live_matches.is_empty() {
            let primary_artist = artist_name
                .split(&[',', ';'][..])
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(artist_name);
            let stripped_title = if track_name.trim_start().starts_with('(') {
                track_name
                    .find(')')
                    .map(|idx| track_name[idx + 1..].trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(track_name)
            } else {
                track_name
            };
            if primary_artist != artist_name || stripped_title != track_name {
                if let Ok(extra) = self
                    .fetch_metadata_candidates(stripped_title, primary_artist, user_auth_token)
                    .await
                {
                    let extra_matches = filter_strict(extra);
                    if let Some(tok) = user_auth_token.filter(|t| !t.trim().is_empty()) {
                        for cand in extra_matches {
                            if self.get_track_by_id(cand.id, Some(tok)).await.is_ok() {
                                live_matches.push(cand);
                            }
                        }
                    } else {
                        live_matches = extra_matches;
                    }
                }
            }
        }

        if live_matches.len() == 1 {
            return Ok(live_matches.remove(0));
        }
        if live_matches.len() > 1 {
            let norm = |s: &str| {
                clean_title(s)
                    .replace(" & ", " and ")
                    .replace(['(', ')'], "")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let first_norm = norm(live_matches[0].title.as_deref().unwrap_or_default());
            let same_title = live_matches
                .iter()
                .all(|m| norm(m.title.as_deref().unwrap_or_default()) == first_norm);
            if same_title {
                let rank = |t: &QobuzTrack| -> (i32, i32, i32, i64) {
                    let preference = crate::download::edition_gate::release_preference(
                        catalog_album,
                        t.album.as_ref().and_then(|a| a.title.as_deref()),
                        Self::release_kind(t),
                    );
                    let own_album = t
                        .album
                        .as_ref()
                        .and_then(|a| a.artist.as_ref())
                        .and_then(|art| art.name.as_deref())
                        .map(|name| {
                            !name.to_lowercase().contains("various")
                                && artist_matches(artist_name, name)
                        })
                        .unwrap_or(false) as i32;
                    let bd = t.maximum_bit_depth.unwrap_or(16);
                    let dur_diff = -(t.duration - i64::from(expected_duration_sec)).abs();
                    (-i32::from(preference), own_album, bd, dur_diff)
                };
                live_matches.sort_by_key(|a| std::cmp::Reverse(rank(a)));
                return Ok(live_matches.remove(0));
            }
            return Err(anyhow!(
                "AmbiguousSource: {} competing strict metadata matches on Qobuz for '{}' by '{}'",
                live_matches.len(),
                track_name,
                artist_name
            ));
        }

        Err(anyhow!(
            "No matching track found on Qobuz for strict metadata: {} - {}",
            artist_name,
            track_name
        ))
    }

    /// Fetch raw Qobuz metadata-search candidates (signed API, identical
    /// params for the loose and strict matchers).
    async fn fetch_metadata_candidates(
        &self,
        track_name: &str,
        artist_name: &str,
        user_auth_token: Option<&str>,
    ) -> Result<Vec<QobuzTrack>> {
        GLOBAL_RATE_LIMITER.acquire("qobuz").await;

        // La consulta va sin la anotación de rol: `田中 望(CV:赤﨑千夏)` no
        // aparece así en el catálogo y el paréntesis sólo añade ruido al
        // buscador. El filtro posterior compara con `artist_matches`, que
        // normaliza igual.
        let query_artist =
            syncify_core_domain::metadata::strip_artist_role_annotations(artist_name);
        let query = format!("{} {}", query_artist, track_name);
        let url = format!("{}/track/search", qobuz_api_base());
        let mut params = vec![
            ("app_id", self.app_id.clone()),
            ("limit", "50".to_string()),
            ("query", query.clone()),
        ];
        sign_api_request("track/search", &mut params, &self.app_secret);

        debug!(
            "[Qobuz] Searching by metadata: {} - {}",
            artist_name, track_name
        );

        let mut req = self
            .client
            .get(&url)
            .header("User-Agent", get_user_agent())
            .header("X-App-Id", &self.app_id)
            .query(&params);

        if let Some(token) = user_auth_token {
            if !token.trim().is_empty() {
                req = req.header("X-User-Auth-Token", token);
            }
        }

        refuse_rejected_token(user_auth_token)?;
        let response = req.send().await?;

        let status = response.status();
        if !status.is_success() {
            if let Some(blocked) = account_block(response, user_auth_token).await {
                return Err(blocked);
            }
            return Err(anyhow!("Qobuz search failed: HTTP {}", status));
        }

        let result = decode_search(response.json().await?)?;
        let tracks = result
            .tracks
            .ok_or_else(|| anyhow!("No tracks in search response"))?;

        Ok(tracks.items)
    }

    /// Get track metadata directly by Qobuz track ID (deterministic entity resolution)
    pub async fn get_track_by_id(
        &self,
        track_id: i64,
        user_auth_token: Option<&str>,
    ) -> Result<QobuzTrack> {
        GLOBAL_RATE_LIMITER.acquire("qobuz").await;

        let url = format!("{}/track/get", qobuz_api_base());
        let mut params = vec![
            ("app_id", self.app_id.clone()),
            ("track_id", track_id.to_string()),
        ];
        sign_api_request("track/get", &mut params, &self.app_secret);

        debug!("[Qobuz] Fetching track entity directly by ID: {}", track_id);

        let mut req = self
            .client
            .get(&url)
            .header("User-Agent", get_user_agent())
            .header("X-App-Id", &self.app_id)
            .query(&params);

        if let Some(token) = user_auth_token {
            if !token.trim().is_empty() {
                req = req.header("X-User-Auth-Token", token);
            }
        }

        refuse_rejected_token(user_auth_token)?;
        let response = req.send().await?;

        let status = response.status();
        if !status.is_success() {
            if let Some(blocked) = account_block(response, user_auth_token).await {
                return Err(blocked);
            }
            return Err(anyhow!(
                "Qobuz track/get failed for ID {}: HTTP {}",
                track_id,
                status
            ));
        }

        let track = decode_track(response.json().await?)?;
        info!(
            "[Qobuz] ✓ Resolved exact track entity: '{}' (ID: {})",
            track.title.as_deref().unwrap_or_default(),
            track.id
        );
        Ok(track)
    }

    /// The recording and release an unlocked request asks for.
    fn request_identity(request: &DownloadRequest) -> IdentityCandidate {
        IdentityCandidate::new(
            request.track_name.clone(),
            request.artist_name.clone(),
            request.duration_ms,
        )
        .with_release(Some(request.album_name.clone()), Some(request.track_number))
    }

    /// Identity candidate of a fetched/locked Qobuz entity.
    fn qobuz_identity_candidate(track: &QobuzTrack) -> IdentityCandidate {
        IdentityCandidate::new(
            track.title.clone().unwrap_or_default(),
            track
                .performer
                .as_ref()
                .and_then(|p| p.name.clone())
                .unwrap_or_default(),
            track.duration.saturating_mul(1000),
        )
    }

    /// Accepts a recovered candidate only when it no longer contradicts the
    /// requested identity (same rule that triggered the recovery).
    fn verified_replacement(request: &DownloadRequest, track: QobuzTrack) -> Option<QobuzTrack> {
        let identity = Self::qobuz_identity_candidate(&track);
        if identity_conflicts(&request.track_name, request.duration_ms, &identity) {
            return None;
        }
        info!(
            "[Qobuz] ✓ Re-resolved locked source to '{}' (ID: {})",
            track.title.as_deref().unwrap_or_default(),
            track.id
        );
        Some(track)
    }

    /// Download-time identity guard for a locked `service_track_id`.
    ///
    /// Provider catalogues are not always trustworthy: Qobuz has been observed
    /// serving two different recordings under one ISRC (observed live: Mang
    /// Dynasty "After Dark" and Mozez "Run River" both carry `GB53R1200006`),
    /// and a queue preflight that locked the wrong catalogue hit used to
    /// download the wrong audio silently. A locked id whose `track/get`
    /// metadata contradicts BOTH the requested title and duration is never
    /// downloaded: the exact-ISRC search (which already applies the ±10 s
    /// rule), the broad ISRC query and the strict metadata search run in
    /// order, and only a candidate that no longer contradicts the request is
    /// accepted. Otherwise the attempt fails with `IdentityConflict` so the
    /// caller re-resolves the identity instead of writing foreign audio.
    async fn verify_or_recover_locked_entity(
        &self,
        request: &DownloadRequest,
        locked: QobuzTrack,
        user_auth_token: Option<&str>,
    ) -> Result<QobuzTrack> {
        let locked_identity = Self::qobuz_identity_candidate(&locked);
        if !identity_conflicts(&request.track_name, request.duration_ms, &locked_identity) {
            return Ok(locked);
        }

        warn!(
            "[Qobuz] Locked source {} ('{}', {}s) contradicts requested '{}' by '{}' ({} ms); re-resolving identity",
            locked.id,
            locked.title.as_deref().unwrap_or_default(),
            locked.duration,
            request.track_name,
            request.artist_name,
            request.duration_ms
        );

        let duration_sec = (request.duration_ms / 1000) as i32;

        if let Some(isrc) = request
            .isrc
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Ok(track) = self
                .search_by_isrc_verified(
                    isrc,
                    &request.track_name,
                    &request.artist_name,
                    duration_sec,
                    user_auth_token,
                )
                .await
            {
                if let Some(verified) = Self::verified_replacement(request, track) {
                    return Ok(verified);
                }
            }
            if let Ok(track) = self
                .search_by_isrc_broad(
                    isrc,
                    &request.track_name,
                    &request.artist_name,
                    duration_sec,
                    user_auth_token,
                )
                .await
            {
                if let Some(verified) = Self::verified_replacement(request, track) {
                    return Ok(verified);
                }
            }
        }

        if let Ok(track) = self
            .search_by_metadata_strict(
                &request.track_name,
                &request.artist_name,
                duration_sec,
                user_auth_token,
            )
            .await
        {
            if let Some(verified) = Self::verified_replacement(request, track) {
                return Ok(verified);
            }
        }

        Err(anyhow!(
            "IdentityConflict: locked Qobuz source {} resolves to '{}' ({}s) but the request is '{}' by '{}' ({} ms) and no verified replacement was found",
            locked.id,
            locked.title.as_deref().unwrap_or_default(),
            locked.duration,
            request.track_name,
            request.artist_name,
            request.duration_ms
        ))
    }

    /// Get album metadata directly by Qobuz album ID (fetches full album entity with goodies)
    pub async fn get_album_by_id(
        &self,
        album_id: &str,
        user_auth_token: Option<&str>,
    ) -> Result<QobuzAlbum> {
        GLOBAL_RATE_LIMITER.acquire("qobuz").await;

        let url = format!("{}/album/get", qobuz_api_base());
        let mut params = vec![
            ("app_id", self.app_id.clone()),
            ("album_id", album_id.to_string()),
        ];
        sign_api_request("album/get", &mut params, &self.app_secret);

        debug!("[Qobuz] Fetching album entity directly by ID: {}", album_id);

        let mut req = self
            .client
            .get(&url)
            .header("User-Agent", get_user_agent())
            .header("X-App-Id", &self.app_id)
            .query(&params);

        if let Some(token) = user_auth_token {
            if !token.trim().is_empty() {
                req = req.header("X-User-Auth-Token", token);
            }
        }

        refuse_rejected_token(user_auth_token)?;
        let response = req.send().await?;

        let status = response.status();
        if !status.is_success() {
            if let Some(blocked) = account_block(response, user_auth_token).await {
                return Err(blocked);
            }
            return Err(anyhow!(
                "Qobuz album/get failed for ID {}: HTTP {}",
                album_id,
                status
            ));
        }

        let album = decode_album(response.json().await?)?;
        info!(
            "[Qobuz] ✓ Resolved album entity: '{}' (ID: {:?})",
            album.title.as_deref().unwrap_or_default(),
            album.id
        );
        Ok(album)
    }

    /// Download stream payload into staging file with byte progress and automatic retries
    #[cfg(any(test, feature = "test-helpers"))]
    pub async fn download_to_staging(
        &self,
        download_url: &str,
        staging_path: &Path,
        item_id: &str,
    ) -> Result<u64> {
        self.download_to_staging_internal(download_url, staging_path, item_id, None, None)
            .await
    }

    /// Internal stream download helper with exponential backoff, staging cleanup, rate limiting, and NetworkExhausted classification
    pub async fn download_to_staging_internal(
        &self,
        initial_download_url: &str,
        staging_path: &Path,
        item_id: &str,
        stream_url_provider: Option<(&Self, i64, &str, Option<&str>, bool)>,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<u64> {
        debug!("[Qobuz] Downloading to staging: {:?}", staging_path);

        if let Some(parent) = staging_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        // The retry budget, the wait and the user-facing wording come from the
        // shared error taxonomy per failure (see `classify_qobuz_http_failure`),
        // not from a hardcoded counter decided in this loop.
        let mut attempt: u32 = 0;
        let mut current_url = initial_download_url.to_string();
        // Bytes already written by this call. Retries keep this prefix and ask
        // for the remainder with `Range` instead of starting over (#808).
        let mut resumed: u64 = 0;
        let initial_backoff = Duration::from_millis(500);
        let max_backoff = Duration::from_secs(10);

        loop {
            if let Some(token) = cancel_token {
                if token.is_cancelled() {
                    let _ = tokio::fs::remove_file(staging_path).await;
                    PROGRESS_TRACKER.update(DownloadProgress::cancelled(item_id));
                    return Err(anyhow!("Download cancelled by user"));
                }
            }
            if attempt == 0 {
                // A staging file left by another execution is not part of this
                // download: the first attempt always starts from byte 0.
                let _ = tokio::fs::remove_file(staging_path).await;
                resumed = 0;
            } else if resumed > 0 {
                // Never trust a partial file whose size no longer matches what
                // this call wrote; restart from zero instead of appending.
                let on_disk = tokio::fs::metadata(staging_path)
                    .await
                    .map(|meta| meta.len())
                    .ok();
                if on_disk != Some(resumed) {
                    let _ = tokio::fs::remove_file(staging_path).await;
                    resumed = 0;
                }
            }

            GLOBAL_RATE_LIMITER.acquire("qobuz").await;

            let mut request = self
                .client
                .get(&current_url)
                .header("User-Agent", get_user_agent());
            if resumed > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={}-", resumed));
            }
            let response_res = request.send().await;

            let response = match response_res {
                Ok(resp) => {
                    let status = resp.status();
                    if status.is_success() {
                        resp
                    } else {
                        let taxonomy = classify_qobuz_http_failure(status, item_id);
                        attempt += 1;
                        let max_attempts = crate::services::network_settings::max_attempts(
                            taxonomy.max_attempts(),
                        );

                        if !taxonomy.is_retryable() {
                            let _ = tokio::fs::remove_file(staging_path).await;
                            return Err(anyhow!("Download failed: {}", taxonomy.ui_message()));
                        }
                        if attempt >= max_attempts {
                            let _ = tokio::fs::remove_file(staging_path).await;
                            return Err(anyhow!(
                                "NetworkExhausted: {} after {} attempts",
                                taxonomy.ui_message(),
                                attempt
                            ));
                        }

                        // A rate limit waits exactly as long as the provider asks
                        // (`Retry-After`, else the taxonomy default); anything else
                        // keeps the jittered exponential backoff.
                        let wait_dur = match taxonomy {
                            ErrorTaxonomy::RateLimited { .. } => {
                                crate::services::network_settings::rate_limit_delay(
                                    parse_retry_after(resp.headers(), std::time::SystemTime::now())
                                        .unwrap_or_else(|| {
                                            Duration::from_secs(taxonomy.retry_delay_sec())
                                        }),
                                )
                            }
                            _ => crate::services::network_settings::delay(
                                calculate_backoff_with_jitter(
                                    attempt - 1,
                                    initial_backoff,
                                    max_backoff,
                                ),
                            ),
                        };
                        warn!(
                            "[Qobuz] {} for item {}. Retrying in {:?} (attempt {}/{})",
                            taxonomy.ui_message(),
                            item_id,
                            wait_dur,
                            attempt,
                            max_attempts
                        );
                        tokio::time::sleep(wait_dur).await;

                        if let Some((downloader, track_id, quality, token_ref, allow_fallback)) =
                            stream_url_provider
                        {
                            match downloader
                                .get_download_url(track_id, quality, token_ref, allow_fallback)
                                .await
                            {
                                Ok(new_stream) => current_url = new_stream.url,
                                // The link was refused and so is the session: this
                                // time the account really has to reconnect.
                                Err(e)
                                    if status.is_client_error()
                                        && e.to_string().contains("RequiresAuth") =>
                                {
                                    let _ = tokio::fs::remove_file(staging_path).await;
                                    return Err(e);
                                }
                                Err(_) => {}
                            }
                        }
                        continue;
                    }
                }
                Err(e) => {
                    let taxonomy = ErrorTaxonomy::TemporaryNetworkFailure {
                        endpoint: "qobuz stream".to_string(),
                        // #862: reqwest incluye la URL firmada del CDN en el mensaje.
                        message: crate::download::cover_art::redact_url_queries(&e.to_string()),
                    };
                    attempt += 1;
                    let max_attempts =
                        crate::services::network_settings::max_attempts(taxonomy.max_attempts());

                    if attempt >= max_attempts {
                        let _ = tokio::fs::remove_file(staging_path).await;
                        return Err(anyhow!(
                            "NetworkExhausted: {} after {} attempts",
                            taxonomy.ui_message(),
                            attempt
                        ));
                    }

                    let backoff = crate::services::network_settings::delay(
                        calculate_backoff_with_jitter(attempt - 1, initial_backoff, max_backoff),
                    );
                    warn!(
                        "[Qobuz] {} for item {}. Retrying in {:?} (attempt {}/{})",
                        taxonomy.ui_message(),
                        item_id,
                        backoff,
                        attempt,
                        max_attempts
                    );
                    tokio::time::sleep(backoff).await;

                    if let Some((downloader, track_id, quality, token_ref, allow_fallback)) =
                        stream_url_provider
                    {
                        if let Ok(new_stream) = downloader
                            .get_download_url(track_id, quality, token_ref, allow_fallback)
                            .await
                        {
                            current_url = new_stream.url;
                        }
                    }
                    continue;
                }
            };

            // A 200 answer to a Range request means the server ignored the
            // header and is sending the whole body: appending would duplicate
            // the prefix, so truncate and write from byte 0.
            let mut restart_from_zero = false;
            if resumed > 0 {
                if response.status() == reqwest::StatusCode::PARTIAL_CONTENT {
                    if let Some(value) = response.headers().get(reqwest::header::CONTENT_RANGE) {
                        let start = value.to_str().ok().and_then(parse_content_range_start);
                        if start != Some(resumed) {
                            restart_from_zero = true;
                        }
                    }
                } else {
                    restart_from_zero = true;
                }
            }
            if restart_from_zero {
                resumed = 0;
            }

            let remaining_size_opt = response.content_length();
            let total_size_opt = remaining_size_opt.map(|len| resumed.saturating_add(len));
            let mut tracker = ByteStreamTracker::new(item_id, "qobuz", total_size_opt);
            PROGRESS_TRACKER.update(DownloadProgress::downloading_bytes(
                item_id,
                "qobuz",
                resumed,
                total_size_opt,
                0.0,
                0.0,
            ));

            let raw_file = if resumed > 0 {
                tokio::fs::OpenOptions::new()
                    .append(true)
                    .open(staging_path)
                    .await
            } else {
                File::create(staging_path).await
            };
            let raw_file = match raw_file {
                Ok(f) => f,
                Err(e) => {
                    let _ = tokio::fs::remove_file(staging_path).await;
                    return Err(e.into());
                }
            };
            let mut file = tokio::io::BufWriter::with_capacity(256 * 1024, raw_file);
            let mut downloaded: u64 = 0;
            let mut stream = response.bytes_stream();
            use futures::StreamExt;
            let mut stream_failed: Option<String> = None;

            while let Some(chunk_res) = stream.next().await {
                if let Some(token) = cancel_token {
                    if token.is_cancelled() {
                        let _ = tokio::fs::remove_file(staging_path).await;
                        PROGRESS_TRACKER.update(DownloadProgress::cancelled(item_id));
                        return Err(anyhow!("Download cancelled by user"));
                    }
                }
                match chunk_res {
                    Ok(chunk) => {
                        if let Err(e) = file.write_all(&chunk).await {
                            stream_failed = Some(e.to_string());
                            break;
                        }
                        downloaded += chunk.len() as u64;

                        if let Some(progress) = tracker.on_bytes(resumed + downloaded, false) {
                            PROGRESS_TRACKER.update(progress);
                        }
                    }
                    Err(e) => {
                        stream_failed = Some(e.to_string());
                        break;
                    }
                }
            }

            if let Some(err_msg) = stream_failed {
                // Persist the BufWriter tail before retrying and take the real
                // file size as the resume point: buffered bytes that never
                // reached disk are not part of the prefix.
                let flushed = file.flush().await.is_ok();
                resumed = if flushed {
                    tokio::fs::metadata(staging_path)
                        .await
                        .map(|meta| meta.len())
                        .unwrap_or(0)
                } else {
                    let _ = tokio::fs::remove_file(staging_path).await;
                    0
                };

                let taxonomy = ErrorTaxonomy::TemporaryNetworkFailure {
                    endpoint: "qobuz stream body".to_string(),
                    message: format!(
                        "stream decoding error: {}",
                        crate::download::cover_art::redact_url_queries(&err_msg)
                    ),
                };
                attempt += 1;
                let max_attempts =
                    crate::services::network_settings::max_attempts(taxonomy.max_attempts());

                if attempt >= max_attempts {
                    let _ = tokio::fs::remove_file(staging_path).await;
                    return Err(anyhow!(
                        "NetworkExhausted: {} after {} attempts",
                        taxonomy.ui_message(),
                        attempt
                    ));
                }

                let backoff = crate::services::network_settings::delay(
                    calculate_backoff_with_jitter(attempt - 1, initial_backoff, max_backoff),
                );
                warn!(
                    "[Qobuz] {} for item {}. Retrying in {:?} (attempt {}/{})",
                    taxonomy.ui_message(),
                    item_id,
                    backoff,
                    attempt,
                    max_attempts
                );
                tokio::time::sleep(backoff).await;

                if let Some((downloader, track_id, quality, token_ref, allow_fallback)) =
                    stream_url_provider
                {
                    if let Ok(new_stream) = downloader
                        .get_download_url(track_id, quality, token_ref, allow_fallback)
                        .await
                    {
                        current_url = new_stream.url;
                    }
                }
                continue;
            }

            if let Err(e) = file.flush().await {
                let taxonomy = ErrorTaxonomy::TemporaryNetworkFailure {
                    endpoint: "qobuz staging file".to_string(),
                    message: format!("flush error: {}", e),
                };
                attempt += 1;
                // A failed flush leaves no trustworthy prefix to resume from.
                let _ = tokio::fs::remove_file(staging_path).await;
                resumed = 0;
                let max_attempts =
                    crate::services::network_settings::max_attempts(taxonomy.max_attempts());
                if attempt >= max_attempts {
                    return Err(anyhow!(
                        "NetworkExhausted: {} after {} attempts",
                        taxonomy.ui_message(),
                        attempt
                    ));
                }
                let backoff = crate::services::network_settings::delay(
                    calculate_backoff_with_jitter(attempt - 1, initial_backoff, max_backoff),
                );
                tokio::time::sleep(backoff).await;
                continue;
            }

            let total_downloaded = resumed + downloaded;
            if let Some(progress) = tracker.on_bytes(total_downloaded, true) {
                PROGRESS_TRACKER.update(progress);
            }

            info!(
                "[Qobuz] Staging payload written: {} bytes",
                total_downloaded
            );
            return Ok(total_downloaded);
        }
    }

    /// Full download flow: search/entity resolution → get stream URL → staging download → validation → tagging → atomic promotion
    /// Punto 2 — descarga el stream resuelto a staging y valida el payload
    /// ANTES de que empiece cualquier trabajo de tagging.
    ///
    /// Devuelve los bytes descargados cuando el payload supera el mismo
    /// validador que usa `process_downloaded_staging`. En cualquier fallo limpia
    /// el `.part` y devuelve el error tal cual para que el llamador decida: un
    /// fallo clasificable como `QobuzPreviewPayload`
    /// (`is_account_scoped_payload_failure`) es evidencia sobre la CUENTA y el
    /// bucle de cuentas candidatas puede probar la siguiente con la MISMA
    /// edición; el resto se propaga como hasta ahora.
    #[allow(clippy::too_many_arguments)]
    async fn download_and_validate_staged_payload<'a>(
        &'a self,
        request: &'a DownloadRequest,
        track: &'a QobuzTrack,
        stream_res: &'a StreamResolution,
        token_ref: Option<&'a str>,
        staging_path: &'a Path,
        phase_tracker: &'a mut DownloadPhaseTracker,
        cancel_token: Option<&'a CancellationToken>,
    ) -> Result<u64> {
        if let Some(parent) = staging_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        // Transfer phase (Audio streaming to disk until flush)
        phase_tracker.start_phase(DownloadPhase::Transfer);
        let downloaded_bytes = match Box::pin(self.download_to_staging_internal(
            &stream_res.url,
            staging_path,
            &request.item_id,
            Some((
                self,
                track.id,
                &request.quality,
                token_ref,
                request.allow_fallback,
            )),
            cancel_token,
        ))
        .await
        {
            Ok(bytes) => bytes,
            Err(e) => {
                let _ = tokio::fs::remove_file(staging_path).await;
                return Err(e);
            }
        };

        if downloaded_bytes == 0 {
            let _ = tokio::fs::remove_file(staging_path).await;
            return Err(anyhow!(
                "NetworkExhausted: Qobuz downloaded audio payload is 0 bytes"
            ));
        }
        phase_tracker.set_transfer_metrics(downloaded_bytes, "network");

        // ValidateAudio: el `format_id` resuelto solo dice lo que se PIDIÓ; el
        // payload decide lo que se sirvió de verdad. `process_downloaded_staging`
        // re-ejecuta este mismo validador sobre el fichero sin cambios (prefijo
        // acotado a 64 KiB); el coste es despreciable frente al stream.
        phase_tracker.start_phase(DownloadPhase::ValidateAudio);
        if let Err(e) =
            validate_staged_qobuz_payload(staging_path, &stream_res.format_id, request.duration_ms)
                .await
        {
            let _ = tokio::fs::remove_file(staging_path).await;
            return Err(e);
        }

        Ok(downloaded_bytes)
    }

    pub fn download_track<'a>(
        &'a self,
        request: &'a DownloadRequest,
        db_opt: Option<&'a sqlx::SqlitePool>,
        cancel_token: Option<&'a CancellationToken>,
    ) -> Pin<Box<dyn Future<Output = Result<DownloadResult>> + Send + 'a>> {
        Box::pin(async move {
            let mut phase_tracker = DownloadPhaseTracker::new();
            let item_id = &request.item_id;
            // Capture the queue's track identity once. A later deletion/reuse of the
            // queue row must not redirect lyrics to another track or erase a tombstone.
            let lyrics_identity =
                LyricsTrackIdentity::capture(db_opt, request.queue_id, request.canonical_track_id)
                    .await;

            PROGRESS_TRACKER.update(DownloadProgress::searching(item_id, "qobuz"));

            // 1. Auth phase & multi-account fallback resolution
            phase_tracker.start_phase(DownloadPhase::Auth);

            // WF-RES-01: cuando la petición viaja con un plan, la cuenta y la
            // edición ya están decididas. Re-derivarlas aquí sería una segunda
            // selección independiente, que es justo lo que este carril elimina.
            // La política de entitlement sigue viviendo en
            // `get_service_fallback_account_ids` y el resolutor la reutiliza.
            let candidate_account_ids = if let Some(plan) = request.resolution_plan.as_ref() {
                let primary = plan
                    .primary()
                    .ok_or_else(|| anyhow!("SourceIdentityMissing: empty resolution plan"))?;
                let planned_account = primary
                    .account
                    .as_ref()
                    .ok_or_else(|| anyhow!("RequiresAuth: no Qobuz account in resolution plan"))?;
                if !primary.service_name.eq_ignore_ascii_case("qobuz")
                    || request.service_track_id.as_deref()
                        != Some(primary.service_track_id.as_str())
                    || request.quality != plan.quality.effective
                {
                    // El adaptador solo ejecuta el candidato que le dieron; si la
                    // petición no coincide con el plan, es un bug del llamador, no
                    // una decisión que este pueda tomar en silencio.
                    return Err(anyhow!(
                        "SourceIdentityMissing: Qobuz request does not match its resolution plan"
                    ));
                }
                let mut candidate_ids = vec![planned_account.account_id];
                // Punto 2: los hermanos del plan (MISMO servicio, MISMA pista,
                // orden ya decidido por `get_service_fallback_account_ids`) se
                // añaden como recuperación de payload/entitlement. La cuenta
                // primaria sigue yendo primera: esto no reordena la decisión,
                // solo evita que un sample servido por la primaria condene el
                // ítem cuando otra cuenta del plan puede entregar el flujo
                // completo. El carril sin plan ya aplica esta misma política.
                for sibling in &primary.sibling_accounts {
                    if sibling.account_id != planned_account.account_id
                        && !candidate_ids.contains(&sibling.account_id)
                    {
                        candidate_ids.push(sibling.account_id);
                    }
                }
                candidate_ids
            } else if let Some(pool) = db_opt {
                Self::fallback_accounts(pool).await
            } else {
                Vec::new()
            };

            let mut last_error: Option<anyhow::Error> = None;
            // Reported before any other account's failure: this account works.
            let mut stream_refused: Option<anyhow::Error> = None;
            let mut resolved_stream_context: Option<(
                i64,
                String,
                QobuzTrack,
                StreamResolution,
                u64,
            )> = None;

            // 4. Staging path setup — antes del primer intento de payload: cada
            // cuenta candidata descarga y valida su propio intento en el mismo
            // `.part`; todo fallo lo limpia antes del siguiente.
            let out_dir = PathBuf::from(&request.output_dir);
            let staging_dir = out_dir.join(".staging");
            tokio::fs::create_dir_all(&staging_dir).await?;
            let nomedia_path = staging_dir.join(".nomedia");
            if !nomedia_path.exists() {
                let _ = tokio::fs::write(&nomedia_path, b"").await;
            }
            let staging_path =
                staging_dir.join(format!("{}.part", sanitize_filename(&request.item_id)));

            if !candidate_account_ids.is_empty() {
                let pool = db_opt.expect("pool exists if candidate_account_ids is not empty");
                for (attempt_idx, &cand_account_id) in candidate_account_ids.iter().enumerate() {
                    let token = match self
                        .resolve_token_for_account(pool, Some(cand_account_id))
                        .await
                    {
                        Ok(t) => t,
                        Err(QobuzAuthStatus::RequiresAuth(reason)) => {
                            warn!(
                                account_id = cand_account_id,
                                error = %reason,
                                "Qobuz candidate account failed auth resolution"
                            );
                            record_candidate_failure(
                                &mut last_error,
                                anyhow!("RequiresAuth: {}", reason),
                            );
                            continue;
                        }
                    };
                    // A browser token cannot reveal subscription flags. Keep
                    // unknown accounts unknown; no per-track entitlement probe.

                    let token_ref = Some(token.as_str());

                    info!(
                        account_id = cand_account_id,
                        attempt = attempt_idx + 1,
                        total_candidates = candidate_account_ids.len(),
                        "Attempting Qobuz stream resolution with candidate user account"
                    );

                    // 2. ResolveStream phase (Entity lookup + Stream URL resolution)
                    phase_tracker.start_phase(DownloadPhase::ResolveStream);
                    let track = if let Some(ref s_track_id) = request.service_track_id {
                        if let Ok(tid) = s_track_id.parse::<i64>() {
                            let locked = match self.get_track_by_id(tid, token_ref).await {
                                Ok(t) => t,
                                Err(e) => {
                                    warn!(account_id = cand_account_id, error = %e, "Qobuz get_track_by_id failed with candidate account");
                                    if crate::services::session_verdict::is_blocked_response(
                                        &e.to_string(),
                                    ) {
                                        return Err(e);
                                    }
                                    record_candidate_failure(&mut last_error, e);
                                    continue;
                                }
                            };
                            match self
                                .verify_or_recover_locked_entity(request, locked, token_ref)
                                .await
                            {
                                Ok(t) => t,
                                Err(e) => {
                                    warn!(
                                        account_id = cand_account_id,
                                        error = %e,
                                        "Qobuz locked-source identity verification failed"
                                    );
                                    if crate::services::session_verdict::is_blocked_response(
                                        &e.to_string(),
                                    ) {
                                        return Err(e);
                                    }
                                    record_candidate_failure(&mut last_error, e);
                                    continue;
                                }
                            }
                        } else {
                            return Err(anyhow!(
                                "SourceIdentityMissing: Non-numeric service_track_id '{}'",
                                s_track_id
                            ));
                        }
                    } else {
                        if !request.allow_fallback || !request.smart_studio_origin {
                            return Err(anyhow!(
                            "SourceIdentityMissing: No locked service_track_id and allow_fallback=false"
                        ));
                        }
                        match self
                            .discover_edition(
                                &Self::request_identity(request),
                                request.isrc.as_deref(),
                                token_ref,
                            )
                            .await
                        {
                            Ok(t) => t,
                            Err(e) => {
                                warn!(account_id = cand_account_id, error = %e, "Qobuz edition discovery failed with candidate account");
                                if crate::services::session_verdict::is_blocked_response(
                                    &e.to_string(),
                                ) {
                                    return Err(e);
                                }
                                record_candidate_failure(&mut last_error, e);
                                continue;
                            }
                        }
                    };

                    // 3. Resolve Stream URL
                    let stream_res = match self
                        .get_download_url(
                            track.id,
                            &request.quality,
                            token_ref,
                            request.allow_fallback,
                        )
                        .await
                    {
                        Ok(res) => res,
                        Err(e) => {
                            warn!(
                                account_id = cand_account_id,
                                error = %e,
                                "Candidate Qobuz account failed stream resolution; checking sibling account"
                            );
                            if is_account_scoped_payload_failure(&e) {
                                record_delivery(pool, cand_account_id, track.id, true).await;
                            }
                            if crate::services::session_verdict::is_blocked_response(&e.to_string())
                            {
                                return Err(e);
                            }
                            record_candidate_failure(&mut last_error, e);
                            continue;
                        }
                    };

                    // 3b. Payload gate: descargar y VALIDAR antes de dar la
                    // cuenta por buena. Una URL válida puede esconder un sample
                    // de 30 s (evidencia en vivo con cuentas sin entitlement
                    // completo) que solo el payload delata. Ese fallo es
                    // evidencia POR CUENTA: la siguiente cuenta candidata del
                    // plan prueba la MISMA edición en lugar de que el ítem falle
                    // con el primer intento.
                    let mut complements = self
                        .complements(
                            request,
                            &track,
                            &stream_res,
                            Some(cand_account_id),
                            db_opt,
                            cancel_token,
                        )
                        .await;
                    match complements
                        .during(self.download_and_validate_staged_payload(
                            request,
                            &track,
                            &stream_res,
                            token_ref,
                            &staging_path,
                            &mut phase_tracker,
                            cancel_token,
                        ))
                        .await
                    {
                        Ok(downloaded_bytes) => {
                            phase_tracker.start_phase(DownloadPhase::ResolveLyrics);
                            complements.finish(cancel_token).await;
                            record_delivery(pool, cand_account_id, track.id, false).await;
                            resolved_stream_context =
                                Some((cand_account_id, token, track, stream_res, downloaded_bytes));
                            break;
                        }
                        Err(e) if is_account_scoped_payload_failure(&e) => {
                            warn!(
                                account_id = cand_account_id,
                                error = %e,
                                "Qobuz candidate account served a preview/short payload; checking sibling account"
                            );
                            record_delivery(pool, cand_account_id, track.id, true).await;
                            if crate::services::session_verdict::is_blocked_response(&e.to_string())
                            {
                                return Err(e);
                            }
                            record_candidate_failure(&mut last_error, e);
                            continue;
                        }
                        Err(e) if e.to_string().contains(STREAM_REFUSED) => {
                            warn!(
                                account_id = cand_account_id,
                                error = %e,
                                "Qobuz refused this account's audio link; checking sibling account"
                            );
                            stream_refused = Some(e);
                            continue;
                        }
                        Err(e) => return Err(e),
                    }
                }
            }

            let (account_id, token, track, stream_res, downloaded_bytes) = if let Some((
                account_id,
                token,
                track,
                stream_res,
                downloaded_bytes,
            )) =
                resolved_stream_context
            {
                (Some(account_id), token, track, stream_res, downloaded_bytes)
            } else if candidate_account_ids.is_empty() {
                // Fallback for cases with no pool or no candidate accounts in SQLite
                let token = match self.resolve_token(db_opt).await {
                    Ok(token) => token,
                    Err(QobuzAuthStatus::RequiresAuth(reason)) => {
                        let err_msg = format!("RequiresAuth: {}", reason);
                        PROGRESS_TRACKER.update(DownloadProgress::failed(item_id, &err_msg));
                        return Err(anyhow!("{}", err_msg));
                    }
                };
                let token_ref = Some(token.as_str());

                // 2. ResolveStream phase
                phase_tracker.start_phase(DownloadPhase::ResolveStream);
                let track = if let Some(ref s_track_id) = request.service_track_id {
                    if let Ok(tid) = s_track_id.parse::<i64>() {
                        let locked = self.get_track_by_id(tid, token_ref).await?;
                        self.verify_or_recover_locked_entity(request, locked, token_ref)
                            .await?
                    } else {
                        return Err(anyhow!(
                            "SourceIdentityMissing: Non-numeric service_track_id '{}'",
                            s_track_id
                        ));
                    }
                } else {
                    if !request.allow_fallback || !request.smart_studio_origin {
                        return Err(anyhow!(
                        "SourceIdentityMissing: No locked service_track_id and allow_fallback=false"
                    ));
                    }
                    self.discover_edition(
                        &Self::request_identity(request),
                        request.isrc.as_deref(),
                        token_ref,
                    )
                    .await?
                };

                // 3. Resolve Stream URL
                let stream_res = self
                    .get_download_url(
                        track.id,
                        &request.quality,
                        token_ref,
                        request.allow_fallback,
                    )
                    .await?;

                let mut complements = self
                    .complements(request, &track, &stream_res, None, db_opt, cancel_token)
                    .await;
                let downloaded_bytes = complements
                    .during(self.download_and_validate_staged_payload(
                        request,
                        &track,
                        &stream_res,
                        token_ref,
                        &staging_path,
                        &mut phase_tracker,
                        cancel_token,
                    ))
                    .await?;
                phase_tracker.start_phase(DownloadPhase::ResolveLyrics);
                complements.finish(cancel_token).await;

                (None, token, track, stream_res, downloaded_bytes)
            } else {
                let err = stream_refused.or(last_error).unwrap_or_else(|| {
                anyhow!("RequiresAuth: Your Qobuz account is disconnected. Sign in again in Syncify (Settings > Accounts).")
            });
                let err_msg = err.to_string();
                PROGRESS_TRACKER.update(DownloadProgress::failed(item_id, &err_msg));
                return Err(err);
            };
            let token_ref = Some(token.as_str());
            let cover_identity = Self::track_cover_identity(request, &track, account_id);

            // 5. La transferencia y la validación del payload ya ocurrieron por
            // cuenta (o en la cuenta única del carril sin plan); aquí solo queda
            // el trabajo de tagging/promoción sobre un payload ya validado.
            self.process_downloaded_staging(
                request,
                &track,
                &stream_res,
                &staging_path,
                downloaded_bytes,
                phase_tracker,
                token_ref,
                db_opt,
                cover_identity,
                cancel_token,
                lyrics_identity,
            )
            .await
        })
    }

    /// Artista y álbum con los que se etiqueta y se buscan portada y letra.
    fn catalog_names(request: &DownloadRequest, track: &QobuzTrack) -> (String, String) {
        let artist = track.performer.as_ref().and_then(|p| p.name.clone());
        let album = track.album.as_ref().and_then(|a| a.title.clone());
        (
            artist.unwrap_or_else(|| request.artist_name.clone()),
            album.unwrap_or_else(|| request.album_name.clone()),
        )
    }

    fn lyrics_duration_secs(request: &DownloadRequest, track: &QobuzTrack) -> f64 {
        if track.duration > 0 {
            track.duration as f64
        } else {
            (request.duration_ms / 1000) as f64
        }
    }

    /// El ISRC de la pista que se entrega; el de la petición si Qobuz no lo da.
    fn lyrics_isrc(request: &DownloadRequest, track: &QobuzTrack) -> Option<String> {
        let own = track.isrc.clone().filter(|isrc| !isrc.trim().is_empty());
        own.or_else(|| request.isrc.clone())
    }

    fn track_cover_candidates(request: &DownloadRequest, track: &QobuzTrack) -> Vec<String> {
        let image = track.album.as_ref().and_then(|a| a.image.as_ref());
        Self::qobuz_cover_candidates(&[
            image.and_then(|i| i.large.as_deref()),
            request.cover_url.as_deref(),
            image.and_then(|i| i.small.as_deref()),
        ])
    }

    fn track_cover_identity(
        request: &DownloadRequest,
        track: &QobuzTrack,
        account_id: Option<i64>,
    ) -> Option<crate::download::cover_art::CoverIdentity> {
        let album_id = track
            .album
            .as_ref()
            .map(|album| album.id.as_str())
            .filter(|id| !id.trim().is_empty());
        crate::download::cover_art::CoverIdentity::new(
            "qobuz",
            account_id?,
            album_id.or(request.service_album_id.as_deref())?,
        )
    }

    /// DLX-02 (#43): portada y letra de esta edición, para pedirlas mientras
    /// llega el audio. Una entrega MP3 no las usa.
    async fn complements<'a>(
        &'a self,
        request: &DownloadRequest,
        track: &QobuzTrack,
        stream_res: &StreamResolution,
        account_id: Option<i64>,
        db_opt: Option<&sqlx::SqlitePool>,
        cancel_token: Option<&'a CancellationToken>,
    ) -> Complements<'a> {
        if stream_res.format_id == "5" {
            return Complements::none();
        }
        let (artist, album) = Self::catalog_names(request, track);
        Complements::new(
            &self.client,
            CoverRequest {
                candidates: Self::track_cover_candidates(request, track),
                identity: Self::track_cover_identity(request, track, account_id),
            },
            Some(LyricsRequest {
                service: match db_opt {
                    Some(pool) => crate::download::lyrics::pipeline_from_db(pool).await,
                    None => crate::download::lyrics::pipeline_default(),
                },
                artist,
                title: syncify_lyrics_domain::lyrics_title(
                    track.title.as_deref().unwrap_or_default(),
                    track.version.as_deref(),
                ),
                album,
                isrc: Self::lyrics_isrc(request, track),
                duration_secs: Self::lyrics_duration_secs(request, track),
            }),
            cancel_token,
        )
    }

    /// #849/#862: candidatas de portada de Qobuz, sin repetir y en orden de
    /// preferencia: las variantes grandes (`_max`, `_org`) de cada URL conocida
    /// (`large`, `small`, la de la petición) y la URL original de cada una.
    fn qobuz_cover_candidates(urls: &[Option<&str>]) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for url in urls.iter().flatten().filter(|u| !u.trim().is_empty()) {
            for candidate in crate::download::cover_art::qobuz_cover_url_candidates(url) {
                if seen.insert(candidate.clone()) {
                    out.push(candidate);
                }
            }
        }
        out
    }

    /// #862: recorre las candidatas con el transporte de `cover_art`; un fallo
    /// deja su rastro (URL redactada, estado, tamaño) y la cancelación limpia
    /// el staging y aborta.
    async fn fetch_best_static_cover_for_qobuz(
        client: &reqwest::Client,
        candidates: &[String],
        identity: Option<&crate::download::cover_art::CoverIdentity>,
        cancel_token: Option<&CancellationToken>,
        staging_path: &Path,
    ) -> Result<Option<crate::download::cover_art::CoverFetch>, anyhow::Error> {
        match crate::download::cover_art::fetch_first_cover(
            client,
            candidates,
            identity,
            cancel_token,
        )
        .await
        {
            Ok(search) => Ok(search.cover),
            Err(crate::download::cover_art::CoverError::Cancelled) => {
                if let Err(error) = tokio::fs::remove_file(staging_path).await {
                    warn!(path = %staging_path.display(), %error, "[Qobuz] Failed to clean cancelled staging payload");
                }
                Err(anyhow!("Download cancelled by user"))
            }
            Err(_) => Ok(None),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn process_downloaded_staging<'a>(
        &'a self,
        request: &'a DownloadRequest,
        track: &'a QobuzTrack,
        stream_res: &'a StreamResolution,
        staging_path: &'a Path,
        _downloaded_bytes: u64,
        mut phase_tracker: DownloadPhaseTracker,
        token_ref: Option<&'a str>,
        db_opt: Option<&'a sqlx::SqlitePool>,
        cover_identity: Option<crate::download::cover_art::CoverIdentity>,
        cancel_token: Option<&'a CancellationToken>,
        lyrics_identity: LyricsTrackIdentity,
    ) -> Pin<Box<dyn Future<Output = Result<DownloadResult>> + Send + 'a>> {
        Box::pin(async move {
            let item_id = &request.item_id;
            let out_dir = PathBuf::from(&request.output_dir);

            // 6. ValidateAudio phase
            phase_tracker.start_phase(DownloadPhase::ValidateAudio);
            let is_flac = stream_res.format_id != "5";

            // The resolved format_id only says what was ASKED for; the payload decides
            // what was actually served. Reject short or mismatched samples before tagging.
            let header_bytes = match validate_staged_qobuz_payload(
                staging_path,
                &stream_res.format_id,
                request.duration_ms,
            )
            .await
            {
                Ok(header) => header,
                Err(e) => {
                    let _ = tokio::fs::remove_file(&staging_path).await;
                    return Err(e);
                }
            };

            // F3.4: Inspect STREAMINFO header from downloaded FLAC to extract true physical bit_depth and sample_rate
            let (real_bit_depth, real_sample_rate) = if is_flac {
                if let Some(info) = AudioByteValidator::parse_flac_streaminfo(&header_bytes) {
                    (info.bits_per_sample as i32, info.sample_rate as f64)
                } else if let Some(info) =
                    crate::download::file_io::read_flac_streaminfo(&staging_path).await
                {
                    info
                } else {
                    (
                        track.maximum_bit_depth.unwrap_or(16),
                        track.maximum_sampling_rate.unwrap_or(44.1) * 1000.0,
                    )
                }
            } else {
                (
                    track.maximum_bit_depth.unwrap_or(16),
                    track.maximum_sampling_rate.unwrap_or(44.1) * 1000.0,
                )
            };

            // 7. Tagging with metaflac (VORBIS_COMMENT and PICTURE) + Full Enrichment
            // #891: letra, portadas y booklet en un directorio propio que se borra
            // al soltarlo. En el `.staging` común, `cover.webp` tenía un nombre
            // fijo: quedaba ahí con la portada animada desactivada y la descarga
            // de otro álbum (a la vez o después) reutilizaba la que no era suya.
            let sidecar_staging =
                crate::download::staging::StagingDir::create(&out_dir, "qobuz").await?;
            let staging_dir = sidecar_staging.path().to_path_buf();
            let mut staged_lrc_path: Option<PathBuf> = None;
            let mut unsaved = UnsavedSidecars::default();
            // #760: lo que la verificación de etiquetas confirmó incrustado en
            // el audio; decide si los sidecars aparte sobran.
            let mut lyrics_embedded_in_tags = false;
            let mut cover_embedded_in_tags = false;
            let mut animated_cover_embedded_in_tags = false;
            let mut resolved_lyrics_res: Option<LyricsResolution> = None;
            let mut staged_cover_jpg_path: Option<PathBuf> = None;
            let mut staged_cover_webp_path: Option<PathBuf> = None;
            let mut staged_booklet_path: Option<PathBuf> = None;
            let mut resolved_musicbrainz_id: Option<String> = None;

            let (artist_name, album_title) = Self::catalog_names(request, track);
            let album_artist = track
                .album
                .as_ref()
                .and_then(|a| a.artist.as_ref())
                .and_then(|ar| ar.name.clone())
                .or_else(|| request.album_artist.clone())
                .or_else(|| Some(artist_name.clone()));
            let composer = track.composer.as_ref().and_then(|c| c.name.clone());
            let track_num = track.track_number.unwrap_or(request.track_number) as u32;
            let track_tot = track
                .album
                .as_ref()
                .and_then(|a| a.tracks_count)
                .unwrap_or(request.total_tracks) as u32;
            let disc_num = track.media_number.unwrap_or(request.disc_number) as u32;
            let disc_tot = track
                .album
                .as_ref()
                .and_then(|a| a.media_count)
                .unwrap_or(1) as u32;
            // What the API reports for this item, and the fallback used for tags.
            let item_isrc = track.isrc.clone().filter(|isrc| !isrc.trim().is_empty());
            let item_duration_secs = (track.duration > 0).then_some(track.duration as f64);
            let item_release_id = track
                .album
                .as_ref()
                .map(|a| a.id.clone())
                .filter(|id| !id.trim().is_empty());
            let item_release_kind = Self::release_kind(&track);
            let isrc_val = item_isrc.clone().or_else(|| request.isrc.clone());
            let rel_date = track
                .album
                .as_ref()
                .and_then(|a| a.release_date_original.clone())
                .or_else(|| request.release_date.clone());
            let rel_year = rel_date
                .as_ref()
                .and_then(|d| d.split('-').next().map(|y| y.to_string()));
            let label_val = track
                .album
                .as_ref()
                .and_then(|a| a.label.as_ref())
                .and_then(|l| l.name.clone());
            let barcode_val = track.album.as_ref().and_then(|a| a.upc.clone());
            let explicit_val = track.parental_warning;
            // #851: Qobuz repite a veces el aviso («2020 Sello 2020 Sello»).
            let copyright_val = track
                .copyright
                .as_deref()
                .map(syncify_core_domain::dedupe_copyright)
                .filter(|c| !c.is_empty());
            let performers_val = track
                .performers
                .clone()
                .or_else(|| Some(artist_name.clone()));
            let work_val = track.work.clone();

            // #458: metadatos extendidos para las variables de plantilla. Se
            // capturan antes del bloque de tagging para que sigan vivos al
            // resolver la ruta de promoción.
            let mut resolved_musicbrainz_release_id: Option<String> = None;
            let mut resolved_catalog_number: Option<String> = None;
            let mut resolved_label = label_val.clone();
            let mut resolved_genre = track
                .album
                .as_ref()
                .and_then(|a| a.genre.as_ref())
                .and_then(QobuzGenre::tag_genre);
            let mut resolved_release_type: Option<String> = None;
            let mut resolved_media: Option<String> = None;
            let mut resolved_barcode = barcode_val.clone();

            let mut has_lyrics_cached = false;
            // #761: set when `storage_format` asks for no `.lrc`; carries
            // whether the lyric still goes into the tags.
            let mut lyrics_db_only: Option<bool> = None;
            let mut has_cover_cached = false;
            let mut has_mb_cached = false;

            if is_flac {
                PROGRESS_TRACKER.update(DownloadProgress::finalizing(item_id));

                let mut flac_meta = FlacMetadata {
                    title: tag_title(
                        track.title.as_deref().unwrap_or_default(),
                        track.version.as_deref(),
                        &album_title,
                        &request.track_name,
                    ),
                    version: track.version.clone(),
                    artist: artist_name.clone(),
                    album: album_title.clone(),
                    album_artist: album_artist.clone(),
                    composer: composer.clone(),
                    performers: performers_val.clone(),
                    work: work_val.clone(),
                    track_number: track_num,
                    track_total: track_tot,
                    disc_number: disc_num,
                    disc_total: disc_tot,
                    isrc: isrc_val.clone(),
                    release_date: rel_date.clone(),
                    release_year: rel_year.clone(),
                    original_date: rel_date.clone(),
                    copyright: copyright_val.clone(),
                    label: label_val.clone(),
                    barcode: barcode_val.clone(),
                    explicit: explicit_val,
                    audio_source: Some("Qobuz".to_string()),
                    bit_depth: Some(real_bit_depth),
                    sample_rate: Some(real_sample_rate),
                    comment: Some(format!(
                        "Audio: Qobuz FLAC ({}bit/{:.1}kHz) | Engine: Syncify Production",
                        real_bit_depth,
                        real_sample_rate / 1000.0
                    )),
                    ..Default::default()
                };

                // 7a. ResolveCover phase
                phase_tracker.start_phase(DownloadPhase::ResolveCover);
                let mut cover_candidates = Self::track_cover_candidates(request, track);

                let mut raw_jpeg_bytes: Option<Vec<u8>> = None;
                let mut static_cover = QobuzDownloader::fetch_best_static_cover_for_qobuz(
                    &self.client,
                    &cover_candidates,
                    cover_identity.as_ref(),
                    cancel_token,
                    staging_path,
                )
                .await?;

                // #862: sin candidata válida en el payload de la pista, la imagen
                // del álbum por `album/get` es la última fuente de Qobuz.
                if static_cover.is_none() {
                    let album_id = track
                        .album
                        .as_ref()
                        .map(|a| a.id.clone())
                        .filter(|id| !id.trim().is_empty())
                        .or_else(|| request.service_album_id.clone());
                    if let Some(album_id) = album_id {
                        match self.get_album_by_id(&album_id, token_ref).await {
                            Ok(album_entity) => {
                                let image = album_entity.image;
                                let extra = QobuzDownloader::qobuz_cover_candidates(&[
                                    image.as_ref().and_then(|i| i.large.as_deref()),
                                    image.as_ref().and_then(|i| i.small.as_deref()),
                                ])
                                .into_iter()
                                .filter(|c| !cover_candidates.contains(c))
                                .collect::<Vec<_>>();
                                if !extra.is_empty() {
                                    static_cover =
                                        QobuzDownloader::fetch_best_static_cover_for_qobuz(
                                            &self.client,
                                            &extra,
                                            cover_identity.as_ref(),
                                            cancel_token,
                                            staging_path,
                                        )
                                        .await?;
                                    cover_candidates.extend(extra);
                                }
                            }
                            Err(error) => {
                                warn!(
                                    album_id = %album_id,
                                    error = %crate::download::cover_art::redact_url_queries(&error.to_string()),
                                    "[Qobuz] album/get did not provide a cover image"
                                );
                            }
                        }
                    }
                }

                if let Some(cover) = static_cover {
                    let cover_staging =
                        staging_dir.join(format!("{}.cover.jpg", sanitize_filename(item_id)));
                    if let Err(error) = tokio::fs::write(&cover_staging, cover.bytes.as_ref()).await
                    {
                        warn!(
                            path = %cover_staging.display(),
                            %error,
                            "[Qobuz] Failed to write static cover staging sidecar"
                        );
                    } else {
                        staged_cover_jpg_path = Some(cover_staging);
                    }
                    raw_jpeg_bytes = Some(cover.bytes.to_vec());
                    has_cover_cached = cover.cache_hit;
                } else {
                    warn!(
                        candidates = cover_candidates.len(),
                        "[Qobuz] No static cover could be fetched from any candidate (see [cover] warnings for URL, status and size)"
                    );
                }

                // Attempt Apple Music Animated Cover resolution for motion artwork
                let mut animated_cover_bytes: Option<Vec<u8>> = None;
                match resolve_and_download_animated_cover(
                    &self.client,
                    &artist_name,
                    &album_title,
                    &staging_dir,
                )
                .await
                {
                    AnimatedCoverStatus::Success(webp_path) => {
                        info!(
                        "[Qobuz] ✓ Motion cover art resolved and downloaded from Apple Music: {:?}",
                        webp_path
                    );
                        if let Ok(webp_bytes) = tokio::fs::read(&webp_path).await {
                            if webp_bytes.len() >= 30 {
                                use syncify_core_domain::byte_validators::WebpByteValidator;
                                if let Ok(info) =
                                    WebpByteValidator::validate_animated_webp(&webp_bytes)
                                {
                                    info!(
                                        "[Qobuz] ✓ Validated animated WebP: {} frames, {}x{} px",
                                        info.anmf_frame_count,
                                        info.canvas_width,
                                        info.canvas_height
                                    );
                                    // #623: keep the animated bytes for the shared cover
                                    // decision; the sidecar is still preserved separately.
                                    animated_cover_bytes = Some(webp_bytes);
                                    staged_cover_webp_path = Some(webp_path);
                                    has_cover_cached = true;
                                } else {
                                    warn!("[Qobuz] Animated WebP failed structural validation (falling back to static cover)");
                                }
                            } else {
                                warn!("[Qobuz] Animated WebP candidate is smaller than 30 bytes, skipping: {:?}", webp_path);
                            }
                        }
                    }
                    AnimatedCoverStatus::NotFound => {
                        debug!("[Qobuz] No motion cover art found for '{} - {}' (falling back to static cover)", artist_name, album_title);
                    }
                    AnimatedCoverStatus::SourceUnavailable(reason) => {
                        warn!("[Qobuz] Animated cover source unavailable: {} (falling back to static cover)", reason);
                    }
                    AnimatedCoverStatus::Failed(reason) => {
                        warn!("[Qobuz] Animated cover resolution/conversion failed: {} (falling back to static cover)", reason);
                    }
                }

                // #623 / ADR-0032: one shared decision for the FLAC PICTURE payload(s).
                // Embedding the animated WebP depends on the animated sidecar being enabled.
                let selected_cover = crate::download::cover_embed::select_flac_cover_with_mode(
                    raw_jpeg_bytes.as_deref(),
                    animated_cover_bytes.as_deref(),
                    request.artifact_policy.animated_cover
                        && request.artifact_policy.embed_animated_cover,
                    request.artifact_policy.animated_cover_coexistence,
                    "Qobuz Cover Art",
                    "Apple Music Animated Cover",
                );
                flac_meta.cover_data = selected_cover.cover_data;
                flac_meta.embed_animated_cover = selected_cover.embed_animated_cover;
                flac_meta.secondary_static_cover_data = selected_cover.secondary_static_cover_data;
                flac_meta.clear_secondary_static_cover =
                    selected_cover.clear_secondary_static_cover;
                flac_meta.cover_source = selected_cover.cover_source;

                // 7b. ResolveLyrics phase
                phase_tracker.start_phase(DownloadPhase::ResolveLyrics);
                let lyrics_service = match db_opt {
                    Some(pool) => crate::download::lyrics::pipeline_from_db(pool).await,
                    None => crate::download::lyrics::pipeline_default(),
                };
                // #761: `storage_format` may switch tag embedding off.
                let lyrics_storage = lyrics_service.storage_policy();
                let lyrics_embed_allowed = lyrics_storage.embed_in_tags;
                if !lyrics_storage.write_sidecar {
                    lyrics_db_only = Some(lyrics_embed_allowed);
                }
                let duration_sec = Self::lyrics_duration_secs(request, track);

                resolved_lyrics_res = None;

                let mut lyrics_attempt =
                    crate::services::lyrics_negative_cache::DownloadLyricsAttempt::start();
                match lyrics_service
                    .resolve_lyrics_and_sidecar(
                        &artist_name,
                        &syncify_lyrics_domain::lyrics_title(
                            track.title.as_deref().unwrap_or_default(),
                            track.version.as_deref(),
                        ),
                        crate::download::lyrics::ReleaseHints::new(
                            Some(&album_title),
                            Self::lyrics_isrc(request, track).as_deref(),
                        ),
                        duration_sec,
                    )
                    .await
                {
                    Ok(delivery) => {
                        lyrics_attempt.observe(&delivery);
                        if let (Some(pool), Some(tid)) = (db_opt, lyrics_identity.track_id()) {
                            lyrics_attempt.record(pool, tid).await;
                        }
                        let LyricsDelivery {
                            resolution: res,
                            sidecar: sidecar_opt,
                            ..
                        } = delivery;
                        if res.status == ResolutionStatus::Resolved {
                            let track_id = lyrics_identity.track_id();
                            let format = match res.sync_type {
                                syncify_lyrics_domain::LyricsSyncType::KaraokeWordSynced
                                | syncify_lyrics_domain::LyricsSyncType::LineSynced => "lrc",
                                syncify_lyrics_domain::LyricsSyncType::Plain => "plain",
                                syncify_lyrics_domain::LyricsSyncType::Instrumental => {
                                    "instrumental"
                                }
                                syncify_lyrics_domain::LyricsSyncType::None => "none",
                            };
                            let blocked = if lyrics_identity.lyrics_fail_closed() {
                                true
                            } else if let (Some(pool), Some(tid)) = (db_opt, track_id) {
                                crate::commands::lyrics::lyrics_auto_blocked(pool, tid, format)
                                    .await
                                    .map_err(anyhow::Error::msg)?
                            } else {
                                // A direct download has no persisted deletion intent.
                                lyrics_blocked_without_db_identity()
                            };
                            if blocked {
                                debug!("[Qobuz] Skipping automatically resolved lyrics for deleted or unattributed track");
                            } else {
                                let tags = res.to_tag_contract();
                                if lyrics_embed_allowed {
                                    if let Some(ref lyr) = tags.lyrics {
                                        flac_meta.lyrics_lrc = Some(lyr.clone());
                                    }
                                    if let Some(ref src) = tags.source {
                                        flac_meta.lyrics_source = Some(src.clone());
                                    }
                                }

                                if let Some(ref lrc_content) = sidecar_opt {
                                    let lrc_staging = staging_dir
                                        .join(format!("{}.lrc", sanitize_filename(item_id)));
                                    match tokio::fs::write(&lrc_staging, lrc_content).await {
                                        Ok(()) => {
                                            staged_lrc_path = Some(lrc_staging);
                                            info!("[Qobuz] Synced lyrics acquired from {}: embedded and staged as .lrc", res.provider);
                                        }
                                        Err(error) => {
                                            warn!(path = %lrc_staging.display(), %error, "[Qobuz] Synced lyrics could not be staged");
                                            unsaved.record_lyrics(error);
                                        }
                                    }
                                } else {
                                    info!(
                                        "[Qobuz] Lyrics acquired from {} ({:?}, no .lrc file needed)",
                                        res.provider, res.sync_type
                                    );
                                }

                                has_lyrics_cached = true;
                                resolved_lyrics_res = Some(res);
                            }
                        } else {
                            info!("[Qobuz] Lyrics not resolved (status: {:?})", res.status);
                        }
                    }
                    Err(e) => {
                        debug!("[Qobuz] Lyrics resolution error (best-effort): {}", e);
                    }
                }

                // 7c. Digital Booklet (Goodies) PDF Resolution (Best-Effort)
                let mut goodies_list = track.album.as_ref().and_then(|a| a.goodies.clone());
                if goodies_list.as_ref().map(|g| g.is_empty()).unwrap_or(true) {
                    if let Some(album_id) = track
                        .album
                        .as_ref()
                        .map(|a| a.id.as_str())
                        .filter(|id| !id.trim().is_empty())
                    {
                        if let Ok(album_entity) = self.get_album_by_id(album_id, token_ref).await {
                            goodies_list = album_entity.goodies;
                        }
                    }
                }

                if let Some(goodies) = goodies_list {
                    for g in goodies {
                        let is_pdf = g
                            .url
                            .as_deref()
                            .map(|u: &str| {
                                u.ends_with(".pdf") || u.contains("booklet") || u.contains("pdf")
                            })
                            .unwrap_or(false)
                            || g.original_url
                                .as_deref()
                                .map(|u: &str| {
                                    u.ends_with(".pdf")
                                        || u.contains("booklet")
                                        || u.contains("pdf")
                                })
                                .unwrap_or(false)
                            || g.name
                                .as_deref()
                                .map(|n: &str| {
                                    n.to_lowercase().contains("booklet")
                                        || n.to_lowercase().contains("pdf")
                                        || n.to_lowercase().contains("livret")
                                })
                                .unwrap_or(false)
                            || g.file_format_id == Some(21)
                            || g.file_format_id == Some(1);
                        if is_pdf {
                            if let Some(g_url) = g.url.as_deref().or(g.original_url.as_deref()) {
                                if let Err(err) =
                                    crate::download::http_client::validate_outbound_url(
                                        g_url,
                                        syncify_core_domain::url_guard::OutboundUrlPolicy::strict(),
                                    )
                                    .await
                                {
                                    warn!(
                                        url = %crate::download::cover_art::redact_url_queries(g_url),
                                        error = %err,
                                        "[Qobuz] Rejected unsafe digital booklet URL"
                                    );
                                    continue;
                                }
                                if let Ok(resp) = self.client.get(g_url).send().await {
                                    if resp.status().is_success() {
                                        if let Ok(bytes) = resp.bytes().await {
                                            if bytes.starts_with(b"%PDF") {
                                                let booklet_staging = staging_dir.join(format!(
                                                    "{}.booklet.pdf",
                                                    sanitize_filename(item_id)
                                                ));
                                                let _ = tokio::fs::write(&booklet_staging, &bytes)
                                                    .await;
                                                staged_booklet_path = Some(booklet_staging);
                                                info!(
                                                "[Qobuz] ✓ Staged digital booklet PDF ({} bytes)",
                                                bytes.len()
                                            );
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // 7d. EnrichMetadata phase
                phase_tracker.start_phase(DownloadPhase::EnrichMetadata);
                let origin_meta = OriginTrackMetadata {
                    title: track.title.clone(),
                    artist: Some(artist_name.clone()),
                    album: Some(album_title.clone()),
                    album_artist: album_artist.clone(),
                    composer: composer.clone(),
                    performers: performers_val.clone(),
                    work: work_val.clone(),
                    genre: track.album.as_ref().and_then(QobuzAlbum::genre_name),
                    bpm: track.bpm,
                    track_number: Some(track_num),
                    disc_number: Some(disc_num),
                    track_total: Some(track_tot),
                    disc_total: Some(disc_tot),
                    release_year: rel_year.clone(),
                    release_date: rel_date.clone(),
                    original_date: rel_date.clone(),
                    isrc: isrc_val.clone(),
                    label: label_val.clone(),
                    barcode: barcode_val.clone(),
                    copyright: copyright_val.clone(),
                    explicit: explicit_val,
                    audio_source: Some("Qobuz".to_string()),
                    source_name: "Qobuz".to_string(),
                    ..Default::default()
                };

                let enrichment_engine = match db_opt {
                    Some(db) => EnrichmentEngine::with_db(db.clone()),
                    None => EnrichmentEngine::new(),
                };
                let enriched = enrichment_engine
                    .resolve_track_metadata(
                        &artist_name,
                        &album_title,
                        track.title.as_deref().unwrap_or_default(),
                        isrc_val.as_deref(),
                        Some(&origin_meta),
                    )
                    .await;

                if let Some(lbl) = enriched.label.value() {
                    flac_meta.label = Some(lbl.to_string());
                    resolved_label = Some(lbl.to_string());
                }
                if let Some(cat) = enriched.catalog_number.value() {
                    flac_meta.catalog_number = Some(cat.to_string());
                    resolved_catalog_number = Some(cat.to_string());
                }
                if let Some(bc) = enriched.barcode.value() {
                    flac_meta.barcode = Some(bc.to_string());
                    resolved_barcode = Some(bc.to_string());
                }
                if let Some(od) = enriched.original_date.value() {
                    flac_meta.original_date = Some(od.to_string());
                }
                if let Some(rtype) = enriched.release_type.value() {
                    flac_meta.release_type = Some(rtype.to_string());
                    resolved_release_type = Some(rtype.to_string());
                }
                if let Some(rstat) = enriched.release_status.value() {
                    flac_meta.release_status = Some(rstat.to_string());
                }
                if let Some(rcntry) = enriched.release_country.value() {
                    flac_meta.release_country = Some(rcntry.to_string());
                }
                if let Some(genre) = enriched.genre.value() {
                    flac_meta.genre = Some(genre.to_string());
                    resolved_genre = Some(genre.to_string());
                } else {
                    flac_meta.genre = resolved_genre.clone();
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
                    resolved_media = Some(media_t.to_string());
                }
                // #875: el idioma de la letra manda; sin letra o sin evidencia
                // queda el del enriquecimiento y, si no hay, no se escribe.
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
                    .or(track.bpm)
                {
                    flac_meta.bpm = Some(bpm);
                }
                if let Some(mb_rid) = enriched.musicbrainz_recording_id.value() {
                    flac_meta.musicbrainz_track_id = Some(mb_rid.to_string());
                    has_mb_cached = true;
                    resolved_musicbrainz_id = Some(mb_rid.to_string());
                } else if let Some(ref req_mb_id) = request.musicbrainz_recording_id {
                    flac_meta.musicbrainz_track_id = Some(req_mb_id.clone());
                    has_mb_cached = true;
                    resolved_musicbrainz_id = Some(req_mb_id.clone());
                }
                if let Some(mb_relid) = enriched.musicbrainz_release_id.value() {
                    flac_meta.musicbrainz_album_id = Some(mb_relid.to_string());
                    resolved_musicbrainz_release_id = Some(mb_relid.to_string());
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
                // TASK-75: relational acoustic identifiers. The request carries the stored
                // Chromaprint fingerprint (identity anchor used by the fallback matcher);
                // its stable AcoustID (UUIDv4-shaped MD5 of the fingerprint, same derivation
                // as AudioAnalyzer / fingerprint_bridge.py) travels alongside so Symfonium
                // gets ACOUSTID_ID + ACOUSTID_FINGERPRINT for smart radio.
                if let Some(ref fp) = request.acoustid_fingerprint {
                    let fp_trimmed = fp.trim();
                    if !fp_trimmed.is_empty() {
                        flac_meta.acoustid_fingerprint = Some(fp_trimmed.to_string());
                        flac_meta.acoustid_id = derive_acoustid_id(fp_trimmed);
                    }
                }

                // SB03 (#198): load read-only tag policy outside the per-track lock.
                let tag_prefs = if let Some(db) = db_opt {
                    crate::services::tag_writer::load_tag_policy(db).await
                } else {
                    crate::models::MetadataPreferences::default()
                };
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
                let tag_opts = crate::services::tag_writer::tag_write_options(&tag_prefs);

                // Serialize deletion with tagging and promotion per track/path, not globally.
                let lyrics_track_id = lyrics_identity.track_id();
                let _lyrics_promotion_guard = crate::commands::lyrics::acquire_lyrics_file_guard(
                    lyrics_track_id,
                    Some(staging_path),
                    "qobuz_flac_tag",
                )
                .await
                .map_err(anyhow::Error::msg)?;
                let (lrc_blocked, plain_blocked) = if lyrics_identity.lyrics_fail_closed() {
                    (true, true)
                } else if let (Some(pool), Some(tid)) = (db_opt, lyrics_track_id) {
                    (
                        crate::commands::lyrics::lyrics_auto_blocked(pool, tid, "lrc")
                            .await
                            .map_err(anyhow::Error::msg)?,
                        crate::commands::lyrics::lyrics_auto_blocked(pool, tid, "plain")
                            .await
                            .map_err(anyhow::Error::msg)?,
                    )
                } else {
                    // Direct downloads without a DB identity have no deletion mark
                    // to consult; do not discard freshly resolved lyrics by default.
                    (
                        lyrics_blocked_without_db_identity(),
                        lyrics_blocked_without_db_identity(),
                    )
                };
                // The .lrc sidecar is independent of the resolved tag's format.
                if lrc_blocked {
                    staged_lrc_path = None;
                }
                let resolved_format_blocked =
                    resolved_lyrics_res
                        .as_ref()
                        .is_some_and(|res| match res.sync_type {
                            syncify_lyrics_domain::LyricsSyncType::KaraokeWordSynced
                            | syncify_lyrics_domain::LyricsSyncType::LineSynced => lrc_blocked,
                            syncify_lyrics_domain::LyricsSyncType::Plain => plain_blocked,
                            _ => true,
                        });
                if resolved_format_blocked || (lrc_blocked && plain_blocked) {
                    flac_meta.lyrics_lrc = None;
                    flac_meta.lyrics_source = None;
                    resolved_lyrics_res = None;
                }
                // 7e. Tagging phase
                phase_tracker.start_phase(DownloadPhase::Tagging);
                crate::services::tag_writer::apply_tag_policy(&mut flac_meta, &tag_prefs);
                match tag_flac(staging_path, flac_meta, tag_opts).await {
                    Ok(verified) => {
                        info!(
                        "[Qobuz] Tagged and verified FLAC (flac_valid: {}, tags_match: {}, cover: {}, lyrics: {})",
                        verified.flac_valid, verified.tags_match, verified.cover_present, verified.lyrics_present
                    );
                        lyrics_embedded_in_tags = verified.synced_lyrics_present;
                        cover_embedded_in_tags = verified.cover_present;
                        animated_cover_embedded_in_tags = verified
                            .cover_mime
                            .as_deref()
                            .is_some_and(|m| m.eq_ignore_ascii_case("image/webp"));

                        if let Some(ref res) = resolved_lyrics_res {
                            if lyrics_embed_allowed && res.sync_type == LyricsSyncType::Plain {
                                if let Err(error) = embed_flac_lyrics(staging_path, res).await {
                                    warn!(%error, "[Qobuz] Plain lyrics could not be embedded");
                                    unsaved.record_lyrics(error);
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let _ = tokio::fs::remove_file(&staging_path).await;
                        return Err(anyhow!(
                            "Failed FLAC tagging and verification in staging: {}",
                            e
                        ));
                    }
                }
            }

            // #777: el MP3 lleva género, sello, MBID y créditos como el FLAC. Lo
            // básico (título, artista, portada) lo escribe el orquestador, que
            // conserva estos frames.
            if !is_flac {
                let tag_prefs = if let Some(db) = db_opt {
                    crate::services::tag_writer::load_tag_policy(db).await
                } else {
                    crate::models::MetadataPreferences::default()
                };
                let tags = qobuz_mp3_extra_tags(
                    track,
                    request.musicbrainz_recording_id.as_deref(),
                    resolved_genre.as_deref(),
                    resolved_label.as_deref(),
                    composer.as_deref(),
                    &tag_prefs,
                );
                // Sin nada que añadir no se toca el fichero (no se crea un ID3 vacío).
                if tags != Default::default() {
                    let target = staging_path.to_path_buf();
                    let written = tokio::task::spawn_blocking(move || {
                        crate::download::id3_writer::patch_and_verify_mp3_tags(&target, &tags)
                    })
                    .await;
                    match written {
                        Ok(Ok(_)) => {}
                        Ok(Err(error)) => warn!(%error, "[Qobuz] MP3 extended tags not written"),
                        Err(error) => warn!(%error, "[Qobuz] MP3 tagging task failed"),
                    }
                }
            }

            // 8. Promotion phase
            phase_tracker.start_phase(DownloadPhase::Promotion);
            let ext = if is_flac { "flac" } else { "mp3" };

            // #676: la misma lectura de ajustes que Tidal; la fila literal
            // mandaba el default heredado `{AlbumArtist}/{Album}` a otra
            // carpeta que la de Tidal y partía los álbumes.
            let template_config = if let Some(pool) = db_opt {
                crate::services::tidal_pipeline::resolve_folder_template_config(pool).await
            } else {
                FolderFileTemplateConfig::default()
            };

            let layout = LibraryLayout::with_config(&out_dir, template_config);

            let (artist_name, album_title) = Self::catalog_names(request, track);
            let album_artist = track
                .album
                .as_ref()
                .and_then(|a| a.artist.as_ref())
                .and_then(|ar| ar.name.clone())
                .or_else(|| request.album_artist.clone())
                .or_else(|| Some(artist_name.clone()));
            let track_num = track.track_number.unwrap_or(request.track_number) as u32;
            let track_tot = track
                .album
                .as_ref()
                .and_then(|a| a.tracks_count)
                .unwrap_or(request.total_tracks) as u32;
            let disc_num = track.media_number.unwrap_or(request.disc_number) as u32;
            let disc_tot = track
                .album
                .as_ref()
                .and_then(|a| a.media_count)
                .unwrap_or(1) as u32;
            let rel_date = track
                .album
                .as_ref()
                .and_then(|a| a.release_date_original.clone())
                .or_else(|| request.release_date.clone());
            let rel_year_i32 = rel_date
                .as_ref()
                .and_then(|d| d.split('-').next().and_then(|y| y.parse::<i32>().ok()));

            let layout_ctx = TrackLayoutContext {
                artist: &artist_name,
                album_artist: album_artist.as_deref(),
                album: &album_title,
                title: track.title.as_deref().unwrap_or_default(),
                year: rel_year_i32,
                original_date: rel_date.as_deref(),
                track_number: track_num,
                track_total: Some(track_tot),
                disc_number: disc_num,
                total_discs: disc_tot,
                format: ext,
                bit_depth: Some(real_bit_depth),
                sample_rate: Some(real_sample_rate),
                source: Some("Qobuz"),
                isrc: isrc_val.as_deref(),
                mb_track_id: resolved_musicbrainz_id
                    .as_deref()
                    .or(request.musicbrainz_recording_id.as_deref()),
                mb_release_id: resolved_musicbrainz_release_id.as_deref(),
                barcode: resolved_barcode.as_deref(),
                catalog_number: resolved_catalog_number.as_deref(),
                label: resolved_label.as_deref(),
                genre: resolved_genre.as_deref(),
                release_type: resolved_release_type.as_deref(),
                media: resolved_media.as_deref(),
                composer: composer.as_deref(),
                work: work_val.as_deref(),
            };

            let resolution = layout.resolve_track_path_report(&layout_ctx);
            if !resolution.unknown_variables.is_empty() {
                tracing::warn!(
                    track = %track.title.as_deref().unwrap_or_default(),
                    variables = ?resolution.unknown_variables,
                    "Variables de plantilla desconocidas retiradas de la ruta de destino"
                );
            }
            let raw_final_path = resolution.path;
            // #459: un fichero por `track_id`. La ruta de la misma pista se
            // sobrescribe; si es de otra, desambigua edición o servicio.
            let service_tag = format!("Qobuz {}", track.id);
            let final_path = crate::download::file_identity::resolve_destination(
                db_opt,
                &layout,
                &raw_final_path,
                lyrics_identity.track_id(),
                Some(&service_tag),
                isrc_val.as_deref(),
            )
            .await;
            let target_dir = final_path.parent().unwrap_or(&out_dir);
            tokio::fs::create_dir_all(target_dir).await?;

            // 8. Atomic promotion from staging to final path
            if let Err(e) = promote_file(staging_path, &final_path).await {
                let _ = tokio::fs::remove_file(&staging_path).await;
                return Err(anyhow!(
                    "Failed to promote staging file to final path: {:#}",
                    e
                ));
            }

            // 9. Promote sidecars (lyrics, cover artwork, booklets)
            // The tagging-phase guard remains held through this promotion.
            // #760 / ADR-0032: con el ajuste activo, el .lrc y cover.jpg aparte no se
            // escriben si lo incrustado ya los cubre (respetando animated_in_static_out).
            let artifact_policy = request
                .artifact_policy
                .without_embedded_duplicates_with_cover(
                    lyrics_embedded_in_tags,
                    cover_embedded_in_tags,
                    animated_cover_embedded_in_tags,
                );
            if request.artifact_policy.lyrics_lrc {
                if let Some(ref lrc_staged) = staged_lrc_path {
                    let final_lrc = layout.lyrics_path_for_track(&final_path);
                    // La letra se persiste en BD aunque el .lrc aparte se omita:
                    // el contenido se lee del sidecar promovido o, si no se
                    // promueve, del staging.
                    let lrc_source: &std::path::Path = if artifact_policy.lyrics_lrc {
                        // La letra de esta entrega manda sobre un .lrc anterior.
                        match promote_file(lrc_staged, &final_lrc).await {
                            Ok(()) => &final_lrc,
                            Err(error) => {
                                warn!(to = %final_lrc.display(), error = %format!("{error:#}"), "[Qobuz] The .lrc could not be saved in the library");
                                unsaved.record(&final_lrc, error.root_cause());
                                lrc_staged
                            }
                        }
                    } else {
                        debug!(
                            "[Qobuz] Synced lyrics already embedded: separate .lrc skipped (#760)"
                        );
                        lrc_staged
                    };

                    // F5.3: Persist synced lyrics (.lrc) in the database upon physical promotion (mitiga A11)
                    if let Some(pool) = db_opt {
                        let track_id_opt = lyrics_identity.track_id();

                        if let Some(tid) = track_id_opt {
                            let content = tokio::fs::read_to_string(lrc_source)
                                .await
                                .unwrap_or_default();
                            if !content.is_empty() {
                                let (sync_level, source) =
                                    if let Some(ref res) = resolved_lyrics_res {
                                        let s_lvl = res.stored_sync_level();
                                        (s_lvl.to_string(), res.provider.clone())
                                    } else {
                                        ("line".to_string(), "qobuz_lyrics".to_string())
                                    };

                                let lyrics_insert = sqlx::query(
                            r#"INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file)
                               VALUES (?, 'lrc', ?, ?, ?, ?, ?)
                               ON CONFLICT(track_id, format) DO UPDATE SET
                                   content = excluded.content,
                                   sync_level = excluded.sync_level,
                                   source = excluded.source,
                                   embedded_in_file = excluded.embedded_in_file"#
                        )
                        .bind(tid)
                        .bind(&sync_level)
                        .bind(&source)
                        .bind(&content)
                        .bind(None::<String>)
                        .bind(if is_flac { 1i64 } else { 0i64 })
                        .execute(pool)
                        .await;

                                if let Err(ref le) = lyrics_insert {
                                    warn!(error = %le, track_id = tid, "[Qobuz] Non-fatal: failed to persist lyrics in DB");
                                } else if let Err(ve) =
                                    crate::services::lyrics_versions::record_legacy_observation_with_vocals(
                                        pool,
                                        tid,
                                        &source,
                                        None,
                                        "lrc",
                                        Some(&sync_level),
                                        &content,
                                        is_flac,
                                        resolved_lyrics_res
                                            .as_ref()
                                            .and_then(|res| res.vocal_ttml.as_deref()),
                                    )
                                    .await
                                {
                                    warn!(error = %ve, track_id = tid, "[Qobuz] Non-fatal: failed to record lyrics version");
                                }
                            }
                        }
                    }
                }
            }

            // #761: with no `.lrc` to promote, the database row comes from here.
            if let Some(embedded) = lyrics_db_only {
                if let (Some(pool), Some(tid), Some(res)) = (
                    db_opt,
                    lyrics_identity.track_id(),
                    resolved_lyrics_res.as_ref(),
                ) {
                    if let Err(e) =
                        crate::commands::lyrics::persist_pipeline_lyrics(pool, tid, res, embedded)
                            .await
                    {
                        warn!(error = %e, track_id = tid, "[Qobuz] Non-fatal: failed to persist lyrics in DB");
                    }
                }
            }

            if artifact_policy.cover_art {
                if let Some(ref cov_staged) = staged_cover_jpg_path {
                    for folder in std::iter::once(target_dir).chain(album_root_of_disc(target_dir))
                    {
                        unsaved
                            .copy(cov_staged, &folder.join("cover.jpg"), is_non_empty_file)
                            .await;
                    }
                }
            }

            if request.artifact_policy.animated_cover {
                if let Some(ref webp_staged) = staged_cover_webp_path {
                    promote_webp_sidecars(webp_staged, target_dir, &mut unsaved).await;
                }
            }

            if request.artifact_policy.booklet {
                if let Some(ref booklet_staged) = staged_booklet_path {
                    unsaved
                        .copy(
                            booklet_staged,
                            &target_dir.join("booklet.pdf"),
                            is_non_empty_file,
                        )
                        .await;
                }
            }
            sidecar_staging.close().await;

            // Guard against 0-byte truncated sidecars: regenerate from FLAC PICTURE block if missing or empty
            if is_flac {
                // D-03: sanitize the embedded cover art of the promoted file before the
                // sidecar guard reads its PICTURE blocks, so a cover that had to be
                // re-encoded is the one the sidecars are rebuilt from. Non-fatal.
                let mut cover_ctx =
                    crate::services::flac_cover_sanitizer::FlacCoverSanitizeContext::new(
                        "qobuz.download",
                    );
                cover_ctx.track_id = request.canonical_track_id;
                match crate::services::flac_cover_sanitizer::sanitize_and_audit_flac_cover_art(
                    db_opt,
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
                            "[Qobuz] Embedded cover art could not be recovered (D-03); loss recorded in repair history"
                        );
                    }
                    Ok(outcome) if outcome.cover_art_recovered() => {
                        info!(
                            path = %final_path.display(),
                            recovered = outcome.report.recovered_blocks,
                            "[Qobuz] Damaged embedded cover art recovered by re-encoding it on the host"
                        );
                    }
                    Ok(_) => {}
                    Err(sanitize_err) => {
                        warn!(error = %sanitize_err, path = %final_path.display(), "[Qobuz] FLAC cover sanitization failed (non-fatal)");
                    }
                }
                if artifact_policy.cover_art {
                    match restore_flac_sidecars(&final_path, target_dir).await {
                        Ok(repaired) if repaired.is_empty() => {}
                        Ok(repaired) => {
                            info!(count = repaired.len(), "[Qobuz] ✓ Regenerated {} truncated/missing sidecar(s) from FLAC PICTURE block", repaired.len());
                        }
                        Err(error) => {
                            warn!(dir = %target_dir.display(), %error, "[Qobuz] Cover files could not be checked against the embedded cover");
                        }
                    }
                }
            }

            info!("[Qobuz] Successfully finalized track: {:?}", final_path);

            // DLX-01: separate the post-promotion SQLite work from filesystem promotion.
            // This phase includes pool acquisition and query time; it is not a pure SQL duration.
            phase_tracker.start_phase(DownloadPhase::Persisting);
            // TASK-84: Retro-propagate MusicBrainz ID to SQLite database if known or present in physical FLAC Vorbis comments
            if let Some(pool) = db_opt {
                let track_id_opt = if let Some(tid) = request.canonical_track_id {
                    Some(tid)
                } else if let Some(qid) = request.queue_id {
                    sqlx::query_scalar("SELECT track_id FROM download_queue WHERE id = ?")
                        .bind(qid)
                        .fetch_optional(pool)
                        .await
                        .ok()
                        .flatten()
                } else {
                    // ED-02: no retroactive metadata write by ISRC alone.
                    None
                };

                if let Some(tid) = track_id_opt {
                    let mbid_opt = resolved_musicbrainz_id
                        .as_deref()
                        .or(request.musicbrainz_recording_id.as_deref());

                    if let Some(mbid) = mbid_opt {
                        let clean_mbid = mbid.trim();
                        if !clean_mbid.is_empty() {
                            let update_res =
                                sqlx::query("UPDATE tracks SET musicbrainz_id = ? WHERE id = ?")
                                    .bind(clean_mbid)
                                    .bind(tid)
                                    .execute(pool)
                                    .await;
                            if let Err(ref e) = update_res {
                                warn!(error = %e, track_id = tid, "[Qobuz] Non-fatal: failed to retro-propagate musicbrainz_id to DB");
                            } else {
                                info!(
                                    track_id = tid,
                                    mbid = clean_mbid,
                                    "[Qobuz] ✓ Retro-propagated musicbrainz_id to tracks DB"
                                );
                            }
                        }
                    } else if is_flac && final_path.exists() {
                        let _ = crate::services::musicbrainz::sync_flac_musicbrainz_id_to_track(
                            pool,
                            tid,
                            &final_path,
                        )
                        .await;
                    }
                }
            }

            // DLX-03: las métricas ya salen del STREAMINFO validado antes del
            // etiquetado. Rename/copy comprueba identidad byte a byte, así que
            // no hace falta releer el FLAC promovido para recuperarlas.

            phase_tracker.set_cache_hits(has_lyrics_cached, has_cover_cached, has_mb_cached);
            let phase_timings = phase_tracker.finish_completed();

            Ok(DownloadResult {
                file_path: final_path.to_string_lossy().to_string(),
                bit_depth: real_bit_depth,
                sample_rate: real_sample_rate as i32,
                title: track.title.clone().unwrap_or_default(),
                artist: artist_name,
                album: album_title,
                release_date: rel_date,
                track_number: track_num as i32,
                disc_number: disc_num as i32,
                isrc: isrc_val,
                item_isrc,
                item_duration_secs,
                item_release_id,
                item_release_kind,
                // #939: el ítem bajado, que puede ser un reemplazo verificado
                // del fijado; el enrutado sigue nombrando el pedido.
                item_service_track_id: Some(track.id.to_string()),
                service: "qobuz".to_string(),
                phase_timings: Some(phase_timings),
                unsaved_files: unsaved.into_messages(),
                ..Default::default()
            })
        })
    }
}

impl Default for QobuzDownloader {
    fn default() -> Self {
        Self::new()
    }
}

/// Validate if WebP sidecar file is valid and meets the minimum size requirement (len >= 30) (TASK-84).
pub fn is_valid_webp_sidecar(p: &std::path::Path) -> bool {
    p.exists() && p.metadata().map(|m| m.len() >= 30).unwrap_or(false)
}

/// Safely promote WebP animated cover sidecars only if valid and >= 30 bytes,
/// preventing 0-byte or corrupted sidecar generation (TASK-84).
pub async fn promote_webp_sidecars(
    staging_webp_path: &std::path::Path,
    target_dir: &std::path::Path,
    unsaved: &mut UnsavedSidecars,
) -> bool {
    if !is_valid_webp_sidecar(staging_webp_path) {
        warn!("[Qobuz] Staged WebP cover is smaller than 30 bytes or corrupt, skipping sidecar promotion: {:?}", staging_webp_path);
        let _ = tokio::fs::remove_file(staging_webp_path).await;
        return false;
    }

    for folder in std::iter::once(target_dir).chain(album_root_of_disc(target_dir)) {
        for name in ["cover.webp", "folder.webp", "animated.webp"] {
            unsaved
                .copy(staging_webp_path, &folder.join(name), is_valid_webp_sidecar)
                .await;
        }
    }

    let _ = tokio::fs::remove_file(staging_webp_path).await;
    true
}

/// Check if two titles match (fuzzy)
pub fn title_matches(expected: &str, found: &str) -> bool {
    let expected_clean = clean_title(expected).replace(" & ", " and ");
    let found_clean = clean_title(found).replace(" & ", " and ");

    if expected_clean == found_clean {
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

    contains_at_word_boundary(&found_clean, &expected_clean)
        || contains_at_word_boundary(&expected_clean, &found_clean)
}

/// Check if two artist names match (fuzzy)
///
/// La comparación se hace sobre el crédito sin anotaciones de rol: Qobuz
/// publica `田中 望` donde Spotify guardó `田中 望(CV:赤﨑千夏)`, y sin
/// normalizar ese paréntesis la etapa de metadatos no podía acertar nunca. Los
/// separadores cubren también `、`, `，`, `／` y `＆` de los catálogos JP.
///
/// A diferencia de `syncify_core_domain::metadata::artist_matches`, aquí no se
/// admite contención de subtítulos: esta variante decide una descarga, así que
/// sólo acepta igualdad de crédito o de una de sus partes.
pub fn artist_matches(expected: &str, found: &str) -> bool {
    let expected_lower =
        syncify_core_domain::metadata::strip_artist_role_annotations(expected).to_lowercase();
    let found_lower =
        syncify_core_domain::metadata::strip_artist_role_annotations(found).to_lowercase();

    if expected_lower.is_empty() || found_lower.is_empty() {
        return false;
    }

    if expected_lower == found_lower {
        return true;
    }

    let separators = syncify_core_domain::metadata::ARTIST_CREDIT_SEPARATORS;

    for ep in expected_lower.split(separators) {
        for fp in found_lower.split(separators) {
            if ep.trim() == fp.trim() && !ep.trim().is_empty() {
                return true;
            }
        }
    }

    false
}

/// Clean title for comparison
pub fn clean_title(title: &str) -> String {
    let unescaped = syncify_core_domain::metadata::decode_html_entities(title);
    let unmojibake = syncify_core_domain::metadata::clean_mojibake(&unescaped);
    let mut clean = unmojibake.to_lowercase();
    let suffixes = [
        "(remaster",
        "(remastered",
        "(deluxe",
        "(expanded",
        "(live",
        "(acoustic",
        "(remix",
        "(radio edit",
        "- remaster",
        "- remastered",
        "- deluxe",
    ];

    for suffix in suffixes {
        if let Some(pos) = clean.find(suffix) {
            clean = clean[..pos].to_string();
        }
    }

    clean.trim().to_string()
}

/// TASK-75: derive the stable AcoustID identifier for a Chromaprint fingerprint.
///
/// Without an AcoustID web-service lookup the canonical identity is the UUIDv4-shaped
/// MD5 of the fingerprint string — the exact derivation used by
/// `services::enrichment::AudioAnalyzer::run_fpcalc_binary` and
/// `scripts/fingerprint_bridge.py`, keeping the identifier consistent across every
/// producer of `acoustid_id`.
pub fn derive_acoustid_id(fingerprint: &str) -> Option<String> {
    let fp = fingerprint.trim();
    if fp.is_empty() {
        return None;
    }
    let hash = md5::compute(fp.as_bytes());
    let hex = format!("{:x}", hash);
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    ))
}

/// Immutable identity for lyrics across resolution, tagging and promotion.
/// A direct request with no persisted identity remains distinct from a queued
/// request whose identity could not be established.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LyricsTrackIdentity {
    Direct,
    Persisted(i64),
    UnattributedQueue,
}

impl LyricsTrackIdentity {
    async fn capture(
        db: Option<&sqlx::SqlitePool>,
        queue_id: Option<i64>,
        canonical_track_id: Option<i64>,
    ) -> Self {
        let queue_track_id = if let (Some(pool), Some(qid)) = (db, queue_id) {
            match sqlx::query_scalar::<_, i64>("SELECT track_id FROM download_queue WHERE id = ?")
                .bind(qid)
                .fetch_optional(pool)
                .await
            {
                Ok(id) => id,
                Err(err) => {
                    warn!(error = %err, "Qobuz queue identity unavailable for lyrics");
                    return Self::UnattributedQueue;
                }
            }
        } else {
            None
        };
        if queue_id.is_some() && db.is_some() {
            match (queue_track_id, canonical_track_id) {
                (Some(id), Some(canonical)) if id != canonical => Self::UnattributedQueue,
                (Some(id), _) => Self::Persisted(id),
                (None, _) => Self::UnattributedQueue,
            }
        } else if let Some(id) = canonical_track_id {
            Self::Persisted(id)
        } else if queue_id.is_some() {
            Self::UnattributedQueue
        } else {
            Self::Direct
        }
    }

    fn track_id(self) -> Option<i64> {
        match self {
            Self::Persisted(id) => Some(id),
            Self::Direct | Self::UnattributedQueue => None,
        }
    }

    fn lyrics_fail_closed(self) -> bool {
        matches!(self, Self::UnattributedQueue)
    }
}

// Without a database track identity there is no deletion intent to attribute.
// Keep this decision shared by resolution and the promotion-time recheck.
fn lyrics_blocked_without_db_identity() -> bool {
    false
}

/// #777: etiquetas del MP3 que la petición de descarga no lleva. Los mismos
/// ajustes `write_*` que filtran el FLAC.
fn qobuz_mp3_extra_tags(
    track: &QobuzTrack,
    musicbrainz_recording_id: Option<&str>,
    genre: Option<&str>,
    label: Option<&str>,
    composer: Option<&str>,
    prefs: &crate::models::MetadataPreferences,
) -> crate::download::id3_writer::Mp3Tags {
    let owned = |value: Option<&str>| value.filter(|v| !v.trim().is_empty()).map(str::to_string);
    let mut tags = crate::download::id3_writer::Mp3Tags {
        genre: owned(genre).map(|g| {
            crate::services::tag_writer::join_multi_value_genre(&g, &prefs.multi_value_separator)
        }),
        label: owned(label).filter(|_| prefs.write_label).map(|l| {
            crate::services::tag_writer::join_multi_value_label(&l, &prefs.multi_value_separator)
        }),
        composer: owned(composer),
        musicbrainz_recording_id: owned(musicbrainz_recording_id)
            .filter(|_| prefs.write_musicbrainz_ids),
        ..Default::default()
    };
    if let Some(performers) = track.performers.as_deref() {
        tags = tags.with_credits_separated(performers, Some(&prefs.multi_value_separator));
    }
    // Como en FLAC, `write_work_composer` gobierna el compositor venga de donde venga.
    if !prefs.write_work_composer {
        tags.composer = None;
    }
    tags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_id_with_those_digits_is_not_a_session_rejection() {
        assert!(rejects_the_session("getFileUrl failed: HTTP 401"));
        assert!(rejects_the_session("RequiresAuth: token expired"));
        assert!(!rejects_the_session(
            "getFileUrl failed for track 142401376: HTTP 500"
        ));
    }

    /// The models are shared with the sync, which tolerates gaps; a download does not.
    #[test]
    fn a_download_rejects_an_answer_that_does_not_identify_the_recording() {
        let complete = serde_json::json!({
            "id": 1, "title": "Song", "duration": 200,
            "performer": { "name": "Artist" },
            "album": { "title": "Album", "genre": { "name": "Rock" } }
        });
        let track = decode_track(complete.clone()).expect("complete, without an album id");
        assert_eq!(track.album.expect("album").id, "");

        for path in ["/title", "/duration", "/performer/name", "/album/title"] {
            let mut incomplete = complete.clone();
            *incomplete.pointer_mut(path).expect("path") = serde_json::Value::Null;
            assert!(decode_track(incomplete.clone()).is_err(), "{path}");
            let page = serde_json::json!({ "tracks": { "items": [complete, incomplete] } });
            assert!(decode_search(page).is_err(), "{path}");
        }
        assert!(decode_search(serde_json::json!({ "tracks": {} })).is_err());
        assert!(decode_search(serde_json::json!({}))
            .expect("no tracks key")
            .tracks
            .is_none());
        assert!(decode_album(serde_json::json!({ "id": "a" })).is_err());
    }

    /// #777: un MP3 de Qobuz lleva género, sello, MBID y créditos, sujetos a los
    /// mismos ajustes que el FLAC.
    #[test]
    fn mp3_extra_tags_follow_the_write_preferences() {
        let track: QobuzTrack = serde_json::from_value(serde_json::json!({
            "id": 1,
            "title": "Tema",
            "duration": 100,
            "track_number": 1,
            "performers": "Ana Prueba, Composer - Beto Ejemplo, Producer"
        }))
        .expect("fixture");
        let on = crate::models::MetadataPreferences::default();
        let tags = qobuz_mp3_extra_tags(&track, Some("mbid"), Some("Rock"), Some("RCA"), None, &on);
        assert_eq!(tags.genre.as_deref(), Some("Rock"));
        assert_eq!(tags.label.as_deref(), Some("RCA"));
        assert_eq!(tags.musicbrainz_recording_id.as_deref(), Some("mbid"));
        assert_eq!(tags.composer.as_deref(), Some("Ana Prueba"));
        assert_eq!(
            tags.involved_people,
            vec![("producer".to_string(), "Beto Ejemplo".to_string())]
        );

        let off = crate::models::MetadataPreferences {
            write_label: false,
            write_musicbrainz_ids: false,
            write_work_composer: false,
            ..Default::default()
        };
        let tags =
            qobuz_mp3_extra_tags(&track, Some("mbid"), Some("Rock"), Some("RCA"), None, &off);
        assert_eq!(tags.label, None);
        assert_eq!(tags.musicbrainz_recording_id, None);
        assert_eq!(tags.composer, None);

        let piped = crate::models::MetadataPreferences {
            multi_value_separator: "|".to_string(),
            ..Default::default()
        };
        let label = Some("Label A; Label B");
        let tags = qobuz_mp3_extra_tags(&track, None, None, label, None, &piped);
        assert_eq!(tags.label.as_deref(), Some("Label A|Label B"));
    }
    use crate::download::promotion::promote_by_verified_copy;

    /// RSQ-01: synthetic catalogue entries shaped like `track/search` returns.
    fn rsq_qobuz_track(id: i64, isrc: &str, duration: i32) -> QobuzTrack {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "title": "RSQ synthetic",
            "duration": duration,
            "isrc": isrc,
        }))
        .expect("synthetic QobuzTrack must deserialize")
    }

    fn text_hit(id: i64, album: &str, track_number: i32, isrc: &str) -> QobuzTrack {
        decode_track(serde_json::json!({
            "id": id,
            "title": "Sexy Drug",
            "duration": 200,
            "isrc": isrc,
            "performer": { "name": "Falling In Reverse" },
            "album": { "title": album },
            "track_number": track_number,
        }))
        .expect("synthetic QobuzTrack must deserialize")
    }

    /// #939 (punto 2): por texto, con el ISRC del catálogo conocido, se prueba
    /// antes la copia con ese ISRC que la que coincide por álbum y posición.
    /// Sin token no hay `track/get`: el orden es el del ranking.
    #[tokio::test]
    async fn text_discovery_prefers_the_catalog_isrc_over_album_and_position() {
        let expected = IdentityCandidate::new("Sexy Drug", "Falling In Reverse", 200_000)
            .with_release(Some("Just Like You (Deluxe)".to_string()), Some(4));
        let hits = || {
            vec![
                text_hit(1, "Just Like You (Deluxe)", 4, "USEP41429017"),
                text_hit(2, "Just Like You", 4, "USEP41429003"),
            ]
        };
        let downloader = QobuzDownloader::new();
        let by_album = downloader
            .pick_edition(
                &expected,
                CatalogProof::Text,
                hits(),
                DiscoveryCoverage::Complete,
                None,
                None,
            )
            .await
            .expect("a copy without the isrc hint");
        assert_eq!(by_album.id, 1, "without an ISRC the album decides");

        let by_isrc = downloader
            .pick_edition(
                &expected,
                CatalogProof::Text,
                hits(),
                DiscoveryCoverage::Complete,
                None,
                Some("USEP41429003"),
            )
            .await
            .expect("a copy with the isrc hint");
        assert_eq!(
            by_isrc.id, 2,
            "the catalog ISRC outranks album and position"
        );
    }

    #[test]
    fn rsq01_exact_isrc_match_is_case_insensitive_and_duration_bounded() {
        let tracks = vec![
            rsq_qobuz_track(11, "gbAAA1234567", 210),
            rsq_qobuz_track(12, "GBAAA7654321", 90),
        ];

        // Catalog lowercase vs query uppercase (and vice versa) must match:
        // same identity-proof semantics as the S197 preflight.
        let hit = QobuzDownloader::select_exact_isrc_match(&tracks, "GBAAA1234567", 210)
            .expect("case-insensitive identity match");
        assert_eq!(hit.id, 11);

        // The duration window stays ±10 s when the request knows the duration.
        assert!(QobuzDownloader::select_exact_isrc_match(&tracks, "GBAAA1234567", 224).is_none());
        assert_eq!(
            QobuzDownloader::select_exact_isrc_match(&tracks, "GBAAA1234567", 220)
                .expect("boundary duration match")
                .id,
            11
        );

        // Unknown duration (0) keeps the historical accept-any-duration path.
        assert_eq!(
            QobuzDownloader::select_exact_isrc_match(&tracks, "gbaaa1234567", 0)
                .expect("duration-less match")
                .id,
            11
        );

        // No identity match → None, never "closest".
        assert!(QobuzDownloader::select_exact_isrc_match(&tracks, "USAAA0000000", 210).is_none());

        // Candidates without a usable ISRC are skipped without panicking.
        let untagged = vec![rsq_qobuz_track(13, "", 210)];
        assert!(QobuzDownloader::select_exact_isrc_match(&untagged, "GBAAA1234567", 210).is_none());
    }

    #[tokio::test]
    async fn queued_lyrics_identity_survives_row_deletion_and_reuse() {
        let db = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query(
            "CREATE TABLE download_queue (id INTEGER PRIMARY KEY, track_id INTEGER NOT NULL)",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("CREATE TABLE lyrics_deletion_marks (track_id INTEGER, format TEXT)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE lyrics_restored_formats (track_id INTEGER, format TEXT)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO download_queue VALUES (7, 101)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lyrics_deletion_marks VALUES (101, 'lrc'), (101, 'plain')")
            .execute(&db)
            .await
            .unwrap();
        let captured = LyricsTrackIdentity::capture(Some(&db), Some(7), None).await;
        assert_eq!(captured.track_id(), Some(101));
        for format in ["lrc", "plain"] {
            assert!(crate::commands::lyrics::lyrics_auto_blocked(
                &db,
                captured.track_id().unwrap(),
                format
            )
            .await
            .unwrap());
        }
        sqlx::query("DELETE FROM download_queue WHERE id = 7")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(captured.track_id(), Some(101));
        assert!(LyricsTrackIdentity::capture(Some(&db), Some(7), None)
            .await
            .lyrics_fail_closed());
        sqlx::query("INSERT INTO download_queue VALUES (7, 202)")
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(captured.track_id(), Some(101));
        assert!(LyricsTrackIdentity::capture(Some(&db), Some(7), Some(101))
            .await
            .lyrics_fail_closed());
        assert_eq!(
            LyricsTrackIdentity::capture(Some(&db), None, None).await,
            LyricsTrackIdentity::Direct
        );
        assert!(LyricsTrackIdentity::capture(None, Some(7), None)
            .await
            .lyrics_fail_closed());
        let synthetic_flac = b"fLaC\0\0\0\0";
        assert_eq!(&synthetic_flac[..4], b"fLaC");

        // Separate marks must not be conflated when the queue mutates after capture.
        sqlx::query("DELETE FROM lyrics_deletion_marks")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lyrics_deletion_marks VALUES (101, 'lrc')")
            .execute(&db)
            .await
            .unwrap();
        assert!(
            crate::commands::lyrics::lyrics_auto_blocked(&db, 101, "lrc")
                .await
                .unwrap()
        );
        assert!(
            !crate::commands::lyrics::lyrics_auto_blocked(&db, 101, "plain")
                .await
                .unwrap()
        );
        sqlx::query("DELETE FROM lyrics_deletion_marks")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO lyrics_deletion_marks VALUES (101, 'plain')")
            .execute(&db)
            .await
            .unwrap();
        assert!(
            !crate::commands::lyrics::lyrics_auto_blocked(&db, 101, "lrc")
                .await
                .unwrap()
        );
        assert!(
            crate::commands::lyrics::lyrics_auto_blocked(&db, 101, "plain")
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn qobuz_static_cover_cancellation_aborts_and_cleans_staging() {
        let dir = tempfile::TempDir::new().unwrap();
        let staging = dir.path().join("track.part");
        std::fs::write(&staging, b"fLaC").unwrap();
        let token = CancellationToken::new();
        token.cancel();

        let error = QobuzDownloader::fetch_best_static_cover_for_qobuz(
            &reqwest::Client::new(),
            &["http://127.0.0.1:9/cover.jpg".to_string()],
            None,
            Some(&token),
            &staging,
        )
        .await
        .expect_err("cancellation must abort the download");

        assert!(error.to_string().contains("Download cancelled by user"));
        assert!(!staging.exists());
    }

    #[tokio::test]
    async fn qobuz_static_cover_ordinary_failure_remains_best_effort() {
        let dir = tempfile::TempDir::new().unwrap();
        let staging = dir.path().join("track.part");
        std::fs::write(&staging, b"fLaC").unwrap();

        let cover = QobuzDownloader::fetch_best_static_cover_for_qobuz(
            &reqwest::Client::new(),
            &["not-a-url".to_string()],
            None,
            None,
            &staging,
        )
        .await
        .expect("ordinary cover failure must not abort audio");

        assert!(cover.is_none());
        assert!(staging.exists());
    }

    #[test]
    fn qobuz_preview_is_not_full_flac_or_320() {
        let preview = b"ID3\x04\x00\x00\x00\x00\x00\x00\xff\xfb\x90\x00";
        let flac_err = validate_qobuz_audio_payload("6", preview, 1_200_588, 210_000)
            .expect_err("Qobuz format_id=6 may still return an MP3 preview");
        assert!(flac_err.to_string().contains("QobuzPreviewPayload:"));
        assert!(!flac_err.to_string().contains("RequiresAuth"));
        let mp3_err = validate_qobuz_audio_payload("5", preview, 1_200_588, 210_000)
            .expect_err("short MP3 must not be promoted as a complete 320 kbps track");
        assert!(mp3_err.to_string().contains("QobuzPreviewPayload:"));
        let full_320 = b"\xff\xfb\xe0\x00";
        assert!(validate_qobuz_audio_payload("5", full_320, 11_000_000, 210_000).is_ok());
        assert!(validate_qobuz_audio_payload("5", preview, 11_000_000, 210_000).is_err());
        // A valid MP3 signature is insufficient: 128 kbps remains below the
        // contractual 320 floor even when the file happens to be very large.
        assert!(
            validate_qobuz_audio_payload("5", b"\xff\xfb\x90\x00", 11_000_000, 210_000).is_err()
        );
    }

    /// #862: orden y deduplicación de las candidatas de portada de Qobuz.
    #[test]
    fn cover_candidates_try_large_then_request_then_small_without_repeats() {
        let large = "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_600.jpg";
        let small = "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_230.jpg";
        let foreign = "https://cdn.example.test/cover.jpg";
        let candidates = QobuzDownloader::qobuz_cover_candidates(&[
            Some(large),
            Some(foreign),
            Some(small),
            Some("  "),
            None,
            Some(large),
        ]);
        assert_eq!(
            candidates,
            vec![
                "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_max.jpg".to_string(),
                "https://static.qobuz.com/images/covers/ab/cd/0123456789abc_org.jpg".to_string(),
                large.to_string(),
                foreign.to_string(),
                small.to_string(),
            ]
        );
    }

    #[test]
    fn genuine_flac_magic_is_not_a_false_positive() {
        let flac = b"fLaC\x80\x00\x00\x22";
        assert!(validate_qobuz_audio_payload("6", flac, 1_200_588, 210_000).is_ok());
        assert!(validate_qobuz_audio_payload("7", flac, 1_200_588, 210_000).is_ok());
        assert!(validate_qobuz_audio_payload("27", flac, 1_200_588, 210_000).is_ok());
        let invalid = validate_qobuz_audio_payload("6", b"<html>error", 1_200_588, 210_000)
            .expect_err("non-audio is invalid, not preview or auth");
        assert!(invalid.to_string().contains("InvalidAudioPayload"));
    }

    /// Punto 2: un sample/preview servido por UNA cuenta es evidencia sobre esa
    /// cuenta, no sobre la pista; el bucle de cuentas candidatas debe seguir con
    /// la siguiente. La detección reutiliza el marcador del clasificador global
    /// (`ReResolutionTrigger::QobuzPreview`); los fallos que no acreditan nada
    /// contra la cuenta no deben disparar el barrido de hermanas.
    #[test]
    fn account_scoped_payload_failure_only_matches_preview_evidence() {
        let preview = anyhow!(ErrorTaxonomy::QobuzPreviewPayload {
            requested_format: "MP3 320 format_id=5".to_string(),
            obtained_format: "MP3 short/under 320 kbps".to_string(),
            reason: "payload cannot cover the full track duration at the 320 kbps floor"
                .to_string(),
        }
        .ui_message());
        assert!(is_account_scoped_payload_failure(&preview));

        let lossy_for_flac = anyhow!(ErrorTaxonomy::QobuzPreviewPayload {
            requested_format: "FLAC format_id=6".to_string(),
            obtained_format: "MP3".to_string(),
            reason: "stream URL returned lossy audio, not a full lossless track".to_string(),
        }
        .ui_message());
        assert!(is_account_scoped_payload_failure(&lossy_for_flac));

        // Payload sin magic reconocible: puede ser un corte de red; probar otra
        // cuenta no está justificado con esta evidencia.
        let invalid = anyhow!("InvalidAudioPayload: Qobuz format_id=5 stream has no MP3 magic");
        assert!(!is_account_scoped_payload_failure(&invalid));

        let transport = anyhow!("NetworkExhausted: connection reset after 3 attempts");
        assert!(!is_account_scoped_payload_failure(&transport));
    }

    #[test]
    fn short_flac_streaminfo_is_preview_but_full_flac_is_accepted() {
        fn flac_header(total_samples: u32) -> [u8; 42] {
            let mut header = [0u8; 42];
            header[..8].copy_from_slice(b"fLaC\x80\x00\x00\x22");
            let sample_rate: u32 = 44_100;
            header[18..20].copy_from_slice(&((sample_rate >> 4) as u16).to_be_bytes());
            header[20] = ((sample_rate & 15) as u8) << 4;
            header[21] = 0xf0; // 16-bit PCM, high total-sample bits = 0
            header[22..26].copy_from_slice(&total_samples.to_be_bytes());
            header
        }
        let preview = flac_header(30 * 44_100);
        assert!(
            validate_qobuz_audio_payload("6", &preview, 1_200_588, 210_000)
                .unwrap_err()
                .to_string()
                .contains("QobuzPreviewPayload:")
        );
        let full = flac_header(210 * 44_100);
        assert!(validate_qobuz_audio_payload("6", &full, 1_200_588, 210_000).is_ok());
    }

    #[tokio::test]
    async fn mock_preview_staging_is_rejected_and_cleaned() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("preview.part");
        let preview = [
            b"ID3\x04\x00\x00\x00\x00\x00\x00".as_slice(),
            &vec![0u8; 1_200_578],
        ]
        .concat();
        tokio::fs::write(&staged, preview).await.unwrap();
        let req = DownloadRequest {
            item_id: "mock-preview".to_string(),
            output_dir: dir.path().to_string_lossy().to_string(),
            duration_ms: 210_000,
            quality: "LOSSLESS".to_string(),
            ..Default::default()
        };
        let track = QobuzTrack {
            version: None,
            id: 1,
            title: Some("Mock".to_string()),
            isrc: None,
            duration: 210,
            maximum_bit_depth: None,
            maximum_sampling_rate: None,
            track_number: None,
            media_number: None,
            copyright: None,
            performers: None,
            composer: None,
            work: None,
            parental_warning: None,
            performer: None,
            bpm: None,
            album: None,
        };
        let stream = StreamResolution {
            url: "mock://unused".to_string(),
            source: StreamUrlSource::QobuzOfficial,
            format_id: "6".to_string(),
        };
        let err = QobuzDownloader::new()
            .process_downloaded_staging(
                &req,
                &track,
                &stream,
                &staged,
                1_200_588,
                DownloadPhaseTracker::new(),
                None,
                None,
                None,
                None,
                LyricsTrackIdentity::Direct,
            )
            .await
            .expect_err("preview must fail before tagging or promotion");
        assert!(err.to_string().contains("QobuzPreviewPayload:"));
        assert!(
            !staged.exists(),
            "the actual download flow must clean staging"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// Tabla de `title_matches`: aceptación caracterizada antes de #515,
    /// aparición solapada con límites válidos (#594) y contención CJK (#515).
    #[test]
    fn title_matches_boundary_cases() {
        let cases = [
            // Igualdad tras normalizar mayúsculas.
            ("Heroes", "heroes", true),
            // Contención en ambos sentidos.
            ("Heroes", "Heroes (2017 Remaster)", true),
            ("Heroes (2017 Remaster)", "Heroes", true),
            // Un calificador que clean_title ya quitaba.
            ("Heroes (Remastered 2017)", "Heroes", true),
            // Prefijo y sufijo separados por un límite de palabra.
            ("One", "One More Time", true),
            ("Love", "My Love", true),
            ("Love", "Love!", true),
            // El `&` se compara como `and` en ambos sentidos.
            ("Tom & Jerry", "Tom and Jerry", true),
            ("Tom and Jerry", "Tom & Jerry", true),
            // #594: una aparición solapada con límites válidos cuenta.
            ("La La", "ShaLa La La", true),
            // #515: en CJK no hay espacios que separen palabras; un ideograma
            // suelto dentro de uno más largo tampoco casa porque el carácter
            // vecino es alfanumérico.
            ("愛", "愛情", false),
            ("愛情", "愛", false),
        ];

        for (title, found, expected) in cases {
            assert_eq!(
                title_matches(title, found),
                expected,
                "title_matches({title:?}, {found:?})"
            );
        }
    }

    /// #515: un título contenido dentro de otra palabra no confirma identidad.
    #[test]
    fn title_matches_rejects_containment_inside_a_word() {
        assert!(!title_matches("Love", "Lovely"));
        assert!(!title_matches("Lovely", "Love"));
        assert!(!title_matches("One", "Someone"));
        assert!(!title_matches("Someone", "One"));
    }

    /// Revisión de #594: la promoción por copia reemplaza el fichero de la
    /// biblioteca solo con una copia verificada y no deja temporales.
    #[tokio::test]
    async fn verified_copy_replaces_the_library_file_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join("staged.flac");
        let library = dir.path().join("01 - Song.flac");
        std::fs::write(&staging, b"fLaC new").unwrap();
        std::fs::write(&library, b"fLaC old").unwrap();
        promote_by_verified_copy(&staging, &library).await.unwrap();
        assert_eq!(std::fs::read(&library).unwrap(), b"fLaC new");
        assert!(!dir.path().join("01 - Song.flac.promote.tmp").exists());
    }

    /// Si la copia no se puede escribir, el fichero de la biblioteca queda
    /// intacto: antes se escribía directamente encima (#563 lo conserva). El
    /// fallo se provoca pasando un directorio como origen de staging, que falla
    /// al leer también como root (el CI corre en un namespace como root) y sin
    /// depender de un nombre fijo para el temporal.
    #[tokio::test]
    async fn failed_verified_copy_keeps_the_library_file_intact() {
        let dir = tempfile::tempdir().unwrap();
        let staging = dir.path().join("staged_as_dir.flac");
        let library = dir.path().join("01 - Song.flac");
        std::fs::create_dir(&staging).unwrap();
        std::fs::write(&library, b"fLaC old").unwrap();
        let result = promote_by_verified_copy(&staging, &library).await;
        assert!(result.is_err());
        assert_eq!(
            std::fs::read(&library).unwrap(),
            b"fLaC old",
            "la copia local sigue igual"
        );
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".promote."))
            .collect();
        assert!(leftovers.is_empty(), "no temp leftovers after failed copy");
    }

    /// El catálogo publica `田中 望` donde Spotify guardó la anotación de
    /// seiyuu: sin normalizarla, la etapa de metadatos rechazaba la única
    /// edición que existe.
    #[test]
    fn test_artist_matches_ignores_cv_annotation() {
        assert!(artist_matches("田中 望(CV:赤﨑千夏)", "田中 望"));
        assert!(artist_matches("田中 望", "田中 望(CV:赤﨑千夏)"));
        assert!(artist_matches(
            "NOZOMU TANAKA(CV:CHINATSU AKASAKI)、AKANE KIKUCHI(CV:HARUKA TOMATSU)",
            "Nozomu Tanaka"
        ));
        // Separadores de ancho completo en el crédito del proveedor.
        assert!(artist_matches("A、B", "A／B"));
        // Sigue sin aceptar créditos vacíos ni artistas distintos.
        assert!(!artist_matches("(CV: X)", "Cualquiera"));
        assert!(!artist_matches("田中 望", "赤﨑千夏"));
    }

    #[tokio::test]
    async fn test_qobuz_multi_account_token_resolution_and_fallback_order() {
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

        sqlx::query("INSERT INTO services (id, name) VALUES (1, 'qobuz');")
            .execute(&pool)
            .await
            .unwrap();

        let _ = crate::crypto::init_crypto([42u8; 32]);
        let creds_active =
            crate::crypto::encrypt(r#"{"user_auth_token":"invalid_short"}"#).unwrap();
        let creds_sibling =
            crate::crypto::encrypt(r#"{"user_auth_token":"qobuz_valid_token_12345678"}"#).unwrap();

        // Account 1: Active, but invalid token
        sqlx::query(
            "INSERT INTO accounts (id, service_id, email, is_active, credentials_json) VALUES (1, 1, 'acc1@test.com', 1, ?);"
        )
        .bind(creds_active)
        .execute(&pool)
        .await
        .unwrap();

        // Account 2: Inactive sibling, but valid token
        sqlx::query(
            "INSERT INTO accounts (id, service_id, email, is_active, credentials_json) VALUES (2, 1, 'acc2@test.com', 0, ?);"
        )
        .bind(creds_sibling)
        .execute(&pool)
        .await
        .unwrap();

        let downloader = QobuzDownloader::new();

        // Account 1 should fail because token length < 16
        let res_acc1 = downloader.resolve_token_for_account(&pool, Some(1)).await;
        assert!(matches!(res_acc1, Err(QobuzAuthStatus::RequiresAuth(_))));

        // Account 2 should succeed
        let token_acc2 = downloader
            .resolve_token_for_account(&pool, Some(2))
            .await
            .expect("sibling token");
        assert_eq!(token_acc2, "qobuz_valid_token_12345678");

        // Fallback account IDs should return [1, 2]
        let candidate_ids =
            crate::commands::accounts::get_service_fallback_account_ids(&pool, "qobuz", None)
                .await
                .expect("candidate ids");
        assert_eq!(candidate_ids, vec![1, 2]);

        // is_active in SQLite must remain unchanged (1 is active, 2 is inactive)
        let active_id: (i64,) =
            sqlx::query_as("SELECT id FROM accounts WHERE service_id = 1 AND is_active = 1")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            active_id.0, 1,
            "is_active exclusivity in SQLite must not be modified"
        );
    }

    #[test]
    fn test_crash_stack_qobuz_staging_download_on_constrained_stack() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let child = std::thread::Builder::new()
            .name("test-qobuz-staging-stack".to_string())
            .stack_size(256 * 1024)
            .spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("Failed to build tokio runtime");

                rt.block_on(async {
                    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                    let port = listener.local_addr().unwrap().port();

                    tokio::spawn(async move {
                        if let Ok((mut socket, _)) = listener.accept().await {
                            let mut buf = [0u8; 1024];
                            let _ = socket.read(&mut buf).await;
                            let response = "HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\nfLaC_payload";
                            let _ = socket.write_all(response.as_bytes()).await;
                            let _ = socket.flush().await;
                        }
                    });

                    let temp_dir = tempfile::tempdir().unwrap();
                    let staging_path = temp_dir.path().join("constrained_staging.part");
                    let downloader = QobuzDownloader::new();
                    let url = format!("http://127.0.0.1:{}/stream", port);

                    let res = downloader
                        .download_to_staging(&url, &staging_path, "item_constrained_1")
                        .await;

                    assert!(res.is_ok(), "Streaming payload must succeed without stack overflow: {:?}", res.err());
                    assert_eq!(res.unwrap(), 12);
                    assert!(staging_path.exists());
                });
            })
            .expect("spawn thread");

        child
            .join()
            .expect("Constrained stack thread must not abort with stack overflow");
    }

    #[test]
    fn sanitize_filename_preserves_normal_staging_ids_and_replaces_forbidden_chars() {
        assert_eq!(sanitize_filename("item_12345"), "item_12345");
        assert_eq!(
            sanitize_filename("qobuz:track/123*\"<>|?\\"),
            "qobuz_track_123_______"
        );
    }

    #[test]
    fn sanitize_filename_handles_control_chars_and_consecutive_spaces() {
        assert_eq!(sanitize_filename("id\t123\u{0}4\u{1b}5"), "id_123_4_5");
        assert_eq!(sanitize_filename("track    id   42"), "track id 42");
    }

    #[test]
    fn sanitize_filename_trims_dots_spaces_and_handles_empty_fallback() {
        assert_eq!(sanitize_filename("  ...staged...  "), "staged");
        assert_eq!(sanitize_filename(""), "Unknown");
        assert_eq!(sanitize_filename("   "), "Unknown");
        assert_eq!(sanitize_filename("..."), "Unknown");
    }

    #[test]
    fn sanitize_filename_protects_windows_reserved_names() {
        assert_eq!(sanitize_filename("CON"), "CON_");
        assert_eq!(sanitize_filename("aux"), "aux_");
        assert_eq!(sanitize_filename("Nul"), "Nul_");
        assert_eq!(sanitize_filename("COM1"), "COM1_");
        assert_eq!(sanitize_filename("LPT9"), "LPT9_");
    }
}

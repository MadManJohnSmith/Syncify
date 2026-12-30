//! Tidal Downloader — Core resolution, candidate studio scoring, OAuth client credentials,
//! proxy API cascades, and audio payload verification for Syncify.

use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::path::Path;
use std::sync::RwLock;
use std::time::{Duration, Instant};
use syncify_core_domain::library_signals::{impostor_markers, TrackText};
use syncify_core_domain::reqwest_guard::{apply_ssrf_guards, validate_outbound_url};
use syncify_core_domain::url_guard::{redact_url_queries, OutboundUrlPolicy};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::{debug, info, warn};

pub use syncify_core_domain::byte_validators::AudioByteValidator;
pub use syncify_core_domain::errors::{PipelineError, RequiresAuthReason};
pub use syncify_core_domain::events::{PipelineProgressEvent, PipelineStepStatus};
pub use syncify_core_domain::manifest::TrackManifestEntry;
pub use syncify_core_domain::metadata::{
    artist_matches, clean_title, score_tidal_candidate, score_tidal_release,
    strip_artist_role_annotations, title_matches, TidalAlbum, TidalArtist, TidalMediaMetadata,
    TidalSearchResponse, TidalSearchTracks, TidalTrack,
};
pub use syncify_core_domain::quality::{
    classify_audio_tier, normalize_audio_quality, AudioTier, QualityClass, QualityPolicy,
    StreamResolution, StreamSourceType,
};

/// Alias for compatibility
pub type TidalStreamResolution = StreamResolution;

/// Tidal Authentication Status Hierarchy
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TidalAuthStatus {
    /// Valid user token provided or stored for private library access
    UserToken(String),
    /// OAuth Client Credentials token acquired for public catalog access
    ClientCredentials(String),
    /// Authentication required but not available
    RequiresAuth,
    /// Tidal API service unavailable
    SourceUnavailable(String),
    /// General failure state
    Failed(String),
}

/// Decrypted structure stored in `accounts.credentials_json` by Syncify GUI
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TidalGuiCredentials {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub token_expiry: Option<f64>,
    pub expires_at: Option<f64>,
    pub expires_in: Option<f64>,
    pub user_id: Option<serde_json::Value>,
    pub country_code: Option<String>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    /// Real Tidal playback session id obtained from `GET /v1/sessions`.
    ///
    /// The playback endpoints expect this value in `X-Tidal-SessionId`. It is
    /// NOT the access token; sending the token there was the recurring
    /// `401 PlaybackUnauthorized` on `streamUrl`/`url`. Old credential payloads
    /// do not carry it, so it is optional and fetched lazily.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// Credenciales PÚBLICAS del cliente oficial de escritorio de Tidal: son los
/// identificadores que la app de escritorio distribuye y que usan los clientes
/// open-source para el device flow y para PKCE. NO son credenciales personales
/// de nadie y NO deben volver a sustituirse por placeholders creyendo que son
/// secretos privados (ocurrió dos veces con las de Qobuz). Las credenciales
/// PERSONALES del usuario van por keychain, por la configuración de la cuenta o
/// por las variables de entorno, que tienen prioridad sobre estas constantes.
pub const DEFAULT_TIDAL_CLIENT_ID_FALLBACK: &str = "fX2JxdmntZWK0ixT";
pub const DEFAULT_TIDAL_CLIENT_SECRET_FALLBACK: &str =
    "xeuPmY7nbpZ9IIbLAcQ93shka1VNheUAqN6IcszjTG8=";
/// Client id público del cliente PKCE (Hi-Res / HiFi+).
pub const DEFAULT_TIDAL_CLIENT_ID_PKCE: &str = "6BDSRdpK9hqEBTgU";

/// Mercado usado cuando la cuenta no declara país.
pub const DEFAULT_TIDAL_SEARCH_COUNTRY: &str = "US";

/// Acepta un país ISO-3166 alfa-2 y lo devuelve en mayúsculas; cualquier otra
/// cosa se descarta para no construir una URL con un mercado inválido.
fn normalize_country_code(raw: Option<&str>) -> Option<String> {
    let code = raw?.trim().to_uppercase();
    (code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic())).then_some(code)
}

/// Base de la API oficial. `TIDAL_API_BASE_URL` la redirige a un servidor
/// simulado, igual que en los demás clientes de Tidal de la app.
fn tidal_api_base() -> String {
    std::env::var("TIDAL_API_BASE_URL")
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| "https://api.tidal.com/v1".to_string())
}

/// URLs oficiales de búsqueda de pistas en el mercado indicado. Se construyen
/// aparte para poder afirmar en un test que el país de la cuenta llega a la
/// petición: con `US` fijo, una cuenta MX consultaba un catálogo que no puede
/// reproducir.
fn official_search_urls(query: &str, country_code: &str) -> [String; 2] {
    let country = normalize_country_code(Some(country_code))
        .unwrap_or_else(|| DEFAULT_TIDAL_SEARCH_COUNTRY.to_string());
    let encoded = urlencoding::encode(query);
    let base = tidal_api_base();
    [
        format!(
            "{}/search/tracks?query={}&limit=50&countryCode={}",
            base, encoded, country
        ),
        format!(
            "{}/search?query={}&types=TRACKS&limit=50&countryCode={}",
            base, encoded, country
        ),
    ]
}

/// Maximum number of DASH MPD segments allowed to prevent resource exhaustion / DoS attacks (SEC-023).
pub const MAX_DASH_SEGMENTS: u32 = 500;

impl TidalGuiCredentials {
    pub fn get_client_id(&self) -> Cow<'_, str> {
        if let Some(ref cid) = self.client_id {
            if !cid.trim().is_empty() {
                return Cow::Borrowed(cid.as_str());
            }
        }
        if let Ok(env_cid) = std::env::var("TIDAL_CLIENT_ID") {
            if !env_cid.trim().is_empty() {
                return Cow::Owned(env_cid);
            }
        }
        Cow::Borrowed(DEFAULT_TIDAL_CLIENT_ID_FALLBACK)
    }

    pub fn get_client_secret(&self) -> Cow<'_, str> {
        if let Some(ref cs) = self.client_secret {
            if !cs.trim().is_empty() {
                return Cow::Borrowed(cs.as_str());
            }
        }
        if let Ok(env_cs) = std::env::var("TIDAL_CLIENT_SECRET") {
            if !env_cs.trim().is_empty() {
                return Cow::Owned(env_cs);
            }
        }
        Cow::Borrowed(DEFAULT_TIDAL_CLIENT_SECRET_FALLBACK)
    }

    pub fn get_expiry_timestamp(&self) -> Option<f64> {
        if let Some(exp) = self.token_expiry {
            Some(exp)
        } else {
            self.expires_at
        }
    }

    pub fn is_expired(&self, now_secs: f64) -> bool {
        if let Some(exp) = self.get_expiry_timestamp() {
            // FIX 2026-08-25 ("las credenciales de Tidal duran muy poco"):
            // ventana proactiva de 5 min (paridad con
            // get_or_refresh_spotify_token) para no emitir llamadas con un
            // token a segundos de vencer; el refresh ocurre antes del 401.
            now_secs >= exp - 300.0
        } else {
            self.refresh_token.is_some()
        }
    }
}

/// Mask sensitive identifiers (tokens, client IDs, account IDs) for safe structured logging.
pub fn anonymize_identifier(val: &str) -> String {
    let s = val.trim();
    if s.is_empty() {
        "none".to_string()
    } else if s.len() <= 6 {
        "***".to_string()
    } else {
        // Recorte por CARACTERES: `&s[..3]` panicaría con identificadores
        // multi-byte y esta función corre dentro de rutas de logging.
        let total = s.chars().count();
        let head: String = s.chars().take(3).collect();
        let tail: String = s.chars().skip(total.saturating_sub(3)).collect();
        format!("{}...{}", head, tail)
    }
}

/// Refresh an expired Tidal access token using exact client_id and client_secret from credentials.
pub async fn refresh_gui_token(
    client: &reqwest::Client,
    creds: &TidalGuiCredentials,
) -> Result<(String, TidalGuiCredentials), PipelineError> {
    let refresh_tok = creds
        .refresh_token
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or(PipelineError::RequiresAuth(
            RequiresAuthReason::NoCredentialsStored,
        ))?;

    let client_id = creds.get_client_id();
    let client_secret = creds.get_client_secret();
    let url = "https://auth.tidal.com/v1/oauth2/token";

    let params = [
        ("client_id", client_id.as_ref()),
        ("refresh_token", refresh_tok),
        ("grant_type", "refresh_token"),
        ("scope", "r_usr+w_usr+w_sub"),
    ];

    let request = client
        .post(url)
        .basic_auth(client_id.as_ref(), Some(client_secret.as_ref()))
        .form(&params);
    let resp = syncify_core_domain::account_http::send_refresh(
        syncify_core_domain::account_http::Provider::Tidal,
        request,
    )
    .await
    .map_err(|e| PipelineError::NetworkError {
        provider: "tidal".to_string(),
        endpoint: "oauth2_token_refresh".to_string(),
        message: e.to_string(),
    })?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();

    if !status.is_success() {
        if status.as_u16() == 401 || status.as_u16() == 400 {
            return Err(PipelineError::RequiresAuth(
                RequiresAuthReason::TokenExpired,
            ));
        }
        return Err(PipelineError::SourceUnavailable {
            provider: "tidal".to_string(),
            message: format!("Token refresh HTTP {}: {}", status, text),
        });
    }

    let json_val: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
        PipelineError::InternalError(format!("Failed to parse token refresh JSON: {}", e))
    })?;

    let access_token = json_val["access_token"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(PipelineError::RequiresAuth(
            RequiresAuthReason::InvalidPayload,
        ))?
        .to_string();

    let new_refresh_token = json_val["refresh_token"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .or_else(|| creds.refresh_token.clone());

    let expires_in = json_val["expires_in"].as_f64().unwrap_or(14400.0);
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64();
    let token_expiry = now_secs + expires_in;

    let updated_creds = TidalGuiCredentials {
        access_token: access_token.clone(),
        refresh_token: new_refresh_token,
        token_expiry: Some(token_expiry),
        expires_at: Some(token_expiry),
        expires_in: Some(expires_in),
        user_id: json_val
            .get("user")
            .and_then(|u| u.get("userId"))
            .cloned()
            .or_else(|| creds.user_id.clone()),
        country_code: json_val
            .get("user")
            .and_then(|u| u.get("countryCode"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .or_else(|| creds.country_code.clone()),
        client_id: creds.client_id.clone(),
        client_secret: creds.client_secret.clone(),
        // The OAuth refresh response does not carry a session id: preserve the
        // one already resolved from `GET /v1/sessions` instead of dropping it.
        session_id: creds.session_id.clone(),
    };

    Ok((access_token, updated_creds))
}

/// The value the playback endpoints expect in `X-Tidal-SessionId`.
///
/// Returns `None` for missing/blank values. Sending the access token here (the
/// previous behavior) is what triggered the recurring `401 PlaybackUnauthorized`
/// on `streamUrl`/`url`.
pub fn tidal_session_header_value(creds: &TidalGuiCredentials) -> Option<&str> {
    creds
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Fetch the real playback session id from `GET /v1/sessions` using the OAuth
/// bearer token. Returns `None` on any transport/parse failure so callers can
/// degrade to bearer-only requests instead of sending a bogus header.
pub async fn fetch_tidal_session_id(
    client: &reqwest::Client,
    creds: &TidalGuiCredentials,
) -> Option<String> {
    let resp = syncify_core_domain::account_http::send(
        syncify_core_domain::account_http::Provider::Tidal,
        &creds.access_token,
        client
            .get(format!("{}/sessions", tidal_api_base()))
            .timeout(Duration::from_secs(10))
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            ),
    )
    .await
    .ok()?;
    if !resp.status().is_success() {
        debug!(
            http_status = resp.status().as_u16(),
            "[Tidal] GET /v1/sessions did not return a usable session id"
        );
        return None;
    }
    let json: serde_json::Value = resp.json().await.ok()?;
    json.get("sessionId")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Marker of a track Tidal lists but does not serve (`subStatus` 4005, «Asset
/// is not ready for playback»). It is a verdict about the track: Tidal answers
/// it with a 401, but the session is healthy.
pub const ASSET_NOT_READY: &str = "AssetNotReady";

/// Does this playback error body say the asset itself cannot be played?
fn is_asset_not_ready(body: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|json| json.get("subStatus")?.as_i64())
        == Some(4005)
}

/// Failure precedence when no endpoint delivered an acceptable resolution.
///
/// A 2xx response that merely failed the quality gate proves the session is
/// alive: the provider refused to serve the requested tier and offered a lower
/// one instead. The legacy `streamUrl`/`url` endpoints answer 401 for any
/// non-`HIGH` `soundQuality` on HiRes-class sessions regardless of account
/// health, so letting that 401 win would report a quality limitation as an
/// account-auth failure and trip the entitlement-recording path. The downgrade
/// reason is the honest verdict; the auth text only wins when no endpoint ever
/// explained the failure with a real answer.
pub fn select_playback_failure(
    auth_error: Option<String>,
    downgrade_error: Option<String>,
) -> Option<String> {
    downgrade_error.or(auth_error)
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedTidalManifest {
    pub stream_url: String,
    pub mime_type: Option<String>,
    pub codecs: Option<String>,
    pub codec: String,               // "FLAC" | "AAC" | "MP3"
    pub quality_class: QualityClass, // Lossless | Lossy
    pub format_id_obtained: String,  // "HI_RES_LOSSLESS" | "LOSSLESS" | "HIGH"
    pub container: String,           // "FLAC" | "M4A" | "MP3"
    pub extension: String,           // "flac" | "m4a" | "mp3"
    pub bit_depth: i32,
    pub sample_rate: f64,
    pub is_dash: bool,
}

/// Resolve a user/queue-facing quality request into the canonical Tidal parameters.
///
/// S195(a): download queue rows persist UI labels (`hires` | `lossless` | `high` | `any`,
/// see `ui/src/api/queue.ts` QUALITY_MAP and the DB CHECK constraint), while other call
/// sites pass API-style values (`24-192`, `HI_RES_LOSSLESS`, `16-44`, `320`, ...). The
/// previous matcher was CASE-SENSITIVE, so every lowercase queue label fell through the
/// `_` arm by accident. This resolver is case-insensitive and explicit:
///
/// - Explicit lossy intent (`320` / `HIGH` / `LOSSY`) -> `HIGH` (AAC 320, QualityClass::Lossy).
/// - S203: explicit lossless/CD intent (`LOSSLESS` / `16-44*` / `CD` / `FLAC`) ->
///   `LOSSLESS` (classic enum tier; 16-bit FLAC). The global/per-service quality
///   ceiling clamps requests to this label, and this arm guarantees a capped
///   request can NEVER be translated into HI_RES* further down.
/// - EVERYTHING else (including unknown/empty/hires intent) -> `HI_RES_LOSSLESS`: request
///   the maximum tier and let Tidal serve gracefully the best the ACCOUNT entitles (a
///   non-hi-res account answers LOSSLESS CD FLAC; the manifest parser records what was
///   really served).
///
/// Returns `(requested_label_as_received, target_quality_param, quality_class_requested)`.
pub fn resolve_tidal_quality_request(
    quality_opt: Option<&str>,
) -> (String, &'static str, QualityClass) {
    let requested_q = quality_opt.unwrap_or("24-192").trim().to_string();
    match requested_q.to_ascii_uppercase().as_str() {
        "320" | "HIGH" | "LOSSY" => (requested_q, "HIGH", QualityClass::Lossy),
        "LOSSLESS" | "CD" | "FLAC" | "16-44" | "16/44" | "16-44.1" | "16/44.1" => {
            // S203: honour an explicit CD-quality ceiling instead of escalating it.
            (requested_q, "LOSSLESS", QualityClass::Lossless)
        }
        _ => (requested_q, "HI_RES_LOSSLESS", QualityClass::Lossless),
    }
}

/// Translate the target quality into the per-endpoint parameter each Tidal endpoint accepts.
///
/// S195(a): the modern `playbackinfopostpaywall` endpoint understands `HI_RES_LOSSLESS`,
/// but the LEGACY `streamUrl` / `url` endpoints only know the classic enum
/// LOW | HIGH | LOSSLESS | HI_RES. Sending an unrecognized `soundQuality` value there
/// risks the server silently serving its DEFAULT tier (HIGH => AAC lossy) instead of
/// erroring — the reported "downloads arrive lossy while streaming is FLAC".
/// Translating `HI_RES_LOSSLESS` -> `HI_RES` for those endpoints keeps every request on
/// an explicitly supported maximum tier.
/// Translate the target quality into the per-endpoint parameter each Tidal endpoint accepts.
///
/// S195(a): the modern `playbackinfopostpaywall` endpoint understands `HI_RES_LOSSLESS`,
/// but the LEGACY `streamUrl` / `url` endpoints only know the classic enum
/// LOW | HIGH | LOSSLESS | HI_RES. Sending an unrecognized `soundQuality` value there
/// risks the server silently serving its DEFAULT tier (HIGH => AAC lossy) instead of
/// erroring — the reported "downloads arrive lossy while streaming is FLAC".
/// Translating `HI_RES_LOSSLESS` -> `HI_RES` for those endpoints keeps every request on
/// an explicitly supported maximum tier.
pub fn tidal_quality_param_for_endpoint(endpoint_name: &str, target_quality_param: &str) -> String {
    if endpoint_name == "playbackinfopostpaywall" || target_quality_param != "HI_RES_LOSSLESS" {
        target_quality_param.to_string()
    } else {
        "HI_RES".to_string()
    }
}

/// Quality attempts to run against one official endpoint, in order.
///
/// The classic CD tier (`audioquality=LOSSLESS`) is not served to every client
/// class. Sessions bound to a HiRes-class client answer a CD-tier request with
/// the AAC fallback of `application/vnd.tidal.bts` even when the account holds
/// FLAC entitlements — while the very same session serves the real FLAC asset
/// when asked for `HI_RES`. Taking that first AAC answer at face value is what
/// pinned lossless requests to `.m4a` plus a misleading 401 from the legacy
/// endpoints (which reject any non-`HIGH` `soundQuality` for those clients), so
/// the modern endpoint gets exactly one escalation attempt before the cascade
/// moves on.
///
/// #493: the escalation must include `HI_RES_LOSSLESS`, the tier the player
/// requests and gets FLAC with on the same session. `HI_RES` is the retired
/// MQA label and no longer reaches the FLAC asset on every session, so a CD
/// request used to end in AAC (`.m4a`) while streaming the same account played
/// FLAC. The reverse also holds: a `HI_RES_LOSSLESS` request that comes back
/// lossy retries the CD tier before the cascade gives up. The loop returns on
/// the first lossless answer, so the extra attempts only run after a lossy one.
pub fn quality_attempt_sequence(endpoint_name: &str, target_quality_param: &str) -> Vec<String> {
    let mut attempts = vec![target_quality_param.to_string()];
    if endpoint_name == "playbackinfopostpaywall" {
        match target_quality_param {
            "LOSSLESS" => {
                attempts.push("HI_RES_LOSSLESS".to_string());
                attempts.push("HI_RES".to_string());
            }
            "HI_RES_LOSSLESS" => attempts.push("LOSSLESS".to_string()),
            _ => {}
        }
    }
    attempts
}

/// Build the official playback URL for one endpoint/quality attempt.
pub fn official_endpoint_url(
    endpoint_name: &str,
    track_id: i64,
    quality_param: &str,
    country_code: &str,
) -> String {
    match endpoint_name {
        "playbackinfopostpaywall" => format!(
            "{}/tracks/{}/playbackinfopostpaywall?audioquality={}&playbackmode=STREAM&assetpresentation=FULL&countryCode={}",
            tidal_api_base(),
            track_id,
            tidal_quality_param_for_endpoint(endpoint_name, quality_param),
            country_code
        ),
        _ => format!(
            "{}/tracks/{}/{}?soundQuality={}&countryCode={}",
            tidal_api_base(),
            track_id,
            endpoint_name,
            tidal_quality_param_for_endpoint(endpoint_name, quality_param),
            country_code
        ),
    }
}

/// R1: pick the winner among the resolutions the official endpoints offered for one track.
///
/// The three endpoints are NOT equivalent mirrors of the same account tier:
/// `playbackinfopostpaywall` answers 2xx with whatever the calling client context is
/// allowed to serve (an AAC manifest is a perfectly normal success for it), while
/// `streamUrl` / `url` can still hand out FLAC for the very same track. Settling on
/// the first answer that arrived is what pinned a lossless request to `.m4a`.
///
/// Lossless always outranks lossy; inside one class the earliest answer is kept, so
/// the endpoint order still decides ties and the resolution stays deterministic.
pub fn prefer_best_resolution(
    incumbent: Option<TidalStreamResolution>,
    candidate: TidalStreamResolution,
) -> TidalStreamResolution {
    match incumbent {
        Some(current)
            if current.quality_class_obtained == QualityClass::Lossy
                && candidate.quality_class_obtained == QualityClass::Lossless =>
        {
            candidate
        }
        Some(current) => current,
        None => candidate,
    }
}

/// Decodifica las entidades de un atributo XML (las cinco predefinidas y las
/// referencias numéricas). Una entidad desconocida o sin `;` queda tal cual.
fn xml_unescape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let decoded = tail.find(';').and_then(|semi| {
            let entity = &tail[1..semi];
            let ch = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => entity
                    .strip_prefix("#x")
                    .or_else(|| entity.strip_prefix("#X"))
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                    .and_then(char::from_u32),
            }?;
            Some((ch, semi + 1))
        });
        match decoded {
            Some((ch, len)) => {
                out.push(ch);
                rest = &tail[len..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Robust parser for Tidal playback info manifests (BTS base64 JSON, MPEG-DASH XML, and direct URLs)
pub fn parse_tidal_playback_manifest(
    raw_response_text: &str,
    target_quality_param: &str,
) -> Result<ParsedTidalManifest, anyhow::Error> {
    let mut resolved_url: Option<String> = None;
    let mut detected_mime: Option<String> = None;
    let mut detected_codecs: Option<String> = None;
    let mut is_dash = false;

    // S195(a): the provider's own declaration of what it served (top-level `audioQuality`
    // in playbackinfo responses). Used to report format_id_obtained HONESTLY: requesting
    // HI_RES_LOSSLESS on a non-hi-res account yields a LOSSLESS BTS manifest, and the
    // record must say LOSSLESS, not echo the request.
    let declared_audio_quality: Option<String> =
        serde_json::from_str::<serde_json::Value>(raw_response_text)
            .ok()
            .and_then(|v| v["audioQuality"].as_str().map(|s| s.to_uppercase()));

    if let Ok(json_val) = serde_json::from_str::<serde_json::Value>(raw_response_text) {
        if let Some(u) = json_val["url"].as_str() {
            resolved_url = Some(u.to_string());
        } else if let Some(arr) = json_val["urls"].as_array() {
            if let Some(u) = arr.first().and_then(|v| v.as_str()) {
                resolved_url = Some(u.to_string());
            }
        } else if let Some(b64_manifest) = json_val["manifest"].as_str() {
            if let Ok(decoded_bytes) = BASE64.decode(b64_manifest) {
                if let Ok(decoded_str) = String::from_utf8(decoded_bytes) {
                    if let Ok(m_json) = serde_json::from_str::<serde_json::Value>(&decoded_str) {
                        if let Some(m) = m_json["mimeType"].as_str() {
                            detected_mime = Some(m.to_lowercase());
                        }
                        if let Some(c) = m_json["codecs"].as_str() {
                            detected_codecs = Some(c.to_lowercase());
                        }
                        if let Some(u) = m_json["urls"]
                            .as_array()
                            .and_then(|a| a.first())
                            .and_then(|v| v.as_str())
                        {
                            resolved_url = Some(u.to_string());
                        }
                    }

                    if resolved_url.is_none()
                        && (decoded_str.contains("<MPD") || decoded_str.contains("<?xml"))
                    {
                        is_dash = true;
                        if decoded_str.contains("codecs=\"flac\"")
                            || decoded_str.contains("codecs=\"fLaC\"")
                            || decoded_str.contains("FLAC")
                        {
                            detected_codecs = Some("flac".to_string());
                            detected_mime = Some("audio/flac".to_string());
                        } else if decoded_str.contains("codecs=\"mp4a") {
                            detected_codecs = Some("mp4a.40.2".to_string());
                            detected_mime = Some("audio/mp4".to_string());
                        }

                        let mut init_url_opt: Option<&str> = None;
                        let mut media_tmpl_opt: Option<&str> = None;
                        let mut total_segs: u32 = 0;

                        if let Some(init_idx) = decoded_str.find("initialization=\"http") {
                            let start = init_idx + "initialization=\"".len();
                            if let Some(end) = decoded_str[start..].find('"') {
                                init_url_opt = Some(&decoded_str[start..start + end]);
                            }
                        }

                        if let Some(media_idx) = decoded_str.find("media=\"http") {
                            let start = media_idx + "media=\"".len();
                            if let Some(end) = decoded_str[start..].find('"') {
                                media_tmpl_opt = Some(&decoded_str[start..start + end]);
                            }
                        }

                        let mut pos = 0;
                        while let Some(s_idx) = decoded_str[pos..].find("<S ") {
                            let abs_s = pos + s_idx;
                            if let Some(close_idx) = decoded_str[abs_s..].find('>') {
                                let tag_str = &decoded_str[abs_s..abs_s + close_idx];
                                let repeat_count = if let Some(r_idx) = tag_str.find("r=\"") {
                                    let r_start = r_idx + "r=\"".len();
                                    tag_str[r_start..]
                                        .split('"')
                                        .next()
                                        .and_then(|v| v.parse::<u32>().ok())
                                        .unwrap_or(0)
                                } else if let Some(r_idx) = tag_str.find("r='") {
                                    let r_start = r_idx + "r='".len();
                                    tag_str[r_start..]
                                        .split('\'')
                                        .next()
                                        .and_then(|v| v.parse::<u32>().ok())
                                        .unwrap_or(0)
                                } else {
                                    0
                                };
                                total_segs =
                                    total_segs.saturating_add(repeat_count.saturating_add(1));
                                if total_segs > MAX_DASH_SEGMENTS {
                                    return Err(anyhow!(
                                            "ManifestSegmentLimitExceeded: DASH manifest declares {} segments exceeding safety limit of {}",
                                            total_segs,
                                            MAX_DASH_SEGMENTS
                                        ));
                                }
                                pos = abs_s + close_idx + 1;
                            } else {
                                break;
                            }
                        }

                        if let (Some(init_u), Some(media_u)) = (init_url_opt, media_tmpl_opt) {
                            if total_segs == 0 {
                                total_segs = 1;
                            }
                            // Los atributos del MPD vienen escapados (`&amp;`):
                            // la URL firmada solo vale decodificada.
                            resolved_url = Some(format!(
                                "DASH_MANIFEST|{}|{}|{}",
                                // `|` separa los campos de la especificación:
                                // dentro de una URL va como %7C.
                                xml_unescape_attr(init_u).replace('|', "%7C"),
                                xml_unescape_attr(media_u).replace('|', "%7C"),
                                total_segs
                            ));
                        } else if let Some(init_u) = init_url_opt {
                            resolved_url = Some(xml_unescape_attr(init_u));
                        }
                    }

                    if resolved_url.is_none() {
                        for line in decoded_str.lines() {
                            let tr = line.trim();
                            if tr.starts_with("http://") || tr.starts_with("https://") {
                                resolved_url = Some(tr.to_string());
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    let stream_url = resolved_url
        .ok_or_else(|| anyhow!("Failed to extract audio stream URL from Tidal manifest"))?;
    let mime_str = detected_mime.as_deref().unwrap_or("");
    let codec_str = detected_codecs.as_deref().unwrap_or("");

    let is_flac = codec_str == "flac"
        || mime_str == "audio/flac"
        || mime_str == "audio/x-flac"
        || stream_url.ends_with(".flac");
    let is_mp4_aac = !is_flac
        && (mime_str == "audio/mp4"
            || codec_str.starts_with("mp4a")
            || codec_str.starts_with("aac")
            || stream_url.contains(".m4a")
            || stream_url.contains(".mp4"));
    let is_mp3 = !is_flac
        && !is_mp4_aac
        && (mime_str == "audio/mpeg" || codec_str == "mp3" || stream_url.contains(".mp3"));

    let (codec, container, extension, quality_class, format_id_obtained, bit_depth, sample_rate) =
        if is_flac {
            // S195(a): HI-RES is what we requested OR what the provider declared (DASH hi-res
            // manifests carry no commercial label). A LOSSLESS declaration on a
            // HI_RES_LOSSLESS request means the account gracefully fell to CD quality and
            // MUST be recorded as LOSSLESS.
            // S203: an explicitly capped request (target == LOSSLESS) must NEVER be
            // reported as 24-bit — not even when Tidal answers with a DASH manifest,
            // whose absence of a commercial label used to be read as hi-res evidence.
            let explicit_lossless_cap = target_quality_param == "LOSSLESS";
            // TIDAL-QUAL: hi-res is only what the response SAYS it is. A DASH
            // manifest is a container, not a quality: Tidal serves CD-quality
            // tracks over DASH too, so "is_dash" used to mark 24-bit FLAC on a
            // plain CD answer. The tier we asked for is likewise not evidence —
            // if it were, an account without hi-res would get recorded as
            // hi-res and the user would be told they have what they don't.
            let declared_hi_res = matches!(
                declared_audio_quality.as_deref(),
                Some("HI_RES_LOSSLESS") | Some("HI_RES")
            );
            let is_hi_res = !explicit_lossless_cap && declared_hi_res;
            let reported_lossless_cd = matches!(
                declared_audio_quality.as_deref(),
                Some("LOSSLESS") | Some("HIGH")
            ) && !is_dash;
            (
                "FLAC".to_string(),
                "FLAC".to_string(),
                "flac".to_string(),
                QualityClass::Lossless,
                if is_hi_res && !reported_lossless_cd {
                    "HI_RES_LOSSLESS".to_string()
                } else {
                    "LOSSLESS".to_string()
                },
                if is_hi_res && !reported_lossless_cd {
                    24
                } else {
                    16
                },
                if is_hi_res && !reported_lossless_cd {
                    96000.0
                } else {
                    44100.0
                },
            )
        } else if is_mp4_aac {
            (
                "AAC".to_string(),
                "M4A".to_string(),
                "m4a".to_string(),
                QualityClass::Lossy,
                "HIGH".to_string(),
                16,
                44100.0,
            )
        } else if is_mp3 {
            (
                "MP3".to_string(),
                "MP3".to_string(),
                "mp3".to_string(),
                QualityClass::Lossy,
                "HIGH".to_string(),
                16,
                44100.0,
            )
        } else {
            if target_quality_param == "HIGH" || target_quality_param == "LOW" {
                (
                    "AAC".to_string(),
                    "M4A".to_string(),
                    "m4a".to_string(),
                    QualityClass::Lossy,
                    "HIGH".to_string(),
                    16,
                    44100.0,
                )
            } else {
                (
                    "FLAC".to_string(),
                    "FLAC".to_string(),
                    "flac".to_string(),
                    QualityClass::Lossless,
                    "LOSSLESS".to_string(),
                    16,
                    44100.0,
                )
            }
        };

    Ok(ParsedTidalManifest {
        stream_url,
        mime_type: detected_mime,
        codecs: detected_codecs,
        codec,
        quality_class,
        format_id_obtained,
        container,
        extension,
        bit_depth,
        sample_rate,
        is_dash,
    })
}

#[derive(Debug, Deserialize)]
struct BTSManifest {
    #[serde(rename = "mimeType")]
    _mime_type: Option<String>,
    urls: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct DirectUrl {
    url: String,
}

const TIDAL_SSRF_LOG_PREFIX: &str = "[Tidal SSRF]";

fn build_tidal_http_client(policy: OutboundUrlPolicy) -> Client {
    apply_ssrf_guards(
        Client::builder().timeout(Duration::from_secs(30)),
        policy,
        TIDAL_SSRF_LOG_PREFIX,
    )
    .build()
    .expect("failed to build SSRF-safe Tidal HTTP client")
}

pub struct TidalDownloader {
    client: Client,
    url_policy: OutboundUrlPolicy,
    client_id: String,
    client_secret: String,
    user_token: RwLock<Option<String>>,
    cached_oauth_token: RwLock<Option<(String, Instant)>>,
    /// Mercado con el que se consulta el catálogo (ISO-3166 alfa-2). Antes se
    /// fijaba `US` en la búsqueda: una cuenta mexicana o británica recibía el
    /// catálogo estadounidense, que no es el que puede reproducir. Va en un
    /// `RwLock` porque el orquestador de descargas resuelve la cuenta (y su
    /// país) después de construir el descargador compartido.
    country_code: RwLock<String>,
}

/// Espera a la siguiente respuesta del servidor durante `limit` como mucho.
async fn unless_stalled<T>(
    limit: Duration,
    step: impl std::future::Future<Output = reqwest::Result<T>>,
) -> Result<T> {
    match tokio::time::timeout(limit, step).await {
        Ok(result) => Ok(result?),
        Err(_) => Err(anyhow!(
            "NetworkError: the server sent nothing for {} s",
            limit.as_secs()
        )),
    }
}

impl TidalDownloader {
    pub fn new() -> Self {
        let client_id = std::env::var("TIDAL_CLIENT_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_TIDAL_CLIENT_ID_FALLBACK.to_string());

        let client_secret = std::env::var("TIDAL_CLIENT_SECRET")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_TIDAL_CLIENT_SECRET_FALLBACK.to_string());

        let url_policy = OutboundUrlPolicy::strict();
        let client = build_tidal_http_client(url_policy);

        Self {
            client,
            url_policy,
            client_id,
            client_secret,
            user_token: RwLock::new(None),
            cached_oauth_token: RwLock::new(None),
            country_code: RwLock::new(DEFAULT_TIDAL_SEARCH_COUNTRY.to_string()),
        }
    }

    /// Test-only helper to explicitly allow loopback targets (`127.0.0.1`,
    /// `localhost`, `::1`) against local mock HTTP servers. Production code
    /// must never enable this.
    pub fn with_allow_loopback_for_test(mut self, allow: bool) -> Self {
        let policy = if allow {
            OutboundUrlPolicy::allow_loopback_for_test()
        } else {
            OutboundUrlPolicy::strict()
        };
        self.url_policy = policy;
        self.client = build_tidal_http_client(policy);
        self
    }

    pub fn with_user_token(self, token: Option<String>) -> Self {
        if let Some(tok) = token {
            let mut guard = self.user_token.write().unwrap_or_else(|p| p.into_inner());
            *guard = Some(tok);
        }
        self
    }

    /// Fija el mercado de las búsquedas con el país de la cuenta. Un código que
    /// no sea ISO-3166 alfa-2 se ignora y se conserva el de por defecto.
    pub fn with_country_code(self, code: Option<String>) -> Self {
        self.set_country_code(code);
        self
    }

    /// Fija el mercado de las búsquedas; `None` o un código inválido no lo cambian.
    pub fn set_country_code(&self, code: Option<String>) {
        let Some(normalized) = normalize_country_code(code.as_deref()) else {
            return;
        };
        let mut guard = self.country_code.write().unwrap_or_else(|p| p.into_inner());
        *guard = normalized;
    }

    /// Mercado con el que se consulta el catálogo.
    pub fn country_code(&self) -> String {
        self.country_code
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn set_user_token(&self, token: Option<String>) {
        let mut guard = self.user_token.write().unwrap_or_else(|p| p.into_inner());
        *guard = token.filter(|t| !t.trim().is_empty());
    }

    /// Read-only access to user token if set
    pub fn user_token(&self) -> Option<String> {
        self.user_token
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Read-only access to the internal HTTP client
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// Refresh an expired Tidal access token using the downloader's HTTP client
    pub async fn refresh_gui_token(
        &self,
        creds: &TidalGuiCredentials,
    ) -> Result<(String, TidalGuiCredentials), PipelineError> {
        refresh_gui_token(&self.client, creds).await
    }

    pub fn get_proxy_apis() -> Vec<String> {
        let encoded_apis = [
            "dGlkYWwua2lub3BsdXMub25saW5l", // tidal.kinoplus.online
            "dGlkYWwtYXBpLmJpbmltdW0ub3Jn", // tidal-api.binimum.org
            "dHJpdG9uLnNxdWlkLnd0Zg==",     // triton.squid.wtf
            "dm9nZWwucXFkbC5zaXRl",         // vogel.qqdl.site
            "bWF1cy5xcWRsLnNpdGU=",         // maus.qqdl.site
            "aHVuZC5xcWRsLnNpdGU=",         // hund.qqdl.site
            "a2F0emUucXFkbC5zaXRl",         // katze.qqdl.site
            "d29sZi5xcWRsLnNpdGU=",         // wolf.qqdl.site
        ];

        encoded_apis
            .iter()
            .filter_map(|encoded| {
                BASE64.decode(encoded).ok().and_then(|bytes| {
                    String::from_utf8(bytes)
                        .ok()
                        .map(|s| format!("https://{}", s))
                })
            })
            .collect()
    }

    /// Check authentication status according to strict hierarchy:
    /// Explicit Override -> User Token -> OAuth ClientCredentials -> RequiresAuth / SourceUnavailable
    pub async fn check_auth_status(&self, explicit_token: Option<&str>) -> TidalAuthStatus {
        if let Some(tok) = explicit_token {
            if !tok.trim().is_empty() {
                return TidalAuthStatus::UserToken(tok.to_string());
            }
        }

        {
            let guard = self.user_token.read().unwrap_or_else(|p| p.into_inner());
            if let Some(ref tok) = *guard {
                if !tok.trim().is_empty() {
                    return TidalAuthStatus::UserToken(tok.clone());
                }
            }
        }

        if let Ok(env_tok) = std::env::var("TIDAL_USER_TOKEN") {
            let clean = env_tok
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_string();
            if !clean.is_empty() {
                return TidalAuthStatus::UserToken(clean);
            }
        }

        match self.get_access_token().await {
            Ok(tok) => TidalAuthStatus::ClientCredentials(tok),
            Err(e) => {
                let err_msg = e.to_string();
                if err_msg.contains("401") || err_msg.contains("Unauthorized") {
                    TidalAuthStatus::RequiresAuth
                } else {
                    TidalAuthStatus::SourceUnavailable(err_msg)
                }
            }
        }
    }

    /// Get OAuth access token (cached with auto-refresh)
    pub async fn get_access_token(&self) -> Result<String> {
        // Check cache
        {
            let cache = self
                .cached_oauth_token
                .read()
                .unwrap_or_else(|p| p.into_inner());
            if let Some((token, expires_at)) = cache.as_ref() {
                if expires_at.elapsed() < Duration::from_secs(55 * 60) {
                    return Ok(token.clone());
                }
            }
        }

        debug!("[Tidal] Requesting OAuth client_credentials token");

        let auth_url = BASE64
            .decode("aHR0cHM6Ly9hdXRoLnRpZGFsLmNvbS92MS9vYXV0aDIvdG9rZW4=")
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .ok_or_else(|| anyhow!("Failed to decode auth URL"))?;

        let response = self
            .client
            .post(&auth_url)
            .basic_auth(&self.client_id, Some(&self.client_secret))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(format!(
                "client_id={}&grant_type=client_credentials",
                self.client_id
            ))
            .send()
            .await?;

        if !response.status().is_success() {
            return Err(anyhow!(
                "Failed to get Tidal OAuth token: HTTP {}",
                response.status()
            ));
        }

        let token_resp: TokenResponse = response.json().await?;

        {
            let mut cache = self
                .cached_oauth_token
                .write()
                .unwrap_or_else(|p| p.into_inner());
            *cache = Some((token_resp.access_token.clone(), Instant::now()));
        }

        Ok(token_resp.access_token)
    }

    /// Search for a track by ISRC with duration tolerance check
    pub async fn search_by_isrc(
        &self,
        isrc: &str,
        expected_duration_sec: i32,
    ) -> Result<TidalTrack> {
        debug!("[Tidal] Searching track by ISRC: {}", isrc);

        let items = self.fetch_search_candidates(isrc).await?;

        for track in &items {
            if track.isrc.as_deref() == Some(isrc) {
                if expected_duration_sec > 0 {
                    let duration_diff = (track.duration - expected_duration_sec).abs();
                    if duration_diff <= 10 {
                        info!(
                            "[Tidal] Found exact ISRC match '{}' (duration diff: {}s)",
                            track.title, duration_diff
                        );
                        return Ok(track.clone());
                    } else {
                        warn!(
                            "[Tidal] ISRC match '{}' found but duration mismatch (expected {}s, got {}s)",
                            track.title, expected_duration_sec, track.duration
                        );
                    }
                } else {
                    return Ok(track.clone());
                }
            }
        }

        Err(anyhow!("No exact ISRC match found on Tidal for: {}", isrc))
    }

    /// Exact-ISRC lookup that disambiguates same-ISRC catalogue duplicates.
    ///
    /// `search_by_isrc` returns the first hit passing the exact-ISRC + `±10 s`
    /// rule, but one ISRC can be labelled on several recordings (manifest
    /// corruption at the provider). Among every passing hit, prefer the one
    /// whose title (then artist) agrees with the request; ties keep catalogue
    /// order. With no agreeing hit the result matches the legacy first hit.
    pub async fn search_by_isrc_verified(
        &self,
        isrc: &str,
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
    ) -> Result<TidalTrack> {
        debug!(
            "[Tidal] Searching track by ISRC (identity-verified): {}",
            isrc
        );

        let items = self.fetch_search_candidates(isrc).await?;

        let mut candidates: Vec<TidalTrack> = Vec::new();
        for track in items {
            if track.isrc.as_deref() != Some(isrc) {
                continue;
            }
            if expected_duration_sec > 0 && (track.duration - expected_duration_sec).abs() > 10 {
                warn!(
                    "[Tidal] ISRC match '{}' found but duration mismatch (expected {}s, got {}s)",
                    track.title, expected_duration_sec, track.duration
                );
                continue;
            }
            candidates.push(track);
        }

        let track = Self::select_identity_isrc_candidate(&candidates, track_name, artist_name)
            .ok_or_else(|| anyhow!("No exact ISRC match found on Tidal for: {}", isrc))?
            .clone();

        info!(
            "[Tidal] Found exact ISRC match (identity-verified): '{}' by '{}' (ID: {})",
            track.title,
            track.artist_name().unwrap_or_default(),
            track.id
        );
        Ok(track)
    }

    /// Pure selector shared by [`Self::search_by_isrc_verified`]: among hits
    /// that already passed the exact-ISRC + duration rules, prefer title
    /// agreement, then artist agreement; ties keep catalogue order.
    fn select_identity_isrc_candidate<'a>(
        candidates: &'a [TidalTrack],
        track_name: &str,
        artist_name: &str,
    ) -> Option<&'a TidalTrack> {
        let evidence = |track: &TidalTrack| -> u8 {
            let mut score = 0u8;
            if !track_name.trim().is_empty() && title_matches(track_name, &track.title) {
                score += 2;
            }
            if !artist_name.trim().is_empty()
                && artist_matches(artist_name, &track.artist_name().unwrap_or_default())
            {
                score += 1;
            }
            score
        };

        let mut best: Option<(usize, u8)> = None;
        for (idx, track) in candidates.iter().enumerate() {
            let score = evidence(track);
            if best.is_none_or(|(_, best_score)| score > best_score) {
                best = Some((idx, score));
            }
        }
        best.map(|(idx, _)| &candidates[idx])
    }

    /// Exact-ISRC lookup via an artist+title query when Tidal's bare-ISRC
    /// search returns noisy/unrelated results instead of indexing the ISRC.
    pub async fn search_by_isrc_broad(
        &self,
        isrc: &str,
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
    ) -> Result<TidalTrack> {
        let query = format!(
            "{} {}",
            strip_artist_role_annotations(artist_name),
            track_name
        );
        let items = self.fetch_search_candidates(&query).await?;

        for track in &items {
            if track.isrc.as_deref() != Some(isrc) {
                continue;
            }
            if expected_duration_sec > 0 && (track.duration - expected_duration_sec).abs() > 10 {
                continue;
            }
            info!(
                "[Tidal] Found exact ISRC match via broad query: '{}' (ID: {})",
                track.title, track.id
            );
            return Ok(track.clone());
        }

        Err(anyhow!(
            "No exact ISRC match found on Tidal for: {} (broad query)",
            isrc
        ))
    }

    /// Get track metadata by Tidal numeric track ID
    pub async fn get_track(&self, track_id: i64) -> Result<TidalTrack> {
        self.get_track_with_country(track_id, "US").await
    }

    /// Get track metadata by Tidal numeric track ID with country code
    pub async fn get_track_with_country(
        &self,
        track_id: i64,
        country_code: &str,
    ) -> Result<TidalTrack> {
        let client_creds_token = self.get_access_token().await.ok();
        let user_tok = match self.check_auth_status(None).await {
            TidalAuthStatus::UserToken(t) => Some(t),
            _ => None,
        };

        let tokens = match (user_tok, client_creds_token) {
            (Some(ut), Some(cc)) => vec![ut, cc],
            (Some(ut), None) => vec![ut],
            (None, Some(cc)) => vec![cc],
            (None, None) => return Err(anyhow!("Tidal authentication required to fetch track")),
        };

        for token in &tokens {
            let url = format!(
                "{}/tracks/{}?countryCode={}",
                tidal_api_base(),
                track_id,
                country_code
            );

            let sent = syncify_core_domain::account_http::send(
                syncify_core_domain::account_http::Provider::Tidal,
                token,
                self.client.get(&url).header(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                ),
            )
            .await;
            // Lo que el portero niega no es «sin resultados».
            if let Err(syncify_core_domain::account_http::SendError::Refused(reason)) = &sent {
                return Err(anyhow!(reason.clone()));
            }
            if let Ok(resp) = sent {
                if resp.status().is_success() {
                    if let Ok(mut track) = resp.json::<TidalTrack>().await {
                        // If album lacks release date or cover, try to enrich album metadata
                        if let Some(ref mut alb) = track.album {
                            if let Some(album_id) = alb
                                .id
                                .filter(|_| alb.release_date.is_none() || alb.cover.is_none())
                            {
                                if let Ok(full_alb) =
                                    self.get_album_with_country(album_id, country_code).await
                                {
                                    if alb.release_date.is_none() {
                                        alb.release_date = full_alb.release_date;
                                    }
                                    if alb.cover.is_none() {
                                        alb.cover = full_alb.cover;
                                    }
                                    if alb.artist.is_none() {
                                        alb.artist = full_alb.artist;
                                    }
                                    if alb.artists.is_none() {
                                        alb.artists = full_alb.artists;
                                    }
                                }
                            }
                        }
                        return Ok(track);
                    }
                }
            }
        }

        // Fallback: Check proxy APIs if official endpoint failed or unavailable
        let apis = Self::get_proxy_apis();
        for api in apis {
            let proxy_track_url = format!("{}/track/{}", api, track_id);
            if let Ok(resp) = self
                .client
                .get(&proxy_track_url)
                .timeout(Duration::from_secs(2))
                .header(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                )
                .send()
                .await
            {
                if resp.status().is_success() {
                    let text = resp.text().await.unwrap_or_default();
                    if let Ok(track) = serde_json::from_str::<TidalTrack>(&text) {
                        if track.id == track_id && !track.title.is_empty() {
                            return Ok(track);
                        }
                    }
                }
            }
        }

        Err(anyhow!(
            "Failed to fetch Tidal track metadata for track ID: {}",
            track_id
        ))
    }

    /// Créditos por rol de una pista (#857): `GET /v1/tracks/{id}/credits`.
    ///
    /// Devuelve el JSON tal cual (una lista de `{type, contributors}`); el
    /// reparto en etiquetas lo hace `syncify_core_domain::credit_string_from_tidal_json`.
    /// Solo consulta el endpoint oficial, con un tiempo máximo corto: unos
    /// créditos que no llegan no deben retrasar ni romper una descarga, y el
    /// llamador trata cualquier `Err` como «sin créditos».
    pub async fn get_track_credits_with_country(
        &self,
        track_id: i64,
        country_code: &str,
    ) -> Result<serde_json::Value> {
        let client_creds_token = self.get_access_token().await.ok();
        let user_tok = match self.check_auth_status(None).await {
            TidalAuthStatus::UserToken(t) => Some(t),
            _ => None,
        };

        let tokens = match (user_tok, client_creds_token) {
            (Some(ut), Some(cc)) => vec![ut, cc],
            (Some(ut), None) => vec![ut],
            (None, Some(cc)) => vec![cc],
            (None, None) => return Err(anyhow!("Tidal authentication required for credits")),
        };

        let url = format!(
            "{}/tracks/{}/credits?countryCode={}",
            tidal_api_base(),
            track_id,
            country_code
        );
        let mut last_error = String::from("no token available");
        for token in &tokens {
            let sent = syncify_core_domain::account_http::send(
                syncify_core_domain::account_http::Provider::Tidal,
                token,
                self.client
                    .get(&url)
                    .timeout(Duration::from_secs(10))
                    .header(
                        "User-Agent",
                        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                    ),
            )
            .await;
            if let Err(syncify_core_domain::account_http::SendError::Refused(reason)) = &sent {
                return Err(anyhow!(reason.clone()));
            }
            match sent {
                Ok(resp) if resp.status().is_success() => {
                    match resp.json::<serde_json::Value>().await {
                        Ok(body) => return Ok(body),
                        Err(e) => last_error = format!("unreadable credits body: {e}"),
                    }
                }
                Ok(resp) => last_error = format!("HTTP {}", resp.status()),
                Err(e) => last_error = format!("request failed: {e}"),
            }
        }

        Err(anyhow!(
            "Failed to fetch Tidal credits for track ID {}: {}",
            track_id,
            last_error
        ))
    }

    /// Get album metadata by Tidal numeric album ID
    pub async fn get_album(&self, album_id: i64) -> Result<TidalAlbum> {
        self.get_album_with_country(album_id, "US").await
    }

    /// Get album metadata by Tidal numeric album ID with country code
    pub async fn get_album_with_country(
        &self,
        album_id: i64,
        country_code: &str,
    ) -> Result<TidalAlbum> {
        let client_creds_token = self.get_access_token().await.ok();
        let user_tok = match self.check_auth_status(None).await {
            TidalAuthStatus::UserToken(t) => Some(t),
            _ => None,
        };

        let tokens = match (user_tok, client_creds_token) {
            (Some(ut), Some(cc)) => vec![ut, cc],
            (Some(ut), None) => vec![ut],
            (None, Some(cc)) => vec![cc],
            (None, None) => return Err(anyhow!("Tidal authentication required to fetch album")),
        };

        for token in &tokens {
            let url = format!(
                "{}/albums/{}?countryCode={}",
                tidal_api_base(),
                album_id,
                country_code
            );

            let sent = syncify_core_domain::account_http::send(
                syncify_core_domain::account_http::Provider::Tidal,
                token,
                self.client.get(&url).header(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                ),
            )
            .await;
            // Lo que el portero niega no es «sin resultados».
            if let Err(syncify_core_domain::account_http::SendError::Refused(reason)) = &sent {
                return Err(anyhow!(reason.clone()));
            }
            if let Ok(resp) = sent {
                if resp.status().is_success() {
                    if let Ok(album) = resp.json::<TidalAlbum>().await {
                        return Ok(album);
                    }
                }
            }
        }

        Err(anyhow!(
            "Failed to fetch Tidal album metadata for album ID: {}",
            album_id
        ))
    }

    /// Search for a track by metadata (artist + title) with candidate scoring for smart studio origin
    pub async fn search_by_metadata(
        &self,
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
    ) -> Result<TidalTrack> {
        self.search_by_metadata_with_studio_option(
            track_name,
            artist_name,
            expected_duration_sec,
            true,
        )
        .await
    }

    /// Raw catalogue hits for `query` (a title, an artist or an ISRC). Choosing
    /// among them is the caller's identity and edition gate (#664).
    pub async fn search_candidates(&self, query: &str) -> Result<Vec<TidalTrack>> {
        self.fetch_search_candidates(query).await
    }

    /// Fetch raw search candidates for a metadata query: official API (client
    /// and user tokens) first, then the proxy cascade. Shared by the scored and
    /// the strict matchers.
    async fn fetch_search_candidates(&self, query: &str) -> Result<Vec<TidalTrack>> {
        let client_creds_token = self.get_access_token().await.ok();
        let user_tok = match self.check_auth_status(None).await {
            TidalAuthStatus::UserToken(t) => Some(t),
            _ => None,
        };

        let search_tokens = match (client_creds_token, user_tok) {
            (Some(cc), Some(ut)) => vec![cc, ut],
            (Some(cc), None) => vec![cc],
            (None, Some(ut)) => vec![ut],
            (None, None) => return Err(anyhow!("Tidal authentication required for search")),
        };

        let mut candidate_tracks: Vec<TidalTrack> = Vec::new();
        let country = self.country_code();

        for token in &search_tokens {
            let official_urls = official_search_urls(query, &country);

            for official_url in &official_urls {
                let sent = syncify_core_domain::account_http::send(
                    syncify_core_domain::account_http::Provider::Tidal,
                    token,
                    self.client
                        .get(official_url)
                        .timeout(Duration::from_secs(5))
                        .header(
                            "User-Agent",
                            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                        ),
                )
                .await;
                // Lo que el portero niega no es «sin resultados».
                if let Err(syncify_core_domain::account_http::SendError::Refused(reason)) = &sent {
                    return Err(anyhow!(reason.clone()));
                }
                if let Ok(response) = sent {
                    if response.status().is_success() {
                        if let Ok(result) = response.json::<TidalSearchResponse>().await {
                            let items = result.into_items();
                            if !items.is_empty() {
                                candidate_tracks = items;
                                break;
                            }
                        }
                    }
                }
            }
            if !candidate_tracks.is_empty() {
                break;
            }
        }

        // 2. If official search yielded no items, cascade through proxy search APIs with 2s timeout
        if candidate_tracks.is_empty() {
            let apis = Self::get_proxy_apis();
            for api in apis {
                let proxy_search_url = format!(
                    "{}/search?query={}&type=tracks",
                    api,
                    urlencoding::encode(query)
                );
                if let Ok(response) = self
                    .client
                    .get(&proxy_search_url)
                    .timeout(Duration::from_secs(2))
                    .header(
                        "User-Agent",
                        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                    )
                    .send()
                    .await
                {
                    if response.status().is_success() {
                        let text = response.text().await.unwrap_or_default();
                        if let Ok(result) = serde_json::from_str::<TidalSearchResponse>(&text) {
                            let items = result.into_items();
                            if !items.is_empty() {
                                candidate_tracks = items;
                                break;
                            }
                        }
                        if let Ok(items) = serde_json::from_str::<Vec<TidalTrack>>(&text) {
                            if !items.is_empty() {
                                candidate_tracks = items;
                                break;
                            }
                        }
                    }
                }
            }
        }

        Ok(candidate_tracks)
    }

    /// Strict metadata acceptance rule: compatible title, compatible artist and a
    /// duration within ±3 s of the real catalog duration. Kept as a free function
    /// so the rule is unit-testable without network access.
    fn strict_metadata_match(
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
        track: &TidalTrack,
    ) -> bool {
        if !title_matches(track_name, &track.title) {
            return false;
        }
        let track_artist_owned = track.artist_name().unwrap_or_default();
        if !artist_matches(artist_name, &track_artist_owned) {
            return false;
        }
        // DT-04 (#526): sin ISRC, un karaoke, tributo, versión acelerada o
        // censurada que no se pidió no se descarga solo.
        let wanted = TrackText {
            title: track_name,
            artist: artist_name,
            ..TrackText::default()
        };
        let candidate = TrackText {
            title: &track.title,
            version: track.version.as_deref(),
            artist: &track_artist_owned,
            album: track.album.as_ref().map(|a| a.title.as_str()),
        };
        if !impostor_markers(wanted, candidate).is_empty() {
            return false;
        }
        expected_duration_sec <= 0 || (track.duration - expected_duration_sec).abs() <= 3
    }

    /// Strict title + artist + duration match that must be UNIQUE (or resolve
    /// same-recording re-releases deterministically by studio-origin score).
    ///
    /// Unlike `search_by_metadata`, it never falls back to an arbitrary first
    /// candidate: a text-only match is only trusted when catalog entries
    /// agree on the normalized title, artist and real catalog duration (±3 s,
    /// so genuine 30 s tracks like "(Archive 76)" stay eligible).
    pub async fn search_by_metadata_strict(
        &self,
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
    ) -> Result<TidalTrack> {
        let query = format!(
            "{} {}",
            strip_artist_role_annotations(artist_name),
            track_name
        );
        let candidate_tracks = self.fetch_search_candidates(&query).await?;

        let mut matches: Vec<TidalTrack> = candidate_tracks
            .into_iter()
            .filter(|track| {
                Self::strict_metadata_match(track_name, artist_name, expected_duration_sec, track)
            })
            .collect();

        if matches.len() == 1 {
            return Ok(matches.remove(0));
        }
        if matches.len() > 1 {
            let norm = |s: &str| {
                clean_title(s)
                    .replace(" & ", " and ")
                    .replace(['(', ')'], "")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let first_norm = norm(&matches[0].title);
            let same_title = matches.iter().all(|m| norm(&m.title) == first_norm);
            if same_title {
                matches.sort_by(|a, b| {
                    let sa = score_tidal_release(a, artist_name);
                    let sb = score_tidal_release(b, artist_name);
                    let da = (a.duration - expected_duration_sec).abs();
                    let db = (b.duration - expected_duration_sec).abs();
                    sb.cmp(&sa).then_with(|| da.cmp(&db))
                });
                return Ok(matches.remove(0));
            }
            return Err(anyhow!(
                "AmbiguousSource: {} competing strict metadata matches on Tidal for '{}' by '{}'",
                matches.len(),
                track_name,
                artist_name
            ));
        }

        Err(anyhow!(
            "No matching track found on Tidal for strict metadata: {} - {}",
            artist_name,
            track_name
        ))
    }

    pub async fn search_by_metadata_with_studio_option(
        &self,
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
        smart_studio_origin: bool,
    ) -> Result<TidalTrack> {
        let query = format!(
            "{} {}",
            strip_artist_role_annotations(artist_name),
            track_name
        );
        let candidate_tracks = self.fetch_search_candidates(&query).await?;

        if candidate_tracks.is_empty() {
            return Err(anyhow!(
                "No matching tracks found on Tidal for: {} - {}",
                artist_name,
                track_name
            ));
        }

        Self::select_metadata_candidate(
            &candidate_tracks,
            track_name,
            artist_name,
            expected_duration_sec,
            smart_studio_origin,
        )
        .ok_or_else(|| {
            anyhow!(
                "No matching track found on Tidal for: {} - {}",
                artist_name,
                track_name
            )
        })
    }

    /// Pure selector: only a hit agreeing on title, artist and duration. There
    /// is no fallback to the first search result (#664, ADR-0003).
    fn select_metadata_candidate(
        candidate_tracks: &[TidalTrack],
        track_name: &str,
        artist_name: &str,
        expected_duration_sec: i32,
        smart_studio_origin: bool,
    ) -> Option<TidalTrack> {
        let mut best_track: Option<TidalTrack> = None;
        let mut best_score: i32 = i32::MIN;

        for track in candidate_tracks {
            if !title_matches(track_name, &track.title) {
                continue;
            }

            let track_artist_owned = track.artist_name().unwrap_or_default();
            let track_artist = track_artist_owned.as_str();
            if !artist_matches(artist_name, track_artist) {
                continue;
            }

            if expected_duration_sec > 0 {
                let duration_diff = (track.duration - expected_duration_sec).abs();
                if duration_diff > 10 {
                    continue;
                }
            }

            if smart_studio_origin {
                let alb_title = track.album.as_ref().map(|a| a.title.as_str()).unwrap_or("");
                let is_hires = track
                    .audio_quality
                    .as_deref()
                    .is_some_and(|q| normalize_audio_quality(q) == "hires");
                let score = score_tidal_candidate(
                    alb_title,
                    track_artist,
                    track_artist,
                    &track.title,
                    "",
                    artist_name,
                    is_hires,
                );
                if score > best_score {
                    best_score = score;
                    best_track = Some(track.clone());
                }
            } else {
                return Some(track.clone());
            }
        }

        if let Some(t) = &best_track {
            info!(
                "[Tidal] Selected studio origin track: '{}' by '{}' (score: {})",
                t.title, artist_name, best_score
            );
        }
        best_track
    }

    pub async fn get_stream_resolution(
        &self,
        track_id: i64,
        quality_opt: Option<&str>,
        user_token_opt: Option<&str>,
        allow_lossy_fallback: bool,
    ) -> Result<TidalStreamResolution> {
        let creds = user_token_opt.map(|tok| TidalGuiCredentials {
            access_token: tok.to_string(),
            refresh_token: None,
            token_expiry: None,
            expires_at: None,
            expires_in: None,
            user_id: None,
            country_code: None,
            client_id: None,
            client_secret: None,
            session_id: None,
        });

        self.get_stream_resolution_with_credentials(
            track_id,
            quality_opt,
            creds.as_ref(),
            allow_lossy_fallback,
        )
        .await
    }

    pub async fn get_stream_resolution_with_credentials(
        &self,
        track_id: i64,
        quality_opt: Option<&str>,
        creds_opt: Option<&TidalGuiCredentials>,
        allow_lossy_fallback: bool,
    ) -> Result<TidalStreamResolution> {
        // S195(a): case-insensitive canonical resolution (queue labels are lowercase:
        // 'hires'|'lossless'|'high'|'any'). Unknown values request MAX available tier.
        let (requested_q, target_quality_param, quality_class_requested) =
            resolve_tidal_quality_request(quality_opt);

        let effective_creds: Option<TidalGuiCredentials> = if creds_opt.is_some() {
            creds_opt.cloned()
        } else if let Some(ref tok) = *self.user_token.read().unwrap_or_else(|p| p.into_inner()) {
            if !tok.trim().is_empty() {
                Some(TidalGuiCredentials {
                    access_token: tok.clone(),
                    refresh_token: None,
                    token_expiry: None,
                    expires_at: None,
                    expires_in: None,
                    user_id: None,
                    country_code: None,
                    client_id: None,
                    client_secret: None,
                    session_id: None,
                })
            } else {
                None
            }
        } else {
            None
        };

        if effective_creds.is_none() && quality_class_requested == QualityClass::Lossless {
            return Err(anyhow!(
                "RequiresAuth: No active Tidal user session available; Lossless playback requires an authenticated Tidal account"
            ));
        }

        let client_id_cow = effective_creds
            .as_ref()
            .map(|c| c.get_client_id())
            .unwrap_or(Cow::Borrowed(&self.client_id));
        let client_id_anon = anonymize_identifier(&client_id_cow);
        let account_id_anon = effective_creds
            .as_ref()
            .and_then(|c| c.user_id.as_ref())
            .map(|u| anonymize_identifier(&u.to_string()))
            .unwrap_or_else(|| "none".to_string());
        let country_code = effective_creds
            .as_ref()
            .and_then(|c| c.country_code.as_deref())
            .unwrap_or("US");

        // 1. Try Official Tidal API endpoints if user credentials / token is present
        if let Some(ref creds) = effective_creds {
            let user_tok = &creds.access_token;
            // S195(a): legacy `streamUrl`/`url` endpoints must receive a value from their
            // classic enum (HI_RES), never the modern HI_RES_LOSSLESS label, or Tidal may
            // silently serve its default lossy tier instead of erroring.
            // A CD-tier request additionally gets one `HI_RES` escalation attempt on the
            // modern endpoint (`quality_attempt_sequence`) so sessions that cap the
            // classic LOSSLESS tier at AAC still reach the real FLAC asset.
            let mut official_attempts: Vec<(&str, String)> = Vec::new();
            for endpoint_name in ["playbackinfopostpaywall", "streamUrl", "url"] {
                for quality_param in quality_attempt_sequence(endpoint_name, target_quality_param) {
                    official_attempts.push((endpoint_name, quality_param));
                }
            }

            let mut last_auth_error: Option<String> = None;
            let mut asset_unavailable = false;
            let mut best_resolution: Option<TidalStreamResolution> = None;
            let mut downgrade_error: Option<String> = None;

            for (endpoint_name, attempt_param) in official_attempts {
                let official_url =
                    official_endpoint_url(endpoint_name, track_id, &attempt_param, country_code);
                // OAuth always travels in `Authorization: Bearer`. The session
                // id travels in `X-Tidal-SessionId` ONLY when a real one was
                // resolved from `/v1/sessions`; never fall back to the token.
                let mut request = self.client.get(official_url).header(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                );
                if let Some(session_id) = tidal_session_header_value(creds) {
                    request = request.header("X-Tidal-SessionId", session_id);
                }

                match syncify_core_domain::account_http::send(
                    syncify_core_domain::account_http::Provider::Tidal,
                    user_tok,
                    request,
                )
                .await
                {
                    Ok(resp) => {
                        let status = resp.status();
                        let text = resp.text().await.unwrap_or_default();

                        if status.is_success() {
                            let parsed = match parse_tidal_playback_manifest(&text, &attempt_param)
                            {
                                Ok(parsed) => Some(parsed),
                                Err(e) => {
                                    // #493: a 2xx whose manifest cannot be read used to
                                    // vanish without a trace.
                                    warn!(
                                        account_id_anon = %account_id_anon,
                                        provider = "tidal",
                                        track_id = track_id,
                                        region = %country_code,
                                        endpoint = endpoint_name,
                                        http_status = status.as_u16(),
                                        audio_quality = attempt_param.as_str(),
                                        error = %e,
                                        "[Tidal] Official stream endpoint answered but its manifest is unusable"
                                    );
                                    None
                                }
                            };
                            if let Some(parsed) = parsed {
                                let obtained_q = if parsed.quality_class == QualityClass::Lossy {
                                    "320"
                                } else if parsed.format_id_obtained == "HI_RES_LOSSLESS" {
                                    "24-192"
                                } else {
                                    "16-44"
                                };
                                let is_fallback = obtained_q != requested_q;

                                info!(
                                    account_id_anon = %account_id_anon,
                                    provider = "tidal",
                                    track_id = track_id,
                                    region = %country_code,
                                    requested_quality = requested_q,
                                    client_id_anon = %client_id_anon,
                                    endpoint = endpoint_name,
                                    http_status = status.as_u16(),
                                    audio_quality = attempt_param.as_str(),
                                    format_obtained = %parsed.format_id_obtained,
                                    codec_obtained = %parsed.codec,
                                    final_extension = %parsed.extension,
                                    manifest_mime_type = %parsed.mime_type.as_deref().unwrap_or("direct"),
                                    final_error_classification = "None",
                                    "[Tidal] Stream URL resolved successfully via Official Tidal API"
                                );

                                let candidate = TidalStreamResolution {
                                    url: parsed.stream_url,
                                    source: StreamSourceType::TidalOfficial,
                                    source_name: "Tidal Official API".to_string(),
                                    requested_quality: requested_q.to_string(),
                                    obtained_quality: obtained_q.to_string(),
                                    format_id_requested: attempt_param.clone(),
                                    format_id_obtained: parsed.format_id_obtained,
                                    quality_class_requested,
                                    quality_class_obtained: parsed.quality_class,
                                    codec: parsed.codec,
                                    container: parsed.container,
                                    extension: parsed.extension,
                                    bit_depth: parsed.bit_depth,
                                    sample_rate: parsed.sample_rate,
                                    is_fallback,
                                };

                                if candidate.quality_class_obtained == quality_class_requested {
                                    // Nothing later in the list can beat an answer that
                                    // already matches what was asked for.
                                    return Ok(candidate);
                                }

                                // A candidate the policy rejects is not a candidate: keep
                                // the reason so the caller gets the quality error instead
                                // of "source unavailable", but keep walking the list —
                                // a later endpoint can still serve lossless for this track.
                                match QualityPolicy::evaluate_downgrade(
                                    quality_class_requested,
                                    candidate.quality_class_obtained,
                                    &candidate.codec,
                                    allow_lossy_fallback,
                                ) {
                                    Ok(()) => {
                                        best_resolution = Some(prefer_best_resolution(
                                            best_resolution,
                                            candidate,
                                        ));
                                    }
                                    Err(reason) => {
                                        if downgrade_error.is_none() {
                                            downgrade_error = Some(reason);
                                        }
                                    }
                                }
                            }
                        } else {
                            let asset_not_ready = is_asset_not_ready(&text);
                            let is_401 = status.as_u16() == 401 && !asset_not_ready;
                            let substatus = if text.contains("11002") {
                                Some("11002".to_string())
                            } else if text.contains("11003") {
                                Some("11003".to_string())
                            } else {
                                None
                            };

                            let classification = if is_401 {
                                "PlaybackUnauthorized"
                            } else if asset_not_ready {
                                ASSET_NOT_READY
                            } else {
                                "SourceUnavailable"
                            };

                            warn!(
                                account_id_anon = %account_id_anon,
                                provider = "tidal",
                                track_id = track_id,
                                region = %country_code,
                                requested_quality = requested_q,
                                client_id_anon = %client_id_anon,
                                endpoint = endpoint_name,
                                http_status = status.as_u16(),
                                audio_quality = attempt_param.as_str(),
                                manifest_mime_type = "none",
                                final_error_classification = classification,
                                "[Tidal] Official stream endpoint failed"
                            );

                            asset_unavailable |= asset_not_ready;
                            if is_401 {
                                last_auth_error = Some(format!(
                                    "PlaybackUnauthorized: HTTP 401 on {} (subStatus: {:?}): {}",
                                    endpoint_name,
                                    substatus,
                                    text.chars().take(150).collect::<String>()
                                ));
                                // Do NOT break: a 401 on one endpoint is not a
                                // verdict on the others. The next endpoint may
                                // still serve lossless with the same session.
                                continue;
                            }
                        }
                    }
                    Err(syncify_core_domain::account_http::SendError::Refused(reason)) => {
                        return Err(anyhow!(reason));
                    }
                    Err(e) => {
                        warn!(
                            account_id_anon = %account_id_anon,
                            provider = "tidal",
                            track_id = track_id,
                            region = %country_code,
                            requested_quality = requested_q,
                            client_id_anon = %client_id_anon,
                            endpoint = endpoint_name,
                            http_status = 0,
                            audio_quality = attempt_param.as_str(),
                            manifest_mime_type = "none",
                            final_error_classification = "NetworkError",
                            "[Tidal] Network error requesting official stream: {}", e
                        );
                    }
                }
            }

            if let Some(best) = best_resolution {
                info!(
                    account_id_anon = %account_id_anon,
                    provider = "tidal",
                    track_id = track_id,
                    region = %country_code,
                    requested_quality = requested_q,
                    audio_quality = target_quality_param,
                    obtained_quality = %best.obtained_quality,
                    codec_obtained = %best.codec,
                    final_extension = %best.extension,
                    final_error_classification = "None",
                    "[Tidal] Endpoint cascade exhausted; keeping the best resolution it offered"
                );
                return Ok(best);
            }

            // Only an accepted session gets this answer, so it outranks a 401
            // from another endpoint. No track id or status here: the message
            // is classified by its text.
            if asset_unavailable && downgrade_error.is_none() {
                return Err(anyhow!(
                    "{}: Tidal lists this track but it is not available for playback (subStatus 4005)",
                    ASSET_NOT_READY
                ));
            }
            if let Some(err_msg) = select_playback_failure(last_auth_error, downgrade_error) {
                return Err(anyhow!("{}", err_msg));
            }
            return Err(anyhow!(
                "SourceUnavailable: Official Tidal playback endpoints failed to return a valid stream URL for track_id {}",
                track_id
            ));
        }

        // 2. Cascade through Proxy APIs (only for non-authenticated / lossy public access)
        let apis = Self::get_proxy_apis();
        if apis.is_empty() {
            return Err(anyhow!("RequiresAuth: No active Tidal user session available and proxy cascade list is empty"));
        }

        debug!(
            "[Tidal] Resolving stream URL via proxy cascade for track_id {} (requested: {})",
            track_id, requested_q
        );

        let mut best_resolution: Option<TidalStreamResolution> = None;
        let mut downgrade_error: Option<String> = None;

        for api in &apis {
            let domain = api.replace("https://", "");
            let url = format!(
                "{}/track/{}?quality={}",
                api, track_id, target_quality_param
            );

            let result = self
                .client
                .get(&url)
                .timeout(Duration::from_secs(4))
                .header(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                )
                .send()
                .await;

            match result {
                Ok(resp) => {
                    let status = resp.status();
                    if !status.is_success() {
                        debug!("[Tidal] Proxy API {} returned HTTP status {}", api, status);
                        continue;
                    }

                    let text = resp.text().await.unwrap_or_default();
                    let trimmed = text.trim();

                    if trimmed.is_empty()
                        || trimmed.starts_with("<!DOCTYPE")
                        || trimmed.starts_with("<html")
                        || trimmed.contains("\"status\":4")
                        || trimmed.contains("\"status\":5")
                        || trimmed.contains("\"userMessage\"")
                    {
                        debug!(
                            "[Tidal] Proxy API {} returned invalid/error response body",
                            api
                        );
                        continue;
                    }

                    let mut resolved_url: Option<String> = None;
                    if let Ok(manifest) = serde_json::from_str::<BTSManifest>(trimmed) {
                        if !manifest.urls.is_empty() {
                            resolved_url = Some(manifest.urls[0].clone());
                        }
                    }

                    if resolved_url.is_none() {
                        if let Ok(direct) = serde_json::from_str::<DirectUrl>(trimmed) {
                            if !direct.url.trim().is_empty() {
                                resolved_url = Some(direct.url.trim().to_string());
                            }
                        }
                    }

                    if resolved_url.is_none()
                        && (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
                    {
                        resolved_url = Some(trimmed.to_string());
                    }

                    if let Some(stream_url) = resolved_url {
                        let is_mp3 = target_quality_param == "HIGH" || stream_url.contains(".mp3");
                        let is_m4a = stream_url.contains(".m4a") || stream_url.contains(".mp4");
                        let final_codec = if is_mp3 {
                            "MP3".to_string()
                        } else if is_m4a {
                            "AAC".to_string()
                        } else {
                            "FLAC".to_string()
                        };

                        let quality_class_obtained = if final_codec == "FLAC" {
                            QualityClass::Lossless
                        } else {
                            QualityClass::Lossy
                        };

                        if quality_class_obtained == quality_class_requested {
                            debug!(
                                "[Tidal] Proxy API {} served the requested class; stopping the cascade",
                                domain
                            );
                        }

                        let container = if final_codec == "AAC" {
                            "M4A".to_string()
                        } else if final_codec == "MP3" {
                            "MP3".to_string()
                        } else {
                            "FLAC".to_string()
                        };

                        let extension = if final_codec == "AAC" {
                            "m4a".to_string()
                        } else if final_codec == "MP3" {
                            "mp3".to_string()
                        } else {
                            "flac".to_string()
                        };

                        let obtained_q = if quality_class_obtained == QualityClass::Lossy {
                            "320"
                        } else if target_quality_param == "HI_RES_LOSSLESS" {
                            "24-192"
                        } else {
                            "16-44"
                        };
                        let is_fallback = obtained_q != requested_q;

                        let candidate = TidalStreamResolution {
                            url: stream_url,
                            source: StreamSourceType::TidalProxy(domain.clone()),
                            source_name: format!("Tidal Proxy ({})", domain),
                            requested_quality: requested_q.to_string(),
                            obtained_quality: obtained_q.to_string(),
                            format_id_requested: target_quality_param.to_string(),
                            format_id_obtained: target_quality_param.to_string(),
                            quality_class_requested,
                            quality_class_obtained,
                            codec: final_codec,
                            container,
                            extension,
                            bit_depth: if quality_class_obtained == QualityClass::Lossy {
                                16
                            } else if target_quality_param == "HI_RES_LOSSLESS" {
                                24
                            } else {
                                16
                            },
                            sample_rate: if quality_class_obtained == QualityClass::Lossy {
                                44100.0
                            } else if target_quality_param == "HI_RES_LOSSLESS" {
                                96000.0
                            } else {
                                44100.0
                            },
                            is_fallback,
                        };

                        info!(
                            "[Tidal] Stream URL resolved via TidalProxy ({}) — {} ({})",
                            domain, candidate.codec, candidate.extension
                        );

                        // Same rule as the official cascade: keep the best class on offer
                        // and only reject the track once the list is exhausted.
                        if candidate.quality_class_obtained == quality_class_requested {
                            return Ok(candidate);
                        }
                        match QualityPolicy::evaluate_downgrade(
                            quality_class_requested,
                            candidate.quality_class_obtained,
                            &candidate.codec,
                            allow_lossy_fallback,
                        ) {
                            Ok(()) => {
                                best_resolution =
                                    Some(prefer_best_resolution(best_resolution, candidate));
                            }
                            Err(reason) => {
                                if downgrade_error.is_none() {
                                    downgrade_error = Some(reason);
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    debug!("[Tidal] Connection error to proxy API {}: {}", api, e);
                }
            }
        }

        if let Some(best) = best_resolution {
            return Ok(best);
        }
        if let Some(reason) = downgrade_error {
            return Err(anyhow!("{}", reason));
        }

        Err(anyhow!(
            "Failed to obtain stream URL for Tidal track ID {} from official & proxy APIs",
            track_id
        ))
    }

    /// Download stream audio payload to disk with strict chunk & format header validation
    pub async fn download_audio_payload(
        &self,
        stream_url: &str,
        output_path: &Path,
    ) -> Result<u64> {
        self.download_audio_payload_with_progress(stream_url, output_path, |_, _, _| {})
            .await
    }

    /// [`Self::download_audio_payload_with_progress`] that survives expired
    /// signed URLs: on a 403 of a DASH segment it asks `refresh` for a new
    /// manifest and tries once more, so a single account is not left without
    /// a retry (#581).
    pub async fn download_audio_payload_refreshing_manifest<P, R, F>(
        &self,
        stream_url: &str,
        output_path: &Path,
        progress_callback: P,
        refresh: R,
    ) -> Result<u64>
    where
        P: Fn(u32, u32, u64) + Send + Sync + 'static,
        R: FnOnce() -> F,
        F: std::future::Future<Output = Result<String>>,
    {
        let progress = std::sync::Arc::new(progress_callback);
        let first = progress.clone();
        let error = match self
            .download_audio_payload_with_progress(stream_url, output_path, move |s, t, b| {
                first(s, t, b)
            })
            .await
        {
            Ok(bytes) => return Ok(bytes),
            Err(error) => error,
        };
        let message = error.to_string();
        if !(message.contains("SegmentDownloadFailed") && message.contains("HTTP 403")) {
            return Err(error);
        }
        warn!("[Tidal DASH] Segment refused with 403; requesting a fresh manifest once");
        let fresh = refresh()
            .await
            .map_err(|e| anyhow!("{message}; no fresh manifest: {e}"))?;
        self.download_audio_payload_with_progress(&fresh, output_path, move |s, t, b| {
            progress(s, t, b)
        })
        .await
    }

    /// Download stream audio payload with per-segment progress reporting and strict error classification
    pub async fn download_audio_payload_with_progress<P>(
        &self,
        stream_url: &str,
        output_path: &Path,
        progress_callback: P,
    ) -> Result<u64>
    where
        P: Fn(u32, u32, u64) + Send + Sync + 'static,
    {
        // #891: lo que se limita es el silencio, no la duración. Con un tope total
        // de 180 s una pista larga o un enlace lento fallaba aunque avanzara. En
        // DASH cada segmento lleva ya su propio límite.
        const STALL_TIMEOUT: Duration = Duration::from_secs(30);
        // Sustituye al límite de 30 s del cliente, pensado para llamadas a la API.
        const DIRECT_REQUEST_CEILING: Duration = Duration::from_secs(6 * 60 * 60);
        const SEGMENT_TIMEOUT: Duration = Duration::from_secs(15);
        const MAX_SEGMENT_RETRIES: usize = 3;

        let temp_file_path = output_path.with_extension("stream.tmp");
        if let Some(parent) = temp_file_path.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }

        let mut downloaded: u64 = 0;

        if stream_url.starts_with("DASH_MANIFEST|") {
            let parts: Vec<&str> = stream_url.split('|').collect();
            if parts.len() != 4 {
                return Err(anyhow!("Invalid DASH manifest stream URL spec"));
            }
            let init_url = parts[1];
            let media_template = parts[2];
            // DLX-04: parse estricto, sin `unwrap_or(1)`. Un recuento
            // malformado o cero truncaría silenciosamente la descarga a un
            // único segmento; el fichero saldría incompleto y la cabecera
            // del init (ftyp) no lo delataría.
            let total_segments: u32 = parts[3].parse().map_err(|_| {
                anyhow!(
                    "InvalidDashSpec: DASH segment count {:?} is not a valid u32",
                    parts[3]
                )
            })?;
            if total_segments == 0 {
                return Err(anyhow!(
                    "InvalidDashSpec: DASH manifest declares 0 media segments"
                ));
            }

            if total_segments > MAX_DASH_SEGMENTS {
                return Err(anyhow!(
                        "ManifestSegmentLimitExceeded: DASH manifest declares {} segments exceeding safety limit of {}",
                        total_segments,
                        MAX_DASH_SEGMENTS
                    ));
            }

            // SSRF guard: validate init and first media segment URLs before
            // creating temporary files or opening any TCP connection.
            if let Err(err) = validate_outbound_url(init_url, self.url_policy).await {
                warn!(
                    url = %redact_url_queries(init_url),
                    error = %err,
                    "[Tidal DASH] Rejected unsafe init_url"
                );
                return Err(anyhow!(
                    "UnsafeStreamUrl: rejected DASH init URL ({}): {}",
                    redact_url_queries(init_url),
                    err
                ));
            }
            let first_seg_url = media_template.replace("$Number$", "1");
            if let Err(err) = validate_outbound_url(&first_seg_url, self.url_policy).await {
                warn!(
                    url = %redact_url_queries(&first_seg_url),
                    error = %err,
                    "[Tidal DASH] Rejected unsafe media segment URL"
                );
                return Err(anyhow!(
                    "UnsafeStreamUrl: rejected DASH segment URL ({}): {}",
                    redact_url_queries(&first_seg_url),
                    err
                ));
            }

            info!(
                total_segments = total_segments,
                "[Tidal DASH] Starting DASH MPD stream download"
            );
            let mut file = File::create(&temp_file_path).await?;

            // DLX-04: libro de consumo en orden. Cada segmento consumido
            // se anota por su índice (0 = init); antes de validar se
            // comprueba que 0..=N están todos y en orden, sin saltos ni
            // repetidos. Un bucle que pida fuera de orden o se salte un
            // segmento no puede promocionar el fichero.
            let mut consumed: Vec<u32> = Vec::with_capacity(total_segments as usize + 1);

            // 1. Download Init Segment with retries
            let mut init_downloaded = false;
            let mut last_init_err = String::new();
            for attempt in 1..=MAX_SEGMENT_RETRIES {
                let init_start = Instant::now();
                let init_res = tokio::time::timeout(SEGMENT_TIMEOUT, async {
                    let resp = self.client.get(init_url).send().await?;
                    let status = resp.status();
                    if !status.is_success() {
                        return Err(anyhow!("HTTP {}", status));
                    }
                    let bytes = resp.bytes().await?;
                    Ok((status, bytes))
                })
                .await;

                match init_res {
                    Ok(Ok((status, bytes))) => {
                        let seg_bytes_len = bytes.len();
                        file.write_all(&bytes).await?;
                        downloaded += seg_bytes_len as u64;
                        info!(
                            segment_idx = 0,
                            total_segments = total_segments,
                            http_status = status.as_u16(),
                            bytes = seg_bytes_len,
                            elapsed_ms = init_start.elapsed().as_millis(),
                            retries = attempt - 1,
                            "[Tidal DASH] Init segment downloaded successfully"
                        );
                        progress_callback(0, total_segments, downloaded);
                        consumed.push(0);
                        init_downloaded = true;
                        break;
                    }
                    Ok(Err(e)) => {
                        last_init_err = format!("Attempt {}: {}", attempt, e);
                        warn!(
                            segment_idx = 0,
                            attempt = attempt,
                            error = %e,
                            "[Tidal DASH] Init segment attempt failed; retrying"
                        );
                    }
                    Err(_) => {
                        last_init_err =
                            format!("Attempt {}: timed out after {:?}", attempt, SEGMENT_TIMEOUT);
                        warn!(
                            segment_idx = 0,
                            attempt = attempt,
                            "[Tidal DASH] Init segment attempt timed out; retrying"
                        );
                    }
                }

                if attempt < MAX_SEGMENT_RETRIES {
                    tokio::time::sleep(Duration::from_millis(500 * attempt as u64)).await;
                }
            }

            if !init_downloaded {
                let _ = tokio::fs::remove_file(&temp_file_path).await;
                return Err(anyhow!(
                    "SegmentDownloadFailed: DASH init segment download failed after {} retries: {}",
                    MAX_SEGMENT_RETRIES,
                    last_init_err
                ));
            }

            // 2. Download Media Segments with structured logging & retries
            if total_segments > MAX_DASH_SEGMENTS {
                let _ = tokio::fs::remove_file(&temp_file_path).await;
                return Err(anyhow!(
                        "ManifestSegmentLimitExceeded: DASH manifest declares {} segments exceeding safety limit of {}",
                        total_segments,
                        MAX_DASH_SEGMENTS
                    ));
            }
            for seg_num in 1..=total_segments {
                let seg_url = media_template.replace("$Number$", &seg_num.to_string());
                if let Err(err) = validate_outbound_url(&seg_url, self.url_policy).await {
                    let _ = tokio::fs::remove_file(&temp_file_path).await;
                    warn!(
                        segment_idx = seg_num,
                        url = %redact_url_queries(&seg_url),
                        error = %err,
                        "[Tidal DASH] Rejected unsafe segment URL"
                    );
                    return Err(anyhow!(
                        "UnsafeStreamUrl: rejected DASH segment {} URL ({}): {}",
                        seg_num,
                        redact_url_queries(&seg_url),
                        err
                    ));
                }
                let mut seg_success = false;
                let mut last_seg_err = String::new();

                for attempt in 1..=MAX_SEGMENT_RETRIES {
                    let seg_start = Instant::now();
                    let seg_res = tokio::time::timeout(SEGMENT_TIMEOUT, async {
                        let resp = self.client.get(&seg_url).send().await?;
                        let status = resp.status();
                        if !status.is_success() {
                            return Err(anyhow!("HTTP {}", status));
                        }
                        let bytes = resp.bytes().await?;
                        Ok((status, bytes))
                    })
                    .await;

                    match seg_res {
                        Ok(Ok((status, bytes))) => {
                            let seg_bytes_len = bytes.len();
                            file.write_all(&bytes).await?;
                            downloaded += seg_bytes_len as u64;
                            info!(
                                segment_idx = seg_num,
                                total_segments = total_segments,
                                http_status = status.as_u16(),
                                bytes = seg_bytes_len,
                                elapsed_ms = seg_start.elapsed().as_millis(),
                                retries = attempt - 1,
                                "[Tidal DASH] Segment downloaded successfully"
                            );
                            progress_callback(seg_num, total_segments, downloaded);
                            consumed.push(seg_num);
                            seg_success = true;
                            break;
                        }
                        Ok(Err(e)) => {
                            last_seg_err = format!("Attempt {}: {}", attempt, e);
                            warn!(
                                segment_idx = seg_num,
                                attempt = attempt,
                                error = %e,
                                "[Tidal DASH] Segment attempt failed; retrying"
                            );
                        }
                        Err(_) => {
                            last_seg_err = format!(
                                "Attempt {}: timed out after {:?}",
                                attempt, SEGMENT_TIMEOUT
                            );
                            warn!(
                                segment_idx = seg_num,
                                attempt = attempt,
                                "[Tidal DASH] Segment attempt timed out; retrying"
                            );
                        }
                    }

                    if attempt < MAX_SEGMENT_RETRIES {
                        tokio::time::sleep(Duration::from_millis(500 * attempt as u64)).await;
                    }
                }

                if !seg_success {
                    let _ = tokio::fs::remove_file(&temp_file_path).await;
                    return Err(anyhow!(
                        "SegmentDownloadFailed: segment {}/{} failed after {} retries: {}",
                        seg_num,
                        total_segments,
                        MAX_SEGMENT_RETRIES,
                        last_seg_err
                    ));
                }
            }

            // DLX-04: sin saltos. El libro debe contener exactamente
            // 0..=N en orden estricto antes de cerrar y validar.
            let esperado: Vec<u32> = (0..=total_segments).collect();
            if consumed != esperado {
                let _ = tokio::fs::remove_file(&temp_file_path).await;
                return Err(anyhow!(
                    "SegmentSequenceGap: DASH consumed segments {:?} do not match expected 0..={}",
                    consumed,
                    total_segments
                ));
            }

            file.flush().await?;
            drop(file);
        } else {
            if let Err(err) = validate_outbound_url(stream_url, self.url_policy).await {
                warn!(
                    url = %redact_url_queries(stream_url),
                    error = %err,
                    "[Tidal] Rejected unsafe direct stream URL"
                );
                return Err(anyhow!(
                    "UnsafeStreamUrl: rejected stream URL ({}): {}",
                    redact_url_queries(stream_url),
                    err
                ));
            }

            // The client-wide 30s timeout is sized for API calls, not for
            // a payload transfer. A direct (non-DASH) stream — AAC 320 or
            // a single-file FLAC — routinely takes longer, and the client
            // timeout aborts the body mid-transfer as "error decoding
            // response body". Override it per request and retry the whole
            // transfer instead of failing the track.
            let mut last_direct_err = String::new();
            let mut direct_downloaded = false;
            for attempt in 1..=MAX_SEGMENT_RETRIES {
                let direct_start = Instant::now();
                let attempt_result: Result<()> = async {
                    downloaded = 0;
                    let mut file = File::create(&temp_file_path).await?;
                    let request = self
                        .client
                        .get(stream_url)
                        .timeout(DIRECT_REQUEST_CEILING)
                        .send();
                    let mut resp = unless_stalled(STALL_TIMEOUT, request).await?;
                    if !resp.status().is_success() {
                        return Err(anyhow!(
                            "Tidal stream download failed: HTTP {}",
                            resp.status()
                        ));
                    }

                    while let Some(chunk) = unless_stalled(STALL_TIMEOUT, resp.chunk()).await? {
                        file.write_all(&chunk).await?;
                        downloaded += chunk.len() as u64;
                        progress_callback(1, 1, downloaded);
                    }

                    file.flush().await?;
                    Ok(())
                }
                .await;

                match attempt_result {
                    Ok(()) => {
                        direct_downloaded = true;
                        info!(
                            bytes = downloaded,
                            elapsed_ms = direct_start.elapsed().as_millis(),
                            retries = attempt - 1,
                            "[Tidal] Direct stream download completed"
                        );
                        break;
                    }
                    Err(e) => {
                        last_direct_err = format!("Attempt {}: {}", attempt, e);
                        warn!(
                            attempt = attempt,
                            error = %e,
                            "[Tidal] Direct stream download attempt failed; retrying"
                        );
                    }
                }

                if attempt < MAX_SEGMENT_RETRIES {
                    tokio::time::sleep(Duration::from_millis(500 * attempt as u64)).await;
                }
            }

            if !direct_downloaded {
                let _ = tokio::fs::remove_file(&temp_file_path).await;
                return Err(anyhow!(
                    "Tidal stream download failed after {} retries: {}",
                    MAX_SEGMENT_RETRIES,
                    last_direct_err
                ));
            }
        }

        // DLX-04: el payload se valida sólo completo. La longitud en
        // disco debe coincidir con los bytes consumidos antes de leer
        // cabecera, remuxear o promocionar: un fichero truncado o
        // parcialmente escrito no llega a validarse.
        let on_disk_len = tokio::fs::metadata(&temp_file_path).await?.len();
        if on_disk_len != downloaded {
            let _ = tokio::fs::remove_file(&temp_file_path).await;
            return Err(anyhow!(
                "PayloadIncomplete: staged payload has {} bytes on disk but {} bytes were consumed",
                on_disk_len,
                downloaded
            ));
        }

        if downloaded == 0 {
            let _ = tokio::fs::remove_file(&temp_file_path).await;
            return Err(anyhow!(
                "ValidationFailed: Tidal downloaded file payload is zero bytes"
            ));
        }

        let (header_bytes, bytes_read) = match read_audio_header_bounded(&temp_file_path).await {
            Ok(res) => res,
            Err(e) => {
                let _ = tokio::fs::remove_file(&temp_file_path).await;
                return Err(anyhow!(
                    "ValidationFailed: Cannot read downloaded file header: {}",
                    e
                ));
            }
        };

        let valid_header = &header_bytes[..bytes_read];
        let ext_str = output_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");

        if let Err(e) = validate_audio_header_magic(valid_header, ext_str) {
            let _ = tokio::fs::remove_file(&temp_file_path).await;
            return Err(e);
        }

        let is_flac_path = ext_str == "flac";
        let is_isobmff = AudioByteValidator::is_isobmff_container(valid_header);
        if is_flac_path && is_isobmff {
            // Remux en Rust puro (sin ffmpeg): copia los frames FLAC del
            // ISOBMFF fragmentado a un FLAC nativo con su STREAMINFO real.
            info!("[Tidal] Remuxing ISOBMFF FLAC container to native FLAC (pure Rust)...");
            let native_temp_path = output_path.with_extension("native.tmp");
            match syncify_fmp4_flac::convert_fmp4_to_flac(&temp_file_path, &native_temp_path) {
                Ok(samples) => {
                    let (native_header, native_read) = read_audio_header_bounded(&native_temp_path)
                        .await
                        .unwrap_or(([0u8; AUDIO_HEADER_PROBE_SIZE], 0));
                    if !AudioByteValidator::is_flac_magic(&native_header[..native_read]) {
                        let _ = tokio::fs::remove_file(&native_temp_path).await;
                        let _ = tokio::fs::remove_file(&temp_file_path).await;
                        return Err(anyhow!("RemuxError: el FLAC nativo no lleva cabecera fLaC"));
                    }
                    let _ = tokio::fs::remove_file(&temp_file_path).await;
                    tokio::fs::rename(&native_temp_path, output_path).await?;
                    let final_len = tokio::fs::metadata(output_path)
                        .await
                        .map(|m| m.len())
                        .unwrap_or(downloaded);
                    info!(
                        samples = samples,
                        "[Tidal] Remuxed & saved native FLAC payload: {} bytes -> {}",
                        final_len,
                        output_path.display()
                    );
                    return Ok(final_len);
                }
                Err(e) => {
                    let _ = tokio::fs::remove_file(&temp_file_path).await;
                    let _ = tokio::fs::remove_file(&native_temp_path).await;
                    return Err(anyhow!("RemuxError: {}", e));
                }
            }
        }

        tokio::fs::rename(&temp_file_path, output_path).await?;
        info!(
            "[Tidal] Verified & saved audio payload: {} bytes -> {}",
            downloaded,
            output_path.display()
        );

        Ok(downloaded)
    }

    pub async fn get_download_url(&self, track_id: i64) -> Result<String> {
        let res = self
            .get_stream_resolution(track_id, None, None, true)
            .await?;
        Ok(res.url)
    }
}

/// Maximum buffer size used for bounded audio magic header inspection (O(1) memory).
pub const AUDIO_HEADER_PROBE_SIZE: usize = 64;

/// Reads up to `AUDIO_HEADER_PROBE_SIZE` (64 bytes) from the beginning of a file
/// without loading the entire payload into RAM (O(1) memory bound preventing OOM DoS).
pub async fn read_audio_header_bounded(
    path: &Path,
) -> Result<([u8; AUDIO_HEADER_PROBE_SIZE], usize)> {
    let mut file = File::open(path).await?;
    let mut buf = [0u8; AUDIO_HEADER_PROBE_SIZE];
    let n = file.read(&mut buf).await?;
    Ok((buf, n))
}

/// Validates audio magic header from a bounded buffer against the target container extension.
/// Ensures the inspected buffer has valid magic bytes without requiring full file allocation.
pub fn validate_audio_header_magic(header_bytes: &[u8], ext_str: &str) -> Result<()> {
    if header_bytes.len() < 4 {
        return Err(anyhow!(
            "ValidationFailed: Downloaded file is too small to contain valid audio headers"
        ));
    }

    let is_flac_path = ext_str == "flac";
    let is_mp3_path = ext_str == "mp3";
    let is_m4a_path = ext_str == "m4a" || ext_str == "mp4";

    if is_flac_path
        && !AudioByteValidator::is_flac_magic(header_bytes)
        && !AudioByteValidator::is_isobmff_container(header_bytes)
    {
        return Err(anyhow!("ValidationFailed: Downloaded file fails FLAC magic header verification ('fLaC' or ISOBMFF expected)"));
    }

    if is_mp3_path && !AudioByteValidator::is_mp3_magic(header_bytes) {
        return Err(anyhow!(
            "ValidationFailed: Downloaded file fails MP3 frame header verification"
        ));
    }

    if is_m4a_path && !AudioByteValidator::is_m4a_magic(header_bytes) {
        return Err(anyhow!("ValidationFailed: Downloaded file fails MP4/AAC magic header verification ('ftyp' expected)"));
    }

    Ok(())
}

impl Default for TidalDownloader {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #664: a search whose hits are all something else selects nothing.
    #[test]
    fn metadata_selection_never_falls_back_to_the_first_hit() {
        let hit = |id: i64, title: &str| -> TidalTrack {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "title": title,
                "duration": 203,
                "artist": {"id": 9, "name": "Goldfrapp"}
            }))
            .expect("track fixture")
        };
        for studio in [true, false] {
            let pick = |tracks: &[TidalTrack]| {
                TidalDownloader::select_metadata_candidate(
                    tracks,
                    "Number 1",
                    "Goldfrapp",
                    203,
                    studio,
                )
                .map(|t| t.id)
            };
            assert_eq!(pick(&[hit(1, "Strict Machine")]), None);
            assert_eq!(
                pick(&[hit(1, "Strict Machine"), hit(2, "Number 1")]),
                Some(2)
            );
        }
    }

    use std::sync::Arc;

    #[test]
    fn test_anonymize_identifier_is_utf8_safe() {
        assert_eq!(anonymize_identifier("abcdef123"), "abc...123");
        // Identificador multi-byte: el corte por bytes panicaba.
        assert_eq!(anonymize_identifier("токен1234"), "ток...234");
        assert_eq!(anonymize_identifier("キラキラネーム"), "キラキ...ネーム");
        assert_eq!(anonymize_identifier("abc"), "***");
        assert_eq!(anonymize_identifier("  "), "none");
    }

    /// La búsqueda fijaba `countryCode=US`: una cuenta MX/GB consultaba un
    /// catálogo que no puede reproducir. El país de la cuenta debe llegar a
    /// las dos URLs oficiales.
    #[test]
    fn test_search_urls_use_account_country() {
        let [by_track, by_type] = official_search_urls("JPD731900230", "mx");
        assert!(by_track.contains("countryCode=MX"), "{}", by_track);
        assert!(by_type.contains("countryCode=MX"), "{}", by_type);
        assert!(!by_track.contains("countryCode=US"));
        assert!(!by_type.contains("countryCode=US"));
        // Un país inválido no se cuela en la petición.
        let [fallback, _] = official_search_urls("x", "not-a-country");
        assert!(fallback.contains("countryCode=US"), "{}", fallback);
    }

    #[test]
    fn test_downloader_country_code_defaults_and_overrides() {
        let downloader = TidalDownloader::new();
        assert_eq!(downloader.country_code(), DEFAULT_TIDAL_SEARCH_COUNTRY);

        let downloader = TidalDownloader::new().with_country_code(Some("gb".to_string()));
        assert_eq!(downloader.country_code(), "GB");

        // `None` y basura conservan el mercado por defecto.
        let downloader = TidalDownloader::new().with_country_code(None);
        assert_eq!(downloader.country_code(), DEFAULT_TIDAL_SEARCH_COUNTRY);
        let downloader = TidalDownloader::new().with_country_code(Some("XX1".to_string()));
        assert_eq!(downloader.country_code(), DEFAULT_TIDAL_SEARCH_COUNTRY);
    }

    #[test]
    fn test_select_playback_failure_prefers_real_downgrade_over_noisy_legacy_401() {
        // A 2xx answer from the modern endpoint (an AAC manifest answering a
        // CD-tier request) proves the session is healthy; the 401 from the
        // legacy endpoints is a client-class artifact, not an account verdict
        // (see quality_attempt_sequence). The quality downgrade must win so
        // callers neither flag the account as auth-broken nor mask the real
        // cause behind a misleading 401.
        let chosen = select_playback_failure(
            Some("PlaybackUnauthorized: HTTP 401 on streamUrl".to_string()),
            Some("Quality rejection: requested_lossless_but_received_aac".to_string()),
        );
        assert_eq!(
            chosen.as_deref(),
            Some("Quality rejection: requested_lossless_but_received_aac")
        );

        // A bare auth failure (no endpoint ever answered) is still surfaced.
        let only_auth = select_playback_failure(
            Some("PlaybackUnauthorized: HTTP 401 on streamUrl".to_string()),
            None,
        );
        assert_eq!(
            only_auth.as_deref(),
            Some("PlaybackUnauthorized: HTTP 401 on streamUrl")
        );

        assert_eq!(select_playback_failure(None, None), None);
    }

    #[test]
    fn test_cd_tier_request_escalates_to_hi_res_on_the_modern_endpoint() {
        // HiRes-class sessions answer `audioquality=LOSSLESS` with the AAC
        // fallback while the very same session serves the real FLAC asset for
        // HI_RES: the modern endpoint must get exactly one escalation attempt.
        // #493: the player's tier (HI_RES_LOSSLESS) comes before the retired
        // MQA label; it is the one that reaches FLAC on current sessions.
        assert_eq!(
            quality_attempt_sequence("playbackinfopostpaywall", "LOSSLESS"),
            vec![
                "LOSSLESS".to_string(),
                "HI_RES_LOSSLESS".to_string(),
                "HI_RES".to_string()
            ]
        );
        // The legacy endpoints reject anything above HIGH for those clients;
        // escalating them would only add another noisy 401.
        assert_eq!(
            quality_attempt_sequence("streamUrl", "LOSSLESS"),
            vec!["LOSSLESS".to_string()]
        );
        assert_eq!(
            quality_attempt_sequence("url", "LOSSLESS"),
            vec!["LOSSLESS".to_string()]
        );
        // Lossy targets keep a single attempt.
        assert_eq!(
            quality_attempt_sequence("playbackinfopostpaywall", "HIGH"),
            vec!["HIGH".to_string()]
        );
        // #493: a lossy answer to the hi-res tier retries the CD tier.
        assert_eq!(
            quality_attempt_sequence("playbackinfopostpaywall", "HI_RES_LOSSLESS"),
            vec!["HI_RES_LOSSLESS".to_string(), "LOSSLESS".to_string()]
        );
        assert_eq!(
            quality_attempt_sequence("streamUrl", "HI_RES_LOSSLESS"),
            vec!["HI_RES_LOSSLESS".to_string()]
        );
    }

    #[test]
    fn test_official_endpoint_url_keeps_legacy_enum_mapping() {
        assert_eq!(
            official_endpoint_url("playbackinfopostpaywall", 42, "HI_RES", "MX"),
            "https://api.tidal.com/v1/tracks/42/playbackinfopostpaywall?audioquality=HI_RES&playbackmode=STREAM&assetpresentation=FULL&countryCode=MX"
        );
        // S195(a): the legacy endpoints never receive the modern label.
        assert_eq!(
            official_endpoint_url("streamUrl", 42, "HI_RES_LOSSLESS", "MX"),
            "https://api.tidal.com/v1/tracks/42/streamUrl?soundQuality=HI_RES&countryCode=MX"
        );
        assert_eq!(
            official_endpoint_url("url", 42, "LOSSLESS", "ES"),
            "https://api.tidal.com/v1/tracks/42/url?soundQuality=LOSSLESS&countryCode=ES"
        );
    }

    #[test]
    fn test_gui_credentials_session_id_is_backward_compatible() {
        // Credentials stored before the session_id field existed must still
        // deserialize (serde default) and serialize without the field.
        let legacy = r#"{"access_token":"tok","refresh_token":"ref","token_expiry":1000.0}"#;
        let creds: TidalGuiCredentials =
            serde_json::from_str(legacy).expect("legacy payload must deserialize");
        assert_eq!(creds.session_id, None);

        let serialized = serde_json::to_string(&creds).unwrap();
        assert!(
            !serialized.contains("session_id"),
            "None session_id must not be serialized"
        );

        let with_session = r#"{"access_token":"tok","session_id":"sess-123"}"#;
        let creds: TidalGuiCredentials =
            serde_json::from_str(with_session).expect("session payload must deserialize");
        assert_eq!(creds.session_id.as_deref(), Some("sess-123"));
    }

    #[test]
    fn test_strict_metadata_match_rules() {
        let make = |title: &str, artist: &str, duration: i32| TidalTrack {
            id: 560396903,
            title: title.to_string(),
            version: None,
            isrc: None,
            duration,
            audio_quality: Some("LOSSLESS".to_string()),
            album: None,
            artist: Some(TidalArtist {
                id: None,
                name: artist.to_string(),
            }),
            artists: None,
            track_number: None,
            volume_number: None,
            media_metadata: None,
            bpm: None,
            copyright: None,
            explicit: None,
        };

        // Genuine 30s track (e.g. "(Archive 76)"): accepted against its real
        // catalog duration, not against a fixed preview threshold.
        let short = make("(Archive 76)", "Artist", 30);
        assert!(TidalDownloader::strict_metadata_match(
            "(Archive 76)",
            "Artist",
            30,
            &short
        ));
        assert!(TidalDownloader::strict_metadata_match(
            "(Archive 76)",
            "Artist",
            27,
            &short
        ));
        // ±3s stays strict: 4s apart is rejected.
        assert!(!TidalDownloader::strict_metadata_match(
            "(Archive 76)",
            "Artist",
            34,
            &short
        ));
        // Different title or artist is rejected even with matching duration.
        assert!(!TidalDownloader::strict_metadata_match(
            "(Archive 77)",
            "Artist",
            30,
            &short
        ));
        assert!(!TidalDownloader::strict_metadata_match(
            "(Archive 76)",
            "Another Singer",
            30,
            &short
        ));
        // Unknown expected duration (<=0) accepts any catalog duration.
        assert!(TidalDownloader::strict_metadata_match(
            "(Archive 76)",
            "Artist",
            0,
            &short
        ));
    }

    /// Same-ISRC catalogue duplicates: the selector must prefer the hit whose
    /// title/artist agree with the request, keep catalogue order on ties, and
    /// fall back to the first hit only when no hit agrees.
    #[test]
    fn test_identity_isrc_candidate_selection() {
        let make = |title: &str, artist: &str, duration: i32, isrc: &str| TidalTrack {
            id: 1,
            title: title.to_string(),
            version: None,
            isrc: Some(isrc.to_string()),
            duration,
            audio_quality: Some("LOSSLESS".to_string()),
            album: None,
            artist: Some(TidalArtist {
                id: None,
                name: artist.to_string(),
            }),
            artists: None,
            track_number: None,
            volume_number: None,
            media_metadata: None,
            bpm: None,
            copyright: None,
            explicit: None,
        };

        let wrong = make("Run River", "Mozez", 463, "GB53R1200006");
        let right = make("After Dark", "Mang Dynasty", 367, "GB53R1200006");

        // The agreeing hit wins regardless of catalogue order.
        assert_eq!(
            TidalDownloader::select_identity_isrc_candidate(
                &[wrong.clone(), right.clone()],
                "After Dark - Dub Mix",
                "Mang Dynasty"
            )
            .map(|t| t.duration),
            Some(right.duration)
        );
        assert_eq!(
            TidalDownloader::select_identity_isrc_candidate(
                &[right.clone(), wrong.clone()],
                "After Dark - Dub Mix",
                "Mang Dynasty"
            )
            .map(|t| t.duration),
            Some(right.duration)
        );

        // No agreeing hit: catalogue order (legacy first-hit behavior).
        let only_wrong = [wrong.clone()];
        let picked = TidalDownloader::select_identity_isrc_candidate(&only_wrong, "After Dark", "")
            .expect("first hit must remain selectable");
        assert_eq!(picked.title, "Run River");

        // Empty candidate set yields None.
        assert!(
            TidalDownloader::select_identity_isrc_candidate(&[], "After Dark", "Mang Dynasty")
                .is_none()
        );
    }

    #[test]
    fn test_tidal_gui_credentials_expiry_and_defaults() {
        let creds = TidalGuiCredentials {
            access_token: "test_tok".to_string(),
            refresh_token: Some("refresh_123".to_string()),
            token_expiry: Some(1000.0),
            expires_at: None,
            expires_in: Some(3600.0),
            user_id: None,
            country_code: Some("ES".to_string()),
            client_id: None,
            client_secret: None,
            session_id: Some("session_abc".to_string()),
        };

        assert_eq!(
            tidal_session_header_value(&creds),
            Some("session_abc"),
            "a real session id must be used for X-Tidal-SessionId"
        );
        let mut no_session = creds.clone();
        no_session.session_id = None;
        assert_eq!(
            tidal_session_header_value(&no_session),
            None,
            "without a session id the header must be omitted, never the token"
        );
        let mut blank_session = creds.clone();
        blank_session.session_id = Some("   ".to_string());
        assert_eq!(
            tidal_session_header_value(&blank_session),
            None,
            "blank session ids must be treated as missing"
        );

        assert_eq!(
            creds.get_client_id().as_ref(),
            DEFAULT_TIDAL_CLIENT_ID_FALLBACK
        );
        assert_eq!(
            creds.get_client_secret().as_ref(),
            DEFAULT_TIDAL_CLIENT_SECRET_FALLBACK
        );

        let mut custom_creds = creds.clone();
        custom_creds.client_id = Some("custom_client_id_val".to_string());
        custom_creds.client_secret = Some("custom_client_secret_val".to_string());
        assert_eq!(
            custom_creds.get_client_id().as_ref(),
            "custom_client_id_val"
        );
        assert_eq!(
            custom_creds.get_client_secret().as_ref(),
            "custom_client_secret_val"
        );

        assert!(!creds.is_expired(699.0)); // fuera de la ventana proactiva
        assert!(creds.is_expired(750.0)); // dentro del buffer de 300s
        assert!(creds.is_expired(1050.0));
    }

    #[test]
    fn test_fixture_manifests_table() {
        enum UrlExpect {
            Exact(&'static str),
            Prefix(&'static str),
        }

        struct Case {
            name: &'static str,
            resp_json: String,
            requested_format: &'static str,
            requested_quality: QualityClass,
            codec: &'static str,
            container: &'static str,
            extension: &'static str,
            quality_class: QualityClass,
            bit_depth: i32,
            sample_rate: f64,
            is_dash: bool,
            url: Option<UrlExpect>,
        }

        let bts_flac = r#"{"mimeType":"audio/flac","codecs":"flac","encryptionType":"NONE","urls":["https://sp-pr-cf.audio.tidal.com/data/12345.flac"]}"#;
        let dash_flac = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" minBufferTime="PT2.0S" type="static">
  <Period>
    <AdaptationSet mimeType="audio/mp4" codecs="flac" lang="en">
      <SegmentTemplate timescale="96000" initialization="https://sp-pr-cf.audio.tidal.com/init.mp4" media="https://sp-pr-cf.audio.tidal.com/seg_$Number$.mp4">
        <SegmentTimeline>
          <S d="96000" r="10" />
        </SegmentTimeline>
      </SegmentTemplate>
      <Representation id="1" bandwidth="2800000" audioSamplingRate="96000" />
    </AdaptationSet>
  </Period>
</MPD>"#;
        let bts_mp4 = r#"{"mimeType":"audio/mp4","codecs":"mp4a.40.2","encryptionType":"NONE","urls":["https://sp-pr-cf.audio.tidal.com/data/12345.m4a"]}"#;

        let cases = [
            Case {
                name: "BTS FLAC 16/44",
                resp_json: format!(
                    r#"{{"trackId":80654035,"audioQuality":"LOSSLESS","manifestMimeType":"application/vnd.tidal.bts","manifest":"{}"}}"#,
                    BASE64.encode(bts_flac)
                ),
                requested_format: "LOSSLESS",
                requested_quality: QualityClass::Lossless,
                codec: "FLAC",
                container: "FLAC",
                extension: "flac",
                quality_class: QualityClass::Lossless,
                bit_depth: 16,
                sample_rate: 44100.0,
                is_dash: false,
                url: Some(UrlExpect::Exact(
                    "https://sp-pr-cf.audio.tidal.com/data/12345.flac",
                )),
            },
            Case {
                name: "DASH FLAC 24/96",
                resp_json: format!(
                    r#"{{"trackId":80654035,"audioQuality":"HI_RES_LOSSLESS","manifestMimeType":"application/dash+xml","manifest":"{}"}}"#,
                    BASE64.encode(dash_flac)
                ),
                requested_format: "HI_RES_LOSSLESS",
                requested_quality: QualityClass::Lossless,
                codec: "FLAC",
                container: "FLAC",
                extension: "flac",
                quality_class: QualityClass::Lossless,
                bit_depth: 24,
                sample_rate: 96000.0,
                is_dash: true,
                url: Some(UrlExpect::Prefix(
                    "DASH_MANIFEST|https://sp-pr-cf.audio.tidal.com/init.mp4|https://sp-pr-cf.audio.tidal.com/seg_$Number$.mp4|11",
                )),
            },
            Case {
                name: "MP4 AAC 320",
                resp_json: format!(
                    r#"{{"trackId":80654035,"audioQuality":"HIGH","manifestMimeType":"application/vnd.tidal.bts","manifest":"{}"}}"#,
                    BASE64.encode(bts_mp4)
                ),
                requested_format: "HIGH",
                requested_quality: QualityClass::Lossy,
                codec: "AAC",
                container: "M4A",
                extension: "m4a",
                quality_class: QualityClass::Lossy,
                bit_depth: 16,
                sample_rate: 44100.0,
                is_dash: false,
                url: None,
            },
        ];

        for case in cases {
            let parsed = parse_tidal_playback_manifest(&case.resp_json, case.requested_format)
                .unwrap_or_else(|e| panic!("{}: {e}", case.name));
            assert_eq!(parsed.codec, case.codec, "{}", case.name);
            assert_eq!(parsed.container, case.container, "{}", case.name);
            assert_eq!(parsed.extension, case.extension, "{}", case.name);
            assert_eq!(parsed.quality_class, case.quality_class, "{}", case.name);
            assert_eq!(
                parsed.format_id_obtained, case.requested_format,
                "{}",
                case.name
            );
            assert_eq!(parsed.bit_depth, case.bit_depth, "{}", case.name);
            assert_eq!(parsed.sample_rate, case.sample_rate, "{}", case.name);
            assert_eq!(parsed.is_dash, case.is_dash, "{}", case.name);

            match case.url {
                Some(UrlExpect::Exact(expected)) => {
                    assert_eq!(parsed.stream_url, expected, "{}", case.name)
                }
                Some(UrlExpect::Prefix(prefix)) => assert!(
                    parsed.stream_url.starts_with(prefix),
                    "{}: {}",
                    case.name,
                    parsed.stream_url
                ),
                None => {}
            }

            // Evaluates without downgrade error.
            assert!(
                QualityPolicy::evaluate_downgrade(
                    case.requested_quality,
                    parsed.quality_class,
                    &parsed.codec,
                    false
                )
                .is_ok(),
                "{}",
                case.name
            );
        }
    }

    /// Los manifiestos reales de Tidal (cliente PKCE) firman las URLs de los
    /// segmentos y el XML escapa sus `&` como `&amp;`. Usarlas sin decodificar
    /// rompe la firma y el CDN responde 403 a todos los segmentos.
    #[test]
    fn dash_segment_urls_are_xml_unescaped() {
        let dash_xml = r#"<?xml version='1.0' encoding='UTF-8'?><MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static"><Period id="0"><AdaptationSet mimeType="audio/mp4"><Representation id="FLAC,44100,16" codecs="flac" bandwidth="942893" audioSamplingRate="44100"><SegmentTemplate timescale="44100" initialization="https://sp-ad-cf.audio.tidal.com/mediatracks/abc/0.mp4?token=x~y&amp;Policy=p&amp;Signature=s" media="https://sp-ad-cf.audio.tidal.com/mediatracks/abc/$Number$.mp4?token=x~y&amp;Policy=p&amp;Signature=s" startNumber="1"><SegmentTimeline><S d="176128" r="2"/></SegmentTimeline></SegmentTemplate></Representation></AdaptationSet></Period></MPD>"#;
        let resp_json = format!(
            r#"{{"trackId":326417456,"audioQuality":"LOSSLESS","manifestMimeType":"application/dash+xml","manifest":"{}"}}"#,
            BASE64.encode(dash_xml)
        );
        let parsed = parse_tidal_playback_manifest(&resp_json, "LOSSLESS").expect("parse");
        assert!(
            !parsed.stream_url.contains("&amp;"),
            "{}",
            parsed.stream_url
        );
        assert_eq!(
            parsed.stream_url,
            "DASH_MANIFEST|https://sp-ad-cf.audio.tidal.com/mediatracks/abc/0.mp4?token=x~y&Policy=p&Signature=s|https://sp-ad-cf.audio.tidal.com/mediatracks/abc/$Number$.mp4?token=x~y&Policy=p&Signature=s|3"
        );
    }

    #[test]
    fn a_pipe_inside_a_dash_url_cannot_add_a_spec_field() {
        let dash_xml = r#"<MPD><SegmentTemplate initialization="https://cdn/i.mp4?a=1&#124;9" media="https://cdn/$Number$.mp4?b=2&#124;7"><SegmentTimeline><S d="1" r="4"/></SegmentTimeline></SegmentTemplate><Representation codecs="flac"/></MPD>"#;
        let resp_json = format!(
            r#"{{"trackId":1,"audioQuality":"LOSSLESS","manifestMimeType":"application/dash+xml","manifest":"{}"}}"#,
            BASE64.encode(dash_xml)
        );
        let parsed = parse_tidal_playback_manifest(&resp_json, "LOSSLESS").expect("parse");
        let parts: Vec<&str> = parsed.stream_url.split('|').collect();
        assert_eq!(parts.len(), 4, "{}", parsed.stream_url);
        assert_eq!(parts[3], "5");
        assert!(parts[1].ends_with("a=1%7C9"));
    }

    #[test]
    fn xml_attribute_unescape_covers_the_five_entities_and_numeric_refs() {
        assert_eq!(
            xml_unescape_attr("a&amp;b&lt;c&gt;d&quot;e&apos;f&#38;g&#x26;h"),
            "a&b<c>d\"e'f&g&h"
        );
        assert_eq!(xml_unescape_attr("sin entidades"), "sin entidades");
        assert_eq!(
            xml_unescape_attr("&desconocida; &amp"),
            "&desconocida; &amp"
        );
    }

    #[test]
    fn test_fixture_ambiguous_high_response_resolves_to_flac_if_manifest_is_flac() {
        // Even if Tidal declares audioQuality: "HIGH" in the outer JSON, if the decoded BTS manifest says "audio/flac",
        // we must NOT assume AAC. It must resolve to FLAC 16/44 Lossless.
        let bts_payload = r#"{"mimeType":"audio/flac","codecs":"flac","encryptionType":"NONE","urls":["https://sp-pr-cf.audio.tidal.com/data/cd_quality.flac"]}"#;
        let b64_manifest = BASE64.encode(bts_payload);
        let resp_json = format!(
            r#"{{"trackId":80654035,"audioQuality":"HIGH","manifestMimeType":"application/vnd.tidal.bts","manifest":"{}"}}"#,
            b64_manifest
        );

        let parsed =
            parse_tidal_playback_manifest(&resp_json, "HIGH").expect("Parse ambiguous HIGH FLAC");
        assert_eq!(
            parsed.codec, "FLAC",
            "Must evaluate actual codec, not commercial HIGH label"
        );
        assert_eq!(parsed.quality_class, QualityClass::Lossless);
        assert_eq!(parsed.format_id_obtained, "LOSSLESS");
    }

    #[test]
    fn test_fixture_real_downgrade_rejection() {
        // Requested LOSSLESS (16-44), but Tidal API returns AAC stream (as happens on track 80654035)
        let bts_payload = r#"{"mimeType":"audio/mp4","codecs":"mp4a.40.2","encryptionType":"NONE","urls":["https://sp-pr-cf.audio.tidal.com/data/lossy.m4a"]}"#;
        let b64_manifest = BASE64.encode(bts_payload);
        let resp_json = format!(
            r#"{{"trackId":80654035,"audioQuality":"HIGH","manifestMimeType":"application/vnd.tidal.bts","manifest":"{}"}}"#,
            b64_manifest
        );

        let parsed =
            parse_tidal_playback_manifest(&resp_json, "LOSSLESS").expect("Parse Lossy response");
        assert_eq!(parsed.codec, "AAC");
        assert_eq!(parsed.quality_class, QualityClass::Lossy);

        // Strict policy rejection
        let downgrade_eval = QualityPolicy::evaluate_downgrade(
            QualityClass::Lossless,
            parsed.quality_class,
            &parsed.codec,
            false,
        );
        assert!(
            downgrade_eval.is_err(),
            "Must reject lossy AAC when lossless was requested without fallback"
        );
        assert_eq!(
            downgrade_eval.unwrap_err(),
            "Quality rejection: requested_lossless_but_received_aac"
        );
    }

    #[test]
    fn test_tidal_qual_hires_request_answer_of_aac_is_rejected() {
        // TIDAL-QUAL — the reported bug, end to end in the parser: the user asks
        // for the top tier (what the library sends) and Tidal answers with an
        // AAC manifest. The answer must come back as AAC (never as FLAC), and a
        // strict download must REJECT it instead of quietly writing an .m4a.
        let bts_payload = r#"{"mimeType":"audio/mp4","codecs":"mp4a.40.2","encryptionType":"NONE","urls":["https://sp-pr-cf.audio.tidal.com/data/unrequested.m4a"]}"#;
        let b64_manifest = BASE64.encode(bts_payload);
        let resp_json = format!(
            r#"{{"trackId":80654035,"audioQuality":"HIGH","manifestMimeType":"application/vnd.tidal.bts","manifest":"{}"}}"#,
            b64_manifest
        );

        let parsed = parse_tidal_playback_manifest(&resp_json, "HI_RES_LOSSLESS")
            .expect("Parse AAC under hires");
        assert_eq!(parsed.codec, "AAC");
        assert_eq!(parsed.extension, "m4a");
        assert_eq!(parsed.quality_class, QualityClass::Lossy);
        assert_eq!(parsed.format_id_obtained, "HIGH");

        let strict = QualityPolicy::evaluate_downgrade(
            QualityClass::Lossless,
            parsed.quality_class,
            &parsed.codec,
            false,
        );
        assert_eq!(
            strict.unwrap_err(),
            "Quality rejection: requested_lossless_but_received_aac"
        );

        // Opting into a downgrade is a user choice, not the default.
        assert!(QualityPolicy::evaluate_downgrade(
            QualityClass::Lossless,
            parsed.quality_class,
            &parsed.codec,
            true,
        )
        .is_ok());
    }

    // ---- S195(a): download-quality cascade regression tests ----

    #[test]
    fn test_s195_queue_labels_request_maximum_quality() {
        // Download-queue rows persist lowercase UI labels (ui/src/api/queue.ts QUALITY_MAP:
        // 'hires' | 'lossless' | 'high' | 'any'). The old case-sensitive matcher dropped
        // every one of them into a fallthrough arm by accident; the resolver must be
        // explicit and default to the MAXIMUM tier for anything that is not explicit
        // lossy intent.
        //
        // S203 UPDATE: explicit lossless/CD labels now resolve to the classic LOSSLESS
        // tier instead of escalating to HI_RES_LOSSLESS (quality-ceiling support);
        // they moved to test_s203_lossless_ceiling_requests_cd_tier below.
        for label in [
            "hires",
            "HI_RES",
            "hi_res",
            "24-192",
            "24-96",
            "any",
            "",
            "unknown-label",
        ] {
            let (label_out, param, class) = resolve_tidal_quality_request(Some(label));
            assert_eq!(
                param, "HI_RES_LOSSLESS",
                "label '{}' must request max tier",
                label
            );
            assert_eq!(
                class,
                QualityClass::Lossless,
                "label '{}' must be Lossless class",
                label
            );
            assert_eq!(
                label_out,
                label.trim(),
                "original label must be preserved verbatim"
            );
        }
        // None defaults to max too.
        let (_, param, class) = resolve_tidal_quality_request(None);
        assert_eq!(param, "HI_RES_LOSSLESS");
        assert_eq!(class, QualityClass::Lossless);

        // Explicit lossy intent (any casing) requests HIGH and is classified Lossy.
        for label in ["high", "HIGH", "320", "lossy", "LOSSY"] {
            let (_, param, class) = resolve_tidal_quality_request(Some(label));
            assert_eq!(param, "HIGH", "label '{}' must request HIGH", label);
            assert_eq!(
                class,
                QualityClass::Lossy,
                "label '{}' must be Lossy class",
                label
            );
        }
    }

    #[test]
    fn test_s203_lossless_ceiling_requests_cd_tier() {
        // S203: when the global/per-service quality ceiling clamps the request to
        // 'LOSSLESS' (or any explicit CD-quality spelling), the resolver MUST target
        // the classic LOSSLESS enum — never HI_RES*. Any casing, verbatim echo.
        for label in ["lossless", "LOSSLESS", "Lossless", "16-44", "CD", "FLAC"] {
            let (label_out, param, class) = resolve_tidal_quality_request(Some(label));
            assert_eq!(
                param, "LOSSLESS",
                "label '{}' must request the CD tier",
                label
            );
            assert_eq!(
                class,
                QualityClass::Lossless,
                "label '{}' stays Lossless class",
                label
            );
            assert_eq!(
                label_out,
                label.trim(),
                "original label must be preserved verbatim"
            );
        }

        // The capped parameter passes through BOTH endpoint families untouched
        // (LOSSLESS is part of the legacy LOW|HIGH|LOSSLESS|HI_RES enum).
        assert_eq!(
            tidal_quality_param_for_endpoint("playbackinfopostpaywall", "LOSSLESS"),
            "LOSSLESS"
        );
        assert_eq!(
            tidal_quality_param_for_endpoint("streamUrl", "LOSSLESS"),
            "LOSSLESS"
        );
        assert_eq!(
            tidal_quality_param_for_endpoint("url", "LOSSLESS"),
            "LOSSLESS"
        );
    }

    #[test]
    fn test_s203_lossless_target_is_never_reported_as_hires() {
        // A capped LOSSLESS request answered with an unlabeled DASH manifest must be
        // reported as 16-bit/44.1kHz LOSSLESS — DASH used to be treated as hi-res
        // evidence because only HI_RES requests produced DASH before S203.
        let dash_xml = r#"<?xml version="1.0" encoding="utf-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011">
  <Period>
    <AdaptationSet mimeType="audio/mp4" codecs="flac" lang="en">
      <SegmentTemplate timescale="44100" initialization="https://sp-pr-cf.audio.tidal.com/init_16_44.mp4" media="https://sp-pr-cf.audio.tidal.com/seg_$Number$.mp4">
        <SegmentTimeline>
          <S d="44100" r="10" />
        </SegmentTimeline>
      </SegmentTemplate>
      <Representation id="1" bandwidth="900000" audioSamplingRate="44100" />
    </AdaptationSet>
  </Period>
</MPD>"#;
        let b64_manifest = BASE64.encode(dash_xml);
        let body = format!(
            r#"{{"trackId":80654035,"manifestMimeType":"application/dash+xml","manifest":"{}"}}"#,
            b64_manifest
        );
        let parsed = parse_tidal_playback_manifest(&body, "LOSSLESS").expect("Parse capped DASH");
        assert_eq!(parsed.format_id_obtained, "LOSSLESS");
        assert_eq!(parsed.bit_depth, 16);
        assert!((parsed.sample_rate - 44100.0).abs() < f64::EPSILON);

        // A DASH container alone does not prove hi-res, even on an uncapped request.
        let parsed_uncapped =
            parse_tidal_playback_manifest(&body, "HI_RES_LOSSLESS").expect("Parse uncapped DASH");
        assert_eq!(parsed_uncapped.format_id_obtained, "LOSSLESS");
        assert_eq!(parsed_uncapped.bit_depth, 16);
        assert!((parsed_uncapped.sample_rate - 44100.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_s195_legacy_endpoints_receive_classic_enum_value() {
        // The modern endpoint keeps the modern value...
        assert_eq!(
            tidal_quality_param_for_endpoint("playbackinfopostpaywall", "HI_RES_LOSSLESS"),
            "HI_RES_LOSSLESS"
        );
        // ...but the LEGACY streamUrl/url endpoints only know LOW|HIGH|LOSSLESS|HI_RES.
        // Sending HI_RES_LOSSLESS there risks a silent server-side fallback to the
        // default lossy tier — the exact reported lossy-download symptom.
        assert_eq!(
            tidal_quality_param_for_endpoint("streamUrl", "HI_RES_LOSSLESS"),
            "HI_RES"
        );
        assert_eq!(
            tidal_quality_param_for_endpoint("url", "HI_RES_LOSSLESS"),
            "HI_RES"
        );
        // Supported values pass through untouched on every endpoint.
        assert_eq!(
            tidal_quality_param_for_endpoint("streamUrl", "LOSSLESS"),
            "LOSSLESS"
        );
        assert_eq!(tidal_quality_param_for_endpoint("url", "HIGH"), "HIGH");
    }

    #[test]
    fn test_s195_non_hires_account_gracefully_records_lossless_flac() {
        // Account WITHOUT hi-res entitlement requesting HI_RES_LOSSLESS: Tidal answers
        // audioQuality "LOSSLESS" with a CD-quality BTS FLAC manifest. The file must
        // still be .flac (never lossy), and the record must say LOSSLESS — not echo the
        // requested HI_RES_LOSSLESS.
        let bts_payload = r#"{"mimeType":"audio/flac","codecs":"flac","encryptionType":"NONE","urls":["https://sp-pr-cf.audio.tidal.com/data/cd_fallback.flac"]}"#;
        let b64_manifest = BASE64.encode(bts_payload);
        let resp_json = format!(
            r#"{{"trackId":80654035,"audioQuality":"LOSSLESS","manifestMimeType":"application/vnd.tidal.bts","manifest":"{}"}}"#,
            b64_manifest
        );

        let parsed = parse_tidal_playback_manifest(&resp_json, "HI_RES_LOSSLESS")
            .expect("Parse non-hi-res graceful fallback");
        assert_eq!(parsed.codec, "FLAC");
        assert_eq!(
            parsed.extension, "flac",
            "graceful account-level fallback must still yield a FLAC file"
        );
        assert_eq!(parsed.quality_class, QualityClass::Lossless);
        assert_eq!(
            parsed.format_id_obtained, "LOSSLESS",
            "must record what was SERVED, not what was requested"
        );
        assert_eq!(parsed.bit_depth, 16);
        assert_eq!(parsed.sample_rate, 44100.0);

        // And the strict policy accepts it: no downgrade happened in class terms.
        assert!(QualityPolicy::evaluate_downgrade(
            QualityClass::Lossless,
            parsed.quality_class,
            &parsed.codec,
            false
        )
        .is_ok());
    }

    #[test]
    fn test_s195_hi_res_dash_manifest_produces_flac() {
        // Requesting the maximum tier on a hi-res entitlement returns DASH FLAC and must
        // produce a .flac artifact at 24-bit.
        let dash_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" minBufferTime="PT2.0S" type="static">
  <Period>
    <AdaptationSet mimeType="audio/mp4" codecs="flac" lang="en">
      <SegmentTemplate timescale="96000" initialization="https://sp-pr-cf.audio.tidal.com/i.mp4" media="https://sp-pr-cf.audio.tidal.com/m_$Number$.mp4">
        <SegmentTimeline><S d="96000" r="3" /></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="1" bandwidth="2800000" audioSamplingRate="96000" />
    </AdaptationSet>
  </Period>
</MPD>"#;
        let b64_manifest = BASE64.encode(dash_xml);
        let resp_json = format!(
            r#"{{"trackId":80654035,"audioQuality":"HI_RES_LOSSLESS","manifestMimeType":"application/dash+xml","manifest":"{}"}}"#,
            b64_manifest
        );
        let parsed = parse_tidal_playback_manifest(&resp_json, "HI_RES_LOSSLESS")
            .expect("Parse hi-res DASH");
        assert_eq!(parsed.extension, "flac");
        assert_eq!(parsed.format_id_obtained, "HI_RES_LOSSLESS");
        assert_eq!(parsed.bit_depth, 24);
        assert_eq!(parsed.sample_rate, 96000.0);
    }

    #[test]
    fn test_s195_no_lossless_available_documented_behavior() {
        // Documented current behavior when even LOSSLESS is unavailable (entitlement or
        // catalog): Tidal serves an AAC manifest. With allow_lossy_fallback=false the
        // pipeline MUST reject it; with true it is accepted as an explicit fallback.
        let bts_payload = r#"{"mimeType":"audio/mp4","codecs":"mp4a.40.2","encryptionType":"NONE","urls":["https://sp-pr-cf.audio.tidal.com/data/only_high.m4a"]}"#;
        let b64_manifest = BASE64.encode(bts_payload);
        let resp_json = format!(
            r#"{{"trackId":80654035,"audioQuality":"HIGH","manifestMimeType":"application/vnd.tidal.bts","manifest":"{}"}}"#,
            b64_manifest
        );
        let parsed = parse_tidal_playback_manifest(&resp_json, "HI_RES_LOSSLESS")
            .expect("Parse lossy-only response");
        assert_eq!(parsed.codec, "AAC");
        assert_eq!(parsed.extension, "m4a");
        assert_eq!(parsed.format_id_obtained, "HIGH");
        assert!(QualityPolicy::evaluate_downgrade(
            QualityClass::Lossless,
            parsed.quality_class,
            &parsed.codec,
            false
        )
        .is_err());
        assert!(QualityPolicy::evaluate_downgrade(
            QualityClass::Lossless,
            parsed.quality_class,
            &parsed.codec,
            true
        )
        .is_ok());
    }

    #[tokio::test]
    async fn test_poisoned_lock_recovery() {
        let downloader = Arc::new(TidalDownloader::new());

        // Poison the user_token RwLock
        let dl_clone = Arc::clone(&downloader);
        let _ = std::thread::spawn(move || {
            let _guard = dl_clone.user_token.write().unwrap();
            panic!("intentional panic to poison user_token");
        })
        .join();

        assert!(
            downloader.user_token.write().is_err(),
            "RwLock must be poisoned"
        );

        // user_token() should not panic despite poisoned lock
        assert_eq!(downloader.user_token(), None);

        // with_user_token() should not panic on poisoned lock
        let dl_poisoned = Arc::try_unwrap(downloader).unwrap_or_else(|_| TidalDownloader::new());
        let dl_recovered = dl_poisoned.with_user_token(Some("recovering-token".to_string()));
        assert_eq!(
            dl_recovered.user_token(),
            Some("recovering-token".to_string())
        );

        let dl_arc = Arc::new(dl_recovered);
        // Poison the cached_oauth_token RwLock
        let dl_clone2 = Arc::clone(&dl_arc);
        let _ = std::thread::spawn(move || {
            let _guard = dl_clone2.cached_oauth_token.write().unwrap();
            panic!("intentional panic to poison cached_oauth_token");
        })
        .join();

        assert!(
            dl_arc.cached_oauth_token.write().is_err(),
            "cached_oauth_token must be poisoned"
        );

        // check_auth_status() handles poisoned user_token / cached_oauth_token gracefully without panicking
        let status = dl_arc.check_auth_status(None).await;
        assert!(matches!(status, TidalAuthStatus::UserToken(ref t) if t == "recovering-token"));
    }
}

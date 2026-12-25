//! Descarga nativa de SoundCloud (D12: #124, #460).
//!
//! Solo se baja lo que SoundCloud sirve a la cuenta conectada **sin
//! protección**:
//!
//! 1. El original de `/tracks/{id}/download`, cuando quien subió la pista activó
//!    la descarga y se pide lossless.
//! 2. Los transcodings `hls` o `progressive` sin cifrar (AAC 160 o MP3 128).
//!
//! Quedan fuera, con error explícito: los transcodings cifrados
//! (`*-encrypted-hls`, cualquier `EXT-X-KEY`), las previsualizaciones de 30 s
//! (`snipped`, `policy = SNIP`) y las pistas bloqueadas. No se extrae ningún
//! `client_id` de la web de SoundCloud: solo se usa el de las credenciales
//! guardadas, si lo hay.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Result};
use reqwest::{Client, Url};
use serde::Deserialize;
use sqlx::SqlitePool;
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

use crate::download::http_client::{create_http_client, get_user_agent};
use crate::download::progress::{
    DownloadProgress, DownloadRequest, DownloadResult, PROGRESS_TRACKER,
};
use crate::services::mp4_writer::Mp4Metadata;
use crate::services::rate_limiter::{penalize_on_rate_limit, GLOBAL_RATE_LIMITER};
use crate::services::soundcloud::{
    default_api_base, normalize_oauth_token, normalize_soundcloud_artwork_url, SoundCloudTrack,
};

/// Tope de segmentos de una playlist: un set de varias horas cabe de sobra.
const MAX_SEGMENTS: usize = 5_000;

/// `GET /tracks/{id}` con los campos que deciden la descarga. Los descriptivos
/// salen de [`SoundCloudTrack`], el mismo modelo que usa la importación.
#[derive(Debug, Clone, Deserialize)]
pub struct DownloadableTrack {
    #[serde(flatten)]
    pub track: SoundCloudTrack,
    #[serde(default)]
    pub full_duration: Option<i64>,
    #[serde(default)]
    pub policy: Option<String>,
    #[serde(default)]
    pub streamable: Option<bool>,
    #[serde(default)]
    pub downloadable: Option<bool>,
    #[serde(default)]
    pub has_downloads_left: Option<bool>,
    #[serde(default)]
    pub track_authorization: Option<String>,
    #[serde(default)]
    pub media: Option<Media>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Media {
    #[serde(default)]
    pub transcodings: Vec<Transcoding>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Transcoding {
    pub url: String,
    #[serde(default)]
    pub snipped: bool,
    pub format: TranscodingFormat,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TranscodingFormat {
    pub protocol: String,
    pub mime_type: String,
}

/// Formato de un stream que el motor sabe escribir y etiquetar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    /// AAC 160 kbps en fMP4.
    Aac,
    /// MP3 128 kbps.
    Mp3,
}

impl StreamKind {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Aac => "m4a",
            Self::Mp3 => "mp3",
        }
    }
}

/// Clasifica un transcoding. `None` para todo lo que no se baja: cifrado,
/// previsualización, o un codec/calidad por debajo del piso de 128 kbps.
fn classify_transcoding(transcoding: &Transcoding) -> Option<StreamKind> {
    if transcoding.snipped || !matches!(transcoding.format.protocol.as_str(), "hls" | "progressive")
    {
        return None;
    }
    let mime = transcoding.format.mime_type.to_ascii_lowercase();
    if mime.starts_with("audio/mpeg") && !mime.contains("mpegurl") {
        Some(StreamKind::Mp3)
    } else if mime.starts_with("audio/mp4") && !transcoding.url.contains("aac_96") {
        Some(StreamKind::Aac)
    } else {
        None
    }
}

/// El mejor stream sin proteger: AAC 160 antes que MP3 128 y, a igual codec,
/// progresivo antes que HLS.
pub fn select_transcoding(transcodings: &[Transcoding]) -> Option<(&Transcoding, StreamKind)> {
    transcodings
        .iter()
        .filter_map(|t| classify_transcoding(t).map(|kind| (t, kind)))
        .min_by_key(|(t, kind)| (*kind != StreamKind::Aac, t.format.protocol != "progressive"))
}

/// Playlist HLS ya resuelta a URLs absolutas.
#[derive(Debug, PartialEq, Eq)]
pub enum Playlist {
    /// Playlist maestra: la variante de mayor ancho de banda.
    Master(Url),
    /// Segmentos en orden; el init de fMP4 (`EXT-X-MAP`) va primero.
    Media(Vec<Url>),
}

fn attribute<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let start = line.find(&format!("{name}="))? + name.len() + 1;
    let rest = &line[start..];
    match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next(),
        None => rest.split(',').next(),
    }
}

/// Lee un m3u8. Una playlist cifrada o por rangos se rechaza entera.
pub fn parse_playlist(body: &str, base: &Url) -> Result<Playlist> {
    if !body.trim_start().starts_with("#EXTM3U") {
        bail!("SoundCloud invalid payload: the stream is not an HLS playlist");
    }
    let resolve = |uri: &str| {
        base.join(uri)
            .map_err(|e| anyhow!("SoundCloud invalid payload: bad playlist URI: {e}"))
    };
    let mut segments = Vec::new();
    let mut best_variant: Option<(u64, Url)> = None;
    let mut pending_bandwidth = None;
    for line in body.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(key) = line.strip_prefix("#EXT-X-KEY:") {
            if attribute(key, "METHOD") != Some("NONE") {
                bail!("NoDownloadableSource: SoundCloud serves this stream encrypted");
            }
        } else if let Some(map) = line.strip_prefix("#EXT-X-MAP:") {
            if attribute(map, "BYTERANGE").is_some() {
                bail!("SoundCloud invalid payload: byte-range playlists are not supported");
            }
            let uri = attribute(map, "URI")
                .ok_or_else(|| anyhow!("SoundCloud invalid payload: EXT-X-MAP without URI"))?;
            segments.push(resolve(uri)?);
        } else if line.starts_with("#EXT-X-BYTERANGE") {
            bail!("SoundCloud invalid payload: byte-range playlists are not supported");
        } else if let Some(variant) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            pending_bandwidth = Some(
                attribute(variant, "BANDWIDTH")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0),
            );
        } else if !line.starts_with('#') {
            let url = resolve(line)?;
            match pending_bandwidth.take() {
                Some(bandwidth) => {
                    if best_variant.as_ref().is_none_or(|(b, _)| bandwidth > *b) {
                        best_variant = Some((bandwidth, url));
                    }
                }
                None => segments.push(url),
            }
        }
    }
    if let Some((_, url)) = best_variant {
        return Ok(Playlist::Master(url));
    }
    if segments.is_empty() || segments.len() > MAX_SEGMENTS {
        bail!(
            "SoundCloud invalid payload: playlist with {} segments",
            segments.len()
        );
    }
    Ok(Playlist::Media(segments))
}

/// Comprueba por cabecera que lo bajado es el codec anunciado.
fn check_stream_magic(head: &[u8], kind: StreamKind) -> Result<()> {
    let ok = match kind {
        StreamKind::Aac => head.len() >= 8 && &head[4..8] == b"ftyp",
        StreamKind::Mp3 => {
            head.starts_with(b"ID3")
                || (head.len() >= 2 && head[0] == 0xFF && head[1] & 0xE0 == 0xE0)
        }
    };
    if !ok {
        bail!("SoundCloud invalid payload: the stream is not the announced codec");
    }
    Ok(())
}

/// Sesión de una cuenta concreta.
struct Session {
    token: String,
    account_id: i64,
    /// Parámetros `client_id`/`app_version` guardados con la cuenta, si los hay.
    client_params: Vec<(&'static str, String)>,
}

pub struct SoundCloudDownloader {
    client: Client,
    api_base: String,
}

impl Default for SoundCloudDownloader {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundCloudDownloader {
    pub fn new() -> Self {
        Self {
            client: create_http_client(),
            api_base: String::new(),
        }
        .with_api_base(default_api_base())
    }

    /// Costura de tests, como [`crate::services::SoundCloudClient::with_api_base`].
    pub fn with_api_base(mut self, api_base: impl Into<String>) -> Self {
        self.api_base = api_base.into().trim_end_matches('/').to_string();
        self
    }

    async fn session(&self, db: &SqlitePool, account_id: Option<i64>) -> Result<Session> {
        let loaded = match account_id {
            Some(id) => {
                crate::commands::service::load_service_credentials_for_account(db, "soundcloud", id)
                    .await
            }
            None => crate::commands::service::load_service_credentials(db, "soundcloud").await,
        };
        let (account_id, credentials) = loaded
            .map_err(|e| anyhow!("RequiresAuth: SoundCloud account is not available ({e})"))?;
        let token = ["oauth_token", "access_token"]
            .iter()
            .filter_map(|key| credentials[key].as_str())
            .map(normalize_oauth_token)
            .find(|token| !token.is_empty())
            .ok_or_else(|| anyhow!("RequiresAuth: SoundCloud OAuth token missing"))?;
        let client_params = ["client_id", "app_version"]
            .into_iter()
            .filter_map(|key| {
                let value = credentials[key].as_str()?.trim().to_string();
                (!value.is_empty()).then_some((key, value))
            })
            .collect();
        Ok(Session {
            token,
            account_id,
            client_params,
        })
    }

    /// El token solo viaja al host de la API: nunca al CDN.
    fn is_api_url(&self, url: &Url) -> bool {
        Url::parse(&self.api_base).is_ok_and(|api| {
            api.scheme() == url.scheme()
                && api.host_str() == url.host_str()
                && api.port_or_known_default() == url.port_or_known_default()
        })
    }

    /// GET con límite de ritmo y errores clasificables. Los mensajes no llevan
    /// la URL: las del CDN van firmadas.
    async fn get(&self, url: Url, session: &Session) -> Result<reqwest::Response> {
        let mut url = url;
        let mut request = if self.is_api_url(&url) {
            GLOBAL_RATE_LIMITER.acquire("soundcloud").await;
            for (key, value) in &session.client_params {
                url.query_pairs_mut().append_pair(key, value);
            }
            self.client
                .get(url)
                .header("Authorization", format!("OAuth {}", session.token))
        } else {
            self.client.get(url)
        };
        request = request.header("User-Agent", get_user_agent());
        let response = request
            .send()
            .await
            .map_err(|e| anyhow!("SoundCloud request failed: {}", e.without_url()))?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        penalize_on_rate_limit("soundcloud", status, response.headers()).await;
        match status.as_u16() {
            401 => bail!("SoundCloud rejected the credentials (HTTP 401) RequiresAuth"),
            403 => bail!("EntitlementDenied: SoundCloud refused this track (HTTP 403)"),
            404 => bail!("SoundCloud track not found (HTTP 404)"),
            code => bail!("SoundCloud API error HTTP {code}"),
        }
    }

    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        url: Url,
        session: &Session,
    ) -> Result<T> {
        self.get(url, session)
            .await?
            .json()
            .await
            .map_err(|e| anyhow!("SoundCloud invalid payload: {}", e.without_url()))
    }

    fn api_url(&self, path: &str) -> Result<Url> {
        Url::parse(&format!("{}/{path}", self.api_base))
            .map_err(|e| anyhow!("SoundCloud API base is not a URL: {e}"))
    }

    /// Vuelca `urls` en `path`, una detrás de otra.
    async fn write_parts(
        &self,
        urls: &[Url],
        path: &Path,
        session: &Session,
        item_id: &str,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<()> {
        use futures_util::StreamExt;
        let mut file = tokio::fs::File::create(path).await?;
        let mut written = 0u64;
        for url in urls {
            if cancel_token.is_some_and(CancellationToken::is_cancelled) {
                bail!("Download cancelled by user");
            }
            let mut body = self.get(url.clone(), session).await?.bytes_stream();
            while let Some(chunk) = body.next().await {
                if cancel_token.is_some_and(CancellationToken::is_cancelled) {
                    bail!("Download cancelled by user");
                }
                let chunk =
                    chunk.map_err(|e| anyhow!("SoundCloud request failed: {}", e.without_url()))?;
                written += chunk.len() as u64;
                file.write_all(&chunk).await?;
                PROGRESS_TRACKER.update(DownloadProgress::downloading(
                    item_id,
                    "soundcloud",
                    written,
                    0,
                ));
            }
        }
        file.flush().await?;
        if written == 0 {
            bail!("SoundCloud invalid payload: empty audio");
        }
        Ok(())
    }

    /// El original que el autor dejó descargar, solo si es lossless (FLAC o
    /// WAV, comprobado por cabecera). `None` si no lo hay o no lo es.
    async fn lossless_original(
        &self,
        track: &DownloadableTrack,
        staging: &Path,
        session: &Session,
        item_id: &str,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<Option<(PathBuf, &'static str)>> {
        if track.downloadable != Some(true) || track.has_downloads_left != Some(true) {
            return Ok(None);
        }
        #[derive(Deserialize)]
        struct Redirect {
            #[serde(rename = "redirectUri")]
            redirect_uri: Option<String>,
        }
        let url = self.api_url(&format!("tracks/{}/download", track.track.id))?;
        let redirect: Redirect = self.get_json(url, session).await?;
        let target = redirect
            .redirect_uri
            .and_then(|uri| Url::parse(&uri).ok())
            .ok_or_else(|| anyhow!("SoundCloud invalid payload: download without redirectUri"))?;
        let part = staging.join("original");
        self.write_parts(&[target], &part, session, item_id, cancel_token)
            .await?;
        let mut head = [0u8; 12];
        let read = {
            use tokio::io::AsyncReadExt;
            tokio::fs::File::open(&part).await?.read(&mut head).await?
        };
        let head = &head[..read];
        let extension = if head.starts_with(b"fLaC") {
            "flac"
        } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WAVE".as_slice()) {
            "wav"
        } else {
            return Ok(None);
        };
        let staged = staging.join(format!("original.{extension}"));
        tokio::fs::rename(&part, &staged).await?;
        Ok(Some((staged, extension)))
    }

    async fn stream_to_staging(
        &self,
        track: &DownloadableTrack,
        staging: &Path,
        session: &Session,
        item_id: &str,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<(PathBuf, StreamKind)> {
        let transcodings = track
            .media
            .as_ref()
            .map(|media| media.transcodings.as_slice())
            .unwrap_or_default();
        let Some((transcoding, kind)) = select_transcoding(transcodings) else {
            bail!("NoDownloadableSource: SoundCloud only offers protected or preview streams for this track");
        };
        let mut url = Url::parse(&transcoding.url)
            .map_err(|e| anyhow!("SoundCloud invalid payload: bad transcoding URL: {e}"))?;
        if !self.is_api_url(&url) {
            bail!("SoundCloud invalid payload: transcoding outside the API host");
        }
        if let Some(authorization) = &track.track_authorization {
            url.query_pairs_mut()
                .append_pair("track_authorization", authorization);
        }
        #[derive(Deserialize)]
        struct StreamUrl {
            url: String,
        }
        let stream: StreamUrl = self.get_json(url, session).await?;
        let stream = Url::parse(&stream.url)
            .map_err(|e| anyhow!("SoundCloud invalid payload: bad stream URL: {e}"))?;

        let parts = if transcoding.format.protocol == "progressive" {
            vec![stream]
        } else {
            let mut playlist_url = stream;
            let mut parts = None;
            // Una maestra lleva a una de medios; más niveles no se siguen.
            for _ in 0..2 {
                let body = self
                    .get(playlist_url.clone(), session)
                    .await?
                    .text()
                    .await
                    .map_err(|e| anyhow!("SoundCloud request failed: {}", e.without_url()))?;
                match parse_playlist(&body, &playlist_url)? {
                    Playlist::Master(next) => playlist_url = next,
                    Playlist::Media(segments) => {
                        parts = Some(segments);
                        break;
                    }
                }
            }
            parts.ok_or_else(|| anyhow!("SoundCloud invalid payload: nested master playlists"))?
        };

        let staged = staging.join(format!("stream.{}", kind.extension()));
        self.write_parts(&parts, &staged, session, item_id, cancel_token)
            .await?;
        let mut head = [0u8; 8];
        let read = {
            use tokio::io::AsyncReadExt;
            tokio::fs::File::open(&staged)
                .await?
                .read(&mut head)
                .await?
        };
        check_stream_magic(&head[..read], kind)?;
        Ok((staged, kind))
    }

    /// Portada JPEG/PNG; un fallo no tumba la descarga (la verificación decide).
    async fn cover(&self, url: Option<&str>) -> Option<Vec<u8>> {
        let response = self.client.get(url?).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        let bytes = response.bytes().await.ok()?.to_vec();
        crate::download::id3_writer::Mp3Cover::from_bytes(bytes.clone())
            .is_ok()
            .then_some(bytes)
    }

    /// Etiqueta FLAC y M4A. MP3 lo etiqueta el escritor único del orquestador
    /// (D16); WAV no tiene escritor en el árbol.
    async fn tag(
        &self,
        path: &Path,
        extension: &str,
        request: &DownloadRequest,
        cover: Option<Vec<u8>>,
        db: &SqlitePool,
    ) -> Result<()> {
        let positive = |n: i32| u32::try_from(n).unwrap_or(0);
        match extension {
            "m4a" => {
                let owned = path.to_path_buf();
                tokio::task::spawn_blocking(move || {
                    crate::services::mp4_writer::declare_fragmented_mp4_duration(&owned)
                })
                .await?
                .map_err(|e| anyhow!("SoundCloud invalid payload: {e}"))?;
                let metadata = Mp4Metadata {
                    title: request.track_name.clone(),
                    artist: request.artist_name.clone(),
                    album: request.album_name.clone(),
                    album_artist: request.album_artist.clone(),
                    track_number: positive(request.track_number),
                    track_total: positive(request.total_tracks),
                    disc_number: positive(request.disc_number),
                    disc_total: 1,
                    isrc: request.isrc.clone(),
                    release_date: request.release_date.clone(),
                    cover_data: cover,
                    ..Default::default()
                };
                crate::download::file_io::tag_mp4(path, metadata)
                    .await
                    .map_err(|e| anyhow!("Cannot tag the SoundCloud M4A: {e}"))?;
            }
            "flac" => {
                let mut metadata = syncify_flac_writer::FlacMetadata {
                    title: request.track_name.clone(),
                    artist: request.artist_name.clone(),
                    album: request.album_name.clone(),
                    album_artist: request.album_artist.clone(),
                    track_number: positive(request.track_number),
                    track_total: positive(request.total_tracks),
                    disc_number: positive(request.disc_number),
                    disc_total: 1,
                    isrc: request.isrc.clone(),
                    release_date: request.release_date.clone(),
                    audio_source: Some("SoundCloud".to_string()),
                    cover_data: cover,
                    ..Default::default()
                };
                let prefs = crate::services::tag_writer::load_tag_policy(db).await;
                crate::services::tag_writer::apply_tag_policy(&mut metadata, &prefs);
                let options = crate::services::tag_writer::tag_write_options(&prefs);
                crate::download::file_io::tag_flac(path, metadata, options)
                    .await
                    .map_err(|e| anyhow!("Cannot tag the SoundCloud FLAC: {e}"))?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Descarga la pista `request.service_track_id` con la cuenta indicada (o
    /// la activa).
    pub async fn download_track(
        &self,
        request: &DownloadRequest,
        db: &SqlitePool,
        account_id: Option<i64>,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<DownloadResult> {
        let item_id = &request.item_id;
        PROGRESS_TRACKER.update(DownloadProgress::searching(item_id, "soundcloud"));
        let track_id: i64 = request
            .service_track_id
            .as_deref()
            .and_then(|id| id.trim().parse().ok())
            .ok_or_else(|| anyhow!("NoDownloadableSource: no SoundCloud track id"))?;
        let session = self.session(db, account_id).await?;
        let url = self.api_url(&format!("tracks/{track_id}"))?;
        let track: DownloadableTrack = self.get_json(url, &session).await?;

        if track.streamable == Some(false)
            || matches!(track.policy.as_deref(), Some("BLOCK") | Some("SNIP"))
        {
            bail!("NoDownloadableSource: SoundCloud blocks this track or only offers a preview");
        }

        let lossless =
            syncify_core_domain::quality::QualityPolicy::is_lossless_or_hires(&request.quality);
        let library = Path::new(&request.output_dir);
        let staging = crate::download::staging::StagingDir::create(library, "soundcloud").await?;

        let original = if lossless {
            match self
                .lossless_original(&track, staging.path(), &session, item_id, cancel_token)
                .await
            {
                Ok(original) => original,
                Err(error) if request.allow_fallback && !request.strict_quality => {
                    warn!(%error, "[SoundCloud] original unavailable, using the stream");
                    None
                }
                Err(error) => return Err(error),
            }
        } else {
            None
        };

        let (staged, extension) = match original {
            Some(original) => original,
            None => {
                if lossless && (!request.allow_fallback || request.strict_quality) {
                    bail!("RejectedQuality: SoundCloud has no lossless original for this track");
                }
                let (path, kind) = self
                    .stream_to_staging(&track, staging.path(), &session, item_id, cancel_token)
                    .await?;
                (path, kind.extension())
            }
        };

        PROGRESS_TRACKER.update(DownloadProgress::finalizing(item_id));
        let cover = if request.embed_artwork && matches!(extension, "m4a" | "flac") {
            let url = request
                .cover_url
                .clone()
                .or_else(|| normalize_soundcloud_artwork_url(track.track.artwork_url.as_deref()));
            self.cover(url.as_deref()).await
        } else {
            None
        };
        self.tag(&staged, extension, request, cover, db).await?;

        let physical = crate::download::file_io::inspect_audio(&staged).await;
        let final_path = final_path(library, request, track_id, extension, &staged).await;
        crate::download::promotion::promote_file(&staged, &final_path).await?;
        staging.close().await;
        info!(
            track_id,
            format = extension,
            "[SoundCloud] delivery complete"
        );

        Ok(DownloadResult {
            file_path: final_path.to_string_lossy().to_string(),
            bit_depth: physical.as_ref().map_or(16, |p| p.bit_depth),
            sample_rate: physical.as_ref().map_or(44_100, |p| p.sample_rate),
            physical_audio: physical,
            title: request.track_name.clone(),
            artist: request.artist_name.clone(),
            album: request.album_name.clone(),
            release_date: request.release_date.clone(),
            track_number: request.track_number,
            disc_number: request.disc_number,
            isrc: request.isrc.clone(),
            item_isrc: track.track.isrc().map(str::to_string),
            item_duration_secs: track
                .full_duration
                .or(Some(track.track.duration))
                .filter(|ms| *ms > 0)
                .map(|ms| ms as f64 / 1000.0),
            item_service_track_id: Some(track_id.to_string()),
            service: "soundcloud".to_string(),
            account_id: Some(session.account_id),
            ..Default::default()
        })
    }
}

/// `Artista - Título.ext`; con el id de SoundCloud si ese nombre ya es de otro
/// contenido.
async fn final_path(
    library: &Path,
    request: &DownloadRequest,
    track_id: i64,
    extension: &str,
    staged: &Path,
) -> PathBuf {
    let clean = crate::services::tidal_pipeline::sanitize_filename_component;
    let stem = format!(
        "{} - {}",
        clean(&request.artist_name),
        clean(&request.track_name)
    );
    let plain = library.join(format!("{stem}.{extension}"));
    let (candidate, staged) = (plain.clone(), staged.to_path_buf());
    let taken = tokio::task::spawn_blocking(move || {
        candidate.exists()
            && !crate::download::promotion::same_content_blocking(&candidate, &staged)
    })
    .await
    .unwrap_or(true);
    if taken {
        library.join(format!("{stem} [soundcloud-{track_id}].{extension}"))
    } else {
        plain
    }
}

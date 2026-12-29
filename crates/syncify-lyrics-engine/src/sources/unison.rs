//! Fuente `unison`: letras TTML de la comunidad de Better Lyrics, con cantantes
//! y coros (ADR-0030). Sin credenciales.
//!
//! La licencia (Unison Community License 1.0) obliga a mostrar el crédito
//! enlazado, con quien envió la letra, allí donde se muestre: por eso el crédito
//! viaja dentro del TTML guardado y solo se acepta `format: ttml`.

use std::time::Duration;

use anyhow::{anyhow, Result};
use reqwest::header::{RETRY_AFTER, USER_AGENT};
use reqwest::StatusCode;
use serde::Deserialize;
use tracing::{debug, info};

use super::super::client::LyricsClient;
use super::lyricsplus::response_from_vocals;
use crate::types::{LyricsResponse, ReleaseHints};
use syncify_lyrics_domain::vocals::MAX_TTML_BYTES;
use syncify_lyrics_domain::{
    match_percent, LyricsCredit, MatchedTrack, VocalLyrics, MIN_MATCH_PERCENT,
};

const UNISON_BASE: &str = "https://unison.betterlyrics.org";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
/// El TTML va dentro de un JSON, que escapa comillas y saltos de línea.
const MAX_BODY_BYTES: usize = MAX_TTML_BYTES * 2;
/// La misma tolerancia que las demás Fuentes.
const MAX_DURATION_DRIFT_SEC: f64 = 8.0;
/// `linked_video` es la letra de otro vídeo de la canción: sus tiempos solo
/// valen si dura lo mismo.
const MAX_LINKED_DRIFT_SEC: f64 = 2.0;

#[derive(Deserialize)]
struct UnisonEnvelope {
    data: Option<UnisonLyrics>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnisonLyrics {
    video_id: Option<String>,
    song: Option<String>,
    artist: Option<String>,
    duration: Option<f64>,
    lyrics: Option<String>,
    format: Option<String>,
    matched_by: Option<String>,
    submitter: Option<UnisonSubmitter>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnisonSubmitter {
    key_id: Option<String>,
    display_name: Option<String>,
}

impl LyricsClient {
    pub(crate) async fn fetch_unison(
        &self,
        artist: &str,
        track: &str,
        release: ReleaseHints<'_>,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        self.fetch_unison_from(UNISON_BASE, artist, track, release, duration_sec)
            .await
    }

    /// Por ISRC y, si no hay letra usable, por título y artista.
    pub(crate) async fn fetch_unison_from(
        &self,
        base: &str,
        artist: &str,
        track: &str,
        release: ReleaseHints<'_>,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        if let Some(isrc) = release.clean_isrc() {
            let query = [("isrc", isrc)];
            match self
                .unison_lookup(base, &query, artist, track, duration_sec)
                .await?
            {
                Ok(lyrics) => return Ok(lyrics),
                Err(reason) => debug!("[Unison] ISRC lookup unusable: {reason}"),
            }
        }
        let mut query = vec![("song", track.to_string()), ("artist", artist.to_string())];
        if let Some(album) = release.clean_album() {
            query.push(("album", album.to_string()));
        }
        if duration_sec > 0.0 {
            query.push(("duration", format!("{duration_sec:.0}")));
        }
        self.unison_lookup(base, &query, artist, track, duration_sec)
            .await?
            .map_err(|reason| anyhow!("No lyrics found on Unison: {reason}"))
    }

    /// `Err` exterior: la Fuente no respondió y no tiene sentido insistir.
    /// `Err` interior: respondió, pero no hay letra usable para esta pista.
    async fn unison_lookup(
        &self,
        base: &str,
        query: &[(&str, String)],
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<Result<LyricsResponse, String>> {
        let query: Vec<String> = query
            .iter()
            .map(|(name, value)| format!("{name}={}", urlencoding::encode(value)))
            .collect();
        self.hooks.wait_rate_limit("unison").await;
        let request = self
            .client
            .get(format!("{base}/lyrics?{}", query.join("&")))
            .header(USER_AGENT, "Syncify/1.0")
            .timeout(REQUEST_TIMEOUT);
        let mut response = request
            .send()
            .await
            .map_err(|error| anyhow!("Unison request failed: {}", error.without_url()))?;

        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(Err("not in the catalogue".to_string()));
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            let seconds = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.trim().parse::<u64>().ok())
                .unwrap_or(5)
                .clamp(1, 60);
            self.hooks
                .penalize_rate_limit("unison", Duration::from_secs(seconds))
                .await;
        }
        if !status.is_success() {
            return Err(anyhow!("Unison request failed: HTTP {status}"));
        }

        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| anyhow!("Unison request failed: {}", error.without_url()))?
        {
            if body.len() + chunk.len() > MAX_BODY_BYTES {
                return Err(anyhow!("Unison response parse failed: body too large"));
            }
            body.extend_from_slice(&chunk);
        }
        let envelope: UnisonEnvelope = serde_json::from_slice(&body)
            .map_err(|error| anyhow!("Unison response parse failed: {error}"))?;
        let Some(found) = envelope.data else {
            return Ok(Err("empty answer".to_string()));
        };
        let usable = found.into_response(artist, track, duration_sec);
        if let Ok(lyrics) = &usable {
            info!(
                "[Unison] Acquired {} lyrics for {artist} - {track} ({} lines)",
                lyrics.sync_type,
                lyrics.lines.len()
            );
        }
        Ok(usable)
    }
}

impl UnisonLyrics {
    fn into_response(
        self,
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<LyricsResponse, String> {
        let matched = MatchedTrack {
            title: self.song.clone(),
            artist: self.artist.clone(),
            duration_sec: self.duration,
        };
        if let Some(percent) = match_percent(artist, track, duration_sec, &matched)
            .filter(|percent| *percent < MIN_MATCH_PERCENT)
        {
            return Err(format!("another song ({percent}% match)"));
        }
        let linked = self.matched_by.as_deref() == Some("linked_video");
        let tolerance = if linked {
            MAX_LINKED_DRIFT_SEC
        } else {
            MAX_DURATION_DRIFT_SEC
        };
        let drift = self
            .duration
            .filter(|found| *found > 0.0 && duration_sec > 0.0)
            .map(|found| (found - duration_sec).abs());
        if drift.is_some_and(|drift| drift > tolerance) || (linked && drift.is_none()) {
            return Err("duration mismatch".to_string());
        }
        if !self
            .format
            .as_deref()
            .is_some_and(|format| format.eq_ignore_ascii_case("ttml"))
        {
            return Err("not TTML".to_string());
        }
        let mut vocals = VocalLyrics::parse_ttml(self.lyrics.as_deref().unwrap_or_default())
            .map_err(|error| error.to_string())?;
        vocals.credit = Some(self.credit());
        Ok(LyricsResponse {
            provider: "Unison".to_string(),
            source: "unison.betterlyrics.org".to_string(),
            matched: Some(matched),
            ..response_from_vocals(vocals)
        })
    }

    fn credit(&self) -> LyricsCredit {
        let page = |section: &str, id: Option<&String>| {
            id.map(|id| id.trim())
                .filter(|id| !id.is_empty())
                .map(|id| format!("{UNISON_BASE}/{section}/{}", urlencoding::encode(id)))
        };
        let submitter = self.submitter.as_ref();
        let by = submitter
            .and_then(|submitter| submitter.display_name.as_deref())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        LyricsCredit {
            source: "Unison".to_string(),
            url: page("song", self.video_id.as_ref()).unwrap_or_else(|| UNISON_BASE.to_string()),
            by_url: by
                .as_ref()
                .and_then(|_| page("curator", submitter?.key_id.as_ref())),
            by,
        }
    }
}

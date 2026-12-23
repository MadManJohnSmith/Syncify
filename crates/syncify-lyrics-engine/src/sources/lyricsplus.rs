//! Fuente `lyricsplus`: letras synced del backend público de LyricsPlus
//! (proyecto YouLy+), que agrega Apple Music, Spotify, Deezer, QQ y Musixmatch
//! y devuelve la de mejor sincronía en un único formato V2.
//!
//! El despliegue antiguo (`lyricsplus-api.vercel.app/v1/search`) fue eliminado;
//! el contrato vigente es `GET /v2/lyrics/get?title=&artist=&duration=` contra
//! la lista de servidores que publica la propia extensión YouLy+ (2026-12-11).

use std::time::Duration;

use anyhow::{anyhow, Result};
use reqwest::StatusCode;
use serde_json::Value;
use tracing::{debug, info};

use super::super::client::LyricsClient;
pub(crate) use crate::quality::tokens_split_words;
use crate::types::{LyricsLine, LyricsResponse};
use syncify_lyrics_domain::{
    ms_to_lrc_timestamp, simplify_track_name, MatchedTrack, KARAOKE_SYLLABLE_SYNC_FORMAT,
};

/// Servidores del backend en orden de preferencia. Solo se pasa al siguiente
/// cuando el anterior no responde con un veredicto (transporte, 5xx, túnel de
/// Cloudflare caído); un 404 JSON es la respuesta definitiva «no hay letra».
pub(crate) const LYRICSPLUS_SERVERS: &[&str] = &[
    "https://lyricsplus.binimum.org",
    "https://lyricsplus.prjktla.my.id",
    "https://lyricsplus.prjktla.workers.dev",
];

const SERVER_TIMEOUT: Duration = Duration::from_secs(8);

/// El backend elige su fuente por título/artista y no valida la duración que se
/// le envía: una versión de otra duración no es la misma grabación.
const MAX_DURATION_DRIFT_SEC: f64 = 8.0;

/// Mínimo de líneas para dar por buena una letra (descarta basura de 1-3 líneas).
const MIN_LINES: usize = 4;

impl LyricsClient {
    /// Fetch lyrics from the LyricsPlus V2 API without album disambiguation.
    pub async fn fetch_lyricsplus(
        &self,
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        self.fetch_lyricsplus_with_album(artist, track, None, duration_sec)
            .await
    }

    /// Fetch lyrics from the LyricsPlus V2 API, retrying once with a simplified
    /// title (and without album) when the exact lookup returns a clean miss.
    pub async fn fetch_lyricsplus_with_album(
        &self,
        artist: &str,
        track: &str,
        album: Option<&str>,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        let clean_album = album.map(str::trim).filter(|a| !a.is_empty());
        match self
            .fetch_lyricsplus_once(artist, track, clean_album, duration_sec)
            .await
        {
            Ok(lyrics) => Ok(lyrics),
            Err(first_err) => {
                let msg = first_err.to_string();
                let is_retryable_miss = msg.starts_with("No lyrics found on LyricsPlus")
                    || msg.contains("duration mismatch")
                    || msg.contains("insufficient lines")
                    || msg.contains("not synchronized");
                if !is_retryable_miss {
                    return Err(first_err);
                }
                let simplified = simplify_track_name(track);
                let retry_title = if !simplified.is_empty() && simplified != track {
                    simplified.as_str()
                } else {
                    track
                };
                if retry_title == track && clean_album.is_none() {
                    return Err(first_err);
                }
                debug!(
                    "[LyricsPlus] Retrying '{}' - '{}' with simplified title '{}' (no album)",
                    artist, track, retry_title
                );
                self.fetch_lyricsplus_once(artist, retry_title, None, duration_sec)
                    .await
            }
        }
    }

    async fn fetch_lyricsplus_once(
        &self,
        artist: &str,
        track: &str,
        album: Option<&str>,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        let mut last_failure = String::from("no server answered");

        for base in LYRICSPLUS_SERVERS {
            self.hooks.wait_rate_limit("lyricsplus").await;
            let url = lyricsplus_request_url(base, artist, track, album, duration_sec);
            let response = tokio::time::timeout(
                SERVER_TIMEOUT,
                self.client
                    .get(&url)
                    .header("User-Agent", "Mozilla/5.0")
                    .send(),
            )
            .await;

            let res = match response {
                Ok(Ok(res)) => res,
                Ok(Err(error)) => {
                    last_failure = format!("{}: transport error ({})", base, error.without_url());
                    debug!("[LyricsPlus] {last_failure}");
                    continue;
                }
                Err(_) => {
                    last_failure =
                        format!("{}: timed out after {}ms", base, SERVER_TIMEOUT.as_millis());
                    debug!("[LyricsPlus] {last_failure}");
                    continue;
                }
            };

            let status = res.status();
            if status == StatusCode::OK {
                let json: Value = res
                    .json()
                    .await
                    .map_err(|e| anyhow!("LyricsPlus response parse failed: {}", e))?;
                let host = base.trim_start_matches("https://");
                let lyrics = parse_lyricsplus_v2(&json, duration_sec, host)?;
                info!(
                    "[LyricsPlus] Acquired {} lyrics for {} - {} ({} lines) from {}",
                    lyrics.sync_type,
                    artist,
                    track,
                    lyrics.lines.len(),
                    host
                );
                return Ok(lyrics);
            }

            if status == StatusCode::TOO_MANY_REQUESTS {
                let delay_secs = res
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(3)
                    .clamp(1, 3);
                self.hooks
                    .penalize_rate_limit("lyricsplus", Duration::from_secs(delay_secs))
                    .await;
                return Err(anyhow!("LyricsPlus search failed: HTTP {}", status));
            }

            // The real backend answers a miss with a JSON error body; a bare
            // 404 (Cloudflare 1042, a removed deployment) is not a verdict.
            let body = res.text().await.unwrap_or_default();
            if status == StatusCode::NOT_FOUND && is_lyricsplus_miss(&body) {
                return Err(anyhow!(
                    "No lyrics found on LyricsPlus for {} - {}",
                    artist,
                    track
                ));
            }

            last_failure = format!("{}: HTTP {}", base, status);
            debug!("[LyricsPlus] {last_failure}");
        }

        Err(anyhow!(
            "LyricsPlus request failed: no server answered ({})",
            last_failure
        ))
    }
}

pub(crate) fn lyricsplus_request_url(
    base: &str,
    artist: &str,
    track: &str,
    album: Option<&str>,
    duration_sec: f64,
) -> String {
    let mut url = format!(
        "{}/v2/lyrics/get?title={}&artist={}",
        base,
        urlencoding::encode(track),
        urlencoding::encode(artist)
    );
    if let Some(album_name) = album.map(str::trim).filter(|a| !a.is_empty()) {
        url.push_str(&format!("&album={}", urlencoding::encode(album_name)));
    }
    if duration_sec > 0.0 {
        url.push_str(&format!("&duration={:.3}", duration_sec));
    }
    url
}

/// Un 404 con cuerpo JSON `{"error": ...}` es el «no encontrado» del backend.
pub(crate) fn is_lyricsplus_miss(body: &str) -> bool {
    serde_json::from_str::<Value>(body)
        .ok()
        .is_some_and(|json| json.get("error").is_some())
}

/// `<mm:ss.xx>` de una marca de palabra, con el mismo redondeo que las demás
/// Fuentes (derivada de `ms_to_lrc_timestamp`).
fn word_stamp(ms: i64) -> String {
    let line_stamp = ms_to_lrc_timestamp(ms);
    format!("<{}>", &line_stamp[1..line_stamp.len() - 1])
}

fn millis(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|v| v.round() as i64))
}

/// Convierte el payload V2 de LyricsPlus a nuestra respuesta.
///
/// `type` puede ser `Word` (cada línea trae `syllabus` con marcas por palabra o
/// sílaba), `Line` o `None`. Los tokens que solo son espacio se pliegan al
/// token anterior para que el ELRC quede como el del resto de Fuentes.
pub(crate) fn parse_lyricsplus_v2(
    json: &Value,
    duration_sec: f64,
    server_host: &str,
) -> Result<LyricsResponse> {
    let kind = json["type"].as_str().unwrap_or("None");
    if kind.eq_ignore_ascii_case("none") {
        return Err(anyhow!("LyricsPlus: lyrics are not synchronized"));
    }
    let items = json["lyrics"]
        .as_array()
        .ok_or_else(|| anyhow!("No lyrics field in LyricsPlus response"))?;

    // Seconds in every payload seen; a value no song reaches in seconds is ms.
    let found_sec = json["processingTime"]["selectedSongMetadata"]["duration"]
        .as_f64()
        .map(|found| {
            if found > 10_000.0 {
                found / 1000.0
            } else {
                found
            }
        });
    if let Some(found) = found_sec {
        if duration_sec > 0.0
            && found > 0.0
            && (found - duration_sec).abs() > MAX_DURATION_DRIFT_SEC
        {
            return Err(anyhow!(
                "LyricsPlus: duration mismatch ({:.0}s found vs {:.0}s expected)",
                found,
                duration_sec
            ));
        }
    }

    let word_synced = kind.eq_ignore_ascii_case("word") || kind.eq_ignore_ascii_case("syllable");
    let mut rows: Vec<(LyricsLine, Option<String>)> = Vec::new();
    let mut syllable_synced = false;
    for item in items {
        let Some(start_ms) = millis(&item["time"]) else {
            continue;
        };
        let text = item["text"].as_str().unwrap_or("").trim().to_string();
        if text.is_empty() {
            continue;
        }
        let end_time_ms = millis(&item["duration"]).map(|d| start_ms + d);

        let elrc = word_synced
            .then(|| elrc_line(start_ms, item["syllabus"].as_array().map(Vec::as_slice)))
            .flatten()
            .map(|(elrc, splits_words)| {
                syllable_synced |= splits_words;
                elrc
            });
        rows.push((
            LyricsLine {
                start_time_ms: start_ms,
                words: text,
                end_time_ms,
            },
            elrc,
        ));
    }
    rows.sort_by_key(|(line, _)| line.start_time_ms);

    if rows.len() < MIN_LINES {
        return Err(anyhow!("LyricsPlus: insufficient lines ({})", rows.len()));
    }

    let karaoke = rows.iter().any(|(_, elrc)| elrc.is_some());
    let elrc_content = karaoke.then(|| {
        let mut buf = String::new();
        for (line, elrc) in &rows {
            match elrc {
                Some(elrc) => buf.push_str(elrc),
                // A line the backend could not time per word keeps one tag.
                None => buf.push_str(&format!(
                    "{}{}{}",
                    ms_to_lrc_timestamp(line.start_time_ms),
                    word_stamp(line.start_time_ms),
                    line.words
                )),
            }
            buf.push('\n');
        }
        buf
    });

    Ok(LyricsResponse {
        lines: rows.into_iter().map(|(line, _)| line).collect(),
        sync_type: if karaoke && syllable_synced {
            KARAOKE_SYLLABLE_SYNC_FORMAT.to_string()
        } else if karaoke {
            "KARAOKE_WORD_SYNCED".to_string()
        } else {
            "LINE_SYNCED".to_string()
        },
        instrumental: false,
        plain_lyrics: None,
        provider: if karaoke {
            "LyricsPlus Karaoke".to_string()
        } else {
            "LyricsPlus".to_string()
        },
        source: server_host.to_string(),
        elrc_content,
        // El backend solo dice la duración de la pista que eligió.
        matched: found_sec.map(|sec| MatchedTrack {
            duration_sec: Some(sec),
            ..MatchedTrack::default()
        }),
    })
}

/// Línea ELRC (`[mm:ss.xx]<mm:ss.xx>palabra<mm:ss.xx>palabra…`) de un `syllabus`
/// y si algún token parte una palabra (nivel sílaba); `None` si no trae ningún
/// token con texto.
fn elrc_line(start_ms: i64, syllabus: Option<&[Value]>) -> Option<(String, bool)> {
    let mut tokens: Vec<(i64, String)> = Vec::new();
    for syllable in syllabus? {
        let piece = syllable["text"].as_str().unwrap_or("");
        if piece.trim().is_empty() {
            if let Some((_, previous)) = tokens.last_mut() {
                if !piece.is_empty() && !previous.ends_with(char::is_whitespace) {
                    previous.push(' ');
                }
            }
            continue;
        }
        let time = millis(&syllable["time"]).unwrap_or(start_ms);
        tokens.push((time, piece.to_string()));
    }
    if tokens.is_empty() {
        return None;
    }

    let splits_words = tokens_split_words(tokens.iter().map(|(_, piece)| piece.as_str()));
    let mut line = ms_to_lrc_timestamp(start_ms);
    for (time, piece) in &tokens {
        line.push_str(&word_stamp(*time));
        line.push_str(piece);
    }
    Some((line.trim_end().to_string(), splits_words))
}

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
use crate::types::{LyricsLine, LyricsResponse, ReleaseHints};
use syncify_lyrics_domain::{
    ms_to_lrc_timestamp, simplify_track_name, MatchedTrack, VocalAgent, VocalLine, VocalLyrics,
    VocalWord, KARAOKE_SYLLABLE_SYNC_FORMAT,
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
    /// title (and without album or ISRC) when the exact lookup returns a clean miss.
    pub async fn fetch_lyricsplus_with_album<'a>(
        &self,
        artist: &str,
        track: &str,
        release: impl Into<ReleaseHints<'a>>,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        let release = release.into();
        match self
            .fetch_lyricsplus_once(artist, track, release, duration_sec)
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
                if retry_title == track
                    && release.clean_album().is_none()
                    && release.clean_isrc().is_none()
                {
                    return Err(first_err);
                }
                debug!(
                    "[LyricsPlus] Retrying '{}' - '{}' with simplified title '{}' (no album, no ISRC)",
                    artist, track, retry_title
                );
                self.fetch_lyricsplus_once(
                    artist,
                    retry_title,
                    ReleaseHints::default(),
                    duration_sec,
                )
                .await
            }
        }
    }

    async fn fetch_lyricsplus_once(
        &self,
        artist: &str,
        track: &str,
        release: ReleaseHints<'_>,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        let mut last_failure = String::from("no server answered");

        for base in LYRICSPLUS_SERVERS {
            self.hooks.wait_rate_limit("lyricsplus").await;
            let url = lyricsplus_request_url(base, artist, track, release, duration_sec);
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

pub(crate) fn lyricsplus_request_url<'a>(
    base: &str,
    artist: &str,
    track: &str,
    release: impl Into<ReleaseHints<'a>>,
    duration_sec: f64,
) -> String {
    let release = release.into();
    let mut url = format!(
        "{}/v2/lyrics/get?title={}&artist={}",
        base,
        urlencoding::encode(track),
        urlencoding::encode(artist)
    );
    if let Some(album_name) = release.clean_album() {
        url.push_str(&format!("&album={}", urlencoding::encode(album_name)));
    }
    if duration_sec > 0.0 {
        url.push_str(&format!("&duration={:.3}", duration_sec));
    }
    if let Some(isrc) = release.clean_isrc() {
        url.push_str(&format!("&isrc={isrc}"));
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

    // El backend solo dice la duración de la pista que eligió.
    let matched = found_sec.map(|sec| MatchedTrack {
        duration_sec: Some(sec),
        ..MatchedTrack::default()
    });
    // Con voces o coros, las copias sin roles salen del mismo modelo que el TTML.
    let vocals = vocal_lyrics(json, items, word_synced);
    if vocals.has_roles() {
        let source = server_host.to_string();
        return Ok(LyricsResponse {
            provider: if vocals.word_timed {
                "LyricsPlus Karaoke".to_string()
            } else {
                "LyricsPlus".to_string()
            },
            source,
            matched,
            ..response_from_vocals(vocals)
        });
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
        matched,
        vocals: None,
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

/// Voces y coros del payload V2: `metadata.agents`, `element.singer` y las dos
/// formas de `isBackground` (línea entera o sílaba suelta).
fn vocal_lyrics(json: &Value, items: &[Value], word_synced: bool) -> VocalLyrics {
    let agents = json["metadata"]["agents"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, agent)| VocalAgent::new(id, agent["type"].as_str()))
        .collect();
    let lines = items
        .iter()
        .filter_map(|item| {
            let begin_ms = millis(&item["time"])?;
            let text = item["text"].as_str().unwrap_or("").trim();
            if text.is_empty() {
                return None;
            }
            let element = &item["element"];
            let all_backing = element["isBackground"].as_bool().unwrap_or(false);
            let mut line = VocalLine {
                begin_ms,
                end_ms: millis(&item["duration"]).map(|duration| begin_ms + duration),
                agent: element["singer"]
                    .as_str()
                    .filter(|singer| !singer.is_empty())
                    .map(str::to_string),
                ..VocalLine::default()
            };
            let syllables = item["syllabus"].as_array().filter(|_| word_synced);
            for syllable in syllables.into_iter().flatten() {
                let begin_ms = millis(&syllable["time"]).unwrap_or(begin_ms);
                let backing = all_backing || syllable["isBackground"].as_bool().unwrap_or(false);
                let words = if backing {
                    &mut line.backing
                } else {
                    &mut line.words
                };
                let piece = syllable["text"].as_str().unwrap_or("");
                match words.last_mut() {
                    Some(previous) if piece.trim().is_empty() => {
                        if !piece.is_empty() && !previous.text.ends_with(char::is_whitespace) {
                            previous.text.push(' ');
                        }
                    }
                    _ if piece.trim().is_empty() => {}
                    _ => words.push(VocalWord {
                        begin_ms,
                        end_ms: millis(&syllable["duration"]).map(|d| begin_ms + d),
                        text: piece.to_string(),
                    }),
                }
            }
            if line.words.is_empty() && line.backing.is_empty() {
                let words = if all_backing {
                    &mut line.backing
                } else {
                    &mut line.words
                };
                words.push(VocalWord {
                    begin_ms,
                    end_ms: line.end_ms,
                    text: text.to_string(),
                });
            }
            Some(line)
        })
        .collect();
    VocalLyrics {
        agents,
        lines,
        word_timed: word_synced
            && items
                .iter()
                .any(|item| item["syllabus"].as_array().is_some_and(|s| !s.is_empty())),
        credit: None,
    }
    .normalized()
}

/// Respuesta cuyas copias sin roles (líneas y LRC mejorado) salen de `vocals`.
/// Quien llama pone la Fuente y la pista encontrada.
pub(crate) fn response_from_vocals(vocals: VocalLyrics) -> LyricsResponse {
    let elrc_content = vocals.to_elrc();
    let splits_words = vocals.word_texts().any(tokens_split_words);
    LyricsResponse {
        lines: vocals.plain_lines().into_iter().map(Into::into).collect(),
        sync_type: match (&elrc_content, splits_words) {
            (Some(_), true) => KARAOKE_SYLLABLE_SYNC_FORMAT,
            (Some(_), false) => "KARAOKE_WORD_SYNCED",
            (None, _) => "LINE_SYNCED",
        }
        .to_string(),
        instrumental: false,
        plain_lyrics: None,
        provider: String::new(),
        source: String::new(),
        elrc_content,
        matched: None,
        vocals: Some(vocals),
    }
}

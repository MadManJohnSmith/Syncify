//! Fuente `netease_synced`: letras synced (klyric preferido sobre lrc) del
//! API de NetEase Cloud Music, con casación por título y duración.

use anyhow::{anyhow, Result};
use tracing::{debug, info};

use super::super::client::LyricsClient;
use crate::quality::tokens_split_words;
use crate::refine::{best_match, ProbeTarget};
use crate::types::{LyricsLine, LyricsResponse};
use syncify_lyrics_domain::{
    ms_to_lrc_timestamp, parse_lrc_line, simplify_track_name, MatchedTrack,
    KARAOKE_SYLLABLE_SYNC_FORMAT,
};

/// Duración en segundos: `/api/search/get` la llama `duration`; otras versiones
/// de la búsqueda, `dt`. Las dos en ms.
fn netease_duration_sec(song: &serde_json::Value) -> Option<f64> {
    song["dt"]
        .as_f64()
        .or_else(|| song["duration"].as_f64())
        .filter(|ms| *ms > 0.0)
        .map(|ms| ms / 1000.0)
}

/// Pista que describe un resultado de la búsqueda de NetEase.
pub(crate) fn netease_matched(song: &serde_json::Value) -> MatchedTrack {
    let artists = song["artists"].as_array().or_else(|| song["ar"].as_array());
    let artist = artists.map(|list| {
        list.iter()
            .filter_map(|artist| artist["name"].as_str())
            .collect::<Vec<_>>()
            .join(", ")
    });
    MatchedTrack {
        title: song["name"].as_str().map(str::to_string),
        artist,
        duration_sec: netease_duration_sec(song),
    }
}

fn word_stamp(ms: i64) -> String {
    let line_stamp = ms_to_lrc_timestamp(ms);
    format!("<{}>", &line_stamp[1..line_stamp.len() - 1])
}

/// Parsea el formato `yrc` de NetEase (`[line_ms,dur_ms](word_ms,dur_ms,0)texto...`).
/// Busca marcadores `(\d+,\d+,\d+)` para no romper paréntesis literales en la letra.
pub(crate) fn parse_netease_yrc(yrc: &str) -> (Vec<LyricsLine>, String, bool) {
    let re_line = match regex::Regex::new(r"^\[(\d+),(\d+)\](.*)$") {
        Ok(r) => r,
        Err(_) => return (Vec::new(), String::new(), false),
    };
    let re_token = match regex::Regex::new(r"\((\d+),(\d+),\d+\)") {
        Ok(r) => r,
        Err(_) => return (Vec::new(), String::new(), false),
    };

    let mut rows: Vec<(LyricsLine, String)> = Vec::new();
    let mut syllable_synced = false;

    for raw in yrc.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('{') {
            continue;
        }
        let Some(caps) = re_line.captures(trimmed) else {
            continue;
        };
        let Ok(line_start_ms) = caps[1].parse::<i64>() else {
            continue;
        };
        let line_dur_ms = caps[2].parse::<i64>().ok();
        let body = caps.get(3).map_or("", |m| m.as_str());

        let matches: Vec<_> = re_token.captures_iter(body).collect();
        if matches.is_empty() {
            continue;
        }

        let mut elrc_line = ms_to_lrc_timestamp(line_start_ms);
        let mut line_text = String::new();
        let mut token_texts: Vec<&str> = Vec::with_capacity(matches.len());
        let mut word_end_ms: Option<i64> = None;

        for (idx, cap) in matches.iter().enumerate() {
            let full = cap.get(0).expect("full match");
            let text_start = full.end();
            let text_end = matches
                .get(idx + 1)
                .and_then(|next| next.get(0))
                .map_or(body.len(), |m| m.start());
            let piece = &body[text_start..text_end];
            let Ok(word_ms) = cap[1].parse::<i64>() else {
                continue;
            };
            let word_dur = cap[2].parse::<i64>().unwrap_or(0);
            if !piece.trim().is_empty() {
                word_end_ms = word_ms.checked_add(word_dur).filter(|_| word_dur > 0);
            }
            elrc_line.push_str(&word_stamp(word_ms));
            elrc_line.push_str(piece);
            line_text.push_str(piece);
            if !piece.is_empty() {
                token_texts.push(piece);
            }
        }

        let clean_text = line_text.trim();
        if !clean_text.is_empty() {
            syllable_synced |= tokens_split_words(token_texts);
            rows.push((
                LyricsLine {
                    start_time_ms: line_start_ms,
                    words: clean_text.to_string(),
                    // El fin de la última palabra; el de la línea suele llegar
                    // hasta la siguiente, silencio incluido.
                    end_time_ms: word_end_ms.or(line_dur_ms.map(|d| line_start_ms + d)),
                },
                elrc_line,
            ));
        }
    }

    rows.sort_by_key(|(line, _)| line.start_time_ms);
    let mut elrc_buf = String::new();
    let mut lines = Vec::with_capacity(rows.len());
    for (line, elrc_line) in rows {
        lines.push(line);
        elrc_buf.push_str(&elrc_line);
        elrc_buf.push('\n');
    }
    (lines, elrc_buf, syllable_synced)
}

impl LyricsClient {
    /// Fetch lyrics from NetEase Cloud Music API with duration matching and simplified-title retry.
    pub async fn fetch_netease_lyrics(
        &self,
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        match self
            .fetch_netease_lyrics_once(artist, track, duration_sec)
            .await
        {
            Ok(lyrics) => Ok(lyrics),
            Err(first_err) => {
                let msg = first_err.to_string();
                let is_miss = msg.contains("no songs found")
                    || msg.contains("no title/duration matching")
                    || msg.contains("no synced lyrics content")
                    || msg.contains("parsed 0 lines");
                let simplified = simplify_track_name(track);
                if !is_miss || simplified.is_empty() || simplified == track {
                    return Err(first_err);
                }
                self.fetch_netease_lyrics_once(artist, &simplified, duration_sec)
                    .await
            }
        }
    }

    async fn fetch_netease_lyrics_once(
        &self,
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        let query = format!("{} {}", artist, track);
        let search_url = format!(
            "https://music.163.com/api/search/get?s={}&type=1&offset=0&limit=5",
            urlencoding::encode(&query)
        );

        let res = self
            .client
            .get(&search_url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .header("Referer", "https://music.163.com")
            .send()
            .await
            .map_err(|e| anyhow!("NetEase search request failed: {}", e))?;

        let json: serde_json::Value = res
            .json()
            .await
            .map_err(|e| anyhow!("NetEase search parse failed: {}", e))?;

        let songs = json["result"]["songs"]
            .as_array()
            .ok_or_else(|| anyhow!("No songs in NetEase search response"))?;

        if songs.is_empty() {
            return Err(anyhow!(
                "NetEase: no songs found for {} - {}",
                artist,
                track
            ));
        }

        let track_lower = simplify_track_name(track).to_lowercase();
        let track_words: Vec<&str> = track_lower
            .split_whitespace()
            .filter(|w| w.len() >= 3)
            .collect();

        // Find song candidate matching expected duration (tolerance ±3.0s) AND title keyword match
        let fits = songs.iter().filter(|s| {
            let s_name = s["name"].as_str().unwrap_or("").to_lowercase();

            // Title match check: candidate name MUST match or share significant words with searched track
            let title_matches = track_words.is_empty()
                || s_name.contains(&track_lower)
                || track_lower.contains(&s_name)
                || track_words.iter().any(|w| s_name.contains(w));

            if !title_matches {
                debug!("[NetEase] Skipping generic song candidate '{}' - title mismatch for expected track '{}'", s_name, track);
                return false;
            }

            let dt_sec = netease_duration_sec(s).unwrap_or(0.0);
            if duration_sec > 0.0 && dt_sec > 0.0 && (dt_sec - duration_sec).abs() > 3.0 {
                debug!("[NetEase] Skipping song candidate '{}' - duration mismatch ({:.1}s vs expected {:.1}s)", s_name, dt_sec, duration_sec);
                return false;
            }
            true
        });
        let target = ProbeTarget {
            artist,
            title: track,
            duration_sec,
            karaoke_sec: None,
        };
        let song = best_match(fits, netease_matched, &target).ok_or_else(|| {
            anyhow!(
                "NetEase: no title/duration matching songs for {} - {}",
                artist,
                track
            )
        })?;
        let song_id = song["id"]
            .as_i64()
            .ok_or_else(|| anyhow!("Missing NetEase song id"))?;

        // Fetch lyrics (including yrc syllable timings when available)
        let lyric_url = format!(
            "https://music.163.com/api/song/lyric?id={}&lv=-1&kv=-1&tv=-1&yv=-1",
            song_id
        );

        let l_res = self
            .client
            .get(&lyric_url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
            )
            .header("Referer", "https://music.163.com")
            .send()
            .await
            .map_err(|e| anyhow!("NetEase lyric request failed: {}", e))?;

        let l_json: serde_json::Value = l_res
            .json()
            .await
            .map_err(|e| anyhow!("NetEase lyric parse failed: {}", e))?;

        let yrc = l_json["yrc"]["lyric"].as_str().unwrap_or("");
        if !yrc.trim().is_empty() {
            let (lines, elrc_buf, syllable_synced) = parse_netease_yrc(yrc);
            if !lines.is_empty() {
                info!(
                    "[NetEase] Found {} yrc lyrics for {} - {} ({} lines)",
                    if syllable_synced {
                        "karaoke syllable-synced"
                    } else {
                        "karaoke word-synced"
                    },
                    artist,
                    track,
                    lines.len()
                );
                return Ok(LyricsResponse {
                    lines,
                    sync_type: if syllable_synced {
                        KARAOKE_SYLLABLE_SYNC_FORMAT.to_string()
                    } else {
                        "KARAOKE_WORD_SYNCED".to_string()
                    },
                    instrumental: false,
                    plain_lyrics: None,
                    provider: "NetEase Cloud Music".to_string(),
                    source: "music.163.com".to_string(),
                    elrc_content: Some(elrc_buf),
                    matched: Some(netease_matched(song)),
                    vocals: None,
                });
            }
        }

        let klyric = l_json["klyric"]["lyric"].as_str().unwrap_or("");
        let lrc = l_json["lrc"]["lyric"].as_str().unwrap_or("");

        let raw_lyrics = if !klyric.trim().is_empty() {
            klyric
        } else if !lrc.trim().is_empty() {
            lrc
        } else {
            return Err(anyhow!(
                "NetEase: no synced lyrics content for song {}",
                song_id
            ));
        };

        let is_karaoke = raw_lyrics.contains('<') && raw_lyrics.contains('>');
        let mut raw_lines: Vec<String> = raw_lyrics.lines().map(|s| s.to_string()).collect();

        // Sort lines chronologically by timestamp [mm:ss.xx]
        raw_lines.sort_by_key(|line| parse_lrc_line(line).map_or(0, |l| l.start_time_ms));

        let mut lines = Vec::new();
        let mut sorted_buf = String::new();
        for line in &raw_lines {
            if let Some(parsed) = parse_lrc_line(line) {
                lines.push(parsed.into());
                sorted_buf.push_str(line);
                sorted_buf.push('\n');
            }
        }

        if lines.is_empty() {
            return Err(anyhow!(
                "NetEase: parsed 0 lines from lyrics for {}",
                song_id
            ));
        }

        info!(
            "[NetEase] Found {} lyrics for {} - {} ({} lines)",
            if is_karaoke {
                "karaoke word-synced"
            } else {
                "line-synced"
            },
            artist,
            track,
            lines.len()
        );

        Ok(LyricsResponse {
            lines,
            sync_type: if is_karaoke {
                "KARAOKE_WORD_SYNCED".to_string()
            } else {
                "LINE_SYNCED".to_string()
            },
            instrumental: false,
            plain_lyrics: None,
            provider: "NetEase Cloud Music".to_string(),
            source: "music.163.com".to_string(),
            elrc_content: if is_karaoke { Some(sorted_buf) } else { None },
            matched: Some(netease_matched(song)),
            vocals: None,
        })
    }
}

//! Fuente `kugou`: karaoke word-synced KRC de la base abierta de Kugou, con
//! descifrado XOR + zlib y conversión a Enhanced LRC.

use std::io::Read;

use base64::Engine as _;

use anyhow::{anyhow, Result};
use flate2::read::ZlibDecoder;
use tracing::info;

use super::super::client::LyricsClient;
use crate::quality::tokens_split_words;
use crate::refine::{best_match, ProbeTarget};
use crate::types::{LyricsLine, LyricsResponse};
use syncify_lyrics_domain::{
    ms_to_lrc_timestamp, simplify_track_name, MatchedTrack, KARAOKE_SYLLABLE_SYNC_FORMAT,
};

const KRC_KEY: [u8; 16] = [
    64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
];

fn decrypt_krc_bytes(raw: &[u8]) -> Option<String> {
    if raw.len() <= 4 || &raw[0..4] != b"krc1" {
        return None;
    }
    let body = &raw[4..];
    let mut decrypted = Vec::with_capacity(body.len());
    for (i, &b) in body.iter().enumerate() {
        decrypted.push(b ^ KRC_KEY[i % KRC_KEY.len()]);
    }
    let mut decoder = ZlibDecoder::new(&decrypted[..]);
    let mut s = String::new();
    decoder.read_to_string(&mut s).ok()?;
    Some(s)
}

fn title_overlaps(candidate_title: &str, expected_track: &str) -> bool {
    let expected = simplify_track_name(expected_track).to_lowercase();
    let cand = candidate_title.trim().to_lowercase();
    if expected.is_empty() || cand.is_empty() {
        return true;
    }
    let words: Vec<&str> = expected
        .split_whitespace()
        .filter(|w| w.chars().count() >= 3)
        .collect();
    cand.contains(&expected) || expected.contains(&cand) || words.iter().any(|w| cand.contains(w))
}

/// Pista que describe un candidato de Kugou (duración en ms).
fn kugou_matched(candidate: &serde_json::Value) -> MatchedTrack {
    MatchedTrack {
        title: candidate["song"].as_str().map(str::to_string),
        artist: candidate["singer"].as_str().map(str::to_string),
        duration_sec: candidate["duration"].as_f64().map(|ms| ms / 1000.0),
    }
}

pub(crate) fn select_kugou_candidate<'a>(
    candidates: &'a [serde_json::Value],
    artist: &str,
    track: &str,
    duration_sec: f64,
) -> Option<&'a serde_json::Value> {
    let fits = candidates.iter().filter(|cand| {
        let cand_dur_ms = cand["duration"].as_f64().unwrap_or(0.0);
        if duration_sec > 0.0
            && cand_dur_ms > 0.0
            && (cand_dur_ms - duration_sec * 1000.0).abs() > 8000.0
        {
            return false;
        }
        let cand_title = cand["song"].as_str().unwrap_or("");
        cand_title.trim().is_empty() || title_overlaps(cand_title, track)
    });
    let target = ProbeTarget {
        artist,
        title: track,
        duration_sec,
        karaoke_sec: None,
    };
    best_match(fits, kugou_matched, &target)
}

pub(crate) fn parse_krc_to_elrc(krc_text: &str) -> (Vec<LyricsLine>, String, bool) {
    let mut lines = Vec::new();
    let mut elrc_buf = String::new();
    let mut syllable_synced = false;
    let re_line = match regex::Regex::new(r"^\[(\d+),(\d+)\](.*)") {
        Ok(r) => r,
        Err(_) => return (lines, elrc_buf, false),
    };
    let re_syl = match regex::Regex::new(r"<(\d+),(\d+),\d+>([^<]*)") {
        Ok(r) => r,
        Err(_) => return (lines, elrc_buf, false),
    };

    for raw_l in krc_text.lines() {
        let trimmed = raw_l.trim();
        if let Some(caps) = re_line.captures(trimmed) {
            let start_ms: i64 = caps[1].parse().unwrap_or(0);
            let body = &caps[3];

            let line_ts = ms_to_lrc_timestamp(start_ms);
            let mut elrc_line = line_ts;
            let mut line_words = String::new();
            let mut token_texts: Vec<&str> = Vec::new();
            let mut end_ms: Option<i64> = None;

            for syl_cap in re_syl.captures_iter(body) {
                let off: i64 = syl_cap[1].parse().unwrap_or(0);
                let text = syl_cap.get(3).map_or("", |m| m.as_str());
                let word_ms = start_ms + off;
                let word_dur: i64 = syl_cap[2].parse().unwrap_or(0);
                if !text.trim().is_empty() {
                    // Sin duración no se sabe cuándo acaba: no vale el fin de
                    // la palabra anterior.
                    end_ms = (word_dur > 0).then_some(word_ms + word_dur);
                }

                let w_mins = word_ms / 60000;
                let w_secs = (word_ms % 60000) as f64 / 1000.0;
                elrc_line.push_str(&format!("<{:02}:{:05.2}>{}", w_mins, w_secs, text));
                line_words.push_str(text);
                if !text.is_empty() {
                    token_texts.push(text);
                }
            }

            if !line_words.trim().is_empty() {
                syllable_synced |= tokens_split_words(token_texts);
                elrc_buf.push_str(&elrc_line);
                elrc_buf.push('\n');
                lines.push(LyricsLine {
                    start_time_ms: start_ms,
                    words: line_words.trim().to_string(),
                    end_time_ms: end_ms,
                });
            }
        }
    }
    (lines, elrc_buf, syllable_synced)
}

impl LyricsClient {
    /// Fetch official syllable/word-by-word Kugou Real Karaoke (KRC) from the open Kugou database
    pub async fn fetch_kugou_karaoke(
        &self,
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        match self
            .fetch_kugou_karaoke_once(artist, track, duration_sec)
            .await
        {
            Ok(lyrics) => Ok(lyrics),
            Err(first_err) => {
                let msg = first_err.to_string();
                let is_miss = msg.contains("No candidates")
                    || msg.contains("No Kugou lyrics candidates")
                    || msg.contains("no title/duration matching")
                    || msg.contains("parsed 0 lines");
                let simplified = simplify_track_name(track);
                if !is_miss || simplified.is_empty() || simplified == track {
                    return Err(first_err);
                }
                self.fetch_kugou_karaoke_once(artist, &simplified, duration_sec)
                    .await
            }
        }
    }

    async fn fetch_kugou_karaoke_once(
        &self,
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        let query = format!("{} - {}", artist, track);
        let search_url = format!(
            "http://lyrics.kugou.com/search?ver=1&man=yes&client=pc&keyword={}&duration={}",
            urlencoding::encode(&query),
            if duration_sec > 0.0 {
                (duration_sec * 1000.0) as i64
            } else {
                0
            }
        );

        let res = self
            .client
            .get(&search_url)
            .header("User-Agent", "KuGou2012")
            .send()
            .await
            .map_err(|e| anyhow!("Kugou search request failed: {}", e))?;

        let json: serde_json::Value = res
            .json()
            .await
            .map_err(|e| anyhow!("Kugou search parse failed: {}", e))?;

        let candidates = json["candidates"]
            .as_array()
            .ok_or_else(|| anyhow!("No candidates in Kugou search response"))?;

        if candidates.is_empty() {
            return Err(anyhow!(
                "No Kugou lyrics candidates for {} - {}",
                artist,
                track
            ));
        }

        let first =
            select_kugou_candidate(candidates, artist, track, duration_sec).ok_or_else(|| {
                anyhow!(
                    "Kugou: no title/duration matching candidates for {} - {}",
                    artist,
                    track
                )
            })?;
        let c_id = first["id"]
            .as_str()
            .or_else(|| first["id"].as_i64().map(|_| ""))
            .unwrap_or("");
        let id_str = if c_id.is_empty() {
            first["id"].to_string()
        } else {
            c_id.to_string()
        };
        let accesskey = first["accesskey"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing accesskey in Kugou candidate"))?;

        let dl_url = format!(
            "http://lyrics.kugou.com/download?ver=1&client=pc&id={}&accesskey={}&fmt=krc&charset=utf8",
            id_str, accesskey
        );

        let dl_res = self
            .client
            .get(&dl_url)
            .header("User-Agent", "KuGou2012")
            .send()
            .await
            .map_err(|e| anyhow!("Kugou download request failed: {}", e))?;

        let dl_json: serde_json::Value = dl_res
            .json()
            .await
            .map_err(|e| anyhow!("Kugou download parse failed: {}", e))?;

        let content_b64 = dl_json["content"]
            .as_str()
            .ok_or_else(|| anyhow!("No content field in Kugou download"))?;

        let raw_bytes = base64::engine::general_purpose::STANDARD
            .decode(content_b64)
            .map_err(|e| anyhow!("Kugou base64 decode failed: {}", e))?;

        let krc_text = decrypt_krc_bytes(&raw_bytes)
            .ok_or_else(|| anyhow!("Kugou KRC decompression/decrypt failed"))?;

        let (lines, elrc_buf, syllable_synced) = parse_krc_to_elrc(&krc_text);

        if lines.is_empty() {
            return Err(anyhow!(
                "Kugou: parsed 0 lines from KRC for {} - {}",
                artist,
                track
            ));
        }

        info!(
            "[KugouKaraoke] ✓ Acquired {} KRC lyrics for {} - {} ({} lines)",
            if syllable_synced {
                "syllable-synced"
            } else {
                "word-synced"
            },
            artist,
            track,
            lines.len()
        );

        Ok(LyricsResponse {
            lines,
            sync_type: if syllable_synced {
                KARAOKE_SYLLABLE_SYNC_FORMAT.to_string()
            } else {
                "KARAOKE_WORD_SYNCED".to_string()
            },
            instrumental: false,
            plain_lyrics: None,
            provider: "Kugou Karaoke KRC".to_string(),
            source: "kugou.com".to_string(),
            elrc_content: Some(elrc_buf),
            matched: Some(kugou_matched(first)),
            vocals: None,
        })
    }
}

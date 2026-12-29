//! Fuente `qqmusic`: letras synced del API abierto de QQ Music (respuesta
//! lyric en base64).

use base64::Engine as _;

use anyhow::{anyhow, Result};
use tracing::info;

use super::super::client::LyricsClient;
use crate::refine::{best_match, ProbeTarget};
use crate::types::LyricsResponse;
use syncify_lyrics_domain::{parse_lrc_line, simplify_track_name, MatchedTrack};

/// Pista que describe un resultado de la búsqueda de QQ Music.
fn qqmusic_matched(song: &serde_json::Value) -> MatchedTrack {
    MatchedTrack {
        title: song["songname"].as_str().map(str::to_string),
        artist: song["singer"].as_array().map(|list| {
            list.iter()
                .filter_map(|singer| singer["name"].as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }),
        duration_sec: song["interval"].as_f64(),
    }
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

pub(crate) fn select_qqmusic_song<'a>(
    songs: &'a [serde_json::Value],
    artist: &str,
    track: &str,
    duration_sec: f64,
) -> Option<&'a serde_json::Value> {
    let fits = songs.iter().filter(|song| {
        let interval = song["interval"].as_f64().unwrap_or(0.0);
        if duration_sec > 0.0 && interval > 0.0 && (interval - duration_sec).abs() > 8.0 {
            return false;
        }
        let song_name = song["songname"].as_str().unwrap_or("");
        song_name.trim().is_empty() || title_overlaps(song_name, track)
    });
    let target = ProbeTarget {
        artist,
        title: track,
        duration_sec,
        karaoke_sec: None,
    };
    best_match(fits, qqmusic_matched, &target)
}

impl LyricsClient {
    /// Fetch synced lyrics from QQ Music API (Word-Synced & Line-Synced)
    pub async fn fetch_qqmusic_lyrics(
        &self,
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        match self
            .fetch_qqmusic_lyrics_once(artist, track, duration_sec)
            .await
        {
            Ok(lyrics) => Ok(lyrics),
            Err(first_err) => {
                let msg = first_err.to_string();
                let is_miss = msg.contains("No songs found")
                    || msg.contains("0 matches")
                    || msg.contains("no title/duration matching")
                    || msg.contains("parsed 0 lines");
                let simplified = simplify_track_name(track);
                if !is_miss || simplified.is_empty() || simplified == track {
                    return Err(first_err);
                }
                self.fetch_qqmusic_lyrics_once(artist, &simplified, duration_sec)
                    .await
            }
        }
    }

    async fn fetch_qqmusic_lyrics_once(
        &self,
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        let query = format!("{} {}", artist, track);
        let search_url = format!(
            "https://c.y.qq.com/soso/fcgi-bin/client_search_cp?w={}&format=json&n=5",
            urlencoding::encode(&query)
        );

        let res = self
            .client
            .get(&search_url)
            .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
            .header("Referer", "https://y.qq.com/")
            .send()
            .await
            .map_err(|e| anyhow!("QQMusic search request failed: {}", e))?;

        let json: serde_json::Value = res
            .json()
            .await
            .map_err(|e| anyhow!("QQMusic search parse failed: {}", e))?;

        let songs = json["data"]["song"]["list"]
            .as_array()
            .ok_or_else(|| anyhow!("No songs found in QQMusic response"))?;

        if songs.is_empty() {
            return Err(anyhow!("QQMusic: 0 matches for {} - {}", artist, track));
        }

        let song = select_qqmusic_song(songs, artist, track, duration_sec).ok_or_else(|| {
            anyhow!(
                "QQMusic: no title/duration matching songs for {} - {}",
                artist,
                track
            )
        })?;
        let song_mid = song["songmid"]
            .as_str()
            .ok_or_else(|| anyhow!("Missing songmid in QQMusic result"))?;

        let l_url = format!(
            "https://c.y.qq.com/lyric/fcgi-bin/fcg_query_lyric_new.fcg?songmid={}&format=json",
            song_mid
        );

        let l_res = self
            .client
            .get(&l_url)
            .header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")
            .header("Referer", "https://y.qq.com/")
            .send()
            .await
            .map_err(|e| anyhow!("QQMusic lyric request failed: {}", e))?;

        let l_json: serde_json::Value = l_res
            .json()
            .await
            .map_err(|e| anyhow!("QQMusic lyric parse failed: {}", e))?;

        let l_b64 = l_json["lyric"]
            .as_str()
            .ok_or_else(|| anyhow!("No lyric field in QQMusic response"))?;

        let raw_bytes = base64::engine::general_purpose::STANDARD
            .decode(l_b64)
            .map_err(|e| anyhow!("QQMusic base64 decode failed: {}", e))?;

        let raw_text = String::from_utf8_lossy(&raw_bytes).to_string();
        let is_karaoke = raw_text.contains('<') && raw_text.contains('>');
        let mut lines = Vec::new();

        for line in raw_text.lines() {
            if let Some(parsed) = parse_lrc_line(line) {
                lines.push(parsed.into());
            }
        }

        if lines.is_empty() {
            return Err(anyhow!(
                "QQMusic: parsed 0 lines for {} - {}",
                artist,
                track
            ));
        }

        info!(
            "[QQMusic] ✓ Acquired synced lyrics for {} - {} ({} lines)",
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
            provider: "QQ Music".to_string(),
            source: "y.qq.com".to_string(),
            elrc_content: if is_karaoke { Some(raw_text) } else { None },
            matched: Some(qqmusic_matched(song)),
            vocals: None,
        })
    }
}

//! Fuente `lrclib_synced` / `lrclib_plain`: búsqueda y descarga de letras en
//! LRCLIB (synced, plain e instrumental).

use anyhow::{anyhow, Result};
use serde::Deserialize;
use tracing::{debug, info};

use super::super::client::LyricsClient;
use crate::refine::ProbeTarget;
use crate::types::LyricsResponse;
use syncify_lyrics_domain::{
    detect_language_heuristic, match_percent, parse_lrc_line, simplify_track_name, MatchedTrack,
    MIN_MATCH_PERCENT,
};

/// LRCLIB API response
#[derive(Debug, Deserialize)]
pub struct LRCLibResponse {
    #[expect(
        dead_code,
        reason = "deserialized from LRCLIB API response payload; kept as part of the wire contract"
    )]
    id: Option<i64>,
    name: Option<String>,
    #[serde(rename = "trackName")]
    track_name: Option<String>,
    #[serde(rename = "artistName")]
    artist_name: Option<String>,
    #[serde(rename = "albumName")]
    #[expect(
        dead_code,
        reason = "deserialized from LRCLIB API response payload; kept as part of the wire contract"
    )]
    album_name: Option<String>,
    duration: Option<f64>,
    instrumental: Option<bool>,
    #[serde(rename = "plainLyrics")]
    plain_lyrics: Option<String>,
    #[serde(rename = "syncedLyrics")]
    synced_lyrics: Option<String>,
}

impl LRCLibResponse {
    fn matched(&self) -> MatchedTrack {
        MatchedTrack {
            title: self.track_name.clone().or_else(|| self.name.clone()),
            artist: self.artist_name.clone(),
            duration_sec: self.duration,
        }
    }
}

impl LyricsClient {
    /// Search LRCLIB with exact title, retrying once with `simplify_track_name` on a miss.
    pub(crate) async fn search_lyrics_for_track(
        &self,
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        let query = format!("{} {}", artist, track);
        let target = ProbeTarget {
            artist,
            title: track,
            duration_sec,
            karaoke_sec: None,
        };
        match self.search_best(&query, duration_sec, Some(target)).await {
            Ok(lyrics) => Ok(lyrics),
            Err(first_err) => {
                let msg = first_err.to_string();
                let is_miss =
                    msg.contains("No lyrics found") || msg.contains("No title/duration matching");
                let simplified = simplify_track_name(track);
                if !is_miss || simplified.is_empty() || simplified == track {
                    return Err(first_err);
                }
                let simplified_query = format!("{} {}", artist, simplified);
                self.search_best(&simplified_query, duration_sec, Some(target))
                    .await
            }
        }
    }

    /// Search for lyrics with duration matching
    pub async fn search_lyrics(&self, query: &str, duration_sec: f64) -> Result<LyricsResponse> {
        self.search_best(query, duration_sec, None).await
    }

    async fn search_best(
        &self,
        query: &str,
        duration_sec: f64,
        target: Option<ProbeTarget<'_>>,
    ) -> Result<LyricsResponse> {
        self.hooks.wait_rate_limit("lrclib").await;

        let url = format!(
            "https://lrclib.net/api/search?q={}",
            urlencoding::encode(query)
        );

        debug!(
            "[LRCLIB] Searching: {} (duration: {}s)",
            query, duration_sec
        );

        let response = self.client.get(&url).send().await?;

        if !response.status().is_success() {
            return Err(anyhow!("LRCLIB search failed: HTTP {}", response.status()));
        }

        let results: Vec<LRCLibResponse> = response.json().await?;

        if results.is_empty() {
            return Err(anyhow!("No lyrics found"));
        }

        // Score candidates based on duration, title, synced status, and preferred language
        let config = self.config();
        let pref_lang = config.preferred_language.to_lowercase();
        let track_lower = query.to_lowercase();

        let mut best_score = -1000.0f64;
        let mut best_match: Option<&LRCLibResponse> = None;

        for result in &results {
            let has_synced = result.synced_lyrics.is_some();
            let has_plain = result.plain_lyrics.is_some();
            if !has_synced && !has_plain {
                continue;
            }

            let r_title = result.track_name.as_deref().unwrap_or("").to_lowercase();
            let title_matches = r_title.contains(&track_lower) || track_lower.contains(&r_title);
            if !title_matches && !r_title.is_empty() {
                continue;
            }

            let mut score = 0.0f64;

            // La búsqueda es por texto libre: sin esto una versión de otro
            // artista con el mismo título y duración empataba con la buena.
            if let Some(percent) = target
                .and_then(|t| match_percent(t.artist, t.title, t.duration_sec, &result.matched()))
            {
                if percent < MIN_MATCH_PERCENT {
                    continue;
                }
                score += f64::from(percent) * 2.0;
            }

            // Prioritize synced lyrics
            if has_synced {
                score += 100.0;
            }

            // Exact title match bonus
            if r_title == track_lower {
                score += 30.0;
            }

            // Duration match (only evaluated if duration_sec > 0.0)
            if duration_sec > 0.0 {
                if let Some(d) = result.duration {
                    let diff = (d - duration_sec).abs();
                    if diff <= 3.0 {
                        score += 50.0 - diff * 10.0;
                    } else if diff <= 8.0 {
                        score += 10.0 - diff;
                    } else {
                        // Beyond 8s tolerance
                        continue;
                    }
                }
            }

            // Language matching: if preference is set (not empty, "original", or "any"), boost if matches
            if !matches!(
                pref_lang.as_str(),
                "" | "original" | "any" | "match" | "multi"
            ) {
                let sample = result
                    .synced_lyrics
                    .as_deref()
                    .or(result.plain_lyrics.as_deref())
                    .unwrap_or("");
                if let Some(detected) = detect_language_heuristic(sample) {
                    if detected.to_lowercase() == pref_lang {
                        score += 60.0;
                    }
                }
            }

            if score > best_score {
                best_score = score;
                best_match = Some(result);
            }
        }

        let best = best_match
            .ok_or_else(|| anyhow!("No title/duration matching lyrics found for query"))?;
        self.parse_response(best)
    }

    /// Fetch plain lyrics from LRCLIB when synced lyrics are absent
    pub async fn fetch_lrclib_plain(&self, artist: &str, track: &str) -> Result<LyricsResponse> {
        self.hooks.wait_rate_limit("lrclib").await;

        let url = format!(
            "https://lrclib.net/api/get?artist_name={}&track_name={}",
            urlencoding::encode(artist),
            urlencoding::encode(track)
        );

        let res = self.client.get(&url).send().await?;
        if !res.status().is_success() {
            return Err(anyhow!("LRCLIB request failed: HTTP {}", res.status()));
        }

        let lrc: LRCLibResponse = res.json().await?;
        let plain = lrc.plain_lyrics.as_deref().unwrap_or("").trim();

        if plain.is_empty() {
            return Err(anyhow!(
                "LRCLIB: plain_lyrics is empty for {} - {}",
                artist,
                track
            ));
        }

        info!(
            "[LRCLIB] Found plain lyrics for {} - {} ({} lines)",
            artist,
            track,
            plain.lines().count()
        );

        Ok(LyricsResponse {
            // Sin tiempos: inventarlos la haría pasar por sincronizada.
            lines: Vec::new(),
            sync_type: "UNSYNCED".to_string(),
            instrumental: lrc.instrumental.unwrap_or(false),
            plain_lyrics: Some(plain.to_string()),
            provider: "LRCLIB Plain".to_string(),
            source: "lrclib.net".to_string(),
            elrc_content: None,
            matched: Some(lrc.matched()),
            vocals: None,
        })
    }

    /// Parse LRCLIB response to our format
    pub fn parse_response(&self, lrc: &LRCLibResponse) -> Result<LyricsResponse> {
        let mut lines = Vec::new();
        let mut sync_type = "UNSYNCED".to_string();

        // Parse synced lyrics if available
        if let Some(synced) = &lrc.synced_lyrics {
            for line in synced.lines() {
                if let Some(parsed) = parse_lrc_line(line) {
                    lines.push(parsed.into());
                }
            }
            if !lines.is_empty() {
                sync_type = if synced.contains('<') && synced.contains('>') {
                    "KARAOKE_WORD_SYNCED".to_string()
                } else {
                    "LINE_SYNCED".to_string()
                };
            }
        }

        let elrc = if lrc
            .synced_lyrics
            .as_ref()
            .is_some_and(|s| s.contains('<') && s.contains('>'))
        {
            lrc.synced_lyrics.clone()
        } else {
            None
        };

        Ok(LyricsResponse {
            lines,
            sync_type,
            instrumental: lrc.instrumental.unwrap_or(false),
            plain_lyrics: lrc.plain_lyrics.clone(),
            provider: "LRCLIB".to_string(),
            source: "lrclib.net".to_string(),
            elrc_content: elrc,
            matched: Some(lrc.matched()),
            vocals: None,
        })
    }
}

/// La respuesta JSON de LRCLIB es entrada externa: cualquier documento debe
/// deserializarse a un valor tipado o fallar con error, nunca entrar en pánico.
#[cfg(test)]
mod hostile_json_tests {
    use super::LRCLibResponse;

    const HOSTILE: &[&str] = &[
        "",
        "null",
        "[]",
        "{}",
        "{",
        "}",
        "\"text\"",
        "0",
        "1e999",
        r#"{"trackName":null}"#,
        r#"{"trackName":42,"duration":"x"}"#,
        r#"{"trackName":"x","duration":1e999}"#,
        r#"{"syncedLyrics":"\u0000","plainLyrics":"é"}"#,
        r#"{"syncedLyrics":["a"]}"#,
        r#"{"a":1,"a":2,"b":{"c":[true,false,null]}}"#,
    ];

    const JSON_CHARS: &[char] = &[
        '{', '}', '[', ']', '"', ':', ',', '\\', 'n', 'u', 'l', 't', 'r', 'e', 'a', '0', '9', '.',
        '-', '+', 'é', '表', '\0', '\n', '\r', ' ',
    ];

    fn next(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        *state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn generated_documents(rounds: usize, max_chars: usize) -> Vec<String> {
        let mut state = 0x5EED_0F57_1217u64;
        (0..rounds)
            .map(|_| {
                let len = (next(&mut state) % (max_chars as u64 + 1)) as usize;
                (0..len)
                    .map(|_| JSON_CHARS[(next(&mut state) % JSON_CHARS.len() as u64) as usize])
                    .collect()
            })
            .collect()
    }

    #[test]
    fn deserialization_is_total() {
        for raw in HOSTILE
            .iter()
            .map(|s| (*s).to_string())
            .chain(generated_documents(256, 48))
        {
            match serde_json::from_str::<LRCLibResponse>(&raw) {
                Ok(parsed) => {
                    let _ = (
                        parsed.track_name,
                        parsed.duration,
                        parsed.instrumental,
                        parsed.synced_lyrics,
                        parsed.plain_lyrics,
                    );
                }
                Err(err) => assert!(!err.to_string().is_empty()),
            }
        }
    }

    #[test]
    fn deeply_nested_document_hits_the_recursion_limit() {
        // A balanced 256-level array is valid JSON, unlike `"[".repeat(256)`: the
        // typed `LRCLibResponse` parse cannot reject it on the first field, so the
        // generic `Value` parse is what reaches serde_json's recursion guard.
        let deep = format!("{}{}", "[".repeat(256), "]".repeat(256));
        let err = serde_json::from_str::<serde_json::Value>(&deep)
            .expect_err("256 nesting levels must exceed the recursion limit");
        assert!(
            err.to_string().contains("recursion"),
            "unexpected error: {err}"
        );

        // Shallow control: a balanced document under the limit still deserializes.
        let shallow = format!("{}{}", "[".repeat(64), "]".repeat(64));
        let value = serde_json::from_str::<serde_json::Value>(&shallow)
            .expect("64 nesting levels are valid JSON");
        assert!(value.is_array());
    }

    #[test]
    fn arbitrary_bytes_never_panic_the_json_layer() {
        for len in 0..=64 {
            for fill in [0x00u8, 0x80, 0xFF, b'{', b'[', b'"'] {
                let bytes = vec![fill; len];
                let _ = serde_json::from_slice::<LRCLibResponse>(&bytes);
                let _ = serde_json::from_slice::<serde_json::Value>(&bytes);
            }
        }

        let mut state = 0x0D15_EA5E_0BAD_F00Du64;
        for _ in 0..128 {
            let len = (next(&mut state) % 65) as usize;
            let bytes: Vec<u8> = (0..len).map(|_| next(&mut state) as u8).collect();
            let _ = serde_json::from_slice::<LRCLibResponse>(&bytes);
        }
    }
}

//! Candidato nativo de Tidal (ADR-0017 decisión 4, LY14/#192).
//!
//! Este módulo **no** es una Fuente del catálogo (`LYRICS_SOURCE_IDS` sigue
//! teniendo 12 entradas): la letra nativa no se configura ni se prioriza como
//! las demás, sino que entra al pipeline de Tidal como una Versión de letra más
//! y compite por Nivel de sincronía. El usuario solo puede activarlo o
//! desactivarlo (`LyricsEngineConfig::tidal_native_enabled`).
//!
//! La petición (`fetch_tidal_native_lyrics`) usa el endpoint que emplean los
//! clientes públicos de Tidal (`GET /v1/tracks/{id}/lyrics?countryCode=…` con el
//! token Bearer de la cuenta). Sin una cuenta real no se ha podido comprobar
//! la forma exacta de la respuesta: el parser es defensivo por eso.
//!
//! La forma del payload es la que documenta el spike y está **sin confirmar**:
//! `subtitles` (LRC, sincronía fina) y `lyrics` (texto o LRC). El parser es
//! defensivo (cualquier campo ausente, vacío o sin timestamps produce `None` o
//! texto plano) para que un endpoint distinto no fabrique una versión vacía.

use anyhow::{anyhow, Result};
use serde_json::Value;
use syncify_lyrics_domain::{parse_lrc_line, strip_lrc_timestamps};

use crate::types::{LyricsLine, LyricsResponse};

/// Provider name for the native candidate, as written in `SYNCIFY_LYRICS_SOURCE`.
pub const TIDAL_NATIVE_PROVIDER: &str = "Tidal";
/// Provenance tag of the native candidate.
pub const TIDAL_NATIVE_SOURCE: &str = "tidal_native";

/// Base de la API de catálogo de Tidal que ya usan el resto de clientes del repo.
pub const TIDAL_API_BASE: &str = "https://api.tidal.com/v1";

/// Everything the native request needs from the connected Tidal account.
/// `Debug` is hand-written so the token can never reach a log line.
#[derive(Clone)]
pub struct TidalNativeAccess {
    pub base_url: String,
    pub access_token: String,
    pub country_code: String,
    pub track_id: i64,
}

impl TidalNativeAccess {
    pub fn new(access_token: String, country_code: Option<String>, track_id: i64) -> Self {
        Self {
            base_url: TIDAL_API_BASE.to_string(),
            access_token,
            country_code: country_code
                .filter(|c| !c.trim().is_empty())
                .unwrap_or_else(|| "US".to_string()),
            track_id,
        }
    }
}

impl std::fmt::Debug for TidalNativeAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TidalNativeAccess")
            .field("base_url", &self.base_url)
            .field("country_code", &self.country_code)
            .field("track_id", &self.track_id)
            .finish_non_exhaustive()
    }
}

/// Fetches Tidal's own lyrics for a track. `Ok(None)` means Tidal has no lyrics
/// for it (404 or an empty payload); any other failure is an error the caller
/// logs and ignores, because the native candidate is best-effort.
/// The token only travels in the `Authorization` header, never in the URL or in
/// an error message.
pub async fn fetch_tidal_native_lyrics(
    http: &reqwest::Client,
    access: &TidalNativeAccess,
) -> Result<Option<LyricsResponse>> {
    let url = format!(
        "{}/tracks/{}/lyrics",
        access.base_url.trim_end_matches('/'),
        access.track_id
    );
    let response = syncify_core_domain::account_http::send(
        syncify_core_domain::account_http::Provider::Tidal,
        &access.access_token,
        http.get(&url)
            .query(&[("countryCode", access.country_code.as_str())]),
    )
    .await
    .map_err(|e| match e {
        syncify_core_domain::account_http::SendError::Transport(e) => {
            anyhow!("Tidal native lyrics request failed: {}", e.without_url())
        }
        refused => anyhow!("{refused}"),
    })?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(anyhow!("Tidal native lyrics: HTTP {}", status.as_u16()));
    }
    let payload: Value = response.json().await.map_err(|e| {
        anyhow!(
            "Tidal native lyrics: unreadable payload ({})",
            e.without_url()
        )
    })?;
    Ok(parse_tidal_native_payload(&payload))
}

/// Translates a Tidal native lyrics payload into the engine response, or `None`
/// when it carries no usable content.
pub fn parse_tidal_native_payload(payload: &Value) -> Option<LyricsResponse> {
    let subtitles = payload
        .get("subtitles")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let lyrics = payload
        .get("lyrics")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    // `subtitles` is the fina variant: an LRC payload, with inline word timings
    // when the provider sends them.
    if let Some(subtitles_lrc) = subtitles {
        if let Some((lines, is_karaoke)) = synced_lines(subtitles_lrc) {
            return Some(LyricsResponse {
                lines,
                sync_type: if is_karaoke {
                    "WORD_SYNCED"
                } else {
                    "LINE_SYNCED"
                }
                .to_string(),
                instrumental: false,
                plain_lyrics: lyrics.map(strip_lrc_timestamps),
                provider: TIDAL_NATIVE_PROVIDER.to_string(),
                source: TIDAL_NATIVE_SOURCE.to_string(),
                elrc_content: is_karaoke.then(|| subtitles_lrc.to_string()),
                matched: None,
                vocals: None,
            });
        }
    }

    let lyrics = lyrics?;
    if let Some((lines, _)) = synced_lines(lyrics) {
        return Some(LyricsResponse {
            lines,
            sync_type: "LINE_SYNCED".to_string(),
            instrumental: false,
            plain_lyrics: Some(strip_lrc_timestamps(lyrics)),
            provider: TIDAL_NATIVE_PROVIDER.to_string(),
            source: TIDAL_NATIVE_SOURCE.to_string(),
            elrc_content: None,
            matched: None,
            vocals: None,
        });
    }

    Some(LyricsResponse {
        lines: Vec::new(),
        sync_type: "PLAIN".to_string(),
        instrumental: false,
        plain_lyrics: Some(lyrics.to_string()),
        provider: TIDAL_NATIVE_PROVIDER.to_string(),
        source: TIDAL_NATIVE_SOURCE.to_string(),
        elrc_content: None,
        matched: None,
        vocals: None,
    })
}

/// Parses an LRC payload into ordered lines plus whether it carries word-level
/// timings. `None` when it has no parsable timestamped line.
pub(crate) fn synced_lines(lrc: &str) -> Option<(Vec<LyricsLine>, bool)> {
    let mut lines: Vec<LyricsLine> = lrc
        .lines()
        .filter_map(parse_lrc_line)
        .map(LyricsLine::from)
        .collect();
    lines.sort_by_key(|line| line.start_time_ms);
    (!lines.is_empty()).then_some((lines, lrc.contains('<') && lrc.contains('>')))
}

/// Robustez del payload nativo de Tidal: JSON externo de cualquier forma no
/// debe producir una respuesta fuera del contrato ni entrar en pánico.
#[cfg(test)]
mod hostile_payload_tests {
    use super::*;
    use serde_json::{json, Value};

    const CHARS: &[char] = &[
        '[', ']', ':', '.', '<', '>', '\n', '\r', '\t', ' ', '0', '1', '9', 'a', 'Z', '-', '#',
        '*', '&', ';', '{', '}', '"', '=', 'é', 'İ', '𝄞', '表', '🎵', '\u{0301}', '\u{200F}',
        '\u{FFFD}', '\0',
    ];

    fn next(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        *state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn generated_strings(rounds: usize, max_chars: usize) -> Vec<String> {
        let mut state = 0x5EED_0F57_1217u64;
        (0..rounds)
            .map(|_| {
                let len = (next(&mut state) % (max_chars as u64 + 1)) as usize;
                (0..len)
                    .map(|_| CHARS[(next(&mut state) % CHARS.len() as u64) as usize])
                    .collect()
            })
            .collect()
    }

    fn payloads() -> Vec<Value> {
        let mut values = vec![
            Value::Null,
            json!(0),
            json!(-1.5),
            json!([]),
            json!({}),
            json!({"subtitles": null, "lyrics": null}),
            json!({"subtitles": "", "lyrics": ""}),
            json!({"subtitles": "   ", "lyrics": "   "}),
            json!({"subtitles": 42, "lyrics": true}),
            json!({"subtitles": ["[00:01.00]x"]}),
            json!({"subtitles": "[00:01.00]x", "lyrics": "[00:02.00]y"}),
            json!({"subtitles": "[00:01.00]<00:01.10>a<00:01.20>b", "lyrics": "[00:02.00]y"}),
            json!({"subtitles": "[offset:100]", "lyrics": "[ar:x]"}),
            json!({"subtitles": "[00:00.00]", "lyrics": "\n\n"}),
            json!({"subtitles": "[00:00.00]x", "lyrics": {"nested": [1, 2, {"deep": null}]}}),
        ];
        for text in generated_strings(128, 64) {
            values.push(json!({"subtitles": text, "lyrics": text}));
            values.push(json!({"subtitles": text}));
            values.push(json!({"lyrics": text}));
        }
        values
    }

    #[test]
    fn parser_only_returns_well_typed_responses() {
        for payload in payloads() {
            let Some(resp) = parse_tidal_native_payload(&payload) else {
                continue;
            };
            assert_eq!(resp.provider, TIDAL_NATIVE_PROVIDER);
            assert_eq!(resp.source, TIDAL_NATIVE_SOURCE);
            assert!(!resp.instrumental);
            match resp.sync_type.as_str() {
                "WORD_SYNCED" => {
                    assert!(!resp.lines.is_empty());
                    assert!(resp.elrc_content.is_some());
                }
                "LINE_SYNCED" => assert!(!resp.lines.is_empty()),
                "PLAIN" => {
                    assert!(resp.lines.is_empty());
                    assert!(resp.plain_lyrics.is_some());
                }
                other => panic!("sync_type inesperado: {other:?}"),
            }
            // El contrato de dominio tampoco debe entrar en pánico al convertir.
            let _ = resp.to_domain_resolution();
        }
    }

    #[test]
    fn synced_lines_sorts_stably_and_filters_invalid_lines() {
        let lrc = concat!(
            "[ar:Some Artist]\n",
            "not a lyric line\n",
            "[00:05.00]Third\n",
            "[00:02.00]Second A\n",
            "[00:02.00]Second B\n",
            "[00:01.00]<00:01.00>First <00:01.50>karaoke\n",
        );

        let (lines, has_word_timings) = synced_lines(lrc).expect("should parse valid lines");
        assert!(has_word_timings);
        let summary: Vec<(i64, &str)> = lines
            .iter()
            .map(|line| (line.start_time_ms, line.words.as_str()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (1_000, "First karaoke"),
                (2_000, "Second A"),
                (2_000, "Second B"),
                (5_000, "Third"),
            ]
        );
    }

    #[test]
    fn synced_lines_returns_none_when_no_valid_timestamps() {
        assert!(synced_lines("[ar:Artist]\n[ti:Title]\nplain text only\n").is_none());
        assert!(synced_lines("").is_none());
    }

    #[test]
    fn synced_lines_and_strip_handle_500_lines_100_iterations() {
        let mut payload = String::new();
        for i in (0..500).rev() {
            let mins = i / 60;
            let secs = i % 60;
            let hundredths = (i * 17) % 100;
            payload.push_str(&format!(
                "[{mins:02}:{secs:02}.{hundredths:02}]<{mins:02}:{secs:02}.{hundredths:02}>Line {i} karaoke words here\n"
            ));
        }

        let start = std::time::Instant::now();
        let mut strip_checksum = 0usize;
        for _ in 0..100 {
            strip_checksum += syncify_lyrics_domain::strip_lrc_timestamps(&payload).len();
        }
        let strip_ms = start.elapsed().as_secs_f64() * 1000.0;

        let start = std::time::Instant::now();
        let mut synced_checksum = 0usize;
        for _ in 0..100 {
            let (lines, has_word_timings) = synced_lines(&payload).expect("should parse lines");
            assert!(has_word_timings);
            assert_eq!(lines.len(), 500);
            assert_eq!(lines[0].words, "Line 0 karaoke words here");
            assert_eq!(lines[499].words, "Line 499 karaoke words here");
            synced_checksum += lines.len();
        }
        let synced_ms = start.elapsed().as_secs_f64() * 1000.0;

        assert!(strip_checksum > 0 && synced_checksum > 0);
        println!(
            "BENCH_AFTER strip_lrc_timestamps={strip_ms:.2}ms synced_lines={synced_ms:.2}ms checksum={}",
            strip_checksum + synced_checksum
        );
    }
}

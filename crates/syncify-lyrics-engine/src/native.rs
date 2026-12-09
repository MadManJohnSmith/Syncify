//! Candidato nativo de Tidal (ADR-0017 decisión 4, LY14/#192).
//!
//! Este módulo **no** es una Fuente del catálogo (`LYRICS_SOURCE_IDS` sigue
//! teniendo 12 entradas): la letra nativa no se configura ni se prioriza como
//! las demás, sino que entra al pipeline de Tidal como una Versión de letra más
//! y compite por Nivel de sincronía. La sonda de red no vive aquí: el spike
//! LY13/#182 debe confirmar el endpoint con credenciales reales antes de
//! cablear ninguna petición en producción, así que este parser solo traduce el
//! payload que el llamador ya obtuvo.
//!
//! La forma del payload es la que documenta el spike y está **sin confirmar**:
//! `subtitles` (LRC, sincronía fina) y `lyrics` (texto o LRC). El parser es
//! defensivo (cualquier campo ausente, vacío o sin timestamps produce `None` o
//! texto plano) para que un endpoint distinto no fabrique una versión vacía.

use serde_json::Value;
use syncify_lyrics_domain::{parse_lrc_line, strip_lrc_timestamps};

use crate::types::{LyricsLine, LyricsResponse};

/// Provider name for the native candidate, as written in `SYNCIFY_LYRICS_SOURCE`.
pub const TIDAL_NATIVE_PROVIDER: &str = "Tidal";
/// Provenance tag of the native candidate.
pub const TIDAL_NATIVE_SOURCE: &str = "tidal_native";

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
    })
}

/// Parses an LRC payload into ordered lines plus whether it carries word-level
/// timings. `None` when it has no parsable timestamped line.
fn synced_lines(lrc: &str) -> Option<(Vec<LyricsLine>, bool)> {
    let mut raw_lines: Vec<&str> = lrc.lines().collect();
    raw_lines.sort_by_key(|line| parse_lrc_line(line).map_or(0, |l| l.start_time_ms));

    let lines: Vec<LyricsLine> = raw_lines
        .iter()
        .filter_map(|line| parse_lrc_line(line))
        .map(LyricsLine::from)
        .collect();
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
        let mut state = 0x5EED_0F_57_1217u64;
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
}

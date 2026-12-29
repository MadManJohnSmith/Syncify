//! Shared Domain Fixtures & Deterministic Verification Tests

#[expect(
    unused_imports,
    reason = "shared fixture module imports domain symbols for tests and fixture expansion"
)]
use crate::{
    detect_sync_type, parse_lrc_line, parse_ttml_to_elrc, parse_ultrastar_to_elrc,
    preserve_word_timestamps_exact, strip_lrc_timestamps, LyricsLineDomain, LyricsResolution,
    LyricsSyncType, ResolutionStatus,
};

/// 1. Apple TTML XML Fixture
pub const FIXTURE_APPLE_TTML_XML: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml">
  <body>
    <div>
      <p begin="00:10.00" end="00:12.00">
        <span begin="00:10.00" end="00:10.50">I </span>
        <span begin="00:10.50" end="00:11.00">wish </span>
        <span begin="00:11.00" end="00:11.50">you </span>
        <span begin="00:11.50" end="00:12.00">could</span>
      </p>
    </div>
  </body>
</tt>"#;

/// 2. Enhanced LRC Word-Level Fixture
pub const FIXTURE_ENHANCED_LRC_WORD: &str =
    "[00:10.00] <00:10.00>I <00:10.50>wish <00:11.00>you <00:11.50>could <00:12.00>swim";

/// 3. Line-Synced LRC Fixture
pub const FIXTURE_LINE_SYNCED_LRC: &str = "[00:10.00]I wish you could swim";

/// 4. Plain Lyrics Fixture
pub const FIXTURE_PLAIN_LYRICS: &str = "I wish you could swim\nLike dolphins can swim";

/// 5. NetEase Search Response Mock (JSON)
pub const FIXTURE_NETEASE_SEARCH_JSON: &str = r#"{
  "result": {
    "songs": [
      {
        "id": 2080351,
        "name": "I Will Survive",
        "dt": 198000
      }
    ]
  }
}"#;

/// 6. NetEase Word-Synced Lyrics Mock (JSON)
pub const FIXTURE_NETEASE_KARAOKE_JSON: &str = r#"{
  "klyric": {
    "lyric": "[00:10.00] <00:10.00>I <00:10.50>wish <00:11.00>you <00:11.50>could <00:12.00>swim\n[00:12.50] <00:12.50>Like <00:13.00>dolphins <00:13.50>can <00:14.00>swim"
  },
  "lrc": {
    "lyric": "[00:10.00]I wish you could swim\n[00:12.50]Like dolphins can swim"
  }
}"#;

/// 7. NetEase Line-Synced Lyrics Mock (JSON)
pub const FIXTURE_NETEASE_LINE_JSON: &str = r#"{
  "klyric": {
    "lyric": ""
  },
  "lrc": {
    "lyric": "[00:10.00]I wish you could swim\n[00:12.50]Like dolphins can swim"
  }
}"#;

/// 8. LRCLIB Line-Synced Mock (JSON)
pub const FIXTURE_LRCLIB_SYNCED_JSON: &str = r#"{
  "id": 12345,
  "name": "Heroes",
  "trackName": "Heroes",
  "artistName": "David Bowie",
  "albumName": "Heroes",
  "duration": 371.0,
  "instrumental": false,
  "plainLyrics": "I, I will be king\nAnd you, you will be queen",
  "syncedLyrics": "[00:15.20]I, I will be king\n[00:22.50]And you, you will be queen"
}"#;

/// 9. LRCLIB Instrumental Mock (JSON)
pub const FIXTURE_LRCLIB_INSTRUMENTAL_JSON: &str = r#"{
  "id": 54321,
  "name": "Clubbed to Death",
  "trackName": "Clubbed to Death",
  "artistName": "Rob Dougan",
  "albumName": "Furious Angels",
  "duration": 446.0,
  "instrumental": true,
  "plainLyrics": null,
  "syncedLyrics": null
}"#;

/// 10. LyricsPlus Word-Synced Mock (JSON)
pub const FIXTURE_LYRICSPLUS_WORD_JSON: &str = r#"{
  "syncedLyrics": "[00:01.00] <00:01.00>Is <00:01.50>this <00:02.00>the <00:02.50>real <00:03.00>life\n[00:03.50] <00:03.50>Is <00:04.00>this <00:04.50>just <00:05.00>fantasy\n[00:06.00] <00:06.00>Caught <00:06.50>in <00:07.00>a <00:07.50>landslide\n[00:08.00] <00:08.00>No <00:08.50>escape <00:09.00>from <00:09.50>reality"
}"#;

/// 11. LyricsPlus Line-Synced Mock (JSON)
pub const FIXTURE_LYRICSPLUS_LINE_JSON: &str = r#"{
  "syncedLyrics": "[00:01.00]Is this the real life\n[00:03.50]Is this just fantasy\n[00:06.00]Caught in a landslide\n[00:08.00]No escape from reality"
}"#;

/// Word/syllable-synced resolution fixture for sequential-selection tests.
pub fn fixture_word_synced_resolution(provider: &str) -> LyricsResolution {
    LyricsResolution::new_resolved(
        provider,
        "fixture_word_synced",
        LyricsSyncType::KaraokeWordSynced,
        Some(FIXTURE_ENHANCED_LRC_WORD.to_string()),
        Some(FIXTURE_PLAIN_LYRICS.to_string()),
        vec![LyricsLineDomain {
            start_time_ms: 10000,
            words: "I wish you could swim".to_string(),
            end_time_ms: Some(12000),
        }],
        false,
        "fixture_word_synced",
    )
}

/// Line-synced resolution fixture for sequential-selection tests.
pub fn fixture_line_synced_resolution(provider: &str) -> LyricsResolution {
    LyricsResolution::new_resolved(
        provider,
        "fixture_line_synced",
        LyricsSyncType::LineSynced,
        None,
        Some(FIXTURE_PLAIN_LYRICS.to_string()),
        vec![LyricsLineDomain {
            start_time_ms: 10000,
            words: "I wish you could swim".to_string(),
            end_time_ms: None,
        }],
        false,
        "fixture_line_synced",
    )
}

/// Plain resolution fixture for sequential-selection tests.
pub fn fixture_plain_resolution(provider: &str) -> LyricsResolution {
    LyricsResolution::new_resolved(
        provider,
        "fixture_plain",
        LyricsSyncType::Plain,
        None,
        Some(FIXTURE_PLAIN_LYRICS.to_string()),
        Vec::new(),
        false,
        "fixture_plain",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detected_sync_type_is_not_promoted_to_karaoke() {
        // (lrc, plano, tipo esperado, tipos que NO debe devolver)
        let cases = [
            (
                Some(FIXTURE_LINE_SYNCED_LRC),
                None,
                LyricsSyncType::LineSynced,
                vec![LyricsSyncType::KaraokeWordSynced],
            ),
            (
                None,
                Some(FIXTURE_PLAIN_LYRICS),
                LyricsSyncType::Plain,
                vec![
                    LyricsSyncType::LineSynced,
                    LyricsSyncType::KaraokeWordSynced,
                ],
            ),
        ];
        for (lrc, plain, expected, not_expected) in cases {
            let sync = detect_sync_type(lrc, plain, false);
            assert_eq!(sync, expected);
            for forbidden in not_expected {
                assert_ne!(sync, forbidden);
            }
        }
    }

    #[test]
    fn test_unsynced_lyrics_removes_timestamps_without_altering_text() {
        let stripped = strip_lrc_timestamps(FIXTURE_ENHANCED_LRC_WORD);
        assert_eq!(stripped, "I wish you could swim");
    }

    #[test]
    fn test_ttml_parser_to_elrc() {
        let elrc = parse_ttml_to_elrc(FIXTURE_APPLE_TTML_XML);
        assert!(elrc.contains("[00:10.00]"));
        assert!(elrc.contains("<00:10.00>I"));
    }

    #[test]
    fn test_lrclib_fixture_parsing() {
        let json: serde_json::Value = serde_json::from_str(FIXTURE_LRCLIB_SYNCED_JSON).unwrap();
        let synced = json["syncedLyrics"].as_str().unwrap();
        let plain = json["plainLyrics"].as_str().unwrap();
        let is_inst = json["instrumental"].as_bool().unwrap();

        let sync_type = detect_sync_type(Some(synced), Some(plain), is_inst);
        assert_eq!(sync_type, LyricsSyncType::LineSynced);

        let mut lines = Vec::new();
        for line in synced.lines() {
            if let Some(parsed) = parse_lrc_line(line) {
                lines.push(parsed);
            }
        }
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].start_time_ms, 15200);
        assert_eq!(lines[0].words, "I, I will be king");
    }

    #[test]
    fn test_karaoke_fixture_word_parsing() {
        // (etiqueta, json, ruta a la letra, líneas esperadas, primeras palabras)
        let cases: [(&str, &str, &[&str], usize, &str); 2] = [
            (
                "netease",
                FIXTURE_NETEASE_KARAOKE_JSON,
                &["klyric", "lyric"],
                2,
                "I wish you could swim",
            ),
            (
                "lyricsplus",
                FIXTURE_LYRICSPLUS_WORD_JSON,
                &["syncedLyrics"],
                4,
                "Is this the real life",
            ),
        ];
        for (label, raw_json, key_path, expected_len, first_words) in cases {
            let json: serde_json::Value = serde_json::from_str(raw_json).unwrap();
            let mut value = &json;
            for key in key_path {
                value = &value[*key];
            }
            let lyric = value.as_str().unwrap();
            let sync_type = detect_sync_type(Some(lyric), None, false);
            assert_eq!(sync_type, LyricsSyncType::KaraokeWordSynced, "{label}");

            let mut lines = Vec::new();
            for line in lyric.lines() {
                if let Some(parsed) = parse_lrc_line(line) {
                    lines.push(parsed);
                }
            }
            assert_eq!(lines.len(), expected_len, "{label}");
            assert_eq!(lines[0].words, first_words, "{label}");
        }
    }
}

//! S-08: «Match track language» y «Syllable-level sync» ya no equivalen a otra
//! opción.

use crate::{LyricsClient, LyricsEngineConfig, LyricsLine, LyricsResponse};
use syncify_lyrics_domain::KARAOKE_SYLLABLE_SYNC_FORMAT;

fn response(text: &str, sync_type: &str) -> LyricsResponse {
    LyricsResponse {
        lines: vec![LyricsLine {
            start_time_ms: 1_000,
            words: text.into(),
            end_time_ms: None,
        }],
        sync_type: sync_type.into(),
        instrumental: false,
        plain_lyrics: Some(text.into()),
        provider: "test".into(),
        source: "test".into(),
        elrc_content: None,
        matched: None,
        vocals: None,
    }
}

const ENGLISH: &str =
    "These words are written in English, and they describe a song that we sing together";
const SPANISH: &str =
    "Esta es una letra larga de una canción que cantamos juntos en la fiesta del pueblo";

#[test]
fn match_rejects_lyrics_in_another_language_than_the_title() {
    let config = LyricsEngineConfig {
        preferred_language: "match".into(),
        ..Default::default()
    };
    let title = "Corazón en la niñez";
    let spanish = response(SPANISH, "LINE_SYNCED");
    let english = response(ENGLISH, "LINE_SYNCED");

    assert!(LyricsClient::content_matches_policy(
        &spanish, title, &config
    ));
    assert!(!LyricsClient::content_matches_policy(
        &english, title, &config
    ));
    // Un título que no dice su idioma no descarta nada.
    assert!(LyricsClient::content_matches_policy(
        &english, "Song", &config
    ));
}

#[test]
fn syllable_target_is_not_satisfied_by_word_timing() {
    let config = LyricsEngineConfig {
        min_sync_level: "syllable".into(),
        ..Default::default()
    };
    let client = LyricsClient::with_parts_and_config(
        reqwest::Client::new(),
        std::sync::Arc::new(crate::NoopHooks),
        config,
    );

    assert!(!client.policy_accepts(&response(ENGLISH, "KARAOKE_WORD_SYNCED"), "Song"));
    assert!(client.policy_accepts(&response(ENGLISH, KARAOKE_SYLLABLE_SYNC_FORMAT), "Song"));
}

/// Una respuesta solo por líneas (Spotify) se juzga con toda la letra, no solo
/// con la primera línea.
#[test]
fn line_only_lyrics_are_judged_by_all_their_lines() {
    let config = LyricsEngineConfig {
        preferred_language: "match".into(),
        ..Default::default()
    };
    let title = "Corazón en la niñez";
    let line = |words: &str| LyricsLine {
        start_time_ms: 1_000,
        words: words.into(),
        end_time_ms: None,
    };
    let mut lyrics = response("", "LINE_SYNCED");
    lyrics.plain_lyrics = None;
    lyrics.lines = vec![line("Oh"), line(ENGLISH), line(ENGLISH)];

    assert!(!LyricsClient::content_matches_policy(
        &lyrics, title, &config
    ));
}

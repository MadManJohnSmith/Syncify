//! Saneado, tiempos y motivos de fallo en el motor (ADR-0031). Letras
//! inventadas; sin red.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::anyhow;
use syncify_lyrics_domain::{LyricsResolution, LyricsSyncType, VocalLine, VocalLyrics, VocalWord};

use crate::cache::CachedLyrics;
use crate::client::{CascadeLimits, LyricsClient, RaceLimits};
use crate::config::{LyricsEngineConfig, LyricsSourceSetting};
use crate::failures::{
    classify_failure_message, LyricsCascadeReport, LyricsFailureKind, LyricsSourceFailure,
};
use crate::hooks::NoopHooks;
use crate::pipeline::LyricsPipelineService;
use crate::refine::ProbeTarget;
use crate::types::{LyricsLine, LyricsResponse};

const TARGET: ProbeTarget<'static> = ProbeTarget {
    artist: "Nobody",
    title: "Paper Boats",
    duration_sec: 180.0,
    karaoke_sec: None,
};

fn line(start_time_ms: i64, words: &str) -> LyricsLine {
    LyricsLine {
        start_time_ms,
        words: words.to_string(),
        end_time_ms: None,
    }
}

fn response(provider: &str, sync_type: &str, lines: Vec<LyricsLine>) -> LyricsResponse {
    LyricsResponse {
        lines,
        sync_type: sync_type.to_string(),
        instrumental: false,
        plain_lyrics: None,
        provider: provider.to_string(),
        source: provider.to_string(),
        elrc_content: None,
        matched: None,
        vocals: None,
    }
}

fn by_word(provider: &str, elrc: &str) -> LyricsResponse {
    let lines = elrc
        .lines()
        .filter_map(syncify_lyrics_domain::parse_lrc_line)
        .map(LyricsLine::from)
        .collect();
    LyricsResponse {
        elrc_content: Some(elrc.to_string()),
        ..response(provider, "KARAOKE_WORD_SYNCED", lines)
    }
}

fn sources(ids: &[&str]) -> Vec<LyricsSourceSetting> {
    ids.iter()
        .zip(1..)
        .map(|(id, priority)| LyricsSourceSetting {
            provider_id: id.to_string(),
            enabled: true,
            priority,
        })
        .collect()
}

async fn cascade(answers: Vec<(&'static str, LyricsResponse)>) -> LyricsCascadeReport {
    let ids: Vec<&str> = answers.iter().map(|(id, _)| *id).collect();
    LyricsClient::run_cascade(
        &LyricsEngineConfig::default(),
        sources(&ids),
        &TARGET,
        &HashSet::new(),
        CascadeLimits {
            budget: Duration::from_secs(2),
            per_source: Duration::from_secs(1),
        },
        |id| {
            let found = answers.iter().find(|(other, _)| *other == id);
            let found = found.map(|(_, lyrics)| lyrics.clone());
            async move { found.ok_or_else(|| anyhow!("No lyrics found")) }
        },
    )
    .await
}

#[test]
fn every_copy_loses_the_header_the_credits_and_the_entities() {
    let mut lyrics = by_word(
        "kugou",
        "[00:00.00]<00:00.00>Nobody (无名) - <00:00.50>Paper Boats\n\
         [00:01.00]<00:01.00>词：<00:01.20>Someone\n\
         [00:09.00]<00:09.00>Don&apos;t <00:09.50>row\n\
         [00:12.00]<00:12.00>Paper boats <00:12.80>adrift\n",
    );
    lyrics.plain_lyrics = Some("Paper Boats - Nobody\nDon&apos;t row\nPaper boats adrift".into());
    lyrics.refine("Nobody", "Paper Boats", 180.0);

    let lines: Vec<_> = lyrics.lines.iter().map(|l| l.words.as_str()).collect();
    assert_eq!(lines, ["Don't row", "Paper boats adrift"]);
    assert_eq!(
        lyrics.elrc_content.as_deref(),
        Some(
            "[00:09.00]<00:09.00>Don't <00:09.50>row\n\
             [00:12.00]<00:12.00>Paper boats <00:12.80>adrift\n"
        )
    );
    assert_eq!(
        lyrics.plain_lyrics.as_deref(),
        Some("Don't row\nPaper boats adrift")
    );
}

#[tokio::test]
async fn an_instrumental_with_only_credits_has_no_lyrics() {
    let credits = response(
        "kugou",
        "LINE_SYNCED",
        vec![
            line(0, "Paper Boats - Nobody"),
            line(1_000, "作曲：Someone"),
            line(2_000, "Mixing Engineer: Someone Else"),
        ],
    );
    let report = cascade(vec![("kugou", credits)]).await;
    assert!(report.response.is_none());
    assert_eq!(report.failures[0].kind, LyricsFailureKind::PolicyRejected);
}

#[tokio::test]
async fn shuffled_words_lose_to_another_source_with_good_word_times() {
    let shuffled = "[00:10.00]<00:10.00>row <00:12.00>away <00:10.40>now\n\
                    [00:20.00]<00:20.00>row <00:22.00>away <00:20.40>again\n";
    let good = "[00:10.00]<00:10.00>row <00:10.40>away\n[00:20.00]<00:20.00>row <00:20.40>again\n";
    let report = cascade(vec![
        ("musixmatch_word", by_word("shuffled", shuffled)),
        ("kugou", by_word("good", good)),
    ])
    .await;
    assert_eq!(report.response.unwrap().provider, "good");

    // Sin otra mejor, se entrega por línea: nunca con las palabras desordenadas.
    let report = cascade(vec![("kugou", by_word("shuffled", shuffled))]).await;
    let resolution = report.response.unwrap().to_domain_resolution();
    assert_eq!(resolution.sync_type, LyricsSyncType::LineSynced);
    assert_eq!(resolution.lines[0].words, "row away now");
    assert!(resolution.synced_content.is_none());
}

#[test]
fn one_shuffled_line_only_costs_its_own_word_times() {
    let mut elrc: String = (1..=12)
        .map(|n| format!("[00:{n:02}.00]<00:{n:02}.00>la <00:{n:02}.40>la\n"))
        .collect();
    elrc.push_str("[00:20.00]<00:20.00>row <00:22.00>away <00:20.40>now\n");
    let mut lyrics = by_word("kugou", &elrc);
    lyrics.refine("Nobody", "Paper Boats", 180.0);
    let elrc = lyrics.elrc_content.unwrap();
    assert!(elrc.contains("[00:20.00]row away now"));
    assert!(elrc.contains("[00:01.00]<00:01.00>la <00:01.40>la"));
}

#[test]
fn shuffled_voices_are_repaired_in_the_ttml_and_the_lrc() {
    let word = |begin_ms: i64, text: &str| VocalWord {
        begin_ms,
        end_ms: Some(begin_ms + 200),
        text: text.to_string(),
    };
    let sung = |begin_ms: i64, words: Vec<VocalWord>, agent: &str| VocalLine {
        begin_ms,
        agent: Some(agent.to_string()),
        words,
        ..Default::default()
    };
    let vocals = VocalLyrics {
        lines: vec![
            sung(
                10_000,
                vec![
                    word(10_000, "row "),
                    word(12_000, "away "),
                    word(10_400, "now"),
                ],
                "v1",
            ),
            sung(
                20_000,
                vec![word(20_000, "row "), word(20_400, "again")],
                "v2",
            ),
        ],
        word_timed: true,
        ..Default::default()
    };
    let mut lyrics = crate::sources::lyricsplus::response_from_vocals(vocals);
    lyrics.refine("Nobody", "Paper Boats", 180.0);
    assert_eq!(lyrics.sync_type, "LINE_SYNCED");
    assert!(lyrics.elrc_content.is_none());
    let ttml = lyrics.vocal_ttml().expect("sigue siendo un dueto");
    let stored = VocalLyrics::parse_ttml(&ttml).unwrap();
    assert!(!stored.word_timed);
    assert_eq!(stored.plain_lines()[0].words, "row away now");
}

#[tokio::test]
async fn times_past_the_end_of_the_audio_give_way_to_another_source() {
    let too_long = || {
        response(
            "too long",
            "LINE_SYNCED",
            vec![line(10_000, "row away"), line(400_000, "row again")],
        )
    };
    let fits = response(
        "fits",
        "LINE_SYNCED",
        vec![line(10_000, "row away"), line(186_000, "row again")],
    );
    let report = cascade(vec![("lrclib_synced", too_long()), ("kugou", fits)]).await;
    assert_eq!(report.response.unwrap().provider, "fits");

    // Sola, se queda el texto sin unos tiempos que no son de este audio.
    let report = cascade(vec![("lrclib_synced", too_long())]).await;
    let resolution = report.response.unwrap().to_domain_resolution();
    assert_eq!(resolution.sync_type, LyricsSyncType::Plain);
    assert_eq!(
        resolution.plain_text.as_deref(),
        Some("row away\nrow again")
    );
}

#[test]
fn a_404_is_an_answer_and_a_url_is_not_a_status() {
    for (message, expected) in [
        (
            "LRCLIB request failed: HTTP 404 Not Found",
            LyricsFailureKind::NotFound,
        ),
        (
            "Kugou request failed: HTTP status client error (404 Not Found) for url (https://h/x)",
            LyricsFailureKind::NotFound,
        ),
        (
            "LyricsPlus: no server answered (a: HTTP 404, b: connection refused)",
            LyricsFailureKind::SourceUnavailable,
        ),
        (
            "LRCLIB request failed: error sending request for url (https://h/get?duration=403)",
            LyricsFailureKind::SourceUnavailable,
        ),
        (
            "LRCLIB search failed: HTTP 504 Gateway Timeout",
            LyricsFailureKind::SourceUnavailable,
        ),
    ] {
        assert_eq!(classify_failure_message(message), expected, "{message}");
    }
}

#[tokio::test]
async fn a_source_that_never_answered_leaves_its_reason() {
    let fetch = |id: String| async move {
        if id == "kugou" {
            return Err(anyhow!("No lyrics found"));
        }
        std::future::pending().await
    };
    let short = Duration::from_millis(50);
    let race = LyricsClient::run_race(
        &LyricsEngineConfig::default(),
        sources(&["kugou", "lrclib_synced"]),
        &TARGET,
        &HashSet::new(),
        RaceLimits {
            budget: short,
            settle_synced: short,
            settle_plain: short,
        },
        fetch,
    )
    .await;
    let reasons: Vec<_> = race
        .failures
        .iter()
        .map(|f| (f.provider_id.as_str(), f.kind))
        .collect();
    assert_eq!(
        reasons,
        [
            ("kugou", LyricsFailureKind::NotFound),
            ("lrclib_synced", LyricsFailureKind::SourceUnavailable)
        ]
    );
}

#[test]
fn a_temporary_failure_is_remembered_for_minutes_and_a_real_one_for_the_session() {
    let cached = |kind| {
        CachedLyrics::new(
            LyricsResolution::new_not_found("Orchestrator", "test"),
            None,
            vec![LyricsSourceFailure {
                provider_id: "kugou".into(),
                kind,
                detail: String::new(),
            }],
        )
    };
    assert!(cached(LyricsFailureKind::NotFound).expires_at.is_none());
    let mut temporary = cached(LyricsFailureKind::SourceUnavailable);
    assert!(temporary.is_fresh() && temporary.expires_at.is_some());
    temporary.expires_at = Some(Instant::now());
    assert!(!temporary.is_fresh());
}

#[tokio::test]
async fn a_delivery_without_lyrics_says_why() {
    // Spotify sin `sp_dc` falla antes de tocar la red.
    let config = LyricsEngineConfig {
        sources: sources(&["spotify_color"]),
        ..LyricsEngineConfig::default()
    };
    let service = LyricsPipelineService::with_client(LyricsClient::with_parts_and_config(
        reqwest::Client::new(),
        Arc::new(NoopHooks),
        config,
    ));
    for _ in 0..2 {
        let delivery = service
            .resolve_lyrics_and_sidecar("Reason Artist", "Reason Title", None, 180.0)
            .await
            .unwrap();
        assert_eq!(delivery.failures.len(), 1, "también desde la caché");
        assert_eq!(delivery.failures[0].kind, LyricsFailureKind::RequiresAuth);
    }
}

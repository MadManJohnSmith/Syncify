//! Voces y coros en el motor (ADR-0031): LyricsPlus, Unison y la preferencia.
//! Letras inventadas y servidor HTTP local; sin red.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::anyhow;
use serde_json::json;
use syncify_lyrics_domain::{VocalLyrics, KARAOKE_SYLLABLE_SYNC_FORMAT};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::client::{CascadeLimits, LyricsClient, RaceLimits};
use crate::config::{LyricsEngineConfig, LyricsSourceSetting};
use crate::failures::{classify_source_error, LyricsFailureKind};
use crate::hooks::NoopHooks;
use crate::refine::ProbeTarget;
use crate::sources::lyricsplus::{lyricsplus_request_url, parse_lyricsplus_v2};
use crate::types::{LyricsLine, LyricsResponse, ReleaseHints};

const ISRC: ReleaseHints<'static> = ReleaseHints {
    album: Some("Paper Fleet"),
    isrc: Some("zz-abc-26-00001"),
};

/// Dueto con el conjunto, un coro dentro de una línea y otro en línea propia.
fn duet_payload() -> serde_json::Value {
    let word = |time: i64, text: &str| json!({"time": time, "duration": 400, "text": text});
    let backing = |time: i64, text: &str| json!({"time": time, "duration": 400, "text": text, "isBackground": true});
    json!({
        "type": "Word",
        "metadata": {"agents": {"v1": {"type": "person"}, "v2": {"type": "person"}, "v1000": {"type": "group"}}},
        "processingTime": {"selectedSongMetadata": {"duration": 200.0}},
        "lyrics": [
            {"time": 1000, "duration": 2500, "text": "Paper boats (oh yeah)", "element": {"singer": "v1"},
             "syllabus": [word(1000, "Pa"), word(1400, "per "), word(1800, "boats "), backing(2500, "(oh "), backing(3000, "yeah)")]},
            {"time": 5000, "duration": 1000, "text": "Tin stars", "element": {"singer": "v2"},
             "syllabus": [word(5000, "Tin "), word(5500, "stars")]},
            {"time": 8000, "duration": 1000, "text": "We float", "element": {"singer": "v1000"},
             "syllabus": [word(8000, "We "), word(8500, "float")]},
            {"time": 12000, "duration": 1000, "text": "la la", "element": {"singer": "v1", "isBackground": true},
             "syllabus": [word(12000, "la "), word(12500, "la")]}
        ]
    })
}

#[test]
fn lyricsplus_asks_by_isrc_only_when_it_is_one() {
    assert!(
        lyricsplus_request_url("https://h", "a", "t", ISRC, 0.0).ends_with("&isrc=ZZABC2600001")
    );
    for bad in ["", "short", "ZZABC26000/1&"] {
        let hints = ReleaseHints::new(None, Some(bad));
        assert!(!lyricsplus_request_url("https://h", "a", "t", hints, 0.0).contains("isrc"));
    }
}

#[test]
fn lyricsplus_keeps_singers_and_backing_and_the_lrc_stays_clean() {
    let lyrics = parse_lyricsplus_v2(&duet_payload(), 200.0, "h").unwrap();
    assert_eq!(lyrics.sync_type, KARAOKE_SYLLABLE_SYNC_FORMAT);
    assert_eq!(
        lyrics.elrc_content.as_deref(),
        Some(
            "[00:01.00]<00:01.00>Pa<00:01.40>per <00:01.80>boats <00:02.50>(oh <00:03.00>yeah)\n\
             [00:05.00]<00:05.00>Tin <00:05.50>stars\n\
             [00:08.00]<00:08.00>We <00:08.50>float\n\
             [00:12.00]<00:12.00>(la <00:12.50>la)\n"
        )
    );

    let resolution = lyrics.to_domain_resolution();
    let stored = VocalLyrics::parse_ttml(resolution.vocal_ttml.as_deref().unwrap()).unwrap();
    let singers: Vec<_> = stored.lines.iter().map(|l| l.agent.as_deref()).collect();
    assert_eq!(singers, [Some("v1"), Some("v2"), Some("v1000"), Some("v1")]);
    assert_eq!(stored.lines[0].backing.len(), 2);
    assert!(stored.lines[3].words.is_empty() && stored.lines[3].backing.len() == 2);

    let tags = resolution.to_tag_contract();
    for (name, value) in &tags.vorbis_tags {
        for mark in ["v1", "v2", "bg:", "<tt", "<span", "ttm:", "agent"] {
            assert!(!value.contains(mark), "{name} contiene {mark}: {value}");
        }
    }
    assert_eq!(tags.lyrics, lyrics.elrc_content);
    assert_eq!(tags.sidecar_lrc, lyrics.elrc_content);
}

#[test]
fn lyricsplus_without_roles_keeps_nothing_extra() {
    let mut payload = duet_payload();
    for item in payload["lyrics"].as_array_mut().unwrap() {
        item["element"] = json!({"singer": "v1"});
        for syllable in item["syllabus"].as_array_mut().unwrap() {
            syllable.as_object_mut().unwrap().remove("isBackground");
        }
    }
    let lyrics = parse_lyricsplus_v2(&payload, 200.0, "h").unwrap();
    assert!(lyrics.vocals.is_none());
    assert!(lyrics.to_domain_resolution().vocal_ttml.is_none());
}

const UNISON_TTML: &str = r#"<tt xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><head><metadata>
<ttm:agent type="person" xml:id="v1"/><ttm:agent type="person" xml:id="v2"/></metadata></head><body>
<p begin="1" end="3" ttm:agent="v1"><span begin="1" end="2">Paper</span> <span begin="2" end="3">boats</span></p>
<p begin="4" end="6" ttm:agent="v2"><span begin="4" end="5">Tin</span> <span begin="5" end="6">stars</span><span ttm:role="x-translation">Estrellas</span></p>
</body></tt>"#;

fn unison_body(change: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut data = json!({
        "id": 7, "videoId": "vid/1", "song": "Paper Boats", "artist": "Nobody", "duration": 200,
        "lyrics": UNISON_TTML, "format": "ttml", "syncType": "richsync", "matchedBy": "isrc",
        "submitter": {"keyId": "key 9", "displayName": "someone"}
    });
    change(&mut data);
    json!({"success": true, "data": data}).to_string()
}

/// Sirve `answers` en orden, una por conexión, y anota la línea de petición.
async fn server(answers: Vec<(u16, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        for (status, body) in answers {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = socket.read(&mut buf).await.unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            log.lock()
                .unwrap()
                .push(request.lines().next().unwrap_or_default().to_string());
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            // Un cuerpo que pasa del tope se corta al otro lado.
            let _ = socket.write_all(body.as_bytes()).await;
        }
    });
    (base, seen)
}

async fn ask_unison(
    answers: Vec<(u16, String)>,
    release: ReleaseHints<'_>,
) -> (anyhow::Result<LyricsResponse>, Vec<String>) {
    let (base, seen) = server(answers).await;
    let client = LyricsClient::with_parts(reqwest::Client::new(), Arc::new(NoopHooks));
    let result = client
        .fetch_unison_from(&base, "Nobody", "Paper Boats", release, 200.0)
        .await;
    let seen = seen.lock().unwrap().clone();
    (result, seen)
}

#[tokio::test]
async fn unison_by_isrc_brings_voices_and_a_linked_credit() {
    let (result, seen) = ask_unison(vec![(200, unison_body(|_| {}))], ISRC).await;
    let lyrics = result.unwrap();
    assert_eq!(seen, ["GET /lyrics?isrc=ZZABC2600001 HTTP/1.1"]);
    assert_eq!(lyrics.provider, "Unison");
    assert!(lyrics.has_vocal_roles());
    assert!(!lyrics
        .elrc_content
        .as_deref()
        .unwrap()
        .contains("Estrellas"));

    let ttml = lyrics.to_domain_resolution().vocal_ttml.unwrap();
    let credit = VocalLyrics::parse_ttml(&ttml).unwrap().credit.unwrap();
    assert_eq!(credit.url, "https://unison.betterlyrics.org/song/vid%2F1");
    assert_eq!(credit.by.as_deref(), Some("someone"));
    assert_eq!(
        credit.by_url.as_deref(),
        Some("https://unison.betterlyrics.org/curator/key%209")
    );
}

#[tokio::test]
async fn unison_falls_back_to_title_and_artist() {
    let (result, seen) =
        ask_unison(vec![(404, "{}".into()), (200, unison_body(|_| {}))], ISRC).await;
    assert!(result.is_ok());
    assert_eq!(
        seen[1],
        "GET /lyrics?song=Paper%20Boats&artist=Nobody&album=Paper%20Fleet&duration=200 HTTP/1.1"
    );
}

#[tokio::test]
async fn unison_rejects_other_songs_lengths_and_formats() {
    let rejected: Vec<(&str, String)> = vec![
        (
            "otra canción",
            unison_body(|d| d["song"] = json!("Iron Gates")),
        ),
        ("otra duración", unison_body(|d| d["duration"] = json!(230))),
        (
            "vídeo enlazado con otra duración",
            unison_body(|d| {
                d["duration"] = json!(205);
                d["matchedBy"] = json!("linked_video");
            }),
        ),
        (
            "LRC",
            unison_body(|d| {
                d["format"] = json!("lrc");
                d["lyrics"] = json!("[00:01.00]Paper boats");
            }),
        ),
        (
            "TTML roto",
            unison_body(|d| d["lyrics"] = json!("<tt><body>")),
        ),
        ("sin datos", json!({"success": true}).to_string()),
    ];
    for (case, body) in rejected {
        let (result, _) = ask_unison(vec![(200, body)], ReleaseHints::default()).await;
        let error = result.expect_err(case);
        assert_eq!(
            classify_source_error(&error),
            LyricsFailureKind::NotFound,
            "{case}: {error}"
        );
    }
}

#[tokio::test]
async fn unison_failures_do_not_insist_and_are_classified() {
    for (status, body, kind) in [
        (429, "{}".to_string(), LyricsFailureKind::RateLimited),
        (503, "{}".to_string(), LyricsFailureKind::SourceUnavailable),
        (200, "<html>".to_string(), LyricsFailureKind::Failed),
        (200, " ".repeat(5 * 1024 * 1024), LyricsFailureKind::Failed),
    ] {
        let (result, seen) = ask_unison(vec![(status, body)], ISRC).await;
        let error = result.expect_err("la Fuente falla");
        assert_eq!(classify_source_error(&error), kind, "{error}");
        assert_eq!(seen.len(), 1, "una sola petición");
    }
}

// Preferencia: a igual sincronía gana la que distingue voces.

const TARGET: ProbeTarget<'static> = ProbeTarget {
    artist: "Nobody",
    title: "Paper Boats",
    duration_sec: 200.0,
    karaoke_sec: None,
};

fn duet(provider: &str) -> LyricsResponse {
    LyricsResponse {
        provider: provider.to_string(),
        ..parse_lyricsplus_v2(&duet_payload(), 200.0, "h").unwrap()
    }
}

fn solo(provider: &str, sync_type: &str) -> LyricsResponse {
    LyricsResponse {
        vocals: None,
        sync_type: sync_type.to_string(),
        ..duet(provider)
    }
}

fn line_duet(provider: &str) -> LyricsResponse {
    let mut payload = duet_payload();
    payload["type"] = json!("Line");
    LyricsResponse {
        provider: provider.to_string(),
        ..parse_lyricsplus_v2(&payload, 200.0, "h").unwrap()
    }
}

/// Fuentes con su prioridad y lo que responden, por la cascada y por la carrera.
async fn winner(answers: Vec<(&str, i64, Option<LyricsResponse>)>) -> (String, Vec<String>) {
    let sources = || -> Vec<LyricsSourceSetting> {
        answers
            .iter()
            .map(|(id, priority, _)| LyricsSourceSetting {
                provider_id: id.to_string(),
                enabled: true,
                priority: *priority,
            })
            .collect()
    };
    let probed = Mutex::new(Vec::new());
    let fetch = |id: String| {
        probed.lock().unwrap().push(id.clone());
        let found = answers
            .iter()
            .find(|(other, ..)| *other == id)
            .and_then(|(.., found)| found.clone());
        async move { found.ok_or_else(|| anyhow!("Unison request failed: HTTP 503")) }
    };
    let config = LyricsEngineConfig::default();
    let skip = HashSet::new();
    let second = Duration::from_secs(1);
    let limits = CascadeLimits {
        budget: second,
        per_source: second,
    };
    let cascade =
        LyricsClient::run_cascade(&config, sources(), &TARGET, &skip, limits, fetch).await;
    let order = probed.lock().unwrap().clone();
    let race_limits = RaceLimits {
        budget: second,
        settle_synced: second,
        settle_plain: second,
    };
    let race = LyricsClient::run_race(&config, sources(), &TARGET, &skip, race_limits, fetch).await;
    let chosen = cascade.response.unwrap().provider;
    assert_eq!(race.response.unwrap().provider, chosen);
    (chosen, order)
}

#[tokio::test]
async fn equal_sync_goes_to_the_lyrics_with_voices() {
    let (chosen, probed) = winner(vec![
        (
            "spotify_color",
            1,
            Some(solo("solo", KARAOKE_SYLLABLE_SYNC_FORMAT)),
        ),
        ("lyricsplus", 9, Some(duet("duet"))),
    ])
    .await;
    assert_eq!(chosen, "duet");
    assert_eq!(probed, ["spotify_color", "lyricsplus"]);
}

#[tokio::test]
async fn finer_sync_still_beats_voices() {
    for finer in ["KARAOKE_WORD_SYNCED", KARAOKE_SYLLABLE_SYNC_FORMAT] {
        let (chosen, _) = winner(vec![
            ("lyricsplus", 1, Some(line_duet("line duet"))),
            ("spotify_color", 9, Some(solo("finer solo", finer))),
        ])
        .await;
        assert_eq!(chosen, "finer solo");
    }
}

#[tokio::test]
async fn a_duet_already_found_does_not_ask_the_other_source() {
    let (chosen, probed) = winner(vec![
        ("lyricsplus", 1, Some(duet("duet"))),
        ("unison", 2, Some(duet("other"))),
    ])
    .await;
    assert_eq!(
        (chosen.as_str(), probed.as_slice()),
        ("duet", &["lyricsplus".to_string()][..])
    );
}

#[tokio::test]
async fn a_failing_unison_never_costs_the_lyrics() {
    let (chosen, probed) = winner(vec![
        (
            "lyricsplus",
            1,
            Some(solo("solo", KARAOKE_SYLLABLE_SYNC_FORMAT)),
        ),
        ("unison", 2, None),
        ("lrclib_synced", 3, None),
    ])
    .await;
    assert_eq!(chosen, "solo");
    assert_eq!(probed, ["lyricsplus", "unison"]);
}

#[test]
fn header_and_masked_words_change_in_every_copy() {
    let mut lyrics = duet("x");
    lyrics.lines.insert(
        0,
        LyricsLine {
            start_time_ms: 0,
            words: "Paper Boats - Nobody".into(),
            end_time_ms: None,
        },
    );
    let vocals = lyrics.vocals.as_mut().unwrap();
    let mut title = vocals.lines[1].clone();
    title.begin_ms = 0;
    title.words.truncate(1);
    title.words[0].text = "Paper Boats - Nobody".into();
    vocals.lines.insert(0, title);
    // La censura solo se restaura con tres palabras de contexto alrededor.
    vocals.lines[2].words[0].text = "T*n ".into();
    vocals.lines[2].words[1].text = "stars above the bay".into();
    lyrics.lines[2].words = "T*n stars above the bay".into();

    lyrics.refine("Nobody", "Paper Boats", 0.0);
    lyrics.restore_censored(&["Tin stars above the bay\nWe float"]);
    let vocals = lyrics.vocals.as_ref().unwrap();
    let texts: Vec<_> = vocals.plain_lines().into_iter().map(|l| l.words).collect();
    let lines: Vec<_> = lyrics.lines.iter().map(|l| l.words.clone()).collect();
    assert_eq!(texts, lines);
    assert_eq!(texts[1], "Tin stars above the bay");
}

#[tokio::test]
async fn a_karaoke_of_another_length_loses_the_voices_and_never_the_credit() {
    let mut plus = duet("x");
    plus.lend_to_karaoke(260.0);
    assert!(plus.vocals.is_none() && plus.plain_lyrics.is_some());

    let (result, _) = ask_unison(vec![(200, unison_body(|_| {}))], ISRC).await;
    let mut unison = result.unwrap();
    unison.lend_to_karaoke(260.0);
    let config = LyricsEngineConfig::default();
    assert!(!LyricsClient::content_matches_policy(
        &unison,
        "Paper Boats",
        &config
    ));
}

use super::*;

/// Letra inventada: dos voces, el conjunto, un coro en línea y otro que pisa a
/// la voz principal, más la traducción y la romanización que hay que descartar.
const DUET: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"
    xmlns:itunes="http://music.apple.com/lyric-ttml-internal" itunes:timing="Word">
<head><metadata>
<ttm:agent type="person" xml:id="v1"><ttm:name type="full">Uno</ttm:name></ttm:agent>
<ttm:agent type="person" xml:id="v2"/><ttm:agent type="group" xml:id="v1000"/>
<iTunesMetadata><translations><translation><text for="L1">Not a lyric</text></translation></translations></iTunesMetadata>
</metadata></head><body dur="1:00.000"><div begin="10.000" end="40.000">
<p begin="10.000" end="13.000" ttm:agent="v1"><span begin="10.000" end="10.400">Pa</span><span begin="10.400" end="10.900">per</span> <span begin="11.000" end="11.500">boats</span> <span ttm:role="x-bg" begin="12.000" end="13.000"><span begin="12.000" end="12.400">(pa</span><span begin="12.400" end="13.000">per)</span></span><span ttm:role="x-translation" xml:lang="es">Barcos</span><span ttm:role="x-roman">pe-per</span></p>
<p begin="20.000" end="23.000" ttm:agent="v2"><span begin="20.000" end="20.500">Tin</span> <span begin="21.000" end="22.000">stars</span> <span ttm:role="x-bg"><span begin="20.700" end="21.500">(oh)</span></span></p>
<p begin="30.000" end="32.000" ttm:agent="v1000"><span begin="30.000" end="31.000">Rock &amp;</span> <span begin="31.000" end="32.000">roam</span></p>
</div></body></tt>"#;

fn duet() -> VocalLyrics {
    VocalLyrics::parse_ttml(DUET).expect("valid fixture")
}

#[test]
fn keeps_agents_and_backing_and_drops_auxiliary_text() {
    let lyrics = duet();
    let agents: Vec<_> = lyrics
        .agents
        .iter()
        .map(|agent| (agent.id.as_str(), agent.kind))
        .collect();
    assert_eq!(
        agents,
        [
            ("v1", AgentKind::Person),
            ("v2", AgentKind::Person),
            ("v1000", AgentKind::Group)
        ]
    );
    let singers: Vec<_> = lyrics.lines.iter().map(|l| l.agent.as_deref()).collect();
    assert_eq!(singers, [Some("v1"), Some("v2"), Some("v1000")]);
    assert_eq!(VocalLine::text_of(&lyrics.lines[0].words), "Paper boats");
    assert_eq!(VocalLine::text_of(&lyrics.lines[0].backing), "paper");
    assert_eq!(lyrics.lines[0].backing[1].begin_ms, 12_400);
    assert!(lyrics.has_roles() && lyrics.word_timed);
}

#[test]
fn projects_to_plain_enhanced_lrc_with_backing_in_parentheses() {
    assert_eq!(
        duet().to_elrc().as_deref(),
        Some(
            "[00:10.00]<00:10.00>Pa<00:10.40>per <00:11.00>boats <00:12.00>(pa<00:12.40>per)\n\
             [00:20.00]<00:20.00>Tin <00:21.00>stars <00:21.00>(oh)\n\
             [00:30.00]<00:30.00>Rock & <00:31.00>roam\n"
        )
    );
    let plain = duet().plain_lines();
    assert_eq!(plain[0].words, "Paper boats (paper)");
    assert_eq!(plain[0].end_time_ms, Some(13_000));
}

#[test]
fn backing_that_starts_first_goes_first() {
    let mut lyrics = duet();
    for word in &mut lyrics.lines[1].backing {
        word.begin_ms = 19_000;
    }
    lyrics.lines[1].begin_ms = 19_000;
    assert_eq!(lyrics.plain_lines()[1].words, "(oh) Tin stars");
    assert!(lyrics
        .to_elrc()
        .unwrap()
        .contains("[00:19.00]<00:19.00>(oh) <00:20.00>Tin <00:21.00>stars\n"));
}

#[test]
fn canonical_ttml_reads_back_as_the_same_lyrics() {
    let mut lyrics = duet();
    lyrics.credit = Some(LyricsCredit {
        source: "Some \"Source\"".to_string(),
        url: "https://lyrics.invalid/song/1?a=1&b=2".to_string(),
        by: Some("<nobody>".to_string()),
        by_url: Some("https://lyrics.invalid/by/2".to_string()),
    });
    assert_eq!(VocalLyrics::parse_ttml(&lyrics.to_ttml()), Ok(lyrics));

    let line_timed = VocalLyrics {
        word_timed: false,
        ..VocalLyrics::parse_ttml(
            r#"<tt><body><p begin="1.5" end="3" agent="v1">One line <span role="x-bg">(hey)</span></p>
               <p begin="4" end="5" agent="v2">Two</p></body></tt>"#,
        )
        .unwrap()
    };
    assert_eq!(line_timed.to_elrc(), None);
    assert_eq!(line_timed.plain_lines()[0].words, "One line (hey)");
    assert_eq!(
        VocalLyrics::parse_ttml(&line_timed.to_ttml()).map(|l| l.plain_lines()),
        Ok(line_timed.plain_lines())
    );
}

#[test]
fn a_credit_is_only_read_from_our_namespace_and_with_https_links() {
    let doc =
        |credit: &str| format!("<tt><head>{credit}</head><body><p begin=\"1\">Hi</p></body></tt>");
    let credit = |xml: &str| VocalLyrics::parse_ttml(&doc(xml)).unwrap().credit;
    assert_eq!(
        credit(r#"<credit source="X" url="https://a.invalid"/>"#),
        None
    );
    assert_eq!(
        credit(r#"<s:credit xmlns:s="urn:syncify:lyrics" source="X" url="javascript:alert(1)"/>"#),
        None
    );
    let good = credit(
        r#"<s:credit xmlns:s="urn:syncify:lyrics" source="X" url="https://a.invalid" byUrl="file:///x"/>"#,
    )
    .unwrap();
    assert_eq!((good.source.as_str(), good.by_url), ("X", None));
}

#[test]
fn a_line_of_only_backing_joins_the_line_still_sounding() {
    let doc = |begin: &str| {
        format!(
            r#"<tt><body><p begin="1" end="5" agent="v1"><span begin="1" end="5">Long</span></p>
            <p begin="{begin}" end="7" agent="v1"><span role="x-bg"><span begin="{begin}" end="7">(la)</span></span></p></body></tt>"#
        )
    };
    let joined = VocalLyrics::parse_ttml(&doc("4")).unwrap();
    assert_eq!(joined.plain_lines().len(), 1);
    assert_eq!(joined.plain_lines()[0].words, "Long (la)");
    assert_eq!(joined.plain_lines()[0].end_time_ms, Some(7_000));

    let apart = VocalLyrics::parse_ttml(&doc("6")).unwrap();
    assert_eq!(apart.plain_lines().len(), 2);
    assert_eq!(apart.plain_lines()[1].words, "(la)");
}

#[test]
fn one_voice_without_backing_has_no_roles() {
    let solo = VocalLyrics::parse_ttml(
        r#"<tt><head><agent id="v1" type="person"/><agent id="v2" type="person"/></head>
        <body><p begin="1" agent="v1">a</p><p begin="2" agent="v1">b</p></body></tt>"#,
    )
    .unwrap();
    assert!(!solo.has_roles() && !solo.is_worth_keeping());
}

#[test]
fn rejects_hostile_documents() {
    let entity = r#"<!DOCTYPE tt [<!ENTITY x SYSTEM "file:///etc/hostname">]><tt><body><p begin="1">&x;</p></body></tt>"#;
    assert_eq!(
        VocalLyrics::parse_ttml(entity),
        Err(VocalTtmlError::DoctypeNotAllowed)
    );
    assert!(matches!(
        VocalLyrics::parse_ttml(r#"<tt><body><p begin="1">&x;</p></body></tt>"#),
        Err(VocalTtmlError::Malformed(_))
    ));
    assert!(matches!(
        VocalLyrics::parse_ttml(r#"<tt><body><p begin="1">cut"#),
        Err(VocalTtmlError::Malformed(_))
    ));
    let deep = format!("{}{}", "<a>".repeat(200), "</a>".repeat(200));
    assert_eq!(VocalLyrics::parse_ttml(&deep), Err(VocalTtmlError::TooDeep));
    let huge = "x".repeat(MAX_TTML_BYTES + 1);
    assert_eq!(
        VocalLyrics::parse_ttml(&huge),
        Err(VocalTtmlError::TooLarge)
    );
    assert_eq!(
        VocalLyrics::parse_ttml("<tt><body><p>untimed</p></body></tt>"),
        Err(VocalTtmlError::NoTimedLines)
    );
    for text in crate::hostile_input::strings(256, 64) {
        let _ = VocalLyrics::parse_ttml(&text);
        let doc = format!(
            "<tt><body><p begin=\"1\">{}</p></body></tt>",
            escape(text.as_str())
        );
        if let Ok(lyrics) = VocalLyrics::parse_ttml(&doc) {
            assert!(
                VocalLyrics::parse_ttml(&lyrics.to_ttml()).is_ok(),
                "{text:?}"
            );
        }
    }
}

#[test]
fn reads_every_clock_form() {
    for (clock, ms) in [
        ("12.345", Some(12_345)),
        ("12.5s", Some(12_500)),
        ("450ms", Some(450)),
        ("1:02.345", Some(62_345)),
        ("1:01:02.5", Some(3_662_500)),
        ("-1", None),
        ("NaN", None),
        ("inf", None),
        ("99999999", None),
        ("", None),
    ] {
        assert_eq!(parse_clock(clock), ms, "{clock}");
    }
}

#[test]
fn header_lines_and_masked_words_are_handled_like_in_the_lrc() {
    let mut lyrics = VocalLyrics::parse_ttml(
        r#"<tt><body><p begin="0.5" agent="v1">Paper Boats - Nobody</p>
        <p begin="1" agent="v1"><span begin="1">such</span> <span begin="2">a</span> <span begin="3">d**n</span> <span begin="4">mess</span></p>
        <p begin="6" agent="v2"><span begin="6">again</span></p></body></tt>"#,
    )
    .unwrap();
    lyrics.strip_header("Paper Boats", "Nobody");
    assert_eq!(lyrics.lines.len(), 2);
    lyrics.restore_censored(&["such a damn mess\nagain"]);
    assert_eq!(lyrics.plain_lines()[0].words, "such a damn mess");
    assert_eq!(lyrics.lines[0].words[2].begin_ms, 3_000);
}

#[test]
fn only_ttml_is_projected() {
    assert!(ttml_to_lrc(DUET)
        .unwrap()
        .starts_with("[00:10.00]<00:10.00>Pa"));
    assert_eq!(ttml_to_lrc("[00:01.00]hi"), None);
}

#[test]
fn shifting_moves_every_time_and_never_goes_before_the_start() {
    let ttml = duet().to_ttml();
    let later = VocalLyrics::parse_ttml(&shift_ttml_timestamps(&ttml, 2_000).unwrap()).unwrap();
    let mut expected = duet();
    for line in &mut expected.lines {
        line.begin_ms += 2_000;
        line.end_ms = line.end_ms.map(|ms| ms + 2_000);
        for word in line.words.iter_mut().chain(&mut line.backing) {
            word.begin_ms += 2_000;
            word.end_ms = word.end_ms.map(|ms| ms + 2_000);
        }
    }
    assert_eq!(later, expected);

    let start =
        VocalLyrics::parse_ttml(&shift_ttml_timestamps(&ttml, -3_600_000).unwrap()).unwrap();
    assert_eq!(start.lines.len(), expected.lines.len());
    assert!(start.lines.iter().all(|line| line.begin_ms == 0
        && line
            .words
            .iter()
            .chain(&line.backing)
            .all(|word| word.begin_ms == 0 && word.end_ms.unwrap_or(0) == 0)));
}

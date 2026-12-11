//! Tests del motor, movidos desde `src-tauri/src/download/lyrics.rs` con su
//! semántica intacta (los constructores se adaptan a la inyección de hooks).
// Configuraciones de test construidas con Default + reasignación, como en el
// original de `src-tauri`; el lint está permitido a nivel de crate allí.
#![allow(clippy::field_reassign_with_default)]

use std::sync::Arc;

use crate::client::response_sync_level;
use crate::{
    validate_and_embed_flac_lyrics, LyricsClient, LyricsEngineConfig, LyricsLine, LyricsResponse,
    LyricsSourceSetting, NoopHooks,
};
use syncify_lyrics_domain::{parse_lrc_line, SyncLevel};

/// Sonda ffmpeg best-effort con el flag de consola oculta del núcleo; si el
/// binario no está disponible, la verificación de decodificación se omite.
fn ffmpeg_command() -> std::process::Command {
    let mut cmd = std::process::Command::new("ffmpeg");
    syncify_core_domain::process::configure_hidden(&mut cmd);
    cmd
}

#[test]
fn source_policy_preserves_enabled_and_user_priority() {
    let mut config = LyricsEngineConfig::default();
    config.sources = vec![
        LyricsSourceSetting {
            provider_id: "lrclib_plain".into(),
            enabled: true,
            priority: 1,
        },
        LyricsSourceSetting {
            provider_id: "apple_music_ttml".into(),
            enabled: false,
            priority: 0,
        },
        LyricsSourceSetting {
            provider_id: "spotify_color".into(),
            enabled: true,
            priority: 2,
        },
        LyricsSourceSetting {
            provider_id: "genius".into(),
            enabled: true,
            priority: 0,
        },
    ];
    let client =
        LyricsClient::with_parts_and_config(reqwest::Client::new(), Arc::new(NoopHooks), config);
    let ids: Vec<_> = client
        .ordered_sources()
        .into_iter()
        .map(|source| source.provider_id)
        .collect();
    assert_eq!(ids, ["lrclib_plain", "spotify_color"]);
}

#[test]
fn sync_and_language_policy_reject_unmatched_candidates() {
    let mut config = LyricsEngineConfig::default();
    config.min_sync_level = "line".into();
    config.preferred_language = "es".into();
    let client =
        LyricsClient::with_parts_and_config(reqwest::Client::new(), Arc::new(NoopHooks), config);
    let mut candidate = LyricsResponse {
        lines: vec![],
        sync_type: "UNSYNCED".into(),
        instrumental: false,
        plain_lyrics: Some("Esta es una letra larga de una canción que cantamos juntos".into()),
        provider: "fixture".into(),
        source: "fixture".into(),
        elrc_content: None,
    };
    assert!(!client.policy_accepts(&candidate, "Canción"));
    candidate.sync_type = "LINE_SYNCED".into();
    candidate.plain_lyrics = Some(
        "These words are written in English, and they describe a song that we sing together".into(),
    );
    assert!(!client.policy_accepts(&candidate, "Canción"));
}

#[test]
fn cascade_keeps_below_target_candidates_but_search_filters_them() {
    let mut config = LyricsEngineConfig::default();
    config.min_sync_level = "word".into();
    let client = LyricsClient::with_parts_and_config(
        reqwest::Client::new(),
        Arc::new(NoopHooks),
        config.clone(),
    );
    let line = LyricsResponse {
        lines: vec![LyricsLine {
            start_time_ms: 10_000,
            words: "A line of the song".into(),
            end_time_ms: None,
        }],
        sync_type: "LINE_SYNCED".into(),
        instrumental: false,
        plain_lyrics: None,
        provider: "fixture".into(),
        source: "fixture".into(),
        elrc_content: None,
    };

    assert_eq!(response_sync_level(&line), SyncLevel::Line);
    assert!(
        !client.policy_accepts(&line, "Song"),
        "interactive search must keep enforcing the target"
    );
    assert!(
        LyricsClient::content_matches_policy(&line, "Song", &config),
        "the cascade must hold a below-target result to improve on it"
    );
}

use syncify_lyrics_domain::{
    fixtures::*, LyricsLineDomain, LyricsResolution, LyricsSyncType, ResolutionStatus,
};

struct TempFlac {
    pub path: std::path::PathBuf,
}

impl Drop for TempFlac {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn create_dummy_flac_file() -> TempFlac {
    let path = std::env::temp_dir().join(format!(
        "syncify_flac_test_{}.flac",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut data = Vec::new();
    data.extend_from_slice(b"fLaC");
    // Block 0: STREAMINFO (not last, len 34)
    data.push(0x00);
    data.extend_from_slice(&[0x00, 0x00, 0x22]);
    let mut streaminfo = vec![0u8; 34];
    streaminfo[0] = 0x10;
    streaminfo[1] = 0x00; // min block 4096
    streaminfo[2] = 0x10;
    streaminfo[3] = 0x00; // max block 4096
    streaminfo[10] = 0x0A;
    streaminfo[11] = 0xC4;
    streaminfo[12] = 0x42; // 44100Hz, 2 channels, 16 bps
    streaminfo[13] = 0xF0;
    streaminfo[14] = 0x00;
    streaminfo[15] = 0x00;
    streaminfo[16] = 0xAC;
    streaminfo[17] = 0x44; // total samples
    data.extend_from_slice(&streaminfo);

    // Block 1: VORBIS_COMMENT (last, 0x84)
    let mut comment_data = Vec::new();
    comment_data.extend_from_slice(&4u32.to_le_bytes());
    comment_data.extend_from_slice(b"test");
    comment_data.extend_from_slice(&0u32.to_le_bytes());
    data.push(0x84);
    let comment_len = comment_data.len() as u32;
    data.push((comment_len >> 16) as u8);
    data.push((comment_len >> 8) as u8);
    data.push(comment_len as u8);
    data.extend_from_slice(&comment_data);
    data.extend_from_slice(&[0xFF, 0xF8, 0x00, 0x00]);
    std::fs::write(&path, data).expect("Failed to write dummy FLAC");
    TempFlac { path }
}

#[test]
fn test_flac_validation_and_reread_lifecycle() {
    let flac = create_dummy_flac_file();
    let elrc_raw =
        "[00:10.00] <00:10.00>I <00:10.50>wish <00:11.00>you <00:11.50>could <00:12.00>swim";
    let plain_raw = "I wish you could swim";

    let resolution = LyricsResolution::new_resolved(
        "NetEase Cloud Music",
        "music.163.com",
        LyricsSyncType::KaraokeWordSynced,
        Some(elrc_raw.to_string()),
        Some(plain_raw.to_string()),
        vec![LyricsLineDomain {
            start_time_ms: 10000,
            words: "I wish you could swim".to_string(),
            end_time_ms: Some(12000),
        }],
        false,
        "music.163.com",
    );

    let result = validate_and_embed_flac_lyrics(&flac.path, &resolution);
    assert!(
        result.is_ok(),
        "validate_and_embed_flac_lyrics should succeed: {:?}",
        result.err()
    );

    // Re-read file with metaflac to assert persistence
    let verified = metaflac::Tag::read_from_path(&flac.path).expect("Must re-read FLAC");
    let comments = verified
        .vorbis_comments()
        .expect("Must have vorbis comments");

    assert_eq!(
        comments
            .get("LYRICS")
            .and_then(|v| v.first())
            .map(|s| s.as_str()),
        Some(elrc_raw)
    );
    assert_eq!(
        comments
            .get("UNSYNCEDLYRICS")
            .and_then(|v| v.first())
            .map(|s| s.as_str()),
        Some(plain_raw)
    );
}

#[test]
fn test_flac_nonexistent_and_empty_file_rejected() {
    let non_existent = std::env::temp_dir().join("non_existent_file_12345.flac");
    let resolution = LyricsResolution::new_resolved(
        "LRCLIB",
        "lrclib.net",
        LyricsSyncType::LineSynced,
        Some("[00:10.00]Hello".to_string()),
        Some("Hello".to_string()),
        vec![],
        false,
        "lrclib.net",
    );

    let res_nonexistent = validate_and_embed_flac_lyrics(&non_existent, &resolution);
    assert!(res_nonexistent.is_err());
    assert!(res_nonexistent.unwrap_err().contains("does not exist"));

    let empty_file = std::env::temp_dir().join("empty_file_12345.flac");
    std::fs::write(&empty_file, b"").unwrap();
    let res_empty = validate_and_embed_flac_lyrics(&empty_file, &resolution);
    let _ = std::fs::remove_file(&empty_file);
    assert!(res_empty.is_err());
    assert!(res_empty.unwrap_err().contains("empty"));
}

#[test]
fn test_unrelated_flac_tags_preserved_during_lyrics_embed() {
    let flac = create_dummy_flac_file();

    // 1. Write unrelated tags first (TITLE, ARTIST, ALBUM, ISRC, CUSTOM_TAG)
    {
        let mut tag = metaflac::Tag::read_from_path(&flac.path).unwrap();
        let comments = tag.vorbis_comments_mut();
        comments.set_title(vec!["Original Title".to_string()]);
        comments.set_artist(vec!["Original Artist".to_string()]);
        comments.set_album(vec!["Original Album".to_string()]);
        comments.set("ISRC", vec!["USRC12345678".to_string()]);
        comments.set("CUSTOM_TAG", vec!["CustomValue123".to_string()]);
        tag.write_to_path(&flac.path).unwrap();
    }

    // 2. Embed lyrics via validate_and_embed_flac_lyrics
    let resolution = LyricsResolution::new_resolved(
        "LRCLIB",
        "lrclib.net",
        LyricsSyncType::LineSynced,
        Some("[00:05.00]Line 1\n[00:10.00]Line 2".to_string()),
        Some("Line 1\nLine 2".to_string()),
        vec![],
        false,
        "lrclib.net",
    );
    let res = validate_and_embed_flac_lyrics(&flac.path, &resolution);
    assert!(res.is_ok());

    // 3. Re-read and assert all original tags are preserved
    let verified = metaflac::Tag::read_from_path(&flac.path).unwrap();
    let comments = verified.vorbis_comments().unwrap();

    assert_eq!(
        comments.title().and_then(|v| v.first()).map(|s| s.as_str()),
        Some("Original Title")
    );
    assert_eq!(
        comments
            .artist()
            .and_then(|v| v.first())
            .map(|s| s.as_str()),
        Some("Original Artist")
    );
    assert_eq!(
        comments.album().and_then(|v| v.first()).map(|s| s.as_str()),
        Some("Original Album")
    );
    assert_eq!(
        comments
            .get("ISRC")
            .and_then(|v| v.first())
            .map(|s| s.as_str()),
        Some("USRC12345678")
    );
    assert_eq!(
        comments
            .get("CUSTOM_TAG")
            .and_then(|v| v.first())
            .map(|s| s.as_str()),
        Some("CustomValue123")
    );
    assert_eq!(
        comments
            .get("LYRICS")
            .and_then(|v| v.first())
            .map(|s| s.as_str()),
        Some("[00:05.00]Line 1\n[00:10.00]Line 2")
    );
}

#[test]
fn test_flac_invalid_payloads_rejected() {
    let cases: &[(&str, &[u8], &str)] = &[
        (
            "non_flac",
            b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00",
            "Non-FLAC binary must be rejected",
        ),
        ("truncated", b"fLaC", "Truncated FLAC must be rejected"),
    ];

    for (label, payload, message) in cases {
        let path = std::env::temp_dir().join(format!(
            "syncify_backend_invalid_{}_{}.flac",
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, payload).unwrap();

        let resolution = LyricsResolution::new_resolved(
            "LRCLIB",
            "lrclib.net",
            LyricsSyncType::LineSynced,
            Some("[00:10.00]Hello".to_string()),
            Some("Hello".to_string()),
            vec![],
            false,
            "lrclib.net",
        );

        let res = validate_and_embed_flac_lyrics(&path, &resolution);
        let _ = std::fs::remove_file(&path);
        assert!(res.is_err(), "{message} ({label})");
    }
}

#[test]
fn test_flac_no_duplicate_lyrics_on_multiple_runs() {
    let flac = create_dummy_flac_file();
    let resolution1 = LyricsResolution::new_resolved(
        "NetEase Cloud Music",
        "music.163.com",
        LyricsSyncType::LineSynced,
        Some("[00:05.00]First Version".to_string()),
        Some("First Version".to_string()),
        vec![],
        false,
        "music.163.com",
    );
    let res1 = validate_and_embed_flac_lyrics(&flac.path, &resolution1);
    assert!(res1.is_ok());

    let resolution2 = LyricsResolution::new_resolved(
        "LRCLIB",
        "lrclib.net",
        LyricsSyncType::KaraokeWordSynced,
        Some("[00:05.00] <00:05.00>Second <00:06.00>Version".to_string()),
        Some("Second Version".to_string()),
        vec![],
        false,
        "lrclib.net",
    );
    let res2 = validate_and_embed_flac_lyrics(&flac.path, &resolution2);
    assert!(res2.is_ok());

    let verified = metaflac::Tag::read_from_path(&flac.path).unwrap();
    let comments = verified.vorbis_comments().unwrap();

    let lyrics_values = comments.get("LYRICS").unwrap();
    assert_eq!(
        lyrics_values.len(),
        1,
        "Exactly one LYRICS entry must exist"
    );
    assert_eq!(
        lyrics_values[0],
        "[00:05.00] <00:05.00>Second <00:06.00>Version"
    );

    let unsynced_values = comments.get("UNSYNCEDLYRICS").unwrap();
    assert_eq!(
        unsynced_values.len(),
        1,
        "Exactly one UNSYNCEDLYRICS entry must exist"
    );
    assert_eq!(unsynced_values[0], "Second Version");
}

#[test]
fn test_flac_real_downloaded_track_roundtrip() {
    let src_path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/silence.flac");
    assert!(
        src_path.is_file(),
        "Tracked FLAC fixture must be available in clean checkouts"
    );
    let temp_dest = std::env::temp_dir().join(format!(
        "syncify_real_flac_test_{}.flac",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::copy(&src_path, &temp_dest).expect("Copy real FLAC to temp path");

    // 1. Inspect before state
    let tag_before = metaflac::Tag::read_from_path(&temp_dest).expect("Read real FLAC before");
    let info_before = tag_before
        .get_streaminfo()
        .expect("STREAMINFO before")
        .clone();
    let pics_before: Vec<_> = tag_before
        .pictures()
        .map(|p| (p.picture_type, p.mime_type.clone(), p.data.len()))
        .collect();
    let comments_before = tag_before.vorbis_comments().cloned();

    let orig_sample_rate = info_before.sample_rate;
    let orig_bits_per_sample = info_before.bits_per_sample;
    let orig_total_samples = info_before.total_samples;
    let orig_channels = info_before.num_channels;
    let orig_duration = (orig_total_samples as f64) / (orig_sample_rate as f64);
    let orig_md5 = info_before.md5;

    // Verify pre-embed audio decode validity with ffmpeg if available
    let ffmpeg_check_before = ffmpeg_command()
        .args([
            "-v",
            "error",
            "-i",
            temp_dest.to_str().unwrap(),
            "-f",
            "null",
            "-",
        ])
        .output();
    if let Ok(out) = &ffmpeg_check_before {
        assert!(
            out.status.success(),
            "Pre-embed ffmpeg decode failed: {:?}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 2. Embed Enhanced LRC
    let elrc = "[00:01.00] <00:01.00>At <00:01.50>first <00:02.00>I <00:02.50>was <00:03.00>afraid\n[00:03.50] <00:03.50>I <00:04.00>was <00:04.50>petrified";
    let resolution = LyricsResolution::new_resolved(
        "NetEase Cloud Music",
        "music.163.com",
        LyricsSyncType::KaraokeWordSynced,
        Some(elrc.to_string()),
        Some("At first I was afraid\nI was petrified".to_string()),
        vec![],
        false,
        "music.163.com",
    );

    let res = validate_and_embed_flac_lyrics(&temp_dest, &resolution);
    assert!(
        res.is_ok(),
        "Embedding into real FLAC must succeed: {:?}",
        res.err()
    );

    // 3. Inspect after state
    let tag_after = metaflac::Tag::read_from_path(&temp_dest).expect("Read real FLAC after");
    let info_after = tag_after.get_streaminfo().expect("STREAMINFO after");

    // Assert STREAMINFO is 100% byte-exact preserved
    assert_eq!(
        info_after.sample_rate, orig_sample_rate,
        "Sample rate must not change"
    );
    assert_eq!(
        info_after.bits_per_sample, orig_bits_per_sample,
        "Bits per sample must not change"
    );
    assert_eq!(
        info_after.total_samples, orig_total_samples,
        "Total audio samples must not change"
    );
    assert_eq!(
        info_after.num_channels, orig_channels,
        "Channels must not change"
    );
    assert_eq!(
        info_after.md5, orig_md5,
        "MD5 audio checksum must not change"
    );

    let duration_after = (info_after.total_samples as f64) / (info_after.sample_rate as f64);
    assert!(
        (duration_after - orig_duration).abs() < f64::EPSILON,
        "Duration must not change"
    );

    // Assert PICTURE blocks are 100% preserved
    let pics_after: Vec<_> = tag_after
        .pictures()
        .map(|p| (p.picture_type, p.mime_type.clone(), p.data.len()))
        .collect();
    assert_eq!(
        pics_after, pics_before,
        "PICTURE metadata blocks must be preserved"
    );

    // Assert unrelated Vorbis comments are preserved
    let comments_after = tag_after.vorbis_comments().expect("VorbisComments after");
    if let Some(cb) = comments_before {
        if let Some(titles) = cb.title() {
            assert_eq!(
                comments_after.title(),
                Some(titles),
                "TITLE tag must be preserved"
            );
        }
        if let Some(artists) = cb.artist() {
            assert_eq!(
                comments_after.artist(),
                Some(artists),
                "ARTIST tag must be preserved"
            );
        }
        if let Some(albums) = cb.album() {
            assert_eq!(
                comments_after.album(),
                Some(albums),
                "ALBUM tag must be preserved"
            );
        }
    }

    // Assert lyrics match exactly and have no duplicates
    let lyrics_entries = comments_after
        .get("LYRICS")
        .expect("LYRICS entry must exist");
    assert_eq!(
        lyrics_entries.len(),
        1,
        "Exactly one LYRICS entry must exist"
    );
    assert_eq!(lyrics_entries[0], elrc);

    let unsynced_entries = comments_after
        .get("UNSYNCEDLYRICS")
        .expect("UNSYNCEDLYRICS entry must exist");
    assert_eq!(
        unsynced_entries.len(),
        1,
        "Exactly one UNSYNCEDLYRICS entry must exist"
    );
    assert_eq!(
        unsynced_entries[0],
        "At first I was afraid\nI was petrified"
    );

    // Verify post-embed audio decode validity with ffmpeg (bit-exact stream playable)
    let ffmpeg_check_after = ffmpeg_command()
        .args([
            "-v",
            "error",
            "-i",
            temp_dest.to_str().unwrap(),
            "-f",
            "null",
            "-",
        ])
        .output();
    if let Ok(out) = &ffmpeg_check_after {
        assert!(
            out.status.success(),
            "Post-embed ffmpeg decode failed: {:?}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let _ = std::fs::remove_file(&temp_dest);
}

#[test]
fn test_backend_lyricsplus_word_http_fixture() {
    let json: serde_json::Value = serde_json::from_str(FIXTURE_LYRICSPLUS_WORD_JSON).unwrap();
    let synced = json["syncedLyrics"].as_str().unwrap();
    let mut lines = Vec::new();

    for raw in synced.lines() {
        if let Some(parsed) = parse_lrc_line(raw) {
            lines.push(parsed);
        }
    }

    let res = LyricsResolution::new_resolved(
        "LyricsPlus",
        "lyricsplus-backend",
        LyricsSyncType::KaraokeWordSynced,
        Some(synced.to_string()),
        Some("Is this the real life\nIs this just fantasy".to_string()),
        lines,
        false,
        "lyricsplus-backend",
    );

    assert_eq!(res.status, ResolutionStatus::Resolved);
    assert_eq!(res.provider, "LyricsPlus");
    assert_eq!(res.sync_type, LyricsSyncType::KaraokeWordSynced);
    assert_eq!(res.lines.len(), 4);
}

// LY03 (#184) — caracterización de la caché de identidad ANTES de la caché
// negativa persistente. `LYRICS_CACHE` es un mapa en memoria por identidad
// (artista, título, álbum normalizados) que guarda también las resoluciones
// no resueltas y no tiene caducidad ni granularidad por Fuente de letras: un
// segundo intento de la misma identidad devuelve el fallo cacheado sin volver
// a sondear mientras viva el proceso. Estos tests fijan ese contrato para que
// la entrega de #184 no lo cambie por accidente.
//
// El mapa es global al proceso y el harness ejecuta los tests en paralelo:
// ambos tests lo vacían y escriben, así que se serializan con este mutex. Sin
// él, uno puede borrar la entrada del otro entre el `set` y la lectura.
static IDENTITY_CACHE_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn identity_cache_key_normalizes_case_and_whitespace() {
    let _guard = IDENTITY_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    crate::cache::clear_lyrics_cache();
    crate::cache::set_cached_lyrics(
        "  Artist X ",
        "Song Y ",
        Some("Album Z"),
        LyricsResolution::new_not_found("Orchestrator", "multi_provider_cascade"),
        None,
    );

    let cache = crate::cache::LYRICS_CACHE.read().unwrap();
    let entries = cache.as_ref().expect("la caché se inicializa al sembrar");
    assert_eq!(
        entries.keys().cloned().collect::<Vec<_>>(),
        vec!["artist x:::song y:::album z".to_string()],
        "la clave es artista:::título:::álbum en minúsculas y sin espacios de borde"
    );
}

#[test]
fn identity_cache_reuses_negative_resolution_without_expiry() {
    let _guard = IDENTITY_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    futures::executor::block_on(async {
        crate::cache::clear_lyrics_cache();

        // Sin fuentes configuradas, una sonda real no podría devolver nada: si
        // el resultado no viniera de la caché, el test lo delataría como
        // no-resuelto recién orquestado en vez de la resolución sembrada.
        let mut config = LyricsEngineConfig::default();
        config.sources.clear();
        let client = LyricsClient::with_parts_and_config(
            reqwest::Client::new(),
            Arc::new(NoopHooks),
            config,
        );
        let service = crate::pipeline::LyricsPipelineService::with_client(client);

        let mut negative =
            LyricsResolution::new_not_found("Orchestrator", "multi_provider_cascade");
        negative.error = Some("fallo sembrado por el test".to_string());
        crate::cache::set_cached_lyrics(
            "Artist X",
            "Song Y",
            Some("Album Z"),
            negative.clone(),
            None,
        );

        let (resolution, sidecar) = service
            .resolve_lyrics_and_sidecar("artist x", "song y", Some("album z"), 180.0)
            .await
            .expect("la caché negativa se sirve como resultado");

        assert_eq!(resolution, negative);
        assert_eq!(sidecar, None);
    });
}

// LY03 (#184) — el clasificador es el vocabulario que persiste la caché
// negativa: `reason` en `lyrics_resolution_failures`. Los mensajes vienen de
// los fetchers reales del motor, no de ejemplos inventados.

#[test]
fn failure_classifier_covers_the_engine_vocabulary() {
    use crate::failures::{classify_failure_message, LyricsFailureKind};

    for (message, expected) in [
        ("No lyrics found", LyricsFailureKind::NotFound),
        (
            "QQMusic: 0 matches for Artist - Song",
            LyricsFailureKind::NotFound,
        ),
        (
            "LRCLIB search failed: HTTP 429 Too Many Requests",
            LyricsFailureKind::RateLimited,
        ),
        (
            "Musixmatch token.get returned status 401",
            LyricsFailureKind::RequiresAuth,
        ),
        (
            "Spotify sp_dc token is not configured",
            LyricsFailureKind::RequiresAuth,
        ),
        (
            "NetEase search request failed: error sending request for url: connection refused",
            LyricsFailureKind::SourceUnavailable,
        ),
        (
            "LRCLIB request timed out after 10000ms",
            LyricsFailureKind::SourceUnavailable,
        ),
        (
            "Kugou search parse failed: error decoding response body",
            LyricsFailureKind::Failed,
        ),
        (
            // A transport error whose URL carries Musixmatch's `usertoken`
            // contains the word "token" but is not an auth failure.
            "Musixmatch search request failed: error sending request for url \
             (https://api.musixmatch.com/ws/1.1/matcher.lyrics.get?usertoken=SECRET123)",
            LyricsFailureKind::SourceUnavailable,
        ),
    ] {
        assert_eq!(
            classify_failure_message(message),
            expected,
            "mensaje clasificado mal: {message:?}"
        );
    }
}

#[test]
fn failure_detail_redacts_credentials_before_persistence() {
    use crate::failures::redact_failure_detail;

    let musixmatch = "error sending request for url \
         (https://api.musixmatch.com/ws/1.1/matcher.lyrics.get?q_track=Song&usertoken=SECRET123&format=json)";
    let redacted = redact_failure_detail(musixmatch);
    assert!(
        !redacted.contains("SECRET123"),
        "el usertoken no sobrevive a la redacción: {redacted}"
    );
    assert!(
        redacted.contains("usertoken=[REDACTED]"),
        "el parámetro se conserva redactado: {redacted}"
    );
    assert!(
        redacted.contains("q_track=Song"),
        "los parámetros inocuos se conservan: {redacted}"
    );

    let with_userinfo = "error sending request for url \
         (https://alice:hunter2@example.com/path?access_token=abc123&sp_dc=cookie-value)";
    let redacted = redact_failure_detail(with_userinfo);
    assert!(!redacted.contains("hunter2"), "{redacted}");
    assert!(!redacted.contains("abc123"), "{redacted}");
    assert!(!redacted.contains("cookie-value"), "{redacted}");
    assert!(
        redacted.contains("[REDACTED]@example.com"),
        "el host se conserva y el userinfo se redacta: {redacted}"
    );
}

#[test]
fn cascade_skips_sources_with_a_fresh_failure_without_contacting_them() {
    futures::executor::block_on(async {
        let mut config = LyricsEngineConfig::default();
        config.sources = vec![
            LyricsSourceSetting {
                provider_id: "lrclib_synced".into(),
                enabled: true,
                priority: 1,
            },
            LyricsSourceSetting {
                provider_id: "kugou".into(),
                enabled: true,
                priority: 2,
            },
        ];
        let client = LyricsClient::with_parts_and_config(
            reqwest::Client::new(),
            Arc::new(NoopHooks),
            config,
        );

        let skip: std::collections::HashSet<String> =
            ["kugou".to_string(), "lrclib_synced".to_string()]
                .into_iter()
                .collect();
        let report = client
            .fetch_all_sources_skipping("Artist", "Song", 180.0, &skip)
            .await;

        assert_eq!(
            report.skipped,
            vec!["lrclib_synced".to_string(), "kugou".to_string()],
            "las fuentes con fallo vigente se saltan en el orden de prioridad"
        );
        assert!(
            report.failures.is_empty(),
            "saltar no inventa fallos nuevos"
        );
        assert!(report.response.is_none(), "no hay sondas, no hay candidato");
        assert_eq!(
            report.error.as_deref(),
            Some("No lyrics matched enabled sources and lyrics policy")
        );
    });
}

// LY14 (#192) — letra nativa de Tidal: el candidato del proveedor compite por
// Nivel de sincronía y solo gana cuando es estrictamente más fino. El gateway
// es falso: estos tests no contactan red; el E2E real vive en
// `src-tauri/tests/tidal_native_lyrics_live_test.rs` tras `#[ignore]`.

fn fixture_generic_line_resolution() -> LyricsResolution {
    LyricsResolution::new_resolved(
        "LRCLIB",
        "lrclib_synced",
        LyricsSyncType::LineSynced,
        Some("[00:10.00]I wish you could swim".to_string()),
        Some("I wish you could swim".to_string()),
        vec![LyricsLineDomain {
            start_time_ms: 10000,
            words: "I wish you could swim".to_string(),
            end_time_ms: None,
        }],
        false,
        "lrclib.net",
    )
}

/// Gateway falso del pipeline Tidal: devuelve el payload nativo ya parseado.
async fn fake_tidal_native_gateway(payload: &serde_json::Value) -> Option<LyricsResponse> {
    crate::native::parse_tidal_native_payload(payload)
}

fn fake_native_json(subtitles: &str, lyrics: &str) -> serde_json::Value {
    serde_json::json!({ "subtitles": subtitles, "lyrics": lyrics })
}

#[test]
fn tidal_native_payload_parsing_by_shape() {
    struct Case {
        label: &'static str,
        subtitles: &'static str,
        lyrics: &'static str,
        sync_type: &'static str,
        lines: usize,
        first_start_ms: Option<i64>,
        elrc_contains: Option<&'static str>,
        elrc_is_none: bool,
        plain_lyrics: Option<&'static str>,
        check_provider: bool,
    }

    let cases = [
        Case {
            label: "line",
            subtitles: "[00:10.00]I wish you could swim\n[00:12.50]Like dolphins can swim",
            lyrics: "I wish you could swim\nLike dolphins can swim",
            sync_type: "LINE_SYNCED",
            lines: 2,
            first_start_ms: Some(10_000),
            elrc_contains: None,
            elrc_is_none: true,
            plain_lyrics: Some("I wish you could swim\nLike dolphins can swim"),
            check_provider: true,
        },
        Case {
            label: "word",
            subtitles:
                "[00:10.00] <00:10.00>I <00:10.50>wish <00:11.00>you <00:11.50>could <00:12.00>swim",
            lyrics: "",
            sync_type: "WORD_SYNCED",
            lines: 1,
            first_start_ms: None,
            elrc_contains: Some("<00:10.50>"),
            elrc_is_none: false,
            plain_lyrics: None,
            check_provider: false,
        },
        Case {
            label: "plain",
            subtitles: "",
            lyrics: "I wish you could swim\nLike dolphins can swim",
            sync_type: "PLAIN",
            lines: 0,
            first_start_ms: None,
            elrc_contains: None,
            elrc_is_none: false,
            plain_lyrics: Some("I wish you could swim\nLike dolphins can swim"),
            check_provider: false,
        },
    ];

    for case in cases {
        let payload = fake_native_json(case.subtitles, case.lyrics);
        let candidate = crate::native::parse_tidal_native_payload(&payload)
            .unwrap_or_else(|| panic!("el payload {} produce candidato", case.label));

        if case.check_provider {
            assert_eq!(candidate.provider, "Tidal", "caso {}", case.label);
            assert_eq!(candidate.source, "tidal_native", "caso {}", case.label);
        }
        assert_eq!(candidate.sync_type, case.sync_type, "caso {}", case.label);
        assert_eq!(candidate.lines.len(), case.lines, "caso {}", case.label);
        if let Some(start) = case.first_start_ms {
            assert_eq!(
                candidate.lines[0].start_time_ms, start,
                "caso {}",
                case.label
            );
        }
        if case.elrc_is_none {
            assert!(candidate.elrc_content.is_none(), "caso {}", case.label);
        }
        if let Some(fragment) = case.elrc_contains {
            assert!(
                candidate
                    .elrc_content
                    .as_deref()
                    .is_some_and(|elrc| elrc.contains(fragment)),
                "caso {}: el ELRC conserva los tiempos de palabra",
                case.label
            );
        }
        if let Some(plain) = case.plain_lyrics {
            assert_eq!(
                candidate.plain_lyrics.as_deref(),
                Some(plain),
                "caso {}: la copia plana esperada",
                case.label
            );
        }
    }
}

#[test]
fn tidal_native_payload_without_content_is_not_a_candidate() {
    for payload in [
        serde_json::json!({}),
        serde_json::json!({ "subtitles": "   ", "lyrics": "" }),
        serde_json::json!({ "trackId": 42 }),
    ] {
        assert!(crate::native::parse_tidal_native_payload(&payload).is_none());
    }
}

fn competing_service(
    min_sync_level: &str,
    preferred_language: &str,
) -> crate::pipeline::LyricsPipelineService {
    let mut config = LyricsEngineConfig::default();
    config.sources.clear();
    config.min_sync_level = min_sync_level.to_string();
    config.preferred_language = preferred_language.to_string();
    crate::pipeline::LyricsPipelineService::with_client(LyricsClient::with_parts_and_config(
        reqwest::Client::new(),
        Arc::new(NoopHooks),
        config,
    ))
}

#[test]
fn native_candidate_competes_with_generic_source_by_case() {
    struct Case {
        label: &'static str,
        min_sync_level: &'static str,
        preferred_language: &'static str,
        subtitles: &'static str,
        lyrics: &'static str,
        seed_sidecar: bool,
        expected_provider: &'static str,
        expected_sync: LyricsSyncType,
        expected_sidecar_contains: Option<&'static str>,
    }

    let cases = [
        Case {
            label: "word gana",
            min_sync_level: "line",
            preferred_language: "original",
            subtitles:
                "[00:10.00] <00:10.00>I <00:10.50>wish <00:11.00>you <00:11.50>could <00:12.00>swim",
            lyrics: "",
            seed_sidecar: true,
            expected_provider: "Tidal",
            expected_sync: LyricsSyncType::KaraokeWordSynced,
            expected_sidecar_contains: Some("<00:10.50>"),
        },
        Case {
            label: "empate conserva genérico",
            min_sync_level: "line",
            preferred_language: "original",
            subtitles: "[00:10.00]I wish you could swim\n[00:12.50]Like dolphins can swim",
            lyrics: "",
            seed_sidecar: true,
            expected_provider: "LRCLIB",
            expected_sync: LyricsSyncType::LineSynced,
            expected_sidecar_contains: None,
        },
        Case {
            label: "plain no degrada",
            min_sync_level: "line",
            preferred_language: "original",
            subtitles: "",
            lyrics: "I wish you could swim\nLike dolphins can swim",
            seed_sidecar: true,
            expected_provider: "LRCLIB",
            expected_sync: LyricsSyncType::LineSynced,
            expected_sidecar_contains: None,
        },
        Case {
            label: "idioma rechaza",
            min_sync_level: "line",
            preferred_language: "es",
            subtitles:
                "[00:10.00] <00:10.00>I <00:10.50>wish <00:11.00>you <00:11.50>could <00:12.00>swim",
            lyrics: "",
            seed_sidecar: false,
            expected_provider: "LRCLIB",
            expected_sync: LyricsSyncType::LineSynced,
            expected_sidecar_contains: None,
        },
    ];

    let _guard = IDENTITY_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    futures::executor::block_on(async {
        for case in cases {
            crate::cache::clear_lyrics_cache();
            let service = competing_service(case.min_sync_level, case.preferred_language);
            crate::cache::set_cached_lyrics(
                "Artist X",
                "Song Y",
                Some("Album Z"),
                fixture_generic_line_resolution(),
                if case.seed_sidecar {
                    fixture_generic_line_resolution().generate_sidecar_lrc()
                } else {
                    None
                },
            );

            let native =
                fake_tidal_native_gateway(&fake_native_json(case.subtitles, case.lyrics)).await;

            let (winner, sidecar) = service
                .resolve_lyrics_and_sidecar_competing(
                    "artist x",
                    "song y",
                    Some("album z"),
                    180.0,
                    native,
                )
                .await
                .expect("competición resuelta");

            assert_eq!(
                winner.provider, case.expected_provider,
                "caso {}",
                case.label
            );
            assert_eq!(winner.sync_type, case.expected_sync, "caso {}", case.label);
            if let Some(fragment) = case.expected_sidecar_contains {
                assert!(
                    sidecar.is_some_and(|lrc| lrc.contains(fragment)),
                    "caso {}: el sidecar se genera del ganador nativo, no del genérico",
                    case.label
                );
            }
        }
    });
}

#[test]
fn without_a_native_candidate_the_generic_result_is_unchanged() {
    let _guard = IDENTITY_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    futures::executor::block_on(async {
        crate::cache::clear_lyrics_cache();
        let service = competing_service("line", "original");
        let generic = fixture_generic_line_resolution();
        crate::cache::set_cached_lyrics(
            "Artist X",
            "Song Y",
            Some("Album Z"),
            generic.clone(),
            fixture_generic_line_resolution().generate_sidecar_lrc(),
        );

        let (plain_call, plain_sidecar) = service
            .resolve_lyrics_and_sidecar("artist x", "song y", Some("album z"), 180.0)
            .await
            .expect("resolución genérica");
        let (competing_call, competing_sidecar) = service
            .resolve_lyrics_and_sidecar_competing(
                "artist x",
                "song y",
                Some("album z"),
                180.0,
                None,
            )
            .await
            .expect("resolución genérica");

        assert_eq!(plain_call, generic);
        assert_eq!(competing_call, plain_call);
        assert_eq!(competing_sidecar, plain_sidecar);
    });
}

#[test]
fn native_candidate_is_rejudged_instead_of_being_frozen_in_the_cache() {
    let _guard = IDENTITY_CACHE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    futures::executor::block_on(async {
        crate::cache::clear_lyrics_cache();
        let service = competing_service("line", "original");
        crate::cache::set_cached_lyrics(
            "Artist X",
            "Song Y",
            Some("Album Z"),
            fixture_generic_line_resolution(),
            None,
        );

        let native = fake_tidal_native_gateway(&fake_native_json(
            "[00:10.00] <00:10.00>I <00:10.50>wish <00:11.00>you <00:11.50>could <00:12.00>swim",
            "",
        ))
        .await;

        let (first, _) = service
            .resolve_lyrics_and_sidecar_competing(
                "artist x",
                "song y",
                Some("album z"),
                180.0,
                native,
            )
            .await
            .expect("competición resuelta");
        let (second, _) = service
            .resolve_lyrics_and_sidecar_competing(
                "artist x",
                "song y",
                Some("album z"),
                180.0,
                None,
            )
            .await
            .expect("resolución genérica");

        assert_eq!(first.provider, "Tidal");
        assert_eq!(
            second.provider, "LRCLIB",
            "la caché guarda la resolución genérica, no el ganador nativo"
        );
    });
}

#[test]
fn tidal_native_payload_falls_back_to_lyrics_when_subtitles_have_no_timestamps() {
    let payload = fake_native_json(
        "not lrc at all",
        "[00:10.00]I wish you could swim\n[00:12.50]Like dolphins can swim",
    );
    let candidate = crate::native::parse_tidal_native_payload(&payload)
        .expect("las lyrics con timestamps siguen siendo una versión sincronizada");

    assert_eq!(candidate.sync_type, "LINE_SYNCED");
    assert_eq!(candidate.lines.len(), 2);
}

#[test]
fn tidal_native_payload_orders_lines_by_timestamp() {
    let payload = fake_native_json(
        "[00:12.50]Like dolphins can swim\n[00:10.00]I wish you could swim",
        "",
    );
    let candidate = crate::native::parse_tidal_native_payload(&payload)
        .expect("las subtitles producen candidato");

    let starts: Vec<i64> = candidate.lines.iter().map(|l| l.start_time_ms).collect();
    assert_eq!(starts, vec![10_000, 12_500]);
}

// #761 — `storage_format` decide qué ficheros escriben las rutas automáticas.

fn storage_service(storage_format: &str) -> crate::pipeline::LyricsPipelineService {
    let mut config = LyricsEngineConfig::default();
    config.sources.clear();
    config.min_sync_level = "none".to_string();
    config.storage_format = storage_format.to_string();
    crate::pipeline::LyricsPipelineService::with_client(LyricsClient::with_parts_and_config(
        reqwest::Client::new(),
        Arc::new(NoopHooks),
        config,
    ))
}

#[test]
fn storage_format_maps_to_the_files_the_pipeline_may_write() {
    let cases = [
        ("lrc", true, true),
        ("LRC", true, true),
        ("ttml", true, true),
        ("something-unknown", true, true),
        ("embedded", false, true),
        (" Embedded ", false, true),
        ("database", false, false),
    ];
    for (format, sidecar, embed) in cases {
        let mut config = LyricsEngineConfig::default();
        config.storage_format = format.to_string();
        let policy = config.storage_policy();
        assert_eq!(policy.write_sidecar, sidecar, "sidecar con {format:?}");
        assert_eq!(policy.embed_in_tags, embed, "tags con {format:?}");
    }
}

#[tokio::test]
async fn sidecar_only_leaves_the_service_when_the_format_is_lrc() {
    let payload = fake_native_json("[00:10.00]Storage format probe line", "");
    for (format, expects_sidecar) in [("lrc", true), ("embedded", false), ("database", false)] {
        let service = storage_service(format);
        let native = fake_tidal_native_gateway(&payload).await;
        let (resolution, sidecar) = service
            .resolve_lyrics_and_sidecar_competing(
                "Storage Artist",
                "Storage Title",
                None,
                200.0,
                native,
            )
            .await
            .unwrap();
        assert_eq!(
            resolution.status,
            syncify_lyrics_domain::ResolutionStatus::Resolved,
            "la letra se resuelve con {format}"
        );
        assert_eq!(sidecar.is_some(), expects_sidecar, "sidecar con {format}");
    }
}

// #762 — petición nativa de Tidal contra un servidor local (sin red).

/// Servidor HTTP mínimo: responde una vez por conexión con `status` y `body`
/// y entrega la petición cruda recibida.
async fn one_shot_server(
    status: u16,
    body: &'static str,
) -> (String, tokio::sync::oneshot::Receiver<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let n = socket.read(&mut buf).await.unwrap();
        let _ = tx.send(String::from_utf8_lossy(&buf[..n]).to_string());
        let response = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = socket.write_all(response.as_bytes()).await;
    });
    (base, rx)
}

fn tidal_access(base_url: String) -> crate::native::TidalNativeAccess {
    let mut access = crate::native::TidalNativeAccess::new(
        "secret-token-xyz".to_string(),
        Some("MX".into()),
        24167,
    );
    access.base_url = base_url;
    access
}

#[tokio::test]
async fn tidal_native_request_uses_bearer_header_and_country_query() {
    let body = r#"{"trackId":24167,"lyricsProvider":"Musixmatch","subtitles":"[00:10.00]I wish you could swim\n[00:12.50]Like dolphins can swim","lyrics":"I wish you could swim\nLike dolphins can swim"}"#;
    let (base, request) = one_shot_server(200, body).await;
    let candidate =
        crate::native::fetch_tidal_native_lyrics(&reqwest::Client::new(), &tidal_access(base))
            .await
            .unwrap()
            .expect("el payload con subtitles produce candidato");
    assert_eq!(candidate.sync_type, "LINE_SYNCED");
    assert_eq!(candidate.lines.len(), 2);

    let raw = request.await.unwrap();
    let first_line = raw.lines().next().unwrap();
    assert_eq!(
        first_line,
        "GET /v1/tracks/24167/lyrics?countryCode=MX HTTP/1.1"
    );
    assert!(
        raw.to_ascii_lowercase()
            .contains("authorization: bearer secret-token-xyz"),
        "el token viaja en la cabecera"
    );
    assert!(!first_line.contains("secret-token-xyz"), "nunca en la URL");
}

#[tokio::test]
async fn tidal_native_not_found_is_no_candidate_and_errors_never_leak_the_token() {
    let (base, _) = one_shot_server(404, "{}").await;
    let none =
        crate::native::fetch_tidal_native_lyrics(&reqwest::Client::new(), &tidal_access(base))
            .await
            .unwrap();
    assert!(none.is_none(), "404: Tidal no tiene letra para la pista");

    let (base, _) = one_shot_server(401, r#"{"status":401}"#).await;
    let error =
        crate::native::fetch_tidal_native_lyrics(&reqwest::Client::new(), &tidal_access(base))
            .await
            .expect_err("401 es un error, no una letra");
    assert!(error.to_string().contains("401"));
    assert!(!error.to_string().contains("secret-token-xyz"));
    assert!(!format!("{:?}", tidal_access("http://x".into())).contains("secret-token-xyz"));
}

#[tokio::test]
async fn tidal_pipeline_entry_competes_when_enabled_and_never_calls_when_disabled() {
    let body =
        r#"{"subtitles":"[00:10.00]Native line probe\n[00:12.50]Second native line","lyrics":""}"#;

    let (base, request) = one_shot_server(200, body).await;
    let service = storage_service("lrc");
    let (resolution, sidecar) = service
        .resolve_lyrics_and_sidecar_with_tidal(
            &tidal_access(base),
            "Tidal Artist",
            "Tidal Title",
            None,
            200.0,
        )
        .await
        .unwrap();
    assert_eq!(
        resolution.status,
        syncify_lyrics_domain::ResolutionStatus::Resolved
    );
    assert_eq!(resolution.provider, "Tidal");
    assert!(sidecar.is_some());
    assert!(request.await.is_ok(), "la petición salió");

    // Desactivado: ni siquiera se abre la conexión.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let mut config = LyricsEngineConfig::default();
    config.sources.clear();
    config.tidal_native_enabled = false;
    let off = crate::pipeline::LyricsPipelineService::with_client(
        LyricsClient::with_parts_and_config(reqwest::Client::new(), Arc::new(NoopHooks), config),
    );
    let (resolution, _) = off
        .resolve_lyrics_and_sidecar_with_tidal(
            &tidal_access(base),
            "Tidal Artist Off",
            "Tidal Title Off",
            None,
            200.0,
        )
        .await
        .unwrap();
    assert_ne!(
        resolution.status,
        syncify_lyrics_domain::ResolutionStatus::Resolved
    );
    let accepted =
        tokio::time::timeout(std::time::Duration::from_millis(100), listener.accept()).await;
    assert!(
        accepted.is_err(),
        "con el ajuste apagado no hay petición a Tidal"
    );
}

#[tokio::test]
async fn tidal_native_failure_leaves_the_generic_result_untouched() {
    let (base, _) = one_shot_server(500, "boom").await;
    let service = storage_service("lrc");
    let (resolution, sidecar) = service
        .resolve_lyrics_and_sidecar_with_tidal(
            &tidal_access(base),
            "Tidal Artist Err",
            "Tidal Title Err",
            None,
            200.0,
        )
        .await
        .unwrap();
    assert_ne!(
        resolution.status,
        syncify_lyrics_domain::ResolutionStatus::Resolved
    );
    assert!(sidecar.is_none());
}

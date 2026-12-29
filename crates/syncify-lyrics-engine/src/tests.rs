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
use syncify_lyrics_domain::{parse_lrc_line, SyncLevel, KARAOKE_SYLLABLE_SYNC_FORMAT};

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
        matched: None,
        vocals: None,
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
        matched: None,
        vocals: None,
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
    let entries = cache
        .entries
        .as_ref()
        .expect("la caché se inicializa al sembrar");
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

        let crate::pipeline::LyricsDelivery {
            resolution,
            sidecar,
            ..
        } = service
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

            let crate::pipeline::LyricsDelivery {
                resolution: winner,
                sidecar,
                ..
            } = service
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

        let crate::pipeline::LyricsDelivery {
            resolution: plain_call,
            sidecar: plain_sidecar,
            ..
        } = service
            .resolve_lyrics_and_sidecar("artist x", "song y", Some("album z"), 180.0)
            .await
            .expect("resolución genérica");
        let crate::pipeline::LyricsDelivery {
            resolution: competing_call,
            sidecar: competing_sidecar,
            ..
        } = service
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

        let crate::pipeline::LyricsDelivery {
            resolution: first, ..
        } = service
            .resolve_lyrics_and_sidecar_competing(
                "artist x",
                "song y",
                Some("album z"),
                180.0,
                native,
            )
            .await
            .expect("competición resuelta");
        let crate::pipeline::LyricsDelivery {
            resolution: second, ..
        } = service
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
        let crate::pipeline::LyricsDelivery {
            resolution,
            sidecar,
            ..
        } = service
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
    let crate::pipeline::LyricsDelivery {
        resolution,
        sidecar,
        ..
    } = service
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
    let crate::pipeline::LyricsDelivery { resolution, .. } = off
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
    let crate::pipeline::LyricsDelivery {
        resolution,
        sidecar,
        ..
    } = service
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

// #792 — la resolución automática persigue la mejor calidad
// (sílaba > palabra > línea > plano). Sin red: `run_cascade` recibe un fetcher
// falso y registra qué Fuentes se sondearon, en qué orden.

mod quality_cascade {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Duration;

    use anyhow::anyhow;

    use super::*;
    use crate::client::{CascadeLimits, RaceLimits};
    use crate::failures::{LyricsCascadeReport, LyricsFailureKind};
    use crate::refine::ProbeTarget;

    const TARGET: ProbeTarget<'static> = ProbeTarget {
        artist: "Artist",
        title: "Song",
        duration_sec: 200.0,
        karaoke_sec: None,
    };

    #[derive(Clone, Copy)]
    enum Delivery {
        /// Payload marcado por sílaba por la propia Fuente (LyricsPlus, #818).
        MarkedSyllable,
        Syllable,
        Word,
        Line,
        Plain,
    }

    /// Respuesta falsa con cuatro líneas de contenido genuino. `Syllable` y
    /// `Word` comparten payload (ELRC): el motor las distingue por la Fuente.
    fn answer(provider: &str, delivery: Delivery) -> LyricsResponse {
        let lines: Vec<LyricsLine> = (0..4)
            .map(|i| LyricsLine {
                start_time_ms: 1_000 + i * 2_000,
                words: format!("sung line number {i}"),
                end_time_ms: None,
            })
            .collect();
        let elrc: String = lines
            .iter()
            .map(|line| {
                format!(
                    "[00:{:02}.00]<00:{:02}.00>sung <00:{:02}.50>line\n",
                    line.start_time_ms / 1000,
                    line.start_time_ms / 1000,
                    line.start_time_ms / 1000
                )
            })
            .collect();
        match delivery {
            Delivery::MarkedSyllable | Delivery::Syllable | Delivery::Word => LyricsResponse {
                lines,
                sync_type: match delivery {
                    Delivery::MarkedSyllable => KARAOKE_SYLLABLE_SYNC_FORMAT.into(),
                    _ => "KARAOKE_WORD_SYNCED".into(),
                },
                instrumental: false,
                plain_lyrics: None,
                provider: provider.into(),
                source: provider.into(),
                elrc_content: Some(elrc),
                matched: None,
                vocals: None,
            },
            Delivery::Line => LyricsResponse {
                lines,
                sync_type: "LINE_SYNCED".into(),
                instrumental: false,
                plain_lyrics: None,
                provider: provider.into(),
                source: provider.into(),
                elrc_content: None,
                matched: None,
                vocals: None,
            },
            Delivery::Plain => LyricsResponse {
                lines: vec![],
                sync_type: "UNSYNCED".into(),
                instrumental: false,
                plain_lyrics: Some("sung line one\nsung line two".into()),
                provider: provider.into(),
                source: provider.into(),
                elrc_content: None,
                matched: None,
                vocals: None,
            },
        }
    }

    fn setting(provider_id: &str, priority: i64) -> LyricsSourceSetting {
        LyricsSourceSetting {
            provider_id: provider_id.into(),
            enabled: true,
            priority,
        }
    }

    fn limits() -> CascadeLimits {
        CascadeLimits {
            budget: Duration::from_secs(30),
            per_source: Duration::from_secs(10),
        }
    }

    /// Ejecuta la cascada con `answers` (Fuente → entrega; ausente = «no
    /// encontrada») y devuelve el informe con las Fuentes sondeadas en orden.
    async fn run(
        config: &LyricsEngineConfig,
        sources: &[(&str, i64)],
        answers: &[(&str, Delivery)],
        limits: CascadeLimits,
    ) -> (LyricsCascadeReport, Vec<String>) {
        let probes = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let answers: HashMap<String, LyricsResponse> = answers
            .iter()
            .map(|(id, delivery)| (id.to_string(), answer(&format!("fixture {id}"), *delivery)))
            .collect();
        let sources = sources.iter().map(|(id, p)| setting(id, *p)).collect();
        let log = probes.clone();
        let report = LyricsClient::run_cascade(
            config,
            sources,
            &TARGET,
            &std::collections::HashSet::new(),
            limits,
            move |id: String| {
                log.lock().unwrap().push(id.clone());
                let found = answers.get(&id).cloned();
                async move { found.ok_or_else(|| anyhow!("No lyrics found")) }
            },
        )
        .await;
        let probed = probes.lock().unwrap().clone();
        (report, probed)
    }

    fn provider(report: &LyricsCascadeReport) -> &str {
        report
            .response
            .as_ref()
            .map(|r| r.provider.as_str())
            .unwrap_or("<ninguna>")
    }

    #[tokio::test]
    async fn a_high_priority_line_source_never_beats_a_low_priority_syllable_source() {
        let config = LyricsEngineConfig::default();
        let (report, probed) = run(
            &config,
            &[("lrclib_synced", 1), ("spotify_color", 9)],
            &[
                ("lrclib_synced", Delivery::Line),
                ("spotify_color", Delivery::Syllable),
            ],
            limits(),
        )
        .await;

        assert_eq!(provider(&report), "fixture spotify_color");
        // La sílaba es el único motivo para parar: LRCLIB ni se consulta.
        assert_eq!(probed, ["spotify_color"]);
    }

    #[tokio::test]
    async fn word_sources_are_probed_before_the_line_source_that_used_to_stop_the_cascade() {
        // Prioridades de la BD afectada: LRCLIB 2 y NetEase 3 por delante de
        // richsync 6, Kugou 8 y QQ 9. Antes ganaba LRCLIB y nunca se probaba
        // nada de palabra con `min_sync_level = "line"`.
        let mut config = LyricsEngineConfig::default();
        config.min_sync_level = "line".into();
        let (report, probed) = run(
            &config,
            &[
                ("lrclib_synced", 2),
                ("netease_synced", 3),
                ("musixmatch_richsync", 6),
                ("kugou", 8),
                ("qqmusic", 9),
                ("lrclib_plain", 12),
            ],
            &[
                ("lrclib_synced", Delivery::Line),
                ("netease_synced", Delivery::Line),
                ("kugou", Delivery::Word),
                ("qqmusic", Delivery::Line),
                ("lrclib_plain", Delivery::Plain),
            ],
            limits(),
        )
        .await;

        assert_eq!(provider(&report), "fixture kugou");
        // NetEase y Kugou tienen techo de sílaba (detectan en payload), así que
        // se sondean antes que richsync; al entregar Kugou palabra (8), richsync
        // (6) aún podría empatar con mejor prioridad y se prueba, mientras QQ (9),
        // LRCLIB y plano se saltan.
        assert_eq!(probed, ["netease_synced", "kugou", "musixmatch_richsync"]);
    }

    #[tokio::test]
    async fn equal_quality_goes_to_the_user_priority_not_to_the_probe_order() {
        let config = LyricsEngineConfig::default();
        let (report, probed) = run(
            &config,
            &[("lrclib_synced", 2), ("netease_synced", 3), ("qqmusic", 9)],
            &[
                ("lrclib_synced", Delivery::Line),
                ("netease_synced", Delivery::Line),
            ],
            limits(),
        )
        .await;

        // NetEase se sondea antes (su techo es palabra) pero LRCLIB tiene la
        // mejor prioridad dentro del nivel de línea.
        assert_eq!(provider(&report), "fixture lrclib_synced");
        assert_eq!(probed, ["netease_synced", "qqmusic", "lrclib_synced"]);
    }

    #[tokio::test]
    async fn a_syllable_answer_from_lyricsplus_stops_the_cascade_before_the_word_sources() {
        let config = LyricsEngineConfig::default();
        let (report, probed) = run(
            &config,
            &[
                ("lrclib_synced", 10),
                ("musixmatch_richsync", 6),
                ("kugou", 8),
                ("lyricsplus", 2),
            ],
            &[
                ("lrclib_synced", Delivery::Line),
                ("musixmatch_richsync", Delivery::Word),
                ("kugou", Delivery::Word),
                ("lyricsplus", Delivery::MarkedSyllable),
            ],
            limits(),
        )
        .await;

        assert_eq!(provider(&report), "fixture lyricsplus");
        // El techo de LyricsPlus es sílaba: se sondea primero y, al entregarla,
        // ni las Fuentes de palabra ni LRCLIB se consultan.
        assert_eq!(probed, ["lyricsplus"]);
        assert_eq!(
            report.response.as_ref().map(|r| r.sync_type.as_str()),
            Some(KARAOKE_SYLLABLE_SYNC_FORMAT)
        );
    }

    #[tokio::test]
    async fn a_word_answer_from_lyricsplus_does_not_stop_the_cascade() {
        let config = LyricsEngineConfig::default();
        let (report, probed) = run(
            &config,
            &[("kugou", 8), ("lyricsplus", 10)],
            &[("kugou", Delivery::Word), ("lyricsplus", Delivery::Word)],
            limits(),
        )
        .await;

        // LyricsPlus devolvió palabra (10) y Kugou (8) tiene techo de sílaba y
        // mejor prioridad: Kugou se sondea primero, ambos devuelven palabra y
        // gana Kugou por prioridad.
        assert_eq!(probed, ["kugou", "lyricsplus"]);
        assert_eq!(provider(&report), "fixture kugou");
    }

    #[tokio::test]
    async fn a_syllable_answer_from_lyricsplus_beats_a_word_source_with_better_priority() {
        let config = LyricsEngineConfig::default();
        let (report, _) = run(
            &config,
            &[("kugou", 1), ("lyricsplus", 10)],
            &[
                ("kugou", Delivery::Word),
                ("lyricsplus", Delivery::MarkedSyllable),
            ],
            limits(),
        )
        .await;

        assert_eq!(provider(&report), "fixture lyricsplus");
    }

    #[tokio::test]
    async fn a_syllable_source_that_only_delivers_lines_does_not_stop_the_cascade() {
        let config = LyricsEngineConfig::default();
        let (report, probed) = run(
            &config,
            &[("spotify_color", 5), ("kugou", 8), ("lrclib_synced", 2)],
            &[
                ("spotify_color", Delivery::Line),
                ("kugou", Delivery::Word),
                ("lrclib_synced", Delivery::Line),
            ],
            limits(),
        )
        .await;

        assert_eq!(provider(&report), "fixture kugou");
        assert_eq!(probed, ["spotify_color", "kugou"]);
    }

    #[tokio::test]
    async fn the_cascade_keeps_the_best_it_found_when_nothing_finer_answers() {
        let config = LyricsEngineConfig::default();
        let (report, probed) = run(
            &config,
            &[
                ("kugou", 8),
                ("lrclib_synced", 2),
                ("musixmatch_plain", 11),
                ("lrclib_plain", 12),
            ],
            &[
                ("lrclib_synced", Delivery::Line),
                ("lrclib_plain", Delivery::Plain),
            ],
            limits(),
        )
        .await;

        assert_eq!(provider(&report), "fixture lrclib_synced");
        assert_eq!(probed, ["kugou", "lrclib_synced"]);
        assert_eq!(report.failures.len(), 1, "solo Kugou deja fallo");
        assert_eq!(report.failures[0].provider_id, "kugou");
        assert_eq!(report.failures[0].kind, LyricsFailureKind::NotFound);
    }

    #[tokio::test]
    async fn plain_text_is_the_last_resort() {
        let config = LyricsEngineConfig::default();
        let (report, probed) = run(
            &config,
            &[("lrclib_synced", 2), ("lrclib_plain", 12)],
            &[("lrclib_plain", Delivery::Plain)],
            limits(),
        )
        .await;

        assert_eq!(provider(&report), "fixture lrclib_plain");
        assert_eq!(probed, ["lrclib_synced", "lrclib_plain"]);
    }

    #[tokio::test]
    async fn the_cascade_is_bounded_by_its_time_budget_and_keeps_the_best_candidate() {
        let config = LyricsEngineConfig::default();
        let answers: HashMap<String, LyricsResponse> = [
            ("kugou".to_string(), answer("fixture kugou", Delivery::Line)),
            (
                "musixmatch_richsync".to_string(),
                answer("fixture musixmatch_richsync", Delivery::Line),
            ),
        ]
        .into();
        let probes = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let log = probes.clone();
        let report = LyricsClient::run_cascade(
            &config,
            vec![
                setting("kugou", 1),
                setting("qqmusic", 2),
                setting("musixmatch_richsync", 3),
            ],
            &TARGET,
            &std::collections::HashSet::new(),
            CascadeLimits {
                budget: Duration::from_millis(60),
                per_source: Duration::from_secs(5),
            },
            move |id: String| {
                log.lock().unwrap().push(id.clone());
                let found = answers.get(&id).cloned();
                async move {
                    if id == "qqmusic" {
                        // Se cuelga: el presupuesto la corta y lo agota.
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                    found.ok_or_else(|| anyhow!("No lyrics found"))
                }
            },
        )
        .await;

        assert_eq!(provider(&report), "fixture kugou");
        assert_eq!(
            *probes.lock().unwrap(),
            ["kugou", "qqmusic"],
            "con el presupuesto agotado no se sondea la siguiente Fuente"
        );
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].provider_id, "qqmusic");
        assert_eq!(
            report.failures[0].kind,
            LyricsFailureKind::SourceUnavailable
        );
    }

    #[tokio::test]
    async fn a_source_that_hangs_is_a_failure_and_never_blocks_the_rest() {
        let config = LyricsEngineConfig::default();
        let answers: HashMap<String, LyricsResponse> = [(
            "lrclib_synced".to_string(),
            answer("fixture lrclib_synced", Delivery::Line),
        )]
        .into();
        let report = LyricsClient::run_cascade(
            &config,
            vec![setting("kugou", 1), setting("lrclib_synced", 2)],
            &TARGET,
            &std::collections::HashSet::new(),
            CascadeLimits {
                budget: Duration::from_secs(30),
                per_source: Duration::from_millis(40),
            },
            move |id: String| {
                let found = answers.get(&id).cloned();
                async move {
                    if id == "kugou" {
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                    found.ok_or_else(|| anyhow!("No lyrics found"))
                }
            },
        )
        .await;

        assert_eq!(provider(&report), "fixture lrclib_synced");
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].provider_id, "kugou");
        assert_eq!(
            report.failures[0].kind,
            LyricsFailureKind::SourceUnavailable
        );
    }

    /// Carrera con respuestas a un retardo dado (ms). Devuelve el informe y lo
    /// que tardó.
    async fn race(
        sources: &[(&str, i64, u64, Option<Delivery>)],
        limits: RaceLimits,
    ) -> (LyricsCascadeReport, Duration) {
        let script: HashMap<String, (u64, Option<LyricsResponse>)> = sources
            .iter()
            .map(|(id, _, delay, delivery)| {
                (
                    id.to_string(),
                    (
                        *delay,
                        delivery.map(|d| answer(&format!("fixture {id}"), d)),
                    ),
                )
            })
            .collect();
        let started = std::time::Instant::now();
        let report = LyricsClient::run_race(
            &LyricsEngineConfig::default(),
            sources.iter().map(|(id, p, ..)| setting(id, *p)).collect(),
            &TARGET,
            &std::collections::HashSet::new(),
            limits,
            move |id: String| {
                let (delay, found) = script.get(&id).cloned().expect("fuente del guion");
                async move {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    found.ok_or_else(|| anyhow!("No lyrics found"))
                }
            },
        )
        .await;
        (report, started.elapsed())
    }

    fn race_limits() -> RaceLimits {
        RaceLimits {
            budget: Duration::from_secs(20),
            settle_synced: Duration::from_millis(100),
            settle_plain: Duration::from_millis(400),
        }
    }

    #[tokio::test]
    async fn a_race_answers_with_the_first_synced_lyrics_instead_of_waiting_for_slow_sources() {
        let (report, elapsed) = race(
            &[
                ("spotify_color", 1, 15_000, Some(Delivery::Syllable)),
                ("lyricsplus", 2, 0, None),
                ("lrclib_synced", 3, 20, Some(Delivery::Line)),
            ],
            race_limits(),
        )
        .await;

        assert_eq!(provider(&report), "fixture lrclib_synced");
        assert!(elapsed < Duration::from_secs(5), "tardó {elapsed:?}");
        // La fuente abandonada no respondió: no es un fallo que recordar.
        let failed: Vec<&str> = report
            .failures
            .iter()
            .map(|failure| failure.provider_id.as_str())
            .collect();
        assert_eq!(failed, ["lyricsplus"]);
    }

    #[tokio::test]
    async fn a_race_keeps_the_finer_lyrics_that_arrive_within_the_margin() {
        let (report, _) = race(
            &[
                ("lrclib_synced", 1, 0, Some(Delivery::Line)),
                ("lyricsplus", 9, 30, Some(Delivery::MarkedSyllable)),
                ("lrclib_plain", 2, 0, Some(Delivery::Plain)),
            ],
            RaceLimits {
                settle_synced: Duration::from_secs(10),
                ..race_limits()
            },
        )
        .await;

        assert_eq!(provider(&report), "fixture lyricsplus");
    }

    #[tokio::test]
    async fn a_race_without_answers_ends_with_its_budget() {
        let (report, elapsed) = race(
            &[("lyricsplus", 1, 15_000, Some(Delivery::Line))],
            RaceLimits {
                budget: Duration::from_millis(50),
                ..race_limits()
            },
        )
        .await;

        assert!(report.response.is_none());
        assert!(report.error.is_some());
        assert!(elapsed < Duration::from_secs(5), "tardó {elapsed:?}");
    }

    #[tokio::test]
    async fn language_policy_rejections_are_reported_and_leave_the_source_out() {
        let mut config = LyricsEngineConfig::default();
        config.preferred_language = "es".into();
        let (report, _) = run(
            &config,
            &[("lrclib_synced", 2)],
            &[("lrclib_synced", Delivery::Line)],
            limits(),
        )
        .await;

        assert!(report.response.is_none());
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].kind, LyricsFailureKind::PolicyRejected);
    }

    #[tokio::test]
    async fn sources_with_a_fresh_failure_are_skipped_and_the_rest_still_compete() {
        let config = LyricsEngineConfig::default();
        let skip: std::collections::HashSet<String> = ["kugou".to_string()].into();
        let probes = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let log = probes.clone();
        let report = LyricsClient::run_cascade(
            &config,
            vec![setting("lrclib_synced", 2), setting("kugou", 8)],
            &TARGET,
            &skip,
            limits(),
            move |id: String| {
                log.lock().unwrap().push(id.clone());
                async move { Ok(answer(&format!("fixture {id}"), Delivery::Line)) }
            },
        )
        .await;

        assert_eq!(report.skipped, ["kugou"]);
        assert_eq!(*probes.lock().unwrap(), ["lrclib_synced"]);
        assert_eq!(provider(&report), "fixture lrclib_synced");
    }
}

// #792 — fuentes fuera de servicio: no se contactan ni gastan tiempo por pista.

#[test]
fn unavailable_sources_are_excluded_from_every_probing_path() {
    let mut config = LyricsEngineConfig::default();
    assert!(
        config
            .sources
            .iter()
            .any(|s| s.provider_id == "apple_music_ttml")
            && config.sources.iter().any(|s| s.provider_id == "ultrastar"),
        "siguen en el catálogo y habilitadas por el usuario"
    );
    config.sources.iter_mut().for_each(|s| s.enabled = true);
    let client =
        LyricsClient::with_parts_and_config(reqwest::Client::new(), Arc::new(NoopHooks), config);

    let ids: Vec<_> = client
        .ordered_sources()
        .into_iter()
        .map(|source| source.provider_id)
        .collect();
    assert!(!ids.iter().any(|id| id == "apple_music_ttml"), "{ids:?}");
    assert!(!ids.iter().any(|id| id == "ultrastar"), "{ids:?}");
    // Spotify exige credencial pero no está caída: sigue siendo candidata.
    assert!(ids.iter().any(|id| id == "spotify_color"), "{ids:?}");
    assert_eq!(ids.len(), crate::config::LYRICS_SOURCE_IDS.len() - 2);

    for (id, reason) in crate::config::UNAVAILABLE_SOURCES {
        assert!(crate::config::LYRICS_SOURCE_IDS.contains(id), "{id}");
        assert!(!reason.is_empty());
    }
}

#[tokio::test]
async fn a_cascade_with_only_unavailable_sources_probes_nothing() {
    let mut config = LyricsEngineConfig::default();
    config.sources = vec![
        LyricsSourceSetting {
            provider_id: "apple_music_ttml".into(),
            enabled: true,
            priority: 1,
        },
        LyricsSourceSetting {
            provider_id: "ultrastar".into(),
            enabled: true,
            priority: 2,
        },
    ];
    let client =
        LyricsClient::with_parts_and_config(reqwest::Client::new(), Arc::new(NoopHooks), config);

    let report = client
        .fetch_all_sources_skipping("Artist", "Song", 180.0, &std::collections::HashSet::new())
        .await;

    assert!(report.response.is_none());
    assert!(report.failures.is_empty(), "no se sondeó ninguna Fuente");
    assert!(report.skipped.is_empty());
}

// #792 — el idioma por defecto no filtra por idioma.

fn fixture_response_in(plain: &str) -> LyricsResponse {
    LyricsResponse {
        lines: vec![],
        sync_type: "UNSYNCED".into(),
        instrumental: false,
        plain_lyrics: Some(plain.into()),
        provider: "fixture".into(),
        source: "fixture".into(),
        elrc_content: None,
        matched: None,
        vocals: None,
    }
}

#[test]
fn default_language_accepts_lyrics_in_every_language() {
    let config = LyricsEngineConfig::default();
    assert_eq!(config.preferred_language, "original");

    let spanish = fixture_response_in(
        "Esta es una letra larga de una canción que cantamos juntos en la fiesta del pueblo",
    );
    let english = fixture_response_in(
        "These words are written in English, and they describe a song that we sing together",
    );
    let polish = fixture_response_in(
        "To jest długi tekst piosenki, którą śpiewamy razem na wiejskim festynie w sobotę",
    );
    for lyrics in [&spanish, &english, &polish] {
        assert!(LyricsClient::content_matches_policy(
            lyrics, "Song", &config
        ));
    }
}

#[test]
fn language_choices_that_name_no_language_do_not_filter() {
    let spanish = fixture_response_in(
        "Esta es una letra larga de una canción que cantamos juntos en la fiesta del pueblo",
    );
    for choice in ["", "original", "ANY", "match", "Multi"] {
        let mut config = LyricsEngineConfig::default();
        config.preferred_language = choice.into();
        assert!(
            LyricsClient::content_matches_policy(&spanish, "Song", &config),
            "{choice:?} no debe rechazar por idioma"
        );
    }

    // Un idioma concreto sigue filtrando.
    let mut config = LyricsEngineConfig::default();
    config.preferred_language = "en".into();
    assert!(!LyricsClient::content_matches_policy(
        &spanish, "Song", &config
    ));
}

// #792 — la mejor versión sincronizada nunca se aplana a línea.

#[test]
fn synced_string_keeps_the_enhanced_lrc_and_falls_back_to_line_timing() {
    let karaoke = LyricsResponse {
        lines: vec![LyricsLine {
            start_time_ms: 1_000,
            words: "sung line".into(),
            end_time_ms: None,
        }],
        sync_type: "KARAOKE_WORD_SYNCED".into(),
        instrumental: false,
        plain_lyrics: None,
        provider: "fixture".into(),
        source: "fixture".into(),
        elrc_content: Some("[00:01.00]<00:01.00>sung <00:01.50>line\n".into()),
        matched: None,
        vocals: None,
    };
    assert_eq!(
        LyricsClient::to_synced_string(&karaoke),
        "[00:01.00]<00:01.00>sung <00:01.50>line\n"
    );
    assert_eq!(
        LyricsClient::to_lrc_string(&karaoke),
        "[00:01.00]sung line\n",
        "to_lrc_string sigue siendo solo por línea"
    );

    let mut line_only = karaoke.clone();
    line_only.sync_type = "LINE_SYNCED".into();
    line_only.elrc_content = None;
    assert_eq!(
        LyricsClient::to_synced_string(&line_only),
        "[00:01.00]sung line\n"
    );

    // Un `elrc_content` sin marcas de palabra no es ELRC.
    line_only.elrc_content = Some("[00:01.00]sung line\n".into());
    assert_eq!(
        LyricsClient::to_synced_string(&line_only),
        "[00:01.00]sung line\n"
    );
}

/// PL-59: el fin de una línea que da la Fuente se guarda como marca vacía
/// cuando deja una pausa de 5 s o más; sin ella no se inventa nada.
#[test]
fn line_lrc_keeps_the_end_of_a_line_before_a_pause() {
    let line = |start_time_ms, words: &str, end_time_ms| LyricsLine {
        start_time_ms,
        words: words.into(),
        end_time_ms,
    };
    let response = LyricsResponse {
        lines: vec![
            line(1_000, "before the solo", Some(3_000)),
            line(8_000, "short gap", Some(9_000)),
            line(13_999, "no end", None),
            line(30_000, "last", Some(31_000)),
        ],
        sync_type: "LINE_SYNCED".into(),
        instrumental: false,
        plain_lyrics: None,
        provider: "fixture".into(),
        source: "fixture".into(),
        elrc_content: None,
        matched: None,
        vocals: None,
    };
    assert_eq!(
        LyricsClient::to_lrc_string(&response),
        "[00:01.00]before the solo\n[00:03.00]\n[00:08.00]short gap\n[00:14.00]no end\n[00:30.00]last\n"
    );
}

// #792 — LyricsPlus: contrato V2 del backend de YouLy+ (fixture sintético).

const LYRICSPLUS_V2_WORD_JSON: &str = r#"{
  "type": "Word",
  "metadata": {"source": "Apple", "language": "en"},
  "lyrics": [
    {"time": 9000, "duration": 2000, "text": "Third line here", "syllabus": [
      {"time": 9000, "duration": 500, "text": "Third "},
      {"time": 9500, "duration": 500, "text": "line "},
      {"time": 10000, "duration": 900, "text": "here"}]},
    {"time": 1000, "duration": 2000, "text": "First line", "syllabus": [
      {"time": 1000, "duration": 400, "text": "First"},
      {"time": 1400, "duration": 100, "text": " "},
      {"time": 1500, "duration": 800, "text": "line"}]},
    {"time": 4000, "duration": 1500, "text": "Second", "syllabus": [
      {"time": 4000, "duration": 600, "text": "Second"}]},
    {"time": 6500, "duration": 500, "text": "", "syllabus": []},
    {"time": 7000, "duration": 2000, "text": "Line without word timing"},
    {"time": 12000, "duration": 1000, "text": "Last one", "syllabus": [
      {"time": 12000, "duration": 300, "text": "Last "},
      {"time": 12300, "duration": 300, "text": "one"}]}
  ],
  "processingTime": {"winnerSource": "apple", "selectedSongMetadata": {"duration": 15.2}}
}"#;

fn lyricsplus_json(raw: &str) -> serde_json::Value {
    serde_json::from_str(raw).expect("fixture JSON válido")
}

#[test]
fn lyricsplus_v2_word_payload_becomes_enhanced_lrc_sorted_by_time() {
    use crate::sources::lyricsplus::parse_lyricsplus_v2;

    let parsed = parse_lyricsplus_v2(
        &lyricsplus_json(LYRICSPLUS_V2_WORD_JSON),
        15.0,
        "lyricsplus.example",
    )
    .expect("payload V2 válido");

    assert_eq!(parsed.sync_type, "KARAOKE_WORD_SYNCED");
    assert_eq!(parsed.provider, "LyricsPlus Karaoke");
    assert_eq!(parsed.source, "lyricsplus.example");
    assert!(parsed.plain_lyrics.is_none());
    assert_eq!(
        parsed.elrc_content.as_deref(),
        Some(
            "[00:01.00]<00:01.00>First <00:01.50>line\n\
             [00:04.00]<00:04.00>Second\n\
             [00:07.00]<00:07.00>Line without word timing\n\
             [00:09.00]<00:09.00>Third <00:09.50>line <00:10.00>here\n\
             [00:12.00]<00:12.00>Last <00:12.30>one\n"
        ),
        "los espacios sueltos se pliegan y la línea sin syllabus lleva una sola marca; \
         la línea vacía se descarta"
    );
    let starts: Vec<_> = parsed.lines.iter().map(|l| l.start_time_ms).collect();
    assert_eq!(starts, [1_000, 4_000, 7_000, 9_000, 12_000]);
    assert_eq!(parsed.lines[0].words, "First line");
    assert_eq!(parsed.lines[0].end_time_ms, Some(3_000));
    assert_eq!(response_sync_level(&parsed), SyncLevel::Word);
}

/// Tokens de Apple Music de «Espresso» (#818): las palabras se parten en
/// sílabas sin espacio entre tokens consecutivos.
const LYRICSPLUS_V2_SYLLABLE_JSON: &str = r#"{
  "type": "Word",
  "metadata": {"source": "Apple", "language": "en"},
  "lyrics": [
    {"time": 14398, "duration": 2308, "text": "Say you can't sleep", "syllabus": [
      {"time": 14398, "duration": 165, "text": "Say "},
      {"time": 14563, "duration": 144, "text": "you "},
      {"time": 14707, "duration": 299, "text": "can't "},
      {"time": 15006, "duration": 584, "text": "sleep"}]},
    {"time": 16774, "duration": 2116, "text": "That's that me espresso", "syllabus": [
      {"time": 16774, "duration": 275, "text": "That's "},
      {"time": 17049, "duration": 266, "text": "that "},
      {"time": 17315, "duration": 270, "text": "me "},
      {"time": 17585, "duration": 298, "text": "es"},
      {"time": 17883, "duration": 299, "text": "press"},
      {"time": 18182, "duration": 708, "text": "o"}]},
    {"time": 19090, "duration": 2251, "text": "Move it up", "syllabus": [
      {"time": 19090, "duration": 192, "text": "Move "},
      {"time": 19282, "duration": 128, "text": "it "},
      {"time": 19410, "duration": 269, "text": "up"}]},
    {"time": 21500, "duration": 1000, "text": "Oh Nintendo", "syllabus": [
      {"time": 21500, "duration": 300, "text": "Oh "},
      {"time": 21800, "duration": 300, "text": "Nin"},
      {"time": 22100, "duration": 300, "text": "ten"},
      {"time": 22400, "duration": 300, "text": "do"}]}
  ]
}"#;

#[test]
fn lyricsplus_v2_payload_with_split_words_is_syllable_synced() {
    use crate::sources::lyricsplus::parse_lyricsplus_v2;

    let parsed = parse_lyricsplus_v2(
        &lyricsplus_json(LYRICSPLUS_V2_SYLLABLE_JSON),
        0.0,
        "lyricsplus.example",
    )
    .expect("payload V2 válido");

    assert_eq!(parsed.sync_type, KARAOKE_SYLLABLE_SYNC_FORMAT);
    assert_eq!(parsed.provider, "LyricsPlus Karaoke");
    let elrc = parsed.elrc_content.as_deref().expect("ELRC por sílaba");
    assert!(
        elrc.contains("<00:17.59>es<00:17.88>press<00:18.18>o"),
        "{elrc}"
    );
    // Sigue siendo un payload ELRC: la política por nivel lo ve como palabra.
    assert_eq!(response_sync_level(&parsed), SyncLevel::Word);
    // La marca viaja a la resolución de dominio, que la guarda como sílaba.
    let resolution = parsed.to_domain_resolution();
    assert_eq!(resolution.sync_type, LyricsSyncType::KaraokeWordSynced);
    assert_eq!(resolution.stored_sync_level(), "syllable");
}

#[test]
fn lyricsplus_v2_payload_with_whole_words_stays_word_synced() {
    use crate::sources::lyricsplus::parse_lyricsplus_v2;

    let parsed = parse_lyricsplus_v2(
        &lyricsplus_json(LYRICSPLUS_V2_WORD_JSON),
        15.0,
        "lyricsplus.example",
    )
    .expect("payload V2 válido");

    assert_eq!(parsed.sync_type, "KARAOKE_WORD_SYNCED");
    assert_eq!(parsed.to_domain_resolution().stored_sync_level(), "word");
}

#[test]
fn only_letters_glued_to_letters_count_as_split_words() {
    use crate::sources::lyricsplus::tokens_split_words;

    assert!(tokens_split_words(["es", "press", "o"]));
    assert!(!tokens_split_words(["Say ", "you ", "know"]));
    // Un signo suelto no es una sílaba.
    assert!(!tokens_split_words(["(", "ooh", ")"]));
    assert!(!tokens_split_words(["baby", ",", "I "]));
    assert!(!tokens_split_words(["can", "'t"]));
    assert!(!tokens_split_words(["solo"]));
    assert!(!tokens_split_words(Vec::<&str>::new()));
}

#[test]
fn lyricsplus_v2_line_payload_is_line_synced_without_enhanced_lrc() {
    use crate::sources::lyricsplus::parse_lyricsplus_v2;

    let json = lyricsplus_json(
        r#"{"type": "Line", "lyrics": [
            {"time": 1000, "duration": 1500, "text": "one"},
            {"time": 3000, "duration": 1500, "text": "two"},
            {"time": 5000, "duration": 1500, "text": "three"},
            {"time": 7000, "duration": 1500, "text": "four"}]}"#,
    );
    let parsed = parse_lyricsplus_v2(&json, 0.0, "lyricsplus.example").unwrap();

    assert_eq!(parsed.sync_type, "LINE_SYNCED");
    assert_eq!(parsed.provider, "LyricsPlus");
    assert!(parsed.elrc_content.is_none());
    assert_eq!(parsed.lines.len(), 4);
    assert_eq!(response_sync_level(&parsed), SyncLevel::Line);
}

#[test]
fn lyricsplus_v2_rejects_what_cannot_be_trusted() {
    use crate::sources::lyricsplus::parse_lyricsplus_v2;

    let unsynced = lyricsplus_json(r#"{"type": "None", "lyrics": [{"text": "x", "time": 0}]}"#);
    let error = parse_lyricsplus_v2(&unsynced, 0.0, "h")
        .unwrap_err()
        .to_string();
    assert!(error.contains("not synchronized"), "{error}");

    let too_short = lyricsplus_json(
        r#"{"type": "Line", "lyrics": [{"time": 1, "text": "a"}, {"time": 2, "text": "b"}]}"#,
    );
    let error = parse_lyricsplus_v2(&too_short, 0.0, "h")
        .unwrap_err()
        .to_string();
    assert!(error.contains("insufficient lines (2)"), "{error}");

    let no_lyrics = lyricsplus_json(r#"{"type": "Word"}"#);
    assert!(parse_lyricsplus_v2(&no_lyrics, 0.0, "h").is_err());

    // El backend no valida la duración que recibe: otra grabación se rechaza.
    let other_recording = lyricsplus_json(LYRICSPLUS_V2_WORD_JSON);
    let error = parse_lyricsplus_v2(&other_recording, 240.0, "h")
        .unwrap_err()
        .to_string();
    assert!(error.contains("duration mismatch"), "{error}");
    assert!(parse_lyricsplus_v2(&other_recording, 20.0, "h").is_ok());
    assert!(
        parse_lyricsplus_v2(&other_recording, 0.0, "h").is_ok(),
        "sin duración conocida no hay con qué comparar"
    );
}

#[test]
fn lyricsplus_request_targets_the_live_v2_api_and_the_dead_host_is_gone() {
    use crate::sources::lyricsplus::{
        is_lyricsplus_miss, lyricsplus_request_url, LYRICSPLUS_SERVERS,
    };

    let url = lyricsplus_request_url(
        "https://host.example",
        "Artist & Co",
        "Song (live)",
        Some("Live Album"),
        232.5,
    );
    assert_eq!(
        url,
        "https://host.example/v2/lyrics/get?title=Song%20%28live%29&artist=Artist%20%26%20Co&album=Live%20Album&duration=232.500"
    );
    assert!(!lyricsplus_request_url("https://h", "a", "t", None, 0.0).contains("duration"));
    assert!(!lyricsplus_request_url("https://h", "a", "t", Some("   "), 0.0).contains("album"));

    assert!(!LYRICSPLUS_SERVERS.is_empty());
    assert!(
        LYRICSPLUS_SERVERS
            .iter()
            .all(|host| host.starts_with("https://") && !host.contains("vercel.app")),
        "el despliegue de Vercel fue eliminado: {LYRICSPLUS_SERVERS:?}"
    );

    // Solo un 404 con cuerpo JSON de error es «no hay letra»; el 404 pelado de
    // Cloudflare o de un despliegue retirado manda probar el siguiente servidor.
    assert!(is_lyricsplus_miss(
        r#"{"error":{"message":"Lyrics not found in sources: apple","status":404}}"#
    ));
    assert!(!is_lyricsplus_miss("error code: 1042"));
    assert!(!is_lyricsplus_miss(
        "The deployment could not be found on Vercel."
    ));
    assert!(!is_lyricsplus_miss(""));
}

/// Sondeo real del backend vivo: necesita red, por eso va `#[ignore]`.
#[tokio::test]
#[ignore = "red real: LyricsPlus (backend de YouLy+)"]
async fn lyricsplus_live_backend_returns_synced_lyrics() {
    let client = LyricsClient::with_parts_and_config(
        reqwest::Client::new(),
        Arc::new(NoopHooks),
        LyricsEngineConfig::default(),
    );
    let lyrics = client
        .fetch_lyricsplus("ABBA", "Dancing Queen", 231.0)
        .await
        .expect("LyricsPlus debe responder con letra sincronizada");
    assert!(lyrics.lines.len() >= 4);
    assert!(response_sync_level(&lyrics) >= SyncLevel::Line);
}

// #792 — Musixmatch: el usertoken anónimo es un relleno inservible.

#[test]
fn musixmatch_anonymous_placeholder_token_is_recognised() {
    use crate::sources::musixmatch::is_placeholder_usertoken;

    assert!(is_placeholder_usertoken(&"0".repeat(56)));
    assert!(is_placeholder_usertoken(""));
    assert!(!is_placeholder_usertoken(
        "2203269256ff7abcc7b6c5ffc3ea4f4e9f8ae45cd7fb4f4a81d6f5"
    ));
    // Demasiado corto para ser el relleno: no se descarta por repetición.
    assert!(!is_placeholder_usertoken("aaaa"));
}

#[tokio::test]
async fn musixmatch_without_a_real_usertoken_fails_as_a_credential_problem() {
    use crate::failures::{classify_source_error, LyricsFailureKind};

    // Sembramos el token de relleno en caché: el fetcher no llega a la red.
    let client = LyricsClient::with_parts_and_config(
        reqwest::Client::new(),
        Arc::new(NoopHooks),
        LyricsEngineConfig::default(),
    );
    *client.mxm_token.lock().await = Some(crate::sources::musixmatch::MxmToken::for_test(
        "0".repeat(56),
    ));

    if std::env::var("MUSIXMATCH_USER_TOKEN").is_ok_and(|v| !v.trim().is_empty()) {
        return; // un token real en el entorno sí es una credencial válida
    }
    for result in [
        client
            .fetch_musixmatch_richsync("Artist", "Song", 180.0)
            .await,
        client.fetch_musixmatch_plain("Artist", "Song", 180.0).await,
    ] {
        let error = result.expect_err("sin usertoken real no hay petición ni letra");
        assert_eq!(
            classify_source_error(&error),
            LyricsFailureKind::RequiresAuth
        );
    }
}

#[test]
fn netease_yrc_parser_preserves_literal_parens_and_detects_syllables() {
    use crate::sources::netease::parse_netease_yrc;

    let sample = r#"{"t":0,"c":[{"tx":"作词: Test"}]}
[1000,3000](1000,300,0)Hel(1300,400,0)lo (1700,500,0)(world)
[5000,2000](5000,400,0)One (5400,400,0)two
"#;
    let (lines, elrc, is_syllable) = parse_netease_yrc(sample);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].start_time_ms, 1000);
    // El fin de la última palabra (1700 + 500), no el de la línea (4000), que
    // incluye el silencio hasta la siguiente (ADR-0027 §4.4).
    assert_eq!(lines[0].end_time_ms, Some(2200));
    assert_eq!(lines[0].words, "Hello (world)");
    assert!(is_syllable, "Hel+lo must mark syllable sync");
    assert!(elrc.contains("<00:01.00>Hel<00:01.30>lo "), "{elrc}");
    assert!(elrc.contains("<00:01.70>(world)"), "{elrc}");

    let word_only = "[1000,2000](1000,300,0)Hello (1300,300,0)world\n";
    let (_, _, is_syl_word) = parse_netease_yrc(word_only);
    assert!(!is_syl_word);

    let separate_space = "[1000,2000](1000,200,0)Hello(1200,50,0) (1250,400,0)world\n";
    let (_, _, is_syl_sep) = parse_netease_yrc(separate_space);
    assert!(
        !is_syl_sep,
        "standalone whitespace token must keep words separated"
    );
}

#[test]
fn kugou_krc_detects_syllables_and_filters_mismatched_candidates() {
    use crate::sources::kugou::{parse_krc_to_elrc, select_kugou_candidate};

    let krc_syl = "[1000,2000]<0,300,0>es<300,300,0>press<600,300,0>o\n";
    let (lines, elrc, is_syl) = parse_krc_to_elrc(krc_syl);
    assert_eq!(lines.len(), 1);
    assert!(is_syl);
    assert!(
        elrc.contains("<00:01.00>es<00:01.30>press<00:01.60>o"),
        "{elrc}"
    );

    let krc_word = "[1000,2000]<0,300,0>Hello <300,300,0>world\n";
    let (_, _, is_syl_word) = parse_krc_to_elrc(krc_word);
    assert!(!is_syl_word);

    let krc_sep = "[1000,2000]<0,200,0>Hello<200,50,0> <250,400,0>world\n";
    let (_, _, is_syl_sep) = parse_krc_to_elrc(krc_sep);
    assert!(
        !is_syl_sep,
        "standalone whitespace token must keep words separated"
    );

    let krc_split_and_sep = "[1000,2000]<0,100,0>Hel<100,100,0>lo<200,50,0> <250,200,0>world\n";
    let (_, _, is_syl_split) = parse_krc_to_elrc(krc_split_and_sep);
    assert!(is_syl_split);

    let candidates = vec![
        serde_json::json!({"id": "1", "song": "Completely Different", "duration": 180000}),
        serde_json::json!({"id": "2", "song": "Espresso", "duration": 240000}),
        serde_json::json!({"id": "3", "song": "Espresso (Radio Edit)", "duration": 176000}),
    ];
    let picked = select_kugou_candidate(&candidates, "", "Espresso", 175.0).expect("should match");
    assert_eq!(picked["id"], "3");
}

#[test]
fn qqmusic_select_song_filters_by_title_and_duration() {
    use crate::sources::qqmusic::select_qqmusic_song;

    let songs = vec![
        serde_json::json!({"songmid": "wrong_title", "songname": "Other Song", "interval": 180}),
        serde_json::json!({"songmid": "wrong_dur", "songname": "Espresso", "interval": 260}),
        serde_json::json!({"songmid": "ok", "songname": "Espresso", "interval": 176}),
    ];
    let picked = select_qqmusic_song(&songs, "", "Espresso", 175.0).expect("should match");
    assert_eq!(picked["songmid"], "ok");
}

#[test]
fn tekstowo_extractor_supports_modern_and_legacy_links() {
    use crate::sources::tekstowo::extract_tekstowo_song_path;

    let modern = r#"<a class="title" href="/gloria-gaynor/i-will-survive">I Will Survive</a>"#;
    assert_eq!(
        extract_tekstowo_song_path(modern),
        Some("/gloria-gaynor/i-will-survive")
    );
    let modern_rev = r#"<a href="/artist-name/song-title" class="title">Song Title</a>"#;
    assert_eq!(
        extract_tekstowo_song_path(modern_rev),
        Some("/artist-name/song-title")
    );
    let legacy = r#"<a href="/piosenka,gloria_gaynor,i_will_survive.html">I Will Survive</a>"#;
    assert_eq!(
        extract_tekstowo_song_path(legacy),
        Some("/piosenka,gloria_gaynor,i_will_survive.html")
    );
    let skipped_search = r#"<a class="title" href="/szukaj/x">Search</a><a class="title" href="/artist/song">Song</a>"#;
    assert_eq!(
        extract_tekstowo_song_path(skipped_search),
        Some("/artist/song")
    );
    let skipped_search_rev = r#"<a href="/szukaj/x" class="title">Search</a><a href="/artist/song" class="title">Song</a>"#;
    assert_eq!(
        extract_tekstowo_song_path(skipped_search_rev),
        Some("/artist/song")
    );
}

#[test]
fn spotify_color_lines_preserve_whitespace_separators() {
    use crate::sources::spotify::parse_spotify_color_lines;

    let word_only = vec![serde_json::json!({
        "startTimeMs": "1000",
        "words": "Hello world",
        "syllables": [
            {"startTimeMs": 1000, "text": "Hello"},
            {"startTimeMs": 1200, "text": " "},
            {"startTimeMs": 1250, "text": "world"}
        ]
    })];
    let (_, _, has_syl, is_syl) = parse_spotify_color_lines(&word_only);
    assert!(has_syl);
    assert!(!is_syl);

    let split = vec![serde_json::json!({
        "startTimeMs": "1000",
        "words": "Hello world",
        "syllables": [
            {"startTimeMs": 1000, "text": "Hel"},
            {"startTimeMs": 1100, "text": "lo"},
            {"startTimeMs": 1200, "text": " "},
            {"startTimeMs": 1250, "text": "world"}
        ]
    })];
    let (_, _, has_syl_split, is_syl_split) = parse_spotify_color_lines(&split);
    assert!(has_syl_split);
    assert!(is_syl_split);
}

#[test]
fn clear_lyrics_cache_evicts_entries_and_advances_generation() {
    use crate::cache::{clear_lyrics_cache, set_cached_lyrics, LYRICS_CACHE};

    clear_lyrics_cache();
    let initial_gen = LYRICS_CACHE.read().unwrap().generation;
    set_cached_lyrics(
        "Cache Artist",
        "Cache Title",
        Some("Cache Album"),
        LyricsResolution::new_not_found("Orchestrator", "test"),
        None,
    );
    let key = "cache artist:::cache title:::cache album";
    assert!(LYRICS_CACHE
        .read()
        .unwrap()
        .entries
        .as_ref()
        .unwrap()
        .contains_key(key));

    clear_lyrics_cache();
    let guard = LYRICS_CACHE.read().unwrap();
    assert_ne!(guard.generation, initial_gen);
    assert!(!guard.entries.as_ref().unwrap().contains_key(key));
}

#[tokio::test]
async fn resolve_generic_does_not_write_back_after_invalidation() {
    use crate::cache::{clear_lyrics_cache, LYRICS_CACHE};
    use crate::pipeline::LyricsPipelineService;

    clear_lyrics_cache();
    // Simulate a lookup whose generation was invalidated before it could store.
    let stale_gen = {
        let guard = LYRICS_CACHE.read().unwrap();
        guard.generation
    };
    let key = "stale artist:::stale title:::";
    clear_lyrics_cache();

    // Writing with the superseded generation must be ignored.
    if let Ok(mut guard) = LYRICS_CACHE.write() {
        if guard.generation == stale_gen {
            guard.entries.get_or_insert_with(Default::default).insert(
                key.to_string(),
                crate::cache::CachedLyrics::new(
                    LyricsResolution::new_not_found("Orchestrator", "stale"),
                    None,
                    Vec::new(),
                ),
            );
        }
    }
    assert!(!LYRICS_CACHE
        .read()
        .unwrap()
        .entries
        .as_ref()
        .unwrap()
        .contains_key(key));

    // Also ensure an empty-source pipeline does not repopulate after clear.
    let config = LyricsEngineConfig {
        sources: vec![],
        ..LyricsEngineConfig::default()
    };
    let client =
        LyricsClient::with_parts_and_config(reqwest::Client::new(), Arc::new(NoopHooks), config);
    let pipeline = LyricsPipelineService::with_client(client);
    let _ = pipeline
        .resolve_lyrics_and_sidecar("No Source Artist", "No Source Title", None, 120.0)
        .await
        .unwrap();
    let cached_key = "no source artist:::no source title:::";
    assert!(LYRICS_CACHE
        .read()
        .unwrap()
        .entries
        .as_ref()
        .unwrap()
        .contains_key(cached_key));
    clear_lyrics_cache();
    assert!(!LYRICS_CACHE
        .read()
        .unwrap()
        .entries
        .as_ref()
        .unwrap()
        .contains_key(cached_key));
}

#[tokio::test]
async fn stored_credentials_are_injected_and_redacted_in_debug() {
    let creds = crate::LyricsSourceCredentials {
        spotify_sp_dc: Some("  super-secret-sp-dc  ".to_string()),
        musixmatch_usertoken: Some("  super-secret-mxm  ".to_string()),
    };
    let dbg = format!("{creds:?}");
    assert!(!dbg.contains("super-secret"));
    assert!(dbg.contains("[REDACTED]"));

    let client = LyricsClient::with_parts_config_and_credentials(
        reqwest::Client::new(),
        Arc::new(NoopHooks),
        LyricsEngineConfig::default(),
        creds,
    );
    assert_eq!(
        client.spotify_sp_dc.lock().await.as_deref(),
        Some("super-secret-sp-dc")
    );
    assert_eq!(client.mxm_user_token.as_deref(), Some("super-secret-mxm"));
}

/// ADR-0027 §3 y §4: las reglas del dueño sobre la cascada entera, con
/// respuestas falsas que sí dicen qué pista encontraron.
mod owner_rules {
    use std::collections::{HashMap, HashSet};
    use std::time::Duration;

    use anyhow::anyhow;
    use syncify_lyrics_domain::MatchedTrack;

    use super::*;
    use crate::client::CascadeLimits;
    use crate::failures::{LyricsCascadeReport, LyricsFailureKind};
    use crate::refine::ProbeTarget;

    const TARGET: ProbeTarget<'static> = ProbeTarget {
        artist: "Robbie Williams",
        title: "Angels",
        duration_sec: 265.0,
        karaoke_sec: None,
    };

    fn found(title: &str, artist: &str, duration_sec: f64) -> Option<MatchedTrack> {
        Some(MatchedTrack {
            title: Some(title.into()),
            artist: Some(artist.into()),
            duration_sec: Some(duration_sec),
        })
    }

    fn this_song() -> Option<MatchedTrack> {
        found("Angels", "Robbie Williams", 265.0)
    }

    fn karaoke(elrc: &str, matched: Option<MatchedTrack>) -> LyricsResponse {
        LyricsResponse {
            lines: elrc
                .lines()
                .filter_map(syncify_lyrics_domain::parse_lrc_line)
                .map(Into::into)
                .collect(),
            sync_type: KARAOKE_SYLLABLE_SYNC_FORMAT.into(),
            instrumental: false,
            plain_lyrics: None,
            provider: "karaoke".into(),
            source: "fixture".into(),
            elrc_content: Some(elrc.into()),
            matched,
            vocals: None,
        }
    }

    fn plain(text: &str, matched: Option<MatchedTrack>) -> LyricsResponse {
        LyricsResponse {
            lines: vec![],
            sync_type: "UNSYNCED".into(),
            instrumental: false,
            plain_lyrics: Some(text.into()),
            provider: "plain".into(),
            source: "fixture".into(),
            elrc_content: None,
            matched,
            vocals: None,
        }
    }

    /// Fuente, prioridad y respuesta. Devuelve el informe y lo sondeado.
    async fn run(answers: Vec<(&str, i64, LyricsResponse)>) -> (LyricsCascadeReport, Vec<String>) {
        run_for(TARGET, answers).await
    }

    async fn run_for(
        target: ProbeTarget<'_>,
        answers: Vec<(&str, i64, LyricsResponse)>,
    ) -> (LyricsCascadeReport, Vec<String>) {
        let probed = std::sync::Mutex::new(Vec::new());
        let sources = answers
            .iter()
            .map(|(id, priority, _)| LyricsSourceSetting {
                provider_id: id.to_string(),
                enabled: true,
                priority: *priority,
            })
            .collect();
        let answers: HashMap<String, LyricsResponse> = answers
            .into_iter()
            .map(|(id, _, lyrics)| (id.to_string(), lyrics))
            .collect();
        let report = LyricsClient::run_cascade(
            &LyricsEngineConfig::default(),
            sources,
            &target,
            &HashSet::new(),
            CascadeLimits {
                budget: Duration::from_secs(30),
                per_source: Duration::from_secs(10),
            },
            |id: String| {
                probed.lock().unwrap().push(id.clone());
                let answer = answers.get(&id).cloned();
                async move { answer.ok_or_else(|| anyhow!("No lyrics found")) }
            },
        )
        .await;
        (report, probed.into_inner().unwrap())
    }

    const SUNG: &str = "[00:10.00]<00:10.00>I <00:10.50>sit <00:11.00>and <00:11.50>wait\n[00:13.00]<00:13.00>for <00:13.50>you\n";

    #[tokio::test]
    async fn the_lyrics_of_another_song_are_rejected_even_when_they_are_the_finest() {
        let (report, _) = run(vec![
            (
                "kugou",
                1,
                karaoke(SUNG, found("Wonderwall", "Oasis", 265.0)),
            ),
            (
                "lrclib_plain",
                9,
                plain("I sit and wait for you", this_song()),
            ),
        ])
        .await;

        assert_eq!(report.response.unwrap().provider, "plain");
        assert_eq!(report.failures[0].kind, LyricsFailureKind::PolicyRejected);
        assert!(report.failures[0].detail.contains("another song"));
    }

    #[tokio::test]
    async fn a_live_recording_gives_way_to_the_studio_one_of_the_same_level() {
        let mut live = karaoke(SUNG, found("Angels (Live)", "Robbie Williams", 265.0));
        live.provider = "live".into();
        let (report, probed) = run(vec![
            ("kugou", 1, live),
            ("lyricsplus", 2, karaoke(SUNG, this_song())),
        ])
        .await;
        assert_eq!(probed, ["kugou", "lyricsplus"]);
        assert_eq!(report.response.unwrap().provider, "karaoke");
    }

    #[tokio::test]
    async fn a_censored_syllable_lyric_wins_and_borrows_its_words_from_a_plain_one() {
        let censored =
            "[00:10.00]<00:10.00>I <00:10.50>don't <00:11.00>give <00:11.50>a <00:12.00>f**k\n";
        let (report, probed) = run(vec![
            ("kugou", 1, karaoke(censored, this_song())),
            ("lrclib_plain", 8, plain("I don't give a fuck", this_song())),
            ("tekstowo_plain", 9, plain("never asked", None)),
        ])
        .await;

        let best = report.response.unwrap();
        assert_eq!(best.provider, "karaoke");
        assert_eq!(
            best.elrc_content.as_deref(),
            Some(censored.replace("f**k", "fuck").as_str())
        );
        assert_eq!(best.lines[0].words, "I don't give a fuck");
        assert_eq!(
            probed,
            ["kugou", "lrclib_plain"],
            "se pregunta a otras Fuentes solo hasta tener las palabras"
        );
    }

    #[tokio::test]
    async fn a_censored_lyric_nobody_can_restore_is_kept_as_it_is() {
        let censored =
            "[00:10.00]<00:10.00>I <00:10.50>don't <00:11.00>give <00:11.50>a <00:12.00>f**k\n";
        let (report, _) = run(vec![
            ("kugou", 1, karaoke(censored, this_song())),
            ("lrclib_plain", 8, plain("I don't give a damn", this_song())),
        ])
        .await;
        assert_eq!(
            report.response.unwrap().elrc_content.as_deref(),
            Some(censored)
        );
    }

    #[tokio::test]
    async fn the_chosen_lyric_has_no_header_and_marks_its_long_pause() {
        let mut lyrics = karaoke(
            "[00:00.00]<00:00.00>Robbie <00:00.50>Williams <00:01.00>- <00:01.50>Angels\n\
             [00:10.00]<00:10.00>and <00:10.50>wait\n\
             [00:30.00]<00:30.00>for <00:30.50>you\n",
            this_song(),
        );
        lyrics.lines[1].end_time_ms = Some(12_000);
        let (report, _) = run(vec![("kugou", 1, lyrics)]).await;

        let best = report.response.unwrap();
        assert_eq!(
            best.elrc_content.as_deref(),
            Some(
                "[00:10.00]<00:10.00>and <00:10.50>wait<00:12.00>\n\
                 [00:12.00]…\n\
                 [00:30.00]<00:30.00>for <00:30.50>you\n"
            )
        );
        let texts: Vec<&str> = best.lines.iter().map(|line| line.words.as_str()).collect();
        assert_eq!(texts, ["and wait", "for you"]);
        assert_eq!(
            best.to_domain_resolution()
                .to_tag_contract()
                .unsynced_lyrics
                .as_deref(),
            Some("and wait\nfor you"),
            "la copia sin tiempos no lleva la pausa"
        );
    }

    #[test]
    fn a_source_offers_its_best_match_not_its_first_result() {
        let songs = [
            serde_json::json!({"id": 1, "song": "Angels (Live)", "singer": "Robbie Williams", "duration": 265000}),
            serde_json::json!({"id": 2, "song": "Angels", "singer": "Tribute Band", "duration": 265000}),
            serde_json::json!({"id": 3, "song": "Angels", "singer": "Robbie Williams", "duration": 266000}),
        ];
        let picked = crate::sources::kugou::select_kugou_candidate(
            &songs,
            "Robbie Williams",
            "Angels",
            265.0,
        );
        assert_eq!(picked.unwrap()["id"], 3);
    }

    #[test]
    fn netease_reads_the_duration_under_either_name() {
        use crate::sources::netease::netease_matched;
        let search = serde_json::json!({"name": "Angels", "artists": [{"name": "Robbie Williams"}], "duration": 265000});
        let cloud = serde_json::json!({"name": "Angels", "ar": [{"name": "Robbie Williams"}], "dt": 265000});
        assert_eq!(netease_matched(&search), this_song().unwrap());
        assert_eq!(netease_matched(&cloud), this_song().unwrap());
    }

    #[test]
    fn untimed_lyrics_never_pass_for_synced_ones() {
        let mut lyrics = plain("one\ntwo", None);
        // Una Fuente que rellene `lines` no la convierte en sincronizada.
        lyrics.lines = vec![LyricsLine {
            start_time_ms: 3_000,
            words: "two".into(),
            end_time_ms: None,
        }];
        assert_eq!(response_sync_level(&lyrics), SyncLevel::Plain);
        assert_eq!(
            lyrics.to_domain_resolution().sync_type,
            LyricsSyncType::Plain
        );
    }

    #[test]
    fn a_karaoke_track_borrows_the_timings_only_when_both_last_the_same() {
        let mut same = karaoke(SUNG, found("Angels", "Robbie Williams", 266.0));
        same.lend_to_karaoke(265.0);
        assert_eq!(same.elrc_content.as_deref(), Some(SUNG));

        for matched in [found("Angels", "Robbie Williams", 240.0), None] {
            let mut other = karaoke(SUNG, matched);
            other.lend_to_karaoke(265.0);
            assert_eq!(
                other.plain_lyrics.as_deref(),
                Some("I sit and wait\nfor you")
            );
            assert!(other.lines.is_empty() && other.elrc_content.is_none());
            assert_eq!(
                other.to_domain_resolution().sync_type,
                LyricsSyncType::Plain
            );
        }
    }

    #[tokio::test]
    async fn a_karaoke_track_prefers_timings_that_fit_over_finer_ones_that_do_not() {
        let line_synced = "[00:10.00]I sit and wait\n[00:13.00]for you\n";
        let mut fits = karaoke(line_synced, found("Angels", "Robbie Williams", 240.0));
        fits.sync_type = "LINE_SYNCED".into();
        fits.provider = "fits".into();
        let target = ProbeTarget {
            duration_sec: 240.0,
            karaoke_sec: Some(240.0),
            ..TARGET
        };
        let longer = || karaoke(SUNG, found("Angels", "Robbie Williams", 265.0));

        let (report, _) = run_for(
            target,
            vec![("kugou", 1, longer()), ("lrclib_synced", 9, fits)],
        )
        .await;
        let best = report.response.unwrap();
        assert_eq!(best.provider, "fits");
        assert!(best.elrc_content.is_some());

        // Sin otra, sigue prestando el texto.
        let (report, _) = run_for(target, vec![("kugou", 1, longer())]).await;
        let best = report.response.unwrap();
        assert_eq!(best.sync_type, "UNSYNCED");
        assert_eq!(
            best.plain_lyrics.as_deref(),
            Some("I sit and wait\nfor you")
        );
    }

    #[tokio::test]
    async fn an_offset_tag_is_never_lent_to_a_karaoke_as_a_verse() {
        let target = ProbeTarget {
            duration_sec: 240.0,
            karaoke_sec: Some(240.0),
            ..TARGET
        };
        let original = || found("Angels", "Robbie Williams", 245.0);

        let sung = karaoke(&format!("[offset:+500]\n{SUNG}"), original());
        let (report, _) = run_for(target, vec![("qqmusic", 1, sung)]).await;
        assert_eq!(
            report.response.unwrap().plain_lyrics.as_deref(),
            Some("I sit and wait\nfor you")
        );

        let notice = karaoke(
            "[offset:+500]\n[00:05.00]<00:05.00>Instrumental\n",
            original(),
        );
        let (report, _) = run_for(target, vec![("qqmusic", 1, notice)]).await;
        assert!(report.response.is_none(), "{:?}", report.response);
    }

    #[tokio::test]
    async fn an_instrumental_download_does_not_ask_tidal_either() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let crate::pipeline::LyricsDelivery { resolution, .. } = storage_service("lrc")
            .resolve_lyrics_and_sidecar_with_tidal(
                &tidal_access(base),
                "Linkin Park",
                "Numb (Instrumental)",
                None,
                187.0,
            )
            .await
            .unwrap();
        assert!(resolution.is_instrumental);
        let accepted = tokio::time::timeout(Duration::from_millis(100), listener.accept()).await;
        assert!(accepted.is_err(), "no hay petición a Tidal");
    }

    #[test]
    fn a_last_word_without_duration_does_not_inherit_the_previous_end() {
        use crate::sources::{kugou::parse_krc_to_elrc, netease::parse_netease_yrc};

        let (lines, _, _) = parse_krc_to_elrc("[1000,4000]<0,500,0>Hello <1500,0,0>world");
        assert_eq!(lines[0].end_time_ms, None);
        // NetEase sí da el fin de la línea.
        let (lines, _, _) = parse_netease_yrc("[1000,4000](1000,500,0)Hello (2500,0,0)world\n");
        assert_eq!(lines[0].end_time_ms, Some(5000));
    }

    #[tokio::test]
    async fn a_pure_instrumental_asks_nobody_and_leaves_no_failure() {
        // El cliente es real y sin red: si preguntara a alguien, habría fallos.
        let client = LyricsClient::with_parts(reqwest::Client::new(), Arc::new(NoopHooks));
        let report = client
            .orchestrate_resolution_reporting(
                "Linkin Park",
                "Numb (Instrumental)",
                None,
                187.0,
                &HashSet::new(),
            )
            .await;
        assert!(report.resolution.is_instrumental);
        assert_eq!(report.resolution.status, ResolutionStatus::NotFound);
        assert!(report.failures.is_empty(), "{:?}", report.failures);
    }

    #[test]
    fn a_tidal_lyric_lends_its_words_to_the_censored_one_that_wins() {
        let mut generic = karaoke(
            "[00:10.00]<00:10.00>all <00:10.50>this <00:11.00>sh*t <00:11.50>is <00:12.00>mine\n",
            this_song(),
        )
        .to_domain_resolution();
        crate::refine::restore_censored_resolution(&mut generic, "All this shit is mine");
        assert_eq!(generic.lines[0].words, "all this shit is mine");
        assert!(generic.synced_content.unwrap().contains("<00:11.00>shit"));
    }
}

//! S169: Symfonium tag parity for MP4/M4A containers.
//!
//! Writes a dummy AAC/M4A with ffmpeg and checks, through `apply_and_verify_mp4_tags`
//! and a direct mp4ameta readback, the wire-format atoms Symfonium reads:
//! `©gen`, `tmpo`, `©lng` and the `----:com.apple.iTunes:COUNTRY` freeform atom.

use mp4ameta::{FreeformIdent, Tag};
use syncify_tauri_lib::services::mp4_writer::{apply_and_verify_mp4_tags, Mp4Metadata};

#[tokio::test]
async fn test_mp4_symfonium_tag_parity() {
    let temp_dir =
        std::env::temp_dir().join(format!("syncify_symfonium_m4a_{}", uuid::Uuid::new_v4()));
    tokio::fs::create_dir_all(&temp_dir).await.unwrap();
    let m4a_path = temp_dir.join("symfonium_test_track.m4a");

    // 1. Generate minimal valid AAC/M4A file using ffmpeg
    let ffmpeg_out = tokio::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=44100:cl=stereo",
            "-t",
            "1",
            "-c:a",
            "aac",
            "-b:a",
            "320k",
            m4a_path.to_str().unwrap(),
        ])
        .output()
        .await;

    if let Ok(out) = ffmpeg_out {
        if !out.status.success() {
            eprintln!(
                "ffmpeg dummy M4A generation failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }
    } else {
        eprintln!("ffmpeg not available on host, skipping physical M4A test");
        return;
    }

    let dummy_cover_jpeg = vec![
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x01, 0x00,
        0x60, 0x00, 0x60, 0x00, 0x00, 0xFF, 0xD9,
    ];

    let mp4_meta = Mp4Metadata {
        title: "Heroes".to_string(),
        artist: "David Bowie".to_string(),
        album: "Heroes".to_string(),
        album_artist: Some("David Bowie".to_string()),
        composer: Some("David Bowie, Brian Eno".to_string()),
        genre: Some("Art Rock".to_string()),
        release_country: Some("Mexico".to_string()), // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183
        language: Some("Spanish".to_string()),       // wire carries "Spanish" (same directive)
        bpm: Some(112),
        release_year: Some("1977".to_string()),
        release_date: Some("1977-10-14".to_string()),
        track_number: 3,
        track_total: 10,
        disc_number: 1,
        disc_total: 1,
        isrc: Some("GBAYE7700021".to_string()),
        label: Some("RCA Records".to_string()),
        cover_data: Some(dummy_cover_jpeg),
        cover_mime: Some("image/jpeg".to_string()),
        ..Default::default()
    };

    // 2. Apply and verify MP4 tags
    let verification = apply_and_verify_mp4_tags(&m4a_path, &mp4_meta)
        .expect("MP4 tag writing and verification must succeed");
    assert!(
        verification.tags_match,
        "Tags must match: {:?}",
        verification.mismatches
    );
    assert!(verification.title_matches);
    assert!(verification.artist_matches);
    assert!(verification.album_matches);
    assert!(verification.track_number_matches);
    assert!(verification.cover_present);

    // 3. Direct readback with mp4ameta
    let tag = Tag::read_from_path(&m4a_path).expect("Must read tagged M4A file");
    assert_eq!(tag.title(), Some("Heroes"));
    assert_eq!(tag.artist(), Some("David Bowie"));
    assert_eq!(tag.album(), Some("Heroes"));
    assert_eq!(tag.genre(), Some("Art Rock"));
    assert_eq!(tag.bpm(), Some(112), "tmpo atom must match expected BPM");

    // directiva del propietario 2026-08-24: nombres en el cable; anula contrato alpha-2 de S183
    let read_lang = tag.strings_of(&mp4ameta::Fourcc(*b"\xa9lng")).next();
    assert_eq!(
        read_lang,
        Some("Spanish"),
        "Standard ©lng atom must carry the wire-format name 'Spanish'"
    );
    let lang_freeform = FreeformIdent::new_static("com.apple.iTunes", "LANGUAGE");
    assert!(
        tag.strings_of(&lang_freeform).next().is_none(),
        "Freeform LANGUAGE atom must be absent"
    );

    let cntry_ident = FreeformIdent::new_static("com.apple.iTunes", "COUNTRY");
    assert_eq!(
        tag.strings_of(&cntry_ident).next(),
        Some("Mexico"),
        "COUNTRY atom must carry canonical name 'Mexico'"
    );

    // 4. Physical inspection with ffprobe
    let ffprobe_out = tokio::process::Command::new("ffprobe")
        .args([
            "-v",
            "quiet",
            "-show_entries",
            "format_tags",
            "-of",
            "json",
            m4a_path.to_str().unwrap(),
        ])
        .output()
        .await;

    if let Ok(out) = ffprobe_out {
        if out.status.success() {
            let json_str = String::from_utf8_lossy(&out.stdout);
            println!("\n=== FFPROBE OUTPUT (M4A) ===\n{}", json_str);
            assert!(
                json_str.contains("\"genre\": \"Art Rock\""),
                "ffprobe missing genre"
            );
            assert!(
                json_str.contains("\"title\": \"Heroes\""),
                "ffprobe missing title"
            );
            assert!(
                json_str.contains("\"artist\": \"David Bowie\""),
                "ffprobe missing artist"
            );
        }
    }

    let _ = tokio::fs::remove_dir_all(&temp_dir).await;
}

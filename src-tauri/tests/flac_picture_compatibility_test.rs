//! FLAC PICTURE compatibility (TASK-71): an animated WebP cover is converted to a static JPEG
//! for the embedded PICTURE block, while the external animated sidecars are left intact for
//! Symfonium.
//!
//! The animated WebP payload is the tracked fixture `fixtures/animated-cover.webp`
//! instead of a payload encoded at test time by the runner's FFmpeg: encoding it
//! inline tied this suite to an FFmpeg build whose output the validator (or the
//! WebP -> JPEG conversion) may not accept, which is exactly the capability the CI
//! preflight reports as unverified.

use metaflac::block::PictureType;
use metaflac::Tag;
use std::path::Path;
use syncify_tauri_lib::services::animated_cover::validate_animated_webp_bytes;
use syncify_tauri_lib::services::tag_writer::{
    apply_flac_tags, FlacMetadata, MAX_EMBEDDED_PICTURE_BYTES,
};
use tempfile::tempdir;

/// Versioned animated WebP (3 ANMF frames), the same fixture the CI preflight decodes.
const ANIMATED_WEBP_FIXTURE: &[u8] = include_bytes!("fixtures/animated-cover.webp");

/// The CI preflight sets `SYNCIFY_ANIMATED_WEBP_E2E=0` when the runner's FFmpeg cannot
/// decode animated WebP. Container validation is pure and hermetic; only the
/// WebP -> JPEG conversion needs that decoder, so it is skipped explicitly instead of
/// failing. Same gate as `animated_cover_mp4_sidecar_test.rs`.
fn animated_webp_decode_available() -> bool {
    std::env::var_os("SYNCIFY_ANIMATED_WEBP_E2E").as_deref() != Some(std::ffi::OsStr::new("0"))
}

fn create_synthetic_flac(path: &Path) {
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.2",
            "-c:a",
            "flac",
            path.to_str().unwrap(),
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("ffmpeg must execute to create synthetic FLAC");
    assert!(status.success(), "ffmpeg synthetic FLAC creation failed");
}

fn create_animated_webp_fixture() -> Vec<u8> {
    ANIMATED_WEBP_FIXTURE.to_vec()
}

#[test]
fn test_convert_animated_webp_to_static_jpeg_while_preserving_external_sidecar() {
    let anim_webp = create_animated_webp_fixture();
    let frame_count =
        validate_animated_webp_bytes(&anim_webp).expect("Must be valid animated WebP");
    assert!(frame_count > 1, "Must have > 1 animation frames");

    if !animated_webp_decode_available() {
        eprintln!(
            "skipping animated WebP -> JPEG conversion: CI preflight reported no decoder support"
        );
        return;
    }

    let dir = tempdir().expect("tempdir");
    let album_dir = dir.path();
    let flac_path = album_dir.join("01 - Test Track.flac");
    create_synthetic_flac(&flac_path);

    // Save external animated sidecar (as downloaded by pipeline)
    let sidecar_cover_webp = album_dir.join("cover.webp");
    let sidecar_animated_webp = album_dir.join("animated.webp");
    std::fs::write(&sidecar_cover_webp, &anim_webp).expect("Write cover.webp sidecar");
    std::fs::write(&sidecar_animated_webp, &anim_webp).expect("Write animated.webp sidecar");

    // Tag FLAC track with the animated webp cover payload
    let meta = FlacMetadata {
        title: "Animated Track".to_string(),
        artist: "Artist".to_string(),
        album: "Album".to_string(),
        cover_data: Some(anim_webp.clone()),
        ..Default::default()
    };

    apply_flac_tags(&flac_path, &meta).expect("FLAC tagging with animated WebP payload");

    // 1. Check embedded FLAC picture: must be converted to static JPEG with real dimensions
    let tag = Tag::read_from_path(&flac_path).expect("read FLAC");
    let pics: Vec<_> = tag.pictures().collect();
    assert_eq!(pics.len(), 1, "Must have exactly 1 PICTURE block");
    let embedded = pics[0];

    assert_eq!(embedded.picture_type, PictureType::CoverFront);
    assert_eq!(
        embedded.mime_type, "image/jpeg",
        "Embedded artwork must be converted to image/jpeg for DAP/Symfonium compatibility"
    );
    assert!(
        embedded.width > 0,
        "Embedded picture width must be > 0 (was {})",
        embedded.width
    );
    assert!(
        embedded.height > 0,
        "Embedded picture height must be > 0 (was {})",
        embedded.height
    );
    assert!(
        embedded.data.len() <= MAX_EMBEDDED_PICTURE_BYTES,
        "Embedded picture size must be <= 800 KB"
    );

    // 2. Check external sidecars: MUST be preserved intact with original animated WebP content
    assert!(
        sidecar_cover_webp.exists(),
        "Sidecar cover.webp must still exist"
    );
    assert!(
        sidecar_animated_webp.exists(),
        "Sidecar animated.webp must still exist"
    );

    let sidecar_bytes = std::fs::read(&sidecar_cover_webp).expect("Read cover.webp");
    assert_eq!(
        sidecar_bytes, anim_webp,
        "Sidecar cover.webp must not be modified or overwritten with static JPEG"
    );

    let sidecar_frames = validate_animated_webp_bytes(&sidecar_bytes)
        .expect("Sidecar must retain animated WebP frames");
    assert_eq!(
        sidecar_frames, frame_count,
        "Sidecar must preserve all animation frames for Symfonium"
    );
}

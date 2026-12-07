//! Tests for TASK-139: Columna total_discs + Emisión DISCTOTAL/TPOS y TRACKTOTAL por Disco (41 FLAC con Total de Caja)
//!
//! Validates:
//! 1. FLAC Vorbis Comments emit `DISCTOTAL` and `TOTALDISCS` when multidisc metadata is present.
//! 2. FLAC Vorbis Comments emit local disc track total in `TRACKTOTAL` rather than box set overall track total.
//! 3. MP4 `disk` and `trkn` atoms correctly encode `(disc_number, total_discs)` and `(track_number, disc_track_total)`.

use std::path::{Path, PathBuf};
use syncify_flac_writer::{apply_and_verify_flac_tags, FlacMetadata};
use syncify_tauri_lib::services::mp4_writer::{apply_and_verify_mp4_tags, Mp4Metadata};

struct TestFlacFile {
    path: PathBuf,
}

impl Drop for TestFlacFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn create_test_flac_file() -> TestFlacFile {
    // uuid, no nanos de reloj: en Windows dos tests del mismo proceso pueden
    // obtener el mismo tick y colisionar el nombre (un test pisa el FLAC del
    // otro y la verificación lee tags ajenos).
    let path =
        std::env::temp_dir().join(format!("test_multidisc_flac_{}.flac", uuid::Uuid::new_v4()));
    let mut flac_bytes = Vec::new();
    flac_bytes.extend_from_slice(b"fLaC");
    flac_bytes.extend_from_slice(&[
        0x80, 0x00, 0x00, 0x22, // Last metadata block (STREAMINFO), length 34
        0x10, 0x00, 0x10, 0x00, // min/max block size
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // min/max frame size
        0x0A, 0xC4, 0x42, 0xF0, // 44.1kHz, 2 channels, 16 bits, 0 samples
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00,
    ]);
    std::fs::write(&path, &flac_bytes).expect("Failed to write initial FLAC bytes");
    TestFlacFile { path }
}

async fn create_test_mp4_file(path: &Path) -> bool {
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
            path.to_str().unwrap(),
        ])
        .output()
        .await;

    match ffmpeg_out {
        Ok(out) if out.status.success() => true,
        _ => false,
    }
}

#[test]
fn test_flac_multidisc_boxset_tracktotal_and_disctotal_emission() {
    let temp_file = create_test_flac_file();
    let path = &temp_file.path;

    // 41-track box set (3 CDs): Disc 2 has 14 tracks, current track is Track 5 on Disc 2
    let meta = FlacMetadata {
        title: "Comfortably Numb".to_string(),
        artist: "Pink Floyd".to_string(),
        album: "The Wall (Experience Edition)".to_string(),
        track_number: 5,
        track_total: 41,            // Overall box set total
        disc_track_total: Some(14), // Local Disc 2 track total
        disc_number: 2,
        total_discs: Some(3), // 3 CDs in set
        disc_total: 0,
        ..Default::default()
    };

    let ver =
        apply_and_verify_flac_tags(path, &meta).expect("apply_and_verify_flac_tags must succeed");
    assert!(ver.tags_match, "Tags must match: {:?}", ver.mismatches);

    let read_tag = metaflac::Tag::read_from_path(path).expect("Read FLAC tags");
    let comments = read_tag.vorbis_comments().expect("Vorbis comments");

    // Multi-disc verification
    assert_eq!(comments.get("DISCNUMBER"), Some(&vec!["2".to_string()]));
    assert_eq!(comments.get("DISCTOTAL"), Some(&vec!["3".to_string()]));
    assert_eq!(comments.get("TOTALDISCS"), Some(&vec!["3".to_string()]));

    // TRACKTOTAL MUST reflect local disc total (14), NOT box set total (41)
    assert_eq!(comments.get("TRACKNUMBER"), Some(&vec!["5".to_string()]));
    assert_eq!(comments.get("TRACKTOTAL"), Some(&vec!["14".to_string()]));
}

#[tokio::test]
async fn test_mp4_multidisc_boxset_disk_atom_and_trkn_atom() {
    let temp_dir =
        std::env::temp_dir().join(format!("syncify_test_mp4_multidisc_{}", std::process::id()));
    let _ = tokio::fs::create_dir_all(&temp_dir).await;
    let m4a_path = temp_dir.join("test_multidisc.m4a");

    if !create_test_mp4_file(&m4a_path).await {
        eprintln!("ffmpeg not available or failed to create test M4A; skipping MP4 test");
        return;
    }

    let meta = Mp4Metadata {
        title: "Track on Disc 2".to_string(),
        artist: "Boxset Artist".to_string(),
        album: "Complete Anthology Box".to_string(),
        track_number: 7,
        track_total: 41,            // Overall boxset track count
        disc_track_total: Some(13), // Local Disc 2 track count
        disc_number: 2,
        total_discs: Some(3), // 3 CDs
        disc_total: 0,
        ..Default::default()
    };

    let ver = apply_and_verify_mp4_tags(&m4a_path, &meta)
        .expect("apply_and_verify_mp4_tags must succeed");
    assert!(ver.tags_match, "Tags must match: {:?}", ver.mismatches);

    // Inspect underlying atoms using mp4ameta
    let tag = mp4ameta::Tag::read_from_path(&m4a_path).expect("Read MP4 tags");
    assert_eq!(tag.disc_number(), Some(2), "MP4 disk atom disc_number");
    assert_eq!(tag.total_discs(), Some(3), "MP4 disk atom total_discs");
    assert_eq!(tag.track_number(), Some(7), "MP4 trkn atom track_number");
    assert_eq!(
        tag.total_tracks(),
        Some(13),
        "MP4 trkn atom total_tracks should reflect local disc total"
    );

    let _ = tokio::fs::remove_file(&m4a_path).await;
    let _ = tokio::fs::remove_dir(&temp_dir).await;
}

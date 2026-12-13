//! Durable behaviour tests that close mutation-testing gaps.
//!
//! Everything here is built from synthetic bytes: a minimal FLAC header and
//! hand-assembled PNG/JPEG/WebP payloads. No external image or audio tool is
//! required, so a surviving mutant is a missing assertion, not a missing
//! dependency.

use std::path::Path;

use metaflac::block::PictureType;
use metaflac::Tag;
use syncify_flac_writer::{
    apply_and_verify_flac_tags, apply_flac_tags, apply_flac_tags_with_options,
    extract_image_dimensions, prepare_flac_picture, sanitize_flac_pictures,
    sanitize_flac_pictures_with_recovery, verify_flac_tags, FlacMetadata, TagWriteOptions,
};

// ---------------------------------------------------------------------------
// Synthetic containers
// ---------------------------------------------------------------------------

/// A header-only FLAC: magic + a single last STREAMINFO block (44.1 kHz,
/// stereo, 16 bit, zero samples). `metaflac` reads and rewrites it happily.
fn synthetic_flac() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"fLaC");
    bytes.extend_from_slice(&[
        0x80, 0x00, 0x00, 0x22, // last block, STREAMINFO, 34 bytes
        0x10, 0x00, 0x10, 0x00, // min/max block size
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // min/max frame size
        0x0A, 0xC4, 0x42, 0xF0, // 44.1 kHz, 2 ch, 16 bit, 0 samples
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, //
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // MD5
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, //
    ]);
    bytes
}

fn new_flac(dir: &Path, name: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, synthetic_flac()).expect("write synthetic FLAC");
    path
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    data.extend_from_slice(&13u32.to_be_bytes());
    data.extend_from_slice(b"IHDR");
    data.extend_from_slice(&width.to_be_bytes());
    data.extend_from_slice(&height.to_be_bytes());
    data.extend_from_slice(&[8, 2, 0, 0, 0]);
    data.extend_from_slice(&[0, 0, 0, 0]);
    data
}

fn jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut data = vec![0xFF, 0xD8]; // SOI
    data.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00]); // APP0, len 4
    data.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]); // SOF0
    data.extend_from_slice(&height.to_be_bytes());
    data.extend_from_slice(&width.to_be_bytes());
    data.extend_from_slice(&[0x03, 0x01, 0x11, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
    data.extend_from_slice(&[0xFF, 0xD9]);
    data
}

/// RIFF/WebP with an odd-length `JUNK` chunk (plus its 1-byte pad) before the
/// `VP8X` chunk. A wrong offset/length/padding computation lands inside the
/// chunks instead of on `VP8X`.
fn webp_with_odd_junk_then_vp8x(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(b"WEBP");

    data.extend_from_slice(b"JUNK");
    data.extend_from_slice(&5u32.to_le_bytes());
    data.extend_from_slice(&[0xAA; 5]);
    data.push(0x00); // pad to even

    data.extend_from_slice(b"VP8X");
    data.extend_from_slice(&10u32.to_le_bytes());
    data.extend_from_slice(&[0x02, 0, 0, 0]); // animation flag
    let w = width - 1;
    let h = height - 1;
    data.extend_from_slice(&w.to_le_bytes()[..3]);
    data.extend_from_slice(&h.to_le_bytes()[..3]);

    let riff_len = (data.len() - 8) as u32;
    data[4..8].copy_from_slice(&riff_len.to_le_bytes());
    data
}

fn webp_vp8_lossy(width: u16, height: u16) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(b"WEBP");
    data.extend_from_slice(b"VP8 ");
    data.extend_from_slice(&10u32.to_le_bytes());
    data.extend_from_slice(&[0x00, 0x00, 0x00]); // keyframe tag
    data.extend_from_slice(&[0x9D, 0x01, 0x2A]); // start code
    data.extend_from_slice(&(width & 0x3FFF).to_le_bytes());
    data.extend_from_slice(&(height & 0x3FFF).to_le_bytes());
    let riff_len = (data.len() - 8) as u32;
    data[4..8].copy_from_slice(&riff_len.to_le_bytes());
    data
}

fn webp_vp8l(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(b"WEBP");
    data.extend_from_slice(b"VP8L");
    data.extend_from_slice(&5u32.to_le_bytes());
    data.push(0x2F);
    let w = width - 1;
    let h = height - 1;
    let b1 = (w & 0xFF) as u8;
    let b2 = (((w >> 8) & 0x3F) | ((h & 0x03) << 6)) as u8;
    let b3 = ((h >> 2) & 0xFF) as u8;
    let b4 = ((h >> 10) & 0x0F) as u8;
    data.extend_from_slice(&[b1, b2, b3, b4]);
    data.push(0);
    let riff_len = (data.len() - 8) as u32;
    data[4..8].copy_from_slice(&riff_len.to_le_bytes());
    data
}

fn push_picture(path: &Path, pic: metaflac::block::Picture) {
    let mut tag = Tag::read_from_path(path).expect("read FLAC");
    tag.push_block(metaflac::Block::Picture(pic));
    tag.write_to_path(path).expect("write picture");
}

fn picture(
    picture_type: PictureType,
    mime: &str,
    width: u32,
    height: u32,
    data: Vec<u8>,
) -> metaflac::block::Picture {
    let mut pic = metaflac::block::Picture::new();
    pic.picture_type = picture_type;
    pic.mime_type = mime.to_string();
    pic.description = "cover".to_string();
    pic.width = width;
    pic.height = height;
    pic.depth = 24;
    pic.data = data;
    pic
}

// ---------------------------------------------------------------------------
// Tag writing / verification
// ---------------------------------------------------------------------------

fn fully_populated() -> FlacMetadata {
    FlacMetadata {
        title: "Title".to_string(),
        artist: "Artist".to_string(),
        album: "Album".to_string(),
        album_artist: Some("Album Artist".to_string()),
        composer: Some("Composer".to_string()),
        performers: Some("Performer".to_string()),
        work: Some("Work".to_string()),
        genre: Some("Rock; Pop".to_string()),
        style: Some("Glam Rock / Berlin Trilogy".to_string()),
        mood: Some("Energetic; Happy".to_string()),
        release_type: Some("Album".to_string()),
        release_status: Some("Official".to_string()),
        release_country: Some("United States".to_string()),
        release_region: Some("North America".to_string()),
        language: Some("English".to_string()),
        copyright: Some("(c) 2026".to_string()),
        label: Some("Label".to_string()),
        barcode: Some("1234567890123".to_string()),
        catalog_number: Some("CAT-1".to_string()),
        original_date: Some("1973-03-01".to_string()),
        track_number: 5,
        track_total: 12,
        disc_number: 2,
        disc_total: 2,
        total_discs: Some(2),
        disc_track_total: Some(6),
        disc_subtitle: Some("Disc Two".to_string()),
        isrc: Some("USABC1234567".to_string()),
        release_year: Some("2026".to_string()),
        release_date: Some("2026-01-02".to_string()),
        explicit: Some(true),
        bpm: Some(128),
        initial_key: Some("Am".to_string()),
        energy: Some(0.5),
        danceability: Some(0.25),
        loudness: Some(-7.34),
        replaygain_track_gain: Some("-6.00 dB".to_string()),
        replaygain_track_peak: Some("0.9".to_string()),
        replaygain_album_gain: Some("-5.00 dB".to_string()),
        replaygain_album_peak: Some("0.95".to_string()),
        replaygain_reference_loudness: Some("-18.00 LUFS".to_string()),
        r128_track_gain: Some("-500".to_string()),
        comment: Some("A comment".to_string()),
        bit_depth: Some(24),
        sample_rate: Some(96000.0),
        musicbrainz_track_id: Some("11111111-2222-3333-4444-555555555555".to_string()),
        musicbrainz_artist_id: Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".to_string()),
        musicbrainz_album_id: Some("66666666-7777-8888-9999-000000000000".to_string()),
        musicbrainz_albumartist_id: Some("77777777-8888-9999-0000-111111111111".to_string()),
        musicbrainz_release_group_id: Some("88888888-9999-0000-1111-222222222222".to_string()),
        musicbrainz_work_id: Some("99999999-0000-1111-2222-333333333333".to_string()),
        acoustid_id: Some("0e0a8a5c-8d93-4ce5-8b0a-1f2e3d4c5b6a".to_string()),
        acoustid_fingerprint: Some("AQAA0bmSQIhQJEAiFBCSEceE5McJ8kieBE".to_string()),
        lyrics_lrc: Some("[00:01.00] Line one\n[00:02.00] Line two".to_string()),
        cover_data: None,
        embed_animated_cover: false,
        lyrics_source: Some("provider".to_string()),
        cover_source: Some("cover.jpg".to_string()),
        audio_source: Some("tidal".to_string()),
        compilation: Some(false),
        grouping: Some("Group".to_string()),
        tags: Some("TagA; TagB".to_string()),
        artist_tags: Some(vec!["TagA; TagB".to_string()]),
        artists: Some(vec!["Artist".to_string(), "Featured".to_string()]),
        media_type: Some("Digital Media".to_string()),
        download_date: Some("2026-01-01".to_string()),
        only_available_on: Some("Tidal".to_string()),
        not_available_streaming: Some(true),
        quality_score: Some("LOSSLESS".to_string()),
    }
}

#[test]
fn every_metadata_field_roundtrips_through_write_and_verify() {
    let dir = tempfile::tempdir().unwrap();
    let path = new_flac(dir.path(), "all-fields.flac");
    let meta = fully_populated();
    let ver = apply_and_verify_flac_tags(&path, &meta).expect("apply and verify");
    assert!(ver.tags_match, "mismatches: {:?}", ver.mismatches);
    assert!(ver.flac_valid);
    assert!(ver.streaminfo_md5.is_some());
}

#[test]
fn zero_and_blank_values_write_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = new_flac(dir.path(), "boundaries.flac");
    let meta = FlacMetadata {
        title: "T".to_string(),
        artist: "A".to_string(),
        album: "B".to_string(),
        work: Some("   ".to_string()),
        genre: Some("   ".to_string()),
        style: Some("".to_string()),
        mood: Some("".to_string()),
        tags: Some("".to_string()),
        disc_subtitle: Some("  ".to_string()),
        isrc: Some(" ".to_string()),
        release_year: Some("".to_string()),
        release_date: Some("".to_string()),
        initial_key: Some(" ".to_string()),
        replaygain_track_gain: Some("".to_string()),
        replaygain_track_peak: Some("".to_string()),
        replaygain_album_gain: Some("".to_string()),
        replaygain_album_peak: Some("".to_string()),
        replaygain_reference_loudness: Some("".to_string()),
        r128_track_gain: Some("".to_string()),
        comment: Some(" ".to_string()),
        musicbrainz_track_id: Some(" ".to_string()),
        musicbrainz_artist_id: Some(" ".to_string()),
        musicbrainz_album_id: Some(" ".to_string()),
        musicbrainz_albumartist_id: Some(" ".to_string()),
        musicbrainz_release_group_id: Some(" ".to_string()),
        musicbrainz_work_id: Some(" ".to_string()),
        acoustid_id: Some(" ".to_string()),
        acoustid_fingerprint: Some(" ".to_string()),
        lyrics_lrc: Some("   ".to_string()),
        track_number: 0,
        track_total: 0,
        disc_number: 0,
        disc_total: 0,
        total_discs: Some(0),
        disc_track_total: Some(0),
        bpm: Some(0),
        explicit: Some(false),
        ..Default::default()
    };
    apply_flac_tags(&path, &meta).expect("apply");

    let tag = Tag::read_from_path(&path).unwrap();
    let comments = tag.vorbis_comments().expect("vorbis comments");
    for key in [
        "TRACKNUMBER",
        "TRACKTOTAL",
        "DISCNUMBER",
        "DISCTOTAL",
        "TOTALDISCS",
        "BPM",
        "EXPLICIT",
        "GENRE",
        "STYLE",
        "ALBUMSTYLE",
        "TRACKSTYLE",
        "MOOD",
        "TAGS",
        "DISCSUBTITLE",
        "ISRC",
        "YEAR",
        "RELEASEDATE",
        "INITIALKEY",
        "KEY",
        "WORK",
        "COMMENT",
        "LYRICS",
        "UNSYNCEDLYRICS",
        "MUSICBRAINZ_TRACKID",
        "MUSICBRAINZ_ARTISTID",
        "MUSICBRAINZ_ALBUMID",
        "MUSICBRAINZ_ALBUMARTISTID",
        "ACOUSTID_ID",
        "ACOUSTID_FINGERPRINT",
    ] {
        assert!(comments.get(key).is_none(), "{key} must stay absent");
    }
}

#[test]
fn custom_tags_are_kept_or_stripped_by_policy() {
    let dir = tempfile::tempdir().unwrap();

    let kept = new_flac(dir.path(), "kept.flac");
    {
        let mut tag = Tag::read_from_path(&kept).unwrap();
        tag.vorbis_comments_mut().set("MY_CUSTOM", vec!["value"]);
        tag.write_to_path(&kept).unwrap();
    }
    apply_flac_tags_with_options(
        &kept,
        &FlacMetadata {
            title: "T".to_string(),
            ..Default::default()
        },
        &TagWriteOptions {
            preserve_custom_tags: true,
        },
    )
    .unwrap();
    assert_eq!(
        Tag::read_from_path(&kept)
            .unwrap()
            .vorbis_comments()
            .unwrap()
            .get("MY_CUSTOM"),
        Some(&vec!["value".to_string()])
    );

    let stripped = new_flac(dir.path(), "stripped.flac");
    {
        let mut tag = Tag::read_from_path(&stripped).unwrap();
        tag.vorbis_comments_mut().set("MY_CUSTOM", vec!["value"]);
        tag.write_to_path(&stripped).unwrap();
    }
    apply_flac_tags_with_options(
        &stripped,
        &FlacMetadata {
            title: "T".to_string(),
            ..Default::default()
        },
        &TagWriteOptions {
            preserve_custom_tags: false,
        },
    )
    .unwrap();
    assert!(
        Tag::read_from_path(&stripped)
            .unwrap()
            .vorbis_comments()
            .unwrap()
            .get("MY_CUSTOM")
            .is_none(),
        "policy off must strip custom tags"
    );
}

#[test]
fn verification_reports_mismatches_instead_of_passing() {
    let dir = tempfile::tempdir().unwrap();
    let path = new_flac(dir.path(), "mismatch.flac");
    apply_flac_tags(
        &path,
        &FlacMetadata {
            title: "Real Title".to_string(),
            artist: "Real Artist".to_string(),
            album: "Album".to_string(),
            genre: Some("Rock".to_string()),
            ..Default::default()
        },
    )
    .unwrap();

    let expected = FlacMetadata {
        title: "Other Title".to_string(),
        artist: "Other Artist".to_string(),
        album: "Album".to_string(),
        genre: Some("Jazz".to_string()),
        ..Default::default()
    };
    let ver = verify_flac_tags(&path, &expected).unwrap();
    assert!(!ver.tags_match);
    let keys: Vec<&str> = ver.mismatches.iter().map(|(k, _, _)| k.as_str()).collect();
    assert!(keys.contains(&"TITLE"), "mismatches: {:?}", ver.mismatches);
    assert!(keys.contains(&"ARTIST"), "mismatches: {:?}", ver.mismatches);
    assert!(keys.contains(&"GENRE"), "mismatches: {:?}", ver.mismatches);
}

// ---------------------------------------------------------------------------
// Image dimension parsing
// ---------------------------------------------------------------------------

#[test]
fn dimensions_walk_webp_chunks_with_padding() {
    assert_eq!(
        extract_image_dimensions(&webp_with_odd_junk_then_vp8x(500, 400)),
        (500, 400)
    );
    assert_eq!(
        extract_image_dimensions(&webp_vp8_lossy(320, 240)),
        (320, 240)
    );
    assert_eq!(extract_image_dimensions(&webp_vp8l(400, 300)), (400, 300));
    // Truncated / unrecognized payloads fall back to (0, 0).
    assert_eq!(
        extract_image_dimensions(b"RIFF\x20\x00\x00\x00WEBP"),
        (0, 0)
    );
    assert_eq!(
        extract_image_dimensions(&webp_vp8_lossy(320, 240)[..20]),
        (0, 0)
    );
}

#[test]
fn dimensions_scan_jpeg_segments() {
    assert_eq!(extract_image_dimensions(&jpeg(640, 480)), (640, 480));
    // A SOI followed by a standalone marker and a segment with a payload.
    let mut data = vec![0xFF, 0xD8, 0xFF, 0x01];
    data.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00]);
    data.extend_from_slice(&jpeg(321, 123)[2..]);
    assert_eq!(extract_image_dimensions(&data), (321, 123));
    // Truncated before the SOF: no dimensions.
    assert_eq!(extract_image_dimensions(&[0xFF, 0xD8, 0xFF, 0xC0]), (0, 0));
    assert_eq!(extract_image_dimensions(b""), (0, 0));
}

// ---------------------------------------------------------------------------
// Picture preparation and sanitization
// ---------------------------------------------------------------------------

#[test]
fn a_small_png_becomes_a_coverfront_block_with_real_dimensions() {
    let pic = prepare_flac_picture(&png(800, 600)).expect("png cover");
    assert_eq!(pic.picture_type, PictureType::CoverFront);
    assert_eq!(pic.mime_type, "image/png");
    assert_eq!((pic.width, pic.height), (800, 600));
    assert_eq!(pic.data, png(800, 600));

    assert!(prepare_flac_picture(&[]).is_err());
    // A 0x0 PNG header is rejected rather than embedded as empty art.
    assert!(prepare_flac_picture(&png(0, 0)).is_err());
}

#[test]
fn sanitizer_reports_preserved_healed_and_dropped_blocks() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Already-valid block: nothing is rewritten.
    let valid = new_flac(dir.path(), "valid.flac");
    push_picture(
        &valid,
        picture(PictureType::CoverFront, "image/png", 8, 8, png(8, 8)),
    );
    let report = sanitize_flac_pictures(&valid).unwrap();
    assert!(!report.modified);
    assert_eq!(report.repaired_blocks, 0);
    assert!(!report.dropped_cover_art());

    // 2. 0x0 dimensions with a decodable payload: healed in place.
    let heal = new_flac(dir.path(), "heal.flac");
    push_picture(
        &heal,
        picture(PictureType::CoverFront, "image/png", 0, 0, png(640, 480)),
    );
    let report = sanitize_flac_pictures(&heal).unwrap();
    assert!(report.modified);
    assert_eq!(report.repaired_blocks, 1);
    let pic = Tag::read_from_path(&heal)
        .unwrap()
        .pictures()
        .next()
        .cloned()
        .expect("picture");
    assert_eq!((pic.width, pic.height), (640, 480));

    // 3. Unrepairable payload, no recovery route: dropped and reported.
    let dropped = new_flac(dir.path(), "dropped.flac");
    push_picture(
        &dropped,
        picture(
            PictureType::CoverFront,
            "image/png",
            0,
            0,
            b"not an image".to_vec(),
        ),
    );
    let report = sanitize_flac_pictures(&dropped).unwrap();
    assert!(report.modified);
    assert!(report.dropped_cover_art());
    assert_eq!(report.dropped_unrepairable_blocks.len(), 1);
    assert!(Tag::read_from_path(&dropped)
        .unwrap()
        .pictures()
        .next()
        .is_none());

    // 4. Same payload, but the recovery route supplies a replacement.
    let recovered = new_flac(dir.path(), "recovered.flac");
    push_picture(
        &recovered,
        picture(
            PictureType::CoverFront,
            "image/png",
            0,
            0,
            b"not an image".to_vec(),
        ),
    );
    let mut route = |_bytes: &[u8], original: &metaflac::block::Picture| {
        Ok(picture(
            original.picture_type,
            "image/png",
            16,
            16,
            png(16, 16),
        ))
    };
    let report = sanitize_flac_pictures_with_recovery(&recovered, Some(&mut route)).unwrap();
    assert!(report.modified);
    assert_eq!(report.recovered_blocks, 1);
    assert!(!report.dropped_cover_art());
    let pic = Tag::read_from_path(&recovered)
        .unwrap()
        .pictures()
        .next()
        .cloned()
        .expect("recovered picture");
    assert_eq!((pic.width, pic.height), (16, 16));
}

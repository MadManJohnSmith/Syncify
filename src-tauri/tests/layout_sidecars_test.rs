use std::path::Path;
use syncify_core_domain::{FolderFileTemplateConfig, LibraryLayout, TrackLayoutContext};
use tempfile::TempDir;

#[test]
fn test_windows_forbidden_chars_and_reserved_names() {
    let base_dir = Path::new("C:/Music");
    let layout = LibraryLayout::new(base_dir);

    let ctx = TrackLayoutContext {
        artist: "AC/DC: Band <Rock>*",
        album_artist: Some("AC/DC: Band <Rock>*"),
        album: "AUX.",
        title: "CON|NUL? Track 1.",
        year: Some(1980),
        original_date: Some("1980-01-01"),
        track_number: 1,
        track_total: Some(8),
        disc_number: 1,
        total_discs: 1,
        format: "flac",
        bit_depth: Some(16),
        sample_rate: Some(44100.0),
        ..Default::default()
    };

    let path = layout.resolve_track_path(&ctx);
    let path_str = path.to_string_lossy().replace('\\', "/");
    assert!(path_str.contains("AC_DC_ Band _Rock__"));
    assert!(path_str.contains("[1980] AUX_"));
    assert!(path_str.contains("01 - CON_NUL_ Track 1.flac"));
}

#[test]
fn test_max_path_length_truncation() {
    let base_dir = Path::new("C:/Music");
    let config = FolderFileTemplateConfig {
        folder_template: "{Artist}/{Album}".to_string(),
        file_template: "{TrackNumber:pad2} - {Title}".to_string(),
        artist_separator: ", ".to_string(),
        replace_spaces_with: None,
        max_path_length: 50,
    };
    let layout = LibraryLayout::with_config(base_dir, config);

    let ctx = TrackLayoutContext {
        artist: "An Extremely Long Artist Name For Testing Truncation In Systems",
        album_artist: None,
        album: "An Extremely Long Album Title That Exceeds Normal Lengths",
        title: "A Very Long Track Title That Would Exceed Max Windows Path Length",
        year: None,
        original_date: None,
        track_number: 1,
        track_total: None,
        disc_number: 1,
        total_discs: 1,
        format: "flac",
        bit_depth: None,
        sample_rate: None,
        ..Default::default()
    };

    let path = layout.resolve_track_path(&ctx);
    let path_str = path.to_string_lossy();
    assert!(path_str.len() <= 50);
    assert!(path_str.ends_with(".flac"));
}

#[test]
fn test_collision_resolution() {
    let temp_dir = TempDir::new().unwrap();
    let base_dir = temp_dir.path();
    let layout = LibraryLayout::new(base_dir);

    let original = base_dir.join("track.flac");
    std::fs::write(&original, b"dummy audio").unwrap();

    let unique1 = layout.resolve_unique_path(&original);
    assert_eq!(unique1, base_dir.join("track (1).flac"));

    std::fs::write(&unique1, b"dummy audio 2").unwrap();
    let unique2 = layout.resolve_unique_path(&original);
    assert_eq!(unique2, base_dir.join("track (2).flac"));
}

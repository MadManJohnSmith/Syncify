//! Lo que un proveedor sirve sucio o incompleto y cómo llega a las etiquetas.

use std::path::PathBuf;
use syncify_flac_writer::{apply_flac_tags, verify_flac_tags, FlacMetadata};
use tempfile::TempDir;

fn minimal_flac(dir: &TempDir) -> PathBuf {
    let path = dir.path().join("track.flac");
    let mut bytes = b"fLaC\x80\x00\x00\x22\x10\x00\x10\x00".to_vec();
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&[0x0A, 0xC4, 0x42, 0xF0]);
    bytes.extend_from_slice(&[0; 20]);
    bytes.extend_from_slice(&[0xFF, 0xF8, 0x69, 0x18, 1, 2, 3, 4]);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn metadata() -> FlacMetadata {
    FlacMetadata {
        title: "Canción".into(),
        artist: "Artista".into(),
        album: "Álbum".into(),
        ..Default::default()
    }
}

/// Escribe `metadata`, comprueba que el verificador lo da por bueno y devuelve
/// los valores de `key`.
fn written(path: &PathBuf, metadata: &FlacMetadata, key: &str) -> Vec<String> {
    apply_flac_tags(path, metadata).unwrap();
    let verification = verify_flac_tags(path, metadata).unwrap();
    assert!(verification.tags_match, "{:?}", verification.mismatches);
    values(path, key)
}

fn values(path: &PathBuf, key: &str) -> Vec<String> {
    let tag = metaflac::Tag::read_from_path(path).unwrap();
    tag.vorbis_comments()
        .and_then(|comments| comments.get(key).cloned())
        .unwrap_or_default()
}

#[test]
fn the_standard_date_tag_carries_the_release_date_or_the_year() {
    let dir = TempDir::new().unwrap();
    let path = minimal_flac(&dir);
    let year_only = FlacMetadata {
        release_year: Some("1999".into()),
        ..metadata()
    };
    assert_eq!(written(&path, &year_only, "DATE"), ["1999"]);

    let full = FlacMetadata {
        release_date: Some("1999-05-04".into()),
        ..year_only.clone()
    };
    assert_eq!(written(&path, &full, "DATE"), ["1999-05-04"]);
    assert_eq!(values(&path, "YEAR"), ["1999"]);
    assert_eq!(values(&path, "RELEASEDATE"), ["1999-05-04"]);

    // El año suelto de una pasada posterior no rebaja la fecha completa.
    assert_eq!(written(&path, &year_only, "DATE"), ["1999-05-04"]);
}

#[test]
fn stray_spaces_and_control_characters_never_reach_the_file() {
    let dir = TempDir::new().unwrap();
    let path = minimal_flac(&dir);
    let dirty = FlacMetadata {
        album: "Álbum ".into(),
        album_artist: Some(" Artista\r".into()),
        composer: Some("Ana Pérez\r\n".into()),
        label: Some(" Sello Ficticio ".into()),
        version: Some("2009 Remaster ".into()),
        ..metadata()
    };
    assert_eq!(written(&path, &dirty, "ALBUM"), ["Álbum"]);
    assert_eq!(values(&path, "ALBUMARTIST"), ["Artista"]);
    assert_eq!(values(&path, "COMPOSER"), ["Ana Pérez"]);
    for key in ["LABEL", "RECORDLABEL", "ORGANIZATION"] {
        assert_eq!(values(&path, key), ["Sello Ficticio"], "{key}");
    }
    assert_eq!(values(&path, "VERSION"), ["2009 Remaster"]);
}

#[test]
fn a_music_publisher_is_not_written_as_a_performer() {
    let dir = TempDir::new().unwrap();
    let path = minimal_flac(&dir);
    let credited = FlacMetadata {
        performers: Some(
            "Editorial Ficticia, MusicPublisher - Ana Pérez, Guitar\r - Luis Gil, Producer".into(),
        ),
        ..metadata()
    };
    let performers = written(&path, &credited, "PERFORMER");
    assert_eq!(performers, ["Ana Pérez (guitar)"]);
    assert_eq!(values(&path, "PRODUCER"), ["Luis Gil"]);

    // Sin roles que repartir se escribe la cadena entera, pero limpia.
    let flat = FlacMetadata {
        performers: Some("Ana Pérez, MainArtist\r - Luis Gil, AssociatedPerformer\r\n".into()),
        ..metadata()
    };
    let path = minimal_flac(&dir);
    let performers = written(&path, &flat, "PERFORMER");
    assert_eq!(performers.len(), 1);
    assert!(!performers[0].contains(char::is_control), "{performers:?}");

    let only_publishers = FlacMetadata {
        performers: Some("Editorial Ficticia, MusicPublisher".into()),
        ..metadata()
    };
    let path = minimal_flac(&dir);
    assert_eq!(
        written(&path, &only_publishers, "PERFORMER"),
        Vec::<String>::new()
    );
}

#[test]
fn a_localized_genre_is_written_with_its_normalized_name() {
    let dir = TempDir::new().unwrap();
    for (raw, expected) in [
        ("Chanson francesa", vec!["Chanson française"]),
        ("Variété internacional", vec!["International Pop"]),
        ("América latina", vec!["Latin"]),
        // Con un género de verdad al lado, lo que no lo es se cae.
        ("Rock; Varios; Asia; Sexy", vec!["Rock"]),
    ] {
        let path = minimal_flac(&dir);
        let tagged = FlacMetadata {
            genre: Some(raw.into()),
            ..metadata()
        };
        assert_eq!(written(&path, &tagged, "GENRE"), expected, "{raw}");
    }
}

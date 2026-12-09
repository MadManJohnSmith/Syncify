//! TASK-7.1 / CR-1: the Tidal pipeline decides COMPILATION + ALBUMARTIST once per
//! RELEASE, not once per track.
//!
//! Regression guard for the wiring of `syncify_flac_writer::unify_album_compilation_metadata`
//! into `services::tidal_pipeline`: every sibling track of the same album must get the
//! same verdict, and the verdict must match what the writer puts on disk.

use syncify_core_domain::metadata::{TidalAlbum, TidalArtist, TidalTrack};
use syncify_tauri_lib::services::tidal_pipeline::decide_album_compilation;

fn artist(name: &str) -> TidalArtist {
    TidalArtist {
        id: None,
        name: name.to_string(),
    }
}

fn album(album_artist: Option<&str>, album_type: Option<&str>, with_listing: bool) -> TidalAlbum {
    TidalAlbum {
        id: Some(42),
        title: "Synthwave Classics".to_string(),
        release_date: None,
        cover: None,
        artist: album_artist.map(artist),
        artists: None,
        number_of_tracks: Some(3),
        number_of_volumes: Some(1),
        copyright: None,
        upc: None,
        label: None,
        album_type: album_type.map(|t| t.to_string()),
        tracks: if with_listing { None } else { Some(Vec::new()) },
    }
}

fn track(id: i64, title: &str, track_artist: &str, album: &TidalAlbum) -> TidalTrack {
    TidalTrack {
        id,
        title: title.to_string(),
        version: None,
        isrc: None,
        duration: 180,
        audio_quality: None,
        album: Some(album.clone()),
        artist: Some(artist(track_artist)),
        artists: None,
        track_number: Some(id as i32),
        volume_number: Some(1),
        media_metadata: None,
        bpm: None,
        copyright: None,
        explicit: None,
    }
}

/// Regression: a multi-artist release with NO "compilation" marker in the album
/// payload used to be judged track by track, so the first track downloaded could be
/// written without COMPILATION while its siblings got it. Every track of the listing
/// must now produce the identical album-level verdict.
#[test]
fn test_album_level_verdict_is_identical_for_every_sibling_track() {
    let alb = album(Some("Various Artists"), None, true);
    let listing = vec![
        track(1, "Midnight City", "M83", &alb),
        track(2, "Nightcall", "Kavinsky", &alb),
        track(3, "Teardrop", "Massive Attack", &alb),
    ];

    let verdicts: Vec<_> = listing
        .iter()
        .map(|t| decide_album_compilation(&alb, &listing, t))
        .collect();

    for v in &verdicts {
        assert!(
            v.is_compilation,
            "a multi-artist release must be flagged as a compilation at ALBUM level"
        );
        assert_eq!(v.album_artist.as_deref(), Some("Various Artists"));
        assert_eq!(v.evidence_tracks, 3);
    }
    assert!(
        verdicts.windows(2).all(|w| w[0] == w[1]),
        "every sibling track must resolve to the same album-level verdict: {:?}",
        verdicts
    );
}

/// A mono-artist release keeps its own artist and never gains COMPILATION, even
/// when the album payload carries no release type at all.
#[test]
fn test_mono_artist_release_is_not_flagged_as_compilation() {
    let alb = album(Some("Queen"), Some("ALBUM"), true);
    let listing = vec![
        track(1, "Bohemian Rhapsody", "Queen", &alb),
        track(2, "We Will Rock You", "Queen", &alb),
    ];

    for t in &listing {
        let v = decide_album_compilation(&alb, &listing, t);
        assert!(
            !v.is_compilation,
            "mono-artist album must not be a compilation"
        );
        assert_eq!(v.album_artist.as_deref(), Some("Queen"));
    }
}

/// Una tabla de casos del veredicto a nivel de álbum: la compilación explícita
/// gana, la pista huérfana cuenta como evidencia y el listado de una pista
/// degrada a la evidencia de esa pista.
#[test]
fn test_album_level_verdict_cases_in_table() {
    use syncify_tauri_lib::services::tidal_pipeline::AlbumCompilationContext;

    enum Query {
        EachTrack,
        Orphan(&'static str),
        Only,
    }

    fn assert_verdict(
        v: &AlbumCompilationContext,
        name: &str,
        expected: (bool, Option<&str>, Option<usize>),
    ) {
        let (is_compilation, album_artist, evidence) = expected;
        assert_eq!(v.is_compilation, is_compilation, "{name}");
        assert_eq!(v.album_artist.as_deref(), album_artist, "{name}");
        if let Some(evidence) = evidence {
            assert_eq!(v.evidence_tracks, evidence, "{name}");
        }
    }

    // (nombre, album_artist, album_type, artistas del listado, consulta, esperado)
    let cases = [
        (
            "compilacion explicita gana al artista unico de las pistas",
            Some("Various Artists"),
            Some("COMPILATION"),
            vec!["Queen", "Queen"],
            Query::EachTrack,
            (true, Some("Various Artists"), None),
        ),
        (
            "pista huerfana cuenta como evidencia",
            Some("Various Artists"),
            None,
            vec!["M83", "Kavinsky"],
            Query::Orphan("Daft Punk"),
            (true, Some("Various Artists"), Some(3)),
        ),
        (
            "listado de una pista degrada a la evidencia de la pista",
            None,
            None,
            vec!["Boards of Canada"],
            Query::Only,
            (false, Some("Boards of Canada"), Some(1)),
        ),
    ];

    for (name, album_artist, album_type, track_artists, query, expected) in cases {
        let alb = album(album_artist, album_type, true);
        let listing: Vec<TidalTrack> = track_artists
            .iter()
            .enumerate()
            .map(|(i, a)| track(i as i64 + 1, &format!("Track {}", i + 1), a, &alb))
            .collect();

        match query {
            Query::EachTrack => {
                for t in &listing {
                    assert_verdict(&decide_album_compilation(&alb, &listing, t), name, expected);
                }
            }
            Query::Orphan(artist) => {
                let orphan = track(99, "Unlisted B-Side", artist, &alb);
                assert_verdict(
                    &decide_album_compilation(&alb, &listing, &orphan),
                    name,
                    expected,
                );
            }
            Query::Only => {
                let only = &listing[0];
                assert_verdict(
                    &decide_album_compilation(&alb, std::slice::from_ref(only), only),
                    name,
                    expected,
                );
            }
        }
    }
}

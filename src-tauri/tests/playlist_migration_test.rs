//! M08 (#173): reconstrucción de playlists en el destino.
//!
//! Las pruebas usan el proveedor falso del gateway de PL06 (#159): no abren
//! sockets ni consultan servicios reales.

use std::collections::{HashMap, HashSet};
use syncify_tauri_lib::services::playlist_migration::{
    filter_missing_playlist_tracks, mirror_playlist, mirror_playlist_incremental, ExistingPlaylist,
    PlaylistMirrorOptions, PlaylistMirrorRequest, PlaylistMirrorStatus, PlaylistMirrorWarning,
};
use syncify_tauri_lib::sync::playlist_write::{
    FakePlaylistWriteProvider, PlaylistWriteCapabilities, PlaylistWriteGateway,
    PlaylistWriteOperation, PlaylistWriteOutcome, PlaylistWriteRequest,
};

fn mirror_request(name: &str, track_ids: &[&str]) -> PlaylistMirrorRequest {
    PlaylistMirrorRequest {
        name: name.to_string(),
        description: String::new(),
        track_ids: track_ids.iter().map(|id| id.to_string()).collect(),
    }
}

async fn seed_playlist(provider: &FakePlaylistWriteProvider, name: &str) -> String {
    let gateway = PlaylistWriteGateway::new(provider);
    match gateway
        .execute(PlaylistWriteRequest::Create {
            name: name.to_string(),
            description: String::new(),
        })
        .await
        .expect("seed playlist")
    {
        PlaylistWriteOutcome::Created { playlist_id } => playlist_id,
        other => panic!("unexpected seed outcome: {other:?}"),
    }
}

#[tokio::test]
async fn merging_by_name_does_not_duplicate_the_destination_list() {
    let provider = FakePlaylistWriteProvider::new();
    let existing_id = seed_playlist(&provider, "Favoritas").await;
    let gateway = PlaylistWriteGateway::new(&provider);

    let report = mirror_playlist(
        &gateway,
        &mirror_request(" favoritas ", &["7", "8"]),
        &[ExistingPlaylist {
            playlist_id: existing_id.clone(),
            name: "Favoritas".into(),
        }],
        PlaylistMirrorOptions {
            merge_by_name: true,
            ..PlaylistMirrorOptions::default()
        },
    )
    .await;

    assert_eq!(report.status, PlaylistMirrorStatus::Merged);
    assert_eq!(report.playlist_id.as_deref(), Some(existing_id.as_str()));
    assert_eq!(provider.playlist_count(), 1);
    assert_eq!(
        provider
            .playlist(&existing_id)
            .expect("merged playlist")
            .items
            .iter()
            .map(|item| item.track_id.as_str())
            .collect::<Vec<_>>(),
        vec!["7", "8"]
    );
    assert_eq!(
        provider
            .calls()
            .iter()
            .filter(|call| call.operation() == PlaylistWriteOperation::Create)
            .count(),
        1,
        "the seed is the only Create; the merge must not issue a second one"
    );
}

#[tokio::test]
async fn repeated_tracks_are_sent_and_the_collapse_risk_is_reported() {
    let provider = FakePlaylistWriteProvider::new();
    let gateway = PlaylistWriteGateway::new(&provider);

    let report = mirror_playlist(
        &gateway,
        &mirror_request("Loop", &["9", "9", "10"]),
        &[],
        PlaylistMirrorOptions::default(),
    )
    .await;

    assert!(report.succeeded());
    assert_eq!(report.added_tracks, 3);
    assert_eq!(
        report.warnings,
        vec![PlaylistMirrorWarning::RepeatedTracksMayCollapse {
            repeated_occurrences: 1,
        }]
    );
    assert_eq!(
        provider
            .playlist(report.playlist_id.as_deref().expect("created id"))
            .expect("created playlist")
            .items
            .len(),
        3
    );
}

#[tokio::test]
async fn a_destination_that_cannot_add_tracks_is_not_written() {
    let provider = FakePlaylistWriteProvider::new().with_capabilities(PlaylistWriteCapabilities {
        add_tracks: false,
        ..PlaylistWriteCapabilities::ALL
    });
    let gateway = PlaylistWriteGateway::new(&provider);

    let report = mirror_playlist(
        &gateway,
        &mirror_request("Unsupported", &["1"]),
        &[],
        PlaylistMirrorOptions::default(),
    )
    .await;

    assert_eq!(report.status, PlaylistMirrorStatus::Failed);
    assert!(provider.calls().is_empty());
    assert_eq!(provider.playlist_count(), 0);
}

#[test]
fn filter_missing_playlist_tracks_preserves_order_and_deduplicates() {
    let existing: HashSet<String> = ["1", "3"].into_iter().map(String::from).collect();
    let requested: Vec<String> = ["1", "2", "3", "2", "4"]
        .into_iter()
        .map(String::from)
        .collect();
    assert_eq!(
        filter_missing_playlist_tracks(&requested, &existing),
        vec!["2".to_string(), "4".to_string()]
    );
}

#[tokio::test]
async fn incremental_add_only_appends_only_missing_tracks_and_never_deletes() {
    let provider = FakePlaylistWriteProvider::new();
    let existing_id = seed_playlist(&provider, "Favoritas").await;
    let gateway = PlaylistWriteGateway::new(&provider);

    gateway
        .execute(PlaylistWriteRequest::AddTracks {
            playlist_id: existing_id.clone(),
            track_ids: vec!["1".into(), "2".into(), "99".into()],
        })
        .await
        .expect("seed tracks");

    let mut existing_tracks_by_playlist: HashMap<String, HashSet<String>> = HashMap::new();
    existing_tracks_by_playlist.insert(
        existing_id.clone(),
        ["1", "2", "99"].into_iter().map(String::from).collect(),
    );

    let report = mirror_playlist_incremental(
        &gateway,
        &mirror_request("Favoritas", &["1", "2", "3", "4"]),
        &[ExistingPlaylist {
            playlist_id: existing_id.clone(),
            name: "Favoritas".into(),
        }],
        Some(&existing_tracks_by_playlist),
        PlaylistMirrorOptions {
            merge_by_name: true,
            ..PlaylistMirrorOptions::default()
        },
    )
    .await;

    assert_eq!(report.status, PlaylistMirrorStatus::Merged);
    assert_eq!(report.added_tracks, 2);
    assert_eq!(
        provider
            .playlist(&existing_id)
            .expect("merged playlist")
            .items
            .iter()
            .map(|item| item.track_id.as_str())
            .collect::<Vec<_>>(),
        vec!["1", "2", "99", "3", "4"]
    );
    assert!(
        provider
            .calls()
            .iter()
            .all(|call| call.operation() != PlaylistWriteOperation::RemoveItems),
        "incremental add-only sync must never remove destination tracks"
    );
}

#[tokio::test]
async fn incremental_add_only_skips_write_when_all_tracks_already_exist() {
    let provider = FakePlaylistWriteProvider::new();
    let existing_id = seed_playlist(&provider, "Daily Mix").await;
    let gateway = PlaylistWriteGateway::new(&provider);

    let mut existing_tracks_by_playlist: HashMap<String, HashSet<String>> = HashMap::new();
    existing_tracks_by_playlist.insert(
        existing_id.clone(),
        ["10", "20"].into_iter().map(String::from).collect(),
    );

    let report = mirror_playlist_incremental(
        &gateway,
        &mirror_request("Daily Mix", &["10", "20"]),
        &[ExistingPlaylist {
            playlist_id: existing_id.clone(),
            name: "Daily Mix".into(),
        }],
        Some(&existing_tracks_by_playlist),
        PlaylistMirrorOptions {
            merge_by_name: true,
            ..PlaylistMirrorOptions::default()
        },
    )
    .await;

    assert_eq!(report.status, PlaylistMirrorStatus::Merged);
    assert_eq!(report.added_tracks, 0);
    assert_eq!(
        provider
            .calls()
            .iter()
            .filter(|call| call.operation() == PlaylistWriteOperation::AddTracks)
            .count(),
        0,
        "re-running with no new tracks must issue zero AddTracks calls"
    );
}

#[tokio::test]
async fn incremental_add_only_fails_safely_when_existing_tracks_map_is_missing_playlist() {
    let provider = FakePlaylistWriteProvider::new();
    let existing_id = seed_playlist(&provider, "Daily Mix").await;
    let gateway = PlaylistWriteGateway::new(&provider);

    let existing_tracks_by_playlist: HashMap<String, HashSet<String>> = HashMap::new();

    let report = mirror_playlist_incremental(
        &gateway,
        &mirror_request("Daily Mix", &["10", "20"]),
        &[ExistingPlaylist {
            playlist_id: existing_id.clone(),
            name: "Daily Mix".into(),
        }],
        Some(&existing_tracks_by_playlist),
        PlaylistMirrorOptions {
            merge_by_name: true,
            ..PlaylistMirrorOptions::default()
        },
    )
    .await;

    assert_eq!(report.status, PlaylistMirrorStatus::Failed);
    assert_eq!(report.added_tracks, 0);
    assert_eq!(
        provider
            .calls()
            .iter()
            .filter(|call| call.operation() == PlaylistWriteOperation::AddTracks)
            .count(),
        0
    );
}

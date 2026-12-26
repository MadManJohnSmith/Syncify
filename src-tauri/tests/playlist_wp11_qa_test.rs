//! WP-11 (auditoría QA 2026-12-22): P-03, P-05, P-16 y P-21.

use syncify_tauri_lib::commands::{
    create_smart_playlist_core, list_playlist_conflict_reviews_core, parse_playlist_url,
    update_playlist_core,
};

#[tokio::test]
async fn renaming_a_smart_playlist_keeps_it_smart() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let rules = r#"{"version":2,"match":"all","rules":[{"field":"title","operator":"contains","value":"a"}]}"#;
    let created = create_smart_playlist_core(&pool, "Mine", rules, None)
        .await
        .expect("smart playlist");

    let renamed = update_playlist_core(&pool, created.id, Some("Renamed".into()), None, None)
        .await
        .expect("rename");

    assert_eq!(renamed.name, "Renamed");
    assert!(renamed.is_smart);
    assert_eq!(renamed.rules_json.as_deref(), Some(rules));
}

#[test]
fn playlist_urls_name_one_playlist() {
    for (url, service, id) in [
        (
            "https://open.spotify.com/intl-es/playlist/37i9dQZF1DX?si=abc",
            "spotify",
            "37i9dQZF1DX",
        ),
        ("https://play.qobuz.com/playlist/702", "qobuz", "702"),
        (
            "https://www.qobuz.com/es-es/playlists/my-mix/12345",
            "qobuz",
            "12345",
        ),
        (
            "tidal.com/browse/playlist/1b418bb8-90a7-4f87-901d-707993838346",
            "tidal",
            "1b418bb8-90a7-4f87-901d-707993838346",
        ),
        (
            "https://www.deezer.com/en/playlist/908622995",
            "deezer",
            "908622995",
        ),
    ] {
        assert_eq!(
            parse_playlist_url(url),
            Ok((service, id.to_string())),
            "{url}"
        );
    }
    for url in [
        "https://open.spotify.com/album/1",
        "https://evilspotify.com/playlist/1",
        "https://play.qobuz.com/playlist/",
        "not a url",
    ] {
        assert!(parse_playlist_url(url).is_err(), "{url}");
    }
}

#[tokio::test]
async fn a_membership_conflict_names_the_added_and_removed_tracks() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let mut ids = Vec::new();
    for title in ["Stays", "Only local", "Only provider"] {
        let id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(title)
            .fetch_one(&pool)
            .await
            .unwrap();
        ids.push(id);
    }
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (name, track_count) VALUES ('P', 0) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_conflict_reviews
            (playlist_id, conflict_kind, local_value, provider_value, status)
         VALUES (?, 'membership', ?, ?, 'needs_review')",
    )
    .bind(playlist_id)
    .bind(format!("[{},{}]", ids[0], ids[1]))
    .bind(format!("[{},{}]", ids[0], ids[2]))
    .execute(&pool)
    .await
    .unwrap();

    let reviews = list_playlist_conflict_reviews_core(&pool, None, None)
        .await
        .expect("reviews");

    let titles = |tracks: &[syncify_tauri_lib::commands::ConflictTrack]| {
        tracks
            .iter()
            .filter_map(|track| track.title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(&reviews[0].provider_added), ["Only provider"]);
    assert_eq!(titles(&reviews[0].provider_removed), ["Only local"]);
}

#[tokio::test]
async fn contains_treats_percent_and_underscore_literally() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let mut ids = Vec::new();
    for title in ["100% Love", "1000 Love", "snake_case", "snakeXcase"] {
        let id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(title)
            .fetch_one(&pool)
            .await
            .unwrap();
        ids.push(id);
    }
    for (value, expected) in [("0%", ids[0]), ("e_c", ids[2])] {
        let rules = format!(
            r#"{{"version":2,"match":"all","rules":[{{"field":"title","operator":"contains","value":"{value}"}}]}}"#
        );
        let playlist = create_smart_playlist_core(&pool, value, &rules, None)
            .await
            .expect("smart playlist");
        let found: Vec<i64> =
            sqlx::query_scalar("SELECT track_id FROM playlist_tracks WHERE playlist_id = ?")
                .bind(playlist.id)
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(found, vec![expected], "{value}");
    }
}

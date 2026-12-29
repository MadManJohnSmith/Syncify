//! Parity, regression, and chunking tests for SQL-pushed favorites counts
//! and two-phase paged enrichment in `commands::favorites`.

use syncify_tauri_lib::commands::{
    favorite_origins_for_test, perform_get_favorites_albums_with_options,
    perform_get_favorites_artists, perform_get_favorites_counts, perform_get_favorites_tracks,
    perform_search_favorites_albums, perform_search_favorites_artists,
    perform_search_favorites_tracks, record_favorite_origins_calls, FavoriteAlbumItem,
    FavoriteArtistItem, FavoriteTrackItem, FavoritesCounts, FavoritesFilter,
};

fn ref_fold_text(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    text.nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

fn ref_narrow_tracks(
    mut rows: Vec<FavoriteTrackItem>,
    filter: &FavoritesFilter,
) -> Vec<FavoriteTrackItem> {
    let needle = ref_fold_text(filter.search.as_deref().unwrap_or_default().trim());
    if !needle.is_empty() {
        rows.retain(|r| {
            [
                r.title.as_str(),
                r.artist.as_str(),
                r.album.as_deref().unwrap_or_default(),
            ]
            .iter()
            .any(|f| ref_fold_text(f).contains(&needle))
        });
    }
    match filter.sort.as_deref() {
        Some("title") => rows.sort_by_cached_key(|r| ref_fold_text(&r.title)),
        Some("artist") => rows.sort_by_cached_key(|r| ref_fold_text(&r.artist)),
        _ => {}
    }
    rows
}

fn ref_narrow_albums(
    mut rows: Vec<FavoriteAlbumItem>,
    filter: &FavoritesFilter,
) -> Vec<FavoriteAlbumItem> {
    let needle = ref_fold_text(filter.search.as_deref().unwrap_or_default().trim());
    if !needle.is_empty() {
        rows.retain(|r| {
            [r.title.as_str(), r.artist.as_str()]
                .iter()
                .any(|f| ref_fold_text(f).contains(&needle))
        });
    }
    rows
}

fn ref_narrow_artists(
    mut rows: Vec<FavoriteArtistItem>,
    filter: &FavoritesFilter,
) -> Vec<FavoriteArtistItem> {
    let needle = ref_fold_text(filter.search.as_deref().unwrap_or_default().trim());
    if !needle.is_empty() {
        rows.retain(|r| ref_fold_text(&r.name).contains(&needle));
    }
    rows
}

fn ref_page<T>(rows: Vec<T>, offset: Option<i64>, limit: Option<i64>) -> Vec<T> {
    let offset = offset.unwrap_or(0).max(0) as usize;
    let limit = limit.unwrap_or(100).clamp(0, 500) as usize;
    rows.into_iter().skip(offset).take(limit).collect()
}

fn track_snapshot(
    t: &FavoriteTrackItem,
) -> (
    i64,
    &str,
    &str,
    &str,
    Option<&str>,
    &str,
    Option<&str>,
    &[String],
    bool,
    bool,
    Option<i64>,
) {
    (
        t.id,
        t.service_track_id.as_str(),
        t.title.as_str(),
        t.artist.as_str(),
        t.album.as_deref(),
        t.service.as_str(),
        t.favorited_at.as_deref(),
        t.favorite_services.as_slice(),
        t.local_only,
        t.explicit,
        t.duration_ms,
    )
}

fn album_snapshot(
    a: &FavoriteAlbumItem,
) -> (
    i64,
    &str,
    &str,
    &str,
    &str,
    Option<&str>,
    &[String],
    bool,
    i64,
) {
    (
        a.id,
        a.service_album_id.as_str(),
        a.title.as_str(),
        a.artist.as_str(),
        a.service.as_str(),
        a.favorited_at.as_deref(),
        a.favorite_services.as_slice(),
        a.local_only,
        a.library_tracks,
    )
}

fn artist_snapshot(
    a: &FavoriteArtistItem,
) -> (i64, &str, &str, &str, Option<&str>, &[String], bool) {
    (
        a.id,
        a.service_artist_id.as_str(),
        a.name.as_str(),
        a.service.as_str(),
        a.favorited_at.as_deref(),
        a.favorite_services.as_slice(),
        a.local_only,
    )
}

async fn seed_rich_db() -> sqlx::Pool<sqlx::Sqlite> {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    sqlx::query(
        r#"
        INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES
            (1, 'spotify', 0, 'lossy'),
            (2, 'qobuz', 1, 'hires'),
            (3, 'tidal', 1, 'hires'),
            (4, 'apple_music', 0, 'lossless'),
            (9, 'local', 0, 'lossless');

        INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES
            (1, 1, 'Spotify', 'sp@example.com', 1),
            (2, 2, 'Qobuz', 'qb@example.com', 1),
            (3, 3, 'Tidal', 'td@example.com', 1),
            (4, 4, 'Apple', 'am@example.com', 1);

        -- Artists: accented, tie-breaking, provider IDs, track-only, album-only, local, non-fav
        INSERT INTO artists (id, name, spotify_id, tidal_id, qobuz_id, is_favorite, favorite_at) VALUES
            (1, 'Étoile', 'sp_ar_1', 'td_ar_1', NULL, 1, '2026-05-01T10:00:00Z'),
            (2, 'etoile', NULL, NULL, 'qb_ar_2', 1, '2026-05-02T10:00:00Z'),
            (3, 'Óscar Local', NULL, NULL, NULL, 1, '2026-05-03T10:00:00Z'),
            (4, 'TrackOnly Tidal', NULL, NULL, NULL, 1, '2026-05-04T10:00:00Z'),
            (5, 'AlbumOnly Qobuz', NULL, NULL, NULL, 1, '2026-05-05T10:00:00Z'),
            (6, 'Not Favorite Artist', 'sp_ar_6', NULL, NULL, 0, NULL);

        INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, favorited_at) VALUES
            (1, 1, 'artist', 'sp_ar_1', 'Étoile', '2026-05-01T10:00:00Z'),
            (3, 3, 'artist', 'td_ar_1', 'Étoile', '2026-05-01T10:00:00Z'),
            (2, 2, 'artist', 'qb_ar_2', 'etoile', '2026-05-02T10:00:00Z');
        INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only) VALUES
            ('artist', 3, 1, 1);

        -- Albums: regular, stub, accented, apple_music title+artist origin, local, non-fav
        INSERT INTO albums (id, title, spotify_id, tidal_id, qobuz_id, cover_art_url, total_tracks, is_favorite, favorite_at, is_stub) VALUES
            (10, 'Café Músicä', 'sp_al_10', 'td_al_10', NULL, 'https://img/10.jpg', 12, 1, '2026-05-10T10:00:00Z', 0),
            (11, 'Cafe Stub', NULL, 'td_al_11', NULL, 'https://img/11.jpg', 8, 1, '2026-05-11T10:00:00Z', 1),
            (12, 'Local Sessions', NULL, NULL, NULL, NULL, 4, 1, '2026-05-12T10:00:00Z', 0),
            (13, 'Qobuz Via Track', NULL, NULL, NULL, 'https://img/13.jpg', 6, 1, '2026-05-13T10:00:00Z', 0),
            (14, 'Apple Café Album', NULL, NULL, NULL, 'https://img/14.jpg', 5, 1, '2026-05-14T10:00:00Z', 0),
            (15, 'NonFav Album', 'sp_al_15', NULL, NULL, NULL, 10, 0, NULL, 0);

        INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
            (10, 1, 1),
            (11, 2, 1),
            (12, 3, 1),
            (13, 5, 1),
            (14, 1, 1);

        INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, artist_name, favorited_at) VALUES
            (1, 1, 'album', 'sp_al_10', 'Café Músicä', 'Étoile', '2026-05-10T10:00:00Z'),
            (3, 3, 'album', 'td_al_10', 'Café Músicä', 'Étoile', '2026-05-10T10:00:00Z'),
            (4, 4, 'album', 'am_al_14', 'Apple Café Album', 'Étoile', '2026-05-14T10:00:00Z');
        INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only) VALUES
            ('album', 12, 1, 1);

        -- Tracks: tie-breaking on folded title & artist, merged, quarantined, local override, multi-service
        INSERT INTO tracks (id, title, album_id, duration_ms, explicit, is_favorite, favorite_at) VALUES
            (101, 'Café del Mar', 10, 240000, 1, 1, '2026-06-01T10:00:00Z'),
            (102, 'Cafe del Mar', 10, 210000, 0, 1, '2026-06-05T10:00:00Z'),
            (103, 'Alpha Song', 12, 180000, 0, 1, '2026-06-02T10:00:00Z'),
            (104, 'Beta Tidal+Local', 10, 195000, 1, 1, '2026-06-03T10:00:00Z'),
            (105, 'Qobuz Album Track', 13, 220000, 0, 1, '2026-06-04T10:00:00Z'),
            (106, 'Merged Hidden Café', 10, 200000, 0, 1, '2026-06-06T10:00:00Z'),
            (107, 'Quarantined Hidden', 10, 200000, 0, 1, '2026-06-07T10:00:00Z'),
            (108, 'Quarantined Kept By Override', 12, 205000, 0, 1, '2026-06-08T10:00:00Z'),
            (109, 'Apple Track', 14, 190000, 0, 1, '2026-06-09T10:00:00Z'),
            (110, 'Not Favorite Track', 10, 150000, 0, 0, NULL);

        INSERT INTO track_artists (track_id, artist_id, role) VALUES
            (101, 1, 'primary'),
            (102, 2, 'primary'),
            (103, 3, 'primary'),
            (104, 4, 'primary'),
            (105, 5, 'primary'),
            (106, 1, 'primary'),
            (107, 1, 'primary'),
            (108, 3, 'primary'),
            (109, 1, 'primary'),
            (110, 1, 'primary');

        INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES
            (101, 1, 'sp_tr_101'),
            (101, 3, 'td_tr_101'),
            (102, 1, 'sp_tr_102'),
            (103, 9, 'loc_tr_103'),
            (104, 9, 'loc_tr_104'),
            (104, 3, 'td_tr_104'),
            (105, 2, 'qb_tr_105'),
            (106, 1, 'sp_tr_106'),
            (107, 3, 'td_tr_107'),
            (109, 4, 'am_tr_109'),
            (110, 1, 'sp_tr_110');

        INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, favorited_at) VALUES
            (1, 1, 'track', 'sp_tr_101', 'Café del Mar', '2026-06-01T10:00:00Z'),
            (3, 3, 'track', 'td_tr_101', 'Café del Mar', '2026-06-01T10:00:00Z'),
            (1, 1, 'track', 'sp_tr_102', 'Cafe del Mar', '2026-06-05T10:00:00Z'),
            (3, 3, 'track', 'td_tr_104', 'Beta Tidal+Local', '2026-06-03T10:00:00Z'),
            (2, 2, 'track', 'qb_tr_105', 'Qobuz Album Track', '2026-06-04T10:00:00Z'),
            (4, 4, 'track', 'am_tr_109', 'Apple Track', '2026-06-09T10:00:00Z');

        INSERT INTO track_merges (source_track_id, target_track_id, reason, evidence_json, status) VALUES
            (106, 101, 'isrc', '{}', 'applied');

        INSERT INTO library_memberships (id, track_id, account_id, collection_type) VALUES
            (501, 107, 3, 'favorite'),
            (502, 108, 3, 'favorite');

        INSERT INTO sync_quarantine (membership_id) VALUES
            (501),
            (502);

        INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only) VALUES
            ('track', 103, 1, 1),
            ('track', 108, 1, 1);
        "#,
    )
    .execute(&db)
    .await
    .expect("seed rich db");

    db
}

#[tokio::test]
async fn counts_and_search_match_full_scan_reference_across_filters_accents_stubs_and_sorts() {
    let db = seed_rich_db().await;

    let services: &[Option<&str>] = &[
        None,
        Some("all"),
        Some("local"),
        Some("spotify"),
        Some("tidal"),
        Some("qobuz"),
        Some("apple_music"),
    ];
    let searches: &[Option<&str>] = &[
        None,
        Some(""),
        Some("   "),
        Some("cafe"),
        Some("CAFÉ"),
        Some("etoile"),
        Some("música"),
        Some("nonexistent"),
    ];

    for &svc in services {
        let svc_opt = svc.map(str::to_string);
        let all_tracks_ref = perform_get_favorites_tracks(&db, svc_opt.clone(), None, Some(-1))
            .await
            .unwrap();
        let all_artists_ref = perform_get_favorites_artists(&db, svc_opt.clone(), None, Some(-1))
            .await
            .unwrap();

        for include_stubs in [false, true] {
            let all_albums_ref = perform_get_favorites_albums_with_options(
                &db,
                svc_opt.clone(),
                None,
                Some(-1),
                include_stubs,
            )
            .await
            .unwrap();

            for &search in searches {
                let search_opt = search.map(str::to_string);
                let base_filter = FavoritesFilter {
                    search: search_opt.clone(),
                    sort: None,
                };

                let expected_counts = FavoritesCounts {
                    tracks: ref_narrow_tracks(all_tracks_ref.clone(), &base_filter).len() as i64,
                    albums: ref_narrow_albums(all_albums_ref.clone(), &base_filter).len() as i64,
                    artists: ref_narrow_artists(all_artists_ref.clone(), &base_filter).len() as i64,
                };
                let actual_counts = perform_get_favorites_counts(
                    &db,
                    svc_opt.clone(),
                    search_opt.clone(),
                    include_stubs,
                )
                .await
                .unwrap();
                assert_eq!(
                    actual_counts, expected_counts,
                    "counts mismatch for service={svc:?}, search={search:?}, include_stubs={include_stubs}"
                );

                // Albums & artists paged parity
                for (offset, limit) in [(Some(0), Some(2)), (Some(2), Some(2)), (Some(20), Some(5))]
                {
                    let expected_albums = ref_page(
                        ref_narrow_albums(all_albums_ref.clone(), &base_filter),
                        offset,
                        limit,
                    );
                    let actual_albums = perform_search_favorites_albums(
                        &db,
                        svc_opt.clone(),
                        offset,
                        limit,
                        include_stubs,
                        &base_filter,
                    )
                    .await
                    .unwrap();
                    assert_eq!(
                        actual_albums.iter().map(album_snapshot).collect::<Vec<_>>(),
                        expected_albums
                            .iter()
                            .map(album_snapshot)
                            .collect::<Vec<_>>(),
                        "albums mismatch for service={svc:?}, search={search:?}, include_stubs={include_stubs}, offset={offset:?}, limit={limit:?}"
                    );

                    if !include_stubs {
                        let expected_artists = ref_page(
                            ref_narrow_artists(all_artists_ref.clone(), &base_filter),
                            offset,
                            limit,
                        );
                        let actual_artists = perform_search_favorites_artists(
                            &db,
                            svc_opt.clone(),
                            offset,
                            limit,
                            &base_filter,
                        )
                        .await
                        .unwrap();
                        assert_eq!(
                            actual_artists
                                .iter()
                                .map(artist_snapshot)
                                .collect::<Vec<_>>(),
                            expected_artists
                                .iter()
                                .map(artist_snapshot)
                                .collect::<Vec<_>>(),
                            "artists mismatch for service={svc:?}, search={search:?}, offset={offset:?}, limit={limit:?}"
                        );
                    }
                }

                // Tracks paged parity across all sorts (including tie-breaking!)
                if !include_stubs {
                    for sort in [None, Some("title"), Some("artist")] {
                        let track_filter = FavoritesFilter {
                            search: search_opt.clone(),
                            sort: sort.map(str::to_string),
                        };
                        for (offset, limit) in
                            [(Some(0), Some(2)), (Some(2), Some(3)), (Some(20), Some(5))]
                        {
                            let expected_tracks = ref_page(
                                ref_narrow_tracks(all_tracks_ref.clone(), &track_filter),
                                offset,
                                limit,
                            );
                            let actual_tracks = perform_search_favorites_tracks(
                                &db,
                                svc_opt.clone(),
                                offset,
                                limit,
                                &track_filter,
                            )
                            .await
                            .unwrap();
                            assert_eq!(
                                actual_tracks
                                    .iter()
                                    .map(track_snapshot)
                                    .collect::<Vec<_>>(),
                                expected_tracks
                                    .iter()
                                    .map(track_snapshot)
                                    .collect::<Vec<_>>(),
                                "tracks mismatch for service={svc:?}, search={search:?}, sort={sort:?}, offset={offset:?}, limit={limit:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[tokio::test]
async fn counts_skip_favorite_origins_and_paged_search_only_enriches_selected_page() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    sqlx::query(
        "INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires'); \
         INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (3, 3, 'Tidal', 'td@example.com', 1);",
    )
    .execute(&db)
    .await
    .unwrap();

    for i in 1..=10i64 {
        sqlx::query(
            "INSERT INTO artists (id, name, tidal_id, is_favorite, favorite_at) VALUES (?, ?, ?, 1, ?)",
        )
        .bind(i)
        .bind(format!("Café Artist {:02}", 20 - i))
        .bind(format!("td_ar_{i}"))
        .bind(format!("2026-01-{:02}T00:00:00Z", i))
        .execute(&db)
        .await
        .unwrap();
    }

    for i in 1..=12i64 {
        sqlx::query(
            "INSERT INTO albums (id, title, tidal_id, is_favorite, favorite_at, is_stub) VALUES (?, ?, ?, 1, ?, 0)",
        )
        .bind(i)
        .bind(format!("Café Album {:02}", 30 - i))
        .bind(format!("td_al_{i}"))
        .bind(format!("2026-02-{:02}T00:00:00Z", i))
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
            .bind(i)
            .bind(((i - 1) % 10) + 1)
            .execute(&db)
            .await
            .unwrap();
    }

    for i in 1..=30i64 {
        sqlx::query(
            "INSERT INTO tracks (id, title, album_id, is_favorite, favorite_at) VALUES (?, ?, ?, 1, ?)",
        )
        .bind(i)
        .bind(format!("Café Track {:02}", 50 - i))
        .bind(((i - 1) % 12) + 1)
        .bind(format!("2026-03-{:02}T00:00:00Z", (i % 28) + 1))
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(i)
        .bind(((i - 1) % 10) + 1)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 3, ?)",
        )
        .bind(i)
        .bind(format!("td_tr_{i}"))
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title) VALUES (3, 3, 'track', ?, ?)",
        )
        .bind(format!("td_tr_{i}"))
        .bind(format!("Café Track {:02}", 50 - i))
        .execute(&db)
        .await
        .unwrap();
    }

    // 1. Plain counts must NOT invoke favorite_origins
    let (plain_counts, plain_calls) =
        record_favorite_origins_calls(perform_get_favorites_counts(&db, None, None, false)).await;
    assert_eq!(
        plain_counts.unwrap(),
        FavoritesCounts {
            tracks: 30,
            albums: 12,
            artists: 10,
        }
    );
    assert!(
        plain_calls.is_empty(),
        "plain perform_get_favorites_counts must not invoke favorite_origins, got: {plain_calls:?}"
    );

    // 2. Searched counts must NOT invoke favorite_origins
    let (search_counts, search_calls) =
        record_favorite_origins_calls(perform_get_favorites_counts(
            &db,
            Some("tidal".to_string()),
            Some("cafe".to_string()),
            false,
        ))
        .await;
    assert_eq!(
        search_counts.unwrap(),
        FavoritesCounts {
            tracks: 30,
            albums: 12,
            artists: 10,
        }
    );
    assert!(
        search_calls.is_empty(),
        "searched perform_get_favorites_counts must not invoke favorite_origins, got: {search_calls:?}"
    );

    // 3. Searched tracks page must pass only <= limit page IDs to favorite_origins
    let search_filter = FavoritesFilter {
        search: Some("cafe".to_string()),
        sort: None,
    };
    let (tracks_res, track_calls) = record_favorite_origins_calls(perform_search_favorites_tracks(
        &db,
        None,
        Some(2),
        Some(5),
        &search_filter,
    ))
    .await;
    let tracks = tracks_res.unwrap();
    assert_eq!(tracks.len(), 5);
    assert_eq!(track_calls.len(), 1);
    assert_eq!(track_calls[0].entity_type, "track");
    assert_eq!(
        track_calls[0].ids,
        tracks.iter().map(|t| t.id).collect::<Vec<_>>()
    );
    assert!(tracks
        .iter()
        .all(|t| t.favorite_services == vec!["tidal".to_string()]));

    // 4. Sorted tracks page (title & artist) must pass only <= limit page IDs
    for sort in ["title", "artist"] {
        let sort_filter = FavoritesFilter {
            search: None,
            sort: Some(sort.to_string()),
        };
        let (sorted_res, sorted_calls) = record_favorite_origins_calls(
            perform_search_favorites_tracks(&db, None, Some(3), Some(6), &sort_filter),
        )
        .await;
        let sorted = sorted_res.unwrap();
        assert_eq!(sorted.len(), 6);
        assert_eq!(sorted_calls.len(), 1);
        assert_eq!(sorted_calls[0].ids.len(), 6);
        assert_eq!(
            sorted_calls[0].ids,
            sorted.iter().map(|t| t.id).collect::<Vec<_>>()
        );
    }

    // 5. Empty search page must NOT invoke favorite_origins
    let empty_filter = FavoritesFilter {
        search: Some("definitely_not_found".to_string()),
        sort: Some("title".to_string()),
    };
    let (empty_res, empty_calls) = record_favorite_origins_calls(perform_search_favorites_tracks(
        &db,
        None,
        Some(0),
        Some(10),
        &empty_filter,
    ))
    .await;
    assert!(empty_res.unwrap().is_empty());
    assert!(empty_calls.is_empty());

    // 6. Searched albums & artists pages must pass only <= limit page IDs
    let (albums_res, album_calls) = record_favorite_origins_calls(perform_search_favorites_albums(
        &db,
        None,
        Some(1),
        Some(3),
        false,
        &search_filter,
    ))
    .await;
    let albums = albums_res.unwrap();
    assert_eq!(albums.len(), 3);
    assert_eq!(album_calls.len(), 1);
    assert_eq!(album_calls[0].entity_type, "album");
    assert_eq!(
        album_calls[0].ids,
        albums.iter().map(|a| a.id).collect::<Vec<_>>()
    );

    let (artists_res, artist_calls) = record_favorite_origins_calls(
        perform_search_favorites_artists(&db, None, Some(1), Some(3), &search_filter),
    )
    .await;
    let artists = artists_res.unwrap();
    assert_eq!(artists.len(), 3);
    assert_eq!(artist_calls.len(), 1);
    assert_eq!(artist_calls[0].entity_type, "artist");
    assert_eq!(
        artist_calls[0].ids,
        artists.iter().map(|a| a.id).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn favorite_origins_chunks_large_id_lists_without_hitting_sqlite_limits() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    sqlx::query(
        "INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (3, 'tidal', 1, 'hires'); \
         INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (3, 3, 'Tidal', 'td@example.com', 1);",
    )
    .execute(&db)
    .await
    .unwrap();

    const TOTAL: i64 = 1_250;
    let mut tx = db.begin().await.unwrap();
    for id in 1..=TOTAL {
        sqlx::query("INSERT INTO tracks (id, title, is_favorite) VALUES (?, ?, 1)")
            .bind(id)
            .bind(format!("Chunk Track {id}"))
            .execute(&mut *tx)
            .await
            .unwrap();
        if matches!(id, 1 | 500 | 501 | 1000 | 1001 | 1250) {
            let sid = format!("td_chunk_{id}");
            sqlx::query(
                "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 3, ?)",
            )
            .bind(id)
            .bind(&sid)
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title) VALUES (3, 3, 'track', ?, 't')",
            )
            .bind(&sid)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        if matches!(id, 2 | 501 | 1250) {
            sqlx::query(
                "INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only) VALUES ('track', ?, 1, 1)",
            )
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
    }
    tx.commit().await.unwrap();

    // Include duplicate IDs to verify deduplication across chunks
    let mut ids: Vec<i64> = (1..=TOTAL).collect();
    ids.extend([1, 500, 501, 1250]);

    let origins = favorite_origins_for_test(&db, "track", &ids)
        .await
        .expect("chunked favorite_origins should succeed for 1,250+ IDs");

    for boundary_id in [1, 500, 501, 1000, 1001, 1250] {
        let (svcs, _) = origins
            .get(&boundary_id)
            .unwrap_or_else(|| panic!("missing origin for id {boundary_id}"));
        assert_eq!(svcs, &vec!["tidal".to_string()]);
    }
    assert_eq!(origins.get(&2), Some(&(Vec::new(), true)));
    assert_eq!(origins.get(&501), Some(&(vec!["tidal".to_string()], true)));
    assert_eq!(origins.get(&1250), Some(&(vec!["tidal".to_string()], true)));
    assert_eq!(origins.get(&500), Some(&(vec!["tidal".to_string()], false)));
}

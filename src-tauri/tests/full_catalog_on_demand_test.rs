//! Álbum y discografía completos bajo pedido (2026-12-25): la lista del
//! servicio se cachea, lo propio se relee siempre y «Add» deja la pista o el
//! álbum en la biblioteca sin sincronizar. Proveedor falso y BD `:memory:`.

use std::sync::{Arc, Mutex};

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::full_album::{
    build_full_album_tracklist, export_reference_list, perform_add_missing_album_tracks,
    AlbumCache, AlbumTrackRef, FullAlbumTracklist,
};
use syncify_tauri_lib::commands::full_artist::{
    build_artist_discography, perform_add_missing_artist_album, ArtistCache,
};
use syncify_tauri_lib::services::album_editions::{save_preference, EditionPreference};
use syncify_tauri_lib::services::catalog_search::{
    CatalogAlbum, CatalogAlbumTrack, CatalogArtist, CatalogPage, CatalogPageRequest,
    CatalogSearchError, CatalogSearchFuture, CatalogSearchGateway, CatalogSearchProvider,
    CatalogTrack,
};

#[derive(Default)]
struct FakeState {
    albums: Vec<CatalogAlbum>,
    tracks: Vec<(String, Vec<CatalogAlbumTrack>)>,
    offline: bool,
    /// Siempre quedan más resultados.
    endless: bool,
    searches: usize,
}

#[derive(Clone)]
struct FakeQobuz(Arc<Mutex<FakeState>>, &'static str);

impl FakeQobuz {
    fn named(service: &'static str) -> Self {
        Self(Arc::default(), service)
    }
}

impl CatalogSearchProvider for FakeQobuz {
    fn service_name(&self) -> &'static str {
        self.1
    }

    fn search_tracks<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>> {
        Box::pin(async move { Ok(page_of(Vec::new(), page)) })
    }

    fn search_albums<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>> {
        Box::pin(async move {
            let mut state = self.0.lock().unwrap();
            state.searches += 1;
            if state.offline {
                return Err(CatalogSearchError::permanent("offline"));
            }
            let mut found = page_of(state.albums.clone(), page);
            if state.endless {
                found.total = Some(100_000);
            }
            Ok(found)
        })
    }

    fn search_artists<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>> {
        Box::pin(async move { Ok(page_of(Vec::new(), page)) })
    }

    fn album_tracks<'a>(
        &'a self,
        _account_id: Option<i64>,
        album_id: &'a str,
    ) -> CatalogSearchFuture<'a, Vec<CatalogAlbumTrack>> {
        Box::pin(async move {
            let state = self.0.lock().unwrap();
            Ok(state
                .tracks
                .iter()
                .find(|(id, _)| id == album_id)
                .map(|(_, tracks)| tracks.clone())
                .unwrap_or_default())
        })
    }
}

fn page_of<T>(items: Vec<T>, page: CatalogPageRequest) -> CatalogPage<T> {
    CatalogPage {
        total: Some(items.len() as u64),
        items,
        offset: page.offset,
        limit: page.limit,
    }
}

fn release(id: &str, title: &str, tracks: i64, explicit: bool) -> CatalogAlbum {
    CatalogAlbum {
        id: id.into(),
        title: title.into(),
        artist: Some("Band".into()),
        track_count: Some(tracks),
        // 2001-06-01
        released_at: Some(991_353_600),
        cover_url: None,
        upc: None,
        explicit: Some(explicit),
    }
}

fn song(id: &str, title: &str, isrc: &str, n: i32, explicit: bool) -> CatalogAlbumTrack {
    CatalogAlbumTrack {
        id: id.into(),
        title: title.into(),
        artist: "Band".into(),
        isrc: Some(isrc.into()),
        duration_ms: 200_000,
        track_number: Some(n),
        disc_number: Some(1),
        explicit: Some(explicit),
    }
}

struct Fixture {
    db: SqlitePool,
    gateway: CatalogSearchGateway,
    provider: FakeQobuz,
    albums: AlbumCache,
    artists: ArtistCache,
    artist: i64,
    album: i64,
}

/// Biblioteca con «Album» (2001) de «Band», que tiene solo la pista «One», y un
/// proveedor con la edición de tres pistas.
async fn fixture() -> Fixture {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool_with_foreign_keys().await;
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email, is_active, state) \
         SELECT 1, id, 'a', 'a@test.invalid', 1, 'enabled' FROM services WHERE name = 'qobuz'",
    )
    .execute(&db)
    .await
    .unwrap();
    let artist: i64 = sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Band') RETURNING id")
        .fetch_one(&db)
        .await
        .unwrap();
    let album = own_album(&db, artist, "Album", "2001-06-01").await;
    own_track(&db, artist, album, "One", "USAAA0000001").await;

    let provider = FakeQobuz::named("qobuz");
    {
        let mut state = provider.0.lock().unwrap();
        state.albums = vec![release("q-album", "Album", 3, false)];
        state.tracks = vec![(
            "q-album".into(),
            vec![
                song("q1", "One", "USAAA0000001", 1, false),
                song("q2", "Two", "USAAA0000002", 2, true),
                song("q3", "Three", "USAAA0000003", 3, false),
            ],
        )];
    }
    let mut gateway = CatalogSearchGateway::without_providers(db.clone());
    gateway.register_provider(Arc::new(provider.clone()));
    Fixture {
        db,
        gateway,
        provider,
        albums: AlbumCache::default(),
        artists: ArtistCache::default(),
        artist,
        album,
    }
}

async fn own_album(db: &SqlitePool, artist: i64, title: &str, date: &str) -> i64 {
    let album: i64 =
        sqlx::query_scalar("INSERT INTO albums (title, release_date) VALUES (?, ?) RETURNING id")
            .bind(title)
            .bind(date)
            .fetch_one(db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(album)
        .bind(artist)
        .execute(db)
        .await
        .unwrap();
    album
}

async fn own_track(db: &SqlitePool, artist: i64, album: i64, title: &str, isrc: &str) -> i64 {
    let track: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, isrc, duration_ms, track_number) \
         VALUES (?, ?, ?, 200000, 1) RETURNING id",
    )
    .bind(title)
    .bind(album)
    .bind(isrc)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id) VALUES (?, ?)")
        .bind(track)
        .bind(artist)
        .execute(db)
        .await
        .unwrap();
    track
}

async fn tracklist(f: &Fixture, force: bool) -> FullAlbumTracklist {
    build_full_album_tracklist(&f.db, &f.gateway, &f.albums, f.album, force)
        .await
        .unwrap()
}

fn wanted(id: &str) -> AlbumTrackRef {
    AlbumTrackRef {
        service: "qobuz".into(),
        service_track_id: id.into(),
    }
}

async fn count(db: &SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(db).await.unwrap()
}

fn searches(f: &Fixture) -> usize {
    f.provider.0.lock().unwrap().searches
}

#[tokio::test]
async fn the_cache_answers_until_a_forced_refresh() {
    let f = fixture().await;
    assert_eq!(tracklist(&f, false).await.tracks.len(), 3);
    f.provider.0.lock().unwrap().offline = true;

    let cached = tracklist(&f, false).await;
    assert_eq!(cached.error, None);
    assert_eq!(cached.tracks.len(), 3);
    assert_eq!(searches(&f), 1);

    let forced = tracklist(&f, true).await;
    assert_eq!(searches(&f), 2);
    assert_eq!(forced.error.as_deref(), Some("qobuz: offline"));
    assert_eq!(forced.tracks.len(), 1, "own tracks stay when offline");
}

#[tokio::test]
async fn an_explicit_library_never_moves_to_the_clean_edition() {
    let f = fixture().await;
    sqlx::query("UPDATE tracks SET explicit = 1")
        .execute(&f.db)
        .await
        .unwrap();
    {
        let mut state = f.provider.0.lock().unwrap();
        state.albums = vec![
            release("clean", "Album (Deluxe)", 9, false),
            release("q-album", "Album", 3, true),
        ];
    }
    let list = tracklist(&f, false).await;
    assert_eq!(list.service_album_id.as_deref(), Some("q-album"));
}

#[tokio::test]
async fn adding_one_track_lights_it_up_from_the_same_cached_list() {
    let f = fixture().await;
    let report =
        perform_add_missing_album_tracks(&f.db, &f.gateway, &f.albums, f.album, &[wanted("q2")])
            .await
            .unwrap();
    assert_eq!(
        (report.added, report.skipped, report.failed.len()),
        (1, 0, 0)
    );

    let list = tracklist(&f, false).await;
    assert_eq!(searches(&f), 1, "no second lookup, no sync");
    let two = &list.tracks[1];
    assert_eq!(two.library_album_id, Some(f.album));
    let id = two.library_track_id.expect("owned now");

    let (explicit, album, source): (i64, i64, String) = sqlx::query_as(
        "SELECT t.explicit, t.album_id, ts.service_track_id FROM tracks t \
         JOIN track_sources ts ON ts.track_id = t.id WHERE t.id = ?",
    )
    .bind(id)
    .fetch_one(&f.db)
    .await
    .unwrap();
    assert_eq!((explicit, album, source.as_str()), (1, f.album, "q2"));
    let memberships: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM library_memberships WHERE track_id = ? AND account_id = 1",
    )
    .bind(id)
    .fetch_one(&f.db)
    .await
    .unwrap();
    assert_eq!(memberships, 1);
}

#[tokio::test]
async fn add_all_reports_partial_failure_and_is_idempotent() {
    let f = fixture().await;
    sqlx::query(
        "CREATE TEMP TRIGGER reject_three BEFORE INSERT ON tracks WHEN NEW.title = 'Three' \
         BEGIN SELECT RAISE(ABORT, 'disk full'); END",
    )
    .execute(&f.db)
    .await
    .unwrap();
    let all = [wanted("q1"), wanted("q2"), wanted("q3"), wanted("gone")];
    let report = perform_add_missing_album_tracks(&f.db, &f.gateway, &f.albums, f.album, &all)
        .await
        .unwrap();
    assert_eq!((report.added, report.skipped), (1, 1));
    let failed: Vec<&str> = report.failed.iter().map(|x| x.title.as_str()).collect();
    assert_eq!(failed, ["Three", "gone"]);
    assert!(report.failed[0].reason.contains("disk full"));

    let again =
        perform_add_missing_album_tracks(&f.db, &f.gateway, &f.albums, f.album, &[wanted("q2")])
            .await
            .unwrap();
    assert_eq!((again.added, again.skipped), (0, 1));
    assert_eq!(count(&f.db, "SELECT COUNT(*) FROM tracks").await, 2);
}

#[tokio::test]
async fn a_recording_owned_elsewhere_is_linked_not_duplicated() {
    let f = fixture().await;
    let single = own_album(&f.db, f.artist, "Two Single", "2000-01-01").await;
    let track = own_track(&f.db, f.artist, single, "Two", "USAAA0000002").await;

    let report =
        perform_add_missing_album_tracks(&f.db, &f.gateway, &f.albums, f.album, &[wanted("q2")])
            .await
            .unwrap();
    assert_eq!(report.added, 1);
    assert_eq!(count(&f.db, "SELECT COUNT(*) FROM tracks").await, 2);
    assert_eq!(
        tracklist(&f, false).await.tracks[1].library_track_id,
        Some(track)
    );
}

#[tokio::test]
async fn discography_matches_by_upc_provider_id_and_title_year() {
    let f = fixture().await;
    let by_upc = own_album(&f.db, f.artist, "Renamed Here", "1990-01-01").await;
    sqlx::query("UPDATE albums SET upc = '00123' WHERE id = ?")
        .bind(by_upc)
        .execute(&f.db)
        .await
        .unwrap();
    let by_id = own_album(&f.db, f.artist, "Other Name", "1991-01-01").await;
    sqlx::query("UPDATE albums SET qobuz_id = 'q-known' WHERE id = ?")
        .bind(by_id)
        .execute(&f.db)
        .await
        .unwrap();
    let mut upc = release("q-upc", "Upc Record", 8, false);
    upc.upc = Some("123".into());
    let mut stranger = release("q-x", "Stranger", 8, false);
    stranger.artist = Some("Band of Others".into());
    f.provider.0.lock().unwrap().albums = vec![
        release("q-album", "Album (Deluxe)", 12, false),
        upc,
        release("q-known", "Known Record", 8, false),
        release("q-new", "New Record", 8, false),
        release("q-new-dlx", "New Record (Deluxe)", 11, false),
        stranger,
    ];

    let found = build_artist_discography(&f.db, &f.gateway, &f.artists, f.artist, false)
        .await
        .unwrap();
    assert_eq!(found.error, None);
    let ids: Vec<&str> = found
        .releases
        .iter()
        .map(|r| r.service_album_id.as_str())
        .collect();
    assert_eq!(ids, ["q-new-dlx"], "one card, the most complete edition");
}

#[tokio::test]
async fn discography_cache_refresh_and_offline_error() {
    let f = fixture().await;
    let ask = |force| build_artist_discography(&f.db, &f.gateway, &f.artists, f.artist, force);
    ask(false).await.unwrap();
    f.provider.0.lock().unwrap().offline = true;
    assert_eq!(ask(false).await.unwrap().error, None);
    assert_eq!(searches(&f), 1);

    let forced = ask(true).await.unwrap();
    assert_eq!(forced.error.as_deref(), Some("qobuz: offline"));
    assert!(forced.releases.is_empty());
}

#[tokio::test]
async fn adding_a_release_creates_one_stub_whose_tracklist_loads() {
    let mut f = fixture().await;
    {
        let mut state = f.provider.0.lock().unwrap();
        let mut new = release("q-new", "New Record", 2, false);
        new.upc = Some("999".into());
        state.albums = vec![new];
        state.tracks = vec![(
            "q-new".into(),
            vec![song("n1", "Fresh", "USAAA0000009", 1, false)],
        )];
    }
    let add = |f: &Fixture| {
        let (db, artist) = (f.db.clone(), f.artist);
        let provider = f.provider.clone();
        async move {
            let mut gateway = CatalogSearchGateway::without_providers(db.clone());
            gateway.register_provider(Arc::new(provider));
            perform_add_missing_artist_album(
                &db,
                &gateway,
                &ArtistCache::default(),
                artist,
                "qobuz",
                "q-new",
            )
            .await
            .unwrap()
        }
    };
    let first = add(&f).await;
    let second = add(&f).await;
    assert!(first.created);
    assert!(!second.created);
    assert_eq!(second.album_id, first.album_id);

    let row: (String, String, String, i64, i64) = sqlx::query_as(
        "SELECT qobuz_id, upc, release_date, declared_total_tracks, is_stub FROM albums WHERE id = ?",
    )
    .bind(first.album_id)
    .fetch_one(&f.db)
    .await
    .unwrap();
    assert_eq!(
        row,
        ("q-new".into(), "999".into(), "2001-06-01".into(), 2, 1)
    );
    let found = build_artist_discography(&f.db, &f.gateway, &f.artists, f.artist, false)
        .await
        .unwrap();
    assert!(found.releases.is_empty(), "it is owned right away");

    f.album = first.album_id;
    let list = tracklist(&f, false).await;
    assert_eq!(list.tracks[0].title, "Fresh");
}

#[tokio::test]
async fn an_explicit_album_never_takes_tracks_from_a_clean_only_edition() {
    let f = fixture().await;
    sqlx::query("UPDATE tracks SET explicit = 1")
        .execute(&f.db)
        .await
        .unwrap();
    f.provider.0.lock().unwrap().tracks = vec![(
        "q-album".into(),
        vec![
            song("q1", "One", "USAAA0000001", 1, false),
            song("q2", "Two", "USAAA0000002", 2, false),
        ],
    )];

    let list = tracklist(&f, false).await;
    assert!(list.clean_only);
    assert_eq!(list.tracks.len(), 1);
    let refused =
        perform_add_missing_album_tracks(&f.db, &f.gateway, &f.albums, f.album, &[wanted("q2")])
            .await
            .unwrap_err();
    assert!(refused.contains("clean edition"), "{refused}");
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
        .fetch_one(&f.db)
        .await
        .unwrap();
    assert_eq!(total, 1);
}

#[tokio::test]
async fn a_service_version_is_kept_when_shown_and_added() {
    let f = fixture().await;
    f.provider.0.lock().unwrap().tracks = vec![(
        "q-album".into(),
        vec![song("q2", "Two (Live)", "USAAA0000002", 2, false)],
    )];
    let list = tracklist(&f, false).await;
    assert_eq!(list.tracks[0].title, "Two (Live)");
    let report =
        perform_add_missing_album_tracks(&f.db, &f.gateway, &f.albums, f.album, &[wanted("q2")])
            .await
            .unwrap();
    let title: String = sqlx::query_scalar("SELECT title FROM tracks WHERE id = ?")
        .bind(report.tracks[0].track_id)
        .fetch_one(&f.db)
        .await
        .unwrap();
    assert_eq!(title, "Two (Live)");
}

/// Un servicio conectado que falla: la lista parcial no se guarda; uno sin
/// cuenta no cuenta como fallo.
#[tokio::test]
async fn a_partial_answer_is_not_cached() {
    let mut f = fixture().await;
    let broken = FakeQobuz::named("tidal");
    broken.0.lock().unwrap().offline = true;
    f.gateway.register_provider(Arc::new(broken));
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email, is_active, state) \
         SELECT 2, id, 't', 't@test.invalid', 1, 'enabled' FROM services WHERE name = 'tidal'",
    )
    .execute(&f.db)
    .await
    .unwrap();

    tracklist(&f, false).await;
    tracklist(&f, false).await;
    assert_eq!(f.provider.0.lock().unwrap().searches, 2);
}

#[tokio::test]
async fn a_service_without_an_account_does_not_block_the_cache() {
    let mut f = fixture().await;
    f.gateway
        .register_provider(Arc::new(FakeQobuz::named("tidal")));

    tracklist(&f, false).await;
    tracklist(&f, false).await;
    assert_eq!(f.provider.0.lock().unwrap().searches, 1);
}

#[tokio::test]
async fn the_discography_says_when_the_result_cap_was_hit() {
    let f = fixture().await;
    let load = || build_artist_discography(&f.db, &f.gateway, &f.artists, f.artist, true);
    assert!(!load().await.unwrap().truncated);
    f.provider.0.lock().unwrap().endless = true;
    assert!(load().await.unwrap().truncated);
}

/// Con una edición base elegida, exportar numera con la lista de esa edición y
/// no con la más completa que enseña la vista (0167).
#[tokio::test]
async fn an_export_is_numbered_by_the_chosen_base_edition() {
    let f = fixture().await;
    let deluxe = own_album(&f.db, f.artist, "Album (Deluxe)", "2002-06-01").await;
    own_track(&f.db, f.artist, deluxe, "Four", "USAAA0000004").await;
    {
        let mut state = f.provider.0.lock().unwrap();
        state
            .albums
            .push(release("q-deluxe", "Album (Deluxe)", 4, false));
        let mut tracks = state.tracks[0].1.clone();
        tracks.push(song("q4", "Four", "USAAA0000004", 4, false));
        state.tracks.push(("q-deluxe".into(), tracks));
    }
    let base_cache = AlbumCache::default();
    let numbering = || async {
        let list = export_reference_list(&f.db, &f.gateway, &f.albums, &base_cache, f.album)
            .await
            .unwrap();
        (list.tracks.map(|t| t.len()), list.warning.is_some())
    };
    assert_eq!(
        numbering().await,
        (Some(4), false),
        "the view's most complete list"
    );

    save_preference(
        &f.db,
        f.album,
        &EditionPreference {
            mode: "mixed".into(),
            base_album_id: Some(f.album),
            export_layout: "unified".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        numbering().await,
        (Some(3), false),
        "the base edition's own list"
    );

    // El servicio deja de tener la base: numera la otra, y se avisa.
    f.provider.0.lock().unwrap().albums.remove(0);
    base_cache.remove(f.album);
    assert_eq!(numbering().await, (Some(4), true));
}

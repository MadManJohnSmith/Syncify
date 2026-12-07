//! P10b (#409): contrato de los comandos de búsqueda de catálogo.
//!
//! El gateway de #402 se prueba con un proveedor falso que sustituye a Qobuz
//! por el mismo `service_name`: ninguna prueba abre red. La BD es `:memory:`
//! recién migrada porque el gateway resuelve la cuenta preferida/activa en
//! `services` + `accounts`, igual que en producción.

use std::sync::Arc;

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::catalog_search_commands::{
    perform_catalog_album_tracks, perform_catalog_search,
};
use syncify_tauri_lib::services::catalog_search::{
    CatalogAlbum, CatalogArtist, CatalogPage, CatalogPageRequest, CatalogSearchError,
    CatalogSearchErrorKind, CatalogSearchFuture, CatalogSearchGateway, CatalogSearchProvider,
    CatalogTrack,
};

async fn test_db() -> SqlitePool {
    let pool = SqlitePool::connect("sqlite::memory:")
        .await
        .expect("in-memory pool");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("fresh migrations");
    pool
}

struct FakeQobuz {
    tracks: Result<CatalogPage<CatalogTrack>, CatalogSearchError>,
    albums: Result<CatalogPage<CatalogAlbum>, CatalogSearchError>,
    artists: Result<CatalogPage<CatalogArtist>, CatalogSearchError>,
}

impl CatalogSearchProvider for FakeQobuz {
    fn service_name(&self) -> &'static str {
        "qobuz"
    }

    fn search_tracks<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        _page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>> {
        Box::pin(async move { self.tracks.clone() })
    }

    fn search_albums<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        _page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>> {
        Box::pin(async move { self.albums.clone() })
    }

    fn search_artists<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        _page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>> {
        Box::pin(async move { self.artists.clone() })
    }
}

/// Un proveedor que no debe tocarse en las fichas: si la ficha vuelve a
/// despachar a todos los proveedores, el test revienta aquí.
struct PanicSpotify;

impl CatalogSearchProvider for PanicSpotify {
    fn service_name(&self) -> &'static str {
        "spotify"
    }

    fn search_tracks<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        _page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>> {
        Box::pin(async move { panic!("spotify must not be queried by a Qobuz album ficha") })
    }

    fn search_albums<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        _page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>> {
        Box::pin(async move { panic!("spotify must not be queried by a Qobuz album ficha") })
    }

    fn search_artists<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        _page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>> {
        Box::pin(async move { panic!("spotify must not be queried by a Qobuz album ficha") })
    }
}

struct FakeDeezer;

impl CatalogSearchProvider for FakeDeezer {
    fn service_name(&self) -> &'static str {
        "deezer"
    }

    fn supports_stream(&self) -> bool {
        false
    }

    fn supports_download(&self) -> bool {
        false
    }

    fn search_tracks<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        _page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogTrack>> {
        Box::pin(async move { Ok(page_of(vec![track("dz-1", Some("Discovery"))])) })
    }

    fn search_albums<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        _page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogAlbum>> {
        Box::pin(async move { Ok(page_of(vec![album("dz-alb-1", Some("Daft Punk"))])) })
    }

    fn search_artists<'a>(
        &'a self,
        _account_id: Option<i64>,
        _query: &'a str,
        _page: CatalogPageRequest,
    ) -> CatalogSearchFuture<'a, CatalogPage<CatalogArtist>> {
        Box::pin(async move { Ok(page_of(vec![artist("dz-art-1", "Daft Punk")])) })
    }
}

async fn gateway_with_fake(
    db: &SqlitePool,
    tracks: Result<CatalogPage<CatalogTrack>, CatalogSearchError>,
    albums: Result<CatalogPage<CatalogAlbum>, CatalogSearchError>,
    artists: Result<CatalogPage<CatalogArtist>, CatalogSearchError>,
) -> CatalogSearchGateway {
    let mut gateway = CatalogSearchGateway::without_providers(db.clone());
    gateway.register_provider(Arc::new(FakeQobuz {
        tracks,
        albums,
        artists,
    }));
    gateway
}

fn page_of<T>(items: Vec<T>) -> CatalogPage<T> {
    let len = items.len() as u64;
    CatalogPage {
        items,
        total: Some(len),
        offset: 0,
        limit: 20,
    }
}

fn track(id: &str, album: Option<&str>) -> CatalogTrack {
    CatalogTrack {
        id: id.to_string(),
        title: format!("Track {id}"),
        artist: "Daft Punk".to_string(),
        album: album.map(str::to_string),
        isrc: None,
        duration_ms: 200_000,
        bit_depth: Some(24),
        sample_rate: Some(96.0),
    }
}

fn album(id: &str, artist: Option<&str>) -> CatalogAlbum {
    CatalogAlbum {
        id: id.to_string(),
        title: format!("Album {id}"),
        artist: artist.map(str::to_string),
        track_count: Some(14),
        released_at: None,
        cover_url: None,
    }
}

fn artist(id: &str, name: &str) -> CatalogArtist {
    CatalogArtist {
        id: id.to_string(),
        name: name.to_string(),
        image_url: None,
        album_count: Some(8),
    }
}

#[tokio::test]
async fn partial_failures_stay_visible_and_do_not_hide_the_healthy_sections() {
    let db = test_db().await;
    let gateway = gateway_with_fake(
        &db,
        Ok(page_of(vec![track("1", Some("Discovery"))])),
        Err(CatalogSearchError::auth_expired("expired")),
        Ok(page_of(vec![artist("501", "Daft Punk")])),
    )
    .await;

    let response =
        perform_catalog_search(&db, &gateway, "daft punk", CatalogPageRequest::default())
            .await
            .expect("search response");

    assert_eq!(response.query, "daft punk");
    assert_eq!(response.providers.len(), 1);
    let qobuz = &response.providers[0];
    assert_eq!(qobuz.provider, "qobuz");
    assert!(
        qobuz.service_id.is_some_and(|id| id > 0),
        "el service_id alimenta la entrada efímera de la cola"
    );
    assert_eq!(
        qobuz.tracks.page.as_ref().map(|page| page.items.len()),
        Some(1),
        "el fallo de álbumes no oculta las pistas"
    );
    assert_eq!(
        qobuz.albums.error.as_ref().map(|error| error.kind),
        Some(CatalogSearchErrorKind::AuthExpired)
    );
    assert!(qobuz.albums.page.is_none());
    assert_eq!(
        qobuz.artists.page.as_ref().map(|page| page.items.len()),
        Some(1),
        "el fallo de álbumes no oculta los artistas"
    );
}

#[tokio::test]
async fn deezer_returns_the_three_kinds_but_reports_no_stream_or_download() {
    let db = test_db().await;
    let mut gateway = CatalogSearchGateway::without_providers(db.clone());
    gateway.register_provider(Arc::new(FakeDeezer));

    let response =
        perform_catalog_search(&db, &gateway, "daft punk", CatalogPageRequest::default())
            .await
            .expect("search response");

    let deezer = response.providers.first().expect("deezer entry");
    assert_eq!(deezer.provider, "deezer");
    assert!(
        deezer.service_id.is_some_and(|id| id > 0),
        "deezer tiene fila en services"
    );
    assert!(deezer.tracks.is_ok(), "pistas");
    assert!(deezer.albums.is_ok(), "álbumes");
    assert!(deezer.artists.is_ok(), "artistas");
    assert!(
        !deezer.supports_playback,
        "Deezer no entrega stream: la UI no debe ofrecer reproducir ni encolar"
    );
    assert!(
        !deezer.supports_download,
        "aunque la semilla marca deezer con supports_download = 1, el adaptador no tiene motor de descarga"
    );
}

#[tokio::test]
async fn album_tracks_filter_the_page_to_the_open_album() {
    let db = test_db().await;
    let gateway = gateway_with_fake(
        &db,
        Ok(page_of(vec![
            track("1", Some("Discovery")),
            track("2", Some("Homework")),
            track("3", Some("Discovery")),
            track("4", None),
        ])),
        Ok(page_of(Vec::new())),
        Ok(page_of(Vec::new())),
    )
    .await;

    let section = perform_catalog_album_tracks(&gateway, "qobuz", "Discovery", Some("Daft Punk"))
        .await
        .expect("album ficha");

    let page = section.page.expect("tracks");
    assert_eq!(page.items.len(), 2);
    assert!(page
        .items
        .iter()
        .all(|item| item.album.as_deref() == Some("Discovery")));
    assert_eq!(page.total, None, "la ficha no hereda el total textual");
}

#[tokio::test]
async fn album_tracks_only_dispatch_to_the_selected_provider() {
    let db = test_db().await;
    let mut gateway = CatalogSearchGateway::without_providers(db.clone());
    gateway.register_provider(Arc::new(FakeQobuz {
        tracks: Ok(page_of(vec![track("1", Some("Discovery"))])),
        albums: Ok(page_of(Vec::new())),
        artists: Ok(page_of(Vec::new())),
    }));
    gateway.register_provider(Arc::new(PanicSpotify));

    let section = perform_catalog_album_tracks(&gateway, "qobuz", "Discovery", None)
        .await
        .expect("album ficha");
    let page = section.page.expect("tracks");
    assert_eq!(page.items.len(), 1);
}

#[tokio::test]
async fn search_forwards_the_page_and_clamps_the_limit() {
    let db = test_db().await;
    let gateway = gateway_with_fake(
        &db,
        Ok(page_of(Vec::new())),
        Ok(page_of(Vec::new())),
        Ok(page_of(Vec::new())),
    )
    .await;

    let response = perform_catalog_search(
        &db,
        &gateway,
        "daft punk",
        CatalogPageRequest::new(40, 1_000),
    )
    .await
    .expect("search response");

    assert_eq!(response.page.offset, 40);
    assert_eq!(response.page.limit, 100, "el techo del gateway se respeta");
}

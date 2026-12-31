//! #873 — la migración registra cada colección con su `kind` y resuelve por
//! búsqueda remota lo que el espejo local no conoce.
//!
//! BD `:memory:` totalmente migrada, gateways y proveedor de playlists
//! falsos, sin red. Un job Spotify→Qobuz con las cuatro colecciones deja
//! ítems de los cuatro `kind`; un álbum y un artista ausentes del espejo se
//! resuelven con la búsqueda del destino; una playlist se crea con sus pistas
//! en el orden del origen.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;

use syncify_tauri_lib::commands::migration::{
    fetch_migration_source_albums, pick_remote_album_match, pick_remote_artist_match,
    resolve_standalone_job_playlists, resume_migration_job_with_gateway, run_album_collection,
    run_artist_collection, run_playlist_phase, run_track_collection, AlbumTransferGateway,
    ArtistTransferGateway, JobPlaylist, MigrationCounters, MigrationSourceAlbum,
    MigrationSourceArtist, MigrationSourceTrack, RemoteAlbumCandidate, RemoteArtistCandidate,
    StandalonePlaylistScope, TrackTransferGateway,
};
use syncify_tauri_lib::models::MigrationOptions;
use syncify_tauri_lib::services::migration_review::{TrackMatchGateway, TrackMatchOutcome};
use syncify_tauri_lib::services::playlist_migration::ExistingPlaylist;
use syncify_tauri_lib::sync::playlist_write::{
    FakePlaylistWriteProvider, PlaylistWriteCapabilities,
};
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;

async fn setup_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory database");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");
    pool
}

fn test_app(pool: SqlitePool) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app
}

fn options() -> MigrationOptions {
    MigrationOptions {
        match_threshold: 0.8,
        skip_unmatched: true,
        create_playlists: true,
        merge_existing: false,
        download_matched: false,
    }
}

/// Destino Qobuz falso: pistas por título, y un catálogo de álbumes y artistas
/// que responde a la «búsqueda remota» con la misma decisión que usa el motor
/// real. Cuenta las búsquedas para comprobar que el motor las hace.
struct FakeQobuz {
    track_matches: HashMap<String, String>,
    album_catalogue: Vec<RemoteAlbumCandidate>,
    artist_catalogue: Vec<RemoteArtistCandidate>,
    /// Títulos cuya búsqueda remota falla operativamente (no es «sin match»).
    album_search_errors: HashSet<String>,
    artist_search_errors: HashSet<String>,
    written: Mutex<Vec<String>>,
    searches: Mutex<u32>,
}

impl FakeQobuz {
    fn new() -> Self {
        Self {
            track_matches: HashMap::new(),
            album_catalogue: Vec::new(),
            artist_catalogue: Vec::new(),
            album_search_errors: HashSet::new(),
            artist_search_errors: HashSet::new(),
            written: Mutex::new(Vec::new()),
            searches: Mutex::new(0),
        }
    }

    fn written(&self) -> Vec<String> {
        self.written.lock().unwrap().clone()
    }

    fn searches(&self) -> u32 {
        *self.searches.lock().unwrap()
    }
}

impl TrackTransferGateway for FakeQobuz {
    async fn existing_tracks(&self) -> Result<HashSet<String>, String> {
        Ok(HashSet::new())
    }

    async fn match_track(
        &self,
        _isrc: Option<&str>,
        title: &str,
        _artist: &str,
    ) -> (f64, &'static str, Option<String>, Option<String>) {
        match self.track_matches.get(title) {
            Some(id) => (0.9, "metadata", Some(id.clone()), None),
            None => (0.0, "none", None, None),
        }
    }

    async fn write_track(&self, dest_track_id: &str) -> Result<(), String> {
        self.written.lock().unwrap().push(dest_track_id.to_string());
        Ok(())
    }
}

impl AlbumTransferGateway for FakeQobuz {
    async fn existing_albums(&self) -> Result<HashSet<String>, String> {
        Ok(HashSet::new())
    }

    async fn match_album(
        &self,
        album: &MigrationSourceAlbum,
    ) -> Result<Option<(String, f64, &'static str)>, String> {
        *self.searches.lock().unwrap() += 1;
        if self.album_search_errors.contains(&album.title) {
            return Err("qobuz album search unavailable".to_string());
        }
        Ok(pick_remote_album_match(album, &self.album_catalogue))
    }

    async fn write_album(&self, dest_album_id: &str) -> Result<(), String> {
        self.written.lock().unwrap().push(dest_album_id.to_string());
        Ok(())
    }
}

impl ArtistTransferGateway for FakeQobuz {
    async fn existing_artists(&self) -> Result<HashSet<String>, String> {
        Ok(HashSet::new())
    }

    async fn match_artist(
        &self,
        artist: &MigrationSourceArtist,
    ) -> Result<Option<(String, f64, &'static str)>, String> {
        *self.searches.lock().unwrap() += 1;
        if self.artist_search_errors.contains(&artist.name) {
            return Err("qobuz artist search unavailable".to_string());
        }
        Ok(pick_remote_artist_match(artist, &self.artist_catalogue))
    }

    async fn write_artist(&self, dest_artist_id: &str) -> Result<(), String> {
        self.written
            .lock()
            .unwrap()
            .push(dest_artist_id.to_string());
        Ok(())
    }
}

async fn seed_job(pool: &SqlitePool, job_id: &str, status: &str) {
    sqlx::query("INSERT OR IGNORE INTO services (id, name) VALUES (1, 'spotify'), (2, 'qobuz')")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO migration_jobs (id, source_service, destination_service, options, status, total_items)
         VALUES (?, 'spotify', 'qobuz', ?, ?, 0)",
    )
    .bind(job_id)
    .bind(serde_json::to_string(&options()).unwrap())
    .bind(status)
    .execute(pool)
    .await
    .unwrap();
}

fn source_track(external_id: &str, title: &str) -> MigrationSourceTrack {
    MigrationSourceTrack {
        external_id: external_id.to_string(),
        title: title.to_string(),
        artist: "Fixture Artist".to_string(),
        album: None,
        duration_ms: None,
        playlist_id: Some("sp-pl-1".to_string()),
        playlist_name: Some("Fixture Mix".to_string()),
    }
}

fn candidate_album(id: &str, title: &str, artist: &str) -> RemoteAlbumCandidate {
    RemoteAlbumCandidate {
        id: id.to_string(),
        title: title.to_string(),
        artist: artist.to_string(),
        upc: None,
        total_tracks: None,
    }
}

type ItemRow = (
    String,         // kind
    String,         // source_track_id
    String,         // status
    Option<String>, // match_method
    Option<String>, // destination_track_id
    Option<String>, // error_message
);

async fn job_items(pool: &SqlitePool, job_id: &str) -> Vec<ItemRow> {
    sqlx::query_as(
        "SELECT kind, source_track_id, status, match_method, destination_track_id, error_message
         FROM migration_items WHERE job_id = ? ORDER BY id",
    )
    .bind(job_id)
    .fetch_all(pool)
    .await
    .unwrap()
}

/// Spotify→Qobuz con las cuatro colecciones: el job deja ítems de los cuatro
/// `kind`, cada uno con su estado; el álbum y el artista que el espejo no
/// conoce se resuelven por búsqueda remota y la playlist se crea con sus
/// pistas en el orden del origen.
#[tokio::test]
async fn four_collections_leave_items_of_four_kinds() {
    let pool = setup_test_db().await;
    seed_job(&pool, "four-kinds", "running").await;
    let app = test_app(pool.clone());

    let mut gateway = FakeQobuz::new();
    gateway.track_matches = HashMap::from([
        ("First Song".to_string(), "qb-t1".to_string()),
        ("Second Song".to_string(), "qb-t2".to_string()),
    ]);
    gateway.album_catalogue = vec![
        candidate_album("qb-alb-deluxe", "Fixture Album (Deluxe)", "Fixture Artist"),
        candidate_album("qb-alb-1", "Fixture  Album", "fixture artist"),
    ];
    gateway.artist_catalogue = vec![RemoteArtistCandidate {
        id: "4242".to_string(),
        name: "Fixture Artist".to_string(),
    }];

    let tracks = vec![
        source_track("sp-t1", "First Song"),
        source_track("sp-t2", "Second Song"),
    ];
    let albums = vec![MigrationSourceAlbum {
        external_id: "sp-alb-1".to_string(),
        title: "Fixture Album".to_string(),
        artist: "Fixture Artist".to_string(),
        upc: None,
        total_tracks: None,
    }];
    let artists = vec![MigrationSourceArtist {
        external_id: "sp-art-1".to_string(),
        name: "Fixture Artist".to_string(),
    }];
    let total = (tracks.len() + albums.len() + artists.len()) as i64;
    let mut counters = MigrationCounters::default();
    let started = std::time::Instant::now();

    run_track_collection(
        &pool,
        app.handle(),
        "four-kinds",
        "qobuz",
        None,
        &tracks,
        &gateway,
        &options(),
        &mut counters,
        0,
        total,
        started,
    )
    .await
    .unwrap();
    run_album_collection(
        &pool,
        app.handle(),
        "four-kinds",
        "spotify",
        "qobuz",
        None,
        &albums,
        &gateway,
        &options(),
        &mut counters,
        2,
        total,
        started,
    )
    .await
    .unwrap();
    run_artist_collection(
        &pool,
        app.handle(),
        "four-kinds",
        "spotify",
        "qobuz",
        None,
        &artists,
        &gateway,
        &options(),
        &mut counters,
        3,
        total,
        started,
    )
    .await
    .unwrap();

    let provider = FakePlaylistWriteProvider::new();
    let recorded = run_playlist_phase(
        &pool,
        app.handle(),
        "four-kinds",
        "qobuz",
        None,
        &provider,
        Vec::new(),
        vec![JobPlaylist {
            source_id: "sp-pl-1".to_string(),
            name: "Fixture Mix".to_string(),
            dest_ids: vec!["qb-t2".to_string(), "qb-t1".to_string()],
        }],
        &options(),
        &mut counters,
        total,
        started,
    )
    .await;
    assert_eq!(recorded, 1, "one playlist item recorded");

    let items = job_items(&pool, "four-kinds").await;
    let kinds: Vec<&str> = items.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(kinds, vec!["track", "track", "album", "artist", "playlist"]);
    assert!(
        items.iter().all(|row| row.2 == "transferred"),
        "every collection item is transferred: {items:?}"
    );

    let album_item = &items[2];
    assert_eq!(
        album_item.3.as_deref(),
        Some("search"),
        "found by remote search"
    );
    assert_eq!(
        album_item.4.as_deref(),
        Some("qb-alb-1"),
        "the exact edition wins over the deluxe one"
    );
    let artist_item = &items[3];
    assert_eq!(artist_item.3.as_deref(), Some("search"));
    assert_eq!(artist_item.4.as_deref(), Some("4242"));
    assert_eq!(
        gateway.searches(),
        2,
        "one remote search per unmatched item"
    );

    let playlist_item = &items[4];
    assert_eq!(playlist_item.1, "sp-pl-1");
    assert_eq!(playlist_item.5, None);
    let remote_id = playlist_item.4.clone().expect("destination playlist id");
    let snapshot = provider.playlist(&remote_id).expect("playlist created");
    assert_eq!(snapshot.name, "Fixture Mix");
    let order: Vec<&str> = snapshot.items.iter().map(|i| i.track_id.as_str()).collect();
    assert_eq!(
        order,
        vec!["qb-t2", "qb-t1"],
        "tracks keep the source order"
    );

    assert_eq!(counters.completed, 5);
    assert_eq!(counters.failed, 0);
}

/// Un álbum cuya única coincidencia es otra edición no se fabrica: queda en el
/// camino de no-match (skipped con skip_unmatched), sin destino inventado.
#[tokio::test]
async fn remote_search_does_not_invent_a_match_for_another_edition() {
    let pool = setup_test_db().await;
    seed_job(&pool, "other-edition", "running").await;
    let app = test_app(pool.clone());

    let mut gateway = FakeQobuz::new();
    gateway.album_catalogue = vec![candidate_album(
        "qb-alb-deluxe",
        "Fixture Album (Deluxe)",
        "Fixture Artist",
    )];
    let albums = vec![MigrationSourceAlbum {
        external_id: "sp-alb-1".to_string(),
        title: "Fixture Album".to_string(),
        artist: "Fixture Artist".to_string(),
        upc: None,
        total_tracks: None,
    }];
    let mut counters = MigrationCounters::default();

    run_album_collection(
        &pool,
        app.handle(),
        "other-edition",
        "spotify",
        "qobuz",
        None,
        &albums,
        &gateway,
        &options(),
        &mut counters,
        0,
        1,
        std::time::Instant::now(),
    )
    .await
    .unwrap();

    let items = job_items(&pool, "other-edition").await;
    assert_eq!(items[0].0, "album");
    assert_eq!(items[0].2, "skipped");
    assert_eq!(items[0].4, None, "no destination id is fabricated");
    assert!(gateway.written().is_empty());
}

/// Un fallo operativo de la búsqueda remota (Err) no es «sin match»: con
/// `skip_unmatched` el ítem debe quedar `failed` con su error para que
/// `retry_failed_items` lo recupere. Solo un Ok(None) limpio se salta.
#[tokio::test]
async fn remote_search_errors_are_failed_and_retryable_with_skip_unmatched() {
    let pool = setup_test_db().await;
    seed_job(&pool, "search-errors", "running").await;
    let app = test_app(pool.clone());

    let mut gateway = FakeQobuz::new();
    gateway
        .album_search_errors
        .insert("Broken Album".to_string());
    gateway
        .artist_search_errors
        .insert("Broken Artist".to_string());
    let albums = vec![
        MigrationSourceAlbum {
            external_id: "sp-alb-error".to_string(),
            title: "Broken Album".to_string(),
            artist: "Fixture Artist".to_string(),
            upc: None,
            total_tracks: None,
        },
        MigrationSourceAlbum {
            external_id: "sp-alb-missing".to_string(),
            title: "Missing Album".to_string(),
            artist: "Fixture Artist".to_string(),
            upc: None,
            total_tracks: None,
        },
    ];
    let artists = vec![
        MigrationSourceArtist {
            external_id: "sp-art-error".to_string(),
            name: "Broken Artist".to_string(),
        },
        MigrationSourceArtist {
            external_id: "sp-art-missing".to_string(),
            name: "Missing Artist".to_string(),
        },
    ];
    let mut counters = MigrationCounters::default();
    let total = 4;
    let started = std::time::Instant::now();

    run_album_collection(
        &pool,
        app.handle(),
        "search-errors",
        "spotify",
        "qobuz",
        None,
        &albums,
        &gateway,
        &options(),
        &mut counters,
        0,
        total,
        started,
    )
    .await
    .unwrap();
    run_artist_collection(
        &pool,
        app.handle(),
        "search-errors",
        "spotify",
        "qobuz",
        None,
        &artists,
        &gateway,
        &options(),
        &mut counters,
        2,
        total,
        started,
    )
    .await
    .unwrap();

    let items = job_items(&pool, "search-errors").await;
    let by_source = |source: &str| {
        items
            .iter()
            .find(|row| row.1 == source)
            .unwrap_or_else(|| panic!("missing item {source}: {items:?}"))
    };
    for source in ["sp-alb-error", "sp-art-error"] {
        let row = by_source(source);
        assert_eq!(row.2, "failed", "operational search error is retryable");
        assert!(
            row.5
                .as_deref()
                .is_some_and(|error| error.contains("unavailable")),
            "the gateway error is kept: {row:?}"
        );
    }
    for source in ["sp-alb-missing", "sp-art-missing"] {
        let row = by_source(source);
        assert_eq!(row.2, "skipped", "a clean no-match is skipped");
        assert_eq!(row.5, None);
    }
}

/// Una playlist que el destino no puede crear queda como ítem `failed` con su
/// error, cuenta como fallo y no impide registrar el resto.
#[tokio::test]
async fn failed_playlist_is_recorded_with_its_error() {
    let pool = setup_test_db().await;
    seed_job(&pool, "playlist-fails", "running").await;
    let app = test_app(pool.clone());

    let provider =
        FakePlaylistWriteProvider::new().with_capabilities(PlaylistWriteCapabilities::NONE);
    let mut counters = MigrationCounters::default();

    let recorded = run_playlist_phase(
        &pool,
        app.handle(),
        "playlist-fails",
        "qobuz",
        None,
        &provider,
        Vec::<ExistingPlaylist>::new(),
        vec![JobPlaylist {
            source_id: "sp-pl-1".to_string(),
            name: "Fixture Mix".to_string(),
            dest_ids: vec!["qb-t1".to_string()],
        }],
        &options(),
        &mut counters,
        0,
        std::time::Instant::now(),
    )
    .await;

    assert_eq!(recorded, 1);
    let items = job_items(&pool, "playlist-fails").await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, "playlist");
    assert_eq!(items[0].2, "failed");
    assert!(
        items[0].5.as_deref().is_some_and(|e| !e.is_empty()),
        "the failure reason is kept: {items:?}"
    );
    assert_eq!((counters.completed, counters.failed), (0, 1));
}

/// Un job reanudado con ítems de playlist ya cerrados no los reejecuta ni los
/// toma por una instantánea incompleta: se cierra con el total real.
#[tokio::test]
async fn resume_accepts_playlist_items_written_after_the_snapshot() {
    let pool = setup_test_db().await;
    seed_job(&pool, "resume-job", "running").await;
    sqlx::query("UPDATE migration_jobs SET total_items = 1 WHERE id = 'resume-job'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO migration_items (job_id, kind, source_track_id, source_track_title, source_track_artist, status, destination_track_id)
         VALUES ('resume-job', 'track', 'sp-t1', 'First Song', 'Fixture Artist', 'transferred', 'qb-t1')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO migration_items (job_id, kind, source_track_id, source_track_title, source_track_artist, status, destination_track_id)
         VALUES ('resume-job', 'playlist', 'sp-pl-1', 'Fixture Mix', '', 'transferred', 'qb-pl-1')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let app = test_app(pool.clone());

    resume_migration_job_with_gateway(&pool, app.handle(), "resume-job", &FakeQobuz::new())
        .await
        .expect("resume closes the job");

    let job: (String, i64, i64) = sqlx::query_as(
        "SELECT status, total_items, completed_items FROM migration_jobs WHERE id = 'resume-job'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(job, ("completed".to_string(), 2, 2));
}

impl TrackMatchGateway for FakeQobuz {
    async fn match_track(
        &self,
        isrc: Option<&str>,
        title: &str,
        artist: &str,
    ) -> TrackMatchOutcome {
        let (confidence, method, destination_track_id, error) =
            TrackTransferGateway::match_track(self, isrc, title, artist).await;
        TrackMatchOutcome::without_metadata(confidence, method, destination_track_id, error)
    }
}

/// Standalone playlist transfers resolve selected source playlist tracks
/// through the existing matcher, preserve order and repeated occurrences, and
/// mirror playlists without ever calling favorite writes (`write_track`).
#[tokio::test]
async fn standalone_playlist_resolution_preserves_order_and_never_writes_favorites() {
    let pool = setup_test_db().await;
    let qobuz_service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let qobuz_account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, email, is_active) VALUES (?, 'src@qobuz.dev', 1) RETURNING id",
    )
    .bind(qobuz_service_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    let album_id: i64 =
        sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Mix Album') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Mix Artist') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();

    let mut track_db_ids = Vec::new();
    for (ext_id, title) in [
        ("qb-t1", "Opening Track"),
        ("qb-t2", "Unmatched Song"),
        ("qb-t3", "Closing Track"),
        ("qb-t4", "Other Playlist Song"),
    ] {
        let tid: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id, duration_ms) VALUES (?, ?, 180000) RETURNING id",
        )
        .bind(title)
        .bind(album_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO track_artists (track_id, artist_id) VALUES (?, ?)")
            .bind(tid)
            .bind(artist_id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, ?)",
        )
        .bind(tid)
        .bind(qobuz_service_id)
        .bind(ext_id)
        .execute(&pool)
        .await
        .unwrap();
        track_db_ids.push(tid);
    }

    let selected_pl: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, external_id, name, source_service) VALUES (?, 'qb-pl-1', 'Road Trip', 'qobuz') RETURNING id",
    )
    .bind(qobuz_account)
    .fetch_one(&pool)
    .await
    .unwrap();
    // Order: Opening Track, Unmatched Song, Closing Track, Opening Track (repeated)
    for (pos, li_id) in [
        (0, track_db_ids[0]),
        (1, track_db_ids[1]),
        (2, track_db_ids[2]),
        (3, track_db_ids[0]),
    ] {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(selected_pl)
        .bind(li_id)
        .bind(pos)
        .execute(&pool)
        .await
        .unwrap();
    }

    let unselected_pl: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, external_id, name, source_service) VALUES (?, 'qb-pl-2', 'Ignored', 'qobuz') RETURNING id",
    )
    .bind(qobuz_account)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 0)")
        .bind(unselected_pl)
        .bind(track_db_ids[3])
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO migration_jobs (id, source_service, destination_service, options, status, collections)
         VALUES ('standalone-pl-job', 'qobuz', 'spotify', '{}', 'running', '[\"playlists\"]')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let mut matcher = FakeQobuz::new();
    matcher
        .track_matches
        .insert("Opening Track".into(), "sp-t1".into());
    matcher
        .track_matches
        .insert("Closing Track".into(), "sp-t3".into());
    matcher
        .track_matches
        .insert("Other Playlist Song".into(), "sp-t4".into());

    let selected_ids = vec!["qb-pl-1".to_string()];
    let scope = StandalonePlaylistScope {
        job_id: "standalone-pl-job",
        source_service: "qobuz",
        source_account_id: Some(qobuz_account),
        playlist_ids: Some(&selected_ids),
        destination_service: "spotify",
        destination_account_id: None,
    };
    let (resolved_playlists, cancelled) =
        resolve_standalone_job_playlists(&pool, &scope, &matcher, &options())
            .await
            .expect("standalone playlist resolution should succeed");

    assert!(!cancelled);
    assert!(
        matcher.written().is_empty(),
        "standalone playlist transfer must never mutate destination track favorites"
    );
    assert_eq!(resolved_playlists.len(), 1);
    assert_eq!(resolved_playlists[0].source_id, "qb-pl-1");
    assert_eq!(resolved_playlists[0].name, "Road Trip");
    assert_eq!(
        resolved_playlists[0].dest_ids,
        vec![
            "sp-t1".to_string(),
            "sp-t3".to_string(),
            "sp-t1".to_string(),
        ],
        "source order and repeated occurrences must be preserved while unmatched tracks are omitted"
    );

    let app = test_app(pool.clone());
    let provider = FakePlaylistWriteProvider::new();
    let mut counters = MigrationCounters::default();
    let recorded = run_playlist_phase(
        &pool,
        app.handle(),
        "standalone-pl-job",
        "spotify",
        None,
        &provider,
        Vec::new(),
        resolved_playlists,
        &options(),
        &mut counters,
        0,
        std::time::Instant::now(),
    )
    .await;

    assert_eq!(recorded, 1);
    assert_eq!((counters.completed, counters.failed), (1, 0));
    let items = job_items(&pool, "standalone-pl-job").await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, "playlist");
    assert_eq!(items[0].1, "qb-pl-1");
    assert_eq!(items[0].2, "transferred");
}

/// `fetch_migration_source_albums` carga `upc` y `total_tracks` tanto desde el
/// espejo global (`albums`) como desde `favorites` por cuenta (enriqueciendo
/// desde `albums` cuando `favorites.upc` falta o para obtener `total_tracks`).
#[tokio::test]
async fn fetch_migration_source_albums_populates_upc_and_total_tracks() {
    let pool = setup_test_db().await;
    sqlx::query("INSERT OR IGNORE INTO services (id, name) VALUES (1, 'spotify')")
        .execute(&pool)
        .await
        .unwrap();
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email) VALUES (1, 'src', 'src@example.test') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let artist_id: i64 = sqlx::query_scalar(
        "INSERT INTO artists (name, spotify_id) VALUES ('Daft Punk', 'sp-art-1') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, spotify_id, upc, total_tracks, is_favorite)
         VALUES ('Discovery', 'sp-alb-1', '0724384960650', 14, 1) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(album_id)
        .bind(artist_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, artist_name, upc)
         VALUES (?, 1, 'album', 'sp-alb-1', 'Discovery', 'Daft Punk', NULL),
                (?, 1, 'album', 'sp-alb-2', 'Homework', 'Daft Punk', '0724384260927')",
    )
    .bind(account_id)
    .bind(account_id)
    .execute(&pool)
    .await
    .unwrap();

    let mirror_albums = fetch_migration_source_albums(&pool, "spotify", None)
        .await
        .unwrap();
    assert_eq!(mirror_albums.len(), 1);
    assert_eq!(mirror_albums[0].external_id, "sp-alb-1");
    assert_eq!(mirror_albums[0].upc.as_deref(), Some("0724384960650"));
    assert_eq!(mirror_albums[0].total_tracks, Some(14));

    let account_albums = fetch_migration_source_albums(&pool, "spotify", Some(account_id))
        .await
        .unwrap();
    assert_eq!(account_albums.len(), 2);
    assert_eq!(account_albums[0].external_id, "sp-alb-1");
    assert_eq!(account_albums[0].upc.as_deref(), Some("0724384960650"));
    assert_eq!(account_albums[0].total_tracks, Some(14));
    assert_eq!(account_albums[1].external_id, "sp-alb-2");
    assert_eq!(account_albums[1].upc.as_deref(), Some("0724384260927"));
    assert_eq!(account_albums[1].total_tracks, None);
}

/// Mirror-first: si el espejo local ya enlaza el álbum y el artista en el
/// destino, el motor transfiere sin disparar ninguna búsqueda remota; si no
/// están en el espejo, usa UPC primero y luego nombre normalizado + nº pistas.
#[tokio::test]
async fn mirror_first_avoids_remote_search_and_upc_resolves_editions() {
    let pool = setup_test_db().await;
    sqlx::query("INSERT OR IGNORE INTO services (id, name) VALUES (1, 'spotify'), (3, 'tidal')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO migration_jobs (id, source_service, destination_service, options, status, total_items)
         VALUES ('tidal-job', 'spotify', 'tidal', ?, 'running', 0)",
    )
    .bind(serde_json::to_string(&options()).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO albums (title, spotify_id, tidal_id, is_favorite)
         VALUES ('Mirrored Album', 'sp-alb-mirror', 'td-alb-mirror', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO artists (name, spotify_id, tidal_id, is_favorite)
         VALUES ('Mirrored Artist', 'sp-art-mirror', 'td-art-mirror', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    let app = test_app(pool.clone());
    let mut gateway = FakeQobuz::new();
    gateway.album_catalogue = vec![
        RemoteAlbumCandidate {
            id: "td-alb-deluxe".to_string(),
            title: "Discovery (Deluxe Remaster)".to_string(),
            artist: "Daft Punk".to_string(),
            upc: Some("00724384960650".to_string()),
            total_tracks: Some(14),
        },
        RemoteAlbumCandidate {
            id: "td-alb-hw-10".to_string(),
            title: "Homework".to_string(),
            artist: "Daft Punk".to_string(),
            upc: None,
            total_tracks: Some(10),
        },
        RemoteAlbumCandidate {
            id: "td-alb-hw-16".to_string(),
            title: "Homework".to_string(),
            artist: "Daft Punk".to_string(),
            upc: None,
            total_tracks: Some(16),
        },
    ];
    gateway.artist_catalogue = vec![RemoteArtistCandidate {
        id: "td-art-dp".to_string(),
        name: "Daft Punk".to_string(),
    }];

    let albums = vec![
        MigrationSourceAlbum {
            external_id: "sp-alb-mirror".to_string(),
            title: "Mirrored Album".to_string(),
            artist: "Mirrored Artist".to_string(),
            upc: None,
            total_tracks: None,
        },
        MigrationSourceAlbum {
            external_id: "sp-alb-upc".to_string(),
            title: "Discovery".to_string(),
            artist: "Daft Punk".to_string(),
            upc: Some("724384960650".to_string()),
            total_tracks: Some(14),
        },
        MigrationSourceAlbum {
            external_id: "sp-alb-tracks".to_string(),
            title: "Homework".to_string(),
            artist: "Daft Punk".to_string(),
            upc: None,
            total_tracks: Some(16),
        },
    ];
    let artists = vec![
        MigrationSourceArtist {
            external_id: "sp-art-mirror".to_string(),
            name: "Mirrored Artist".to_string(),
        },
        MigrationSourceArtist {
            external_id: "sp-art-remote".to_string(),
            name: "Daft Punk".to_string(),
        },
    ];

    let mut counters = MigrationCounters::default();
    let started = std::time::Instant::now();
    run_album_collection(
        &pool,
        app.handle(),
        "tidal-job",
        "spotify",
        "tidal",
        None,
        &albums,
        &gateway,
        &options(),
        &mut counters,
        0,
        5,
        started,
    )
    .await
    .unwrap();
    run_artist_collection(
        &pool,
        app.handle(),
        "tidal-job",
        "spotify",
        "tidal",
        None,
        &artists,
        &gateway,
        &options(),
        &mut counters,
        3,
        5,
        started,
    )
    .await
    .unwrap();

    // 2 mirrored items skipped remote search; only the 3 unmirrored items searched.
    assert_eq!(gateway.searches(), 3);

    let items = job_items(&pool, "tidal-job").await;
    let by_source = |src: &str| {
        items
            .iter()
            .find(|r| r.1 == src)
            .unwrap_or_else(|| panic!("missing {src}: {items:?}"))
    };
    assert_eq!(by_source("sp-alb-mirror").3.as_deref(), Some("mirror"));
    assert_eq!(
        by_source("sp-alb-mirror").4.as_deref(),
        Some("td-alb-mirror")
    );
    assert_eq!(by_source("sp-alb-upc").3.as_deref(), Some("upc"));
    assert_eq!(by_source("sp-alb-upc").4.as_deref(), Some("td-alb-deluxe"));
    assert_eq!(by_source("sp-alb-tracks").3.as_deref(), Some("search"));
    assert_eq!(
        by_source("sp-alb-tracks").4.as_deref(),
        Some("td-alb-hw-16")
    );
    assert_eq!(by_source("sp-art-mirror").3.as_deref(), Some("mirror"));
    assert_eq!(
        by_source("sp-art-mirror").4.as_deref(),
        Some("td-art-mirror")
    );
    assert_eq!(by_source("sp-art-remote").3.as_deref(), Some("search"));
    assert_eq!(by_source("sp-art-remote").4.as_deref(), Some("td-art-dp"));
}

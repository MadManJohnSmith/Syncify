//! M07a (#425) — el motor de migración escribe el journal y el undo lo usa.
//!
//! BD `:memory:` totalmente migrada y gateways falsos, sin red: las fases de
//! pistas y álbumes registran lo que crean y lo que ya estaba, una segunda
//! pasada no duplica el journal, y el undo quita solo lo creado por el job.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;

use syncify_tauri_lib::commands::migration::{
    run_album_collection, run_track_collection, AlbumTransferGateway, MigrationCounters,
    MigrationSourceAlbum, MigrationSourceTrack, TrackTransferGateway,
};
use syncify_tauri_lib::models::MigrationOptions;
use syncify_tauri_lib::services::migration_journal::{
    execute_undo, list_journal, JournalCollection, JournalEntry, JournalState, Preexistence,
    UndoGateway,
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
        create_playlists: false,
        merge_existing: false,
        download_matched: false,
    }
}

/// Destino falso: matches por título de la pista o id del álbum fuente y una
/// biblioteca previa que el motor debe respetar.
struct FakeDestination {
    track_matches: HashMap<String, String>,
    album_matches: HashMap<String, String>,
    existing_tracks: HashSet<String>,
    existing_albums: HashSet<String>,
    written: Mutex<Vec<String>>,
}

impl TrackTransferGateway for FakeDestination {
    async fn existing_tracks(&self) -> Result<HashSet<String>, String> {
        Ok(self.existing_tracks.clone())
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

impl AlbumTransferGateway for FakeDestination {
    async fn existing_albums(&self) -> Result<HashSet<String>, String> {
        Ok(self.existing_albums.clone())
    }

    async fn match_album(
        &self,
        album: &MigrationSourceAlbum,
    ) -> Result<Option<(String, f64, &'static str)>, String> {
        Ok(self
            .album_matches
            .get(&album.external_id)
            .map(|id| (id.clone(), 0.9, "metadata")))
    }

    async fn write_album(&self, dest_album_id: &str) -> Result<(), String> {
        self.written.lock().unwrap().push(dest_album_id.to_string());
        Ok(())
    }
}

struct RecordingUndo {
    account_id: i64,
    removed: Mutex<Vec<String>>,
}

impl UndoGateway for RecordingUndo {
    fn destination_service(&self) -> &str {
        "qobuz"
    }

    fn destination_account_id(&self) -> i64 {
        self.account_id
    }

    fn supports(&self, _collection: JournalCollection) -> bool {
        true
    }

    async fn remove(&self, entry: &JournalEntry) -> Result<(), String> {
        self.removed
            .lock()
            .unwrap()
            .push(entry.destination_id.clone());
        Ok(())
    }
}

fn track(external_id: &str, title: &str, playlist: &str) -> MigrationSourceTrack {
    MigrationSourceTrack {
        external_id: external_id.to_string(),
        title: title.to_string(),
        artist: "Fixture Artist".to_string(),
        album: None,
        duration_ms: None,
        playlist_id: Some(playlist.to_string()),
        playlist_name: Some(playlist.to_string()),
    }
}

fn album(external_id: &str) -> MigrationSourceAlbum {
    MigrationSourceAlbum {
        external_id: external_id.to_string(),
        title: external_id.to_string(),
        artist: "Fixture Artist".to_string(),
        upc: None,
        total_tracks: None,
    }
}

async fn seed_job(pool: &SqlitePool) -> i64 {
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         SELECT id, 'dest', 'dest@example.test' FROM services WHERE name = 'qobuz' RETURNING id",
    )
    .fetch_one(pool)
    .await
    .expect("cuenta de destino");
    sqlx::query(
        "INSERT INTO migration_jobs
             (id, source_service, destination_service, options, status, destination_account_id)
         VALUES ('journal-job', 'spotify', 'qobuz', '{}', 'running', ?)",
    )
    .bind(account)
    .execute(pool)
    .await
    .expect("job");
    account
}

async fn run_phases(
    pool: &SqlitePool,
    app: &tauri::App<tauri::test::MockRuntime>,
    account: i64,
    gateway: &FakeDestination,
    tracks: &[MigrationSourceTrack],
    albums: &[MigrationSourceAlbum],
) {
    let mut counters = MigrationCounters::default();
    let total = (tracks.len() + albums.len()) as i64;
    run_track_collection(
        pool,
        app.handle(),
        "journal-job",
        "qobuz",
        Some(account),
        tracks,
        gateway,
        &options(),
        &mut counters,
        0,
        total,
        std::time::Instant::now(),
    )
    .await
    .expect("fase de pistas");
    run_album_collection(
        pool,
        app.handle(),
        "journal-job",
        "spotify",
        "qobuz",
        Some(account),
        albums,
        gateway,
        &options(),
        &mut counters,
        tracks.len() as i64,
        total,
        std::time::Instant::now(),
    )
    .await
    .expect("fase de álbumes");
}

#[tokio::test]
async fn engine_journals_created_and_preexisting_and_undo_keeps_the_user_library() {
    let pool = setup_test_db().await;
    let account = seed_job(&pool).await;
    let app = test_app(pool.clone());

    let gateway = FakeDestination {
        track_matches: HashMap::from([
            ("New Song".to_string(), "qb-new".to_string()),
            ("Owned Song".to_string(), "qb-owned".to_string()),
        ]),
        album_matches: HashMap::from([
            ("sp-alb-new".to_string(), "qb-alb-new".to_string()),
            ("sp-alb-owned".to_string(), "qb-alb-owned".to_string()),
        ]),
        existing_tracks: HashSet::from(["qb-owned".to_string()]),
        existing_albums: HashSet::from(["qb-alb-owned".to_string()]),
        written: Mutex::new(Vec::new()),
    };
    // La pista nueva está en dos playlists de origen: un solo objeto creado.
    let tracks = vec![
        track("sp-new", "New Song", "pl-a"),
        track("sp-new", "New Song", "pl-b"),
        track("sp-owned", "Owned Song", "pl-a"),
        track("sp-unmatched", "Nowhere", "pl-a"),
    ];
    let albums = vec![album("sp-alb-new"), album("sp-alb-owned")];

    run_phases(&pool, &app, account, &gateway, &tracks, &albums).await;
    // Una segunda pasada (resume sobre filas ya cerradas) no duplica nada.
    run_phases(&pool, &app, account, &gateway, &tracks, &albums).await;
    assert_eq!(
        gateway.written.lock().unwrap().clone(),
        vec!["qb-new".to_string(), "qb-alb-new".to_string()]
    );

    let journal = list_journal(&pool, "journal-job").await.unwrap();
    let rows: Vec<_> = journal
        .iter()
        .map(|e| {
            (
                e.collection,
                e.destination_id.as_str(),
                e.preexistence,
                e.destination_account_id,
                e.item_id.is_some(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                JournalCollection::Tracks,
                "qb-new",
                Preexistence::Created,
                Some(account),
                true
            ),
            (
                JournalCollection::Tracks,
                "qb-owned",
                Preexistence::Preexisting,
                Some(account),
                true
            ),
            (
                JournalCollection::Albums,
                "qb-alb-new",
                Preexistence::Created,
                Some(account),
                true
            ),
            (
                JournalCollection::Albums,
                "qb-alb-owned",
                Preexistence::Preexisting,
                Some(account),
                true
            ),
        ]
    );
    assert!(journal.iter().all(|e| e.destination_service == "qobuz"));

    sqlx::query("UPDATE migration_jobs SET status = 'completed' WHERE id = 'journal-job'")
        .execute(&pool)
        .await
        .unwrap();
    let undo = RecordingUndo {
        account_id: account,
        removed: Mutex::new(Vec::new()),
    };
    let report = execute_undo(&pool, "journal-job", &undo).await.unwrap();
    assert_eq!(
        undo.removed.lock().unwrap().clone(),
        vec!["qb-new".to_string(), "qb-alb-new".to_string()]
    );
    assert_eq!((report.undone, report.skipped_preexisting), (2, 2));

    let states: Vec<_> = list_journal(&pool, "journal-job")
        .await
        .unwrap()
        .into_iter()
        .map(|e| (e.destination_id, e.state))
        .collect();
    assert_eq!(
        states,
        vec![
            ("qb-new".to_string(), JournalState::Undone),
            ("qb-owned".to_string(), JournalState::Active),
            ("qb-alb-new".to_string(), JournalState::Undone),
            ("qb-alb-owned".to_string(), JournalState::Active),
        ]
    );
}

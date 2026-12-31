//! El espacio en disco que enseña la app se guarda en caché: todo comando que
//! borra audio de la biblioteca la invalida, o seguiría saliendo el de antes.

use std::sync::Arc;
use syncify_tauri_lib::commands::{delete_account, delete_rejected_downloads};
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;

struct Library {
    app: tauri::App<tauri::test::MockRuntime>,
    dir: tempfile::TempDir,
}

impl Library {
    async fn new() -> Self {
        let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().unwrap();
        sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
            .bind(dir.path().to_string_lossy().into_owned())
            .execute(&db)
            .await
            .unwrap();
        let app = tauri::test::mock_app();
        app.manage(AppState {
            db,
            worker_state: DownloadWorkerState::new(1),
            enrichment_state: EnrichmentWorkerState::new(),
            concurrency_manager: Arc::new(syncify_tauri_lib::services::ConcurrencyManager::new()),
            identity_duplicates_cache: Default::default(),
            storage_stats_cache: Default::default(),
            local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        Self { app, dir }
    }

    fn write(&self, relative: &str) -> String {
        let path = self.dir.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, [0u8; 4096]).unwrap();
        path.to_string_lossy().into_owned()
    }

    async fn used_bytes(&self) -> i64 {
        let root = self.dir.path().to_string_lossy().into_owned();
        let state = self.app.state::<AppState>();
        let stats = state.storage_stats_cache.get_or_scan(&root).await.unwrap();
        stats.used_bytes
    }
}

#[tokio::test]
async fn deleting_an_account_with_its_audio_refreshes_the_used_space() {
    let library = Library::new().await;
    let path = library.write("Artist/Album/01.flac");
    let db = library.app.state::<AppState>().db.clone();
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&db)
        .await
        .unwrap();
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'A', 1) RETURNING id",
    )
    .bind(service_id)
    .fetch_one(&db)
    .await
    .unwrap();
    let track_id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('T') RETURNING id")
        .fetch_one(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO downloads (track_id, file_path, account_id) VALUES (?, ?, ?)")
        .bind(track_id)
        .bind(path)
        .bind(account_id)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(library.used_bytes().await, 4096);

    let handle = library.app.handle().clone();
    delete_account(handle, library.app.state(), account_id, true)
        .await
        .unwrap();

    assert_eq!(library.used_bytes().await, 0);
}

#[tokio::test]
async fn emptying_the_rejected_downloads_refreshes_the_used_space() {
    let library = Library::new().await;
    library.write(".syncify-quarantine/Album/01.rejected-q7.flac");
    assert_eq!(library.used_bytes().await, 4096);

    let removal = delete_rejected_downloads(library.app.state())
        .await
        .unwrap();

    assert_eq!(removal.removed_files, 1);
    assert_eq!(library.used_bytes().await, 0);
}

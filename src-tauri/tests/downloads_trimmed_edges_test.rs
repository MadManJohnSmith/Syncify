//! ADR-0030: las letras siguen al fichero cuando se le quita el silencio del
//! inicio, y las descargas que recortó una versión anterior se encuentran para
//! volver a bajarlas.
//!
//! Sin red: el FLAC se construye en memoria y las letras son inventadas.

#[path = "synthetic_media/mod.rs"]
mod synthetic_media;

use std::path::{Path, PathBuf};

use sqlx::SqlitePool;
use tempfile::TempDir;

use syncify_flac_writer::silence_trim::TrimmedEdges;
use syncify_tauri_lib::commands::trimmed_downloads::perform_find_trimmed_downloads;
use syncify_tauri_lib::download::DownloadResult;
use syncify_tauri_lib::services::lyrics_versions::{self, active_version, content_hash};
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};
use synthetic_media::{
    build_flac, build_flac_missing_its_start, build_flac_with_silent_tail, BLOCK_SIZE, SAMPLE_RATE,
};

struct Library {
    pool: SqlitePool,
    dir: TempDir,
}

impl Library {
    async fn new() -> Self {
        Self {
            pool: syncify_tauri_lib::db::test_migrated_memory_pool().await,
            dir: TempDir::new().unwrap(),
        }
    }

    async fn run(&self, sql: &str) {
        sqlx::query(sql).execute(&self.pool).await.expect(sql);
    }

    async fn track(&self, id: i64, duration_ms: Option<i64>) -> PathBuf {
        sqlx::query("INSERT INTO tracks (id, title, duration_ms) VALUES (?, 'Invented song', ?)")
            .bind(id)
            .bind(duration_ms)
            .execute(&self.pool)
            .await
            .unwrap();
        self.dir.path().join(format!("{id}.flac"))
    }

    /// Una descarga registrada, con su fichero.
    async fn downloaded(&self, id: i64, duration_ms: Option<i64>, flac: &[u8]) {
        let path = self.track(id, duration_ms).await;
        std::fs::write(&path, flac).unwrap();
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, effective_service) VALUES (?, ?, 'qobuz')",
        )
        .bind(id)
        .bind(path.to_str())
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// Cierra una entrega como el worker tras el gate.
    async fn deliver(&self, id: i64, path: &Path, trim: TrimmedEdges) {
        let queue_id: i64 = sqlx::query_scalar(
            "INSERT INTO download_queue (track_id, status) VALUES (?, 'downloading') RETURNING id",
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        DownloadWorker::new(self.pool.clone(), DownloadWorkerState::new(1))
            .mark_complete(
                queue_id,
                &DownloadResult {
                    file_path: path.to_string_lossy().into_owned(),
                    service: "qobuz".to_string(),
                    edge_trim: Some(trim),
                    ..Default::default()
                },
            )
            .await;
    }

    async fn trimmed(&self) -> Vec<i64> {
        perform_find_trimmed_downloads(&self.pool)
            .await
            .unwrap()
            .track_ids
    }
}

const PROVIDER_LRC: &str = "[00:05.00]First <00:05.50>line\n[01:00.25]Last";
const PROVIDER_LRC_EARLIER: &str = "[00:01.65]First <00:02.15>line\n[00:56.90]Last";

#[tokio::test]
async fn synced_lyrics_move_with_a_trimmed_start() {
    let library = Library::new().await;
    let path = library.track(1, Some(9_000)).await;
    std::fs::write(&path, build_flac(9 * u64::from(SAMPLE_RATE))).unwrap();
    std::fs::write(path.with_extension("lrc"), PROVIDER_LRC).unwrap();
    for (format, level, text) in [("lrc", "line", PROVIDER_LRC), ("plain", "none", "At 00:05")] {
        sqlx::query(
            "INSERT INTO lyrics (track_id, format, sync_level, source, content) \
             VALUES (1, ?, ?, 'lrclib', ?)",
        )
        .bind(format)
        .bind(level)
        .bind(text)
        .execute(&library.pool)
        .await
        .unwrap();
        lyrics_versions::record_legacy_observation(
            &library.pool,
            1,
            "lrclib",
            None,
            format,
            Some(level),
            text,
            false,
        )
        .await
        .unwrap();
    }

    let trim = TrimmedEdges {
        start_ms: 3_350,
        end_ms: 0,
    };
    library.deliver(1, &path, trim).await;

    assert_eq!(
        std::fs::read_to_string(path.with_extension("lrc")).unwrap(),
        PROVIDER_LRC_EARLIER
    );
    let stored: Vec<(String, String)> =
        sqlx::query_as("SELECT format, content FROM lyrics WHERE track_id = 1 ORDER BY format")
            .fetch_all(&library.pool)
            .await
            .unwrap();
    assert_eq!(
        stored,
        [
            ("lrc".to_string(), PROVIDER_LRC_EARLIER.to_string()),
            ("plain".to_string(), "At 00:05".to_string()),
        ]
    );
    for version in lyrics_versions::list_versions(&library.pool, 1)
        .await
        .unwrap()
    {
        assert_ne!(version.content, PROVIDER_LRC, "{version:?}");
        assert_eq!(version.content_hash, content_hash(&version.content));
    }
    let ledger: (i64, i64) =
        sqlx::query_as("SELECT trimmed_start_ms, trimmed_end_ms FROM downloads")
            .fetch_one(&library.pool)
            .await
            .unwrap();
    assert_eq!(ledger, (3_350, 0));
}

#[tokio::test]
async fn untouched_audio_leaves_the_lyrics_as_they_came() {
    let library = Library::new().await;
    let path = library.track(1, Some(9_000)).await;
    std::fs::write(&path, build_flac(9 * u64::from(SAMPLE_RATE))).unwrap();
    std::fs::write(path.with_extension("lrc"), PROVIDER_LRC).unwrap();

    library.deliver(1, &path, TrimmedEdges::default()).await;

    assert_eq!(
        std::fs::read_to_string(path.with_extension("lrc")).unwrap(),
        PROVIDER_LRC
    );
}

/// Quitarle los bordes a un AAC obliga a recodificarlo: ni con el ajuste activo.
#[tokio::test]
async fn an_m4a_is_never_trimmed() {
    let library = Library::new().await;
    library
        .run("INSERT INTO settings (key, value) VALUES ('dl_trim_digital_silence', 'true')")
        .await;
    let path = library.dir.path().join("song.m4a");
    let delivered = synthetic_media::build_m4a(400_000);
    std::fs::write(&path, &delivered).unwrap();

    let trim =
        syncify_tauri_lib::services::silence_trimmer::trim_new_download(&library.pool, &path).await;

    assert_eq!(trim, TrimmedEdges::default());
    assert!(std::fs::read(&path).unwrap() == delivered);
}

/// Lo que el usuario escribió sigue siendo la letra de la canción, en la app y
/// en el fichero, aunque la descarga traiga la del proveedor.
#[tokio::test]
async fn the_lyrics_the_user_edited_survive_a_new_download() {
    let library = Library::new().await;
    let path = library.track(1, Some(9_000)).await;
    std::fs::write(&path, build_flac(9 * u64::from(SAMPLE_RATE))).unwrap();
    let mine = "[00:02.00]My own words";
    library
        .run(
            "INSERT INTO lyrics (track_id, format, sync_level, source, content) \
             VALUES (1, 'lrc', 'line', 'manual', '[00:02.00]My own words')",
        )
        .await;
    lyrics_versions::archive_user_lyrics(&library.pool, 1)
        .await
        .unwrap();
    // La canalización de descarga escribe la suya en la fila, y el `.lrc`.
    sqlx::query("UPDATE lyrics SET source = 'lrclib', content = ? WHERE track_id = 1")
        .bind(PROVIDER_LRC)
        .execute(&library.pool)
        .await
        .unwrap();
    std::fs::write(path.with_extension("lrc"), PROVIDER_LRC).unwrap();

    library.deliver(1, &path, TrimmedEdges::default()).await;

    let active = active_version(&library.pool, 1).await.unwrap().unwrap();
    assert_eq!(active.content, mine);
    assert_eq!(
        std::fs::read_to_string(path.with_extension("lrc")).unwrap(),
        mine
    );
    let tag = metaflac::Tag::read_from_path(&path).unwrap();
    assert_eq!(tag.get_vorbis("LYRICS").unwrap().next(), Some(mine));
}

/// Múltiplo exacto de una trama, como todo final cortado por el recorte viejo.
const CUT_AT_A_FRAME: u64 = 80 * BLOCK_SIZE as u64;
const CUT_MS: i64 = (CUT_AT_A_FRAME * 1000 / SAMPLE_RATE as u64) as i64;

#[tokio::test]
async fn downloads_trimmed_by_an_older_version_are_found() {
    let library = Library::new().await;
    let whole = build_flac(9 * u64::from(SAMPLE_RATE));
    let cut_end = build_flac(CUT_AT_A_FRAME);
    let cut_start = build_flac_missing_its_start(5 * u64::from(SAMPLE_RATE), 30);

    library.downloaded(1, Some(9_000), &whole).await;
    library.downloaded(2, Some(CUT_MS + 6_000), &cut_end).await;
    library.downloaded(3, None, &cut_start).await;
    // Más corta que el catálogo, pero entera: otra edición, no un recorte.
    library.downloaded(4, Some(20_000), &whole).await;
    // Termina en una trama completa por azar: dura lo que dice el catálogo.
    library.downloaded(5, Some(CUT_MS), &cut_end).await;
    // Importada del disco: Syncify no la descargó.
    library.downloaded(6, Some(CUT_MS + 6_000), &cut_end).await;
    library
        .run("UPDATE downloads SET effective_service = NULL WHERE track_id = 6")
        .await;
    // Ya se está volviendo a bajar.
    library.downloaded(7, Some(CUT_MS + 6_000), &cut_end).await;
    library
        .run("INSERT INTO download_queue (track_id, status) VALUES (7, 'queued')")
        .await;
    library.downloaded(8, Some(9_000), b"not audio").await;

    let found = perform_find_trimmed_downloads(&library.pool).await.unwrap();

    assert_eq!(found.track_ids, [2, 3]);
    let missing: Vec<i64> = found.listed.iter().map(|item| item.missing_ms).collect();
    assert_eq!(missing[0], 6_000);
    assert!((2_700..=2_800).contains(&missing[1]), "{missing:?}");
    assert_eq!(found.unreadable, 1);
}

/// Descargarla otra vez la saca de la lista; lo recortado a propósito solo se
/// ofrece con el recorte apagado.
#[tokio::test]
async fn a_new_download_settles_the_question() {
    let library = Library::new().await;
    library
        .downloaded(1, Some(CUT_MS + 6_000), &build_flac(CUT_AT_A_FRAME))
        .await;
    assert_eq!(library.trimmed().await, [1]);

    let path = library.dir.path().join("1.flac");
    library.deliver(1, &path, TrimmedEdges::default()).await;
    assert!(library.trimmed().await.is_empty());

    let trim = TrimmedEdges {
        start_ms: 0,
        end_ms: 6_000,
    };
    library.deliver(1, &path, trim).await;
    assert_eq!(library.trimmed().await, [1]);
    library
        .run("INSERT INTO settings (key, value) VALUES ('dl_trim_digital_silence', 'true')")
        .await;
    assert!(library.trimmed().await.is_empty());
}

/// Mina de AGENTS: una BD recién migrada no demuestra el upgrade. Quien
/// actualiza conserva sus descargas, sin dato de recorte y con él apagado.
#[tokio::test]
async fn upgrading_leaves_old_downloads_unknown_and_the_trim_off() {
    let pool = syncify_tauri_lib::db::test_memory_pool_through(Some(176), false).await;
    for sql in [
        "INSERT INTO tracks (id, title) VALUES (1, 'Invented song')",
        "INSERT INTO downloads (track_id, file_path) VALUES (1, 'song.flac')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }

    syncify_tauri_lib::db::run_test_migrations_through(&pool, Some(177)).await;

    let row: (String, Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT file_path, trimmed_start_ms, trimmed_end_ms FROM downloads")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(row, ("song.flac".to_string(), None, None));
    assert!(
        !syncify_tauri_lib::services::silence_trimmer::is_enabled(&pool)
            .await
            .unwrap()
    );
}

/// Cierre entre el recorte y el registro: al arrancar, la recuperación anota el
/// fichero sin volver a recortarlo, así que nunca apunta «0 ms quitados» sobre
/// uno ya recortado: queda sin saberse.
#[tokio::test]
async fn recovery_never_trims_a_delivered_file_again() {
    use syncify_core_domain::{
        OperationJournalEntry, OperationPhase, OperationStatus, OperationType,
    };
    use syncify_tauri_lib::services::operation_recovery::{
        create_operation_journal, reconcile_startup_operations,
    };

    let library = Library::new().await;
    library
        .run("INSERT INTO settings (key, value) VALUES ('dl_trim_digital_silence', 'true')")
        .await;
    let path = library.track(1, None).await;
    let seconds = |n: u64| n * u64::from(SAMPLE_RATE);
    std::fs::write(&path, build_flac_with_silent_tail(seconds(3), seconds(4))).unwrap();
    let trim =
        syncify_tauri_lib::services::silence_trimmer::trim_new_download(&library.pool, &path).await;
    assert!(trim.end_ms > 0);
    let trimmed = std::fs::read(&path).unwrap();

    create_operation_journal(
        &library.pool,
        &OperationJournalEntry {
            operation_id: "op-crash-after-trim".to_string(),
            operation_type: OperationType::DownloadQobuz,
            entity_id: None,
            account_id: None,
            track_id: Some(1),
            download_id: None,
            provider: Some("qobuz".to_string()),
            phase: OperationPhase::Transfer,
            attempt: 1,
            started_at: String::new(),
            checkpoint_at: String::new(),
            status: OperationStatus::Checkpointed,
            input_identity: None,
            expected_output_path: Some(path.to_string_lossy().into_owned()),
            staging_path: None,
            file_baseline: None,
            db_transaction_state: None,
            rollback_state: None,
            error_taxonomy: None,
            retry_policy: None,
            result_summary: None,
        },
    )
    .await
    .unwrap();
    reconcile_startup_operations(&library.pool, Some(library.dir.path()))
        .await
        .unwrap();

    assert_eq!(std::fs::read(&path).unwrap(), trimmed);
    let recorded: (Option<i64>, Option<i64>) =
        sqlx::query_as("SELECT trimmed_start_ms, trimmed_end_ms FROM downloads WHERE track_id = 1")
            .fetch_one(&library.pool)
            .await
            .unwrap();
    assert_eq!(recorded, (None, None));
}

//! #617: limpieza explícita de filas completadas cuyo fichero ya no existe.
//!
//! La ruta final de una descarga completada vive en `downloads.file_path`; el
//! worker la escribe al promover la fila de `download_queue` a `complete` (ver
//! `commands::queue::perform_get_queue` y `download::file_identity`). El
//! recuento es de solo lectura y el borrado elimina únicamente las filas de
//! `download_queue`: ni los ficheros del disco ni el ledger `downloads`.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};
use syncify_tauri_lib::commands::queue::{
    perform_count_missing_download_files, perform_remove_missing_download_rows,
};

async fn queue_db() -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("in-memory sqlite");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations");
    pool
}

/// Inserta una fila de cola con su pista y, opcionalmente, la ruta final en el
/// ledger. Devuelve el id de la fila de `download_queue`.
async fn seed_queue_row(db: &Pool<Sqlite>, status: &str, file_path: Option<&str>) -> i64 {
    let track_id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(format!("Missing-file fixture ({status})"))
        .fetch_one(db)
        .await
        .expect("track");

    if let Some(path) = file_path {
        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (?, ?)")
            .bind(track_id)
            .bind(path)
            .execute(db)
            .await
            .expect("downloads ledger row");
    }

    sqlx::query_scalar("INSERT INTO download_queue (track_id, status) VALUES (?, ?) RETURNING id")
        .bind(track_id)
        .bind(status)
        .fetch_one(db)
        .await
        .expect("queue row")
}

struct Fixture {
    dir: std::path::PathBuf,
    present_file: std::path::PathBuf,
}

impl Fixture {
    async fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("syncify-617-{}", uuid::Uuid::new_v4()));
        tokio::fs::create_dir_all(&dir).await.expect("temp dir");
        let present_file = dir.join("present.flac");
        tokio::fs::write(&present_file, b"fake flac")
            .await
            .expect("temp file");
        Self { dir, present_file }
    }

    fn present(&self) -> String {
        self.present_file.to_string_lossy().into_owned()
    }

    fn missing(&self, name: &str) -> String {
        self.dir
            .join(format!("{name}.gone.flac"))
            .to_string_lossy()
            .into_owned()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[tokio::test]
async fn count_only_includes_completed_rows_whose_file_is_gone() {
    let db = queue_db().await;
    let fixture = Fixture::new().await;

    let present = seed_queue_row(&db, "complete", Some(&fixture.present())).await;
    let missing = seed_queue_row(&db, "complete", Some(&fixture.missing("complete"))).await;
    let failed = seed_queue_row(&db, "failed", Some(&fixture.missing("failed"))).await;
    let queued = seed_queue_row(&db, "queued", Some(&fixture.missing("queued"))).await;
    let downloading =
        seed_queue_row(&db, "downloading", Some(&fixture.missing("downloading"))).await;
    // Sin fila en `downloads` no hay ruta que comprobar: no es una fila
    // completada «cuyo file_path no existe», así que no se limpia.
    let complete_without_ledger = seed_queue_row(&db, "complete", None).await;

    let count = perform_count_missing_download_files(&db)
        .await
        .expect("count missing files");
    assert_eq!(count, 1, "only the completed row with a gone file counts");

    // Solo lectura: nada cambia en la cola ni en el ledger.
    for id in [
        present,
        missing,
        failed,
        queued,
        downloading,
        complete_without_ledger,
    ] {
        let still_there: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM download_queue WHERE id = ?")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(still_there, 1, "row {id} must survive a read-only count");
    }
    assert!(fixture.present_file.exists());
}

#[tokio::test]
async fn remove_deletes_only_completed_rows_with_a_missing_file() {
    let db = queue_db().await;
    let fixture = Fixture::new().await;

    let present = seed_queue_row(&db, "complete", Some(&fixture.present())).await;
    let missing = seed_queue_row(&db, "complete", Some(&fixture.missing("complete"))).await;
    let failed = seed_queue_row(&db, "failed", Some(&fixture.missing("failed"))).await;
    let queued = seed_queue_row(&db, "queued", Some(&fixture.missing("queued"))).await;
    let complete_without_ledger = seed_queue_row(&db, "complete", None).await;

    let ledger_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(&db)
        .await
        .unwrap();

    let removed = perform_remove_missing_download_rows(&db)
        .await
        .expect("remove missing files");
    assert_eq!(
        removed, 1,
        "only the completed row with a gone file is deleted"
    );

    for id in [present, failed, queued, complete_without_ledger] {
        let still_there: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM download_queue WHERE id = ?")
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(still_there, 1, "row {id} must not be deleted");
    }
    let missing_left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM download_queue WHERE id = ?")
        .bind(missing)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(missing_left, 0, "the orphaned completed row is gone");

    let ledger_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        ledger_after, ledger_before,
        "the downloads ledger must not be touched"
    );
    assert!(
        fixture.present_file.exists(),
        "files on disk must not be touched"
    );

    // Una segunda pasada no encuentra nada: el estado vacío es real.
    assert_eq!(
        perform_count_missing_download_files(&db)
            .await
            .expect("recount"),
        0
    );
    assert_eq!(
        perform_remove_missing_download_rows(&db)
            .await
            .expect("second removal"),
        0
    );
}

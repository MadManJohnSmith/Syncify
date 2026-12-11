//! #716 (punto 2) — restaurar los ficheros que el fallo de #712 renombró a
//! `NN - Título [<uuid>].ext`.
//!
//! Ficheros desechables en un directorio temporal y el esquema real (migraciones). La
//! garantía central: ante cualquier fallo a mitad, disco y BD quedan como estaban.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use syncify_tauri_lib::services::uuid_rename_revert::{
    execute_uuid_rename_revert, is_canonical_uuid, plan_uuid_rename_revert, split_uuid_suffix,
    strip_uuid_from_path, UuidRenameRevertReport,
};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");
const MBID: &str = "5441c29d-3602-4898-b1a1-b77fa23b8e50";

async fn migrated_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    MIGRATOR.run(&pool).await.expect("migraciones reales");
    pool
}

struct Fixture {
    db: SqlitePool,
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        Self {
            db: migrated_db().await,
            _dir: dir,
            root,
        }
    }

    /// Una pista con su fichero (`file_name`) y, si se pide, su `.lrc` hermano.
    /// Devuelve (`track_id`, `download_id`, ruta del audio).
    async fn track(
        &self,
        title: &str,
        file_name: &str,
        mbid: Option<&str>,
        disambiguator: Option<&str>,
        with_lrc: bool,
    ) -> (i64, i64, PathBuf) {
        let path = self.root.join(file_name);
        std::fs::write(&path, format!("AUDIO:{file_name}")).unwrap();
        if with_lrc {
            std::fs::write(path.with_extension("lrc"), format!("[00:01.00]{title}")).unwrap();
        }
        let track_id: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, musicbrainz_id, file_disambiguator) VALUES (?, ?, ?) RETURNING id",
        )
        .bind(title)
        .bind(mbid)
        .bind(disambiguator)
        .fetch_one(&self.db)
        .await
        .unwrap();
        let download_id: i64 = sqlx::query_scalar(
            "INSERT INTO downloads (track_id, file_path, file_format, file_disambiguator)
             VALUES (?, ?, 'FLAC', ?) RETURNING id",
        )
        .bind(track_id)
        .bind(path.to_string_lossy().as_ref())
        .bind(disambiguator)
        .fetch_one(&self.db)
        .await
        .unwrap();
        (track_id, download_id, path)
    }

    async fn db_state(&self, track_id: i64) -> (String, Option<String>, Option<String>) {
        sqlx::query_as(
            "SELECT d.file_path, d.file_disambiguator, t.file_disambiguator
             FROM downloads d JOIN tracks t ON t.id = d.track_id WHERE t.id = ?",
        )
        .bind(track_id)
        .fetch_one(&self.db)
        .await
        .unwrap()
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut n: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    n.sort();
    n
}

#[test]
fn only_a_canonical_uuid_suffix_is_recognised() {
    assert!(is_canonical_uuid(MBID));
    assert!(!is_canonical_uuid("NOT_FOUND"));
    assert!(!is_canonical_uuid("5441c29d36024898b1a1b77fa23b8e50"));
    assert_eq!(
        split_uuid_suffix(&format!("01 - Heroes [{MBID}]")),
        Some(("01 - Heroes", MBID))
    );
    assert_eq!(split_uuid_suffix("01 - Heroes [Deluxe Edition]"), None);
    assert_eq!(split_uuid_suffix("01 - Heroes [Qobuz 12345]"), None);
    assert_eq!(split_uuid_suffix(&format!("[{MBID}]")), None);
    let (restored, uuid) =
        strip_uuid_from_path(Path::new(&format!("/m/Bowie/01 - Heroes [{MBID}].flac"))).unwrap();
    assert_eq!(restored, Path::new("/m/Bowie/01 - Heroes.flac"));
    assert_eq!(uuid, MBID);
}

#[tokio::test]
async fn the_plan_lists_only_what_the_bug_demonstrably_renamed() {
    let fx = Fixture::new().await;
    let (renamed, _, _) = fx
        .track(
            "Heroes",
            &format!("01 - Heroes [{MBID}].flac"),
            Some(MBID),
            Some(MBID),
            true,
        )
        .await;
    // Legítimos: ediciones reales, sufijo de servicio, sin sufijo.
    fx.track(
        "Heroes (Live)",
        "02 - Heroes [Live].flac",
        None,
        Some("Live"),
        false,
    )
    .await;
    fx.track("Sky", "03 - Sky [Qobuz 12345].flac", None, None, false)
        .await;
    fx.track("Plain", "04 - Plain.flac", Some(MBID), None, false)
        .await;
    // UUID entre corchetes sin ninguna señal propia: no es demostrable, no se lista.
    fx.track(
        "Mystery",
        "05 - Mystery [0f3c7b4e-2a1d-4c8e-9b6f-1d2e3f4a5b6c].flac",
        Some(MBID),
        None,
        false,
    )
    .await;

    let plan = plan_uuid_rename_revert(&fx.db).await.unwrap();

    assert!(plan.dry_run);
    assert_eq!(plan.items.len(), 1, "{:#?}", plan.items);
    let item = &plan.items[0];
    assert_eq!(item.track_id, renamed);
    assert_eq!(item.status, "ready");
    assert_eq!(item.uuid, MBID);
    assert!(item.target_audio_path.ends_with("01 - Heroes.flac"));
    assert!(item
        .target_lrc_path
        .as_deref()
        .unwrap()
        .ends_with("01 - Heroes.lrc"));
    assert!(item.evidence.contains(&"musicbrainz_id".to_string()));
    assert!(item.baseline.is_some());
    // Planear no cambia nada.
    assert!(fx.root.join(format!("01 - Heroes [{MBID}].flac")).exists());
}

#[tokio::test]
async fn a_stale_uuid_disambiguator_on_an_already_clean_file_is_listed_db_only() {
    let fx = Fixture::new().await;
    let (track_id, _, _) = fx
        .track("Heroes", "01 - Heroes.flac", None, Some(MBID), false)
        .await;

    let plan = plan_uuid_rename_revert(&fx.db).await.unwrap();
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].status, "db_only");

    let report = execute_uuid_rename_revert(&fx.db, plan).await.unwrap();
    assert_eq!(report.total_restored, 1);
    let (_, dl_dis, track_dis) = fx.db_state(track_id).await;
    assert_eq!((dl_dis, track_dis), (None, None));
    assert!(fx.root.join("01 - Heroes.flac").exists());
}

#[tokio::test]
async fn confirmed_restore_renames_audio_and_lrc_and_keeps_the_db_coherent() {
    let fx = Fixture::new().await;
    let renamed = format!("01 - Heroes [{MBID}].flac");
    let (track_id, download_id, old_path) = fx
        .track("Heroes", &renamed, Some(MBID), Some(MBID), true)
        .await;
    let audio_before = std::fs::read(&old_path).unwrap();
    let lrc_before = std::fs::read(old_path.with_extension("lrc")).unwrap();

    let plan = plan_uuid_rename_revert(&fx.db).await.unwrap();
    let report = execute_uuid_rename_revert(&fx.db, plan).await.unwrap();

    assert!(!report.dry_run);
    assert_eq!(report.total_restored, 1, "{:?}", report);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(names(&fx.root), ["01 - Heroes.flac", "01 - Heroes.lrc"]);
    assert_eq!(
        std::fs::read(fx.root.join("01 - Heroes.flac")).unwrap(),
        audio_before
    );
    assert_eq!(
        std::fs::read(fx.root.join("01 - Heroes.lrc")).unwrap(),
        lrc_before
    );

    let (file_path, dl_dis, track_dis) = fx.db_state(track_id).await;
    assert_eq!(
        file_path,
        fx.root.join("01 - Heroes.flac").to_string_lossy()
    );
    assert_eq!((dl_dis, track_dis), (None, None));

    // Queda rastro de auditoría de la reparación.
    let audited: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM repair_history WHERE download_id = ? AND provenance = 'uuid_rename_revert'",
    )
    .bind(download_id)
    .fetch_one(&fx.db)
    .await
    .unwrap();
    assert_eq!(audited, 1);

    // Nada más que restaurar.
    assert!(plan_uuid_rename_revert(&fx.db)
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn a_db_failure_after_the_renames_puts_the_files_back() {
    let fx = Fixture::new().await;
    let renamed = format!("01 - Heroes [{MBID}].flac");
    let (track_id, _, old_path) = fx
        .track("Heroes", &renamed, Some(MBID), Some(MBID), true)
        .await;
    let before = names(&fx.root);
    let (path_before, _, _) = fx.db_state(track_id).await;

    // La BD rechaza el cambio de ruta: el commit falla con los ficheros ya movidos.
    sqlx::query(
        "CREATE TRIGGER fail_path_update BEFORE UPDATE OF file_path ON downloads
         BEGIN SELECT RAISE(ABORT, 'simulated failure'); END",
    )
    .execute(&fx.db)
    .await
    .unwrap();

    let plan = plan_uuid_rename_revert(&fx.db).await.unwrap();
    let report = execute_uuid_rename_revert(&fx.db, plan).await.unwrap();

    assert_eq!(report.total_restored, 0);
    assert!(
        report.errors.iter().any(|e| e.contains("DB update failed")),
        "{:?}",
        report.errors
    );
    assert_eq!(report.items[0].status, "failed");
    assert!(report.items[0]
        .rollback_state
        .as_deref()
        .unwrap()
        .starts_with("RollbackExecuted"));
    // Disco y BD exactamente como antes.
    assert_eq!(names(&fx.root), before);
    assert!(old_path.exists() && old_path.with_extension("lrc").exists());
    let (path_after, dl_dis, track_dis) = fx.db_state(track_id).await;
    assert_eq!(path_after, path_before);
    assert_eq!(dl_dis.as_deref(), Some(MBID));
    assert_eq!(track_dis.as_deref(), Some(MBID));
}

#[tokio::test]
async fn an_existing_target_is_never_overwritten() {
    let fx = Fixture::new().await;
    let renamed = format!("01 - Heroes [{MBID}].flac");
    let (_, _, old_path) = fx
        .track("Heroes", &renamed, Some(MBID), Some(MBID), false)
        .await;
    let other = fx.root.join("01 - Heroes.flac");
    std::fs::write(&other, b"somebody else's file").unwrap();

    let plan = plan_uuid_rename_revert(&fx.db).await.unwrap();
    assert_eq!(plan.items[0].status, "conflict_target_exists");

    let report = execute_uuid_rename_revert(&fx.db, plan).await.unwrap();
    assert_eq!(report.total_restored, 0);
    assert_eq!(std::fs::read(&other).unwrap(), b"somebody else's file");
    assert!(old_path.exists());
}

#[tokio::test]
async fn a_file_changed_after_the_review_is_not_touched() {
    let fx = Fixture::new().await;
    let renamed = format!("01 - Heroes [{MBID}].flac");
    let (track_id, _, old_path) = fx
        .track("Heroes", &renamed, Some(MBID), Some(MBID), false)
        .await;

    let plan = plan_uuid_rename_revert(&fx.db).await.unwrap();
    std::fs::write(&old_path, b"edited after the plan was reviewed").unwrap();

    let report = execute_uuid_rename_revert(&fx.db, plan).await.unwrap();
    assert_eq!(report.items[0].status, "repair_input_changed");
    assert!(old_path.exists());
    assert!(!fx.root.join("01 - Heroes.flac").exists());
    let (_, dl_dis, _) = fx.db_state(track_id).await;
    assert_eq!(dl_dis.as_deref(), Some(MBID));
}

#[tokio::test]
async fn paths_inside_the_posted_plan_do_not_decide_where_files_go() {
    let fx = Fixture::new().await;
    let renamed = format!("01 - Heroes [{MBID}].flac");
    let (_, _, old_path) = fx
        .track("Heroes", &renamed, Some(MBID), Some(MBID), false)
        .await;
    let elsewhere = fx.root.join("elsewhere.flac");

    let mut plan: UuidRenameRevertReport = plan_uuid_rename_revert(&fx.db).await.unwrap();
    plan.items[0].target_audio_path = elsewhere.to_string_lossy().to_string();
    let report = execute_uuid_rename_revert(&fx.db, plan).await.unwrap();

    assert_eq!(report.total_restored, 1);
    assert!(!elsewhere.exists());
    assert!(fx.root.join("01 - Heroes.flac").exists());
    assert!(!old_path.exists());
}

#[tokio::test]
async fn a_plan_for_a_row_that_moved_on_is_rejected() {
    let fx = Fixture::new().await;
    let renamed = format!("01 - Heroes [{MBID}].flac");
    let (track_id, _, old_path) = fx
        .track("Heroes", &renamed, Some(MBID), Some(MBID), false)
        .await;
    let plan = plan_uuid_rename_revert(&fx.db).await.unwrap();

    // El ledger apunta a otra ruta (p. ej. otra descarga) antes de ejecutar.
    sqlx::query(
        "UPDATE downloads SET file_path = '/elsewhere/01 - Heroes.flac' WHERE track_id = ?",
    )
    .bind(track_id)
    .execute(&fx.db)
    .await
    .unwrap();
    let report = execute_uuid_rename_revert(&fx.db, plan).await.unwrap();
    assert_eq!(report.items[0].status, "repair_input_changed");
    assert!(old_path.exists());
}

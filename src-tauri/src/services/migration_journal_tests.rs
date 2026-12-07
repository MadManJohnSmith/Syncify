//! Journal y undo de migración (M07a, #425) contra el esquema real: todas las
//! migraciones sobre `:memory:` y, para el upgrade, el migrador truncado en
//! 0123 con jobs, ítems y cuentas ya escritos antes de aplicar 0124.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Mutex;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::*;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn pool_through(max_version: Option<i64>) -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("FK activas");
    run_migrator(&pool, max_version).await;
    pool
}

async fn run_migrator(pool: &Pool<Sqlite>, max_version: Option<i64>) {
    let migrator = Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| max_version.is_none_or(|max| m.version <= max))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    migrator.run(pool).await.expect("migraciones reales");
}

async fn seed_account(pool: &Pool<Sqlite>, label: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         SELECT id, ?, ? FROM services WHERE name = 'qobuz' RETURNING id",
    )
    .bind(label)
    .bind(format!("{label}@example.test"))
    .fetch_one(pool)
    .await
    .expect("cuenta")
}

async fn seed_job(pool: &Pool<Sqlite>, job_id: &str, status: &str, account: Option<i64>) {
    sqlx::query(
        "INSERT INTO migration_jobs
             (id, source_service, destination_service, options, status, destination_account_id)
         VALUES (?, 'spotify', 'qobuz', '{}', ?, ?)",
    )
    .bind(job_id)
    .bind(status)
    .bind(account)
    .execute(pool)
    .await
    .expect("job");
}

async fn seed_item(pool: &Pool<Sqlite>, job_id: &str, source_id: &str, kind: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO migration_items
             (job_id, kind, source_track_id, source_track_title, source_track_artist, status)
         VALUES (?, ?, ?, 'Title', 'Artist', 'transferred') RETURNING id",
    )
    .bind(job_id)
    .bind(kind)
    .bind(source_id)
    .fetch_one(pool)
    .await
    .expect("ítem")
}

fn entry<'a>(
    job_id: &'a str,
    account: Option<i64>,
    collection: JournalCollection,
    destination_id: &'a str,
    preexistence: Preexistence,
) -> NewJournalEntry<'a> {
    NewJournalEntry {
        job_id,
        item_id: None,
        destination_service: "qobuz",
        destination_account_id: account,
        collection,
        container_id: None,
        destination_id,
        preexistence,
    }
}

/// Gateway falso: guarda lo que se le pidió quitar y falla o no soporta lo que
/// el test le diga.
struct FakeUndoGateway {
    account_id: i64,
    unsupported: HashSet<JournalCollection>,
    failing: HashSet<String>,
    removed: Mutex<Vec<(JournalCollection, String)>>,
}

impl FakeUndoGateway {
    fn new(account_id: i64) -> Self {
        Self {
            account_id,
            unsupported: HashSet::new(),
            failing: HashSet::new(),
            removed: Mutex::new(Vec::new()),
        }
    }

    fn removed(&self) -> Vec<(JournalCollection, String)> {
        self.removed.lock().unwrap().clone()
    }
}

impl UndoGateway for FakeUndoGateway {
    fn destination_service(&self) -> &str {
        "qobuz"
    }

    fn destination_account_id(&self) -> i64 {
        self.account_id
    }

    fn supports(&self, collection: JournalCollection) -> bool {
        !self.unsupported.contains(&collection)
    }

    async fn remove(&self, entry: &JournalEntry) -> Result<(), String> {
        if self.failing.contains(&entry.destination_id) {
            return Err(format!("HTTP 403 removing {}", entry.destination_id));
        }
        self.removed
            .lock()
            .unwrap()
            .push((entry.collection, entry.destination_id.clone()));
        Ok(())
    }
}

#[tokio::test]
async fn journal_lists_what_the_job_wrote_with_destination_and_account() {
    let pool = pool_through(None).await;
    let account = seed_account(&pool, "dest").await;
    seed_job(&pool, "job", "completed", Some(account)).await;
    let item = seed_item(&pool, "job", "sp-1", "track").await;

    let mut track = entry(
        "job",
        Some(account),
        JournalCollection::Tracks,
        "qb-1",
        Preexistence::Created,
    );
    track.item_id = Some(item);
    record_journal_entry(&pool, &track).await.unwrap();
    record_journal_entry(
        &pool,
        &entry(
            "job",
            Some(account),
            JournalCollection::Playlists,
            "pl-9",
            Preexistence::Created,
        ),
    )
    .await
    .unwrap();

    let journal = list_journal(&pool, "job").await.unwrap();
    assert_eq!(journal.len(), 2);
    assert_eq!(journal[0].item_id, Some(item));
    assert_eq!(journal[0].destination_service, "qobuz");
    assert_eq!(journal[0].destination_account_id, Some(account));
    assert_eq!(journal[0].collection, JournalCollection::Tracks);
    assert_eq!(journal[0].destination_id, "qb-1");
    assert_eq!(journal[0].container_id, None);
    assert_eq!(journal[0].preexistence, Preexistence::Created);
    assert_eq!(journal[0].state, JournalState::Active);
    assert_eq!(journal[1].collection, JournalCollection::Playlists);
    assert!(list_journal(&pool, "other-job").await.unwrap().is_empty());
}

#[tokio::test]
async fn recording_is_idempotent_and_keeps_the_first_observation() {
    let pool = pool_through(None).await;
    let account = seed_account(&pool, "dest").await;
    seed_job(&pool, "job", "completed", Some(account)).await;

    // Creada por el job y vista otra vez (misma pista en dos playlists de
    // origen): sigue siendo creada, una sola fila.
    let created = entry(
        "job",
        Some(account),
        JournalCollection::Tracks,
        "qb-1",
        Preexistence::Created,
    );
    let first = record_journal_entry(&pool, &created).await.unwrap();
    let again = record_journal_entry(
        &pool,
        &entry(
            "job",
            Some(account),
            JournalCollection::Tracks,
            "qb-1",
            Preexistence::Preexisting,
        ),
    )
    .await
    .unwrap();
    assert_eq!(first, again);

    // Vista primero como preexistente: nunca se promueve a deshacible.
    record_journal_entry(
        &pool,
        &entry(
            "job",
            Some(account),
            JournalCollection::Tracks,
            "qb-2",
            Preexistence::Preexisting,
        ),
    )
    .await
    .unwrap();
    record_journal_entry(
        &pool,
        &entry(
            "job",
            Some(account),
            JournalCollection::Tracks,
            "qb-2",
            Preexistence::Created,
        ),
    )
    .await
    .unwrap();

    // El mismo id en otra colección es otro objeto del destino.
    record_journal_entry(
        &pool,
        &entry(
            "job",
            Some(account),
            JournalCollection::Albums,
            "qb-1",
            Preexistence::Created,
        ),
    )
    .await
    .unwrap();

    let journal = list_journal(&pool, "job").await.unwrap();
    let by_key: Vec<_> = journal
        .iter()
        .map(|e| (e.collection, e.destination_id.as_str(), e.preexistence))
        .collect();
    assert_eq!(
        by_key,
        vec![
            (JournalCollection::Tracks, "qb-1", Preexistence::Created),
            (JournalCollection::Tracks, "qb-2", Preexistence::Preexisting),
            (JournalCollection::Albums, "qb-1", Preexistence::Created),
        ]
    );
}

#[tokio::test]
async fn playlist_tracks_are_keyed_by_their_playlist() {
    let pool = pool_through(None).await;
    let account = seed_account(&pool, "dest").await;
    seed_job(&pool, "job", "completed", Some(account)).await;

    let mut in_a = entry(
        "job",
        Some(account),
        JournalCollection::PlaylistTracks,
        "qb-1",
        Preexistence::Unknown,
    );
    let missing_container = record_journal_entry(&pool, &in_a).await;
    assert!(missing_container.is_err());

    in_a.container_id = Some("pl-a");
    let mut in_b = in_a.clone();
    in_b.container_id = Some("pl-b");
    let a = record_journal_entry(&pool, &in_a).await.unwrap();
    let b = record_journal_entry(&pool, &in_b).await.unwrap();
    assert_ne!(a, b);
    assert_eq!(record_journal_entry(&pool, &in_a).await.unwrap(), a);

    let mut favorite_with_container = entry(
        "job",
        Some(account),
        JournalCollection::Tracks,
        "qb-1",
        Preexistence::Created,
    );
    favorite_with_container.container_id = Some("pl-a");
    assert!(record_journal_entry(&pool, &favorite_with_container)
        .await
        .is_err());

    let journal = list_journal(&pool, "job").await.unwrap();
    assert_eq!(journal.len(), 2);
    assert_eq!(journal[0].container_id.as_deref(), Some("pl-a"));
    assert_eq!(journal[0].preexistence, Preexistence::Unknown);
}

/// Criterio central del issue: el undo quita solo lo creado y respeta lo
/// preexistente, con los dos presentes en el mismo job.
#[tokio::test]
async fn undo_removes_only_what_the_job_created_and_keeps_preexisting() {
    let pool = pool_through(None).await;
    let account = seed_account(&pool, "dest").await;
    seed_job(&pool, "job", "completed", Some(account)).await;
    for (collection, id, preexistence) in [
        (
            JournalCollection::Tracks,
            "created-track",
            Preexistence::Created,
        ),
        (
            JournalCollection::Tracks,
            "user-track",
            Preexistence::Preexisting,
        ),
        (
            JournalCollection::Albums,
            "created-album",
            Preexistence::Created,
        ),
        (
            JournalCollection::Artists,
            "user-artist",
            Preexistence::Preexisting,
        ),
        (
            JournalCollection::Playlists,
            "created-pl",
            Preexistence::Created,
        ),
        (
            JournalCollection::Playlists,
            "user-pl",
            Preexistence::Preexisting,
        ),
    ] {
        record_journal_entry(
            &pool,
            &entry("job", Some(account), collection, id, preexistence),
        )
        .await
        .unwrap();
    }
    let mut appended = entry(
        "job",
        Some(account),
        JournalCollection::PlaylistTracks,
        "appended",
        Preexistence::Unknown,
    );
    appended.container_id = Some("user-pl");
    record_journal_entry(&pool, &appended).await.unwrap();

    let plan = prepare_undo(&pool, "job").await.unwrap();
    let planned: Vec<_> = plan
        .to_undo
        .iter()
        .map(|e| e.destination_id.as_str())
        .collect();
    assert_eq!(
        planned,
        vec!["created-pl", "created-track", "created-album"]
    );
    let skipped: Vec<_> = plan
        .skipped
        .iter()
        .map(|s| (s.entry.destination_id.as_str(), s.reason))
        .collect();
    assert_eq!(
        skipped,
        vec![
            ("user-track", UndoSkipReason::Preexisting),
            ("user-artist", UndoSkipReason::Preexisting),
            ("user-pl", UndoSkipReason::Preexisting),
            ("appended", UndoSkipReason::UnknownPreexistence),
        ]
    );

    let gateway = FakeUndoGateway::new(account);
    let report = execute_undo(&pool, "job", &gateway).await.unwrap();
    assert_eq!(
        gateway.removed(),
        vec![
            (JournalCollection::Playlists, "created-pl".to_string()),
            (JournalCollection::Tracks, "created-track".to_string()),
            (JournalCollection::Albums, "created-album".to_string()),
        ]
    );
    assert_eq!(report.undone, 3);
    assert_eq!(report.failed, 0);
    assert_eq!(report.skipped_preexisting, 3);
    assert_eq!(report.skipped_unknown, 1);

    for row in list_journal(&pool, "job").await.unwrap() {
        let expected = if row.preexistence == Preexistence::Created {
            JournalState::Undone
        } else {
            JournalState::Active
        };
        assert_eq!(row.state, expected, "{}", row.destination_id);
    }

    // Un segundo undo no vuelve a tocar el destino.
    let gateway = FakeUndoGateway::new(account);
    let again = execute_undo(&pool, "job", &gateway).await.unwrap();
    assert!(gateway.removed().is_empty());
    assert_eq!(again.undone, 0);
    assert_eq!(again.skipped_already_undone, 3);
}

#[tokio::test]
async fn undo_failures_are_recorded_per_item_and_retried() {
    let pool = pool_through(None).await;
    let account = seed_account(&pool, "dest").await;
    seed_job(&pool, "job", "completed", Some(account)).await;
    for (collection, id) in [
        (JournalCollection::Tracks, "ok-track"),
        (JournalCollection::Tracks, "rejected-track"),
        (JournalCollection::Artists, "unfollowable"),
    ] {
        record_journal_entry(
            &pool,
            &entry("job", Some(account), collection, id, Preexistence::Created),
        )
        .await
        .unwrap();
    }

    let mut gateway = FakeUndoGateway::new(account);
    gateway.failing.insert("rejected-track".to_string());
    gateway.unsupported.insert(JournalCollection::Artists);
    let report = execute_undo(&pool, "job", &gateway).await.unwrap();
    assert_eq!(
        (report.undone, report.failed, report.unsupported),
        (1, 1, 1)
    );
    let rejected = report
        .items
        .iter()
        .find(|item| item.destination_id == "rejected-track")
        .unwrap();
    assert_eq!(rejected.state, JournalState::UndoFailed);
    assert_eq!(
        rejected.error.as_deref(),
        Some("HTTP 403 removing rejected-track")
    );

    let failures = list_undo_failures(&pool, "job").await.unwrap();
    let failures: Vec<_> = failures
        .iter()
        .map(|e| (e.destination_id.as_str(), e.state, e.undo_error.is_some()))
        .collect();
    assert_eq!(
        failures,
        vec![
            ("rejected-track", JournalState::UndoFailed, true),
            ("unfollowable", JournalState::UndoUnsupported, true),
        ]
    );
    assert!(list_journal(&pool, "job")
        .await
        .unwrap()
        .iter()
        .all(|e| e.undo_attempted_at.is_some()));

    // El siguiente intento reintenta lo fallido y deja lo ya deshecho.
    let gateway = FakeUndoGateway::new(account);
    let retry = execute_undo(&pool, "job", &gateway).await.unwrap();
    assert_eq!(
        gateway.removed(),
        vec![
            (JournalCollection::Tracks, "rejected-track".to_string()),
            (JournalCollection::Artists, "unfollowable".to_string()),
        ]
    );
    assert_eq!((retry.undone, retry.skipped_already_undone), (2, 1));
    assert!(list_undo_failures(&pool, "job").await.unwrap().is_empty());
    let cleared = list_journal(&pool, "job").await.unwrap();
    assert!(cleared.iter().all(|e| e.undo_error.is_none()));
}

#[tokio::test]
async fn undo_refuses_another_account_and_unfinished_jobs() {
    let pool = pool_through(None).await;
    let account = seed_account(&pool, "dest").await;
    let other = seed_account(&pool, "other").await;
    seed_job(&pool, "job", "completed", Some(account)).await;
    seed_job(&pool, "running-job", "running", Some(account)).await;
    record_journal_entry(
        &pool,
        &entry(
            "job",
            Some(account),
            JournalCollection::Tracks,
            "qb-1",
            Preexistence::Created,
        ),
    )
    .await
    .unwrap();

    let gateway = FakeUndoGateway::new(other);
    assert!(execute_undo(&pool, "job", &gateway).await.is_err());
    assert!(gateway.removed().is_empty());
    assert_eq!(
        list_journal(&pool, "job").await.unwrap()[0].state,
        JournalState::Active
    );

    assert!(prepare_undo(&pool, "running-job").await.is_err());
    assert!(prepare_undo(&pool, "missing-job").await.is_err());
}

/// Mina de AGENTS: una BD recién migrada no demuestra el upgrade. Aquí 0124
/// se aplica sobre una BD en 0123 con datos previos.
#[tokio::test]
async fn upgrade_from_0123_keeps_history_and_journals_new_writes() {
    let pool = pool_through(Some(123)).await;
    let account = seed_account(&pool, "dest").await;
    seed_job(&pool, "legacy-job", "completed", Some(account)).await;
    let item = seed_item(&pool, "legacy-job", "sp-1", "track").await;
    seed_job(&pool, "orphan-job", "completed", None).await;

    run_migrator(&pool, None).await;

    let applied: i64 = sqlx::query_scalar("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(applied >= 124);
    let items: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM migration_items WHERE job_id = ?")
        .bind("legacy-job")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(items, 1);

    // Un job previo a 0124 no tiene journal: su undo está vacío, no inventado.
    let plan = prepare_undo(&pool, "legacy-job").await.unwrap();
    assert!(plan.to_undo.is_empty() && plan.skipped.is_empty());

    let mut created = entry(
        "legacy-job",
        Some(account),
        JournalCollection::Tracks,
        "qb-1",
        Preexistence::Created,
    );
    created.item_id = Some(item);
    record_journal_entry(&pool, &created).await.unwrap();
    record_journal_entry(
        &pool,
        &entry(
            "orphan-job",
            None,
            JournalCollection::Tracks,
            "qb-2",
            Preexistence::Created,
        ),
    )
    .await
    .unwrap();

    // Las restricciones de 0124 rigen sobre la BD actualizada.
    let bad_collection = sqlx::query(
        "INSERT INTO migration_journal (job_id, destination_service, collection, destination_id)
         VALUES ('legacy-job', 'qobuz', 'podcasts', 'x')",
    )
    .execute(&pool)
    .await;
    assert!(bad_collection.is_err());
    let missing_job = sqlx::query(
        "INSERT INTO migration_journal (job_id, destination_service, collection, destination_id)
         VALUES ('no-such-job', 'qobuz', 'tracks', 'x')",
    )
    .execute(&pool)
    .await;
    assert!(missing_job.is_err());

    // Sin cuenta de destino no hay undo a ciegas en otra cuenta.
    let orphan = prepare_undo(&pool, "orphan-job").await.unwrap();
    assert!(orphan.to_undo.is_empty());
    assert_eq!(orphan.skipped[0].reason, UndoSkipReason::AccountMissing);

    // Borrar la cuenta conserva el journal y bloquea su undo.
    sqlx::query("DELETE FROM accounts WHERE id = ?")
        .bind(account)
        .execute(&pool)
        .await
        .unwrap();
    let after_delete = prepare_undo(&pool, "legacy-job").await.unwrap();
    assert_eq!(after_delete.skipped.len(), 1);
    assert_eq!(
        after_delete.skipped[0].reason,
        UndoSkipReason::AccountMissing
    );

    // Borrar el job se lleva su journal.
    sqlx::query("DELETE FROM migration_jobs WHERE id = 'legacy-job'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(list_journal(&pool, "legacy-job").await.unwrap().is_empty());
}

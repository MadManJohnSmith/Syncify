use super::*;

/// Base en fichero, como la de la app: la copia se abre y se verifica.
async fn pool(dir: &tempfile::TempDir) -> SqlitePool {
    let path = dir.path().join("syncify.db");
    crate::db::populate_migrated_file_db(&path)
        .await
        .expect("plantilla");
    crate::db::connect_pool(&format!("sqlite://{}?mode=rwc", path.display()))
        .await
        .expect("db")
}

async fn exec(db: &SqlitePool, sql: &str) {
    sqlx::query(sql).execute(db).await.expect(sql);
}

async fn scalar(db: &SqlitePool, sql: &str) -> Option<String> {
    sqlx::query_scalar(sql).fetch_one(db).await.expect(sql)
}

async fn seed(db: &SqlitePool) {
    for sql in [
        "INSERT INTO accounts (id, service_id, display_name, email) \
         SELECT 900, id, 'a', 'a@x' FROM services WHERE name = 'apple_music'",
        "INSERT INTO albums (id, title, release_date) VALUES \
         (1, 'Sentinel', '1970-01-01'), (2, 'Future', '2500-12-31'), \
         (3, 'Old', '1969-09-26'), (4, 'Stamp', '981158400')",
        "INSERT INTO tracks (id, title, isrc) VALUES \
         (1, 'Dashed', 'us-um7-16-07007'), (2, 'Apple', NULL), (3, 'No item', NULL)",
        "INSERT INTO library_entries (account_id, track_id) VALUES (900, 2), (900, 3)",
        "INSERT INTO library_memberships (account_id, track_id, collection_type, provider_item) \
         VALUES (900, 2, 'favorite', 'i.ABC')",
    ] {
        exec(db, sql).await;
    }
}

#[tokio::test]
async fn preview_counts_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let db = pool(&dir).await;
    seed(&db).await;
    let report = preview(&db).await.unwrap();
    assert_eq!(report.isrc_fixable, 1);
    assert_eq!(report.dates_fixable, 3);
    assert_eq!(report.apple_fixable, 1);
    assert_eq!(report.apple_unresolved, 1);
    assert_eq!(
        scalar(&db, "SELECT isrc FROM tracks WHERE id = 1")
            .await
            .as_deref(),
        Some("us-um7-16-07007")
    );
}

#[tokio::test]
async fn apply_backs_up_fixes_and_deletes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let db = pool(&dir).await;
    seed(&db).await;
    let backup = dir.path().join("before.db.bak");

    let applied = apply(&db, &backup).await.unwrap();

    assert!(backup.is_file());
    assert_eq!(applied.after.fixable(), 0);
    assert_eq!(applied.after.apple_unresolved, 1);
    assert_eq!(
        scalar(&db, "SELECT isrc FROM tracks WHERE id = 1")
            .await
            .as_deref(),
        Some("USUM71607007")
    );
    assert_eq!(
        scalar(&db, "SELECT release_date FROM albums WHERE id = 1").await,
        None
    );
    assert_eq!(
        scalar(&db, "SELECT release_date FROM albums WHERE id = 2").await,
        None
    );
    assert_eq!(
        scalar(&db, "SELECT release_date FROM albums WHERE id = 3")
            .await
            .as_deref(),
        Some("1969-09-26")
    );
    assert_eq!(
        scalar(&db, "SELECT release_date FROM albums WHERE id = 4")
            .await
            .as_deref(),
        Some("2001-02-03")
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT service_track_id FROM track_sources WHERE track_id = 2"
        )
        .await
        .as_deref(),
        Some("i.ABC")
    );
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(rows, 3);

    // Segunda pasada: nada que hacer y ni siquiera copia.
    let again = apply(&db, &dir.path().join("again.db.bak")).await.unwrap();
    assert_eq!(again.backup, None);
}

#[tokio::test]
async fn an_isrc_already_taken_is_left_for_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let db = pool(&dir).await;
    exec(
        &db,
        "INSERT INTO tracks (title, isrc) VALUES ('A', 'USUM71607007'), ('B', 'US-UM7-16-07007')",
    )
    .await;
    let report = preview(&db).await.unwrap();
    assert_eq!((report.isrc_fixable, report.isrc_conflicts), (0, 1));
    assert_eq!(report.duplicate_groups, 1);
}

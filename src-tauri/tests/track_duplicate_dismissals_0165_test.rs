//! DT-B (#516): «no es duplicado» sobre una BD que sube desde 0164.

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use syncify_tauri_lib::services::track_duplicates::{
    dismiss_duplicates, list_clusters, list_dismissals, undo_dismissal, DismissalGroup,
};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

fn migrator_through(max_version: i64) -> Migrator {
    Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|migration| migration.version <= max_version)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    }
}

async fn track(pool: &SqlitePool, title: &str, isrc: Option<&str>, print: Option<&str>) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc, acoustid_fingerprint) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(title)
    .bind(isrc)
    .bind(print)
    .fetch_one(pool)
    .await
    .expect("track")
}

/// Clústeres tal como los cuentan el filtro de Library y el contador (vista).
async fn clusters(pool: &SqlitePool) -> Vec<Vec<i64>> {
    let listed: Vec<Vec<i64>> = list_clusters(pool)
        .await
        .expect("clusters")
        .into_iter()
        .map(|cluster| cluster.track_ids)
        .collect();
    let counted: i64 =
        sqlx::query_scalar("SELECT COUNT(DISTINCT cluster_id) FROM track_duplicate_clusters")
            .fetch_one(pool)
            .await
            .expect("counter");
    assert_eq!(counted as usize, listed.len());
    listed
}

async fn log(pool: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT decision FROM decision_log WHERE family = 'track_duplicate' ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .expect("decision log")
}

fn group(ids: &[i64], reason: &str, key: &str) -> DismissalGroup {
    DismissalGroup {
        track_ids: ids.to_vec(),
        reason: reason.to_string(),
        key_value: key.to_string(),
    }
}

#[tokio::test]
async fn upgraded_database_dismisses_and_restores_strong_key_clusters() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pool = SqlitePoolOptions::new()
        .connect_with(
            SqliteConnectOptions::new()
                .filename(dir.path().join("upgrade.db"))
                .create_if_missing(true),
        )
        .await
        .expect("pool");
    migrator_through(164).run(&pool).await.expect("0164");

    let pair = [
        track(&pool, "Pair", Some("USABC1234567"), None).await,
        track(&pool, "Pair", Some("US-ABC-12-34567"), None).await,
    ];
    let trio = [
        track(&pool, "Trio", None, Some("print")).await,
        track(&pool, "Trio", None, Some("print")).await,
        track(&pool, "Trio", None, Some("print")).await,
    ];

    MIGRATOR.run(&pool).await.expect("0165 over existing data");
    assert_eq!(clusters(&pool).await, vec![pair.to_vec(), trio.to_vec()]);

    let pair_group = group(&[pair[1], pair[0]], "isrc", "USABC1234567");
    assert_eq!(
        dismiss_duplicates(&pool, std::slice::from_ref(&pair_group))
            .await
            .expect("dismiss pair"),
        1
    );
    assert_eq!(clusters(&pool).await, vec![trio.to_vec()]);
    assert_eq!(log(&pool).await, vec!["dismissed"]);
    let shown: (String, i64, i64, String) = sqlx::query_as(
        "SELECT json_type(shown, '$.tracks'), json_extract(shown, '$.tracks[0]'),
                json_extract(shown, '$.tracks[1]'), json_type(shown, '$.details')
         FROM decision_log WHERE family = 'track_duplicate'",
    )
    .fetch_one(&pool)
    .await
    .expect("shown");
    assert_eq!(shown, ("array".into(), pair[0], pair[1], "array".into()));
    assert_eq!(
        dismiss_duplicates(&pool, &[pair_group])
            .await
            .expect("repeat"),
        0,
        "a second dismissal writes nothing"
    );
    assert_eq!(log(&pool).await, vec!["dismissed"]);

    assert_eq!(
        dismiss_duplicates(&pool, &[group(&trio, "fingerprint", "print")])
            .await
            .expect("dismiss trio"),
        3
    );
    assert!(clusters(&pool).await.is_empty(), "no transitive edge left");

    let dismissed = list_dismissals(&pool, false).await.expect("list");
    let pair_row = dismissed
        .iter()
        .find(|row| row.track_id == pair[0])
        .expect("pair row");
    let restored = undo_dismissal(&pool, pair_row.id).await.expect("undo");
    assert_eq!(
        (restored.track_id, restored.linked_track_id),
        (pair[0], pair[1])
    );
    assert!(restored.undone_at.is_some());
    assert!(undo_dismissal(&pool, pair_row.id).await.is_err());
    assert!(undo_dismissal(&pool, 9_999).await.is_err());
    assert_eq!(clusters(&pool).await, vec![pair.to_vec()]);
    assert_eq!(log(&pool).await.last().map(String::as_str), Some("undone"));

    // Borrar una pista no borra la historia.
    sqlx::query("DELETE FROM tracks WHERE id = ?")
        .bind(trio[0])
        .execute(&pool)
        .await
        .expect("delete track");
    let all = list_dismissals(&pool, true).await.expect("history");
    assert_eq!(all.len(), 4);
    assert!(all
        .iter()
        .any(|row| row.track_id == trio[0] && row.track_title.is_none()));
}

#[tokio::test]
async fn a_group_that_no_longer_shares_the_key_writes_nothing() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let first = track(&pool, "A", None, Some("p")).await;
    let second = track(&pool, "B", None, Some("p")).await;
    let other = track(&pool, "C", None, Some("q")).await;

    let result = dismiss_duplicates(
        &pool,
        &[
            group(&[first, second], "fingerprint", "p"),
            group(&[first, other], "fingerprint", "p"),
        ],
    )
    .await;

    assert!(result.is_err());
    assert!(list_dismissals(&pool, true).await.expect("list").is_empty());
}

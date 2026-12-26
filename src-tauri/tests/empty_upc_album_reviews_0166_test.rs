//! ADR-0027 §6: álbumes vacíos con UPC en Reviews, sobre una BD que sube desde
//! 0165.

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use syncify_tauri_lib::services::empty_upc_albums::{decide, list, undo, AlbumReviewDecision};
use syncify_tauri_lib::services::library_dedup::UpcTwinClass;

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

async fn album(pool: &SqlitePool, title: &str, upc: Option<&str>, tracks: usize) -> i64 {
    let id: i64 = sqlx::query_scalar("INSERT INTO albums (title, upc) VALUES (?, ?) RETURNING id")
        .bind(title)
        .bind(upc)
        .fetch_one(pool)
        .await
        .expect("album");
    for n in 0..tracks {
        sqlx::query("INSERT INTO tracks (title, album_id) VALUES (?, ?)")
            .bind(format!("{title} {n}"))
            .bind(id)
            .execute(pool)
            .await
            .expect("track");
    }
    id
}

async fn log(pool: &SqlitePool) -> Vec<(String, i64)> {
    sqlx::query_as(
        "SELECT decision, subject_id FROM decision_log WHERE family = 'empty_upc_album' ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .expect("decision log")
}

#[tokio::test]
async fn upgraded_database_classifies_decides_and_undoes_without_deleting() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pool = SqlitePoolOptions::new()
        .connect_with(
            SqliteConnectOptions::new()
                .filename(dir.path().join("upgrade.db"))
                .create_if_missing(true),
        )
        .await
        .expect("pool");
    migrator_through(165).run(&pool).await.expect("0165");

    let twin = album(&pool, "Twin", Some("00111"), 2).await;
    let linkable = album(&pool, "Linkable", Some("111"), 0).await;
    album(&pool, "Two A", Some("222"), 1).await;
    album(&pool, "Two B", Some("222"), 1).await;
    let several = album(&pool, "Several", Some("222"), 0).await;
    let spotify_twin = album(&pool, "Other id", Some("333"), 1).await;
    let conflicting = album(&pool, "Conflict", Some("333"), 0).await;
    for (id, spotify) in [(spotify_twin, "a"), (conflicting, "b")] {
        sqlx::query("UPDATE albums SET spotify_id = ? WHERE id = ?")
            .bind(spotify)
            .bind(id)
            .execute(&pool)
            .await
            .expect("spotify id");
    }
    let lonely = album(&pool, "Lonely stub", Some("444"), 0).await;
    sqlx::query("UPDATE albums SET is_stub = 1 WHERE id = ?")
        .bind(lonely)
        .execute(&pool)
        .await
        .expect("stub");
    // Fuera de la cola: sin UPC, o con una pista solo enlazada.
    album(&pool, "No barcode", Some("  "), 0).await;
    let linked = album(&pool, "Linked", Some("555"), 0).await;
    sqlx::query(
        "INSERT INTO track_album_links (track_id, album_id) \
         SELECT id, ? FROM tracks LIMIT 1",
    )
    .bind(linked)
    .execute(&pool)
    .await
    .expect("link");
    let albums_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(&pool)
        .await
        .expect("count");

    MIGRATOR.run(&pool).await.expect("0166 over existing data");

    let queue = list(&pool, false, None).await.expect("list");
    let classes: Vec<(i64, UpcTwinClass)> = queue
        .albums
        .iter()
        .map(|row| (row.album.id, row.class))
        .collect();
    assert_eq!(
        classes,
        vec![
            (linkable, UpcTwinClass::Linkable),
            (conflicting, UpcTwinClass::Ambiguous),
            (several, UpcTwinClass::Ambiguous),
            (lonely, UpcTwinClass::NoTwin),
        ]
    );
    assert_eq!(queue.albums[0].twins[0].id, twin);
    assert_eq!((queue.total_pending, queue.decided_count), (4, 0));
    assert_eq!(
        list(&pool, false, Some(1))
            .await
            .expect("page")
            .total_pending,
        4
    );

    let kept = decide(&pool, linkable, AlbumReviewDecision::Kept)
        .await
        .expect("keep");
    decide(&pool, lonely, AlbumReviewDecision::Dismissed)
        .await
        .expect("dismiss");
    assert!(
        decide(&pool, linkable, AlbumReviewDecision::Dismissed)
            .await
            .is_err(),
        "one active decision per album"
    );
    assert!(decide(&pool, twin, AlbumReviewDecision::Kept)
        .await
        .is_err());
    let hidden = list(&pool, false, None).await.expect("list");
    assert_eq!((hidden.total_pending, hidden.decided_count), (2, 2));
    assert!(hidden.decided.is_empty());
    let shown = list(&pool, true, None).await.expect("list");
    assert_eq!(shown.decided.len(), 2);

    undo(&pool, kept.id).await.expect("undo");
    assert!(undo(&pool, kept.id).await.is_err());
    assert_eq!(
        list(&pool, false, None).await.expect("list").total_pending,
        3
    );
    assert_eq!(
        log(&pool).await,
        vec![
            ("kept".to_string(), linkable),
            ("dismissed".to_string(), lonely),
            ("undone".to_string(), linkable),
        ]
    );

    // Otro UPC es otra evidencia: el descarte no se hereda.
    sqlx::query("UPDATE albums SET upc = '999' WHERE id = ?")
        .bind(lonely)
        .execute(&pool)
        .await
        .expect("upc");
    assert_eq!(
        list(&pool, false, None).await.expect("list").total_pending,
        4
    );

    let albums_after: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(&pool)
        .await
        .expect("count");
    assert_eq!(albums_after, albums_before, "no decision deletes an album");
}

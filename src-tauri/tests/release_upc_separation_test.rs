//! Synthetic same-title, different-UPC release separation during sync.
use syncify_tauri_lib::services::enrichment::{
    EnrichmentEngine, OriginTrackMetadata, SyncTrackInput,
};

#[tokio::test]
async fn distinct_upcs_never_merge_same_titled_albums() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let sid: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&db)
        .await
        .unwrap();
    let account: i64 = sqlx::query_scalar("INSERT INTO accounts(service_id, display_name, email) VALUES (?, 'Synthetic', 'synthetic@test.invalid') RETURNING id")
        .bind(sid).fetch_one(&db).await.unwrap();
    let engine = EnrichmentEngine::new();
    let mut albums = Vec::new();
    for (item, upc) in [("edition-1", "000000000001"), ("edition-2", "000000000002")] {
        let result = engine
            .enrich_and_persist_sync_track(
                &db,
                SyncTrackInput {
                    origin_meta: OriginTrackMetadata {
                        title: Some("Same Recording".into()),
                        artist: Some("Synthetic Artist".into()),
                        album_artist: Some("Synthetic Artist".into()),
                        album: Some("Shared Title".into()),
                        isrc: None,
                        barcode: Some(upc.into()),
                        source_name: "qobuz".into(),
                        ..Default::default()
                    },
                    service_track_id: item.into(),
                    service_name: "qobuz".into(),
                    service_id: sid,
                    account_id: account,
                    query_musicbrainz: false,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let album: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = ?")
            .bind(result.track_id)
            .fetch_one(&db)
            .await
            .unwrap();
        albums.push(album);
    }
    assert_ne!(albums[0], albums[1]);
    let upcs: Vec<String> =
        sqlx::query_scalar("SELECT upc FROM albums WHERE title = 'Shared Title' ORDER BY upc")
            .fetch_all(&db)
            .await
            .unwrap();
    assert_eq!(upcs, ["000000000001", "000000000002"]);
}

/// #890: el mismo lanzamiento llegó antes sin UPC (otra importación). La fila
/// con UPC la absorbe, salvo que el total declarado diga que es otra edición.
#[tokio::test]
async fn a_barcoded_release_absorbs_its_unbarcoded_twin() {
    for (declared, joins) in [(0_i64, true), (12, true), (20, false)] {
        let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;
        let sid: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
            .fetch_one(&db)
            .await
            .unwrap();
        let account: i64 = sqlx::query_scalar("INSERT INTO accounts(service_id, display_name, email) VALUES (?, 'Synthetic', 'synthetic@test.invalid') RETURNING id")
            .bind(sid).fetch_one(&db).await.unwrap();
        let artist: i64 = sqlx::query_scalar(
            "INSERT INTO artists (name) VALUES ('Synthetic Artist') RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let twin: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Shared Title') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        sqlx::query("UPDATE albums SET declared_total_tracks = ? WHERE id = ?")
            .bind(declared)
            .bind(twin)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
            .bind(twin)
            .bind(artist)
            .execute(&db)
            .await
            .unwrap();

        let result = EnrichmentEngine::new()
            .enrich_and_persist_sync_track(
                &db,
                SyncTrackInput {
                    origin_meta: OriginTrackMetadata {
                        title: Some("A Song".into()),
                        artist: Some("Synthetic Artist".into()),
                        album_artist: Some("Synthetic Artist".into()),
                        album: Some("Shared Title".into()),
                        track_number: Some(1),
                        track_total: Some(12),
                        barcode: Some("000000000003".into()),
                        source_name: "qobuz".into(),
                        ..Default::default()
                    },
                    service_track_id: "item".into(),
                    service_name: "qobuz".into(),
                    service_id: sid,
                    account_id: account,
                    query_musicbrainz: false,
                    ..Default::default()
                },
            )
            .await
            .unwrap();

        assert_eq!(result.album_id == Some(twin), joins, "declared={declared}");
    }
}

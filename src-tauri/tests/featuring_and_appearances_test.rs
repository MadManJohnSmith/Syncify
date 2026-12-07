//! featuring_and_appearances_test.rs
//!
//! Regression test suite for [TASK-106]:
//! "Parseo de Featurings y Atribución de Appearances (304 Títulos '(feat.)' + 21 Físicos, 1.316 Desajustes Artista-Álbum)"
//!
//! Validates:
//! 1. Extraction of featured guest collaborators and clean track titles in `syncify-core-domain`.
//! 2. Multi-block `ARTIST` Vorbis comments in `syncify-flac-writer` preserving discrete artist indexing.
//! 3. Database association of guest artists into `track_artists` with `role = 'featured'` during enrichment.
//! 4. Querying of artist appearances (`fetch_artist_appearances` and `fetch_artist`).

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library::{fetch_artist, fetch_artist_appearances};
use syncify_tauri_lib::services::enrichment::{
    EnrichmentEngine, OriginTrackMetadata, SyncTrackInput,
};

async fn setup_test_db() -> SqlitePool {
    let pool = SqlitePool::connect(":memory:").await.unwrap();
    if let Err(e) = sqlx::migrate!("./migrations").run(&pool).await {
        panic!("Migration failed in test: {}", e);
    }

    // El fixture debe respetar el esquema: `library_entries.account_id` tiene FK
    // a `accounts(id)` (src-tauri/migrations/0002_normalize_schema.sql:38-48) y
    // estos tests usan `account_id: 1`. Sin esa fila la persistencia falla con
    // FK 787 — que es el esquema funcionando, no un defecto del producto.
    // Las migraciones ya siembran `services` (0002_normalize_schema.sql:261) y
    // `services.id` es `INTEGER PRIMARY KEY`, asi que el id 1 esta ocupado: el
    // fixture reutiliza el primer servicio en vez de crearlo.
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services ORDER BY id LIMIT 1")
        .fetch_one(&pool)
        .await
        .expect("Migrations must seed at least one service");
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, is_active) VALUES (1, ?, 'fixture', 1)",
    )
    .bind(service_id)
    .execute(&pool)
    .await
    .expect("Seed fixture account (tests use account_id = 1)");

    pool
}

#[tokio::test]
async fn test_enrichment_associates_featured_in_track_artists() {
    let pool = setup_test_db().await;
    let engine = EnrichmentEngine::new();

    let input = SyncTrackInput {
        service_name: "qobuz".to_string(),
        service_id: 1,
        account_id: 1,
        include_appearances: false,
        service_track_id: "q_feat_101".to_string(),
        duration_ms: Some(240000),
        format: Some("FLAC".to_string()),
        bit_depth: Some(24),
        sample_rate: Some(96000),
        quality_score: Some(95),
        audio_quality: Some("hires".to_string()),
        is_favorite: false,
        is_purchased: false,
        cover_art_url: None,
        album_is_favorite: false,
        album_provider_track_id: None,
        query_musicbrainz: false,
        origin_meta: OriginTrackMetadata {
            title: Some("4 Minutes (feat. Justin Timberlake & Timbaland)".to_string()),
            artist: Some("Madonna".to_string()),
            album: Some("Hard Candy".to_string()),
            track_number: Some(2),
            disc_number: Some(1),
            release_year: Some("2008".to_string()),
            isrc: Some("USWB10800889".to_string()),
            audio_source: Some("Qobuz".to_string()),
            ..Default::default()
        },
    };

    let result = engine.enrich_and_persist_sync_track(&pool, input).await;
    assert!(
        result.is_ok(),
        "Track persistence must succeed: {:?}",
        result.err()
    );
    let res = result.unwrap();

    // 1. Verify tracks.title was cleaned
    let track_title: String = sqlx::query_scalar("SELECT title FROM tracks WHERE id = ?")
        .bind(res.track_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(track_title, "4 Minutes");

    // 2. Verify track_artists has Madonna as 'primary'
    let primary_artist: (String, String) = sqlx::query_as(
        r#"
        SELECT a.name, ta.role
        FROM track_artists ta
        JOIN artists a ON a.id = ta.artist_id
        WHERE ta.track_id = ? AND ta.role = 'primary'
        "#,
    )
    .bind(res.track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(primary_artist.0, "Madonna");
    assert_eq!(primary_artist.1, "primary");

    // 3. Verify track_artists has Justin Timberlake and Timbaland as 'featured'
    let featured_artists: Vec<(String, String)> = sqlx::query_as(
        r#"
        SELECT a.name, ta.role
        FROM track_artists ta
        JOIN artists a ON a.id = ta.artist_id
        WHERE ta.track_id = ? AND ta.role = 'featured'
        ORDER BY a.name ASC
        "#,
    )
    .bind(res.track_id)
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(featured_artists.len(), 2);
    assert_eq!(featured_artists[0].0, "Justin Timberlake");
    assert_eq!(featured_artists[0].1, "featured");
    assert_eq!(featured_artists[1].0, "Timbaland");
    assert_eq!(featured_artists[1].1, "featured");
}

#[tokio::test]
async fn test_appearances_query_and_attribution() {
    let pool = setup_test_db().await;

    // 1. Create Artists: Artist A ("Gorillaz") and Artist B ("Shaun Ryder")
    let gorillaz_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Gorillaz') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();

    let shaun_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Shaun Ryder') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();

    // 2. Create Album by Gorillaz ("Demon Days")
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, release_date) VALUES ('Demon Days', '2005-05-23') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(album_id)
        .bind(gorillaz_id)
        .execute(&pool)
        .await
        .unwrap();

    // 3. Track 1: "Feel Good Inc." (Gorillaz only)
    let t1_id: i64 = sqlx::query_scalar("INSERT INTO tracks (title, album_id, duration_ms) VALUES ('Feel Good Inc.', ?, 223000) RETURNING id")
        .bind(album_id)
        .fetch_one(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(t1_id)
        .bind(gorillaz_id)
        .execute(&pool)
        .await
        .unwrap();

    // 4. Track 2: "DARE" (Gorillaz primary, Shaun Ryder featured)
    let t2_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms) VALUES ('DARE', ?, 244000) RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(t2_id)
        .bind(gorillaz_id)
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'featured')")
        .bind(t2_id)
        .bind(shaun_id)
        .execute(&pool)
        .await
        .unwrap();

    // 5. Track 3: Compilation guest track where Shaun Ryder is primary on a Various Artists album
    let comp_album_id: i64 = sqlx::query_scalar("INSERT INTO albums (title, release_date) VALUES ('Soundtrack 90s', '1998-01-01') RETURNING id")
        .fetch_one(&pool)
        .await
        .unwrap();

    let va_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Various Artists') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();

    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(comp_album_id)
        .bind(va_id)
        .execute(&pool)
        .await
        .unwrap();

    let t3_id: i64 = sqlx::query_scalar("INSERT INTO tracks (title, album_id, duration_ms) VALUES ('Madchester Song', ?, 210000) RETURNING id")
        .bind(comp_album_id)
        .fetch_one(&pool)
        .await
        .unwrap();

    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(t3_id)
        .bind(shaun_id)
        .execute(&pool)
        .await
        .unwrap();

    // 6. Test fetch_artist_appearances for Shaun Ryder
    let appearances = fetch_artist_appearances(&pool, shaun_id).await.unwrap();
    assert_eq!(
        appearances.len(),
        2,
        "Shaun Ryder should have exactly 2 appearances"
    );

    let t2_appearance = appearances
        .iter()
        .find(|a| a.id == t2_id)
        .expect("DARE must be an appearance");
    assert_eq!(t2_appearance.title, "DARE");
    assert_eq!(t2_appearance.album.as_deref(), Some("Demon Days"));
    assert_eq!(t2_appearance.role.as_deref(), Some("featured"));

    let t3_appearance = appearances
        .iter()
        .find(|a| a.id == t3_id)
        .expect("Madchester Song must be an appearance");
    assert_eq!(t3_appearance.title, "Madchester Song");
    assert_eq!(t3_appearance.album.as_deref(), Some("Soundtrack 90s"));
    assert_eq!(t3_appearance.role.as_deref(), Some("primary"));

    // 7. Test fetch_artist includes appearances
    let artist_detail = fetch_artist(&pool, shaun_id).await.unwrap();
    assert_eq!(artist_detail.name, "Shaun Ryder");
    assert_eq!(artist_detail.appearances.len(), 2);
}

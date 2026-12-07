//! Regression tests for [TASK-106]: featured-guest extraction from track titles and persistence
//! of featured artists as `track_artists` rows with `role = 'featured'` during enrichment.

use sqlx::SqlitePool;
use syncify_core_domain::metadata::clean_title_and_extract_featured;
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

#[test]
fn test_clean_title_and_extract_featured_edge_cases() {
    // 1. Parenthesized single guest
    let (t1, a1) = clean_title_and_extract_featured("23 (feat. Sasha Dobson)");
    assert_eq!(t1, "23");
    assert_eq!(a1, vec!["Sasha Dobson"]);

    // 2. Parenthesized multiple guests with &
    let (t2, a2) =
        clean_title_and_extract_featured("4 Minutes (feat. Justin Timberlake & Timbaland)");
    assert_eq!(t2, "4 Minutes");
    assert_eq!(a2, vec!["Justin Timberlake", "Timbaland"]);

    // 3. Parenthesized multiple guests with 'and' and Oxford comma
    let (t3, a3) = clean_title_and_extract_featured("Audio (feat. Sia, Diplo, and Labrinth)");
    assert_eq!(t3, "Audio");
    assert_eq!(a3, vec!["Sia", "Diplo", "Labrinth"]);

    // 4. Preserves internal commas in artist name (Tyler, The Creator)
    let (t4, a4) = clean_title_and_extract_featured("After The Storm (Ft. Tyler, The Creator)");
    assert_eq!(t4, "After The Storm");
    assert_eq!(a4, vec!["Tyler, The Creator"]);

    // 5. Square brackets variant
    let (t5, a5) = clean_title_and_extract_featured("Ain't No Love [feat. Melanie Williams]");
    assert_eq!(t5, "Ain't No Love");
    assert_eq!(a5, vec!["Melanie Williams"]);

    // 6. Bare feat at end or before dash
    let (t6, a6) = clean_title_and_extract_featured("202 feat. 泉まくら - New Mix");
    assert_eq!(t6, "202 - New Mix");
    assert_eq!(a6, vec!["泉まくら"]);

    // 7. False positive: legitimate song title "BIRDS OF A FEATHER"
    let (t7, a7) = clean_title_and_extract_featured("BIRDS OF A FEATHER");
    assert_eq!(t7, "BIRDS OF A FEATHER");
    assert!(a7.is_empty());

    // 8. False positive: soundtrack reference "as featured in ..."
    let (t8, a8) = clean_title_and_extract_featured(
        "Sexy Rouge (as featured in \"Sky Rojo\") (Remix) (Original TV Series Soundtrack)",
    );
    assert_eq!(
        t8,
        "Sexy Rouge (as featured in \"Sky Rojo\") (Remix) (Original TV Series Soundtrack)"
    );
    assert!(a8.is_empty());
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

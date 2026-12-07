use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::services::enrichment::{
    EnrichmentEngine, OriginTrackMetadata, SyncTrackInput,
};
use syncify_tauri_lib::services::qobuz::QobuzAlbum;

async fn setup_test_db() -> SqlitePool {
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");

    pool
}

async fn create_test_account(pool: &SqlitePool, service_name: &str, email: &str) -> (i64, i64) {
    let service_id: i64 = match sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(service_name)
        .fetch_optional(pool)
        .await
        .ok()
        .flatten()
    {
        Some(id) => id,
        None => sqlx::query_scalar("INSERT OR IGNORE INTO services (name) VALUES (?) RETURNING id")
            .bind(service_name)
            .fetch_one(pool)
            .await
            .unwrap_or(1),
    };

    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email) VALUES (?, 'Test User', ?) RETURNING id",
    )
    .bind(service_id)
    .bind(email)
    .fetch_one(pool)
    .await
    .unwrap();

    (service_id, account_id)
}

// 5. Respuesta con campos reales de producción (float duration, performers object/string, work object, etc.)
#[tokio::test]
async fn test_5_real_production_shape_with_float_durations_and_complex_objects() {
    let json_prod = r#"{
        "id": "0060252771765",
        "title": "A Night at the Opera (Deluxe)",
        "released_at": 185846400,
        "label": {
            "id": 12,
            "name": "EMI Records"
        },
        "upc": 60252771765,
        "artist": {
            "id": 44,
            "name": "Queen"
        },
        "tracks": {
            "items": [
                {
                    "id": "2798336",
                    "title": "Bohemian Rhapsody",
                    "duration": 354.82,
                    "isrc": "GBUM71100621",
                    "copyright": "2011 Queen Productions Ltd.",
                    "performers": {
                        "main": "Freddie Mercury - Vocals, Piano",
                        "guitar": "Brian May"
                    },
                    "composer": {
                        "id": 991,
                        "name": "Freddie Mercury"
                    },
                    "work": {
                        "id": 101,
                        "title": "Opera Suite"
                    },
                    "track_number": 11,
                    "media_number": 1,
                    "maximum_bit_depth": 24,
                    "maximum_sampling_rate": 96.0,
                    "performer": {
                        "id": 44,
                        "name": "Queen"
                    }
                }
            ],
            "total": 1
        }
    }"#;

    let album: QobuzAlbum =
        serde_json::from_str(json_prod).expect("Production shape JSON must deserialize cleanly");
    assert_eq!(album.id, "0060252771765");
    assert_eq!(
        album.label.as_ref().and_then(|l| l.name.as_deref()),
        Some("EMI Records")
    );
    assert_eq!(album.upc.as_deref(), Some("60252771765"));

    let tracks = album.tracks.expect("Tracks present");
    let track = &tracks.items[0];
    assert_eq!(track.id, 2798336);
    assert_eq!(track.duration, 355); // Rounded from 354.82
    assert_eq!(track.work.as_deref(), Some("Opera Suite"));
    assert!(track.performers.is_some());
    assert_eq!(track.maximum_bit_depth, Some(24));
    assert_eq!(track.maximum_sampling_rate, Some(96.0));
}

// 10. Cuentas múltiples no mezclan library_entries
#[tokio::test]
async fn test_10_multiple_accounts_do_not_mix_library_entries() {
    let pool = setup_test_db().await;
    let (service_id, account_id_1) = create_test_account(&pool, "qobuz", "user1@qobuz.local").await;
    let (_, account_id_2) = create_test_account(&pool, "qobuz", "user2@qobuz.local").await;
    let engine = EnrichmentEngine::new();

    // Account 1 imports track A
    let input_1 = SyncTrackInput {
        origin_meta: OriginTrackMetadata {
            title: Some("User 1 Unique Track".to_string()),
            artist: Some("User 1 Artist".to_string()),
            album: Some("User 1 Album".to_string()),
            track_number: Some(1),
            source_name: "qobuz".to_string(),
            ..Default::default()
        },
        service_track_id: "qobuz_user1_trk".to_string(),
        service_name: "qobuz".to_string(),
        service_id,
        account_id: account_id_1,
        include_appearances: false,
        is_favorite: false,
        is_purchased: false,
        format: Some("FLAC".to_string()),
        bit_depth: Some(24),
        sample_rate: Some(96000),
        quality_score: Some(90),
        audio_quality: Some("hires".to_string()),
        cover_art_url: None,
        duration_ms: Some(200000),
        query_musicbrainz: false,
        album_is_favorite: false,
        album_provider_track_id: None,
    };
    let _ = engine
        .enrich_and_persist_sync_track(&pool, input_1)
        .await
        .unwrap();

    // Verify account 1 has 1 entry, account 2 has 0 entries
    let count_acc_1: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_entries WHERE account_id = ?")
            .bind(account_id_1)
            .fetch_one(&pool)
            .await
            .unwrap();
    let count_acc_2: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM library_entries WHERE account_id = ?")
            .bind(account_id_2)
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(count_acc_1, 1);
    assert_eq!(count_acc_2, 0);
}

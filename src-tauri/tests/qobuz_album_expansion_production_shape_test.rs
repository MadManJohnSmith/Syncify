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

// 1. Fixture album con tracks inline (formato objeto { items: [...] } y formato array [...])
#[tokio::test]
async fn qobuz_album_tracks_shapes_and_ids() {
    struct Case {
        name: &'static str,
        json: &'static str,
        album_id: &'static str,
        album_title: &'static str,
        items: Option<usize>,
        first_track_id: Option<i64>,
        first_title: Option<&'static str>,
    }
    let cases = [
        Case {
            // Formato A: tracks como objeto { items: [...], total: 2 }
            name: "tracks objeto",
            json: r#"{
                "id": "0060253714709",
                "title": "Abbey Road",
                "released_at": -8400000,
                "tracks": {
                    "items": [
                        {"id": 1001, "title": "Come Together", "duration": 259, "isrc": "GBAYE0601498", "track_number": 1},
                        {"id": 1002, "title": "Something", "duration": 182, "isrc": "GBAYE0601499", "track_number": 2}
                    ],
                    "total": 2
                }
            }"#,
            album_id: "0060253714709",
            album_title: "Abbey Road",
            items: Some(2),
            first_track_id: Some(1001),
            first_title: Some("Come Together"),
        },
        Case {
            // Formato B: tracks directamente como array [ ... ]
            name: "tracks array",
            json: r#"{
                "id": "0060253714709",
                "title": "Abbey Road (Array Format)",
                "tracks": [
                    {"id": 2001, "title": "Maxwell's Silver Hammer", "duration": 207, "track_number": 3},
                    {"id": 2002, "title": "Oh! Darling", "duration": 206, "track_number": 4}
                ]
            }"#,
            album_id: "0060253714709",
            album_title: "Abbey Road (Array Format)",
            items: Some(2),
            first_track_id: Some(2001),
            first_title: Some("Maxwell's Silver Hammer"),
        },
        Case {
            // Detail endpoint con ID numérico
            name: "id de álbum y de pista numéricos",
            json: r#"{
                "id": 6269513,
                "title": "The Grand Illusion",
                "released_at": 238464000,
                "tracks": {
                    "items": [
                        {"id": 4001, "title": "Fooling Yourself", "duration": 331, "track_number": 1}
                    ],
                    "total": 1
                }
            }"#,
            album_id: "6269513",
            album_title: "The Grand Illusion",
            items: Some(1),
            first_track_id: Some(4001),
            first_title: Some("Fooling Yourself"),
        },
        Case {
            // Detail endpoint con ID string
            name: "id de álbum string e id de pista string",
            json: r#"{
                "id": "al_0007502132232",
                "title": "The Grand Illusion (Special Edition)",
                "tracks": {
                    "items": [
                        {"id": "5001", "title": "Come Sail Away", "duration": 367, "track_number": 3}
                    ],
                    "total": 1
                }
            }"#,
            album_id: "al_0007502132232",
            album_title: "The Grand Illusion (Special Edition)",
            items: Some(1),
            first_track_id: Some(5001),
            first_title: Some("Come Sail Away"),
        },
        Case {
            // tracks ausente: no hay contenedor.
            name: "tracks ausente",
            json: r#"{"id": "al_sin_tracks", "title": "Sin pistas"}"#,
            album_id: "al_sin_tracks",
            album_title: "Sin pistas",
            items: None,
            first_track_id: None,
            first_title: None,
        },
    ];

    for case in cases {
        let album: QobuzAlbum = serde_json::from_str(case.json)
            .unwrap_or_else(|e| panic!("{}: debe deserializar: {e}", case.name));
        assert_eq!(album.id, case.album_id, "{}", case.name);
        assert_eq!(
            album.title.as_deref(),
            Some(case.album_title),
            "{}",
            case.name
        );
        match case.items {
            Some(items) => {
                let tracks = album
                    .tracks
                    .unwrap_or_else(|| panic!("{}: contenedor de pistas presente", case.name));
                assert_eq!(tracks.items.len(), items, "{}", case.name);
                assert_eq!(
                    tracks.items[0].id,
                    case.first_track_id.expect("id esperado"),
                    "{}",
                    case.name
                );
                assert_eq!(
                    tracks.items[0].title.as_deref(),
                    case.first_title,
                    "{}",
                    case.name
                );
            }
            None => assert!(album.tracks.is_none(), "{}: sin pistas", case.name),
        }
    }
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

// 8. Tracks expandidos aparecen en get_library
#[tokio::test]
async fn test_8_expanded_tracks_appear_in_library() {
    let pool = setup_test_db().await;
    let (service_id, account_id) = create_test_account(&pool, "qobuz", "test8@qobuz.local").await;
    let engine = EnrichmentEngine::new();

    let input = SyncTrackInput {
        origin_meta: OriginTrackMetadata {
            title: Some("Child Track 1".to_string()),
            artist: Some("Artist 1".to_string()),
            album: Some("Favorite Album".to_string()),
            track_number: Some(1),
            source_name: "qobuz".to_string(),
            ..Default::default()
        },
        service_track_id: "qobuz_trk_888".to_string(),
        service_name: "qobuz".to_string(),
        service_id,
        account_id,
        include_appearances: false,
        is_favorite: false,
        is_purchased: false,
        format: Some("FLAC".to_string()),
        bit_depth: Some(24),
        sample_rate: Some(96000),
        quality_score: Some(90),
        audio_quality: Some("hires".to_string()),
        cover_art_url: None,
        duration_ms: Some(210000),
        query_musicbrainz: false,
        album_is_favorite: false,
        album_provider_track_id: None,
    };

    let res = engine
        .enrich_and_persist_sync_track(&pool, input)
        .await
        .unwrap();
    assert!(res.is_new_import);

    // Verify track is in tracks table
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE id = ?")
        .bind(res.track_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);

    // Verify library_entries
    let entry: (i64, i32) = sqlx::query_as(
        "SELECT track_id, is_liked FROM library_entries WHERE account_id = ? AND track_id = ?",
    )
    .bind(account_id)
    .bind(res.track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(entry.0, res.track_id);
    assert_eq!(entry.1, 0); // is_liked = 0 for album child track
}

// 10. Cuentas múltiples no mezclan library_entries
#[tokio::test]
async fn test_10_multiple_accounts_do_not_mix_library_entries() {
    let pool = setup_test_db().await;
    let (service_id, account_id_1) = create_test_account(&pool, "qobuz", "user1@qobuz.local").await;
    let (_, account_id_2) = create_test_account(&pool, "qobuz", "user2@qobuz.local").await;
    let engine = EnrichmentEngine::new();

    fn input(
        service_id: i64,
        account_id: i64,
        title: &str,
        service_track_id: &str,
    ) -> SyncTrackInput {
        SyncTrackInput {
            origin_meta: OriginTrackMetadata {
                title: Some(title.to_string()),
                artist: Some(format!("Artist of {title}")),
                album: Some(format!("Album of {title}")),
                track_number: Some(1),
                source_name: "qobuz".to_string(),
                ..Default::default()
            },
            service_track_id: service_track_id.to_string(),
            service_name: "qobuz".to_string(),
            service_id,
            account_id,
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
        }
    }

    // Cada cuenta importa su propia pista.
    let res_1 = engine
        .enrich_and_persist_sync_track(
            &pool,
            input(
                service_id,
                account_id_1,
                "User 1 Unique Track",
                "qobuz_user1_trk",
            ),
        )
        .await
        .unwrap();
    let res_2 = engine
        .enrich_and_persist_sync_track(
            &pool,
            input(
                service_id,
                account_id_2,
                "User 2 Unique Track",
                "qobuz_user2_trk",
            ),
        )
        .await
        .unwrap();

    // Cada cuenta ve solo su pista.
    let acc_1: Vec<i64> = sqlx::query_scalar(
        "SELECT track_id FROM library_entries WHERE account_id = ? ORDER BY track_id",
    )
    .bind(account_id_1)
    .fetch_all(&pool)
    .await
    .unwrap();
    let acc_2: Vec<i64> = sqlx::query_scalar(
        "SELECT track_id FROM library_entries WHERE account_id = ? ORDER BY track_id",
    )
    .bind(account_id_2)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(acc_1, vec![res_1.track_id]);
    assert_eq!(acc_2, vec![res_2.track_id]);
    assert_ne!(
        res_1.track_id, res_2.track_id,
        "las pistas de cada cuenta son distintas"
    );
}

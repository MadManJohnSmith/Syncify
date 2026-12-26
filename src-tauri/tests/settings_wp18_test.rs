//! QA WP-18: S-04 (interruptor de descargas por servicio), S-06 (selección
//! vacía), S-07 (separador de valores múltiples) y S-11 (validación).

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::settings::{
    perform_get_folder_settings, perform_update_folder_settings,
};
use syncify_tauri_lib::download::id3_writer::Mp3Tags;
use syncify_tauri_lib::download::{
    resolve_download_plan, DownloadIntent, ResolutionError, ResolutionExclusions,
};
use syncify_tauri_lib::services::incremental_enrichment::{
    EnrichmentMode, IncrementalEnrichmentService,
};
use syncify_tauri_lib::services::mp4_writer::{apply_and_verify_mp4_tags, Mp4Metadata};

async fn migrated_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migrations");
    pool
}

async fn seed_qobuz_track(pool: &SqlitePool) -> i64 {
    sqlx::query(
        "INSERT INTO accounts (service_id, display_name, email, is_active, credentials_json)
         SELECT id, 'a', 'a@example.test', 1, 'synthetic' FROM services WHERE name = 'qobuz'",
    )
    .execute(pool)
    .await
    .expect("account");
    let track_id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('T') RETURNING id")
        .fetch_one(pool)
        .await
        .expect("track");
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth,
                                    sample_rate, quality_score, available)
         SELECT ?, id, 'q1', 'FLAC', 24, 96000, 100, 1 FROM services WHERE name = 'qobuz'",
    )
    .bind(track_id)
    .execute(pool)
    .await
    .expect("source");
    track_id
}

#[tokio::test]
async fn a_switched_off_service_is_not_planned_and_keeps_its_account_active() {
    let pool = migrated_pool().await;
    let intent = DownloadIntent {
        canonical_track_id: seed_qobuz_track(&pool).await,
        requested_quality: Some("hires".to_string()),
        ..Default::default()
    };
    let none = ResolutionExclusions::default();
    resolve_download_plan(&pool, &intent, &none)
        .await
        .expect("enabled by default");

    sqlx::query("INSERT INTO settings (key, value) VALUES ('dl_disabled_services', 'qobuz')")
        .execute(&pool)
        .await
        .expect("switch off");

    match resolve_download_plan(&pool, &intent, &none).await {
        Err(ResolutionError::NoUsableAccount { reason, .. }) => {
            assert!(reason.contains("turned off"), "{reason}");
        }
        other => panic!("expected the service to be skipped, got {other:?}"),
    }
    let active: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE is_active = 1")
        .fetch_one(&pool)
        .await
        .expect("count");
    assert_eq!(active, 1);
}

#[tokio::test]
async fn selection_without_ids_is_empty_not_the_whole_library() {
    let pool = migrated_pool().await;
    seed_qobuz_track(&pool).await;

    let preview = IncrementalEnrichmentService::new()
        .preview_enrichment(&pool, EnrichmentMode::Selection, None)
        .await
        .expect("preview");

    assert_eq!(preview.total_tracks, 0);
}

#[tokio::test]
async fn folder_settings_reject_an_empty_separator_and_an_out_of_range_length() {
    let pool = migrated_pool().await;
    let stored = perform_get_folder_settings(&pool).await.expect("settings");

    let mut invalid = stored.clone();
    invalid.artist_separator = String::new();
    assert!(perform_update_folder_settings(&pool, invalid)
        .await
        .is_err());

    let mut invalid = stored;
    invalid.max_path_length = 10;
    assert!(perform_update_folder_settings(&pool, invalid)
        .await
        .is_err());
}

#[test]
fn mp3_credits_use_the_chosen_separator() {
    let raw = "Ana Prueba, Composer - Beto Ejemplo, Composer";

    let default = Mp3Tags::default().with_credits(raw);
    assert_eq!(
        default.composer.as_deref(),
        Some("Ana Prueba; Beto Ejemplo")
    );

    let piped = Mp3Tags::default().with_credits_separated(raw, Some("|"));
    assert_eq!(piped.composer.as_deref(), Some("Ana Prueba|Beto Ejemplo"));
}

#[tokio::test]
async fn m4a_genres_are_written_and_verified_with_the_chosen_separator() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("t.m4a");
    let made = tokio::process::Command::new("ffmpeg")
        .args(["-y", "-f", "lavfi", "-i", "anullsrc=r=44100:cl=stereo"])
        .args(["-t", "1", "-c:a", "aac"])
        .arg(&path)
        .output()
        .await
        .expect("ffmpeg");
    assert!(made.status.success(), "ffmpeg could not create the fixture");

    let metadata = Mp4Metadata {
        title: "T".to_string(),
        artist: "A".to_string(),
        album: "B".to_string(),
        genre: Some("Rock; Pop".to_string()),
        multi_value_separator: Some("/".to_string()),
        ..Default::default()
    };
    let verification = apply_and_verify_mp4_tags(&path, &metadata).expect("tags");
    assert!(verification.tags_match, "{:?}", verification.mismatches);

    let tag = mp4ameta::Tag::read_from_path(&path).expect("read");
    assert_eq!(tag.genre(), Some("Rock/Pop"));
}

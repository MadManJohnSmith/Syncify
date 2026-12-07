//! Regression Test Suite for Catalog Identity & Import Prevention
//!
//! Validates:
//! 1. Numeric provider IDs are never interpreted as ISRC.
//! 2. Preservation of distinct editions/masters (same title != automatic merge).
//! 3. Cross-provider identical ISRC resolves to one canonical track.
//! 4. Zero creation of 'Unknown Artist' or 'Unknown Album' as canonical truth (placeholders).
//! 5. Catalog identity repair requires confirmation, backs up and records history.

use sqlx::sqlite::SqlitePoolOptions;
use syncify_core_domain::metadata::{
    is_placeholder_album, is_placeholder_artist, is_placeholder_title, is_valid_isrc,
    ProviderTrackIdentity,
};
use syncify_tauri_lib::services::track_matcher::find_or_create_track_with_identity;
use tempfile::TempDir;

#[tokio::test]
async fn test_provider_numeric_id_never_treated_as_isrc() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("isrc_prevention.db");
    let db_url = format!("sqlite:{}?mode=rwc", db_path.display());

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&db_url)
        .await
        .expect("Connect to DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Run migrations");

    let tidal_numeric_id = "134683067";
    assert!(
        !is_valid_isrc(tidal_numeric_id),
        "Tidal numeric track ID must NOT be valid ISRC"
    );

    let ident = ProviderTrackIdentity {
        service_id: 3,
        service_name: "tidal".to_string(),
        service_track_id: tidal_numeric_id.to_string(),
        isrc: Some(tidal_numeric_id.to_string()), // Attempt to pass numeric ID as ISRC
        provider_album_id: Some("134683060".to_string()),
        provider_artist_id: Some("3567".to_string()),
        title: Some("Paranoid Android".to_string()),
        artist: Some("Radiohead".to_string()),
        album: Some("OK Computer".to_string()),
        duration_ms: Some(387000),
        track_number: Some(2),
        disc_number: Some(1),
        explicit: Some(false),
    };

    let match_res = find_or_create_track_with_identity(&pool, &ident, None)
        .await
        .expect("Create track");
    assert!(match_res.is_new);

    // Verify in DB that isrc is NULL (rejected numeric ID)
    let isrc_in_db: Option<String> = sqlx::query_scalar("SELECT isrc FROM tracks WHERE id = ?")
        .bind(match_res.track_id)
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(
        isrc_in_db, None,
        "Numeric provider ID must never be persisted into tracks.isrc"
    );
}

#[tokio::test]
async fn test_same_title_distinct_masters_are_not_falsely_merged() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("distinct_masters.db");
    let db_url = format!("sqlite:{}?mode=rwc", db_path.display());

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&db_url)
        .await
        .expect("Connect to DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Run migrations");

    // Master A: Original Album version
    let master_a = ProviderTrackIdentity {
        service_id: 3,
        service_name: "tidal".to_string(),
        service_track_id: "1001".to_string(),
        isrc: Some("GBAYE0601477".to_string()),
        provider_album_id: Some("alb-1".to_string()),
        provider_artist_id: Some("art-1".to_string()),
        title: Some("Heroes".to_string()),
        artist: Some("David Bowie".to_string()),
        album: Some("Heroes (1977)".to_string()),
        duration_ms: Some(367000),
        track_number: Some(3),
        disc_number: Some(1),
        explicit: Some(false),
    };

    // Master B: 2017 Remaster with distinct ISRC and distinct service_track_id
    let master_b = ProviderTrackIdentity {
        service_id: 3,
        service_name: "tidal".to_string(),
        service_track_id: "1002".to_string(),
        isrc: Some("GBAYE1700123".to_string()),
        provider_album_id: Some("alb-2".to_string()),
        provider_artist_id: Some("art-1".to_string()),
        title: Some("Heroes".to_string()),
        artist: Some("David Bowie".to_string()),
        album: Some("Heroes (2017 Remaster)".to_string()),
        duration_ms: Some(371000),
        track_number: Some(3),
        disc_number: Some(1),
        explicit: Some(false),
    };

    let match_a = find_or_create_track_with_identity(&pool, &master_a, None)
        .await
        .expect("Create master A");
    let match_b = find_or_create_track_with_identity(&pool, &master_b, None)
        .await
        .expect("Create master B");

    assert_ne!(
        match_a.track_id, match_b.track_id,
        "Distinct masters must remain separate canonical tracks"
    );
}

#[tokio::test]
async fn test_placeholder_rejection_invariants() {
    assert!(is_placeholder_title("Tidal Track 12345678"));
    assert!(is_placeholder_title("Unknown Track"));
    assert!(is_placeholder_artist("Unknown Artist"));
    assert!(is_placeholder_album("Unknown Album"));

    assert!(!is_placeholder_title("Track 9 (Live in Tokyo)")); // Legitimate song title containing 'track'
    assert!(!is_placeholder_artist("Unknown Mortal Orchestra")); // Legitimate artist name
    assert!(!is_placeholder_album("Unknown Pleasures")); // Legitimate Joy Division album
}

#[tokio::test]
async fn test_cross_provider_same_isrc_links_to_single_canonical_track() {
    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("cross_provider_isrc.db");
    let db_url = format!("sqlite:{}?mode=rwc", db_path.display());

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&db_url)
        .await
        .expect("Connect to DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Run migrations");

    let shared_isrc = "GBAYE0601477";

    // 1. Qobuz import with valid ISRC
    let qobuz_track = ProviderTrackIdentity {
        service_id: 2,
        service_name: "qobuz".to_string(),
        service_track_id: "qobuz-101".to_string(),
        isrc: Some(shared_isrc.to_string()),
        provider_album_id: Some("qobuz-alb-1".to_string()),
        provider_artist_id: Some("qobuz-art-1".to_string()),
        title: Some("Heroes".to_string()),
        artist: Some("David Bowie".to_string()),
        album: Some("Heroes".to_string()),
        duration_ms: Some(367000),
        track_number: Some(3),
        disc_number: Some(1),
        explicit: Some(false),
    };

    let qobuz_match = find_or_create_track_with_identity(&pool, &qobuz_track, None)
        .await
        .expect("Qobuz match");
    assert!(qobuz_match.is_new);

    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, ?)",
    )
    .bind(qobuz_match.track_id)
    .bind(qobuz_track.service_id)
    .bind(&qobuz_track.service_track_id)
    .execute(&pool)
    .await
    .expect("Insert Qobuz source");

    // 2. Tidal import with identical valid ISRC
    let tidal_track = ProviderTrackIdentity {
        service_id: 3,
        service_name: "tidal".to_string(),
        service_track_id: "tidal-202".to_string(),
        isrc: Some(shared_isrc.to_string()),
        provider_album_id: Some("tidal-alb-2".to_string()),
        provider_artist_id: Some("tidal-art-1".to_string()),
        title: Some("Heroes".to_string()),
        artist: Some("David Bowie".to_string()),
        album: Some("Heroes".to_string()),
        duration_ms: Some(367000),
        track_number: Some(3),
        disc_number: Some(1),
        explicit: Some(false),
    };

    let tidal_match = find_or_create_track_with_identity(&pool, &tidal_track, None)
        .await
        .expect("Tidal match");
    assert!(
        !tidal_match.is_new,
        "Tidal track must resolve to existing canonical track with same ISRC"
    );
    assert_eq!(
        qobuz_match.track_id, tidal_match.track_id,
        "Both providers must share identical canonical track_id"
    );

    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, ?)",
    )
    .bind(tidal_match.track_id)
    .bind(tidal_track.service_id)
    .bind(&tidal_track.service_track_id)
    .execute(&pool)
    .await
    .expect("Insert Tidal source");

    // Verify 1 canonical track has 2 sources in track_sources
    let source_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM track_sources WHERE track_id = ?")
            .bind(qobuz_match.track_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(
        source_count, 2,
        "Canonical track must have exactly 2 provider sources"
    );
}

#[tokio::test]
async fn test_apply_catalog_identity_repair_safety_and_backup() {
    use syncify_tauri_lib::services::catalog_identity_repair::{
        apply_catalog_identity_repair, plan_catalog_identity_repair,
    };

    let temp_dir = TempDir::new().unwrap();
    let db_path = temp_dir.path().join("repair_safety.db");
    let backup_dir = temp_dir.path().join("backups");
    let db_url = format!("sqlite:{}?mode=rwc", db_path.display());

    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&db_url)
        .await
        .expect("Connect to DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Run migrations");

    // Insert an anomaly: a track with valid track_source but invalid numeric ISRC
    let corrupt_tid: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc, duration_ms) VALUES ('Corrupt Track', '134683067', 180000) RETURNING id"
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 1, 'src-100')")
        .bind(corrupt_tid)
        .execute(&pool)
        .await
        .unwrap();

    // 1. Plan Dry-Run repair
    let plan = plan_catalog_identity_repair(&pool, None)
        .await
        .expect("Plan repair");
    assert!(plan.requires_confirmation);
    assert_eq!(plan.items_to_repair.len(), 1);
    assert_eq!(plan.items_to_repair[0].entity_id, Some(corrupt_tid));

    // 2. Test Apply without confirmed: true -> MUST FAIL and make 0 mutations
    let unconfirmed_res =
        apply_catalog_identity_repair(&pool, &plan, false, Some(&backup_dir)).await;
    assert!(
        unconfirmed_res.is_err(),
        "Apply must fail without explicit confirmation"
    );

    let isrc_unmutated: Option<String> = sqlx::query_scalar("SELECT isrc FROM tracks WHERE id = ?")
        .bind(corrupt_tid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        isrc_unmutated,
        Some("134683067".to_string()),
        "Unconfirmed repair must perform 0 mutations"
    );

    // 3. Test Apply with confirmed: true -> creates backup with SHA-256 and updates DB
    let confirmed_res = apply_catalog_identity_repair(&pool, &plan, true, Some(&backup_dir))
        .await
        .expect("Apply confirmed repair");

    assert_eq!(confirmed_res.items_succeeded, 1);
    assert_eq!(confirmed_res.items_failed, 0);
    assert!(
        confirmed_res.db_backup_path.is_some(),
        "Backup path must be generated"
    );
    assert!(
        confirmed_res.db_backup_sha256.is_some(),
        "SHA-256 must be computed"
    );

    // Verify DB was mutated safely (isrc nullified)
    let isrc_repaired: Option<String> = sqlx::query_scalar("SELECT isrc FROM tracks WHERE id = ?")
        .bind(corrupt_tid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(isrc_repaired, None, "Invalid ISRC must be safely nullified");

    // Verify record in repair_history
    let history_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM repair_history WHERE repair_id = ?")
            .bind(&plan.plan_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        history_count, 1,
        "Applied repair must be recorded in append-only repair_history"
    );
}

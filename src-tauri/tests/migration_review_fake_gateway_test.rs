//! M04 (#169) — revisión de dudosos y match manual antes de arrancar.
//!
//! Dos niveles, ambos sin red y sobre BD `:memory:` totalmente migrada:
//!  1. La cola de revisión con un gateway FALSO de matching: solo entran los
//!     ítems sin match o por debajo del umbral, la página no materializa el
//!     origen y el dudoso trae su mejor candidato.
//!  2. El motor con un gateway FALSO de transferencia: una decisión `match`
//!     cambia el destino que se escribe (no el que habría elegido el gateway)
//!     y una decisión `skip` omite el ítem sin escribir.
//!
//! Las decisiones se guardan por la ruta exacta origen → destino (servicio y
//! cuenta), así que un job con otra cuenta no las hereda.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;

use syncify_tauri_lib::commands::migration::{
    run_track_collection, MigrationCounters, MigrationSourceTrack, TrackTransferGateway,
};
use syncify_tauri_lib::models::{DestinationTrackMatch, MigrationOptions};
use syncify_tauri_lib::services::migration_review::{
    clear_decision, collect_review_page, decisions_for_scope, record_decision,
    MigrationReviewRequest, MigrationReviewScope, NewMigrationReviewDecision, TrackMatchGateway,
    TrackMatchOutcome, REVIEW_ACTION_MATCH, REVIEW_ACTION_SKIP,
};

async fn setup_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory database");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Failed to run migrations");
    pool
}

fn options() -> MigrationOptions {
    MigrationOptions {
        match_threshold: 0.8,
        skip_unmatched: true,
        create_playlists: false,
        merge_existing: false,
        download_matched: false,
    }
}

fn track(external_id: &str, title: &str) -> MigrationSourceTrack {
    MigrationSourceTrack {
        external_id: external_id.to_string(),
        title: title.to_string(),
        artist: "Fixture Artist".to_string(),
        album: Some("Fixture Album".to_string()),
        duration_ms: Some(200_000),
        playlist_id: None,
        playlist_name: None,
    }
}

async fn seed_running_job(pool: &SqlitePool, job_id: &str, total_items: i64) {
    let options = serde_json::to_string(&options()).expect("serialize options");
    sqlx::query(
        r#"INSERT INTO migration_jobs
               (id, source_service, destination_service, options, status,
                total_items, completed_items, failed_items, skipped_items, collections)
           VALUES (?, 'spotify', 'qobuz', ?, 'running', ?, 0, 0, 0, '["tracks"]')"#,
    )
    .bind(job_id)
    .bind(options)
    .bind(total_items)
    .execute(pool)
    .await
    .expect("seed migration job");
}

/// Fixture del origen con las columnas que leen el recuento y la página del
/// preview: servicios, pistas, artista primario, `library_items` (trigger
/// 0086) y una fuente por servicio.
async fn seed_source_tracks(pool: &SqlitePool) {
    sqlx::query("INSERT OR IGNORE INTO services (id, name) VALUES (1, 'spotify'), (2, 'qobuz')")
        .execute(pool)
        .await
        .expect("seed services");
    sqlx::query(
        "INSERT INTO tracks (title, duration_ms) VALUES
             ('Sure Match', 200000),
             ('Doubtful Suggest', 200000),
             ('Doubtful Unmatched', 200000)",
    )
    .execute(pool)
    .await
    .expect("seed tracks");
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Fixture Artist') RETURNING id")
            .fetch_one(pool)
            .await
            .expect("seed artist");
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) SELECT id, ?, 'primary' FROM tracks",
    )
    .bind(artist_id)
    .execute(pool)
    .await
    .expect("seed track artists");
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id)
         SELECT id, 1, 'sp-' || id FROM tracks",
    )
    .execute(pool)
    .await
    .expect("seed track sources");
}

/// Gateway falso de matching de revisión: confianza y destino programados por
/// título. No escribe ni conoce la BD.
#[derive(Default)]
struct FakeReviewGateway {
    matches: HashMap<String, (f64, Option<String>)>,
}

impl FakeReviewGateway {
    fn new() -> Self {
        Self {
            matches: HashMap::from([
                (
                    "Sure Match".to_string(),
                    (0.95, Some("qb-sure".to_string())),
                ),
                (
                    "Doubtful Suggest".to_string(),
                    (0.40, Some("qb-suggest".to_string())),
                ),
                ("Doubtful Unmatched".to_string(), (0.0, None)),
            ]),
        }
    }
}

impl TrackMatchGateway for FakeReviewGateway {
    async fn match_track(
        &self,
        _isrc: Option<&str>,
        title: &str,
        artist: &str,
    ) -> TrackMatchOutcome {
        match self.matches.get(title) {
            Some((confidence, Some(destination))) => TrackMatchOutcome::matched(
                *confidence,
                "metadata",
                DestinationTrackMatch {
                    track_id: destination.clone(),
                    title: format!("{title} (Suggested)"),
                    artist: artist.to_string(),
                    album: Some("Suggested Album".to_string()),
                    duration_ms: 215_000,
                    quality: Some("24-bit FLAC".to_string()),
                    confidence: *confidence,
                },
            ),
            Some((confidence, None)) => {
                TrackMatchOutcome::without_metadata(*confidence, "none", None, None)
            }
            None => TrackMatchOutcome::unmatched(),
        }
    }
}

/// Gateway falso de transferencia: match programado, escrituras observadas y
/// llamadas de matching contadas (para probar que una decisión manual evita
/// re-buscar).
#[derive(Default)]
struct FakeTrackGateway {
    matches: HashMap<String, String>,
    writes: Mutex<Vec<String>>,
    matches_requested: Mutex<Vec<String>>,
}

impl FakeTrackGateway {
    fn with_matches(pairs: &[(&str, &str)]) -> Self {
        Self {
            matches: pairs
                .iter()
                .map(|(title, destination)| (title.to_string(), destination.to_string()))
                .collect(),
            writes: Mutex::new(Vec::new()),
            matches_requested: Mutex::new(Vec::new()),
        }
    }

    fn writes(&self) -> Vec<String> {
        self.writes.lock().unwrap().clone()
    }

    fn matches_requested(&self) -> Vec<String> {
        self.matches_requested.lock().unwrap().clone()
    }
}

impl TrackTransferGateway for FakeTrackGateway {
    async fn existing_tracks(&self) -> Result<HashSet<String>, String> {
        Ok(HashSet::new())
    }

    async fn match_track(
        &self,
        _isrc: Option<&str>,
        title: &str,
        _artist: &str,
    ) -> (f64, &'static str, Option<String>, Option<String>) {
        self.matches_requested
            .lock()
            .unwrap()
            .push(title.to_string());
        match self.matches.get(title) {
            Some(destination) => (1.0, "metadata", Some(destination.clone()), None),
            None => (0.0, "none", None, None),
        }
    }

    async fn write_track(&self, dest_track_id: &str) -> Result<(), String> {
        self.writes.lock().unwrap().push(dest_track_id.to_string());
        Ok(())
    }
}

async fn item_outcome(
    pool: &SqlitePool,
    job_id: &str,
    source_id: &str,
) -> (String, Option<String>, Option<String>) {
    sqlx::query_as(
        "SELECT status, destination_track_id, match_method FROM migration_items
         WHERE job_id = ? AND source_track_id = ? ORDER BY id LIMIT 1",
    )
    .bind(job_id)
    .bind(source_id)
    .fetch_one(pool)
    .await
    .expect("migration item")
}

fn review_scope() -> MigrationReviewScope {
    MigrationReviewScope::new("spotify", None, "qobuz", None)
}

// ============================================================================
// Cola de dudosos: solo lo que está por debajo del umbral o sin match
// ============================================================================

#[tokio::test]
async fn review_queue_returns_only_doubtful_items_with_their_best_candidate() {
    let pool = setup_test_db().await;
    seed_source_tracks(&pool).await;
    let gateway = FakeReviewGateway::new();
    let request = MigrationReviewRequest {
        scope: review_scope(),
        playlist_ids: None,
        threshold: 0.8,
    };

    let queue = collect_review_page(&pool, &request, &gateway, 0, Some(10))
        .await
        .expect("review page");

    assert_eq!(queue.total, 3, "the source has three tracks");
    assert_eq!(queue.scanned, 3, "the page scanned the whole small source");
    assert_eq!(queue.next_offset, None, "the source was exhausted");
    assert_eq!(
        queue
            .items
            .iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>(),
        vec!["Doubtful Suggest", "Doubtful Unmatched"],
        "the 0.95 match stays automatic and out of review"
    );
    let suggest = &queue.items[0];
    assert_eq!(suggest.duration_ms, Some(200_000));
    assert_eq!(suggest.match_confidence, 0.40);
    assert_eq!(
        suggest.suggested_destination_track_id.as_deref(),
        Some("qb-suggest"),
        "below-threshold matches keep their candidate to accept it"
    );
    let suggested = suggest
        .suggested_destination
        .as_ref()
        .expect("below-threshold matches expose suggested destination metadata");
    assert_eq!(suggested.track_id, "qb-suggest");
    assert_eq!(suggested.title, "Doubtful Suggest (Suggested)");
    assert_eq!(suggested.artist, "Fixture Artist");
    assert_eq!(suggested.album.as_deref(), Some("Suggested Album"));
    assert_eq!(suggested.duration_ms, 215_000);
    assert_eq!(suggested.quality.as_deref(), Some("24-bit FLAC"));

    let unmatched = &queue.items[1];
    assert_eq!(unmatched.duration_ms, Some(200_000));
    assert_eq!(unmatched.match_confidence, 0.0);
    assert_eq!(unmatched.suggested_destination_track_id, None);
    assert_eq!(unmatched.suggested_destination, None);
    assert!(queue
        .items
        .iter()
        .all(|item| item.decision_action.is_none()));
}

// ============================================================================
// Decisiones: match cambia el destino, skip omite, ambos son durables
// ============================================================================

#[tokio::test]
async fn manual_match_decision_changes_the_destination_written_by_the_job() {
    let pool = setup_test_db().await;
    seed_running_job(&pool, "review-match-job", 2).await;
    record_decision(
        &pool,
        NewMigrationReviewDecision {
            scope: review_scope(),
            source_external_id: "sp-2".to_string(),
            action: REVIEW_ACTION_MATCH.to_string(),
            destination_track_id: Some("qb-manual".to_string()),
        },
    )
    .await
    .expect("record manual match");

    let app = tauri::test::mock_app();
    let gateway = FakeTrackGateway::with_matches(&[
        ("Automatic Track", "qb-auto"),
        ("Doubtful Track", "qb-gateway-would-pick-this"),
    ]);
    let tracks = vec![
        track("sp-1", "Automatic Track"),
        track("sp-2", "Doubtful Track"),
    ];
    let mut counters = MigrationCounters::default();
    let cancelled = run_track_collection(
        &pool,
        app.handle(),
        "review-match-job",
        "qobuz",
        None,
        &tracks,
        &gateway,
        &options(),
        &mut counters,
        0,
        2,
        std::time::Instant::now(),
    )
    .await
    .expect("track collection");

    assert!(!cancelled);
    assert_eq!(counters.completed, 2);
    assert_eq!(counters.skipped, 0);
    let mut writes = gateway.writes();
    writes.sort();
    assert_eq!(
        writes,
        vec!["qb-auto".to_string(), "qb-manual".to_string()],
        "the manual decision, not the gateway match, decides the destination"
    );
    assert!(
        !gateway
            .matches_requested()
            .contains(&"Doubtful Track".to_string()),
        "a manual decision short-circuits the automatic search"
    );

    let (status, destination, method) = item_outcome(&pool, "review-match-job", "sp-2").await;
    assert_eq!(status, "transferred");
    assert_eq!(destination.as_deref(), Some("qb-manual"));
    assert_eq!(method.as_deref(), Some("manual"));
}

#[tokio::test]
async fn skip_decision_omits_the_item_without_writing_it() {
    let pool = setup_test_db().await;
    seed_running_job(&pool, "review-skip-job", 2).await;
    record_decision(
        &pool,
        NewMigrationReviewDecision {
            scope: review_scope(),
            source_external_id: "sp-2".to_string(),
            action: REVIEW_ACTION_SKIP.to_string(),
            destination_track_id: None,
        },
    )
    .await
    .expect("record skip");

    let app = tauri::test::mock_app();
    let gateway = FakeTrackGateway::with_matches(&[
        ("Automatic Track", "qb-auto"),
        ("Doubtful Track", "qb-skipped"),
    ]);
    let tracks = vec![
        track("sp-1", "Automatic Track"),
        track("sp-2", "Doubtful Track"),
    ];
    let mut counters = MigrationCounters::default();
    let cancelled = run_track_collection(
        &pool,
        app.handle(),
        "review-skip-job",
        "qobuz",
        None,
        &tracks,
        &gateway,
        &options(),
        &mut counters,
        0,
        2,
        std::time::Instant::now(),
    )
    .await
    .expect("track collection");

    assert!(!cancelled);
    assert_eq!(counters.completed, 1);
    assert_eq!(counters.skipped, 1);
    assert_eq!(gateway.writes(), vec!["qb-auto".to_string()]);
    let (status, destination, _method) = item_outcome(&pool, "review-skip-job", "sp-2").await;
    assert_eq!(status, "skipped");
    assert_eq!(destination, None);
}

#[tokio::test]
async fn decisions_are_durable_replaceable_and_scoped_to_the_exact_route() {
    let pool = setup_test_db().await;
    record_decision(
        &pool,
        NewMigrationReviewDecision {
            scope: review_scope(),
            source_external_id: "sp-2".to_string(),
            action: REVIEW_ACTION_MATCH.to_string(),
            destination_track_id: Some("qb-manual".to_string()),
        },
    )
    .await
    .expect("record match");
    let decisions = decisions_for_scope(&pool, &review_scope())
        .await
        .expect("read decisions");
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].destination_track_id.as_deref(),
        Some("qb-manual")
    );

    // Reemplazar la decisión no duplica la fila.
    record_decision(
        &pool,
        NewMigrationReviewDecision {
            scope: review_scope(),
            source_external_id: "sp-2".to_string(),
            action: REVIEW_ACTION_SKIP.to_string(),
            destination_track_id: None,
        },
    )
    .await
    .expect("replace with skip");
    let decisions = decisions_for_scope(&pool, &review_scope())
        .await
        .expect("read decisions");
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].action, REVIEW_ACTION_SKIP);

    // Otra cuenta de destino es otro ámbito y no hereda la decisión.
    let other_scope = MigrationReviewScope::new("spotify", None, "qobuz", Some(20));
    assert!(decisions_for_scope(&pool, &other_scope)
        .await
        .expect("other scope")
        .is_empty());

    clear_decision(&pool, &review_scope(), "sp-2")
        .await
        .expect("clear");
    assert!(decisions_for_scope(&pool, &review_scope())
        .await
        .expect("cleared")
        .is_empty());
}

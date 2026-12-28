//! Issue #82 (ADR-0006, decisiones 11-14 y 32): el sync a la escala de la
//! biblioteca real — 30.000 pistas y 192.000 pertenencias en 640 playlists.
//!
//! Corre siempre, en cada `cargo test`, y sin red, sobre una BD en fichero
//! temporal con los pragmas de producción (WAL), porque `:memory:` no deja
//! leer a la UI mientras escribe el sync. Las aserciones que deciden el
//! veredicto son deterministas:
//!
//! - el motor de enriquecimiento se llama una vez por pista distinta (30.000),
//!   no una por aparición (192.000);
//! - las sentencias de pertenencias crecen con los lotes, no con las pistas;
//! - la conciliación del espejo y los listados posteriores dan los recuentos
//!   exactos;
//! - la UI lee y cancela durante la corrida.
//!
//! El presupuesto de tiempo NO es una puerta de CI: depende de la máquina.
//! Los tiempos por etapa se imprimen siempre; con `SYNCIFY_SCALE_BUDGET_MS`
//! la prueba además falla si la corrida completa lo excede (medición local).

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use std::collections::BTreeSet;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use syncify_metadata_domain::EnrichmentCompleteness;
use syncify_tauri_lib::commands::progress::SyncCallback;
use syncify_tauri_lib::commands::{upsert_playlist_and_source, ImportPreferences};
use syncify_tauri_lib::services::enrichment::{
    EnrichmentEngine, OriginTrackMetadata, SyncTrackInput, SyncTrackResult,
};
use syncify_tauri_lib::services::sync_quarantine::{self, CollectionScope, QuarantineFilter};
use syncify_tauri_lib::services::track_appearances::record_playlist_appearances;
use syncify_tauri_lib::sync::batch::{
    FlushReport, PlaylistMembershipBatch, RunTrackMemo, SyncTrackBatch, ENRICHMENT_CHUNK_SIZE,
    MEMBERSHIP_CHUNK_ROWS, STATEMENTS_PER_CHUNK,
};
use syncify_tauri_lib::sync::events::{SyncRunEmitter, SyncRunEvent};
use syncify_tauri_lib::sync::fake::FakeLibrarySource;
use syncify_tauri_lib::sync::job::{self, RunMeta};
use syncify_tauri_lib::sync::mirror;
use syncify_tauri_lib::sync::runs;
use syncify_tauri_lib::sync::source::SyncScope;

const TRACKS: i64 = 30_000;
const PLAYLISTS: i64 = 640;
const PER_PLAYLIST: i64 = 300;
const MEMBERSHIPS: i64 = PLAYLISTS * PER_PLAYLIST; // 192.000

/// BD en fichero temporal con los pragmas de `db::init_db` (WAL, FK,
/// busy_timeout) y varias conexiones: el sync escribe y la UI lee a la vez.
async fn file_pool(dir: &tempfile::TempDir) -> sqlx::SqlitePool {
    let path = dir.path().join("scale.db");
    let options = SqliteConnectOptions::from_str(&format!("sqlite:{}", path.display()))
        .expect("url")
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(30));
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(options)
        .await
        .expect("pool en fichero");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones");
    pool
}

async fn seed_account(pool: &sqlx::SqlitePool) -> (i64, i64) {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .unwrap();
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'Scale', 1) RETURNING id",
    )
    .bind(service_id)
    .fetch_one(pool)
    .await
    .unwrap();
    (account_id, service_id)
}

/// Catálogo de 30.000 pistas con su fuente Qobuz (`service_track_id` = id
/// local): lo que el motor dejaría tras la primera aparición de cada una.
async fn seed_catalog(pool: &sqlx::SqlitePool, service_id: i64) {
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1) \
         INSERT INTO tracks (id, title, isrc) \
         SELECT i, 'Scale ' || i, printf('QZSCALE%07d', i) FROM n",
    )
    .bind(TRACKS)
    .execute(pool)
    .await
    .expect("pistas");
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) \
         SELECT id, ?1, CAST(id AS TEXT) FROM tracks",
    )
    .bind(service_id)
    .execute(pool)
    .await
    .expect("fuentes");
}

/// La playlist `k` contiene una ventana de 300 pistas: 640 × 300 = 192.000
/// apariciones y cada pista aparece en 6 o 7 playlists.
fn playlist_track(k: i64, j: i64) -> i64 {
    ((k * PER_PLAYLIST + j) % TRACKS) + 1
}

fn input_for(account_id: i64, service_id: i64, track_id: i64) -> SyncTrackInput {
    SyncTrackInput {
        service_track_id: track_id.to_string(),
        service_name: "qobuz".to_string(),
        service_id,
        account_id,
        ..Default::default()
    }
}

fn engine_result(track_id: i64) -> SyncTrackResult {
    SyncTrackResult {
        track_id,
        artist_id: 1,
        album_id: None,
        is_new_global_track: false,
        is_new_source_for_service: false,
        is_new_library_entry_for_account: true,
        is_already_present: false,
        is_new_import: true,
        completeness: EnrichmentCompleteness::Partial,
        availability_status: "available".to_string(),
    }
}

struct StageTimer {
    started: Instant,
    stages: Vec<(&'static str, Duration)>,
}

impl StageTimer {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            stages: Vec::new(),
        }
    }

    fn mark(&mut self, stage: &'static str, since: Instant) {
        self.stages.push((stage, since.elapsed()));
    }

    fn report(&self) -> Duration {
        let total = self.started.elapsed();
        for (stage, elapsed) in &self.stages {
            eprintln!("[sync-scale] {stage}: {} ms", elapsed.as_millis());
        }
        eprintln!("[sync-scale] total: {} ms", total.as_millis());
        total
    }
}

/// Presupuesto opcional: solo con `SYNCIFY_SCALE_BUDGET_MS` la corrida falla
/// por tiempo. En CI no se define y el tiempo solo se informa.
fn assert_optional_budget(total: Duration) {
    if let Some(budget) = std::env::var("SYNCIFY_SCALE_BUDGET_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        assert!(
            total.as_millis() as u64 <= budget,
            "la corrida de {} pistas / {} pertenencias tardó {} ms (presupuesto {} ms)",
            TRACKS,
            MEMBERSHIPS,
            total.as_millis(),
            budget
        );
    }
}

async fn count(pool: &sqlx::SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn corrida_de_30k_pistas_y_192k_pertenencias_por_lotes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pool = file_pool(&dir).await;
    let (account_id, service_id) = seed_account(&pool).await;
    let mut timer = StageTimer::new();

    let t = Instant::now();
    seed_catalog(&pool, service_id).await;
    let mut playlists = Vec::with_capacity(PLAYLISTS as usize);
    for k in 0..PLAYLISTS {
        let remote = format!("pl-{k}");
        let id = upsert_playlist_and_source(
            &pool,
            account_id,
            &remote,
            &format!("Scale {k}"),
            None,
            None,
            1,
            0,
            None,
            PER_PLAYLIST as i32,
        )
        .await
        .expect("upsert de playlist")
        .expect("playlist no tombstoneada");
        playlists.push((id, remote));
    }
    timer.mark("catálogo y playlists sembrados", t);

    // ── Expansión: 192.000 apariciones por el memo y el lote ────────────
    let t = Instant::now();
    let mut memo = RunTrackMemo::new();
    let mut flushed = FlushReport::default();
    for (k, (playlist_id, remote)) in playlists.iter().enumerate() {
        let mut batch = PlaylistMembershipBatch::new(account_id, *playlist_id);
        let mut observed = Vec::with_capacity(PER_PLAYLIST as usize);
        for j in 0..PER_PLAYLIST {
            let track_id = playlist_track(k as i64, j);
            let res = memo
                .persist_with(
                    input_for(account_id, service_id, track_id),
                    |_| async move { Ok(engine_result(track_id)) },
                )
                .await
                .expect("persistencia simulada");
            batch.push(res.track_id, j + 1, Some(track_id.to_string()), None);
            observed.push(res.track_id);
        }
        flushed.add(batch.flush(&pool).await.expect("lote de pertenencias"));
        record_playlist_appearances(&pool, account_id, remote, &observed, true)
            .await
            .expect("apariciones por lote");
    }
    timer.mark("expansión de 192k pertenencias", t);

    assert_eq!(
        (memo.persisted(), memo.reused()),
        (TRACKS as u64, (MEMBERSHIPS - TRACKS) as u64),
        "una llamada al motor por pista distinta, no por aparición"
    );
    let chunks_per_playlist = (PER_PLAYLIST as usize).div_ceil(MEMBERSHIP_CHUNK_ROWS);
    assert_eq!(
        flushed,
        FlushReport {
            rows: MEMBERSHIPS as usize,
            chunks: PLAYLISTS as usize * chunks_per_playlist,
            statements: PLAYLISTS as usize * chunks_per_playlist * STATEMENTS_PER_CHUNK,
        }
    );
    assert!(
        // Antes eran 3 sentencias por aparición (576.000); ahora 3 por lote.
        flushed.statements * 50 < MEMBERSHIPS as usize,
        "{} sentencias para {} pertenencias: el lote no agrupa",
        flushed.statements,
        MEMBERSHIPS
    );
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM playlist_tracks").await,
        MEMBERSHIPS
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM library_memberships WHERE collection_type = 'playlist'"
        )
        .await,
        MEMBERSHIPS
    );
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM track_appearances").await,
        MEMBERSHIPS
    );
    assert_eq!(
        count(
            &pool,
            "SELECT COUNT(*) FROM tracks WHERE library_added_at IS NULL"
        )
        .await,
        0,
        "el materializado se recalcula para toda pista tocada por el lote"
    );

    // ── Favoritos: 30.000 entradas como las deja el motor ───────────────
    let t = Instant::now();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, is_liked) SELECT ?1, id, 1 FROM tracks",
    )
    .bind(account_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_memberships (account_id, track_id, collection_type, provider_item) \
         SELECT ?1, id, 'favorite', CAST(id AS TEXT) FROM tracks",
    )
    .bind(account_id)
    .execute(&pool)
    .await
    .unwrap();
    timer.mark("favoritos sembrados", t);

    // ── Conciliación del espejo (decisión 12): por conjuntos ────────────
    let t = Instant::now();
    // El proveedor dejó de devolver 300 favoritos (uno de cada cien).
    let present: BTreeSet<String> = (1..=TRACKS)
        .filter(|id| id % 100 != 50)
        .map(|id| id.to_string())
        .collect();
    let favorites = mirror::reconcile_favorites(&pool, account_id, service_id, &present)
        .await
        .expect("conciliación de favoritos");
    assert_eq!((favorites.quarantined, favorites.restored), (300, 0));

    let mut conn = pool.acquire().await.unwrap();
    let mut playlist_marks = 0;
    for (k, (playlist_id, _)) in playlists.iter().enumerate() {
        // El proveedor dejó de devolver la primera pista de cada playlist.
        let kept: BTreeSet<i64> = (1..PER_PLAYLIST)
            .map(|j| playlist_track(k as i64, j))
            .collect();
        let outcome = sync_quarantine::reconcile_collection(
            &mut conn,
            account_id,
            CollectionScope::Playlist(*playlist_id),
            &kept,
        )
        .await
        .expect("conciliación de playlist");
        playlist_marks += outcome.quarantined;
    }
    drop(conn);
    assert_eq!(playlist_marks, PLAYLISTS as u64);
    timer.mark("conciliación de 30k favoritos y 640 playlists", t);

    // ── Lo que la UI lee al terminar ─────────────────────────────────────
    let t = Instant::now();
    assert_eq!(
        sync_quarantine::count_favorites(&pool, account_id, QuarantineFilter::Live)
            .await
            .unwrap(),
        TRACKS - 300
    );
    assert_eq!(
        sync_quarantine::count_playlists(&pool, Some(account_id), QuarantineFilter::Live)
            .await
            .unwrap(),
        PLAYLISTS
    );
    let mut gaps = 0;
    for (playlist_id, _) in &playlists {
        let entries =
            sync_quarantine::list_playlist_entries(&pool, *playlist_id, QuarantineFilter::All)
                .await
                .unwrap();
        assert_eq!(entries.len() as i64, PER_PLAYLIST);
        gaps += entries.iter().filter(|entry| entry.gone).count();
    }
    assert_eq!(gaps as i64, PLAYLISTS, "un hueco marcado por playlist");
    assert_eq!(
        sync_quarantine::count_library_tracks(&pool, Some(account_id), QuarantineFilter::Live)
            .await
            .unwrap(),
        TRACKS,
        "toda pista sigue viva por su entrada o por otra playlist"
    );
    timer.mark("listados y contadores tras la corrida", t);

    let total = timer.report();
    assert_optional_budget(total);
}

/// La UI lee mientras el sync escribe lotes grandes: en un runtime de UN
/// hilo, la tarea de la UI solo avanza si el writer cede el turno, así que
/// sus lecturas completadas antes de que termine el writer demuestran que
/// los lotes no la bloquean.
#[tokio::test(flavor = "current_thread")]
async fn la_ui_lee_mientras_se_escriben_los_lotes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pool = file_pool(&dir).await;
    let (account_id, service_id) = seed_account(&pool).await;
    seed_catalog(&pool, service_id).await;

    let mut playlists = Vec::new();
    for k in 0..40 {
        let id = upsert_playlist_and_source(
            &pool,
            account_id,
            &format!("ui-{k}"),
            &format!("UI {k}"),
            None,
            None,
            1,
            0,
            None,
            0,
        )
        .await
        .unwrap()
        .unwrap();
        playlists.push(id);
    }

    let writer_done = Arc::new(AtomicBool::new(false));
    let reads_during_run = Arc::new(AtomicU64::new(0));

    let writer = {
        let pool = pool.clone();
        let done = writer_done.clone();
        tokio::spawn(async move {
            // 40 playlists × 1.200 filas: 3 lotes por playlist.
            let mut report = FlushReport::default();
            for (k, playlist_id) in playlists.iter().enumerate() {
                let mut batch = PlaylistMembershipBatch::new(account_id, *playlist_id);
                for j in 0..1_200 {
                    batch.push(((k as i64 * 1_200 + j) % TRACKS) + 1, j + 1, None, None);
                }
                report.add(batch.flush(&pool).await.expect("lote"));
            }
            done.store(true, Ordering::SeqCst);
            report
        })
    };

    let ui = {
        let pool = pool.clone();
        let done = writer_done.clone();
        let reads = reads_during_run.clone();
        tokio::spawn(async move {
            while !done.load(Ordering::SeqCst) {
                sync_quarantine::count_playlists(&pool, Some(account_id), QuarantineFilter::Live)
                    .await
                    .expect("lectura de la UI");
                if !done.load(Ordering::SeqCst) {
                    reads.fetch_add(1, Ordering::SeqCst);
                }
                tokio::task::yield_now().await;
            }
        })
    };

    let report = writer.await.expect("writer");
    ui.await.expect("ui");
    assert_eq!(report.chunks, 40 * 3);
    let reads = reads_during_run.load(Ordering::SeqCst);
    assert!(
        reads >= 10,
        "la UI solo completó {reads} lecturas mientras se escribían {} lotes",
        report.chunks
    );
}

// ── Progreso y cancelación desde la UI durante una corrida real ─────────

fn favorite_track(id: i64) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "title": format!("Scale favorite {id}"),
        "duration": 200,
        "isrc": format!("QZSCF{:07}", id),
        "track_number": 1,
        "media_number": 1,
        "performer": {"id": 501, "name": "Scale Artist"},
        "album": {
            "id": 9001,
            "title": "Scale Sessions",
            "released_at": 1_600_000_000i64,
            "artist": {"id": 501, "name": "Scale Artist"},
            "tracks": {"total": 1}
        }
    })
}

/// Emisor de la corrida que reenvía los eventos de progreso a la UI.
#[derive(Clone)]
struct UiChannel {
    progress: tokio::sync::mpsc::UnboundedSender<SyncRunEvent>,
    finished: Arc<Mutex<Option<SyncRunEvent>>>,
}

impl SyncRunEmitter for UiChannel {
    fn emit_started(&self, _event: &SyncRunEvent) {}
    fn emit_progress(&self, event: &SyncRunEvent) {
        let _ = self.progress.send(event.clone());
    }
    fn emit_finished(&self, event: &SyncRunEvent) {
        *self.finished.lock().unwrap() = Some(event.clone());
    }
    fn emit_error(&self, event: &SyncRunEvent) {
        *self.finished.lock().unwrap() = Some(event.clone());
    }
}

fn prefs_favorites() -> ImportPreferences {
    ImportPreferences {
        service_name: "qobuz".to_string(),
        favorite_tracks: true,
        favorite_albums: false,
        favorite_artists: false,
        playlists: false,
        purchases: false,
        library_history: false,
        include_appearances: false,
        force_retry_unavailable: false,
        only_playlist_ids: None,
        reopen_deleted_mixes: false,
    }
}

/// La UI recibe progreso, lee la BD y cancela mientras la corrida sigue: la
/// corrida se detiene en el límite de página, conserva lo importado y queda
/// `cancelled` (regla derivada del ADR-0006).
#[tokio::test(flavor = "current_thread")]
async fn la_ui_recibe_progreso_lee_y_cancela_durante_la_corrida() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pool = file_pool(&dir).await;
    let (account_id, service_id) = seed_account(&pool).await;

    const PAGES: i64 = 8;
    const PAGE: i64 = 50;
    let pages: Vec<Vec<serde_json::Value>> = (0..PAGES)
        .map(|p| {
            (0..PAGE)
                .map(|i| favorite_track(70_000 + p * PAGE + i))
                .collect()
        })
        .collect();
    let source = FakeLibrarySource::with_pages(pages).with_service_name("qobuz");

    let run_id = runs::insert_running_run(
        &pool,
        account_id,
        service_id,
        SyncScope::Favorites,
        "import_only",
    )
    .await
    .expect("corrida en running");
    let meta = RunMeta {
        run_id,
        account_id,
        service: "qobuz".to_string(),
        scope: "favorites".to_string(),
    };

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let channel = UiChannel {
        progress: tx,
        finished: Arc::new(Mutex::new(None)),
    };
    let finished = channel.finished.clone();

    let ui = {
        let pool = pool.clone();
        let finished = finished.clone();
        tokio::spawn(async move {
            let mut progress_seen = 0u64;
            let mut read_while_running = None;
            let mut cancelled = false;
            while let Some(event) = rx.recv().await {
                progress_seen += 1;
                if event.imported >= 2 * PAGE as u64 && !cancelled {
                    let favorites =
                        sync_quarantine::count_favorites(&pool, account_id, QuarantineFilter::Live)
                            .await
                            .expect("lectura de la UI durante la corrida");
                    if finished.lock().unwrap().is_none() {
                        read_while_running = Some(favorites);
                    }
                    cancelled = job::request_cancel(run_id);
                }
            }
            (progress_seen, read_while_running, cancelled)
        })
    };

    let cancel = job::register_live_run(run_id);
    let progress = SyncCallback(|_: &syncify_tauri_lib::commands::SyncProgressEvent| {});
    let result = job::run_favorites_job(
        &pool,
        &meta,
        service_id,
        &source,
        &prefs_favorites(),
        Some(&progress),
        &channel,
        cancel,
    )
    .await
    .expect("la cancelación no es un fallo");
    drop(channel);
    let (progress_seen, read_while_running, cancelled) = ui.await.expect("ui");

    assert!(
        cancelled,
        "la UI encontró la corrida viva y pidió cancelarla"
    );
    assert_eq!(result.status, "cancelled");
    let imported = result.imported_total;
    assert!(
        imported >= 2 * PAGE && imported < PAGES * PAGE,
        "se detuvo en un límite de página con lo importado conservado: {imported}"
    );
    assert_eq!(imported % PAGE, 0, "la página en curso se completa");
    assert!(
        progress_seen >= imported as u64,
        "progreso por pista durante la corrida: {progress_seen}"
    );
    let read = read_while_running.expect("la UI leyó antes del cierre de la corrida");
    assert!(read >= 2 * PAGE, "la lectura vio lo ya importado: {read}");
    assert_eq!(
        sync_quarantine::count_favorites(&pool, account_id, QuarantineFilter::Live)
            .await
            .unwrap(),
        imported,
        "lo importado antes de cancelar se conserva"
    );
    let run = runs::get_run(&pool, run_id).await.unwrap().unwrap();
    assert_eq!(run.status, "cancelled");
}

#[tokio::test]
async fn idx_albums_upc_is_used_by_barcode_lookup_query_plan() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pool = file_pool(&dir).await;

    // Verify the index exists after running migrations.
    let idx_name: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_albums_upc'",
    )
    .fetch_optional(&pool)
    .await
    .expect("sqlite_master lookup");
    assert_eq!(idx_name.as_deref(), Some("idx_albums_upc"));

    // Seed several albums with distinct UPCs so SQLite's planner evaluates the index.
    for i in 0..50 {
        sqlx::query("INSERT INTO albums (title, upc) VALUES (?, ?)")
            .bind(format!("Barcode Album {i}"))
            .bind(format!("0001234567{:02}", i))
            .execute(&pool)
            .await
            .expect("seed album");
    }

    let plan_rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        "EXPLAIN QUERY PLAN \
         SELECT id FROM albums WHERE upc = ? AND title = ? COLLATE NOCASE ORDER BY id LIMIT 1",
    )
    .bind("000123456725")
    .bind("Barcode Album 25")
    .fetch_all(&pool)
    .await
    .expect("EXPLAIN QUERY PLAN");

    let details: Vec<String> = plan_rows.into_iter().map(|(_, _, _, d)| d).collect();
    assert!(
        details
            .iter()
            .any(|d| d.contains("SEARCH albums USING INDEX idx_albums_upc")),
        "expected barcode lookup to use idx_albums_upc, got query plan: {:?}",
        details
    );
    assert!(
        !details.iter().any(|d| d.contains("SCAN albums")),
        "barcode lookup must not fall back to full table scan: {:?}",
        details
    );

    // Upgrade idempotency check: dropping the index and re-applying the DDL recreates it cleanly.
    sqlx::query("DROP INDEX idx_albums_upc")
        .execute(&pool)
        .await
        .expect("drop index");
    sqlx::query("CREATE INDEX IF NOT EXISTS idx_albums_upc ON albums(upc)")
        .execute(&pool)
        .await
        .expect("recreate index");
    let recreated: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_albums_upc'",
    )
    .fetch_optional(&pool)
    .await
    .expect("sqlite_master lookup after recreate");
    assert_eq!(recreated.as_deref(), Some("idx_albums_upc"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_track_batch_enriches_1k_and_5k_tracks_in_bounded_commits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let pool = file_pool(&dir).await;
    let (account_id, service_id) = seed_account(&pool).await;
    let engine = EnrichmentEngine::new();

    for (run_label, total_tracks, id_offset) in [
        ("1k", 1_000usize, 100_000usize),
        ("5k", 5_000usize, 200_000usize),
    ] {
        let mut batch = SyncTrackBatch::<usize>::new();
        for i in 0..total_tracks {
            let track_num = id_offset + i;
            let album_idx = i / 10;
            let input = SyncTrackInput {
                origin_meta: OriginTrackMetadata {
                    title: Some(format!("Batch Track {track_num}")),
                    artist: Some(format!("Batch Artist {}", album_idx % 200)),
                    album: Some(format!("Batch Album {run_label}-{album_idx}")),
                    album_artist: Some(format!("Batch Artist {}", album_idx % 200)),
                    track_number: Some((i % 10) as u32 + 1),
                    disc_number: Some(1),
                    isrc: Some(format!("USBT{:08}", track_num)),
                    barcode: Some(format!("88000{:08}", id_offset + album_idx)),
                    source_name: "qobuz".to_string(),
                    ..Default::default()
                },
                service_track_id: format!("batch-{run_label}-{track_num}"),
                service_name: "qobuz".to_string(),
                service_id,
                account_id,
                include_appearances: false,
                is_favorite: true,
                is_purchased: false,
                format: Some("FLAC".to_string()),
                bit_depth: Some(16),
                sample_rate: Some(44_100),
                quality_score: Some(80),
                audio_quality: Some("lossless".to_string()),
                cover_art_url: None,
                duration_ms: Some(120_000 + ((i as i64 * 1_733) % 300_000)),
                query_musicbrainz: false,
                album_is_favorite: false,
                album_provider_track_id: None,
            };
            batch.push(input, i);
        }

        let started = Instant::now();
        let (flushed, report) = batch.flush(&engine, &pool).await;
        let elapsed_ms = started.elapsed().as_millis();
        let expected_commits = total_tracks.div_ceil(ENRICHMENT_CHUNK_SIZE);

        eprintln!(
            "[sync-batch-bench] {run_label} ({total_tracks} tracks): {} ms, {} commits (chunk_size={})",
            elapsed_ms, report.commits, ENRICHMENT_CHUNK_SIZE
        );

        assert_eq!(flushed.len(), total_tracks);
        assert_eq!(report.total, total_tracks);
        assert_eq!(report.persisted, total_tracks);
        assert_eq!(report.failed, 0);
        assert_eq!(
            report.commits, expected_commits,
            "expected O(tracks / chunk_size) commits for {run_label}"
        );
    }

    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM tracks").await,
        6_000,
        "all 1k + 5k tracks persisted"
    );
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM track_sources").await,
        6_000,
        "all 1k + 5k track_sources persisted"
    );
    assert_eq!(
        count(&pool, "SELECT COUNT(*) FROM library_entries").await,
        6_000,
        "all 1k + 5k library_entries persisted"
    );
}

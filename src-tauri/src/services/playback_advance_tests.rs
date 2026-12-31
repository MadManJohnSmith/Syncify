//! #132 (P01, parte de #130) — avance automático y crédito de escucha en el
//! backend, con el motor simulado de `syncify_player::sim` (reloj virtual:
//! ninguna prueba espera audio real) y BD `:memory:` migrada.
//!
//! Congela:
//!   1. El fin natural de una pista dispara el avance en el backend: suena la
//!      siguiente sin intervención de la UI, el agregado transiciona con los
//!      `perform_*` reales y `player:advanced` sale con la generación nueva.
//!   2. repeat one (repite la actual, sin duplicar historial), repeat all
//!      (reconstruye el ciclo completo), repeat off con cola vacía (no avanza)
//!      y el guard de generación (una carga más nueva retira el avance).
//!   3. El crédito de escucha: Rust acumula 30 s REALES por el motor (pausa
//!      suspende sin borrar, seek re-ancla sin acreditar el salto, la
//!      velocidad divide) y acredita UNA vez por sesión; la nueva pista abre
//!      sesión nueva.
//!   4. El volumen del avance es el estado persistido (silencio → 0).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use syncify_player::sim::{SimHandle, SimulatedBackend, VirtualClock};
use syncify_player::PlayerEngine;
use tauri::{Listener, Manager};

use super::run_auto_advance;
use crate::commands::playback::perform_record_local_play;
use crate::commands::playback_queue::{
    perform_enqueue, perform_enqueue_provider_item, perform_get_playback_queue,
    perform_set_current, perform_set_modes,
};
use crate::commands::player::{player_load_track, player_seek, player_set_rate};
use crate::services::playback_session::PrefetchOutcome;
use crate::services::playback_session::{
    begin_listen_session, lock_core, ListenCredit, PlayerState,
};
use crate::services::stream_cache::StreamCacheState;
use crate::services::streaming::{ProviderStreamItem, StreamTarget};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const WAV_SAMPLE_RATE: u32 = 8000;

/// Escribe un WAV PCM mono de 16 bits (copiado del patrón de
/// `commands/player_tests.rs`) y devuelve la duración declarada.
fn write_wav_file(path: &Path, seconds: f64) -> f64 {
    let frames = (WAV_SAMPLE_RATE as f64 * seconds).round() as u32;
    let data_len = (frames as usize) * 2;
    let mut bytes = Vec::with_capacity(44 + data_len);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&WAV_SAMPLE_RATE.to_le_bytes());
    bytes.extend_from_slice(&(WAV_SAMPLE_RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for i in 0..frames {
        let value = (2.0 * std::f64::consts::PI * 440.0 * i as f64 / WAV_SAMPLE_RATE as f64).sin();
        bytes.extend_from_slice(&((value * 0.3 * i16::MAX as f64) as i16).to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write wav");
    frames as f64 / WAV_SAMPLE_RATE as f64
}

fn sim_engine_with_handle(clock: &VirtualClock) -> (PlayerEngine, SimHandle) {
    let backend = SimulatedBackend::new(clock.clone());
    let handle = backend.handle();
    (PlayerEngine::with_backend(Box::new(backend)), handle)
}

/// App de prueba con asa del backend simulado: motor simulado inyectado,
/// `StreamCacheState` y `AppState` con BD `:memory:` migrada.
async fn mock_advance_app_with_handle(
    db: sqlx::SqlitePool,
    clock: &VirtualClock,
) -> (tauri::App<tauri::test::MockRuntime>, SimHandle) {
    let app = tauri::test::mock_app();
    let state = PlayerState::default();
    let handle;
    {
        let mut core = lock_core(&state).expect("player core");
        let (engine, sim_handle) = sim_engine_with_handle(clock);
        core.engine = Some(engine);
        handle = sim_handle;
    }
    app.manage(state);
    app.manage(StreamCacheState::default());
    app.manage(crate::AppState {
        db,
        worker_state: crate::worker::DownloadWorkerState::new(2),
        enrichment_state: crate::enrichment_worker::EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(crate::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    (app, handle)
}

/// App de prueba sin asa (no interroga el log del backend simulado).
async fn mock_advance_app(
    db: sqlx::SqlitePool,
    clock: &VirtualClock,
) -> tauri::App<tauri::test::MockRuntime> {
    mock_advance_app_with_handle(db, clock).await.0
}

/// App de prueba cuyo resolver de streaming falla siempre: reproduce el
/// camino de #492 (el avance automático no encuentra fuente para la pista
/// siguiente).
async fn mock_advance_app_with_broken_resolution(
    db: sqlx::SqlitePool,
    clock: &VirtualClock,
) -> tauri::App<tauri::test::MockRuntime> {
    mock_advance_app_with_resolver(
        db,
        clock,
        Arc::new(|_db, _http, _target| {
            Box::pin(async { Err("sin fuente: la resolución falló".into()) })
        }),
    )
}

/// App de prueba con un resolver de streaming propio.
fn mock_advance_app_with_resolver(
    db: sqlx::SqlitePool,
    clock: &VirtualClock,
    resolver: crate::services::playback_session::StreamResolver,
) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    let state = PlayerState::with_resolver(resolver);
    {
        let mut core = lock_core(&state).expect("player core");
        let (engine, _handle) = sim_engine_with_handle(clock);
        core.engine = Some(engine);
    }
    app.manage(state);
    app.manage(StreamCacheState::default());
    app.manage(crate::AppState {
        db,
        worker_state: crate::worker::DownloadWorkerState::new(2),
        enrichment_state: crate::enrichment_worker::EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(crate::services::ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app
}

/// Servidor que responde las cabeceras del stream y no envía audio: la carga
/// se queda esperando el buffer inicial.
async fn spawn_stalled_stream_server() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/stream", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut request = [0u8; 2048];
            let _ = socket.read(&mut request).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\n")
                .await;
            open.push(socket);
        }
    });
    url
}

async fn memory_pool() -> sqlx::SqlitePool {
    // Varias conexiones a la vez (el avance automático abre una pista mientras
    // la cola sigue escribiendo): necesita un pool de más de una conexión, así
    // que no usa la plantilla clonada de conexión única.
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

/// Track de biblioteca con su WAV descargado: la rama local de `open`.
async fn seed_track_with_file(db: &sqlx::SqlitePool, dir: &Path, title: &str, seconds: f64) -> i64 {
    let track_id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(db)
        .await
        .unwrap();
    let path = dir.join(format!("{title}.wav"));
    write_wav_file(&path, seconds);
    sqlx::query("INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'WAV')")
        .bind(track_id)
        .bind(path.to_string_lossy().to_string())
        .execute(db)
        .await
        .unwrap();
    track_id
}

/// Carga y reproduce un track con el comando real (`seq` = generación).
async fn load_playing(app: &tauri::App<tauri::test::MockRuntime>, track_id: i64) -> u64 {
    player_load_track(
        app.handle().clone(),
        app.state::<PlayerState>(),
        app.state::<StreamCacheState>(),
        app.state::<crate::AppState>(),
        track_id,
        true,
        1.0,
    )
    .await
    .expect("carga del motor")
    .seq
}

/// Un paso del ticker con el reloj virtual avanzado `step` segundos.
fn tick_step(
    state: &PlayerState,
    clock: &VirtualClock,
    step: f64,
) -> crate::services::playback_session::TickOutput {
    clock.advance(Duration::from_secs_f64(step));
    state.tick(None)
}

fn credit_track_id(credit: &ListenCredit) -> i64 {
    match &credit.target {
        StreamTarget::Library(track_id) => *track_id,
        StreamTarget::Provider(_) => panic!("este test esperaba una pista de biblioteca"),
    }
}

/// Reproduce `seconds` en pasos de 0,25 s y devuelve el crédito si cruzó.
fn play_seconds(state: &PlayerState, clock: &VirtualClock, seconds: f64) -> bool {
    let steps = (seconds / 0.25).round() as usize;
    let mut credited = false;
    for _ in 0..steps {
        if tick_step(state, clock, 0.25).listen_credit.is_some() {
            credited = true;
        }
    }
    credited
}

// ---------------------------------------------------------------------------
// 1. Fin natural → el backend avanza sin la UI
// ---------------------------------------------------------------------------

#[tokio::test]
async fn al_terminar_una_pista_suena_la_siguiente_sin_intervencion_de_la_ui() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let b = seed_track_with_file(&db, dir.path(), "B", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    // Cola: A suena, B pendiente.
    let ids = perform_enqueue(&db, &[a, b], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    // `state.open` (no el comando) evita la preparación asíncrona de B: si
    // terminara antes que A, habría relevo sin hueco en vez de fin natural.
    let cache = app.state::<StreamCacheState>();
    let seq_a = state
        .open(app.handle(), &cache, &db, a, true, 1.0)
        .await
        .expect("carga A")
        .seq;

    // Fin natural de A: el ticker reporta `ended` con la generación de A.
    let out = tick_step(&state, &clock, 6.0);
    let ended = out.ended.expect("fin natural reportado");
    assert_eq!(ended.seq, seq_a);

    // El backend avanza: transición del agregado + carga en el motor.
    let payload = run_auto_advance(app.handle(), ended.seq)
        .await
        .expect("avance sin error")
        .expect("había pendiente que consumir");
    assert_eq!(payload.track_id, b);
    assert_eq!(payload.entry_id, ids[1]);

    // El motor ya suena la pista B en una generación nueva, posición 0.
    let out = tick_step(&state, &clock, 0.25);
    let tick = out.tick.expect("tick de la pista nueva");
    assert_eq!(tick.state, "playing");
    assert_eq!(tick.seq, payload.seq);
    assert!(tick.position_sec < 0.5, "la pista nueva empieza en 0");

    // El agregado: B es current, A al historial, posición a 0.
    let snapshot = perform_get_playback_queue(&db).await.unwrap();
    assert_eq!(
        snapshot.current.as_ref().expect("current B").entry_id,
        ids[1]
    );
    assert_eq!(snapshot.pending.len(), 0);
    assert_eq!(snapshot.history.last().expect("A en historial").track_id, a);
    assert_eq!(snapshot.position_sec, 0.0);
}

/// Prueba de escritorio de la 0.6.5: al terminar una pista, la cola saltaba la
/// siguiente. Mientras la siguiente llena su buffer, el motor sigue con la
/// anterior (ya terminada) y ese final no puede avisarse otra vez.
#[tokio::test]
async fn el_final_no_se_avisa_dos_veces_mientras_la_siguiente_carga_por_streaming() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let mut streamed = Vec::new();
    for title in ["B", "C"] {
        let id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(title)
            .fetch_one(&db)
            .await
            .unwrap();
        streamed.push(id);
    }
    let url = spawn_stalled_stream_server().await;
    let clock = VirtualClock::new();
    let app = mock_advance_app_with_resolver(
        db.clone(),
        &clock,
        Arc::new(move |_db, _http, _target| {
            let url = url.clone();
            Box::pin(async move {
                Ok(crate::services::streaming::ResolvedStream {
                    url,
                    dash: None,
                    info: crate::services::streaming::StreamSourceInfo {
                        service_name: "qobuz".to_string(),
                        service_track_id: "1".to_string(),
                        format: "FLAC".to_string(),
                        codec: Some("flac".to_string()),
                        container: Some("FLAC".to_string()),
                        extension: "flac".to_string(),
                        bit_depth: Some(16),
                        sample_rate: Some(44100),
                        quality_label: "FLAC 16 bits / 44.1 kHz".to_string(),
                        quality_tier: "lossless".to_string(),
                        source_name: "Qobuz API oficial".to_string(),
                        match_method: "direct".to_string(),
                    },
                })
            })
        }),
    );
    app.state::<StreamCacheState>()
        .set_cache_dir_override(dir.path().join("cache"));
    let state = app.state::<PlayerState>();

    let ids = perform_enqueue(&db, &[a, streamed[0], streamed[1]], false)
        .await
        .unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    let seq_a = load_playing(&app, a).await;
    let ended = tick_step(&state, &clock, 6.0).ended.expect("fin de A");

    let handle = app.handle().clone();
    let advance = tokio::spawn(async move { run_auto_advance(&handle, ended.seq).await });
    for _ in 0..150 {
        if lock_core(&state).unwrap().seq > seq_a {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        lock_core(&state).unwrap().seq > seq_a,
        "la carga de B publicó su generación"
    );

    for _ in 0..8 {
        assert!(
            tick_step(&state, &clock, 0.25).ended.is_none(),
            "el final de A ya se atendió: avisarlo otra vez saltaría B"
        );
    }
    advance.abort();
}

// ---------------------------------------------------------------------------
// 2. repeat one / repeat all / repeat off resueltos en el backend
// ---------------------------------------------------------------------------

#[tokio::test]
async fn repeat_one_repite_la_actual_con_sesion_nueva_y_sin_duplicar_historial() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    let ids = perform_enqueue(&db, &[a], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    perform_set_modes(&db, false, "one").await.unwrap();
    load_playing(&app, a).await;

    let ended = (0..80)
        .find_map(|_| tick_step(&state, &clock, 0.25).ended)
        .expect("fin natural");
    let payload = run_auto_advance(app.handle(), ended.seq)
        .await
        .expect("avance sin error")
        .expect("repeat one repite");
    assert_eq!(payload.track_id, a);
    assert_eq!(payload.entry_id, ids[0], "misma entrada, misma identidad");

    let out = tick_step(&state, &clock, 0.25);
    assert_eq!(out.tick.expect("tick").state, "playing", "vuelve a sonar");

    let snapshot = perform_get_playback_queue(&db).await.unwrap();
    assert!(
        snapshot.history.is_empty(),
        "repeat one no duplica historial"
    );
    assert_eq!(snapshot.position_sec, 0.0);
}

/// PL-20: con pistas en la cola, `repeat one` repite la actual en vez de
/// pasar a la cabeza de los pendientes.
#[tokio::test]
async fn repeat_one_repite_la_actual_aunque_haya_pendientes() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let b = seed_track_with_file(&db, dir.path(), "B", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    let ids = perform_enqueue(&db, &[a, b], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    perform_set_modes(&db, false, "one").await.unwrap();
    load_playing(&app, a).await;

    let ended = (0..80)
        .find_map(|_| tick_step(&state, &clock, 0.25).ended)
        .expect("fin natural");
    let payload = run_auto_advance(app.handle(), ended.seq)
        .await
        .expect("avance sin error")
        .expect("repeat one repite");
    assert_eq!(payload.track_id, a, "repite A, no salta a B");

    let snapshot = perform_get_playback_queue(&db).await.unwrap();
    assert_eq!(snapshot.pending.len(), 1, "B sigue pendiente");
    assert_eq!(snapshot.pending[0].track_id, b);
}

#[tokio::test]
async fn repeat_all_reconstruye_el_ciclo_completo_y_lo_vuelve_a_recorrer() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let b = seed_track_with_file(&db, dir.path(), "B", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    let ids = perform_enqueue(&db, &[a, b], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    perform_set_modes(&db, false, "all").await.unwrap();
    load_playing(&app, a).await;

    // A termina → suena B.
    let ended_a = (0..40)
        .find_map(|_| tick_step(&state, &clock, 0.25).ended)
        .expect("fin de A");
    let payload_b = run_auto_advance(app.handle(), ended_a.seq)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(payload_b.track_id, b);

    // B termina → repeat all reconstruye el ciclo [A, B] y arranca por A.
    let ended_b = (0..40)
        .find_map(|_| tick_step(&state, &clock, 0.25).ended)
        .expect("fin de B");
    let payload_a = run_auto_advance(app.handle(), ended_b.seq)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(payload_a.track_id, a);
    assert_eq!(payload_a.entry_id, ids[0], "el ciclo conserva identidades");

    let snapshot = perform_get_playback_queue(&db).await.unwrap();
    assert_eq!(
        snapshot.current.as_ref().expect("current A").entry_id,
        ids[0]
    );
    let pending: Vec<i64> = snapshot.pending.iter().map(|e| e.track_id).collect();
    assert_eq!(pending, vec![b], "B vuelve a la cola para cerrar el ciclo");
}

/// #644: el ciclo de `repeat all` se reconstruye en el backend; el evento debe
/// llevar los pendientes nuevos o «a continuación» queda vacío en la UI.
#[tokio::test]
async fn repeat_all_publica_en_el_evento_los_pendientes_del_ciclo_reconstruido() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let b = seed_track_with_file(&db, dir.path(), "B", 5.0).await;
    let c = seed_track_with_file(&db, dir.path(), "C", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    // Historial [A, B], suena C, sin pendientes.
    let ids = perform_enqueue(&db, &[a, b, c], false).await.unwrap();
    for (entry_id, track_id) in ids.iter().zip([a, b, c]) {
        perform_set_current(&db, entry_id, track_id).await.unwrap();
    }
    perform_set_modes(&db, false, "all").await.unwrap();
    load_playing(&app, c).await;

    let ended = (0..40)
        .find_map(|_| tick_step(&state, &clock, 0.25).ended)
        .expect("fin de C");
    let payload = run_auto_advance(app.handle(), ended.seq)
        .await
        .unwrap()
        .expect("repeat all reconstruye");

    assert_eq!(payload.entry_id, ids[0], "el ciclo arranca por A");
    assert_eq!(
        payload.pending_entry_ids.as_deref(),
        Some(&ids[1..]),
        "B y C vuelven a «a continuación» en el orden del agregado"
    );
    let snapshot = perform_get_playback_queue(&db).await.unwrap();
    let pending: Vec<&str> = snapshot
        .pending
        .iter()
        .map(|e| e.entry_id.as_str())
        .collect();
    assert_eq!(
        payload.pending_entry_ids.unwrap(),
        pending,
        "el evento y el agregado coinciden"
    );
}

/// Un avance normal no reescribe la cola de la UI.
#[tokio::test]
async fn un_avance_a_la_cabeza_no_publica_pendientes() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let b = seed_track_with_file(&db, dir.path(), "B", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    let ids = perform_enqueue(&db, &[a, b], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    perform_set_modes(&db, false, "all").await.unwrap();
    load_playing(&app, a).await;

    let ended = (0..40)
        .find_map(|_| tick_step(&state, &clock, 0.25).ended)
        .expect("fin de A");
    let payload = run_auto_advance(app.handle(), ended.seq)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(payload.entry_id, ids[1]);
    assert_eq!(payload.pending_entry_ids, None);
}

/// #644: tras `stop` el motor no tiene pista; MPRIS no debe seguir publicando
/// la identidad de la anterior.
#[tokio::test]
async fn stop_retira_la_identidad_de_la_pista_de_mpris() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();
    load_playing(&app, a).await;
    let before = tick_step(&state, &clock, 0.25).mpris.expect("mpris");
    assert_eq!(before.track_id, Some(a));

    state.stop(&app.state::<StreamCacheState>()).unwrap();

    let after = tick_step(&state, &clock, 0.25).mpris.expect("mpris");
    assert_eq!(after.track_id, None);
    assert!(
        lock_core(&state).unwrap().listen_session_id.is_none(),
        "sin pista no hay sesión de escucha"
    );
}

#[tokio::test]
async fn repeat_off_con_cola_vacia_deja_la_reproduccion_parada() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    let ids = perform_enqueue(&db, &[a], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    load_playing(&app, a).await;

    let ended = (0..80)
        .find_map(|_| tick_step(&state, &clock, 0.25).ended)
        .expect("fin natural");
    let result = run_auto_advance(app.handle(), ended.seq).await.unwrap();
    assert!(
        result.is_none(),
        "repeat off sin pendientes: nada que hacer"
    );
    // El motor sigue en la pista terminada; nadie cargó nada nuevo.
    let out = tick_step(&state, &clock, 0.25);
    assert!(
        out.ended.is_none(),
        "el fin ya se reportó; no hay carga nueva"
    );
}

#[tokio::test]
async fn una_carga_mas_nueva_retira_el_avance_automatico() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let b = seed_track_with_file(&db, dir.path(), "B", 5.0).await;
    let c = seed_track_with_file(&db, dir.path(), "C", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;

    let ids = perform_enqueue(&db, &[a, b], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    let seq_a = load_playing(&app, a).await;

    // El usuario (UI) carga otra pista mientras A sigue "vigente": generación
    // nueva para el motor.
    let _seq_c = load_playing(&app, c).await;

    // El avance automático de la generación de A llega tarde: se retira sin
    // tocar el agregado.
    let result = run_auto_advance(app.handle(), seq_a).await.unwrap();
    assert!(result.is_none(), "generación superada: nada que hacer");
    let snapshot = perform_get_playback_queue(&db).await.unwrap();
    assert_eq!(
        snapshot.current.as_ref().expect("current intacto").entry_id,
        ids[0],
        "el agregado no fue tocado por el avance retirado"
    );
    assert_eq!(snapshot.pending.len(), 1, "B sigue pendiente");
}

#[tokio::test]
async fn el_fin_de_cola_emite_player_queue_ended() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    let ids = perform_enqueue(&db, &[a], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    load_playing(&app, a).await;
    let ended = (0..80)
        .find_map(|_| tick_step(&state, &clock, 0.25).ended)
        .expect("fin natural");

    let (tx, rx) = std::sync::mpsc::channel::<u64>();
    app.listen("player:queue-ended", move |event| {
        let payload: serde_json::Value = serde_json::from_str(event.payload()).unwrap();
        tx.send(payload["seq"].as_u64().unwrap()).unwrap();
    });

    super::spawn_auto_advance(app.handle().clone(), ended.seq);

    let seq = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("evento player:queue-ended");
    assert_eq!(
        seq, ended.seq,
        "la generación es la de la pista que terminó"
    );
}

#[tokio::test]
async fn una_carga_mas_nueva_no_emite_player_queue_ended() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let c = seed_track_with_file(&db, dir.path(), "C", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;

    let ids = perform_enqueue(&db, &[a], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    let seq_a = load_playing(&app, a).await;
    // La UI cargó otra pista: el avance de la generación de A se retira y no
    // es un fin de cola.
    let _seq_c = load_playing(&app, c).await;

    let (tx, rx) = std::sync::mpsc::channel::<u64>();
    app.listen("player:queue-ended", move |event| {
        let payload: serde_json::Value = serde_json::from_str(event.payload()).unwrap();
        tx.send(payload["seq"].as_u64().unwrap()).unwrap();
    });

    super::spawn_auto_advance(app.handle().clone(), seq_a);

    assert!(
        rx.recv_timeout(Duration::from_millis(500)).is_err(),
        "una generación superada no es un fin de cola"
    );
}

// ---------------------------------------------------------------------------
// 3. Crédito de escucha: 30 s reales acumulados por Rust, una vez por sesión
// ---------------------------------------------------------------------------

#[tokio::test]
async fn treinta_segundos_reales_acreditan_una_unica_vez_por_sesion() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 40.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    load_playing(&app, a).await;

    // 29,75 s acreditados: nada.
    assert!(!play_seconds(&state, &clock, 29.75), "29,75 s no acreditan");
    // El paso que cruza 30,0 s: exactamente un crédito.
    let out = tick_step(&state, &clock, 0.25);
    let credit = out.listen_credit.expect("30,0 s acreditan");
    assert_eq!(credit_track_id(&credit), a);
    // Y no vuelve a acreditar en el resto de la pista.
    assert!(!play_seconds(&state, &clock, 5.0), "una vez por sesión");

    // El crédito real llega a play_count UNA vez (idempotente por sesión).
    let stats = perform_record_local_play(&db, credit_track_id(&credit), &credit.listen_session_id)
        .await
        .expect("crédito aplicado");
    assert!(stats.counted);
    assert_eq!(stats.play_count, 1);
    let replay =
        perform_record_local_play(&db, credit_track_id(&credit), &credit.listen_session_id)
            .await
            .expect("reintento idempotente");
    assert!(!replay.counted, "la misma sesión nunca cuenta dos veces");
    assert_eq!(replay.play_count, 1);
}

#[tokio::test]
async fn el_seek_no_acredita_el_tramo_saltado() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 120.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    load_playing(&app, a).await;
    assert!(!play_seconds(&state, &clock, 2.0), "2 s escuchados");

    // Seek de 2 s a 20 s: el salto de 18 s NO acredita (re-anclaje).
    player_seek(
        app.handle().clone(),
        app.state::<PlayerState>(),
        app.state::<StreamCacheState>(),
        20.0,
    )
    .expect("seek");
    let out = tick_step(&state, &clock, 0.25);
    assert!(out.listen_credit.is_none(), "el salto no acredita");

    // Desde el ancla: 2 + 27,75 = 29,75 s reales → nada.
    assert!(!play_seconds(&state, &clock, 27.75), "29,75 s: nada aún");
    // +0,25 → 30,0 reales.
    let out = tick_step(&state, &clock, 0.25);
    assert!(
        out.listen_credit.is_some(),
        "sólo los segundos realmente reproducidos acreditan"
    );
}

#[tokio::test]
async fn la_velocidad_acredita_segundos_de_reloj_no_de_medio() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 200.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();

    load_playing(&app, a).await;
    player_set_rate(app.state::<PlayerState>(), 2.0).expect("rate 2x");

    // A 2×, el medio avanza 0,5 s por tick; el crédito acumula 0,25 s reales
    // por tick: 30 s de reloj (120 ticks), NO 15 s (60 ticks) ni 60 de medio.
    assert!(
        !play_seconds(&state, &clock, 29.75),
        "29,75 s de reloj: nada"
    );
    let out = tick_step(&state, &clock, 0.25);
    assert!(out.listen_credit.is_some(), "30 s de reloj acreditan");
}

#[tokio::test]
async fn una_efimera_cruza_el_umbral_con_su_identidad_de_entrada() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let track_id = seed_track_with_file(&db, dir.path(), "Motor sintético", 40.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app(db.clone(), &clock).await;
    load_playing(&app, track_id).await;
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&db)
        .await
        .expect("Qobuz");
    let entry_id = perform_enqueue_provider_item(&db, service_id, "qobuz-preview-2", false)
        .await
        .expect("encolar efímera");
    {
        let state = app.state::<PlayerState>();
        let mut core = lock_core(&state).expect("core");
        begin_listen_session(
            &mut core,
            StreamTarget::Provider(ProviderStreamItem {
                entry_id: entry_id.clone(),
                service_id,
                service_track_id: "qobuz-preview-2".into(),
            }),
        );
    }

    clock.advance(Duration::from_secs_f64(29.75));
    assert!(app
        .state::<PlayerState>()
        .tick(None)
        .listen_credit
        .is_none());
    clock.advance(Duration::from_secs_f64(0.25));
    let credit = app
        .state::<PlayerState>()
        .tick(None)
        .listen_credit
        .expect("30 s reales");
    assert_eq!(
        credit.target,
        StreamTarget::Provider(ProviderStreamItem {
            entry_id,
            service_id,
            service_track_id: "qobuz-preview-2".into(),
        })
    );
}

// ---------------------------------------------------------------------------
// 5. Gapless (#136): el motor encadena y el ticker aplica la transición
// ---------------------------------------------------------------------------

#[tokio::test]
async fn el_relevo_gapless_avanza_la_cola_sin_player_ended_ni_recarga() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    let b = seed_track_with_file(&db, dir.path(), "B", 5.0).await;
    let clock = VirtualClock::new();
    let app = mock_advance_app_with_handle(db.clone(), &clock).await;
    let (app, handle) = app;
    let state = app.state::<PlayerState>();
    let cache = app.state::<StreamCacheState>();

    let ids = perform_enqueue(&db, &[a, b], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    // `state.open` (no el comando) evita el prefetch asíncrono del comando:
    // el test controla cuándo se prepara la siguiente.
    let seq_a = state
        .open(app.handle(), &cache, &db, a, true, 1.0)
        .await
        .expect("carga A")
        .seq;
    let log_after_load = handle.log().len();

    let outcome = state
        .prefetch_for_queue(app.handle(), &db, seq_a)
        .await
        .expect("prefetch de B");
    let PrefetchOutcome::Queued { entry_id } = outcome else {
        panic!("la siguiente entrada debía quedar encadenada");
    };
    assert_eq!(entry_id, ids[1]);
    // Encadenar no paró el transporte: solo se añadió una fuente al sink.
    assert!(
        !handle.log()[log_after_load..].iter().any(|op| op == "stop"),
        "el prefetch no debe reiniciar el dispositivo ni vaciar la cola"
    );

    // A (5 s) termina en plena pista B: no hay `player:ended`, hay relevo.
    let out = tick_step(&state, &clock, 6.0);
    assert!(
        out.ended.is_none(),
        "el encadenado no debe reportar un fin con hueco"
    );
    let advanced = out.gapless_advanced.expect("relevo gapless");
    assert_eq!(advanced.entry_id, ids[1]);
    assert!(advanced.seq > seq_a, "el relevo abre una generación nueva");
    let tick = out.tick.expect("tick de la pista encadenada");
    assert_eq!(tick.seq, advanced.seq);
    assert_eq!(tick.state, "playing");
    assert!((tick.position_sec - 1.0).abs() < 1e-6, "B lleva ~1 s");

    // #821: el relevo se anuncia con lo que el ticker ya sabe, sin esperar a
    // la transición del agregado en SQLite.
    let announced = super::PlayerAdvancedPayload::from_gapless_relay(&advanced)
        .expect("la cabeza de los pendientes se anuncia al instante");
    assert_eq!(announced.seq, advanced.seq);
    assert_eq!(announced.track_id, b);
    assert_eq!(announced.entry_id, ids[1]);
    assert!(announced.previous_entry_id.is_none() && announced.pending_entry_ids.is_none());

    // La transición del agregado se aplica sin volver a cargar el motor.
    let payload = super::run_gapless_advance(app.handle(), advanced.seq, &advanced.entry_id)
        .await
        .expect("avance gapless")
        .expect("payload de avance");
    assert_eq!(payload.seq, advanced.seq);
    assert_eq!(payload.track_id, b);
    assert_eq!(payload.entry_id, ids[1]);
    // El resultado de la transición no repite el anuncio ya emitido.
    assert!(payload.repeats(&announced));
    assert!(
        !handle.log()[log_after_load..].iter().any(|op| op == "stop"),
        "aplicar la transición no debe recargar ni parar el motor"
    );

    let snapshot = perform_get_playback_queue(&db).await.unwrap();
    assert_eq!(
        snapshot.current.as_ref().expect("current B").entry_id,
        ids[1]
    );
    assert_eq!(snapshot.pending.len(), 0);
    assert_eq!(snapshot.history.last().expect("A").track_id, a);
    assert!((snapshot.position_sec - 1.0).abs() < 1e-6);
}

/// #821: solo la cabeza de los pendientes se anuncia al instante; `repeat one`
/// y `repeat all` llevan datos que únicamente la transición conoce.
#[test]
fn el_anuncio_inmediato_del_relevo_gapless_solo_cubre_la_cabeza_de_pendientes() {
    use crate::services::playback_session::GaplessAdvanced;

    let mut advanced = GaplessAdvanced {
        seq: 7,
        entry_id: "entry-ephemeral".into(),
        target: StreamTarget::Provider(ProviderStreamItem {
            entry_id: "entry-ephemeral".into(),
            service_id: 3,
            service_track_id: "svc-track".into(),
        }),
        announce_early: true,
    };

    let early = super::PlayerAdvancedPayload::from_gapless_relay(&advanced)
        .expect("la entrada efímera también se anuncia");
    assert_eq!(early.track_id, 0, "una efímera no tiene Track");
    assert_eq!(early.service_id, Some(3));
    assert_eq!(early.service_track_id.as_deref(), Some("svc-track"));

    // Un resultado con datos de la transición (ciclo reconstruido, previous)
    // no es un duplicado: la UI los necesita.
    let mut with_cycle = early.clone();
    with_cycle.pending_entry_ids = Some(vec!["entry-b".into()]);
    assert!(!with_cycle.repeats(&early));
    let mut other_entry = early.clone();
    other_entry.entry_id = "entry-other".into();
    assert!(!other_entry.repeats(&early));

    advanced.announce_early = false;
    assert!(super::PlayerAdvancedPayload::from_gapless_relay(&advanced).is_none());
}

// ---------------------------------------------------------------------------
// 6. Fallo del avance automático (#492): la UI recibe el aviso
// ---------------------------------------------------------------------------

#[tokio::test]
async fn un_avance_automatico_fallido_emite_player_advance_failed() {
    let db = memory_pool().await;
    let dir = tempfile::tempdir().expect("tmp");
    let a = seed_track_with_file(&db, dir.path(), "A", 5.0).await;
    // B es una pista sin descarga: abrirla pasa por el resolver, que falla.
    let b: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('B') RETURNING id")
        .fetch_one(&db)
        .await
        .unwrap();
    let clock = VirtualClock::new();
    let app = mock_advance_app_with_broken_resolution(db.clone(), &clock).await;
    let state = app.state::<PlayerState>();
    let cache = app.state::<StreamCacheState>();

    let ids = perform_enqueue(&db, &[a, b], false).await.unwrap();
    perform_set_current(&db, &ids[0], a).await.unwrap();
    // `state.open` directo (sin el prefetch asíncrono del comando) para que el
    // ticker sea el único que reporta el fin de A.
    let seq_a = state
        .open(app.handle(), &cache, &db, a, true, 1.0)
        .await
        .expect("carga A")
        .seq;
    let ended = (0..80)
        .find_map(|_| tick_step(&state, &clock, 0.25).ended)
        .expect("fin natural de A");
    assert_eq!(ended.seq, seq_a);

    let (tx, rx) = std::sync::mpsc::channel::<(u64, String)>();
    app.listen("player:advance-failed", move |event| {
        let payload: serde_json::Value = serde_json::from_str(event.payload()).unwrap();
        tx.send((
            payload["seq"].as_u64().unwrap(),
            payload["error"].as_str().unwrap().to_string(),
        ))
        .unwrap();
    });

    super::spawn_auto_advance(app.handle().clone(), ended.seq);

    let (seq, error) = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("evento player:advance-failed");
    assert_eq!(
        seq, ended.seq,
        "la generación es la de la pista que terminó"
    );
    assert!(
        error.contains("sin fuente"),
        "el error saneado de la resolución viaja a la UI: {error}"
    );
}

//! #451: los cinco caminos de una descarga de punta a punta: favoritos,
//! resultado parcial, reintentar, cancelar y reiniciar.
//!
//! Corre el job, la cola y el worker de producción contra un Qobuz simulado en
//! loopback, y comprueba lo que ve el usuario: el estado del job, el registro de
//! descargas y los ficheros en disco.

mod synthetic_media;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use syncify_tauri_lib::commands::accounts::perform_get_accounts_subscription_validity;
use syncify_tauri_lib::commands::queue::perform_cancel_download;
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::download::job_events::refresh_and_snapshot;
use syncify_tauri_lib::download::jobs::{self, DownloadJobFilter, DownloadJobRequest};
use syncify_tauri_lib::services::animated_cover::set_cached_animated_cover_bytes;
use syncify_tauri_lib::services::musicbrainz::{
    set_cached_musicbrainz_recording, MusicBrainzClient, MusicBrainzRecording,
};
use syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV;
use syncify_tauri_lib::worker::{DownloadWorker, DownloadWorkerState};
use synthetic_media::{build_flac, build_jpeg, SAMPLE_RATE};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const ARTIST: &str = "Queue Artist";
const ALBUM: &str = "Queue Album";
const ACTIVE_SESSION: &str = "qobuz_e2e_token_0123456789";
const FAVORITES: i64 = 3;
/// Más de lo que el descargador guarda en memoria antes de escribir, para que
/// media transferencia deje datos en disco.
const SECONDS: i64 = 8;

/// El entorno y las cachés son del proceso: los caminos van de uno en uno.
static PROCESS_STATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn title(track: i64) -> String {
    format!("Favorite {track}")
}

fn isrc(track: i64) -> String {
    format!("USQUE26{track:05}")
}

/// Id de la pista en el servicio, distinto del local.
fn service_track_id(track: i64) -> i64 {
    70_000 + track
}

// ── Qobuz simulado ───────────────────────────────────────────────────────────

#[derive(Default)]
struct Faults {
    /// Pistas que el servicio se niega a entregar.
    refused: HashSet<i64>,
    /// Sesión cuyos enlaces de audio rechaza el servidor de ficheros.
    refused_session: Option<String>,
    /// Pistas de las que solo entrega el fragmento de 30 s.
    previews: HashSet<i64>,
    /// Pistas cuya transferencia se queda a la mitad.
    stalled: HashSet<i64>,
    /// El audio no llega hasta que se hayan pedido estas pistas distintas y,
    /// si es `true`, también la portada.
    audio_waits_for: (usize, bool),
    /// Lo que se ha pedido hasta ahora.
    streams_requested: HashSet<i64>,
    cover_requested: bool,
}

#[derive(Clone)]
struct Provider {
    base: String,
    faults: Arc<Mutex<Faults>>,
}

impl Provider {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
        let provider = Provider {
            base: format!("http://{}", listener.local_addr().expect("mock address")),
            faults: Arc::default(),
        };
        let serving = provider.clone();
        let flac = Arc::new(build_flac(SECONDS as u64 * SAMPLE_RATE as u64));
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serving.clone().answer(socket, flac.clone()));
            }
        });
        provider
    }

    fn set(&self, change: impl FnOnce(&mut Faults)) {
        change(&mut self.faults.lock().expect("faults"));
    }

    fn audio_may_arrive(&self) -> bool {
        let faults = self.faults.lock().expect("faults");
        let (streams, cover) = faults.audio_waits_for;
        faults.streams_requested.len() >= streams && (faults.cover_requested || !cover)
    }

    async fn answer(self, mut socket: TcpStream, flac: Arc<Vec<u8>>) {
        let mut buffer = vec![0u8; 32 * 1024];
        let read = socket.read(&mut buffer).await.unwrap_or(0);
        let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
        let target = request.split_whitespace().nth(1).unwrap_or_default();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let params: HashMap<&str, &str> =
            query.split('&').filter_map(|p| p.split_once('=')).collect();
        let requested = |id: &str| id.parse::<i64>().unwrap_or_default() - service_track_id(0);

        let mut stalled = false;
        if path == "/cover.jpg" {
            self.set(|faults| faults.cover_requested = true);
        } else if let Some(id) = path.strip_prefix("/stream/") {
            self.set(|faults| {
                faults.streams_requested.insert(requested(id));
            });
            while !self.audio_may_arrive() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        let (status, kind, body) = match path {
            "/track/get" => {
                let track = requested(params.get("track_id").unwrap_or(&""));
                (
                    200,
                    "application/json",
                    self.track(track).to_string().into_bytes(),
                )
            }
            "/track/getFileUrl" => {
                let id = params.get("track_id").unwrap_or(&"");
                let faults = self.faults.lock().expect("faults");
                let preview = faults.previews.contains(&requested(id));
                let session = request
                    .lines()
                    .filter_map(|line| line.split_once(": "))
                    .find(|(name, _)| name.eq_ignore_ascii_case("x-user-auth-token"))
                    .map_or("", |(_, token)| token);
                let url = serde_json::json!({
                    "url": format!("{}/stream/{id}?session={session}", self.base),
                    "mime_type": if preview { "audio/mpeg" } else { "audio/flac" },
                });
                (200, "application/json", url.to_string().into_bytes())
            }
            "/cover.jpg" => (200, "image/jpeg", build_jpeg()),
            "/album/get" => {
                let album = serde_json::json!({"id": "9001", "title": ALBUM});
                (200, "application/json", album.to_string().into_bytes())
            }
            stream if stream.starts_with("/stream/") => {
                let track = requested(&stream["/stream/".len()..]);
                let faults = self.faults.lock().expect("faults");
                stalled = faults.stalled.contains(&track);
                let session = params.get("session").map(|token| token.to_string());
                if faults.refused.contains(&track) || session == faults.refused_session {
                    (403, "text/plain", Vec::new())
                } else if faults.previews.contains(&track) {
                    (
                        200,
                        "audio/mpeg",
                        b"ID3\x04\0\0\0\0\0\0\xff\xfb\x90\0".to_vec(),
                    )
                } else {
                    (200, "audio/flac", flac.to_vec())
                }
            }
            _ => (404, "application/json", b"{}".to_vec()),
        };
        let head = format!(
            "HTTP/1.1 {status} Mock\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = socket.write_all(head.as_bytes()).await;
        if stalled {
            let _ = socket.write_all(&body[..body.len() / 2]).await;
            // Hasta que el cliente cuelgue.
            let _ = socket.read(&mut buffer).await;
            return;
        }
        let _ = socket.write_all(&body).await;
    }

    fn track(&self, track: i64) -> serde_json::Value {
        let cover = format!("{}/cover.jpg", self.base);
        serde_json::json!({
            "id": service_track_id(track),
            "title": title(track),
            "duration": SECONDS,
            "isrc": isrc(track),
            "track_number": track,
            "media_number": 1,
            "maximum_bit_depth": 16,
            "maximum_sampling_rate": 44.1,
            "performer": {"name": ARTIST},
            "album": {
                "id": "9001",
                "title": ALBUM,
                "release_type": "album",
                "release_date_original": "2020-01-01",
                "released_at": 1_600_000_000i64,
                "artist": {"name": ARTIST},
                "image": {"small": cover, "large": cover},
                "tracks_count": FAVORITES,
                "media_count": 1,
                "genre": {"name": "Electronic"},
            },
        })
    }
}

// ── Biblioteca ───────────────────────────────────────────────────────────────

async fn open_db(folder: &Path) -> SqlitePool {
    let db_path = folder.join("syncify.db");
    if !db_path.exists() {
        syncify_tauri_lib::db::populate_migrated_file_db(&db_path)
            .await
            .expect("populate migrated template");
    }
    SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(
            syncify_tauri_lib::db::test_fast_file_connect_options(&db_path)
                .busy_timeout(Duration::from_secs(10)),
        )
        .await
        .expect("open database")
}

/// Favoritas descargables, una canción que no lo es, y nada que salga a la
/// red: letras y sidecars apagados, MusicBrainz y portada animada desde caché.
async fn seed_library(db: &SqlitePool, music: &Path, favorites: i64, parallel: i64) {
    let qobuz: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(db)
        .await
        .expect("qobuz service");
    let credentials = serde_json::json!({"user_auth_token": ACTIVE_SESSION, "user_id": "1"});
    sqlx::query(
        "INSERT INTO accounts \
         (service_id, display_name, credentials_json, is_active, state, subscription_status) \
         VALUES (?, 'Qobuz', ?, 1, 'enabled', 'active')",
    )
    .bind(qobuz)
    .bind(crypto::encrypt(&credentials.to_string()).expect("encrypt credentials"))
    .execute(db)
    .await
    .expect("account");
    sqlx::raw_sql(&format!(
        "INSERT INTO albums (id, title) VALUES (1, '{ALBUM}'); \
         INSERT INTO artists (id, name) VALUES (1, '{ARTIST}'); \
         UPDATE lyrics_provider_settings SET enabled = 0;"
    ))
    .execute(db)
    .await
    .expect("catalog");
    for track in 1..=favorites + 1 {
        sqlx::query(
            "INSERT INTO tracks \
             (id, title, duration_ms, isrc, track_number, disc_number, album_id, is_favorite) \
             VALUES (?, ?, ?, ?, ?, 1, 1, ?)",
        )
        .bind(track)
        .bind(title(track))
        .bind(SECONDS * 1000)
        .bind(isrc(track))
        .bind(track)
        .bind(track <= favorites)
        .execute(db)
        .await
        .expect("track");
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, 1, 'primary')",
        )
        .bind(track)
        .execute(db)
        .await
        .expect("track artist");
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format, \
             bit_depth, sample_rate, quality_score, available) \
             VALUES (?, ?, ?, 'FLAC', 16, 44100, 1000, 1)",
        )
        .bind(track)
        .bind(qobuz)
        .bind(service_track_id(track).to_string())
        .execute(db)
        .await
        .expect("track source");
        set_cached_musicbrainz_recording(
            &MusicBrainzClient::isrc_cache_key(&isrc(track)),
            Some(MusicBrainzRecording {
                id: format!("00000000-0000-0000-0000-{track:012}"),
                title: title(track),
                artist_credit: None,
                releases: None,
                genres: None,
                tags: None,
                isrcs: None,
            }),
        );
    }
    sqlx::query("UPDATE sync_settings SET max_concurrent_downloads = ? WHERE id = 1")
        .bind(parallel)
        .execute(db)
        .await
        .expect("parallel downloads");
    set_cached_animated_cover_bytes(ARTIST, ALBUM, b"offline".to_vec());
    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(music.to_string_lossy().into_owned())
        .execute(db)
        .await
        .expect("download folder");
    for key in [
        "dl_generate_lyrics_lrc",
        "dl_generate_animated_cover",
        "dl_generate_booklet",
        "dl_generate_artist_sidecars",
    ] {
        sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES (?, 'false')")
            .bind(key)
            .execute(db)
            .await
            .expect("sidecar setting");
    }
}

struct App {
    folder: TempDir,
    db: SqlitePool,
    provider: Provider,
    worker: DownloadWorkerState,
    _loopback_covers: syncify_tauri_lib::download::cover_art::LoopbackCoverGuard,
}

impl App {
    async fn new() -> Self {
        Self::with(FAVORITES, 2).await
    }

    /// `favorites` pistas y `parallel` descargas a la vez.
    async fn with(favorites: i64, parallel: i64) -> Self {
        let _ = crypto::init_crypto([42u8; 32]);
        for var in ["QOBUZ_APP_ID", "QOBUZ_APP_SECRET", "QOBUZ_USER_TOKEN"] {
            std::env::remove_var(var);
        }
        let provider = Provider::start().await;
        std::env::set_var(QOBUZ_API_BASE_ENV, &provider.base);
        let loopback_covers =
            syncify_tauri_lib::download::cover_art::allow_loopback_covers_for_test();
        let folder = TempDir::new().expect("app folder");
        let db = open_db(folder.path()).await;
        seed_library(&db, &folder.path().join("Music"), favorites, parallel).await;
        App {
            folder,
            db,
            provider,
            worker: DownloadWorkerState::new(1),
            _loopback_covers: loopback_covers,
        }
    }

    /// Lo que hace «Download favorites».
    async fn download_favorites(&self) -> i64 {
        let request = DownloadJobRequest {
            kind: "favorites".to_string(),
            quality_preference: Some("lossless".to_string()),
            filter: DownloadJobFilter {
                item_type: Some("tracks".to_string()),
                ..Default::default()
            },
            ..Default::default()
        };
        let job = jobs::create_job(&self.db, &request).await.expect("job");
        let queued = jobs::run_job(&self.db, job, &request)
            .await
            .expect("run job");
        let favorites: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE is_favorite")
            .fetch_one(&self.db)
            .await
            .expect("favorites");
        assert_eq!(
            queued.enqueued, favorites,
            "solo las favoritas entran en la cola"
        );
        job
    }

    fn start_worker(&self) {
        let worker = DownloadWorker::new(self.db.clone(), self.worker.clone());
        tokio::spawn(async move { worker.run().await });
    }

    /// Los ficheros de audio que hay en la biblioteca, terminados o no.
    fn audio_on_disk(&self) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let mut pending = vec![self.folder.path().join("Music")];
        while let Some(folder) = pending.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|e| e == "flac" || e == "part") {
                    found.push(path);
                }
            }
        }
        found.sort();
        found
    }

    /// Las pistas descargadas: en el registro, y su fichero etiquetado en disco.
    async fn downloaded(&self) -> Vec<i64> {
        let rows: Vec<(i64, String)> =
            sqlx::query_as("SELECT track_id, file_path FROM downloads ORDER BY track_id")
                .fetch_all(&self.db)
                .await
                .expect("downloads");
        for (track, path) in &rows {
            let tag = metaflac::Tag::read_from_path(path).expect("delivered FLAC");
            let titles = tag
                .get_vorbis("TITLE")
                .expect("TITLE tag")
                .collect::<Vec<_>>();
            assert_eq!(titles, [title(*track)]);
            assert_eq!(tag.pictures().count(), 1, "{path} lleva su portada");
        }
        let mut ledger: Vec<PathBuf> = rows.iter().map(|(_, path)| path.into()).collect();
        ledger.sort();
        assert_eq!(
            self.audio_on_disk(),
            ledger,
            "en disco solo están las entregadas"
        );
        rows.into_iter().map(|(track, _)| track).collect()
    }

    async fn queue(&self) -> Vec<(i64, String)> {
        sqlx::query_as("SELECT track_id, status FROM download_queue ORDER BY track_id")
            .fetch_all(&self.db)
            .await
            .expect("queue")
    }

    async fn wait_for_job(&self, job: i64, status: &str) {
        for _ in 0..600 {
            // El mismo refresco que hace la app cada segundo.
            let job = refresh_and_snapshot(&self.db, job).await.expect("job");
            if job.is_some_and(|job| job.status == status) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let errors: Vec<(i64, String, Option<String>)> =
            sqlx::query_as("SELECT track_id, status, error_message FROM download_queue")
                .fetch_all(&self.db)
                .await
                .expect("queue");
        panic!("el job no llegó a {status}: {errors:?}");
    }

    /// Espera a que la transferencia de `track` esté escribiendo en staging.
    async fn wait_for_transfer(&self, track: i64) -> i64 {
        for _ in 0..600 {
            let row: Option<(i64, Option<String>)> = sqlx::query_as(
                "SELECT id, staging_path FROM download_queue \
                 WHERE track_id = ? AND status = 'downloading'",
            )
            .bind(track)
            .fetch_optional(&self.db)
            .await
            .expect("queue row");
            if let Some((id, Some(staging))) = row {
                if std::fs::metadata(&staging).is_ok_and(|file| file.len() > 0) {
                    return id;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!(
            "la pista {track} no empezó a transferirse: {:?}",
            self.queue().await
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn favoritas_con_un_fallo_quedan_parciales_y_reintentar_las_completa() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    app.provider.set(|faults| {
        faults.refused.insert(2);
    });

    let job = app.download_favorites().await;
    app.start_worker();
    app.wait_for_job(job, "partial").await;

    let row = jobs::get_job(&app.db, job).await.expect("job");
    assert_eq!((row.completed_count, row.failed_count), (2, 1));
    let error: String =
        sqlx::query_scalar("SELECT error_message FROM download_queue WHERE status = 'failed'")
            .fetch_one(&app.db)
            .await
            .expect("failed row");
    assert!(!error.contains("RequiresAuth"), "{error}");
    assert_eq!(app.downloaded().await, [1, 3]);

    app.provider.set(|faults| faults.refused.clear());
    jobs::retry_job_failed(&app.db, job).await.expect("retry");
    app.worker.notify_available();
    app.wait_for_job(job, "completed").await;

    assert_eq!(app.downloaded().await, [1, 2, 3]);
    assert_eq!(app.queue().await.len(), 3, "reintentar no duplica filas");
    app.worker.stop();
}

/// El servidor de ficheros rechaza los enlaces de una cuenta que funciona: la
/// otra termina la descarga y a ninguna se le pide reconectar.
#[tokio::test(flavor = "multi_thread")]
async fn un_enlace_rechazado_se_baja_con_otra_cuenta_sin_marcar_ninguna() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    let credentials =
        serde_json::json!({"user_auth_token": "qobuz_e2e_other_0123456789", "user_id": "2"});
    sqlx::query(
        "INSERT INTO accounts \
         (service_id, display_name, credentials_json, is_active, state, subscription_status) \
         SELECT service_id, 'Other', ?, 0, 'enabled', 'active' FROM accounts",
    )
    .bind(crypto::encrypt(&credentials.to_string()).expect("encrypt credentials"))
    .execute(&app.db)
    .await
    .expect("second account");
    app.provider
        .set(|faults| faults.refused_session = Some(ACTIVE_SESSION.to_string()));

    let job = app.download_favorites().await;
    app.start_worker();
    app.wait_for_job(job, "completed").await;

    assert_eq!(app.downloaded().await, [1, 2, 3]);
    let marked: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE credentials_invalid = 1")
            .fetch_one(&app.db)
            .await
            .expect("accounts");
    assert_eq!(marked, 0);
    app.worker.stop();
}

/// #585: una cuenta que solo entrega fragmentos queda señalada hasta que vuelve
/// a entregar una canción entera.
#[tokio::test(flavor = "multi_thread")]
async fn una_cuenta_que_solo_entrega_fragmentos_queda_avisada() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    app.provider
        .set(|faults| faults.previews.extend(1..=FAVORITES));
    let suspected = || async {
        let card = perform_get_accounts_subscription_validity(&app.db)
            .await
            .expect("account card");
        card[0].serves_previews
    };

    let job = app.download_favorites().await;
    // Con otro servicio permitido, tras el fragmento preguntaría al Tidal real.
    sqlx::query("UPDATE download_queue SET allow_fallback = 0")
        .execute(&app.db)
        .await
        .expect("only Qobuz");
    assert!(!suspected().await);
    app.start_worker();
    app.wait_for_job(job, "failed").await;
    assert_eq!(app.downloaded().await, Vec::<i64>::new());
    assert!(suspected().await);

    app.provider.set(|faults| faults.previews.clear());
    jobs::retry_job_failed(&app.db, job).await.expect("retry");
    app.worker.notify_available();
    app.wait_for_job(job, "completed").await;
    assert!(!suspected().await);
    app.worker.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelar_en_plena_transferencia_no_deja_restos_y_sigue_con_las_demas() {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::new().await;
    app.provider.set(|faults| {
        faults.stalled.insert(1);
    });

    let job = app.download_favorites().await;
    app.start_worker();
    let row = app.wait_for_transfer(1).await;
    perform_cancel_download(&app.db, &app.worker, row)
        .await
        .expect("cancel");
    app.wait_for_job(job, "partial").await;

    assert_eq!(app.downloaded().await, [2, 3]);
    assert_eq!(app.queue().await[0], (1, "cancelled".to_string()));
    app.worker.stop();
}

/// La app muere con una transferencia a medias: su runtime desaparece y queda lo
/// que haya en la base y en disco. Al abrirla otra vez termina sola.
#[test]
fn reiniciar_a_media_descarga_la_termina_sin_duplicarla() {
    let runtime = || tokio::runtime::Runtime::new().expect("runtime");
    let outside = runtime();
    let _process_state = PROCESS_STATE.blocking_lock();
    // El proveedor vive fuera de la app que se cierra.
    let mut app = outside.block_on(App::new());
    app.provider.set(|faults| {
        faults.stalled.insert(2);
    });

    let first = runtime();
    let job = first.block_on(async {
        app.db = open_db(app.folder.path()).await;
        let job = app.download_favorites().await;
        app.start_worker();
        app.wait_for_transfer(2).await;
        job
    });
    first.shutdown_background();
    assert!(
        app.audio_on_disk().len() > 1,
        "la muerte deja la transferencia a medias en disco"
    );

    app.provider.set(|faults| faults.stalled.clear());
    let second = runtime();
    second.block_on(async {
        app.db = open_db(app.folder.path()).await;
        app.worker = DownloadWorkerState::new(1);
        app.start_worker();
        app.wait_for_job(job, "completed").await;
        assert_eq!(app.downloaded().await, [1, 2, 3]);
        assert_eq!(app.queue().await.len(), 3);
        app.worker.stop();
    });
}

/// Baja `parallel` favoritas con el audio retenido hasta que se cumpla
/// `audio_waits_for`: si la app no llega a pedirlo todo, el job no termina.
async fn download_held(parallel: i64, audio_waits_for: (usize, bool)) {
    let _process_state = PROCESS_STATE.lock().await;
    let app = App::with(parallel, parallel).await;
    app.provider
        .set(|faults| faults.audio_waits_for = audio_waits_for);
    let job = app.download_favorites().await;
    app.start_worker();
    app.wait_for_job(job, "completed").await;
    app.worker.stop();
    assert_eq!(app.downloaded().await.len() as i64, parallel);
}

/// #43: la portada se pide mientras llega el audio, no al terminar.
#[tokio::test(flavor = "multi_thread")]
async fn la_portada_se_pide_mientras_llega_el_audio() {
    download_held(1, (1, true)).await;
}

/// #47: con cuatro descargas permitidas hay cuatro transferencias a la vez.
#[tokio::test(flavor = "multi_thread")]
async fn cuatro_descargas_permitidas_son_cuatro_transferencias_a_la_vez() {
    download_held(4, (4, false)).await;
}

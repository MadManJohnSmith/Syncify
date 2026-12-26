//! #829 / #830 — la fuente que elige el plan de descarga (WF-RES-01).
//!
//! #829: una pista con fuente solo en un proveedor de menor prioridad se busca
//! primero en los de mayor prioridad (ISRC, luego metadatos estrictos).
//! #830: una pista cuyo álbum es una compilación se baja del lanzamiento
//! original del artista (álbum > EP > sencillo); sin original se queda donde
//! está («Various Artists»).
//!
//! Los catálogos son servidores HTTP locales: sin red.

use sqlx::sqlite::SqlitePool;
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::download::source_refinement::{
    reassociate_to_original_album, refine_plan_source, RefineTrack,
};
use syncify_tauri_lib::download::{
    resolve_download_plan, DownloadIntent, DownloadPlan, ResolutionExclusions,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type Responder = Arc<dyn Fn(&str) -> (u16, String) + Send + Sync>;

async fn spawn_mock(responder: Responder) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = requests.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let responder = responder.clone();
            let log = log.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let target = raw
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("")
                    .to_string();
                log.lock().unwrap().push(target.clone());
                let (status, body) = responder(&target);
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.flush().await;
            });
        }
    });
    (format!("http://{addr}"), requests)
}

static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct EnvGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl EnvGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(self.key, value),
            None => std::env::remove_var(self.key),
        }
    }
}

const QOBUZ: i64 = 2;
const TIDAL: i64 = 3;

async fn fresh_db() -> SqlitePool {
    let _ = syncify_tauri_lib::crypto::init_crypto([42u8; 32]);
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    for (id, name, download, quality) in [
        (1, "spotify", 0, "lossy"),
        (QOBUZ, "qobuz", 1, "hires"),
        (TIDAL, "tidal", 1, "hires"),
    ] {
        sqlx::query(
            "INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (?, ?, ?, ?)",
        )
        .bind(id)
        .bind(name)
        .bind(download)
        .bind(quality)
        .execute(&pool)
        .await
        .unwrap();
    }
    for (service, priority) in [("qobuz", 1), ("tidal", 2)] {
        sqlx::query(
            "INSERT INTO service_preferences (service_name, priority) VALUES (?, ?) \
             ON CONFLICT(service_name) DO UPDATE SET priority = excluded.priority",
        )
        .bind(service)
        .bind(priority)
        .execute(&pool)
        .await
        .unwrap();
    }
    pool
}

async fn add_account(db: &SqlitePool, service_id: i64, credentials: serde_json::Value) {
    let encrypted = syncify_tauri_lib::crypto::encrypt(&credentials.to_string()).unwrap();
    sqlx::query(
        "INSERT INTO accounts (service_id, display_name, email, is_active, credentials_invalid, credentials_json) \
         VALUES (?, 'test account', 'test@example.invalid', 1, 0, ?)",
    )
    .bind(service_id)
    .bind(encrypted)
    .execute(db)
    .await
    .unwrap();
}

async fn connect_both(db: &SqlitePool) {
    add_account(
        db,
        TIDAL,
        serde_json::json!({"access_token": "t", "user_id": "7", "country_code": "US"}),
    )
    .await;
    add_account(
        db,
        QOBUZ,
        serde_json::json!({"user_auth_token": "qobuz-test-token-0123456789"}),
    )
    .await;
}

/// Qué es la pista en la biblioteca y de dónde ya tiene fuente.
struct Library<'a> {
    title: &'a str,
    artist: &'a str,
    album: &'a str,
    isrc: Option<&'a str>,
    duration_ms: i64,
    /// Álbum de varios artistas («Various Artists» como artista de álbum).
    various_artists_album: bool,
    /// Álbum marcado `is_compilation` sin artista de álbum «Various Artists».
    flagged_compilation: bool,
}

async fn artist_id(db: &SqlitePool, name: &str) -> i64 {
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM artists WHERE name = ?")
        .bind(name)
        .fetch_optional(db)
        .await
        .unwrap();
    match existing {
        Some(id) => id,
        None => sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
            .bind(name)
            .fetch_one(db)
            .await
            .unwrap(),
    }
}

async fn library_track(db: &SqlitePool, lib: &Library<'_>) -> i64 {
    let artist = artist_id(db, lib.artist).await;
    let album_id: i64 = sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
        .bind(lib.album)
        .fetch_one(db)
        .await
        .unwrap();
    if lib.various_artists_album {
        let various = artist_id(db, "Various Artists").await;
        sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
            .bind(album_id)
            .bind(various)
            .execute(db)
            .await
            .unwrap();
    }
    if lib.flagged_compilation {
        sqlx::query("UPDATE albums SET is_compilation = 1 WHERE id = ?")
            .bind(album_id)
            .execute(db)
            .await
            .unwrap();
    }
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, isrc) VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(lib.title)
    .bind(album_id)
    .bind(lib.duration_ms)
    .bind(lib.isrc)
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist)
        .execute(db)
        .await
        .unwrap();
    track_id
}

async fn add_source(db: &SqlitePool, track_id: i64, service_id: i64, item: &str) {
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, available) \
         VALUES (?, ?, ?, 'FLAC', 16, 44100, 1)",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(item)
    .execute(db)
    .await
    .unwrap();
}

async fn source_of(db: &SqlitePool, track_id: i64, service: &str) -> Option<String> {
    sqlx::query_scalar(
        "SELECT ts.service_track_id FROM track_sources ts JOIN services s ON s.id = ts.service_id \
         WHERE ts.track_id = ? AND s.name = ?",
    )
    .bind(track_id)
    .bind(service)
    .fetch_optional(db)
    .await
    .unwrap()
}

fn refine_track(lib: &Library<'_>) -> RefineTrack {
    RefineTrack {
        title: lib.title.to_string(),
        artist: lib.artist.to_string(),
        album: Some(lib.album.to_string()),
        isrc: lib.isrc.map(str::to_string),
        duration_ms: lib.duration_ms,
        track_number: None,
    }
}

async fn plan_of(db: &SqlitePool, track_id: i64) -> (DownloadIntent, DownloadPlan) {
    let intent = DownloadIntent {
        canonical_track_id: track_id,
        ..Default::default()
    };
    let plan = resolve_download_plan(db, &intent, &ResolutionExclusions::default())
        .await
        .expect("plan");
    (intent, plan)
}

fn primary_of(plan: &DownloadPlan) -> (&str, &str) {
    let primary = plan.primary().expect("primary");
    (
        primary.service_name.as_str(),
        primary.service_track_id.as_str(),
    )
}

/// Un ítem de `track/search` de Qobuz con el esquema real.
#[allow(clippy::too_many_arguments)]
fn qobuz_item(
    id: i64,
    title: &str,
    artist: &str,
    seconds: i64,
    isrc: &str,
    album: &str,
    release_type: &str,
    album_artist: &str,
) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "title": title,
        "duration": seconds,
        "isrc": isrc,
        "maximum_bit_depth": 24,
        "maximum_sampling_rate": 96.0,
        "performer": {"name": artist},
        "album": {"id": format!("alb-{id}"), "title": album,
                  "release_type": release_type, "artist": {"name": album_artist}}
    })
}

fn qobuz_page(items: Vec<serde_json::Value>) -> String {
    serde_json::json!({"tracks": {"items": items}}).to_string()
}

/// Un ítem de `/tracks` de Tidal; el tipo de álbum llega en la propia búsqueda.
#[allow(clippy::too_many_arguments)]
fn tidal_item(
    id: i64,
    title: &str,
    artist: &str,
    seconds: i64,
    isrc: &str,
    album: &str,
    album_type: &str,
    album_artist: &str,
) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "title": title,
        "duration": seconds,
        "isrc": isrc,
        "audioQuality": "LOSSLESS",
        "artist": {"id": 9, "name": artist},
        "album": {"id": id + 1000, "title": album, "type": album_type,
                  "artist": {"id": 9, "name": album_artist}},
        "trackNumber": 1,
        "volumeNumber": 1
    })
}

fn tidal_page(items: Vec<serde_json::Value>) -> String {
    serde_json::json!({"totalNumberOfItems": items.len(), "items": items}).to_string()
}

async fn qobuz_catalog(body: String) -> (EnvGuard, Arc<Mutex<Vec<String>>>) {
    let (base, requests) = spawn_mock(Arc::new(move |_: &str| (200, body.clone()))).await;
    (
        EnvGuard::set(
            syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
            &base,
        ),
        requests,
    )
}

async fn tidal_catalog(body: String) -> (EnvGuard, Arc<Mutex<Vec<String>>>) {
    let (base, requests) = spawn_mock(Arc::new(move |_: &str| (200, body.clone()))).await;
    (
        EnvGuard::set("SYNCIFY_S197_TIDAL_BASE_URL", &base),
        requests,
    )
}

const ARC_ISRC: &str = "USAT22400001";

fn only_tidal_library() -> Library<'static> {
    Library {
        title: "Lavish",
        artist: "Arc",
        album: "Original LP",
        isrc: Some(ARC_ISRC),
        duration_ms: 200_000,
        various_artists_album: false,
        flagged_compilation: false,
    }
}

// ---------------------------------------------------------------- #829 ----

/// Prioridad Qobuz 1 > Tidal 2 y una pista solo-Tidal que Qobuz tiene con el
/// mismo ISRC: se elige Qobuz y Tidal queda como alternativa del plan.
#[tokio::test]
async fn a_tidal_only_track_is_sourced_from_qobuz_when_qobuz_has_the_isrc() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, qobuz_requests) = qobuz_catalog(qobuz_page(vec![qobuz_item(
        555,
        "Lavish",
        "Arc",
        200,
        ARC_ISRC,
        "Original LP",
        "album",
        "Arc",
    )]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = only_tidal_library();
    let track = library_track(&db, &lib).await;
    add_source(&db, track, TIDAL, "777").await;
    let (intent, plan) = plan_of(&db, track).await;
    assert_eq!(primary_of(&plan), ("tidal", "777"), "punto de partida");

    let refined = refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .expect("Qobuz tiene la grabación");

    assert_eq!(
        (
            refined.service_name.as_str(),
            refined.service_track_id.as_str()
        ),
        ("qobuz", "555")
    );
    assert_eq!(primary_of(&refined.plan), ("qobuz", "555"));
    assert!(
        !refined.original_release,
        "#860: la prioridad de proveedor no es un lanzamiento original"
    );
    assert!(
        refined
            .plan
            .candidates
            .iter()
            .any(|c| c.service_name == "tidal" && c.service_track_id == "777"),
        "Tidal sigue como alternativa si Qobuz falla"
    );
    assert!(!qobuz_requests.lock().unwrap().is_empty());
    assert_eq!(source_of(&db, track, "qobuz").await.as_deref(), Some("555"));
}

/// Si el proveedor preferido no tiene la grabación, el plan no cambia y no se
/// guarda ninguna fuente inventada.
#[tokio::test]
async fn without_a_verified_match_the_plan_stays_on_tidal() {
    let _env = ENV_LOCK.lock().await;
    // Otro ISRC y otra grabación: la puerta de identidad no la acepta.
    let (_qobuz, _requests) = qobuz_catalog(qobuz_page(vec![qobuz_item(
        556,
        "Something Else",
        "Other Artist",
        300,
        "GBXXX0000001",
        "Elsewhere",
        "album",
        "Other Artist",
    )]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = only_tidal_library();
    let track = library_track(&db, &lib).await;
    add_source(&db, track, TIDAL, "777").await;
    let (intent, plan) = plan_of(&db, track).await;

    assert!(refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .is_none());
    assert_eq!(source_of(&db, track, "qobuz").await, None);
}

/// Sin cuenta del proveedor preferido no hay sesión que buscar: el plan queda.
#[tokio::test]
async fn a_higher_priority_provider_without_an_account_is_skipped() {
    let _env = ENV_LOCK.lock().await;
    let db = fresh_db().await;
    add_account(
        &db,
        TIDAL,
        serde_json::json!({"access_token": "t", "user_id": "7", "country_code": "US"}),
    )
    .await;
    let lib = only_tidal_library();
    let track = library_track(&db, &lib).await;
    add_source(&db, track, TIDAL, "777").await;
    let (intent, plan) = plan_of(&db, track).await;

    assert!(refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .is_none());
}

/// Con la fuente ya en el proveedor de mayor prioridad no hay nada que buscar:
/// ninguna petición de red por descarga.
#[tokio::test]
async fn the_top_priority_provider_is_not_searched_again() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, qobuz_requests) = qobuz_catalog(qobuz_page(vec![])).await;
    let (_tidal, tidal_requests) = tidal_catalog(tidal_page(vec![])).await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = only_tidal_library();
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "555").await;
    let (intent, plan) = plan_of(&db, track).await;

    assert!(refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .is_none());
    assert!(qobuz_requests.lock().unwrap().is_empty());
    assert!(tidal_requests.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------- #830 ----

/// «Backslide»: el álbum de la biblioteca («musique») es una compilación y la
/// fuente de Qobuz cae en otra («EL ROCK EN LAS VENAS 2024»). El mismo ISRC
/// existe en el álbum original del artista: la fuente pasa a ese lanzamiento.
#[tokio::test]
async fn a_compilation_track_is_sourced_from_the_original_album() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, _requests) = qobuz_catalog(qobuz_page(vec![
        qobuz_item(
            900,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "EL ROCK EN LAS VENAS 2024",
            "compilation",
            "Various Artists",
        ),
        qobuz_item(
            902,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Backslide",
            "single",
            "Arc",
        ),
        qobuz_item(
            901,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Original LP",
            "album",
            "Arc",
        ),
    ]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = Library {
        title: "Backslide",
        artist: "Arc",
        album: "musique",
        isrc: Some(ARC_ISRC),
        duration_ms: 200_000,
        various_artists_album: false,
        flagged_compilation: true,
    };
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "900").await;
    let (intent, plan) = plan_of(&db, track).await;
    assert_eq!(primary_of(&plan), ("qobuz", "900"), "punto de partida");

    let refined = refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .expect("hay un álbum original");

    assert_eq!(primary_of(&refined.plan), ("qobuz", "901"));
    assert!(
        refined.original_release,
        "#860: la entrega se verifica contra el original elegido"
    );
    assert_eq!(
        source_of(&db, track, "qobuz").await.as_deref(),
        Some("901"),
        "la fuente guardada es la del lanzamiento original"
    );
}

/// «Navigating»: álbum de la biblioteca «Dank Songs» con «Various Artists» de
/// artista de álbum, fuente de Tidal en «Meet the Bands». El original existe
/// como sencillo, EP y álbum: gana el álbum.
#[tokio::test]
async fn album_beats_ep_beats_single_among_the_artists_own_releases() {
    let _env = ENV_LOCK.lock().await;
    let (_tidal, _requests) = tidal_catalog(tidal_page(vec![
        tidal_item(
            800,
            "Navigating",
            "Arc",
            200,
            ARC_ISRC,
            "Meet the Bands",
            "COMPILATION",
            "Various Artists",
        ),
        tidal_item(
            802,
            "Navigating",
            "Arc",
            200,
            ARC_ISRC,
            "Navigating",
            "SINGLE",
            "Arc",
        ),
        tidal_item(
            801,
            "Navigating",
            "Arc",
            200,
            ARC_ISRC,
            "Navigating EP",
            "EP",
            "Arc",
        ),
        tidal_item(
            803,
            "Navigating",
            "Arc",
            200,
            ARC_ISRC,
            "Original LP",
            "ALBUM",
            "Arc",
        ),
    ]))
    .await;

    let db = fresh_db().await;
    add_account(
        &db,
        TIDAL,
        serde_json::json!({"access_token": "t", "user_id": "7", "country_code": "US"}),
    )
    .await;
    let lib = Library {
        title: "Navigating",
        artist: "Arc",
        album: "Dank Songs",
        isrc: Some(ARC_ISRC),
        duration_ms: 200_000,
        various_artists_album: true,
        flagged_compilation: false,
    };
    let track = library_track(&db, &lib).await;
    add_source(&db, track, TIDAL, "800").await;
    let (intent, plan) = plan_of(&db, track).await;

    let refined = refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .expect("hay un álbum original");
    assert_eq!(primary_of(&refined.plan), ("tidal", "803"));

    // Sin el álbum, gana el EP; sin el EP, el sencillo.
    for (kept, expected) in [(&["EP", "SINGLE"][..], "801"), (&["SINGLE"][..], "802")] {
        let items = [
            ("COMPILATION", 800, "Meet the Bands", "Various Artists"),
            ("SINGLE", 802, "Navigating", "Arc"),
            ("EP", 801, "Navigating EP", "Arc"),
        ]
        .into_iter()
        .filter(|(kind, ..)| *kind == "COMPILATION" || kept.contains(kind))
        .map(|(kind, id, album, album_artist)| {
            tidal_item(
                id,
                "Navigating",
                "Arc",
                200,
                ARC_ISRC,
                album,
                kind,
                album_artist,
            )
        })
        .collect();
        let (_tidal, _requests) = tidal_catalog(tidal_page(items)).await;
        let db = fresh_db().await;
        add_account(
            &db,
            TIDAL,
            serde_json::json!({"access_token": "t", "user_id": "7", "country_code": "US"}),
        )
        .await;
        let track = library_track(&db, &lib).await;
        add_source(&db, track, TIDAL, "800").await;
        let (intent, plan) = plan_of(&db, track).await;
        let refined = refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
            .await
            .expect("hay un original");
        assert_eq!(primary_of(&refined.plan), ("tidal", expected));
    }
}

/// Sin lanzamiento original (solo recopilaciones) la fuente no cambia: la pista
/// va donde ya iba, «Various Artists» incluido.
#[tokio::test]
async fn a_compilation_without_an_original_release_keeps_its_source() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, _requests) = qobuz_catalog(qobuz_page(vec![qobuz_item(
        910,
        "As Long as I've Got You",
        "The Charmels",
        150,
        "USSTX0000001",
        "Sweet Soul Music",
        "compilation",
        "Various Artists",
    )]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = Library {
        title: "As Long as I've Got You",
        artist: "The Charmels",
        album: "Sweet Soul Music",
        isrc: Some("USSTX0000001"),
        duration_ms: 150_000,
        various_artists_album: true,
        flagged_compilation: false,
    };
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "910").await;
    let (intent, plan) = plan_of(&db, track).await;

    assert!(refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .is_none());
    assert_eq!(source_of(&db, track, "qobuz").await.as_deref(), Some("910"));
}

/// Una pista cuya fuente ya es el álbum original no se mueve a otro lanzamiento.
#[tokio::test]
async fn a_source_that_is_already_the_original_is_not_replaced() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, _requests) = qobuz_catalog(qobuz_page(vec![
        qobuz_item(
            900,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Compilation 2024",
            "compilation",
            "Various Artists",
        ),
        qobuz_item(
            901,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Original LP",
            "album",
            "Arc",
        ),
        qobuz_item(
            903,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Original LP (Deluxe)",
            "album",
            "Arc",
        ),
    ]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = Library {
        title: "Backslide",
        artist: "Arc",
        album: "musique",
        isrc: Some(ARC_ISRC),
        duration_ms: 200_000,
        various_artists_album: false,
        flagged_compilation: true,
    };
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "903").await;
    let (intent, plan) = plan_of(&db, track).await;

    assert!(refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .is_none());
    assert_eq!(source_of(&db, track, "qobuz").await.as_deref(), Some("903"));
}

/// Sin ISRC el original se reconoce por título, artista y duración a ±2 s.
#[tokio::test]
async fn without_an_isrc_the_original_must_match_within_two_seconds() {
    let _env = ENV_LOCK.lock().await;
    let lib = Library {
        title: "Overcompensate",
        artist: "Arc",
        album: "Rakrakan na!",
        isrc: None,
        duration_ms: 200_000,
        various_artists_album: true,
        flagged_compilation: false,
    };
    for (seconds, expected) in [(201, Some("921")), (203, None)] {
        let (_qobuz, _requests) = qobuz_catalog(qobuz_page(vec![
            qobuz_item(
                920,
                "Overcompensate",
                "Arc",
                200,
                ARC_ISRC,
                "Rakrakan na!",
                "compilation",
                "Various Artists",
            ),
            qobuz_item(
                921,
                "Overcompensate",
                "Arc",
                seconds,
                ARC_ISRC,
                "Clancy",
                "album",
                "Arc",
            ),
        ]))
        .await;
        let db = fresh_db().await;
        connect_both(&db).await;
        let track = library_track(&db, &lib).await;
        add_source(&db, track, QOBUZ, "920").await;
        let (intent, plan) = plan_of(&db, track).await;

        let refined = refine_plan_source(&db, &refine_track(&lib), &intent, &plan).await;
        assert_eq!(
            refined.as_ref().map(|r| r.service_track_id.as_str()),
            expected,
            "duración {seconds} s"
        );
    }
}

/// #860: un recopilatorio del propio artista llega declarado `album` («THE BEST
/// ~…~»); no es el original. Sin otro lanzamiento propio el plan no cambia.
#[tokio::test]
async fn a_best_of_declared_as_an_album_is_not_an_original() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, _requests) = qobuz_catalog(qobuz_page(vec![
        qobuz_item(
            900,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Soundtrack Hits",
            "compilation",
            "Various Artists",
        ),
        qobuz_item(
            905,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "THE BEST ~Arc 1999-2009~",
            "album",
            "Arc",
        ),
    ]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = Library {
        title: "Backslide",
        artist: "Arc",
        album: "Soundtrack Hits",
        isrc: Some(ARC_ISRC),
        duration_ms: 200_000,
        various_artists_album: true,
        flagged_compilation: false,
    };
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "900").await;
    let (intent, plan) = plan_of(&db, track).await;

    assert!(refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .is_none());
    assert_eq!(source_of(&db, track, "qobuz").await.as_deref(), Some("900"));
}

/// #860: con un best-of y un álbum propio entre los resultados, gana el álbum
/// aunque el best-of venga antes.
#[tokio::test]
async fn the_album_is_chosen_over_a_best_of() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, _requests) = qobuz_catalog(qobuz_page(vec![
        qobuz_item(
            900,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Soundtrack Hits",
            "compilation",
            "Various Artists",
        ),
        qobuz_item(
            905,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Greatest Hits",
            "album",
            "Arc",
        ),
        qobuz_item(
            901,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Original LP",
            "album",
            "Arc",
        ),
    ]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = Library {
        title: "Backslide",
        artist: "Arc",
        album: "Soundtrack Hits",
        isrc: Some(ARC_ISRC),
        duration_ms: 200_000,
        various_artists_album: true,
        flagged_compilation: false,
    };
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "900").await;
    let (intent, plan) = plan_of(&db, track).await;

    let refined = refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .expect("hay un álbum original");
    assert_eq!(primary_of(&refined.plan), ("qobuz", "901"));
}

/// #860: una pista cuyo álbum de biblioteca no es compilación no se redirige:
/// ni siquiera se consulta el catálogo del proveedor principal.
#[tokio::test]
async fn a_track_of_a_regular_album_is_not_redirected_to_an_earlier_release() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, requests) = qobuz_catalog(qobuz_page(vec![
        qobuz_item(
            930,
            "Backslide - 1999 Remaster",
            "Arc",
            200,
            ARC_ISRC,
            "Original LP (1999 Remaster)",
            "album",
            "Arc",
        ),
        qobuz_item(
            931,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Early EP",
            "ep",
            "Arc",
        ),
    ]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = Library {
        title: "Backslide - 1999 Remaster",
        artist: "Arc",
        album: "Original LP (1999 Remaster)",
        isrc: Some(ARC_ISRC),
        duration_ms: 200_000,
        various_artists_album: false,
        flagged_compilation: false,
    };
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "930").await;
    let (intent, plan) = plan_of(&db, track).await;

    assert!(refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .is_none());
    assert!(requests.lock().unwrap().is_empty());
    assert_eq!(source_of(&db, track, "qobuz").await.as_deref(), Some("930"));
}

/// #860: aunque el álbum esté marcado como compilación, por texto el original
/// ha de ser la misma toma: «Song - 1999 Remaster» no se redirige a «Song» de un
/// EP anterior (otra masterización).
#[tokio::test]
async fn a_remaster_is_not_redirected_to_an_earlier_unremastered_release() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, _requests) = qobuz_catalog(qobuz_page(vec![
        qobuz_item(
            940,
            "Backslide - 1999 Remaster",
            "Arc",
            200,
            ARC_ISRC,
            "Soundtrack Hits",
            "compilation",
            "Various Artists",
        ),
        qobuz_item(
            941,
            "Backslide",
            "Arc",
            200,
            "USAT22400941",
            "Early EP",
            "ep",
            "Arc",
        ),
    ]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = Library {
        title: "Backslide - 1999 Remaster",
        artist: "Arc",
        album: "Soundtrack Hits",
        isrc: None,
        duration_ms: 200_000,
        various_artists_album: false,
        flagged_compilation: true,
    };
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "940").await;
    let (intent, plan) = plan_of(&db, track).await;

    assert!(refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .is_none());
    assert_eq!(source_of(&db, track, "qobuz").await.as_deref(), Some("940"));
}

// ---------------------------------------------------------------- #872 ----

fn compilation_library() -> Library<'static> {
    Library {
        title: "Backslide",
        artist: "Arc",
        album: "musique",
        isrc: Some(ARC_ISRC),
        duration_ms: 200_000,
        various_artists_album: false,
        flagged_compilation: true,
    }
}

/// Pistas cuyo álbum de la biblioteca es una compilación (lo que la app cuenta
/// bajo «Various Artists»).
async fn tracks_under_compilations(db: &SqlitePool) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM tracks t JOIN albums a ON a.id = t.album_id WHERE a.is_compilation = 1",
    )
    .fetch_one(db)
    .await
    .unwrap()
}

/// #872: un directo de festival con el mismo ISRC no es el lanzamiento original;
/// el álbum de estudio gana aunque el directo llegue antes en la búsqueda.
#[tokio::test]
async fn a_live_album_is_not_chosen_as_the_original_release() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, _requests) = qobuz_catalog(qobuz_page(vec![
        qobuz_item(
            900,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Summer Mix 5",
            "compilation",
            "Various Artists",
        ),
        qobuz_item(
            902,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Arc Festival (Live at the Park)",
            "album",
            "Arc",
        ),
        qobuz_item(
            901,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Original LP",
            "album",
            "Arc",
        ),
    ]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = compilation_library();
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "900").await;
    let (intent, plan) = plan_of(&db, track).await;

    let refined = refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .expect("hay un álbum de estudio");
    assert_eq!(primary_of(&refined.plan), ("qobuz", "901"));
}

/// #872: si lo único que hay fuera de la compilación es un directo, la pista se
/// queda donde está: otro disco no es el original.
#[tokio::test]
async fn a_live_album_alone_does_not_replace_the_compilation_source() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, _requests) = qobuz_catalog(qobuz_page(vec![
        qobuz_item(
            900,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Summer Mix 5",
            "compilation",
            "Various Artists",
        ),
        qobuz_item(
            902,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Arc Festival (Live at the Park)",
            "album",
            "Arc",
        ),
    ]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = compilation_library();
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "900").await;
    let (intent, plan) = plan_of(&db, track).await;

    assert!(refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .is_none());
    assert_eq!(source_of(&db, track, "qobuz").await.as_deref(), Some("900"));
}

/// #872: una consulta de texto con «- 2011 Remaster» no encuentra nada en el
/// catálogo; la segunda, sin el sufijo, sí. La copia sigue juzgándose contra el
/// título completo (#860).
#[tokio::test]
async fn the_original_is_searched_again_without_the_remaster_suffix() {
    let _env = ENV_LOCK.lock().await;
    let full = qobuz_page(vec![
        qobuz_item(
            940,
            "Backslide - 2011 Remaster",
            "Arc",
            200,
            ARC_ISRC,
            "Summer Mix 5",
            "compilation",
            "Various Artists",
        ),
        qobuz_item(
            941,
            "Backslide - 2011 Remaster",
            "Arc",
            200,
            "USAT22400941",
            "Original LP",
            "album",
            "Arc",
        ),
    ]);
    let empty = qobuz_page(vec![]);
    let (base, requests) = spawn_mock(Arc::new(move |target: &str| {
        if target.contains("Remaster") {
            (200, empty.clone())
        } else {
            (200, full.clone())
        }
    }))
    .await;
    let _qobuz = EnvGuard::set(
        syncify_tauri_lib::services::qobuz::QOBUZ_API_BASE_ENV,
        &base,
    );

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = Library {
        title: "Backslide - 2011 Remaster",
        artist: "Arc",
        album: "Summer Mix 5",
        isrc: None,
        duration_ms: 200_000,
        various_artists_album: false,
        flagged_compilation: true,
    };
    let track = library_track(&db, &lib).await;
    add_source(&db, track, QOBUZ, "940").await;
    let (intent, plan) = plan_of(&db, track).await;

    let refined = refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .expect("la segunda consulta halla el original");
    assert_eq!(primary_of(&refined.plan), ("qobuz", "941"));
    assert!(
        requests.lock().unwrap().len() >= 2,
        "se probó más de una consulta de texto"
    );
}

/// #872: tras entregar el original, la pista deja de colgar de la compilación y
/// pasa al álbum original del artista (se crea si no existe).
#[tokio::test]
async fn a_delivered_original_moves_the_track_out_of_the_compilation() {
    let db = fresh_db().await;
    let lib = compilation_library();
    let track = library_track(&db, &lib).await;
    assert_eq!(tracks_under_compilations(&db).await, 1, "antes");

    let moved = reassociate_to_original_album(&db, track, "Original LP", None, None)
        .await
        .unwrap();

    assert!(moved);
    assert_eq!(tracks_under_compilations(&db).await, 0, "después");
    let (title, compilation, artist): (String, i64, String) = sqlx::query_as(
        "SELECT a.title, a.is_compilation, ar.name FROM tracks t \
         JOIN albums a ON a.id = t.album_id \
         JOIN album_artists aa ON aa.album_id = a.id \
         JOIN artists ar ON ar.id = aa.artist_id WHERE t.id = ?",
    )
    .bind(track)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        (title.as_str(), compilation, artist.as_str()),
        ("Original LP", 0, "Arc")
    );
    assert!(
        !reassociate_to_original_album(&db, track, "Original LP", None, None)
            .await
            .unwrap(),
        "ya está en el original: nada que cambiar"
    );
}

/// #881: al pasar del álbum de compilación al original también se actualiza la
/// posición verificada de la entrega; conservar disco 2 / pista 13 de la
/// compilación dejaba la ficha del original mal y una descarga posterior podía
/// rechazarse.
#[tokio::test]
async fn reassociation_uses_the_verified_position_from_the_delivered_original() {
    let db = fresh_db().await;
    let track = library_track(&db, &compilation_library()).await;
    sqlx::query("UPDATE tracks SET track_number = 13, disc_number = 2 WHERE id = ?")
        .bind(track)
        .execute(&db)
        .await
        .unwrap();

    assert!(
        reassociate_to_original_album(&db, track, "Original LP", Some(6), Some(1))
            .await
            .unwrap()
    );

    let (album, is_compilation, track_number, disc_number): (
        String,
        i64,
        Option<i64>,
        Option<i64>,
    ) = sqlx::query_as(
        "SELECT a.title, a.is_compilation, t.track_number, t.disc_number FROM tracks t \
         JOIN albums a ON a.id = t.album_id WHERE t.id = ?",
    )
    .bind(track)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((album.as_str(), is_compilation), ("Original LP", 0));
    assert_eq!((track_number, disc_number), (Some(6), Some(1)));
}

/// #881: una petición «(Live)» no puede caer en el estudio solo porque
/// `clean_title` pliegue el calificativo; la toma pedida se conserva antes de
/// aplicar la preferencia de release.
#[tokio::test]
async fn a_live_request_keeps_the_live_take_in_strict_metadata_search() {
    let _env = ENV_LOCK.lock().await;
    let body = qobuz_page(vec![
        qobuz_item(
            1,
            "Backslide",
            "Arc",
            200,
            ARC_ISRC,
            "Original LP",
            "album",
            "Arc",
        ),
        qobuz_item(
            2,
            "Backslide (Live)",
            "Arc",
            200,
            ARC_ISRC,
            "Arc Festival (Live at the Park)",
            "album",
            "Arc",
        ),
    ]);
    let (_qobuz, _requests) = qobuz_catalog(body).await;
    let downloader = syncify_tauri_lib::download::qobuz::QobuzDownloader::new();

    let chosen = downloader
        .search_by_metadata_strict("Backslide (Live)", "Arc", 200, None)
        .await
        .expect("el directo pedido existe");
    assert_eq!(chosen.id, 2, "se elige la toma Live, no el estudio");
}

/// #872: si el artista ya tiene el álbum original en la biblioteca, se reutiliza;
/// y una pista de un álbum normal no se toca.
#[tokio::test]
async fn the_existing_original_album_is_reused_and_regular_albums_are_untouched() {
    let db = fresh_db().await;
    let regular = Library {
        album: "Original LP",
        flagged_compilation: false,
        ..compilation_library()
    };
    let owner = library_track(&db, &regular).await;
    let compilation = Library {
        title: "Other Song",
        isrc: None,
        ..compilation_library()
    };
    let track = library_track(&db, &compilation).await;
    let original_album: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = ?")
        .bind(owner)
        .fetch_one(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id) VALUES (?, ?)")
        .bind(original_album)
        .bind(artist_id(&db, "Arc").await)
        .execute(&db)
        .await
        .unwrap();

    assert!(
        reassociate_to_original_album(&db, track, "original lp", None, None)
            .await
            .unwrap()
    );
    let now: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = ?")
        .bind(track)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(now, original_album, "se reutiliza el álbum del artista");

    assert!(
        !reassociate_to_original_album(&db, owner, "Another LP", None, None)
            .await
            .unwrap(),
        "un álbum que no es compilación no se mueve"
    );
}

/// #872: en la búsqueda de refresco de Qobuz, el álbum del catálogo gana a un
/// directo y a una compilación aunque estos tengan mayor resolución.
#[tokio::test]
async fn the_stale_refresh_search_prefers_the_catalog_album_over_live_and_compilations() {
    let _env = ENV_LOCK.lock().await;
    let item = |id: i64, depth: i64, album: &str, release_type: &str, album_artist: &str| {
        serde_json::json!({
            "id": id,
            "title": "Backslide",
            "duration": 200,
            "maximum_bit_depth": depth,
            "performer": {"name": "Arc"},
            "album": {"title": album, "release_type": release_type,
                      "artist": {"name": album_artist}}
        })
    };
    let body = qobuz_page(vec![
        item(1, 24, "Summer Mix 5", "compilation", "Various Artists"),
        item(2, 24, "Arc Festival (Live at the Park)", "album", "Arc"),
        item(3, 16, "Original LP", "album", "Arc"),
    ]);
    let (_qobuz, _requests) = qobuz_catalog(body).await;
    let downloader = syncify_tauri_lib::download::qobuz::QobuzDownloader::new();

    let with_catalog = downloader
        .search_by_metadata_strict_for_album("Backslide", "Arc", 200, Some("Original LP"), None)
        .await
        .expect("hay un ganador");
    assert_eq!(with_catalog.id, 3);

    // Sin álbum de catálogo (la biblioteca tiene una compilación) el estudio del
    // artista sigue yendo antes que el directo y la compilación.
    let without_catalog = downloader
        .search_by_metadata_strict_for_album("Backslide", "Arc", 200, None, None)
        .await
        .expect("hay un ganador");
    assert_eq!(without_catalog.id, 3);
}

/// S-04: un proveedor de mayor prioridad apagado en Ajustes no se consulta ni
/// sustituye la fuente del plan.
#[tokio::test]
async fn a_switched_off_higher_priority_provider_is_not_searched() {
    let _env = ENV_LOCK.lock().await;
    let (_qobuz, qobuz_requests) = qobuz_catalog(qobuz_page(vec![qobuz_item(
        555,
        "Lavish",
        "Arc",
        200,
        ARC_ISRC,
        "Original LP",
        "album",
        "Arc",
    )]))
    .await;

    let db = fresh_db().await;
    connect_both(&db).await;
    let lib = only_tidal_library();
    let track = library_track(&db, &lib).await;
    add_source(&db, track, TIDAL, "777").await;
    sqlx::query("INSERT INTO settings (key, value) VALUES ('dl_disabled_services', 'qobuz')")
        .execute(&db)
        .await
        .unwrap();
    let (intent, plan) = plan_of(&db, track).await;

    assert!(refine_plan_source(&db, &refine_track(&lib), &intent, &plan)
        .await
        .is_none());
    assert!(qobuz_requests.lock().unwrap().is_empty());
    assert_eq!(source_of(&db, track, "qobuz").await, None);
}

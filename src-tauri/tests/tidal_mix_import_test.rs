//! Importar un mix de Tidal por URL, contra un Tidal simulado en `127.0.0.1:0`
//! (costura `TIDAL_API_BASE_URL`) y una BD `:memory:` migrada.

use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use syncify_tauri_lib::commands::{
    delete_playlist_core, perform_import_playlist_url, perform_import_tidal_mix,
    perform_refresh_playlist, set_playlist_source_push_mode_core, SyncProgressEmitter,
    SyncProgressEvent, TidalMixImport,
};
use syncify_tauri_lib::crypto;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const MIX_URL: &str = "https://tidal.com/browse/mix/001cef7389daa048adc4e5f9f1c7fd?u";
const PAGE: &str = "/pages/mix";
const ITEMS: &str = "/mixes/001cef7389daa048adc4e5f9f1c7fd/items";

/// Respuestas por ruta; se cambian entre importaciones para mover el mix.
type Catalog = Arc<Mutex<Vec<(&'static str, u16, Value)>>>;

struct MockTidal {
    catalog: Catalog,
    seen: Arc<Mutex<Vec<String>>>,
}

impl MockTidal {
    fn serve(&self, routes: Vec<(&'static str, u16, Value)>) {
        *self.catalog.lock().unwrap() = routes;
        self.seen.lock().unwrap().clear();
    }

    fn paths(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

async fn spawn_mock() -> MockTidal {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    std::env::set_var(
        "TIDAL_API_BASE_URL",
        format!("http://{}", listener.local_addr().unwrap()),
    );
    let mock = MockTidal {
        catalog: Catalog::default(),
        seen: Arc::default(),
    };
    let (catalog, seen) = (mock.catalog.clone(), mock.seen.clone());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buf = vec![0u8; 32768];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let raw = String::from_utf8_lossy(&buf[..n]).to_string();
            let target = raw.split_whitespace().nth(1).unwrap_or("").to_string();
            let path = target.split('?').next().unwrap_or("").to_string();
            let (status, body) = catalog
                .lock()
                .unwrap()
                .iter()
                .find(|(route, _, _)| *route == path)
                .map(|(_, status, body)| (*status, body.to_string()))
                .unwrap_or((404, json!({"userMessage": "not found"}).to_string()));
            seen.lock().unwrap().push(target);
            let response = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    mock
}

/// La variable de proceso es global al binario.
fn lock_env() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

async fn setup() -> (sqlx::SqlitePool, i64) {
    let _ = crypto::init_crypto([42u8; 32]);
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let creds = json!({
        "access_token": "simulated-tidal-token",
        "user_id": "12345",
        "country_code": "MX",
        "session_id": "simulated-session"
    });
    let account_id = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, credentials_json, is_active)
         SELECT id, 'Simulated Tidal', ?, 1 FROM services WHERE name = 'tidal' RETURNING id",
    )
    .bind(crypto::encrypt(&creds.to_string()).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    (pool, account_id)
}

fn track(id: i64, isrc: Option<String>) -> Value {
    json!({
        "id": id,
        "title": format!("Mix Song {id}"),
        "duration": 200,
        "isrc": isrc,
        "audioQuality": "LOSSLESS",
        "artist": {"id": id, "name": format!("Mix Artist {id}")},
        "album": {"id": id + 5000, "title": format!("Mix Album {id}"), "cover": null},
        "trackNumber": 1,
        "volumeNumber": 1
    })
}

fn full_track(id: i64) -> Value {
    track(id, Some(format!("QZMIX{id:07}")))
}

/// `pages/mix`: cabecera del mix y su lista de pistas en módulos separados.
fn mix_page(items: Vec<Value>, total: usize) -> Value {
    json!({
        "title": "Track Radio",
        "rows": [
            {"modules": [{"type": "MIX_HEADER", "mix": {
                "id": "001cef7389daa048adc4e5f9f1c7fd",
                "title": "Track Radio",
                "subTitle": "Mix Song 1",
                "mixType": "TRACK_MIX"
            }}]},
            {"modules": [{"type": "TRACK_LIST", "pagedList": {
                "limit": 100, "offset": 0, "totalNumberOfItems": total, "items": items
            }}]}
        ]
    })
}

struct Silent;
impl SyncProgressEmitter for Silent {
    fn emit_sync_progress(&self, _event: &SyncProgressEvent) {}
}

async fn import(pool: &sqlx::SqlitePool) -> Result<TidalMixImport, String> {
    perform_import_tidal_mix::<Silent>(pool, MIX_URL, None).await
}

async fn titles(pool: &sqlx::SqlitePool, playlist_id: i64) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT t.title FROM playlist_tracks pt JOIN tracks t ON t.id = pt.track_id
         WHERE pt.playlist_id = ? ORDER BY pt.position",
    )
    .bind(playlist_id)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn un_mix_entra_como_playlist_y_se_pone_al_dia_sin_duplicarse() {
    let _env = lock_env();
    let (pool, account_id) = setup().await;
    let mock = spawn_mock().await;

    mock.serve(vec![(
        PAGE,
        200,
        mix_page(vec![full_track(1), full_track(2)], 2),
    )]);
    let first = import(&pool).await.expect("first import");
    assert_eq!(
        (
            first.name.as_str(),
            first.track_count,
            first.already_imported,
            first.changed
        ),
        ("Track Radio: Mix Song 1", 2, false, true)
    );
    assert!(first.problems.is_empty(), "{:?}", first.problems);
    assert_eq!(
        titles(&pool, first.playlist_id).await,
        ["Mix Song 1", "Mix Song 2"]
    );
    let paths = mock.paths();
    assert_eq!(
        paths.len(),
        1,
        "ni listado de playlists ni ítems: {paths:?}"
    );
    assert!(
        paths[0].contains("mixId=001cef7389daa048adc4e5f9f1c7fd")
            && paths[0].contains("countryCode=MX"),
        "{paths:?}"
    );

    // Tidal cambió el mix: el refresco de la ficha lo pone al día en su sitio.
    mock.serve(vec![(
        PAGE,
        200,
        mix_page(vec![full_track(3), full_track(1)], 2),
    )]);
    let refreshed = perform_refresh_playlist::<Silent>(&pool, first.playlist_id, None)
        .await
        .expect("refresh");
    assert_eq!(refreshed.sources[0].status, "completed", "{refreshed:?}");
    assert_eq!(
        titles(&pool, first.playlist_id).await,
        ["Mix Song 3", "Mix Song 1"]
    );
    let again = import(&pool).await.expect("same mix again");
    assert_eq!(
        (again.playlist_id, again.already_imported, again.changed),
        (first.playlist_id, true, false)
    );

    // Un mix caducado no vacía ni marca como huérfana la playlist.
    mock.serve(vec![]);
    let error = import(&pool).await.expect_err("expired mix");
    assert!(error.contains("Tidal did not return this mix"), "{error}");
    // Un 403 es de este mix: ni pide reconectar ni invalida la cuenta.
    mock.serve(vec![(PAGE, 403, json!({"userMessage": "forbidden"}))]);
    let error = import(&pool).await.expect_err("forbidden mix");
    assert!(error.contains("Tidal did not return this mix"), "{error}");
    let invalid: Option<i64> =
        sqlx::query_scalar("SELECT credentials_invalid FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(invalid.unwrap_or(0), 0);
    let refreshed = perform_refresh_playlist::<Silent>(&pool, first.playlist_id, None)
        .await
        .expect("refresh of an expired mix");
    assert_eq!(refreshed.sources[0].status, "failed");
    assert!(refreshed.sources[0].errors[0].contains("Tidal did not return this mix"));
    assert_eq!(titles(&pool, first.playlist_id).await.len(), 2);
    let quarantined: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sync_quarantine WHERE playlist_source_id IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(quarantined, 0);

    // Un mix es de solo lectura: no se puede activar el envío de cambios.
    sqlx::query("UPDATE playlists SET conflict_mode = 'editable' WHERE id = ?")
        .bind(first.playlist_id)
        .execute(&pool)
        .await
        .unwrap();
    let push = set_playlist_source_push_mode_core(&pool, first.playlist_id, account_id, "push")
        .await
        .expect_err("a mix cannot be pushed");
    assert!(push.contains("read-only"), "{push}");

    // Borrada a mano, pegar otra vez la URL la trae de vuelta con su contenido.
    delete_playlist_core(&pool, first.playlist_id)
        .await
        .expect("delete");
    mock.serve(vec![(PAGE, 200, mix_page(vec![full_track(4)], 1))]);
    let back = import(&pool).await.expect("import after delete");
    assert_eq!(
        (back.playlist_id, back.already_imported),
        (first.playlist_id, false)
    );
    assert_eq!(titles(&pool, back.playlist_id).await, ["Mix Song 4"]);

    std::env::remove_var("TIDAL_API_BASE_URL");
}

#[tokio::test]
async fn la_lista_incompleta_o_sin_isrc_se_lee_de_los_items_del_mix() {
    let _env = lock_env();
    let (pool, _) = setup().await;
    let mock = spawn_mock().await;

    // La página anuncia 3 y trae 1 sin ISRC: se piden los ítems, con un vídeo.
    let items = json!({"limit": 100, "offset": 0, "totalNumberOfItems": 3, "items": [
        {"item": full_track(1), "type": "track"},
        {"item": {"id": 9, "title": "A video", "duration": 100}, "type": "video"},
        {"item": full_track(2), "type": "track"}
    ]});
    mock.serve(vec![
        (PAGE, 200, mix_page(vec![track(1, None)], 3)),
        (ITEMS, 200, items),
    ]);
    let imported = import(&pool).await.expect("import with items");
    assert_eq!(
        titles(&pool, imported.playlist_id).await,
        ["Mix Song 1", "Mix Song 2"]
    );
    assert_eq!(imported.problems.len(), 1, "{:?}", imported.problems);
    assert!(imported.problems[0].contains("skipped 1"));

    // Si los ítems fallan con la lista incompleta, no se toca lo importado.
    mock.serve(vec![
        (PAGE, 200, mix_page(vec![full_track(7)], 3)),
        (ITEMS, 500, json!({"userMessage": "boom"})),
    ]);
    let error = import(&pool).await.expect_err("items down");
    assert!(error.contains("500"), "{error}");
    assert_eq!(titles(&pool, imported.playlist_id).await.len(), 2);

    // Una lista cortada tampoco se toma por completa.
    mock.serve(vec![
        (PAGE, 200, mix_page(vec![full_track(7)], 3)),
        (
            ITEMS,
            200,
            json!({"limit": 100, "offset": 0, "totalNumberOfItems": 3, "items": [
                {"item": full_track(7), "type": "track"}
            ]}),
        ),
    ]);
    let error = import(&pool).await.expect_err("partial items");
    assert!(error.contains("only part of this mix"), "{error}");
    assert_eq!(titles(&pool, imported.playlist_id).await.len(), 2);

    // Un 403 de los ítems habla del mix: la cuenta sigue siendo válida.
    mock.serve(vec![
        (PAGE, 200, mix_page(vec![full_track(7)], 3)),
        (ITEMS, 403, json!({"userMessage": "no"})),
    ]);
    let error = import(&pool).await.expect_err("items forbidden");
    assert!(error.contains("did not return this mix"), "{error}");
    let invalid: i64 = sqlx::query_scalar("SELECT MAX(credentials_invalid) FROM accounts")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(invalid, 0);

    // Con la lista entera, un 404 en los ítems no impide importarla.
    mock.serve(vec![(PAGE, 200, mix_page(vec![track(8, None)], 1))]);
    import(&pool).await.expect("page list without ISRC");
    assert_eq!(titles(&pool, imported.playlist_id).await, ["Mix Song 8"]);

    std::env::remove_var("TIDAL_API_BASE_URL");
}

#[tokio::test]
async fn sin_cuenta_o_con_otra_url_lo_dice_sin_salir_a_la_red() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let error = import(&pool).await.expect_err("no account");
    assert!(error.contains("Connect a Tidal account"), "{error}");
    let error = perform_import_tidal_mix::<Silent>(&pool, "https://tidal.com/playlist/abc", None)
        .await
        .expect_err("not a mix");
    assert!(error.contains("not a Tidal mix link"), "{error}");
}

/// Import URL también recupera una playlist normal de Tidal borrada.
#[tokio::test]
async fn importar_por_url_recupera_una_playlist_de_tidal_borrada() {
    let _env = lock_env();
    let (pool, _) = setup().await;
    let mock = spawn_mock().await;
    let uuid = "1b418bb8-90a7-4f87-901d-707993838346";
    mock.serve(vec![
        (
            "/users/12345/playlists",
            200,
            json!({"items": [{"uuid": uuid, "title": "Mine", "numberOfTracks": 1}],
                   "totalNumberOfItems": 1}),
        ),
        (
            "/playlists/1b418bb8-90a7-4f87-901d-707993838346/items",
            200,
            json!({"items": [{"item": full_track(1), "type": "track"}],
                   "totalNumberOfItems": 1}),
        ),
    ]);
    let url = format!("https://tidal.com/browse/playlist/{uuid}");

    let first = perform_import_playlist_url::<Silent>(&pool, &url, None, None)
        .await
        .expect("import by URL");
    delete_playlist_core(&pool, first.playlist_id)
        .await
        .expect("delete");
    let again = perform_import_playlist_url::<Silent>(&pool, &url, None, None)
        .await
        .expect("re-import restores it");

    assert_eq!(
        (again.playlist_id, again.track_count),
        (first.playlist_id, 1)
    );
}

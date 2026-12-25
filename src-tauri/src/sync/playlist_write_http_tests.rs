//! Lo que los adaptadores mandan por HTTP al leer y escribir playlists (#888),
//! contra un servidor local. Lo comprobado es la forma de cada petición: ruta,
//! cabeceras y cuerpo; ningún test habla con un servicio real.

use super::*;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Petición recibida: `"POST /ruta?query"`, cabeceras en minúsculas y cuerpo.
#[derive(Debug, Clone)]
struct Seen {
    line: String,
    head: String,
    body: String,
}

impl Seen {
    fn is(&self, method_and_path: &str) -> bool {
        self.line.split('?').next() == Some(method_and_path)
    }
}

/// Respuesta: estado, cabeceras adicionales y cuerpo.
type Reply = (u16, &'static str, String);

async fn serve(
    reply: impl Fn(&Seen, usize) -> Reply + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("puerto local");
    let base = format!("http://{}", listener.local_addr().expect("dirección"));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut raw = Vec::new();
            let mut buffer = [0u8; 8192];
            let request = loop {
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                raw.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&raw).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let head = head.to_lowercase();
                    let expected = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if body.len() >= expected || read == 0 {
                        let line = text.lines().next().unwrap_or_default();
                        break Seen {
                            line: line.trim_end_matches(" HTTP/1.1").to_string(),
                            head,
                            body: body.to_string(),
                        };
                    }
                } else if read == 0 {
                    break Seen {
                        line: String::new(),
                        head: String::new(),
                        body: String::new(),
                    };
                }
            };
            let count = {
                let mut log = log.lock().expect("registro");
                log.push(request.clone());
                log.len()
            };
            let (status, headers, body) = reply(&request, count);
            let response = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (base, seen)
}

fn ok(body: serde_json::Value) -> Reply {
    (200, "", body.to_string())
}

fn spotify(base: String) -> SpotifyClient {
    SpotifyClient::new("token".into(), None, i64::MAX).with_api_base(base)
}

#[tokio::test]
async fn spotify_creates_a_private_playlist_adds_uris_and_renames_it() {
    let (base, seen) = serve(|request, _| match request.line.as_str() {
        "POST /me/playlists" => (201, "", r#"{"id":"new"}"#.to_string()),
        "POST /playlists/new/items" => (201, "", r#"{"snapshot_id":"s"}"#.to_string()),
        // Spotify contesta al cambio de detalles sin cuerpo.
        "PUT /playlists/new" => (200, "", String::new()),
        other => panic!("petición inesperada: {other}"),
    })
    .await;
    let client = spotify(base);
    let writer = SpotifyPlaylistWriter::new(&client);

    let id = writer
        .create_playlist("Mix".into(), String::new())
        .await
        .expect("se crea");
    writer
        .add_tracks(id.clone(), vec!["a".into(), "b".into()])
        .await
        .expect("se añaden");
    writer
        .update_playlist(id, Some("Mix 2".into()), None)
        .await
        .expect("se renombra");

    let bodies: Vec<serde_json::Value> = seen
        .lock()
        .expect("registro")
        .iter()
        .map(|request| serde_json::from_str(&request.body).expect("cuerpo JSON"))
        .collect();
    assert_eq!(
        bodies,
        [
            serde_json::json!({"name": "Mix", "public": false}),
            serde_json::json!({"uris": ["spotify:track:a", "spotify:track:b"]}),
            serde_json::json!({"name": "Mix 2"}),
        ]
    );
}

#[tokio::test]
async fn spotify_retries_a_write_only_when_it_was_not_applied() {
    // Un 429 no llegó a ejecutarse; un 500 pudo aplicarse y no se repite.
    let (base, seen) = serve(|_, count| match count {
        1 => (429, "Retry-After: 0\r\n", "{}".to_string()),
        2 => (201, "", r#"{"snapshot_id":"s"}"#.to_string()),
        _ => (500, "", r#"{"error":"boom"}"#.to_string()),
    })
    .await;
    let client = spotify(base);
    let writer = SpotifyPlaylistWriter::new(&client);

    writer
        .add_tracks("p".into(), vec!["a".into()])
        .await
        .expect("tras el 429 se repite");
    assert_eq!(seen.lock().expect("registro").len(), 2);

    let error = writer
        .add_tracks("p".into(), vec!["a".into()])
        .await
        .expect_err("el 500 vuelve al llamador");
    assert!(error.to_string().contains("boom"), "{error}");
    assert_eq!(seen.lock().expect("registro").len(), 3, "sin repetir");
}

#[tokio::test]
async fn spotify_reads_every_page_of_an_own_playlist_and_skips_episodes() {
    let (base, _) = serve(|request, _| {
        let track = |id: String| serde_json::json!({"item": {"type": "track", "id": id}});
        if request.is("GET /playlists/p") {
            ok(serde_json::json!({
                "id": "p", "name": "Mix", "description": "", "public": false,
                "collaborative": false, "owner": {"id": "me", "display_name": "Me"},
            }))
        } else if request.is("GET /me") {
            ok(serde_json::json!({"id": "me"}))
        } else if request.line.contains("offset=0&") {
            let items: Vec<_> = (0..100).map(|n| track(format!("t{n}"))).collect();
            ok(serde_json::json!({"items": items, "total": 102}))
        } else {
            ok(serde_json::json!({
                "items": [
                    {"item": {"type": "episode", "id": "podcast"}},
                    {"track": {"type": "track", "id": "last"}},
                ],
                "total": 102,
            }))
        }
    })
    .await;
    let client = spotify(base);

    let playlist = SpotifyPlaylistWriter::new(&client)
        .read_playlist("p".into())
        .await
        .expect("se lee");

    assert_eq!(playlist.name, "Mix");
    assert!(playlist.editable);
    assert_eq!(playlist.track_ids.len(), 101);
    assert_eq!(playlist.track_ids.last().map(String::as_str), Some("last"));
}

#[tokio::test]
async fn tidal_adds_with_the_current_etag_and_keeps_repeated_tracks() {
    let (base, seen) = serve(|request, _| {
        if request.is("GET /playlists/p") {
            (
                200,
                "ETag: \"v7\"\r\n",
                r#"{"uuid":"p","title":"Mix"}"#.to_string(),
            )
        } else {
            ok(serde_json::json!({}))
        }
    })
    .await;
    let client = TidalClient::new("token".into())
        .with_user("9".into(), "MX".into())
        .with_base_url(base);

    TidalPlaylistWriter::new(&client)
        .add_tracks("p".into(), vec!["1".into(), "1".into()])
        .await
        .expect("se añaden");

    let seen = seen.lock().expect("registro");
    let add = seen.last().expect("petición de alta");
    assert!(add.is("POST /playlists/p/items"), "{}", add.line);
    assert!(add.head.contains("if-none-match: \"v7\""), "{}", add.head);
    assert_eq!(
        add.body,
        "trackIds=1%2C1&onArtifactNotFound=SKIP&onDupes=ADD"
    );
}

#[tokio::test]
async fn tidal_reads_the_tracks_and_tells_when_the_playlist_is_not_yours() {
    let (base, _) = serve(|request, _| {
        if request.is("GET /playlists/p") {
            ok(serde_json::json!({"uuid": "p", "title": "Mix", "creator": {"id": 5}}))
        } else {
            ok(serde_json::json!({
                "items": [
                    {"type": "track", "item": {"id": 11}},
                    {"type": "video", "item": {"id": 12}},
                ],
                "totalNumberOfItems": 2,
            }))
        }
    })
    .await;
    let read = |user: &str| {
        let client = TidalClient::new("token".into())
            .with_user(user.into(), "MX".into())
            .with_base_url(base.clone());
        async move {
            TidalPlaylistWriter::new(&client)
                .read_playlist("p".into())
                .await
                .expect("se lee")
        }
    };

    let own = read("5").await;
    assert_eq!(
        (own.track_ids, own.editable),
        (vec!["11".to_string()], true)
    );
    assert!(!read("6").await.editable, "es de otra persona");
}

#[tokio::test]
async fn qobuz_reads_past_a_page_with_unavailable_tracks() {
    // La primera página trae menos pistas de las pedidas: faltan las que ya no
    // están disponibles, no el resto de la playlist.
    let (base, _) = serve(|request, _| {
        let ids: &[i64] = if request.line.contains("offset=0&") {
            &[1, 2]
        } else {
            &[3]
        };
        let items: Vec<_> = ids
            .iter()
            .map(|id| serde_json::json!({"id": id, "title": "T", "duration": 1}))
            .collect();
        ok(serde_json::json!({
            "id": 7, "name": "Mix",
            "tracks": {"offset": 0, "limit": 100, "total": 101, "items": items},
        }))
    })
    .await;
    let client = QobuzClient::new_with_token("app".into(), "secret".into(), "token".into())
        .with_base_url(base);

    let playlist = QobuzPlaylistWriter::new(&client)
        .read_playlist("7".into())
        .await
        .expect("se lee");

    assert_eq!(playlist.track_ids, ["1", "2", "3"]);
}

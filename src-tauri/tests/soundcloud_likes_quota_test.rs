//! #412: adaptador SoundCloud — cobertura con `likes_count`, cuota del endpoint
//! de likes y 401/403/429 como en T02 (ADR-0006, decisiones 11, 14, 17 y 20).
//!
//! SoundCloud no publica el total en la colección de likes sino en el objeto de
//! usuario, y limita el endpoint de likes a ~500 peticiones cada 24 h. Estas
//! pruebas fijan que el recorrido se planifica con ese total, que cada página
//! (reintentos incluidos) gasta cuota, que un recorrido que no cabe no empieza,
//! que un cursor que no termina se corta y que no hay llamadas por pista.
//!
//! Todo corre contra un servidor HTTP en proceso y la fixture
//! `fixtures/sync_adapters/soundcloud.json`; nada sale a la red. Cada cliente
//! lleva su propia cuota para que los tests no compartan la del proceso.

use sqlx::sqlite::SqlitePoolOptions;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use syncify_tauri_lib::commands::sync_soundcloud_likes_with_engine;
use syncify_tauri_lib::services::soundcloud::{
    classify_soundcloud_error, SoundCloudLikesPlan, SoundCloudLikesQuota,
    SOUNDCLOUD_LIKES_DAILY_QUOTA,
};
use syncify_tauri_lib::services::SoundCloudClient;
use syncify_tauri_lib::sync::source::SourceErrorKind;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct MockResponse {
    status: u16,
    body: String,
    retry_after: Option<&'static str>,
}

impl MockResponse {
    fn ok(body: serde_json::Value) -> Self {
        Self {
            status: 200,
            body: body.to_string(),
            retry_after: None,
        }
    }

    fn error(status: u16) -> Self {
        Self {
            status,
            body: "{\"errors\":[]}".to_string(),
            retry_after: None,
        }
    }
}

type Responder = Arc<dyn Fn(&str) -> MockResponse + Send + Sync>;

/// Servidor en proceso que registra el destino de cada petición.
struct Mock {
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Mock {
    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn likes_requests(&self) -> usize {
        self.requests()
            .iter()
            .filter(|target| target.starts_with("/users/7/likes"))
            .count()
    }
}

async fn serve_one(mut socket: TcpStream, responder: Responder, log: Arc<Mutex<Vec<String>>>) {
    let mut buf = vec![0u8; 32768];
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
    let response = responder(&target);
    let retry_after = response
        .retry_after
        .map(|value| format!("Retry-After: {}\r\n", value))
        .unwrap_or_default();
    let raw_response = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
        response.status,
        if response.status == 200 { "OK" } else { "Error" },
        retry_after,
        response.body.len(),
        response.body
    );
    let _ = socket.write_all(raw_response.as_bytes()).await;
    let _ = socket.flush().await;
}

async fn spawn_mock(responder: Responder) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve_one(socket, responder.clone(), log.clone()));
        }
    });
    Mock {
        base: format!("http://{}", addr),
        requests,
    }
}

fn fixture() -> serde_json::Value {
    serde_json::from_str(include_str!("fixtures/sync_adapters/soundcloud.json"))
        .expect("fixture JSON")
}

/// Sirve la fixture: `/me` y las dos páginas de likes.
fn fixture_responder() -> Responder {
    let fixture = fixture();
    Arc::new(move |target| {
        if target == "/me" {
            MockResponse::ok(fixture["me"].clone())
        } else if target.starts_with("/users/7/likes") && target.contains("offset=page2") {
            MockResponse::ok(fixture["likes_pages"][1].clone())
        } else if target.starts_with("/users/7/likes") {
            MockResponse::ok(fixture["likes_pages"][0].clone())
        } else {
            panic!("petición inesperada (¿contención por pista?): {}", target)
        }
    })
}

fn client(mock: &Mock, quota: Arc<SoundCloudLikesQuota>) -> SoundCloudClient {
    SoundCloudClient::new("token".into())
        .with_user_id(7)
        .with_api_base(&mock.base)
        .with_likes_quota(quota)
}

fn daily_quota(limit: u32) -> Arc<SoundCloudLikesQuota> {
    Arc::new(SoundCloudLikesQuota::new(
        limit,
        Duration::from_secs(24 * 60 * 60),
    ))
}

async fn setup_test_db() -> (sqlx::SqlitePool, i64, i64) {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("connect in-memory db");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("run migrations");
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'soundcloud'")
        .fetch_one(&pool)
        .await
        .expect("soundcloud service row");
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'SoundCloud 412', 1) RETURNING id",
    )
    .bind(service_id)
    .fetch_one(&pool)
    .await
    .expect("insert soundcloud account");
    (pool, account_id, service_id)
}

#[tokio::test]
async fn likes_count_fija_la_cobertura_y_el_recorrido_no_llama_por_pista() {
    let mock = spawn_mock(fixture_responder()).await;
    let quota = daily_quota(SOUNDCLOUD_LIKES_DAILY_QUOTA);
    let client = client(&mock, quota.clone());
    let (pool, account_id, service_id) = setup_test_db().await;

    let user = client.get_current_user().await.expect("/me");
    let plan = SoundCloudLikesPlan::from_user(&user);
    assert_eq!(
        plan.reported_track_likes,
        Some(3),
        "likes_count de la fixture"
    );
    assert_eq!(
        plan.planned_pages,
        Some(1),
        "3 pistas + 1 playlist con like"
    );

    let totals = sync_soundcloud_likes_with_engine(
        &pool,
        account_id,
        service_id,
        &client,
        plan,
        false,
        |_res, _processed, _page_finished| {},
    )
    .await
    .expect("recorrido de likes");

    assert!(totals.errors.is_empty(), "errors: {:?}", totals.errors);
    assert_eq!(totals.seen, 3, "el like de playlist no es una pista");
    assert_eq!(totals.imported, 3);

    let requests = mock.requests();
    assert_eq!(
        requests.len(),
        3,
        "un /me y dos páginas de likes, ninguna petición por pista: {:?}",
        requests
    );
    assert_eq!(requests[0], "/me");
    assert_eq!(mock.likes_requests(), 2);
    assert_eq!(
        quota.remaining(),
        SOUNDCLOUD_LIKES_DAILY_QUOTA - 2,
        "solo las páginas de likes gastan cuota; /me no"
    );
}

#[tokio::test]
async fn cero_likes_no_pide_ninguna_pagina() {
    let mock = spawn_mock(Arc::new(|target| {
        panic!("con likes_count = 0 no se recorre nada: {}", target)
    }))
    .await;
    let quota = daily_quota(SOUNDCLOUD_LIKES_DAILY_QUOTA);
    let client = client(&mock, quota.clone());
    let (pool, account_id, service_id) = setup_test_db().await;

    let plan = SoundCloudLikesPlan {
        reported_track_likes: Some(0),
        planned_pages: Some(0),
    };
    let totals = sync_soundcloud_likes_with_engine(
        &pool,
        account_id,
        service_id,
        &client,
        plan,
        false,
        |_res, _processed, _page_finished| {},
    )
    .await
    .expect("recorrido vacío");

    assert_eq!(totals.seen, 0);
    assert!(totals.errors.is_empty());
    assert!(mock.requests().is_empty());
    assert_eq!(quota.remaining(), SOUNDCLOUD_LIKES_DAILY_QUOTA);
}

#[tokio::test]
async fn un_recorrido_que_no_cabe_en_la_cuota_no_empieza() {
    let mock = spawn_mock(fixture_responder()).await;
    let quota = daily_quota(1);
    let client = client(&mock, quota.clone());
    let (pool, account_id, service_id) = setup_test_db().await;

    // 150 pistas = 2 páginas; la cuota solo deja una.
    let plan = SoundCloudLikesPlan {
        reported_track_likes: Some(150),
        planned_pages: Some(2),
    };
    let err = sync_soundcloud_likes_with_engine(
        &pool,
        account_id,
        service_id,
        &client,
        plan,
        false,
        |_res, _processed, _page_finished| {},
    )
    .await
    .expect_err("no hay cuota para el recorrido completo");

    assert!(err.contains("SoundCloud likes quota exhausted"), "{err}");
    assert_eq!(
        classify_soundcloud_error(&err),
        SourceErrorKind::Retryable,
        "cuota agotada es un hueco reintentable, no una sesión rechazada"
    );
    assert!(mock.requests().is_empty(), "no se gasta ni una petición");
    assert_eq!(quota.remaining(), 1);
}

#[tokio::test]
async fn sin_plan_la_cuota_corta_el_recorrido_a_mitad() {
    let mock = spawn_mock(fixture_responder()).await;
    let quota = daily_quota(1);
    let client = client(&mock, quota.clone());
    let (pool, account_id, service_id) = setup_test_db().await;

    let err = sync_soundcloud_likes_with_engine(
        &pool,
        account_id,
        service_id,
        &client,
        SoundCloudLikesPlan::unknown(),
        false,
        |_res, _processed, _page_finished| {},
    )
    .await
    .expect_err("la segunda página no cabe");

    assert!(err.contains("SoundCloud likes quota exhausted"), "{err}");
    assert_eq!(
        mock.likes_requests(),
        1,
        "la segunda página no sale a la red"
    );
}

#[tokio::test]
async fn un_cursor_que_no_termina_se_corta_en_el_margen_del_plan() {
    let fixture = fixture();
    let counter = Arc::new(Mutex::new(0u32));
    let mock = spawn_mock(Arc::new(move |_target| {
        let mut n = counter.lock().unwrap();
        *n += 1;
        let mut page = fixture["likes_pages"][1].clone();
        page["collection"][0]["track"]["id"] = serde_json::json!(5000 + *n);
        page["next_href"] = serde_json::json!(format!("/users/7/likes?offset=loop{}", *n));
        MockResponse::ok(page)
    }))
    .await;
    let quota = daily_quota(SOUNDCLOUD_LIKES_DAILY_QUOTA);
    let client = client(&mock, quota.clone());
    let (pool, account_id, service_id) = setup_test_db().await;

    let plan = SoundCloudLikesPlan {
        reported_track_likes: Some(1),
        planned_pages: Some(1),
    };
    let totals = sync_soundcloud_likes_with_engine(
        &pool,
        account_id,
        service_id,
        &client,
        plan,
        false,
        |_res, _processed, _page_finished| {},
    )
    .await
    .expect("el corte es un hueco, no un fallo de la corrida");

    assert_eq!(
        mock.likes_requests() as u64,
        plan.page_cap().unwrap(),
        "el recorrido para en el margen del plan"
    );
    assert_eq!(totals.seen, plan.page_cap().unwrap());
    assert_eq!(totals.errors.len(), 1, "{:?}", totals.errors);
    assert!(
        totals.errors[0].contains("walk stopped"),
        "{:?}",
        totals.errors
    );
}

#[tokio::test]
async fn un_cursor_que_repite_pagina_se_corta() {
    let fixture = fixture();
    let mock = spawn_mock(Arc::new(move |_target| {
        let mut page = fixture["likes_pages"][1].clone();
        page["next_href"] = serde_json::json!("/users/7/likes?offset=same");
        MockResponse::ok(page)
    }))
    .await;
    let client = client(&mock, daily_quota(SOUNDCLOUD_LIKES_DAILY_QUOTA));
    let (pool, account_id, service_id) = setup_test_db().await;

    let totals = sync_soundcloud_likes_with_engine(
        &pool,
        account_id,
        service_id,
        &client,
        SoundCloudLikesPlan::unknown(),
        false,
        |_res, _processed, _page_finished| {},
    )
    .await
    .expect("el corte es un hueco, no un fallo de la corrida");

    assert_eq!(
        mock.likes_requests(),
        2,
        "primera página y la repetida, una vez"
    );
    assert_eq!(totals.errors.len(), 1, "{:?}", totals.errors);
    assert!(
        totals.errors[0].contains("repeats a page"),
        "{:?}",
        totals.errors
    );
}

#[tokio::test]
async fn un_429_se_reintenta_tras_retry_after_y_gasta_cuota() {
    let fixture = fixture();
    let attempts = Arc::new(Mutex::new(0u32));
    let mock = spawn_mock(Arc::new(move |_target| {
        let mut n = attempts.lock().unwrap();
        *n += 1;
        if *n == 1 {
            MockResponse {
                retry_after: Some("0"),
                ..MockResponse::error(429)
            }
        } else {
            let mut page = fixture["likes_pages"][1].clone();
            page["next_href"] = serde_json::Value::Null;
            MockResponse::ok(page)
        }
    }))
    .await;
    let quota = daily_quota(SOUNDCLOUD_LIKES_DAILY_QUOTA);
    let client = client(&mock, quota.clone());

    let page = client.get_likes(None).await.expect("el reintento entra");
    assert_eq!(page.collection.len(), 1);
    assert_eq!(mock.likes_requests(), 2, "429 y reintento");
    assert_eq!(
        quota.remaining(),
        SOUNDCLOUD_LIKES_DAILY_QUOTA - 2,
        "el reintento también cuenta contra la cuota"
    );
}

#[tokio::test]
async fn un_429_persistente_agota_los_intentos_y_es_reintentable() {
    let mock = spawn_mock(Arc::new(|_target| MockResponse {
        retry_after: Some("0"),
        ..MockResponse::error(429)
    }))
    .await;
    let client = client(&mock, daily_quota(SOUNDCLOUD_LIKES_DAILY_QUOTA));

    let err = client.get_likes(None).await.expect_err("429 persistente");
    assert!(err.starts_with("SoundCloud API error 429"), "{err}");
    assert_eq!(classify_soundcloud_error(&err), SourceErrorKind::Retryable);
    assert_eq!(mock.likes_requests(), 3, "tres intentos, como Deezer");
}

#[tokio::test]
async fn un_401_o_403_en_likes_o_en_me_es_sesion_caducada() {
    for status in [401u16, 403] {
        let mock = spawn_mock(Arc::new(move |_target| MockResponse::error(status))).await;
        let client = client(&mock, daily_quota(SOUNDCLOUD_LIKES_DAILY_QUOTA));

        let likes_err = client.get_likes(None).await.expect_err("likes rechazados");
        assert_eq!(
            classify_soundcloud_error(&likes_err),
            SourceErrorKind::AuthExpired,
            "{status}: {likes_err}"
        );
        let me_err = client.get_current_user().await.expect_err("/me rechazado");
        assert_eq!(
            classify_soundcloud_error(&me_err),
            SourceErrorKind::AuthExpired,
            "{status}: {me_err}"
        );
        assert_eq!(mock.likes_requests(), 1, "{status} no se reintenta");
    }
}

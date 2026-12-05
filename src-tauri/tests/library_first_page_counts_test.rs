//! #619: la primera página de la Biblioteca no ejecuta NINGUNA consulta de
//! contadores; los contadores se piden aparte con `query_library_counts` y
//! valen lo mismo.
//!
//! La prueba es estructural, no de reloj: captura las sentencias SQL que sqlx
//! registra (`target: "sqlx::query"`, campo `summary`) y comprueba que la
//! consulta de página no incluye ningún fragmento exclusivo de `build_counts`
//! (favoritos, descarga, playlists, álbumes, artistas, duplicados,
//! cuarentena, por servicio y por cuenta), mientras que el comando aparte sí
//! los ejecuta. Sobre una BD sintética con 3 000 pistas vivas —suficiente
//! para que los contadores sean la parte cara—, además fija los valores.

use std::sync::{Arc, Mutex};

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library_query::{
    query_library, query_library_counts, LibraryQuery,
};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, SubscriberExt};
use tracing_subscriber::Layer;

const LARGE_TRACKS: i64 = 3_000;
const FAVORITES: i64 = 40;
const DOWNLOADED: i64 = 10;
const ALBUMS: i64 = 30;

/// Fragmentos que solo aparecen en las consultas de `build_counts`. Si la
/// página los ejecutara, aparecerían en la captura.
const COUNTER_FRAGMENTS: &[(&str, &str)] = &[
    ("favoritos", "t.is_favorite = 1"),
    ("en playlist", "FROM playlist_tracks pt_lp"),
    ("álbumes", "COUNT(DISTINCT t.album_id)"),
    ("artistas", "COUNT(DISTINCT ta.artist_id)"),
    ("duplicados", "track_duplicate_clusters"),
    ("cuarentena", "AND (1 = 1)"),
    ("por servicio", "GROUP BY s.id, s.name"),
    ("por cuenta", "WITH matched AS"),
];

#[derive(Clone, Default)]
struct SqlCapture(Arc<Mutex<Vec<String>>>);

impl SqlCapture {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[derive(Default)]
struct QueryLogFields {
    summary: Option<String>,
    /// SQL completo: sqlx lo deja vacío cuando el resumen ya es todo el SQL.
    statement: Option<String>,
}

impl Visit for QueryLogFields {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "summary" => self.summary = Some(value.to_string()),
            "db.statement" => self.statement = Some(value.to_string()),
            _ => {}
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "summary" && self.summary.is_none() {
            self.summary = Some(format!("{value:?}"));
        }
    }
}

impl<S: Subscriber> Layer<S> for SqlCapture {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        if event.metadata().target() != "sqlx::query" {
            return;
        }
        let mut fields = QueryLogFields::default();
        event.record(&mut fields);
        if let Some(sql) = fields
            .statement
            .filter(|sql| !sql.trim().is_empty())
            .or(fields.summary)
        {
            self.0.lock().unwrap().push(sql);
        }
    }
}

async fn fresh_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

/// 3 000 pistas vivas (cuenta 1), 100 también en la cuenta 2, 40 favoritas,
/// 10 con fila de descarga, 30 álbumes y una fuente Spotify por pista.
async fn seed_large_library() -> SqlitePool {
    let pool = fresh_pool().await;
    sqlx::query(
        "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < ?) \
         INSERT INTO albums (id, title) \
         SELECT n, printf('Album %02d', n) FROM seq",
    )
    .bind(ALBUMS)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES \
         (1, 1, 'A1', 'a1@x'), (2, 2, 'A2', 'a2@x')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < ?) \
         INSERT INTO tracks (id, title, album_id, is_favorite, created_at) \
         SELECT n, printf('Large track %05d', n), ((n - 1) % ?) + 1, \
                CASE WHEN n <= ? THEN 1 ELSE 0 END, '2026-01-01T00:00:00Z' \
         FROM seq",
    )
    .bind(LARGE_TRACKS)
    .bind(ALBUMS)
    .bind(FAVORITES)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at) \
         SELECT 1, id, '2026-01-01T00:00:00Z' FROM tracks",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at) \
         SELECT 2, id, '2026-01-02T00:00:00Z' FROM tracks WHERE id <= 100",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) \
         SELECT id, 1, 'sp-' || id FROM tracks",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path, file_format) \
         SELECT id, '/nonexistent/syncify-619/' || id || '.flac', 'FLAC' \
         FROM tracks WHERE id <= ?",
    )
    .bind(DOWNLOADED)
    .execute(&pool)
    .await
    .unwrap();
    pool
}

fn default_query() -> LibraryQuery {
    LibraryQuery {
        limit: Some(100),
        ..LibraryQuery::default()
    }
}

#[tokio::test]
async fn la_primera_pagina_no_ejecuta_consultas_de_contadores_y_los_pide_aparte() {
    let pool = seed_large_library().await;
    let capture = SqlCapture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    tracing::subscriber::set_global_default(subscriber)
        .expect("el test instala el único subscriber global del proceso");

    let page = query_library(&pool, default_query()).await.unwrap();
    let page_statements = capture.take();
    assert!(
        !page_statements.is_empty()
            && page_statements
                .iter()
                .any(|sql| sql.contains("COUNT(DISTINCT t.id)")),
        "la captura de SQL está rota: {page_statements:?}"
    );

    // Contrato: la página trae filas y total, no contadores.
    assert_eq!(page.tracks.len(), 100);
    assert_eq!(page.total, LARGE_TRACKS);
    let json = serde_json::to_value(&page).unwrap();
    assert!(
        json.get("counts").is_none(),
        "el contrato de la página ya no lleva contadores: {json}"
    );

    // La captura demuestra que la página NO ejecutó ninguna consulta de
    // contadores, sin depender de tiempos de pared.
    for (name, fragment) in COUNTER_FRAGMENTS {
        assert!(
            !page_statements.iter().any(|sql| sql.contains(fragment)),
            "query_library ejecutó la consulta del contador «{name}»: {page_statements:?}"
        );
    }

    // Los contadores siguen calculándose igual, en la llamada aparte.
    let counts = query_library_counts(&pool, default_query()).await.unwrap();
    let counts_statements = capture.take();
    for (name, fragment) in COUNTER_FRAGMENTS {
        assert!(
            counts_statements.iter().any(|sql| sql.contains(fragment)),
            "query_library_counts no ejecutó el contador «{name}»: {counts_statements:?}"
        );
    }

    // Y valen lo mismo (los tests de caracterización de los contadores ya
    // fijan la semántica; aquí se fija el valor sobre la BD grande).
    assert_eq!(counts.total, LARGE_TRACKS);
    assert_eq!(counts.favorites, FAVORITES);
    assert_eq!(counts.downloaded, DOWNLOADED);
    assert_eq!(counts.in_playlists, 0);
    assert_eq!(counts.albums, ALBUMS);
    assert_eq!(counts.artists, 0);
    assert_eq!(counts.duplicates, 0);
    assert_eq!(counts.quarantine, 0);
    assert_eq!(
        counts.by_service.len(),
        1,
        "by_service={:?}",
        counts.by_service
    );
    assert_eq!(counts.by_service[0].service_name, "spotify");
    assert_eq!(counts.by_service[0].count, LARGE_TRACKS);
    let by_account: Vec<(i64, i64)> = counts
        .by_account
        .iter()
        .map(|account| (account.account_id, account.count))
        .collect();
    assert_eq!(by_account.len(), 2);
    assert!(
        by_account.contains(&(1, LARGE_TRACKS)),
        "by_account={by_account:?}"
    );
    assert!(by_account.contains(&(2, 100)), "by_account={by_account:?}");
}

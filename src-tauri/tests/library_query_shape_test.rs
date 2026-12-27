//! Puertas de forma de las consultas de la Biblioteca (#626, #622): no miden
//! el reloj, miden el plan de SQLite de las sentencias que la app ejecuta de
//! verdad.
//!
//! - #626: la consulta de ids de la página con el orden por defecto no ordena
//!   TODA la tabla en un B-tree temporal: entra por `idx_tracks_library_order`
//!   (migración 0136) y ordena aparte solo los desempates, así que se detiene
//!   al llenar la página.
//! - #622: el contador «por cuenta» evalúa el filtro de pertenencia viva UNA
//!   vez (CTE `matched` materializado), no una por rama del UNION.
//!
//! La medida de tiempos (BD sintética de ≈27 400 pistas) va en el PR; aquí
//! solo la forma. Las sentencias se capturan del log de sqlx (como en
//! `library_first_page_counts_test.rs`) y se les pide `EXPLAIN QUERY PLAN`.
//! Un solo test por binario: el subscriber de tracing es global.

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

const TRACKS: i64 = 3_000;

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

/// 3 000 pistas vivas en dos cuentas (favoritos, álbum y playlist), con
/// estadísticas como las deja `PRAGMA optimize` al arrancar.
async fn seed() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    sqlx::raw_sql(&format!(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES \
           (1, 1, 'A1', 'a1@x'), (2, 2, 'A2', 'a2@x'); \
         INSERT INTO artists (id, name) VALUES (1, 'Artist'); \
         INSERT INTO albums (id, title) VALUES (1, 'Album'); \
         WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < {TRACKS}) \
           INSERT INTO tracks (id, title, album_id, duration_ms, created_at, library_added_at) \
           SELECT n, printf('Track %05d', n), 1, 200000, '2026-01-01', \
                  printf('2025-%02d-%02dT00:00:00Z', (n % 12) + 1, (n % 28) + 1) FROM seq; \
         INSERT INTO track_artists (track_id, artist_id, role) SELECT id, 1, 'primary' FROM tracks; \
         INSERT INTO library_entries (account_id, track_id, added_at) \
           SELECT 1, id, '2025-01-01' FROM tracks WHERE id % 2 = 0; \
         INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id) \
           SELECT 2, id, 'album', 1 FROM tracks WHERE id % 2 = 1; \
         INSERT INTO playlists (id, account_id, service_playlist_id, name) VALUES (1, 1, 'pl1', 'PL'); \
         INSERT INTO playlist_tracks (playlist_id, track_id, position) \
           SELECT 1, id, id FROM tracks WHERE id % 3 = 0; \
         ANALYZE;"
    ))
    .execute(&pool)
    .await
    .unwrap();
    pool
}

async fn plan(pool: &SqlitePool, sql: &str) -> Vec<String> {
    sqlx::query_as::<_, (i64, i64, i64, String)>(&format!("EXPLAIN QUERY PLAN {sql}"))
        .fetch_all(pool)
        .await
        .unwrap_or_else(|e| panic!("EXPLAIN falló: {e}\n{sql}"))
        .into_iter()
        .map(|(_, _, _, detail)| detail)
        .collect()
}

fn single<'a>(statements: &'a [String], marker: &str) -> &'a str {
    let found: Vec<&String> = statements.iter().filter(|s| s.contains(marker)).collect();
    assert_eq!(
        found.len(),
        1,
        "se esperaba una sentencia con «{marker}»: {statements:#?}"
    );
    found[0]
}

#[tokio::test]
async fn la_pagina_por_defecto_entra_por_indice_y_el_contador_por_cuenta_filtra_una_vez() {
    let pool = seed().await;
    let capture = SqlCapture::default();
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(capture.clone()))
        .expect("el test instala el único subscriber global del proceso");

    // #626: página por defecto (fecha de añadido descendente).
    let query = LibraryQuery {
        limit: Some(100),
        ..LibraryQuery::default()
    };
    let page = query_library(&pool, query.clone()).await.unwrap();
    assert_eq!(page.tracks.len(), 100);
    let statements = capture.take();
    let page_ids = single(&statements, "SELECT t.id FROM tracks t WHERE");
    let page_plan = plan(&pool, page_ids).await;
    assert!(
        page_plan
            .iter()
            .any(|line| line.contains("idx_tracks_library_order")),
        "la página por defecto debe recorrer el índice del orden: {page_plan:#?}"
    );
    assert!(
        !page_plan
            .iter()
            .any(|line| line == "USE TEMP B-TREE FOR ORDER BY"),
        "la página por defecto no puede ordenar toda la tabla: {page_plan:#?}"
    );

    // #622: el contador por cuenta evalúa el filtro una sola vez, y sin
    // títulos coincidentes no se consulta `facts` (ni `track_artists` vía
    // `json_each`) para candidatos de duplicados.
    query_library_counts(&pool, query).await.unwrap();
    let statements = capture.take();
    assert!(
        !statements.iter().any(|sql| sql.contains("json_each")),
        "query_library_counts no debe consultar facts/track_artists cuando los títulos no coinciden: {statements:#?}"
    );
    let by_account = single(&statements, "WITH matched AS");
    let by_account_plan = plan(&pool, by_account).await;
    let filter_scans = by_account_plan
        .iter()
        .filter(|line| line.starts_with("SCAN t"))
        .count();
    assert_eq!(
        filter_scans, 1,
        "el filtro de pertenencia viva debe recorrerse una vez, no una por rama: {by_account_plan:#?}"
    );
}

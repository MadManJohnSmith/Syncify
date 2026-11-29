//! Contrato IPC de la revisión de contradicciones de metadatos (80c, #437).
//!
//! Cubre el cableado aditivo sobre `metadata_reviews` (0126): listar con la
//! evidencia congelada de los dos lados, filtrar por estado y resolver
//! `accept_provider` aplicando el valor elegido al catálogo y conservando la
//! fila como rastro. `keep_local` y `dismiss` no reescriben el catálogo.
//!
//! También congela la superficie: los dos comandos están en
//! `generate_handler!`, el wrapper de `ui/src/api/metadataReviews.ts` es la
//! única puerta y `MetadataView.vue` no invoca Rust directamente.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::{
    list_metadata_reviews_core, resolve_metadata_reviews_core, MetadataReviewDecision,
};
use syncify_tauri_lib::services::metadata_review::{self, MetadataConflict, MetadataField};

async fn migrated_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("foreign keys");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones reales aplicadas");
    pool
}

async fn deezer(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = 'deezer'")
        .fetch_one(pool)
        .await
        .expect("servicio deezer")
}

async fn seed_track(pool: &SqlitePool) -> i64 {
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, release_date) VALUES ('Local Album', '1999-01-01') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .expect("álbum local");
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Local Artist') RETURNING id")
            .fetch_one(pool)
            .await
            .expect("artista local");
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, release_year) VALUES ('IPC review', ?, 1999) RETURNING id",
    )
    .bind(album_id)
    .fetch_one(pool)
    .await
    .expect("pista");
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .expect("artista de la pista");
    track_id
}

async fn open_review(
    pool: &SqlitePool,
    track_id: i64,
    field: MetadataField,
    local: &str,
    provider: &str,
) -> i64 {
    let service_id = deezer(pool).await;
    let conflict = MetadataConflict {
        track_id,
        field,
        service_id,
        account_id: None,
        service_track_id: format!("ipc-{}", field.as_str()),
        local_value: local.to_string(),
        provider_value: provider.to_string(),
    };
    let mut conn = pool.acquire().await.expect("conexión");
    let outcome = metadata_review::open_reviews(&mut conn, &[conflict])
        .await
        .expect("abrir revisión");
    assert_eq!(outcome.opened, 1);
    drop(conn);
    sqlx::query_scalar("SELECT id FROM metadata_reviews WHERE track_id = ? AND field = ?")
        .bind(track_id)
        .bind(field.as_str())
        .fetch_one(pool)
        .await
        .expect("revisión abierta")
}

#[tokio::test]
async fn listar_devuelve_ambos_valores_y_valida_el_filtro() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool).await;
    open_review(
        &pool,
        track_id,
        MetadataField::Artist,
        "Local Artist",
        "Provider Artist",
    )
    .await;

    let pending = list_metadata_reviews_core(&pool, None, None)
        .await
        .expect("listar pendientes");
    assert_eq!(pending.len(), 1);
    let review = &pending[0];
    assert_eq!(review.track_id, track_id);
    assert_eq!(review.field, "artist");
    assert_eq!(review.local_value, "Local Artist");
    assert_eq!(review.provider_value, "Provider Artist");
    assert_eq!(review.service_name, "deezer");
    assert_eq!(review.account_id, None);
    assert_eq!(review.account_name, None);
    assert_eq!(review.status, "pending");
    assert_eq!(review.resolved_value, None);
    assert_eq!(review.resolved_at, None);

    let closed = list_metadata_reviews_core(&pool, Some("closed"), Some(track_id))
        .await
        .expect("listar cerradas");
    assert!(closed.is_empty());

    let error = list_metadata_reviews_core(&pool, Some("resolved"), None)
        .await
        .expect_err("un estado fuera de contrato se rechaza");
    assert!(error.contains("unknown metadata review status"), "{error}");
}

#[tokio::test]
async fn aceptar_el_proveedor_actualiza_el_catalogo_y_deja_rastro() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool).await;
    let review_id = open_review(
        &pool,
        track_id,
        MetadataField::Album,
        "Local Album",
        "Provider Album",
    )
    .await;

    let resolved = resolve_metadata_reviews_core(
        &pool,
        &[MetadataReviewDecision {
            review_id,
            resolution: "accept_provider".to_string(),
        }],
    )
    .await
    .expect("resolver aceptando al proveedor");
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].status, "resolved_provider");
    assert_eq!(
        resolved[0].resolved_value.as_deref(),
        Some("Provider Album")
    );

    let album: String = sqlx::query_scalar(
        "SELECT al.title FROM tracks t JOIN albums al ON al.id = t.album_id WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .expect("álbum aplicado");
    assert_eq!(album, "Provider Album");

    let trace = list_metadata_reviews_core(&pool, Some("closed"), Some(track_id))
        .await
        .expect("listar cerradas");
    assert_eq!(trace.len(), 1);
    assert_eq!(trace[0].status, "resolved_provider");
    assert_eq!(trace[0].local_value, "Local Album");
    assert_eq!(trace[0].provider_value, "Provider Album");
    assert_eq!(trace[0].resolved_value.as_deref(), Some("Provider Album"));
    assert!(trace[0].resolved_at.is_some());

    let pending = list_metadata_reviews_core(&pool, Some("pending"), None)
        .await
        .expect("listar pendientes");
    assert!(pending.is_empty());
}

#[tokio::test]
async fn keep_local_y_dismiss_no_reescriben_el_catalogo() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool).await;
    let artist_review = open_review(
        &pool,
        track_id,
        MetadataField::Artist,
        "Local Artist",
        "Provider Artist",
    )
    .await;
    let year_review = open_review(&pool, track_id, MetadataField::Year, "1999", "2005").await;

    let resolved = resolve_metadata_reviews_core(
        &pool,
        &[
            MetadataReviewDecision {
                review_id: artist_review,
                resolution: "keep_local".to_string(),
            },
            MetadataReviewDecision {
                review_id: year_review,
                resolution: "dismiss".to_string(),
            },
        ],
    )
    .await
    .expect("resolver sin aceptar al proveedor");
    assert_eq!(resolved.len(), 2);
    assert_eq!(resolved[0].status, "resolved_local");
    assert_eq!(resolved[0].resolved_value.as_deref(), Some("Local Artist"));
    assert_eq!(resolved[1].status, "dismissed");
    assert_eq!(resolved[1].resolved_value, None);

    let artist: String = sqlx::query_scalar(
        "SELECT a.name FROM track_artists ta \
         JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = ? AND COALESCE(ta.role, 'primary') = 'primary'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .expect("artista intacto");
    assert_eq!(artist, "Local Artist");

    let year: i32 = sqlx::query_scalar("SELECT release_year FROM tracks WHERE id = ?")
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .expect("año intacto");
    assert_eq!(year, 1999);
}

#[test]
fn metadata_review_ipc_is_registered_and_wrapped_by_the_api_layer() {
    let main_rs = include_str!("../src/main.rs");
    let handler_start = main_rs
        .find("tauri::generate_handler![")
        .expect("generate_handler! must exist");
    let handler_end = main_rs[handler_start..]
        .find("])")
        .expect("closing delimiter for generate_handler!");
    let handler_block = &main_rs[handler_start..handler_start + handler_end];

    for command in ["list_metadata_reviews", "resolve_metadata_reviews"] {
        assert!(
            handler_block.contains(&format!("::{}", command)),
            "{command} must be registered in generate_handler!"
        );
    }

    let wrapper = include_str!("../../ui/src/api/metadataReviews.ts");
    for command in ["list_metadata_reviews", "resolve_metadata_reviews"] {
        assert!(
            wrapper.contains(&format!("invokeCommand<unknown>('{command}'")),
            "the UI wrapper must be the single door for {command}"
        );
    }

    let view = include_str!("../../ui/src/views/MetadataView.vue");
    assert!(
        view.contains("@/api/metadataReviews"),
        "the metadata view must consume the API wrapper"
    );
    assert!(
        !view.contains("invokeCommand") && !view.contains("@tauri-apps/api/core"),
        "the metadata view must not invoke Rust directly"
    );
}

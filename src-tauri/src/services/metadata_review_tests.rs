//! Revisión de metadatos por conjuntos (80a, #435) contra el esquema real:
//! todas las migraciones sobre `:memory:` y, para el upgrade, el migrador
//! truncado en 0125 con un catálogo ya escrito antes de aplicar 0126.

use std::borrow::Cow;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::*;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn pool_through(max_version: Option<i64>) -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("foreign keys");
    let migrator = Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| max_version.is_none_or(|max| m.version <= max))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    migrator.run(&pool).await.expect("migraciones reales");
    pool
}

async fn migrated_pool() -> Pool<Sqlite> {
    pool_through(None).await
}

async fn service_id(pool: &Pool<Sqlite>, name: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("servicio sembrado")
}

async fn seed_account(pool: &Pool<Sqlite>, service: &str, label: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         SELECT id, ?, ? FROM services WHERE name = ? RETURNING id",
    )
    .bind(label)
    .bind(format!("{label}@example.test"))
    .bind(service)
    .fetch_one(pool)
    .await
    .expect("cuenta")
}

/// Pista con álbum, artista, fuente y descarga: todo lo que marcar o
/// resolver nunca debe tocar.
async fn seed_track(pool: &Pool<Sqlite>, label: &str) -> i64 {
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, release_date) VALUES (?, '1999-01-01') RETURNING id",
    )
    .bind(format!("{label} album"))
    .fetch_one(pool)
    .await
    .expect("álbum");
    let artist_id: i64 = sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(format!("{label} artist"))
        .fetch_one(pool)
        .await
        .expect("artista");
    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title, album_id) VALUES (?, ?) RETURNING id")
            .bind(label)
            .bind(album_id)
            .fetch_one(pool)
            .await
            .expect("track");
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .expect("track_artists");
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id)
         SELECT ?, id, ? FROM services WHERE name = 'deezer'",
    )
    .bind(track_id)
    .bind(format!("dz-{label}"))
    .execute(pool)
    .await
    .expect("fuente");
    sqlx::query("INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'FLAC')")
        .bind(track_id)
        .bind(format!("/fixtures/{label}.flac"))
        .execute(pool)
        .await
        .expect("descarga");
    track_id
}

/// Foto del catálogo y del audio: lo que abrir y resolver deben dejar igual.
async fn catalog_snapshot(pool: &Pool<Sqlite>) -> Vec<String> {
    let queries = [
        "SELECT json_group_array(json_object('id', id, 'title', title, 'album_id', album_id, 'isrc', isrc)) FROM (SELECT * FROM tracks ORDER BY id)",
        "SELECT json_group_array(json_object('id', id, 'title', title, 'release_date', release_date)) FROM (SELECT * FROM albums ORDER BY id)",
        "SELECT json_group_array(json_object('id', id, 'name', name)) FROM (SELECT * FROM artists ORDER BY id)",
        "SELECT json_group_array(json_object('track_id', track_id, 'artist_id', artist_id, 'role', role)) FROM (SELECT * FROM track_artists ORDER BY track_id, artist_id)",
        "SELECT json_group_array(json_object('id', id, 'track_id', track_id, 'service_track_id', service_track_id)) FROM (SELECT * FROM track_sources ORDER BY id)",
        "SELECT json_group_array(json_object('id', id, 'track_id', track_id, 'file_path', file_path)) FROM (SELECT * FROM downloads ORDER BY id)",
    ];
    let mut snapshot = Vec::new();
    for query in queries {
        let rows: String = sqlx::query_scalar(query)
            .fetch_one(pool)
            .await
            .expect("foto del catálogo");
        snapshot.push(rows);
    }
    snapshot
}

fn conflict(
    track_id: i64,
    field: MetadataField,
    service_id: i64,
    account_id: Option<i64>,
    local: &str,
    provider: &str,
) -> MetadataConflict {
    MetadataConflict {
        track_id,
        field,
        service_id,
        account_id,
        service_track_id: format!("item-{track_id}"),
        local_value: local.to_string(),
        provider_value: provider.to_string(),
    }
}

async fn open(pool: &Pool<Sqlite>, conflicts: &[MetadataConflict]) -> OpenOutcome {
    let mut conn = pool.acquire().await.expect("conexión");
    open_reviews(&mut conn, conflicts).await.expect("abrir")
}

async fn resolve(
    pool: &Pool<Sqlite>,
    decisions: &[(i64, MetadataResolution)],
) -> Result<Vec<ResolvedReview>, String> {
    let mut conn = pool.acquire().await.expect("conexión");
    resolve_reviews(&mut conn, decisions).await
}

async fn review_count(pool: &Pool<Sqlite>) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM metadata_reviews")
        .fetch_one(pool)
        .await
        .expect("recuento")
}

#[tokio::test]
async fn upgrade_desde_0125_con_datos_crea_la_cola_vacia_sin_tocar_el_catalogo() {
    let pool = pool_through(Some(125)).await;
    let track_id = seed_track(&pool, "antes").await;
    seed_account(&pool, "deezer", "dz").await;
    let before = catalog_snapshot(&pool).await;

    MIGRATOR.run(&pool).await.expect("0126 sobre datos");

    assert_eq!(catalog_snapshot(&pool).await, before);
    assert_eq!(review_count(&pool).await, 0);
    let deezer = service_id(&pool, "deezer").await;
    let outcome = open(
        &pool,
        &[conflict(
            track_id,
            MetadataField::Year,
            deezer,
            None,
            "1999",
            "2001",
        )],
    )
    .await;
    assert_eq!(outcome.opened, 1);
}

#[tokio::test]
async fn resolver_cierra_con_el_valor_de_su_lado_y_una_decision_no_se_reabre_sola() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "decide").await;
    let deezer = service_id(&pool, "deezer").await;
    let artist = conflict(track_id, MetadataField::Artist, deezer, None, "A", "B");
    let year = conflict(track_id, MetadataField::Year, deezer, None, "1999", "2001");
    let album = conflict(track_id, MetadataField::Album, deezer, None, "X", "Y");
    open(&pool, &[artist.clone(), year.clone(), album.clone()]).await;
    let ids: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, field FROM metadata_reviews ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let id_of = |field: &str| ids.iter().find(|(_, f)| f == field).unwrap().0;

    let resolved = resolve(
        &pool,
        &[
            (id_of("artist"), MetadataResolution::KeepLocal),
            (id_of("year"), MetadataResolution::AcceptProvider),
            (id_of("album"), MetadataResolution::Dismiss),
        ],
    )
    .await
    .unwrap();
    let by_field = |field: &str| resolved.iter().find(|r| r.field == field).unwrap();
    assert_eq!(by_field("artist").status, "resolved_local");
    assert_eq!(by_field("artist").resolved_value.as_deref(), Some("A"));
    assert_eq!(by_field("year").status, "resolved_provider");
    assert_eq!(by_field("year").resolved_value.as_deref(), Some("2001"));
    assert_eq!(by_field("album").status, "dismissed");
    assert_eq!(by_field("album").resolved_value, None);

    let closed = list_reviews(&pool, ReviewStatusFilter::Closed, Some(track_id))
        .await
        .unwrap();
    assert_eq!(closed.len(), 3);
    assert!(closed.iter().all(|r| r.resolved_at.is_some()));
    assert!(list_reviews(&pool, ReviewStatusFilter::Pending, None)
        .await
        .unwrap()
        .is_empty());

    // La misma evidencia ya decidida no se reabre; la descartada sí, porque
    // volver a verla prueba que aplica; un valor nuevo del proveedor es
    // evidencia nueva.
    let outcome = open(&pool, &[artist.clone(), year.clone(), album.clone()]).await;
    assert_eq!(
        outcome,
        OpenOutcome {
            opened: 1,
            already_decided: 2,
            ..OpenOutcome::default()
        }
    );
    let newer = conflict(track_id, MetadataField::Artist, deezer, None, "A", "C");
    assert_eq!(open(&pool, &[newer]).await.opened, 1);
    let pending = list_reviews(&pool, ReviewStatusFilter::Pending, None)
        .await
        .unwrap();
    let mut fields: Vec<&str> = pending.iter().map(|r| r.field.as_str()).collect();
    fields.sort_unstable();
    assert_eq!(fields, vec!["album", "artist"]);
}

#[tokio::test]
async fn resolver_es_todo_o_nada() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "batch").await;
    let deezer = service_id(&pool, "deezer").await;
    open(
        &pool,
        &[
            conflict(track_id, MetadataField::Artist, deezer, None, "A", "B"),
            conflict(track_id, MetadataField::Year, deezer, None, "1999", "2001"),
        ],
    )
    .await;
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM metadata_reviews ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    let (open_id, closed_id) = (ids[0], ids[1]);
    resolve(&pool, &[(closed_id, MetadataResolution::Dismiss)])
        .await
        .unwrap();
    let before = catalog_snapshot(&pool).await;

    let error = resolve(
        &pool,
        &[
            (open_id, MetadataResolution::AcceptProvider),
            (closed_id, MetadataResolution::KeepLocal),
            (9_999, MetadataResolution::Dismiss),
        ],
    )
    .await
    .unwrap_err();
    assert!(error.contains("not found: 9999"), "{error}");
    assert!(
        error.contains(&format!("already closed: {closed_id}")),
        "{error}"
    );
    // El valor aceptado no se aplicó: la transacción revirtió con el lote.
    assert_eq!(catalog_snapshot(&pool).await, before);

    let repeated = resolve(
        &pool,
        &[
            (open_id, MetadataResolution::KeepLocal),
            (open_id, MetadataResolution::Dismiss),
        ],
    )
    .await
    .unwrap_err();
    assert!(repeated.contains("more than once"), "{repeated}");

    let still: Vec<String> = sqlx::query_scalar("SELECT status FROM metadata_reviews WHERE id = ?")
        .bind(open_id)
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(still, vec!["pending".to_string()]);
}

#[tokio::test]
async fn aceptar_el_proveedor_actualiza_el_catalogo_y_deja_rastro() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "apply").await;
    sqlx::query("UPDATE tracks SET release_year = 1990 WHERE id = ?")
        .bind(track_id)
        .execute(&pool)
        .await
        .unwrap();
    let deezer = service_id(&pool, "deezer").await;

    open(
        &pool,
        &[
            conflict(
                track_id,
                MetadataField::Artist,
                deezer,
                None,
                "apply artist",
                "Provider Artist",
            ),
            conflict(
                track_id,
                MetadataField::Album,
                deezer,
                None,
                "apply album",
                "Provider Album",
            ),
            conflict(track_id, MetadataField::Year, deezer, None, "1990", "2005"),
        ],
    )
    .await;
    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM metadata_reviews ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();

    let resolved = resolve(
        &pool,
        &ids.iter()
            .map(|id| (*id, MetadataResolution::AcceptProvider))
            .collect::<Vec<_>>(),
    )
    .await
    .unwrap();
    assert_eq!(resolved.len(), 3);
    assert!(resolved
        .iter()
        .all(|review| review.status == "resolved_provider"));

    let artist: String = sqlx::query_scalar(
        "SELECT a.name FROM track_artists ta \
         JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = ? AND COALESCE(ta.role, 'primary') = 'primary'",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(artist, "Provider Artist");

    let album: String = sqlx::query_scalar(
        "SELECT al.title FROM tracks t JOIN albums al ON al.id = t.album_id WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(album, "Provider Album");

    let year: i32 = sqlx::query_scalar("SELECT release_year FROM tracks WHERE id = ?")
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(year, 2005);

    // La fila conserva la evidencia congelada y el rastro de la decisión.
    let trace: Vec<(String, String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT field, local_value, provider_value, resolved_value, resolved_at \
         FROM metadata_reviews WHERE track_id = ? ORDER BY id",
    )
    .bind(track_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(trace.len(), 3);
    assert!(trace.iter().all(|row| row.4.is_some()));
    let provider_of = |field: &str| {
        trace
            .iter()
            .find(|row| row.0 == field)
            .map(|row| (row.2.clone(), row.3.clone()))
            .unwrap()
    };
    assert_eq!(
        provider_of("artist"),
        (
            "Provider Artist".to_string(),
            Some("Provider Artist".to_string())
        )
    );
    assert_eq!(
        provider_of("album"),
        (
            "Provider Album".to_string(),
            Some("Provider Album".to_string())
        )
    );
    assert_eq!(
        provider_of("year"),
        ("2005".to_string(), Some("2005".to_string()))
    );
    let pending = list_reviews(&pool, ReviewStatusFilter::Pending, Some(track_id))
        .await
        .unwrap();
    assert!(pending.is_empty());
}

#[tokio::test]
async fn plegar_una_pista_descarta_lo_abierto_y_conserva_las_decisiones() {
    let pool = migrated_pool().await;
    let imported = seed_track(&pool, "imported").await;
    let target = seed_track(&pool, "target").await;
    let deezer = service_id(&pool, "deezer").await;
    open(
        &pool,
        &[
            conflict(imported, MetadataField::Artist, deezer, None, "A", "B"),
            conflict(imported, MetadataField::Year, deezer, None, "1999", "2001"),
            conflict(target, MetadataField::Artist, deezer, None, "T", "B"),
        ],
    )
    .await;
    let decided: i64 =
        sqlx::query_scalar("SELECT id FROM metadata_reviews WHERE track_id = ? AND field = 'year'")
            .bind(imported)
            .fetch_one(&pool)
            .await
            .unwrap();
    resolve(&pool, &[(decided, MetadataResolution::KeepLocal)])
        .await
        .unwrap();

    let mut conn = pool.acquire().await.unwrap();
    fold_track(&mut conn, imported, target).await.unwrap();
    drop(conn);

    let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT track_id, field, local_value, status FROM metadata_reviews ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            (
                target,
                "artist".to_string(),
                "A".to_string(),
                "dismissed".to_string()
            ),
            (
                target,
                "year".to_string(),
                "1999".to_string(),
                "resolved_local".to_string()
            ),
            (
                target,
                "artist".to_string(),
                "T".to_string(),
                "pending".to_string()
            ),
        ]
    );
}

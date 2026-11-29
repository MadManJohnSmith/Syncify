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

#[test]
fn los_vocabularios_desconocidos_no_se_aceptan() {
    assert_eq!(MetadataField::parse("year").unwrap(), MetadataField::Year);
    assert!(MetadataField::parse("title").is_err());
    assert_eq!(
        MetadataResolution::parse("keep_local").unwrap(),
        MetadataResolution::KeepLocal
    );
    assert!(MetadataResolution::parse("resolved_local").is_err());
    assert_eq!(
        ReviewStatusFilter::parse("closed").unwrap(),
        ReviewStatusFilter::Closed
    );
    assert!(ReviewStatusFilter::parse("resolved").is_err());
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
async fn abrir_y_listar_devuelve_la_evidencia_de_los_dos_lados() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "one").await;
    let account_id = seed_account(&pool, "deezer", "dz main").await;
    let deezer = service_id(&pool, "deezer").await;

    let outcome = open(
        &pool,
        &[
            conflict(
                track_id,
                MetadataField::Artist,
                deezer,
                Some(account_id),
                "one artist",
                "One Artist feat. Two",
            ),
            conflict(
                track_id,
                MetadataField::Year,
                deezer,
                Some(account_id),
                "1999",
                "2004",
            ),
        ],
    )
    .await;
    assert_eq!(
        outcome,
        OpenOutcome {
            opened: 2,
            ..OpenOutcome::default()
        }
    );

    let pending = list_reviews(&pool, ReviewStatusFilter::Pending, None)
        .await
        .unwrap();
    assert_eq!(pending.len(), 2);
    let artist = pending.iter().find(|r| r.field == "artist").unwrap();
    assert_eq!(artist.track_id, track_id);
    assert_eq!(artist.local_value, "one artist");
    assert_eq!(artist.provider_value, "One Artist feat. Two");
    assert_eq!(artist.service_name, "deezer");
    assert_eq!(artist.account_id, Some(account_id));
    assert_eq!(artist.account_name.as_deref(), Some("dz main"));
    assert_eq!(artist.service_track_id, format!("item-{track_id}"));
    assert_eq!(artist.status, "pending");
    assert_eq!(artist.resolved_value, None);
    assert_eq!(artist.resolved_at, None);
}

#[tokio::test]
async fn un_hueco_o_valores_iguales_rechazan_el_lote_sin_abrir_nada() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "gap").await;
    let deezer = service_id(&pool, "deezer").await;
    let valid = conflict(track_id, MetadataField::Year, deezer, None, "1999", "2001");
    let mut conn = pool.acquire().await.unwrap();

    for invalid in [
        conflict(track_id, MetadataField::Album, deezer, None, "  ", "Album"),
        conflict(track_id, MetadataField::Album, deezer, None, "Album", ""),
        conflict(track_id, MetadataField::Album, deezer, None, "Same", "Same"),
    ] {
        let error = open_reviews(&mut conn, &[valid.clone(), invalid])
            .await
            .unwrap_err();
        assert!(error.contains("field album"), "{error}");
    }
    let mut blank_item = valid.clone();
    blank_item.service_track_id = " ".to_string();
    assert!(open_reviews(&mut conn, &[blank_item]).await.is_err());
    drop(conn);

    assert_eq!(review_count(&pool).await, 0);
}

#[tokio::test]
async fn reabrir_la_misma_contradiccion_es_idempotente_y_refresca_la_evidencia() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "again").await;
    let deezer = service_id(&pool, "deezer").await;
    let first = conflict(
        track_id,
        MetadataField::Album,
        deezer,
        None,
        "Local",
        "Remote",
    );

    assert_eq!(open(&pool, std::slice::from_ref(&first)).await.opened, 1);
    let again = open(&pool, std::slice::from_ref(&first)).await;
    assert_eq!(
        again,
        OpenOutcome {
            unchanged: 1,
            ..OpenOutcome::default()
        }
    );

    let changed = conflict(
        track_id,
        MetadataField::Album,
        deezer,
        None,
        "Local",
        "Remote (Deluxe)",
    );
    let refreshed = open(&pool, &[changed]).await;
    assert_eq!(refreshed.refreshed, 1);

    let rows = list_reviews(&pool, ReviewStatusFilter::All, None)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].provider_value, "Remote (Deluxe)");

    // Otro servicio que contradice el mismo campo es otra revisión.
    let qobuz = service_id(&pool, "qobuz").await;
    let other = open(
        &pool,
        &[conflict(
            track_id,
            MetadataField::Album,
            qobuz,
            None,
            "Local",
            "Remote",
        )],
    )
    .await;
    assert_eq!(other.opened, 1);
    assert_eq!(review_count(&pool).await, 2);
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
async fn abrir_y_decidir_sin_aceptar_no_tocan_catalogo_ni_audio() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "intact").await;
    let other_track = seed_track(&pool, "neighbour").await;
    let deezer = service_id(&pool, "deezer").await;
    let before = catalog_snapshot(&pool).await;

    open(
        &pool,
        &[
            conflict(
                track_id,
                MetadataField::Artist,
                deezer,
                None,
                "intact artist",
                "Other",
            ),
            conflict(
                track_id,
                MetadataField::Album,
                deezer,
                None,
                "intact album",
                "Other album",
            ),
            conflict(
                other_track,
                MetadataField::Year,
                deezer,
                None,
                "1999",
                "2020",
            ),
        ],
    )
    .await;
    assert_eq!(catalog_snapshot(&pool).await, before);

    let ids: Vec<i64> = sqlx::query_scalar("SELECT id FROM metadata_reviews ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    // Conservar lo local o descartar la evidencia no reescribe el catálogo.
    resolve(
        &pool,
        &[
            (ids[1], MetadataResolution::KeepLocal),
            (ids[2], MetadataResolution::Dismiss),
        ],
    )
    .await
    .unwrap();
    assert_eq!(catalog_snapshot(&pool).await, before);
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
async fn el_esquema_exige_evidencia_y_cierre_coherentes() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "schema").await;
    let deezer = service_id(&pool, "deezer").await;
    let insert = |field: &'static str,
                  local: &'static str,
                  provider: &'static str,
                  status: &'static str,
                  resolved_value: Option<&'static str>,
                  resolved_at: Option<&'static str>| {
        sqlx::query(
            "INSERT INTO metadata_reviews
                 (track_id, field, service_id, service_track_id, local_value, provider_value,
                  status, resolved_value, resolved_at)
             VALUES (?, ?, ?, 'item', ?, ?, ?, ?, ?)",
        )
        .bind(track_id)
        .bind(field)
        .bind(deezer)
        .bind(local)
        .bind(provider)
        .bind(status)
        .bind(resolved_value)
        .bind(resolved_at)
        .execute(&pool)
    };

    assert!(insert("title", "a", "b", "pending", None, None)
        .await
        .is_err());
    assert!(insert("year", "1999", "1999", "pending", None, None)
        .await
        .is_err());
    assert!(insert("year", "", "1999", "pending", None, None)
        .await
        .is_err());
    assert!(
        insert("year", "1999", "2001", "resolved_local", Some("1999"), None)
            .await
            .is_err()
    );
    assert!(insert(
        "year",
        "1999",
        "2001",
        "resolved_local",
        Some("2001"),
        Some("2026-01-01")
    )
    .await
    .is_err());
    assert!(insert(
        "year",
        "1999",
        "2001",
        "dismissed",
        Some("1999"),
        Some("2026-01-01")
    )
    .await
    .is_err());
    assert!(
        insert("year", "1999", "2001", "pending", None, Some("2026-01-01"))
            .await
            .is_err()
    );

    insert("year", "1999", "2001", "pending", None, None)
        .await
        .expect("pending válida");
    assert!(
        insert("year", "1999", "2002", "pending", None, None)
            .await
            .is_err(),
        "como mucho una pending por (pista, campo, servicio)"
    );
    insert(
        "year",
        "1999",
        "2001",
        "resolved_provider",
        Some("2001"),
        Some("2026-01-01"),
    )
    .await
    .expect("las cerradas no cuentan para la unicidad");
}

#[tokio::test]
async fn borrar_la_cuenta_conserva_la_decision_y_borrar_la_pista_la_retira() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "fk").await;
    let account_id = seed_account(&pool, "deezer", "gone").await;
    let deezer = service_id(&pool, "deezer").await;
    open(
        &pool,
        &[conflict(
            track_id,
            MetadataField::Year,
            deezer,
            Some(account_id),
            "1999",
            "2001",
        )],
    )
    .await;

    sqlx::query("DELETE FROM accounts WHERE id = ?")
        .bind(account_id)
        .execute(&pool)
        .await
        .unwrap();
    let rows = list_reviews(&pool, ReviewStatusFilter::All, None)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].account_id, None);

    sqlx::query("DELETE FROM downloads WHERE track_id = ?")
        .bind(track_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM tracks WHERE id = ?")
        .bind(track_id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(review_count(&pool).await, 0);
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

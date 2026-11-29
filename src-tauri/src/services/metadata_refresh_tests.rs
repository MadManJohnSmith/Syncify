//! Relleno de huecos y contradicciones (80b, #436) contra el esquema real:
//! todas las migraciones sobre `:memory:`.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use crate::services::metadata_review::{list_reviews, OpenOutcome, ReviewStatusFilter};

use super::*;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn migrated_pool() -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("foreign keys");
    MIGRATOR.run(&pool).await.expect("migraciones reales");
    pool
}

async fn service_id(pool: &Pool<Sqlite>, name: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("servicio sembrado")
}

/// Pista con los campos materiales en el estado que pide cada prueba. Un
/// `None` deja el hueco tal cual (álbum nulo, sin artista primario, año nulo).
async fn seed_track(
    pool: &Pool<Sqlite>,
    label: &str,
    artist: Option<&str>,
    album: Option<&str>,
    year: Option<i32>,
) -> i64 {
    let album_id: Option<i64> = match album {
        Some(title) => Some(
            sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
                .bind(title)
                .fetch_one(pool)
                .await
                .expect("álbum"),
        ),
        None => None,
    };
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, release_year) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(label)
    .bind(album_id)
    .bind(year)
    .fetch_one(pool)
    .await
    .expect("track");
    if let Some(name) = artist {
        let artist_id: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
                .bind(name)
                .fetch_one(pool)
                .await
                .expect("artista");
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(track_id)
        .bind(artist_id)
        .execute(pool)
        .await
        .expect("track_artists");
    }
    track_id
}

async fn key(pool: &Pool<Sqlite>, track_id: i64) -> ProviderTrackKey {
    ProviderTrackKey {
        track_id,
        service_id: service_id(pool, "deezer").await,
        account_id: None,
        service_track_id: format!("dz-{track_id}"),
    }
}

fn provider(artist: &str, album: &str, year: i32) -> ProviderMetadata {
    ProviderMetadata {
        artist: Some(artist.to_string()),
        album: Some(album.to_string()),
        year: Some(year),
    }
}

async fn refresh(
    pool: &Pool<Sqlite>,
    key: &ProviderTrackKey,
    provider: &ProviderMetadata,
) -> Result<RefreshOutcome, String> {
    let mut conn = pool.acquire().await.expect("conexión");
    refresh_track(&mut conn, key, provider).await
}

async fn local_artist(pool: &Pool<Sqlite>, track_id: i64) -> Option<String> {
    sqlx::query_scalar(
        "SELECT a.name FROM track_artists ta \
         JOIN artists a ON a.id = ta.artist_id \
         WHERE ta.track_id = ? AND COALESCE(ta.role, 'primary') = 'primary' \
         ORDER BY a.id LIMIT 1",
    )
    .bind(track_id)
    .fetch_optional(pool)
    .await
    .expect("artista local")
}

async fn local_album(pool: &Pool<Sqlite>, track_id: i64) -> Option<String> {
    sqlx::query_scalar(
        "SELECT al.title FROM tracks t \
         LEFT JOIN albums al ON al.id = t.album_id \
         WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_one(pool)
    .await
    .expect("álbum local")
}

async fn local_year(pool: &Pool<Sqlite>, track_id: i64) -> Option<i32> {
    sqlx::query_scalar("SELECT release_year FROM tracks WHERE id = ?")
        .bind(track_id)
        .fetch_one(pool)
        .await
        .expect("año local")
}

fn plan_key() -> ProviderTrackKey {
    ProviderTrackKey {
        track_id: 7,
        service_id: 2,
        account_id: Some(3),
        service_track_id: "dz-7".to_string(),
    }
}

#[test]
fn el_plan_rellena_huecos_y_no_pisa_lo_que_ya_tiene_valor() {
    let key = plan_key();
    let plan = plan_refresh(&key, &LocalMetadata::default(), &provider("A", "B", 2001));
    assert_eq!(
        plan.fills,
        vec![
            MetadataFill {
                field: MetadataField::Artist,
                value: "A".to_string(),
            },
            MetadataFill {
                field: MetadataField::Album,
                value: "B".to_string(),
            },
            MetadataFill {
                field: MetadataField::Year,
                value: "2001".to_string(),
            },
        ]
    );
    assert!(plan.conflicts.is_empty());

    let local = LocalMetadata {
        artist: Some("A".to_string()),
        album: Some("B".to_string()),
        year: Some(2001),
    };
    let plan = plan_refresh(&key, &local, &provider("A", "B", 2001));
    assert!(plan.fills.is_empty());
    assert!(plan.conflicts.is_empty());
    assert_eq!(
        plan.unchanged,
        vec![
            MetadataField::Artist,
            MetadataField::Album,
            MetadataField::Year
        ]
    );

    let plan = plan_refresh(&key, &local, &provider("C", "D", 2004));
    assert_eq!(plan.conflicts.len(), 3);
    let artist = plan
        .conflicts
        .iter()
        .find(|conflict| conflict.field == MetadataField::Artist)
        .expect("conflicto de artista");
    assert_eq!(artist.track_id, 7);
    assert_eq!(artist.service_id, 2);
    assert_eq!(artist.account_id, Some(3));
    assert_eq!(artist.service_track_id, "dz-7");
    assert_eq!(artist.local_value, "A");
    assert_eq!(artist.provider_value, "C");
}

#[test]
fn la_comparacion_ignora_mayusculas_y_espacios() {
    let key = plan_key();
    let local = LocalMetadata {
        artist: Some("  Daft   Punk ".to_string()),
        album: Some("Discovery".to_string()),
        year: Some(2001),
    };
    let provider = ProviderMetadata {
        artist: Some("daft punk".to_string()),
        album: Some(" discovery ".to_string()),
        year: Some(2001),
    };
    let plan = plan_refresh(&key, &local, &provider);
    assert!(plan.fills.is_empty());
    assert!(plan.conflicts.is_empty());
    assert_eq!(
        plan.unchanged,
        vec![
            MetadataField::Artist,
            MetadataField::Album,
            MetadataField::Year
        ]
    );
}

#[test]
fn un_proveedor_sin_valor_no_rellena_ni_abre_conflicto() {
    let key = plan_key();
    let provider = ProviderMetadata {
        artist: Some("  ".to_string()),
        album: None,
        year: Some(0),
    };
    let plan = plan_refresh(&key, &LocalMetadata::default(), &provider);
    assert!(plan.fills.is_empty());
    assert!(plan.conflicts.is_empty());
    assert_eq!(
        plan.absent,
        vec![
            MetadataField::Artist,
            MetadataField::Album,
            MetadataField::Year
        ]
    );
}

#[test]
fn un_valor_local_en_blanco_tambien_es_un_hueco() {
    let key = plan_key();
    let local = LocalMetadata {
        artist: Some("  ".to_string()),
        album: Some(String::new()),
        year: None,
    };
    let plan = plan_refresh(&key, &local, &provider("A", "B", 2001));
    assert_eq!(
        plan.fills,
        vec![
            MetadataFill {
                field: MetadataField::Artist,
                value: "A".to_string(),
            },
            MetadataFill {
                field: MetadataField::Album,
                value: "B".to_string(),
            },
            MetadataFill {
                field: MetadataField::Year,
                value: "2001".to_string(),
            },
        ]
    );
    assert!(plan.conflicts.is_empty());
}

#[tokio::test]
async fn un_hueco_se_rellena_con_el_proveedor() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "gap", None, None, None).await;
    let key = key(&pool, track_id).await;

    let outcome = refresh(
        &pool,
        &key,
        &provider("Provider Artist", "Provider Album", 2001),
    )
    .await
    .expect("refresco");

    assert_eq!(
        outcome.filled,
        vec![
            MetadataFill {
                field: MetadataField::Artist,
                value: "Provider Artist".to_string(),
            },
            MetadataFill {
                field: MetadataField::Album,
                value: "Provider Album".to_string(),
            },
            MetadataFill {
                field: MetadataField::Year,
                value: "2001".to_string(),
            },
        ]
    );
    assert_eq!(outcome.reviews, OpenOutcome::default());
    assert_eq!(
        local_artist(&pool, track_id).await.as_deref(),
        Some("Provider Artist")
    );
    assert_eq!(
        local_album(&pool, track_id).await.as_deref(),
        Some("Provider Album")
    );
    assert_eq!(local_year(&pool, track_id).await, Some(2001));
    assert!(
        list_reviews(&pool, ReviewStatusFilter::Pending, Some(track_id))
            .await
            .expect("revisiones")
            .is_empty()
    );
}

#[tokio::test]
async fn un_valor_no_nulo_no_se_sobrescribe_y_la_contradiccion_queda_en_revision() {
    let pool = migrated_pool().await;
    let track_id = seed_track(
        &pool,
        "held",
        Some("Local Artist"),
        Some("Local Album"),
        Some(1999),
    )
    .await;
    let key = key(&pool, track_id).await;

    let outcome = refresh(
        &pool,
        &key,
        &provider("Provider Artist", "Provider Album", 2001),
    )
    .await
    .expect("refresco");

    assert!(outcome.filled.is_empty());
    assert_eq!(
        outcome.reviews,
        OpenOutcome {
            opened: 3,
            ..OpenOutcome::default()
        }
    );
    assert_eq!(
        local_artist(&pool, track_id).await.as_deref(),
        Some("Local Artist")
    );
    assert_eq!(
        local_album(&pool, track_id).await.as_deref(),
        Some("Local Album")
    );
    assert_eq!(local_year(&pool, track_id).await, Some(1999));

    let reviews = list_reviews(&pool, ReviewStatusFilter::Pending, Some(track_id))
        .await
        .expect("revisiones");
    assert_eq!(reviews.len(), 3);
    let by_field = |field: &str| {
        reviews
            .iter()
            .find(|review| review.field == field)
            .expect("revisión del campo")
    };
    let artist = by_field("artist");
    assert_eq!(artist.local_value, "Local Artist");
    assert_eq!(artist.provider_value, "Provider Artist");
    let album = by_field("album");
    assert_eq!(album.local_value, "Local Album");
    assert_eq!(album.provider_value, "Provider Album");
    let year = by_field("year");
    assert_eq!(year.local_value, "1999");
    assert_eq!(year.provider_value, "2001");
}

#[tokio::test]
async fn rellena_el_hueco_y_manda_la_contradiccion_a_revision_en_la_misma_pista() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "mixed", Some("Local Artist"), None, None).await;
    let key = key(&pool, track_id).await;

    let outcome = refresh(
        &pool,
        &key,
        &provider("Provider Artist", "Provider Album", 2001),
    )
    .await
    .expect("refresco");

    assert_eq!(
        outcome.filled,
        vec![
            MetadataFill {
                field: MetadataField::Album,
                value: "Provider Album".to_string(),
            },
            MetadataFill {
                field: MetadataField::Year,
                value: "2001".to_string(),
            },
        ]
    );
    assert_eq!(
        outcome.reviews,
        OpenOutcome {
            opened: 1,
            ..OpenOutcome::default()
        }
    );
    assert_eq!(
        local_artist(&pool, track_id).await.as_deref(),
        Some("Local Artist")
    );
    assert_eq!(
        local_album(&pool, track_id).await.as_deref(),
        Some("Provider Album")
    );
    assert_eq!(local_year(&pool, track_id).await, Some(2001));

    let pending = list_reviews(&pool, ReviewStatusFilter::Pending, Some(track_id))
        .await
        .expect("revisiones");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].field, "artist");
    assert_eq!(pending[0].local_value, "Local Artist");
    assert_eq!(pending[0].provider_value, "Provider Artist");
}

#[tokio::test]
async fn repetir_el_refresco_no_duplica_revisiones_ni_pisa_lo_rellenado() {
    let pool = migrated_pool().await;
    let track_id = seed_track(
        &pool,
        "again",
        Some("Local Artist"),
        Some("Local Album"),
        Some(1999),
    )
    .await;
    let key = key(&pool, track_id).await;

    let first = refresh(
        &pool,
        &key,
        &provider("Provider Artist", "Provider Album", 2001),
    )
    .await
    .expect("primer refresco");
    assert_eq!(first.reviews.opened, 3);

    let second = refresh(
        &pool,
        &key,
        &provider("Provider Artist", "Provider Album", 2001),
    )
    .await
    .expect("segundo refresco");
    assert!(second.filled.is_empty());
    assert_eq!(second.reviews.unchanged, 3);
    assert_eq!(
        list_reviews(&pool, ReviewStatusFilter::All, Some(track_id))
            .await
            .expect("revisiones")
            .len(),
        3
    );
    assert_eq!(
        local_artist(&pool, track_id).await.as_deref(),
        Some("Local Artist")
    );
}

#[tokio::test]
async fn si_abrir_la_revision_falla_no_queda_ningun_relleno() {
    let pool = migrated_pool().await;
    let track_id = seed_track(&pool, "atomic", None, Some("Local Album"), None).await;
    let mut key = key(&pool, track_id).await;
    key.service_track_id = "  ".to_string();

    let error = refresh(
        &pool,
        &key,
        &provider("Provider Artist", "Provider Album", 2001),
    )
    .await
    .expect_err("el ítem sin id no puede abrir revisión");
    assert!(error.contains("provider item id"), "{error}");

    assert_eq!(local_artist(&pool, track_id).await, None);
    assert_eq!(local_year(&pool, track_id).await, None);
    assert_eq!(
        local_album(&pool, track_id).await.as_deref(),
        Some("Local Album")
    );
}

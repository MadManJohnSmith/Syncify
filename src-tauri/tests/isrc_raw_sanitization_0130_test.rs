//! Issue #417: upgrade real del saneo de ISRCs crudos persistidos (migración 0130).
//!
//! Molde de `library_fts_migration_upgrade_test` (#99) y mina de AGENTS: una BD
//! `:memory:` recién migrada no demuestra que el upgrade funcione. El fixture
//! ejecuta los ficheros REALES de migración 0001–0129, siembra las formas crudas
//! que dejaban las rutas de proveedor antes de #382 y después aplica 0130.
//!
//! La forma canónica se contrasta contra `track_identity::normalize_isrc`, el
//! normalizador único que fijó #382, para que la migración no sea una segunda
//! definición divergente.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};
use syncify_tauri_lib::services::track_identity::normalize_isrc;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

const NEW_VERSION: i64 = 130;

/// Aplica las migraciones reales hasta `max_version` (incluida), en orden.
async fn apply_migrations_through(pool: &Pool<Sqlite>, max_version: i64) {
    for migration in MIGRATOR.iter().filter(|m| m.version <= max_version) {
        sqlx::raw_sql(&migration.sql)
            .execute(pool)
            .await
            .unwrap_or_else(|e| panic!("migración {} falló: {}", migration.version, e));
    }
}

async fn seed_legacy_isrcs(pool: &Pool<Sqlite>) {
    // Tracks: canónico con gemelo crudo (gana el canónico), dos crudos sin
    // más evidencia (gana el id menor), tabuladores, vacío y NULL.
    sqlx::query(
        "INSERT INTO tracks (id, title, isrc) VALUES \
         (10, 'Canonical', 'USS1Z2400001'), \
         (11, 'Lower and spaced', ' us-s1z-24-00001 '), \
         (20, 'Raw A', 'GB-AAA-24-00004'), \
         (21, 'Raw B', 'gb aaa 24 00004'), \
         (30, 'Raw but lower id', 'US-RAW-24-00005'), \
         (31, 'Already canonical', 'USRAW2400005'), \
         (40, 'Tabbed', 'us\ts1z\t24\t00003'), \
         (41, 'Only separators', '---'), \
         (42, 'No ISRC', NULL)",
    )
    .execute(pool)
    .await
    .expect("siembra de tracks");

    // La evidencia de descarga desempata dos formas crudas del mismo código:
    // la 51 gana a la 50 aunque tenga id mayor.
    sqlx::query("INSERT INTO tracks (id, title, isrc) VALUES (50, 'Downloaded raw', 'GB-CCC-24-00006'), (51, 'Downloaded raw twin', 'GB CCC 24 00006')")
        .execute(pool)
        .await
        .expect("siembra del par con descarga");
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (51, '/tmp/fixture.flac')")
        .execute(pool)
        .await
        .expect("descarga de desempate");

    sqlx::query("INSERT INTO favorites (service_id, item_type, service_item_id, title, isrc) VALUES (1, 'track', 'fav-1', 'Fav', 'us-s1z-24-00009'), (1, 'track', 'fav-2', 'Empty', ' -- ')")
        .execute(pool)
        .await
        .expect("siembra de favorites");

    sqlx::query(
        "INSERT INTO download_queue (track_id, target_isrc) VALUES (10, 'gb aaa 24 00004')",
    )
    .execute(pool)
    .await
    .expect("siembra de download_queue");

    sqlx::query("INSERT INTO track_identity_reviews (service_id, service_track_id, reason, incoming_isrc) VALUES (1, 'review-417', 'fingerprint_multiple_candidates', 'us-s1z-24-00001')")
        .execute(pool)
        .await
        .expect("siembra de la revisión de identidad");
    sqlx::query("INSERT INTO track_identity_review_candidates (review_id, track_id, isrc) VALUES (1, 10, 'us s1z 24 00001')")
        .execute(pool)
        .await
        .expect("siembra del candidato de la revisión");

    // Caché MusicBrainz: dos claves que colisionan al normalizar (PK BINARY,
    // por eso conviven) y una clave que queda vacía. Gana la más reciente.
    sqlx::query("INSERT INTO mb_library_index (isrc, mbid, payload, updated_at) VALUES ('US-S1Z-24-00001', 'mbid-viejo', '{}', '2024-01-01 00:00:00'), ('USS1Z2400001', 'mbid-nuevo', '{}', '2024-02-01 00:00:00'), ('--', 'mbid-vacio', '{}', '2024-01-01 00:00:00')")
        .execute(pool)
        .await
        .expect("siembra de la caché MusicBrainz");
}

async fn isrcs(pool: &Pool<Sqlite>) -> Vec<(i64, Option<String>)> {
    sqlx::query_as("SELECT id, isrc FROM tracks ORDER BY id")
        .fetch_all(pool)
        .await
        .expect("lectura de ISRCs")
}

#[tokio::test]
async fn el_upgrade_a_0130_sanea_los_isrc_crudos_y_resuelve_colisiones() {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("FK activas");

    // 1. Base vigente: migraciones reales hasta 0129 (0130 aún no existe).
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    seed_legacy_isrcs(&pool).await;

    // 2. El upgrade: el fichero real de la migración nueva, sin editar las
    //    aplicadas ni reutilizar números.
    let new_migration = MIGRATOR
        .iter()
        .find(|m| m.version == NEW_VERSION)
        .expect("la migración 0130 está en el árbol");
    assert_eq!(
        new_migration.description, "isrc raw sanitization",
        "el número 0130 es nuevo y describe el saneo de ISRCs crudos"
    );
    sqlx::raw_sql(&new_migration.sql)
        .execute(&pool)
        .await
        .expect("el upgrade a 0130 aplica sobre la base 0129");

    // 3. Forma canónica: el mismo resultado que el normalizador único de #382.
    for (raw, expected_id) in [
        ("us-s1z-24-00001 ", 10),
        ("GB-AAA-24-00004", 20),
        ("GB CCC 24 00006", 51),
        ("US-RAW-24-00005", 31),
        ("us\ts1z\t24\t00003", 40),
    ] {
        let normalized: Option<String> = sqlx::query_scalar("SELECT isrc FROM tracks WHERE id = ?")
            .bind(expected_id)
            .fetch_one(&pool)
            .await
            .expect("ISRC del ganador");
        assert_eq!(
            normalized.as_deref(),
            Some(normalize_isrc(raw).as_str()),
            "el track {expected_id} guarda la forma canónica de {raw:?}"
        );
    }

    // 4. Colisiones deterministas: gana la forma ya canónica; las perdedoras
    //    conservan la pista con ISRC NULL (no se borra ni se fusiona nada) y
    //    el par sin forma canónica se desempata por descargas.
    assert_eq!(
        isrcs(&pool).await,
        vec![
            (10, Some("USS1Z2400001".into())),
            (11, None),
            (20, Some("GBAAA2400004".into())),
            (21, None),
            (30, None),
            (31, Some("USRAW2400005".into())),
            (40, Some("USS1Z2400003".into())),
            (41, None),
            (42, None),
            (50, None),
            (51, Some("GBCCC2400006".into())),
        ]
    );

    // 5. El índice único NOCASE de 0064 sigue existiendo y no admite ni la
    //    forma exacta ni otra grafía del mismo código.
    let index: Option<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' AND name = 'idx_tracks_isrc_unique'",
    )
    .fetch_optional(&pool)
    .await
    .expect("búsqueda del índice");
    assert_eq!(index.as_deref(), Some("idx_tracks_isrc_unique"));
    for duplicate in ["USS1Z2400001", "uss1z2400001"] {
        let failure = sqlx::query("INSERT INTO tracks (title, isrc) VALUES ('Duplicado', ?)")
            .bind(duplicate)
            .execute(&pool)
            .await;
        assert!(
            failure.is_err(),
            "el índice NOCASE rechaza la forma duplicada {duplicate:?}"
        );
    }

    // 6. Copias heredadas: favorites, cola de descargas y revisiones de
    //    identidad quedan con la misma forma canónica. Los vacíos pasan a NULL.
    let favorite: Option<String> =
        sqlx::query_scalar("SELECT isrc FROM favorites WHERE service_item_id = 'fav-1'")
            .fetch_one(&pool)
            .await
            .expect("favorito normalizado");
    assert_eq!(favorite.as_deref(), Some("USS1Z2400009"));
    let empty_favorite: Option<String> =
        sqlx::query_scalar("SELECT isrc FROM favorites WHERE service_item_id = 'fav-2'")
            .fetch_one(&pool)
            .await
            .expect("favorito vacío");
    assert_eq!(empty_favorite, None);

    let queued: Option<String> =
        sqlx::query_scalar("SELECT target_isrc FROM download_queue WHERE track_id = 10")
            .fetch_one(&pool)
            .await
            .expect("cola normalizada");
    assert_eq!(queued.as_deref(), Some("GBAAA2400004"));

    let incoming: Option<String> = sqlx::query_scalar(
        "SELECT incoming_isrc FROM track_identity_reviews WHERE service_track_id = 'review-417'",
    )
    .fetch_one(&pool)
    .await
    .expect("revisión normalizada");
    assert_eq!(incoming.as_deref(), Some("USS1Z2400001"));
    let candidate: Option<String> =
        sqlx::query_scalar("SELECT isrc FROM track_identity_review_candidates WHERE review_id = 1")
            .fetch_one(&pool)
            .await
            .expect("candidato normalizado");
    assert_eq!(candidate.as_deref(), Some("USS1Z2400001"));

    // 7. Caché MusicBrainz: una sola clave canónica, la entrada más reciente,
    //    y la clave vacía eliminada.
    let index_rows: Vec<(String, String)> =
        sqlx::query_as("SELECT isrc, mbid FROM mb_library_index ORDER BY isrc")
            .fetch_all(&pool)
            .await
            .expect("caché MusicBrainz");
    assert_eq!(
        index_rows,
        vec![("USS1Z2400001".to_string(), "mbid-nuevo".to_string())]
    );

    // 8. El índice FTS de 0107 refresca el ISRC de cada pista tocada: no queda
    //    ninguna grafía cruda en `library_fts`.
    let fts: Vec<(i64, String)> = sqlx::query_as(
        "SELECT rowid, isrc FROM library_fts WHERE rowid IN (10, 11, 20, 21, 31, 40) ORDER BY rowid",
    )
    .fetch_all(&pool)
    .await
    .expect("ISRCs del índice FTS");
    assert_eq!(
        fts,
        vec![
            (10, "USS1Z2400001".to_string()),
            (11, String::new()),
            (20, "GBAAA2400004".to_string()),
            (21, String::new()),
            (31, "USRAW2400005".to_string()),
            (40, "USS1Z2400003".to_string()),
        ]
    );

    // 9. Re-aplicar el fichero es no-op (BD ya saneada).
    sqlx::raw_sql(&new_migration.sql)
        .execute(&pool)
        .await
        .expect("0130 es idempotente sobre una BD ya saneada");
    let (tracks, favorites, index_rows): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM tracks), (SELECT COUNT(*) FROM favorites), (SELECT COUNT(*) FROM mb_library_index)",
    )
    .fetch_one(&pool)
    .await
    .expect("recuentos tras re-aplicar");
    assert_eq!((tracks, favorites, index_rows), (11, 2, 1));

    let integrity: (String,) = sqlx::query_as("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .expect("integrity_check");
    assert_eq!(integrity.0, "ok");
}

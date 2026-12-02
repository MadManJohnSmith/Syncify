//! Issue #505: upgrade real de la reparación de álbumes fundidos por título
//! (migración 0133).
//!
//! Molde de `isrc_raw_sanitization_0130_test` y mina de AGENTS: una BD
//! `:memory:` recién migrada no demuestra que el upgrade funcione. El fixture
//! ejecuta los ficheros REALES de migración 0001–0132, siembra las formas
//! mezcladas que dejaban las rutas anteriores a #488 y después aplica 0133.
//!
//! Cubre los tres casos del issue:
//!   A. fila de compilación que fundió dos «best of» del mismo título;
//!   B. favorito sin UPC que añadió el artista de otro homónimo;
//!   C. stub vacío duplicado del álbum importado del mismo artista y título.
//!
//! También deja una compilación genuina como control: sin posiciones de disco
//! repetidas no se toca.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

const NEW_VERSION: i64 = 133;

async fn apply_migrations_through(pool: &Pool<Sqlite>, max_version: i64) {
    for migration in MIGRATOR.iter().filter(|m| m.version <= max_version) {
        sqlx::raw_sql(&migration.sql)
            .execute(pool)
            .await
            .unwrap_or_else(|e| panic!("migración {} falló: {}", migration.version, e));
    }
}

/// Datos mínimos de los tres casos, con una compilación genuina de control.
const SEED: &str = r#"
INSERT INTO artists (id, name) VALUES
    (100, 'Artist A'),
    (101, 'Artist B'),
    (102, 'Various Artists'),
    (103, 'Artist C'),
    (104, 'Artist D'),
    (105, 'Artist E'),
    (106, 'Artist F'),
    (107, 'Artist G');

-- A. «The Best Of» de A y de B fundidos en una fila va: por el título.
INSERT INTO albums (id, title, is_compilation, upc) VALUES (1000, 'The Best Of', 1, 'UPC-FUSED');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (1000, 102, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number, duration_ms) VALUES
    (2001, 'A one', 1000, 1, 1, 1000),
    (2002, 'A two', 1000, 2, 1, 1000),
    (2003, 'B one', 1000, 1, 1, 1000),
    (2004, 'B two', 1000, 2, 1, 1000),
    (2005, 'G one', 1000, 1, 1, 1000),
    (2006, 'G two', 1000, 2, 1, 1000);
-- A (favorita): otra fila fundida, favorita, con los artistas mezclados.
INSERT INTO albums (id, title, is_compilation, is_favorite, favorite_at, upc)
    VALUES (1060, 'Singles', 1, 1, '2026-01-03 00:00:00', 'UPC-SINGLES');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (1060, 102, 1), (1060, 103, 0), (1060, 104, 0);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (2060, 'C single', 1060, 1, 1),
    (2061, 'D single', 1060, 1, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (2060, 103, 'primary'), (2061, 104, 'primary');
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (2001, 100, 'primary'), (2002, 100, 'primary'),
    (2003, 101, 'primary'), (2004, 101, 'primary'),
    (2005, 107, 'primary'), (2006, 107, 'primary');

-- A (reutilización): G ya tiene su «The Best Of» importado con pistas.
INSERT INTO albums (id, title, is_compilation) VALUES (1050, 'The Best Of', 0);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (1050, 107, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (2040, 'G one (importada)', 1050, 1, 1),
    (2041, 'G two (importada)', 1050, 2, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (2040, 107, 'primary'), (2041, 107, 'primary');
INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (2001, 1, 'sp-a1');
INSERT INTO downloads (track_id, file_path) VALUES (2001, '/tmp/fixture-a1.flac');

-- Control: compilación genuina con posiciones únicas; no debe partirse.
INSERT INTO albums (id, title, is_compilation) VALUES (1010, 'Greatest Hits', 1);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (1010, 102, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (2010, 'C', 1010, 1, 1),
    (2011, 'D', 1010, 2, 1),
    (2012, 'E', 1010, 3, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (2010, 103, 'primary'), (2011, 104, 'primary'), (2012, 105, 'primary');

-- B. El favorito sin UPC de D pegó D al «Facade» de C.
INSERT INTO albums (id, title, is_favorite, favorite_at)
    VALUES (1020, 'Facade', 1, '2026-01-01 00:00:00');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (1020, 103, 1), (1020, 104, 1);
INSERT INTO tracks (id, title, album_id) VALUES (2020, 'C song', 1020);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (2020, 103, 'primary');
INSERT INTO albums (id, title) VALUES (1021, 'Facade');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (1021, 104, 1);
INSERT INTO tracks (id, title, album_id) VALUES (2021, 'D song', 1021);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (2021, 104, 'primary');
INSERT INTO favorites (service_id, item_type, service_item_id, title, artist_name, album_name, upc)
    VALUES (1, 'album', 'sp-facade-d', 'Facade', 'Artist D', 'Facade', NULL);

-- C. Stub vacío del favorito de E, con UPC e id de Spotify, que duplica el
--    álbum importado de E.
INSERT INTO albums (id, title, is_stub, is_favorite, favorite_at, upc, spotify_id)
    VALUES (1030, 'Lithium', 1, 1, '2026-01-02 00:00:00', 'UPC-123', 'sp-stub-lithium');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (1030, 105, 1);
INSERT INTO albums (id, title, is_stub) VALUES (1031, 'Lithium', 0);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (1031, 105, 1);
INSERT INTO tracks (id, title, album_id) VALUES (2030, 'Lithium song', 1031);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (2030, 105, 'primary');
INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (2030, 3, 'td-lithium');
INSERT INTO downloads (track_id, file_path) VALUES (2030, '/tmp/fixture-lithium.flac');

-- Control: mismo título, otro artista; no se funde.
INSERT INTO albums (id, title, is_stub) VALUES (1040, 'Lithium', 1);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (1040, 106, 1);
"#;

async fn new_pool() -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("FK activas");
    pool
}

#[tokio::test]
async fn el_upgrade_a_0133_repara_los_tres_casos_sin_perder_pistas_ni_descargas() {
    let pool = new_pool().await;

    // 1. Base vigente: migraciones reales hasta 0132 (0133 aún no existe).
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED).execute(&pool).await.expect("siembra");

    let before: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM tracks),
                (SELECT COUNT(*) FROM track_sources),
                (SELECT COUNT(*) FROM downloads)",
    )
    .fetch_one(&pool)
    .await
    .expect("recuentos previos");

    // 2. El upgrade: el fichero real de la migración nueva.
    let new_migration = MIGRATOR
        .iter()
        .find(|m| m.version == NEW_VERSION)
        .expect("la migración 0133 está en el árbol");
    assert_eq!(
        new_migration.description, "repair merged albums",
        "el número 0133 es nuevo y describe la reparación de álbumes fundidos"
    );
    sqlx::raw_sql(&new_migration.sql)
        .execute(&pool)
        .await
        .expect("el upgrade a 0133 aplica sobre la base 0132");

    // A. La fila fundida desaparece y cada artista recupera su «best of».
    let fused: Option<i64> = sqlx::query_scalar("SELECT id FROM albums WHERE id = 1000")
        .fetch_optional(&pool)
        .await
        .expect("fila fundida");
    assert_eq!(
        fused, None,
        "la fila va: fundida se retira aunque tenga UPC (era de una sola edición)"
    );

    // Fundida y favorita: se conserva vacía, solo con Various Artists, para
    // que no salga como álbum vacío en la ficha de cada artista.
    let singles_links: Vec<i64> = sqlx::query_scalar(
        "SELECT artist_id FROM album_artists WHERE album_id = 1060 ORDER BY artist_id",
    )
    .fetch_all(&pool)
    .await
    .expect("enlaces de la favorita");
    assert_eq!(singles_links, vec![102], "solo queda Various Artists");
    let singles_tracks: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE album_id = 1060")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        singles_tracks, 0,
        "sus pistas pasaron a los álbumes de cada artista"
    );

    let per_artist: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT aa.artist_id, COUNT(t.id)
         FROM albums a
         JOIN album_artists aa ON aa.album_id = a.id
         LEFT JOIN tracks t ON t.album_id = a.id
         WHERE LOWER(a.title) = 'the best of'
           AND a.is_compilation = 0
         GROUP BY aa.artist_id
         ORDER BY aa.artist_id",
    )
    .fetch_all(&pool)
    .await
    .expect("álbumes por artista");
    assert_eq!(
        per_artist,
        vec![(100, 2), (101, 2), (107, 4)],
        "cada artista primario recupera su álbum y sus dos pistas"
    );

    let reused: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 2005")
        .fetch_one(&pool)
        .await
        .expect("pista de G");
    assert_eq!(
        reused, 1050,
        "si el artista ya tenía su álbum homónimo, se reutiliza en vez de duplicarlo"
    );

    let album_a: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 2001")
        .fetch_one(&pool)
        .await
        .expect("pista de A");
    let album_b: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 2003")
        .fetch_one(&pool)
        .await
        .expect("pista de B");
    assert_ne!(album_a, album_b, "las pistas de A y B ya no comparten fila");

    // Control: la compilación genuina conserva sus tres artistas en una fila.
    let genuine: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE album_id = 1010")
        .fetch_one(&pool)
        .await
        .expect("compilación genuina");
    assert_eq!(genuine, 3, "una compilación real no se parte");

    // B. El enlace sobrante de D desaparece y el favorito pasa a su álbum.
    let facade_c: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM album_artists WHERE album_id = 1020 AND artist_id = 103",
    )
    .fetch_one(&pool)
    .await
    .expect("enlace de C");
    let facade_d: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM album_artists WHERE album_id = 1020 AND artist_id = 104",
    )
    .fetch_one(&pool)
    .await
    .expect("enlace sobrante de D");
    assert_eq!((facade_c, facade_d), (1, 0), "solo queda el artista real");

    let (wrong_favorite, correct_favorite, favorite_at): (i64, i64, Option<String>) =
        sqlx::query_as(
            "SELECT (SELECT is_favorite FROM albums WHERE id = 1020),
                    (SELECT is_favorite FROM albums WHERE id = 1021),
                    (SELECT favorite_at FROM albums WHERE id = 1021)",
        )
        .fetch_one(&pool)
        .await
        .expect("favoritos");
    assert_eq!(wrong_favorite, 0, "el homónimo ajeno deja de ser favorito");
    assert_eq!(correct_favorite, 1, "el álbum correcto pasa a favorito");
    assert_eq!(
        favorite_at.as_deref(),
        Some("2026-01-01 00:00:00"),
        "se conserva la marca de tiempo del favorito"
    );

    // C. El stub vacío se funde en el álbum con pistas, con favorito y UPC.
    let stub: Option<i64> = sqlx::query_scalar("SELECT id FROM albums WHERE id = 1030")
        .fetch_optional(&pool)
        .await
        .expect("stub");
    assert_eq!(stub, None, "el stub vacío duplicado se retira");

    let (target_favorite, target_at, target_upc, target_spotify): (
        i64,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT is_favorite, favorite_at, upc, spotify_id FROM albums WHERE id = 1031",
    )
    .fetch_one(&pool)
    .await
    .expect("álbum importado");
    assert_eq!(target_favorite, 1, "el favorito del stub se conserva");
    assert_eq!(
        target_at.as_deref(),
        Some("2026-01-02 00:00:00"),
        "se conserva favorite_at"
    );
    assert_eq!(target_upc.as_deref(), Some("UPC-123"), "se conserva el UPC");
    assert_eq!(
        target_spotify.as_deref(),
        Some("sp-stub-lithium"),
        "se conserva el id de proveedor"
    );

    // Control: el stub homónimo de otro artista sigue siendo stub.
    let other_stub: (i64, i64) = sqlx::query_as(
        "SELECT is_stub, (SELECT COUNT(*) FROM tracks WHERE album_id = 1040)
         FROM albums WHERE id = 1040",
    )
    .fetch_one(&pool)
    .await
    .expect("stub ajeno");
    assert_eq!(other_stub, (1, 0), "otro artista no se funde");

    // Nada de pistas, track_sources ni descargas se borra.
    let after: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM tracks),
                (SELECT COUNT(*) FROM track_sources),
                (SELECT COUNT(*) FROM downloads)",
    )
    .fetch_one(&pool)
    .await
    .expect("recuentos posteriores");
    assert_eq!(after, before, "pistas, fuentes y descargas intactas");

    let link_track: i64 = sqlx::query_scalar(
        "SELECT track_id FROM downloads WHERE file_path = '/tmp/fixture-a1.flac'",
    )
    .fetch_one(&pool)
    .await
    .expect("descarga de A");
    assert_eq!(link_track, 2001, "la descarga sigue apuntando a su pista");

    // 3. Re-aplicar el fichero es no-op (BD ya reparada).
    let albums_after_first: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        albums_after_first, 11,
        "8 del caso base + Singles y sus dos álbumes por artista"
    );
    sqlx::raw_sql(&new_migration.sql)
        .execute(&pool)
        .await
        .expect("0133 es idempotente sobre una BD reparada");
    let after_again: (i64, i64) =
        sqlx::query_as("SELECT (SELECT COUNT(*) FROM albums), (SELECT COUNT(*) FROM tracks)")
            .fetch_one(&pool)
            .await
            .expect("recuentos tras re-aplicar");
    assert_eq!(
        after_again,
        (albums_after_first, before.0),
        "el segundo pase no crea ni borra filas"
    );

    let integrity: (String,) = sqlx::query_as("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await
        .expect("integrity_check");
    assert_eq!(integrity.0, "ok");

    let fk_violations: Vec<(String, i64, String, i64)> = sqlx::query_as("PRAGMA foreign_key_check")
        .fetch_all(&pool)
        .await
        .expect("foreign_key_check");
    assert!(
        fk_violations.is_empty(),
        "sin violaciones de claves foráneas: {fk_violations:?}"
    );
}

/// Hallazgos de revisión de #583: una colaboración no es una fusión, cada
/// favorito atribuible llega a su álbum y un stub con UPC distinto no se funde.
const SEED_REVIEW: &str = r#"
INSERT INTO artists (id, name) VALUES
    (300, 'Various Artists'), (301, 'Artist P'), (302, 'Artist Q'),
    (303, 'Artist R'), (304, 'Artist S'), (305, 'Artist T');

-- Compilación genuina: la pista 1 es una colaboración P+Q, el resto individuales.
INSERT INTO albums (id, title, is_compilation) VALUES (3000, 'Duets', 1);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (3000, 300, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (4000, 'P & Q', 3000, 1, 1), (4001, 'R solo', 3000, 2, 1), (4002, 'S solo', 3000, 3, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (4000, 301, 'primary'), (4000, 302, 'primary'),
    (4001, 303, 'primary'), (4002, 304, 'primary');

-- Fusión real de dos «Hits» (R y S), y los DOS tenían su propio favorito.
INSERT INTO albums (id, title, is_compilation, is_favorite, favorite_at)
    VALUES (3010, 'Hits', 1, 1, '2026-01-04 00:00:00');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (3010, 300, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (4010, 'R hit', 3010, 1, 1), (4011, 'S hit', 3010, 1, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (4010, 303, 'primary'), (4011, 304, 'primary');
INSERT INTO favorites (service_id, item_type, service_item_id, title, artist_name, album_name)
    VALUES (1, 'album', 'fav-r', 'Hits', 'Artist R', 'Hits'),
           (1, 'album', 'fav-s', 'Hits', 'Artist S', 'Hits');

-- Stub vacío de T con UPC distinto del álbum importado de T: otra edición.
INSERT INTO albums (id, title, is_compilation, upc) VALUES (3020, 'Live', 0, 'UPC-T-IMPORT');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (3020, 305, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES (4020, 'T live', 3020, 1, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (4020, 305, 'primary');
INSERT INTO albums (id, title, is_stub, upc) VALUES (3021, 'Live', 1, 'UPC-T-OTHER');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (3021, 305, 1);
"#;

#[tokio::test]
async fn el_upgrade_a_0133_respeta_colaboraciones_favoritos_multiples_y_upc_distintos() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_REVIEW)
        .execute(&pool)
        .await
        .expect("siembra");
    let new_migration = MIGRATOR
        .iter()
        .find(|m| m.version == NEW_VERSION)
        .expect("0133");
    sqlx::raw_sql(&new_migration.sql)
        .execute(&pool)
        .await
        .expect("upgrade");

    let duets: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM tracks WHERE album_id = 3000 ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        duets,
        vec![4000, 4001, 4002],
        "una colaboración no parte la compilación"
    );

    let favorites: Vec<(String, i64)> = sqlx::query_as(
        "SELECT ar.name, a.is_favorite
         FROM tracks t JOIN albums a ON a.id = t.album_id
         JOIN track_artists ta ON ta.track_id = t.id
         JOIN artists ar ON ar.id = ta.artist_id
         WHERE t.id IN (4010, 4011) ORDER BY ar.name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        favorites,
        vec![("Artist R".to_string(), 1), ("Artist S".to_string(), 1)],
        "los dos favoritos llegan cada uno a su álbum"
    );

    let stub: Option<String> = sqlx::query_scalar("SELECT upc FROM albums WHERE id = 3021")
        .fetch_optional(&pool)
        .await
        .unwrap();
    assert_eq!(
        stub.as_deref(),
        Some("UPC-T-OTHER"),
        "un stub con otro UPC no se funde"
    );
}

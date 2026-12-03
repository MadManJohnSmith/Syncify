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

/// Aplica el fichero REAL de 0133 sobre la base sembrada.
async fn apply_0133(pool: &Pool<Sqlite>) {
    let migration = MIGRATOR
        .iter()
        .find(|m| m.version == NEW_VERSION)
        .expect("la migración 0133 está en el árbol");
    sqlx::raw_sql(&migration.sql)
        .execute(pool)
        .await
        .expect("el upgrade a 0133 aplica sobre la base 0132");
}

#[derive(Debug, PartialEq, sqlx::FromRow)]
struct AlbumSnapshot {
    id: i64,
    title: String,
    is_stub: i64,
    is_compilation: i64,
    is_favorite: i64,
    favorite_at: Option<String>,
    upc: Option<String>,
    spotify_id: Option<String>,
    tidal_id: Option<String>,
    qobuz_id: Option<String>,
    musicbrainz_id: Option<String>,
}

/// Huella de todo lo que 0133 puede tocar. Reaplicarla debe dejarla igual.
#[derive(Debug, PartialEq)]
struct DbSnapshot {
    albums: Vec<AlbumSnapshot>,
    tracks: Vec<(i64, Option<i64>)>,
    album_artists: Vec<(i64, i64, i64)>,
    favorites: i64,
    track_sources: i64,
    downloads: i64,
}

async fn snapshot(pool: &Pool<Sqlite>) -> DbSnapshot {
    let albums = sqlx::query_as::<_, AlbumSnapshot>(
        "SELECT id, title, is_stub, is_compilation, is_favorite, favorite_at,
                upc, spotify_id, tidal_id, qobuz_id, musicbrainz_id
         FROM albums
         ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .expect("snapshot de albums");

    let tracks: Vec<(i64, Option<i64>)> =
        sqlx::query_as("SELECT id, album_id FROM tracks ORDER BY id")
            .fetch_all(pool)
            .await
            .expect("snapshot de tracks");

    let album_artists: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT album_id, artist_id, is_primary
         FROM album_artists
         ORDER BY album_id, artist_id",
    )
    .fetch_all(pool)
    .await
    .expect("snapshot de album_artists");

    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM favorites),
                (SELECT COUNT(*) FROM track_sources),
                (SELECT COUNT(*) FROM downloads)",
    )
    .fetch_one(pool)
    .await
    .expect("snapshot de recuentos");

    DbSnapshot {
        albums,
        tracks,
        album_artists,
        favorites: counts.0,
        track_sources: counts.1,
        downloads: counts.2,
    }
}

async fn assert_reapply_is_noop(pool: &Pool<Sqlite>) {
    let before = snapshot(pool).await;
    apply_0133(pool).await;
    let after = snapshot(pool).await;
    assert_eq!(
        before, after,
        "reaplicar 0133 sobre una BD ya reparada no cambia nada"
    );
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
-- Posiciones 3 y 4: no chocan con las pistas 1 y 2 que llegan de la fila
-- fundida, así que la reutilización sigue siendo válida.
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (2040, 'G one (importada)', 1050, 3, 1),
    (2041, 'G two (importada)', 1050, 4, 1);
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

    // Hallazgo de revisión: no basta con que cada pista herede un favorito;
    // «Hits» no puede sobrevivir como destino compartido. Cada pista tiene que
    // estar en un álbum distinto, ninguno la fila fundida, y ambos favoritos.
    let split: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT t.id, t.album_id, a.is_favorite
         FROM tracks t
         JOIN albums a ON a.id = t.album_id
         WHERE t.id IN (4010, 4011)
         ORDER BY t.id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(split.len(), 2, "las dos pistas siguen existiendo");
    assert_ne!(
        split[0].1, split[1].1,
        "R y S acaban en álbumes distintos, no en la fila fundida"
    );
    assert!(
        split.iter().all(|(_, album_id, _)| *album_id != 3010),
        "ninguna pista se queda en la fila fundida 3010: {split:?}"
    );
    assert!(
        split.iter().all(|(_, _, favorite)| *favorite == 1),
        "los dos álbumes de destino son favoritos: {split:?}"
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

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 1: una colaboración A+B junto a otra pista en la misma posición no
/// son dos pistas testigo. Solo lo son dos pistas con UN artista primario cada
/// una, distinto entre sí y atribuible (no Various Artists).
const SEED_REPEATED_POSITION: &str = r#"
INSERT INTO artists (id, name) VALUES
    (5000, 'Various Artists'), (5001, 'Artist Colab A'),
    (5002, 'Artist Colab B'), (5003, 'Artist Solo C');

INSERT INTO albums (id, title, is_compilation) VALUES (5100, 'Mezcla ambigua', 1);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5100, 5000, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (5101, 'A & B', 5100, 1, 1),
    (5102, 'C solo', 5100, 1, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (5101, 5001, 'primary'), (5101, 5002, 'primary'),
    (5102, 5003, 'primary');
"#;

#[tokio::test]
async fn el_upgrade_a_0133_no_parte_una_colaboracion_sin_testigos() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_REPEATED_POSITION)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let tracks: Vec<(i64, i64)> = sqlx::query_as("SELECT id, album_id FROM tracks ORDER BY id")
        .fetch_all(&pool)
        .await
        .expect("pistas");
    assert_eq!(
        tracks,
        vec![(5101, 5100), (5102, 5100)],
        "la colaboración A+B no prueba una fusión: las dos pistas se quedan"
    );

    let albums: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(albums, 1, "no se crea ningún álbum para C");

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 2: el álbum homónimo reutilizado no puede recibir una pista en un
/// (disco, número) ya ocupado. Otro grupo que ya reclamó el destino también
/// cuenta como ocupación. Sin conflicto, la reutilización se mantiene.
const SEED_REUSED_POSITION: &str = r#"
INSERT INTO artists (id, name) VALUES
    (5200, 'Various Artists'), (5201, 'Artist A'), (5202, 'Artist B'),
    (5203, 'Artist C'), (5204, 'Artist D');

-- Fuente con A y B en las posiciones 1 y 2.
INSERT INTO albums (id, title, is_compilation) VALUES (5210, 'Hits', 1);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5210, 5200, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (5211, 'A1', 5210, 1, 1), (5212, 'A2', 5210, 2, 1),
    (5213, 'B1', 5210, 1, 1), (5214, 'B2', 5210, 2, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (5211, 5201, 'primary'), (5212, 5201, 'primary'),
    (5213, 5202, 'primary'), (5214, 5202, 'primary');

-- Destino de A ocupado en (1,1): no se reutiliza.
INSERT INTO albums (id, title) VALUES (5220, 'Hits');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5220, 5201, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (5221, 'A vieja', 5220, 1, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5221, 5201, 'primary');

-- Destino de B libre: sí se reutiliza.
INSERT INTO albums (id, title) VALUES (5230, 'Hits');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5230, 5202, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (5231, 'B vieja', 5230, 3, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5231, 5202, 'primary');

-- Dos fuentes Live del mismo artista A que compiten por el mismo destino.
INSERT INTO albums (id, title, is_compilation) VALUES (5240, 'Live', 1), (5250, 'Live', 1);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (5240, 5200, 1), (5250, 5200, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (5241, 'A1', 5240, 1, 1), (5242, 'A2', 5240, 2, 1),
    (5243, 'C1', 5240, 1, 1), (5244, 'C2', 5240, 2, 1),
    (5251, 'A1', 5250, 1, 1), (5252, 'A2', 5250, 2, 1),
    (5253, 'D1', 5250, 1, 1), (5254, 'D2', 5250, 2, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (5241, 5201, 'primary'), (5242, 5201, 'primary'),
    (5243, 5203, 'primary'), (5244, 5203, 'primary'),
    (5251, 5201, 'primary'), (5252, 5201, 'primary'),
    (5253, 5204, 'primary'), (5254, 5204, 'primary');

INSERT INTO albums (id, title) VALUES (5260, 'Live');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5260, 5201, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (5261, 'A vieja', 5260, 5, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5261, 5201, 'primary');
"#;

#[tokio::test]
async fn el_upgrade_a_0133_no_reutiliza_un_destino_con_posiciones_ocupadas() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_REUSED_POSITION)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let a_hits: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 5211")
        .fetch_one(&pool)
        .await
        .expect("pista A1");
    let a_hits_two: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 5212")
        .fetch_one(&pool)
        .await
        .expect("pista A2");
    assert_ne!(
        a_hits, 5220,
        "el destino de A ya ocupa (1,1): el grupo crea un álbum nuevo"
    );
    assert_eq!(a_hits, a_hits_two, "el grupo de A se mueve unido");

    let b_hits: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 5213")
        .fetch_one(&pool)
        .await
        .expect("pista B1");
    assert_eq!(b_hits, 5230, "sin conflicto de posición, B reutiliza 5230");

    let live_first: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 5241")
        .fetch_one(&pool)
        .await
        .expect("A de la primera fuente Live");
    assert_eq!(
        live_first, 5260,
        "el primer grupo en orden reutiliza el destino libre"
    );

    let live_second: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 5251")
        .fetch_one(&pool)
        .await
        .expect("A de la segunda fuente Live");
    assert_ne!(
        live_second, 5260,
        "otro grupo ya reclamó (1,1) en el destino: este crea un álbum"
    );
    assert_ne!(live_second, live_first, "no comparten fila");
    assert_ne!(live_second, 5250, "no se queda en la fila fundida");

    let existing_a: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM tracks WHERE album_id = 5220 ORDER BY id")
            .fetch_all(&pool)
            .await
            .expect("pistas del destino ocupado");
    assert_eq!(
        existing_a,
        vec![5221],
        "el álbum ocupado conserva solo su propia pista"
    );

    let duplicate_positions: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM (
             SELECT album_id, COALESCE(disc_number, 1) AS disc, track_number, COUNT(*) AS n
             FROM tracks
             WHERE track_number IS NOT NULL
             GROUP BY album_id, disc, track_number
             HAVING n > 1
         )",
    )
    .fetch_one(&pool)
    .await
    .expect("posiciones duplicadas");
    assert_eq!(
        duplicate_positions, 0,
        "ningún álbum queda con dos pistas en la misma posición"
    );

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 3: si la compilación origen tiene un favorito propio de Various
/// Artists, limpiar el de la fila fundida no debe borrarlo.
const SEED_INDEPENDENT_FAVORITE: &str = r#"
INSERT INTO artists (id, name) VALUES
    (5300, 'Various Artists'), (5301, 'Artist A'), (5302, 'Artist B');

INSERT INTO albums (id, title, is_compilation, is_favorite, favorite_at)
    VALUES (5310, 'Hits', 1, 1, '2026-01-05 00:00:00');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5310, 5300, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (5311, 'A hit', 5310, 1, 1), (5312, 'B hit', 5310, 1, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (5311, 5301, 'primary'), (5312, 5302, 'primary');

INSERT INTO favorites (service_id, item_type, service_item_id, title, artist_name, album_name) VALUES
    (1, 'album', 'fav-a-3', 'Hits', 'Artist A', 'Hits'),
    (1, 'album', 'fav-b-3', 'Hits', 'Artist B', 'Hits'),
    (1, 'album', 'fav-va-3', 'Hits', 'Various Artists', 'Hits');
"#;

#[tokio::test]
async fn el_upgrade_a_0133_conserva_el_favorito_propio_de_la_compilacion() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_INDEPENDENT_FAVORITE)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let source: (i64, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM albums WHERE id = 5310")
            .fetch_one(&pool)
            .await
            .expect("fila origen");
    assert_eq!(
        source,
        (1, Some("2026-01-05 00:00:00".to_string())),
        "el favorito propio de Various Artists se conserva"
    );

    let source_links: Vec<i64> = sqlx::query_scalar(
        "SELECT artist_id FROM album_artists WHERE album_id = 5310 ORDER BY artist_id",
    )
    .fetch_all(&pool)
    .await
    .expect("enlaces de la compilación");
    assert_eq!(
        source_links,
        vec![5300],
        "la compilación vacía se queda solo con Various Artists"
    );

    let artist_favorites: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT t.album_id, a.is_favorite
         FROM tracks t
         JOIN albums a ON a.id = t.album_id
         WHERE t.id IN (5311, 5312)
         ORDER BY t.id",
    )
    .fetch_all(&pool)
    .await
    .expect("favoritos de los álbumes de artista");
    assert_eq!(
        artist_favorites.len(),
        2,
        "las dos pistas siguen existiendo tras el reparto"
    );
    assert_ne!(
        artist_favorites[0].0, artist_favorites[1].0,
        "A y B acaban en álbumes distintos: {artist_favorites:?}"
    );
    assert!(
        artist_favorites
            .iter()
            .all(|(album_id, _)| *album_id != 5310),
        "ninguna pista se queda en la fila fundida 5310: {artist_favorites:?}"
    );
    assert_eq!(
        artist_favorites
            .iter()
            .map(|(_, favorite)| *favorite)
            .collect::<Vec<_>>(),
        vec![1, 1],
        "los favoritos de A y B llegan a sus álbumes"
    );

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 4: una compilación genuina no pierde su favorito de Various
/// Artists por no tener pistas acreditadas a Various Artists. Un álbum normal
/// cuyo único favorito es el del artista sobrante sí se limpia.
const SEED_COMPILATION_FAVORITE: &str = r#"
INSERT INTO artists (id, name) VALUES
    (5400, 'Various Artists'), (5401, 'Artist C'),
    (5402, 'Artist D'), (5403, 'Artist E');

-- Compilación genuina con favorito propio y un enlace sobrante de D.
INSERT INTO albums (id, title, is_compilation, is_favorite, favorite_at)
    VALUES (5410, 'Facade', 1, 1, '2026-01-06 00:00:00');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (5410, 5400, 1), (5410, 5401, 1), (5410, 5402, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5411, 'C song', 5410);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5411, 5401, 'primary');
INSERT INTO albums (id, title) VALUES (5420, 'Facade');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5420, 5402, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5421, 'D song', 5420);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5421, 5402, 'primary');

-- Álbum normal cuyo único favorito es el de E: se limpia.
INSERT INTO albums (id, title, is_favorite, favorite_at)
    VALUES (5430, 'Second', 1, '2026-01-07 00:00:00');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (5430, 5401, 1), (5430, 5403, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5431, 'C second', 5430);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5431, 5401, 'primary');
INSERT INTO albums (id, title) VALUES (5440, 'Second');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5440, 5403, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5441, 'E second', 5440);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5441, 5403, 'primary');

INSERT INTO favorites (service_id, item_type, service_item_id, title, artist_name, album_name, upc) VALUES
    (1, 'album', 'fav-d-4', 'Facade', 'Artist D', 'Facade', NULL),
    (1, 'album', 'fav-va-4', 'Facade', 'Various Artists', 'Facade', NULL),
    (1, 'album', 'fav-e-4', 'Second', 'Artist E', 'Second', NULL);
"#;

#[tokio::test]
async fn el_upgrade_a_0133_respeta_el_favorito_de_una_compilacion_genuina() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_COMPILATION_FAVORITE)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let protected: (i64, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM albums WHERE id = 5410")
            .fetch_one(&pool)
            .await
            .expect("compilación genuina");
    assert_eq!(
        protected,
        (1, Some("2026-01-06 00:00:00".to_string())),
        "la compilación conserva su favorito de Various Artists"
    );

    let removed_link: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM album_artists WHERE album_id = 5410 AND artist_id = 5402",
    )
    .fetch_one(&pool)
    .await
    .expect("enlace sobrante de D");
    assert_eq!(removed_link, 0, "el enlace sobrante de D se quita igual");

    let correct_album: (i64, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM albums WHERE id = 5420")
            .fetch_one(&pool)
            .await
            .expect("álbum correcto de D");
    assert_eq!(
        correct_album,
        (1, Some("2026-01-06 00:00:00".to_string())),
        "el favorito viaja al álbum homónimo correcto"
    );

    let cleared: (i64, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM albums WHERE id = 5430")
            .fetch_one(&pool)
            .await
            .expect("álbum normal");
    assert_eq!(
        cleared,
        (0, None),
        "sin favorito propio de Various Artists, la fila se limpia"
    );

    let cleared_target: i64 = sqlx::query_scalar("SELECT is_favorite FROM albums WHERE id = 5440")
        .fetch_one(&pool)
        .await
        .expect("álbum de E");
    assert_eq!(cleared_target, 1, "el favorito de E sí llega a su álbum");

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 5: un candidato incompatible no puede ganar el ranking. Se filtra
/// antes de ordenar, se prefiere el que comparte identificador y, si no hay
/// ninguno compatible, el stub se queda.
const SEED_INCOMPATIBLE_STUB: &str = r#"
INSERT INTO artists (id, name) VALUES (5500, 'Artist X');

INSERT INTO albums (id, title, is_stub, is_favorite, favorite_at, upc, spotify_id)
    VALUES (5510, 'Album', 1, 1, '2026-01-08 00:00:00', 'UPC-STUB', 'sp-stub');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5510, 5500, 1);

-- Incompatible y con más pistas: con el ranking viejo se lo llevaba.
INSERT INTO albums (id, title, upc) VALUES (5520, 'Album', 'UPC-OTHER');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5520, 5500, 1);
INSERT INTO tracks (id, title, album_id) VALUES
    (5521, 'X1', 5520), (5522, 'X2', 5520), (5523, 'X3', 5520);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (5521, 5500, 'primary'), (5522, 5500, 'primary'), (5523, 5500, 'primary');

-- Compatible exacto con una sola pista: debe preferirse por identificador.
INSERT INTO albums (id, title, upc) VALUES (5530, 'Album', 'UPC-STUB');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5530, 5500, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5531, 'X1', 5530);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5531, 5500, 'primary');

-- Compatible sin identificadores y con más pistas: no gana al exacto.
INSERT INTO albums (id, title) VALUES (5540, 'Album');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5540, 5500, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5541, 'X1', 5540), (5542, 'X2', 5540);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (5541, 5500, 'primary'), (5542, 5500, 'primary');

-- Sin candidato compatible: el stub se queda.
INSERT INTO albums (id, title, is_stub, upc) VALUES (5550, 'Other', 1, 'UPC-NONE');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5550, 5500, 1);
INSERT INTO albums (id, title, upc) VALUES (5560, 'Other', 'UPC-DIFF');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5560, 5500, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5561, 'O1', 5560);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5561, 5500, 'primary');
"#;

#[tokio::test]
async fn el_upgrade_a_0133_filtra_stubs_incompatibles_antes_de_ordenar() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_INCOMPATIBLE_STUB)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let merged_stub: Option<i64> = sqlx::query_scalar("SELECT id FROM albums WHERE id = 5510")
        .fetch_optional(&pool)
        .await
        .expect("stub con candidato compatible");
    assert_eq!(
        merged_stub, None,
        "el stub se funde en el candidato compatible, no se queda por el incompatible"
    );

    let exact: (i64, Option<String>, Option<String>) =
        sqlx::query_as("SELECT is_favorite, upc, spotify_id FROM albums WHERE id = 5530")
            .fetch_one(&pool)
            .await
            .expect("candidato exacto");
    assert_eq!(
        exact,
        (1, Some("UPC-STUB".to_string()), Some("sp-stub".to_string())),
        "gana el candidato que comparte UPC/spotify, no el de más pistas"
    );

    let incompatible_tracks: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE album_id = 5520")
            .fetch_one(&pool)
            .await
            .expect("pistas del incompatible");
    assert_eq!(
        incompatible_tracks, 3,
        "el candidato incompatible conserva sus pistas"
    );

    let leftover: (i64, i64) =
        sqlx::query_as("SELECT is_stub, (SELECT COUNT(*) FROM tracks WHERE album_id = 5550) FROM albums WHERE id = 5550")
            .fetch_one(&pool)
            .await
            .expect("stub sin candidato compatible");
    assert_eq!(
        leftover,
        (1, 0),
        "sin candidato compatible, el stub se queda tal cual"
    );

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 6: todos los stubs mutuamente compatibles con el mismo destino se
/// resuelven en la misma pasada. Un stub en conflicto se queda, y reevaluar
/// contra los identificadores que el destino conserva lo mantiene fuera.
const SEED_STUB_REPLAY: &str = r#"
INSERT INTO artists (id, name) VALUES (5600, 'Artist Y');

INSERT INTO albums (id, title) VALUES (5610, 'Album');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5610, 5600, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5611, 'Y1', 5610);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5611, 5600, 'primary');

INSERT INTO albums (id, title, is_stub, is_favorite, favorite_at, spotify_id)
    VALUES (5620, 'Album', 1, 1, '2026-01-09 00:00:00', 'sp-1');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5620, 5600, 1);

INSERT INTO albums (id, title, is_stub, tidal_id) VALUES (5630, 'Album', 1, 'td-2');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5630, 5600, 1);

-- Conflicto: el destino ya va a conservar sp-1.
INSERT INTO albums (id, title, is_stub, spotify_id) VALUES (5640, 'Album', 1, 'sp-3');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5640, 5600, 1);

-- Segundo destino: el stub vetado por tidal no puede impedir que otro stub
-- compatible con lo que el destino conservará (tidal) se funda en la misma
-- pasada. Con el reparto viejo, 5654 se quedaba en la primera pasada y se
-- fundía en la segunda.
INSERT INTO artists (id, name) VALUES (5601, 'Artist W');
INSERT INTO albums (id, title) VALUES (5650, 'Second');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5650, 5601, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5651, 'W1', 5650);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5651, 5601, 'primary');

INSERT INTO albums (id, title, is_stub, tidal_id) VALUES (5652, 'Second', 1, 'td-Y');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5652, 5601, 1);
INSERT INTO albums (id, title, is_stub, spotify_id, tidal_id)
    VALUES (5653, 'Second', 1, 'sp-A', 'td-X');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5653, 5601, 1);
INSERT INTO albums (id, title, is_stub, spotify_id) VALUES (5654, 'Second', 1, 'sp-B');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5654, 5601, 1);
"#;

#[tokio::test]
async fn el_upgrade_a_0133_funde_los_stubs_compatibles_en_una_sola_pasada() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_STUB_REPLAY)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let target: (i64, Option<String>, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT is_favorite, favorite_at, spotify_id, tidal_id FROM albums WHERE id = 5610",
    )
    .fetch_one(&pool)
    .await
    .expect("álbum destino");
    assert_eq!(
        target,
        (
            1,
            Some("2026-01-09 00:00:00".to_string()),
            Some("sp-1".to_string()),
            Some("td-2".to_string())
        ),
        "los dos stubs compatibles se resuelven en la primera pasada"
    );

    let remaining: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM albums WHERE id IN (5620, 5630, 5640) ORDER BY id")
            .fetch_all(&pool)
            .await
            .expect("stubs restantes");
    assert_eq!(
        remaining,
        vec![5640],
        "solo queda el stub que choca con sp-1; los compatibles desaparecieron"
    );

    let second: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT spotify_id, tidal_id FROM albums WHERE id = 5650")
            .fetch_one(&pool)
            .await
            .expect("segundo destino");
    assert_eq!(
        second,
        (Some("sp-B".to_string()), Some("td-Y".to_string())),
        "un stub vetado por otro id no bloquea al compatible del mismo hueco"
    );

    let second_remaining: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM albums WHERE id IN (5652, 5653, 5654) ORDER BY id")
            .fetch_all(&pool)
            .await
            .expect("stubs del segundo destino");
    assert_eq!(
        second_remaining,
        vec![5653],
        "5652 y 5654 se funden en la primera pasada; 5653 sigue en conflicto"
    );

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 7: un stub que enlazaba al artista sobrante no puede reinsertar el
/// enlace que B quitó al fundirse en el mismo álbum.
const SEED_REMOVED_LINK_RESTORED: &str = r#"
INSERT INTO artists (id, name) VALUES (5700, 'Artist X'), (5701, 'Artist B');

-- Álbum A con más pistas y un enlace B que no interpreta ninguna pista.
INSERT INTO albums (id, title) VALUES (5710, 'Shared');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (5710, 5700, 1), (5710, 5701, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5711, 'X1', 5710), (5712, 'X2', 5710);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (5711, 5700, 'primary'), (5712, 5700, 'primary');

INSERT INTO albums (id, title) VALUES (5720, 'Shared');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5720, 5701, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5721, 'B1', 5720);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5721, 5701, 'primary');
INSERT INTO favorites (service_id, item_type, service_item_id, title, artist_name, album_name, upc) VALUES
    (1, 'album', 'fav-b-7', 'Shared', 'Artist B', 'Shared', NULL);

-- Stub vacío que enlaza a los dos artistas; su destino con más pistas es A.
INSERT INTO albums (id, title, is_stub) VALUES (5730, 'Shared', 1);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (5730, 5700, 1), (5730, 5701, 1);
"#;

#[tokio::test]
async fn el_upgrade_a_0133_no_restaura_un_enlace_que_b_quito() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_REMOVED_LINK_RESTORED)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let b_link_on_a: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM album_artists WHERE album_id = 5710 AND artist_id = 5701",
    )
    .fetch_one(&pool)
    .await
    .expect("enlace de B en A");
    assert_eq!(
        b_link_on_a, 0,
        "Section C no reinserta el enlace que B quitó"
    );

    let x_link_on_a: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM album_artists WHERE album_id = 5710 AND artist_id = 5700",
    )
    .fetch_one(&pool)
    .await
    .expect("enlace de X en A");
    assert_eq!(x_link_on_a, 1, "el enlace legítimo de X se conserva");

    let stub: Option<i64> = sqlx::query_scalar("SELECT id FROM albums WHERE id = 5730")
        .fetch_optional(&pool)
        .await
        .expect("stub");
    assert_eq!(stub, None, "el stub se funde en A");

    let a_tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE album_id = 5710")
        .fetch_one(&pool)
        .await
        .expect("pistas de A");
    assert_eq!(a_tracks, 2, "las pistas de A siguen intactas");

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 8: dos filas fundidas homónimas del mismo artista no pueden
/// elegirse como destino la una a la otra. Un álbum homónimo sano del artista
/// sigue siendo reutilizable si sus posiciones están libres.
const SEED_FUSED_AS_TARGET: &str = r#"
INSERT INTO artists (id, name) VALUES
    (6000, 'Various Artists'), (6001, 'Artist A'),
    (6002, 'Artist C'), (6003, 'Artist D');

-- Dos «Live» fundidos (enlazan a VA y al artista A) que comparten a A.
INSERT INTO albums (id, title) VALUES (6010, 'Live'), (6020, 'Live');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (6010, 6000, 1), (6010, 6001, 1),
    (6020, 6000, 1), (6020, 6001, 1);
-- El trigger marca compilación al enlazar VA; la firma que se prueba es la de
-- una fila fundida que no quedó marcada como compilación.
UPDATE albums SET is_compilation = 0 WHERE id IN (6010, 6020);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (6011, 'A1', 6010, 1, 1), (6012, 'A2', 6010, 2, 1),
    (6013, 'C1', 6010, 1, 1),
    (6021, 'A1', 6020, 3, 1), (6022, 'A2', 6020, 4, 1),
    (6023, 'D1', 6020, 3, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (6011, 6001, 'primary'), (6012, 6001, 'primary'),
    (6013, 6002, 'primary'),
    (6021, 6001, 'primary'), (6022, 6001, 'primary'),
    (6023, 6003, 'primary');

-- Álbum sano de A, homónimo, con (5,1) y (6,1): libres para los dos grupos.
INSERT INTO albums (id, title) VALUES (6030, 'Live');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (6030, 6001, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (6031, 'A vieja', 6030, 5, 1), (6032, 'A vieja 2', 6030, 6, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (6031, 6001, 'primary'), (6032, 6001, 'primary');
"#;

#[tokio::test]
async fn el_upgrade_a_0133_no_elige_otra_fila_fundida_como_destino() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_FUSED_AS_TARGET)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let a_first: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 6011")
        .fetch_one(&pool)
        .await
        .expect("pista A1 de la primera fila fundida");
    let a_second: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 6021")
        .fetch_one(&pool)
        .await
        .expect("pista A1 de la segunda fila fundida");

    assert_ne!(
        a_first, 6020,
        "la primera fila fundida no adopta la segunda como destino"
    );
    assert_ne!(
        a_second, 6010,
        "la segunda fila fundida no adopta la primera como destino"
    );
    assert_eq!(
        a_first, 6030,
        "se reutiliza el álbum sano de A, que tiene las posiciones libres"
    );
    assert_eq!(
        a_second, 6030,
        "el segundo grupo también reutiliza el álbum sano de A"
    );

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 9: un grupo que llega con dos pistas en el mismo (disco, número)
/// no reutiliza el homónimo; sin repetición y con posiciones libres, sí.
const SEED_REPEATED_INCOMING: &str = r#"
INSERT INTO artists (id, name) VALUES
    (6100, 'Various Artists'), (6101, 'Artist A'), (6102, 'Artist B');

-- Fusión real con dos pistas de A en (1,1) y una testigo de B en (1,1).
INSERT INTO albums (id, title, is_compilation) VALUES (6110, 'Hits', 1);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (6110, 6100, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (6111, 'A one', 6110, 1, 1), (6112, 'A two', 6110, 1, 1),
    (6113, 'B one', 6110, 1, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES
    (6111, 6101, 'primary'), (6112, 6101, 'primary'),
    (6113, 6102, 'primary');

-- Destino de A con (1,1) libre: el grupo repetido no puede reutilizarlo.
INSERT INTO albums (id, title) VALUES (6120, 'Hits');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (6120, 6101, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (6121, 'A vieja', 6120, 3, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (6121, 6101, 'primary');

-- Destino de B libre: su grupo no repite posición y sí se reutiliza.
INSERT INTO albums (id, title) VALUES (6130, 'Hits');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (6130, 6102, 1);
INSERT INTO tracks (id, title, album_id, track_number, disc_number) VALUES
    (6131, 'B vieja', 6130, 3, 1);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (6131, 6102, 'primary');
"#;

#[tokio::test]
async fn el_upgrade_a_0133_no_reutiliza_si_el_grupo_que_llega_repite_posicion() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_REPEATED_INCOMING)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let a_one: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 6111")
        .fetch_one(&pool)
        .await
        .expect("primera pista de A");
    let a_two: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 6112")
        .fetch_one(&pool)
        .await
        .expect("segunda pista de A");
    assert_eq!(a_one, a_two, "el grupo de A se mueve unido");
    assert_ne!(
        a_one, 6120,
        "el grupo repite (1,1): no puede reutilizar el destino aunque esté libre"
    );
    assert_ne!(a_one, 6110, "no se queda en la fila fundida");

    let b_one: i64 = sqlx::query_scalar("SELECT album_id FROM tracks WHERE id = 6113")
        .fetch_one(&pool)
        .await
        .expect("pista de B");
    assert_eq!(
        b_one, 6130,
        "un grupo con posiciones distintas y libres sí reutiliza su destino"
    );

    let occupied: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM tracks WHERE album_id = 6120 ORDER BY id")
            .fetch_all(&pool)
            .await
            .expect("pistas del destino no reutilizado");
    assert_eq!(
        occupied,
        vec![6121],
        "el destino conserva solo su propia pista, sin duplicar posiciones"
    );

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 10: la retención del favorito en B exige que el UPC coincida
/// cuando favorito y álbum lo tienen; sin UPC en el favorito, sigue valiendo
/// título + artista.
const SEED_B_UPC_FAVORITE: &str = r#"
INSERT INTO artists (id, name) VALUES
    (5800, 'Various Artists'), (5801, 'Artist C'), (5802, 'Artist D'),
    (5803, 'Artist E'), (5804, 'Artist F');

-- Caso 1: el favorito de C tiene otro UPC que el álbum; no retiene el flag.
INSERT INTO albums (id, title, is_favorite, favorite_at, upc)
    VALUES (5810, 'Facade', 1, '2026-01-10 00:00:00', 'UPC-ALBUM');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (5810, 5801, 1), (5810, 5802, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5811, 'C song', 5810);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5811, 5801, 'primary');
INSERT INTO albums (id, title) VALUES (5815, 'Facade');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5815, 5802, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5816, 'D song', 5815);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5816, 5802, 'primary');
INSERT INTO favorites (service_id, item_type, service_item_id, title, artist_name, album_name, upc) VALUES
    (1, 'album', 'fav-d-10', 'Facade', 'Artist D', 'Facade', NULL),
    (1, 'album', 'fav-c-10', 'Facade', 'Artist C', 'Facade', 'UPC-FAV-OTHER');

-- Caso 2: favorito de E sin UPC; título + artista conservan el flag.
INSERT INTO albums (id, title, is_favorite, favorite_at)
    VALUES (5820, 'Second', 1, '2026-01-11 00:00:00');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (5820, 5803, 1), (5820, 5804, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5821, 'E song', 5820);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5821, 5803, 'primary');
INSERT INTO albums (id, title) VALUES (5825, 'Second');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5825, 5804, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5826, 'F song', 5825);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5826, 5804, 'primary');
INSERT INTO favorites (service_id, item_type, service_item_id, title, artist_name, album_name, upc) VALUES
    (1, 'album', 'fav-f-10', 'Second', 'Artist F', 'Second', NULL),
    (1, 'album', 'fav-e-10', 'Second', 'Artist E', 'Second', NULL);
"#;

#[tokio::test]
async fn el_upgrade_a_0133_exige_upc_coincidente_para_retener_el_favorito_de_b() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_B_UPC_FAVORITE)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let mismatched: (i64, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM albums WHERE id = 5810")
            .fetch_one(&pool)
            .await
            .expect("álbum con favorito de otro UPC");
    assert_eq!(
        mismatched,
        (0, None),
        "con UPC en favorito y álbum, otro UPC no retiene el flag"
    );

    let correct: i64 = sqlx::query_scalar("SELECT is_favorite FROM albums WHERE id = 5815")
        .fetch_one(&pool)
        .await
        .expect("álbum correcto de D");
    assert_eq!(correct, 1, "el favorito viaja al álbum correcto");

    let fallback: (i64, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM albums WHERE id = 5820")
            .fetch_one(&pool)
            .await
            .expect("álbum con favorito sin UPC");
    assert_eq!(
        fallback,
        (1, Some("2026-01-11 00:00:00".to_string())),
        "sin UPC en el favorito, título + artista siguen conservando el flag"
    );

    assert_reapply_is_noop(&pool).await;
}

/// Hallazgo 11: C no añade al destino un enlace que B habría quitado (favorito
/// sin UPC del artista + otro álbum homónimo con sus pistas); los enlaces que
/// no cumplen esos criterios se siguen copiando.
const SEED_STUB_WRONG_LINK: &str = r#"
INSERT INTO artists (id, name) VALUES
    (5900, 'Various Artists'), (5901, 'Artist X'),
    (5902, 'Artist B'), (5903, 'Artist C');

-- Álbum A de X, destino del stub.
INSERT INTO albums (id, title) VALUES (5910, 'Shared');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5910, 5901, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5911, 'X1', 5910);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5911, 5901, 'primary');

-- Álbum correcto de B, homónimo y con pistas.
INSERT INTO albums (id, title) VALUES (5915, 'Shared');
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (5915, 5902, 1);
INSERT INTO tracks (id, title, album_id) VALUES (5916, 'B1', 5915);
INSERT INTO track_artists (track_id, artist_id, role) VALUES (5916, 5902, 'primary');
INSERT INTO favorites (service_id, item_type, service_item_id, title, artist_name, album_name, upc)
    VALUES (1, 'album', 'fav-b-11', 'Shared', 'Artist B', 'Shared', NULL);

-- Stub vacío que enlaza a X, al artista sobrante B y a C (sin criterios de B).
INSERT INTO albums (id, title, is_stub) VALUES (5920, 'Shared', 1);
INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES
    (5920, 5901, 1), (5920, 5902, 1), (5920, 5903, 1);
"#;

#[tokio::test]
async fn el_upgrade_a_0133_no_copia_un_enlace_que_b_habria_quitado() {
    let pool = new_pool().await;
    apply_migrations_through(&pool, NEW_VERSION - 1).await;
    sqlx::raw_sql(SEED_STUB_WRONG_LINK)
        .execute(&pool)
        .await
        .expect("siembra");
    apply_0133(&pool).await;

    let links: Vec<i64> = sqlx::query_scalar(
        "SELECT artist_id FROM album_artists WHERE album_id = 5910 ORDER BY artist_id",
    )
    .fetch_all(&pool)
    .await
    .expect("enlaces del destino");
    assert_eq!(
        links,
        vec![5901, 5903],
        "no se copia el enlace de B que Section B quitaría; X y C sí"
    );

    let stub: Option<i64> = sqlx::query_scalar("SELECT id FROM albums WHERE id = 5920")
        .fetch_optional(&pool)
        .await
        .expect("stub");
    assert_eq!(stub, None, "el stub se funde en A");

    assert_reapply_is_noop(&pool).await;
}

//! Tests de búsqueda FTS de `query_library` — L02 (issue #99, spec #96).
//!
//! Criterios del issue cubiertos aquí:
//! - búsqueda por título, artista, álbum, género e ISRC;
//! - relevancia bm25 ponderada: título > artista > álbum > género > ISRC;
//! - ISRC exacto: normalizado sin guiones, DELANTE de la relevancia, y sin
//!   búsqueda por prefijo cuando el texto tiene forma de ISRC;
//! - escape de caracteres especiales de FTS y último token en prefijo;
//! - texto vacío: se usa el orden elegido;
//! - búsqueda combinada con los filtros (no los sustituye);
//! - sin array de resultados paralelo: la búsqueda vive en `tracks` del
//!   resultado (conjunto de claves del contrato fijado).
//!
//! Fixture: SQLite `:memory:` recién migrada (migraciones reales, 0107
//! incluida — el índice FTS se llena por el rebuild de la migración y sus
//! triggers). La costura probada es `query_library` con el pool.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library_query::{
    query_library, query_library_counts, LibraryQuery, LibrarySortKey, SortDirection,
};

async fn fresh_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

/// Fixture de búsqueda. Cada pista lleva el término `midnight` en UNA sola
/// columna y TODAS las filas tienen columnas de longitud uniforme (2 tokens
/// en título/artista/álbum/género, 1 en ISRC): bm25 normaliza por longitud,
/// y sin uniformidad el orden dejaría de seguir los pesos. Con pesos bm25
/// 10/5/3/2/1 el orden esperado para «Midnight» es T1..T5. Grupo aparte
/// para el ISRC exacto:
///   T1 "Midnight Rain"        — título,   álbum Alpha Set, género Folk Extra
///   T2 "Blue Song"            — ARTISTA "Midnight Jazz", álbum Blue Set
///   T3 "Third Song"           — álbum "After Midnight", género Classical Extra
///   T4 "Fourth Song"          — género "Midnight Rock"
///   T5 "Fifth Song"           — isrc "MIDNIGHT" (token en la columna isrc)
///   T6 "MDNGHT000123 Remix"   — título con el ISRC exacto de T7
///   T7 "Seventh Song"         — isrc "MD-NGHT-000123" (normalizado MDNGHT000123)
///   T8 "Eighth Song"          — isrc "MDNGHT00012399" (prefijo compartido con T7)
///   T9 "Rain Song"            — término neutro para los tests de escape
/// Todas con pertenencia viva (library_entries de la cuenta 1).
async fn seed() -> SqlitePool {
    let pool = fresh_pool().await;
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES (1, 1, 'A1', 'a1@x')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO artists (id, name) VALUES \
         (1, 'Alpha Band'), (2, 'Midnight Jazz'), (3, 'Gamma One')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO albums (id, title) VALUES \
         (1, 'Alpha Set'), (2, 'Blue Set'), (3, 'After Midnight'), (4, 'Gamma Set')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, genre, isrc, is_favorite) VALUES \
         (1, 'Midnight Rain',       1, 'Folk Extra',      'AAAAA0000001',    1), \
         (2, 'Blue Song',           2, 'Blues Extra',     'AAAAA0000002',    0), \
         (3, 'Third Song',          3, 'Classical Extra', 'AAAAA0000003',    0), \
         (4, 'Fourth Song',         4, 'Midnight Rock',   'AAAAA0000004',    0), \
         (5, 'Fifth Song',          4, 'Ambient Extra',   'MIDNIGHT',        0), \
         (6, 'MDNGHT000123 Remix',  4, 'Electro Extra',   'AAAAA0000006',    0), \
         (7, 'Seventh Song',        4, 'Electro Extra',   'MD-NGHT-000123',  0), \
         (8, 'Eighth Song',         4, 'Electro Extra',   'MDNGHT00012399',  0), \
         (9, 'Rain Song',           1, 'Folk Extra',      'AAAAA0000009',    0)",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES \
         (1, 1, 'primary'), (2, 2, 'primary'), (3, 3, 'primary'), \
         (4, 3, 'primary'), (5, 3, 'primary'), (6, 3, 'primary'), \
         (7, 3, 'primary'), (8, 3, 'primary'), (9, 1, 'primary')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at, is_liked) VALUES \
         (1, 1, '2026-01-01T10:00:00Z', 1), (1, 2, NULL, 1), (1, 3, NULL, 1), \
         (1, 4, NULL, 1), (1, 5, NULL, 1), (1, 6, NULL, 1), (1, 7, NULL, 1), \
         (1, 8, NULL, 1), (1, 9, NULL, 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    pool
}

fn q() -> LibraryQuery {
    LibraryQuery::default()
}

async fn ids(pool: &SqlitePool, query: LibraryQuery) -> Vec<i64> {
    query_library(pool, query)
        .await
        .unwrap()
        .tracks
        .into_iter()
        .map(|t| t.id)
        .collect()
}

// ==========================================================================
// Búsqueda por cada columna indexada
// ==========================================================================

#[tokio::test]
async fn busca_por_titulo_artista_album_genero_e_isrc() {
    let pool = seed().await;

    // Título (AND de tokens: «midnight» y «rain» juntos, solo T1).
    assert_eq!(ids(&pool, text("Midnight Rain")).await, vec![1]);
    // Artista: solo el artista «Midnight Jazz» reúne los tres tokens.
    assert_eq!(ids(&pool, text("Midnight Jazz")).await, vec![2]);
    // Álbum: «after» + «midnight» juntos, solo el álbum de T3.
    assert_eq!(ids(&pool, text("After Midnight")).await, vec![3]);
    // Género (término exacto de columna género).
    assert_eq!(ids(&pool, text("Ambient")).await, vec![5]);
    // ISRC con guiones: se normaliza y se encuentra.
    assert_eq!(ids(&pool, text("MD-NGHT-000123")).await.first(), Some(&7));
    assert_eq!(ids(&pool, text("md-nght-000123")).await.first(), Some(&7));
}

fn text(s: &str) -> LibraryQuery {
    let mut query = q();
    query.text = Some(s.to_owned());
    query
}

// ==========================================================================
// ISRC exacto: delante de la relevancia y sin prefijo
// ==========================================================================

#[tokio::test]
async fn isrc_exacto_va_delante_de_la_relevancia() {
    let pool = seed().await;
    // T6 lleva el mismo token en el TÍTULO (peso 10) y T7 en el ISRC (peso
    // 1): sin el boost exacto ganaría el título; con él, el ISRC exacto va
    // delante.
    assert_eq!(ids(&pool, text("MDNGHT000123")).await, vec![7, 6]);
}

// ==========================================================================
// Escape de caracteres especiales de FTS
// ==========================================================================

#[tokio::test]
async fn caracteres_especiales_de_fts_se_escapan_sin_error() {
    let pool = seed().await;
    // Comillas, paréntesis, palabras clave de FTS y asteriscos del usuario:
    // nada debe romper la consulta ni reinterpretarse como sintaxis.
    for text_input in [
        "Rain \"quoted\" (live)",
        "Sun\"rise",
        "Rain OR NOT NEAR",
        "Rain * : ^ -",
        "((",
        "\")\"",
    ] {
        let result = query_library(&pool, text(text_input)).await;
        assert!(result.is_ok(), "«{text_input}» no debe romper MATCH");
    }
    // «Rain» a secas sigue encontrando sus pistas tras los escapes.
    assert_eq!(ids(&pool, text("Rain")).await, vec![1, 9]);
}

// ==========================================================================
// Texto vacío: se usa el orden elegido
// ==========================================================================

#[tokio::test]
async fn texto_vacio_usa_el_orden_elegido() {
    let pool = seed().await;
    let mut query = q();
    query.sort = LibrarySortKey::Title;
    query.direction = SortDirection::Desc;
    let expected = ids(&pool, query.clone()).await; // texto None: orden elegido

    // Texto vacío y solo de espacios: mismo orden que sin texto.
    let mut vacio = query.clone();
    vacio.text = Some(String::new());
    assert_eq!(ids(&pool, vacio).await, expected);
    let mut espacios = query.clone();
    espacios.text = Some("   ".into());
    assert_eq!(ids(&pool, espacios.clone()).await, expected);
    // No es el orden por defecto (DateAdded): el elegido (título desc) manda.
    let mut sin_orden_elegido = q();
    sin_orden_elegido.text = Some(String::new());
    assert_ne!(
        ids(&pool, espacios.clone()).await,
        ids(&pool, sin_orden_elegido).await
    );

    // Con texto el orden manda la relevancia, no el elegido.
    let mut con_texto = query;
    con_texto.text = Some("Midnight".into());
    assert_eq!(ids(&pool, con_texto).await, vec![1, 2, 3, 4, 5]);
}

// ==========================================================================
// Búsqueda combinada con los filtros (no los sustituye)
// ==========================================================================

#[tokio::test]
async fn busqueda_se_combina_con_los_filtros() {
    let pool = seed().await;
    // Texto + favoritos: solo la favorita que coincide.
    let mut query = text("Midnight");
    query.favorites_only = true;
    assert_eq!(ids(&pool, query).await, vec![1]);
    // Texto + género exacto: acota entre las que coinciden por texto.
    let mut query = text("Midnight");
    query.genre = vec!["Blues Extra".into()];
    assert_eq!(ids(&pool, query).await, vec![2]);
    // Texto + filtro que excluye todo lo coincidente: vacío (AND, no OR).
    let mut query = text("Midnight");
    query.genre = vec!["Inexistente".into()];
    assert!(ids(&pool, query).await.is_empty());
    // Los contadores de la cabecera respetan la búsqueda combinada.
    let mut query = text("Midnight");
    query.favorites_only = true;
    let result = query_library(&pool, query.clone()).await.unwrap();
    assert_eq!(result.total, 1);
    let counts = query_library_counts(&pool, query).await.unwrap();
    assert_eq!(counts.total, 1);
}

// ==========================================================================
// #745: un prefijo encuentra al menos lo mismo que la palabra completa
// ==========================================================================

#[tokio::test]
async fn un_prefijo_encuentra_al_menos_lo_mismo_que_la_palabra_completa() {
    let pool = seed().await;
    sqlx::query("INSERT INTO tracks (id, title) VALUES (10, 'Nothing Else Matters')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at, is_liked) \
         VALUES (1, 10, NULL, 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Con el stemmer, «nothing» se indexaba como «noth» y «nothin» no lo hallaba.
    for word in ["Nothing", "Matters"] {
        for end in 2..=word.len() {
            let prefix = &word[..end];
            assert!(ids(&pool, text(prefix)).await.contains(&10), "{prefix:?}");
        }
    }
    // Todas las palabras son prefijo, no solo la que se está escribiendo.
    assert_eq!(ids(&pool, text("noth els matt")).await, vec![10]);
}

// ==========================================================================
// L-22: ordenar por calidad usa un rango numérico, no el texto del formato
// ==========================================================================

#[tokio::test]
async fn ordenar_por_calidad_pone_24_bit_sobre_cd_y_cd_sobre_mp3() {
    let pool = seed().await;
    // Alfabéticamente «MP3» quedaba encima de «FLAC» en orden descendente y
    // 16-bit empataba con 24-bit.
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path, file_format, bit_depth, sample_rate) VALUES \
         (2, '/m/2.mp3', 'MP3', NULL, 44100), \
         (3, '/m/3.flac', 'FLAC', 16, 44100), \
         (4, '/m/4.flac', 'FLAC', 24, 96000), \
         (5, '/m/5.flac', 'FLAC', 24, 192000)",
    )
    .execute(&pool)
    .await
    .unwrap();

    let mut query = q();
    query.sort = LibrarySortKey::Quality;
    query.direction = SortDirection::Desc;
    let ordered = ids(&pool, query).await;
    let pos = |id: i64| ordered.iter().position(|x| *x == id).unwrap();
    assert!(pos(5) < pos(4), "192 kHz antes que 96 kHz: {ordered:?}");
    assert!(pos(4) < pos(3), "24-bit antes que CD: {ordered:?}");
    assert!(pos(3) < pos(2), "CD antes que MP3: {ordered:?}");
}

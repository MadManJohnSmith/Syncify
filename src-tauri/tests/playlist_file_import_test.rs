//! FE-6 regression tests: import de playlists desde archivo (.m3u/.m3u8/.csv/.txt).
//!
//! Cubre el parser contra fixtures reales y `import_playlist_from_file_core`
//! contra el esquema real de migraciones: matching por ISRC, por ruta de
//! downloads, por título+artista y por título; dedupe intra-import; playlist
//! creada con posiciones 0..n-1 y track_count honesto; entradas sin match se
//! reportan (nunca se inventan pistas).

use syncify_tauri_lib::commands::{
    import_playlist_from_file_core, parse_m3u_content, parse_playlist_file,
    PLAYLIST_IMPORT_MATCH_FILE_PATH_SQL, PLAYLIST_IMPORT_MATCH_ISRC_SQL,
    PLAYLIST_IMPORT_MATCH_TITLE_ARTIST_SQL, PLAYLIST_IMPORT_MATCH_TITLE_SQL,
};

fn fixture_path(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/playlists_import")
        .join(name)
}

fn read_fixture(name: &str) -> String {
    let path = fixture_path(name);
    assert!(
        path.is_file(),
        "fixture {} debe existir en el checkout",
        path.display()
    );
    std::fs::read_to_string(&path).expect("no se pudo leer el fixture")
}

async fn create_test_db() -> sqlx::Pool<sqlx::Sqlite> {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    pool
}

/// Siembra: cuenta activa + biblioteca mínima para ejercitar cada vía de matching.
/// Devuelve (track_id_isrc, track_id_path, track_id_title_artist, track_id_title).
async fn seed_library(pool: &sqlx::Pool<sqlx::Sqlite>) -> (i64, i64, i64, i64) {
    // Las migraciones ya siembran services (spotify incluido); no re-insertar.
    let (service_id,): (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = 'spotify'")
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, is_active, credentials_json) \
         VALUES (1, ?, 'Test User', 1, '{}')",
    )
    .bind(service_id)
    .execute(pool)
    .await
    .unwrap();

    // Track A: matched por ISRC (también por título+artista; el ISRC gana).
    sqlx::query(
        "INSERT INTO tracks (id, title, isrc) VALUES (10, 'One More Time', 'USUM71100999')",
    )
    .execute(pool)
    .await
    .unwrap();
    // Track B: matched por file_path de downloads.
    sqlx::query("INSERT INTO tracks (id, title) VALUES (11, 'Real Path Song')")
        .execute(pool)
        .await
        .unwrap();
    // Track C: solo por título+artista primario.
    sqlx::query("INSERT INTO tracks (id, title) VALUES (12, 'Title Artist Match')")
        .execute(pool)
        .await
        .unwrap();
    // Track D: solo por título (artista del archivo no coincide).
    sqlx::query("INSERT INTO tracks (id, title) VALUES (13, 'Only Title Song')")
        .execute(pool)
        .await
        .unwrap();

    for (track_id, artist_name) in [
        (10, "Daft Punk"),
        (11, "Real Path Artist"),
        (12, "Collab Artist"),
        (13, "Some Other Band"),
    ] {
        sqlx::query("INSERT INTO artists (id, name) VALUES (?, ?)")
            .bind(track_id)
            .bind(artist_name)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(track_id)
        .bind(track_id)
        .execute(pool)
        .await
        .unwrap();
    }

    // downloads.file_path para el track B (misma relación que el export M3U).
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path) VALUES (11, '/music/library/real_path_song.mp3')",
    )
    .execute(pool)
    .await
    .unwrap();

    (10, 11, 12, 13)
}

#[tokio::test]
async fn test_fixture_m3u_matches_every_mechanism() {
    let pool = create_test_db().await;
    let (isrc_id, path_id, title_artist_id, title_id) = seed_library(&pool).await;

    let content = read_fixture("sample.m3u");
    let entries = parse_m3u_content(&content);
    assert_eq!(
        entries.len(),
        5,
        "fixture m3u: 3 rutas + 1 suelta + 1 EXTINF final sin ruta"
    );
    assert_eq!(entries[0].isrc.as_deref(), Some("USUM71100999"));
    assert!(entries[4].artist.is_none(), "EXTINF final no lleva artista");

    let result = import_playlist_from_file_core(&pool, "sample.m3u", &content, None, None)
        .await
        .expect("import must succeed");

    // Nombre por defecto = stem del archivo.
    assert_eq!(result.playlist_name, "sample");
    assert_eq!(result.total_entries, 5);
    assert_eq!(result.matched_count, 4);
    assert_eq!(
        result.unmatched,
        vec![syncify_tauri_lib::commands::UnmatchedImportedEntry {
            title: "Loose Song".to_string(),
            artist: Some("Loose Artist".to_string()),
        }]
    );

    // La playlist tiene exactamente las 4 pistas matched en orden 0..n-1.
    let rows: Vec<(i64, i64)> =
        sqlx::query_as("SELECT track_id, position FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC")
            .bind(result.playlist_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        rows,
        vec![
            (isrc_id, 0),
            (path_id, 1),
            (title_artist_id, 2),
            (title_id, 3),
        ],
        "cada vía de matching debe resolver al track correcto y en orden"
    );

    let (track_count, service_pid): (i64, String) =
        sqlx::query_as("SELECT track_count, service_playlist_id FROM playlists WHERE id = ?")
            .bind(result.playlist_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(track_count, 4, "track_count honesto");
    assert!(
        service_pid.starts_with("file_"),
        "service_playlist_id de import por archivo, got {}",
        service_pid
    );
}

#[tokio::test]
async fn test_fixture_repetitions_within_import() {
    let pool = create_test_db().await;
    seed_library(&pool).await;

    // PL00 (#153): el ISRC, el título+artista y la línea repetida resuelven a
    // la MISMA pista; las tres entradas se conservan como repeticiones.
    let content = "#EXTM3U\n\
                   #EXTINF:304,Daft Punk - One More Time\n\
                   # ISRC: USUM71100999\n\
                   /music/library/one_more_time.flac\n\
                   Daft Punk - One More Time\n\
                   Daft Punk - One More Time\n";
    let result = import_playlist_from_file_core(&pool, "dupes.m3u", content, None, None)
        .await
        .expect("import must succeed");

    assert_eq!(result.total_entries, 3);
    assert_eq!(
        result.matched_count, 3,
        "las 3 entradas enlazan, repeticiones incluidas"
    );
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT track_id, position FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(result.playlist_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![(10, 0), (10, 1), (10, 2)],
        "la repetición de la misma pista se conserva"
    );
    let (track_count,): (i64,) = sqlx::query_as("SELECT track_count FROM playlists WHERE id = ?")
        .bind(result.playlist_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(track_count, 3, "track_count cuenta las tres ocurrencias");
}

#[tokio::test]
async fn test_fixture_csv_with_header_and_quotes() {
    let pool = create_test_db().await;
    let (isrc_id, _path_id, title_artist_id, _title_id) = seed_library(&pool).await;

    let content = read_fixture("sample.csv");
    let entries = parse_playlist_file("sample.csv", &content).expect("parse ok");
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries[0].title, "Song, With Comma",
        "los campos entre comillas conservan comas"
    );

    let result = import_playlist_from_file_core(
        &pool,
        "sample.csv",
        &content,
        Some("Desde CSV".into()),
        None,
    )
    .await
    .expect("import must succeed");
    assert_eq!(
        result.playlist_name, "Desde CSV",
        "el nombre explícito gana"
    );
    assert_eq!(result.matched_count, 2, "isrc + título/artista");
    assert_eq!(result.unmatched.len(), 1);

    let first: (i64,) = sqlx::query_as(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC LIMIT 1",
    )
    .bind(result.playlist_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(first.0, isrc_id);
    let second: (i64,) = sqlx::query_as(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC LIMIT 1 OFFSET 1",
    )
    .bind(result.playlist_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(second.0, title_artist_id);
}

#[tokio::test]
async fn test_fixture_csv_headerless_and_txt() {
    let pool = create_test_db().await;
    let (_isrc_id, path_id, _title_artist_id, _title_id) = seed_library(&pool).await;

    // CSV sin cabecera: title,artist.
    let csv = read_fixture("headerless.csv");
    let result = import_playlist_from_file_core(&pool, "headerless.csv", &csv, None, None)
        .await
        .expect("import must succeed");
    assert_eq!(result.total_entries, 2);
    assert_eq!(result.matched_count, 1);
    assert_eq!(result.playlist_name, "headerless");

    // TXT: una pista por línea, con comentario y ruta de archivo.
    let txt = read_fixture("sample.txt");
    let entries = parse_playlist_file("sample.txt", &txt).expect("parse ok");
    assert_eq!(entries.len(), 4, "3 títulos + 1 ruta (comentario ignorado)");
    assert_eq!(entries[0].title, "Title Artist Match");
    assert_eq!(
        entries[3].file_path.as_deref(),
        Some("/music/library/real_path_song.mp3")
    );

    let result = import_playlist_from_file_core(&pool, "sample.txt", &txt, None, None)
        .await
        .expect("import must succeed");
    assert_eq!(
        result.matched_count, 3,
        "2 por título(+artista) + 1 por ruta"
    );
    let last: (i64,) = sqlx::query_as(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position DESC LIMIT 1",
    )
    .bind(result.playlist_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(last.0, path_id, "la ruta del txt enlaza via downloads");
}

#[tokio::test]
async fn test_import_errors_are_honest() {
    let pool = create_test_db().await;
    seed_library(&pool).await;

    // Formato no soportado.
    let err = import_playlist_from_file_core(&pool, "list.json", "[]", None, None)
        .await
        .unwrap_err();
    assert!(err.contains("PLAYLIST_FORMAT_UNSUPPORTED"), "got: {}", err);

    // Archivo sin pistas.
    let err = import_playlist_from_file_core(&pool, "empty.txt", "\n   \n", None, None)
        .await
        .unwrap_err();
    assert!(err.contains("PLAYLIST_FILE_EMPTY"), "got: {}", err);

    // Cuenta inexistente.
    let err = import_playlist_from_file_core(
        &pool,
        "sample.txt",
        read_fixture("sample.txt").as_str(),
        None,
        Some(999),
    )
    .await
    .unwrap_err();
    assert!(
        err.contains("PLAYLIST_ACCOUNT_REQUIRED"),
        "debe explicar que no hay cuenta, got: {}",
        err
    );
}

async fn explain_query_plan(
    pool: &sqlx::Pool<sqlx::Sqlite>,
    sql: &str,
    payload: &str,
) -> Vec<String> {
    let explain_sql = format!("EXPLAIN QUERY PLAN {sql}");
    let rows: Vec<(i64, i64, i64, String)> = sqlx::query_as(&explain_sql)
        .bind(payload)
        .fetch_all(pool)
        .await
        .expect("EXPLAIN QUERY PLAN must succeed");
    rows.into_iter().map(|(_, _, _, detail)| detail).collect()
}

#[tokio::test]
async fn test_batched_match_queries_use_index_seeks_no_table_scans() {
    let pool = create_test_db().await;
    seed_library(&pool).await;

    let cases: [(&str, &str, &str, &[&str]); 4] = [
        (
            "isrc",
            PLAYLIST_IMPORT_MATCH_ISRC_SQL,
            r#"["USUM71100999"]"#,
            &["idx_tracks_isrc_unique"],
        ),
        (
            "file_path",
            PLAYLIST_IMPORT_MATCH_FILE_PATH_SQL,
            r#"["/music/library/real_path_song.mp3"]"#,
            &["idx_downloads_path", "idx_downloads_unique_path"],
        ),
        (
            "title+artist",
            PLAYLIST_IMPORT_MATCH_TITLE_ARTIST_SQL,
            r#"[{"t":"title artist match","a":"collab artist"}]"#,
            &[
                "idx_tracks_title_search",
                "idx_artists_canonical_name_unique",
            ],
        ),
        (
            "title",
            PLAYLIST_IMPORT_MATCH_TITLE_SQL,
            r#"["only title song"]"#,
            &["idx_tracks_title_search"],
        ),
    ];

    for (label, sql, payload, expected_indexes) in cases {
        let details = explain_query_plan(&pool, sql, payload).await;
        let joined = details.join(" | ");

        assert!(
            !joined.contains("SCAN tracks"),
            "{label} query must not full-scan tracks; plan: {joined}"
        );
        assert!(
            !joined.contains("SCAN downloads"),
            "{label} query must not full-scan downloads; plan: {joined}"
        );
        assert!(
            !joined.contains("SCAN artists"),
            "{label} query must not full-scan artists; plan: {joined}"
        );
        assert!(
            expected_indexes.iter().any(|idx| joined.contains(idx)),
            "{label} query must seek one of {expected_indexes:?}; plan: {joined}"
        );
    }
}

#[tokio::test]
async fn test_large_fixture_matching_precedence_hyphenated_isrc_duplicates_and_speed() {
    let pool = create_test_db().await;
    let (service_id,): (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = 'spotify'")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, is_active, credentials_json) \
         VALUES (1, ?, 'Scale User', 1, '{}')",
    )
    .bind(service_id)
    .execute(&pool)
    .await
    .unwrap();

    // Seed 10,000 filler tracks inside a single transaction for realistic index scale.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        r#"
        WITH RECURSIVE cnt(n) AS (
            SELECT 1
            UNION ALL
            SELECT n + 1 FROM cnt WHERE n < 10000
        )
        INSERT INTO tracks (id, title, isrc)
        SELECT n, 'Catalog Track ' || n, printf('USCAT%07d', n) FROM cnt
        "#,
    )
    .execute(&mut *tx)
    .await
    .unwrap();

    // Specific tracks to test precedence, hyphenated ISRCs (normalized + legacy), and MIN(id) tie-breaking.
    // 20001: normalized ISRC
    sqlx::query(
        "INSERT INTO tracks (id, title, isrc) VALUES (20001, 'Precedence Song', 'USUM71100999')",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    // 20002: legacy hyphenated ISRC stored directly in tracks
    sqlx::query(
        "INSERT INTO tracks (id, title, isrc) VALUES (20002, 'Legacy Hyphen Song', 'GB-LEG-22-00111')",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    // 20003: matched by file_path
    sqlx::query("INSERT INTO tracks (id, title) VALUES (20003, 'Path Winner')")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path) VALUES (20003, '/music/scale/path_winner.flac')",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    // 20004 & 20005: same title, different artists (20004 has lower id, 20005 matches specific artist)
    sqlx::query("INSERT INTO tracks (id, title) VALUES (20004, 'Shared Title')")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO tracks (id, title) VALUES (20005, 'Shared Title')")
        .execute(&mut *tx)
        .await
        .unwrap();
    // 20006: same title and same artist as 20005, higher id -> 20005 must win by MIN(id)
    sqlx::query("INSERT INTO tracks (id, title) VALUES (20006, 'Shared Title')")
        .execute(&mut *tx)
        .await
        .unwrap();

    sqlx::query("INSERT INTO artists (id, name) VALUES (30001, 'Artist Alpha')")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO artists (id, name) VALUES (30002, 'Artist Beta')")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (20004, 30001, 'primary')",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (20005, 30002, 'primary')",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (20006, 30002, 'primary')",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Build an M3U playlist with:
    // - 520 matched entries (exercising chunked >500 matching and >500 playlist_tracks inserts):
    //   1. Hyphenated lowercase ISRC matching normalized DB row (precedence over file_path/title) -> 20001
    //   2. Hyphenated lowercase ISRC matching legacy hyphenated DB row -> 20002
    //   3. Missing ISRC, matching file_path (precedence over title) -> 20003
    //   4. Title + artist case-insensitive with tie-break MIN(id) -> 20005 (not 20004, not 20006)
    //   5. Title-only fallback with tie-break MIN(id) -> 20004
    //   6. Duplicate of entry 1 -> 20001
    //   7..520. 514 catalog tracks matched by title
    // - 500 unmatched entries (previously caused 1,500 full scans)
    let mut m3u = String::from("#EXTM3U\n");
    // Entry 1: ISRC wins over file_path and title
    m3u.push_str("#EXTINF:200,Artist Beta - Shared Title\n");
    m3u.push_str("# ISRC: us-um7-11-00999\n");
    m3u.push_str("/music/scale/path_winner.flac\n");
    // Entry 2: legacy hyphenated DB ISRC
    m3u.push_str("#EXTINF:200,Any Artist - Unrelated Title\n");
    m3u.push_str("# ISRC: gb-leg-22-00111\n");
    m3u.push_str("/music/scale/nonexistent.flac\n");
    // Entry 3: file_path wins over title
    m3u.push_str("#EXTINF:200,Artist Beta - Shared Title\n");
    m3u.push_str("/music/scale/path_winner.flac\n");
    // Entry 4: title + artist (case-insensitive) -> 20005
    m3u.push_str("  aRtIsT bEtA  -  sHaReD tItLe  \n");
    // Entry 5: title-only fallback (artist does not exist) -> MIN(id) = 20004
    m3u.push_str("Unknown Artist - SHARED TITLE\n");
    // Entry 6: duplicate of entry 1 -> 20001
    m3u.push_str("#EXTINF:200,Artist Beta - Shared Title\n");
    m3u.push_str("# ISRC: USUM71100999\n");
    m3u.push_str("/music/scale/other.flac\n");

    for n in 1..=514 {
        m3u.push_str(&format!("Catalog Track {n}\n"));
    }
    for n in 1..=500 {
        m3u.push_str(&format!("Missing Band {n} - Totally Missing Song {n}\n"));
    }

    let started = std::time::Instant::now();
    let result = import_playlist_from_file_core(
        &pool,
        "scale_test.m3u",
        &m3u,
        Some("Scale Playlist".into()),
        None,
    )
    .await
    .expect("large playlist import must succeed");
    let elapsed = started.elapsed();

    assert_eq!(result.total_entries, 1020);
    assert_eq!(result.matched_count, 520);
    assert_eq!(result.unmatched.len(), 500);
    assert!(
        elapsed < std::time::Duration::from_secs(5),
        "batched indexed import should finish quickly, took {:?}",
        elapsed
    );

    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT track_id, position FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(result.playlist_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 520);
    assert_eq!(
        &rows[..6],
        &[
            (20001, 0),
            (20002, 1),
            (20003, 2),
            (20005, 3),
            (20004, 4),
            (20001, 5),
        ],
        "precedence, hyphenated ISRCs, tie-breaking, and duplicates must match exactly"
    );
    assert_eq!(rows[6], (1, 6));
    assert_eq!(rows[519], (514, 519));
}

/// Las consultas por índice no ven títulos con espacios sobrantes ni ISRC con
/// guiones; esas filas deben casar igual y respetar el desempate por id menor.
#[tokio::test]
async fn test_unnormalized_library_rows_still_match() {
    let pool = create_test_db().await;
    for sql in [
        "INSERT INTO accounts (id, service_id, display_name, is_active) \
         SELECT 1, id, 'Import User', 1 FROM services WHERE name = 'tidal'",
        "INSERT INTO tracks (id, title, isrc) VALUES (101, 'Hyphen Song', 'GB-LEG-22-00111')",
        "INSERT INTO tracks (id, title) VALUES (102, ' Padded Title ')",
        "INSERT INTO tracks (id, title) VALUES (103, 'Padded Title')",
        "INSERT INTO tracks (id, title) VALUES (104, 'Padded Duet ')",
        "INSERT INTO artists (id, name) VALUES (201, 'Duet Artist')",
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES (104, 201, 'primary')",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }

    let m3u = "#EXTM3U\n#EXTINF:200,Someone - Something Else\n# ISRC: GBLEG2200111\n\
               /music/missing.flac\nPadded Title\nDuet Artist - padded duet\n";
    let result = import_playlist_from_file_core(&pool, "legacy.m3u", m3u, None, None)
        .await
        .expect("import must succeed");

    let track_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position",
    )
    .bind(result.playlist_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(track_ids, [101, 102, 104]);
}

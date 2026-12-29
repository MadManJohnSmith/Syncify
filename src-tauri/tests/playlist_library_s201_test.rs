//! S201 regression tests for the local-playlist listing + M3U export domain.
//!
//! The owner-visible bug: opening an imported playlist failed with
//! `Database error: no column found for name: favorite_at` because
//! `get_local_playlist_tracks` decoded rows into `LibraryTrack` without
//! selecting `t.favorite_at`. `fetch_local_playlist_tracks_page` executes the
//! REAL production SQL against an in-memory schema so any drift between the
//! SELECT column list and the required fields of `LibraryTrack` fails here.

mod common;

use common::resolve_sandbox_test_base;
use sqlx::sqlite::SqlitePoolOptions;
use syncify_tauri_lib::commands::{
    current_playlist_m3u8, delete_playlist_m3u8, export_playlist_file_core_with_bases,
    export_playlist_m3u_core, fetch_local_playlist_tracks_page, get_allowed_m3u_directories,
    m3u_playlist_file_stem, parse_playlist_file, rename_playlist_m3u8,
    write_playlist_m3u8_for_job_in_root, write_playlist_m3u8_to_library,
};

async fn create_test_db() -> sqlx::Pool<sqlx::Sqlite> {
    let pool = SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    // Schema covering every table/column referenced by
    // fetch_local_playlist_tracks_page (mirrors migrations 0002 + ALTERs).
    sqlx::query(
        r#"
        CREATE TABLE services (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE
        );
        CREATE TABLE accounts (
            id INTEGER PRIMARY KEY,
            service_id INTEGER REFERENCES services(id)
        );
        CREATE TABLE artists (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL
        );
        CREATE TABLE albums (
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            cover_art_url TEXT
        );
        CREATE TABLE tracks (
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            album_id INTEGER REFERENCES albums(id),
            duration_ms INTEGER,
            track_number INTEGER,
            disc_number INTEGER DEFAULT 1,
            isrc TEXT,
            genre TEXT,
            bpm REAL,
            musical_key TEXT,
            release_year INTEGER,
            explicit INTEGER DEFAULT 0,
            musicbrainz_id TEXT,
            is_favorite INTEGER NOT NULL DEFAULT 0,
            favorite_at TEXT,
            display_title TEXT,
            source_title TEXT,
            file_disambiguator TEXT
        );
        CREATE TABLE track_artists (
            track_id INTEGER REFERENCES tracks(id),
            artist_id INTEGER REFERENCES artists(id),
            role TEXT DEFAULT 'primary',
            PRIMARY KEY (track_id, artist_id, role)
        );
        CREATE TABLE track_sources (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER REFERENCES tracks(id),
            service_id INTEGER REFERENCES services(id),
            service_track_id TEXT NOT NULL,
            format TEXT,
            availability_status TEXT NOT NULL DEFAULT 'unknown_unchecked',
            UNIQUE(track_id, service_id)
        );
        CREATE TABLE library_entries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            account_id INTEGER REFERENCES accounts(id),
            track_id INTEGER REFERENCES tracks(id),
            UNIQUE(account_id, track_id)
        );
        CREATE TABLE playlists (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            library_m3u8 TEXT,
            deleted_at TEXT
        );
        CREATE TABLE playlist_tracks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            playlist_id INTEGER REFERENCES playlists(id),
            track_id INTEGER REFERENCES tracks(id),
            position INTEGER NOT NULL,
            added_at TEXT,
            UNIQUE(playlist_id, position)
        );
        CREATE TABLE downloads (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER UNIQUE REFERENCES tracks(id),
            source_service_id INTEGER REFERENCES services(id),
            file_path TEXT NOT NULL,
            file_format TEXT,
            effective_service TEXT,
            file_disambiguator TEXT,
            missing_since DATETIME
        );
        CREATE TABLE download_jobs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            kind TEXT NOT NULL,
            filter_json TEXT
        );
        CREATE TABLE download_queue (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER REFERENCES tracks(id),
            status TEXT DEFAULT 'queued'
        );
        CREATE TABLE lyrics (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER UNIQUE REFERENCES tracks(id),
            format TEXT NOT NULL DEFAULT 'plain',
            sync_level TEXT DEFAULT 'none',
            source TEXT,
            content TEXT NOT NULL DEFAULT '',
            language TEXT,
            embedded_in_file INTEGER DEFAULT 0,
            created_at TEXT DEFAULT CURRENT_TIMESTAMP
        );
        CREATE TABLE lyrics_versions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
            provider_id TEXT NOT NULL,
            language TEXT NOT NULL DEFAULT 'und',
            format TEXT NOT NULL,
            sync_level TEXT NOT NULL DEFAULT 'none',
            content TEXT NOT NULL,
            content_hash TEXT NOT NULL,
            embedded_in_file INTEGER NOT NULL DEFAULT 0,
            obtained_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            pinned_at TEXT,
            vocal_ttml TEXT,
            UNIQUE (track_id, provider_id, language, format, content_hash)
        );
        "#,
    )
    .execute(&pool)
    .await
    .expect("Schema init must succeed");

    pool
}

/// S201 Entregable 1d: the SELECT executed for playlist detail pages MUST
/// return every non-default field of `LibraryTrack`, including
/// `t.favorite_at`. Failing to select it makes sqlx's FromRow decode blow up
/// with `no column found for name: favorite_at` (the owner-reported error).
#[tokio::test]
async fn local_playlist_tracks_page_decodes_library_track_with_favorite_at() {
    let db = create_test_db().await;

    sqlx::query("INSERT INTO playlists (id, name) VALUES (1, 'Mix Importada')")
        .execute(&db)
        .await
        .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, is_favorite, favorite_at) \
         VALUES ('Song A', 180000, 1, '2026-01-02 03:04:05') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Artist A') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (1, ?, 0)")
        .bind(track_id)
        .execute(&db)
        .await
        .unwrap();

    let page = fetch_local_playlist_tracks_page(&db, 1, 0, 50, None, None)
        .await
        .expect("playlist page must decode into LibraryTrack");

    assert_eq!(page.len(), 1);
    let track = &page[0];
    assert_eq!(track.id, track_id);
    assert_eq!(track.title, "Song A");
    assert_eq!(track.artist_name.as_deref(), Some("Artist A"));
    assert_eq!(
        track.favorite_at.as_deref(),
        Some("2026-01-02 03:04:05"),
        "favorite_at must be selected and decoded"
    );

    // Pagination contract of the command: second page is empty.
    let page2 = fetch_local_playlist_tracks_page(&db, 1, 1, 50, None, None)
        .await
        .expect("offset paging must decode as well");
    assert!(page2.is_empty());
}

// ==============================================
// S201 - MODO A: export M3U con verificación stat() real
// ==============================================

/// Inserta una pista + su posición en la playlist y (opcional) su fila en downloads.
async fn seed_playlist_track(
    db: &sqlx::Pool<sqlx::Sqlite>,
    playlist_id: i64,
    position: i64,
    title: &str,
    duration_ms: Option<i64>,
    artist: Option<&str>,
    file_path: Option<&str>,
) -> i64 {
    let track_id: i64 = match duration_ms {
        Some(ms) => {
            sqlx::query_scalar("INSERT INTO tracks (title, duration_ms) VALUES (?, ?) RETURNING id")
                .bind(title)
                .bind(ms)
                .fetch_one(db)
                .await
                .unwrap()
        }
        None => sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(title)
            .fetch_one(db)
            .await
            .unwrap(),
    };
    if let Some(artist_name) = artist {
        let artist_id: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
                .bind(artist_name)
                .fetch_one(db)
                .await
                .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(track_id)
        .bind(artist_id)
        .execute(db)
        .await
        .unwrap();
    }
    if let Some(path) = file_path {
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'FLAC')",
        )
        .bind(track_id)
        .bind(path)
        .execute(db)
        .await
        .unwrap();
    }
    sqlx::query("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)")
        .bind(playlist_id)
        .bind(track_id)
        .bind(position)
        .execute(db)
        .await
        .unwrap();
    track_id
}

/// Modo A happy path: solo las pistas con archivo REAL en disco entran al M3U;
/// las faltantes se reportan con su motivo; formato #EXTM3U/#EXTINF/ruta.
#[tokio::test]
async fn export_m3u_verifies_real_files_and_reports_missing() {
    let db = create_test_db().await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let file_a = tmp.path().join("Song One.flac");
    let file_b = tmp.path().join("Song Two.flac");
    std::fs::write(&file_a, b"fakedata-a").unwrap();
    std::fs::write(&file_b, b"fakedata-b").unwrap();

    sqlx::query("INSERT INTO playlists (id, name) VALUES (7, 'Mix Local')")
        .execute(&db)
        .await
        .unwrap();

    seed_playlist_track(
        &db,
        7,
        0,
        "Song One",
        Some(180_000),
        Some("Artist One"),
        Some(file_a.to_str().unwrap()),
    )
    .await;
    // Archivo que NO existe en disco (fila BD huérfana).
    seed_playlist_track(
        &db,
        7,
        1,
        "Ghost Song",
        Some(200_000),
        Some("Artist Two"),
        Some(tmp.path().join("ghost.flac").to_str().unwrap()),
    )
    .await;
    // Sin artista y sin duración -> fallbacks "Unknown" / EXTINF:0.
    seed_playlist_track(
        &db,
        7,
        2,
        "Song Two",
        None,
        None,
        Some(file_b.to_str().unwrap()),
    )
    .await;
    // Sin fila en downloads -> sin_archivo_local.
    seed_playlist_track(
        &db,
        7,
        3,
        "Never Downloaded",
        Some(95_000),
        Some("Artist Three"),
        None,
    )
    .await;

    let result = export_playlist_m3u_core(&db, 7, None)
        .await
        .expect("export core must succeed");

    assert_eq!(result.playlist_name, "Mix Local");
    assert_eq!(result.total_tracks, 4);
    assert_eq!(result.verified_count, 2);
    assert_eq!(result.missing_count, 2);

    let mut reasons: Vec<(&str, &str)> = result
        .missing_tracks
        .iter()
        .map(|m| (m.title.as_str(), m.reason.as_str()))
        .collect();
    reasons.sort();
    assert_eq!(
        reasons,
        vec![
            ("Ghost Song", "archivo_no_encontrado"),
            ("Never Downloaded", "sin_archivo_local"),
        ]
    );

    // Contenido: SOLO verificadas, orden de posición, paridad CLI.
    let content = &result.m3u_content;
    assert!(content.starts_with("#EXTM3U\n"), "header must be #EXTM3U");
    assert!(
        content.contains(&format!(
            "#EXTINF:180,Artist One - Song One\n{}",
            file_a.display()
        )),
        "entry for verified Song One with absolute path, got:\n{}",
        content
    );
    assert!(
        content.contains(&format!(
            "#EXTINF:0,Unknown - Song Two\n{}",
            file_b.display()
        )),
        "duration NULL -> 0 and artist fallback 'Unknown', got:\n{}",
        content
    );
    assert!(
        !content.contains("ghost.flac"),
        "missing files must not appear in m3u"
    );
    assert!(
        !content.contains("Never Downloaded"),
        "unverified entries must be excluded"
    );

    // Orden por posición de playlist: Song One antes que Song Two.
    let idx_one = content.find("Song One").unwrap();
    let idx_two = content.find("Song Two").unwrap();
    assert!(idx_one < idx_two);
}

/// Con file_path el contenido verificado se escribe a disco real.
#[tokio::test]
async fn export_m3u_writes_verified_content_to_disk_when_path_given() {
    let db = create_test_db().await;
    // The M3U export path is confined by `get_allowed_m3u_directories()`, which
    // only reports Documents/Downloads/Audio when the runner provides
    // `$XDG_CONFIG_HOME/user-dirs.dirs`. Deriving the base from that resolver
    // keeps the test inside the sandbox it writes to, on every runner.
    let allowed_base =
        resolve_sandbox_test_base(&[get_allowed_m3u_directories()], "syncify_s201_tests");
    let _ = std::fs::create_dir_all(&allowed_base);
    let tmp = tempfile::Builder::new()
        .prefix("syncify_test_m3u_")
        .tempdir_in(&allowed_base)
        .expect("tempdir in allowed sandbox base");
    let file_a = tmp.path().join("real.flac");
    std::fs::write(&file_a, b"audio").unwrap();

    sqlx::query("INSERT INTO playlists (id, name) VALUES (5, 'Exportable')")
        .execute(&db)
        .await
        .unwrap();
    seed_playlist_track(
        &db,
        5,
        0,
        "Real Track",
        Some(61_000),
        Some("A B"),
        Some(file_a.to_str().unwrap()),
    )
    .await;

    let out_path = tmp.path().join("nested").join("playlist.m3u");
    let result = export_playlist_m3u_core(&db, 5, Some(out_path.to_string_lossy().into_owned()))
        .await
        .expect("write must succeed");

    assert_eq!(
        result.file_path.as_deref(),
        Some(out_path.to_str().unwrap())
    );
    let bytes = result.bytes_written.expect("bytes_written must be set");
    assert_eq!(bytes as usize, result.m3u_content.len());

    let on_disk = std::fs::read_to_string(&out_path).expect("file must exist on disk");
    assert_eq!(on_disk, result.m3u_content);
    assert_eq!(
        on_disk,
        format!(
            "#EXTM3U\n#EXTINF:61,A B - Real Track\n{}\n",
            file_a.display()
        )
    );
}

/// Protección: si NADA está verificado no se escribe un .m3u inútil/vacíó.
#[tokio::test]
async fn export_m3u_refuses_to_write_file_when_nothing_verified() {
    let db = create_test_db().await;
    let tmp = tempfile::tempdir().expect("tempdir");

    sqlx::query("INSERT INTO playlists (id, name) VALUES (6, 'Todo Falta')")
        .execute(&db)
        .await
        .unwrap();
    seed_playlist_track(
        &db,
        6,
        0,
        "Missing",
        Some(1000),
        Some("X"),
        Some(tmp.path().join("nope.flac").to_str().unwrap()),
    )
    .await;

    let out_path = tmp.path().join("out.m3u");
    let err = export_playlist_m3u_core(&db, 6, Some(out_path.to_string_lossy().into_owned()))
        .await
        .expect_err("must refuse to write when nothing verified");
    assert!(
        err.contains("No track has a downloaded file"),
        "unexpected error: {}",
        err
    );
    assert!(!out_path.exists(), "no file may be created");

    // Sin path (dry-run) sí es válido y reporta los conteos.
    let dry = export_playlist_m3u_core(&db, 6, None).await.unwrap();
    assert_eq!((dry.total_tracks, dry.verified_count), (1, 0));
}

/// PL03: el export no hereda el tope de 500 de la vista. Lee las 501
/// ocurrencias (incluida una repetición que cruza el límite de página) en el
/// orden de posición y verifica todas contra el mismo archivo real. Los
/// títulos no son monótonos: un ORDER BY title accidental no puede pasar.
#[tokio::test]
async fn export_m3u_includes_more_than_500_occurrences_in_position_order() {
    let db = create_test_db().await;
    let tmp = tempfile::tempdir().expect("tempdir");
    let file = tmp.path().join("real.flac");
    std::fs::write(&file, b"audio").unwrap();
    let path = file.to_str().unwrap();

    sqlx::query("INSERT INTO playlists (id, name) VALUES (42, 'Large Playlist')")
        .execute(&db)
        .await
        .unwrap();

    let mut repeated_track_id = 0;
    for position in 0..500 {
        let track_id = seed_playlist_track(
            &db,
            42,
            position,
            &format!("Track {:03}", (position * 37) % 500),
            Some((position + 1) * 1000),
            None,
            Some(path),
        )
        .await;
        if position == 499 {
            repeated_track_id = track_id;
        }
    }
    sqlx::query(
        "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (42, ?, 500)",
    )
    .bind(repeated_track_id)
    .execute(&db)
    .await
    .unwrap();

    let page_one = fetch_local_playlist_tracks_page(&db, 42, 0, 500, None, None)
        .await
        .expect("first page");
    let page_two = fetch_local_playlist_tracks_page(&db, 42, 500, 500, None, None)
        .await
        .expect("second page");
    assert_eq!(page_one.len(), 500);
    assert_eq!(page_two.len(), 1);
    assert_eq!(page_one[499].id, repeated_track_id);
    assert_eq!(page_two[0].id, repeated_track_id);
    assert_eq!(page_two[0].position, Some(500));

    let result = export_playlist_m3u_core(&db, 42, None)
        .await
        .expect("large export must succeed");
    assert_eq!(result.total_tracks, 501);
    assert_eq!(result.verified_count, 501);
    assert_eq!(result.missing_count, 0);

    let mut expected = String::from("#EXTM3U\n");
    for position in 0..501 {
        let source_position = position.min(499);
        let title_index = (source_position * 37) % 500;
        expected.push_str(&format!(
            "#EXTINF:{},Unknown - Track {title_index:03}\n{}\n",
            source_position + 1,
            file.display()
        ));
    }
    assert_eq!(result.m3u_content, expected);
}

// ==============================================
// #874 - .m3u8 automático al cerrar una descarga de playlist
// ==============================================

async fn seed_download_job(db: &sqlx::Pool<sqlx::Sqlite>, kind: &str, playlist_id: i64) -> i64 {
    sqlx::query_scalar("INSERT INTO download_jobs (kind, filter_json) VALUES (?, ?) RETURNING id")
        .bind(kind)
        .bind(format!(r#"{{"playlistId":{playlist_id}}}"#))
        .fetch_one(db)
        .await
        .unwrap()
}

fn library_root() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("syncify_874_")
        .tempdir()
        .expect("tempdir")
}

fn write_audio(root: &std::path::Path, relative: &str) -> std::path::PathBuf {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"audio").unwrap();
    path
}

/// Criterio de #874: un job de playlist con pistas completadas deja el .m3u8
/// con rutas relativas a `Playlists/`, en el orden de la playlist; la pista
/// fallida (fichero inexistente) y la que no tiene descarga no aparecen.
#[tokio::test]
async fn playlist_job_close_writes_m3u8_with_relative_paths_in_playlist_order() {
    let db = create_test_db().await;
    let root = library_root();
    let file_two = write_audio(root.path(), "Artist B/Album Y/02 Song Two.flac");
    let file_one = write_audio(root.path(), "Artist A/Album X/01 Song One.flac");

    sqlx::query("INSERT INTO playlists (id, name) VALUES (9, 'Mix: Road/Trip?')")
        .execute(&db)
        .await
        .unwrap();
    seed_playlist_track(
        &db,
        9,
        0,
        "Song Two",
        Some(61_000),
        Some("Artist B"),
        file_two.to_str(),
    )
    .await;
    seed_playlist_track(
        &db,
        9,
        1,
        "Song Failed",
        Some(1_000),
        Some("Artist C"),
        root.path().join("Artist C/never-downloaded.flac").to_str(),
    )
    .await;
    seed_playlist_track(
        &db,
        9,
        2,
        "Song No Download",
        Some(1_000),
        Some("Artist D"),
        None,
    )
    .await;
    seed_playlist_track(
        &db,
        9,
        3,
        "Song One",
        Some(185_500),
        Some("Artist A"),
        file_one.to_str(),
    )
    .await;
    let job_id = seed_download_job(&db, "playlist", 9).await;

    let written = write_playlist_m3u8_for_job_in_root(&db, job_id, root.path())
        .await
        .expect("la escritura no falla")
        .expect("hay pistas en disco: se escribe el fichero");

    let playlists_dir = root.path().join("Playlists").canonicalize().unwrap();
    assert_eq!(written, playlists_dir.join("Mix_ Road_Trip_.m3u8"));
    let on_disk = std::fs::read_to_string(&written).expect("el .m3u8 existe y es UTF-8");
    assert_eq!(
        on_disk,
        "#EXTM3U\n\
         #EXTINF:61,Artist B - Song Two\n\
         ../Artist B/Album Y/02 Song Two.flac\n\
         #EXTINF:185,Artist A - Song One\n\
         ../Artist A/Album X/01 Song One.flac\n"
    );
    assert!(!on_disk.contains('\\'), "separador `/` también en Windows");
}

/// Volver a cerrar un job de la misma playlist reescribe el mismo fichero: no
/// lo duplica ni deja temporales, y recoge las pistas nuevas.
#[tokio::test]
async fn playlist_job_close_rewrites_the_same_m3u8_instead_of_duplicating() {
    let db = create_test_db().await;
    let root = library_root();
    let file_one = write_audio(root.path(), "Artist A/Album X/01 Song One.flac");

    sqlx::query("INSERT INTO playlists (id, name) VALUES (3, 'Rewrite Me')")
        .execute(&db)
        .await
        .unwrap();
    seed_playlist_track(
        &db,
        3,
        0,
        "Song One",
        Some(60_000),
        Some("Artist A"),
        file_one.to_str(),
    )
    .await;
    let first_job = seed_download_job(&db, "playlist", 3).await;
    let first = write_playlist_m3u8_for_job_in_root(&db, first_job, root.path())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&first)
            .unwrap()
            .matches("#EXTINF")
            .count(),
        1
    );

    let file_two = write_audio(root.path(), "Artist A/Album X/02 Song Two.flac");
    seed_playlist_track(
        &db,
        3,
        1,
        "Song Two",
        Some(120_000),
        Some("Artist A"),
        file_two.to_str(),
    )
    .await;
    let second_job = seed_download_job(&db, "playlist", 3).await;
    let second = write_playlist_m3u8_for_job_in_root(&db, second_job, root.path())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(first, second, "mismo fichero");
    let content = std::fs::read_to_string(&second).unwrap();
    assert_eq!(content.matches("#EXTINF").count(), 2);
    assert!(content.contains("../Artist A/Album X/02 Song Two.flac"));
    let entries: Vec<_> = std::fs::read_dir(second.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        entries.len(),
        1,
        "sin duplicados ni temporales: {entries:?}"
    );
}

/// Dos playlists distintas con el mismo nombre no comparten fichero: la de
/// menor id local conserva `<nombre>.m3u8` y la otra usa ` [<id>]`. Reescribir
/// una mantiene su fichero y actualiza solo su contenido.
#[tokio::test]
async fn homonymous_playlists_write_distinct_m3u8_files_idempotently() {
    let db = create_test_db().await;
    let root = library_root();
    let file_a = write_audio(root.path(), "Artist A/Album A/01 A.flac");
    let file_b = write_audio(root.path(), "Artist B/Album B/01 B.flac");

    sqlx::query("INSERT INTO playlists (id, name) VALUES (7, 'Same Name'), (8, 'Same Name')")
        .execute(&db)
        .await
        .unwrap();
    seed_playlist_track(
        &db,
        7,
        0,
        "Song A",
        Some(60_000),
        Some("Artist A"),
        file_a.to_str(),
    )
    .await;
    seed_playlist_track(
        &db,
        8,
        0,
        "Song B",
        Some(61_000),
        Some("Artist B"),
        file_b.to_str(),
    )
    .await;
    let first_job = seed_download_job(&db, "playlist", 7).await;
    let second_job = seed_download_job(&db, "playlist", 8).await;

    let first = write_playlist_m3u8_for_job_in_root(&db, first_job, root.path())
        .await
        .unwrap()
        .unwrap();
    let second = write_playlist_m3u8_for_job_in_root(&db, second_job, root.path())
        .await
        .unwrap()
        .unwrap();

    let playlists_dir = root.path().join("Playlists").canonicalize().unwrap();
    assert_eq!(first, playlists_dir.join("Same Name.m3u8"));
    assert_eq!(second, playlists_dir.join("Same Name [8].m3u8"));
    assert_ne!(first, second);
    let first_content = std::fs::read_to_string(&first).unwrap();
    let second_content = std::fs::read_to_string(&second).unwrap();
    assert!(first_content.contains("Song A"));
    assert!(!first_content.contains("Song B"));
    assert!(second_content.contains("Song B"));
    assert!(!second_content.contains("Song A"));

    // Reescribir la primera añade su pista nueva en el MISMO fichero y deja
    // intacto el de la homónima.
    let file_a2 = write_audio(root.path(), "Artist A/Album A/02 A2.flac");
    seed_playlist_track(
        &db,
        7,
        1,
        "Song A2",
        Some(62_000),
        Some("Artist A"),
        file_a2.to_str(),
    )
    .await;
    let rewrite_job = seed_download_job(&db, "playlist", 7).await;
    let rewrite = write_playlist_m3u8_for_job_in_root(&db, rewrite_job, root.path())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rewrite, first, "la misma playlist reutiliza su fichero");
    let rewritten = std::fs::read_to_string(&rewrite).unwrap();
    assert_eq!(rewritten.matches("#EXTINF").count(), 2);
    assert!(rewritten.contains("Song A2"));
    assert_eq!(std::fs::read_to_string(&second).unwrap(), second_content);

    let entries: Vec<_> = std::fs::read_dir(playlists_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(entries.len(), 2, "un fichero por playlist: {entries:?}");
}

// ==============================================
// #888 - renombrar o borrar no deja .m3u8 huérfanos
// ==============================================

/// Playlist `id` con una pista descargada y su `.m3u8` ya escrito.
async fn playlist_with_m3u8(
    db: &sqlx::Pool<sqlx::Sqlite>,
    root: &std::path::Path,
    id: i64,
    name: &str,
) {
    let song = format!("Song {id}");
    let audio = write_audio(root, &format!("Artist/Album/{song}.flac"));
    sqlx::query("INSERT INTO playlists (id, name) VALUES (?, ?)")
        .bind(id)
        .bind(name)
        .execute(db)
        .await
        .unwrap();
    seed_playlist_track(
        db,
        id,
        0,
        &song,
        Some(60_000),
        Some("Artist"),
        audio.to_str(),
    )
    .await;
    write_playlist_m3u8_to_library(db, id, root)
        .await
        .unwrap()
        .expect("fichero escrito");
}

/// Nombre y contenido de cada fichero de `Playlists/`.
fn m3u8_files(root: &std::path::Path) -> std::collections::BTreeMap<String, String> {
    std::fs::read_dir(root.join("Playlists"))
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().into_owned(),
                std::fs::read_to_string(entry.path()).unwrap(),
            )
        })
        .collect()
}

/// Lo que hacen los comandos: apuntar el fichero, cambiar la fila y ajustarlo.
async fn rename(db: &sqlx::Pool<sqlx::Sqlite>, root: &std::path::Path, id: i64, name: &str) {
    let previous = current_playlist_m3u8(db, id, root).await.unwrap();
    sqlx::query("UPDATE playlists SET name = ? WHERE id = ?")
        .bind(name)
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    if let Some(previous) = previous {
        rename_playlist_m3u8(db, id, &previous, root).await.unwrap();
    }
}

async fn delete(db: &sqlx::Pool<sqlx::Sqlite>, root: &std::path::Path, id: i64) {
    let previous = current_playlist_m3u8(db, id, root).await.unwrap();
    sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query("DELETE FROM playlists WHERE id = ?")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    if let Some(previous) = previous {
        delete_playlist_m3u8(db, id, &previous, root).await.unwrap();
    }
}

#[tokio::test]
async fn renaming_or_deleting_a_playlist_leaves_no_orphan_m3u8() {
    let db = create_test_db().await;
    let root = library_root();
    playlist_with_m3u8(&db, root.path(), 1, "Road").await;
    // Escrito antes de la 0156: la fila no lo tiene apuntado.
    sqlx::query("UPDATE playlists SET library_m3u8 = NULL")
        .execute(&db)
        .await
        .unwrap();

    rename(&db, root.path(), 1, "Trip").await;
    let files = m3u8_files(root.path());
    assert_eq!(files.keys().collect::<Vec<_>>(), ["Trip.m3u8"]);
    assert!(files["Trip.m3u8"].contains("Song 1"));

    delete(&db, root.path(), 1).await;
    assert!(m3u8_files(root.path()).is_empty());
}

#[tokio::test]
async fn a_rename_onto_another_playlists_name_keeps_both_files() {
    let db = create_test_db().await;
    let root = library_root();
    playlist_with_m3u8(&db, root.path(), 1, "Road").await;
    playlist_with_m3u8(&db, root.path(), 2, "Mix").await;

    // La de menor id se queda con «Mix.m3u8»; la otra pasa a «Mix [2].m3u8».
    rename(&db, root.path(), 1, "Mix").await;
    let files = m3u8_files(root.path());
    assert_eq!(
        files.keys().collect::<Vec<_>>(),
        ["Mix [2].m3u8", "Mix.m3u8"]
    );
    assert!(files["Mix.m3u8"].contains("Song 1"));
    assert!(files["Mix [2].m3u8"].contains("Song 2"));

    delete(&db, root.path(), 1).await;
    let files = m3u8_files(root.path());
    assert_eq!(files.keys().collect::<Vec<_>>(), ["Mix [2].m3u8"]);
}

/// La cabecera `#EXTM3U` es de cualquier reproductor, no prueba que el fichero
/// sea de Syncify: solo lo prueban la fila que lo apunta o el mismo contenido.
#[tokio::test]
async fn a_file_syncify_did_not_write_is_never_deleted_or_replaced_by_a_rename() {
    let db = create_test_db().await;
    let root = library_root();
    playlist_with_m3u8(&db, root.path(), 2, "Road").await;
    let mine = "#EXTM3U\n../mine.flac\n";
    std::fs::write(root.path().join("Playlists/Notes.m3u8"), mine).unwrap();
    sqlx::query("INSERT INTO playlists (id, name) VALUES (1, 'Notes'), (3, 'No file')")
        .execute(&db)
        .await
        .unwrap();

    delete(&db, root.path(), 1).await;
    // Sin fichero previo, renombrar no crea uno.
    rename(&db, root.path(), 3, "Still no file").await;
    rename(&db, root.path(), 2, "Notes").await;

    let files = m3u8_files(root.path());
    assert_eq!(
        files.keys().collect::<Vec<_>>(),
        ["Notes [2].m3u8", "Notes.m3u8"]
    );
    assert_eq!(files["Notes.m3u8"], mine);
}

/// Con el disco de música desconectado no hay pistas que verificar, y aun así
/// los dos ficheros siguen a sus playlists con el contenido que tenían.
#[tokio::test]
async fn a_rename_without_the_audio_files_moves_the_lists_as_they_were() {
    let db = create_test_db().await;
    let root = library_root();
    playlist_with_m3u8(&db, root.path(), 1, "Road").await;
    playlist_with_m3u8(&db, root.path(), 2, "Mix").await;
    std::fs::remove_dir_all(root.path().join("Artist")).unwrap();

    rename(&db, root.path(), 1, "Mix").await;

    let files = m3u8_files(root.path());
    assert_eq!(
        files.keys().collect::<Vec<_>>(),
        ["Mix [2].m3u8", "Mix.m3u8"]
    );
    assert!(files["Mix.m3u8"].contains("Song 1"));
    assert!(files["Mix [2].m3u8"].contains("Song 2"));
}

/// «Mix [2]» es a la vez el nombre de la playlist 3 y el sufijo que le toca a la
/// 2: cada una acaba con el suyo y la escritura termina.
#[tokio::test]
async fn a_playlist_named_like_a_suffix_gets_its_own_file() {
    let db = create_test_db().await;
    let root = library_root();
    playlist_with_m3u8(&db, root.path(), 3, "Mix [2]").await;
    playlist_with_m3u8(&db, root.path(), 1, "Mix").await;
    playlist_with_m3u8(&db, root.path(), 2, "Mix").await;

    let files = m3u8_files(root.path());
    assert_eq!(files.len(), 3, "{files:?}");
    assert!(files["Mix.m3u8"].contains("Song 1"));
    assert!(files["Mix [2].m3u8"].contains("Song 2"));
    assert!(files["Mix [2] [3].m3u8"].contains("Song 3"));
}

/// El proveedor renombró la 1 y su fichero viejo sigue apuntado; la 2 toma ese
/// nombre y la 1 pasa al suyo.
#[tokio::test]
async fn a_stale_record_gives_way_to_the_playlist_that_has_the_name() {
    let db = create_test_db().await;
    let root = library_root();
    playlist_with_m3u8(&db, root.path(), 1, "Mix").await;
    sqlx::query("UPDATE playlists SET name = 'Other' WHERE id = 1")
        .execute(&db)
        .await
        .unwrap();
    playlist_with_m3u8(&db, root.path(), 2, "Mix").await;

    let files = m3u8_files(root.path());
    assert_eq!(files.keys().collect::<Vec<_>>(), ["Mix.m3u8", "Other.m3u8"]);
    assert!(files["Mix.m3u8"].contains("Song 2"));
    assert!(files["Other.m3u8"].contains("Song 1"));
}

/// El temporal del `.m3u8` se crea en exclusiva: un symlink preexistente con
/// ese nombre no se sigue ni se sobrescribe; se elimina la entrada y el fichero
/// externo queda intacto.
#[cfg(unix)]
#[tokio::test]
async fn m3u8_temp_symlink_is_removed_without_touching_its_target() {
    let db = create_test_db().await;
    let root = library_root();
    let file = write_audio(root.path(), "Artist A/Album X/01 Song One.flac");

    sqlx::query("INSERT INTO playlists (id, name) VALUES (6, 'Symlink Mix')")
        .execute(&db)
        .await
        .unwrap();
    seed_playlist_track(
        &db,
        6,
        0,
        "Song One",
        Some(60_000),
        Some("Artist A"),
        file.to_str(),
    )
    .await;
    let job_id = seed_download_job(&db, "playlist", 6).await;

    let outside = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(outside.path(), b"do not touch").unwrap();
    let playlists_dir = root.path().join("Playlists");
    std::fs::create_dir_all(&playlists_dir).unwrap();
    let tmp = playlists_dir.join(".Symlink Mix.m3u8.tmp");
    std::os::unix::fs::symlink(outside.path(), &tmp).unwrap();

    let written = write_playlist_m3u8_for_job_in_root(&db, job_id, root.path())
        .await
        .unwrap()
        .expect("el .m3u8 se escribe");

    assert_eq!(
        std::fs::read(outside.path()).unwrap(),
        b"do not touch",
        "el destino del symlink no se toca"
    );
    assert_eq!(
        written,
        playlists_dir
            .canonicalize()
            .unwrap()
            .join("Symlink Mix.m3u8")
    );
    assert!(written.exists());
    assert!(
        std::fs::symlink_metadata(&tmp).is_err(),
        "el temporal no queda"
    );
}

/// Un job que no es de playlist no escribe nada; una playlist sin ninguna
/// pista en disco tampoco deja un fichero vacío.
#[tokio::test]
async fn playlist_m3u8_is_not_written_for_other_jobs_or_when_nothing_exists_on_disk() {
    let db = create_test_db().await;
    let root = library_root();
    let file_one = write_audio(root.path(), "Artist A/Album X/01 Song One.flac");

    sqlx::query("INSERT INTO playlists (id, name) VALUES (4, 'Not Mine')")
        .execute(&db)
        .await
        .unwrap();
    seed_playlist_track(
        &db,
        4,
        0,
        "Song One",
        Some(60_000),
        Some("Artist A"),
        file_one.to_str(),
    )
    .await;
    let album_job = seed_download_job(&db, "album", 4).await;
    assert!(
        write_playlist_m3u8_for_job_in_root(&db, album_job, root.path())
            .await
            .unwrap()
            .is_none()
    );

    sqlx::query("INSERT INTO playlists (id, name) VALUES (5, 'Nothing Yet')")
        .execute(&db)
        .await
        .unwrap();
    seed_playlist_track(
        &db,
        5,
        0,
        "Song Failed",
        Some(60_000),
        Some("Artist A"),
        root.path().join("missing.flac").to_str(),
    )
    .await;
    let empty_job = seed_download_job(&db, "playlist", 5).await;
    assert!(
        write_playlist_m3u8_for_job_in_root(&db, empty_job, root.path())
            .await
            .unwrap()
            .is_none()
    );
    assert!(!root.path().join("Playlists").exists(), "nada que escribir");
}

#[test]
fn playlist_file_stem_is_a_single_safe_path_component() {
    assert_eq!(m3u_playlist_file_stem("Mix: Road/Trip?"), "Mix_ Road_Trip_");
    assert_eq!(m3u_playlist_file_stem("  ..hidden..  "), "hidden");
    assert_eq!(m3u_playlist_file_stem("***"), "___");
    assert_eq!(m3u_playlist_file_stem(" . "), "playlist");
    assert_eq!(m3u_playlist_file_stem("Ñandú ☀ 日本語"), "Ñandú ☀ 日本語");
    assert_eq!(
        m3u_playlist_file_stem(&"x".repeat(300)).chars().count(),
        120
    );
}

#[tokio::test]
async fn export_playlist_file_exports_cloud_only_playlist_to_csv_json_and_txt_with_roundtrip() {
    let db = create_test_db().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let allowed = vec![dir.path().to_path_buf()];

    sqlx::query("INSERT INTO playlists (id, name) VALUES (42, 'Cloud Mix')")
        .execute(&db)
        .await
        .unwrap();

    // Seed cloud-only tracks (no rows in downloads, no local files on disk).
    let t1 = seed_playlist_track(
        &db,
        42,
        0,
        "Hello, \"World\"",
        Some(185_000),
        Some("Artist, One"),
        None,
    )
    .await;
    sqlx::query("UPDATE tracks SET isrc = 'USRC17607839' WHERE id = ?")
        .bind(t1)
        .execute(&db)
        .await
        .unwrap();

    let t2 = seed_playlist_track(
        &db,
        42,
        1,
        "Midnight Drive",
        Some(240_000),
        Some("Synth Wave"),
        None,
    )
    .await;
    sqlx::query("UPDATE tracks SET isrc = 'GBAYE0601498' WHERE id = ?")
        .bind(t2)
        .execute(&db)
        .await
        .unwrap();

    // Formula-leading value to verify spreadsheet neutralization.
    seed_playlist_track(&db, 42, 2, "=SUM(A1:A2)", Some(90_000), None, None).await;

    // 1. CSV export + RFC 4180 quoting + formula neutralization + round-trip parse.
    let csv_path = dir.path().join("cloud_mix.csv");
    let csv_res = export_playlist_file_core_with_bases(
        &db,
        42,
        csv_path.to_string_lossy().to_string(),
        allowed.clone(),
    )
    .await
    .expect("cloud-only CSV export must succeed");
    assert_eq!(csv_res.format, "csv");
    assert_eq!(csv_res.track_count, 3);
    assert!(csv_res.bytes_written > 0);

    let csv_content = std::fs::read_to_string(&csv_path).unwrap();
    let csv_lines: Vec<&str> = csv_content.lines().collect();
    assert_eq!(csv_lines[0], "title,artist,duration_ms,isrc,file_path");
    assert_eq!(
        csv_lines[1],
        "\"Hello, \"\"World\"\"\",\"Artist, One\",185000,USRC17607839,"
    );
    assert_eq!(
        csv_lines[2],
        "Midnight Drive,Synth Wave,240000,GBAYE0601498,"
    );
    assert_eq!(csv_lines[3], "'=SUM(A1:A2),,90000,,");

    let parsed_csv = parse_playlist_file("cloud_mix.csv", &csv_content)
        .expect("exported CSV must round-trip through parse_playlist_file");
    assert_eq!(parsed_csv.len(), 3);
    assert_eq!(parsed_csv[0].title, "Hello, \"World\"");
    assert_eq!(parsed_csv[0].artist.as_deref(), Some("Artist, One"));
    assert_eq!(parsed_csv[0].duration_ms, Some(185_000));
    assert_eq!(parsed_csv[0].isrc.as_deref(), Some("USRC17607839"));
    assert_eq!(parsed_csv[1].title, "Midnight Drive");
    assert_eq!(parsed_csv[1].artist.as_deref(), Some("Synth Wave"));

    // 2. JSON export
    let json_path = dir.path().join("cloud_mix.json");
    let json_res = export_playlist_file_core_with_bases(
        &db,
        42,
        json_path.to_string_lossy().to_string(),
        allowed.clone(),
    )
    .await
    .expect("cloud-only JSON export must succeed");
    assert_eq!(json_res.format, "json");
    assert_eq!(json_res.track_count, 3);

    let json_content = std::fs::read_to_string(&json_path).unwrap();
    let parsed_json: serde_json::Value = serde_json::from_str(&json_content).unwrap();
    assert_eq!(parsed_json["playlist_id"], 42);
    assert_eq!(parsed_json["playlist_name"], "Cloud Mix");
    assert_eq!(parsed_json["track_count"], 3);
    assert_eq!(parsed_json["tracks"][0]["title"], "Hello, \"World\"");
    assert_eq!(parsed_json["tracks"][1]["isrc"], "GBAYE0601498");
    assert!(parsed_json["tracks"][0]["file_path"].is_null());

    // 3. TXT export + round-trip parse
    let txt_path = dir.path().join("cloud_mix.txt");
    let txt_res = export_playlist_file_core_with_bases(
        &db,
        42,
        txt_path.to_string_lossy().to_string(),
        allowed,
    )
    .await
    .expect("cloud-only TXT export must succeed");
    assert_eq!(txt_res.format, "txt");
    assert_eq!(txt_res.track_count, 3);

    let txt_content = std::fs::read_to_string(&txt_path).unwrap();
    let txt_lines: Vec<&str> = txt_content.lines().collect();
    assert_eq!(txt_lines[0], "Artist, One - Hello, \"World\"");
    assert_eq!(txt_lines[1], "Synth Wave - Midnight Drive");
    assert_eq!(txt_lines[2], "=SUM(A1:A2)");

    let parsed_txt = parse_playlist_file("cloud_mix.txt", &txt_content)
        .expect("exported TXT must round-trip through parse_playlist_file");
    assert_eq!(parsed_txt.len(), 3);
    assert_eq!(parsed_txt[0].artist.as_deref(), Some("Artist, One"));
    assert_eq!(parsed_txt[0].title, "Hello, \"World\"");
    assert_eq!(parsed_txt[1].artist.as_deref(), Some("Synth Wave"));
    assert_eq!(parsed_txt[1].title, "Midnight Drive");
    assert_eq!(parsed_txt[2].artist, None);
    assert_eq!(parsed_txt[2].title, "=SUM(A1:A2)");
}

#[tokio::test]
async fn export_playlist_file_rejects_empty_playlist_and_disallowed_extensions() {
    let db = create_test_db().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let allowed = vec![dir.path().to_path_buf()];

    sqlx::query("INSERT INTO playlists (id, name) VALUES (99, 'Empty List')")
        .execute(&db)
        .await
        .unwrap();

    // Empty playlist must fail without writing an empty file.
    let empty_csv = dir.path().join("empty.csv");
    let err = export_playlist_file_core_with_bases(
        &db,
        99,
        empty_csv.to_string_lossy().to_string(),
        allowed.clone(),
    )
    .await
    .expect_err("empty playlist must return an error");
    assert!(err.contains("no tracks"), "unexpected error: {err}");
    assert!(
        !empty_csv.exists(),
        "must not create file for empty playlist"
    );

    // Disallowed extension must be rejected.
    seed_playlist_track(&db, 99, 0, "Track 1", Some(120_000), Some("Artist"), None).await;
    let bad_ext = dir.path().join("export.exe");
    let ext_err = export_playlist_file_core_with_bases(
        &db,
        99,
        bad_ext.to_string_lossy().to_string(),
        allowed,
    )
    .await
    .expect_err("disallowed extension must be rejected");
    assert!(
        ext_err.contains("aren't allowed"),
        "unexpected extension error: {ext_err}"
    );
    assert!(
        !bad_ext.exists(),
        "must not create file for disallowed extension"
    );
}

#[tokio::test]
async fn bulk_id_and_queue_commands_respect_domain_predicates_and_order() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    let (spotify_id,): (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = 'spotify'")
        .fetch_one(&db)
        .await
        .unwrap();
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active, credentials_json) \
         VALUES (?, 'Bulk User', 1, '{}') RETURNING id",
    )
    .bind(spotify_id)
    .fetch_one(&db)
    .await
    .unwrap();
    let artist_id: i64 =
        sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Bulk Artist') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, cover_art_url) VALUES ('Bulk Album', 'https://img/a.jpg') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();

    // Seed 4 tracks:
    // t1: favorite, downloaded, has lyrics
    // t2: favorite, missing download (no downloads row), missing lyrics
    // t3: not favorite, missing download (missing_since set), missing lyrics
    // t4: merged into t1 (must be excluded from live queries)
    let t1: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, is_favorite, favorite_at, explicit) \
         VALUES ('Alpha', ?, 180000, 1, '2026-01-01 00:00:00', 1) RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&db)
    .await
    .unwrap();
    let t2: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, is_favorite, favorite_at) \
         VALUES ('Beta', ?, 200000, 1, '2026-01-02 00:00:00') RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&db)
    .await
    .unwrap();
    let t3: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, is_favorite) \
         VALUES ('Gamma', ?, 210000, 0) RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&db)
    .await
    .unwrap();
    let t4: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, is_favorite, favorite_at) \
         VALUES ('Merged', ?, 150000, 1, '2026-01-03 00:00:00') RETURNING id",
    )
    .bind(album_id)
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_merges (source_track_id, target_track_id, reason, status, evidence_json) \
         VALUES (?, ?, 'isrc', 'applied', '{}')",
    )
    .bind(t4)
    .bind(t1)
    .execute(&db)
    .await
    .unwrap();

    for tid in [t1, t2, t3, t4] {
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(tid)
        .bind(artist_id)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id, format) \
             VALUES (?, ?, ?, 'FLAC')",
        )
        .bind(tid)
        .bind(spotify_id)
        .bind(format!("sp_{tid}"))
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO library_entries (account_id, track_id) VALUES (?, ?)")
            .bind(account_id)
            .bind(tid)
            .execute(&db)
            .await
            .unwrap();
    }

    // t1 has an active download; t3 has a missing download (missing_since IS NOT NULL).
    sqlx::query("INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, '/tmp/t1.flac', 'FLAC')")
        .bind(t1)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path, file_format, missing_since) \
         VALUES (?, '/tmp/t3.flac', 'FLAC', '2026-01-05 00:00:00')",
    )
    .bind(t3)
    .execute(&db)
    .await
    .unwrap();

    // t1 has active lyrics.
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, content) VALUES (?, 'lrc', 'line', '[00:01.00]hi')",
    )
    .bind(t1)
    .execute(&db)
    .await
    .unwrap();

    // Playlist with duplicate occurrence: [t2, t1, t3, t2]
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name) VALUES (?, 'pl_bulk', 'Bulk PL') RETURNING id",
    )
    .bind(account_id)
    .fetch_one(&db)
    .await
    .unwrap();
    for (pos, tid) in [t2, t1, t3, t2].iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(playlist_id)
        .bind(tid)
        .bind(pos as i64)
        .execute(&db)
        .await
        .unwrap();
    }

    // 1. Missing lyrics IDs: t2 and t3 (t1 has lyrics, t4 is merged).
    let missing_lyrics = syncify_tauri_lib::commands::fetch_missing_lyrics_track_ids(&db)
        .await
        .expect("fetch_missing_lyrics_track_ids must succeed");
    assert_eq!(missing_lyrics, vec![t2, t3]);

    // 2. Favorite track IDs: t2 (newer favorite_at) and t1 (t4 is merged, t3 not favorite).
    let favorite_ids = syncify_tauri_lib::commands::query_favorite_track_ids(&db)
        .await
        .expect("query_favorite_track_ids must succeed");
    assert_eq!(favorite_ids, vec![t2, t1]);

    // 3. Playlist missing download IDs: t2 and t3 deduplicated in playlist order (t1 is downloaded).
    let missing_dl =
        syncify_tauri_lib::commands::query_playlist_missing_download_track_ids(&db, playlist_id)
            .await
            .expect("query_playlist_missing_download_track_ids must succeed");
    assert_eq!(missing_dl, vec![t2, t3]);

    // 4. Artist track IDs: matches query_library_artist_tracks_inner live_where + artist_track order.
    let paginated_artist = syncify_tauri_lib::commands::query_library_artist_tracks_inner(
        &db,
        syncify_tauri_lib::commands::ArtistTracksQuery {
            artist_id,
            limit: Some(100),
            offset: 0,
        },
    )
    .await
    .expect("query_library_artist_tracks_inner must succeed");
    let expected_artist_ids: Vec<i64> = paginated_artist.tracks.iter().map(|t| t.id).collect();
    let artist_ids = syncify_tauri_lib::commands::get_artist_track_ids_inner(&db, artist_id)
        .await
        .expect("get_artist_track_ids_inner must succeed");
    assert_eq!(artist_ids, expected_artist_ids);

    // 5. Playlist queue tracks: preserves duplicate occurrences in position order.
    let pl_queue = syncify_tauri_lib::commands::query_playlist_queue_tracks(&db, playlist_id)
        .await
        .expect("query_playlist_queue_tracks must succeed");
    assert_eq!(
        pl_queue.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![t2, t1, t3, t2]
    );
    assert_eq!(pl_queue[1].artist_name.as_deref(), Some("Bulk Artist"));
    assert_eq!(pl_queue[1].album_name.as_deref(), Some("Bulk Album"));
    assert_eq!(pl_queue[1].explicit, Some(true));

    // 6. Favorite queue tracks: matches favorite order and lightweight projection.
    let fav_queue = syncify_tauri_lib::commands::perform_get_favorite_queue_tracks(
        &db,
        None,
        &syncify_tauri_lib::commands::FavoritesFilter::default(),
    )
    .await
    .expect("perform_get_favorite_queue_tracks must succeed");
    assert_eq!(
        fav_queue.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![t2, t1]
    );

    // 7. Artist queue tracks: matches query_library_artist_tracks_inner in canonical title order.
    let artist_queue = syncify_tauri_lib::commands::get_artist_queue_tracks_inner(&db, artist_id)
        .await
        .expect("get_artist_queue_tracks_inner must succeed");
    assert_eq!(
        artist_queue.iter().map(|r| r.id).collect::<Vec<_>>(),
        expected_artist_ids
    );

    // 8. Subquery pagination in fetch_local_playlist_tracks_page returns exact middle slice.
    let page = fetch_local_playlist_tracks_page(&db, playlist_id, 1, 2, None, None)
        .await
        .expect("fetch_local_playlist_tracks_page must succeed");
    assert_eq!(page.iter().map(|r| r.id).collect::<Vec<_>>(), vec![t1, t3]);
    assert_eq!(
        page.iter().map(|r| r.position).collect::<Vec<_>>(),
        vec![Some(1), Some(2)]
    );
}

#[tokio::test]
async fn bulk_id_queries_meet_latency_targets_on_30k_tracks() {
    let db = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    let (spotify_id,): (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = 'spotify'")
        .fetch_one(&db)
        .await
        .unwrap();
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active, credentials_json) \
         VALUES (?, 'Bench User', 1, '{}') RETURNING id",
    )
    .bind(spotify_id)
    .fetch_one(&db)
    .await
    .unwrap();
    let playlist_10k: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name) VALUES (?, 'pl_10k', '10k') RETURNING id",
    )
    .bind(account_id)
    .fetch_one(&db)
    .await
    .unwrap();
    let playlist_30k: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name) VALUES (?, 'pl_30k', '30k') RETURNING id",
    )
    .bind(account_id)
    .fetch_one(&db)
    .await
    .unwrap();

    // Seed 30,000 tracks in a single transaction for fast setup.
    let mut tx = db.begin().await.unwrap();
    sqlx::query(
        r#"
        WITH RECURSIVE seq(n) AS (
            SELECT 1
            UNION ALL
            SELECT n + 1 FROM seq WHERE n < 30000
        )
        INSERT INTO tracks (id, title, duration_ms)
        SELECT n, 'Track ' || n, 180000 FROM seq
        "#,
    )
    .execute(&mut *tx)
    .await
    .unwrap();

    // Mark half the tracks as having lyrics and half as downloaded.
    sqlx::query(
        r#"
        WITH RECURSIVE seq(n) AS (
            SELECT 1
            UNION ALL
            SELECT n + 1 FROM seq WHERE n < 15000
        )
        INSERT INTO lyrics (track_id, format, sync_level, content)
        SELECT n, 'plain', 'none', 'words' FROM seq
        "#,
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        r#"
        WITH RECURSIVE seq(n) AS (
            SELECT 1
            UNION ALL
            SELECT n + 1 FROM seq WHERE n < 15000
        )
        INSERT INTO downloads (track_id, file_path, file_format)
        SELECT n, '/tmp/' || n || '.flac', 'FLAC' FROM seq
        "#,
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        r#"
        WITH RECURSIVE seq(n) AS (
            SELECT 1
            UNION ALL
            SELECT n + 1 FROM seq WHERE n < 10000
        )
        INSERT INTO playlist_tracks (playlist_id, track_id, position)
        SELECT ?, n + 10000, n - 1 FROM seq
        "#,
    )
    .bind(playlist_10k)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        r#"
        WITH RECURSIVE seq(n) AS (
            SELECT 1
            UNION ALL
            SELECT n + 1 FROM seq WHERE n < 30000
        )
        INSERT INTO playlist_tracks (playlist_id, track_id, position)
        SELECT ?, n, n - 1 FROM seq
        "#,
    )
    .bind(playlist_30k)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let t0 = std::time::Instant::now();
    let missing_lyrics = syncify_tauri_lib::commands::fetch_missing_lyrics_track_ids(&db)
        .await
        .expect("missing lyrics benchmark must succeed");
    let lyrics_ms = t0.elapsed().as_millis();
    eprintln!(
        "[bench] fetch_missing_lyrics_track_ids(30k) = {lyrics_ms}ms ({} rows)",
        missing_lyrics.len()
    );
    assert_eq!(missing_lyrics.len(), 15_000);
    let lyrics_budget_ms: u128 = if cfg!(debug_assertions) { 200 } else { 100 };
    assert!(
        lyrics_ms < lyrics_budget_ms,
        "fetch_missing_lyrics_track_ids took {lyrics_ms}ms on 30,000 tracks (budget < {lyrics_budget_ms}ms)"
    );

    let t1 = std::time::Instant::now();
    let missing_10k =
        syncify_tauri_lib::commands::query_playlist_missing_download_track_ids(&db, playlist_10k)
            .await
            .expect("10k playlist missing download benchmark must succeed");
    let pl10k_ms = t1.elapsed().as_millis();
    eprintln!(
        "[bench] query_playlist_missing_download_track_ids(10k) = {pl10k_ms}ms ({} rows)",
        missing_10k.len()
    );
    assert_eq!(missing_10k.len(), 5_000);
    let pl10k_budget_ms: u128 = if cfg!(debug_assertions) { 150 } else { 50 };
    assert!(
        pl10k_ms < pl10k_budget_ms,
        "query_playlist_missing_download_track_ids took {pl10k_ms}ms on 10,000 tracks (budget < {pl10k_budget_ms}ms)"
    );

    let t2 = std::time::Instant::now();
    let missing_30k =
        syncify_tauri_lib::commands::query_playlist_missing_download_track_ids(&db, playlist_30k)
            .await
            .expect("30k playlist missing download benchmark must succeed");
    let pl30k_ms = t2.elapsed().as_millis();
    eprintln!(
        "[bench] query_playlist_missing_download_track_ids(30k) = {pl30k_ms}ms ({} rows)",
        missing_30k.len()
    );
    assert_eq!(missing_30k.len(), 15_000);
    let pl30k_budget_ms: u128 = if cfg!(debug_assertions) { 250 } else { 50 };
    assert!(
        pl30k_ms < pl30k_budget_ms,
        "query_playlist_missing_download_track_ids took {pl30k_ms}ms on 30,000 tracks (budget < {pl30k_budget_ms}ms)"
    );
}

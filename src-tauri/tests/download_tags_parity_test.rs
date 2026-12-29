//! Lo que una descarga o una importación deja en el fichero y en la biblioteca,
//! igual para cualquier servicio: contenedor FLAC completo, etiquetas que la BD
//! ya conoce, fila de `downloads` medida y recopilaciones que no se funden solo
//! por llamarse igual. Sin red y con datos inventados.

mod synthetic_media;

use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use syncify_tauri_lib::import_cache::ImportCache;
use syncify_tauri_lib::services::catalog_upsert::{
    get_or_create_album_by_upc_or_title, upsert_spotify_album,
};
use syncify_tauri_lib::services::download_replaygain::{apply_to_new_download, refresh_album_gain};
use syncify_tauri_lib::services::enriched_file_tags::{retag_file_from_db, RetagOutcome};
use syncify_tauri_lib::services::spotify::SpotifyAlbum;
use syncify_tauri_lib::services::tag_writer::{apply_flac_tags, FlacMetadata};
use synthetic_media::{build_flac, SAMPLE_RATE};
use tempfile::TempDir;

async fn library() -> SqlitePool {
    syncify_tauri_lib::db::test_migrated_memory_pool().await
}

/// FLAC de un segundo como lo entrega un proveedor que lo genera al vuelo: sin
/// MD5 de audio ni `SEEKTABLE`.
fn streamed_flac(dir: &TempDir, name: &str) -> PathBuf {
    let path = dir.path().join(name);
    let mut bytes = build_flac(u64::from(SAMPLE_RATE));
    bytes[26..42].fill(0);
    std::fs::write(&path, bytes).unwrap();
    path
}

fn values(path: &Path, key: &str) -> Vec<String> {
    let tag = metaflac::Tag::read_from_path(path).unwrap();
    tag.vorbis_comments()
        .and_then(|comments| comments.get(key).cloned())
        .unwrap_or_default()
}

/// `(MD5 presente, SEEKTABLE presente)`.
fn container(path: &Path) -> (bool, bool) {
    let tag = metaflac::Tag::read_from_path(path).unwrap();
    let md5 = tag.get_streaminfo().unwrap().md5.iter().any(|b| *b != 0);
    let table = tag
        .blocks()
        .any(|b| matches!(b, metaflac::Block::SeekTable(t) if !t.seekpoints.is_empty()));
    (md5, table)
}

async fn artist(db: &SqlitePool, name: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(name)
        .fetch_one(db)
        .await
        .unwrap()
}

/// Pista descargada por `service`, en un álbum con sello, UPC y 14 pistas.
async fn downloaded_track(db: &SqlitePool, path: &Path, service: &str) -> i64 {
    let number: i64 = sqlx::query_scalar("SELECT COUNT(*) + 1 FROM tracks")
        .fetch_one(db)
        .await
        .unwrap();
    let artist_id = artist(db, &format!("Artista {number}")).await;
    let album_id: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, label, upc, declared_total_tracks, cover_art_url)
         VALUES ('Álbum Ficticio', 'Sello Ficticio', ?, 14, 'https://covers.invalid/a.jpg')
         RETURNING id",
    )
    .bind(format!("{number:012}"))
    .fetch_one(db)
    .await
    .unwrap();
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, track_number, isrc, release_year, genre)
         VALUES ('Canción', ?, 3, ?, 1999, 'Rock') RETURNING id",
    )
    .bind(album_id)
    .bind(format!("ZZAAA99{number:05}"))
    .fetch_one(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path, file_format, effective_service)
         VALUES (?, ?, 'FLAC', ?)",
    )
    .bind(track_id)
    .bind(path.to_string_lossy().as_ref())
    .bind(service)
    .execute(db)
    .await
    .unwrap();
    track_id
}

#[tokio::test]
async fn a_new_download_leaves_with_a_complete_flac_container() {
    let db = library().await;
    sqlx::query("UPDATE audio_processing_settings SET replay_gain_mode = 'off'")
        .execute(&db)
        .await
        .unwrap();
    let dir = TempDir::new().unwrap();
    let path = streamed_flac(&dir, "a.flac");
    let track = downloaded_track(&db, &path, "tidal").await;
    assert_eq!(container(&path), (false, false));

    assert!(apply_to_new_download(&db, track, &path).await);

    assert_eq!(container(&path), (true, true));
    assert!(!apply_to_new_download(&db, track, &path).await);
}

/// Antes, 100 fijo en Tidal y 0 en Qobuz para la misma información.
#[tokio::test]
async fn every_service_measures_completeness_and_hash_the_same_way() {
    let db = library().await;
    let dir = TempDir::new().unwrap();
    let mut records: Vec<(i64, Option<String>)> = Vec::new();
    for (service, written_by_the_pipeline) in [("tidal", 100), ("qobuz", 0)] {
        let path = streamed_flac(&dir, &format!("{service}.flac"));
        let track = downloaded_track(&db, &path, service).await;
        sqlx::query("UPDATE downloads SET metadata_completeness = ? WHERE track_id = ?")
            .bind(written_by_the_pipeline)
            .bind(track)
            .execute(&db)
            .await
            .unwrap();

        refresh_album_gain(&db, track).await;

        records.push(
            sqlx::query_as(
                "SELECT metadata_completeness, file_hash FROM downloads WHERE track_id = ?",
            )
            .bind(track)
            .fetch_one(&db)
            .await
            .unwrap(),
        );
    }
    assert_eq!(records[0].0, records[1].0, "misma información, misma nota");
    assert!(
        (1..100).contains(&records[0].0),
        "falta el MBID: {records:?}"
    );
    assert!(records
        .iter()
        .all(|(_, hash)| hash.as_deref().is_some_and(|h| h.len() == 64)));
}

/// Un fichero de una versión anterior, sin lo que la biblioteca ya sabe.
fn old_download(path: &Path) {
    let meta = FlacMetadata {
        title: "Canción".into(),
        artist: "Artista".into(),
        album: "Álbum Ficticio".into(),
        ..Default::default()
    };
    apply_flac_tags(path, &meta).unwrap();
    let mut tag = metaflac::Tag::read_from_path(path).unwrap();
    let comments = tag.vorbis_comments_mut();
    comments.set("ALBUM", vec!["Álbum Ficticio "]);
    comments.set("RELEASEDATE", vec!["1999-05-04"]);
    comments.set("GENRE", vec!["Chanson francesa"]);
    comments.set(
        "PERFORMER",
        vec!["Ana Pérez (guitar)", "Editorial Ficticia (music publisher)"],
    );
    tag.save().unwrap();
}

#[tokio::test]
async fn enriching_again_repairs_a_file_that_was_already_downloaded() {
    let db = library().await;
    let dir = TempDir::new().unwrap();
    let path = streamed_flac(&dir, "old.flac");
    old_download(&path);
    let track = downloaded_track(&db, &path, "tidal").await;

    let RetagOutcome::Written { fields } = retag_file_from_db(&db, track).await.unwrap() else {
        panic!("había etiquetas que escribir");
    };

    for field in ["barcode", "track_total", "label", "date", "streaminfo_md5"] {
        assert!(fields.contains(&field), "{field}: {fields:?}");
    }
    assert_eq!(values(&path, "BARCODE"), ["000000000001"]);
    assert_eq!(values(&path, "TRACKTOTAL"), ["14"]);
    assert_eq!(values(&path, "LABEL"), ["Sello Ficticio"]);
    assert_eq!(values(&path, "DATE"), ["1999-05-04"]);
    assert_eq!(values(&path, "ALBUM"), ["Álbum Ficticio"]);
    assert_eq!(values(&path, "GENRE"), ["Chanson française"]);
    assert_eq!(values(&path, "PERFORMER"), ["Ana Pérez (guitar)"]);
    assert_eq!(container(&path), (true, true));

    assert_eq!(
        retag_file_from_db(&db, track).await.unwrap(),
        RetagOutcome::AlreadyUpToDate
    );
}

#[tokio::test]
async fn another_edition_and_the_users_own_files_keep_their_values() {
    let db = library().await;
    let dir = TempDir::new().unwrap();

    // El fichero es de otro disco que el álbum de la biblioteca.
    let path = streamed_flac(&dir, "other.flac");
    old_download(&path);
    let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
    tag.vorbis_comments_mut()
        .set("ALBUM", vec!["Otro Disco Distinto"]);
    tag.save().unwrap();
    let track = downloaded_track(&db, &path, "tidal").await;
    retag_file_from_db(&db, track).await.unwrap();
    for key in ["BARCODE", "TRACKTOTAL", "LABEL"] {
        assert_eq!(values(&path, key), Vec::<String>::new(), "{key}");
    }

    // Un fichero importado se completa, pero no se le corrige nada.
    sqlx::query("UPDATE metadata_preferences SET write_enriched_tags_to_external = 1")
        .execute(&db)
        .await
        .unwrap();
    let path = streamed_flac(&dir, "mine.flac");
    old_download(&path);
    let track = downloaded_track(&db, &path, "local").await;
    retag_file_from_db(&db, track).await.unwrap();
    assert_eq!(values(&path, "GENRE"), ["Chanson francesa"]);
    assert_eq!(values(&path, "PERFORMER").len(), 2);
    assert_eq!(values(&path, "TRACKTOTAL"), ["14"]);
}

fn compilation(id: &str, date: &str, total: i32, upc: Option<&str>) -> SpotifyAlbum {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "name": "Greatest Hits",
        "album_type": "compilation",
        "release_date": date,
        "total_tracks": total,
        "external_ids": {"upc": upc},
        "artists": [{"id": "va", "name": "Various Artists"}],
    }))
    .unwrap()
}

#[tokio::test]
async fn compilations_that_only_share_the_title_are_different_albums() {
    let db = library().await;
    let someone = artist(&db, "Artista Uno").await;
    // Un «Greatest Hits» de un solo artista marcado como recopilación.
    let own: i64 = sqlx::query_scalar(
        "INSERT INTO albums (title, is_compilation) VALUES ('Greatest Hits', 1) RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(own)
        .bind(someone)
        .execute(&db)
        .await
        .unwrap();

    let nineties = compilation("sp-90", "1995-02-01", 20, Some("000000000090"));
    let eighties = compilation("sp-80", "1985", 12, Some("000000000080"));
    let first = upsert_spotify_album(&db, &nineties, someone).await.unwrap();
    let second = upsert_spotify_album(&db, &eighties, someone).await.unwrap();
    assert_ne!(first, own);
    assert_ne!(second, own);
    assert_ne!(first, second);

    // La misma edición vuelve a su álbum, aunque la fecha llegue menos precisa.
    let again = compilation("sp-90", "1995", 20, None);
    assert_eq!(
        upsert_spotify_album(&db, &again, someone).await.unwrap(),
        first
    );
}

#[tokio::test]
async fn an_import_keeps_a_compilation_whole_and_its_homonyms_apart() {
    let db = library().await;
    let va = artist_id_of_various(&db).await;
    let (one, two) = (artist(&db, "Uno").await, artist(&db, "Dos").await);
    let mut cache = ImportCache::new();
    let mut albums = Vec::new();
    for (performer, date) in [(va, "1995"), (one, "1995"), (two, "1995"), (va, "1985")] {
        albums.push(
            cache
                .get_or_create_album_with_compilation(
                    &db,
                    "Greatest Hits",
                    "Greatest Hits",
                    performer,
                    Some(date),
                    None,
                    true,
                )
                .await
                .unwrap(),
        );
    }
    assert_eq!(albums[0], albums[1]);
    assert_eq!(albums[0], albums[2]);
    assert_ne!(albums[0], albums[3]);
}

async fn artist_id_of_various(db: &SqlitePool) -> i64 {
    syncify_tauri_lib::import_cache::get_or_create_canonical_various_artists(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn an_identified_album_of_another_artist_is_not_adopted_by_its_title() {
    let db = library().await;
    let (one, two) = (artist(&db, "Uno").await, artist(&db, "Dos").await);
    let mut albums = Vec::new();
    for (performer, upc) in [
        (one, Some("000000000001")),
        (two, Some("000000000002")),
        (two, None),
        (one, None),
    ] {
        albums.push(
            get_or_create_album_by_upc_or_title(&db, "Homónimo", performer, upc, None, None)
                .await
                .unwrap(),
        );
    }
    assert_ne!(albums[0], albums[1]);
    assert_eq!(albums[2], albums[1]);
    assert_eq!(albums[3], albums[0]);
}

//! Ediciones mezcladas y exportación de un álbum (0167): subida desde 0166 y
//! vista previa, aplicar y deshacer sobre ficheros de audio reales en un
//! directorio temporal.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use id3::TagLike;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::full_album::{build_full_album_tracklist, AlbumCache};
use syncify_tauri_lib::services::album_editions::{
    load_context, save_preference, save_track_version, EditionPreference,
};
use syncify_tauri_lib::services::album_export::{
    apply_export, last_operation, plan_export, undo_export, ExportItem, ExportPlan,
};
use syncify_tauri_lib::services::catalog_search::{CatalogAlbumTrack, CatalogSearchGateway};

mod synthetic_media;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

fn migrator_through(max_version: i64) -> Migrator {
    Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|migration| migration.version <= max_version)
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    }
}

async fn pool_at(dir: &Path, version: i64) -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .connect_with(
            SqliteConnectOptions::new()
                .filename(dir.join("library.db"))
                .create_if_missing(true),
        )
        .await
        .expect("pool");
    migrator_through(version).run(&pool).await.expect("migrate");
    pool
}

struct Library {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: SqlitePool,
    artist: i64,
    /// «Album»: pistas 1 y 2.
    standard: i64,
    /// «Album (Deluxe)»: una copia confirmada de la 2 y la 3 (bonus).
    deluxe: i64,
    one: i64,
    two: i64,
    two_deluxe: i64,
    bonus: i64,
}

async fn album(db: &SqlitePool, artist: i64, title: &str) -> i64 {
    let id: i64 = sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(db)
        .await
        .expect("album");
    sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
        .bind(id)
        .bind(artist)
        .execute(db)
        .await
        .expect("album artist");
    id
}

#[derive(Default, Clone, Copy)]
struct Seed<'a> {
    title: &'a str,
    number: i64,
    print: Option<&'a str>,
    explicit: bool,
    duration_ms: Option<i64>,
}

fn seed(title: &str, number: i64) -> Seed<'_> {
    Seed {
        title,
        number,
        ..Seed::default()
    }
}

async fn track(db: &SqlitePool, artist: i64, album: i64, seed: Seed<'_>) -> i64 {
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, track_number, disc_number, duration_ms, \
         acoustid_fingerprint, explicit) VALUES (?, ?, ?, 1, ?, ?, ?) RETURNING id",
    )
    .bind(seed.title)
    .bind(album)
    .bind(seed.number)
    .bind(seed.duration_ms.unwrap_or(200_000))
    .bind(seed.print)
    .bind(seed.explicit)
    .fetch_one(db)
    .await
    .expect("track");
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(id)
        .bind(artist)
        .execute(db)
        .await
        .expect("track artist");
    id
}

fn flac(path: &Path, album: &str, number: i64) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
    std::fs::write(path, synthetic_media::build_flac(4_096)).expect("flac");
    let mut tag = metaflac::Tag::read_from_path(path).expect("tag");
    let comments = tag.vorbis_comments_mut();
    comments.set("ALBUM", vec![album]);
    comments.set("ALBUMARTIST", vec!["Band"]);
    comments.set("TRACKNUMBER", vec![format!("{number}")]);
    comments.set("GENRE", vec!["Rock"]);
    tag.save().expect("save tags");
}

async fn download(db: &SqlitePool, track: i64, path: &Path) {
    sqlx::query("INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, ?)")
        .bind(track)
        .bind(path.to_string_lossy().as_ref())
        .bind(path.extension().map(|e| e.to_string_lossy().to_uppercase()))
        .execute(db)
        .await
        .expect("download");
}

async fn library() -> Library {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = pool_at(dir.path(), i64::MAX).await;
    let root = dir.path().join("Music");
    std::fs::create_dir_all(&root).expect("root");
    let root = std::fs::canonicalize(root).expect("canonical root");
    let artist: i64 = sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Band') RETURNING id")
        .fetch_one(&db)
        .await
        .expect("artist");
    let standard = album(&db, artist, "Album").await;
    let deluxe = album(&db, artist, "Album (Deluxe)").await;
    let one = track(&db, artist, standard, seed("One", 1)).await;
    let two_seed = Seed {
        print: Some("print-two"),
        ..seed("Two", 2)
    };
    let two = track(&db, artist, standard, two_seed).await;
    let two_deluxe = track(&db, artist, deluxe, two_seed).await;
    let bonus = track(&db, artist, deluxe, seed("Bonus", 2)).await;

    let library = Library {
        _dir: dir,
        root,
        db,
        artist,
        standard,
        deluxe,
        one,
        two,
        two_deluxe,
        bonus,
    };
    let std_dir = library.root.join("Band/Album");
    let dlx_dir = library.root.join("Band/Album (Deluxe)");
    for (id, path, title, number) in [
        (one, std_dir.join("01 - One.flac"), "Album", 1),
        (two, std_dir.join("02 - Two.flac"), "Album", 2),
        (
            two_deluxe,
            dlx_dir.join("02 - Two.flac"),
            "Album (Deluxe)",
            2,
        ),
        (bonus, dlx_dir.join("02 - Bonus.flac"), "Album (Deluxe)", 2),
    ] {
        flac(&path, title, number);
        download(&library.db, id, &path).await;
    }
    std::fs::write(std_dir.join("01 - One.lrc"), "[00:00.00]one").expect("lrc");
    std::fs::write(std_dir.join("cover.jpg"), synthetic_media::build_jpeg()).expect("cover");
    library
}

fn relative(library: &Library, path: &str) -> String {
    Path::new(path)
        .strip_prefix(&library.root)
        .expect("inside the library")
        .to_string_lossy()
        .replace('\\', "/")
}

fn moves(library: &Library, plan: &ExportPlan) -> Vec<(String, String)> {
    let mut moves: Vec<(String, String)> = plan
        .items
        .iter()
        .map(|i| {
            (
                relative(library, &i.old_path),
                relative(library, &i.new_path),
            )
        })
        .collect();
    moves.sort();
    moves
}

fn vorbis(path: &Path, key: &str) -> Option<String> {
    metaflac::Tag::read_from_path(path)
        .expect("flac tags")
        .vorbis_comments()
        .and_then(|c| c.get(key))
        .map(|v| v.join("; "))
}

/// Cada fichero de la biblioteca con sus etiquetas de álbum y número.
fn snapshot(root: &Path) -> Vec<(String, Option<String>, Option<String>, Option<String>)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("dir").flatten() {
            if entry.path().is_dir() {
                walk(&entry.path(), out);
            } else {
                out.push(entry.path());
            }
        }
    }
    let mut files = Vec::new();
    walk(root, &mut files);
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let name = path
                .strip_prefix(root)
                .expect("relative")
                .to_string_lossy()
                .into_owned();
            if path.extension().is_some_and(|e| e == "flac") {
                (
                    name,
                    vorbis(&path, "ALBUM"),
                    vorbis(&path, "TRACKNUMBER"),
                    vorbis(&path, "DISCNUMBER"),
                )
            } else {
                (name, None, None, None)
            }
        })
        .collect()
}

async fn paths(db: &SqlitePool) -> Vec<(i64, String)> {
    sqlx::query_as("SELECT track_id, file_path FROM downloads ORDER BY track_id")
        .fetch_all(db)
        .await
        .expect("paths")
}

#[tokio::test]
async fn upgrade_from_0166_keeps_the_library_and_logs_the_choices() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = pool_at(dir.path(), 166).await;
    let artist: i64 = sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Band') RETURNING id")
        .fetch_one(&db)
        .await
        .expect("artist");
    let id = album(&db, artist, "Album").await;
    let song = track(&db, artist, id, seed("One", 1)).await;
    download(&db, song, &dir.path().join("One.flac")).await;
    let before = paths(&db).await;

    MIGRATOR.run(&db).await.expect("0167");

    assert_eq!(paths(&db).await, before);
    let context = load_context(&db, id).await.expect("context");
    assert_eq!(context.preference.mode, "unified_auto");
    assert!(last_operation(&db, id).await.expect("history").is_none());

    save_preference(
        &db,
        id,
        &EditionPreference {
            mode: "single_edition".into(),
            base_album_id: None,
            export_layout: "unified".into(),
        },
    )
    .await
    .expect("preference");
    save_track_version(&db, id, "one#1", Some(song))
        .await
        .expect("version");
    let logged: Vec<(String, String)> = sqlx::query_as(
        "SELECT family, decision FROM decision_log \
         WHERE family LIKE 'album%' ORDER BY id",
    )
    .fetch_all(&db)
    .await
    .expect("log");
    assert_eq!(
        logged,
        vec![
            ("album_edition".into(), "single_edition".into()),
            ("album_track_version".into(), "chosen".into()),
            ("album_edition".into(), "mixed".into()),
        ]
    );
    for bad in [
        "INSERT INTO album_edition_preferences (group_key, mode) VALUES ('x', 'nope')",
        "INSERT INTO album_export_operations (group_key, album_id, layout, library_root) \
         VALUES ('x', 1, 'nope', '/')",
    ] {
        assert!(sqlx::query(bad).execute(&db).await.is_err(), "{bad}");
    }
}

#[tokio::test]
async fn preview_apply_and_undo_a_unified_album() {
    let library = library().await;
    let db = &library.db;
    let original = snapshot(&library.root);
    let original_paths = paths(db).await;
    let playlist: i64 =
        sqlx::query_scalar("INSERT INTO playlists (name) VALUES ('Mix') RETURNING id")
            .fetch_one(db)
            .await
            .expect("playlist");
    for (position, id) in [library.one, library.bonus].into_iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(playlist)
        .bind(id)
        .bind(position as i64)
        .execute(db)
        .await
        .expect("playlist track");
    }
    let m3u = syncify_tauri_lib::commands::playlists::write_playlist_m3u8_to_library(
        db,
        playlist,
        &library.root,
    )
    .await
    .expect("m3u8")
    .expect("written");
    let m3u_before = std::fs::read_to_string(&m3u).expect("m3u8");

    let plan = plan_export(db, library.standard, "unified", &library.root, None)
        .await
        .expect("plan");
    assert_eq!(snapshot(&library.root).len(), original.len() + 1);
    assert_eq!(paths(db).await, original_paths, "preview writes nothing");
    // La base es la edición más completa (la deluxe tiene tantas pistas como la
    // estándar, así que manda la más antigua): 1 y 2, y lo demás al final.
    let planned = moves(&library, &plan);
    assert_eq!(
        planned,
        vec![
            (
                "Band/Album (Deluxe)/02 - Bonus.flac".into(),
                "Band/Album/04 - Bonus.flac".into()
            ),
            (
                "Band/Album (Deluxe)/02 - Two.flac".into(),
                "Band/Album/03 - Two.flac".into()
            ),
            (
                "Band/Album/01 - One.flac".into(),
                "Band/Album/01 - One.flac".into()
            ),
            (
                "Band/Album/02 - Two.flac".into(),
                "Band/Album/02 - Two.flac".into()
            ),
        ]
    );
    let numbers: Vec<(Option<i64>, Option<i64>)> = plan
        .items
        .iter()
        .map(|i| (i.disc_number, i.track_number))
        .collect();
    assert_eq!(numbers.len(), 4);
    let retagged: Vec<&ExportItem> = plan
        .items
        .iter()
        .filter(|i| i.tag_changes.iter().any(|c| c.tag == "ALBUM"))
        .collect();
    assert_eq!(
        retagged.len(),
        2,
        "the deluxe copies take the base album tag"
    );

    // Un plan viejo no se aplica.
    assert!(apply_export(
        db,
        library.standard,
        "unified",
        &library.root,
        None,
        "stale"
    )
    .await
    .is_err());
    assert_eq!(paths(db).await, original_paths);

    let result = apply_export(
        db,
        library.standard,
        "unified",
        &library.root,
        None,
        &plan.token,
    )
    .await
    .expect("apply");
    let folder = library.root.join("Band/Album");
    assert!(!library.root.join("Band/Album (Deluxe)").exists());
    for (file, number) in [
        ("01 - One.flac", "1"),
        ("02 - Two.flac", "2"),
        ("03 - Two.flac", "3"),
        ("04 - Bonus.flac", "4"),
    ] {
        let path = folder.join(file);
        assert_eq!(vorbis(&path, "ALBUM").as_deref(), Some("Album"), "{file}");
        assert_eq!(vorbis(&path, "ALBUMARTIST").as_deref(), Some("Band"));
        assert_eq!(vorbis(&path, "TRACKNUMBER").as_deref(), Some(number));
        assert_eq!(vorbis(&path, "GENRE").as_deref(), Some("Rock"));
    }
    let moved = paths(db).await;
    assert!(moved.iter().all(|(_, p)| Path::new(p).starts_with(&folder)));
    let playlist_after = std::fs::read_to_string(&m3u).expect("m3u8");
    assert!(playlist_after.contains("Band/Album/04 - Bonus.flac"));
    assert_eq!(
        last_operation(db, library.deluxe)
            .await
            .expect("history")
            .map(|o| (o.id, o.status)),
        Some((result.operation_id, "applied".to_string()))
    );
    // Aplicada ya, no queda nada que hacer.
    let again = plan_export(db, library.standard, "unified", &library.root, None)
        .await
        .expect("plan");
    assert!(again.items.is_empty(), "{:?}", again.items);

    undo_export(db, result.operation_id).await.expect("undo");
    assert_eq!(paths(db).await, original_paths);
    let mut restored = snapshot(&library.root);
    restored.retain(|row| !row.0.ends_with(".m3u8"));
    assert_eq!(restored, original);
    assert_eq!(std::fs::read_to_string(&m3u).expect("m3u8"), m3u_before);
    assert!(undo_export(db, result.operation_id).await.is_err());
}

#[tokio::test]
async fn numbers_can_swap_inside_one_folder_and_mp3_tags_come_back() {
    let library = library().await;
    let db = &library.db;
    // La BD numera al revés que los nombres en disco.
    for (id, number) in [(library.one, 2), (library.two, 1)] {
        sqlx::query("UPDATE tracks SET track_number = ?, title = 'Same' WHERE id = ?")
            .bind(number)
            .bind(id)
            .execute(db)
            .await
            .expect("renumber");
    }
    let dir = library.root.join("Band/Album");
    for (id, from, to) in [
        (library.one, "01 - One.flac", "01 - Same.flac"),
        (library.two, "02 - Two.flac", "02 - Same.flac"),
    ] {
        std::fs::rename(dir.join(from), dir.join(to)).expect("rename");
        sqlx::query("UPDATE downloads SET file_path = ? WHERE track_id = ?")
            .bind(dir.join(to).to_string_lossy().as_ref())
            .bind(id)
            .execute(db)
            .await
            .expect("path");
    }
    let mp3 = library.root.join("Band/Album (Deluxe)/bonus.mp3");
    std::fs::write(&mp3, [0xFF, 0xFB, 0x90, 0x00].repeat(64)).expect("mp3");
    let mut tag = id3::Tag::new();
    tag.set_album("Album (Deluxe)");
    tag.set_text("TRCK", "2/12");
    tag.write_to_path(&mp3, id3::Version::Id3v24).expect("id3");
    sqlx::query("UPDATE downloads SET file_path = ?, file_format = 'MP3' WHERE track_id = ?")
        .bind(mp3.to_string_lossy().as_ref())
        .bind(library.bonus)
        .execute(db)
        .await
        .expect("mp3 path");

    let plan = plan_export(db, library.standard, "unified", &library.root, None)
        .await
        .expect("plan");
    let result = apply_export(
        db,
        library.standard,
        "unified",
        &library.root,
        None,
        &plan.token,
    )
    .await
    .expect("apply");
    let at = |id: i64| {
        let db = db.clone();
        async move {
            let path: String =
                sqlx::query_scalar("SELECT file_path FROM downloads WHERE track_id = ?")
                    .bind(id)
                    .fetch_one(&db)
                    .await
                    .expect("path");
            PathBuf::from(path)
        }
    };
    assert_eq!(at(library.two).await, dir.join("01 - Same.flac"));
    assert_eq!(at(library.one).await, dir.join("02 - Same.flac"));
    assert_eq!(
        vorbis(&at(library.one).await, "TRACKNUMBER").as_deref(),
        Some("2")
    );
    let new_mp3 = at(library.bonus).await;
    let tag = id3::Tag::read_from_path(&new_mp3).expect("id3");
    assert_eq!(tag.album(), Some("Album"));
    assert_eq!(tag.album_artist(), Some("Band"));

    undo_export(db, result.operation_id).await.expect("undo");
    assert_eq!(at(library.one).await, dir.join("01 - Same.flac"));
    assert_eq!(
        vorbis(&dir.join("01 - Same.flac"), "TRACKNUMBER").as_deref(),
        Some("1")
    );
    let tag = id3::Tag::read_from_path(&mp3).expect("id3");
    assert_eq!(tag.album(), Some("Album (Deluxe)"));
    assert_eq!(tag.album_artist(), None);
    assert_eq!(
        tag.get("TRCK").and_then(|f| f.content().text()),
        Some("2/12")
    );
}

#[tokio::test]
async fn by_edition_keeps_folders_apart_and_outside_files_stay() {
    let library = library().await;
    let db = &library.db;
    let outside = library._dir.path().join("elsewhere/02 - Two.flac");
    flac(&outside, "Album", 2);
    sqlx::query("UPDATE downloads SET file_path = ? WHERE track_id = ?")
        .bind(outside.to_string_lossy().as_ref())
        .bind(library.two)
        .execute(db)
        .await
        .expect("path");

    let plan = plan_export(db, library.standard, "by_edition", &library.root, None)
        .await
        .expect("plan");
    let targets: Vec<String> = plan
        .items
        .iter()
        .filter(|i| i.kind == "audio")
        .map(|i| relative(&library, &i.new_path))
        .collect();
    assert!(
        targets
            .iter()
            .all(|t| t.starts_with("Band/Album/") || t.starts_with("Band/Album (Deluxe)/")),
        "{targets:?}"
    );
    // Las dos pistas 2 de la deluxe no chocan.
    assert!(targets.contains(&"Band/Album (Deluxe)/03 - Bonus.flac".to_string()));
    assert!(plan.warnings.iter().any(|w| w.contains("outside")));
    assert!(plan.items.iter().all(|i| !i.old_path.contains("elsewhere")));
}

async fn tracklist(
    library: &Library,
    album: i64,
) -> syncify_tauri_lib::commands::full_album::FullAlbumTracklist {
    let gateway = CatalogSearchGateway::without_providers(library.db.clone());
    build_full_album_tracklist(&library.db, &gateway, &AlbumCache::default(), album, false)
        .await
        .expect("tracklist")
}

#[tokio::test]
async fn confirmed_copies_fold_into_a_slot_and_the_choice_persists() {
    let library = library().await;
    let db = &library.db;
    let view = tracklist(&library, library.standard).await;
    let slot = view
        .tracks
        .iter()
        .find(|t| t.library_track_id == Some(library.two))
        .expect("slot two");
    let versions: Vec<i64> = slot.versions.iter().map(|v| v.track_id).collect();
    assert_eq!(versions, vec![library.two, library.two_deluxe]);

    save_track_version(
        db,
        library.standard,
        &slot.slot_key,
        Some(library.two_deluxe),
    )
    .await
    .expect("choose");
    let view = tracklist(&library, library.standard).await;
    let ids: Vec<Option<i64>> = view.tracks.iter().map(|t| t.library_track_id).collect();
    assert!(ids.contains(&Some(library.two_deluxe)));
    assert!(!ids.contains(&Some(library.two)));
    // La elegida toma el número del hueco al exportar.
    let plan = plan_export(db, library.standard, "unified", &library.root, None)
        .await
        .expect("plan");
    let chosen = plan
        .items
        .iter()
        .find(|i| relative(&library, &i.old_path).contains("(Deluxe)/02 - Two"))
        .expect("chosen copy");
    assert_eq!(chosen.track_number, Some(2));

    // Nada se borra: las cuatro pistas y sus ficheros siguen ahí.
    assert_eq!(paths(db).await.len(), 4);
    save_preference(
        db,
        library.standard,
        &EditionPreference {
            mode: "separate".into(),
            base_album_id: None,
            export_layout: "by_edition".into(),
        },
    )
    .await
    .expect("separate");
    let view = tracklist(&library, library.standard).await;
    assert_eq!(view.tracks.len(), 2);
    assert!(view.tracks.iter().all(|t| t.versions.is_empty()));

    save_preference(
        db,
        library.standard,
        &EditionPreference {
            mode: "single_edition".into(),
            base_album_id: Some(library.deluxe),
            export_layout: "unified".into(),
        },
    )
    .await
    .expect("single");
    let view = tracklist(&library, library.standard).await;
    assert!(view
        .tracks
        .iter()
        .any(|t| t.library_track_id == Some(library.bonus)));
    assert!(!view
        .tracks
        .iter()
        .any(|t| t.library_track_id == Some(library.one)));
}

async fn pending_reviews(db: &SqlitePool) -> Vec<(String, i64)> {
    sqlx::query_as(
        "SELECT r.service_track_id, c.track_id FROM track_identity_reviews r \
         JOIN track_identity_review_candidates c ON c.review_id = r.id \
         WHERE r.status = 'pending' ORDER BY r.id",
    )
    .fetch_all(db)
    .await
    .expect("reviews")
}

#[tokio::test]
async fn doubtful_copies_go_to_reviews_and_explicit_never_folds() {
    let library = library().await;
    let db = &library.db;
    let service: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(db)
        .await
        .expect("service");
    // Mismo título y duración que «One», sin ISRC ni huella.
    let doubt = track(db, library.artist, library.deluxe, seed("One", 1)).await;
    // La explícita de «Two» tiene la misma huella y aun así no es la misma.
    let explicit = track(
        db,
        library.artist,
        library.deluxe,
        Seed {
            print: Some("print-two"),
            explicit: true,
            ..seed("Two", 4)
        },
    )
    .await;
    for (id, item) in [(doubt, "q-one-deluxe"), (explicit, "q-two-explicit")] {
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, ?)",
        )
        .bind(id)
        .bind(service)
        .bind(item)
        .execute(db)
        .await
        .expect("source");
    }

    let view = tracklist(&library, library.standard).await;
    let listed: Vec<Option<i64>> = view.tracks.iter().map(|t| t.library_track_id).collect();
    // Se puede elegir a mano, pero no se junta sola.
    assert!(listed.contains(&Some(library.one)));
    let slot = view
        .tracks
        .iter()
        .find(|t| t.library_track_id == Some(library.one))
        .expect("slot one");
    assert!(slot.versions.iter().any(|v| v.track_id == doubt));
    assert_eq!(
        pending_reviews(db).await,
        vec![("q-one-deluxe".to_string(), library.one)]
    );

    // Cerrada como «separadas», no vuelve a abrirse.
    sqlx::query(
        "UPDATE track_identity_reviews SET status = 'resolved_separate', \
         resolved_at = CURRENT_TIMESTAMP",
    )
    .execute(db)
    .await
    .expect("resolve");
    tracklist(&library, library.standard).await;
    assert!(pending_reviews(db).await.is_empty());
}

fn listed(title: &str, number: i32) -> CatalogAlbumTrack {
    CatalogAlbumTrack {
        id: format!("s{number}"),
        title: title.into(),
        artist: "Band".into(),
        isrc: None,
        duration_ms: 200_000,
        track_number: Some(number),
        disc_number: Some(1),
        explicit: Some(false),
    }
}

/// «Album» (1 y 3) es la base; la «Two» vive en la deluxe y en la remasterizada.
#[tokio::test]
async fn a_slot_filled_from_another_edition_keeps_its_number_with_a_base_chosen() {
    let library = library().await;
    let db = &library.db;
    sqlx::query("DELETE FROM downloads WHERE track_id IN (?, ?)")
        .bind(library.two)
        .bind(library.bonus)
        .execute(db)
        .await
        .expect("drop downloads");
    sqlx::query("DELETE FROM tracks WHERE id IN (?, ?)")
        .bind(library.two)
        .bind(library.bonus)
        .execute(db)
        .await
        .expect("drop tracks");
    let std_dir = library.root.join("Band/Album");
    std::fs::remove_file(std_dir.join("02 - Two.flac")).expect("remove");
    std::fs::remove_file(library.root.join("Band/Album (Deluxe)/02 - Bonus.flac")).expect("remove");
    let three = track(db, library.artist, library.standard, seed("Three", 3)).await;
    let path = std_dir.join("03 - Three.flac");
    flac(&path, "Album", 3);
    download(db, three, &path).await;
    let remaster = album(db, library.artist, "Album (Remastered)").await;
    let other_two = track(db, library.artist, remaster, seed("Two", 2)).await;
    let path = library.root.join("Band/Album (Remastered)/02 - Two.flac");
    flac(&path, "Album (Remastered)", 2);
    download(db, other_two, &path).await;
    save_preference(
        db,
        library.standard,
        &EditionPreference {
            mode: "mixed".into(),
            base_album_id: Some(library.standard),
            export_layout: "unified".into(),
        },
    )
    .await
    .expect("mixed");
    let list = [listed("One", 1), listed("Two", 2), listed("Three", 3)];
    let number_of = |plan: &ExportPlan, folder: &str| {
        plan.items
            .iter()
            .find(|i| i.kind == "audio" && relative(&library, &i.old_path).contains(folder))
            .map(|i| relative(&library, &i.new_path))
    };

    let plan = plan_export(db, library.standard, "unified", &library.root, Some(&list))
        .await
        .expect("plan");
    assert_eq!(
        number_of(&plan, "(Deluxe)/02").as_deref(),
        Some("Band/Album/02 - Two.flac")
    );

    save_track_version(db, library.standard, "two#1", Some(other_two))
        .await
        .expect("choose");
    let plan = plan_export(db, library.standard, "unified", &library.root, Some(&list))
        .await
        .expect("plan");
    assert_eq!(
        number_of(&plan, "(Remastered)/02").as_deref(),
        Some("Band/Album/02 - Two.flac")
    );
    assert_eq!(
        number_of(&plan, "(Deluxe)/02").as_deref(),
        Some("Band/Album/04 - Two.flac")
    );
}

/// La biblioteca se alcanza por un enlace: nada se renombra a « (2)» ni se
/// guarda la ruta resuelta.
#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_library_keeps_names_and_configured_paths() {
    let library = library().await;
    let db = &library.db;
    let link = library._dir.path().join("link");
    std::os::unix::fs::symlink(&library.root, &link).expect("symlink");
    sqlx::query("UPDATE downloads SET file_path = REPLACE(file_path, ?, ?)")
        .bind(library.root.to_string_lossy().as_ref())
        .bind(link.to_string_lossy().as_ref())
        .execute(db)
        .await
        .expect("relink");
    let original = paths(db).await;

    let plan = plan_export(db, library.standard, "unified", &link, None)
        .await
        .expect("plan");
    for item in &plan.items {
        assert!(!item.new_path.contains(" (2)"), "{}", item.new_path);
        assert!(
            Path::new(&item.new_path).starts_with(&link),
            "{}",
            item.new_path
        );
    }
    let result = apply_export(db, library.standard, "unified", &link, None, &plan.token)
        .await
        .expect("apply");
    let moved = paths(db).await;
    assert!(
        moved.iter().all(|(_, p)| Path::new(p).starts_with(&link)),
        "{moved:?}"
    );
    assert!(link.join("Band/Album/01 - One.flac").is_file());
    assert!(plan_export(db, library.standard, "unified", &link, None)
        .await
        .expect("plan")
        .items
        .is_empty());
    undo_export(db, result.operation_id).await.expect("undo");
    assert_eq!(paths(db).await, original);

    // La ficha guarda la ruta real y la biblioteca se configuró por el enlace.
    sqlx::query("UPDATE downloads SET file_path = REPLACE(file_path, ?, ?)")
        .bind(link.to_string_lossy().as_ref())
        .bind(library.root.to_string_lossy().as_ref())
        .execute(db)
        .await
        .expect("unlink");
    let plan = plan_export(db, library.standard, "unified", &link, None)
        .await
        .expect("plan");
    for item in &plan.items {
        assert!(!item.new_path.contains(" (2)"), "{}", item.new_path);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_folder_linked_outside_the_library_receives_nothing() {
    let library = library().await;
    let db = &library.db;
    let outside = library._dir.path().join("elsewhere");
    std::fs::rename(library.root.join("Band/Album"), &outside).expect("move out");
    std::os::unix::fs::symlink(&outside, library.root.join("Band/Album")).expect("symlink");
    let before = paths(db).await;

    let plan = plan_export(db, library.standard, "unified", &library.root, None)
        .await
        .expect("plan");
    assert!(plan.items.is_empty(), "{:?}", plan.items);
    assert!(plan
        .warnings
        .iter()
        .any(|w| w.contains("destination folder")));
    assert_eq!(paths(db).await, before);
}

/// Sin cambiar de número, «4/12» y la versión ID3 del fichero se quedan.
#[tokio::test]
async fn an_id3v23_file_keeps_its_version_and_track_total() {
    let library = library().await;
    let db = &library.db;
    let mp3 = library.root.join("Band/Album (Deluxe)/bonus.mp3");
    std::fs::write(&mp3, [0xFF, 0xFB, 0x90, 0x00].repeat(64)).expect("mp3");
    let mut tag = id3::Tag::new();
    tag.set_album("Album (Deluxe)");
    tag.set_text("TRCK", "4/12");
    tag.set_text("TPOS", "1/2");
    tag.write_to_path(&mp3, id3::Version::Id3v23).expect("id3");
    sqlx::query("UPDATE downloads SET file_path = ?, file_format = 'MP3' WHERE track_id = ?")
        .bind(mp3.to_string_lossy().as_ref())
        .bind(library.bonus)
        .execute(db)
        .await
        .expect("mp3 path");
    let check = |path: &Path, album: &str| {
        let tag = id3::Tag::read_from_path(path).expect("id3");
        assert_eq!(tag.version(), id3::Version::Id3v23);
        assert_eq!(tag.album(), Some(album));
        let text = |id: &str| tag.get(id).and_then(|f| f.content().text());
        assert_eq!(text("TRCK"), Some("4/12"));
        assert_eq!(text("TPOS"), Some("1/2"));
    };

    let plan = plan_export(db, library.standard, "unified", &library.root, None)
        .await
        .expect("plan");
    let result = apply_export(
        db,
        library.standard,
        "unified",
        &library.root,
        None,
        &plan.token,
    )
    .await
    .expect("apply");
    check(&library.root.join("Band/Album/04 - Bonus.mp3"), "Album");
    undo_export(db, result.operation_id).await.expect("undo");
    check(&mp3, "Album (Deluxe)");
}

#[tokio::test]
async fn every_mp4_album_artist_survives_apply_and_undo() {
    let library = library().await;
    let db = &library.db;
    let m4a = library.root.join("Band/Album (Deluxe)/bonus.m4a");
    std::fs::write(&m4a, synthetic_media::build_m4a(2_048)).expect("m4a");
    let mut tag = mp4ameta::Tag::read_from_path(&m4a).expect("tag");
    tag.set_album("Album (Deluxe)");
    tag.set_album_artists(["Band".to_string(), "Guest".to_string()]);
    tag.write_to_path(&m4a).expect("write");
    sqlx::query("UPDATE downloads SET file_path = ?, file_format = 'AAC' WHERE track_id = ?")
        .bind(m4a.to_string_lossy().as_ref())
        .bind(library.bonus)
        .execute(db)
        .await
        .expect("m4a path");
    let artists = |path: &Path| -> Vec<String> {
        let tag = mp4ameta::Tag::read_from_path(path).expect("tag");
        tag.album_artists().map(str::to_string).collect()
    };

    let plan = plan_export(db, library.standard, "unified", &library.root, None)
        .await
        .expect("plan");
    let shown = plan
        .items
        .iter()
        .flat_map(|i| &i.tag_changes)
        .find(|c| c.from.as_deref() == Some("Band; Guest"))
        .expect("both album artists in the preview");
    assert_eq!(shown.to, "Band");
    let result = apply_export(
        db,
        library.standard,
        "unified",
        &library.root,
        None,
        &plan.token,
    )
    .await
    .expect("apply");
    assert_eq!(
        artists(&library.root.join("Band/Album/04 - Bonus.m4a")),
        ["Band"]
    );
    undo_export(db, result.operation_id).await.expect("undo");
    assert_eq!(artists(&m4a), ["Band", "Guest"]);
}

#[test]
fn apply_and_undo_export_do_not_block_single_worker_tokio_runtime() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use syncify_tauri_lib::services::repair_guardrail::compute_bytes_sha256;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("single-worker runtime");

    rt.block_on(async {
        let library = library().await;
        let db = &library.db;

        // Replace bonus FLAC with a 16 MiB FLAC so synchronous hashing/tagging would
        // visibly stall a single-worker runtime if run on the Tokio worker thread.
        let bonus_path = library.root.join("Band/Album (Deluxe)/02 - Bonus.flac");
        let mut big_flac = synthetic_media::build_flac(4_096);
        big_flac.resize(16 * 1024 * 1024, 0xA5);
        std::fs::write(&bonus_path, big_flac).expect("write 16 MiB flac");
        let mut tag = metaflac::Tag::read_from_path(&bonus_path).expect("tag");
        let comments = tag.vorbis_comments_mut();
        comments.set("ALBUM", vec!["Album (Deluxe)"]);
        comments.set("ALBUMARTIST", vec!["Band"]);
        comments.set("TRACKNUMBER", vec!["2"]);
        tag.save().expect("save tags");

        let initial_bytes = std::fs::read(&bonus_path).expect("read initial bonus");
        sqlx::query(
            "UPDATE downloads SET file_size_bytes = ?, file_hash = ? WHERE track_id = ?",
        )
        .bind(initial_bytes.len() as i64)
        .bind(compute_bytes_sha256(&initial_bytes))
        .bind(library.bonus)
        .execute(db)
        .await
        .expect("seed download fingerprint");

        let stop = Arc::new(AtomicBool::new(false));
        let stop_probe = Arc::clone(&stop);
        let probe = tokio::spawn(async move {
            let mut max_lag = Duration::ZERO;
            let mut ticks = 0usize;
            while !stop_probe.load(Ordering::Relaxed) {
                let start = Instant::now();
                tokio::time::sleep(Duration::from_millis(20)).await;
                let elapsed = start.elapsed();
                let lag = elapsed.saturating_sub(Duration::from_millis(20));
                if lag > max_lag {
                    max_lag = lag;
                }
                ticks += 1;
            }
            (max_lag, ticks)
        });

        let plan = plan_export(db, library.standard, "unified", &library.root, None)
            .await
            .expect("plan");
        let applied = apply_export(
            db,
            library.standard,
            "unified",
            &library.root,
            None,
            &plan.token,
        )
        .await
        .expect("apply");

        let exported_path = library.root.join("Band/Album/04 - Bonus.flac");
        let exported_bytes = std::fs::read(&exported_path).expect("read exported bonus");
        let (applied_size, applied_hash): (i64, String) =
            sqlx::query_as("SELECT file_size_bytes, file_hash FROM downloads WHERE track_id = ?")
                .bind(library.bonus)
                .fetch_one(db)
                .await
                .expect("applied fingerprint");
        assert_eq!(applied_size, exported_bytes.len() as i64);
        assert_eq!(applied_hash, compute_bytes_sha256(&exported_bytes));

        undo_export(db, applied.operation_id).await.expect("undo");

        let restored_bytes = std::fs::read(&bonus_path).expect("read restored bonus");
        let (restored_size, restored_hash): (i64, String) =
            sqlx::query_as("SELECT file_size_bytes, file_hash FROM downloads WHERE track_id = ?")
                .bind(library.bonus)
                .fetch_one(db)
                .await
                .expect("restored fingerprint");
        assert_eq!(restored_size, restored_bytes.len() as i64);
        assert_eq!(restored_hash, compute_bytes_sha256(&restored_bytes));

        stop.store(true, Ordering::Relaxed);
        let (max_lag, ticks) = probe.await.expect("probe join");
        assert!(ticks > 0, "probe must execute concurrently");
        assert!(
            max_lag < Duration::from_millis(300),
            "single-worker Tokio runtime probe lag exceeded 300ms during album export: {max_lag:?} ({ticks} ticks)"
        );
    });
}

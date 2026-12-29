//! ADR-0031 — limpieza sin red de las letras ya guardadas: base de datos, `.lrc`
//! y etiquetas del FLAC. Letras inventadas y ficheros desechables.

use std::path::{Path, PathBuf};

use sqlx::SqlitePool;
use syncify_lyrics_domain::VocalLyrics;
use syncify_tauri_lib::db::test_migrated_memory_pool;
use syncify_tauri_lib::services::lyrics_cleanup::{clean_batch, LyricsCleanupReport};
use syncify_tauri_lib::services::lyrics_versions::{
    active_version, pin_version, record_legacy_observation_with_vocals, LyricsVersion,
};

const DIRTY: &str = "[00:00.00]Paper Boats (Explicit) - Nobody\n\
                     [00:01.00]词：Someone\n\
                     [00:09.00]<00:09.00>Don&apos;t <00:09.50>row\n\
                     [00:12.00]<00:12.00>Paper boats <00:12.80>adrift\n";
const CLEAN: &str = "[00:09.00]<00:09.00>Don't <00:09.50>row\n\
                     [00:12.00]<00:12.00>Paper boats <00:12.80>adrift\n";

async fn library() -> SqlitePool {
    let pool = test_migrated_memory_pool().await;
    sqlx::raw_sql(
        "INSERT INTO artists (id, name) VALUES (1, 'Nobody'); \
         INSERT INTO tracks (id, title, duration_ms) VALUES (1, 'Paper Boats', 180000); \
         INSERT INTO track_artists (track_id, artist_id, role) VALUES (1, 1, 'primary');",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

/// Guarda la letra como una descarga: en el histórico y en las versiones.
async fn store(
    pool: &SqlitePool,
    source: &str,
    level: &str,
    content: &str,
    ttml: Option<&str>,
) -> LyricsVersion {
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, embedded_in_file) \
         VALUES (1, 'lrc', ?, ?, ?, 1) \
         ON CONFLICT(track_id, format) DO UPDATE SET \
             sync_level = excluded.sync_level, source = excluded.source, \
             content = excluded.content",
    )
    .bind(level)
    .bind(source)
    .bind(content)
    .execute(pool)
    .await
    .unwrap();
    record_legacy_observation_with_vocals(
        pool,
        1,
        source,
        None,
        "lrc",
        Some(level),
        content,
        true,
        ttml,
    )
    .await
    .unwrap()
}

/// FLAC sin audio, con la duración declarada y la letra en su etiqueta.
fn flac(dir: &Path, seconds: u64, lyrics: &str) -> PathBuf {
    const RATE: u64 = 44_100;
    let mut info = vec![0x10, 0x00, 0x10, 0x00, 0, 0, 0, 0, 0, 0];
    // 20 bits de frecuencia, 3 de canales, 5 de bits por muestra y 36 de muestras.
    let packed = (RATE << 44) | (1 << 41) | (15 << 36) | (seconds * RATE);
    info.extend(packed.to_be_bytes());
    info.extend([0; 16]);
    let mut bytes = b"fLaC\x80\x00\x00\x22".to_vec();
    bytes.extend(info);
    let path = dir.join("01. Paper Boats.flac");
    std::fs::write(&path, bytes).unwrap();
    let mut tag = metaflac::Tag::read_from_path(&path).unwrap();
    tag.set_vorbis("LYRICS", vec![lyrics]);
    tag.set_vorbis("SYNCIFY_LYRICS_SOURCE", vec!["Kugou"]);
    tag.write_to_path(&path).unwrap();
    path
}

fn tag_of(path: &Path, key: &str) -> Option<String> {
    let tag = metaflac::Tag::read_from_path(path).unwrap();
    let value = tag.get_vorbis(key)?.next().map(str::to_string);
    value
}

async fn downloaded(pool: &SqlitePool, path: &Path) {
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (1, ?)")
        .bind(path.to_string_lossy())
        .execute(pool)
        .await
        .unwrap();
}

async fn legacy(pool: &SqlitePool) -> Vec<(String, String)> {
    sqlx::query_as("SELECT format, content FROM lyrics WHERE track_id = 1 ORDER BY format")
        .fetch_all(pool)
        .await
        .unwrap()
}

async fn run(pool: &SqlitePool) -> LyricsCleanupReport {
    clean_batch(pool, 0, 200).await.unwrap()
}

#[tokio::test]
async fn cleans_the_database_the_sidecar_and_the_tag_and_then_rests() {
    let pool = library().await;
    let dir = tempfile::tempdir().unwrap();
    let path = flac(dir.path(), 180, DIRTY);
    std::fs::write(path.with_extension("lrc"), DIRTY).unwrap();
    downloaded(&pool, &path).await;
    let before = store(&pool, "Kugou", "word", DIRTY, None).await;

    let report = run(&pool).await;
    assert_eq!(
        (
            report.checked,
            report.cleaned,
            report.files_updated,
            report.failed
        ),
        (1, 1, 2, 0)
    );

    let after = active_version(&pool, 1).await.unwrap().unwrap();
    assert_eq!((after.id, after.content.as_str()), (before.id, CLEAN));
    assert_eq!(after.sync_level, "word");
    assert_ne!(after.content_hash, before.content_hash);
    assert_eq!(legacy(&pool).await, [("lrc".into(), CLEAN.into())]);
    assert_eq!(
        std::fs::read_to_string(path.with_extension("lrc")).unwrap(),
        CLEAN
    );
    assert_eq!(tag_of(&path, "LYRICS").as_deref(), Some(CLEAN));
    assert_eq!(
        tag_of(&path, "UNSYNCEDLYRICS").as_deref(),
        Some("Don't row\nPaper boats adrift")
    );
    assert_eq!(
        tag_of(&path, "SYNCIFY_LYRICS_SOURCE").as_deref(),
        Some("Kugou"),
        "la procedencia no se pierde"
    );

    let again = run(&pool).await;
    assert_eq!(
        (again.checked, again.cleaned, again.files_updated),
        (1, 0, 0)
    );
}

#[tokio::test]
async fn lyrics_the_user_edited_or_pinned_stay_as_they_are() {
    for pinned in [true, false] {
        let pool = library().await;
        let dir = tempfile::tempdir().unwrap();
        let path = flac(dir.path(), 180, DIRTY);
        downloaded(&pool, &path).await;
        let version = store(&pool, "Kugou", "word", DIRTY, None).await;
        if pinned {
            pin_version(&pool, 1, version.id).await.unwrap();
        } else {
            store(&pool, "manual", "line", "[00:01.00]Lyrics: mine\n", None).await;
        }
        let report = run(&pool).await;
        assert_eq!(
            (report.cleaned, report.kept_user, report.files_updated),
            (0, 1, 0),
            "fijada: {pinned}"
        );
        assert_eq!(tag_of(&path, "LYRICS").as_deref(), Some(DIRTY));
    }
}

#[tokio::test]
async fn a_file_with_other_lyrics_is_not_ours_to_change() {
    let pool = library().await;
    let dir = tempfile::tempdir().unwrap();
    let other = "[00:01.00]Paper Boats - Nobody\n[00:05.00]my own words\n";
    let path = flac(dir.path(), 180, other);
    std::fs::write(path.with_extension("lrc"), other).unwrap();
    downloaded(&pool, &path).await;
    store(&pool, "Kugou", "word", DIRTY, None).await;

    let report = run(&pool).await;
    assert_eq!((report.cleaned, report.files_updated), (1, 0));
    assert_eq!(tag_of(&path, "LYRICS").as_deref(), Some(other));
    assert_eq!(
        std::fs::read_to_string(path.with_extension("lrc")).unwrap(),
        other
    );
}

#[tokio::test]
async fn times_past_the_end_leave_the_text_unless_the_file_is_longer() {
    let long = "[00:09.00]row away\n[06:40.00]row again\n";
    for (seconds, kept_synced) in [(180, false), (420, true)] {
        let pool = library().await;
        let dir = tempfile::tempdir().unwrap();
        let path = flac(dir.path(), seconds, long);
        std::fs::write(path.with_extension("lrc"), long).unwrap();
        downloaded(&pool, &path).await;
        store(&pool, "LyricsPlus", "line", long, None).await;

        let report = run(&pool).await;
        let active = active_version(&pool, 1).await.unwrap().unwrap();
        if kept_synced {
            assert_eq!(report.cleaned, 0, "la duración buena es la del fichero");
            assert_eq!(active.content, long);
            continue;
        }
        assert_eq!((report.cleaned, report.failed), (1, 0));
        assert_eq!(
            (active.format.as_str(), active.sync_level.as_str()),
            ("plain", "none")
        );
        assert_eq!(active.content, "row away\nrow again");
        assert!(!path.with_extension("lrc").exists());
        assert_eq!(tag_of(&path, "LYRICS"), None);
        assert_eq!(
            tag_of(&path, "UNSYNCEDLYRICS").as_deref(),
            Some("row away\nrow again")
        );
    }
}

#[tokio::test]
async fn shuffled_words_become_line_lyrics() {
    let pool = library().await;
    let shuffled = "[00:09.00]<00:09.00>row <00:11.00>away <00:09.40>(ooh)\n";
    store(&pool, "LyricsPlus", "syllable", shuffled, None).await;
    assert_eq!(run(&pool).await.cleaned, 1);
    let active = active_version(&pool, 1).await.unwrap().unwrap();
    assert_eq!(active.content, "[00:09.00]row away (ooh)\n");
    assert_eq!(
        active.sync_level, "line",
        "así un recheck la cambia por otra con buenos tiempos"
    );
}

#[tokio::test]
async fn voices_lose_the_same_header_as_the_text() {
    let pool = library().await;
    let ttml = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><head><metadata><ttm:agent type="person" xml:id="v1"/><ttm:agent type="person" xml:id="v2"/></metadata></head><body><div><p begin="0" end="1">Paper Boats - Nobody</p><p begin="9" end="10" ttm:agent="v1">Don&amp;apos;t row</p><p begin="12" end="13" ttm:agent="v2">Row on</p></div></body></tt>"#;
    let content = "[00:00.00]Paper Boats - Nobody\n[00:09.00]Don&apos;t row\n[00:12.00]Row on\n";
    store(&pool, "Unison", "line", content, Some(ttml)).await;
    assert_eq!(run(&pool).await.cleaned, 1);
    let active = active_version(&pool, 1).await.unwrap().unwrap();
    assert!(active.vocal_roles);
    let voices = VocalLyrics::parse_ttml(active.vocal_ttml.as_deref().unwrap()).unwrap();
    let texts: Vec<_> = voices.plain_lines().into_iter().map(|l| l.words).collect();
    assert_eq!(texts, ["Don't row", "Row on"]);
    assert_eq!(active.content, "[00:09.00]Don't row\n[00:12.00]Row on\n");
}

/// La Fuente ya había guardado también la versión limpia: queda una sola.
#[tokio::test]
async fn a_clean_copy_already_stored_absorbs_the_dirty_one() {
    let pool = library().await;
    store(&pool, "Kugou", "word", DIRTY, None).await;
    let clean = record_legacy_observation_with_vocals(
        &pool,
        1,
        "Kugou",
        None,
        "lrc",
        Some("word"),
        CLEAN,
        false,
        None,
    )
    .await
    .unwrap();
    assert_eq!(run(&pool).await.cleaned, 1);
    let left: Vec<(i64, i64)> =
        sqlx::query_as("SELECT id, embedded_in_file FROM lyrics_versions WHERE track_id = 1")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(left, [(clean.id, 1)], "conserva que ya iba en el fichero");
}

#[tokio::test]
async fn credits_alone_are_counted_and_not_erased() {
    let pool = library().await;
    let credits = "[00:00.00]Paper Boats - Nobody\n[00:01.00]作曲：Someone\n";
    store(&pool, "Kugou", "line", credits, None).await;
    let report = run(&pool).await;
    assert_eq!((report.cleaned, report.kept_empty), (0, 1));
    assert_eq!(legacy(&pool).await, [("lrc".into(), credits.into())]);
}

/// Si un fichero no se puede escribir, la base de datos no se adelanta: la
/// siguiente pasada lo repara entero.
#[tokio::test]
async fn a_file_that_fails_is_tried_again_next_time() {
    let pool = library().await;
    let dir = tempfile::tempdir().unwrap();
    let path = flac(dir.path(), 180, DIRTY);
    downloaded(&pool, &path).await;
    store(&pool, "Kugou", "word", DIRTY, None).await;
    // Una carpeta con el nombre del `.lrc` hace fallar la lectura también como root.
    let sidecar = path.with_extension("lrc");
    std::fs::create_dir(&sidecar).unwrap();

    let report = run(&pool).await;
    assert_eq!((report.cleaned, report.failed), (0, 1));
    assert_eq!(legacy(&pool).await[0].1, DIRTY);

    std::fs::remove_dir(&sidecar).unwrap();
    assert_eq!(run(&pool).await.cleaned, 1);
    assert_eq!(tag_of(&path, "LYRICS").as_deref(), Some(CLEAN));
}

#[tokio::test]
async fn batches_follow_the_cursor_to_the_end() {
    let pool = library().await;
    for id in 2..=3 {
        sqlx::query("INSERT INTO tracks (id, title) VALUES (?, 'Other')")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO lyrics (track_id, format, content) VALUES (?, 'plain', 'It&apos;s late')",
        )
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    }
    let first = clean_batch(&pool, 0, 1).await.unwrap();
    assert_eq!((first.cleaned, first.next_after), (1, Some(2)));
    let second = clean_batch(&pool, 2, 200).await.unwrap();
    assert_eq!((second.cleaned, second.next_after), (1, None));
}

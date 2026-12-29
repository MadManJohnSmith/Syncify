//! LY08b (#411) — Versión activa sobre la unión de `lyrics_versions` y
//! `lyrics` (ADR-0018 decisiones 2-3).
//!
//! Fija la regla: el Pin manda; sin Pin gana el Nivel de sincronía más fino,
//! después el idioma preferido y después la prioridad de Fuente. El formato
//! deja de ordenar (la anomalía `lrc > plain > ttml` desaparece).

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};
use syncify_tauri_lib::services::lyrics_versions::{
    active_version, list_unified_versions, pin_version, record_version, LyricsVersionOrigin,
    NewLyricsVersion,
};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// `sqlite::memory:` sin nombre comparte el mismo espacio de BD entre pools
/// del proceso; cada test necesita su propia base limpia.
fn unique_memory_uri() -> String {
    format!(
        "sqlite:file:ly08b_active_{}?mode=memory&cache=shared",
        uuid::Uuid::new_v4().simple()
    )
}

async fn setup_db() -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&unique_memory_uri())
        .await
        .expect("conectar BD :memory:");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("foreign keys");
    MIGRATOR.run(&pool).await.expect("migraciones reales");
    pool
}

async fn seed_track(pool: &Pool<Sqlite>, title: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(pool)
        .await
        .expect("pista sembrada")
}

#[allow(clippy::too_many_arguments)]
async fn seed_legacy(
    pool: &Pool<Sqlite>,
    track_id: i64,
    format: &str,
    sync_level: &str,
    source: &str,
    language: &str,
    content: &str,
) {
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(track_id)
    .bind(format)
    .bind(sync_level)
    .bind(source)
    .bind(content)
    .bind(language)
    .execute(pool)
    .await
    .expect("fila histórica");
}

fn version(
    track_id: i64,
    provider_id: &str,
    language: &str,
    format: &str,
    sync_level: &str,
    content: &str,
) -> NewLyricsVersion {
    NewLyricsVersion {
        track_id,
        provider_id: provider_id.to_string(),
        language: Some(language.to_string()),
        format: format.to_string(),
        sync_level: Some(sync_level.to_string()),
        content: content.to_string(),
        embedded_in_file: false,
    }
}

async fn record(
    pool: &Pool<Sqlite>,
    track_id: i64,
    provider_id: &str,
    language: &str,
    format: &str,
    sync_level: &str,
    content: &str,
) {
    record_version(
        pool,
        &version(track_id, provider_id, language, format, sync_level, content),
    )
    .await
    .expect("versión registrada");
}

/// La anomalía histórica `lrc > plain > ttml` desaparece: una versión TTML de
/// palabra gana a una fila LRC de línea sin importar el formato.
#[tokio::test]
async fn test_sync_level_beats_format() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Format Anomaly").await;

    seed_legacy(
        &pool,
        track,
        "lrc",
        "line",
        "LRCLIB",
        "en",
        "[00:01.00]historical line",
    )
    .await;
    record(
        &pool,
        track,
        "apple_music_ttml",
        "en",
        "ttml",
        "word",
        "<00:01.00>apple <00:02.00>word",
    )
    .await;

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.format, "ttml");
    assert_eq!(active.sync_level, "word");
    assert_eq!(active.origin, LyricsVersionOrigin::Version);
    assert_eq!(active.provider_id, "apple_music_ttml");

    // La unión conserva ambas observaciones (no se migran ni se pisan).
    let candidates = list_unified_versions(&pool, track).await.expect("unión");
    assert_eq!(candidates.len(), 2);
}

/// El Pin del usuario gana a la regla automática, incluso a un Nivel más fino.
#[tokio::test]
async fn test_pin_wins_over_finer_sync_level() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Pinned Active").await;

    record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "word",
        "[00:01.00]pinned word",
    )
    .await;
    record(
        &pool,
        track,
        "apple_music_ttml",
        "en",
        "ttml",
        "syllable",
        "<00:01.00>syllable",
    )
    .await;

    let pinned = sqlx::query_scalar::<_, i64>(
        "SELECT id FROM lyrics_versions WHERE track_id = ? AND provider_id = 'lrclib_synced'",
    )
    .bind(track)
    .fetch_one(&pool)
    .await
    .expect("id de la versión");
    pin_version(&pool, track, pinned)
        .await
        .expect("Pin de versión");

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.id, pinned);
    assert_eq!(active.sync_level, "word");
    assert!(active.pinned_at.is_some());
}

/// La misma observación dual-escrita (fila histórica + versión) no aparece dos
/// veces en la unión. El almacén nuevo es la copia que prevalece.
#[tokio::test]
async fn test_union_deduplicates_dual_written_observation() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Dual Written").await;

    let content = "[00:01.00]same observation";
    seed_legacy(&pool, track, "lrc", "line", "LRCLIB", "en", content).await;
    record(&pool, track, "lrclib_synced", "en", "lrc", "line", content).await;

    let candidates = list_unified_versions(&pool, track).await.expect("unión");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].origin, LyricsVersionOrigin::Version);
}

/// PL-41: una edición guardada a mano es la que se ve, aunque una Fuente tenga
/// un Nivel más fino o gane el empate por prioridad.
#[tokio::test]
async fn test_manual_edit_wins_over_provider_versions() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Manual Edit").await;

    record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]provider line",
    )
    .await;
    record(
        &pool,
        track,
        "apple_music_ttml",
        "en",
        "ttml",
        "word",
        "<00:01.00>provider <00:02.00>word",
    )
    .await;
    record(
        &pool,
        track,
        "manual",
        "en",
        "lrc",
        "line",
        "[00:01.00]my corrected line",
    )
    .await;

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.provider_id, "manual");
    assert_eq!(active.content, "[00:01.00]my corrected line");
}

/// PL-61/PL-62: el tipo que ven las consultas de biblioteca nombra las
/// instrumentales y respeta, como la regla en Rust, que la edición manual gana.
#[tokio::test]
async fn test_library_type_names_instrumentals_and_prefers_manual_edits() {
    let pool = setup_db().await;
    let instrumental = seed_track(&pool, "No voice").await;
    seed_legacy(
        &pool,
        instrumental,
        "instrumental",
        "none",
        "lrclib",
        "en",
        "",
    )
    .await;
    let marked = seed_track(&pool, "Marked").await;
    seed_legacy(
        &pool,
        marked,
        "plain",
        "none",
        "lrclib",
        "en",
        "[Instrumental]",
    )
    .await;
    let edited = seed_track(&pool, "Edited").await;
    record(&pool, edited, "lrclib", "en", "lrc", "line", "[00:01.00]a").await;
    record(&pool, edited, "manual", "en", "plain", "none", "my words").await;
    // Dos ediciones: la sincronizada antigua no tapa a la plana nueva.
    let twice = seed_track(&pool, "Edited twice").await;
    record(&pool, twice, "manual", "en", "lrc", "line", "[00:01.00]old").await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    record(&pool, twice, "manual", "en", "plain", "none", "new words").await;
    let shown = active_version(&pool, twice)
        .await
        .expect("activa")
        .expect("hay");
    assert_eq!(shown.content, "new words");

    let sql = format!(
        "SELECT {} FROM tracks t WHERE t.id = ?",
        syncify_tauri_lib::services::lyrics_versions::active_lyrics_type_sql("t.id")
    );
    for (track, expected) in [
        (instrumental, "instrumental"),
        (marked, "instrumental"),
        (edited, "plain"),
        (twice, "plain"),
    ] {
        let kind: String = sqlx::query_scalar(&sql)
            .bind(track)
            .fetch_one(&pool)
            .await
            .expect("tipo");
        assert_eq!(kind, expected, "pista {track}");
    }
}

/// Guardar otra vez un texto propio anterior (deshacer una errata) lo deja como
/// Versión activa, no la edición que vino después.
#[tokio::test]
async fn test_saving_an_earlier_manual_text_again_makes_it_active() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Undo").await;
    for content in ["text A", "text B", "text A"] {
        record(&pool, track, "manual", "en", "plain", "none", content).await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay versión");
    assert_eq!(active.content, "text A");
    let versions = list_unified_versions(&pool, track)
        .await
        .expect("historial");
    assert_eq!(versions.len(), 2, "no se duplica la observación");
}

#[tokio::test]
async fn test_quality_report_scans_both_stores_beyond_5000_rows_and_checks_downloaded_not_embedded()
{
    use syncify_tauri_lib::services::lyrics_versions::compute_lyrics_quality_report;

    let pool = setup_db().await;

    // Seed 5,100 tracks in a single transaction so SQLite finishes in milliseconds:
    // - Tracks 1..=2550: valid LRC in `lyrics_versions` (embedded_in_file = 1)
    // - Tracks 2551..=5100: valid LRC in legacy `lyrics` (embedded_in_file = 1)
    // Plus 6 issue tracks beyond row 5,000 across both tables.
    let mut tx = pool.begin().await.expect("begin tx");

    let valid_lrc = "[00:01.00]Line one\n[00:05.00]Line two";
    for i in 1..=5100_i64 {
        sqlx::query("INSERT INTO tracks (id, title) VALUES (?, ?)")
            .bind(i)
            .bind(format!("Track {i}"))
            .execute(&mut *tx)
            .await
            .expect("insert track");

        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (?, ?)")
            .bind(i)
            .bind(format!("/music/track_{i}.flac"))
            .execute(&mut *tx)
            .await
            .expect("insert download");

        if i <= 2550 {
            sqlx::query(
                "INSERT INTO lyrics_versions \
                 (track_id, provider_id, language, format, sync_level, content, content_hash, embedded_in_file) \
                 VALUES (?, 'lrclib_synced', 'en', 'lrc', 'line', ?, ?, 1)",
            )
            .bind(i)
            .bind(valid_lrc)
            .bind(format!("{i:064x}"))
            .execute(&mut *tx)
            .await
            .expect("insert lyrics_version");
        } else {
            sqlx::query(
                "INSERT INTO lyrics \
                 (track_id, format, sync_level, source, content, language, embedded_in_file) \
                 VALUES (?, 'lrc', 'line', 'lrclib', ?, 'en', 1)",
            )
            .bind(i)
            .bind(valid_lrc)
            .execute(&mut *tx)
            .await
            .expect("insert legacy lyrics");
        }
    }

    // Track 5101: invalid (backward) timestamp in lyrics_versions, downloaded & not embedded
    sqlx::query("INSERT INTO tracks (id, title) VALUES (5101, 'Invalid Version')")
        .execute(&mut *tx)
        .await
        .expect("track 5101");
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (5101, '/music/5101.flac')")
        .execute(&mut *tx)
        .await
        .expect("download 5101");
    sqlx::query(
        "INSERT INTO lyrics_versions \
         (track_id, provider_id, language, format, sync_level, content, content_hash, embedded_in_file) \
         VALUES (5101, 'lrclib_synced', 'en', 'lrc', 'line', '[00:10.00]A\n[00:05.00]B', '0000000000000000000000000000000000000000000000000000000000005101', 0)",
    )
    .execute(&mut *tx)
    .await
    .expect("version 5101");

    // Track 5102: malformed bracket in legacy lyrics (also missing valid timestamps), NOT downloaded
    sqlx::query("INSERT INTO tracks (id, title) VALUES (5102, 'Malformed Legacy')")
        .execute(&mut *tx)
        .await
        .expect("track 5102");
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file) \
         VALUES (5102, 'LRC', 'line', 'lrclib', '[12:3]Broken only', 'en', 0)",
    )
    .execute(&mut *tx)
    .await
    .expect("legacy 5102");

    // Track 5103: plain text marked as lrc in lyrics_versions (missing timestamps), downloaded & not embedded
    sqlx::query("INSERT INTO tracks (id, title) VALUES (5103, 'Missing TS Version')")
        .execute(&mut *tx)
        .await
        .expect("track 5103");
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (5103, '/music/5103.flac')")
        .execute(&mut *tx)
        .await
        .expect("download 5103");
    sqlx::query(
        "INSERT INTO lyrics_versions \
         (track_id, provider_id, language, format, sync_level, content, content_hash, embedded_in_file) \
         VALUES (5103, 'lrclib_synced', 'en', 'lrc', 'line', 'No timestamps at all', '0000000000000000000000000000000000000000000000000000000000005103', 0)",
    )
    .execute(&mut *tx)
    .await
    .expect("version 5103");

    // Track 5104: plain format (NOT lrc) in legacy lyrics, downloaded & not embedded -> only in not_embedded
    sqlx::query("INSERT INTO tracks (id, title) VALUES (5104, 'Plain Legacy')")
        .execute(&mut *tx)
        .await
        .expect("track 5104");
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (5104, '/music/5104.flac')")
        .execute(&mut *tx)
        .await
        .expect("download 5104");
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file) \
         VALUES (5104, 'plain', 'none', 'genius', 'Just plain lyrics', 'en', 0)",
    )
    .execute(&mut *tx)
    .await
    .expect("legacy 5104");

    // Track 5105: valid LRC in legacy lyrics, downloaded & already embedded -> no issues
    sqlx::query("INSERT INTO tracks (id, title) VALUES (5105, 'Embedded Legacy')")
        .execute(&mut *tx)
        .await
        .expect("track 5105");
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (5105, '/music/5105.flac')")
        .execute(&mut *tx)
        .await
        .expect("download 5105");
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file) \
         VALUES (5105, 'lrc', 'line', 'lrclib', '[00:01.00]Valid', 'en', 1)",
    )
    .execute(&mut *tx)
    .await
    .expect("legacy 5105");

    // Track 5106: downloaded file marked missing on disk -> NOT counted as downloaded/not_embedded
    sqlx::query("INSERT INTO tracks (id, title) VALUES (5106, 'Missing File')")
        .execute(&mut *tx)
        .await
        .expect("track 5106");
    sqlx::query(
        "INSERT INTO downloads (track_id, file_path, missing_since) \
         VALUES (5106, '/music/5106.flac', '2026-01-01T00:00:00Z')",
    )
    .execute(&mut *tx)
    .await
    .expect("download 5106");
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file) \
         VALUES (5106, 'plain', 'none', 'genius', 'Missing file on disk', 'en', 0)",
    )
    .execute(&mut *tx)
    .await
    .expect("legacy 5106");

    // Legacy row with NULL track_id must be ignored without breaking LRC decoding.
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file) \
         VALUES (NULL, 'lrc', 'line', 'lrclib', '[99:99.00]Orphan', 'en', 0)",
    )
    .execute(&mut *tx)
    .await
    .expect("legacy null track_id");

    // Track 5105 also has an unembedded duplicate legacy row; embedded_in_file=1 wins.
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language, embedded_in_file) \
         VALUES (5105, 'plain', 'none', 'genius', 'Stale legacy duplicate', 'en', 0)",
    )
    .execute(&mut *tx)
    .await
    .expect("legacy 5105 duplicate");

    tx.commit().await.expect("commit tx");

    let report = compute_lyrics_quality_report(&pool)
        .await
        .expect("quality report");

    assert_eq!(report.invalid_timestamp_track_ids, vec![5101, 5102]);
    assert_eq!(report.missing_timestamp_track_ids, vec![5102, 5103]);
    assert_eq!(report.not_embedded_track_ids, vec![5101, 5103, 5104]);
}

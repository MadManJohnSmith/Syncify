//! LY09a (#438) — Persistencia del Pin de Versión activa (ADR-0018 decisión 2).
//!
//! El Pin vive en la fila de `lyrics_versions` y sobrevive a la re-observación
//! de la misma versión. El re-fetch karaoke reescribe la fila histórica en su
//! sitio; por eso fijar una fila de `lyrics` la materializa como versión: el
//! Pin apunta al contenido que el usuario eligió, no a la fila que sigue
//! cambiando. Sin Pin decide la regla; con Pin manda el Pin.

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};
use syncify_tauri_lib::services::lyrics_versions::{
    active_version, list_unified_versions, pin_candidate, pin_version, pinned_version,
    record_version, LyricsVersionOrigin, NewLyricsVersion,
};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// `sqlite::memory:` sin nombre comparte el mismo espacio de BD entre pools
/// del proceso; cada test necesita su propia base limpia.
fn unique_memory_uri() -> String {
    format!(
        "sqlite:file:ly09a_pin_{}?mode=memory&cache=shared",
        uuid::Uuid::new_v4().simple()
    )
}

async fn connect(uri: &str) -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(uri)
        .await
        .expect("conectar BD :memory:");
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("foreign keys");
    pool
}

async fn setup_db() -> Pool<Sqlite> {
    let pool = connect(&unique_memory_uri()).await;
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

async fn seed_legacy(
    pool: &Pool<Sqlite>,
    track_id: i64,
    format: &str,
    sync_level: &str,
    source: &str,
    language: &str,
    content: &str,
) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(track_id)
    .bind(format)
    .bind(sync_level)
    .bind(source)
    .bind(content)
    .bind(language)
    .fetch_one(pool)
    .await
    .expect("fila histórica")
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
) -> i64 {
    record_version(
        pool,
        &version(track_id, provider_id, language, format, sync_level, content),
    )
    .await
    .expect("versión registrada")
    .id
}

/// El re-fetch karaoke reescribe la fila histórica en su sitio. Si el usuario
/// fijó esa fila, el Pin debe conservar el contenido elegido: para eso la
/// materialización crea una versión congelada y la fila vieja puede cambiar.
#[tokio::test]
async fn test_legacy_pin_survives_the_in_place_karaoke_refetch() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Legacy Refetched").await;
    let legacy_id = seed_legacy(
        &pool,
        track,
        "lrc",
        "line",
        "LRCLIB",
        "en",
        "[00:01.00]chosen line",
    )
    .await;

    let pinned = pin_candidate(&pool, track, legacy_id)
        .await
        .expect("Pin de fila histórica");
    assert_eq!(pinned.origin, LyricsVersionOrigin::Version);
    assert_eq!(pinned.provider_id, "lrclib_synced");
    assert_eq!(pinned.content, "[00:01.00]chosen line");
    assert!(pinned.pinned_at.is_some());

    // La unión no duplica la observación materializada.
    let candidates = list_unified_versions(&pool, track).await.expect("unión");
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].origin, LyricsVersionOrigin::Version);

    // Re-fetch karaoke: `lyrics` hace ON CONFLICT(track_id, format) y cambia el
    // contenido de la misma fila; el dual-write registra la observación nueva.
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(track_id, format) DO UPDATE SET
             sync_level = excluded.sync_level,
             source = excluded.source,
             content = excluded.content,
             language = excluded.language",
    )
    .bind(track)
    .bind("lrc")
    .bind("word")
    .bind("LRCLIB")
    .bind("[00:01.00]karaoke replacement")
    .bind("en")
    .execute(&pool)
    .await
    .expect("re-fetch en su sitio");
    record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "word",
        "[00:01.00]karaoke replacement",
    )
    .await;

    let pinned_row = pinned_version(&pool, track)
        .await
        .expect("lectura del Pin")
        .expect("el Pin sigue ahí");
    assert_eq!(
        pinned_row.content, "[00:01.00]chosen line",
        "el Pin conserva el contenido elegido"
    );

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.content, "[00:01.00]chosen line");
    assert!(active.pinned_at.is_some());
}

/// La pertenencia se comprueba antes de tocar nada: una versión de otra pista
/// falla y la pista conserva su Pin.
#[tokio::test]
async fn test_foreign_version_cannot_steal_the_pin() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Owner").await;
    let other = seed_track(&pool, "Foreign").await;
    let own = record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]own",
    )
    .await;
    let foreign = record(
        &pool,
        other,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]foreign",
    )
    .await;
    pin_version(&pool, track, own).await.expect("Pin propio");

    let error = pin_version(&pool, track, foreign)
        .await
        .expect_err("una versión ajena no se fija");
    assert!(error.contains("does not belong"), "{error}");

    let pinned = pinned_version(&pool, track)
        .await
        .expect("lectura del Pin")
        .expect("el Pin propio sigue");
    assert_eq!(pinned.id, own);
}

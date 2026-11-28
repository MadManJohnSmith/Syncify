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
    active_version, clear_pin, list_unified_versions, pin_candidate, pin_version, pinned_version,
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

/// Re-observar la misma identidad y el mismo contenido refresca el Nivel de
/// sincronía pero no toca el Pin: el usuario fijó la observación, no una
/// versión de sesión.
#[tokio::test]
async fn test_pin_survives_reobservation_of_the_same_version() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Reobserved Pin").await;
    let pinned_id = record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]same line",
    )
    .await;
    let pinned = pin_version(&pool, track, pinned_id)
        .await
        .expect("Pin de versión");
    let pinned_at = pinned.pinned_at.expect("la fila queda fijada");

    // El re-fetch karaoke vuelve a observar el mismo contenido con un nivel
    // mejor: el upsert refresca `sync_level` conservando id y `pinned_at`.
    let reobserved = record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "word",
        "[00:01.00]same line",
    )
    .await;
    assert_eq!(reobserved, pinned_id, "la identidad no cambia");

    let still_pinned = pinned_version(&pool, track)
        .await
        .expect("lectura del Pin")
        .expect("el Pin sigue ahí");
    assert_eq!(still_pinned.id, pinned_id);
    assert_eq!(still_pinned.sync_level, "word");
    assert_eq!(still_pinned.pinned_at.as_deref(), Some(pinned_at.as_str()));

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.id, pinned_id);
}

/// Una versión nueva con mejor Nivel de sincronía no desplaza a la pineada.
#[tokio::test]
async fn test_finer_version_does_not_degrade_the_pin() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Finer Arrives").await;
    let pinned = record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]line",
    )
    .await;
    let pinned_at = pin_version(&pool, track, pinned)
        .await
        .expect("Pin")
        .pinned_at;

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

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.id, pinned);
    assert_eq!(active.sync_level, "line");
    assert_eq!(active.pinned_at, pinned_at);
}

/// Fijar el id de frontera del almacén de versiones (negativo) fija la fila
/// correcta sin materializar nada.
#[tokio::test]
async fn test_pin_candidate_accepts_the_version_wire_id() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Wire Version").await;
    let fine = record(
        &pool,
        track,
        "apple_music_ttml",
        "en",
        "ttml",
        "syllable",
        "<00:01.00>syllable",
    )
    .await;
    let coarse = record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]line",
    )
    .await;

    let pinned = pin_candidate(&pool, track, -coarse)
        .await
        .expect("Pin por id de frontera");
    assert_eq!(pinned.origin, LyricsVersionOrigin::Version);
    assert_eq!(pinned.id, coarse);
    assert!(pinned.pinned_at.is_some());

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.id, coarse, "gana el Pin sobre el nivel más fino");
    assert_ne!(active.id, fine);

    // Un id de frontera sin rango no debe desbordar al negarlo.
    let error = pin_candidate(&pool, track, i64::MIN)
        .await
        .expect_err("id fuera de rango");
    assert!(error.contains("out of range"), "{error}");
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

/// Sin Pin manda la regla; afijar devuelve la decisión a la regla.
#[tokio::test]
async fn test_unpin_returns_to_the_rule() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Unpin").await;
    let coarse = record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]line",
    )
    .await;
    let fine = record(
        &pool,
        track,
        "apple_music_ttml",
        "en",
        "ttml",
        "syllable",
        "<00:01.00>syllable",
    )
    .await;
    pin_version(&pool, track, coarse)
        .await
        .expect("Pin de la gruesa");

    assert!(clear_pin(&pool, track).await.expect("afijar"));
    assert!(!clear_pin(&pool, track).await.expect("afijar sin Pin"));
    assert!(pinned_version(&pool, track)
        .await
        .expect("lectura del Pin")
        .is_none());

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.id, fine, "sin Pin gana el Nivel más fino");
}

/// Un Pin por pista: fijar otra versión de la misma pista retira el anterior.
#[tokio::test]
async fn test_pin_moves_between_versions_of_the_same_track() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Moved Pin").await;
    let first = record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]first",
    )
    .await;
    let second = record(
        &pool,
        track,
        "tekstowo_plain",
        "en",
        "plain",
        "none",
        "second",
    )
    .await;
    pin_version(&pool, track, first).await.expect("primer Pin");
    pin_version(&pool, track, second)
        .await
        .expect("segundo Pin");

    let pinned_rows: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM lyrics_versions WHERE track_id = ? AND pinned_at IS NOT NULL",
    )
    .bind(track)
    .fetch_all(&pool)
    .await
    .expect("filas fijadas");
    assert_eq!(pinned_rows, vec![second]);

    let pinned = pinned_version(&pool, track)
        .await
        .expect("lectura del Pin")
        .expect("hay Pin");
    assert_eq!(pinned.id, second);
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

/// Una fila histórica de otra pista tampoco se materializa ni deja rastro.
#[tokio::test]
async fn test_foreign_legacy_row_cannot_be_pinned() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Owner Legacy").await;
    let other = seed_track(&pool, "Foreign Legacy").await;
    let foreign = seed_legacy(
        &pool,
        other,
        "lrc",
        "line",
        "LRCLIB",
        "en",
        "[00:01.00]foreign",
    )
    .await;

    let error = pin_candidate(&pool, track, foreign)
        .await
        .expect_err("una fila ajena no se fija");
    assert!(error.contains("does not belong"), "{error}");

    let versions: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM lyrics_versions WHERE track_id = ?")
            .bind(track)
            .fetch_one(&pool)
            .await
            .expect("conteo");
    assert_eq!(versions, 0, "la transacción no dejó una versión suelta");
}

/// El Pin es estado persistido: otra conexión a la misma base lo ve igual.
#[tokio::test]
async fn test_pin_is_visible_from_another_connection() {
    let uri = unique_memory_uri();
    let writer = connect(&uri).await;
    MIGRATOR.run(&writer).await.expect("migraciones reales");
    let track = seed_track(&writer, "Persisted Pin").await;
    let chosen = record(
        &writer,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]chosen",
    )
    .await;
    pin_version(&writer, track, chosen).await.expect("Pin");

    let reader = connect(&uri).await;
    let pinned = pinned_version(&reader, track)
        .await
        .expect("lectura del Pin")
        .expect("el Pin sobrevive a la conexión");
    assert_eq!(pinned.id, chosen);
    assert!(pinned.pinned_at.is_some());

    let active = active_version(&reader, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.id, chosen);
}

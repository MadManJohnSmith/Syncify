//! LY08b (#411) — Versión activa sobre la unión de `lyrics_versions` y
//! `lyrics` (ADR-0018 decisiones 2-3).
//!
//! Fija la regla: el Pin manda; sin Pin gana el Nivel de sincronía más fino,
//! después el idioma preferido y después la prioridad de Fuente. El formato
//! deja de ordenar (la anomalía `lrc > plain > ttml` desaparece). El tipo de
//! letra de la biblioteca se deriva de la misma Versión activa.

use std::sync::Arc;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};
use syncify_tauri_lib::commands::lyrics::{
    get_all_lyrics, get_lyrics, get_lyrics_versions, pin_lyrics_version, unpin_lyrics_version,
};
use syncify_tauri_lib::services::lyrics_versions::{
    active_lyrics_type_sql, active_version, legacy_provider_id, list_unified_versions, pin_version,
    pinned_version, record_version, unified_distinct_tracks_sql, LyricsVersionOrigin,
    NewLyricsVersion,
};
use syncify_tauri_lib::services::ConcurrencyManager;
use syncify_tauri_lib::worker::DownloadWorkerState;
use syncify_tauri_lib::{AppState, EnrichmentWorkerState};
use tauri::Manager;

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

async fn set_preferred_language(pool: &Pool<Sqlite>, language: &str) {
    sqlx::query("UPDATE lyrics_config SET preferred_language = ? WHERE id = 1")
        .bind(language)
        .execute(pool)
        .await
        .expect("preferencia de idioma");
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

fn test_app(pool: &Pool<Sqlite>) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool.clone(),
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(ConcurrencyManager::new()),
    });
    app
}

/// El consumidor IPC `get_lyrics` devuelve la Versión activa de la unión y no
/// la prioridad fija por formato; `get_all_lyrics` expone ambas observaciones.
#[tokio::test]
async fn test_get_lyrics_returns_the_active_union_version() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "IPC Active").await;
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

    let app = test_app(&pool);
    let lyrics = get_lyrics(app.state::<AppState>(), track)
        .await
        .expect("get_lyrics")
        .expect("hay letra activa");
    assert_eq!(lyrics.format, "ttml");
    assert_eq!(lyrics.sync_level.as_deref(), Some("word"));
    assert_eq!(lyrics.source.as_deref(), Some("apple_music_ttml"));
    assert!(
        lyrics.id < 0,
        "el id de la versión nueva no colisiona con la fila histórica"
    );

    let all = get_all_lyrics(app.state::<AppState>(), Some(100), Some(0), None)
        .await
        .expect("get_all_lyrics");
    assert_eq!(all.len(), 2, "la unión conserva fila histórica y versión");
}

/// El Nivel de sincronía es el primer criterio: una versión de palabra en un
/// idioma no preferido sigue ganando a una de línea en el preferido.
#[tokio::test]
async fn test_sync_level_precedes_language_preference() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Language Ordering").await;
    set_preferred_language(&pool, "es").await;

    record(
        &pool,
        track,
        "lrclib_synced",
        "es",
        "lrc",
        "line",
        "[00:01.00]linea preferida",
    )
    .await;
    record(
        &pool,
        track,
        "lrclib_synced",
        "ja",
        "lrc",
        "word",
        "[00:01.00]palabra no preferida",
    )
    .await;

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.language, "ja");
    assert_eq!(active.sync_level, "word");
}

/// A igual Nivel de sincronía, el idioma preferido desempata antes que la
/// prioridad de Fuente.
#[tokio::test]
async fn test_language_preference_breaks_sync_ties() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Language Tie").await;
    set_preferred_language(&pool, "es").await;

    // La Fuente de mayor prioridad (apple_music_ttml, 1) está en inglés; la de
    // menor prioridad está en el idioma preferido.
    record(
        &pool,
        track,
        "apple_music_ttml",
        "en",
        "lrc",
        "line",
        "[00:01.00]english line",
    )
    .await;
    record(
        &pool,
        track,
        "tekstowo_plain",
        "es",
        "lrc",
        "line",
        "[00:01.00]linea espanola",
    )
    .await;

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.language, "es");
    assert_eq!(active.provider_id, "tekstowo_plain");
}

/// A igual Nivel e idioma, gana la Fuente con menor `priority` del catálogo.
#[tokio::test]
async fn test_source_priority_breaks_remaining_ties() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Source Priority").await;
    set_preferred_language(&pool, "original").await;

    record(
        &pool,
        track,
        "tekstowo_plain",
        "es",
        "lrc",
        "line",
        "[00:01.00]low priority",
    )
    .await;
    record(
        &pool,
        track,
        "apple_music_ttml",
        "es",
        "lrc",
        "line",
        "[00:01.00]high priority",
    )
    .await;

    let active = active_version(&pool, track)
        .await
        .expect("versión activa")
        .expect("hay candidatas");
    assert_eq!(active.provider_id, "apple_music_ttml");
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

/// El tipo de letra de la biblioteca sale de la Versión activa de la unión:
/// el formato no participa y una versión nueva mejora el tipo de una fila
/// histórica.
#[tokio::test]
async fn test_lyrics_type_follows_the_active_version() {
    let pool = setup_db().await;
    let timed = seed_track(&pool, "Timed Only").await;
    let synced = seed_track(&pool, "Improved By Version").await;
    let plain = seed_track(&pool, "Plain Only").await;
    let none = seed_track(&pool, "No Lyrics").await;

    seed_legacy(
        &pool,
        timed,
        "lrc",
        "line",
        "LRCLIB",
        "en",
        "[00:01.00]line",
    )
    .await;
    seed_legacy(
        &pool,
        synced,
        "lrc",
        "line",
        "LRCLIB",
        "en",
        "[00:01.00]line",
    )
    .await;
    record(
        &pool,
        synced,
        "apple_music_ttml",
        "en",
        "plain",
        "word",
        "better version",
    )
    .await;
    seed_legacy(
        &pool,
        plain,
        "plain",
        "none",
        "LRCLIB Plain",
        "en",
        "plain text",
    )
    .await;

    let sql = format!(
        "SELECT {} FROM tracks t WHERE t.id = ?",
        active_lyrics_type_sql("t.id")
    );
    let type_of = |track_id: i64| {
        let sql = sql.clone();
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(&sql)
                .bind(track_id)
                .fetch_one(&pool)
                .await
                .expect("tipo de letra")
        }
    };

    assert_eq!(type_of(timed).await, "timed");
    assert_eq!(
        type_of(synced).await,
        "synced",
        "la versión de palabra de la unión gana a la fila histórica de línea"
    );
    assert_eq!(type_of(plain).await, "plain");
    assert_eq!(type_of(none).await, "none");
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

/// Las etiquetas históricas se traducen al id canónico del catálogo; un id que
/// ya es canónico no se reinterpreta (y `lrclib_plain` no cae en `_synced`).
#[test]
fn test_legacy_provider_labels_map_to_canonical_ids() {
    assert_eq!(legacy_provider_id("LRCLIB"), "lrclib_synced");
    assert_eq!(legacy_provider_id("LRCLIB Plain"), "lrclib_plain");
    assert_eq!(legacy_provider_id("lrclib_plain"), "lrclib_plain");
    assert_eq!(legacy_provider_id("Apple Music TTML"), "apple_music_ttml");
    assert_eq!(legacy_provider_id("NetEase Cloud Music"), "netease_synced");
    assert_eq!(legacy_provider_id("lrclib.net"), "lrclib_synced");
    assert_eq!(legacy_provider_id("sidecar"), "sidecar");
    assert_eq!(legacy_provider_id("  "), "unknown");
}

/// Los recuentos masivos de la unión ven las versiones aunque no exista fila
/// histórica, que es lo que consumen estadísticas y filtros de biblioteca.
#[tokio::test]
async fn test_unified_counts_see_versions_without_legacy_rows() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "Version Only").await;
    record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]version only",
    )
    .await;

    let sql = unified_distinct_tracks_sql("");
    let tracks: i64 = sqlx::query_scalar(&sql)
        .fetch_one(&pool)
        .await
        .expect("recuento de la unión");
    assert_eq!(tracks, 1);
}

// ==============================================
// LY09b (#439) — IPC del listado y del Pin
// ==============================================

/// `get_lyrics_versions` expone la identidad persistida de cada candidata
/// (Fuente canónica, etiqueta histórica, idioma y formato) y marca la Versión
/// activa que resuelve el backend.
#[tokio::test]
async fn test_get_lyrics_versions_exposes_real_identity_and_active_version() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "IPC Listing").await;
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
    record(
        &pool,
        track,
        "musixmatch_plain",
        "",
        "plain",
        "none",
        "plain words",
    )
    .await;

    let app = test_app(&pool);
    let listing = get_lyrics_versions(app.state::<AppState>(), track)
        .await
        .expect("get_lyrics_versions");
    assert_eq!(listing.len(), 3, "la unión ve fila histórica y versiones");

    let historical = listing
        .iter()
        .find(|version| version.provider_id == "lrclib_synced")
        .expect("fila histórica traducida");
    assert_eq!(historical.source, "LRCLIB");
    assert_eq!(historical.language.as_deref(), Some("en"));
    assert_eq!(historical.format, "lrc");
    assert!(!historical.active);
    assert!(!historical.pinned);

    let active = listing
        .iter()
        .find(|version| version.active)
        .expect("versión activa");
    assert_eq!(active.provider_id, "apple_music_ttml");
    assert_eq!(active.format, "ttml");
    assert_eq!(active.sync_level, "word");
    assert!(active.pinned_at.is_none());

    let unknown = listing
        .iter()
        .find(|version| version.provider_id == "musixmatch_plain")
        .expect("versión sin idioma");
    assert_eq!(
        unknown.language, None,
        "el idioma desconocido persistido como und se expone ausente"
    );
}

/// `pin_lyrics_version` fija la versión pedida y devuelve el listado ya
/// refrescado; el Pin sobrevive a una lectura nueva y manda en `get_lyrics`.
#[tokio::test]
async fn test_pin_lyrics_version_persists_and_wins_the_active_version() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "IPC Pin").await;
    record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]line version",
    )
    .await;
    record(
        &pool,
        track,
        "apple_music_ttml",
        "en",
        "ttml",
        "word",
        "<00:01.00>word version",
    )
    .await;

    let app = test_app(&pool);
    let before = get_lyrics_versions(app.state::<AppState>(), track)
        .await
        .expect("listado previo");
    let line_id = before
        .iter()
        .find(|version| version.format == "lrc")
        .expect("versión lrc")
        .id;
    assert!(
        !before
            .iter()
            .find(|version| version.id == line_id)
            .expect("versión lrc")
            .active,
        "sin pin la regla prefiere la versión de palabra"
    );

    let after = pin_lyrics_version(app.state::<AppState>(), track, line_id)
        .await
        .expect("pin_lyrics_version");
    let pinned = after
        .iter()
        .find(|version| version.id == line_id)
        .expect("versión fijada");
    assert!(pinned.pinned, "la respuesta refleja el pin persistido");
    assert!(pinned.active, "con pin manda el pin");
    assert!(pinned.pinned_at.is_some());
    assert_eq!(
        after.iter().filter(|version| version.pinned).count(),
        1,
        "como mucho un Pin por pista"
    );

    // Persistencia: una lectura nueva y el resolutor ven el mismo Pin.
    let fresh = get_lyrics_versions(app.state::<AppState>(), track)
        .await
        .expect("listado nuevo");
    assert!(
        fresh
            .iter()
            .find(|version| version.id == line_id)
            .expect("versión fijada")
            .pinned
    );
    let resolved = get_lyrics(app.state::<AppState>(), track)
        .await
        .expect("get_lyrics")
        .expect("hay letra activa");
    assert_eq!(resolved.id, line_id);
    assert_eq!(resolved.format, "lrc");

    let stored = pinned_version(&pool, track)
        .await
        .expect("lectura del pin")
        .expect("hay pin en el almacén");
    assert_eq!(
        stored.id, -line_id,
        "el id de frontera negativo es una versión"
    );
}

/// `unpin_lyrics_version` retira el Pin y la regla vuelve a resolver la activa.
#[tokio::test]
async fn test_unpin_lyrics_version_returns_control_to_the_rule() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "IPC Unpin").await;
    record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]line version",
    )
    .await;
    record(
        &pool,
        track,
        "apple_music_ttml",
        "en",
        "ttml",
        "word",
        "<00:01.00>word version",
    )
    .await;

    let app = test_app(&pool);
    let listed = get_lyrics_versions(app.state::<AppState>(), track)
        .await
        .expect("listado");
    let line_id = listed
        .iter()
        .find(|version| version.format == "lrc")
        .expect("versión lrc")
        .id;
    pin_lyrics_version(app.state::<AppState>(), track, line_id)
        .await
        .expect("pin");

    let after = unpin_lyrics_version(app.state::<AppState>(), track)
        .await
        .expect("unpin_lyrics_version");
    assert!(after.iter().all(|version| !version.pinned));
    let active = after
        .iter()
        .find(|version| version.active)
        .expect("versión activa tras afijar");
    assert_eq!(active.format, "ttml");
    assert_eq!(active.provider_id, "apple_music_ttml");

    assert!(pinned_version(&pool, track)
        .await
        .expect("lectura del pin")
        .is_none());
    let resolved = get_lyrics(app.state::<AppState>(), track)
        .await
        .expect("get_lyrics")
        .expect("hay letra activa");
    assert_eq!(resolved.format, "ttml");
}

/// Fijar una fila histórica desde IPC la materializa como versión: el Pin
/// congela el contenido elegido aunque la regla prefiera otra candidata.
#[tokio::test]
async fn test_pin_lyrics_version_materialises_a_historical_row() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "IPC Legacy Pin").await;
    let legacy_content = "[00:01.00]legacy frozen";
    seed_legacy(&pool, track, "lrc", "line", "LRCLIB", "en", legacy_content).await;
    record(
        &pool,
        track,
        "apple_music_ttml",
        "en",
        "ttml",
        "word",
        "<00:01.00>word version",
    )
    .await;

    let app = test_app(&pool);
    let listing = get_lyrics_versions(app.state::<AppState>(), track)
        .await
        .expect("listado");
    let historical = listing
        .iter()
        .find(|version| version.id > 0)
        .expect("fila histórica con id positivo");
    assert_eq!(historical.format, "lrc");
    assert_eq!(historical.source, "LRCLIB");

    let after = pin_lyrics_version(app.state::<AppState>(), track, historical.id)
        .await
        .expect("pin de fila histórica");
    let pinned = after
        .iter()
        .find(|version| version.pinned)
        .expect("pin materializado");
    assert!(
        pinned.id < 0,
        "la fila histórica pasa a ser una versión del almacén nuevo"
    );
    assert!(pinned.active, "el Pin materializado manda");
    assert_eq!(pinned.format, "lrc");
    assert_eq!(pinned.language.as_deref(), Some("en"));

    let resolved = get_lyrics(app.state::<AppState>(), track)
        .await
        .expect("get_lyrics")
        .expect("hay letra activa");
    assert_eq!(resolved.content, legacy_content);
    assert_eq!(resolved.id, pinned.id);
}

/// Un id de otra pista no cambia el Pin: la comprobación de pertenencia y la
/// escritura comparten transacción y el Pin anterior sigue intacto.
#[tokio::test]
async fn test_pin_lyrics_version_rejects_a_foreign_version_without_losing_the_pin() {
    let pool = setup_db().await;
    let track = seed_track(&pool, "IPC Owner").await;
    let other = seed_track(&pool, "IPC Other").await;
    record(
        &pool,
        track,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]own line",
    )
    .await;
    record(
        &pool,
        track,
        "apple_music_ttml",
        "en",
        "ttml",
        "word",
        "<00:01.00>own word",
    )
    .await;
    record(
        &pool,
        other,
        "lrclib_synced",
        "en",
        "lrc",
        "line",
        "[00:01.00]foreign line",
    )
    .await;

    let app = test_app(&pool);
    let own = get_lyrics_versions(app.state::<AppState>(), track)
        .await
        .expect("listado propio");
    let own_line = own
        .iter()
        .find(|version| version.format == "lrc")
        .expect("versión propia")
        .id;
    pin_lyrics_version(app.state::<AppState>(), track, own_line)
        .await
        .expect("pin propio");

    let foreign = get_lyrics_versions(app.state::<AppState>(), other)
        .await
        .expect("listado ajeno")
        .into_iter()
        .find(|version| version.active)
        .expect("versión ajena")
        .id;
    let error = pin_lyrics_version(app.state::<AppState>(), track, foreign)
        .await
        .expect_err("una versión de otra pista no se fija");
    assert!(
        error.contains("does not belong"),
        "el error explica la pertenencia: {error}"
    );

    let after = get_lyrics_versions(app.state::<AppState>(), track)
        .await
        .expect("listado tras el rechazo");
    assert_eq!(after.iter().filter(|version| version.pinned).count(), 1);
    assert!(
        after
            .iter()
            .find(|version| version.id == own_line)
            .expect("versión propia")
            .pinned
    );
}

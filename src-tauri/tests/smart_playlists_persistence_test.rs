//! TASK-21: Suite for Smart Playlists Rules Evaluation, Dynamic Counts, and Persistence
//!
//! Validates:
//! 1. Dynamic preview count by genre (contains, is, isNot).
//! 2. Dynamic preview count by release year (is, greaterThan, lessThan).
//! 3. Dynamic preview count by audio quality (lossless, hires, lossy).
//! 4. Combinations of multiple rules (e.g. genre + year + quality).
//! 5. Durable persistence and recovery of smart playlists and matching playlist_tracks in SQLite.
//! 6. Handling of empty rules and invalid rule inputs.

use sqlx::sqlite::SqlitePool;
use std::time::Instant;
use syncify_tauri_lib::commands::{
    create_smart_playlist_core, preview_smart_playlist_core, preview_smart_playlist_count_core,
    refresh_all_smart_playlists, refresh_smart_playlist_core, update_smart_playlist_core,
};

async fn create_test_db() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    // Seed services and accounts
    sqlx::query(
        "INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) \
         VALUES (1, 'spotify', 0, 'lossy'), (2, 'tidal', 1, 'hires'), (3, 'qobuz', 1, 'hires')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT OR IGNORE INTO accounts (id, service_id, display_name, is_active) \
         VALUES (1, 1, 'Local Account', 1), (2, 2, 'Tidal Account', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    pool
}

async fn seed_test_catalog(pool: &SqlitePool) {
    // Artists
    sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Queen'), (2, 'Daft Punk'), (3, 'Michael Jackson')")
        .execute(pool)
        .await
        .unwrap();

    // Albums
    sqlx::query(
        "INSERT INTO albums (id, title, release_date) VALUES \
         (1, 'A Night at the Opera', '1975-11-21'), \
         (2, 'Discovery', '2001-03-12'), \
         (3, 'Thriller', '1982-11-30')",
    )
    .execute(pool)
    .await
    .unwrap();

    // Tracks
    // Track 1: Queen - Bohemian Rhapsody (1975, Rock, lossless)
    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, genre, audio_quality, created_at) \
         VALUES (1, 'Bohemian Rhapsody', 1, 'Rock', 'lossless', '2023-01-01 10:00:00')",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (1, 1, 'primary')")
        .execute(pool)
        .await
        .unwrap();

    // Track 2: Queen - Love of My Life (1975, Classic Rock, hires)
    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, genre, audio_quality, created_at) \
         VALUES (2, 'Love of My Life', 1, 'Classic Rock', 'hires', '2023-02-01 10:00:00')",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (2, 1, 'primary')")
        .execute(pool)
        .await
        .unwrap();

    // Track 3: Daft Punk - One More Time (2001, Electronic, lossy)
    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, genre, audio_quality, created_at) \
         VALUES (3, 'One More Time', 2, 'Electronic', 'lossy', '2023-03-01 10:00:00')",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (3, 2, 'primary')")
        .execute(pool)
        .await
        .unwrap();

    // Track 4: Michael Jackson - Billie Jean (1982, Pop, lossless)
    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, genre, audio_quality, created_at) \
         VALUES (4, 'Billie Jean', 3, 'Pop', 'lossless', '2023-04-01 10:00:00')",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (4, 3, 'primary')")
        .execute(pool)
        .await
        .unwrap();
}

/// Reglas JSON -> conteo esperado sobre el mismo catálogo sembrado. Agrupa
/// las reglas combinadas v1, los campos nuevos v2 y los grupos anidados con su
/// precedencia: solo cambian las reglas y el conteo.
#[tokio::test]
async fn test_preview_rule_tables_count_on_seeded_catalog() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;
    seed_v2_fields(&pool).await;

    // (reglas JSON, conteo esperado, descripción)
    let cases = [
        // Combinadas v1: Rock AND lossless -> Bohemian Rhapsody.
        (
            r#"[
                {"field":"genre","operator":"contains","value":"Rock"},
                {"field":"quality","operator":"is","value":"lossless"}
            ]"#,
            1,
            "Expected exactly 1 rock lossless track",
        ),
        // Combinadas v1: Rock AND year < 1980 AND hires -> Love of My Life.
        (
            r#"[
                {"field":"genre","operator":"contains","value":"Rock"},
                {"field":"year","operator":"lessThan","value":"1980"},
                {"field":"quality","operator":"is","value":"hires"}
            ]"#,
            1,
            "Expected 1 track for complex query",
        ),
        // Combinadas v1 sin coincidencias.
        (
            r#"[
                {"field":"genre","operator":"contains","value":"Rock"},
                {"field":"year","operator":"greaterThan","value":"2010"}
            ]"#,
            0,
            "Expected 0 tracks for non-matching combination",
        ),
        // Campos nuevos v2.
        (
            r#"{"version":2,"rules":[{"field":"album","operator":"contains","value":"thriller"}]}"#,
            1,
            "álbum Thriller es la pista 4",
        ),
        (
            r#"{"version":2,"rules":[{"field":"duration","operator":"lessThan","value":200}]}"#,
            1,
            "menos de 200 s es la pista 2",
        ),
        (
            r#"{"version":2,"rules":[{"field":"playCount","operator":"greaterThan","value":10}]}"#,
            2,
            "más de 10 reproducciones: 1 y 3",
        ),
        (
            r#"{"version":2,"rules":[{"field":"lastPlayed","operator":"greaterThanOrEqual","value":"2026-11-15"}]}"#,
            1,
            "último play reciente: pista 3",
        ),
        (
            r#"{"version":2,"rules":[{"field":"favorite","operator":"is","value":"true"}]}"#,
            2,
            "favoritas: pistas 1 y 3",
        ),
        (
            r#"{"version":2,"rules":[{"field":"downloaded","operator":"is","value":"true"}]}"#,
            2,
            "descargadas: pistas 1 y 4",
        ),
        (
            r#"{"version":2,"rules":[{"field":"downloaded","operator":"isNot","value":"true"}]}"#,
            2,
            "sin descarga: pistas 2 y 3",
        ),
        // Grupos anidados: (Rock AND 1975) OR (Electronic AND playCount > 10) -> 1, 2 y 3.
        (
            r#"{
                "version": 2,
                "rules": [
                    {"match": "all", "rules": [
                        {"field": "genre", "operator": "contains", "value": "Rock"},
                        {"field": "year", "operator": "is", "value": "1975"}
                    ]},
                    {"match": "all", "rules": [
                        {"field": "genre", "operator": "is", "value": "Electronic"},
                        {"field": "playCount", "operator": "greaterThan", "value": 10}
                    ]}
                ],
                "match": "any"
            }"#,
            3,
            "OR de dos AND anidados",
        ),
        // Precedencia: Rock AND (hires OR año 2001) -> sólo pista 2. Un AND/OR
        // plano mal agrupado también incluiría la pista 3 (2001).
        (
            r#"{
                "version": 2,
                "rules": [
                    {"field": "genre", "operator": "contains", "value": "Rock"},
                    {"match": "any", "rules": [
                        {"field": "quality", "operator": "is", "value": "hires"},
                        {"field": "year", "operator": "is", "value": "2001"}
                    ]}
                ]
            }"#,
            1,
            "los paréntesis del grupo OR deben respetarse",
        ),
    ];

    for (rules, expected, case) in cases {
        let count = preview_smart_playlist_count_core(&pool, rules)
            .await
            .unwrap_or_else(|err| panic!("preview falló en '{case}': {err}"));
        assert_eq!(count, expected, "caso '{case}'");
    }
}

async fn seed_lyrics_coverage(pool: &SqlitePool) {
    // Track 1 (Bohemian Rhapsody): plain lyrics with real content.
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language) \
         VALUES (1, 'plain', 'none', 'genius', 'Is this the real life?', 'en')",
    )
    .execute(pool)
    .await
    .unwrap();

    // Track 2 (Love of My Life): line-synced lyrics with real content.
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language) \
         VALUES (2, 'lrc', 'line', 'lrclib_synced', '[00:12.00]Love of my life', 'en')",
    )
    .execute(pool)
    .await
    .unwrap();

    // Track 3 (One More Time): a lyrics row whose content is only whitespace.
    sqlx::query(
        "INSERT INTO lyrics (track_id, format, sync_level, source, content, language) \
         VALUES (3, 'plain', 'none', 'genius', '   ', 'en')",
    )
    .execute(pool)
    .await
    .unwrap();

    // Track 4 (Billie Jean) intentionally has no lyrics row.
}

#[tokio::test]
async fn test_has_lyrics_rule_matches_real_lyrics_schema() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;
    seed_lyrics_coverage(&pool).await;

    // has_lyrics = true -> tracks 1 and 2 have non-blank lyrics rows.
    let rules_with_lyrics = r#"[{"field":"hasLyrics","operator":"is","value":"true"}]"#;
    let count_with = preview_smart_playlist_count_core(&pool, rules_with_lyrics)
        .await
        .expect("Preview has_lyrics=true must not fail on the lyrics schema");
    assert_eq!(
        count_with, 2,
        "Only tracks with non-blank lyrics content must match"
    );

    // has_lyrics = false -> track 4 (no row) and track 3 (blank content).
    let rules_without_lyrics = r#"[{"field":"has_lyrics","operator":"is","value":"false"}]"#;
    let count_without = preview_smart_playlist_count_core(&pool, rules_without_lyrics)
        .await
        .expect("Preview has_lyrics=false must not fail on the lyrics schema");
    assert_eq!(
        count_without, 2,
        "Tracks without lyrics or with blank content must match the negation"
    );

    // Materializing the smart playlist must use the same predicate.
    let created = create_smart_playlist_core(&pool, "With Lyrics", rules_with_lyrics, Some(1))
        .await
        .expect("Create has_lyrics smart playlist");
    assert_eq!(created.track_count, 2);

    let materialized: Vec<(i64,)> = sqlx::query_as(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(created.id)
    .fetch_all(&pool)
    .await
    .expect("Query playlist_tracks");
    assert_eq!(
        materialized.into_iter().map(|(id,)| id).collect::<Vec<_>>(),
        vec![1, 2],
        "Materialized smart playlist must contain the tracks with real lyrics"
    );
}

// ============================================================================
// PL04a (#429): reglas v2 — campos nuevos, AND/OR anidados, orden y límite.
// ============================================================================

async fn seed_v2_fields(pool: &SqlitePool) {
    sqlx::query(
        "UPDATE tracks SET duration_ms = 355000, play_count = 12, \
         last_played = '2026-11-01 10:00:00', is_favorite = 1 WHERE id = 1",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE tracks SET duration_ms = 130000, play_count = 3, \
         last_played = NULL, is_favorite = 0 WHERE id = 2",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE tracks SET duration_ms = 320000, play_count = 40, \
         last_played = '2026-11-20 10:00:00', is_favorite = 1 WHERE id = 3",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE tracks SET duration_ms = 294000, play_count = 0, \
         last_played = '2025-01-01 10:00:00', is_favorite = 0 WHERE id = 4",
    )
    .execute(pool)
    .await
    .unwrap();

    // Descargadas: Bohemian Rhapsody y Billie Jean.
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (1, '/tmp/one.flac'), (4, '/tmp/four.flac')")
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn test_v2_sort_and_limit_match_materialization_and_preview() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;
    seed_v2_fields(&pool).await;

    let rules = r#"{
        "version": 2,
        "rules": [{"field": "genre", "operator": "contains", "value": "Rock"}],
        "sort": {"field": "playCount", "direction": "desc"},
        "limit": 1
    }"#;

    let created = create_smart_playlist_core(&pool, "Top Rock", rules, Some(1))
        .await
        .expect("create sorted smart playlist");
    assert_eq!(created.track_count, 1, "el límite recorta el resultado");

    let materialized: Vec<(i64,)> = sqlx::query_as(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(created.id)
    .fetch_all(&pool)
    .await
    .expect("playlist_tracks");
    assert_eq!(
        materialized.into_iter().map(|(id,)| id).collect::<Vec<_>>(),
        vec![1],
        "playCount desc pone Bohemian Rhapsody (12) delante"
    );

    let preview = preview_smart_playlist_core(&pool, rules, 0, Some(100))
        .await
        .expect("preview v2");
    assert_eq!(preview.count, created.track_count, "preview coincide");
    assert_eq!(preview.tracks.len(), 1);
    assert_eq!(preview.tracks[0].id, 1);
    assert_eq!(preview.tracks[0].play_count, 12);

    // Sin orden explícito, el desempate estable es id ascendente.
    let default_order =
        r#"{"version":2,"rules":[{"field":"genre","operator":"contains","value":"Rock"}]}"#;
    let page = preview_smart_playlist_core(&pool, default_order, 1, Some(1))
        .await
        .expect("preview page");
    assert_eq!(page.count, 2);
    assert_eq!(page.offset, 1);
    assert_eq!(page.tracks.len(), 1);
    assert_eq!(page.tracks[0].id, 2, "offset 1 sobre id asc");
}

#[tokio::test]
async fn test_v2_rejects_injection_and_out_of_range_values() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    // Campo y operador fuera de la lista blanca.
    let bad_field = r#"{"version":2,"rules":[{"field":"genre; DROP TABLE tracks; --","operator":"is","value":"Rock"}]}"#;
    assert!(preview_smart_playlist_count_core(&pool, bad_field)
        .await
        .is_err());

    let bad_operator =
        r#"{"version":2,"rules":[{"field":"genre","operator":"= ? OR 1=1 --","value":"Rock"}]}"#;
    assert!(preview_smart_playlist_count_core(&pool, bad_operator)
        .await
        .is_err());

    let bad_sort =
        r#"{"version":2,"rules":[],"sort":{"field":"title; DROP TABLE tracks","direction":"asc"}}"#;
    assert!(preview_smart_playlist_count_core(&pool, bad_sort)
        .await
        .is_err());

    let bad_direction =
        r#"{"version":2,"rules":[],"sort":{"field":"title","direction":"asc; --"}}"#;
    assert!(preview_smart_playlist_count_core(&pool, bad_direction)
        .await
        .is_err());

    let limit_zero =
        r#"{"version":2,"rules":[{"field":"genre","operator":"is","value":"Rock"}],"limit":0}"#;
    assert!(preview_smart_playlist_count_core(&pool, limit_zero)
        .await
        .is_err());

    let limit_over =
        r#"{"version":2,"rules":[{"field":"genre","operator":"is","value":"Rock"}],"limit":10001}"#;
    assert!(preview_smart_playlist_count_core(&pool, limit_over)
        .await
        .is_err());

    // Un valor con SQL se liga como texto y no altera el resultado.
    let injected_value =
        r#"{"version":2,"rules":[{"field":"genre","operator":"is","value":"' OR 1=1 --"}]}"#;
    let count = preview_smart_playlist_count_core(&pool, injected_value)
        .await
        .expect("el valor inyectado se liga como texto");
    assert_eq!(count, 0, "no debe devolver todas las pistas");

    let alive: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM tracks")
        .fetch_one(&pool)
        .await
        .expect("la tabla tracks sigue existiendo");
    assert_eq!(alive.0, 4);
}

#[tokio::test]
async fn test_v1_payload_rules_still_read_as_flat_and() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    // Payload v1 con nombre y auto_update sigue siendo un AND plano.
    let v1_payload = r#"{
        "name": "Viejas reglas",
        "auto_update": true,
        "rules": [
            {"field": "genre", "operator": "contains", "value": "Rock"},
            {"field": "quality", "operator": "is", "value": "hires"}
        ]
    }"#;
    let count = preview_smart_playlist_count_core(&pool, v1_payload)
        .await
        .expect("v1 payload");
    assert_eq!(count, 1, "Love of My Life (Rock + hires)");

    // Un array v1 se materializa como siempre, sin orden ni límite nuevos.
    let created = create_smart_playlist_core(
        &pool,
        "V1 Rock",
        r#"[{"field":"genre","operator":"contains","value":"Rock"}]"#,
        Some(1),
    )
    .await
    .expect("create v1");
    assert_eq!(created.track_count, 2);
}

#[tokio::test]
async fn test_v2_preview_30k_items_under_threshold() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    // Los triggers de mantenimiento (FTS5, saneado, normalización) multiplican
    // el coste de 30k inserts y no participan en la consulta de smart rules.
    let triggers: Vec<(String,)> =
        sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'trigger'")
            .fetch_all(&pool)
            .await
            .expect("list triggers");
    for (name,) in triggers {
        sqlx::query(&format!("DROP TRIGGER IF EXISTS \"{}\"", name))
            .execute(&pool)
            .await
            .expect("drop test trigger");
    }

    // 30k pistas sintéticas en una sola sentencia (sin 30k round-trips).
    sqlx::query(
        r#"
        WITH RECURSIVE seq(n) AS (
            SELECT 1000
            UNION ALL
            SELECT n + 1 FROM seq WHERE n < 31000
        )
        INSERT INTO tracks (
            id, title, album_id, genre, audio_quality, created_at,
            duration_ms, play_count, is_favorite, last_played
        )
        SELECT
            n,
            'Track ' || n,
            1,
            CASE WHEN n % 2 = 0 THEN 'Rock' ELSE 'Pop' END,
            'lossless',
            '2023-01-01 10:00:00',
            120000 + (n % 180) * 1000,
            n % 50,
            CASE WHEN n % 7 = 0 THEN 1 ELSE 0 END,
            '2026-01-01 10:00:00'
        FROM seq
        "#,
    )
    .execute(&pool)
    .await
    .expect("seed 30k tracks");

    let rules = r#"{
        "version": 2,
        "rules": [
            {"field": "genre", "operator": "is", "value": "Rock"},
            {"match": "any", "rules": [
                {"field": "playCount", "operator": "greaterThan", "value": 40},
                {"field": "favorite", "operator": "is", "value": "true"}
            ]}
        ],
        "sort": {"field": "playCount", "direction": "desc"},
        "limit": 500
    }"#;

    let started = Instant::now();
    let preview = preview_smart_playlist_core(&pool, rules, 0, Some(100))
        .await
        .expect("30k preview");
    let elapsed = started.elapsed();

    // Mitad Rock; de ellas playCount>40 o favoritas (n%7=0): 15000/50=300
    // con playCount 41..49 más los múltiplos de 7 -> el límite 500 recorta.
    assert_eq!(preview.count, 500, "el límite superior del documento manda");
    assert_eq!(preview.tracks.len(), 100, "primera página de 100");
    assert!(
        preview
            .tracks
            .windows(2)
            .all(|pair| pair[0].play_count >= pair[1].play_count),
        "orden playCount desc"
    );
    assert!(
        elapsed.as_secs_f64() < 5.0,
        "30k por debajo del umbral de 5 s (fue {:.3} s)",
        elapsed.as_secs_f64()
    );
}

#[tokio::test]
async fn test_update_smart_playlist_rematerializes_and_preview_matches_saved_result() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;
    seed_v2_fields(&pool).await;

    // Una v1 (AND plano) se crea y luego se edita a v2 anidado sin migración.
    let legacy = r#"[{"field": "genre", "operator": "contains", "value": "Rock"}]"#;
    let created = create_smart_playlist_core(&pool, "Rock v1", legacy, Some(1))
        .await
        .expect("create v1 smart playlist");
    assert_eq!(created.track_count, 2);

    let edited_rules = r#"{
        "version": 2,
        "rules": [
            {"field": "genre", "operator": "contains", "value": "Rock"},
            {"match": "any", "rules": [
                {"field": "quality", "operator": "is", "value": "hires"},
                {"field": "favorite", "operator": "is", "value": "true"}
            ]}
        ],
        "sort": {"field": "playCount", "direction": "desc"},
        "limit": 1
    }"#;

    let updated = update_smart_playlist_core(&pool, created.id, Some("Rock v2"), edited_rules)
        .await
        .expect("update smart playlist");

    assert_eq!(updated.name, "Rock v2");
    assert_eq!(updated.id, created.id, "la identidad no cambia al editar");
    assert!(updated.is_smart);
    assert_eq!(
        updated.rules_json.as_deref(),
        Some(edited_rules),
        "las reglas v2 quedan persistidas tal cual"
    );
    assert_eq!(
        updated.track_count, 1,
        "el límite recorta la materialización"
    );

    let materialized: Vec<(i64,)> = sqlx::query_as(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(created.id)
    .fetch_all(&pool)
    .await
    .expect("playlist_tracks");
    assert_eq!(
        materialized.into_iter().map(|(id,)| id).collect::<Vec<_>>(),
        vec![1],
        "playCount desc pone Bohemian Rhapsody delante y el límite deja una"
    );

    let preview = preview_smart_playlist_core(&pool, edited_rules, 0, Some(100))
        .await
        .expect("preview after update");
    assert_eq!(
        preview.count, updated.track_count,
        "preview coincide guardado"
    );
    assert_eq!(
        preview.tracks.first().map(|track| track.id),
        Some(1),
        "la primera página coincide con la fila materializada"
    );

    let stored_count: (i64,) = sqlx::query_as("SELECT track_count FROM playlists WHERE id = ?")
        .bind(created.id)
        .fetch_one(&pool)
        .await
        .expect("stored track_count");
    assert_eq!(stored_count.0, 1);
}

async fn positions(pool: &SqlitePool, playlist_id: i64) -> Vec<(i64, i64, String)> {
    sqlx::query_as(
        "SELECT track_id, position, CAST(added_at AS TEXT) FROM playlist_tracks \
         WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(playlist_id)
    .fetch_all(pool)
    .await
    .expect("playlist_tracks")
}

/// Reporte 21 de la beta: lo guardado caduca cuando la biblioteca cambia. Al
/// recalcular entran y salen pistas, las que siguen conservan su alta y el
/// recuento de la lista queda igual que el contenido.
#[tokio::test]
async fn recalcular_pone_al_dia_pistas_orden_y_recuento() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;
    let created = create_smart_playlist_core(
        &pool,
        "Rock",
        r#"[{"field": "genre", "operator": "contains", "value": "Rock"}]"#,
        None,
    )
    .await
    .unwrap();
    sqlx::query(
        "UPDATE playlist_tracks SET added_at = '2024-01-01 00:00:00' WHERE playlist_id = ?",
    )
    .bind(created.id)
    .execute(&pool)
    .await
    .unwrap();

    // Un sync cambia el género: la 4 entra y la 1 sale.
    sqlx::query(
        "UPDATE tracks SET genre = CASE id WHEN 4 THEN 'Rock' ELSE 'Opera' END WHERE id IN (1, 4)",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(refresh_smart_playlist_core(&pool, created.id)
        .await
        .unwrap());

    let rows = positions(&pool, created.id).await;
    assert_eq!(
        rows.iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(),
        vec![(2, 0), (4, 1)]
    );
    assert_eq!(
        rows[0].2, "2024-01-01 00:00:00",
        "la que sigue conserva su alta"
    );
    assert_ne!(rows[1].2, "2024-01-01 00:00:00");
    let count: i64 = sqlx::query_scalar("SELECT track_count FROM playlists WHERE id = ?")
        .bind(created.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 2);

    // Sin cambios no se escribe.
    assert!(!refresh_smart_playlist_core(&pool, created.id)
        .await
        .unwrap());
}

/// Dos recálculos a la vez (abrir la playlist mientras cierra un sync): el que
/// espera el turno de escritura guarda lo que hay al escribir, no lo que leyó
/// antes de esperar.
#[tokio::test]
async fn recalcular_escribe_lo_que_hay_al_tomar_el_turno() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.db");
    syncify_tauri_lib::db::populate_migrated_file_db(&path)
        .await
        .unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(3)
        .connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(&path)
                .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
                .busy_timeout(std::time::Duration::from_secs(30)),
        )
        .await
        .unwrap();
    seed_test_catalog(&pool).await;
    let created = create_smart_playlist_core(
        &pool,
        "Rock",
        r#"[{"field": "genre", "operator": "contains", "value": "Rock"}]"#,
        None,
    )
    .await
    .unwrap();
    // Ya caducada: la primera lectura del recálculo ve fuera la 1.
    sqlx::query("UPDATE tracks SET genre = 'Opera' WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();

    let mut writer = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("UPDATE tracks SET genre = 'Rock' WHERE id = 4")
        .execute(&mut *writer)
        .await
        .unwrap();
    let refresh = tokio::spawn({
        let pool = pool.clone();
        async move { refresh_smart_playlist_core(&pool, created.id).await }
    });
    // El recálculo lee sin la 4 y se queda esperando el turno.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(!refresh.is_finished());
    writer.commit().await.unwrap();

    assert!(refresh.await.unwrap().unwrap());
    let ids: Vec<i64> = positions(&pool, created.id)
        .await
        .iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(ids, vec![2, 4]);
}

/// Ni las playlists normales, ni las borradas, ni una smart sin condiciones se
/// tocan; y una con reglas rotas no impide recalcular las demás.
#[tokio::test]
async fn recalcular_todas_solo_toca_smart_vivas_y_sigue_tras_un_fallo() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;
    let rules = r#"[{"field": "genre", "operator": "is", "value": "Pop"}]"#;
    let good = create_smart_playlist_core(&pool, "Pop", rules, None)
        .await
        .unwrap();
    let deleted = create_smart_playlist_core(&pool, "Old pop", rules, None)
        .await
        .unwrap();
    let broken = create_smart_playlist_core(&pool, "Broken", rules, None)
        .await
        .unwrap();
    let blank = create_smart_playlist_core(&pool, "Blank", rules, None)
        .await
        .unwrap();
    for (sql, id) in [
        (
            "UPDATE playlists SET deleted_at = CURRENT_TIMESTAMP WHERE id = ?",
            deleted.id,
        ),
        (
            "UPDATE playlists SET rules_json = '{not json' WHERE id = ?",
            broken.id,
        ),
        (
            "UPDATE playlists SET rules_json = '[]' WHERE id = ?",
            blank.id,
        ),
    ] {
        sqlx::query(sql).bind(id).execute(&pool).await.unwrap();
    }
    let normal: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name, track_count) \
         VALUES (1, 'sp-1', 'Mine', 1) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, 1, 0)")
        .bind(normal)
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("UPDATE tracks SET genre = 'Pop' WHERE id = 3")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(refresh_all_smart_playlists(&pool).await, 1);

    let ids = |rows: Vec<(i64, i64, String)>| rows.into_iter().map(|r| r.0).collect::<Vec<_>>();
    assert_eq!(ids(positions(&pool, good.id).await), vec![3, 4]);
    for untouched in [deleted.id, broken.id, blank.id] {
        assert_eq!(ids(positions(&pool, untouched).await), vec![4]);
    }
    assert_eq!(ids(positions(&pool, normal).await), vec![1]);
}

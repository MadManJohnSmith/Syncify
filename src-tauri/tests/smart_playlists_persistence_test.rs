//! TASK-21: Suite for Smart Playlists Rules Evaluation, Dynamic Counts, and Persistence
//!
//! Validates:
//! 1. Dynamic preview count by genre (contains, is, isNot).
//! 2. Dynamic preview count by release year (is, greaterThan, lessThan).
//! 3. Dynamic preview count by audio quality (lossless, hires, lossy).
//! 4. Combinations of multiple rules (e.g. genre + year + quality).
//! 5. Durable persistence and recovery of smart playlists and matching playlist_tracks in SQLite.
//! 6. Handling of empty rules and invalid rule inputs.

use sqlx::sqlite::{SqlitePool, SqlitePoolOptions};
use std::time::Instant;
use syncify_tauri_lib::commands::{
    create_smart_playlist_core, preview_smart_playlist_core, preview_smart_playlist_count_core,
    update_smart_playlist_core, Playlist,
};

async fn create_test_db() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("All migrations must apply cleanly");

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

#[tokio::test]
async fn test_preview_smart_playlist_count_by_genre() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    // Contains "Rock" -> matches Bohemian Rhapsody and Love of My Life (2 tracks)
    let rules_rock = r#"[{"field":"genre","operator":"contains","value":"Rock"}]"#;
    let count_rock = preview_smart_playlist_count_core(&pool, rules_rock)
        .await
        .expect("Preview count rock");
    assert_eq!(count_rock, 2, "Expected 2 tracks matching Rock genre");

    // Exact "Pop" -> matches Billie Jean (1 track)
    let rules_pop = r#"[{"field":"genre","operator":"is","value":"Pop"}]"#;
    let count_pop = preview_smart_playlist_count_core(&pool, rules_pop)
        .await
        .expect("Preview count pop");
    assert_eq!(count_pop, 1, "Expected 1 track matching exact Pop genre");

    // Operator "isNot" Pop -> matches Bohemian Rhapsody, Love of My Life, One More Time (3 tracks)
    let rules_not_pop = r#"[{"field":"genre","operator":"isNot","value":"Pop"}]"#;
    let count_not_pop = preview_smart_playlist_count_core(&pool, rules_not_pop)
        .await
        .expect("Preview count not pop");
    assert_eq!(count_not_pop, 3, "Expected 3 tracks not matching Pop");
}

#[tokio::test]
async fn test_preview_smart_playlist_count_by_year() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    // Year is 1975 -> Bohemian Rhapsody, Love of My Life (2 tracks)
    let rules_1975 = r#"[{"field":"year","operator":"is","value":"1975"}]"#;
    let count_1975 = preview_smart_playlist_count_core(&pool, rules_1975)
        .await
        .expect("Preview count 1975");
    assert_eq!(count_1975, 2, "Expected 2 tracks released in 1975");

    // Year greater than 2000 -> One More Time (2001) (1 track)
    let rules_post_2000 = r#"[{"field":"year","operator":"greaterThan","value":"2000"}]"#;
    let count_post_2000 = preview_smart_playlist_count_core(&pool, rules_post_2000)
        .await
        .expect("Preview count post-2000");
    assert_eq!(count_post_2000, 1, "Expected 1 track released after 2000");

    // Year less than 1980 -> Bohemian Rhapsody, Love of My Life (2 tracks)
    let rules_pre_1980 = r#"[{"field":"year","operator":"lessThan","value":"1980"}]"#;
    let count_pre_1980 = preview_smart_playlist_count_core(&pool, rules_pre_1980)
        .await
        .expect("Preview count pre-1980");
    assert_eq!(count_pre_1980, 2, "Expected 2 tracks released before 1980");
}

#[tokio::test]
async fn test_preview_smart_playlist_count_by_quality() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    // Quality is "lossless" -> Bohemian Rhapsody, Billie Jean (2 tracks)
    let rules_lossless = r#"[{"field":"quality","operator":"is","value":"lossless"}]"#;
    let count_lossless = preview_smart_playlist_count_core(&pool, rules_lossless)
        .await
        .expect("Preview count lossless");
    assert_eq!(count_lossless, 2, "Expected 2 lossless tracks");

    // Quality is "hires" -> Love of My Life (1 track)
    let rules_hires = r#"[{"field":"quality","operator":"is","value":"hires"}]"#;
    let count_hires = preview_smart_playlist_count_core(&pool, rules_hires)
        .await
        .expect("Preview count hires");
    assert_eq!(count_hires, 1, "Expected 1 hires track");
}

#[tokio::test]
async fn test_preview_smart_playlist_combined_rules() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    // Combined: Genre contains "Rock" AND Quality is "lossless" -> Bohemian Rhapsody (1 track)
    let rules_rock_lossless = r#"[
        {"field":"genre","operator":"contains","value":"Rock"},
        {"field":"quality","operator":"is","value":"lossless"}
    ]"#;
    let count = preview_smart_playlist_count_core(&pool, rules_rock_lossless)
        .await
        .expect("Preview combined count");
    assert_eq!(count, 1, "Expected exactly 1 rock lossless track");

    // Combined: Genre contains "Rock" AND Year < 1980 AND Quality is "hires" -> Love of My Life (1 track)
    let rules_complex = r#"[
        {"field":"genre","operator":"contains","value":"Rock"},
        {"field":"year","operator":"lessThan","value":"1980"},
        {"field":"quality","operator":"is","value":"hires"}
    ]"#;
    let count_complex = preview_smart_playlist_count_core(&pool, rules_complex)
        .await
        .expect("Preview complex count");
    assert_eq!(count_complex, 1, "Expected 1 track for complex query");

    // Combined with no match
    let rules_no_match = r#"[
        {"field":"genre","operator":"contains","value":"Rock"},
        {"field":"year","operator":"greaterThan","value":"2010"}
    ]"#;
    let count_none = preview_smart_playlist_count_core(&pool, rules_no_match)
        .await
        .expect("Preview no match count");
    assert_eq!(
        count_none, 0,
        "Expected 0 tracks for non-matching combination"
    );
}

#[tokio::test]
async fn test_create_smart_playlist_persistence_and_tracks_population() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    let rules_json = r#"[{"field":"genre","operator":"contains","value":"Rock"}]"#;

    // Create smart playlist
    let created = create_smart_playlist_core(&pool, "Classic Rock Gems", rules_json, Some(1))
        .await
        .expect("Create smart playlist");

    assert!(
        created.id > 0,
        "Created playlist must have a valid positive ID"
    );
    assert_eq!(created.name, "Classic Rock Gems");
    assert_eq!(created.track_count, 2, "Must contain 2 tracks");
    assert!(created.is_smart, "is_smart must be true");
    assert_eq!(created.rules_json.as_deref(), Some(rules_json));

    // Verify persistence directly in SQLite
    let (is_smart_db, rules_db, track_count_db): (i64, Option<String>, i64) =
        sqlx::query_as("SELECT is_smart, rules_json, track_count FROM playlists WHERE id = ?")
            .bind(created.id)
            .fetch_one(&pool)
            .await
            .expect("Query playlists table");

    assert_eq!(is_smart_db, 1, "Database column is_smart must be 1");
    assert_eq!(
        rules_db.as_deref(),
        Some(rules_json),
        "Database rules_json must match"
    );
    assert_eq!(track_count_db, 2, "Database track_count must be 2");

    // Verify playlist_tracks entries
    let playlist_tracks: Vec<(i64, i64, i64)> = sqlx::query_as(
        "SELECT playlist_id, track_id, position FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(created.id)
    .fetch_all(&pool)
    .await
    .expect("Query playlist_tracks");

    assert_eq!(
        playlist_tracks.len(),
        2,
        "Expected 2 entries in playlist_tracks"
    );
    assert_eq!(
        playlist_tracks[0],
        (created.id, 1, 1),
        "Track 1 at position 1"
    );
    assert_eq!(
        playlist_tracks[1],
        (created.id, 2, 2),
        "Track 2 at position 2"
    );

    // Verify reading back with get_playlist query pattern
    let fetched = sqlx::query_as::<_, Playlist>(
        r#"
        SELECT
            p.id,
            p.name,
            p.description,
            p.owner_name,
            p.track_count,
            p.image_url,
            s.name as service_name,
            p.is_smart,
            p.rules_json
        FROM playlists p
        LEFT JOIN accounts a ON a.id = p.account_id
        LEFT JOIN services s ON s.id = a.service_id
        WHERE p.id = ?
        "#,
    )
    .bind(created.id)
    .fetch_one(&pool)
    .await
    .expect("Fetch playlist by ID");

    assert_eq!(fetched.id, created.id);
    assert_eq!(fetched.name, "Classic Rock Gems");
    assert!(fetched.is_smart);
    assert_eq!(fetched.rules_json.as_deref(), Some(rules_json));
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

#[tokio::test]
async fn test_empty_rules_and_error_handling() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    // Empty list
    let count_empty = preview_smart_playlist_count_core(&pool, "[]")
        .await
        .expect("Empty rules list preview");
    assert_eq!(count_empty, 0, "Empty rules must yield 0 count");

    // Rule with empty value skips condition
    let count_blank_val = preview_smart_playlist_count_core(
        &pool,
        r#"[{"field":"genre","operator":"contains","value":""}]"#,
    )
    .await
    .expect("Blank rule value preview");
    assert_eq!(count_blank_val, 0, "Blank value must yield 0 count");

    // Malformed JSON returns error
    let malformed_res = preview_smart_playlist_count_core(&pool, "{ invalid json }").await;
    assert!(malformed_res.is_err(), "Malformed JSON must return Err");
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
async fn test_v2_new_fields_filter() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;
    seed_v2_fields(&pool).await;

    async fn count(pool: &SqlitePool, rules: &str) -> i64 {
        preview_smart_playlist_count_core(pool, rules)
            .await
            .expect("v2 preview count")
    }

    let album =
        r#"{"version":2,"rules":[{"field":"album","operator":"contains","value":"thriller"}]}"#;
    assert_eq!(count(&pool, album).await, 1, "álbum Thriller es la pista 4");

    let short = r#"{"version":2,"rules":[{"field":"duration","operator":"lessThan","value":200}]}"#;
    assert_eq!(count(&pool, short).await, 1, "menos de 200 s es la pista 2");

    let plays =
        r#"{"version":2,"rules":[{"field":"playCount","operator":"greaterThan","value":10}]}"#;
    assert_eq!(
        count(&pool, plays).await,
        2,
        "más de 10 reproducciones: 1 y 3"
    );

    let recent = r#"{"version":2,"rules":[{"field":"lastPlayed","operator":"greaterThanOrEqual","value":"2026-11-15"}]}"#;
    assert_eq!(
        count(&pool, recent).await,
        1,
        "último play reciente: pista 3"
    );

    let favorite = r#"{"version":2,"rules":[{"field":"favorite","operator":"is","value":"true"}]}"#;
    assert_eq!(count(&pool, favorite).await, 2, "favoritas: pistas 1 y 3");

    let downloaded =
        r#"{"version":2,"rules":[{"field":"downloaded","operator":"is","value":"true"}]}"#;
    assert_eq!(
        count(&pool, downloaded).await,
        2,
        "descargadas: pistas 1 y 4"
    );

    let not_downloaded =
        r#"{"version":2,"rules":[{"field":"downloaded","operator":"isNot","value":"true"}]}"#;
    assert_eq!(
        count(&pool, not_downloaded).await,
        2,
        "sin descarga: pistas 2 y 3"
    );
}

#[tokio::test]
async fn test_v2_nested_groups_and_precedence() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;
    seed_v2_fields(&pool).await;

    // (Rock AND 1975) OR (Electronic AND playCount > 10) -> pistas 1, 2 y 3.
    let rules = r#"{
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
    }"#;
    let count = preview_smart_playlist_count_core(&pool, rules)
        .await
        .expect("nested groups");
    assert_eq!(count, 3, "OR de dos AND anidados");

    // Precedencia: Rock AND (hires OR año 2001) -> sólo pista 2.
    // Un AND/OR plano mal agrupado también incluiría la pista 3 (2001).
    let precedence = r#"{
        "version": 2,
        "rules": [
            {"field": "genre", "operator": "contains", "value": "Rock"},
            {"match": "any", "rules": [
                {"field": "quality", "operator": "is", "value": "hires"},
                {"field": "year", "operator": "is", "value": "2001"}
            ]}
        ]
    }"#;
    let count = preview_smart_playlist_count_core(&pool, precedence)
        .await
        .expect("precedence");
    assert_eq!(count, 1, "los paréntesis del grupo OR deben respetarse");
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

#[tokio::test]
async fn test_update_smart_playlist_accepts_v1_edits() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    let created = create_smart_playlist_core(
        &pool,
        "Rock",
        r#"[{"field": "genre", "operator": "contains", "value": "Rock"}]"#,
        Some(1),
    )
    .await
    .expect("create v1 smart playlist");

    let updated = update_smart_playlist_core(
        &pool,
        created.id,
        None,
        r#"[{"field": "genre", "operator": "is", "value": "Pop"}]"#,
    )
    .await
    .expect("edit v1 smart playlist");

    assert_eq!(updated.name, "Rock", "sin nombre se conserva el actual");
    assert_eq!(updated.track_count, 1);
    let materialized: Vec<(i64,)> = sqlx::query_as(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(created.id)
    .fetch_all(&pool)
    .await
    .expect("playlist_tracks");
    assert_eq!(
        materialized.into_iter().map(|(id,)| id).collect::<Vec<_>>(),
        vec![4]
    );
}

#[tokio::test]
async fn test_update_smart_playlist_rejects_non_smart_and_unknown() {
    let pool = create_test_db().await;
    seed_test_catalog(&pool).await;

    sqlx::query(
        "INSERT INTO playlists (id, account_id, service_playlist_id, name, is_smart) \
         VALUES (50, 1, 'local-50', 'Local', 0)",
    )
    .execute(&pool)
    .await
    .expect("seed local playlist");

    let legacy = r#"[{"field": "genre", "operator": "contains", "value": "Rock"}]"#;
    assert!(update_smart_playlist_core(&pool, 50, None, legacy)
        .await
        .is_err());
    assert!(update_smart_playlist_core(&pool, 999, None, legacy)
        .await
        .is_err());
}

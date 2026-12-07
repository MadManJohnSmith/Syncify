//! Integration Tests for Syncify Favorites Domain and Persistence

use sqlx::sqlite::SqlitePoolOptions;

async fn create_test_db() -> sqlx::Pool<sqlx::Sqlite> {
    let pool = SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    // Run core normalized schema
    sqlx::query(
        r#"
        CREATE TABLE services (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            supports_download INTEGER DEFAULT 0,
            max_quality TEXT DEFAULT 'lossless'
        );
        CREATE TABLE artists (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE
        );
        CREATE TABLE albums (
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            release_date TEXT,
            total_tracks INTEGER DEFAULT 0,
            cover_art_url TEXT
        );
        CREATE TABLE tracks (
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            album_id INTEGER REFERENCES albums(id),
            duration_ms INTEGER,
            track_number INTEGER,
            disc_number INTEGER DEFAULT 1,
            isrc TEXT UNIQUE,
            genre TEXT,
            bpm REAL,
            musical_key TEXT,
            release_year INTEGER,
            explicit INTEGER DEFAULT 0,
            musicbrainz_id TEXT,
            audio_quality TEXT,
            is_favorite INTEGER NOT NULL DEFAULT 0,
            favorite_at TEXT
        );
        CREATE TABLE track_artists (
            track_id INTEGER REFERENCES tracks(id),
            artist_id INTEGER REFERENCES artists(id),
            role TEXT DEFAULT 'primary',
            PRIMARY KEY (track_id, artist_id)
        );
        CREATE TABLE track_sources (
            id INTEGER PRIMARY KEY,
            track_id INTEGER REFERENCES tracks(id),
            service_id INTEGER REFERENCES services(id),
            service_track_id TEXT NOT NULL,
            format TEXT,
            UNIQUE(track_id, service_id),
            UNIQUE(service_id, service_track_id)
        );
        CREATE TABLE downloads (
            id INTEGER PRIMARY KEY,
            track_id INTEGER UNIQUE REFERENCES tracks(id),
            source_service_id INTEGER REFERENCES services(id),
            file_path TEXT NOT NULL,
            file_format TEXT NOT NULL,
            bit_depth INTEGER,
            sample_rate INTEGER,
            file_size_bytes INTEGER,
            status TEXT NOT NULL DEFAULT 'verified'
        );
        CREATE TABLE download_queue (
            id INTEGER PRIMARY KEY,
            track_id INTEGER REFERENCES tracks(id),
            status TEXT DEFAULT 'queued',
            priority INTEGER DEFAULT 50,
            created_at TEXT DEFAULT (datetime('now'))
        );
        CREATE TABLE lyrics (
            id INTEGER PRIMARY KEY,
            track_id INTEGER UNIQUE REFERENCES tracks(id),
            content TEXT,
            sync_level TEXT DEFAULT 'none'
        );
        CREATE INDEX idx_tracks_favorite ON tracks(is_favorite);
        CREATE INDEX idx_tracks_favorite_at ON tracks(is_favorite, favorite_at DESC);
        "#,
    )
    .execute(&pool)
    .await
    .expect("Schema init must succeed");

    pool
}

#[tokio::test]
async fn test_deduplication_by_isrc_and_service_track_id() {
    let db = create_test_db().await;
    let service_id: i64 =
        sqlx::query_scalar("INSERT INTO services (name) VALUES ('tidal') RETURNING id")
            .fetch_one(&db)
            .await
            .unwrap();

    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, isrc) VALUES ('Track A', 'USJT11700035') RETURNING id",
    )
    .fetch_one(&db)
    .await
    .unwrap();

    sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, '80654035')")
        .bind(track_id).bind(service_id).execute(&db).await.unwrap();

    // Duplicate ISRC must fail UNIQUE constraint
    let dup_isrc_res = sqlx::query(
        "INSERT INTO tracks (title, isrc) VALUES ('Track A Duplicate', 'USJT11700035')",
    )
    .execute(&db)
    .await;
    assert!(
        dup_isrc_res.is_err(),
        "Duplicate ISRC insertion must be rejected by UNIQUE constraint"
    );

    // Duplicate Service Track ID must fail UNIQUE constraint
    let dup_source_res = sqlx::query("INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (999, ?, '80654035')")
        .bind(service_id).execute(&db).await;
    assert!(
        dup_source_res.is_err(),
        "Duplicate (service_id, service_track_id) must be rejected by UNIQUE constraint"
    );
}

#[tokio::test]
async fn test_migration_0044_clean_db_and_reapply_idempotence() {
    let pool = SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .expect("Failed to connect to in-memory test DB");

    // First run on clean DB: all migrations 0001 -> 0044
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Clean migration up to 0044 must succeed");

    // Verify favorite_at column and default is_favorite = 0
    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title) VALUES ('Migration Test Track') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let row: (i32, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM tracks WHERE id = ?")
            .bind(track_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    assert_eq!(row.0, 0, "Default is_favorite must be 0");
    assert_eq!(row.1, None, "Default favorite_at must be NULL");

    // Second run (simulate app startup / reboot): must be 100% idempotent without errors
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("Reapplying migrations on app restart must be idempotent");
}

#[tokio::test]
async fn test_migration_0044_from_prior_favorites_state() {
    let pool = SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .unwrap();

    // Setup base table with 0020_favorites schema (is_favorite present, favorite_at missing)
    sqlx::query(
        r#"
        CREATE TABLE tracks (
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            is_favorite INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX idx_tracks_favorite ON tracks(is_favorite);
        "#,
    )
    .execute(&pool)
    .await
    .unwrap();

    // Insert existing favorite and non-favorite tracks before migration 0044
    let fav_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, is_favorite) VALUES ('Pre-existing Favorite', 1) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let non_fav_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, is_favorite) VALUES ('Pre-existing Normal', 0) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    // Execute migration 0044 manually
    sqlx::query(
        r#"
        ALTER TABLE tracks ADD COLUMN favorite_at TEXT;
        CREATE INDEX IF NOT EXISTS idx_tracks_favorite_at ON tracks(is_favorite, favorite_at DESC);
        "#,
    )
    .execute(&pool)
    .await
    .unwrap();

    // Verify existing favorite state is preserved
    let fav_row: (i32, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM tracks WHERE id = ?")
            .bind(fav_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(fav_row.0, 1, "Pre-existing favorite flag must NOT be lost");
    assert_eq!(
        fav_row.1, None,
        "Pre-existing favorite initially has NULL favorite_at until updated"
    );

    let non_fav_row: (i32, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM tracks WHERE id = ?")
            .bind(non_fav_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(non_fav_row.0, 0);
    assert_eq!(non_fav_row.1, None);

    // Toggle pre-existing favorite to update timestamp
    sqlx::query("UPDATE tracks SET favorite_at = datetime('now') WHERE id = ?")
        .bind(fav_id)
        .execute(&pool)
        .await
        .unwrap();
    let updated_fav: (i32, Option<String>) =
        sqlx::query_as("SELECT is_favorite, favorite_at FROM tracks WHERE id = ?")
            .bind(fav_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(updated_fav.0, 1);
    assert!(updated_fav.1.is_some());
}

#[tokio::test]
async fn test_migration_0044_incompatible_schema_fails_explicitly() {
    let pool = SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .unwrap();

    // Empty database without 'tracks' table - running 0044 SQL must fail explicitly
    let res = sqlx::query(
        r#"
        ALTER TABLE tracks ADD COLUMN favorite_at TEXT;
        CREATE INDEX IF NOT EXISTS idx_tracks_favorite_at ON tracks(is_favorite, favorite_at DESC);
        "#,
    )
    .execute(&pool)
    .await;

    assert!(
        res.is_err(),
        "Migration 0044 must return an explicit Err if the target schema is incompatible"
    );
}

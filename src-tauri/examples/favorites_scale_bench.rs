//! Reproducible benchmark for Favorites counts and paged search/sort queries
//! over a synthetic SQLite database with 10,000 favorite tracks, 2,000 albums,
//! and 1,000 artists.
//!
//! Usage:
//!   cargo run -p syncify-tauri --release --example favorites_scale_bench

use std::time::{Duration, Instant};

use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Pool, Sqlite};
use syncify_tauri_lib::commands::{
    perform_get_favorites_counts, perform_search_favorites_tracks, FavoritesFilter,
};

const MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

const NUM_TRACKS: usize = 10_000;
const NUM_ALBUMS: usize = 2_000;
const NUM_ARTISTS: usize = 1_000;
const PAGE_LIMIT: i64 = 50;
const ITERATIONS: usize = 5;

async fn open_pool(path: &std::path::Path) -> Pool<Sqlite> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(30));
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(options)
        .await
        .expect("open benchmark sqlite pool");
    MIGRATOR.run(&pool).await.expect("run migrations");
    pool
}

async fn seed_dataset(pool: &Pool<Sqlite>) {
    let mut tx = pool.begin().await.expect("begin seed tx");

    for (id, name) in [(1, "spotify"), (2, "qobuz"), (3, "tidal"), (4, "local")] {
        sqlx::query(
            "INSERT OR IGNORE INTO services (id, name, supports_download, max_quality) VALUES (?, ?, 1, 'hires')",
        )
        .bind(id)
        .bind(name)
        .execute(&mut *tx)
        .await
        .expect("seed service");
    }

    for (id, service_id, name) in [
        (1, 1, "Spotify User"),
        (2, 2, "Qobuz User"),
        (3, 3, "Tidal User"),
    ] {
        sqlx::query(
            "INSERT OR IGNORE INTO accounts (id, service_id, display_name, email, is_active) VALUES (?, ?, ?, ?, 1)",
        )
        .bind(id)
        .bind(service_id)
        .bind(name)
        .bind(format!("user{id}@example.com"))
        .execute(&mut *tx)
        .await
        .expect("seed account");
    }

    // Seed 1,000 favorite artists
    for i in 1..=NUM_ARTISTS {
        let name = if i % 10 == 0 {
            format!("Étoile Artist {i:04}")
        } else {
            format!("Artist {i:04}")
        };
        let (sp, td, qb) = match i % 4 {
            0 => (Some(format!("sp_ar_{i}")), None, None),
            1 => (None, Some(format!("td_ar_{i}")), None),
            2 => (None, None, Some(format!("qb_ar_{i}"))),
            _ => (None, None, None),
        };
        let fav_at = format!(
            "2026-01-{:02}T{:02}:{:02}:00Z",
            (i % 28) + 1,
            i % 24,
            i % 60
        );
        sqlx::query(
            "INSERT INTO artists (id, name, spotify_id, tidal_id, qobuz_id, is_favorite, favorite_at) \
             VALUES (?, ?, ?, ?, ?, 1, ?)",
        )
        .bind(i as i64)
        .bind(&name)
        .bind(&sp)
        .bind(&td)
        .bind(&qb)
        .bind(&fav_at)
        .execute(&mut *tx)
        .await
        .expect("seed artist");

        if let Some(ref sid) = td {
            sqlx::query(
                "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, favorited_at) \
                 VALUES (3, 3, 'artist', ?, ?, ?)",
            )
            .bind(sid)
            .bind(&name)
            .bind(&fav_at)
            .execute(&mut *tx)
            .await
            .expect("seed artist favorite");
        }
    }

    // Seed 2,000 favorite albums
    for i in 1..=NUM_ALBUMS {
        let title = if i % 12 == 0 {
            format!("Café Session Vol. {i:04}")
        } else {
            format!("Album Title {i:04}")
        };
        let (sp, td, qb) = match i % 4 {
            0 => (Some(format!("sp_al_{i}")), None, None),
            1 => (None, Some(format!("td_al_{i}")), None),
            2 => (None, None, Some(format!("qb_al_{i}"))),
            _ => (None, None, None),
        };
        let fav_at = format!(
            "2026-02-{:02}T{:02}:{:02}:00Z",
            (i % 28) + 1,
            i % 24,
            i % 60
        );
        sqlx::query(
            "INSERT INTO albums (id, title, spotify_id, tidal_id, qobuz_id, cover_art_url, total_tracks, is_favorite, favorite_at, is_stub) \
             VALUES (?, ?, ?, ?, ?, ?, 10, 1, ?, 0)",
        )
        .bind(i as i64)
        .bind(&title)
        .bind(&sp)
        .bind(&td)
        .bind(&qb)
        .bind(format!("https://cdn.example.com/albums/{i}.jpg"))
        .bind(&fav_at)
        .execute(&mut *tx)
        .await
        .expect("seed album");

        let artist_id = ((i - 1) % NUM_ARTISTS + 1) as i64;
        sqlx::query("INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)")
            .bind(i as i64)
            .bind(artist_id)
            .execute(&mut *tx)
            .await
            .expect("seed album_artists");

        if let Some(ref sid) = qb {
            sqlx::query(
                "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, favorited_at) \
                 VALUES (2, 2, 'album', ?, ?, ?)",
            )
            .bind(sid)
            .bind(&title)
            .bind(&fav_at)
            .execute(&mut *tx)
            .await
            .expect("seed album favorite");
        }
    }

    // Seed 10,000 favorite tracks
    for i in 1..=NUM_TRACKS {
        let title = if i % 25 == 0 {
            format!("Café Nocturne {i:05}")
        } else {
            format!("Track Number {:05}", (i * 7919) % NUM_TRACKS)
        };
        let album_id = ((i - 1) % NUM_ALBUMS + 1) as i64;
        let artist_id = ((i - 1) % NUM_ARTISTS + 1) as i64;
        let fav_at = format!(
            "2026-03-{:02}T{:02}:{:02}:{:02}Z",
            (i % 28) + 1,
            i % 24,
            (i / 24) % 60,
            i % 60
        );
        sqlx::query(
            "INSERT INTO tracks (id, title, album_id, duration_ms, explicit, is_favorite, favorite_at) \
             VALUES (?, ?, ?, 210000, ?, 1, ?)",
        )
        .bind(i as i64)
        .bind(&title)
        .bind(album_id)
        .bind((i % 5 == 0) as i64)
        .bind(&fav_at)
        .execute(&mut *tx)
        .await
        .expect("seed track");

        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(i as i64)
        .bind(artist_id)
        .execute(&mut *tx)
        .await
        .expect("seed track_artists");

        let (service_id, account_id, prefix) = match i % 4 {
            0 => (1i64, 1i64, "sp"),
            1 => (2i64, 2i64, "qb"),
            2 => (3i64, 3i64, "td"),
            _ => (4i64, 0i64, "loc"),
        };
        let svc_track_id = format!("{prefix}_tr_{i}");
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, ?)",
        )
        .bind(i as i64)
        .bind(service_id)
        .bind(&svc_track_id)
        .execute(&mut *tx)
        .await
        .expect("seed track_sources");

        if account_id > 0 {
            sqlx::query(
                "INSERT INTO favorites (account_id, service_id, item_type, service_item_id, title, favorited_at) \
                 VALUES (?, ?, 'track', ?, ?, ?)",
            )
            .bind(account_id)
            .bind(service_id)
            .bind(&svc_track_id)
            .bind(&title)
            .bind(&fav_at)
            .execute(&mut *tx)
            .await
            .expect("seed track favorite");
        } else if i % 8 == 3 {
            sqlx::query(
                "INSERT INTO favorite_local_overrides (entity_type, entity_id, is_favorite, local_only) \
                 VALUES ('track', ?, 1, 1)",
            )
            .bind(i as i64)
            .execute(&mut *tx)
            .await
            .expect("seed local override");
        }
    }

    tx.commit().await.expect("commit seed tx");
}

async fn bench_case<F, Fut>(name: &str, mut f: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = usize>,
{
    // Warmup
    let warmup_count = f().await;
    let mut samples_ms = Vec::with_capacity(ITERATIONS);
    for _ in 0..ITERATIONS {
        let start = Instant::now();
        let count = f().await;
        assert_eq!(count, warmup_count);
        samples_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    samples_ms.sort_by(|a, b| a.total_cmp(b));
    let median = samples_ms[samples_ms.len() / 2];
    let mean = samples_ms.iter().sum::<f64>() / samples_ms.len() as f64;
    let min = samples_ms[0];
    println!(
        "{name:<48} result={warmup_count:>6}  median={median:>8.2} ms  mean={mean:>8.2} ms  min={min:>8.2} ms"
    );
}

#[tokio::main]
async fn main() {
    let dir = tempfile::tempdir().expect("create tempdir");
    let db_path = dir.path().join("favorites_scale_bench.db");
    let pool = open_pool(&db_path).await;

    let seed_start = Instant::now();
    seed_dataset(&pool).await;
    println!(
        "Seeded {NUM_TRACKS} tracks, {NUM_ALBUMS} albums, {NUM_ARTISTS} artists in {:.2} ms",
        seed_start.elapsed().as_secs_f64() * 1000.0
    );

    bench_case("perform_get_favorites_counts (plain, all)", || async {
        let c = perform_get_favorites_counts(&pool, None, None, false)
            .await
            .expect("counts plain");
        (c.tracks + c.albums + c.artists) as usize
    })
    .await;

    bench_case("perform_get_favorites_counts (plain, tidal)", || async {
        let c = perform_get_favorites_counts(&pool, Some("tidal".to_string()), None, false)
            .await
            .expect("counts plain tidal");
        (c.tracks + c.albums + c.artists) as usize
    })
    .await;

    bench_case("perform_get_favorites_counts (search='cafe')", || async {
        let c = perform_get_favorites_counts(&pool, None, Some("cafe".to_string()), false)
            .await
            .expect("counts search");
        (c.tracks + c.albums + c.artists) as usize
    })
    .await;

    bench_case(
        "perform_search_favorites_tracks (search='cafe')",
        || async {
            let filter = FavoritesFilter {
                search: Some("cafe".to_string()),
                sort: None,
            };
            perform_search_favorites_tracks(&pool, None, Some(0), Some(PAGE_LIMIT), &filter)
                .await
                .expect("search tracks")
                .len()
        },
    )
    .await;

    bench_case("perform_search_favorites_tracks (sort='title')", || async {
        let filter = FavoritesFilter {
            search: None,
            sort: Some("title".to_string()),
        };
        perform_search_favorites_tracks(&pool, None, Some(0), Some(PAGE_LIMIT), &filter)
            .await
            .expect("sort tracks title")
            .len()
    })
    .await;

    bench_case(
        "perform_search_favorites_tracks (sort='artist')",
        || async {
            let filter = FavoritesFilter {
                search: None,
                sort: Some("artist".to_string()),
            };
            perform_search_favorites_tracks(&pool, None, Some(0), Some(PAGE_LIMIT), &filter)
                .await
                .expect("sort tracks artist")
                .len()
        },
    )
    .await;
}

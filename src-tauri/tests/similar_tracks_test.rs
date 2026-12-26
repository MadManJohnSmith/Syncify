//! Pistas parecidas (`perform_similar_tracks`): orden por afinidad, exclusiones,
//! reparto por artista y solo pistas que se pueden reproducir.

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;

use syncify_tauri_lib::commands::similar::perform_similar_tracks;

async fn migrated_pool() -> SqlitePool {
    let opts = SqliteConnectOptions::from_str("sqlite::memory:")
        .expect("cadena de conexión en memoria")
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .expect("pool en memoria");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones frescas");
    pool
}

async fn artist(pool: &SqlitePool, name: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("artista")
}

async fn track(pool: &SqlitePool, title: &str, artist_id: i64, family: &str) -> i64 {
    let id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title, genre_family) VALUES (?, ?) RETURNING id")
            .bind(title)
            .bind(family)
            .fetch_one(pool)
            .await
            .expect("pista");
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(id)
        .bind(artist_id)
        .execute(pool)
        .await
        .expect("artista de la pista");
    id
}

async fn source(pool: &SqlitePool, track_id: i64, service: &str) {
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) \
         VALUES (?, (SELECT id FROM services WHERE LOWER(name) = ?), ?)",
    )
    .bind(track_id)
    .bind(service)
    .bind(format!("{service}-{track_id}"))
    .execute(pool)
    .await
    .expect("fuente");
}

/// Cuenta apta para streaming; devuelve la que ya hubiera.
async fn account(pool: &SqlitePool, service: &str) -> i64 {
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT a.id FROM accounts a JOIN services s ON s.id = a.service_id \
         WHERE LOWER(s.name) = ?",
    )
    .bind(service)
    .fetch_optional(pool)
    .await
    .expect("buscar cuenta");
    if let Some(id) = existing {
        return id;
    }
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) \
         VALUES ((SELECT id FROM services WHERE LOWER(name) = ?), 'Cuenta', 1) RETURNING id",
    )
    .bind(service)
    .fetch_one(pool)
    .await
    .expect("cuenta")
}

async fn playable(pool: &SqlitePool, track_id: i64) {
    account(pool, "qobuz").await;
    source(pool, track_id, "qobuz").await;
}

#[tokio::test]
async fn ordena_por_afinidad_y_respeta_las_exclusiones() {
    let pool = migrated_pool().await;
    let seed_artist = artist(&pool, "Semilla").await;
    let other = artist(&pool, "Otro").await;
    let far = artist(&pool, "Lejano").await;

    let seed = track(&pool, "Base", seed_artist, "rock").await;
    let same_artist = track(&pool, "Hermana", seed_artist, "rock").await;
    let same_family = track(&pool, "Vecina", other, "rock").await;
    let unrelated = track(&pool, "Ajena", far, "jazz").await;
    let excluded = track(&pool, "Ya sonó", other, "rock").await;
    let no_source = track(&pool, "Sin fuente", other, "rock").await;
    for id in [seed, same_artist, same_family, unrelated, excluded] {
        playable(&pool, id).await;
    }

    let ids: Vec<i64> = perform_similar_tracks(&pool, seed, &[excluded], Some(10))
        .await
        .expect("parecidas")
        .iter()
        .map(|t| t.track_id)
        .collect();

    assert_eq!(ids.first(), Some(&same_artist));
    assert_eq!(ids, vec![same_artist, same_family, unrelated]);
    assert!(!ids.contains(&no_source));
}

#[tokio::test]
async fn reparte_por_artista_y_rellena_si_no_hay_otros() {
    let pool = migrated_pool().await;
    let one = artist(&pool, "Prolífico").await;
    let two = artist(&pool, "Segundo").await;
    let seed = track(&pool, "Base", one, "rock").await;
    playable(&pool, seed).await;
    for i in 0..6 {
        let id = track(&pool, &format!("P{i}"), one, "rock").await;
        playable(&pool, id).await;
    }
    let lone = track(&pool, "Única", two, "rock").await;
    playable(&pool, lone).await;

    let four = perform_similar_tracks(&pool, seed, &[], Some(4))
        .await
        .expect("parecidas");
    assert!(four.iter().any(|t| t.track_id == lone));

    let all = perform_similar_tracks(&pool, seed, &[], Some(7))
        .await
        .expect("parecidas");
    assert_eq!(all.len(), 7);
}

async fn favorite_membership(pool: &SqlitePool, account_id: i64, track_id: i64) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO library_memberships (account_id, track_id, collection_type) \
         VALUES (?, ?, 'favorite') RETURNING id",
    )
    .bind(account_id)
    .bind(track_id)
    .fetch_one(pool)
    .await
    .expect("pertenencia")
}

#[tokio::test]
async fn una_pista_en_cuarentena_no_suena() {
    let pool = migrated_pool().await;
    let one = artist(&pool, "Uno").await;
    let seed = track(&pool, "Base", one, "rock").await;
    let alive = track(&pool, "Viva", one, "rock").await;
    let gone = track(&pool, "Retirada", one, "rock").await;
    for id in [seed, alive, gone] {
        playable(&pool, id).await;
    }
    let account = account(&pool, "qobuz").await;
    favorite_membership(&pool, account, alive).await;
    let marked = favorite_membership(&pool, account, gone).await;
    sqlx::query("INSERT INTO sync_quarantine (membership_id) VALUES (?)")
        .bind(marked)
        .execute(&pool)
        .await
        .expect("cuarentena");

    let ids: Vec<i64> = perform_similar_tracks(&pool, seed, &[], Some(10))
        .await
        .expect("parecidas")
        .iter()
        .map(|t| t.track_id)
        .collect();

    assert_eq!(ids, vec![alive]);
}

#[tokio::test]
async fn metadatos_vacios_y_titulos_no_ascii() {
    let pool = migrated_pool().await;
    // Ni artista, ni género, ni año, ni BPM.
    let bare = |title: &'static str| {
        let pool = pool.clone();
        async move {
            let id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
                .bind(title)
                .fetch_one(&pool)
                .await
                .expect("pista");
            playable(&pool, id).await;
            id
        }
    };
    let seed = bare("Ángel").await;
    let same_title = bare("Ángel").await;
    let decomposed = bare("A\u{301}ngel").await;
    let other = bare("Otra").await;

    let ids: Vec<i64> = perform_similar_tracks(&pool, seed, &[], Some(10))
        .await
        .expect("parecidas")
        .iter()
        .map(|t| t.track_id)
        .collect();

    assert_eq!(ids, vec![other]);
    assert!(!ids.contains(&same_title));
    assert!(!ids.contains(&decomposed));
}

#[tokio::test]
async fn solo_sugiere_lo_que_puede_sonar() {
    let pool = migrated_pool().await;
    let one = artist(&pool, "Uno").await;
    let seed = track(&pool, "Base", one, "rock").await;
    let streamable = track(&pool, "Con cuenta", one, "rock").await;
    let spotify_only = track(&pool, "Solo Spotify", one, "rock").await;
    let spotify_downloaded = track(&pool, "Descargada", one, "rock").await;
    let no_account = track(&pool, "Sin cuenta", one, "rock").await;
    let unavailable = track(&pool, "No disponible", one, "rock").await;
    playable(&pool, streamable).await;
    playable(&pool, unavailable).await;
    sqlx::query("UPDATE track_sources SET available = 0 WHERE track_id = ?")
        .bind(unavailable)
        .execute(&pool)
        .await
        .expect("fuente retirada");
    account(&pool, "spotify").await;
    source(&pool, spotify_only, "spotify").await;
    source(&pool, spotify_downloaded, "spotify").await;
    sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (?, '/lib/x.flac')")
        .bind(spotify_downloaded)
        .execute(&pool)
        .await
        .expect("descarga");
    source(&pool, no_account, "tidal").await;

    let suggested = || async {
        let mut ids: Vec<i64> = perform_similar_tracks(&pool, seed, &[], Some(10))
            .await
            .expect("parecidas")
            .iter()
            .map(|t| t.track_id)
            .collect();
        ids.sort_unstable();
        ids
    };
    assert_eq!(suggested().await, vec![streamable, spotify_downloaded]);

    sqlx::query("UPDATE accounts SET credentials_invalid = 1")
        .execute(&pool)
        .await
        .expect("sesión caducada");
    assert_eq!(suggested().await, vec![spotify_downloaded]);
}

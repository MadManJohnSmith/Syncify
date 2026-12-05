//! Tests de integración de `query_library` — L01 (issue #98, spec #96).
//!
//! Fixture determinista contra SQLite `:memory:` recién migrada (el fixture
//! base compartido de la serie L02-L12; L00 lo extendió con pertenencias de
//! álbum/artista en `library_memberships` y el materializado
//! `library_added_at`). La costura probada es la función con el pool, no el
//! comando de Tauri.
//!
//! Los planes de consulta se verifican con `query_plan`
//! (EXPLAIN QUERY PLAN): entran por los índices de pertenencia de L00/L01
//! (`idx_library_track`, `idx_playlist_tracks_track`,
//! `idx_library_memberships_*`); este test es el punto de re-verificación.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library::restore_track_from_quarantine_inner;
use syncify_tauri_lib::commands::library_query::{
    get_track_detail, query_library, query_library_counts, query_plan, CollectionFilter,
    DownloadStatusFilter, DuplicatesFilter, LibraryQuery, LibrarySortKey, QualityBucketFilter,
    QuarantineMode, SortDirection,
};

/// Crea un pool `:memory:` recién migrado.
async fn fresh_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

/// Crea el fichero real que el fixture declara como descargado: la
/// verificación de `verify_page_files` exige que exista para mantener el
/// estado `downloaded` en la fila devuelta.
fn real_download_file(tag: &str) -> String {
    let path = std::env::temp_dir().join(format!("syncify-l01-{}-{tag}.flac", std::process::id()));
    if !path.exists() {
        std::fs::write(&path, b"L01 fixture audio bytes").unwrap();
    }
    path.to_string_lossy().to_string()
}

/// Fixture base compartido de la serie (ver cabecera del fichero).
/// Servicios: los ya sembrados por las migraciones — 1=spotify, 2=qobuz.
/// Cuentas: 1=A1 (spotify), 2=A2 (qobuz).
/// Artistas: 1=Alpha Band, 2=Beta Trio. Álbum: 1=Nightfall.
/// Pistas (una fila por tracks.id en todos los tests):
///   T1 "Sunrise"  — favorita de A1 (le 2026-01-03), source Spotify,
///                   descargada Hi-Res (fichero real), genre Rock, álbum Nightfall
///   T2 "Island"   — SOLO en playlist de A2 (added 2026-01-05), source Qobuz,
///                   genre Jazz, sin duración
///   T3 "River"    — en library_entries de A2 (added NULL), en cola, genre Rock
///   T4 "Ghost"    — is_favorite=1 pero SIN pertenencia viva: no aparece
///   T5 "Echoes"   — en le de A1 y A2 + playlist de A1 (le A1 2026-01-01),
///                   sources Spotify y Qobuz: una fila, dos badges
///   T6 "Storm"    — en le de A1 con added_at '' (centinela), source Spotify,
///                   genre Rock, no descargado
async fn seed() -> SqlitePool {
    let pool = fresh_pool().await;

    // Los servicios 1 (spotify) y 2 (qobuz) ya existen por migración.
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES \
         (1, 1, 'A1', 'a1@x'), (2, 2, 'A2', 'a2@x')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'Alpha Band'), (2, 'Beta Trio')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO albums (id, title) VALUES (1, 'Nightfall')")
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, duration_ms, genre, is_favorite, created_at) VALUES \
         (1, 'Sunrise', 1, 200000, 'Rock', 1, '2025-12-01T09:00:00Z'), \
         (2, 'Island', NULL, NULL, 'Jazz', 0, '2025-12-01T09:00:00Z'), \
         (3, 'River', NULL, 180000, 'Rock', 0, '2025-12-01T09:00:00Z'), \
         (4, 'Ghost', NULL, 90000, 'Rock', 1, '2025-12-01T09:00:00Z'), \
         (5, 'Echoes', NULL, 240000, 'Pop', 0, '2025-12-01T09:00:00Z'), \
         (6, 'Storm', NULL, 150000, 'Rock', 0, '2025-12-01T09:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES \
         (1, 1, 'primary'), (2, 1, 'primary'), (3, 2, 'primary'), \
         (4, 2, 'primary'), (5, 1, 'primary'), (6, 2, 'primary')",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Fuentes (badges de servicio): los servicios donde la pista existe.
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, available, availability_status) VALUES \
         (1, 1, 'sp-1', 'FLAC', 1, 'available'), \
         (2, 2, 'qb-2', 'FLAC', 1, 'available'), \
         (5, 1, 'sp-5', 'FLAC', 1, 'available'), \
         (5, 2, 'qb-5', 'FLAC', 1, 'available'), \
         (6, 1, 'sp-6', 'MP3', 1, 'available')",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Pertenencia viva: favoritos por cuenta.
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at, is_liked) VALUES \
         (1, 1, '2026-01-03T10:00:00Z', 1), \
         (2, 3, NULL, 1), \
         (1, 5, '2026-01-01T10:00:00Z', 1), \
         (2, 5, NULL, 1), \
         (1, 6, '', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Pertenencia viva: playlists (el dueño de la playlist atribuye cuenta).
    sqlx::query(
        "INSERT INTO playlists (id, account_id, service_playlist_id, name) VALUES \
         (1, 1, 'pl-a1', 'A1 list'), (2, 2, 'pl-a2', 'A2 list')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_tracks (playlist_id, track_id, added_at) VALUES \
         (2, 2, '2026-01-05T10:00:00Z'), (1, 5, '2026-02-01T10:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Descargas: T1 descargada Hi-Res (fichero real), T3 en cola.
    sqlx::query(
        "INSERT INTO downloads (track_id, source_service_id, file_path, file_format, bit_depth, sample_rate) VALUES \
         (1, 1, ?, 'FLAC', 24, 96000)",
    )
    .bind(real_download_file("t1"))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO download_queue (track_id, status) VALUES (3, 'queued')")
        .execute(&pool)
        .await
        .unwrap();

    // L00 (#97): pertenencia completa por colección. Álbum 'Dawn' para T3
    // (cuenta A2) y colección artista Beta Trio para T6 (cuenta A1): los
    // filtros de colección `album`/`artist` entran por library_memberships.
    sqlx::query("INSERT INTO albums (id, title) VALUES (2, 'Dawn')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id, provider_item, added_at) VALUES \
         (2, 3, 'album', 2, 'qb-alb-dawn', NULL), \
         (1, 6, 'artist', 2, 'sp-art-beta', NULL)",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Materialización de library_added_at (L00): el seed simula lo que el
    // sync/importador hacen en cada escritura de pertenencia.
    for track_id in 1..=6 {
        syncify_tauri_lib::services::library_membership::refresh_track_library_added_at(
            &pool, track_id,
        )
        .await
        .unwrap();
    }

    pool
}

fn q() -> LibraryQuery {
    LibraryQuery::default()
}

/// Ids de la página en el orden devuelto (el orden lo calcula el servidor).
async fn ids(pool: &SqlitePool, query: LibraryQuery) -> Vec<i64> {
    query_library(pool, query)
        .await
        .unwrap()
        .tracks
        .into_iter()
        .map(|t| t.id)
        .collect()
}

// ==========================================================================
// Agregación: una fila por tracks.id y pertenencia viva
// ==========================================================================

#[tokio::test]
async fn una_fila_por_track_y_pertenencia_viva() {
    let pool = seed().await;
    let result = query_library(&pool, q()).await.unwrap();

    // T1,T2,T3,T5,T6: T4 (is_favorite pero sin pertenencia viva) no aparece.
    assert_eq!(result.total, 5);
    let mut ids: Vec<i64> = result.tracks.iter().map(|t| t.id).collect();
    ids.sort_unstable();
    assert_eq!(ids, vec![1, 2, 3, 5, 6]);

    // La misma pista en dos cuentas y dos servicios aparece UNA vez con
    // todos sus badges (T5: Spotify y Qobuz).
    let t5 = result.tracks.iter().find(|t| t.id == 5).unwrap();
    let services = t5.services.as_deref().unwrap();
    assert!(services.contains("spotify"), "services={services}");
    assert!(services.contains("qobuz"), "services={services}");

    // Los favoritos no se expanden por release: T1 sale una vez aunque la
    // consulta base agrupe por pertenencia.
    assert_eq!(result.tracks.iter().filter(|t| t.id == 1).count(), 1);
}

// ==========================================================================
// Dimensiones de filtro (AND entre dimensiones, OR dentro de la lista)
// ==========================================================================

#[tokio::test]
async fn dimension_favoritos() {
    let pool = seed().await;
    let mut query = q();
    query.favorites_only = true;
    // T4 es is_favorite pero no tiene pertenencia viva: no entra.
    assert_eq!(ids(&pool, query).await, vec![1]);
}

#[tokio::test]
async fn dimension_servicio_desde_track_sources() {
    let pool = seed().await;
    let mut query = q();
    // Qobuz: T2 y T5 tienen source; T3 (cuenta Qobuz sin source) no entra:
    // los badges de servicio salen de track_sources, no se confunden.
    query.service_ids = vec![2];
    assert_eq!(ids(&pool, query).await, vec![5, 2]);
    let mut query = q();
    query.service_ids = vec![1, 2]; // OR dentro de la lista
    assert_eq!(ids(&pool, query).await, vec![5, 2, 1, 6]);
}

#[tokio::test]
async fn dimension_cuenta_incluye_dueno_de_playlist() {
    let pool = seed().await;
    let mut query = q();
    query.account_ids = vec![1]; // A1: T1, T5, T6 (le) + T5 (playlist suya)
    assert_eq!(ids(&pool, query).await, vec![5, 1, 6]);
    let mut query = q();
    query.account_ids = vec![2]; // A2: T2 (playlist), T3, T5
    assert_eq!(ids(&pool, query).await, vec![5, 2, 3]);
    let mut query = q();
    query.account_ids = vec![1, 2]; // OR dentro de la lista: todas
    assert_eq!(ids(&pool, query).await, vec![5, 2, 1, 3, 6]);
}

#[tokio::test]
async fn cuenta_y_servicio_sobre_la_misma_pertenencia() {
    let pool = seed().await;
    let mut query = q();
    query.account_ids = vec![1];
    query.service_ids = vec![1]; // A1 es cuenta Spotify: T1, T5 y T6
    assert_eq!(ids(&pool, query).await, vec![5, 1, 6]);

    let mut query = q();
    query.account_ids = vec![1];
    query.service_ids = vec![2]; // A1 no tiene pertenencia en Qobuz: aunque
                                 // T5 tenga source Qobuz, la pertenencia de A1 es Spotify — no cuenta.
    assert!(ids(&pool, query).await.is_empty());

    let mut query = q();
    query.account_ids = vec![2];
    query.service_ids = vec![2]; // A2 (Qobuz): T2, T3, T5
    assert_eq!(ids(&pool, query).await, vec![5, 2, 3]);
}

#[tokio::test]
async fn dimension_colecciones() {
    let pool = seed().await;
    let mut query = q();
    query.collections = vec![CollectionFilter::Favorite];
    assert_eq!(ids(&pool, query).await, vec![5, 1, 3, 6]);
    let mut query = q();
    query.collections = vec![CollectionFilter::Playlist];
    assert_eq!(ids(&pool, query).await, vec![5, 2]);
    let mut query = q();
    query.collections = vec![CollectionFilter::Favorite, CollectionFilter::Playlist];
    assert_eq!(ids(&pool, query).await, vec![5, 2, 1, 3, 6]);

    // L00 (#97): `album`/`artist` entran por la pertenencia completa de
    // library_memberships (álbum 'Dawn' para T3, Beta Trio para T6).
    let mut query = q();
    query.collections = vec![CollectionFilter::Album];
    assert_eq!(ids(&pool, query).await, vec![3]);
    let mut query = q();
    query.collections = vec![CollectionFilter::Artist];
    assert_eq!(ids(&pool, query).await, vec![6]);
    let mut query = q();
    query.collections = vec![CollectionFilter::Album, CollectionFilter::Artist];
    // Orden DateAdded DESC: T3 (respaldo created_at 2025-12-01) delante de
    // T6 (le con centinela '' → bloque de nulos al final).
    assert_eq!(ids(&pool, query).await, vec![3, 6]);
}

#[tokio::test]
async fn dimension_genero_or_dentro_de_lista() {
    let pool = seed().await;
    let mut query = q();
    query.genre = vec!["Rock".into(), "Jazz".into()];
    assert_eq!(ids(&pool, query).await, vec![2, 1, 3, 6]);
}

#[tokio::test]
async fn dimension_en_playlist() {
    let pool = seed().await;
    let mut query = q();
    query.in_playlists = Some(true);
    assert_eq!(ids(&pool, query).await, vec![5, 2]);
    let mut query = q();
    query.in_playlists = Some(false);
    assert_eq!(ids(&pool, query).await, vec![1, 3, 6]);
}

#[tokio::test]
async fn dimension_estado_de_descarga() {
    let pool = seed().await;
    let mut query = q();
    query.download_statuses = vec![DownloadStatusFilter::Downloaded];
    assert_eq!(ids(&pool, query).await, vec![1]);
    let mut query = q();
    query.download_statuses = vec![DownloadStatusFilter::Queued];
    assert_eq!(ids(&pool, query).await, vec![3]);
    let mut query = q();
    query.download_statuses = vec![DownloadStatusFilter::NotDownloaded];
    assert_eq!(ids(&pool, query).await, vec![5, 2, 6]);
    let mut query = q();
    query.download_statuses = vec![
        DownloadStatusFilter::Queued,
        DownloadStatusFilter::NotDownloaded,
    ]; // OR dentro de la lista
    assert_eq!(ids(&pool, query).await, vec![5, 2, 3, 6]);
}

#[tokio::test]
async fn dimension_calidad() {
    let pool = seed().await;
    let mut query = q();
    query.quality_buckets = vec![QualityBucketFilter::HiRes];
    assert_eq!(ids(&pool, query).await, vec![1]);
    let mut query = q();
    query.quality_buckets = vec![QualityBucketFilter::Lossy];
    assert!(ids(&pool, query).await.is_empty());
}

/// L14 (#109): fixture de los cinco estados + los tres buckets de calidad.
/// T1 descargada Hi-Res, T2 descargada CD, T3 descargada Lossy, T4 en cola,
/// T5 descargándose, T6 fallida, T7 sin descarga ni cola.
async fn seed_download_states() -> SqlitePool {
    let pool = fresh_pool().await;
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES (1, 1, 'A1', 'a1@x')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO artists (id, name) VALUES (1, 'State Artist')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO albums (id, title) VALUES (1, 'States')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, duration_ms, created_at) VALUES \
         (1, 'Downloaded Hi-Res', 1, 100000, '2026-01-01T09:00:00Z'), \
         (2, 'Downloaded CD', 1, 100000, '2026-01-01T09:00:00Z'), \
         (3, 'Downloaded Lossy', 1, 100000, '2026-01-01T09:00:00Z'), \
         (4, 'Queued', 1, 100000, '2026-01-01T09:00:00Z'), \
         (5, 'Downloading', 1, 100000, '2026-01-01T09:00:00Z'), \
         (6, 'Failed', 1, 100000, '2026-01-01T09:00:00Z'), \
         (7, 'Idle', 1, 100000, '2026-01-01T09:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at, is_liked) VALUES \
         (1, 1, '2026-01-01T10:00:00Z', 1), (1, 2, '2026-01-01T10:00:00Z', 1), \
         (1, 3, '2026-01-01T10:00:00Z', 1), (1, 4, '2026-01-01T10:00:00Z', 1), \
         (1, 5, '2026-01-01T10:00:00Z', 1), (1, 6, '2026-01-01T10:00:00Z', 1), \
         (1, 7, '2026-01-01T10:00:00Z', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO downloads (track_id, source_service_id, file_path, file_format, bit_depth, sample_rate) VALUES \
         (1, 1, ?, 'FLAC', 24, 96000), \
         (2, 1, ?, 'FLAC', 16, 44100), \
         (3, 1, ?, 'MP3', NULL, NULL)",
    )
    .bind(real_download_file("state-t1"))
    .bind(real_download_file("state-t2"))
    .bind(real_download_file("state-t3"))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO download_queue (track_id, status) VALUES \
         (4, 'queued'), (5, 'downloading'), (6, 'failed')",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

#[tokio::test]
async fn cinco_estados_de_descarga_en_la_fila_y_en_el_filtro() {
    let pool = seed_download_states().await;

    let mut query = q();
    query.limit = Some(50);
    let result = query_library(&pool, query).await.unwrap();
    let by_id: std::collections::HashMap<i64, _> =
        result.tracks.iter().map(|t| (t.id, t)).collect();
    assert_eq!(by_id.len(), 7);
    let status = |id: i64| by_id[&id].download_status.as_deref().unwrap();
    assert_eq!(status(1), "downloaded");
    assert_eq!(status(2), "downloaded");
    assert_eq!(status(3), "downloaded");
    assert_eq!(status(4), "queued");
    assert_eq!(status(5), "downloading");
    assert_eq!(status(6), "failed");
    assert_eq!(status(7), "not_downloaded");

    // Calidad efectiva del fichero: formato + profundidad/frecuencia reales.
    // Una pista sin descarga no declara calidad efectiva.
    assert_eq!(
        by_id[&1].download_quality.as_deref(),
        Some("FLAC 24/96"),
        "hi-res"
    );
    assert_eq!(
        by_id[&2].download_quality.as_deref(),
        Some("FLAC 16/44.1"),
        "cd"
    );
    assert_eq!(by_id[&3].download_quality.as_deref(), Some("MP3"));
    assert_eq!(by_id[&4].download_quality, None);
    assert_eq!(by_id[&5].download_quality, None);
    assert_eq!(by_id[&6].download_quality, None);
    assert_eq!(by_id[&7].download_quality, None);

    // Cada estado es una dimensión filtrable; el contador «downloaded» sigue
    // contando solo las descargadas.
    let cases = [
        (DownloadStatusFilter::Downloaded, vec![1, 2, 3]),
        (DownloadStatusFilter::Queued, vec![4]),
        (DownloadStatusFilter::Downloading, vec![5]),
        (DownloadStatusFilter::Failed, vec![6]),
        (DownloadStatusFilter::NotDownloaded, vec![7]),
    ];
    for (filter, expected) in cases {
        let mut query = q();
        query.download_statuses = vec![filter];
        let mut got = ids(&pool, query).await;
        got.sort_unstable();
        assert_eq!(got, expected, "filter={filter:?}");
    }

    // Los cinco estados juntos cubren toda la biblioteca sin solaparse.
    let mut query = q();
    query.download_statuses = vec![
        DownloadStatusFilter::Downloaded,
        DownloadStatusFilter::Queued,
        DownloadStatusFilter::Downloading,
        DownloadStatusFilter::Failed,
        DownloadStatusFilter::NotDownloaded,
    ];
    assert_eq!(query_library(&pool, query).await.unwrap().total, 7);

    let counts = query_library_counts(&pool, q()).await.unwrap();
    assert_eq!(counts.downloaded, 3);
}

#[tokio::test]
async fn filtro_de_calidad_por_bucket_de_la_descarga() {
    let pool = seed_download_states().await;
    let expected = [
        (QualityBucketFilter::HiRes, vec![1]),
        (QualityBucketFilter::CdQuality, vec![2]),
        (QualityBucketFilter::Lossy, vec![3]),
    ];
    for (bucket, expected_ids) in expected {
        let mut query = q();
        query.quality_buckets = vec![bucket];
        let mut got = ids(&pool, query).await;
        got.sort_unstable();
        assert_eq!(got, expected_ids, "bucket={bucket:?}");
    }

    // OR dentro de la dimensión: dos buckets devuelven sus pistas, no una.
    let mut query = q();
    query.quality_buckets = vec![QualityBucketFilter::HiRes, QualityBucketFilter::Lossy];
    let mut got = ids(&pool, query).await;
    got.sort_unstable();
    assert_eq!(got, vec![1, 3]);
}

#[tokio::test]
async fn texto_se_combina_con_los_filtros() {
    let pool = seed().await;
    let mut query = q();
    query.text = Some("storm".into());
    assert_eq!(ids(&pool, query).await, vec![6]);
    // Por artista y por álbum.
    let mut query = q();
    query.text = Some("Beta".into());
    assert_eq!(ids(&pool, query).await, vec![3, 6]);
    let mut query = q();
    query.text = Some("Nightfall".into());
    assert_eq!(ids(&pool, query).await, vec![1]);
    // Texto + filtro: se combinan (AND), no se sustituye la lista.
    let mut query = q();
    query.text = Some("a".into());
    query.genre = vec!["Jazz".into()];
    assert_eq!(ids(&pool, query).await, vec![2]);
    // L02 (FTS): los caracteres especiales de FTS van escapados; un texto
    // sin tokens de búsqueda ("%" solo de símbolos) se comporta como texto
    // vacío: no filtra y se usa el orden elegido. La entrada del usuario no
    // rompe la consulta.
    let mut query = q();
    query.text = Some("%".into());
    assert_eq!(ids(&pool, query).await, ids(&pool, q()).await);
}

// ==========================================================================
// Orden en servidor
// ==========================================================================

#[tokio::test]
async fn orden_date_added_desc_por_defecto_con_nulos_y_centinelas_al_final() {
    let pool = seed().await;
    // Default: DateAdded DESC sobre el materializado (L00): T5 (playlist
    // 02-01 es la pertenencia MAX), T2 (01-05), T1 (01-03), T3 (sin
    // added_at vivo: respaldo created_at 2025-12-01) y el centinela '' de
    // T6 al final, desempate título NOCASE ASC.
    assert_eq!(ids(&pool, q()).await, vec![5, 2, 1, 3, 6]);
    let mut query = q();
    query.direction = SortDirection::Asc;
    // Ascendente: la fecha más vieja primero (T3, created_at) y el
    // centinela '' de T6 al final (el guard de nulos/centinelas no cambia).
    assert_eq!(ids(&pool, query).await, vec![3, 1, 2, 5, 6]);
}

#[tokio::test]
async fn direccion_solo_en_la_clave_primaria_y_desempates_estables() {
    let pool = seed().await;
    let mut query = q();
    query.sort = LibrarySortKey::Artist;
    query.direction = SortDirection::Desc;
    // Beta Trio (T3, T6) delante de Alpha Band; dentro de cada artista el
    // desempate sigue título NOCASE ASCENDENTE pese a la dirección DESC:
    // River, Storm; Echoes, Island, Sunrise.
    assert_eq!(ids(&pool, query).await, vec![3, 6, 5, 2, 1]);
}

#[tokio::test]
async fn orden_titulo_nocase() {
    let pool = seed().await;
    let mut query = q();
    query.sort = LibrarySortKey::Title;
    query.direction = SortDirection::Desc;
    // Sunrise > Storm > River > Island > Echoes (NOCASE desc).
    assert_eq!(ids(&pool, query).await, vec![1, 6, 3, 2, 5]);
}

#[tokio::test]
async fn orden_duracion_con_nulos_al_final() {
    let pool = seed().await;
    let mut query = q();
    query.sort = LibrarySortKey::Duration;
    query.direction = SortDirection::Asc;
    // T2 sin duración al final; el resto ascendente: Storm(150k), River(180k),
    // Sunrise(200k), Echoes(240k).
    assert_eq!(ids(&pool, query).await, vec![6, 3, 1, 5, 2]);
}

#[tokio::test]
async fn orden_metadata_score() {
    let pool = seed().await;
    let mut query = q();
    query.sort = LibrarySortKey::MetadataScore;
    query.direction = SortDirection::Desc;
    // T1 tiene álbum + ISRC-agnostico: título, artista, álbum, cover y año
    // ausente; debe encabezar a las pistas sin álbum.
    let result = query_library(&pool, query).await.unwrap();
    assert_eq!(result.tracks[0].id, 1);
    assert!(
        result.tracks[0].metadata_score.unwrap()
            > result.tracks.last().unwrap().metadata_score.unwrap()
    );
}

// ==========================================================================
// Paginación
// ==========================================================================

#[tokio::test]
async fn paginacion_offset_limit_y_total_independiente() {
    let pool = seed().await;
    let mut query = q();
    query.limit = Some(2);

    let page1 = query_library(&pool, query.clone()).await.unwrap();
    assert_eq!(page1.total, 5);
    assert!(page1.has_more);

    let mut query = q();
    query.limit = Some(2);
    query.offset = 2;
    let page2 = query_library(&pool, query.clone()).await.unwrap();
    assert_eq!(page2.total, 5); // el total no depende de la página
    assert!(page2.has_more);

    let mut query = q();
    query.limit = Some(2);
    query.offset = 4;
    let page3 = query_library(&pool, query).await.unwrap();
    assert_eq!(page3.total, 5);
    assert!(!page3.has_more);

    // #619: los contadores se piden aparte y no dependen de la página.
    let counts = query_library_counts(&pool, q()).await.unwrap();
    assert_eq!(counts.total, 5);

    // Concatenar páginas no duplica ni pierde filas.
    let mut all: Vec<i64> = Vec::new();
    for page in [page1, page2, page3] {
        all.extend(page.tracks.iter().map(|t| t.id));
    }
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), 5);
}

#[tokio::test]
async fn limit_se_recorta_a_200() {
    let pool = seed().await;
    let mut query = q();
    query.limit = Some(500);
    let result = query_library(&pool, query).await.unwrap();
    assert_eq!(result.limit, 200);
    let mut query = q();
    query.limit = None;
    let result = query_library(&pool, query).await.unwrap();
    assert_eq!(result.limit, 100); // default
}

// ==========================================================================
// Contadores en servidor
// ==========================================================================

#[tokio::test]
async fn contadores_sin_su_propia_condicion() {
    let pool = seed().await;
    let mut query = q();
    query.account_ids = vec![1]; // A1: T1, T5, T6
    let result = query_library(&pool, query.clone()).await.unwrap();
    assert_eq!(result.total, 3);
    let counts = query_library_counts(&pool, query).await.unwrap();

    // El contador de cuentas IGNORA el filtro de cuentas: cuenta sobre el
    // conjunto sin esa dimensión, así que A2 (3 pistas: T2 playlist, T3 y
    // T5) sigue apareciendo junto a A1 (3 pistas: T1, T5 y T6 — DISTINCT
    // por pista: T5 en le Y en playlist de A1 cuenta UNA).
    let acc: Vec<(i64, i64)> = counts
        .by_account
        .iter()
        .map(|a| (a.account_id, a.count))
        .collect();
    assert!(acc.contains(&(1, 3)), "acc={acc:?}");
    assert!(acc.contains(&(2, 3)), "acc={acc:?}");

    // El contador de servicios no ve la dimensión de servicios (aquí vacía):
    // muestra los dos servicios sobre el conjunto filtrado por cuenta.
    let mut query = q();
    query.service_ids = vec![1]; // Spotify por fuentes: T1, T5, T6
    let result = query_library(&pool, query.clone()).await.unwrap();
    assert_eq!(result.total, 3);
    let counts = query_library_counts(&pool, query).await.unwrap();
    let svc: Vec<(String, i64)> = counts
        .by_service
        .iter()
        .map(|s| (s.service_name.clone(), s.count))
        .collect();
    assert!(svc.contains(&("spotify".into(), 3)), "svc={svc:?}");
    assert!(svc.contains(&("qobuz".into(), 2)), "svc={svc:?}");

    assert_eq!(counts.favorites, 1);
    assert_eq!(counts.downloaded, 1);
    // Solo T5 está en playlist dentro del conjunto {T1, T5, T6}.
    assert_eq!(counts.in_playlists, 1);
}

#[tokio::test]
async fn contadores_por_cuenta_cuentan_pistas_distintas_y_suman_mas_que_el_global() {
    let pool = seed().await;
    let result = query_library(&pool, q()).await.unwrap();
    let counts = query_library_counts(&pool, q()).await.unwrap();
    // Pistas DISTINTAS por cuenta (L00 deduplica las pertenencias espejo):
    // A1: T1 + T5 + T6 = 3 (T5 en le Y en playlist cuenta UNA);
    // A2: T2 + T3 + T5 = 3.
    let acc: Vec<(i64, i64)> = counts
        .by_account
        .iter()
        .map(|a| (a.account_id, a.count))
        .collect();
    assert!(acc.contains(&(1, 3)), "acc={acc:?}");
    assert!(acc.contains(&(2, 3)), "acc={acc:?}");
    // La suma puede superar el total de pistas distintas: la misma pista en
    // dos cuentas cuenta en las dos; la UI no debe presentarla como total.
    assert!(acc.iter().map(|(_, c)| c).sum::<i64>() > result.total);
    assert_eq!(counts.total, result.total);
}

#[tokio::test]
async fn contadores_se_piden_aparte_y_no_dependen_de_la_pagina() {
    let pool = seed().await;
    let mut query = q();
    query.offset = 2;
    // El resultado de la página ya no tiene el campo `counts` (el contrato
    // lo eliminó en #619); el comando aparte devuelve los mismos valores
    // aunque la consulta venga paginada.
    let counts = query_library_counts(&pool, query).await.unwrap();
    assert_eq!(counts.total, 5);
}

// ==========================================================================
// Cuarentena (L09, #457): exclude / only / include, cuarentena parcial y
// restauración por pista.
// ==========================================================================

/// Fixture con los tres estados que la cuarentena debe distinguir:
///   T1 "Live Favorite"     — favorito vivo de A1.
///   T2 "Gone Favorite"     — favorito de A1 con la marca de pertenencia.
///   T3 "Partial"           — favorito vivo de A1 y favorito marcado de A2:
///                            cuarentena PARCIAL, sigue visible y marcada.
///   T4 "Gone Playlist Row" — pertenencia de playlist marcada (la playlist
///                            sigue viva); no queda nada que la sostenga.
///   T5 "Gone Playlist"     — pertenencia viva de una playlist cuya fuente
///                            está marcada: la pista ya no está.
///   T6 "Legacy Playlist"   — fila de playlist sin pertenencia L00: legacy,
///                            siempre viva.
///   T7 "Legacy Favorite"   — library_entries sin pertenencia L00: legacy.
///   T8 "Gone Multiple"     — dos marcas (favorito y álbum); la evidencia más
///                            reciente manda en el motivo.
async fn seed_quarantine() -> SqlitePool {
    let pool = fresh_pool().await;

    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES \
         (1, 1, 'A1', 'a1@x'), (2, 2, 'A2', 'a2@x')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO albums (id, title) VALUES (2, 'Gone Album')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO tracks (id, title, is_favorite) VALUES \
         (1, 'Live Favorite', 1), (2, 'Gone Favorite', 1), (3, 'Partial', 0), \
         (4, 'Gone Playlist Row', 0), (5, 'Gone Playlist', 0), \
         (6, 'Legacy Playlist', 0), (7, 'Legacy Favorite', 0), \
         (8, 'Gone Multiple', 0)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (2, 1, 'sp-2')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO playlists (id, account_id, service_playlist_id, name) VALUES \
         (1, 1, 'pl-alive', 'Alive list'), (2, 1, 'pl-gone', 'Gone list')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_sources (id, playlist_id, account_id, service_id, service_playlist_id) \
         SELECT 1, 1, 1, service_id, 'pl-alive' FROM accounts WHERE id = 1 \
         UNION ALL \
         SELECT 2, 2, 1, service_id, 'pl-gone' FROM accounts WHERE id = 1",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES \
         (1, 4, 1), (2, 5, 1), (1, 6, 2)",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at, is_liked) VALUES \
         (1, 1, '2026-01-01', 1), (1, 2, '2026-01-01', 1), (1, 7, '2026-01-01', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id, added_at) VALUES \
         (1, 1, 'favorite', NULL, '2026-01-01'), \
         (1, 2, 'favorite', NULL, '2026-01-01'), \
         (1, 3, 'favorite', NULL, '2026-01-01'), \
         (2, 3, 'favorite', NULL, '2026-01-01'), \
         (1, 4, 'playlist', 1, '2026-01-01'), \
         (1, 5, 'playlist', 2, '2026-01-01'), \
         (1, 8, 'favorite', NULL, '2026-01-10'), \
         (1, 8, 'album', 2, '2026-01-12')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sync_quarantine (membership_id, quarantined_at) \
         SELECT id, CASE \
             WHEN track_id = 8 AND collection_type = 'favorite' THEN '2026-01-10' \
             WHEN track_id = 8 AND collection_type = 'album' THEN '2026-01-12' \
             ELSE '2026-01-01' END \
         FROM library_memberships \
         WHERE (track_id = 2 AND account_id = 1 AND collection_type = 'favorite') \
            OR (track_id = 3 AND account_id = 2 AND collection_type = 'favorite') \
            OR (track_id = 4 AND collection_type = 'playlist') \
            OR (track_id = 8)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO sync_quarantine (playlist_source_id, quarantined_at) VALUES (2, '2026-01-05')",
    )
    .execute(&pool)
    .await
    .unwrap();

    for track_id in 1..=8 {
        syncify_tauri_lib::services::library_membership::refresh_track_library_added_at(
            &pool, track_id,
        )
        .await
        .unwrap();
    }

    pool
}

async fn ids_in_mode(pool: &SqlitePool, mode: QuarantineMode) -> Vec<i64> {
    let mut query = q();
    query.quarantine = mode;
    ids_for_query(pool, query).await
}

async fn ids_in_any_mode(pool: &SqlitePool, query: LibraryQuery) -> Vec<i64> {
    ids_for_query(pool, query).await
}

async fn ids_for_query(pool: &SqlitePool, query: LibraryQuery) -> Vec<i64> {
    let mut ids: Vec<i64> = query_library(pool, query)
        .await
        .unwrap()
        .tracks
        .into_iter()
        .map(|t| t.id)
        .collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn cuarentena_exclude_only_include_en_listas_y_contadores() {
    let pool = seed_quarantine().await;

    // exclude (por defecto): fuera T2 (favorito marcado), T4 (pertenencia de
    // playlist marcada), T5 (fuente de playlist marcada) y T8 (dos marcas).
    // T3 sigue visible porque conserva una pertenencia viva.
    assert_eq!(
        ids_in_mode(&pool, QuarantineMode::Exclude).await,
        vec![1, 3, 6, 7]
    );
    let excluded = query_library(&pool, q()).await.unwrap();
    let counts = query_library_counts(&pool, q()).await.unwrap();
    assert_eq!(counts.total, 4);
    assert_eq!(counts.favorites, 1, "el favorito marcado no cuenta");
    assert_eq!(
        counts.quarantine, 4,
        "el chip cuenta las ocultas aunque el modo por defecto las excluya"
    );
    assert_eq!(
        counts.by_account.len(),
        1,
        "la cuenta A2 solo tenía la marca"
    );
    assert_eq!(counts.by_account[0].account_id, 1);
    assert_eq!(counts.by_account[0].count, 4);
    // La cuarentena parcial se marca aunque la pista siga viva.
    let partial = excluded.tracks.iter().find(|t| t.id == 3).unwrap();
    assert!(partial.quarantined);
    assert_eq!(
        partial.quarantine_reason.as_deref(),
        Some("favorite_removed")
    );
    assert_eq!(
        partial.quarantine_last_seen_at.as_deref(),
        Some("2026-01-01")
    );
    assert!(
        !excluded
            .tracks
            .iter()
            .find(|t| t.id == 1)
            .unwrap()
            .quarantined
    );

    // El filtro de cuenta y los de colección respetan el modo: una
    // pertenencia marcada no atribuye la pista a esa cuenta ni la ofrece
    // como miembro de la colección.
    let mut by_a2 = q();
    by_a2.account_ids = vec![2];
    assert_eq!(
        query_library(&pool, by_a2).await.unwrap().total,
        0,
        "la única pertenencia de A2 está en cuarentena"
    );
    let mut favorite = q();
    favorite.collections = vec![CollectionFilter::Favorite];
    assert_eq!(
        ids_in_any_mode(&pool, favorite).await,
        vec![1, 3, 7],
        "el favorito marcado no cuenta como colección"
    );
    let mut playlist = q();
    playlist.collections = vec![CollectionFilter::Playlist];
    assert_eq!(
        ids_in_any_mode(&pool, playlist).await,
        vec![6],
        "la playlist marcada o con fuente marcada no cuenta"
    );
    let mut in_playlist = q();
    in_playlist.in_playlists = Some(true);
    assert_eq!(
        ids_in_any_mode(&pool, in_playlist).await,
        vec![6],
        "solo la fila legacy sigue viva"
    );

    // only: pistas sin pertenencia viva y con al menos una marca.
    assert_eq!(
        ids_in_mode(&pool, QuarantineMode::Only).await,
        vec![2, 4, 5, 8]
    );
    let mut only_query = q();
    only_query.quarantine = QuarantineMode::Only;
    let only = query_library(&pool, only_query.clone()).await.unwrap();
    let counts = query_library_counts(&pool, only_query).await.unwrap();
    assert_eq!(counts.total, 4);
    assert_eq!(counts.favorites, 1);
    assert_eq!(
        counts.quarantine, 4,
        "el contador no cambia al aplicar el modo only"
    );
    assert_eq!(counts.by_account.len(), 1);
    assert_eq!(counts.by_account[0].account_id, 1);
    assert_eq!(counts.by_account[0].count, 4);
    for track in &only.tracks {
        assert!(track.quarantined, "t{} debe ir marcada", track.id);
        assert!(
            track.quarantine_reason.is_some(),
            "t{} sin motivo",
            track.id
        );
        assert!(
            track.quarantine_last_seen_at.is_some(),
            "t{} sin fecha",
            track.id
        );
    }
    let gone_fav = only.tracks.iter().find(|t| t.id == 2).unwrap();
    assert_eq!(
        gone_fav.quarantine_reason.as_deref(),
        Some("favorite_removed")
    );
    let gone_row = only.tracks.iter().find(|t| t.id == 4).unwrap();
    assert_eq!(
        gone_row.quarantine_reason.as_deref(),
        Some("playlist_track_removed")
    );
    let gone_playlist = only.tracks.iter().find(|t| t.id == 5).unwrap();
    assert_eq!(
        gone_playlist.quarantine_reason.as_deref(),
        Some("playlist_removed")
    );
    let multiple = only.tracks.iter().find(|t| t.id == 8).unwrap();
    assert_eq!(multiple.quarantine_reason.as_deref(), Some("album_removed"));
    assert_eq!(
        multiple.quarantine_last_seen_at.as_deref(),
        Some("2026-01-12"),
        "manda la evidencia más reciente"
    );

    // include: mezcla las ocho y marca las que tienen cuarentena (T3 parcial
    // incluida).
    let all_ids = ids_in_mode(&pool, QuarantineMode::Include).await;
    assert_eq!(all_ids, (1..=8).collect::<Vec<_>>());
    let mut include_query = q();
    include_query.quarantine = QuarantineMode::Include;
    let include = query_library(&pool, include_query.clone()).await.unwrap();
    assert_eq!(include.total, 8);
    let include_counts = query_library_counts(&pool, include_query).await.unwrap();
    assert_eq!(include_counts.favorites, 2);
    assert_eq!(
        include_counts.quarantine, 4,
        "el chip sigue contando solo el conjunto `only` en include"
    );
    let marked: Vec<i64> = include
        .tracks
        .iter()
        .filter(|t| t.quarantined)
        .map(|t| t.id)
        .collect();
    let mut marked = marked;
    marked.sort_unstable();
    assert_eq!(marked, vec![2, 3, 4, 5, 8]);
}

#[tokio::test]
async fn cuarentena_parcial_se_ve_en_el_detalle_y_no_oculta_la_pista() {
    let pool = seed_quarantine().await;
    let detail = get_track_detail(&pool, 3).await.unwrap();

    let cause = detail.quarantine.as_ref().expect("evidencia de cuarentena");
    assert_eq!(cause.reason, "favorite_removed");
    assert_eq!(cause.collection, "favorite");
    assert_eq!(cause.account_id, Some(2));
    assert_eq!(cause.service_name.as_deref(), Some("qobuz"));
    assert_eq!(cause.last_seen_at.as_deref(), Some("2026-01-01"));
    assert!(
        detail
            .memberships
            .iter()
            .any(|m| m.account_id == 2 && m.quarantined),
        "la pertenencia de A2 está marcada"
    );
    assert!(
        detail
            .memberships
            .iter()
            .any(|m| m.account_id == 1 && !m.quarantined),
        "la pertenencia de A1 sigue viva"
    );
}

#[tokio::test]
async fn restaurar_pista_no_borra_catalogo_y_exige_confirmacion() {
    let pool = seed_quarantine().await;

    async fn catalog_rows(pool: &SqlitePool) -> Vec<(String, i64)> {
        let mut rows = Vec::new();
        for table in [
            "tracks",
            "track_sources",
            "library_entries",
            "library_memberships",
            "playlist_tracks",
            "playlist_sources",
        ] {
            let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
                .fetch_one(pool)
                .await
                .unwrap();
            rows.push((table.to_string(), count));
        }
        rows
    }

    let before = catalog_rows(&pool).await;
    let marks_before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_quarantine")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(marks_before, 6);

    // Sin confirmación no se toca nada.
    let err = restore_track_from_quarantine_inner(&pool, 2, false)
        .await
        .unwrap_err();
    assert!(err.contains("confirm"), "err={err}");
    let marks_after_refusal: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM sync_quarantine")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(marks_after_refusal, marks_before);

    // Restaurar el favorito marcado: retira su marca y la pista vuelve.
    let restored = restore_track_from_quarantine_inner(&pool, 2, true)
        .await
        .unwrap();
    assert_eq!(restored.track_id, 2);
    assert_eq!(restored.memberships_restored, 1);
    assert_eq!(restored.playlist_sources_restored, 0);
    assert_eq!(
        ids_in_mode(&pool, QuarantineMode::Exclude).await,
        vec![1, 2, 3, 6, 7]
    );
    assert_eq!(
        ids_in_mode(&pool, QuarantineMode::Only).await,
        vec![4, 5, 8]
    );
    assert_eq!(catalog_rows(&pool).await, before, "nada se borra");

    // Restaurar una pista oculta por una fuente de playlist: la marca de la
    // fuente es la única evidencia y se retira para devolverla; las filas de
    // playlist siguen ahí.
    let restored = restore_track_from_quarantine_inner(&pool, 5, true)
        .await
        .unwrap();
    assert_eq!(restored.memberships_restored, 0);
    assert_eq!(restored.playlist_sources_restored, 1);
    assert_eq!(
        ids_in_mode(&pool, QuarantineMode::Exclude).await,
        vec![1, 2, 3, 5, 6, 7]
    );
    assert_eq!(ids_in_mode(&pool, QuarantineMode::Only).await, vec![4, 8]);
    assert_eq!(catalog_rows(&pool).await, before, "nada se borra");

    // Restaurar la cuarentena parcial de T3 retira solo la marca de A2: no
    // hay fuente de playlist que tocar.
    let restored = restore_track_from_quarantine_inner(&pool, 3, true)
        .await
        .unwrap();
    assert_eq!(restored.memberships_restored, 1);
    assert_eq!(restored.playlist_sources_restored, 0);
    assert!(get_track_detail(&pool, 3)
        .await
        .unwrap()
        .quarantine
        .is_none());
    assert_eq!(catalog_rows(&pool).await, before, "nada se borra");
}

// ==========================================================================
// Duplicados activos (107b, #447)
// ==========================================================================

#[tokio::test]
async fn duplicados_filtro_y_contador_activos() {
    let pool = seed().await;
    // 107b (#447): duplicados ya es un filtro real sobre las vistas de
    // 0131. El fixture no comparte ISRC ni huella, así que `only` no deja
    // ninguna pista y `exclude` las conserva todas; el contador es 0.
    let mut query = q();
    query.duplicates = Some(DuplicatesFilter::Only);
    let only = query_library(&pool, query.clone()).await.unwrap();
    assert_eq!(only.total, 0);
    assert_eq!(
        query_library_counts(&pool, query).await.unwrap().duplicates,
        0
    );

    let mut query = q();
    query.duplicates = Some(DuplicatesFilter::Exclude);
    let excluded = query_library(&pool, query.clone()).await.unwrap();
    assert_eq!(excluded.total, 5);
    assert_eq!(
        query_library_counts(&pool, query).await.unwrap().duplicates,
        0
    );
}

// ==========================================================================
// Plan de consulta (EXPLAIN QUERY PLAN) — punto de re-verificación L00
// ==========================================================================

#[tokio::test]
async fn plan_de_consulta_incluye_la_pertenencia_viva() {
    let pool = seed().await;
    let plan = query_plan(&pool, &q()).await.unwrap().join("\n");
    // La pertenencia viva entra al plan por los índices de pertenencia: los
    // de L01 (library_entries y playlist_tracks) y los de L00 en
    // library_memberships (0112). Este test es la puerta de re-verificación.
    assert!(plan.contains("idx_library_track"), "plan={plan}");
    assert!(plan.contains("idx_playlist_tracks_track"), "plan={plan}");
    assert!(
        plan.contains("idx_library_memberships_track_added")
            || plan.contains("idx_library_memberships_account_track")
            || plan.contains("uq_library_memberships_identity"),
        "plan={plan}"
    );
}

// ==========================================================================
// Contador de cabecera de álbumes (L07, #104)
// ==========================================================================

#[tokio::test]
async fn contador_de_albumes_cuenta_distintos_con_pistas_vivas() {
    let pool = seed().await;
    let result = query_library(&pool, q()).await.unwrap();
    let counts = query_library_counts(&pool, q()).await.unwrap();
    assert_eq!(counts.total, result.total);

    // El fixture tiene UN álbum con pistas vivas: Nightfall (T1). T3 entra
    // por una pertenencia de álbum de L00 pero su fila `tracks` no tiene
    // `album_id`; el contador cuenta álbumes distintos de la fila, no la
    // colección de la pertenencia, y no lo inventa.
    assert_eq!(counts.albums, 1, "counts={counts:?}");

    // Un filtro que deja pistas sin álbum (T2/T5 en Qobuz) cuenta cero
    // álbumes, no las pistas.
    let mut query = q();
    query.service_ids = vec![2];
    let result = query_library(&pool, query.clone()).await.unwrap();
    assert!(result.total > 0);
    assert_eq!(query_library_counts(&pool, query).await.unwrap().albums, 0);
}

// ==========================================================================
// Playlists y apariciones en la biblioteca (#108)
// ==========================================================================

/// Fixture de #108: la evidencia de pertenencia de playlist es la aparición
/// de #77, no una suposición de la vista.
///   T1 «Only Appearance» — SOLO una aparición viva en la playlist de A2
///                          (qobuz), sin playlist_tracks ni pertenencia L00.
///   T2 «Two Lists»       — aparición viva en dos playlists (A2 y A1) y una
///                          fila legacy en la primera: el badge cuenta 2, no 3.
///   T3 «Gone Source»     — aparición en una playlist cuya fuente está marcada.
///   T4 «Gone Account»    — aparición de una cuenta desvinculada (logged_out).
///   T5 «Local List»      — fila de playlist local sin aparición (legacy).
///   T6 «Mixed Evidence»  — una aparición viva y otra en cuarentena: el badge
///                          y la cuenta solo cuentan la viva.
async fn seed_appearances() -> SqlitePool {
    let pool = fresh_pool().await;

    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES \
         (1, 1, 'A1', 'a1@x'), (2, 2, 'A2', 'a2@x'), (3, 2, 'A3', 'a3@x')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO tracks (id, title) VALUES \
         (1, 'Only Appearance'), (2, 'Two Lists'), (3, 'Gone Source'), \
         (4, 'Gone Account'), (5, 'Local List'), (6, 'Mixed Evidence')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO playlists (id, account_id, service_playlist_id, name) VALUES \
         (1, 2, 'pl-a2', 'A2 list'), (2, 1, 'pl-a1', 'A1 list'), \
         (3, 1, 'pl-gone', 'Gone list'), (4, 3, 'pl-unlinked', 'Unlinked list'), \
         (5, NULL, 'local-list', 'Local list')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO playlist_sources (id, playlist_id, account_id, service_id, service_playlist_id) VALUES \
         (1, 1, 2, 2, 'pl-a2'), (2, 2, 1, 1, 'pl-a1'), \
         (3, 3, 1, 1, 'pl-gone'), (4, 4, 3, 2, 'pl-unlinked')",
    )
    .execute(&pool)
    .await
    .unwrap();

    // La fila legacy de T2 en la playlist 1 convive con su aparición: el
    // badge no debe contar la misma playlist dos veces.
    sqlx::query("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (1, 2, 0)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (5, 5, 0)")
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query(
        "INSERT INTO track_appearances \
             (track_id, playlist_source_id, account_id, service_id, position, first_seen_at, last_seen_at) VALUES \
         (1, 1, 2, 2, 3, '2026-02-01', '2026-03-01'), \
         (2, 1, 2, 2, 1, '2026-02-01', '2026-03-01'), \
         (2, 2, 1, 1, 7, '2026-02-02', '2026-03-02'), \
         (3, 3, 1, 1, 2, '2026-02-03', '2026-03-03'), \
         (4, 4, 3, 2, 4, '2026-02-04', '2026-03-04'), \
         (6, 1, 2, 2, 2, '2026-02-05', '2026-03-05'), \
         (6, 3, 1, 1, 9, '2026-02-06', '2026-03-06')",
    )
    .execute(&pool)
    .await
    .unwrap();

    // #77: la playlist 3 desapareció del proveedor y la cuenta 3 cerró
    // sesión. La biblioteca debe excluir sus apariciones por defecto.
    sqlx::query(
        "INSERT INTO sync_quarantine (playlist_source_id, quarantined_at) VALUES (3, '2026-03-10')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE accounts SET invalid_reason = 'logged_out', \
         last_auth_error_at = '2026-03-11' WHERE id = 3",
    )
    .execute(&pool)
    .await
    .unwrap();

    pool
}

async fn appearance_ids(pool: &SqlitePool, query: LibraryQuery) -> Vec<i64> {
    let mut ids: Vec<i64> = query_library(pool, query)
        .await
        .unwrap()
        .tracks
        .into_iter()
        .map(|track| track.id)
        .collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn pista_solo_en_aparicion_aparece_con_su_cuenta_y_coleccion() {
    let pool = seed_appearances().await;
    let result = query_library(&pool, q()).await.unwrap();

    // Vivas: T1 y T2 (solo apariciones) y T5 (fila local). T3/T4 en
    // cuarentena por su origen (#77) y fuera por defecto.
    assert_eq!(
        appearance_ids(&pool, q()).await,
        vec![1, 2, 5, 6],
        "total={}",
        result.total
    );

    let only = result
        .tracks
        .iter()
        .find(|track| track.id == 1)
        .expect("T1 aparece aunque solo viva en una playlist");
    assert_eq!(only.playlist_count, 1, "badge «en playlist»");
    assert_eq!(
        only.imported_from.as_deref(),
        Some("qobuz"),
        "la cuenta del badge sale de la aparición, no de una suposición"
    );

    // Cuenta y colección: el filtro de A2 encuentra la pista solo por su
    // aparición, y el de colección playlist también.
    let mut by_account = q();
    by_account.account_ids = vec![2];
    assert_eq!(appearance_ids(&pool, by_account).await, vec![1, 2, 6]);

    let mut by_collection = q();
    by_collection.collections = vec![CollectionFilter::Playlist];
    assert_eq!(appearance_ids(&pool, by_collection).await, vec![1, 2, 5, 6]);
}

#[tokio::test]
async fn badge_de_playlist_cuenta_distintas_y_no_duplica_evidencia() {
    let pool = seed_appearances().await;
    let result = query_library(&pool, q()).await.unwrap();
    let two = result.tracks.iter().find(|track| track.id == 2).unwrap();
    assert_eq!(
        two.playlist_count, 2,
        "T2 está en dos playlists aunque tenga aparición y fila legacy de la primera"
    );

    let mut in_playlist = q();
    in_playlist.in_playlists = Some(true);
    assert_eq!(
        appearance_ids(&pool, in_playlist.clone()).await,
        vec![1, 2, 5, 6]
    );
    assert_eq!(
        query_library_counts(&pool, in_playlist)
            .await
            .unwrap()
            .in_playlists,
        4,
        "el chip cuenta las pistas con al menos una playlist viva"
    );
}

#[tokio::test]
async fn aparicion_mixta_solo_cuenta_la_viva() {
    let pool = seed_appearances().await;
    let result = query_library(&pool, q()).await.unwrap();
    let mixed = result
        .tracks
        .iter()
        .find(|track| track.id == 6)
        .expect("T6 tiene una aparición viva");
    assert_eq!(
        mixed.playlist_count, 1,
        "la aparición en cuarentena no cuenta en modo Live"
    );
    assert_eq!(
        mixed.imported_from.as_deref(),
        Some("qobuz"),
        "la cuenta de la aparición en cuarentena no se cuela en el badge"
    );
}

#[tokio::test]
async fn apariciones_en_cuarentena_se_excluyen_y_se_restauran() {
    let pool = seed_appearances().await;

    // Include: las dos apariciones en cuarentena aparecen marcadas con el
    // motivo derivado de #77.
    let mut include = q();
    include.quarantine = QuarantineMode::Include;
    let result = query_library(&pool, include).await.unwrap();
    let gone_source = result.tracks.iter().find(|track| track.id == 3).unwrap();
    assert!(gone_source.quarantined);
    assert_eq!(
        gone_source.quarantine_reason.as_deref(),
        Some("playlist_gone")
    );
    let gone_account = result.tracks.iter().find(|track| track.id == 4).unwrap();
    assert!(gone_account.quarantined);
    assert_eq!(
        gone_account.quarantine_reason.as_deref(),
        Some("account_unlinked")
    );

    // «En playlist» exige pertenencia VIVA también en modo include.
    let mut include_filtered = q();
    include_filtered.quarantine = QuarantineMode::Include;
    include_filtered.in_playlists = Some(true);
    assert_eq!(
        appearance_ids(&pool, include_filtered).await,
        vec![1, 2, 5, 6]
    );

    // El origen reaparece: se retira la marca de la playlist y la cuenta se
    // reautentica. Sin tocar las apariciones, ambas vuelven.
    sqlx::query("DELETE FROM sync_quarantine WHERE playlist_source_id = 3")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE accounts SET invalid_reason = NULL, last_auth_error_at = NULL WHERE id = 3",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(appearance_ids(&pool, q()).await, vec![1, 2, 3, 4, 5, 6]);
}

#[tokio::test]
async fn panel_de_detalle_lista_nombres_cuentas_y_aparicion() {
    let pool = seed_appearances().await;

    let detail = get_track_detail(&pool, 1).await.unwrap();
    let playlist = detail
        .memberships
        .iter()
        .find(|membership| membership.collection == "playlist")
        .expect("la aparición sostiene la pertenencia de playlist");
    assert_eq!(playlist.collection_name.as_deref(), Some("A2 list"));
    assert_eq!(playlist.display_name.as_deref(), Some("A2"));
    assert_eq!(playlist.service_name, "qobuz");
    assert_eq!(playlist.position, Some(3));
    assert_eq!(playlist.first_seen_at.as_deref(), Some("2026-02-01"));
    assert_eq!(playlist.last_seen_at.as_deref(), Some("2026-03-01"));
    assert!(!playlist.quarantined);

    // T2 tiene dos playlists y una fila legacy para la primera: la lista no
    // duplica la misma pertenencia.
    let detail = get_track_detail(&pool, 2).await.unwrap();
    let playlists: Vec<&str> = detail
        .memberships
        .iter()
        .filter(|membership| membership.collection == "playlist")
        .map(|membership| membership.collection_name.as_deref().unwrap_or(""))
        .collect();
    assert_eq!(playlists, vec!["A2 list", "A1 list"]);
}

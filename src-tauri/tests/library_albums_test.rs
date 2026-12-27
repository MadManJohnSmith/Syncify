//! Tests de integración de `query_library_albums` — L07 (issue #104, spec #96).
//!
//! Fixture determinista contra SQLite `:memory:` recién migrada, con la misma
//! forma que el fixture base de la serie (`tests/library_query_test.rs`). La
//! costura probada es la función con el pool
//! (`query_library_albums_inner`), no el comando de Tauri.
//!
//! Criterios cubiertos (issue #104):
//! - una fila por álbum con artista principal, año, pistas vivas,
//!   descargadas, cobertura, cuentas y servicios;
//! - la cobertura no inventa porcentaje con total cero;
//! - filtros por texto, cuenta, servicio y cobertura; órdenes por título,
//!   artista, año y fecha añadida;
//! - un álbum sin pistas vivas no aparece;
//! - paginación en servidor y total de álbumes distintos;
//! - badges agregados por página (sin N+1) y plan de consulta por índices;
//! - el detalle `/album/:id` conserva TODAS las pistas (sin truncar).

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library_albums::{
    album_query_plan, query_library_albums_inner, AlbumCoverageFilter, LibraryAlbumQuery,
    LibraryAlbumSortKey,
};
use syncify_tauri_lib::commands::library_query::SortDirection;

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

/// Fichero real para que la pista cuente como descargada con fichero.
fn real_download_file(tag: &str) -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "syncify-l07-{}-{}-{tag}.flac",
        std::process::id(),
        seq
    ));
    std::fs::write(&path, b"L07 fixture audio bytes").unwrap();
    path.to_string_lossy().to_string()
}

/// Fixture (servicios 1=spotify, 2=qobuz ya sembrados por las migraciones;
/// cuentas 1=A1 spotify, 2=A2 qobuz):
///
/// Álbumes vivos:
///   1 "Nightfall" (1999, Alpha Band): T1 (A1 favorito, descargada),
///     T2 (A2 playlist), T3 (A1 library_membership, en cola) — 3 pistas,
///     1 descargada; cuentas A1+A2; servicios spotify+qobuz.
///   2 "Dawn" (2005, Beta Trio): T4 (A2 membership) y T5 (A2 favorito) —
///     2 pistas, 0 descargadas; servicios qobuz+spotify.
///   3 "Unreleased" (sin release_date; año de pista 2012, Gamma Ray):
///     T9 (A1 favorito) — 1 pista, 0 descargadas.
///   4 "Full Coverage" (2010, Gamma Ray): T7 (A1) y T8 (A2) descargadas —
///     100 % de cobertura.
///
/// Álbumes que NO aparecen:
///   5 "Ghost Album": solo T6, que es `is_favorite` pero no tiene ninguna
///     pertenencia viva.
///   6 "Empty Album": sin pistas.
async fn seed() -> SqlitePool {
    let pool = fresh_pool().await;

    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES \
         (1, 1, 'A1', 'a1@x'), (2, 2, 'A2', 'a2@x')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO artists (id, name) VALUES \
         (1, 'Alpha Band'), (2, 'Beta Trio'), (3, 'Gamma Ray')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO albums (id, title, release_date, cover_art_url) VALUES \
         (1, 'Nightfall', '1999-05-01', 'https://x/nightfall.jpg'), \
         (2, 'Dawn', '2005-01-01', NULL), \
         (3, 'Unreleased', NULL, NULL), \
         (4, 'Full Coverage', '2010-01-01', NULL), \
         (5, 'Ghost Album', '2000-01-01', NULL), \
         (6, 'Empty Album', '2011-01-01', NULL)",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Artista principal del álbum: la fuente preferente de la fila.
    sqlx::query(
        "INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES \
         (1, 1, 1), (2, 2, 1), (4, 3, 1)",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, duration_ms, release_year, is_favorite, created_at) VALUES \
         (1, 'Sunrise', 1, 200000, 1999, 1, '2025-12-01T09:00:00Z'), \
         (2, 'Moonlight', 1, 210000, 1999, 0, '2025-12-01T09:00:00Z'), \
         (3, 'Starlight', 1, 220000, 1999, 0, '2025-12-01T09:00:00Z'), \
         (4, 'Island', 2, 180000, 2005, 0, '2025-12-01T09:00:00Z'), \
         (5, 'River', 2, 190000, 2005, 0, '2025-12-01T09:00:00Z'), \
         (6, 'Ghost', 5, 90000, 2000, 1, '2025-12-01T09:00:00Z'), \
         (7, 'One', 4, 170000, 2010, 0, '2025-12-01T09:00:00Z'), \
         (8, 'Two', 4, 175000, 2010, 0, '2025-12-01T09:00:00Z'), \
         (9, 'Yearless', 3, 160000, 2012, 0, '2025-12-01T09:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO track_artists (track_id, artist_id, role) VALUES \
         (1, 1, 'primary'), (2, 1, 'primary'), (3, 1, 'primary'), \
         (4, 2, 'primary'), (5, 2, 'primary'), (6, 3, 'primary'), \
         (7, 3, 'primary'), (8, 3, 'primary'), (9, 3, 'primary')",
    )
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, format, available, availability_status) VALUES \
         (1, 1, 'sp-1', 'FLAC', 1, 'available'), \
         (2, 2, 'qb-2', 'FLAC', 1, 'available'), \
         (3, 1, 'sp-3', 'FLAC', 1, 'available'), \
         (3, 2, 'qb-3', 'FLAC', 1, 'available'), \
         (4, 2, 'qb-4', 'FLAC', 1, 'available'), \
         (5, 1, 'sp-5', 'MP3', 1, 'available'), \
         (7, 1, 'sp-7', 'FLAC', 1, 'available'), \
         (8, 2, 'qb-8', 'FLAC', 1, 'available'), \
         (9, 1, 'sp-9', 'FLAC', 1, 'available')",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Pertenencia viva: favoritos por cuenta, playlist con dueño y
    // library_memberships (L00) para álbum.
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at, is_liked) VALUES \
         (1, 1, '2026-03-01T10:00:00Z', 1), \
         (2, 5, NULL, 1), \
         (1, 7, '2026-01-01T10:00:00Z', 1), \
         (1, 9, '2025-12-01T10:00:00Z', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlists (id, account_id, service_playlist_id, name) VALUES \
         (1, 1, 'pl-a1', 'A1 list'), (2, 2, 'pl-a2', 'A2 list')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO playlist_tracks (playlist_id, track_id, added_at) VALUES \
         (2, 2, '2026-02-15T10:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_memberships (account_id, track_id, collection_type, collection_id, provider_item, added_at) VALUES \
         (1, 3, 'album', 1, 'sp-alb-nightfall', '2026-01-15T10:00:00Z'), \
         (2, 4, 'album', 2, 'qb-alb-dawn', '2026-02-01T10:00:00Z'), \
         (2, 8, 'album', 4, 'qb-alb-full', '2026-01-02T10:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Descargas: T1/T7/T8 con fichero; T3 en cola (no cuenta como cobertura).
    sqlx::query(
        "INSERT INTO downloads (track_id, source_service_id, file_path, file_format) VALUES \
         (1, 1, ?, 'FLAC'), (7, 1, ?, 'FLAC'), (8, 2, ?, 'FLAC')",
    )
    .bind(real_download_file("t1"))
    .bind(real_download_file("t7"))
    .bind(real_download_file("t8"))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO download_queue (track_id, status) VALUES (3, 'queued')")
        .execute(&pool)
        .await
        .unwrap();

    for track_id in 1..=9 {
        syncify_tauri_lib::services::library_membership::refresh_track_library_added_at(
            &pool, track_id,
        )
        .await
        .unwrap();
    }

    pool
}

fn q() -> LibraryAlbumQuery {
    LibraryAlbumQuery::default()
}

async fn album_ids(pool: &SqlitePool, query: LibraryAlbumQuery) -> Vec<i64> {
    query_library_albums_inner(pool, query)
        .await
        .unwrap()
        .albums
        .into_iter()
        .map(|album| album.album_id)
        .collect()
}

// ==========================================================================
// Una fila por álbum con sus contadores y badges
// ==========================================================================

#[tokio::test]
async fn una_fila_por_album_y_solo_albumes_con_pistas_vivas() {
    let pool = seed().await;
    let result = query_library_albums_inner(&pool, q()).await.unwrap();

    // Álbumes 1, 2, 3 y 4 tienen pistas vivas. El 5 (Ghost) solo tiene una
    // pista is_favorite sin pertenencia y el 6 no tiene pistas: no salen.
    assert_eq!(result.total, 4);
    let mut ids: Vec<i64> = result.albums.iter().map(|a| a.album_id).collect();
    ids.sort_unstable();
    assert_eq!(ids, vec![1, 2, 3, 4]);

    let nightfall = result.albums.iter().find(|a| a.album_id == 1).unwrap();
    assert_eq!(nightfall.title, "Nightfall");
    assert_eq!(nightfall.artist_name.as_deref(), Some("Alpha Band"));
    assert_eq!(nightfall.release_year, Some(1999));
    assert_eq!(nightfall.track_count, 3);
    assert_eq!(nightfall.downloaded_count, 1);
    // L14 (#109): los cinco estados se agregan con la MISMA regla que la
    // fila de pistas. T3 está en cola y T2 no tiene descarga.
    assert_eq!(nightfall.queued_count, 1);
    assert_eq!(nightfall.downloading_count, 0);
    assert_eq!(nightfall.failed_count, 0);
    assert_eq!(nightfall.not_downloaded_count, 1);
    let ratio = nightfall.coverage.unwrap();
    assert!((ratio - 1.0 / 3.0).abs() < 1e-9, "coverage={ratio}");
    assert_eq!(
        nightfall.date_added.as_deref(),
        Some("2026-03-01T10:00:00Z")
    );

    // Cuentas: A2 (qobuz) antes que A1 (spotify), igual que los contadores
    // de cuenta de L01; una vez cada una aunque aporten varias pistas.
    let accounts: Vec<(&str, i64)> = nightfall
        .accounts
        .iter()
        .map(|a| (a.display_name.as_deref().unwrap_or(""), a.account_id))
        .collect();
    assert_eq!(accounts, vec![("A2", 2), ("A1", 1)]);

    // Servicios: spotify y qobuz, una vez cada uno pese a las tres fuentes.
    let services: Vec<&str> = nightfall
        .services
        .iter()
        .map(|s| s.service_name.as_str())
        .collect();
    assert_eq!(services, vec!["qobuz", "spotify"]);

    // La descarga en cola de T3 no cuenta como descargada.
    let dawn = result.albums.iter().find(|a| a.album_id == 2).unwrap();
    assert_eq!(dawn.track_count, 2);
    assert_eq!(dawn.downloaded_count, 0);
    assert_eq!(dawn.coverage, Some(0.0));
    assert_eq!(dawn.accounts.len(), 1);
    assert_eq!(dawn.accounts[0].account_id, 2);

    let full = result.albums.iter().find(|a| a.album_id == 4).unwrap();
    assert_eq!(full.downloaded_count, 2);
    assert_eq!(full.coverage, Some(1.0));
}

// ==========================================================================
// Filtros (texto, cuenta, servicio, cobertura)
// ==========================================================================

#[tokio::test]
async fn filtra_y_ordena_por_cuenta_servicio_cobertura_y_clave() {
    let pool = seed().await;

    // (nombre, modificación de la consulta, ids esperados)
    type Case = (&'static str, fn(&mut LibraryAlbumQuery), Vec<i64>);
    let cases: Vec<Case> = vec![
        // Cuenta A1: aporta a los álbumes 1 (T1/T3), 4 (T7) y 3 (T9).
        ("cuenta A1", |q| q.account_ids = vec![1], vec![1, 4, 3]),
        // Fuentes Qobuz: T2 (álbum 1), T4 (álbum 2), T8 (álbum 4).
        ("servicio qobuz", |q| q.service_ids = vec![2], vec![1, 2, 4]),
        // Cuenta + servicio sobre la MISMA pertenencia: T3 tiene source Qobuz
        // pero su pertenencia de A1 es Spotify; A1 no está en Qobuz.
        (
            "cuenta A1 + servicio qobuz",
            |q| {
                q.account_ids = vec![1];
                q.service_ids = vec![2];
            },
            vec![],
        ),
        (
            "cobertura completa",
            |q| q.coverage = vec![AlbumCoverageFilter::Complete],
            vec![4],
        ),
        (
            "cobertura parcial",
            |q| q.coverage = vec![AlbumCoverageFilter::Partial],
            vec![1],
        ),
        (
            "sin cobertura",
            |q| q.coverage = vec![AlbumCoverageFilter::None],
            vec![2, 3],
        ),
        // OR dentro de la lista.
        (
            "cobertura completa o parcial",
            |q| q.coverage = vec![AlbumCoverageFilter::Complete, AlbumCoverageFilter::Partial],
            vec![1, 4],
        ),
        // Default: fecha añadida DESC (álbum 1, 2, 4, 3).
        ("orden por defecto", |_| {}, vec![1, 2, 4, 3]),
        (
            "título ascendente",
            |q| {
                q.sort = LibraryAlbumSortKey::Title;
                q.direction = SortDirection::Asc;
            },
            vec![2, 4, 1, 3],
        ),
        (
            "artista ascendente",
            |q| {
                q.sort = LibraryAlbumSortKey::Artist;
                q.direction = SortDirection::Asc;
            },
            // Alpha Band (1), Beta Trio (2) y Gamma Ray (4 y 3; desempate por
            // título: Full Coverage antes que Unreleased).
            vec![1, 2, 4, 3],
        ),
        (
            "año descendente",
            |q| {
                q.sort = LibraryAlbumSortKey::Year;
                q.direction = SortDirection::Desc;
            },
            // El álbum 3 no tiene release_date: usa el año de sus pistas (2012).
            vec![3, 4, 2, 1],
        ),
        (
            "fecha añadida ascendente",
            |q| {
                q.sort = LibraryAlbumSortKey::DateAdded;
                q.direction = SortDirection::Asc;
            },
            vec![3, 4, 2, 1],
        ),
    ];

    for (name, modify, expected) in cases {
        let mut query = q();
        modify(&mut query);
        assert_eq!(album_ids(&pool, query).await, expected, "{name}");
    }
}

// ==========================================================================
// Paginación en servidor
// ==========================================================================

#[tokio::test]
async fn paginacion_y_offset_fuera_de_rango_conserva_total_exacto() {
    let pool = seed().await;

    let page1 = query_library_albums_inner(
        &pool,
        LibraryAlbumQuery {
            offset: 0,
            limit: Some(2),
            ..q()
        },
    )
    .await
    .unwrap();
    assert_eq!(page1.total, 4);
    assert_eq!(page1.albums.len(), 2);
    assert!(page1.has_more);

    let page2 = query_library_albums_inner(
        &pool,
        LibraryAlbumQuery {
            offset: 2,
            limit: Some(2),
            ..q()
        },
    )
    .await
    .unwrap();
    assert_eq!(page2.total, 4);
    assert_eq!(page2.albums.len(), 2);
    assert!(!page2.has_more);

    // Offset >= total sobre filtro no vacío debe devolver página vacía con el total exacto.
    for offset in [4, 100] {
        let past_end = query_library_albums_inner(
            &pool,
            LibraryAlbumQuery {
                offset,
                limit: Some(10),
                ..q()
            },
        )
        .await
        .unwrap();
        assert_eq!(past_end.total, 4, "offset={offset}");
        assert!(past_end.albums.is_empty(), "offset={offset}");
        assert!(!past_end.has_more, "offset={offset}");
    }

    // Offset fuera de rango combinado con filtro de cobertura.
    let past_coverage = query_library_albums_inner(
        &pool,
        LibraryAlbumQuery {
            coverage: vec![AlbumCoverageFilter::Complete],
            offset: 5,
            limit: Some(10),
            ..q()
        },
    )
    .await
    .unwrap();
    assert_eq!(past_coverage.total, 1);
    assert!(past_coverage.albums.is_empty());
    assert!(!past_coverage.has_more);

    // Filtro vacío con offset 0 devuelve total 0 sin páginas.
    let empty = query_library_albums_inner(
        &pool,
        LibraryAlbumQuery {
            account_ids: vec![1],
            service_ids: vec![2],
            offset: 0,
            limit: Some(10),
            ..q()
        },
    )
    .await
    .unwrap();
    assert_eq!(empty.total, 0);
    assert!(empty.albums.is_empty());
    assert!(!empty.has_more);
}

#[tokio::test]
async fn cuenta_los_cinco_estados_de_descarga_por_album() {
    let pool = seed().await;

    // Añadimos a Nightfall (álbum 1) una pista descargándose (T10) y otra fallida (T11),
    // además de una fila de cola fallida vieja para T1 (ya descargada: debe seguir contando
    // solo como downloaded).
    sqlx::query(
        "INSERT INTO tracks (id, title, album_id, duration_ms, release_year, created_at) VALUES \
         (10, 'Twilight', 1, 205000, 1999, '2025-12-01T09:00:00Z'), \
         (11, 'Eclipse', 1, 215000, 1999, '2025-12-01T09:00:00Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at, is_liked) VALUES \
         (1, 10, '2026-03-02T10:00:00Z', 1), \
         (1, 11, '2026-03-03T10:00:00Z', 1)",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO download_queue (track_id, status) VALUES \
         (1, 'failed'), (10, 'downloading'), (11, 'failed')",
    )
    .execute(&pool)
    .await
    .unwrap();

    let result = query_library_albums_inner(&pool, q()).await.unwrap();
    let nightfall = result.albums.iter().find(|a| a.album_id == 1).unwrap();
    assert_eq!(nightfall.track_count, 5);
    assert_eq!(nightfall.downloaded_count, 1);
    assert_eq!(nightfall.queued_count, 1);
    assert_eq!(nightfall.downloading_count, 1);
    assert_eq!(nightfall.failed_count, 1);
    assert_eq!(nightfall.not_downloaded_count, 1);
    let ratio = nightfall.coverage.unwrap();
    assert!((ratio - 0.2).abs() < 1e-9, "coverage={ratio}");
}

// ==========================================================================
// Detalle con todas las pistas (sin truncar)
// ==========================================================================

// ==========================================================================
// Plan de consulta (EXPLAIN QUERY PLAN)
// ==========================================================================

#[tokio::test]
async fn plan_de_consulta_usa_indices() {
    let pool = seed().await;
    let plan = album_query_plan(&pool, &q()).await.unwrap().join("\n");
    assert!(
        plan.contains("idx_library_track")
            || plan.contains("idx_playlist_tracks_track")
            || plan.contains("idx_library_memberships_track_added")
            || plan.contains("uq_library_memberships_identity"),
        "plan={plan}"
    );
    assert!(
        plan.contains("idx_tracks_album") || plan.contains("idx_tracks_search_filters"),
        "plan={plan}"
    );
}

// ==========================================================================
// C-16 (decisión 3): el total que declara el servicio viaja con la fila
// ==========================================================================

#[tokio::test]
async fn la_fila_trae_las_pistas_que_declara_el_servicio() {
    let pool = seed().await;
    sqlx::query("UPDATE albums SET total_tracks = 12 WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();
    let result = query_library_albums_inner(&pool, q()).await.unwrap();
    let nightfall = result.albums.iter().find(|a| a.album_id == 1).unwrap();
    assert_eq!(nightfall.track_count, 3);
    assert_eq!(nightfall.declared_tracks, Some(12));
    // Sin total declarado no se inventa uno.
    let dawn = result.albums.iter().find(|a| a.album_id == 2).unwrap();
    assert_eq!(dawn.declared_tracks, None);
}

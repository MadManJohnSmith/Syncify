//! PL02 (#155) — ocurrencias de la misma pista en una playlist local.
//!
//! Cubre la semántica de ocurrencias sobre el modelo de 0110:
//! - añadir una pista que ya está crea una ocurrencia nueva;
//! - quitar una entrada del payload quita UNA ocurrencia, no todas;
//! - reordenar mapea cada entrada a su ocurrencia y persiste 0..n-1;
//! - `track_count` cuenta ocurrencias, no pistas distintas;
//! - el import de archivo conserva las repeticiones.
//!
//! Todo corre contra el esquema real (`sqlx::migrate!`) en `:memory:` o en un
//! fichero temporal desechable; nunca contra la base personal.

use sqlx::SqlitePool;
use std::sync::Arc;
use syncify_tauri_lib::{
    commands::{
        add_to_playlist, remove_from_playlist, reorder_playlist_tracks, PlaylistTrackOccurrence,
        PlaylistTrackPosition,
    },
    enrichment_worker::EnrichmentWorkerState,
    services::ConcurrencyManager,
    worker::DownloadWorkerState,
    AppState,
};
use tauri::{Manager, State};

async fn migrated_pool() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    pool
}

async fn seed_account(pool: &SqlitePool) -> i64 {
    let (service_id,): (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = 'spotify'")
        .fetch_one(pool)
        .await
        .unwrap();
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active, credentials_json) \
         VALUES (?, 'Test User', 1, '{}') RETURNING id",
    )
    .bind(service_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_track(pool: &SqlitePool, title: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn seed_playlist(pool: &SqlitePool, account_id: i64, name: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(account_id)
    .bind(format!("pl_{}", name.to_lowercase().replace(' ', "_")))
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_occurrences(pool: &SqlitePool, playlist_id: i64, track_ids: &[i64]) {
    for (index, track_id) in track_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind(index as i64)
        .execute(pool)
        .await
        .unwrap();
    }
}

async fn occurrences(pool: &SqlitePool, playlist_id: i64) -> Vec<(i64, i64, i64)> {
    sqlx::query_as(
        "SELECT id, track_id, position FROM playlist_tracks \
         WHERE playlist_id = ? ORDER BY position ASC, id ASC",
    )
    .bind(playlist_id)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn track_count(pool: &SqlitePool, playlist_id: i64) -> i64 {
    sqlx::query_scalar("SELECT track_count FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn test_state(pool: SqlitePool) -> tauri::App<tauri::test::MockRuntime> {
    let app = tauri::test::mock_app();
    app.manage(AppState {
        db: pool,
        worker_state: DownloadWorkerState::new(2),
        enrichment_state: EnrichmentWorkerState::new(),
        concurrency_manager: Arc::new(ConcurrencyManager::new()),
        identity_duplicates_cache: Default::default(),
        storage_stats_cache: Default::default(),
        local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    });
    app
}

#[tokio::test]
async fn anadir_la_misma_pista_otra_vez_ya_crea_una_ocurrencia() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Repetidas").await;
    let track_a = seed_track(&pool, "Track A").await;

    let app = test_state(pool.clone());
    let state: State<'_, AppState> = app.state::<AppState>();

    add_to_playlist(state.clone(), playlist_id, vec![track_a])
        .await
        .expect("first add must succeed");
    add_to_playlist(state.clone(), playlist_id, vec![track_a])
        .await
        .expect("second add must succeed");

    let rows = occurrences(&pool, playlist_id).await;
    assert_eq!(
        rows.iter().map(|(_, track, _)| *track).collect::<Vec<_>>(),
        vec![track_a, track_a],
        "la segunda alta de la misma pista es una ocurrencia nueva"
    );
    assert_eq!(
        rows.iter().map(|(_, _, pos)| *pos).collect::<Vec<_>>(),
        vec![0, 1],
        "las posiciones siguen siendo contiguas"
    );
    assert_eq!(
        track_count(&pool, playlist_id).await,
        2,
        "track_count cuenta ocurrencias"
    );
}

/// #367: un import 0-based (Apple Music escribe el índice de la relación) deja
/// `0..n-1`; el alta debe conservar esa base y añadir al final.
#[tokio::test]
async fn el_alta_recompacta_una_playlist_importada_0_based() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Apple Music").await;
    let track_a = seed_track(&pool, "Imported A").await;
    let track_b = seed_track(&pool, "Imported B").await;
    let track_c = seed_track(&pool, "Imported C").await;
    let track_d = seed_track(&pool, "Added D").await;

    for (position, track_id) in [track_a, track_b, track_c].iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind(position as i64)
        .execute(&pool)
        .await
        .unwrap();
    }

    let app = test_state(pool.clone());
    let state: State<'_, AppState> = app.state::<AppState>();
    add_to_playlist(state, playlist_id, vec![track_d])
        .await
        .expect("el alta debe funcionar sobre una playlist 0-based");

    let rows = occurrences(&pool, playlist_id).await;
    assert_eq!(
        rows.iter()
            .map(|(_, track, position)| (*track, *position))
            .collect::<Vec<_>>(),
        vec![(track_a, 0), (track_b, 1), (track_c, 2), (track_d, 3)],
        "el alta conserva posiciones canónicas 0..n-1 y deja la nueva al final"
    );
    assert_eq!(track_count(&pool, playlist_id).await, 4);
}

/// #367: si una pista del lote no existe, la transacción entera se revierte:
/// no quedan ocurrencias parciales ni un `track_count` adelantado.
#[tokio::test]
async fn el_alta_es_rollback_si_falla_una_pista_del_lote() {
    let pool = migrated_pool().await;
    sqlx::query("PRAGMA foreign_keys = ON")
        .execute(&pool)
        .await
        .expect("FK activas para provocar el fallo de la segunda pista");
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Rollback").await;
    let track_a = seed_track(&pool, "Valid").await;

    let app = test_state(pool.clone());
    let state: State<'_, AppState> = app.state::<AppState>();
    let error = add_to_playlist(state, playlist_id, vec![track_a, 9_999_999])
        .await
        .expect_err("la pista inexistente debe abortar el alta");

    assert!(
        error.contains("Failed to add track"),
        "error inesperado: {error}"
    );
    assert!(
        occurrences(&pool, playlist_id).await.is_empty(),
        "la primera inserción del lote no puede sobrevivir al rollback"
    );
    assert_eq!(track_count(&pool, playlist_id).await, 0);
}

/// #367: quitar la ocurrencia clicada usa su `position`, no la de menor
/// posición de la misma pista. Antes, clicar A2 borraba A1.
#[tokio::test]
async fn quitar_la_ocurrencia_clicada_usa_su_posicion() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Clicada").await;
    let track_a = seed_track(&pool, "Track A").await;
    let track_b = seed_track(&pool, "Track B").await;
    seed_occurrences(&pool, playlist_id, &[track_a, track_b, track_a]).await;

    let app = test_state(pool.clone());
    let state: State<'_, AppState> = app.state::<AppState>();
    let removed = remove_from_playlist(
        state,
        playlist_id,
        vec![PlaylistTrackOccurrence {
            track_id: track_a,
            position: 2,
        }],
    )
    .await
    .expect("remove must succeed");

    let remaining = occurrences(&pool, playlist_id).await;
    assert_eq!(removed, 1);
    assert_eq!(
        remaining
            .iter()
            .map(|(_, track, pos)| (*track, *pos))
            .collect::<Vec<_>>(),
        vec![(track_a, 0), (track_b, 1)],
        "desaparece la ocurrencia de posición 2 y la de posición 0 sigue ahí"
    );
    assert_eq!(track_count(&pool, playlist_id).await, 2);
}

/// Aceptación #155: reordenar con repeticiones persiste el orden pedido y cada
/// entrada del payload mueve su ocurrencia, no cualquier repetición.
#[tokio::test]
async fn reordenar_con_repeticiones_persiste_el_orden_pedido() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Reordenar").await;
    let track_a = seed_track(&pool, "Track A").await;
    let track_b = seed_track(&pool, "Track B").await;
    // Orden actual: [A1, B, A2]. Destino: [B, A1, A2].
    seed_occurrences(&pool, playlist_id, &[track_a, track_b, track_a]).await;
    let before = occurrences(&pool, playlist_id).await;

    let app = test_state(pool.clone());
    let state: State<'_, AppState> = app.state::<AppState>();

    reorder_playlist_tracks(
        state,
        playlist_id,
        vec![
            syncify_tauri_lib::commands::PlaylistTrackPosition {
                track_id: track_b,
                new_position: 0,
            },
            syncify_tauri_lib::commands::PlaylistTrackPosition {
                track_id: track_a,
                new_position: 1,
            },
            syncify_tauri_lib::commands::PlaylistTrackPosition {
                track_id: track_a,
                new_position: 2,
            },
        ],
    )
    .await
    .expect("reorder must succeed");

    let rows = occurrences(&pool, playlist_id).await;
    assert_eq!(
        rows.iter().map(|(_, track, _)| *track).collect::<Vec<_>>(),
        vec![track_b, track_a, track_a],
        "el orden pedido [B, A, A] queda persistido"
    );
    assert_eq!(
        rows.iter().map(|(_, _, pos)| *pos).collect::<Vec<_>>(),
        vec![0, 1, 2],
        "posiciones contiguas 0..n-1"
    );
    assert_eq!(
        rows.iter().map(|(id, _, _)| *id).collect::<Vec<_>>(),
        vec![before[1].0, before[0].0, before[2].0],
        "cada entrada mueve su ocurrencia: B, luego A1 y A2 en su orden"
    );
    assert_eq!(track_count(&pool, playlist_id).await, 3);
}

/// #367: el contrato es el orden completo. Un payload parcial se rechaza en
/// vez de mandar las ocurrencias no mencionadas al final sin avisar.
#[tokio::test]
async fn el_reorden_parcial_se_rechaza_sin_tocar_la_playlist() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Parcial").await;
    let track_a = seed_track(&pool, "Track A").await;
    let track_b = seed_track(&pool, "Track B").await;
    let track_c = seed_track(&pool, "Track C").await;
    seed_occurrences(&pool, playlist_id, &[track_a, track_b, track_c]).await;
    let before = occurrences(&pool, playlist_id).await;

    let app = test_state(pool.clone());
    let state: State<'_, AppState> = app.state::<AppState>();
    let error = reorder_playlist_tracks(
        state,
        playlist_id,
        vec![PlaylistTrackPosition {
            track_id: track_c,
            new_position: 0,
        }],
    )
    .await
    .expect_err("un payload parcial no es un contrato válido");

    assert!(
        error.contains("exactly one entry per occurrence"),
        "error inesperado: {error}"
    );
    assert_eq!(
        occurrences(&pool, playlist_id).await,
        before,
        "el rechazo no puede dejar la playlist a medias"
    );
}

/// PL08 (#161): `new_position` es el destino 0..n-1, no una clave libre: duplicarla o
/// salirse del rango se rechaza antes de escribir.
#[tokio::test]
async fn el_reorden_rechaza_posiciones_duplicadas_o_fuera_de_rango() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Posiciones").await;
    let track_a = seed_track(&pool, "Track A").await;
    let track_b = seed_track(&pool, "Track B").await;
    seed_occurrences(&pool, playlist_id, &[track_a, track_b]).await;
    let before = occurrences(&pool, playlist_id).await;

    let app = test_state(pool.clone());
    let state: State<'_, AppState> = app.state::<AppState>();

    let duplicated = reorder_playlist_tracks(
        state.clone(),
        playlist_id,
        vec![
            PlaylistTrackPosition {
                track_id: track_a,
                new_position: 0,
            },
            PlaylistTrackPosition {
                track_id: track_b,
                new_position: 0,
            },
        ],
    )
    .await
    .expect_err("new_position duplicada debe rechazarse");
    assert!(
        duplicated.contains("duplicated"),
        "error inesperado: {duplicated}"
    );

    let out_of_range = reorder_playlist_tracks(
        state,
        playlist_id,
        vec![
            PlaylistTrackPosition {
                track_id: track_a,
                new_position: 0,
            },
            PlaylistTrackPosition {
                track_id: track_b,
                new_position: 2,
            },
        ],
    )
    .await
    .expect_err("new_position fuera de rango debe rechazarse");
    assert!(
        out_of_range.contains("out of range"),
        "error inesperado: {out_of_range}"
    );

    assert_eq!(
        occurrences(&pool, playlist_id).await,
        before,
        "ningún rechazo puede escribir posiciones"
    );
}

#[tokio::test]
async fn move_playlist_track_moves_down_and_up_preserving_duplicate_occurrences() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Single Move").await;
    let track_a = seed_track(&pool, "Track A").await;
    let track_b = seed_track(&pool, "Track B").await;
    let track_c = seed_track(&pool, "Track C").await;
    // Initial: [A1@0, B@1, C@2, A2@3]
    seed_occurrences(&pool, playlist_id, &[track_a, track_b, track_c, track_a]).await;
    let initial = occurrences(&pool, playlist_id).await;
    let (a1_id, b_id, c_id, a2_id) = (initial[0].0, initial[1].0, initial[2].0, initial[3].0);

    // Move A1 down from 0 -> 2: [B@0, C@1, A1@2, A2@3]
    syncify_tauri_lib::commands::move_playlist_track_core(&pool, playlist_id, 0, 2)
        .await
        .expect("move down must succeed");
    let after_down = occurrences(&pool, playlist_id).await;
    assert_eq!(
        after_down,
        vec![
            (b_id, track_b, 0),
            (c_id, track_c, 1),
            (a1_id, track_a, 2),
            (a2_id, track_a, 3),
        ],
        "moving down shifts intermediate rows up and preserves exact occurrence IDs"
    );

    // Move A2 up from 3 -> 1: [B@0, A2@1, C@2, A1@3]
    syncify_tauri_lib::commands::move_playlist_track_core(&pool, playlist_id, 3, 1)
        .await
        .expect("move up must succeed");
    let after_up = occurrences(&pool, playlist_id).await;
    assert_eq!(
        after_up,
        vec![
            (b_id, track_b, 0),
            (a2_id, track_a, 1),
            (c_id, track_c, 2),
            (a1_id, track_a, 3),
        ],
        "moving up shifts intermediate rows down and preserves exact occurrence IDs"
    );

    // No-op move (1 -> 1) succeeds and leaves rows unchanged.
    syncify_tauri_lib::commands::move_playlist_track_core(&pool, playlist_id, 1, 1)
        .await
        .expect("no-op move must succeed");
    assert_eq!(occurrences(&pool, playlist_id).await, after_up);
}

#[tokio::test]
async fn move_playlist_track_rejects_out_of_range_positions_without_mutating() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Bounds").await;
    let track_a = seed_track(&pool, "Track A").await;
    let track_b = seed_track(&pool, "Track B").await;
    seed_occurrences(&pool, playlist_id, &[track_a, track_b]).await;
    let before = occurrences(&pool, playlist_id).await;

    for (from_pos, to_pos) in [(-1, 0), (0, -1), (2, 0), (0, 2)] {
        syncify_tauri_lib::commands::move_playlist_track_core(&pool, playlist_id, from_pos, to_pos)
            .await
            .expect_err("out-of-range move must fail");
    }

    assert_eq!(
        occurrences(&pool, playlist_id).await,
        before,
        "rejected moves must leave playlist untouched"
    );
}

#[tokio::test]
async fn move_playlist_track_accepts_gapped_positions_and_closes_them() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Gaps").await;
    let track_a = seed_track(&pool, "Track A").await;
    let track_b = seed_track(&pool, "Track B").await;
    let track_c = seed_track(&pool, "Track C").await;
    let track_d = seed_track(&pool, "Track D").await;
    seed_occurrences(&pool, playlist_id, &[track_a, track_b, track_c, track_d]).await;
    let initial = occurrences(&pool, playlist_id).await;
    // Catalog repair deletes rows without recompacting: positions [0, 2, 3].
    sqlx::query("DELETE FROM playlist_tracks WHERE id = ?")
        .bind(initial[1].0)
        .execute(&pool)
        .await
        .unwrap();

    syncify_tauri_lib::commands::move_playlist_track_core(&pool, playlist_id, 3, 0)
        .await
        .expect("moving the last row of a gapped playlist must succeed");

    assert_eq!(
        occurrences(&pool, playlist_id).await,
        vec![
            (initial[3].0, track_d, 0),
            (initial[0].0, track_a, 1),
            (initial[2].0, track_c, 2),
        ]
    );
}

#[tokio::test]
async fn missing_download_ids_include_files_deleted_outside_the_app() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let playlist_id = seed_playlist(&pool, account_id, "Deleted files").await;
    let kept = seed_track(&pool, "Kept").await;
    let deleted = seed_track(&pool, "Deleted").await;
    seed_occurrences(&pool, playlist_id, &[kept, deleted]).await;

    let dir = tempfile::tempdir().unwrap();
    let kept_path = dir.path().join("kept.flac");
    std::fs::write(&kept_path, b"audio").unwrap();
    for (track_id, path) in [(kept, kept_path), (deleted, dir.path().join("gone.flac"))] {
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'FLAC')",
        )
        .bind(track_id)
        .bind(path.to_string_lossy().into_owned())
        .execute(&pool)
        .await
        .unwrap();
    }

    let missing = syncify_tauri_lib::commands::query_playlist_missing_download_track_ids_verified(
        &pool,
        playlist_id,
    )
    .await
    .unwrap();

    assert_eq!(missing, vec![deleted]);
}

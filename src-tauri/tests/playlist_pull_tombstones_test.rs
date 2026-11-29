//! PL08 (#161) — pull de playlists y tombstones (spec padre #152).
//!
//! El pull es la misma costura en el sync de cuenta y en el refresco manual:
//! `upsert_playlist_and_source` resuelve la identidad remota y
//! `finish_playlist_import` aplica el modo de conflicto, canoniza posiciones y
//! cierra la expansión. Estos tests fijan el contrato con fixtures:
//!
//! 1. Tras importar, las posiciones quedan 0..n-1, aunque el proveedor mande
//!    huecos o una base 1.
//! 2. Un tombstone gana: el pull no recrea la playlist, ni sus pistas, ni su
//!    fuente; la fila borrada conserva la identidad remota.
//! 3. Una fuente que el proveedor ya no lista deja la playlist huérfana: la
//!    playlist y sus pistas se conservan, la fuente se marca y no se reintenta
//!    el push; si el proveedor la vuelve a listar, la marca se retira.
//! 4. Los modos de conflicto de #76 se aplican en el pull.
//!
//! Todo contra el esquema real (`sqlx::migrate!`) en `:memory:`; sin red y sin
//! tocar la base personal.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::{
    delete_playlist_core, get_playlist_push_state_core, upsert_playlist_and_source,
};
use syncify_tauri_lib::services::playlist_canonical::{
    finish_playlist_import, mark_playlist_source_orphaned, read_playlist_track_ids,
    set_playlist_conflict_mode, PlaylistConflictMode, PlaylistConflictOutcome,
};

async fn migrated_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("migraciones reales aplicadas");
    pool
}

async fn seed_account(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active)
         SELECT id, 'PL08 Qobuz', 1 FROM services WHERE name = 'qobuz' RETURNING id",
    )
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada")
}

async fn seed_track(pool: &SqlitePool, title: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(pool)
        .await
        .expect("track sembrada")
}

async fn positions(pool: &SqlitePool, playlist_id: i64) -> Vec<i64> {
    sqlx::query_scalar(
        "SELECT position FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
    )
    .bind(playlist_id)
    .fetch_all(pool)
    .await
    .expect("posiciones leídas")
}

async fn membership(pool: &SqlitePool, playlist_id: i64) -> Vec<i64> {
    read_playlist_track_ids(pool, playlist_id)
        .await
        .expect("pertenencia leída")
}

async fn is_tombstoned(pool: &SqlitePool, playlist_id: i64) -> bool {
    sqlx::query_scalar::<_, Option<String>>("SELECT deleted_at FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .fetch_one(pool)
        .await
        .expect("tombstone leído")
        .is_some()
}

async fn source_count(pool: &SqlitePool, playlist_id: i64) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM playlist_sources WHERE playlist_id = ?")
        .bind(playlist_id)
        .fetch_one(pool)
        .await
        .expect("fuentes contadas")
}

async fn quarantined(pool: &SqlitePool, playlist_id: i64) -> i64 {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM sync_quarantine q
         JOIN playlist_sources ps ON ps.id = q.playlist_source_id
         WHERE ps.playlist_id = ?",
    )
    .bind(playlist_id)
    .fetch_one(pool)
    .await
    .expect("cuarentena contada")
}

/// Simula un brazo real del pull: upsert de la identidad remota, el proveedor
/// escribe sus posiciones (deliberadamente 1-based y con huecos), el importador
/// recompacta y el cierre aplica el modo de conflicto. Devuelve `None` cuando
/// la playlist tiene tombstone (el sync la salta).
async fn pull_like_sync(
    pool: &SqlitePool,
    account_id: i64,
    provider_playlist_id: &str,
    name: &str,
    provider_tracks: &[i64],
    provider_positions: &[i64],
) -> Option<i64> {
    let playlist_id = upsert_playlist_and_source(
        pool,
        account_id,
        provider_playlist_id,
        name,
        None,
        None,
        1,
        0,
        None,
        provider_tracks.len() as i32,
    )
    .await
    .expect("upsert del pull")?;

    let local_before = read_playlist_track_ids(pool, playlist_id)
        .await
        .expect("pertenencia previa");

    for (track_id, position) in provider_tracks.iter().zip(provider_positions) {
        sqlx::query(
            "INSERT OR IGNORE INTO playlist_tracks (playlist_id, track_id, position)
             VALUES (?, ?, ?)",
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind(position)
        .execute(pool)
        .await
        .expect("pista observada por el pull");
    }

    // El proveedor declara su total; el cierre solo decide si lo recorrido
    // cuadra con lo declarado.
    sqlx::query(
        "UPDATE playlist_sources SET reported_track_count = ?
         WHERE account_id = ? AND service_playlist_id = ?",
    )
    .bind(provider_tracks.len() as i64)
    .bind(account_id)
    .bind(provider_playlist_id)
    .execute(pool)
    .await
    .expect("total declarado");

    let _ = finish_playlist_import(
        pool,
        playlist_id,
        false,
        account_id,
        provider_playlist_id,
        provider_tracks,
        &local_before,
    )
    .await;

    Some(playlist_id)
}

#[tokio::test]
async fn el_pull_deja_posiciones_canonicas_desde_cero() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let tracks = [
        seed_track(&pool, "Pull A").await,
        seed_track(&pool, "Pull B").await,
        seed_track(&pool, "Pull C").await,
    ];

    // Base 1 y un hueco: la canonización del pull no depende del proveedor.
    let playlist_id = pull_like_sync(
        &pool,
        account_id,
        "pull-pos",
        "Pull posiciones",
        &tracks,
        &[1, 2, 10],
    )
    .await
    .expect("playlist importada");

    assert_eq!(
        positions(&pool, playlist_id).await,
        vec![0, 1, 2],
        "las posiciones canónicas son 0..n-1"
    );
    assert_eq!(
        membership(&pool, playlist_id).await,
        tracks.to_vec(),
        "el orden del proveedor se conserva"
    );
}

#[tokio::test]
async fn el_pull_no_recrea_una_playlist_importada_borrada() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let tracks = [
        seed_track(&pool, "Borrada A").await,
        seed_track(&pool, "Borrada B").await,
    ];
    let playlist_id = pull_like_sync(
        &pool,
        account_id,
        "pull-tombstone",
        "Borrada",
        &tracks,
        &[0, 1],
    )
    .await
    .expect("playlist importada");

    delete_playlist_core(&pool, playlist_id)
        .await
        .expect("borrado con tombstone");
    assert!(
        is_tombstoned(&pool, playlist_id).await,
        "una importada borrada deja tombstone"
    );
    assert_eq!(
        positions(&pool, playlist_id).await,
        Vec::<i64>::new(),
        "el contenido se va con la playlist"
    );

    // El siguiente sync reencuentra la MISMA identidad remota.
    let second = pull_like_sync(
        &pool,
        account_id,
        "pull-tombstone",
        "Borrada",
        &tracks,
        &[0, 1],
    )
    .await;
    assert_eq!(
        second, None,
        "el upsert del pull salta la playlist tombstoneada"
    );
    assert!(
        is_tombstoned(&pool, playlist_id).await,
        "el tombstone sigue ahí tras el sync"
    );
    assert_eq!(
        positions(&pool, playlist_id).await,
        Vec::<i64>::new(),
        "el sync no recrea las pistas de una playlist borrada"
    );

    // Defensa en profundidad: aunque una ruta llegue al cierre con el id
    // borrado, `finish_playlist_import` no escribe pertenencia ni expansión.
    let local_before = Vec::new();
    let closed = finish_playlist_import(
        &pool,
        playlist_id,
        false,
        account_id,
        "pull-tombstone",
        &tracks,
        &local_before,
    )
    .await;
    assert!(
        !closed,
        "el cierre de una playlist tombstoneada no certifica"
    );
    assert_eq!(
        positions(&pool, playlist_id).await,
        Vec::<i64>::new(),
        "el cierre tampoco resucita las pistas"
    );
    assert_eq!(
        source_count(&pool, playlist_id).await,
        1,
        "la identidad remota se conserva para que el sync no la recree"
    );
}

#[tokio::test]
async fn una_fuente_desaparecida_deja_la_playlist_huerfana_y_se_restaura() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let tracks = [
        seed_track(&pool, "Huérfana A").await,
        seed_track(&pool, "Huérfana B").await,
    ];
    let playlist_id = pull_like_sync(
        &pool,
        account_id,
        "pull-vanished",
        "Huérfana",
        &tracks,
        &[0, 1],
    )
    .await
    .expect("playlist importada");

    let marked = mark_playlist_source_orphaned(
        &pool,
        playlist_id,
        account_id,
        "qobuz no longer lists this playlist",
    )
    .await
    .expect("marca de huérfana");
    assert!(marked, "la fuente existe y se puede marcar");

    // La playlist y su contenido se conservan: no es un borrado.
    assert!(!is_tombstoned(&pool, playlist_id).await);
    assert_eq!(
        membership(&pool, playlist_id).await,
        tracks.to_vec(),
        "las pistas de una huérfana se conservan"
    );
    assert_eq!(
        quarantined(&pool, playlist_id).await,
        1,
        "la ausencia de la fuente queda marcada en cuarentena"
    );

    let state = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado de push");
    assert_eq!(state.sources.len(), 1);
    assert!(
        state.sources[0].orphaned,
        "la ficha ve la fuente como huérfana"
    );
    assert!(
        !state.sources[0].can_retry,
        "reintentar el push no resucita una fuente que ya no está"
    );

    // El proveedor vuelve a listar la playlist: el pull retira la marca.
    let again = pull_like_sync(
        &pool,
        account_id,
        "pull-vanished",
        "Huérfana",
        &tracks,
        &[1, 2],
    )
    .await
    .expect("la playlist sigue viva");
    assert_eq!(again, playlist_id);
    assert_eq!(
        quarantined(&pool, playlist_id).await,
        0,
        "la marca de ausencia se retira al reaparecer la fuente"
    );
    let restored = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado de push");
    assert!(
        !restored.sources[0].orphaned,
        "la ficha deja de verla huérfana"
    );
    assert_eq!(
        positions(&pool, playlist_id).await,
        vec![0, 1],
        "el pull restaurado vuelve a dejar 0..n-1"
    );
}

#[tokio::test]
async fn el_pull_respeta_los_modos_de_conflicto_de_76() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool).await;
    let local_tracks = [
        seed_track(&pool, "Local A").await,
        seed_track(&pool, "Local B").await,
    ];
    let provider_tracks = [
        seed_track(&pool, "Provider A").await,
        seed_track(&pool, "Provider B").await,
    ];
    let playlist_id = pull_like_sync(
        &pool,
        account_id,
        "pull-conflict",
        "Conflictos",
        &local_tracks,
        &[0, 1],
    )
    .await
    .expect("playlist importada");

    // Gana local: el pull observa pero no pisa la pertenencia local.
    set_playlist_conflict_mode(&pool, playlist_id, PlaylistConflictMode::LocalWins)
        .await
        .expect("modo local");
    let local_before = membership(&pool, playlist_id).await;
    let outcome =
        syncify_tauri_lib::services::playlist_canonical::apply_provider_playlist_membership_from_local_snapshot(
            &pool,
            playlist_id,
            account_id,
            "pull-conflict",
            &provider_tracks,
            &local_before,
            true,
        )
        .await
        .expect("aplicar conflicto");
    assert_eq!(outcome, PlaylistConflictOutcome::LocalKept);
    assert_eq!(
        membership(&pool, playlist_id).await,
        local_tracks.to_vec(),
        "gana local conserva la pertenencia local"
    );

    // Gana proveedor (default): el siguiente pull restaura la del origen.
    set_playlist_conflict_mode(&pool, playlist_id, PlaylistConflictMode::ProviderWins)
        .await
        .expect("modo proveedor");
    let local_before = membership(&pool, playlist_id).await;
    let outcome =
        syncify_tauri_lib::services::playlist_canonical::apply_provider_playlist_membership_from_local_snapshot(
            &pool,
            playlist_id,
            account_id,
            "pull-conflict",
            &provider_tracks,
            &local_before,
            true,
        )
        .await
        .expect("aplicar conflicto");
    assert_eq!(outcome, PlaylistConflictOutcome::Applied);
    assert_eq!(
        membership(&pool, playlist_id).await,
        provider_tracks.to_vec(),
        "gana proveedor restaura nombre y pertenencia del origen"
    );
}

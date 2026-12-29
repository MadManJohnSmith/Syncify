//! Contrato IPC de los cambios de playlists sin enviar (#422, #888).
//!
//! Cubre lo que consume la ficha: el estado visible con su último error, el
//! aviso de cambios sin enviar, `gana_proveedor` como solo lectura y las cuentas
//! a las que se puede enviar. Nada de aquí escribe en un servicio.

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::{
    get_playlist_detail_core, get_playlist_push_state_core, list_playlist_send_accounts_core,
    set_playlist_conflict_mode_core, set_playlist_push_mode_core,
    set_playlist_source_push_mode_core, update_playlist_core,
};
use syncify_tauri_lib::services::playlist_push::{mark_push_given_up, mark_push_succeeded};

async fn migrated_pool() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    pool
}

async fn seed_account(pool: &SqlitePool, service: &str, label: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         SELECT id, ?, ? FROM services WHERE name = ? RETURNING id",
    )
    .bind(label)
    .bind(format!("{label}@example.test"))
    .bind(service)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada")
}

async fn seed_remote_playlist(
    pool: &SqlitePool,
    account_id: i64,
    remote_id: &str,
    name: &str,
) -> i64 {
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name, track_count)
         VALUES (?, ?, ?, 0) RETURNING id",
    )
    .bind(account_id)
    .bind(remote_id)
    .bind(name)
    .fetch_one(pool)
    .await
    .expect("playlist remota sembrada");
    sqlx::query(
        "INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
         SELECT ?, ?, service_id, ? FROM accounts WHERE id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(remote_id)
    .bind(account_id)
    .execute(pool)
    .await
    .expect("fuente de playlist sembrada");
    playlist_id
}

async fn enable_push(pool: &SqlitePool, playlist_id: i64, account_id: i64) {
    set_playlist_conflict_mode_core(pool, playlist_id, "editable")
        .await
        .expect("modo editable");
    set_playlist_push_mode_core(pool, playlist_id, "push")
        .await
        .expect("push de playlist");
    set_playlist_source_push_mode_core(pool, playlist_id, account_id, "push")
        .await
        .expect("push de la fuente");
}

#[tokio::test]
async fn provider_wins_is_read_only_and_refuses_to_enable_push() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "tidal", "Push UI Tidal").await;
    let playlist_id = seed_remote_playlist(&pool, account_id, "provider-wins", "Remota").await;

    let state = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado");
    assert!(state.read_only, "gana_proveedor se muestra solo lectura");

    let playlist = set_playlist_push_mode_core(&pool, playlist_id, "push").await;
    assert!(playlist.is_err(), "el push de la playlist se rechaza");
    let source = set_playlist_source_push_mode_core(&pool, playlist_id, account_id, "push").await;
    assert!(source.is_err(), "el push de la fuente se rechaza");

    set_playlist_conflict_mode_core(&pool, playlist_id, "gana_local")
        .await
        .expect("modo local permite escribir");
    let editable = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado tras el modo local");
    assert!(!editable.read_only);
    set_playlist_push_mode_core(&pool, playlist_id, "push")
        .await
        .expect("con gana_local sí se activa");
}

#[tokio::test]
async fn saving_only_marks_unsent_changes_and_a_failure_shows_its_cause() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "qobuz", "Push UI Qobuz").await;
    let playlist_id = seed_remote_playlist(&pool, account_id, "unsent", "Remota").await;
    enable_push(&pool, playlist_id, account_id).await;

    update_playlist_core(&pool, playlist_id, Some("Otra".into()), None, None)
        .await
        .expect("renombrar");
    let state = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado");
    assert_eq!(state.sources[0].status, "pending");
    assert!(state.sources[0].linked);

    mark_push_given_up(&pool, playlist_id, account_id, "Qobuz respondió 503")
        .await
        .expect("fallo registrado");
    let failed = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado con error");
    assert_eq!(failed.sources[0].status, "error");
    assert_eq!(
        failed.sources[0].last_error.as_deref(),
        Some("Qobuz respondió 503")
    );
}

/// La fecha que la migración 0123 siembra al importar no es un envío: ni la
/// ficha ni la lista de cuentas la enseñan hasta que se envía de verdad.
#[tokio::test]
async fn the_import_date_is_never_reported_as_the_last_send() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "tidal", "Importada").await;
    let playlist_id = seed_remote_playlist(&pool, account_id, "imported", "Remota").await;
    sqlx::query("UPDATE accounts SET credentials_json = '{\"access_token\":\"x\"}' WHERE id = ?")
        .bind(account_id)
        .execute(&pool)
        .await
        .expect("credencial");
    let reported = || async {
        let state = get_playlist_push_state_core(&pool, playlist_id)
            .await
            .expect("estado");
        let accounts = list_playlist_send_accounts_core(&pool, playlist_id)
            .await
            .expect("cuentas");
        assert_eq!(accounts[0].last_sent_at, state.sources[0].last_synced_at);
        state.sources[0].last_synced_at.clone()
    };
    let seeded: Option<String> =
        sqlx::query_scalar("SELECT last_synced_at FROM playlist_push_state WHERE playlist_id = ?")
            .bind(playlist_id)
            .fetch_one(&pool)
            .await
            .expect("fila sembrada");
    assert!(seeded.is_some(), "la importación siembra su fecha");
    assert_eq!(reported().await, None);

    // Un primer envío que falla deja el enlace, pero sigue sin haber envío.
    sqlx::query(
        "INSERT INTO playlist_sends
             (playlist_id, account_id, remote_playlist_id, remote_name, created_at)
         VALUES (?, ?, 'imported', 'Remota', '2099-01-01 00:00:00')",
    )
    .bind(playlist_id)
    .bind(account_id)
    .execute(&pool)
    .await
    .expect("enlace");
    mark_push_given_up(&pool, playlist_id, account_id, "503")
        .await
        .expect("fallo");
    assert_eq!(reported().await, None);

    // Enviada; apagar el aviso conserva la fecha.
    let sent = Some("2099-01-01 00:01:00");
    mark_push_succeeded(&pool, playlist_id, account_id, sent)
        .await
        .expect("envío");
    assert_eq!(reported().await.as_deref(), sent);
    set_playlist_push_mode_core(&pool, playlist_id, "off")
        .await
        .expect("aviso apagado");
    assert_eq!(reported().await.as_deref(), sent);
}

/// Una copia enviada a otra cuenta aparece en la ficha sin ser fuente.
#[tokio::test]
async fn a_sent_copy_is_listed_without_turning_the_playlist_remote() {
    let pool = migrated_pool().await;
    let account_id = seed_account(&pool, "tidal", "Destino").await;
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, local_uuid, name) VALUES (NULL, 'u', 'Local')
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .expect("playlist local");
    sqlx::query(
        "INSERT INTO playlist_sends (playlist_id, account_id, remote_playlist_id, remote_name)
         VALUES (?, ?, 'copy', 'Local')",
    )
    .bind(playlist_id)
    .bind(account_id)
    .execute(&pool)
    .await
    .expect("copia");

    let state = get_playlist_push_state_core(&pool, playlist_id)
        .await
        .expect("estado");
    assert!(!state.is_remote);
    assert_eq!(state.sources.len(), 1);
    assert!(!state.sources[0].linked);
}

/// Spotify solo se ofrece si concedió escribir playlists; las sesiones de antes
/// de pedir ese permiso no guardan el scope y tienen que reconectarse.
#[tokio::test]
async fn spotify_needs_the_playlist_permission_and_the_reason_is_shown() {
    let pool = migrated_pool().await;
    let old = seed_account(&pool, "spotify", "Antigua").await;
    let granted = seed_account(&pool, "spotify", "Con permiso").await;
    let broken = seed_account(&pool, "qobuz", "Caducada").await;
    let signed_out = seed_account(&pool, "tidal", "Sin sesión").await;
    for (account, credentials, invalid) in [
        (old, r#"{"access_token":"x"}"#, false),
        (
            granted,
            r#"{"access_token":"x","scope":"playlist-modify-public playlist-modify-private"}"#,
            false,
        ),
        (broken, r#"{"user_auth_token":"x"}"#, true),
    ] {
        sqlx::query(
            "UPDATE accounts SET credentials_json = ?, credentials_invalid = ? WHERE id = ?",
        )
        .bind(credentials)
        .bind(invalid)
        .bind(account)
        .execute(&pool)
        .await
        .expect("credencial");
    }

    let accounts = list_playlist_send_accounts_core(&pool, 1)
        .await
        .expect("cuentas");
    let reason = |id: i64| {
        accounts
            .iter()
            .find(|account| account.account_id == id)
            .map(|account| account.blocked_reason.clone())
    };
    assert!(reason(old).unwrap().unwrap().contains("permission"));
    assert_eq!(reason(granted), Some(None));
    assert!(reason(broken).unwrap().unwrap().contains("Reconnect"));
    assert_eq!(reason(signed_out), None, "sin sesión no se ofrece");
}

/// «Incomplete (N of M)» solo cuando la importación no llegó al total que
/// declara el servicio: una edición local también apaga `expansion_complete`.
#[tokio::test]
async fn only_a_partly_read_import_reports_the_providers_total() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "spotify", "Principal").await;
    let set = |playlist: i64, read: &'static str, complete: bool| {
        let pool = pool.clone();
        async move {
            sqlx::query("UPDATE playlists SET track_count = 2 WHERE id = ?")
                .bind(playlist)
                .execute(&pool)
                .await
                .expect("recuento");
            sqlx::query(
                "UPDATE playlist_sources
                 SET reported_track_count = 3, provider_track_ids = ?, expansion_complete = ?
                 WHERE playlist_id = ?",
            )
            .bind(read)
            .bind(complete)
            .bind(playlist)
            .execute(&pool)
            .await
            .expect("fuente");
            get_playlist_detail_core(&pool, playlist)
                .await
                .expect("detalle")
                .expect("existe")
                .playlist
                .provider_track_total
        }
    };
    let partial = seed_remote_playlist(&pool, account, "r1", "A medias").await;
    let edited = seed_remote_playlist(&pool, account, "r2", "Editada aquí").await;
    let complete = seed_remote_playlist(&pool, account, "r3", "Completa").await;

    assert_eq!(set(partial, r#"["a","b"]"#, false).await, Some(3));
    assert_eq!(set(edited, r#"["a","b","c"]"#, false).await, None);
    assert_eq!(set(complete, r#"["a","b","c"]"#, true).await, None);
}

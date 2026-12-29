//! IPC de los cambios de playlists sin enviar (#422, #888).
//!
//! Expone a la ficha a qué cuentas está enlazada o enviada una playlist, si
//! tiene cambios que esa cuenta aún no tiene y cómo acabó el último envío.
//! Ninguna llamada de aquí escribe en un servicio: los interruptores solo
//! deciden si Syncify avisa de los cambios sin enviar, y enviar es de
//! `commands::playlist_send`, con vista previa y confirmación.
//!
//! `gana_proveedor` es solo lectura: la ficha lo dice con `read_only` y los
//! setters rechazan activar el aviso en ese modo.

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

use crate::services::playlist_canonical::PlaylistConflictMode;
use crate::services::playlist_push::{is_orphan_error, PushMode, PushStatus, ORPHAN_ERROR_PREFIX};

/// Cuándo se envió de verdad a la cuenta `st`, o NULL. La migración 0123 siembra
/// `last_synced_at` con la fecha de importación de la fuente, que no es un envío:
/// solo vale con un envío terminado o apuntado antes en `playlist_sends`.
pub(crate) const LAST_SENT_AT_SQL: &str = "CASE WHEN st.status = 'synced' OR EXISTS (
        SELECT 1 FROM playlist_sends ps
        WHERE ps.playlist_id = st.playlist_id AND ps.account_id = st.account_id
          AND ps.created_at <= st.last_synced_at)
    THEN st.last_synced_at END";

/// Error del último envío tal como se enseña: sin el prefijo interno que marca
/// una playlist que ya no existe en el servicio (eso lo dice `orphaned`).
pub(crate) fn visible_push_error(error: &str) -> String {
    error
        .strip_prefix(ORPHAN_ERROR_PREFIX)
        .unwrap_or(error)
        .to_string()
}

/// Estado visible de una cuenta a la que la playlist está enlazada o enviada.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistPushSourceState {
    pub account_id: i64,
    pub service_name: String,
    pub account_label: String,
    /// Falso en una copia enviada a otra cuenta: no es fuente de la playlist, el
    /// sync no la lee y no tiene interruptor propio.
    pub linked: bool,
    pub push_mode: String,
    pub status: String,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
    /// El servicio ya no tiene la playlist; enviarla crea una nueva.
    pub orphaned: bool,
}

/// Ficha de push de una playlist para la UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistPushState {
    pub playlist_id: i64,
    pub playlist_mode: String,
    pub conflict_mode: String,
    /// La playlist tiene al menos una fuente remota.
    pub is_remote: bool,
    /// `gana_proveedor`: la ficha no ofrece control y explica por qué.
    pub read_only: bool,
    pub sources: Vec<PlaylistPushSourceState>,
}

#[derive(Debug, FromRow)]
struct PushSourceRow {
    account_id: i64,
    service_name: String,
    account_label: Option<String>,
    linked: bool,
    push_mode: String,
    status: Option<String>,
    last_synced_at: Option<String>,
    last_error: Option<String>,
}

fn parse_push_mode(raw: &str) -> Result<PushMode, String> {
    PushMode::parse(raw).ok_or_else(|| format!("Unknown playlist push mode '{raw}'"))
}

fn read_only_for(conflict_mode: &str) -> bool {
    conflict_mode == PlaylistConflictMode::ProviderWins.as_str()
}

async fn load_playlist_modes(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<(String, String), String> {
    sqlx::query_as::<_, (String, String)>(
        "SELECT push_mode, conflict_mode FROM playlists
         WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(playlist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read playlist push modes: {e}"))?
    .ok_or_else(|| format!("Playlist {playlist_id} not found"))
}

/// Modo y estado de la playlist y de cada cuenta donde está. Una playlist local
/// que no se ha enviado no tiene ninguna: `is_remote` es falso.
pub async fn get_playlist_push_state_core(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<PlaylistPushState, String> {
    let (playlist_mode, conflict_mode) = load_playlist_modes(db, playlist_id).await?;

    let rows: Vec<PushSourceRow> = sqlx::query_as(&format!(
        "SELECT target.account_id,
                s.name AS service_name,
                -- Nunca se expone el email de la cuenta (ADR-0007 decisión 7):
                -- sin nombre visible, la cuenta se etiqueta por su id.
                COALESCE(NULLIF(TRIM(a.display_name), ''), 'Account ' || a.id) AS account_label,
                target.linked,
                target.push_mode,
                st.status,
                {LAST_SENT_AT_SQL} AS last_synced_at,
                st.last_error
         FROM (SELECT account_id, 1 AS linked, push_mode
               FROM playlist_sources WHERE playlist_id = ?1
               UNION ALL
               SELECT account_id, 0, 'off'
               FROM playlist_sends
               WHERE playlist_id = ?1
                 AND account_id NOT IN (
                     SELECT account_id FROM playlist_sources WHERE playlist_id = ?1)
              ) AS target
         JOIN accounts a ON a.id = target.account_id
         JOIN services s ON s.id = a.service_id
         LEFT JOIN playlist_push_state st
                ON st.playlist_id = ?1 AND st.account_id = target.account_id
         ORDER BY target.linked DESC, s.name ASC, target.account_id ASC"
    ))
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read playlist push state: {e}"))?;

    let sources: Vec<PlaylistPushSourceState> = rows
        .into_iter()
        .map(|row| {
            let status = row
                .status
                .unwrap_or_else(|| PushStatus::Idle.as_str().to_string());
            let orphaned = is_orphan_error(row.last_error.as_deref());
            PlaylistPushSourceState {
                account_id: row.account_id,
                service_name: row.service_name,
                account_label: row.account_label.unwrap_or_default(),
                push_mode: row.push_mode,
                linked: row.linked,
                orphaned,
                status,
                last_synced_at: row.last_synced_at,
                last_error: row.last_error.as_deref().map(visible_push_error),
            }
        })
        .collect();

    let is_remote = sources.iter().any(|source| source.linked);
    Ok(PlaylistPushState {
        playlist_id,
        read_only: is_remote && read_only_for(&conflict_mode),
        playlist_mode,
        conflict_mode,
        is_remote,
        sources,
    })
}

/// Persiste el opt-in de la playlist. En `gana_proveedor` no se puede activar:
/// el modo de conflicto no permite escribir en el proveedor.
pub async fn set_playlist_push_mode_core(
    db: &SqlitePool,
    playlist_id: i64,
    mode: &str,
) -> Result<PlaylistPushState, String> {
    let parsed = parse_push_mode(mode)?;
    let (_, conflict_mode) = load_playlist_modes(db, playlist_id).await?;
    if parsed.is_push() && read_only_for(&conflict_mode) {
        return Err(
            "Provider wins is read-only: change Conflict mode to Editable or Local wins first"
                .to_string(),
        );
    }

    let updated =
        crate::services::playlist_push::set_playlist_push_mode(db, playlist_id, parsed).await?;
    if !updated {
        return Err(format!("Playlist {playlist_id} not found"));
    }
    get_playlist_push_state_core(db, playlist_id).await
}

/// Persiste el opt-in de una fuente (playlist, cuenta). El push efectivo sigue
/// exigiendo los dos niveles; activar la fuente con la playlist apagada no
/// empuja nada.
pub async fn set_playlist_source_push_mode_core(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    mode: &str,
) -> Result<PlaylistPushState, String> {
    let parsed = parse_push_mode(mode)?;
    let (_, conflict_mode) = load_playlist_modes(db, playlist_id).await?;
    if parsed.is_push() && read_only_for(&conflict_mode) {
        return Err(
            "Provider wins is read-only: change Conflict mode to Editable or Local wins first"
                .to_string(),
        );
    }

    let remote_id: Option<String> = sqlx::query_scalar(
        "SELECT service_playlist_id FROM playlist_sources
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read playlist push source: {e}"))?;
    let Some(remote_id) = remote_id else {
        return Err(format!(
            "Playlist {playlist_id} has no source in account {account_id}"
        ));
    };
    if parsed.is_push() && crate::services::tidal_mix::mix_id_of(&remote_id).is_some() {
        return Err("Tidal mixes are read-only, so changes cannot be sent back.".to_string());
    }

    let updated =
        crate::services::playlist_push::set_source_push_mode(db, playlist_id, account_id, parsed)
            .await?;
    if !updated {
        return Err(format!(
            "Playlist {playlist_id} has no source in account {account_id}"
        ));
    }
    get_playlist_push_state_core(db, playlist_id).await
}

/// Estado de push de la ficha: modos, estado visible y última sincronización.
#[tauri::command]
pub async fn get_playlist_push_state(
    state: tauri::State<'_, crate::AppState>,
    playlist_id: i64,
) -> Result<PlaylistPushState, String> {
    get_playlist_push_state_core(&state.db, playlist_id).await
}

/// Activa o desactiva el push de la playlist (`off` o `push`).
#[tauri::command]
pub async fn set_playlist_push_mode(
    state: tauri::State<'_, crate::AppState>,
    playlist_id: i64,
    mode: String,
) -> Result<PlaylistPushState, String> {
    set_playlist_push_mode_core(&state.db, playlist_id, &mode).await
}

/// Activa o desactiva el push de una fuente concreta de la playlist.
#[tauri::command]
pub async fn set_playlist_source_push_mode(
    state: tauri::State<'_, crate::AppState>,
    playlist_id: i64,
    account_id: i64,
    mode: String,
) -> Result<PlaylistPushState, String> {
    set_playlist_source_push_mode_core(&state.db, playlist_id, account_id, &mode).await
}

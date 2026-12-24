//! IPC del push opt-in de playlists (#422), sobre el servicio de #420/#421.
//!
//! La persistencia, la cola y el ejecutor viven en
//! `services::playlist_push` y `sync::playlist_write`; este módulo solo expone
//! a la ficha el modo vigente de la playlist y de cada fuente, el estado
//! visible (`pending`, `in_progress`, `error`, `synced`) y el reintento manual.
//!
//! `gana_proveedor` es solo lectura: la ficha lo dice con `read_only` y los
//! setters rechazan activar el push en ese modo. Ninguna llamada de aquí
//! empuja por sí misma: activar solo persiste el opt-in y el guardado local
//! encola; reintentar vuelve a poner el trabajo pendiente al frente.

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

use crate::services::playlist_canonical::PlaylistConflictMode;
use crate::services::playlist_push::{is_orphan_error, PushMode, PushStatus};

/// Estado visible de una fuente remota de la playlist.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaylistPushSourceState {
    pub account_id: i64,
    pub service_name: String,
    pub account_label: String,
    pub push_mode: String,
    pub status: String,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
    pub attempts: i64,
    pub next_attempt_at: Option<String>,
    /// El proveedor ya no tiene la playlist: reintentar no la resucita.
    pub orphaned: bool,
    pub can_retry: bool,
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
    push_mode: String,
    status: Option<String>,
    last_synced_at: Option<String>,
    last_error: Option<String>,
    attempts: Option<i64>,
    next_attempt_at: Option<String>,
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

/// Modo y estado de la playlist y de cada una de sus fuentes. Una playlist
/// local no tiene fuentes: `is_remote` es falso y la ficha no ofrece push.
pub async fn get_playlist_push_state_core(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<PlaylistPushState, String> {
    let (playlist_mode, conflict_mode) = load_playlist_modes(db, playlist_id).await?;

    let rows: Vec<PushSourceRow> = sqlx::query_as(
        "SELECT ps.account_id,
                s.name AS service_name,
                -- Nunca se expone el email de la cuenta (ADR-0007 decisión 7):
                -- sin nombre visible, la cuenta se etiqueta por su id.
                COALESCE(NULLIF(TRIM(a.display_name), ''), 'Account ' || a.id) AS account_label,
                ps.push_mode,
                st.status,
                st.last_synced_at,
                st.last_error,
                q.attempts,
                q.next_attempt_at
         FROM playlist_sources ps
         JOIN accounts a ON a.id = ps.account_id
         JOIN services s ON s.id = ps.service_id
         LEFT JOIN playlist_push_state st
                ON st.playlist_id = ps.playlist_id AND st.account_id = ps.account_id
         LEFT JOIN playlist_push_queue q
                ON q.playlist_id = ps.playlist_id AND q.account_id = ps.account_id
         WHERE ps.playlist_id = ?
         ORDER BY s.name ASC, ps.account_id ASC",
    )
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
                can_retry: status == PushStatus::Error.as_str() && !orphaned,
                orphaned,
                status,
                last_synced_at: row.last_synced_at,
                last_error: row.last_error,
                attempts: row.attempts.unwrap_or(0),
                next_attempt_at: row.next_attempt_at,
            }
        })
        .collect();

    let is_remote = !sources.is_empty();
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
            "el modo de conflicto «gana el proveedor» es de solo lectura; cambia el modo de \
             conflicto antes de activar el push"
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
            "el modo de conflicto «gana el proveedor» es de solo lectura; cambia el modo de \
             conflicto antes de activar el push"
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
            "la playlist {playlist_id} no tiene fuente en la cuenta {account_id}"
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
            "la playlist {playlist_id} no tiene fuente en la cuenta {account_id}"
        ));
    }
    get_playlist_push_state_core(db, playlist_id).await
}

/// Reintento manual: vuelve a encolar el trabajo con el backoff reseteado y lo
/// deja `pending` para que el gateway lo reclame. Rechaza lo que no es
/// empujable (falta un opt-in, modo de conflicto de solo lectura u huérfana).
pub async fn retry_playlist_push_core(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<PlaylistPushState, String> {
    crate::services::playlist_push::retry_push(db, playlist_id, account_id).await?;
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

/// Reintenta el push fallido de una fuente desde la ficha.
#[tauri::command]
pub async fn retry_playlist_push(
    state: tauri::State<'_, crate::AppState>,
    playlist_id: i64,
    account_id: i64,
) -> Result<PlaylistPushState, String> {
    retry_playlist_push_core(&state.db, playlist_id, account_id).await
}

//! IPC del envío confirmado de playlists (#888), sobre `sync::playlist_send`.
//!
//! El plan de la vista previa se queda aquí, no en la UI: confirmar manda solo
//! su `preview_id`. Así la única forma de escribir en una cuenta es confirmar
//! una vista previa vigente, y una confirmación sirve una sola vez.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use sqlx::{FromRow, SqlitePool};
use tauri::Emitter;

use super::account_refresh::{
    now_epoch_secs, refresh_account_credential, ProductionRefreshTransport, RefreshOutcome,
};
use super::migration::DestinationClients;
use super::playlist_push::LAST_SENT_AT_SQL;
use crate::services::spotify_can_write_playlists;
use crate::sync::playlist_send::{
    execute_playlist_send, prepare_playlist_send as prepare_plan, MatchedBy, PlaylistSendPlan,
    PlaylistSendProvider, PlaylistSendResult, SendDestination, SendTrack, TrackMatch,
};
use crate::sync::playlist_write::{
    PlaylistReader, PlaylistWriteCapabilities, PlaylistWriteError, PlaylistWriteProvider,
    QobuzPlaylistWriter, RemotePlaylist, SpotifyPlaylistWriter, TidalPlaylistWriter,
};
use crate::AppState;

/// Servicios que admiten recibir una playlist.
pub const SEND_SERVICES: [&str; 3] = ["qobuz", "spotify", "tidal"];

/// Una vista previa más vieja que esto se vuelve a pedir: la playlist del
/// servicio pudo cambiar mientras tanto.
const PREVIEW_TTL: Duration = Duration::from_secs(30 * 60);

/// Pistas que se listan en la vista previa; el total va aparte.
const LISTED_TRACKS: usize = 500;

const SPOTIFY_PERMISSION: &str =
    "Spotify hasn't given Syncify permission to edit playlists. Reconnect this account in \
     Accounts to grant it.";
const RECONNECT: &str = "Reconnect this account in Accounts before sending playlists to it.";

/// Cuenta que puede recibir la playlist y cómo quedó el último envío.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaylistSendAccount {
    pub account_id: i64,
    pub service_name: String,
    pub account_label: String,
    /// Por qué no se puede enviar a esta cuenta; vacío si se puede.
    pub blocked_reason: Option<String>,
    pub status: String,
    pub last_sent_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreviewTrack {
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub matched_by: Option<MatchedBy>,
    /// Solo si la búsqueda falló; vacío es «no está en el catálogo».
    pub error: Option<String>,
}

/// Lo que la UI enseña antes de pedir la confirmación.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaylistSendPreview {
    pub preview_id: String,
    pub playlist_id: i64,
    pub playlist_name: String,
    pub account_id: i64,
    pub service_name: String,
    pub account_label: String,
    /// La playlist no existe en la cuenta y se creará, privada.
    pub creates_playlist: bool,
    /// La copia de un envío anterior ya no existe en el servicio.
    pub replaces_missing: bool,
    /// Nombre actual en el servicio, si ya existe.
    pub remote_name: Option<String>,
    pub renames_playlist: bool,
    pub name_stays: bool,
    pub same_name_exists: bool,
    pub total_tracks: usize,
    pub already_there: usize,
    pub to_add_count: usize,
    pub to_add: Vec<PreviewTrack>,
    /// Emparejadas por título y artista, no por la misma grabación.
    pub approximate_count: usize,
    pub unmatched_count: usize,
    pub unmatched: Vec<PreviewTrack>,
    pub only_on_service: usize,
    pub removed_on_service: usize,
    pub has_changes: bool,
}

struct StoredPreview {
    id: String,
    plan: PlaylistSendPlan,
    created: Instant,
}

/// Solo vive la última vista previa: preparar otra descarta la anterior.
static PREVIEW: Mutex<Option<StoredPreview>> = Mutex::new(None);
/// Sube al preparar o cancelar; una búsqueda con un número viejo se detiene.
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// Dos envíos a la vez podrían crear la misma playlist dos veces.
static SENDING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn store_preview(plan: PlaylistSendPlan) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    *PREVIEW.lock().unwrap_or_else(|e| e.into_inner()) = Some(StoredPreview {
        id: id.clone(),
        plan,
        created: Instant::now(),
    });
    id
}

/// Entrega el plan y lo retira: una vista previa se confirma una vez.
fn take_preview(preview_id: &str) -> Result<PlaylistSendPlan, String> {
    let mut stored = PREVIEW.lock().unwrap_or_else(|e| e.into_inner());
    match stored.take() {
        Some(preview) if preview.id == preview_id && preview.created.elapsed() < PREVIEW_TTL => {
            Ok(preview.plan)
        }
        Some(preview) if preview.id != preview_id => {
            *stored = Some(preview);
            Err(STALE_PREVIEW.to_string())
        }
        _ => Err(STALE_PREVIEW.to_string()),
    }
}

const STALE_PREVIEW: &str =
    "This preview is no longer current. Nothing was sent: review the playlist again.";

fn preview_from(plan: &PlaylistSendPlan, preview_id: String) -> PlaylistSendPreview {
    let listed = |track: &SendTrack, matched_by, error| PreviewTrack {
        track_id: track.track_id,
        title: track.title.clone(),
        artist: track.artist.clone(),
        matched_by,
        error,
    };
    let (creates_playlist, replaces_missing, remote_name) = match &plan.destination {
        SendDestination::Create { replaces_missing } => (true, *replaces_missing, None),
        SendDestination::Existing { name, .. } => (false, false, Some(name.clone())),
    };
    PlaylistSendPreview {
        preview_id,
        playlist_id: plan.playlist_id,
        playlist_name: plan.name.clone(),
        account_id: plan.account_id,
        service_name: plan.service_name.clone(),
        account_label: plan.account_label.clone(),
        creates_playlist,
        replaces_missing,
        remote_name,
        renames_playlist: plan.rename,
        name_stays: plan.name_stays,
        same_name_exists: plan.same_name_exists,
        total_tracks: plan.local_track_ids.len(),
        already_there: plan.already_there,
        to_add_count: plan.to_add.len(),
        to_add: plan
            .to_add
            .iter()
            .take(LISTED_TRACKS)
            .map(|item| listed(&item.track, Some(item.found.matched_by), None))
            .collect(),
        approximate_count: plan
            .to_add
            .iter()
            .filter(|item| item.found.matched_by == MatchedBy::Metadata)
            .count(),
        unmatched_count: plan.unmatched.len(),
        unmatched: plan
            .unmatched
            .iter()
            .take(LISTED_TRACKS)
            .map(|item| listed(&item.track, None, item.error.clone()))
            .collect(),
        only_on_service: plan.only_on_service,
        removed_on_service: plan.removed_on_service,
        has_changes: plan.has_changes(),
    }
}

#[derive(Debug, FromRow)]
struct SendAccountRow {
    account_id: i64,
    service_name: String,
    account_label: String,
    credentials_json: String,
    credentials_invalid: bool,
    status: Option<String>,
    last_sent_at: Option<String>,
    last_error: Option<String>,
}

/// Cuentas de Qobuz, Spotify y Tidal con sesión guardada.
pub async fn list_playlist_send_accounts_core(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<Vec<PlaylistSendAccount>, String> {
    let rows: Vec<SendAccountRow> = sqlx::query_as(&format!(
        "SELECT a.id AS account_id, s.name AS service_name,
                COALESCE(NULLIF(TRIM(a.display_name), ''), 'Account ' || a.id) AS account_label,
                a.credentials_json,
                COALESCE(a.credentials_invalid, 0) AS credentials_invalid,
                st.status, {LAST_SENT_AT_SQL} AS last_sent_at, st.last_error
         FROM accounts a
         JOIN services s ON s.id = a.service_id
         LEFT JOIN playlist_push_state st ON st.playlist_id = ? AND st.account_id = a.id
         WHERE s.name IN ('qobuz', 'spotify', 'tidal')
           AND a.credentials_json IS NOT NULL AND TRIM(a.credentials_json) != ''
         ORDER BY s.name, a.id"
    ))
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to list the accounts: {e}"))?;

    Ok(rows
        .into_iter()
        .map(|row| PlaylistSendAccount {
            blocked_reason: if row.credentials_invalid {
                Some(RECONNECT.to_string())
            } else if row.service_name == "spotify"
                && !spotify_can_write_playlists(&decode_credentials(&row.credentials_json))
            {
                Some(SPOTIFY_PERMISSION.to_string())
            } else {
                None
            },
            account_id: row.account_id,
            service_name: row.service_name,
            account_label: row.account_label,
            status: row.status.unwrap_or_else(|| "idle".to_string()),
            last_sent_at: row.last_sent_at,
            last_error: row
                .last_error
                .map(|error| super::playlist_push::visible_push_error(&error)),
        })
        .collect())
}

fn decode_credentials(stored: &str) -> serde_json::Value {
    let plain = crate::crypto::decrypt(stored).unwrap_or_else(|_| stored.to_string());
    serde_json::from_str(&plain).unwrap_or(serde_json::Value::Null)
}

/// Clientes de la cuenta de destino detrás de los contratos del envío.
struct AccountPlaylistProvider {
    clients: DestinationClients,
    service: &'static str,
}

impl AccountPlaylistProvider {
    /// Refresca la credencial si va a caducar y arma el cliente de la cuenta.
    async fn connect(db: &SqlitePool, account_id: i64) -> Result<Self, String> {
        let account = list_playlist_send_accounts_core(db, 0)
            .await?
            .into_iter()
            .find(|account| account.account_id == account_id)
            .ok_or("This account can't receive playlists. Connect it in Accounts.")?;
        if let Some(reason) = account.blocked_reason {
            return Err(reason);
        }
        let service = SEND_SERVICES
            .into_iter()
            .find(|service| *service == account.service_name)
            .ok_or("This service can't receive playlists.")?;
        match refresh_account_credential(
            db,
            service,
            account_id,
            &ProductionRefreshTransport::default(),
            now_epoch_secs(),
        )
        .await?
        {
            RefreshOutcome::Refreshed | RefreshOutcome::NotNeeded => {}
            RefreshOutcome::RetryLater => {
                return Err(format!(
                    "Couldn't renew the {service} session right now. Check your connection and \
                     try again."
                ))
            }
            RefreshOutcome::MarkedForReauth | RefreshOutcome::NeedsReauth => {
                return Err(RECONNECT.to_string())
            }
        }
        let clients = DestinationClients::for_destination(db, service, Some(account_id)).await;
        if clients.qobuz.is_none() && clients.spotify.is_none() && clients.tidal.is_none() {
            return Err(RECONNECT.to_string());
        }
        Ok(Self { clients, service })
    }

    fn unavailable(&self) -> PlaylistWriteError {
        PlaylistWriteError::validation(
            self.service,
            crate::sync::playlist_write::PlaylistWriteOperation::Read,
            "the account has no session",
        )
    }
}

impl PlaylistWriteProvider for AccountPlaylistProvider {
    fn service_name(&self) -> &'static str {
        self.service
    }

    fn capabilities(&self) -> PlaylistWriteCapabilities {
        match self.service {
            "spotify" => SpotifyPlaylistWriter::CAPABILITIES,
            "tidal" => TidalPlaylistWriter::CAPABILITIES,
            _ => QobuzPlaylistWriter::CAPABILITIES,
        }
    }

    async fn create_playlist(
        &self,
        name: String,
        description: String,
    ) -> Result<String, PlaylistWriteError> {
        if let Some(client) = &self.clients.qobuz {
            QobuzPlaylistWriter::new(client)
                .create_playlist(name, description)
                .await
        } else if let Some(client) = &self.clients.spotify {
            SpotifyPlaylistWriter::new(client)
                .create_playlist(name, description)
                .await
        } else if let Some(client) = &self.clients.tidal {
            TidalPlaylistWriter::new(client)
                .create_playlist(name, description)
                .await
        } else {
            Err(self.unavailable())
        }
    }

    async fn add_tracks(
        &self,
        playlist_id: String,
        track_ids: Vec<String>,
    ) -> Result<(), PlaylistWriteError> {
        if let Some(client) = &self.clients.qobuz {
            QobuzPlaylistWriter::new(client)
                .add_tracks(playlist_id, track_ids)
                .await
        } else if let Some(client) = &self.clients.spotify {
            SpotifyPlaylistWriter::new(client)
                .add_tracks(playlist_id, track_ids)
                .await
        } else if let Some(client) = &self.clients.tidal {
            TidalPlaylistWriter::new(client)
                .add_tracks(playlist_id, track_ids)
                .await
        } else {
            Err(self.unavailable())
        }
    }

    async fn update_playlist(
        &self,
        playlist_id: String,
        name: Option<String>,
        description: Option<String>,
    ) -> Result<(), PlaylistWriteError> {
        match &self.clients.spotify {
            Some(client) => {
                SpotifyPlaylistWriter::new(client)
                    .update_playlist(playlist_id, name, description)
                    .await
            }
            None => Err(self.unavailable()),
        }
    }
}

impl PlaylistReader for AccountPlaylistProvider {
    async fn read_playlist(
        &self,
        playlist_id: String,
    ) -> Result<RemotePlaylist, PlaylistWriteError> {
        if let Some(client) = &self.clients.qobuz {
            QobuzPlaylistWriter::new(client)
                .read_playlist(playlist_id)
                .await
        } else if let Some(client) = &self.clients.spotify {
            SpotifyPlaylistWriter::new(client)
                .read_playlist(playlist_id)
                .await
        } else if let Some(client) = &self.clients.tidal {
            TidalPlaylistWriter::new(client)
                .read_playlist(playlist_id)
                .await
        } else {
            Err(self.unavailable())
        }
    }
}

impl PlaylistSendProvider for AccountPlaylistProvider {
    async fn find_track(&self, track: SendTrack) -> Result<Option<TrackMatch>, String> {
        let (_, method, id, error) = self
            .clients
            .search_match(track.isrc.as_deref(), &track.title, &track.artist)
            .await
            .into_tuple();
        if let Some(error) = error {
            return Err(error);
        }
        Ok(id.map(|service_track_id| TrackMatch {
            service_track_id,
            matched_by: if method == "isrc" {
                MatchedBy::Isrc
            } else {
                MatchedBy::Metadata
            },
        }))
    }
}

/// Cuentas a las que se puede enviar esta playlist.
#[tauri::command]
pub async fn list_playlist_send_accounts(
    state: tauri::State<'_, AppState>,
    playlist_id: i64,
) -> Result<Vec<PlaylistSendAccount>, String> {
    list_playlist_send_accounts_core(&state.db, playlist_id).await
}

/// Núcleo de la vista previa sin ventana ni cancelación.
pub async fn preview_playlist_send_core(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<PlaylistSendPreview, String> {
    let provider = AccountPlaylistProvider::connect(db, account_id).await?;
    let plan = prepare_plan(db, &provider, playlist_id, account_id, |_, _| {}, || false).await?;
    Ok(preview_from(&plan, String::new()))
}

/// Núcleo del envío real sin ventana: vista previa y envío seguidos.
pub async fn send_playlist_core(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<PlaylistSendResult, String> {
    let provider = AccountPlaylistProvider::connect(db, account_id).await?;
    let plan = prepare_plan(db, &provider, playlist_id, account_id, |_, _| {}, || false).await?;
    execute_playlist_send(db, &provider, &plan).await
}

/// Vista previa de un envío. No escribe nada en la cuenta.
#[tauri::command]
pub async fn preview_playlist_send(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    playlist_id: i64,
    account_id: i64,
) -> Result<PlaylistSendPreview, String> {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let provider = AccountPlaylistProvider::connect(&state.db, account_id).await?;
    let plan = prepare_plan(
        &state.db,
        &provider,
        playlist_id,
        account_id,
        |done, total| {
            let _ = app.emit(
                "playlist-send-progress",
                serde_json::json!({
                    "playlist_id": playlist_id,
                    "account_id": account_id,
                    "done": done,
                    "total": total,
                }),
            );
        },
        || GENERATION.load(Ordering::SeqCst) != generation,
    )
    .await?;
    if GENERATION.load(Ordering::SeqCst) != generation {
        return Err("The preview was cancelled.".to_string());
    }
    let preview_id = store_preview(plan.clone());
    Ok(preview_from(&plan, preview_id))
}

/// Detiene la búsqueda en curso y descarta la vista previa guardada.
#[tauri::command]
pub async fn cancel_playlist_send_preview() -> Result<(), String> {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    *PREVIEW.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

/// Envía exactamente lo que enseñó la vista previa `preview_id`.
#[tauri::command]
pub async fn confirm_playlist_send(
    state: tauri::State<'_, AppState>,
    preview_id: String,
) -> Result<PlaylistSendResult, String> {
    let _sending = SENDING.lock().await;
    let plan = take_preview(&preview_id)?;
    let provider = AccountPlaylistProvider::connect(&state.db, plan.account_id).await?;
    let result = execute_playlist_send(&state.db, &provider, &plan).await?;
    tracing::info!(
        playlist_id = result.playlist_id,
        account_id = result.account_id,
        service = %result.service_name,
        created = result.created,
        added = result.added,
        requested = result.requested,
        failed = result.error.is_some(),
        "playlist send finished"
    );
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una vista previa se confirma una vez, y una vieja no vale. Un solo test:
    /// el almacén es global del proceso.
    #[test]
    fn a_preview_is_confirmed_once_and_only_while_it_is_the_latest() {
        let plan = || crate::sync::playlist_send::empty_plan_for_test(7, 9);
        let first = store_preview(plan());
        let second = store_preview(plan());

        assert!(
            take_preview(&first).is_err(),
            "otra vista previa la sustituyó"
        );
        let taken = take_preview(&second).expect("la vigente se confirma");
        assert_eq!((taken.playlist_id, taken.account_id), (7, 9));
        assert!(take_preview(&second).is_err(), "no se confirma dos veces");
    }
}

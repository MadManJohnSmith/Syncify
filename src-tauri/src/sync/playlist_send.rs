//! Envío confirmado de una playlist a una cuenta (#888).
//!
//! Regla del dueño (2026-12-23): nada se escribe en una cuenta sin vista previa
//! y confirmación, y nada se envía solo. Por eso el envío son dos pasos:
//!
//! 1. [`prepare_playlist_send`] lee la playlist que haya en el servicio, busca
//!    cada pista que falta y devuelve un [`PlaylistSendPlan`]. No escribe nada en
//!    el servicio; en la base, como mucho, retira un aviso que ya no es cierto.
//! 2. [`execute_playlist_send`] ejecuta exactamente ese plan. Si la playlist
//!    cambió desde la vista previa, se niega.
//!
//! El envío crea y añade. Nunca quita pistas ni reordena en el servicio: ningún
//! cliente de este árbol sabe hacerlo, y la vista previa lo dice con cifras.
//!
//! ## A qué playlist remota va
//!
//! En este orden: la copia de un envío anterior (`playlist_sends`), la fuente
//! enlazada de la propia playlist (`playlist_sources`) y la fuente de otra
//! playlist del mismo grupo canónico, que es la misma lista vista desde otra
//! cuenta. Si ninguna existe ya en el servicio, se crea una.
//!
//! Una playlist local queda además enlazada en `playlist_sources` (ADR-0012,
//! decisión 7), con `gana_local`: el sync no debe cambiar la original por la
//! copia. Una importada de otro servicio solo se apunta en `playlist_sends`: su
//! fuente sigue siendo la de origen.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::time::Duration;

use futures::StreamExt;
use serde::Serialize;
use sqlx::SqlitePool;

use crate::services::playlist_canonical::PlaylistConflictMode;
use crate::services::playlist_push::{
    enqueue_after_local_save, get_push_state, mark_push_given_up, mark_push_orphaned,
    mark_push_succeeded, PushStatus,
};
use crate::sync::playlist_write::{
    PlaylistReader, PlaylistWriteError, PlaylistWriteErrorKind, PlaylistWriteGateway,
    PlaylistWriteOperation, PlaylistWriteOutcome, PlaylistWriteRequest, RemotePlaylist,
};

/// Pistas por petición; el máximo que admite Spotify.
pub const SEND_CHUNK: usize = 100;

/// Búsquedas simultáneas en el catálogo del destino.
const LOOKUP_CONCURRENCY: usize = 4;

/// Límites de lectura. No todos los clientes HTTP ponen uno, y una lectura
/// colgada dejaría el envío sin terminar y los demás esperando.
const READ_DEADLINE: Duration = Duration::from_secs(120);
const LOOKUP_DEADLINE: Duration = Duration::from_secs(60);

/// Una pista local con lo que hace falta para encontrarla en otro catálogo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendTrack {
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub isrc: Option<String>,
}

/// Cómo se supo qué pista del servicio corresponde a la local.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchedBy {
    /// La biblioteca ya conocía el id en ese servicio.
    Library,
    /// Mismo ISRC en el catálogo: la misma grabación.
    Isrc,
    /// Título y artista: puede ser otra edición, y la vista previa lo marca.
    Metadata,
}

/// Resultado de buscar una pista en el catálogo del destino.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackMatch {
    pub service_track_id: String,
    pub matched_by: MatchedBy,
}

/// Servicio al que se puede enviar: escribe, lee la playlist y busca pistas.
pub trait PlaylistSendProvider: PlaylistReader {
    /// `Ok(None)` es «no está en el catálogo»; `Err` es «no se pudo buscar».
    fn find_track(
        &self,
        track: SendTrack,
    ) -> impl Future<Output = Result<Option<TrackMatch>, String>> + Send;
}

/// Pista que se añadirá, con su id en el servicio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendItem {
    pub track: SendTrack,
    pub found: TrackMatch,
}

/// Pista que se queda fuera. `error` vacío es «no está en el catálogo».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmatchedTrack {
    pub track: SendTrack,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendDestination {
    /// Se creará. `replaces_missing` cuando la copia anterior ya no existe.
    Create { replaces_missing: bool },
    /// Ya existe: solo se añade lo que falta.
    Existing { remote_id: String, name: String },
}

/// Lo que un envío va a hacer, decidido por completo antes de confirmarlo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistSendPlan {
    pub playlist_id: i64,
    pub account_id: i64,
    pub service_name: String,
    pub account_label: String,
    pub name: String,
    pub description: String,
    pub destination: SendDestination,
    /// Pertenencia local al preparar el plan, para negarse si cambió después.
    pub local_track_ids: Vec<i64>,
    pub already_there: usize,
    pub to_add: Vec<SendItem>,
    pub unmatched: Vec<UnmatchedTrack>,
    /// Pistas que solo están en el servicio. No se tocan.
    pub only_on_service: usize,
    /// Pistas que el usuario quitó en el servicio después del último sync; con
    /// `editable` no se vuelven a añadir.
    pub removed_on_service: usize,
    /// El nombre local cambió y el servicio admite cambiarlo.
    pub rename: bool,
    /// El nombre local cambió, pero el servicio no deja cambiarlo desde aquí.
    pub name_stays: bool,
    /// Otra playlist de esa cuenta, sin relación con esta, se llama igual.
    pub same_name_exists: bool,
    service_id: i64,
    is_local: bool,
    conflict_mode: PlaylistConflictMode,
    /// Último nombre que las dos partes compartieron. Si el usuario cambia el de
    /// su servicio, añadir pistas no lo pisa ni lo toma por un cambio de aquí.
    shared_name: String,
    /// Ids del servicio que ocupan las pistas que ya estaban.
    there_ids: Vec<String>,
    /// Ids del servicio que ya se conocen para las pistas de la playlist.
    known_ids: BTreeMap<i64, String>,
}

impl PlaylistSendPlan {
    pub fn has_changes(&self) -> bool {
        !self.to_add.is_empty() || self.rename
    }
}

/// Desenlace de un envío. Un fallo a medias conserva lo que sí llegó.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlaylistSendResult {
    pub playlist_id: i64,
    pub account_id: i64,
    pub service_name: String,
    pub account_label: String,
    pub created: bool,
    pub renamed: bool,
    pub added: usize,
    pub requested: usize,
    pub not_found: usize,
    /// Total que el servicio informa después de escribir, si se pudo leer.
    pub remote_total: Option<usize>,
    /// Total esperado; si no coincide, el servicio omitió pistas.
    pub expected_total: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
struct LocalPlaylist {
    name: String,
    description: String,
    is_local: bool,
    conflict_mode: PlaylistConflictMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkKind {
    Sent,
    Source,
    Sibling,
}

#[derive(Debug, Clone)]
struct RemoteLink {
    kind: LinkKind,
    remote_id: String,
    /// Último nombre que Syncify vio o puso en el servicio.
    last_name: Option<String>,
}

/// Prepara un envío. `on_progress(hechas, total)` acompaña a las búsquedas en el
/// catálogo; `cancelled` las corta cuando el usuario cierra la vista previa.
pub async fn prepare_playlist_send<P: PlaylistSendProvider>(
    db: &SqlitePool,
    provider: &P,
    playlist_id: i64,
    account_id: i64,
    on_progress: impl Fn(usize, usize),
    cancelled: impl Fn() -> bool,
) -> Result<PlaylistSendPlan, String> {
    let playlist = load_local_playlist(db, playlist_id).await?;
    let (service_id, service_name, account_label) = load_account(db, account_id).await?;
    if service_name != provider.service_name() {
        return Err(format!(
            "Account {account_id} belongs to {service_name}, not to {}",
            provider.service_name()
        ));
    }
    let tracks = load_tracks(db, playlist_id).await?;
    if tracks.is_empty() {
        return Err("This playlist is empty. Add tracks before sending it.".to_string());
    }

    let links = load_links(db, playlist_id, account_id).await?;
    if playlist.conflict_mode == PlaylistConflictMode::ProviderWins
        && !playlist.is_local
        && links.iter().any(|link| link.kind == LinkKind::Source)
    {
        return Err(format!(
            "This playlist follows {service_name}: every sync replaces it with the {service_name} \
             version, so there is nothing of yours to send. Change Conflict mode to Editable or \
             Local wins to send your changes."
        ));
    }

    let (remote, link) = read_first_existing(provider, &links).await?;
    if remote.as_ref().is_some_and(|remote| !remote.editable) {
        return Err(format!(
            "This playlist belongs to someone else on {service_name}, so Syncify can't add tracks to it."
        ));
    }

    let mut known = load_sent_ids(db, playlist_id, account_id).await?;
    let library_ids = load_library_ids(db, service_id, &tracks).await?;

    // Qué está ya en el servicio: cada ocurrencia local consume una remota.
    let mut remaining: HashMap<String, usize> = HashMap::new();
    for id in remote.iter().flat_map(|remote| &remote.track_ids) {
        *remaining.entry(id.clone()).or_default() += 1;
    }
    let mut already_there = Vec::new();
    let mut there_ids = Vec::new();
    let mut pending = Vec::new();
    for track in &tracks {
        let found = known
            .get(&track.track_id)
            .into_iter()
            .chain(library_ids.get(&track.track_id).into_iter().flatten())
            .find(|id| remaining.get(*id).is_some_and(|count| *count > 0))
            .cloned();
        match found {
            Some(id) => {
                if let Some(count) = remaining.get_mut(&id) {
                    *count -= 1;
                }
                already_there.push(track.track_id);
                there_ids.push(id.clone());
                known.insert(track.track_id, id);
            }
            None => pending.push(track.clone()),
        }
    }

    // Con `editable`, lo que el servicio tenía en el último sync y ya no tiene
    // lo quitó el usuario allí: no se le devuelve.
    let mut removed_on_service = 0;
    if playlist.conflict_mode == PlaylistConflictMode::Editable
        && link
            .as_ref()
            .is_some_and(|link| link.kind == LinkKind::Source)
    {
        let mut baseline = load_baseline_counts(db, playlist_id, account_id).await?;
        for track_id in &already_there {
            if let Some(count) = baseline.get_mut(track_id) {
                *count = count.saturating_sub(1);
            }
        }
        pending.retain(|track| match baseline.get_mut(&track.track_id) {
            Some(count) if *count > 0 => {
                *count -= 1;
                removed_on_service += 1;
                false
            }
            _ => true,
        });
    }

    let found = look_up_tracks(
        provider,
        &pending,
        &known,
        &library_ids,
        on_progress,
        cancelled,
    )
    .await?;
    let mut to_add = Vec::new();
    let mut unmatched = Vec::new();
    for track in pending {
        match &found[&track.track_id] {
            Ok(Some(found)) => {
                let id = &found.service_track_id;
                known.insert(track.track_id, id.clone());
                // La búsqueda puede dar con una que ya está en el servicio.
                match remaining.get_mut(id) {
                    Some(count) if *count > 0 => {
                        *count -= 1;
                        already_there.push(track.track_id);
                        there_ids.push(id.clone());
                    }
                    _ => to_add.push(SendItem {
                        track,
                        found: found.clone(),
                    }),
                }
            }
            Ok(None) => unmatched.push(UnmatchedTrack { track, error: None }),
            // Un rechazo de cuenta no dice nada de la canción.
            Err(error) if crate::services::session_verdict::stopped_service(error).is_some() => {
                return Err(error.clone());
            }
            Err(error) => unmatched.push(UnmatchedTrack {
                track,
                error: Some(error.clone()),
            }),
        }
    }

    // El nombre viaja solo si lo cambió el usuario en Syncify.
    let name_changed = match (&remote, &link) {
        (Some(remote), Some(link)) => {
            remote.name != playlist.name && link.last_name.as_deref() != Some(&playlist.name)
        }
        _ => false,
    };
    let shared_name = match (&remote, &link) {
        (Some(remote), Some(link)) if remote.name != playlist.name => link
            .last_name
            .clone()
            .unwrap_or_else(|| remote.name.clone()),
        _ => playlist.name.clone(),
    };
    let can_rename = provider
        .capabilities()
        .supports(PlaylistWriteOperation::Update);
    let same_name_exists = remote.is_none()
        && same_name_in_account(db, playlist_id, account_id, &playlist.name).await?;

    let plan = PlaylistSendPlan {
        playlist_id,
        account_id,
        service_name,
        account_label,
        name: playlist.name,
        description: playlist.description,
        destination: match (remote, link) {
            (Some(remote), Some(link)) => SendDestination::Existing {
                remote_id: link.remote_id,
                name: remote.name,
            },
            _ => SendDestination::Create {
                replaces_missing: !links.is_empty(),
            },
        },
        local_track_ids: tracks.iter().map(|track| track.track_id).collect(),
        already_there: already_there.len(),
        to_add,
        unmatched,
        only_on_service: remaining.values().sum(),
        removed_on_service,
        rename: name_changed && can_rename,
        name_stays: name_changed && !can_rename,
        same_name_exists,
        service_id,
        is_local: playlist.is_local,
        conflict_mode: playlist.conflict_mode,
        shared_name,
        there_ids,
        known_ids: known,
    };
    settle_if_complete(db, &plan).await?;
    Ok(plan)
}

/// La lectura demuestra que no falta nada por enviar: retira un aviso viejo, por
/// ejemplo el de un envío que el servicio guardó pero cuya respuesta se perdió.
async fn settle_if_complete(db: &SqlitePool, plan: &PlaylistSendPlan) -> Result<(), String> {
    let complete = !plan.has_changes()
        && plan.unmatched.is_empty()
        && matches!(plan.destination, SendDestination::Existing { .. });
    let stale = get_push_state(db, plan.playlist_id, plan.account_id)
        .await?
        .is_some_and(|state| {
            matches!(state.status_kind(), PushStatus::Error | PushStatus::Pending)
        });
    if complete && stale {
        mark_synced(db, plan).await?;
    }
    Ok(())
}

/// Ejecuta un plan ya confirmado. Los fallos del servicio vuelven dentro del
/// resultado, con lo que alcanzó a escribirse; `Err` es que no se escribió nada.
pub async fn execute_playlist_send<P: PlaylistSendProvider>(
    db: &SqlitePool,
    provider: &P,
    plan: &PlaylistSendPlan,
) -> Result<PlaylistSendResult, String> {
    ensure_unchanged(db, plan).await?;
    if load_local_playlist(db, plan.playlist_id)
        .await?
        .conflict_mode
        != plan.conflict_mode
    {
        return Err(
            "The playlist's conflict mode changed after the preview. Nothing was sent: review it \
             again."
                .to_string(),
        );
    }
    if !plan.has_changes() {
        return Err("There is nothing to send.".to_string());
    }

    let gateway = PlaylistWriteGateway::new(provider);
    let mut result = PlaylistSendResult {
        playlist_id: plan.playlist_id,
        account_id: plan.account_id,
        service_name: plan.service_name.clone(),
        account_label: plan.account_label.clone(),
        created: false,
        renamed: false,
        added: 0,
        requested: plan.to_add.len(),
        not_found: plan.unmatched.len(),
        remote_total: None,
        expected_total: plan.already_there + plan.only_on_service,
        error: None,
    };

    let remote_id = match &plan.destination {
        SendDestination::Existing { remote_id, .. } => {
            save_link(db, plan, remote_id).await?;
            remote_id.clone()
        }
        SendDestination::Create { .. } => {
            let request = PlaylistWriteRequest::Create {
                name: plan.name.clone(),
                description: plan.description.clone(),
            };
            let remote_id = match gateway.execute(request).await {
                Ok(PlaylistWriteOutcome::Created { playlist_id }) => playlist_id,
                Ok(other) => return Err(format!("Unexpected result creating playlist: {other:?}")),
                Err(error) => {
                    let message = if error.kind == PlaylistWriteErrorKind::Timeout {
                        format!(
                            "{error}. {} may have created the playlist anyway. Check your account \
                             before sending again, or you could end up with two.",
                            plan.service_name
                        )
                    } else {
                        describe_write_error(&error)
                    };
                    record_failure(db, plan, &message, false).await;
                    result.error = Some(message);
                    return Ok(result);
                }
            };
            result.created = true;
            // Enlazar antes de añadir: si el añadido falla, el siguiente envío
            // tiene que encontrar esta playlist en vez de crear otra.
            if let Err(error) = save_link(db, plan, &remote_id).await {
                let message = format!(
                    "The empty playlist was created on {}, but Syncify couldn't save its link, so \
                     no tracks were added. Delete that copy before sending again. {error}",
                    plan.service_name
                );
                record_failure(db, plan, &message, false).await;
                result.error = Some(message);
                return Ok(result);
            }
            remote_id
        }
    };

    let baseline = load_baseline_json(db, plan.playlist_id, plan.account_id)
        .await
        .unwrap_or_default();
    match write_changes(&gateway, plan, &remote_id, &mut result).await {
        Ok(()) => {
            if let Err(error) = record_success(db, plan).await {
                result.error = Some(bookkeeping_error(&error));
            }
        }
        Err(error) => {
            let message = describe_write_error(&error);
            let gone =
                error.kind == PlaylistWriteErrorKind::NotFound && !plan.is_local && !result.created;
            record_failure(db, plan, &message, gone).await;
            result.error = Some(message);
        }
    }

    // Leer lo que quedó: un servicio puede aceptar la petición y omitir pistas.
    // Solo lo que se ve en él cuenta como visto en el último sync; si no se pudo
    // leer, el siguiente sync lo comprueba.
    match read_playlist(provider, remote_id.clone()).await {
        Ok(remote) => {
            let arrived = arrived_tracks(plan, &remote);
            if result.error.is_some() {
                result.added = arrived.len();
            }
            result.remote_total = Some(remote.track_ids.len());
            let mut saved = append_to_baseline(db, plan, &remote_id, baseline, &arrived).await;
            if saved.is_ok() && result.error.is_none() && arrived.len() < plan.to_add.len() {
                saved = mark_unsent(db, plan).await;
            }
            if let Err(error) = saved {
                result.error.get_or_insert(bookkeeping_error(&error));
            }
        }
        Err(error) => tracing::warn!(
            playlist_id = plan.playlist_id,
            %error,
            "playlist sent, but it could not be read back"
        ),
    }
    Ok(result)
}

/// Añade las pistas y, si toca, cambia el nombre. La descripción no viaja: la
/// vista previa no la enseña.
async fn write_changes<P: PlaylistSendProvider>(
    gateway: &PlaylistWriteGateway<'_, P>,
    plan: &PlaylistSendPlan,
    remote_id: &str,
    result: &mut PlaylistSendResult,
) -> Result<(), PlaylistWriteError> {
    for chunk in plan.to_add.chunks(SEND_CHUNK) {
        gateway
            .execute(PlaylistWriteRequest::AddTracks {
                playlist_id: remote_id.to_string(),
                track_ids: chunk
                    .iter()
                    .map(|item| item.found.service_track_id.clone())
                    .collect(),
            })
            .await?;
        result.added += chunk.len();
        result.expected_total += chunk.len();
    }
    if plan.rename {
        gateway
            .execute(PlaylistWriteRequest::Update {
                playlist_id: remote_id.to_string(),
                name: Some(plan.name.clone()),
                description: None,
            })
            .await?;
        result.renamed = true;
    }
    Ok(())
}

/// Pistas locales enviadas que el servicio tiene de verdad.
fn arrived_tracks(plan: &PlaylistSendPlan, remote: &RemotePlaylist) -> Vec<i64> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for id in &remote.track_ids {
        *counts.entry(id).or_default() += 1;
    }
    for id in &plan.there_ids {
        if let Some(count) = counts.get_mut(id.as_str()) {
            *count = count.saturating_sub(1);
        }
    }
    plan.to_add
        .iter()
        .filter(
            |item| match counts.get_mut(item.found.service_track_id.as_str()) {
                Some(count) if *count > 0 => {
                    *count -= 1;
                    true
                }
                _ => false,
            },
        )
        .map(|item| item.track.track_id)
        .collect()
}

fn bookkeeping_error(error: &str) -> String {
    format!("The service saved the changes, but Syncify couldn't record it. {error}")
}

async fn record_success(db: &SqlitePool, plan: &PlaylistSendPlan) -> Result<(), String> {
    if plan.rename {
        save_remote_name(db, plan).await?;
    }
    mark_synced(db, plan).await
}

/// Marca la cuenta al día con lo que decía el plan.
async fn mark_synced(db: &SqlitePool, plan: &PlaylistSendPlan) -> Result<(), String> {
    mark_push_succeeded(db, plan.playlist_id, plan.account_id, None).await?;
    // Un cambio guardado mientras tanto no iba en el plan. Se mira después de
    // marcar: uno posterior a esta lectura ya encuentra la marca y la quita.
    if ensure_unchanged(db, plan).await.is_err() {
        enqueue_after_local_save(db, plan.playlist_id, None).await?;
    }
    Ok(())
}

/// El resultado ya lleva el error; si además no se puede guardar, queda en el log.
async fn record_failure(db: &SqlitePool, plan: &PlaylistSendPlan, message: &str, gone: bool) {
    let saved = if gone {
        mark_push_orphaned(db, plan.playlist_id, plan.account_id, message).await
    } else {
        mark_push_given_up(db, plan.playlist_id, plan.account_id, message).await
    };
    if let Err(error) = saved {
        tracing::warn!(playlist_id = plan.playlist_id, %error, "could not record the failed send");
    }
}

/// Error completo para el usuario, con lo que puede hacer cuando se sabe.
pub fn describe_write_error(error: &PlaylistWriteError) -> String {
    let hint = match error.kind {
        PlaylistWriteErrorKind::Unauthorized => {
            " Reconnect this account in Accounts and try again."
        }
        PlaylistWriteErrorKind::Forbidden => {
            " The service refused the change. Reconnect this account in Accounts so it can grant \
             permission to edit playlists."
        }
        PlaylistWriteErrorKind::RateLimited => " The service asked to slow down. Try again later.",
        PlaylistWriteErrorKind::Timeout => {
            " The service may have saved part of it. Review the playlist again before sending: \
             the preview reads what is there and only adds what is missing."
        }
        _ => "",
    };
    format!("{error}.{hint}")
}

// ---------------------------------------------------------------------------
// Lectura del servicio y del catálogo
// ---------------------------------------------------------------------------

async fn read_playlist<P: PlaylistSendProvider>(
    provider: &P,
    remote_id: String,
) -> Result<RemotePlaylist, PlaylistWriteError> {
    tokio::time::timeout(READ_DEADLINE, provider.read_playlist(remote_id))
        .await
        .unwrap_or_else(|_| {
            Err(PlaylistWriteError::new(
                provider.service_name(),
                PlaylistWriteOperation::Read,
                PlaylistWriteErrorKind::Timeout,
                "the service took too long to answer",
            ))
        })
}

/// Primera playlist enlazada que sigue existiendo en el servicio.
async fn read_first_existing<P: PlaylistSendProvider>(
    provider: &P,
    links: &[RemoteLink],
) -> Result<(Option<RemotePlaylist>, Option<RemoteLink>), String> {
    for link in links {
        match read_playlist(provider, link.remote_id.clone()).await {
            Ok(remote) => return Ok((Some(remote), Some(link.clone()))),
            Err(error) if error.kind == PlaylistWriteErrorKind::NotFound => continue,
            Err(error) => return Err(describe_write_error(&error)),
        }
    }
    Ok((None, None))
}

/// Id en el servicio de cada pista pendiente, sin repetir búsquedas.
async fn look_up_tracks<P: PlaylistSendProvider>(
    provider: &P,
    pending: &[SendTrack],
    known: &BTreeMap<i64, String>,
    library_ids: &HashMap<i64, Vec<String>>,
    on_progress: impl Fn(usize, usize),
    cancelled: impl Fn() -> bool,
) -> Result<HashMap<i64, Result<Option<TrackMatch>, String>>, String> {
    let mut found = HashMap::new();
    let mut searches = Vec::new();
    for track in pending {
        if found.contains_key(&track.track_id) {
            continue;
        }
        let id = known
            .get(&track.track_id)
            .or_else(|| library_ids.get(&track.track_id).and_then(|ids| ids.first()));
        match id {
            Some(id) => {
                found.insert(
                    track.track_id,
                    Ok(Some(TrackMatch {
                        service_track_id: id.clone(),
                        matched_by: MatchedBy::Library,
                    })),
                );
            }
            None => {
                // Ocupa su sitio para que una repetición no se busque dos veces.
                found.insert(track.track_id, Ok(None));
                searches.push(track.clone());
            }
        }
    }

    let total = searches.len();
    if total > 0 {
        on_progress(0, total);
    }
    let mut results = futures::stream::iter(searches)
        .map(|track| async move {
            let track_id = track.track_id;
            let found = tokio::time::timeout(LOOKUP_DEADLINE, provider.find_track(track))
                .await
                .unwrap_or_else(|_| Err("The search took too long.".to_string()));
            (track_id, found)
        })
        .buffer_unordered(LOOKUP_CONCURRENCY);
    let mut done = 0;
    while let Some((track_id, result)) = results.next().await {
        if cancelled() {
            return Err("The preview was cancelled.".to_string());
        }
        found.insert(track_id, result);
        done += 1;
        on_progress(done, total);
    }
    Ok(found)
}

// ---------------------------------------------------------------------------
// Base de datos
// ---------------------------------------------------------------------------

async fn load_local_playlist(db: &SqlitePool, playlist_id: i64) -> Result<LocalPlaylist, String> {
    let row: Option<(String, Option<String>, Option<i64>, String)> = sqlx::query_as(
        "SELECT name, description, account_id, conflict_mode
         FROM playlists WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(playlist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read the playlist: {e}"))?;
    let (name, description, account_id, conflict_mode) =
        row.ok_or_else(|| format!("Playlist {playlist_id} not found"))?;
    Ok(LocalPlaylist {
        name,
        description: description.unwrap_or_default(),
        is_local: account_id.is_none(),
        conflict_mode: PlaylistConflictMode::parse(&conflict_mode).unwrap_or_default(),
    })
}

async fn load_account(db: &SqlitePool, account_id: i64) -> Result<(i64, String, String), String> {
    sqlx::query_as(
        // Nunca el email: la cuenta sin nombre se etiqueta por su id
        // (ADR-0007, decisión 7).
        "SELECT a.service_id, s.name,
                COALESCE(NULLIF(TRIM(a.display_name), ''), 'Account ' || a.id)
         FROM accounts a JOIN services s ON s.id = a.service_id
         WHERE a.id = ?",
    )
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read the account: {e}"))?
    .ok_or_else(|| format!("Account {account_id} not found"))
}

async fn load_tracks(db: &SqlitePool, playlist_id: i64) -> Result<Vec<SendTrack>, String> {
    let rows: Vec<(i64, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT t.id, t.title,
                (SELECT ar.name FROM track_artists ta JOIN artists ar ON ar.id = ta.artist_id
                 WHERE ta.track_id = t.id AND ta.role = 'primary' LIMIT 1),
                NULLIF(TRIM(t.isrc), '')
         FROM playlist_tracks pt JOIN tracks t ON t.id = pt.track_id
         WHERE pt.playlist_id = ?
         ORDER BY pt.position, pt.id",
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read the playlist tracks: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|(track_id, title, artist, isrc)| SendTrack {
            track_id,
            title,
            artist: artist.unwrap_or_default(),
            isrc,
        })
        .collect())
}

async fn load_links(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<Vec<RemoteLink>, String> {
    // `mix:<id>` identifica un mix de Tidal: ni se lee ni se escribe como una
    // playlist, así que enviarlo crea una.
    let rows: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT 0, remote_playlist_id, remote_name FROM playlist_sends
         WHERE playlist_id = ?1 AND account_id = ?2
         UNION ALL
         SELECT 1, service_playlist_id, provider_name FROM playlist_sources
         WHERE playlist_id = ?1 AND account_id = ?2
           AND service_playlist_id NOT LIKE 'mix:%'
         UNION ALL
         SELECT 2, ps.service_playlist_id, ps.provider_name
         FROM playlist_canonical_members mine
         JOIN playlist_canonical_members other
              ON other.canonical_id = mine.canonical_id AND other.playlist_id != mine.playlist_id
         JOIN playlists p ON p.id = other.playlist_id AND p.deleted_at IS NULL
         JOIN playlist_sources ps ON ps.playlist_id = p.id
         WHERE mine.playlist_id = ?1 AND ps.account_id = ?2
           AND ps.service_playlist_id NOT LIKE 'mix:%'
         ORDER BY 1, 2",
    )
    .bind(playlist_id)
    .bind(account_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read where the playlist was sent: {e}"))?;

    // Una local publicada aparece como envío y como fuente: manda la fuente,
    // que es la que lleva la huella del último sync.
    let mut links: Vec<RemoteLink> = Vec::new();
    for (kind, remote_id, last_name) in rows {
        let kind = match kind {
            0 => LinkKind::Sent,
            1 => LinkKind::Source,
            _ => LinkKind::Sibling,
        };
        match links.iter_mut().find(|link| link.remote_id == remote_id) {
            Some(link) if kind == LinkKind::Source => {
                link.kind = kind;
                link.last_name = last_name.or(link.last_name.take());
            }
            Some(_) => {}
            None => links.push(RemoteLink {
                kind,
                remote_id,
                last_name,
            }),
        }
    }
    Ok(links)
}

async fn load_sent_ids(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<BTreeMap<i64, String>, String> {
    let json: Option<String> = sqlx::query_scalar(
        "SELECT track_ids_json FROM playlist_sends WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read the tracks sent before: {e}"))?;
    json.map_or(Ok(BTreeMap::new()), |json| {
        serde_json::from_str(&json)
            .map_err(|e| format!("Unreadable record of a previous send: {e}"))
    })
}

/// Ids que la biblioteca conoce en ese servicio, los disponibles primero.
async fn load_library_ids(
    db: &SqlitePool,
    service_id: i64,
    tracks: &[SendTrack],
) -> Result<HashMap<i64, Vec<String>>, String> {
    let track_ids = serde_json::to_string(
        &tracks
            .iter()
            .map(|track| track.track_id)
            .collect::<Vec<i64>>(),
    )
    .map_err(|e| format!("Failed to encode track ids: {e}"))?;
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT track_id, service_track_id FROM track_sources
         WHERE service_id = ? AND track_id IN (SELECT value FROM json_each(?))
         ORDER BY COALESCE(available, 1) DESC, id DESC",
    )
    .bind(service_id)
    .bind(track_ids)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read the service track ids: {e}"))?;
    let mut ids: HashMap<i64, Vec<String>> = HashMap::new();
    for (track_id, service_track_id) in rows {
        ids.entry(track_id).or_default().push(service_track_id);
    }
    Ok(ids)
}

/// Huella del último sync: cuántas veces tenía el servicio cada pista local.
async fn load_baseline_counts(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<HashMap<i64, usize>, String> {
    let mut counts = HashMap::new();
    for track_id in load_baseline(db, playlist_id, account_id)
        .await?
        .unwrap_or_default()
    {
        *counts.entry(track_id).or_default() += 1;
    }
    Ok(counts)
}

async fn load_baseline(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<Option<Vec<i64>>, String> {
    load_baseline_json(db, playlist_id, account_id)
        .await?
        .map(|json| parse_baseline(&json))
        .transpose()
}

fn parse_baseline(json: &str) -> Result<Vec<i64>, String> {
    serde_json::from_str(json).map_err(|e| format!("Unreadable last synced tracks: {e}"))
}

async fn load_baseline_json(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<Option<String>, String> {
    let json: Option<Option<String>> = sqlx::query_scalar(
        "SELECT provider_track_ids FROM playlist_sources WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read the last synced tracks: {e}"))?;
    Ok(json.flatten())
}

async fn same_name_in_account(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    name: &str,
) -> Result<bool, String> {
    sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM playlists p
             WHERE p.id != ?1 AND p.deleted_at IS NULL
               AND LOWER(TRIM(p.name)) = LOWER(TRIM(?3))
               AND (p.account_id = ?2 OR EXISTS (
                    SELECT 1 FROM playlist_sources ps
                    WHERE ps.playlist_id = p.id AND ps.account_id = ?2)))",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(name)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to look for playlists with the same name: {e}"))
}

async fn ensure_unchanged(db: &SqlitePool, plan: &PlaylistSendPlan) -> Result<(), String> {
    let playlist = load_local_playlist(db, plan.playlist_id).await?;
    let track_ids: Vec<i64> = load_tracks(db, plan.playlist_id)
        .await?
        .into_iter()
        .map(|track| track.track_id)
        .collect();
    if playlist.name != plan.name
        || playlist.description != plan.description
        || track_ids != plan.local_track_ids
    {
        return Err(
            "The playlist changed after the preview. Nothing was sent: review it again."
                .to_string(),
        );
    }
    Ok(())
}

async fn save_link(
    db: &SqlitePool,
    plan: &PlaylistSendPlan,
    remote_id: &str,
) -> Result<(), String> {
    let known = serde_json::to_string(&plan.known_ids)
        .map_err(|e| format!("Failed to encode the sent tracks: {e}"))?;
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open the send transaction: {e}"))?;

    sqlx::query(
        "INSERT INTO playlist_sends
             (playlist_id, account_id, remote_playlist_id, remote_name, track_ids_json)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(playlist_id, account_id) DO UPDATE SET
             remote_playlist_id = excluded.remote_playlist_id,
             remote_name = excluded.remote_name,
             track_ids_json = excluded.track_ids_json,
             last_sent_at = CURRENT_TIMESTAMP",
    )
    .bind(plan.playlist_id)
    .bind(plan.account_id)
    .bind(remote_id)
    .bind(&plan.shared_name)
    .bind(known)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to save where the playlist was sent: {e}"))?;

    if plan.is_local && matches!(plan.destination, SendDestination::Create { .. }) {
        // La copia anterior ya no existe en el servicio: su enlace sobra.
        sqlx::query("DELETE FROM playlist_sources WHERE playlist_id = ? AND account_id = ?")
            .bind(plan.playlist_id)
            .bind(plan.account_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to replace the playlist link: {e}"))?;
        sqlx::query(
            "UPDATE playlists
             SET push_mode = 'push',
                 conflict_mode = CASE WHEN conflict_mode = 'gana_proveedor'
                                      THEN 'gana_local' ELSE conflict_mode END
             WHERE id = ?",
        )
        .bind(plan.playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to keep the local playlist as the original: {e}"))?;
        sqlx::query(
            "INSERT INTO playlist_sources
                 (playlist_id, account_id, service_id, service_playlist_id, synced_at,
                  provider_name, provider_track_ids, provider_snapshot_at, push_mode)
             VALUES (?, ?, ?, ?, NULL, ?, '[]', CURRENT_TIMESTAMP, 'push')",
        )
        .bind(plan.playlist_id)
        .bind(plan.account_id)
        .bind(plan.service_id)
        .bind(remote_id)
        .bind(&plan.shared_name)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to link the sent playlist: {e}"))?;
        // El trigger de la 0116 apunta aquí el total local; el servicio aún no
        // tiene ninguna pista.
        sqlx::query(
            "UPDATE playlist_sources SET reported_track_count = 0
             WHERE playlist_id = ? AND account_id = ?",
        )
        .bind(plan.playlist_id)
        .bind(plan.account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to initialize the sent playlist: {e}"))?;
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit the send: {e}"))
}

/// Suma lo que llegó a la huella de la fuente, si la hay, para que el siguiente
/// sync no lo tome por un cambio hecho en el servicio. `before` es la huella de
/// antes de escribir: si un sync la cambió entretanto, ya leyó el servicio y vale
/// la suya.
async fn append_to_baseline(
    db: &SqlitePool,
    plan: &PlaylistSendPlan,
    remote_id: &str,
    before: Option<String>,
    arrived: &[i64],
) -> Result<(), String> {
    let Some(before) = before.filter(|_| !arrived.is_empty()) else {
        return Ok(());
    };
    let mut baseline = parse_baseline(&before)?;
    baseline.extend(arrived);
    let json = serde_json::to_string(&baseline)
        .map_err(|e| format!("Failed to encode the synced tracks: {e}"))?;
    sqlx::query(
        "UPDATE playlist_sources
         SET provider_track_ids = ?, provider_snapshot_at = CURRENT_TIMESTAMP,
             reported_track_count = reported_track_count + ?
         WHERE playlist_id = ? AND account_id = ? AND service_playlist_id = ?
           AND provider_track_ids = ?",
    )
    .bind(json)
    .bind(arrived.len() as i64)
    .bind(plan.playlist_id)
    .bind(plan.account_id)
    .bind(remote_id)
    .bind(before)
    .execute(db)
    .await
    .map(|_| ())
    .map_err(|e| format!("Failed to save the send progress: {e}"))
}

/// El servicio aceptó el envío pero omitió pistas: siguen sin enviar.
async fn mark_unsent(db: &SqlitePool, plan: &PlaylistSendPlan) -> Result<(), String> {
    sqlx::query(
        "UPDATE playlist_push_state SET status = 'pending', updated_at = CURRENT_TIMESTAMP
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(plan.playlist_id)
    .bind(plan.account_id)
    .execute(db)
    .await
    .map(|_| ())
    .map_err(|e| format!("Failed to mark the missing tracks as unsent: {e}"))
}

async fn save_remote_name(db: &SqlitePool, plan: &PlaylistSendPlan) -> Result<(), String> {
    for sql in [
        "UPDATE playlist_sends SET remote_name = ? WHERE playlist_id = ? AND account_id = ?",
        "UPDATE playlist_sources SET provider_name = ?
         WHERE playlist_id = ? AND account_id = ? AND service_playlist_id NOT LIKE 'mix:%'",
    ] {
        sqlx::query(sql)
            .bind(&plan.name)
            .bind(plan.playlist_id)
            .bind(plan.account_id)
            .execute(db)
            .await
            .map_err(|e| format!("Failed to save the new playlist name: {e}"))?;
    }
    Ok(())
}

/// Plan sin cambios para las pruebas del almacén de vistas previas.
#[cfg(test)]
pub(crate) fn empty_plan_for_test(playlist_id: i64, account_id: i64) -> PlaylistSendPlan {
    PlaylistSendPlan {
        playlist_id,
        account_id,
        service_name: "fake".to_string(),
        account_label: "Fake".to_string(),
        name: String::new(),
        description: String::new(),
        destination: SendDestination::Create {
            replaces_missing: false,
        },
        local_track_ids: Vec::new(),
        already_there: 0,
        to_add: Vec::new(),
        unmatched: Vec::new(),
        only_on_service: 0,
        removed_on_service: 0,
        rename: false,
        name_stays: false,
        same_name_exists: false,
        service_id: 0,
        is_local: true,
        conflict_mode: PlaylistConflictMode::default(),
        shared_name: String::new(),
        there_ids: Vec::new(),
        known_ids: BTreeMap::new(),
    }
}

#[cfg(test)]
#[path = "playlist_send_tests.rs"]
mod tests;

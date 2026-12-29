//! Fase 1 del plan de reproducción: comandos Tauri del motor nativo
//! (`syncify-player`, rodio + symphonia).
//!
//! Sustituye la ruta `<audio>` + `syncify-media://`, demostrada rota en el
//! motor media de WebKitGTK (`FormatError`; ver
//! `docs/auditoria/playback-fase0-evidencia-2026-10-17.md`).
//!
//! Reparto de responsabilidades (ADR-0024):
//! - La orquestación vive en `services::playback_session` (`PlayerState`):
//!   resolver la fuente, cargar el motor, la frontera de streaming y la
//!   generación. Los comandos de aquí son delgados y delegan en ella.
//! - Aquí también: el ticker de 250 ms, que consume `PlayerState::tick()` y
//!   emite los eventos del player.
//! - La UI (`usePlayer.ts`) proyecta cola, historial y modos; el crédito de
//!   escucha y la promoción de efímeras viven en el backend.
//!
//! Eventos (el frontend descarta todo lo que no case con su `seq`):
//! - `player:tick {seq, state, position_sec, duration_sec}` — cada 250 ms
//!   mientras suena, y una vez tras cada cambio de transporte (carga, pausa,
//!   seek en pausa...).
//! - `player:ended {seq}` — una única vez por carga cuando la pista llegó a su
//!   final natural (no con `player_stop`).
//! - `player:queue-entry-changed {entry}` — una efímera cambió de identidad o
//!   persistió un nuevo motivo de promoción.

use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, State};

use crate::services::playback_session::{PlayerLoadResult, PlayerState, TickOutput};
use crate::services::stream_cache::StreamCacheState;

/// Intervalo del ticker de posición.
const TICK_INTERVAL: Duration = Duration::from_millis(250);

/// Carga y reproduce una pista de la biblioteca: usa el archivo local
/// descargado si existe y, si no, resuelve una fuente de streaming
/// (Qobuz/Tidal) con caché progresiva.
///
/// La URL firmada vive sólo en backend; el resultado expone la calidad
/// realmente obtenida (`stream.qualityLabel`) para la etiqueta honesta.
#[tauri::command]
pub async fn player_load_track<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: State<'_, PlayerState>,
    cache: State<'_, StreamCacheState>,
    app_state: State<'_, crate::AppState>,
    track_id: i64,
    autoplay: bool,
    volume: f64,
) -> Result<PlayerLoadResult, String> {
    let result = state
        .open(&app, &cache, &app_state.db, track_id, autoplay, volume)
        .await?;
    // #136: con la pista ya sonando, deja preparada la siguiente de la cola.
    crate::services::playback_session::spawn_gapless_prefetch(app.clone(), result.seq);
    Ok(result)
}

/// Carga una entrada de cola por su identidad, sea de biblioteca o efímera.
#[tauri::command]
pub async fn player_load_queue_entry<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: State<'_, PlayerState>,
    cache: State<'_, StreamCacheState>,
    app_state: State<'_, crate::AppState>,
    entry_id: String,
    autoplay: bool,
    volume: f64,
) -> Result<PlayerLoadResult, String> {
    let entry =
        crate::commands::playback_queue::perform_get_queue_entry(&app_state.db, &entry_id).await?;
    let result = if entry.track_id > 0 {
        state
            .open(
                &app,
                &cache,
                &app_state.db,
                entry.track_id,
                autoplay,
                volume,
            )
            .await?
    } else {
        let service_id = entry
            .service_id
            .ok_or_else(|| "This queue entry has no provider".to_string())?;
        let service_track_id = entry
            .service_track_id
            .ok_or_else(|| "This queue entry has no provider track id".to_string())?;
        state
            .open_provider_item(
                &app,
                &cache,
                &app_state.db,
                crate::services::streaming::ProviderStreamItem {
                    entry_id,
                    service_id,
                    service_track_id,
                },
                autoplay,
                volume,
            )
            .await?
    };
    crate::services::playback_session::spawn_gapless_prefetch(app.clone(), result.seq);
    Ok(result)
}

/// Pausa (no-op si no hay nada sonando).
#[tauri::command]
pub fn player_pause(
    state: State<'_, PlayerState>,
    cache: State<'_, StreamCacheState>,
) -> Result<(), String> {
    state.pause(&cache)
}

/// Reanuda la pista pausada (no-op si no hay nada cargado).
#[tauri::command]
pub fn player_resume(state: State<'_, PlayerState>) -> Result<(), String> {
    state.resume()
}

/// Detiene y descarga la pista actual. El stream de salida sigue abierto.
#[tauri::command]
pub fn player_stop(
    state: State<'_, PlayerState>,
    cache: State<'_, StreamCacheState>,
) -> Result<(), String> {
    state.stop(&cache)
}

/// Busca una posición absoluta en segundos (acotada por el motor a la pista).
///
/// En streaming, un seek más allá de la frontera descargada queda pendiente:
/// el motor se pausa ("buffering") y el ticker lo completa cuando la descarga
/// alcanza la posición pedida.
#[tauri::command]
pub fn player_seek<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: State<'_, PlayerState>,
    cache: State<'_, StreamCacheState>,
    sec: f64,
) -> Result<(), String> {
    state.seek(&app, &cache, sec)
}

/// Volumen lineal `[0, 1]`. Antes de abrir el motor es un no-op: la carga
/// aplica el volumen recibido.
#[tauri::command]
pub fn player_set_volume(state: State<'_, PlayerState>, volume: f64) -> Result<(), String> {
    state.set_volume(volume)
}

/// Ritmo de reproducción (`1.0` = normal). Nota: rodio varía el tono con la
/// velocidad (sin time-stretch), a diferencia de `audio.playbackRate`.
#[tauri::command]
pub fn player_set_rate(state: State<'_, PlayerState>, rate: f64) -> Result<(), String> {
    state.set_rate(rate)
}

/// Dispositivo de salida de audio disponible en el sistema operativo.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct AudioOutputDeviceDto {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// Estado completo de la salida de audio expuesto a Settings.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct AudioOutputDevicesStateDto {
    pub devices: Vec<AudioOutputDeviceDto>,
    pub selected_device_id: Option<String>,
    pub selected_device_name: Option<String>,
    pub active_device_id: Option<String>,
    pub active_device_name: Option<String>,
    pub using_default: bool,
    pub fallback_reason: Option<String>,
}

fn resolve_selected_device_name(
    selected_device_id: Option<&str>,
    devices: &[syncify_player::OutputDeviceInfo],
    fallback_name: Option<String>,
) -> Option<String> {
    let selected_id = selected_device_id?;
    if let Some(matched) = devices
        .iter()
        .find(|d| d.id == selected_id || d.name == selected_id)
    {
        return Some(matched.name.clone());
    }
    fallback_name
}

fn build_output_devices_state_dto(
    devices: Vec<syncify_player::OutputDeviceInfo>,
    selected_device_id: Option<String>,
    selected_device_name: Option<String>,
    status: syncify_player::OutputDeviceStatus,
) -> AudioOutputDevicesStateDto {
    AudioOutputDevicesStateDto {
        devices: devices
            .into_iter()
            .map(|dev| AudioOutputDeviceDto {
                id: dev.id,
                name: dev.name,
                is_default: dev.is_default,
            })
            .collect(),
        selected_device_id,
        selected_device_name,
        active_device_id: status.active_id,
        active_device_name: status.active_name,
        using_default: status.using_default,
        fallback_reason: status.fallback_reason,
    }
}

/// Enumera los dispositivos de salida de audio disponibles (fuera del hilo UI)
/// y devuelve el dispositivo seleccionado, el activo y cualquier aviso de
/// fallback.
#[tauri::command]
pub async fn player_list_output_devices(
    state: State<'_, PlayerState>,
    app_state: State<'_, crate::AppState>,
) -> Result<AudioOutputDevicesStateDto, String> {
    let (selected_device_id, stored_device_name) =
        crate::commands::settings::perform_get_player_output_device_selection(&app_state.db)
            .await?;

    let devices = tauri::async_runtime::spawn_blocking(syncify_player::list_output_devices)
        .await
        .map_err(|e| format!("Failed to enumerate audio output devices: {e}"))?
        .unwrap_or_else(|err| {
            tracing::warn!("player: failed to enumerate audio output devices: {err}");
            Vec::new()
        });

    let selected_device_name = resolve_selected_device_name(
        selected_device_id.as_deref(),
        &devices,
        stored_device_name.clone(),
    );

    if let (Some(sel_id), Some(resolved_name)) = (
        selected_device_id.as_deref(),
        selected_device_name.as_deref(),
    ) {
        if stored_device_name.as_deref() != Some(resolved_name) {
            if let Err(err) = crate::commands::settings::perform_set_player_output_device_with_name(
                &app_state.db,
                Some(sel_id),
                Some(resolved_name),
            )
            .await
            {
                tracing::warn!("player: failed to backfill persisted output device name: {err}");
            }
        }
    }

    let (engine_running, runtime_status) = state.output_device_runtime_state()?;
    let status = if engine_running && runtime_status.requested_id == selected_device_id {
        if runtime_status.fallback_reason.is_none() {
            if let Some(req_id) = selected_device_id.as_deref() {
                let still_present = devices.iter().any(|d| d.id == req_id || d.name == req_id);
                if !still_present && !devices.is_empty() {
                    syncify_player::resolve_output_device_status(Some(req_id), &devices)
                } else {
                    runtime_status
                }
            } else {
                runtime_status
            }
        } else {
            runtime_status
        }
    } else {
        syncify_player::resolve_output_device_status(selected_device_id.as_deref(), &devices)
    };

    Ok(build_output_devices_state_dto(
        devices,
        selected_device_id,
        selected_device_name,
        status,
    ))
}

/// Persiste el dispositivo de salida elegido (`None` = System Default) y, si
/// el motor de audio ya está abierto, cambia el sink en caliente preservando
/// pista, posición, DSP y estado de pausa/reproducción.
#[tauri::command]
pub async fn player_set_output_device<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: State<'_, PlayerState>,
    app_state: State<'_, crate::AppState>,
    device_id: Option<String>,
) -> Result<AudioOutputDevicesStateDto, String> {
    let normalized_id = device_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToString::to_string);

    let (previous_id, previous_name) =
        crate::commands::settings::perform_get_player_output_device_selection(&app_state.db)
            .await?;

    let (engine_running, _) = state.output_device_runtime_state()?;
    let target_for_worker = normalized_id.clone();

    let (devices, opened) = tauri::async_runtime::spawn_blocking(move || {
        let devices = syncify_player::list_output_devices().unwrap_or_else(|err| {
            tracing::warn!("player: failed to enumerate audio output devices: {err}");
            Vec::new()
        });
        let opened = if engine_running {
            Some(syncify_player::open_output_backend(
                target_for_worker.as_deref(),
            ))
        } else {
            None
        };
        (devices, opened)
    })
    .await
    .map_err(|e| format!("Failed to switch audio output device: {e}"))?;

    let opened_backend = match opened {
        Some(Ok(pair)) => Some(pair),
        Some(Err(err)) => return Err(err.to_string()),
        None => None,
    };

    let preserved_name = if previous_id == normalized_id {
        previous_name
    } else {
        None
    };
    let resolved_name =
        resolve_selected_device_name(normalized_id.as_deref(), &devices, preserved_name);

    let (saved_id, saved_name) =
        crate::commands::settings::perform_set_player_output_device_with_name(
            &app_state.db,
            normalized_id.as_deref(),
            resolved_name.as_deref(),
        )
        .await?;

    let probed_status = syncify_player::resolve_output_device_status(saved_id.as_deref(), &devices);
    let (active_status, prefetch_seq) =
        state.apply_output_device(saved_id.clone(), opened_backend, probed_status)?;

    if let Some(seq) = prefetch_seq {
        crate::services::playback_session::spawn_gapless_prefetch(app.clone(), seq);
    }

    Ok(build_output_devices_state_dto(
        devices,
        saved_id,
        saved_name,
        active_status,
    ))
}

/// Arranca el ticker de eventos del player (se llama una vez en `setup`).
/// Cada paso consume `PlayerState::tick()` y emite, en orden: los estados de
/// stream que la frontera haya producido, la actualización de MPRIS,
/// `player:tick` y `player:ended`.
pub fn spawn_player_ticker<R: tauri::Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(TICK_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        if let Some(app_state) = app.try_state::<crate::AppState>() {
            let db = app_state.db.clone();
            tauri::async_runtime::spawn(async move {
                match crate::services::playback_promotion::reconcile_queue_promotions(&db).await {
                    Ok(recovered) if recovered > 0 => tracing::info!(
                        recovered,
                        "créditos de promoción recuperados al arrancar el player"
                    ),
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!("no se pudieron reconciliar promociones pendientes: {error}")
                    }
                }
                match crate::services::playback_promotion::retry_unresolved_queue_promotions(&db)
                    .await
                {
                    Ok(retried) if retried > 0 => tracing::info!(
                        retried,
                        "promociones efímeras reintentadas al arrancar el player"
                    ),
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!("no se pudieron reintentar promociones efímeras: {error}")
                    }
                }
                match crate::services::scrobbler::flush_scrobble_queue(&db).await {
                    Ok(report) if report.total_sent() > 0 => tracing::info!(
                        lastfm = report.lastfm_sent,
                        listenbrainz = report.listenbrainz_sent,
                        "scrobbles pendientes enviados al arrancar el player"
                    ),
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!(
                            "no se pudo vaciar la cola de scrobbling al arrancar: {error}"
                        )
                    }
                }
            });
        }
        loop {
            interval.tick().await;
            let Some(state) = app.try_state::<PlayerState>() else {
                continue;
            };
            let cache = app.try_state::<StreamCacheState>();
            let out: TickOutput = state.tick(cache.as_deref());
            for payload in out.stream_states {
                let _ = app.emit("player:stream-state", payload);
            }
            // Seek pendiente estancado (Q4): la re-resolución única y el
            // relleno de la misma caché corren fuera del paso del ticker.
            if let Some(session) = out.stall_refill {
                crate::services::playback_session::spawn_stall_refill(app.clone(), session);
            }
            if let Some(mpris_tick) = out.mpris {
                if let Some(mpris) = app.try_state::<crate::services::mpris::MprisService>() {
                    mpris.update_playback(
                        &app,
                        mpris_tick.status,
                        mpris_tick.position,
                        mpris_tick
                            .track_id
                            .map(|track_id| crate::services::mpris::NowPlaying {
                                track_id,
                                duration: mpris_tick.duration,
                            }),
                    );
                }
            }
            if let Some(payload) = out.tick {
                let _ = app.emit("player:tick", payload);
            }
            if let Some(payload) = out.ended {
                let _ = app.emit("player:ended", &payload);
                // P01 (#132): el backend decide la siguiente pista y avanza.
                // La UI ya no orquesta el fin de pista; sincroniza su vista
                // con `player:advanced`.
                crate::services::playback_advance::spawn_auto_advance(app.clone(), payload.seq);
            }
            if let Some(advanced) = out.gapless_advanced {
                // #136: el motor ya encadenó la siguiente sin hueco; aquí solo
                // se aplica la transición del agregado y se publica el avance.
                if let Some(app_state) = app.try_state::<crate::AppState>() {
                    let db = app_state.db.clone();
                    let target = advanced.target.clone();
                    tauri::async_runtime::spawn(async move {
                        crate::services::scrobbler::send_now_playing_for_target(&db, &target).await;
                    });
                }
                crate::services::playback_advance::spawn_gapless_advance(app.clone(), advanced);
            }
            if let Some(credit) = out.listen_credit {
                // P01/P03: el backend acumula 30 s reales. Una efímera se
                // promociona y acredita con el token congelado; una pista de
                // biblioteca mantiene el camino directo idempotente.
                let db = match app.try_state::<crate::AppState>() {
                    Some(state) => state.db.clone(),
                    None => continue,
                };
                let provider_entry_id = match &credit.target {
                    crate::services::streaming::StreamTarget::Provider(item) => {
                        Some(item.entry_id.clone())
                    }
                    crate::services::streaming::StreamTarget::Library(_) => None,
                };
                let event_app = provider_entry_id.as_ref().map(|_| app.clone());
                tauri::async_runtime::spawn(async move {
                    let result =
                        crate::commands::playback::perform_apply_listen_credit(&db, &credit).await;
                    match &result {
                        Ok(outcome) => tracing::info!(
                            target = ?credit.target,
                            ?outcome,
                            "escucha procesada por el backend (30 s reales)"
                        ),
                        Err(error) => tracing::warn!(
                            target = ?credit.target,
                            "no se pudo procesar la escucha: {error}"
                        ),
                    }
                    if let Ok(outcome) = &result {
                        crate::services::scrobbler::handle_listen_credit_outcome(
                            &db,
                            outcome,
                            &credit.listen_session_id,
                        )
                        .await;
                    }
                    if let (Some(entry_id), Some(event_app)) = (provider_entry_id, event_app) {
                        match crate::commands::playback_queue::perform_get_queue_entry(
                            &db, &entry_id,
                        )
                        .await
                        {
                            Ok(entry) => {
                                let _ = event_app.emit(
                                    crate::commands::playback_queue::PLAYER_QUEUE_ENTRY_CHANGED_EVENT,
                                    crate::commands::playback_queue::PlayerQueueEntryChangedPayload {
                                        entry,
                                    },
                                );
                            }
                            Err(error) => tracing::warn!(
                                entry_id = %entry_id,
                                "no se pudo publicar el cambio de la entrada: {error}"
                            ),
                        }
                    }
                });
            }
        }
    });
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;

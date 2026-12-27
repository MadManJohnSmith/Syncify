//! Syncify Tauri Commands - organized as formal Rust submodules

pub mod editions;
pub use editions::*;
pub mod types;
pub use types::*;

pub mod progress;
pub use progress::*;

pub mod accounts;
pub use accounts::*;

pub mod account_login;
pub use account_login::*;

pub mod account_profiles;

pub mod account_refresh;

pub mod account_subscription_refresh;

pub mod auth;
pub use auth::*;

pub mod backup;
pub use backup::*;

pub mod dashboard;
pub use dashboard::*;

pub mod download;
pub use download::*;

pub mod download_jobs;
pub use download_jobs::*;

pub mod enqueue;
pub use enqueue::*;

pub mod enrichment;
pub use enrichment::*;

pub mod favorites;
pub use favorites::*;

pub mod favorite_state;
pub use favorite_state::*;

pub mod integrity;
pub use integrity::*;

pub mod library;
pub use library::*;

/// L01 (issue #98): consulta de biblioteca v2, módulo propio extraído de
/// `library.rs`. La serie L02-L12 del spec #96 extiende ESTE módulo.
pub mod library_query;

/// L07 (issue #104): pestaña de álbumes — agregación por álbum, cobertura de
/// descarga, cuentas/servicios y paginación en servidor.
pub mod library_albums;
pub use library_albums::*;

/// L08 (issue #105): pestaña de artistas — una fila por artista vivo,
/// colaboraciones, cuentas/servicios y detalle de pistas paginado.
pub mod library_artists;
pub use library_artists::*;

/// L05 (issue #102): selección por ids / «todo el filtro», vista previa y
/// runner de acciones por lotes en bloques de 500 con eventos agregados.
pub mod library_actions;

// ── Señales de biblioteca (#527, #529, #532) ──
pub mod library_signals;
pub use library_actions::*;
pub use library_signals::*;

/// Resumen de escucha local del Dashboard (más escuchado, reciente,
/// redescubrir), leído de `tracks.play_count`/`last_played`.
pub mod listening;
pub use listening::*;

/// Pistas parecidas (autoplay y radio de canción).
pub mod similar;
pub use similar::*;

pub mod logging;
pub use logging::*;

pub mod mb_dump;
pub use mb_dump::*;

pub mod lyrics;
pub use lyrics::*;

pub mod metadata;
pub use metadata::*;

pub mod migration;
pub use migration::*;

/// M06 (#171): lotes, concurrencia por proveedor, backoff y cancelación en el
/// límite de lote del job de migración (ADR-0016).
pub mod migration_batch;
pub use migration_batch::*;

pub mod notifications;
pub use notifications::*;

pub mod path_confinement;

// El módulo playback ya no expone comandos IPC (#132, P01): el crédito de
// escucha lo llama el ticker vía `perform_record_local_play` (ruta completa),
// así que sin glob re-export que quede huérfano en el binario.
pub mod playback;

pub mod playback_queue;
pub use playback_queue::*;

pub mod player;
pub use player::*;

pub mod playlists;
pub use playlists::*;

/// #410: modo de conflicto por playlist (ficha, primera edición) y cola de
/// revisión `needs_review`. El núcleo de decisión vive en
/// `services::playlist_canonical` (#403).
pub mod playlist_conflicts;
pub use playlist_conflicts::*;
pub mod playlist_duplicates;
pub use playlist_duplicates::*;

/// 107b (#447): IPC de la vista de duplicados por ISRC/huella — grupos,
/// diff campo a campo y fusión/deshacer sobre `services::track_duplicates`.
pub mod track_duplicates;
pub use track_duplicates::*;

/// #815/#816: vista previa y fusión de álbumes y artistas repetidos.
pub mod library_dedup;
pub use library_dedup::*;

/// #422: cambios de playlists sin enviar, por playlist y cuenta.
pub mod playlist_push;
pub use playlist_push::*;

/// #888: enviar una playlist a una cuenta con vista previa y confirmación.
pub mod playlist_send;
pub use playlist_send::*;

pub mod queue;
pub use queue::*;

// #891/#675: cuarentena de descargas rechazadas y sus límites.
pub mod missing_downloads;
pub use missing_downloads::*;
pub mod rejected_downloads;
pub use rejected_downloads::*;
pub mod download_reviews;
pub use download_reviews::*;

pub mod search;
pub use search::*;

/// P10b (#409): comandos de la búsqueda de catálogo sobre el gateway de #402.
pub mod catalog_search_commands;
pub use catalog_search_commands::*;
pub mod album_editions;
pub use album_editions::*;
pub mod full_album;
pub use full_album::*;
pub mod full_artist;
pub use full_artist::*;

/// P17 (#148): encolar la descarga de un resultado de catálogo. Materializa la
/// identidad del proveedor en una pista con `track_source` y crea un job D07.
pub mod catalog_download;
pub use catalog_download::*;

pub mod service;
pub use service::*;

pub mod settings;
pub use settings::*;

/// WK03b (#434): preferencia de composición de WebKitGTK. La política vive en
/// `webkit_probe::policy` (#433); aquí solo se persiste el modo elegido.
#[cfg(target_os = "linux")]
pub mod composition;
#[cfg(target_os = "linux")]
pub use composition::*;

pub mod storage;
pub use storage::*;

pub mod sync_run;
pub use sync_run::*;

pub mod manual_sync;
pub use manual_sync::*;

pub mod sync_profile;
pub use sync_profile::*;

pub mod library_roots;
pub use library_roots::*;

/// #464: estado del scheduler de auto-sync y pausa manual sobre la superficie
/// IPC. La lógica de disparo vive en `crate::sync_scheduler` (#455).
pub mod sync_scheduler;
pub use sync_scheduler::*;

pub mod tags;
pub use tags::*;

pub mod tempo;
pub use tempo::*;

/// T08b (#383): cola de revisión de identidad de pista. Los comandos leen y
/// cierran `track_identity_reviews` (0115); el merge no pierde filas.
pub mod track_identity_reviews;
pub use track_identity_reviews::*;

pub mod tools;
pub use tools::*;

pub mod url_import;
pub use url_import::*;

pub(crate) use crate::db::DbPool;
pub(crate) use crate::import_cache::ImportCache;
pub(crate) use crate::services::{
    qobuz::QOBUZ_APP_ID, ImportResult, QobuzClient, SpotifyClient, SPOTIFY_SCOPES,
};
pub(crate) use crate::AppState;
pub(crate) use futures_util::StreamExt;
pub(crate) use serde::{Deserialize, Serialize};
pub(crate) use std::path::PathBuf;
#[allow(unused_imports)]
pub(crate) use syncify_core_domain::quality::{
    classify_audio_tier, AudioTier, QualityDecision, QualityDecisionKind, QualityPolicy,
};
pub(crate) use sysinfo::Disks;
pub(crate) use tauri::{Emitter, State};
pub(crate) use walkdir::WalkDir;

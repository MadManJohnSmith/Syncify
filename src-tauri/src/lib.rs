#![allow(
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::field_reassign_with_default,
    clippy::needless_update,
    clippy::manual_clamp,
    clippy::redundant_pattern_matching,
    clippy::doc_lazy_continuation,
    clippy::should_implement_trait
)]
//! Syncify Tauri Library
//!
//! Library crate for the Tauri application.

pub mod bridges;
pub mod cmd_utils;
pub mod commands;
pub mod crypto;
pub mod db;
pub mod download;
#[cfg(feature = "e2e")]
pub mod e2e_bridge;
pub mod enrichment_worker;
pub mod events;
pub mod import_cache;
pub mod ipc_error;
pub mod logs_history;
#[cfg(target_os = "linux")]
pub mod migration_splash;
pub mod models;
pub mod services;
pub mod settings_defaults;
pub mod sync;
pub mod sync_scheduler;
pub mod system_conditions;
pub mod tray;
pub mod tray_dispatch;
#[cfg(target_os = "linux")]
pub mod webkit_probe;
pub mod worker;

use db::DbPool;
pub use enrichment_worker::EnrichmentWorkerState;
use std::sync::Arc;
use worker::DownloadWorkerState;

/// Application state shared across commands
pub struct AppState {
    pub db: DbPool,
    pub worker_state: DownloadWorkerState,
    pub enrichment_state: EnrichmentWorkerState,
    pub concurrency_manager: Arc<services::ConcurrencyManager>,
    pub identity_duplicates_cache: services::identity_duplicates::IdentityDuplicatesCache,
    pub storage_stats_cache: commands::storage::StorageStatsCache,
    pub local_sync_cancel: Arc<std::sync::atomic::AtomicBool>,
    pub local_sync_running: Arc<std::sync::atomic::AtomicBool>,
}

//! Adaptador de [`SoundCloudDownloader`] (D12, #124).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use sqlx::SqlitePool;
use tokio_util::sync::CancellationToken;

use crate::download::progress::{DownloadRequest, DownloadResult};
use crate::download::provider_gateway::{
    apply_routing, ensure_not_cancelled, DownloadProvider, ProviderCapabilities, ProviderDelivery,
    ProviderError, ProviderRequest,
};
use crate::download::quality_reconcile::reconcile_physical_audio_quality;
use crate::download::soundcloud::SoundCloudDownloader;

/// Motor de descarga SoundCloud, sustituible en los tests.
pub trait SoundCloudEngine: Send + Sync {
    fn download<'a>(
        &'a self,
        request: &'a DownloadRequest,
        db: &'a SqlitePool,
        account_id: Option<i64>,
        cancel_token: Option<&'a CancellationToken>,
    ) -> Pin<Box<dyn Future<Output = Result<DownloadResult>> + Send + 'a>>;
}

impl SoundCloudEngine for SoundCloudDownloader {
    fn download<'a>(
        &'a self,
        request: &'a DownloadRequest,
        db: &'a SqlitePool,
        account_id: Option<i64>,
        cancel_token: Option<&'a CancellationToken>,
    ) -> Pin<Box<dyn Future<Output = Result<DownloadResult>> + Send + 'a>> {
        Box::pin(self.download_track(request, db, account_id, cancel_token))
    }
}

/// Adaptador de [`SoundCloudDownloader`]. Sin BD no hay credenciales y falla.
pub struct SoundCloudProvider {
    engine: Arc<dyn SoundCloudEngine>,
    db: Option<SqlitePool>,
}

impl SoundCloudProvider {
    pub fn new(engine: Arc<dyn SoundCloudEngine>, db: Option<SqlitePool>) -> Self {
        Self { engine, db }
    }
}

impl DownloadProvider for SoundCloudProvider {
    fn service_name(&self) -> &'static str {
        "soundcloud"
    }

    /// Solo hay lossless si el autor dejó descargar un original que lo sea; no
    /// se puede prometer de antemano.
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            supports_lossless: false,
        }
    }

    fn download<'a>(
        &'a self,
        request: &'a ProviderRequest,
        cancel_token: Option<&'a CancellationToken>,
    ) -> Pin<Box<dyn Future<Output = Result<ProviderDelivery, ProviderError>> + Send + 'a>> {
        Box::pin(async move {
            ensure_not_cancelled(cancel_token)?;
            let classify =
                |err: anyhow::Error| ProviderError::classify("soundcloud", &format!("{err:#}"));
            let db = self.db.as_ref().ok_or_else(|| {
                classify(anyhow!(
                    "RequiresAuth: SoundCloud needs the accounts database"
                ))
            })?;
            // El plan resuelto bloquea la cuenta; sin plan manda la activa.
            let mut result = self
                .engine
                .download(&request.request, db, request.account_id, cancel_token)
                .await
                .map_err(classify)?;
            apply_routing(&mut result, request, "soundcloud");
            reconcile_physical_audio_quality(&mut result, &request.request).await;
            let account_id = result.account_id.or(request.account_id);
            Ok(ProviderDelivery::from_result(result, account_id).await)
        })
    }
}

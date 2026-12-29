//! P17 (#148): descarga de resultados de catálogo.
//!
//! Un resultado de la búsqueda de proveedores no es un `tracks.id` de
//! biblioteca y `download_queue.track_id` es una clave ajena: sin materializar
//! la identidad observada (`service_id` + `service_track_id`) no hay forma de
//! encolar la descarga. Este comando es esa única puerta mínima: comprueba el
//! derecho de la cuenta, enlaza la pista y su `track_source` (misma política
//! que la importación por URL), crea UN job `selection` del contrato D07
//! (#119) y deja sus filas ya enlazadas al job.
//!
//! El estado del job no se inventa aquí: el evento y los contadores siguen
//! siendo los de `download::job_events` / `download::jobs`.

use super::normalize_quality_preference;
use crate::db::DbPool;
use crate::AppState;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tauri::State;

use tauri::AppHandle;

use crate::download::job_events;
use crate::download::jobs::{self, DownloadJobFilter, DownloadJobRequest};

/// Tope por petición: una descarga de álbum cabe aquí y evita que la UI envíe
/// un lote sin límite en una sola transacción.
const MAX_ITEMS: usize = 500;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogDownloadItem {
    pub service_track_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCatalogDownloadJobRequest {
    pub service_id: i64,
    pub account_id: Option<i64>,
    pub label: Option<String>,
    pub quality_preference: Option<String>,
    pub allow_fallback: Option<bool>,
    pub priority: Option<i64>,
    #[serde(default)]
    pub items: Vec<CatalogDownloadItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCatalogDownloadJobResponse {
    pub job_id: i64,
    pub account_id: i64,
    pub requested: i64,
    pub skipped: i64,
}

/// Crea el job y devuelve su id al instante; el worker recoge las filas ya
/// encoladas. Un fallo de derecho no crea nada y vuelve con prefijo tipado.
/// Se llega por `enqueue_downloads`.
pub async fn create_catalog_download_job(
    app: AppHandle,
    state: State<'_, AppState>,
    request: CreateCatalogDownloadJobRequest,
) -> Result<CreateCatalogDownloadJobResponse, String> {
    let created = perform_create_catalog_download_job(&state.db, &request).await?;

    job_events::spawn_job_watch(app.clone(), state.db.clone(), created.job_id);
    if let Err(error) = jobs::refresh_job_status(&state.db, created.job_id, Some(true)).await {
        tracing::warn!(
            job_id = created.job_id,
            %error,
            "[create_catalog_download_job] refresh after enqueue failed"
        );
    }
    if let Err(error) = job_events::emit_job_progress(&app, &state.db, created.job_id).await {
        tracing::warn!(
            job_id = created.job_id,
            %error,
            "[create_catalog_download_job] job progress emit failed"
        );
    }
    state.worker_state.notify_available();

    Ok(created)
}

/// Núcleo testeable: resuelve cuenta y derecho, materializa las pistas y crea
/// el job con sus filas. Sin `AppHandle`: los tests no necesitan webview.
pub async fn perform_create_catalog_download_job(
    db: &DbPool,
    request: &CreateCatalogDownloadJobRequest,
) -> Result<CreateCatalogDownloadJobResponse, String> {
    let items = validated_items(request)?;

    let (service_name, supports_download): (String, i64) =
        sqlx::query_as("SELECT name, COALESCE(supports_download, 0) FROM services WHERE id = ?")
            .bind(request.service_id)
            .fetch_optional(db)
            .await
            .map_err(|error| format!("Failed to resolve catalog service: {error}"))?
            .ok_or_else(|| {
                format!(
                    "UnknownProvider: service {} does not exist",
                    request.service_id
                )
            })?;

    // ADR-0010/0014: descargar depende de la capacidad real del proveedor. Un
    // servicio de solo catálogo/streaming no entra al flujo de descargas.
    if supports_download == 0 {
        return Err(format!(
            "ProviderDoesNotSupportDownload: '{service_name}' cannot deliver downloads"
        ));
    }

    let account_id =
        resolve_download_account(db, request.account_id, request.service_id, &service_name).await?;

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|error| format!("Failed to begin catalog download: {error}"))?;

    let mut seen: HashSet<String> = HashSet::new();
    let mut resolved: Vec<(i64, &CatalogDownloadItem)> = Vec::with_capacity(items.len());
    for item in &items {
        if !seen.insert(item.service_track_id.clone()) {
            continue;
        }
        let track_id = ensure_catalog_track(&mut tx, request.service_id, item).await?;
        resolved.push((track_id, item));
    }
    let duplicate_input = (items.len() - resolved.len()) as i64;

    let track_ids: Vec<i64> = resolved.iter().map(|(id, _)| *id).collect();
    let job_request = DownloadJobRequest {
        kind: "selection".to_string(),
        label: request
            .label
            .as_deref()
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(str::to_string),
        source_service: Some(service_name.clone()),
        preferred_account_id: Some(account_id),
        quality_preference: normalize_quality_preference(request.quality_preference.as_deref()),
        allow_fallback: Some(request.allow_fallback.unwrap_or(true)),
        priority: request.priority,
        filter: DownloadJobFilter {
            track_ids: Some(track_ids),
            ..Default::default()
        },
        ..Default::default()
    };
    let job_id = jobs::create_job(&mut *tx, &job_request)
        .await
        .map_err(|error| error.to_string())?;

    let priority = request.priority.unwrap_or(50).clamp(0, 100);
    let quality = normalize_quality_preference(request.quality_preference.as_deref());
    let allow_fallback = request.allow_fallback.unwrap_or(true);
    let mut position: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position), 0) FROM download_queue WHERE status = 'queued'",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|error| format!("Failed to resolve queue position: {error}"))?;

    let mut skipped_existing = 0_i64;
    for (track_id, item) in &resolved {
        let already: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM download_queue \
             WHERE track_id = ? AND status IN ('queued', 'downloading')",
        )
        .bind(*track_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| format!("Failed to check queued identity: {error}"))?;
        if already > 0 {
            skipped_existing += 1;
            continue;
        }

        position += 1;
        sqlx::query(
            r#"INSERT INTO download_queue (
                track_id, priority, quality_preference, requested_quality, status,
                progress_percent, retry_count, position, resumable,
                service_id, service_name, service_track_id,
                target_title, target_artist, target_album, target_isrc,
                smart_studio_origin, allow_fallback, job_id, created_at
            ) VALUES (?, ?, ?, ?, 'queued', 0.0, 0, ?, 1,
                      ?, ?, ?, ?, ?, ?, ?, 0, ?, ?, CURRENT_TIMESTAMP)"#,
        )
        .bind(*track_id)
        .bind(priority)
        .bind(&quality)
        .bind(&quality)
        .bind(position)
        .bind(request.service_id)
        .bind(&service_name)
        .bind(item.service_track_id.trim())
        .bind(Some(item.title.trim()))
        .bind(
            item.artist
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty()),
        )
        .bind(
            item.album
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty()),
        )
        .bind(
            item.isrc
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty()),
        )
        .bind(allow_fallback as i64)
        .bind(job_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| format!("Failed to enqueue catalog track: {error}"))?;
    }

    let skipped = skipped_existing + duplicate_input;
    let breakdown = serde_json::json!({
        "already_queued": skipped_existing,
        "duplicate_input": duplicate_input,
    });
    sqlx::query(
        "UPDATE download_jobs SET requested_count = ?, estimated_count = ?, \
         skipped_count = ?, skip_breakdown_json = ?, updated_at = CURRENT_TIMESTAMP \
         WHERE id = ?",
    )
    // `requested_count` incluye los repetidos de la petición, que también
    // suman en `skipped_count`.
    .bind(resolved.len() as i64 + duplicate_input)
    .bind(resolved.len() as i64)
    .bind(skipped)
    .bind(breakdown.to_string())
    .bind(job_id)
    .execute(&mut *tx)
    .await
    .map_err(|error| format!("Failed to update catalog job counters: {error}"))?;

    tx.commit()
        .await
        .map_err(|error| format!("Failed to commit catalog download: {error}"))?;

    tracing::info!(
        job_id = job_id,
        requested = resolved.len(),
        skipped = skipped,
        service = %service_name,
        "[create_catalog_download_job] job created"
    );

    Ok(CreateCatalogDownloadJobResponse {
        job_id,
        account_id,
        requested: resolved.len() as i64,
        skipped,
    })
}

/// Valida y normaliza la entrada. Un id de pista de proveedor vacío no es una
/// identidad: se rechaza antes de tocar la base.
fn validated_items(
    request: &CreateCatalogDownloadJobRequest,
) -> Result<Vec<CatalogDownloadItem>, String> {
    if request.items.is_empty() {
        return Err("InvalidRequest: at least one catalog item is required".to_string());
    }
    if request.items.len() > MAX_ITEMS {
        return Err(format!(
            "InvalidRequest: at most {MAX_ITEMS} catalog items per job"
        ));
    }
    let mut items = Vec::with_capacity(request.items.len());
    for item in &request.items {
        let service_track_id = item.service_track_id.trim();
        let title = item.title.trim();
        if service_track_id.is_empty() || title.is_empty() {
            return Err(
                "InvalidRequest: catalog items need a provider track id and a title".to_string(),
            );
        }
        items.push(CatalogDownloadItem {
            service_track_id: service_track_id.to_string(),
            title: title.to_string(),
            artist: item.artist.clone(),
            album: item.album.clone(),
            isrc: item.isrc.clone(),
            duration_ms: item.duration_ms,
        });
    }
    Ok(items)
}

/// Resuelve la cuenta que va a descargar y aplica la regla de derecho:
/// una cuenta sin streaming (Qobuz sirve previews de 30 s) o sin suscripción
/// vigente (#443) no encola nada.
async fn resolve_download_account(
    db: &DbPool,
    requested_account_id: Option<i64>,
    service_id: i64,
    service_name: &str,
) -> Result<i64, String> {
    let account_id = match requested_account_id {
        Some(id) => id,
        None => {
            let candidates =
                crate::commands::get_service_fallback_account_ids(db, service_name, None).await?;
            *candidates.first().ok_or_else(|| {
                format!("NoAccount: no enabled account for provider '{service_name}'")
            })?
        }
    };

    let query = format!(
        "SELECT a.service_id, COALESCE(a.credentials_invalid, 0), a.invalid_reason, \
                COALESCE(a.state, 'enabled'), a.streaming_entitled, {routes} \
         FROM accounts a WHERE a.id = ?",
        routes = crate::services::account_subscription::ROUTES_DOWNLOADS_SQL,
    );
    let row: Option<(i64, i64, Option<String>, String, Option<i64>, bool)> = sqlx::query_as(&query)
        .bind(account_id)
        .fetch_optional(db)
        .await
        .map_err(|error| format!("Failed to resolve download account: {error}"))?;

    let Some((
        account_service_id,
        credentials_invalid,
        invalid_reason,
        state,
        entitled,
        subscription_current,
    )) = row
    else {
        return Err(format!(
            "AccountNotFound: account {account_id} does not exist"
        ));
    };

    if account_service_id != service_id {
        return Err(format!(
            "AccountProviderMismatch: account {account_id} does not belong to provider '{service_name}'"
        ));
    }
    if credentials_invalid != 0 || invalid_reason.as_deref() == Some("logged_out") {
        return Err(format!(
            "AccountReconnectRequired: account {account_id} needs to be reconnected before downloading"
        ));
    }
    if state != "enabled" {
        return Err(format!(
            "AccountDisabled: account {account_id} is {state}; enable it to download"
        ));
    }
    if entitled == Some(0) {
        return Err(format!(
            "NotEntitled: account {account_id} has no streaming entitlement for '{service_name}'"
        ));
    }
    // #443: una suscripción caducada no recibe descargas, tampoco pedida a mano.
    if !subscription_current {
        return Err(format!(
            "SubscriptionExpired: account {account_id} has no current subscription for '{service_name}'"
        ));
    }

    Ok(account_id)
}

/// Reutiliza la pista enlazada a la identidad del proveedor o la materializa
/// con su `track_source`, igual que la importación por URL. No toca el ISRC de
/// biblioteca: la identidad canónica la decide el matcher, no una búsqueda.
async fn ensure_catalog_track(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    service_id: i64,
    item: &CatalogDownloadItem,
) -> Result<i64, String> {
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ? LIMIT 1",
    )
    .bind(service_id)
    .bind(&item.service_track_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| format!("Failed to look up catalog track: {error}"))?;
    if let Some(track_id) = existing {
        return Ok(track_id);
    }

    let track_id: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms, created_at) \
         VALUES (?, ?, CURRENT_TIMESTAMP) RETURNING id",
    )
    .bind(&item.title)
    .bind(item.duration_ms)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| format!("Failed to materialize catalog track: {error}"))?;

    if let Some(artist) = item
        .artist
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        sqlx::query("INSERT OR IGNORE INTO artists (name) VALUES (?)")
            .bind(artist)
            .execute(&mut **tx)
            .await
            .map_err(|error| format!("Failed to record catalog artist: {error}"))?;
        let artist_id: Option<i64> =
            sqlx::query_scalar("SELECT id FROM artists WHERE name = ? LIMIT 1")
                .bind(artist)
                .fetch_optional(&mut **tx)
                .await
                .map_err(|error| format!("Failed to resolve catalog artist: {error}"))?;
        if let Some(artist_id) = artist_id {
            sqlx::query(
                "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) \
                 VALUES (?, ?, 'primary')",
            )
            .bind(track_id)
            .bind(artist_id)
            .execute(&mut **tx)
            .await
            .map_err(|error| format!("Failed to link catalog artist: {error}"))?;
        }
    }

    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id, available) \
         VALUES (?, ?, ?, 1)",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(&item.service_track_id)
    .execute(&mut **tx)
    .await
    .map_err(|error| format!("Failed to link catalog source: {error}"))?;

    Ok(track_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> DbPool {
        let pool = crate::db::test_migrated_memory_pool().await;
        // 0002 already seeds `qobuz` with id 2 and `supports_download = 1`.
        let qobuz: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(qobuz, 2, "fixture assumes the seeded qobuz id");
        pool
    }

    async fn account(pool: &DbPool, id: i64, entitled: i64) -> i64 {
        sqlx::query(
            "INSERT INTO accounts (id, service_id, display_name, email, is_active, state, streaming_entitled) \
             VALUES (?, 2, 'a', 'a@test.invalid', 1, 'enabled', ?)",
        )
        .bind(id)
        .bind(entitled)
        .execute(pool)
        .await
        .unwrap();
        id
    }

    fn request(account_id: Option<i64>) -> CreateCatalogDownloadJobRequest {
        CreateCatalogDownloadJobRequest {
            service_id: 2,
            account_id,
            label: Some("Discovery".to_string()),
            quality_preference: Some("lossless".to_string()),
            allow_fallback: Some(true),
            priority: Some(60),
            items: vec![CatalogDownloadItem {
                service_track_id: "q-track-1".to_string(),
                title: "One More Time".to_string(),
                artist: Some("Daft Punk".to_string()),
                album: Some("Discovery".to_string()),
                isrc: None,
                duration_ms: Some(320_000),
            }],
        }
    }

    #[tokio::test]
    async fn creates_track_source_and_visible_job_with_queue_rows() {
        let pool = db().await;
        let account_id = account(&pool, 7, 1).await;

        let created = perform_create_catalog_download_job(&pool, &request(Some(account_id)))
            .await
            .unwrap();

        assert_eq!(created.requested, 1);
        assert_eq!(created.skipped, 0);
        let track_id: i64 = sqlx::query_scalar(
            "SELECT track_id FROM track_sources WHERE service_id = 2 AND service_track_id = 'q-track-1'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let (job_id, queue_job_id, service_track_id): (i64, i64, String) = sqlx::query_as(
            "SELECT dq.track_id, dq.job_id, dq.service_track_id FROM download_queue dq WHERE dq.track_id = ?",
        )
        .bind(track_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(job_id, track_id);
        assert_eq!(queue_job_id, created.job_id);
        assert_eq!(service_track_id, "q-track-1");

        let (requested, estimated, skipped, source): (i64, i64, i64, Option<String>) =
            sqlx::query_as(
                "SELECT requested_count, estimated_count, skipped_count, source_service \
                 FROM download_jobs WHERE id = ?",
            )
            .bind(created.job_id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((requested, estimated, skipped), (1, 1, 0));
        assert_eq!(source.as_deref(), Some("qobuz"));
    }

    #[tokio::test]
    async fn account_without_streaming_right_creates_nothing() {
        let pool = db().await;
        let account_id = account(&pool, 8, 0).await;

        let error = perform_create_catalog_download_job(&pool, &request(Some(account_id)))
            .await
            .unwrap_err();

        assert!(error.starts_with("NotEntitled:"), "typed error: {error}");
        let tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
            .fetch_one(&pool)
            .await
            .unwrap();
        let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM download_jobs")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((tracks, jobs), (0, 0));
    }

    #[tokio::test]
    async fn account_without_current_subscription_creates_nothing() {
        let pool = db().await;
        let account_id = account(&pool, 12, 1).await;
        crate::services::account_subscription::record_subscription(
            &pool,
            account_id,
            crate::services::account_subscription::SubscriptionStatus::Expired,
            None,
        )
        .await
        .unwrap();

        let error = perform_create_catalog_download_job(&pool, &request(Some(account_id)))
            .await
            .unwrap_err();
        assert!(
            error.starts_with("SubscriptionExpired:"),
            "typed error: {error}"
        );

        let error = perform_create_catalog_download_job(&pool, &request(None))
            .await
            .unwrap_err();
        assert!(error.starts_with("NoAccount:"), "typed error: {error}");
        let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM download_jobs")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(jobs, 0);
    }

    #[tokio::test]
    async fn provider_without_download_capacity_creates_nothing() {
        let pool = db().await;
        let account_id = account(&pool, 11, 1).await;
        // spotify is seeded with `supports_download = 0`.
        let spotify: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'spotify'")
            .fetch_one(&pool)
            .await
            .unwrap();

        let mut request = request(Some(account_id));
        request.service_id = spotify;
        let error = perform_create_catalog_download_job(&pool, &request)
            .await
            .unwrap_err();

        assert!(
            error.starts_with("ProviderDoesNotSupportDownload:"),
            "typed error: {error}"
        );
        let jobs: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM download_jobs")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(jobs, 0);
    }

    #[tokio::test]
    async fn same_provider_identity_reuses_the_track_and_skips_the_queued_row() {
        let pool = db().await;
        let account_id = account(&pool, 9, 1).await;

        let first = perform_create_catalog_download_job(&pool, &request(Some(account_id)))
            .await
            .unwrap();
        let second = perform_create_catalog_download_job(&pool, &request(Some(account_id)))
            .await
            .unwrap();

        let tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(tracks, 1, "provider identity is reused, never duplicated");
        assert_ne!(first.job_id, second.job_id);
        assert_eq!(second.skipped, 1);
        let skipped: i64 =
            sqlx::query_scalar("SELECT skipped_count FROM download_jobs WHERE id = ?")
                .bind(second.job_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(skipped, 1);
    }

    #[tokio::test]
    async fn reconnecting_account_and_unknown_provider_are_typed_errors() {
        let pool = db().await;
        let account_id = account(&pool, 10, 1).await;
        sqlx::query("UPDATE accounts SET credentials_invalid = 1 WHERE id = ?")
            .bind(account_id)
            .execute(&pool)
            .await
            .unwrap();

        let error = perform_create_catalog_download_job(&pool, &request(Some(account_id)))
            .await
            .unwrap_err();
        assert!(
            error.starts_with("AccountReconnectRequired:"),
            "typed error: {error}"
        );

        let mut unknown = request(Some(account_id));
        unknown.service_id = 99;
        let error = perform_create_catalog_download_job(&pool, &unknown)
            .await
            .unwrap_err();
        assert!(
            error.starts_with("UnknownProvider:"),
            "typed error: {error}"
        );
    }
}

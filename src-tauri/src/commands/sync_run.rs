//! Comandos IPC del contrato de sincronización (issue #65, ADR-0006): disparo
//! manual por cuenta (`start_sync_run`), cancelación (`cancel_sync_run`) y
//! consulta para la ficha de cuenta (`get_sync_run`, `list_sync_runs`).
//!
//! Este ticket cubre Qobuz con scope `favorites`; el resto de proveedores y
//! colecciones llegan con sus tickets y responden `Unsupported` — la UI no
//! promete colecciones que el contrato aún no recorre.

use crate::commands::AppState;
use crate::sync::job::{self, RunMeta};
use crate::sync::runs::{self, SyncRunRecord};
use crate::sync::source::SyncScope;
use crate::sync::QobuzLibrarySource;
use serde::Serialize;
use tauri::{AppHandle, State};

/// Respuesta de `start_sync_run`: el id de la corrida ya persistida en estado
/// `running` (criterio 1 del issue #65).
#[derive(Debug, Serialize)]
pub struct StartSyncRunResponse {
    pub run_id: i64,
    pub status: String,
}

/// Cobertura de una colección (eje de cobertura, decisión 5): reportado frente
/// a importado. `percent` es `None` cuando el total es desconocido o cero, de
/// modo que la UI nunca puede pintar un 100 % inventado.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SyncRunCollectionCoverage {
    pub collection: String,
    pub reported: Option<i64>,
    pub imported: i64,
    /// `reported` | `imported` | `unknown`.
    pub coverage: String,
    pub percent: Option<f64>,
}

/// Entrada del historial retenido: la fila persistida más el estado efectivo
/// del eje de ejecución.
///
/// `SyncRunRecord` es un tipo compartido y no se toca. El estado efectivo se
/// deriva al leer porque una corrida puede cerrarse sin errores registrados y
/// aun así dejar huecos de cobertura; el contrato la quiere parcial
/// (ADR-0006, decisión 5: «una corrida sin errores con huecos es parcial»).
#[derive(Debug, Serialize)]
pub struct SyncRunHistoryEntry {
    #[serde(flatten)]
    pub run: SyncRunRecord,
    pub effective_state: String,
}

/// Estado de una cuenta en dos ejes (ADR-0006, decisiones 5, 9 y 22): el estado
/// de la corrida más reciente describe la ejecución y la cobertura agregada
/// describe cuánto falta por colección. Nunca se mezclan.
#[derive(Debug, Serialize)]
pub struct AccountSyncStatus {
    pub account_id: i64,
    /// Eje de ejecución: estado efectivo de la corrida más reciente; `None` sin
    /// historial.
    pub run_state: Option<String>,
    /// Hay una fila `running` (incluye corridas huérfanas).
    pub has_running_run: bool,
    /// Eje de cobertura: última cobertura conocida por colección.
    pub collections: Vec<SyncRunCollectionCoverage>,
    /// Historial retenido (hasta 20), el más reciente primero.
    pub history: Vec<SyncRunHistoryEntry>,
}

/// Fila cruda de `sync_run_collections` antes de calcular el porcentaje.
#[derive(sqlx::FromRow)]
struct CollectionRow {
    collection: String,
    reported: Option<i64>,
    imported: i64,
    coverage: String,
}

impl From<CollectionRow> for SyncRunCollectionCoverage {
    fn from(row: CollectionRow) -> Self {
        let percent = coverage_percent(row.reported, row.imported);
        Self {
            collection: row.collection,
            reported: row.reported,
            imported: row.imported,
            coverage: row.coverage,
            percent,
        }
    }
}

/// Porcentaje solo cuando el proveedor publicó un total positivo. Un total
/// ausente o cero queda `None`: desconocido, nunca 100 % (regla derivada del
/// ADR-0006). Un importado mayor que el reportado se acota a 100.
fn coverage_percent(reported: Option<i64>, imported: i64) -> Option<f64> {
    match reported {
        Some(total) if total > 0 => {
            let percent = (imported as f64 / total as f64) * 100.0;
            Some((percent.clamp(0.0, 100.0) * 10.0).round() / 10.0)
        }
        _ => None,
    }
}

/// Orden estable de las colecciones en la ficha: el del contrato, no el
/// alfabético de la tabla.
const COLLECTION_ORDER: &str = "CASE collection \
    WHEN 'favorites' THEN 0 WHEN 'playlists' THEN 1 \
    WHEN 'albums' THEN 2 WHEN 'artists' THEN 3 ELSE 4 END";

/// Cobertura registrada por una corrida concreta, una fila por colección.
pub async fn list_run_collections(
    db: &sqlx::SqlitePool,
    run_id: i64,
) -> Result<Vec<SyncRunCollectionCoverage>, String> {
    let sql = format!(
        "SELECT collection, reported, imported, coverage
         FROM sync_run_collections WHERE run_id = ?
         ORDER BY {}",
        COLLECTION_ORDER
    );
    let rows: Vec<CollectionRow> = sqlx::query_as(&sql)
        .bind(run_id)
        .fetch_all(db)
        .await
        .map_err(|e| format!("sync run persistence error: {}", e))?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Cobertura agregada por cuenta: para cada colección manda la última corrida
/// que la recorrió. Sumar corridas duplicaría contadores; una colección que
/// ninguna corrida retenida tocó no aparece (su cobertura sigue desconocida).
pub async fn account_coverage(
    db: &sqlx::SqlitePool,
    account_id: i64,
    keep: i64,
) -> Result<Vec<SyncRunCollectionCoverage>, String> {
    let sql = format!(
        "SELECT collection, reported, imported, coverage
         FROM (
             SELECT c.collection, c.reported, c.imported, c.coverage,
                    ROW_NUMBER() OVER (
                        PARTITION BY c.collection
                        ORDER BY r.started_at DESC, r.id DESC
                    ) AS rn
             FROM sync_run_collections c
             JOIN sync_runs r ON r.id = c.run_id
             WHERE r.account_id = ?
               AND r.id IN (
                   SELECT id FROM sync_runs WHERE account_id = ?
                   ORDER BY started_at DESC, id DESC LIMIT ?
               )
         )
         WHERE rn = 1
         ORDER BY {}",
        COLLECTION_ORDER
    );
    let rows: Vec<CollectionRow> = sqlx::query_as(&sql)
        .bind(account_id)
        .bind(account_id)
        .bind(keep)
        .fetch_all(db)
        .await
        .map_err(|e| format!("sync run persistence error: {}", e))?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Corridas retenidas que dejaron huecos de cobertura (reportado > importado).
/// Es la evidencia con la que se corrige al leer el estado de una corrida
/// cerrada sin errores registrados (ADR-0006, decisión 5).
async fn runs_with_gaps(
    db: &sqlx::SqlitePool,
    account_id: i64,
    keep: i64,
) -> Result<Vec<i64>, String> {
    sqlx::query_scalar(
        "SELECT DISTINCT c.run_id
         FROM sync_run_collections c
         WHERE c.reported IS NOT NULL
           AND c.imported < c.reported
           AND c.run_id IN (
               SELECT id FROM sync_runs WHERE account_id = ?
               ORDER BY started_at DESC, id DESC LIMIT ?
           )",
    )
    .bind(account_id)
    .bind(keep)
    .fetch_all(db)
    .await
    .map_err(|e| format!("sync run persistence error: {}", e))
}

fn effective_state(run: &SyncRunRecord, gaps: &[i64]) -> String {
    if run.status == "completed" && gaps.contains(&run.id) {
        "partial".to_string()
    } else {
        run.status.clone()
    }
}

/// Estado de una cuenta en dos ejes con su historial retenido: lo que consume
/// la ficha y lo que prueban las suites de integración sin pasar por Tauri.
pub async fn account_sync_status(
    db: &sqlx::SqlitePool,
    account_id: i64,
) -> Result<AccountSyncStatus, String> {
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE id = ?")
        .bind(account_id)
        .fetch_one(db)
        .await
        .map_err(|e| format!("sync run lookup error: {}", e))?;
    if exists == 0 {
        return Err(format!(
            "AccountNotFound: account {} does not exist",
            account_id
        ));
    }

    let keep = runs::KEEP_RUNS_PER_ACCOUNT;
    let runs_in_window = runs::list_runs(db, account_id, keep).await?;
    let gaps = runs_with_gaps(db, account_id, keep).await?;
    let history: Vec<SyncRunHistoryEntry> = runs_in_window
        .into_iter()
        .map(|run| {
            let effective_state = effective_state(&run, &gaps);
            SyncRunHistoryEntry {
                run,
                effective_state,
            }
        })
        .collect();
    let run_state = history.first().map(|entry| entry.effective_state.clone());
    let has_running_run = runs::has_running_run(db, account_id).await?;
    let collections = account_coverage(db, account_id, keep).await?;

    Ok(AccountSyncStatus {
        account_id,
        run_state,
        has_running_run,
        collections,
        history,
    })
}

/// Respuesta de `cancel_sync_run`.
#[derive(Debug, Serialize)]
pub struct CancelSyncRunResponse {
    /// `true` si la petición de cancelación quedó registrada.
    pub cancel_requested: bool,
    /// Estado de la fila tras la petición (`running` si el job atenderá la
    /// bandera en el límite de página; `cancelled` si la corrida estaba
    /// huérfana y se cerró aquí).
    pub status: String,
}

async fn service_of_account(
    db: &sqlx::SqlitePool,
    account_id: i64,
) -> Result<(String, i64), String> {
    sqlx::query_as(
        "SELECT s.name, s.id FROM accounts a JOIN services s ON s.id = a.service_id WHERE a.id = ?",
    )
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("sync run lookup error: {}", e))?
    .ok_or_else(|| format!("SyncRunNotFound: account {} does not exist", account_id))
}

/// «Sync favorites» no importa lo que la cuenta tiene apagado.
pub(crate) fn ensure_favorites_enabled(
    profile: &crate::sync::profile::SyncProfile,
) -> Result<(), String> {
    if profile.collections.favorites {
        return Ok(());
    }
    Err("Favorites are turned off for this account. Turn them on in its Sync profile, then try again."
        .to_string())
}

#[tauri::command]
pub async fn start_sync_run(
    state: State<'_, AppState>,
    app: AppHandle,
    account_id: i64,
    scope: String,
) -> Result<StartSyncRunResponse, String> {
    let db = state.db.clone();
    let (service_name, service_id) = service_of_account(&db, account_id).await?;

    // #85 ciclo de vida: una cuenta desactivada o archivada no sincroniza,
    // tampoco por el contrato de corridas; el error nombra el estado para que
    // la ficha pueda ofrecer reactivar.
    crate::commands::accounts::ensure_account_can_sync(&db, account_id).await?;

    // Este ticket es el corte vertical de Qobuz + favoritos; el resto de
    // proveedores y colecciones siguen por el camino antiguo hasta sus tickets.
    if service_name != "qobuz" {
        return Err(format!(
            "Unsupported: SyncRun for {} arrives with its own ticket ({}; this is the Qobuz cut)",
            service_name, service_name
        ));
    }
    let scope_parsed = SyncScope::parse(&scope.trim())
        .ok_or_else(|| format!("Unsupported: unknown sync scope '{}'", scope.trim()))?;
    if scope_parsed != SyncScope::Favorites {
        return Err(format!(
            "Unsupported: sync scope '{}' is not part of the Qobuz cut yet (issue #65)",
            scope.trim()
        ));
    }

    if runs::has_running_run(&db, account_id).await? {
        return Err(
            "SyncRunBusy: a sync run is already active for this account; cancel it or wait"
                .to_string(),
        );
    }

    // Perfil resuelto (issue #69): la corrida registra el modo del perfil
    // efectivo. `import_only` importa y `mirror_quarantine` además concilia al
    // final del barrido (T07/#413); la fila afirma solo lo que el job ejecuta.
    // El espejo estricto y el bidireccional siguen sin motor. El toggle de
    // participación NO se consulta aquí: «sync ahora» siempre puede forzar una
    // corrida aunque la cuenta esté pausada (ADR-0006, decisión 4).
    let profile = crate::sync::profile::load_sync_profile(&db, account_id).await?;
    ensure_favorites_enabled(&profile)?;
    let run_id = runs::insert_running_run(
        &db,
        account_id,
        service_id,
        scope_parsed,
        profile.mode.as_str(),
    )
    .await?;

    let meta = RunMeta {
        run_id,
        account_id,
        service: service_name.clone(),
        scope: scope_parsed.as_str().to_string(),
    };
    let cancel = job::register_live_run(run_id);
    let db_for_job = db.clone();

    tauri::async_runtime::spawn(async move {
        // Solo favoritos: el alcance del corte. Sin red en tests vía el
        // proveedor falso o la costura SYNCIFY_QOBUZ_API_BASE (PR #298).
        let prefs = crate::commands::ImportPreferences {
            service_name: service_name.clone(),
            favorite_tracks: true,
            favorite_albums: false,
            favorite_artists: false,
            playlists: false,
            purchases: false,
            library_history: false,
            // Las apariciones son evidencia de playlists: su ticket llega con
            // el corte de playlists (seam 1 del spec).
            include_appearances: false,
            force_retry_unavailable: false,
            only_playlist_ids: None,
            reopen_deleted_mixes: false,
        };

        let result =
            execute_qobuz_favorites_run(&db_for_job, &meta, service_id, &prefs, &app, cancel).await;

        if let Err(error) = result {
            // El job ya cerró su fila con `failed`; aquí solo queda el trazo
            // del error de entorno que impidió llegar a la corrida.
            tracing::error!("sync run {} failed: {}", meta.run_id, error);
        }
    });

    Ok(StartSyncRunResponse {
        run_id,
        status: "running".to_string(),
    })
}

/// Resuelve las credenciales descifradas de una corrida ya insertada (#653).
///
/// Cualquier fallo (lectura de BD, descifrado o JSON mal formado) cierra la
/// corrida como `failed`, la desregistra del mapa de vivas y emite el evento
/// terminal antes de devolver el error: nunca queda una fila `running` sin
/// dueño. Es independiente de Tauri para poder probarse sin red ni ventana.
pub async fn load_run_credentials<R: crate::sync::events::SyncRunEmitter>(
    db: &sqlx::SqlitePool,
    meta: &RunMeta,
    run_emitter: &R,
) -> Result<serde_json::Value, String> {
    let started = std::time::Instant::now();
    let failed = |message: String| {
        let elapsed = started.elapsed().as_millis() as u64;
        async move {
            job::fail_run(db, meta, run_emitter, &message, 0, 0, None, 1, elapsed).await;
            Err(message)
        }
    };

    let creds_json: Option<(String,)> =
        match sqlx::query_as("SELECT credentials_json FROM accounts WHERE id = ?")
            .bind(meta.account_id)
            .fetch_optional(db)
            .await
        {
            Ok(row) => row,
            Err(e) => {
                return failed(format!(
                    "Database error loading credentials for account {}: {}",
                    meta.account_id, e
                ))
                .await
            }
        };

    let decrypted = match creds_json {
        Some((c,)) if !c.trim().is_empty() => match crate::crypto::decrypt(&c) {
            Ok(plain) => plain,
            Err(e) => {
                return failed(format!(
                    "RequiresAuth: Cannot decrypt credentials for account {}: {}",
                    meta.account_id, e
                ))
                .await
            }
        },
        _ => {
            return failed(format!(
                "RequiresAuth: Credentials missing for account {}",
                meta.account_id
            ))
            .await
        }
    };
    match serde_json::from_str(&decrypted) {
        Ok(creds) => Ok(creds),
        Err(e) => failed(format!("RequiresAuth: Malformed credentials JSON: {}", e)).await,
    }
}

/// Ejecuta la corrida real de Qobuz + favoritos: resuelve la credencial
/// almacenada, toma los mismos candados de escritor que el orquestador y
/// corre el job genérico sobre el adaptador Qobuz. Cualquier fallo previo a
/// la corrida cierra la fila como `failed` (criterio 3: credencial inválida →
/// failed).
async fn execute_qobuz_favorites_run(
    db: &sqlx::SqlitePool,
    meta: &RunMeta,
    service_id: i64,
    prefs: &crate::commands::ImportPreferences,
    app: &AppHandle,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<(), String> {
    let started = std::time::Instant::now();

    let creds = load_run_credentials(db, meta, app).await?;

    let token =
        match crate::commands::service::resolve_qobuz_user_auth_token(db, meta.account_id, &creds)
            .await
        {
            Ok(token) => token,
            Err(err_msg) => {
                let elapsed = started.elapsed().as_millis() as u64;
                job::fail_run(db, meta, app, &err_msg, 0, 0, None, 1, elapsed).await;
                return Err(err_msg);
            }
        };

    let app_id = std::env::var("QOBUZ_APP_ID")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string());
    let app_secret = std::env::var("QOBUZ_APP_SECRET")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_SECRET.to_string());
    let client = crate::services::QobuzClient::new_with_token(app_id, app_secret, token);

    // Mismos candados que el orquestador: un sync del camino antiguo y una
    // corrida SyncRun no pueden escribir la misma cuenta a la vez. La puerta
    // por servicio (#78, ADR-0006 decisión 31) encola además esta corrida
    // detrás de cualquier otra cuenta del mismo servicio, igual que el
    // orquestador; servicios distintos siguen en paralelo.
    let _service_sync_guard =
        crate::services::concurrency_manager::acquire_service_sync_gate(&meta.service).await;
    let _sync_writer_guard =
        match crate::db::SyncWriterLock::acquire(db, &meta.service, meta.account_id).await {
            Ok(guard) => Some(guard),
            Err(error) => {
                let message = if error.starts_with("Ya existe una sincronización de ") {
                    "SyncWriterBusy: another sync is writing this account; retry after it finishes"
                        .to_string()
                } else {
                    error
                };
                let elapsed = started.elapsed().as_millis() as u64;
                job::fail_run(db, meta, app, &message, 0, 0, None, 1, elapsed).await;
                return Err(message);
            }
        };

    let source = QobuzLibrarySource::new(&client);
    let result =
        job::run_favorites_job(db, meta, service_id, &source, prefs, Some(app), app, cancel).await;
    match result {
        Ok(outcome) => {
            tracing::info!(
                "sync run {} finished: {} (imported {})",
                meta.run_id,
                outcome.status,
                outcome.imported_total
            );
            Ok(())
        }
        Err(error) => Err(error),
    }
}

#[tauri::command]
pub async fn cancel_sync_run(
    state: State<'_, AppState>,
    run_id: i64,
) -> Result<CancelSyncRunResponse, String> {
    let db = state.db.clone();

    // Corrida viva: la bandera se marca y el job atiende en el límite de
    // página conservando lo importado (criterio 2).
    if job::request_cancel(run_id) {
        return Ok(CancelSyncRunResponse {
            cancel_requested: true,
            status: "running".to_string(),
        });
    }

    // Corrida huérfana (cierre brusco): la fila sigue `running` sin nadie que
    // la atienda; se cierra como cancelled aquí mismo.
    let record = runs::get_run(&db, run_id)
        .await?
        .ok_or_else(|| format!("SyncRunNotFound: no sync run with id {}", run_id))?;
    if record.status == "running" {
        runs::finish_run(
            &db,
            run_id,
            "cancelled",
            record.reported_total,
            record.imported_total,
            record.error_count,
        )
        .await?;
        return Ok(CancelSyncRunResponse {
            cancel_requested: true,
            status: "cancelled".to_string(),
        });
    }

    Ok(CancelSyncRunResponse {
        cancel_requested: false,
        status: record.status,
    })
}

#[tauri::command]
pub async fn get_sync_run(
    state: State<'_, AppState>,
    run_id: i64,
) -> Result<SyncRunRecord, String> {
    runs::get_run(&state.db, run_id)
        .await?
        .ok_or_else(|| format!("SyncRunNotFound: no sync run with id {}", run_id))
}

#[tauri::command]
pub async fn list_sync_runs(
    state: State<'_, AppState>,
    account_id: i64,
    limit: Option<u32>,
) -> Result<Vec<SyncRunRecord>, String> {
    let limit = limit
        .unwrap_or(runs::KEEP_RUNS_PER_ACCOUNT as u32)
        .clamp(1, 50) as i64;
    runs::list_runs(&state.db, account_id, limit).await
}

/// Estado de la cuenta en dos ejes con su historial retenido (issue #71): la
/// ficha de cuenta pide una sola vez el estado de la corrida, la cobertura
/// agregada por colección y las últimas 20 corridas. Los contadores se filtran
/// por `account_id` en la consulta: los datos de otra cuenta no entran.
#[tauri::command]
pub async fn get_account_sync_status(
    state: State<'_, AppState>,
    account_id: i64,
) -> Result<AccountSyncStatus, String> {
    account_sync_status(&state.db, account_id).await
}

/// Cobertura por colección de una corrida concreta (eje de cobertura). La ficha
/// la carga al expandir una entrada del historial; un total ausente viaja como
/// `percent: null`, nunca como 100 %.
#[tauri::command]
pub async fn get_sync_run_coverage(
    state: State<'_, AppState>,
    run_id: i64,
) -> Result<Vec<SyncRunCollectionCoverage>, String> {
    runs::get_run(&state.db, run_id)
        .await?
        .ok_or_else(|| format!("SyncRunNotFound: no sync run with id {}", run_id))?;
    list_run_collections(&state.db, run_id).await
}

#[cfg(test)]
mod favorites_switch_tests {
    use super::ensure_favorites_enabled;
    use crate::sync::profile::{
        load_sync_profile, save_account_profile, SyncCollections, SyncProfileUpdate,
    };

    #[tokio::test]
    async fn sync_favorites_refuses_an_account_with_favorites_off() {
        let db = crate::db::test_migrated_memory_pool().await;
        let account: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, email, is_active) \
             SELECT id, 'a@example.invalid', 1 FROM services WHERE name = 'qobuz' RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let profile = load_sync_profile(&db, account).await.unwrap();
        assert!(ensure_favorites_enabled(&profile).is_ok());

        let off = SyncProfileUpdate {
            enabled: true,
            mode: None,
            interval_hours: None,
            collections: Some(SyncCollections {
                favorites: false,
                ..SyncCollections::all()
            }),
        };
        let profile = save_account_profile(&db, account, &off).await.unwrap();
        assert!(ensure_favorites_enabled(&profile).is_err());
    }
}

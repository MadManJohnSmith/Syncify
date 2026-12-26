//! Granularidad del sync manual (issue #78, ADR-0006 decisiones 25 y 31).
//!
//! Tres alcances, todos por el orquestador común
//! (`perform_sync_service_with_emitter`):
//!
//! - **cuenta**: las colecciones que el servicio tiene activadas;
//! - **colección**: solo favoritos, solo playlists, solo álbumes o solo
//!   artistas de una cuenta;
//! - **playlist individual**: el listado de playlists se recorre, pero solo se
//!   expande la pedida, en cada cuenta que la aporta.
//!
//! El encolado no vive aquí: la cola por servicio del scheduler
//! (`sync_scheduler::request_manual_turn`) y la puerta del orquestador
//! serializan las peticiones del mismo servicio y dejan correr en paralelo las
//! de servicios distintos. Lo que este módulo decide es el alcance: qué
//! preferencias ve la corrida y qué colecciones puede certificar al terminar
//! (`ImportPreferences::swept_count_collections`).

use crate::commands::{
    perform_get_service_import_preferences, perform_sync_service_with_emitter, AppState,
    ImportPreferences, ServiceSyncResult, SyncProgressEmitter,
};
use crate::sync::source::SyncScope;
use serde::Serialize;
use tauri::State;

/// Alcance de una petición manual sobre una cuenta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualSyncScope {
    Account,
    Collection(SyncScope),
}

impl ManualSyncScope {
    /// `account` o el literal de una colección del contrato.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let raw = raw.trim();
        if raw == "account" {
            return Ok(ManualSyncScope::Account);
        }
        SyncScope::parse(raw)
            .map(ManualSyncScope::Collection)
            .ok_or_else(|| format!("Unsupported: unknown sync scope '{}'", raw))
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            ManualSyncScope::Account => "account",
            ManualSyncScope::Collection(scope) => scope.as_str(),
        }
    }
}

/// Alcance del refresco de una playlist en el resultado.
pub const PLAYLIST_SCOPE: &str = "playlist";

/// Colecciones que un proveedor no expone: pedirlas sería simular una
/// colección que no existe (ADR-0006, decisión 7). SoundCloud solo publica
/// likes y playlists propias; el importador de Apple Music no recorre
/// artistas.
fn collection_unsupported(service: &str, scope: SyncScope) -> bool {
    matches!(
        (service, scope),
        ("soundcloud", SyncScope::Albums)
            | ("soundcloud", SyncScope::Artists)
            | ("apple_music", SyncScope::Artists)
    )
}

/// Proveedores cuyo importador de playlists no admite expandir una sola.
fn playlist_refresh_unsupported(service: &str) -> bool {
    service == "apple_music"
}

/// Preferencias de la corrida para un alcance. La cuenta conserva las del
/// servicio; una colección enciende solo su interruptor (y nada de compras ni
/// historial). Las apariciones siguen la preferencia del servicio porque son
/// evidencia de playlists, no una colección aparte.
pub fn scoped_preferences(base: ImportPreferences, scope: ManualSyncScope) -> ImportPreferences {
    let collection = match scope {
        ManualSyncScope::Account => return base,
        ManualSyncScope::Collection(collection) => collection,
    };
    ImportPreferences {
        favorite_tracks: collection == SyncScope::Favorites,
        playlists: collection == SyncScope::Playlists,
        favorite_albums: collection == SyncScope::Albums,
        favorite_artists: collection == SyncScope::Artists,
        purchases: false,
        library_history: false,
        only_playlist_ids: None,
        reopen_deleted_mixes: false,
        ..base
    }
}

/// Preferencias para refrescar solo estas playlists del proveedor.
pub fn playlist_preferences(
    base: ImportPreferences,
    provider_playlist_ids: Vec<String>,
) -> ImportPreferences {
    ImportPreferences {
        favorite_tracks: false,
        playlists: true,
        favorite_albums: false,
        favorite_artists: false,
        purchases: false,
        library_history: false,
        only_playlist_ids: Some(provider_playlist_ids),
        ..base
    }
}

async fn service_of_account(db: &sqlx::SqlitePool, account_id: i64) -> Result<String, String> {
    let name: Option<String> = sqlx::query_scalar(
        "SELECT s.name FROM accounts a JOIN services s ON s.id = a.service_id WHERE a.id = ?",
    )
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Account lookup error: {}", e))?;
    name.map(|n| n.to_lowercase())
        .ok_or_else(|| format!("AccountNotFound: account {} does not exist", account_id))
}

/// Lanza la corrida por el orquestador pidiendo turno a la cola por servicio
/// del scheduler (`sync_scheduler::request_manual_turn`, #463): si el servicio
/// ya tiene una corrida activa, la petición avisa con la fase `queued` y espera
/// su turno sin cancelar a la que corre (ADR-0006, decisión 31).
async fn run_or_queue<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    service: &str,
    account_id: i64,
    prefs: ImportPreferences,
    emitter: Option<&E>,
) -> Result<ServiceSyncResult, String> {
    crate::sync_scheduler::request_manual_turn(
        service,
        Some(account_id),
        emitter,
        // En el montón: el futuro del sync no cabe con holgura en la pila de
        // 2 MiB de un hilo de tokio.
        Box::pin(perform_sync_service_with_emitter(
            db,
            service,
            Some(account_id),
            Some(prefs),
            emitter,
        )),
    )
    .await
}

/// «Auto-import library» (#782): al conectar o reconectar una cuenta se
/// importan las colecciones que el servicio tiene activas en Ajustes
/// (favoritos, álbumes, artistas y playlists). Devuelve `Ok(None)` sin pedir
/// nada al proveedor si el servicio lo tiene apagado, si no queda ninguna
/// colección activa o si la cuenta no participa en las corridas automáticas.
pub async fn perform_auto_import_after_login<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    account_id: i64,
    emitter: Option<&E>,
) -> Result<Option<ServiceSyncResult>, String> {
    let service = service_of_account(db, account_id).await?;
    // Sin fila (servicios fuera de la lista de prioridad) vale la fábrica:
    // activado.
    let enabled: Option<bool> = sqlx::query_scalar(
        "SELECT auto_import_enabled FROM service_preferences WHERE LOWER(service_name) = ?",
    )
    .bind(&service)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database error reading auto-import: {}", e))?;
    if !enabled.unwrap_or(true)
        || !crate::sync::profile::is_account_participating(db, account_id).await?
    {
        return Ok(None);
    }
    let mut prefs = perform_get_service_import_preferences(db, &service).await?;
    crate::sync::profile::apply_account_collections(db, account_id, &mut prefs).await?;
    if !(prefs.favorite_tracks
        || prefs.favorite_albums
        || prefs.favorite_artists
        || prefs.playlists)
    {
        return Ok(None);
    }
    // En el montón: el futuro del sync es enorme y, sumado a las consultas
    // previas, desborda la pila de 2 MiB de un hilo de tokio.
    Box::pin(perform_sync_account_scope(
        db,
        account_id,
        ManualSyncScope::Account,
        emitter,
    ))
    .await
    .map(Some)
}

/// Sincroniza una cuenta con el alcance pedido. La participación de la
/// cuenta no se consulta: un sync manual siempre puede forzar una corrida
/// (ADR-0006, decisión 4).
pub async fn perform_sync_account_scope<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    account_id: i64,
    scope: ManualSyncScope,
    emitter: Option<&E>,
) -> Result<ServiceSyncResult, String> {
    let service = service_of_account(db, account_id).await?;
    if let ManualSyncScope::Collection(collection) = scope {
        if collection_unsupported(&service, collection) {
            return Err(format!(
                "Unsupported: {} does not expose the {} collection",
                service,
                collection.as_str()
            ));
        }
    }
    let mut base = perform_get_service_import_preferences(db, &service).await?;
    if scope == ManualSyncScope::Account {
        crate::sync::profile::apply_account_collections(db, account_id, &mut base).await?;
    }
    let prefs = scoped_preferences(base, scope);
    let mut result = run_or_queue(db, &service, account_id, prefs, emitter).await?;
    result.scope = Some(scope.as_str().to_string());
    Ok(result)
}

/// Una fuente remota de la playlist: la cuenta que la aporta y su id en el
/// proveedor.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct PlaylistRefreshTarget {
    pub account_id: i64,
    pub service: String,
    pub provider_playlist_id: String,
}

/// Fuentes remotas de una playlist local. Una playlist canónica puede tener
/// varias (ADR-0006, decisión 34); las filas legadas sin `playlist_sources`
/// aportan la suya desde `playlists`.
pub async fn playlist_refresh_targets(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
) -> Result<Vec<PlaylistRefreshTarget>, String> {
    let live: Option<i64> =
        sqlx::query_scalar("SELECT id FROM playlists WHERE id = ? AND deleted_at IS NULL")
            .bind(playlist_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Playlist lookup error: {}", e))?;
    if live.is_none() {
        return Err(format!(
            "PlaylistNotFound: playlist {} does not exist",
            playlist_id
        ));
    }
    sqlx::query_as(
        "SELECT ps.account_id AS account_id, LOWER(s.name) AS service,
                TRIM(ps.service_playlist_id) AS provider_playlist_id
         FROM playlist_sources ps
         JOIN accounts a ON a.id = ps.account_id
         JOIN services s ON s.id = a.service_id
         WHERE ps.playlist_id = ? AND TRIM(ps.service_playlist_id) <> ''
         UNION
         SELECT p.account_id, LOWER(s.name), TRIM(p.service_playlist_id)
         FROM playlists p
         JOIN accounts a ON a.id = p.account_id
         JOIN services s ON s.id = a.service_id
         WHERE p.id = ? AND TRIM(IFNULL(p.service_playlist_id, '')) <> ''
         ORDER BY 1, 3",
    )
    .bind(playlist_id)
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Playlist source lookup error: {}", e))
}

/// Resultado del refresco en una cuenta.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PlaylistSourceRefresh {
    pub account_id: i64,
    pub service: String,
    /// `completed` | `partial` | `failed` | `unsupported`.
    pub status: String,
    pub message: String,
    /// Playlists expandidas en esta cuenta (0 si el proveedor ya no la lista).
    pub playlists_refreshed: u64,
    pub tracks_imported: u64,
    pub errors: Vec<String>,
}

/// Resultado del refresco de una playlist en todas sus fuentes.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PlaylistRefreshResult {
    pub playlist_id: i64,
    pub scope: String,
    pub sources: Vec<PlaylistSourceRefresh>,
}

fn source_outcome(
    account_id: i64,
    service: &str,
    result: ServiceSyncResult,
) -> PlaylistSourceRefresh {
    let mut errors = result.errors;
    if result.playlists_total == 0 {
        errors.push(format!(
            "PlaylistNotFound: {} no longer lists this playlist for account {}",
            service, account_id
        ));
    }
    let status = if result.playlists_total == 0 || !result.success {
        "failed"
    } else if errors.is_empty() {
        "completed"
    } else {
        "partial"
    };
    PlaylistSourceRefresh {
        account_id,
        service: service.to_string(),
        status: status.to_string(),
        message: result.message,
        playlists_refreshed: result.playlists_total,
        tracks_imported: result.imported_tracks_total,
        errors,
    }
}

/// PL08 (#161): un refresco que termina bien pero no encontró la playlist en
/// el listado del proveedor significa que la fuente desapareció. Una corrida
/// con errores no demuestra ausencia (pudo fallar una página), así que no se
/// marca. La playlist local se conserva como huérfana.
fn refresh_reports_missing_source(result: &ServiceSyncResult) -> bool {
    result.success && result.playlists_total == 0 && result.errors.is_empty()
}

/// Refresca una playlist en cada cuenta que la aporta, sin barrer esas
/// cuentas. Las fuentes de servicios distintos corren en paralelo; las del
/// mismo servicio esperan su turno en la puerta del orquestador.
pub async fn perform_refresh_playlist<E: SyncProgressEmitter + Sync>(
    db: &sqlx::SqlitePool,
    playlist_id: i64,
    emitter: Option<&E>,
) -> Result<PlaylistRefreshResult, String> {
    let targets = playlist_refresh_targets(db, playlist_id).await?;
    if targets.is_empty() {
        return Err(format!(
            "NotRemote: playlist {} has no provider source to refresh",
            playlist_id
        ));
    }

    // Una corrida por cuenta, con todos los ids que esa cuenta aporta.
    let mut by_account: Vec<(i64, String, Vec<String>)> = Vec::new();
    for target in targets {
        match by_account
            .iter_mut()
            .find(|(id, _, _)| *id == target.account_id)
        {
            Some((_, _, ids)) => ids.push(target.provider_playlist_id),
            None => by_account.push((
                target.account_id,
                target.service,
                vec![target.provider_playlist_id],
            )),
        }
    }

    let runs = by_account.into_iter().map(|(account_id, service, ids)| async move {
        if playlist_refresh_unsupported(&service) {
            return PlaylistSourceRefresh {
                account_id,
                service: service.clone(),
                status: "unsupported".to_string(),
                message: format!(
                    "{} cannot refresh a single playlist yet; sync the playlists collection instead",
                    service
                ),
                playlists_refreshed: 0,
                tracks_imported: 0,
                errors: Vec::new(),
            };
        }
        let outcome = async {
            let base = perform_get_service_import_preferences(db, &service).await?;
            let prefs = playlist_preferences(base, ids);
            run_or_queue(db, &service, account_id, prefs, emitter).await
        }
        .await;
        match outcome {
            Ok(result) => {
                if refresh_reports_missing_source(&result) {
                    let reason = format!(
                        "{} no longer lists this playlist for account {}",
                        service, account_id
                    );
                    if let Err(error) =
                        crate::services::playlist_canonical::mark_playlist_source_orphaned(
                            db, playlist_id, account_id, &reason,
                        )
                        .await
                    {
                        tracing::warn!(
                            playlist_id,
                            account_id,
                            %error,
                            "no se pudo marcar la playlist huérfana tras el refresco"
                        );
                    }
                }
                source_outcome(account_id, &service, result)
            }
            Err(error) => PlaylistSourceRefresh {
                account_id,
                service: service.clone(),
                status: "failed".to_string(),
                message: error.clone(),
                playlists_refreshed: 0,
                tracks_imported: 0,
                errors: vec![error],
            },
        }
    });
    let sources = futures::future::join_all(runs).await;

    Ok(PlaylistRefreshResult {
        playlist_id,
        scope: PLAYLIST_SCOPE.to_string(),
        sources,
    })
}

/// Resultado de importar un mix de Tidal por URL.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TidalMixImport {
    pub playlist_id: i64,
    pub name: String,
    pub track_count: i64,
    /// La playlist ya existía: se puso al día en vez de crear otra.
    pub already_imported: bool,
    /// La lista de pistas cambió con esta importación.
    pub changed: bool,
    /// Pistas que no entraron y avisos, con su motivo.
    pub problems: Vec<String>,
}

/// Cuenta con la que se lee el mix: la que ya lo importó, si sigue activa, o
/// la cuenta activa de Tidal.
async fn tidal_mix_account(
    db: &sqlx::SqlitePool,
    service_playlist_id: &str,
) -> Result<i64, String> {
    sqlx::query_scalar(
        "SELECT a.id FROM accounts a
         JOIN services s ON s.id = a.service_id
         WHERE LOWER(s.name) = 'tidal' AND a.is_active = 1
         ORDER BY EXISTS (SELECT 1 FROM playlist_sources ps
                          WHERE ps.account_id = a.id AND ps.service_playlist_id = ?) DESC,
                  a.id DESC
         LIMIT 1",
    )
    .bind(service_playlist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Account lookup error: {}", e))?
    .ok_or_else(|| "Connect a Tidal account in Accounts to import this mix.".to_string())
}

async fn live_playlist_by_source(
    db: &sqlx::SqlitePool,
    account_id: i64,
    service_playlist_id: &str,
) -> Result<Option<(i64, String)>, String> {
    sqlx::query_as(
        "SELECT p.id, p.name FROM playlists p
         JOIN playlist_sources ps ON ps.playlist_id = p.id
         WHERE ps.account_id = ? AND ps.service_playlist_id = ? AND p.deleted_at IS NULL",
    )
    .bind(account_id)
    .bind(service_playlist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Playlist lookup error: {}", e))
}

/// Importa un mix de Tidal como playlist. Importar otra vez el mismo mix pone
/// al día su playlist según el modo de conflicto; no crea una copia.
pub async fn perform_import_tidal_mix<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    url: &str,
    emitter: Option<&E>,
) -> Result<TidalMixImport, String> {
    use crate::services::playlist_canonical::read_playlist_track_ids;

    let mix_id = crate::services::tidal_mix::parse_mix_url(url)?;
    let source_id = crate::services::tidal_mix::mix_playlist_id(&mix_id);
    let account_id = tidal_mix_account(db, &source_id).await?;
    let before = match live_playlist_by_source(db, account_id, &source_id).await? {
        Some((id, _)) => Some(read_playlist_track_ids(db, id).await?),
        None => None,
    };

    let base = perform_get_service_import_preferences(db, "tidal").await?;
    let prefs = ImportPreferences {
        reopen_deleted_mixes: true,
        ..playlist_preferences(base, vec![source_id.clone()])
    };
    let result = run_or_queue(db, "tidal", account_id, prefs, emitter).await?;

    let imported = live_playlist_by_source(db, account_id, &source_id).await?;
    let (Some((playlist_id, name)), true) = (imported, result.playlists_total > 0) else {
        return Err(if result.errors.is_empty() {
            result.message
        } else {
            result.errors.join("; ")
        });
    };
    let after = read_playlist_track_ids(db, playlist_id).await?;
    let mut problems = result.errors;
    problems.extend(result.warnings);
    Ok(TidalMixImport {
        playlist_id,
        name,
        track_count: after.len() as i64,
        already_imported: before.is_some(),
        changed: before.as_ref() != Some(&after),
        problems,
    })
}

/// Servicio e id de playlist de una URL de Spotify, Qobuz, Tidal o Deezer.
/// Admite prefijos de idioma (`/intl-es/`, `/es-es/`) y el slug de la tienda de
/// Qobuz (`/playlists/<nombre>/<id>`).
pub fn parse_playlist_url(raw: &str) -> Result<(&'static str, String), String> {
    const NOT_A_PLAYLIST: &str =
        "This is not a playlist link. Use a Spotify, Qobuz, Tidal or Deezer playlist URL.";
    let trimmed = raw.trim();
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let url = reqwest::Url::parse(&with_scheme).map_err(|_| NOT_A_PLAYLIST.to_string())?;
    let host = url.host_str().unwrap_or_default().to_lowercase();
    let service = ["spotify", "qobuz", "tidal", "deezer"]
        .into_iter()
        .find(|name| host == format!("{name}.com") || host.ends_with(&format!(".{name}.com")))
        .ok_or_else(|| NOT_A_PLAYLIST.to_string())?;
    let segments: Vec<&str> = url
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|segment| !segment.is_empty())
        .collect();
    let marker = segments
        .iter()
        .position(|segment| matches!(*segment, "playlist" | "playlists"))
        .ok_or_else(|| NOT_A_PLAYLIST.to_string())?;
    let rest = &segments[marker + 1..];
    let id = match service {
        "qobuz" | "deezer" => rest
            .iter()
            .rev()
            .find(|segment| segment.chars().all(|c| c.is_ascii_digit())),
        _ => rest.first(),
    }
    .filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
    .ok_or_else(|| NOT_A_PLAYLIST.to_string())?;
    Ok((service, id.to_string()))
}

/// Resultado de importar una playlist por URL.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PlaylistUrlImport {
    pub playlist_id: i64,
    pub name: String,
    pub service: String,
    pub account_id: i64,
    pub account_name: String,
    pub track_count: i64,
    pub already_imported: bool,
    pub changed: bool,
    pub problems: Vec<String>,
}

/// Cuentas con las que probar: la pedida, o las activas del servicio empezando
/// por la que ya tiene la playlist.
async fn url_import_accounts(
    db: &sqlx::SqlitePool,
    service: &str,
    provider_playlist_id: &str,
    account_id: Option<i64>,
) -> Result<Vec<(i64, String)>, String> {
    sqlx::query_as(
        "SELECT a.id, COALESCE(NULLIF(a.display_name, ''), a.email, 'account ' || a.id)
         FROM accounts a
         JOIN services s ON s.id = a.service_id
         WHERE LOWER(s.name) = ? AND a.is_active = 1 AND (? IS NULL OR a.id = ?)
         ORDER BY EXISTS (SELECT 1 FROM playlist_sources ps
                          WHERE ps.account_id = a.id AND ps.service_playlist_id = ?) DESC,
                  a.id DESC",
    )
    .bind(service)
    .bind(account_id)
    .bind(account_id)
    .bind(provider_playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Account lookup error: {}", e))
}

/// Importa SOLO la playlist de la URL, por la misma ruta que su refresco
/// (`only_playlist_ids`). Importar la URL de una playlist borrada la recupera.
pub async fn perform_import_playlist_url<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    url: &str,
    account_id: Option<i64>,
    emitter: Option<&E>,
) -> Result<PlaylistUrlImport, String> {
    use crate::services::playlist_canonical::read_playlist_track_ids;

    let (service, source_id) = parse_playlist_url(url)?;
    let service_name = match service {
        "spotify" => "Spotify",
        "qobuz" => "Qobuz",
        "tidal" => "Tidal",
        _ => "Deezer",
    };
    let accounts = url_import_accounts(db, service, &source_id, account_id).await?;
    if accounts.is_empty() {
        return Err(format!(
            "Connect a {service_name} account in Accounts to import this playlist."
        ));
    }

    let base = perform_get_service_import_preferences(db, service).await?;
    let mut failures = Vec::new();
    for (account, account_name) in accounts {
        let before = match live_playlist_by_source(db, account, &source_id).await? {
            Some((id, _)) => Some(read_playlist_track_ids(db, id).await?),
            None => None,
        };
        // Pedir la URL de una playlist borrada es pedirla de vuelta; el sync
        // la reabre solo si la cuenta la lista.
        let prefs = ImportPreferences {
            reopen_deleted_mixes: true,
            ..playlist_preferences(base.clone(), vec![source_id.clone()])
        };
        let result = match run_or_queue(db, service, account, prefs, emitter).await {
            Ok(result) => result,
            Err(error) => {
                failures.push(format!("{account_name}: {error}"));
                continue;
            }
        };
        let imported = live_playlist_by_source(db, account, &source_id).await?;
        let (Some((playlist_id, name)), true) = (imported, result.playlists_total > 0) else {
            failures.extend(
                result
                    .errors
                    .iter()
                    .map(|error| format!("{account_name}: {error}")),
            );
            continue;
        };
        let after = read_playlist_track_ids(db, playlist_id).await?;
        let mut problems = result.errors;
        problems.extend(result.warnings);
        return Ok(PlaylistUrlImport {
            playlist_id,
            name,
            service: service.to_string(),
            account_id: account,
            account_name,
            track_count: after.len() as i64,
            already_imported: before.is_some(),
            changed: before.as_ref() != Some(&after),
            problems,
        });
    }

    Err(if !failures.is_empty() {
        format!("{service_name} import failed. {}", failures.join("; "))
    } else if service == "tidal" {
        // `/users/{id}/playlists` solo lista las propias: seguirla no basta.
        "No connected Tidal account owns this playlist. Syncify can only import Tidal playlists you created; copy its tracks into a playlist of yours and import that link.".to_string()
    } else {
        format!(
            "No connected {service_name} account lists this playlist. Save or follow it in {service_name}, then import it again."
        )
    })
}

/// Importa una sola playlist desde su URL.
#[tauri::command]
pub async fn import_playlist_url(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    url: String,
    account_id: Option<i64>,
) -> Result<PlaylistUrlImport, String> {
    perform_import_playlist_url(&state.db, &url, account_id, Some(&app)).await
}

/// Importa un mix de Tidal desde su URL.
#[tauri::command]
pub async fn import_tidal_mix(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    url: String,
) -> Result<TidalMixImport, String> {
    perform_import_tidal_mix(&state.db, &url, Some(&app)).await
}

/// «Sync ahora» de una cuenta con alcance: `account`, `favorites`,
/// `playlists`, `albums` o `artists`.
#[tauri::command]
pub async fn sync_account_scope(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    account_id: i64,
    scope: String,
) -> Result<ServiceSyncResult, String> {
    let scope = ManualSyncScope::parse(&scope)?;
    perform_sync_account_scope(&state.db, account_id, scope, Some(&app)).await
}

/// Refresco de una playlist individual desde su ficha.
#[tauri::command]
pub async fn refresh_playlist(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    playlist_id: i64,
) -> Result<PlaylistRefreshResult, String> {
    perform_refresh_playlist(&state.db, playlist_id, Some(&app)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_on() -> ImportPreferences {
        ImportPreferences {
            service_name: "qobuz".to_string(),
            favorite_tracks: true,
            favorite_albums: true,
            favorite_artists: true,
            playlists: true,
            purchases: true,
            library_history: true,
            include_appearances: true,
            force_retry_unavailable: false,
            only_playlist_ids: None,
            reopen_deleted_mixes: false,
        }
    }

    /// Alcance de la corrida: cada colección enciende solo su interruptor y
    /// certifica solo lo que barre; una playlist concreta no certifica la
    /// colección de playlists y respeta espacios en el id.
    #[test]
    fn alcance_de_sincronizacion_y_colecciones_barridas() {
        let cases = [
            (
                SyncScope::Favorites,
                [true, false, false, false],
                vec!["favorites"],
            ),
            (
                SyncScope::Playlists,
                [false, true, false, false],
                vec!["playlists"],
            ),
            (
                SyncScope::Albums,
                [false, false, true, false],
                vec!["albums"],
            ),
            (SyncScope::Artists, [false, false, false, true], vec![]),
        ];
        for (scope, [fav, pl, alb, art], swept) in cases {
            let prefs = scoped_preferences(all_on(), ManualSyncScope::Collection(scope));
            assert_eq!(
                [
                    prefs.favorite_tracks,
                    prefs.playlists,
                    prefs.favorite_albums,
                    prefs.favorite_artists
                ],
                [fav, pl, alb, art],
                "{:?}",
                scope
            );
            assert!(!prefs.purchases && !prefs.library_history);
            assert!(
                prefs.include_appearances,
                "las apariciones siguen al servicio"
            );
            assert_eq!(prefs.swept_count_collections(), swept, "{:?}", scope);
        }

        // Refrescar una playlist concreta no es barrer la colección entera.
        let prefs = playlist_preferences(all_on(), vec!["702".to_string()]);
        assert!(prefs.playlists && !prefs.favorite_tracks && !prefs.favorite_albums);
        assert!(prefs.includes_playlist("702"));
        assert!(prefs.includes_playlist(" 702 "));
        assert!(!prefs.includes_playlist("701"));
        assert!(prefs.swept_count_collections().is_empty());
        assert!(all_on().includes_playlist("cualquiera"));
    }

    #[test]
    fn solo_una_corrida_completa_sin_listado_prueba_que_la_fuente_desaparecio() {
        // El proveedor listó la playlist: no es huérfana.
        assert!(!refresh_reports_missing_source(&ServiceSyncResult {
            success: true,
            playlists_total: 1,
            ..Default::default()
        }));
        // Una corrida con errores no demuestra ausencia (pudo caer una página).
        assert!(!refresh_reports_missing_source(&ServiceSyncResult {
            success: true,
            playlists_total: 0,
            errors: vec!["page 2 failed".to_string()],
            ..Default::default()
        }));
        // Una corrida fallida tampoco.
        assert!(!refresh_reports_missing_source(&ServiceSyncResult {
            success: false,
            playlists_total: 0,
            ..Default::default()
        }));
        // Corrida completa, sin errores y sin la playlist: la fuente se fue.
        assert!(refresh_reports_missing_source(&ServiceSyncResult {
            success: true,
            playlists_total: 0,
            ..Default::default()
        }));
    }

    #[test]
    fn una_fuente_que_ya_no_lista_la_playlist_falla_con_motivo() {
        let missing = source_outcome(
            7,
            "qobuz",
            ServiceSyncResult {
                success: true,
                playlists_total: 0,
                ..Default::default()
            },
        );
        assert_eq!(missing.status, "failed");
        assert!(missing.errors[0].starts_with("PlaylistNotFound:"));

        let refreshed = source_outcome(
            7,
            "qobuz",
            ServiceSyncResult {
                success: true,
                playlists_total: 1,
                imported_tracks_total: 3,
                ..Default::default()
            },
        );
        assert_eq!(refreshed.status, "completed");
        assert_eq!(refreshed.tracks_imported, 3);

        let gaps = source_outcome(
            7,
            "qobuz",
            ServiceSyncResult {
                success: true,
                playlists_total: 1,
                errors: vec!["page 2 failed".to_string()],
                ..Default::default()
            },
        );
        assert_eq!(gaps.status, "partial");
    }
}

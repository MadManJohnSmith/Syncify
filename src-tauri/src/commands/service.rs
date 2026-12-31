use super::*;

// Service Commands - submodule of crate::commands
//
// Spotify auth, service imports (Spotify, Qobuz, Tidal, Deezer, etc.)

// ==============================================
// SHARED IMPORT HELPERS
// ==============================================

/// Descifra las credenciales de una cuenta. Sin nada guardado no hay fallo de
/// cifrado que contar: la cuenta necesita un login.
fn read_stored_credentials(service_name: &str, stored: &str) -> Result<serde_json::Value, String> {
    if stored.trim().is_empty() {
        return Err(format!(
            "RequiresAuth: {service_name} account has no saved sign-in. Please reconnect in Settings > Accounts."
        ));
    }
    let decrypted = crate::crypto::decrypt(stored)?;
    serde_json::from_str(&decrypted).map_err(|e| format!("Invalid credentials: {}", e))
}

/// Load account credentials for a service (internal helper)
pub(crate) async fn load_service_credentials(
    db: &sqlx::SqlitePool,
    service_name: &str,
) -> Result<(i64, serde_json::Value), String> {
    let account: (i64, String, Option<i64>) = sqlx::query_as(
        "SELECT a.id, COALESCE(a.credentials_json, ''), a.credentials_invalid FROM accounts a
         JOIN services s ON s.id = a.service_id
         WHERE LOWER(s.name) = LOWER(?) AND a.is_active = 1
         ORDER BY a.id DESC LIMIT 1",
    )
    .bind(service_name)
    .fetch_one(db)
    .await
    .map_err(|_| format!("{} account not connected", service_name))?;

    if account.2.unwrap_or(0) != 0 {
        return Err(format!("RequiresAuth: {} account credentials marked invalid. Please reconnect in Settings > Accounts.", service_name));
    }

    Ok((
        account.0,
        read_stored_credentials(service_name, &account.1)?,
    ))
}

/// Multi-cuenta: credenciales de UNA cuenta concreta, validando que pertenezca al
/// servicio pedido.
///
/// `load_service_credentials` sigue siendo 'la activa gobierna por defecto' para
/// los flujos legacy (import_*, worker, tray). Este es el camino explícito: un
/// `account_id` de otro servicio NO puede responder por este (mismo control de
/// pertenencia que `perform_get_service_auth_status`), y una cuenta
/// desactivada con credenciales sanas SÍ se puede sincronizar ('cuenta elegida').
pub(crate) async fn load_service_credentials_for_account(
    db: &sqlx::SqlitePool,
    service_name: &str,
    account_id: i64,
) -> Result<(i64, serde_json::Value), String> {
    let account: (i64, String, Option<i64>) = sqlx::query_as(
        "SELECT a.id, COALESCE(a.credentials_json, ''), a.credentials_invalid FROM accounts a
         JOIN services s ON s.id = a.service_id
         WHERE a.id = ? AND LOWER(s.name) = LOWER(?)",
    )
    .bind(account_id)
    .bind(service_name)
    .fetch_optional(db)
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| {
        format!(
            "{} account {} does not exist or belongs to another service",
            service_name, account_id
        )
    })?;

    if account.2.unwrap_or(0) != 0 {
        return Err(format!(
            "RequiresAuth: {} account {} credentials marked invalid. Please reconnect in Settings > Accounts.",
            service_name, account_id
        ));
    }

    Ok((
        account.0,
        read_stored_credentials(service_name, &account.1)?,
    ))
}

/// Resolve the account a sync will run against BEFORE taking the writer lock.
///
/// Multi-cuenta: `None` significa "la cuenta activa" para toda la pila (App.vue
/// handleSyncAll, CommandPalette, bandeja, import_qobuz_library/purchases y el
/// wrapper perform_sync_service). Si la clave del lock usara el id efectivo sin
/// resolver, un sync-all (`None` → clave `sync-<svc>-0`) y un sync por cuenta
/// (`Some(id)` de esa misma activa) correrían en PARALELO sobre el mismo
/// servicio. Resolviendo aquí, `None` y `Some(id)` de la misma cuenta comparten
/// clave y se serializan.
///
/// TOCTOU conocido: `perform_get_service_auth_status` vuelve a resolver la
/// cuenta activa después del lock. Si la activa cambia en esa ventana, la clave
/// del lock pertenece a la cuenta anterior a la que se sincroniza; el efecto es
/// un sync serializado con la cuenta equivocada, no corrupción (ambas fases
/// escriben por `account_id`).
pub(crate) async fn resolve_effective_account_id(
    db: &sqlx::SqlitePool,
    service_name: &str,
    account_id_opt: Option<i64>,
) -> Result<i64, String> {
    if let Some(aid) = account_id_opt {
        return Ok(aid);
    }

    let active: Option<i64> = sqlx::query_scalar(
        "SELECT a.id FROM accounts a
         JOIN services s ON s.id = a.service_id
         WHERE LOWER(s.name) = LOWER(?) AND a.is_active = 1
         ORDER BY a.id DESC LIMIT 1",
    )
    .bind(service_name)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to resolve the active account: {}", e))?;

    // 0 keeps the pre-multi-account behavior for services with no active row:
    // every caller still serializes on the same key instead of degenerating into
    // "no lock".
    Ok(active.unwrap_or(0))
}

/// Import URL pide de vuelta una playlist borrada. Cada brazo lo llama cuando
/// el proveedor ya la ha listado, así que un fallo antes no la resucita.
async fn reopen_requested_playlist(
    db: &sqlx::SqlitePool,
    prefs: &ImportPreferences,
    account_id: i64,
    service_playlist_id: &str,
) -> Result<(), String> {
    if !prefs.reopen_deleted_mixes {
        return Ok(());
    }
    crate::services::tidal_mix::reopen_deleted_mix(db, account_id, service_playlist_id)
        .await
        .map_err(|e| format!("Failed to restore the deleted playlist: {e}"))
}

/// Upsert or reuse playlist by (account_id, service_playlist_id) strictly when remote ID is provided,
/// or by (account_id, LOWER(TRIM(name))) only when service_playlist_id is null/empty (manual local playlists).
/// Registers/updates its entry in `playlist_sources` (TASK-78: decoupling collisions).
///
/// PL01 (#154): una playlist con tombstone (`deleted_at`) ya fue borrada por
/// el usuario y no existe para el sync: la identidad remota reencontrada NO
/// la resucita — se devuelve `Ok(None)` y el llamador la salta (ni metadatos,
/// ni `playlist_sources`, ni pistas). Este es el criterio «una importada
/// borrada no vuelve en el siguiente sync».
///
/// Returns the resolved `playlist_id`, or `None` when the matched playlist is
/// tombstoned and the import must skip it.
pub async fn upsert_playlist_and_source(
    db: &sqlx::SqlitePool,
    account_id: i64,
    service_playlist_id: &str,
    name: &str,
    description: Option<&str>,
    owner_name: Option<&str>,
    is_public: i32,
    is_collaborative: i32,
    image_url: Option<&str>,
    track_count: i32,
) -> Result<Option<i64>, sqlx::Error> {
    let trimmed_sp_id = service_playlist_id.trim();

    // Invert priority: Remote identity (account_id, service_playlist_id) strictly takes precedence.
    // Matching by name is only evaluated if service_playlist_id is empty (manual local playlists).
    // PL01: el lookup NO filtra deleted_at — encontrar el tombstone es lo que
    // permite saber que esta identidad remota fue borrada y no recrearla
    // (la fila tombstoneada sigue ocupando el índice UNIQUE).
    let existing_playlist_id: Option<i64> = if !trimmed_sp_id.is_empty() {
        // 1. Strictly look up by (account_id, service_playlist_id) in playlist_sources first
        let by_source: Option<(i64,)> = sqlx::query_as(
            "SELECT playlist_id FROM playlist_sources WHERE account_id = ? AND service_playlist_id = ? LIMIT 1"
        )
        .bind(account_id)
        .bind(trimmed_sp_id)
        .fetch_optional(db)
        .await?;

        if let Some((pid,)) = by_source {
            Some(pid)
        } else {
            // Direct fallback lookup in playlists by (account_id, service_playlist_id)
            let by_playlist: Option<(i64,)> = sqlx::query_as(
                "SELECT id FROM playlists WHERE account_id = ? AND service_playlist_id = ? LIMIT 1",
            )
            .bind(account_id)
            .bind(trimmed_sp_id)
            .fetch_optional(db)
            .await?;

            by_playlist.map(|(id,)| id)
        }
    } else {
        // 2. Only evaluate matching by name if service_playlist_id is null or empty (manual local playlists)
        let by_name: Option<(i64,)> = sqlx::query_as(
            "SELECT id FROM playlists WHERE account_id = ? AND LOWER(TRIM(name)) = LOWER(TRIM(?)) ORDER BY id ASC LIMIT 1"
        )
        .bind(account_id)
        .bind(name)
        .fetch_optional(db)
        .await?;

        by_name.map(|(id,)| id)
    };

    // PL01 (#154): deletion wins. Un tombstone bloquea al sync: sin UPDATE de
    // metadatos, sin registro de fuente y sin pistas nuevas.
    if let Some(pid) = existing_playlist_id {
        let deleted_at: Option<String> =
            sqlx::query_scalar("SELECT deleted_at FROM playlists WHERE id = ?")
                .bind(pid)
                .fetch_optional(db)
                .await?
                .flatten();

        if deleted_at.is_some() {
            tracing::debug!(
                "upsert_playlist_and_source: playlist {} (account {}, '{}') tombstoneada; el sync la salta",
                pid,
                account_id,
                name
            );
            return Ok(None);
        }
    }

    let playlist_id = match existing_playlist_id {
        Some(id) => {
            // #403: el nombre que se escribe depende del modo de conflicto.
            // `observe_provider_playlist_name` lee la huella anterior, decide
            // (aplicar, conservar local o dejar revisión) y devuelve el valor
            // efectivo. Un id remoto vacío es una playlist manual: no participa.
            let effective_name = if trimmed_sp_id.is_empty() {
                name.to_string()
            } else {
                crate::services::playlist_canonical::observe_provider_playlist_name(
                    db,
                    id,
                    account_id,
                    trimmed_sp_id,
                    name,
                )
                .await
                .map_err(sqlx::Error::Protocol)?
            };
            // Reuse existing playlist, updating metadata/track_count
            // PL01: el guard `deleted_at IS NULL` cierra la carrera con un
            // borrado concurrente: si tombstoneó entre el lookup y aquí, no se
            // actualiza nada y el sync la salta.
            let res = sqlx::query(
                r#"
                UPDATE playlists SET
                    name = ?,
                    description = COALESCE(?, description),
                    owner_name = COALESCE(?, owner_name),
                    is_public = ?,
                    is_collaborative = ?,
                    image_url = COALESCE(?, image_url),
                    track_count = ?,
                    service_playlist_id = COALESCE(service_playlist_id, ?),
                    last_synced = CURRENT_TIMESTAMP,
                    updated_at = CURRENT_TIMESTAMP
                WHERE id = ? AND deleted_at IS NULL
                "#,
            )
            .bind(&effective_name)
            .bind(description)
            .bind(owner_name)
            .bind(is_public)
            .bind(is_collaborative)
            .bind(image_url)
            .bind(track_count)
            .bind(if trimmed_sp_id.is_empty() {
                None
            } else {
                Some(trimmed_sp_id)
            })
            .bind(id)
            .execute(db)
            .await?;

            if res.rows_affected() == 0 {
                tracing::debug!(
                    "upsert_playlist_and_source: playlist {} (account {}, '{}') tombstoneada; el sync la salta",
                    id,
                    account_id,
                    name
                );
                return Ok(None);
            }

            id
        }
        None => {
            // Create new playlist with dedicated remote identity
            let sp_id_val = if trimmed_sp_id.is_empty() {
                None
            } else {
                Some(trimmed_sp_id)
            };

            let row = sqlx::query(
                r#"
                INSERT INTO playlists (
                    account_id, service_playlist_id, name, description,
                    owner_name, is_public, is_collaborative, image_url,
                    track_count, last_synced, updated_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)
                "#,
            )
            .bind(account_id)
            .bind(sp_id_val)
            .bind(name)
            .bind(description)
            .bind(owner_name)
            .bind(is_public)
            .bind(is_collaborative)
            .bind(image_url)
            .bind(track_count)
            .execute(db)
            .await?;

            row.last_insert_rowid()
        }
    };

    // Register or update playlist_sources mapping if service_playlist_id is provided
    if !trimmed_sp_id.is_empty() {
        sqlx::query(
            r#"
            INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
            VALUES (?, ?, (SELECT service_id FROM accounts WHERE id = ?), ?)
            ON CONFLICT(account_id, service_playlist_id) DO UPDATE SET
                playlist_id = excluded.playlist_id,
                synced_at = CURRENT_TIMESTAMP
            "#,
        )
        .bind(playlist_id)
        .bind(account_id)
        .bind(account_id)
        .bind(trimmed_sp_id)
        .execute(db)
        .await?;

        // La huella se escribe también en la primera importación para que la
        // siguiente corrida pueda distinguir una edición local de un cambio
        // del proveedor. En las existentes `observe_...` ya la dejó; repetirla
        // es idempotente y cubre la ruta que encontró la fila sin `playlist_sources`.
        crate::services::playlist_canonical::remember_provider_playlist_name(
            db,
            playlist_id,
            account_id,
            trimmed_sp_id,
            name,
        )
        .await
        .map_err(sqlx::Error::Protocol)?;
    }

    Ok(Some(playlist_id))
}

/// S186: Resolve a usable Qobuz user_auth_token for the sync/enrichment/playlists paths.
///
/// Forensic context (syncify-dev.log:282786/:283332, accounts row id=5): the browser
/// login bridge legitimately returns success WITHOUT an API token when the Qobuz web
/// player no longer exposes a capturable one ("didn't yield token from XHR headers",
/// "JS fetch error"), keeping only username/password. The DOWNLOAD pipeline already
/// auto-logs-in with those stored credentials (download/qobuz.rs), but sync hard-failed
/// with "RequiresAuth: Qobuz user auth token missing in credentials" — an asymmetry
/// that made freshly connected accounts permanently unusable for sync.
///
/// Contract (mirrors download/qobuz.rs resolve_user_auth_token):
///   1. A stored, viability-filtered user_auth_token/auth_token/access_token wins as-is.
///   2. Otherwise a signed `user/login` round-trip with the stored username/password.
///   3. The fresh token is PERSISTED onto THIS account row only (whole-payload replace,
///      same single-writer semantics as upsert_service_account) so subsequent syncs and
///      downloads reuse it instead of re-logging-in on every run.
///
/// `login` is injected so regression tests can fake the network round-trip offline.
pub async fn resolve_qobuz_user_auth_token_with<L, Fut>(
    db: &sqlx::SqlitePool,
    account_id: i64,
    creds: &serde_json::Value,
    login: L,
) -> Result<String, String>
where
    L: FnOnce(String, String) -> Fut,
    Fut: std::future::Future<Output = Result<String, String>>,
{
    // 1) Stored token — same viability rules as start_auth_and_save and download path.
    for key in ["user_auth_token", "auth_token", "access_token"] {
        if let Some(token) = creds.get(key).and_then(|v| v.as_str()) {
            let trimmed = token.trim();
            if is_viable_qobuz_token_auth(trimmed) {
                return Ok(trimmed.to_string());
            }
        }
    }

    // 2) Username/password API auto-login — same fallback contract as downloads.
    //    Values that look like captured console errors (S186 forensics) are rejected
    //    up-front so sync fails fast with an actionable message instead of burning a
    //    network round-trip on credentials that can never work.
    let username = creds["username"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| is_plausible_qobuz_credential_value(s));
    let password = creds["password"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter(|s| is_plausible_qobuz_credential_value(s));

    let (username, password) = match (username, password) {
        (Some(u), Some(p)) => (u, p),
        _ => {
            return Err(
                "RequiresAuth: Qobuz user auth token missing in credentials and no usable username/password fallback — please reconnect in Settings > Accounts."
                    .to_string(),
            );
        }
    };

    let fresh_token = login(username.to_string(), password.to_string())
        .await
        .map_err(|e| {
            format!(
                "RequiresAuth: Qobuz auto-login with stored credentials failed ({}). Please reconnect in Settings > Accounts.",
                e
            )
        })?;

    let fresh_token = fresh_token.trim().to_string();
    if !is_viable_qobuz_token_auth(&fresh_token) {
        return Err(
            "RequiresAuth: Qobuz auto-login returned an unusable token. Please reconnect in Settings > Accounts."
                .to_string(),
        );
    }

    // 3) Persist the fresh token back onto THIS account row only.
    let mut updated = creds.clone();
    if let Some(obj) = updated.as_object_mut() {
        obj.insert(
            "user_auth_token".to_string(),
            serde_json::Value::String(fresh_token.clone()),
        );
        obj.insert(
            "auth_token".to_string(),
            serde_json::Value::String(fresh_token.clone()),
        );
    }
    let encrypted = crate::crypto::encrypt(&updated.to_string())?;
    sqlx::query("UPDATE accounts SET credentials_json = ?, last_auth_error = NULL WHERE id = ?")
        .bind(&encrypted)
        .bind(account_id)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to persist refreshed Qobuz token: {}", e))?;

    tracing::info!(
        "[S186] Persisted fresh Qobuz user_auth_token onto account {}",
        account_id
    );

    Ok(fresh_token)
}

/// Real-network variant of [`resolve_qobuz_user_auth_token_with`] used by commands.
pub(crate) async fn resolve_qobuz_user_auth_token(
    db: &sqlx::SqlitePool,
    account_id: i64,
    creds: &serde_json::Value,
) -> Result<String, String> {
    let login_client = crate::services::QobuzClient::new(
        std::env::var("QOBUZ_APP_ID")
            .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string()),
        std::env::var("QOBUZ_APP_SECRET")
            .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_SECRET.to_string()),
    );
    resolve_qobuz_user_auth_token_with(db, account_id, creds, |u, p| async move {
        login_client.login(&u, &p).await
    })
    .await
}

/// Emit import progress event (shared helper)
pub(crate) fn emit_import_progress(
    window: &tauri::Window,
    service: &str,
    status: &str,
    current: u64,
    total: u64,
    message: &str,
) {
    let _ = window.emit(
        "import-progress",
        serde_json::json!({
            "service": service,
            "status": status,
            "current": current,
            "total": total,
            "message": message
        }),
    );
}

/// Emit import complete event (shared helper)
pub(crate) fn emit_import_complete(
    window: &tauri::Window,
    service: &str,
    imported: u64,
    skipped: u64,
) {
    let _ = window.emit(
        "import-complete",
        serde_json::json!({
            "service": service,
            "imported": imported,
            "skipped": skipped,
            "message": format!("Imported {} tracks, {} skipped", imported, skipped)
        }),
    );
}

/// Get or refresh Spotify access token
/// Returns valid access token, refreshing if needed and saving to DB.
///
/// A03-ter (#342): el cuerpo ad-hoc (PKCE con buffer de 300 s, wire format
/// idéntico) se sustituye por la puerta única de `account_refresh`
/// (ADR-0007 decisión 14). Lo que cambia respecto al cuerpo anterior: un
/// refresco rechazado o imposible AHORA marca la cuenta para reautenticar
/// (puerta anti-bucle) y un fallo transitorio la deja válida (decisión 12).
pub(crate) async fn get_or_refresh_spotify_token(
    db: &sqlx::SqlitePool,
    account_id: i64,
    creds: &serde_json::Value,
) -> Result<String, String> {
    get_or_refresh_spotify_token_with_transport(
        db,
        account_id,
        creds,
        &account_refresh::ProductionRefreshTransport::default(),
    )
    .await
}

/// Seam de pruebas de la puerta: misma política con transporte inyectable
/// (reloj real; los tests usan vencimientos relativos a `now_epoch_secs`).
pub(crate) async fn get_or_refresh_spotify_token_with_transport(
    db: &sqlx::SqlitePool,
    account_id: i64,
    creds: &serde_json::Value,
    transport: &dyn account_refresh::CredentialRefreshTransport,
) -> Result<String, String> {
    match account_refresh::refresh_account_credential(
        db,
        "spotify",
        account_id,
        transport,
        account_refresh::now_epoch_secs(),
    )
    .await?
    {
        account_refresh::RefreshOutcome::Refreshed => {
            // La puerta persistió el artefacto en la MISMA fila: recargarlo y
            // extraer el token nuevo. Un fallo aquí es el mismo tipo de error
            // que tenía el cuerpo ad-hoc tras un refresh exitoso.
            let encrypted: Option<String> = sqlx::query_scalar(
                "SELECT credentials_json FROM accounts WHERE id = ? \
                 AND credentials_json IS NOT NULL AND TRIM(credentials_json) != ''",
            )
            .bind(account_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Failed to load refreshed Spotify credentials: {}", e))?;
            let encrypted =
                encrypted.ok_or("Refreshed Spotify credentials missing from database")?;
            let plain = crate::crypto::decrypt(&encrypted)
                .map_err(|e| format!("Failed to decrypt refreshed Spotify credentials: {}", e))?;
            let fresh: serde_json::Value = serde_json::from_str(&plain)
                .map_err(|e| format!("Refreshed Spotify credentials are not valid JSON: {}", e))?;
            fresh["access_token"]
                .as_str()
                .map(|s| s.to_string())
                .ok_or_else(|| "Missing access token in refreshed credentials".to_string())
        }
        // Rama passthrough del cuerpo ad-hoc: credencial aún fresca (o sin
        // vencimiento publicado — Spotify siempre lo publica en estados
        // alcanzables) se devuelve tal cual.
        account_refresh::RefreshOutcome::NotNeeded => creds["access_token"]
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| "Missing access token".to_string()),
        // Fallo transitorio (red/5xx): la cuenta queda válida pero este
        // llamador necesita un token usable AHORA — mismo fail-early que el
        // cuerpo ad-hoc, sin la marca de decisión 12.
        account_refresh::RefreshOutcome::RetryLater => Err(
            "Token refresh failed transiently; the account stays valid, retry later".to_string(),
        ),
        // Puerta anti-bucle: ya marcada (NeedsReauth) o marcada AHORA por el
        // rechazo del refresco (MarkedForReauth). Las cuatro llamadas de
        // producción filtran cuentas marcadas antes de llegar aquí; el error
        // es el RequiresAuth que el cuerpo ad-hoc emitía al fallar.
        account_refresh::RefreshOutcome::MarkedForReauth | account_refresh::RefreshOutcome::NeedsReauth => Err(
            "Token refresh failed: provider rejected the credential refresh; reauthentication required"
                .to_string(),
        ),
    }
}

// ==============================================
// SPOTIFY AUTH
// ==============================================

/// Get Spotify auth URL
#[tauri::command]
pub async fn start_spotify_auth(state: State<'_, AppState>) -> Result<String, String> {
    tracing::info!("start_spotify_auth called");

    // S196: credentials resolved from DB settings first, env fallback (dev).
    let config = crate::commands::resolve_spotify_config(&state.db)
        .await
        .map_err(|e| format!("Config error: {}", e))?;

    Ok(config.auth_url(SPOTIFY_SCOPES))
}

/// Handle Spotify OAuth callback
#[tauri::command]
pub async fn spotify_auth_callback(
    state: State<'_, AppState>,
    code: String,
) -> Result<String, String> {
    tracing::info!("spotify_auth_callback called");

    // S196: credentials resolved from DB settings first, env fallback (dev).
    let config = crate::commands::resolve_spotify_config(&state.db).await?;

    // Exchange code for token
    let token = config.exchange_code(&code).await?;

    // Get user info
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let expires_at = now + token.expires_in;

    let client = SpotifyClient::new(
        token.access_token.clone(),
        token.refresh_token.clone(),
        expires_at,
    );
    let user = client.get_current_user().await?;

    // Save account to database
    let spotify_service_id: (i64,) =
        sqlx::query_as("SELECT id FROM services WHERE name = 'spotify'")
            .fetch_one(&state.db)
            .await
            .map_err(|e| format!("Service not found: {}", e))?;

    // Encrypt and store credentials with absolute expiry timestamp
    let expires_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        + token.expires_in;

    let credentials = serde_json::json!({
        "access_token": token.access_token,
        "refresh_token": token.refresh_token,
        "expires_at": expires_at,
        "scope": token.scope
    })
    .to_string();

    let encrypted = crate::crypto::encrypt(&credentials)?;

    // Multi-cuenta: el `INSERT OR REPLACE` anterior sustituía la fila cuyo
    // (service_id, email) coincidía —REPLACE borra la fila y, con ella, por
    // CASCADE, su biblioteca y sus playlists— y con email NULL dejaba pasar
    // otra cuenta activa. Se resuelve por identidad con el mismo upsert del
    // login: email + el `id` de Spotify como external_user_id.
    let final_display_name = user.display_name.clone().unwrap_or_else(|| user.id.clone());

    let account_id = upsert_service_account(
        &state.db,
        spotify_service_id.0,
        &final_display_name,
        user.email.as_deref(),
        Some(user.id.as_str()),
        &encrypted,
        None,
    )
    .await?;

    tracing::info!(
        "Spotify OAuth: saved account {} for {}",
        account_id,
        final_display_name
    );

    Ok(format!(
        "Connected as {}",
        user.display_name.unwrap_or(user.id)
    ))
}

/// Import Spotify library
#[tauri::command]
pub async fn import_spotify_library(
    window: tauri::Window,
    state: tauri::State<'_, crate::AppState>,
    import_lock: tauri::State<'_, ImportLock>,
) -> Result<ImportResult, String> {
    let _guard = import_lock
        .0
        .try_lock()
        .map_err(|_| "An import is already in progress".to_string())?;

    tracing::info!("import_spotify_library called");
    // Beta #42/#43: los álbumes vacíos que deje esta importación se quitan al final.
    let import_started = crate::services::orphan_albums::db_now(&state.db).await.ok();

    // Use shared helpers for credential loading and token refresh
    let (account_id, creds) = load_service_credentials(&state.db, "spotify").await?;
    let access_token = get_or_refresh_spotify_token(&state.db, account_id, &creds).await?;

    // Use shared helper for progress events
    emit_import_progress(
        &window,
        "Spotify",
        "started",
        0,
        0,
        "Starting Spotify library import...",
    );

    // Import library with progress
    let refresh_token = creds["refresh_token"].as_str().map(|s| s.to_string());
    let expires_at = creds["expires_at"].as_i64().unwrap_or(0);
    let client = SpotifyClient::new(access_token, refresh_token, expires_at);

    // Use local import cache for deduplication
    let mut cache = ImportCache::new();
    let spotify_service_id = cache.get_service_id(&state.db, "spotify").await?;

    // First, get total count
    let first_page = client.get_saved_tracks(0, 1).await?;
    let total = first_page.total as u64;

    // Now do the actual import with parallel page fetching
    let limit = 50;
    let concurrent_pages = 4; // Fetch 4 pages at once
    let mut imported = 0u64;
    let mut skipped = 0u64;
    let mut skip_no_album = 0u64;
    let mut skip_invalid_data = 0u64;
    let mut dedupe_already_exists = 0u64; // Track already in library (by ISRC match)
    let mut processed = 0u64;
    let total_pages = ((total as i32) + limit - 1) / limit;

    tracing::info!(
        "Starting parallel import: {} total tracks, {} pages, {} concurrent",
        total,
        total_pages,
        concurrent_pages
    );

    let mut current_page = 0;

    while current_page < total_pages {
        // Calculate which pages to fetch in this batch
        let pages_to_fetch: Vec<i32> =
            (current_page..std::cmp::min(current_page + concurrent_pages, total_pages)).collect();

        tracing::info!(
            "Fetching pages {} to {} ({} pages)",
            pages_to_fetch.first().unwrap_or(&0),
            pages_to_fetch.last().unwrap_or(&0),
            pages_to_fetch.len()
        );

        // Fetch all pages concurrently
        let fetch_futures: Vec<_> = pages_to_fetch
            .iter()
            .map(|page_num| {
                let offset = page_num * limit;
                client.get_saved_tracks(offset, limit)
            })
            .collect();

        let results = futures::future::join_all(fetch_futures).await;

        // Process each page's results in order
        for (i, result) in results.into_iter().enumerate() {
            let page = match result {
                Ok(p) => p,
                Err(e) => {
                    tracing::error!("Failed to fetch page {}: {}", pages_to_fetch[i], e);
                    continue;
                }
            };

            tracing::info!(
                "Processing page {} with {} tracks",
                pages_to_fetch[i],
                page.items.len()
            );

            for saved in &page.items {
                let track = &saved.track;

                // Skip tracks without albums (local files, etc.)
                let Some(ref album) = track.album else {
                    skip_no_album += 1;
                    skipped += 1;
                    continue;
                };

                // Skip tracks with empty/invalid data
                if track.id.is_empty() || track.name.is_empty() || track.duration_ms == 0 {
                    tracing::warn!(
                        "Skipping invalid track: id='{}', name='{}', duration={}",
                        track.id,
                        track.name,
                        track.duration_ms
                    );
                    skip_invalid_data += 1;
                    skipped += 1;
                    continue;
                }

                let isrc = track.external_ids.as_ref().and_then(|e| e.isrc.clone());

                // Get or create ALL artists (with roles)
                let mut artist_ids: Vec<(i64, &str)> = Vec::new();
                for (index, artist) in track.artists.iter().enumerate() {
                    if artist.name.is_empty() {
                        continue;
                    }
                    let artist_id = cache.get_or_create_artist(&state.db, &artist.name).await?;
                    let role = if index == 0 { "primary" } else { "featured" };
                    artist_ids.push((artist_id, role));
                }

                // Fallback for no artists
                if artist_ids.is_empty() {
                    let artist_id = cache
                        .get_or_create_artist(&state.db, "Unknown Artist")
                        .await?;
                    artist_ids.push((artist_id, "primary"));
                }

                let primary_artist_id = artist_ids
                    .first()
                    .map(|a| a.0)
                    .ok_or_else(|| "Failed to resolve primary artist".to_string())?;

                let is_compilation = album.is_compilation();
                let effective_primary_artist_id = if is_compilation {
                    cache.get_or_create_various_artists(&state.db).await?
                } else {
                    primary_artist_id
                };

                // Get or create album (cached with compilation awareness)
                let album_key = format!("{}:{}", effective_primary_artist_id, album.name);
                let image_url = album.images.first().map(|i| i.url.as_str());
                let album_id = cache
                    .get_or_create_release_album(
                        &state.db,
                        &album_key,
                        &album.name,
                        effective_primary_artist_id,
                        &album.release_identity(),
                        image_url,
                        is_compilation,
                    )
                    .await?;

                // Get or create track
                let track_id = client
                    .get_or_create_track(&state.db, track, isrc.as_deref(), Some(album_id))
                    .await?;
                // Beta #42/#43 y reglas #44: la pista se queda en su disco o pasa al
                // original; la edición que llegó se liga y no queda vacía.
                let incoming_is_original = album
                    .album_type
                    .as_deref()
                    .is_some_and(|t| t.eq_ignore_ascii_case("album"))
                    && !album.is_compilation();
                crate::services::orphan_albums::settle_imported_track_album(
                    &state.db,
                    track_id,
                    album_id,
                    incoming_is_original,
                )
                .await?;

                // Link ALL artists to track (with retry for busy database)
                for (artist_id, role) in artist_ids {
                    let mut retries = 0;
                    loop {
                        match sqlx::query(
                            "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, ?)"
                        )
                        .bind(track_id)
                        .bind(artist_id)
                        .bind(role)
                        .execute(&state.db)
                        .await {
                            Ok(_) => break,
                            Err(e) => {
                                retries += 1;
                                if retries >= 3 {
                                    tracing::error!("Failed to link artist {} to track {} after 3 retries: {}", artist_id, track_id, e);
                                    break;
                                }
                                tracing::warn!("Retry {} for track_artists insert: {}", retries, e);
                                tokio::time::sleep(std::time::Duration::from_millis(100 * retries as u64)).await;
                            }
                        }
                    }
                }

                // Add to library entry (TASK-108: normalized added_at, heals 1970/NULL)
                let safe_added_at =
                    crate::services::import_pagination::normalize_added_at(Some(&saved.added_at));
                let result = sqlx::query(
                    r#"
                    INSERT INTO library_entries (account_id, track_id, is_liked, is_purchased, added_at)
                    VALUES (?, ?, 1, 0, ?)
                    ON CONFLICT(account_id, track_id) DO UPDATE SET
                        is_liked = 1,
                        added_at = CASE
                            WHEN library_entries.added_at IS NULL OR library_entries.added_at LIKE '1970-01-01%' THEN excluded.added_at
                            ELSE library_entries.added_at
                        END
                    "#
                )
                .bind(account_id)
                .bind(track_id)
                .bind(&safe_added_at)
                .execute(&state.db)
                .await
                .map_err(|e| format!("DB error: {}", e))?;

                if result.rows_affected() > 0 {
                    imported += 1;
                } else {
                    dedupe_already_exists += 1; // Track already in library (matched by ISRC)
                }

                // Add track source (using cached service_id)
                let _ = crate::db::write_or_log("import_spotify_library", sqlx::query(
                    "INSERT OR REPLACE INTO track_sources (track_id, service_id, service_track_id, available) VALUES (?, ?, ?, 1)"
                )
                .bind(track_id)
                .bind(spotify_service_id)
                .bind(&track.id)
                .execute(&state.db)).await;

                processed += 1;

                // Emit progress every 50 tracks (less frequent since we're processing faster)
                if processed.is_multiple_of(50) || processed == total {
                    let _ = window.emit(
                        "import-progress",
                        serde_json::json!({
                            "service": "Spotify",
                            "status": "progress",
                            "current": processed,
                            "total": total,
                            "message": format!("Importing tracks... {}/{}", processed, total)
                        }),
                    );
                }
            }
        }

        current_page += concurrent_pages;
    }

    // Emit completion event
    let _ = window.emit(
        "import-complete",
        serde_json::json!({
            "service": "Spotify",
            "imported": imported,
            "skipped": skipped,
            "message": format!("Imported {} tracks, {} already existed", imported, skipped)
        }),
    );

    // Log cache statistics with skip breakdown for verification
    let (cached_artists, cached_albums) = cache.stats();
    tracing::info!(
        "Spotify import: {} new, {} already existed, {} skipped [no_album: {}, invalid: {}] (cache: {} artists, {} albums)",
        imported, dedupe_already_exists, skipped, skip_no_album, skip_invalid_data, cached_artists, cached_albums
    );

    if let Some(since) = import_started.as_deref() {
        crate::services::orphan_albums::discard_after_import(&state.db, since).await;
    }

    Ok(ImportResult {
        imported: imported as i32,
        skipped: skipped as i32,
    })
}

/// Import Spotify playlists and their tracks
#[tauri::command]
pub async fn import_spotify_playlists(
    state: State<'_, AppState>,
    window: tauri::Window,
) -> Result<ImportResult, String> {
    tracing::info!("import_spotify_playlists called");
    let import_started = crate::services::orphan_albums::db_now(&state.db).await.ok();

    // Use shared helpers for credential loading and token refresh
    let (account_id, creds) = load_service_credentials(&state.db, "spotify").await?;
    let access_token = get_or_refresh_spotify_token(&state.db, account_id, &creds).await?;

    let refresh_token = creds["refresh_token"].as_str().map(|s| s.to_string());
    let expires_at = creds["expires_at"].as_i64().unwrap_or(0);
    let client = crate::services::SpotifyClient::new(access_token, refresh_token, expires_at);

    // Use local import cache for deduplication
    let mut cache = ImportCache::new();

    // Use shared helper for progress events
    emit_import_progress(
        &window,
        "spotify_playlists",
        "started",
        0,
        0,
        "Fetching playlists...",
    );

    let mut offset = 0;
    let limit = 50;
    let mut playlists_imported = 0;
    let mut tracks_imported = 0;

    // First pass: get all playlists
    loop {
        tracing::info!("Fetching playlists page offset={}", offset);
        let page = client.get_playlists(offset, limit).await?;
        tracing::info!("Got {} playlists from page", page.items.len());

        if page.items.is_empty() {
            break;
        }

        for playlist in &page.items {
            let img_url = playlist.images.first().map(|i| i.url.as_str());
            let playlist_id_res = upsert_playlist_and_source(
                &state.db,
                account_id,
                &playlist.id,
                &playlist.name,
                playlist.description.as_deref(),
                playlist
                    .owner
                    .as_ref()
                    .and_then(|o| o.display_name.as_deref()),
                playlist.public.unwrap_or(true) as i32,
                playlist.collaborative as i32,
                img_url,
                playlist.tracks.as_ref().map(|t| t.total).unwrap_or(0),
            )
            .await;

            let playlist_db_id = match playlist_id_res {
                Ok(Some(id)) => (id,),
                Ok(None) => {
                    tracing::debug!(
                        "Spotify playlist '{}' tombstoneada; el sync la salta",
                        playlist.name
                    );
                    continue;
                }
                Err(e) => {
                    tracing::warn!("Failed to insert/update playlist {}: {}", playlist.name, e);
                    continue;
                }
            };

            playlists_imported += 1;

            tracing::info!(
                "Processing playlist {}/{}: {} (id={})",
                playlists_imported,
                page.total,
                &playlist.name,
                &playlist.id
            );

            // Import playlist tracks (with error handling to skip problematic playlists)
            let mut track_offset = 0;
            let track_limit = 100;
            let mut expansion_failed = false;
            // #403: pertenencia local antes del recorrido y huella ordenada
            // del proveedor para el modo de conflicto.
            let local_tracks_before_sync =
                crate::services::playlist_canonical::read_playlist_track_ids(
                    &state.db,
                    playlist_db_id.0,
                )
                .await?;
            let mut provider_tracks: Vec<(i64, Option<String>)> = Vec::new();

            loop {
                tracing::debug!(
                    "Fetching tracks for playlist {} offset={}",
                    &playlist.name,
                    track_offset
                );

                let tracks_result = client
                    .get_playlist_tracks(&playlist.id, track_offset, track_limit)
                    .await;

                let tracks_page = match tracks_result {
                    Ok(page) => page,
                    Err(e) => {
                        expansion_failed = true;
                        tracing::warn!(
                            "Failed to fetch tracks for playlist {}: {} - skipping",
                            &playlist.name,
                            e
                        );
                        break;
                    }
                };

                if tracks_page.items.is_empty() {
                    break;
                }

                for (position, item) in tracks_page.items.iter().enumerate() {
                    if let Some(ref track) = item.track {
                        // Skip tracks without albums (podcasts, local files, etc.)
                        let Some(ref album) = track.album else {
                            continue;
                        };

                        // Skip tracks with empty/invalid data
                        if track.id.is_empty() || track.name.is_empty() || track.duration_ms == 0 {
                            continue;
                        }

                        // Get or create the track (using cached artist/album lookups)
                        let isrc = track.external_ids.as_ref().and_then(|e| e.isrc.clone());
                        let artist_name = track
                            .artists
                            .first()
                            .map(|a| a.name.clone())
                            .filter(|name| !name.is_empty())
                            .unwrap_or_else(|| "Unknown Artist".to_string());
                        let artist_id = cache.get_or_create_artist(&state.db, &artist_name).await?;

                        let is_compilation = album.is_compilation();
                        let effective_artist_id = if is_compilation {
                            cache.get_or_create_various_artists(&state.db).await?
                        } else {
                            artist_id
                        };

                        let album_key = format!("{}:{}", effective_artist_id, album.name);
                        let image_url = album.images.first().map(|i| i.url.as_str());
                        let album_id = cache
                            .get_or_create_release_album(
                                &state.db,
                                &album_key,
                                &album.name,
                                effective_artist_id,
                                &album.release_identity(),
                                image_url,
                                is_compilation,
                            )
                            .await?;
                        let track_id = client
                            .get_or_create_track(&state.db, track, isrc.as_deref(), Some(album_id))
                            .await?;
                        // Beta #42/#43 y reglas #44: la pista se queda en su disco o pasa al
                        // original; la edición que llegó se liga y no queda vacía.
                        let incoming_is_original = album
                            .album_type
                            .as_deref()
                            .is_some_and(|t| t.eq_ignore_ascii_case("album"))
                            && !album.is_compilation();
                        crate::services::orphan_albums::settle_imported_track_album(
                            &state.db,
                            track_id,
                            album_id,
                            incoming_is_original,
                        )
                        .await?;

                        // Link all artists to the track (primary + featured)
                        for (i, spotify_artist) in track.artists.iter().enumerate() {
                            if spotify_artist.name.is_empty() {
                                continue;
                            }
                            let aid = cache
                                .get_or_create_artist(&state.db, &spotify_artist.name)
                                .await?;
                            let role = if i == 0 { "primary" } else { "featured" };
                            let _ = crate::db::write_or_log("import_spotify_playlists", sqlx::query(
                                    "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, ?)"
                                )
                                .bind(track_id)
                                .bind(aid)
                                .bind(role)
                                .execute(&state.db)).await;
                        }

                        // Add track source (link to Spotify service)
                        let _ = crate::db::write_or_log("import_spotify_playlists", sqlx::query(
                                "INSERT OR IGNORE INTO track_sources (track_id, service_id, service_track_id)
                                 SELECT ?, id, ? FROM services WHERE name = 'spotify'"
                            )
                            .bind(track_id)
                            .bind(&track.id)
                            .execute(&state.db)).await;

                        // Add to playlist_tracks (preserving real provider added_at and backfilling NULL rows)
                        let normalized_added_at = item.normalized_added_at();
                        let _ = crate::db::write_or_log("import_spotify_playlists", sqlx::query(
                                "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at)
                                 VALUES (?, ?, ?, ?)
                                 ON CONFLICT(playlist_id, position) DO UPDATE SET
                                     added_at = excluded.added_at
                                 WHERE playlist_tracks.track_id = excluded.track_id
                                   AND playlist_tracks.added_at IS NULL
                                   AND excluded.added_at IS NOT NULL"
                            )
                            .bind(playlist_db_id.0)
                            .bind(track_id)
                            .bind(track_offset + position as i32 + 1)
                            .bind(normalized_added_at.as_deref())
                            .execute(&state.db)).await;
                        provider_tracks.push((track_id, normalized_added_at));

                        tracks_imported += 1;
                    }
                }

                track_offset += track_limit;
                if tracks_page.next.is_none() || tracks_page.items.len() < track_limit as usize {
                    break;
                }
            }

            // TASK-79: Recompact positions sequentially 1..N and reconcile track_count
            let _ = crate::commands::playlists::recompact_playlist_positions(
                &state.db,
                playlist_db_id.0,
            )
            .await;
            // #398/#403: mismo cierre que el brazo del sync, para que una
            // importación manual también aplique el modo y alimente las canónicas.
            crate::services::playlist_canonical::finish_playlist_import_with_dates(
                &state.db,
                playlist_db_id.0,
                expansion_failed,
                account_id,
                &playlist.id,
                &provider_tracks,
                &local_tracks_before_sync,
            )
            .await;

            // Update progress
            let _ = window.emit("import-progress", serde_json::json!({
                "service": "spotify_playlists",
                "status": "progress",
                "current": playlists_imported,
                "total": page.total,
                "message": format!("Imported {} playlists ({} tracks)", playlists_imported, tracks_imported)
            }));
        }

        offset += limit;
        if page.next.is_none() {
            break;
        }
    }

    // Emit completion event
    let _ = window.emit(
        "import-complete",
        serde_json::json!({
            "service": "spotify_playlists",
            "imported": playlists_imported,
            "tracks": tracks_imported
        }),
    );

    // Log cache statistics
    let (cached_artists, cached_albums) = cache.stats();
    tracing::info!(
        "Spotify playlists import complete: {} playlists, {} tracks (cache: {} artists, {} albums)",
        playlists_imported,
        tracks_imported,
        cached_artists,
        cached_albums
    );

    if let Some(since) = import_started.as_deref() {
        crate::services::orphan_albums::discard_after_import(&state.db, since).await;
    }

    Ok(ImportResult {
        imported: playlists_imported,
        skipped: tracks_imported, // repurposed for track count
    })
}

/// Standalone command to enrich album metadata (label, UPC) for Spotify albums
#[tauri::command]
pub async fn enrich_album_metadata(
    state: State<'_, AppState>,
    window: tauri::Window,
) -> Result<ImportResult, String> {
    tracing::info!("enrich_album_metadata called");

    let (account_id, creds) = load_service_credentials(&state.db, "spotify").await?;
    let access_token = get_or_refresh_spotify_token(&state.db, account_id, &creds).await?;
    let expires_at = creds["expires_at"].as_i64().unwrap_or(0);
    let refresh_token = creds["refresh_token"].as_str().map(|s| s.to_string());

    let mut client = SpotifyClient::new(access_token, refresh_token, expires_at);

    // Perform enrichment
    let result = client
        .enrich_albums(&state.db, account_id, Some(&window))
        .await?;

    Ok(result)
}

/// Standalone command to enrich album metadata (label, UPC) for Qobuz albums
#[tauri::command]
pub async fn enrich_qobuz_album_metadata(
    state: State<'_, AppState>,
    window: tauri::Window,
) -> Result<ImportResult, String> {
    tracing::info!("enrich_qobuz_album_metadata called");

    let (_account_id, creds) = load_service_credentials(&state.db, "qobuz").await?;

    // S186: shared resolver — stored token first, username/password auto-login fallback
    let user_auth_token = resolve_qobuz_user_auth_token(&state.db, _account_id, &creds).await?;

    let client = QobuzClient::new_with_token(
        QOBUZ_APP_ID.to_string(),
        "".to_string(), // Secret not needed for token-based calls
        user_auth_token,
    );

    // Perform enrichment
    let result = client.enrich_albums(&state.db, Some(&window)).await?;

    Ok(result)
}

/// Foto de una colección de la cuenta tras recorrerla.
///
/// - `reported_total`: cuántos elementos dice tener el proveedor.
/// - `imported_total`: cuántos de esos elementos quedaron registrados, contados
///   como los cuenta el proveedor. No son filas de la biblioteca: dos ediciones
///   del proveedor que Syncify reconoce como la misma pista cuentan dos veces
///   aquí y son una sola fila allí.
/// - `completeness`: si ESTA colección se recorrió sin huecos (#889).
///
/// Persist a provider pagination snapshot without conflating account occurrences with
/// globally deduplicated library rows. A failed write fails the sync rather than
/// silently presenting a stale 'complete' snapshot.
pub(crate) async fn record_account_import_count(
    db: &sqlx::SqlitePool,
    account_id: i64,
    collection: &str,
    reported_total: Option<i64>,
    imported_total: i64,
    completeness: &str,
) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO account_import_counts (account_id, collection, reported_total, imported_total, scanned_at, completeness)
         VALUES (?, ?, ?, ?, CURRENT_TIMESTAMP, ?)
         ON CONFLICT(account_id, collection) DO UPDATE SET
           reported_total = excluded.reported_total,
           imported_total = excluded.imported_total,
           scanned_at = excluded.scanned_at,
           completeness = excluded.completeness",
    )
    .bind(account_id)
    .bind(collection)
    .bind(reported_total)
    .bind(imported_total)
    .bind(completeness)
    .execute(db)
    .await
    .map_err(|e| format!("Import count persistence error: {e}"))?;
    Ok(())
}

/// Get all service statuses
#[tauri::command]
pub async fn get_service_statuses(
    state: State<'_, AppState>,
) -> Result<Vec<ServiceStatus>, String> {
    // debug: the UI polls this while background batches run; at info it
    // floods the terminal the app was launched from.
    tracing::debug!("get_service_statuses called");

    let statuses = sqlx::query_as::<_, (String, Option<i64>, Option<String>, i64, i64, i64, Option<String>, i64, Option<String>, Option<String>)>(
        r#"
        SELECT
            s.name,
            a.id as account_id,
            a.email,
            (SELECT COUNT(*) FROM library_entries le WHERE le.account_id = a.id) as cnt,
            (SELECT COUNT(*) FROM library_entries le WHERE le.account_id = a.id AND le.is_liked = 1) as fav_cnt,
            (SELECT COUNT(*) FROM playlists p WHERE p.account_id = a.id) as playlist_cnt,
            a.last_synced,
            IFNULL(a.credentials_invalid, 0) as credentials_invalid,
            a.invalid_reason,
            a.last_auth_error
        FROM services s
        -- Multi-cuenta: el LEFT JOIN plano se multiplicaba en una fila por
        -- cuenta activa y devolvía tarjetas duplicadas. Se acota a LA cuenta
        -- activa con la misma regla determinista que el resto de resolvedores
        -- (is_active = 1 ORDER BY id DESC LIMIT 1); con una sola cuenta el
        -- resultado es idéntico.
        LEFT JOIN accounts a ON a.id = (
            SELECT acc.id FROM accounts acc
            WHERE acc.service_id = s.id AND acc.is_active = 1
            ORDER BY acc.id DESC LIMIT 1
        )
        ORDER BY s.id
        "#
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Database error: {}", e))?;

    let snapshots = sqlx::query_as::<_, (String, i64, String, Option<i64>, i64, String, String)>(
        "SELECT s.name, c.account_id, c.collection, c.reported_total, c.imported_total, c.scanned_at, c.completeness
         FROM account_import_counts c
         JOIN accounts a ON a.id = c.account_id
         JOIN services s ON s.id = a.service_id
         ORDER BY s.id, a.id, c.collection",
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Database error: {e}"))?;
    let mut snapshots_by_service: std::collections::HashMap<
        String,
        Vec<crate::commands::types::AccountImportCount>,
    > = std::collections::HashMap::new();
    for (
        service,
        account_id,
        collection,
        reported_total,
        imported_total,
        scanned_at,
        completeness,
    ) in snapshots
    {
        snapshots_by_service.entry(service).or_default().push(
            crate::commands::types::AccountImportCount {
                account_id,
                collection,
                reported_total,
                imported_total,
                scanned_at,
                completeness,
            },
        );
    }

    Ok(statuses
        .into_iter()
        .map(
            |(
                name,
                account_id,
                email,
                cnt,
                fav_cnt,
                playlist_cnt,
                last_synced,
                credentials_invalid,
                invalid_reason,
                last_auth_error,
            )| ServiceStatus {
                account_import_counts: snapshots_by_service.remove(&name).unwrap_or_default(),
                name,
                connected: account_id.is_some(),
                account_email: email,
                library_count: cnt,
                favorites_count: fav_cnt,
                playlists_count: playlist_cnt,
                last_synced,
                credentials_invalid: credentials_invalid != 0,
                invalid_reason,
                last_auth_error,
            },
        )
        .collect())
}

// ==============================================
// SETTINGS COMMANDS
// ==============================================

/// Get application settings
#[tauri::command]
pub async fn get_app_settings(state: State<'_, AppState>) -> Result<AppSettings, String> {
    tracing::info!("get_app_settings called");

    let effective = resolve_effective_download_paths(&state.db)
        .await
        .map_err(|e| format!("Failed to resolve effective download path: {}", e))?;
    let quality: Option<(String,)> =
        sqlx::query_as("SELECT value FROM settings WHERE key = 'preferred_quality'")
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten();
    // #197: `auto_download_favorites` fuera de la superficie; el disparador de
    // auto-descarga de favoritos no existe (PLAN A-04).
    Ok(AppSettings {
        download_path: effective.library_root,
        preferred_quality: quality.map(|r| r.0).unwrap_or_else(|| "lossless".into()),
    })
}

/// Save application settings
#[tauri::command]
pub async fn service_save_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<String, String> {
    tracing::info!("save_settings called");

    if !settings.download_path.trim().is_empty() {
        let trimmed = settings.download_path.trim();
        // SB01 (#199): folder_settings.base_folder es la única superficie de
        // la ruta; sin espejo en la KV.
        let _ = crate::db::write_or_log("service_save_settings", sqlx::query(
            "UPDATE folder_settings SET base_folder = ?, updated_at = datetime('now') WHERE id = 1",
        )
        .bind(trimmed)
        .execute(&state.db)).await;
        state.storage_stats_cache.invalidate_all();
    }

    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('preferred_quality', ?)")
        .bind(&settings.preferred_quality)
        .execute(&state.db)
        .await
        .map_err(|e| e.to_string())?;

    Ok("Settings saved".into())
}

/// Import Qobuz library — delegates to perform_sync_service_with_emitter (S128B)
///
/// This command is kept for backwards compatibility with the UI; all
/// actual work and progress emission is performed by `perform_sync_service_with_emitter`.
#[tauri::command]
pub async fn import_qobuz_library(
    window: tauri::Window,
    state: tauri::State<'_, crate::AppState>,
    import_lock: tauri::State<'_, ImportLock>,
) -> Result<ImportResult, String> {
    let _guard = import_lock
        .0
        .try_lock()
        .map_err(|_| "An import is already in progress".to_string())?;

    tracing::info!(
        "import_qobuz_library: delegating to perform_sync_service_with_emitter (S128B / TASK-108)"
    );

    let mut prefs = perform_get_service_import_preferences(&state.db, "qobuz")
        .await
        .unwrap_or_default();
    prefs.purchases = true; // Ensure purchases are enabled when importing Qobuz library (TASK-108)

    match perform_sync_service_with_emitter(&state.db, "qobuz", None, Some(prefs), Some(&window))
        .await
    {
        Ok(result) => {
            let total_imported = result.imported_tracks_total;
            let total_skipped = result.skipped_tracks_total;
            Ok(ImportResult {
                imported: total_imported as i32,
                skipped: total_skipped as i32,
            })
        }
        Err(e) => {
            if e.starts_with("RequiresAuth:") {
                tracing::warn!("import_qobuz_library: authentication required — {}", e);
            } else {
                tracing::error!("import_qobuz_library error: {}", e);
            }
            Err(e)
        }
    }
}

/// Import Qobuz purchased tracks into library with is_purchased = 1 (TASK-108)
#[tauri::command]
pub async fn import_qobuz_purchases(
    window: tauri::Window,
    state: tauri::State<'_, crate::AppState>,
    import_lock: tauri::State<'_, ImportLock>,
) -> Result<ImportResult, String> {
    let _guard = import_lock
        .0
        .try_lock()
        .map_err(|_| "An import is already in progress".to_string())?;

    tracing::info!(
        "import_qobuz_purchases: delegating to perform_sync_service_with_emitter (TASK-108)"
    );

    let prefs = ImportPreferences {
        service_name: "qobuz".to_string(),
        favorite_tracks: false,
        favorite_albums: false,
        favorite_artists: false,
        playlists: false,
        purchases: true,
        ..Default::default()
    };

    match perform_sync_service_with_emitter(&state.db, "qobuz", None, Some(prefs), Some(&window))
        .await
    {
        Ok(result) => {
            let total_imported = result.imported_tracks_total;
            let total_skipped = result.skipped_tracks_total;
            Ok(ImportResult {
                imported: total_imported as i32,
                skipped: total_skipped as i32,
            })
        }
        Err(e) => {
            if e.starts_with("RequiresAuth:") {
                tracing::warn!("import_qobuz_purchases: authentication required — {}", e);
            } else {
                tracing::error!("import_qobuz_purchases error: {}", e);
            }
            Err(e)
        }
    }
}

/// Import Qobuz playlists and their metadata
#[tauri::command]
pub async fn import_qobuz_playlists(
    app: tauri::AppHandle,
    state: tauri::State<'_, crate::AppState>,
    import_lock: tauri::State<'_, ImportLock>,
) -> Result<ImportResult, String> {
    let _guard = import_lock
        .0
        .try_lock()
        .map_err(|_| "An import is already in progress".to_string())?;

    tracing::info!("import_qobuz_playlists called");

    // Load credentials
    let (account_id, creds) = load_service_credentials(&state.db, "qobuz").await?;

    // Qobuz requires app_id/app_secret from env for signing
    let app_id = std::env::var("QOBUZ_APP_ID")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string());
    let app_secret = std::env::var("QOBUZ_APP_SECRET")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_SECRET.to_string());

    // S186: shared resolver — stored token first, username/password auto-login fallback
    let user_auth_token = resolve_qobuz_user_auth_token(&state.db, account_id, &creds).await?;

    let client = crate::services::QobuzClient::new_with_token(app_id, app_secret, user_auth_token);

    // Call service implementation
    client.import_playlists(&state.db, account_id, &app).await
}

/// Import Tidal library
#[tauri::command]
pub async fn import_tidal_library(
    window: tauri::Window,
    state: tauri::State<'_, crate::AppState>,
    import_lock: tauri::State<'_, ImportLock>,
) -> Result<ImportResult, String> {
    let _guard = import_lock
        .0
        .try_lock()
        .map_err(|_| "An import is already in progress".to_string())?;

    tracing::info!("import_tidal_library called");

    // Use shared helper for credential loading
    let (account_id, creds) = load_service_credentials(&state.db, "tidal").await?;

    // Get access token
    let access_token = creds["access_token"]
        .as_str()
        .ok_or("Missing access token in stored credentials")?;

    // Get user_id and country from stored credentials
    let user_id = creds["user_id"]
        .as_str()
        .or_else(|| creds["user"]["userId"].as_str())
        .unwrap_or("0");

    let country = creds["country_code"]
        .as_str()
        .or_else(|| creds["user"]["countryCode"].as_str())
        .unwrap_or("US");

    // Initialize client
    let client = crate::services::TidalClient::new(access_token.to_string())
        .with_user(user_id.to_string(), country.to_string());

    // Fetch total count first (optional check)
    let _ = client.get_favorites(0, 1).await.ok();

    // Phase 1: Favorites (Warp Speed)
    let fav_res = client
        .import_favorites(&state.db, account_id, Some(&window))
        .await?;
    let (imported, skipped) = (fav_res.imported as i64, fav_res.skipped as i64);

    // Phase 2: Playlists (Warp Speed)
    let _ = client
        .import_playlists(&state.db, account_id, Some(&window))
        .await;

    // Phase 3: Favorite Albums (Warp Speed)
    let _ = client
        .import_favorite_albums(&state.db, account_id, Some(&window))
        .await;

    // Phase 4: Favorite Artists (Warp Speed)
    let _ = client
        .import_favorite_artists(&state.db, account_id, Some(&window))
        .await;

    // Update last_synced
    let _ = crate::db::write_or_log(
        "import_tidal_library",
        sqlx::query("UPDATE accounts SET last_synced = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(account_id)
            .execute(&state.db),
    )
    .await;

    // Use helper for complete event - Redundant broadcast to ensure UI clears all bars
    emit_import_complete(&window, "tidal", imported as u64, skipped as u64);
    emit_import_complete(&window, "tidal_playlists", 0, 0);
    emit_import_complete(&window, "tidal_albums", 0, 0);
    emit_import_complete(&window, "tidal_artists", 0, 0);
    emit_import_complete(&window, "tidal_library", 0, 0); // Some UI components use the library alias

    tracing::info!(
        "Tidal import complete: {} favorites imported, {} skipped",
        imported,
        skipped
    );

    Ok(ImportResult {
        imported: imported as i32,
        skipped: skipped as i32,
    })
}

/// Import Deezer library
#[tauri::command]
pub async fn import_deezer_library(
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<ImportResult, String> {
    tracing::info!("import_deezer_library called");

    // Use shared helper for credential loading
    let (account_id, creds) = load_service_credentials(&state.db, "deezer").await?;

    // Get ARL from stored credentials
    let arl = creds["arl"]
        .as_str()
        .or_else(|| creds["access_token"].as_str())
        .ok_or("Missing ARL in stored credentials")?;

    // Initialize client
    let mut client = crate::services::DeezerClient::new(arl.to_string());

    // Init client to get user_ID and check session
    if let Err(e) = client.init().await {
        tracing::warn!("Failed to init Deezer client: {}", e);
        // We continue only if we can find a user_id fallback, but usually init failure means invalid ARL.
        // However, we might have user_id in creds.
    }

    let user_id = client
        .user_id()
        .or_else(|| creds["user_id"].as_str().map(|s| s.to_string()))
        .ok_or("Deezer User ID not found. Please re-login.")?;

    // Fetch total count first
    let total_tracks = match client.get_favorites_public(&user_id, 0, 1).await {
        Ok((_, total)) => total,
        Err(e) => {
            tracing::warn!("Failed to fetch Deezer total: {}", e);
            0
        }
    };

    // Use shared helper for progress events
    emit_import_progress(
        &window,
        "deezer",
        "started",
        0,
        total_tracks as u64,
        &format!("Starting import of {} tracks...", total_tracks),
    );

    let mut offset = 0;
    let limit = 50; // Deezer limit
    let mut imported = 0;
    let mut skipped = 0;

    let deezer_service_id = client.get_service_id(&state.db, "deezer").await?;

    loop {
        let (tracks, _) = client.get_favorites_public(&user_id, offset, limit).await?;

        if tracks.is_empty() {
            break;
        }

        let batch_size = tracks.len();

        for track in tracks {
            // Get or create artist
            let artist_name = track.artist_name.clone().unwrap_or_default();
            let artist_id = client.get_or_create_artist(&state.db, &artist_name).await?;

            // Get or create album (using title since public track obj has album title)
            let album_title = track.album_title.clone().unwrap_or_default();
            let album_id = if !album_title.is_empty() {
                Some(
                    client
                        .get_or_create_album_by_title(&state.db, &album_title, artist_id)
                        .await?,
                )
            } else {
                None
            };

            // Get or create track
            let track_id = client
                .get_or_create_track(&state.db, &track, album_id)
                .await?;
            // Beta #42/#43: si la pista ya estaba en otro álbum, la edición que llegó
            // se le liga y no queda vacía (reglas #44 para el disco original).
            if let Some(album_db_id) = album_id {
                crate::services::orphan_albums::settle_imported_track_album(
                    &state.db,
                    track_id,
                    album_db_id,
                    false,
                )
                .await?;
            }

            // Link artist to track
            let _ = crate::db::write_or_log("import_deezer_library", sqlx::query(
                "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')"
            )
            .bind(track_id)
            .bind(artist_id)
            .execute(&state.db)).await;

            // Add to library entry (TASK-108: normalized added_at, heals 1970/NULL)
            let safe_added_at = crate::services::import_pagination::normalize_added_at(None);
            let result = sqlx::query(
                r#"
                INSERT INTO library_entries (account_id, track_id, is_liked, is_purchased, added_at)
                VALUES (?, ?, 1, 0, ?)
                ON CONFLICT(account_id, track_id) DO UPDATE SET
                    is_liked = 1,
                    added_at = CASE
                        WHEN library_entries.added_at IS NULL OR library_entries.added_at LIKE '1970-01-01%' THEN excluded.added_at
                        ELSE library_entries.added_at
                    END
                "#
            )
            .bind(account_id)
            .bind(track_id)
            .bind(&safe_added_at)
            .execute(&state.db)
            .await
            .map_err(|e| format!("DB error: {}", e))?;

            if result.rows_affected() > 0 {
                imported += 1;
            } else {
                skipped += 1;
            }

            // Add track source (assuming FLAC 16/44.1 available for now)
            let _ = crate::db::write_or_log(
                "import_deezer_library",
                sqlx::query(
                    r#"
                INSERT OR REPLACE INTO track_sources
                (track_id, service_id, service_track_id, format, bit_depth, sample_rate, available)
                VALUES (?, ?, ?, 'FLAC', 16, 44100, 1)
                "#,
                )
                .bind(track_id)
                .bind(deezer_service_id)
                .bind(track.id)
                .execute(&state.db),
            )
            .await;
        }

        // Update progress using helper
        emit_import_progress(
            &window,
            "deezer",
            "progress",
            (imported + skipped) as u64,
            total_tracks as u64,
            &format!(
                "Processed {} of {} tracks",
                imported + skipped,
                total_tracks
            ),
        );

        offset += limit;

        if batch_size < limit as usize {
            break;
        }
    }

    // Update last_synced
    let _ = crate::db::write_or_log(
        "import_deezer_library",
        sqlx::query("UPDATE accounts SET last_synced = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(account_id)
            .execute(&state.db),
    )
    .await;

    // Use helper for complete event
    emit_import_complete(&window, "deezer", imported as u64, skipped as u64);

    tracing::info!(
        "Deezer import complete: {} imported, {} skipped",
        imported,
        skipped
    );

    Ok(ImportResult { imported, skipped })
}

/// Totales del núcleo de likes de SoundCloud. Los comparten el comando legacy
/// `import_soundcloud_library` y el brazo "soundcloud" del motor unificado, de
/// modo que ambos caminos usan exactamente la misma persistencia.
// Cubierto por `tests/soundcloud_unified_engine_test.rs`.
#[derive(Debug, Clone, Default)]
pub struct SoundCloudLikesSyncTotals {
    /// Likes leídos del proveedor, incluidos los que fallan al persistir.
    pub seen: u64,
    /// Tracks que entraron en la biblioteca de la cuenta.
    pub imported: u64,
    /// Tracks ya presentes en el catálogo (idempotencia).
    pub skipped: u64,
    /// Milisegundos gastados hablando con la API de SoundCloud.
    pub api_fetch_ms: u64,
    /// Milisegundos gastados en enriquecimiento + persistencia.
    pub enrichment_ms: u64,
    /// Fallos de persistencia por track: se acumulan y no abortan el lote.
    pub errors: Vec<String>,
}

/// Núcleo de sincronización de likes de SoundCloud (F3-1/F3-3 del plan de
/// unificación, `docs/PLAN_UNIFICACION_IMPORTACION.md`): cada like entra por
/// `EnrichmentEngine`, con la misma identidad canónica que el resto del motor
/// —A) `track_sources(service_id, service_track_id)` → B) ISRC → C) columna
/// dedicada— y los mismos metadatos que los otros servicios: artista del sello
/// cuando `publisher_metadata` lo aporta, álbum y portada cuando hay dato.
/// Sustituye a la ruta CRUD directa que insertaba `tracks` crudo y deduplicaba
/// por título+duración.
///
/// Limitación de capacidad del servicio, no una integración pendiente:
/// SoundCloud solo expone `publisher_metadata` —y con él el ISRC— en los tracks
/// publicados por un sello o distribuidora. Los que se suben directamente
/// (remixes, bootlegs, sets de DJ) llegan sin ese bloque y sin ISRC, así que su
/// identidad se resuelve por Check A, el id de SoundCloud en `track_sources`.
///
/// #412: el recorrido no va a ciegas. `plan` sale de `likes_count` (`GET /me`):
/// con un total de 0 no se pide ninguna página; si las páginas planificadas no
/// caben en la cuota diaria del endpoint de likes, el recorrido no empieza; y
/// un `next_href` que repite una página ya leída o sigue más allá del margen
/// del plan (`SoundCloudLikesPlan::page_cap`) se corta con un hueco registrado
/// en vez de agotar la cuota.
// Cubierto por `tests/soundcloud_unified_engine_test.rs` y
// `tests/soundcloud_likes_quota_test.rs`.
pub async fn sync_soundcloud_likes_with_engine<F>(
    db: &DbPool,
    account_id: i64,
    soundcloud_service_id: i64,
    client: &crate::services::SoundCloudClient,
    plan: crate::services::soundcloud::SoundCloudLikesPlan,
    include_appearances: bool,
    mut on_track: F,
) -> Result<SoundCloudLikesSyncTotals, String>
where
    F: FnMut(&crate::services::enrichment::SyncTrackResult, u64, bool),
{
    let enrichment_engine = crate::services::enrichment::EnrichmentEngine::with_db(db.clone());
    let mut totals = SoundCloudLikesSyncTotals::default();
    let mut next_url: Option<String> = None;

    if let Some(planned_pages) = plan.planned_pages {
        if planned_pages == 0 {
            return Ok(totals);
        }
        client.likes_quota().ensure_capacity(planned_pages)?;
    }
    let page_cap = plan.page_cap();
    let mut pages_fetched: u64 = 0;
    let mut visited_cursors: std::collections::HashSet<String> = std::collections::HashSet::new();

    loop {
        if let Some(cap) = page_cap.filter(|cap| pages_fetched >= *cap) {
            totals.errors.push(format!(
                "SoundCloud likes: next_href continues past the {} pages planned from likes_count; walk stopped to protect the daily quota",
                cap
            ));
            break;
        }
        let t_api = std::time::Instant::now();
        let page = client.get_likes(next_url.as_deref()).await?;
        pages_fetched += 1;
        if let Some(url) = next_url.take() {
            visited_cursors.insert(url);
        }
        totals.api_fetch_ms += t_api.elapsed().as_millis() as u64;
        if page.collection.is_empty() {
            break;
        }
        let last_index = page
            .collection
            .iter()
            .rposition(|like| like.track.is_some());
        for (index, like) in page.collection.iter().enumerate() {
            let Some(track) = like.track.as_ref() else {
                continue;
            };
            totals.seen += 1;
            let sync_input = crate::services::enrichment::SyncTrackInput {
                origin_meta: crate::services::enrichment::OriginTrackMetadata {
                    title: Some(track.title.clone()),
                    artist: Some(track.attributed_artist().unwrap_or("Unknown").to_string()),
                    // `album_artist` solo cuando lo declara el sello: el nombre de
                    // la cuenta que subió el audio no es el artista del álbum.
                    album_artist: track.publisher_artist().map(str::to_string),
                    album: track.album_title().map(str::to_string),
                    isrc: track.isrc().map(str::to_string),
                    label: track.label().map(str::to_string),
                    release_year: track.release_year().map(|y| y.to_string()),
                    genre: track.genre.clone(),
                    source_name: "soundcloud".to_string(),
                    // Instante del like: es el `added_at` que se persiste.
                    added_at: like.created_at.clone(),
                    ..Default::default()
                },
                service_track_id: track.id.to_string(),
                service_name: "soundcloud".to_string(),
                service_id: soundcloud_service_id,
                account_id,
                include_appearances,
                is_favorite: true,
                format: Some("MP3".to_string()),
                // SoundCloud solo reparte audio con pérdida (la migración 0064 fija
                // `max_quality = lossy` y formato `mp3` para el servicio). Sin
                // `quality_score`: es una escala "más alto = mejor" que el motor
                // usa para elegir fuente, y el proveedor no expone bitrate por
                // pista — el legacy tampoco lo fijaba.
                audio_quality: Some(
                    classify_audio_tier(None, None, None, Some("MP3"))
                        .as_str()
                        .to_string(),
                ),
                cover_art_url: track.cover_art_url(),
                // SoundCloud ya entrega la duración en milisegundos.
                duration_ms: Some(track.duration),
                query_musicbrainz: false,
                ..Default::default()
            };
            let t_enrich = std::time::Instant::now();
            match enrich_persist_with_locked_retry(&enrichment_engine, db, sync_input).await {
                Ok(res) => {
                    totals.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                    if res.is_new_import {
                        totals.imported += 1;
                    } else {
                        totals.skipped += 1;
                    }
                    on_track(
                        &res,
                        totals.imported + totals.skipped,
                        Some(index) == last_index,
                    );
                }
                Err(e) => {
                    totals.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                    totals
                        .errors
                        .push(format!("SoundCloud track {}: {}", track.id, e));
                }
            }
        }
        next_url = page.next_href;
        match next_url.as_deref() {
            None => break,
            Some(cursor) if visited_cursors.contains(cursor) => {
                totals.errors.push(format!(
                    "SoundCloud likes: next_href repeats a page already read ({}); walk stopped to protect the daily quota",
                    cursor
                ));
                break;
            }
            Some(_) => {}
        }
    }

    Ok(totals)
}

/// Totales de la fase de playlists del sync de SoundCloud. Los comparte el
/// brazo "soundcloud" del motor unificado con el test de regresión, de modo
/// que la persistencia verificada es exactamente la de producción.
#[derive(Debug, Clone, Default)]
pub struct SoundCloudPlaylistsSyncTotals {
    /// Playlists leídas del proveedor, incluidas las que fallan al persistir.
    pub playlists_seen: u64,
    /// Playlists cuya fila se creó o actualizó en la biblioteca de la cuenta.
    pub playlists_synced: u64,
    /// Pistas leídas de las playlists, incluidas las que fallan al persistir.
    pub tracks_seen: u64,
    /// Pistas que entraron en la biblioteca de la cuenta.
    pub imported: u64,
    /// Pistas ya presentes en el catálogo (idempotencia).
    pub skipped: u64,
    /// Milisegundos gastados hablando con la API de SoundCloud.
    pub api_fetch_ms: u64,
    /// Milisegundos gastados en enriquecimiento + persistencia.
    pub enrichment_ms: u64,
    /// Fallos por playlist o pista: se acumulan y no abortan el lote.
    pub errors: Vec<String>,
}

/// Fase de playlists del sync de SoundCloud (completa el F3 del plan de
/// unificación, `docs/PLAN_UNIFICACION_IMPORTACION.md`): las playlists propias
/// de la cuenta llegan por `/me/library/playlists_without_albums` —el mismo
/// endpoint que ya recorre el servicio Python
/// (`scripts/services/soundcloud_service.py`)— y sus pistas por
/// `/playlists/{id}/tracks`. Cada pista entra por `EnrichmentEngine` con la
/// misma identidad canónica y el mismo enriquecimiento vía
/// `publisher_metadata` que los likes; la pertenencia se registra en
/// `playlist_tracks` y las posiciones se recompactan al terminar cada
/// playlist.
// Cubierto por `tests/soundcloud_unified_engine_test.rs`.
pub async fn sync_soundcloud_playlists_with_engine<F>(
    db: &DbPool,
    account_id: i64,
    soundcloud_service_id: i64,
    client: &crate::services::SoundCloudClient,
    include_appearances: bool,
    on_track: F,
) -> Result<SoundCloudPlaylistsSyncTotals, String>
where
    F: FnMut(&crate::services::enrichment::SyncTrackResult, &str, u64, bool),
{
    let all_playlists = ImportPreferences::default();
    sync_soundcloud_playlists_in_scope(
        db,
        account_id,
        soundcloud_service_id,
        client,
        include_appearances,
        &all_playlists,
        on_track,
    )
    .await
}

/// Igual que [`sync_soundcloud_playlists_with_engine`], pero solo expande las
/// playlists que entran en el alcance de `scope` (#78: refresco individual).
async fn sync_soundcloud_playlists_in_scope<F>(
    db: &DbPool,
    account_id: i64,
    soundcloud_service_id: i64,
    client: &crate::services::SoundCloudClient,
    include_appearances: bool,
    scope: &ImportPreferences,
    mut on_track: F,
) -> Result<SoundCloudPlaylistsSyncTotals, String>
where
    F: FnMut(&crate::services::enrichment::SyncTrackResult, &str, u64, bool),
{
    let enrichment_engine = crate::services::enrichment::EnrichmentEngine::with_db(db.clone());
    let mut totals = SoundCloudPlaylistsSyncTotals::default();
    let mut playlist_next_url: Option<String> = None;

    loop {
        let t_api = std::time::Instant::now();
        let page = client.get_playlists(playlist_next_url.as_deref()).await?;
        totals.api_fetch_ms += t_api.elapsed().as_millis() as u64;
        if page.collection.is_empty() {
            break;
        }
        for item in &page.collection {
            let Some(playlist) = item.playlist.as_ref() else {
                continue;
            };
            if !scope.includes_playlist(&playlist.id.to_string()) {
                continue;
            }
            totals.playlists_seen += 1;
            let playlist_title = playlist.display_name().to_string();

            // Fila de playlist + `playlist_sources`: la identidad remota
            // (cuenta, id de SoundCloud) manda, igual que en el brazo Deezer.
            // El endpoint no expone `sharing` ni portada; el servicio Python
            // también asume público por defecto.
            let playlist_db_id = match upsert_playlist_and_source(
                db,
                account_id,
                &playlist.id.to_string(),
                &playlist_title,
                playlist.description.as_deref(),
                playlist.user.as_ref().map(|u| u.username.as_str()),
                1,
                0,
                None,
                playlist.track_count.clamp(0, i64::from(i32::MAX)) as i32,
            )
            .await
            {
                Ok(Some(id)) => id,
                Ok(None) => {
                    tracing::debug!(
                        "SoundCloud playlist '{}' tombstoneada; el sync la salta",
                        playlist_title
                    );
                    continue;
                }
                Err(e) => {
                    totals.errors.push(format!(
                        "SoundCloud playlist '{}' upsert failed: {}",
                        playlist_title, e
                    ));
                    continue;
                }
            };
            totals.playlists_synced += 1;
            let local_tracks_before_sync =
                crate::services::playlist_canonical::read_playlist_track_ids(db, playlist_db_id)
                    .await?;

            // Pistas de la playlist, en el orden en que las guarda el usuario.
            let mut track_next_url: Option<String> = None;
            let mut processed_in_playlist: u64 = 0;
            // #403: huella ordenada del proveedor para aplicar el modo de conflicto.
            let mut provider_track_ids: Vec<i64> = Vec::new();
            loop {
                let t_tracks_api = std::time::Instant::now();
                let tracks_page = match client
                    .get_playlist_tracks(&playlist.id.to_string(), track_next_url.as_deref())
                    .await
                {
                    Ok(page) => page,
                    Err(error) => {
                        // #398: la página falló tras los reintentos del cliente;
                        // la fuente queda incompleta y no se fusiona.
                        crate::services::playlist_canonical::finish_playlist_expansion(
                            db,
                            playlist_db_id,
                            true,
                        )
                        .await;
                        return Err(error);
                    }
                };
                totals.api_fetch_ms += t_tracks_api.elapsed().as_millis() as u64;
                if tracks_page.collection.is_empty() {
                    break;
                }
                let last_index = tracks_page
                    .collection
                    .iter()
                    .rposition(|like| like.track.is_some());
                for (index, like) in tracks_page.collection.iter().enumerate() {
                    let Some(track) = like.track.as_ref() else {
                        continue;
                    };
                    totals.tracks_seen += 1;
                    let sync_input = crate::services::enrichment::SyncTrackInput {
                        origin_meta: crate::services::enrichment::OriginTrackMetadata {
                            title: Some(track.title.clone()),
                            artist: Some(
                                track.attributed_artist().unwrap_or("Unknown").to_string(),
                            ),
                            // `album_artist` solo cuando lo declara el sello: el
                            // nombre de la cuenta que subió el audio no es el
                            // artista del álbum.
                            album_artist: track.publisher_artist().map(str::to_string),
                            album: track.album_title().map(str::to_string),
                            isrc: track.isrc().map(str::to_string),
                            label: track.label().map(str::to_string),
                            release_year: track.release_year().map(|y| y.to_string()),
                            genre: track.genre.clone(),
                            source_name: "soundcloud".to_string(),
                            // Instante en que la pista entró en la playlist: es
                            // el `added_at` que se persiste.
                            added_at: like.created_at.clone(),
                            ..Default::default()
                        },
                        service_track_id: track.id.to_string(),
                        service_name: "soundcloud".to_string(),
                        service_id: soundcloud_service_id,
                        account_id,
                        include_appearances,
                        // Pertenencia a playlist: no es un like de la cuenta.
                        is_favorite: false,
                        format: Some("MP3".to_string()),
                        // SoundCloud solo reparte audio con pérdida; sin
                        // `quality_score`, misma decisión que los likes.
                        audio_quality: Some(
                            classify_audio_tier(None, None, None, Some("MP3"))
                                .as_str()
                                .to_string(),
                        ),
                        cover_art_url: track.cover_art_url(),
                        // SoundCloud ya entrega la duración en milisegundos.
                        duration_ms: Some(track.duration),
                        query_musicbrainz: false,
                        ..Default::default()
                    };
                    let t_enrich = std::time::Instant::now();
                    match enrich_persist_with_locked_retry(&enrichment_engine, db, sync_input).await
                    {
                        Ok(res) => {
                            totals.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                            // La pertenencia se registra aunque la pista ya
                            // estuviera en el catálogo (idempotencia por
                            // `INSERT OR IGNORE`), igual que en el brazo Deezer.
                            let _ = crate::db::write_or_log("sync_soundcloud_playlists_with_engine", sqlx::query(
                                "INSERT OR IGNORE INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
                            )
                            .bind(playlist_db_id)
                            .bind(res.track_id)
                            .bind((processed_in_playlist + 1) as i32)
                            .execute(db)).await;
                            provider_track_ids.push(res.track_id);
                            // L00 (#97): pertenencia de la colección
                            // playlist con su id local y el ítem del
                            // proveedor (SoundCloud no trae added_at por
                            // ítem de playlist).
                            let _ = crate::db::write_or_log(
                                "sync_soundcloud_playlists_with_engine",
                                crate::services::library_membership::record_membership(
                                    db,
                                    &crate::services::library_membership::MembershipWrite {
                                        account_id,
                                        track_id: res.track_id,
                                        collection:
                                            crate::services::library_membership::MembershipCollection::Playlist,
                                        collection_id: Some(playlist_db_id),
                                        provider_item: Some(track.id.to_string()),
                                        added_at: None,
                                    },
                                ),
                            )
                            .await;
                            if res.is_new_import {
                                totals.imported += 1;
                            } else {
                                totals.skipped += 1;
                            }
                            processed_in_playlist += 1;
                            on_track(
                                &res,
                                &playlist_title,
                                processed_in_playlist,
                                Some(index) == last_index,
                            );
                        }
                        Err(e) => {
                            totals.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                            totals
                                .errors
                                .push(format!("SoundCloud playlist track {}: {}", track.id, e));
                        }
                    }
                }
                track_next_url = tracks_page.next_href;
                if track_next_url.is_none() {
                    break;
                }
            }
            // TASK-79: Recompact positions sequentially 1..N and reconcile track_count
            let _ =
                crate::commands::playlists::recompact_playlist_positions(db, playlist_db_id).await;
            // #398/#403: el recorrido terminó; aplica el modo de conflicto,
            // certifica el total declarado y recalcula la canónica del grupo.
            crate::services::playlist_canonical::finish_playlist_import(
                db,
                playlist_db_id,
                false,
                account_id,
                &playlist.id.to_string(),
                &provider_track_ids,
                &local_tracks_before_sync,
            )
            .await;
        }
        playlist_next_url = page.next_href;
        if playlist_next_url.is_none() {
            break;
        }
    }

    Ok(totals)
}

/// Plan del recorrido de likes de SoundCloud desde el objeto de usuario (#412).
///
/// Una sola petición a `/me`, que no cuenta contra la cuota del endpoint de
/// likes. Solo una sesión rechazada (T02: 401/403) es `Err`; cualquier otro
/// fallo degrada a un plan desconocido —recorrido por `next_href`, cobertura
/// desconocida— y devuelve el aviso que el llamador debe registrar.
async fn soundcloud_likes_plan(
    client: &crate::services::SoundCloudClient,
) -> Result<
    (
        crate::services::soundcloud::SoundCloudLikesPlan,
        Option<String>,
    ),
    String,
> {
    use crate::services::soundcloud::{classify_soundcloud_error, SoundCloudLikesPlan};
    match client.get_current_user().await {
        Ok(user) => {
            let plan = SoundCloudLikesPlan::from_user(&user);
            let warning = plan.reported_track_likes.is_none().then(|| {
                "SoundCloud: the user object carries no likes_count; likes coverage stays unknown"
                    .to_string()
            });
            Ok((plan, warning))
        }
        Err(error)
            if classify_soundcloud_error(&error)
                == crate::sync::source::SourceErrorKind::AuthExpired =>
        {
            Err(error)
        }
        Err(error) => Ok((
            SoundCloudLikesPlan::unknown(),
            Some(format!(
                "SoundCloud: likes_count unavailable ({}); likes coverage stays unknown",
                error
            )),
        )),
    }
}

/// Resuelve credenciales, cliente y `service_id` de SoundCloud desde la cuenta
/// activa. Compartido por el comando legacy y el brazo del motor unificado para
/// que ambos hablen con el mismo cliente y el mismo criterio de credenciales.
async fn build_soundcloud_client(
    db: &DbPool,
) -> Result<(i64, crate::services::SoundCloudClient, i64), String> {
    let (account_id, creds) = load_service_credentials(db, "soundcloud").await?;

    let oauth_token = creds["oauth_token"]
        .as_str()
        .or_else(|| creds["access_token"].as_str())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or("Missing OAuth token in stored credentials")?;

    let user_id = creds["user_id"]
        .as_i64()
        .ok_or("Missing user_id in stored credentials")?;

    let client =
        crate::services::SoundCloudClient::new(oauth_token.to_string()).with_user_id(user_id);
    let soundcloud_service_id = client.get_service_id(db, "soundcloud").await?;

    Ok((account_id, client, soundcloud_service_id))
}

/// Import SoundCloud library
///
/// Envoltorio legacy del comando `import_soundcloud_library`: delega en el
/// mismo núcleo que el brazo "soundcloud" del motor unificado
/// (`sync_soundcloud_likes_with_engine`), de modo que la deduplicación es la
/// canónica del motor y no una segunda regla título+duración conviviendo con
/// ella. Solo conserva los eventos `import-progress`/`import-complete` que la UI
/// escucha en este comando.
async fn run_soundcloud_likes_import(
    db: &DbPool,
    mut on_progress: impl FnMut(u64),
) -> Result<(i64, i64), String> {
    let (account_id, client, soundcloud_service_id) = build_soundcloud_client(db).await?;
    let (plan, plan_warning) = soundcloud_likes_plan(&client).await?;
    if let Some(warning) = plan_warning {
        tracing::warn!("[run_soundcloud_likes_import] {}", warning);
    }

    let totals = sync_soundcloud_likes_with_engine(
        db,
        account_id,
        soundcloud_service_id,
        &client,
        plan,
        // SB03 (#198): el envoltorio legacy no recibe ImportPreferences; lee
        // la preferencia persistida del servicio (fábrica 0: histórico).
        sqlx::query_scalar::<_, bool>(
            "SELECT sync_include_appearances FROM service_sync_settings WHERE service_name = 'soundcloud'",
        )
        .fetch_optional(db)
        .await
        .unwrap_or(Some(false))
        .unwrap_or(false),
        |_res, processed, _page_finished| on_progress(processed),
    )
    .await?;

    if let Some(first_error) = totals.errors.first() {
        return Err(first_error.clone());
    }

    // Update last_synced
    let _ = crate::db::write_or_log(
        "run_soundcloud_likes_import",
        sqlx::query("UPDATE accounts SET last_synced = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(account_id)
            .execute(db),
    )
    .await;

    tracing::info!(
        "SoundCloud import complete: {} imported, {} skipped ({} likes seen)",
        totals.imported,
        totals.skipped,
        totals.seen
    );

    Ok((totals.imported as i64, totals.skipped as i64))
}

#[tauri::command]
pub async fn import_soundcloud_library(
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<ImportResult, String> {
    tracing::info!("import_soundcloud_library called");
    emit_import_progress(
        &window,
        "soundcloud",
        "started",
        0,
        0,
        "Starting SoundCloud import...",
    );
    let (imported, skipped) = run_soundcloud_likes_import(&state.db, |done| {
        emit_import_progress(
            &window,
            "soundcloud",
            "progress",
            done,
            done,
            &format!("Imported {} tracks...", done),
        );
    })
    .await?;
    tracing::info!(
        "SoundCloud import complete: {} imported, {} skipped",
        imported,
        skipped
    );
    emit_import_complete(&window, "soundcloud", imported as u64, skipped as u64);
    Ok(ImportResult {
        imported: imported as i32,
        skipped: skipped as i32,
    })
}

/// Result of an Apple Music library import: track counters plus the entity
/// counts and the non-fatal problems collected along the way (an album or
/// playlist expansion that failed is reported, never swallowed).
#[derive(Debug, Default, Clone)]
pub(crate) struct AppleMusicImportSummary {
    pub imported: i64,
    pub skipped: i64,
    pub albums_imported: i32,
    pub playlists_imported: i32,
    /// Songs walked in the favorites collection (the tracks own the favorites
    /// coverage axis, not the album/playlist expansions).
    pub songs_seen: i64,
    /// Provider totals declared once per collection; `None` when Apple omits
    /// `meta.total`, which the coverage axis must show as unknown.
    pub reported_favorites: Option<i64>,
    pub reported_albums: Option<i64>,
    pub reported_playlists: Option<i64>,
    pub warnings: Vec<String>,
}

/// Fases que el brazo `apple_music` reporta al mismo canal de progreso que el
/// resto de proveedores (issue #68).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppleMusicImportPhase {
    FetchingFavoriteTracks,
    ImportingFavoriteTracks,
    FetchingFavoriteAlbums,
    ImportingFavoriteAlbums,
    FetchingPlaylists,
    ImportingPlaylists,
}

impl AppleMusicImportPhase {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::FetchingFavoriteTracks => "fetching_favorite_tracks",
            Self::ImportingFavoriteTracks => "importing_favorite_tracks",
            Self::FetchingFavoriteAlbums => "fetching_favorite_albums",
            Self::ImportingFavoriteAlbums => "importing_favorite_albums",
            Self::FetchingPlaylists => "fetching_playlists",
            Self::ImportingPlaylists => "importing_playlists",
        }
    }
}

/// Un paso de progreso del importador de Apple Music.
#[derive(Debug, Clone)]
pub(crate) struct AppleMusicImportProgress {
    pub phase: AppleMusicImportPhase,
    /// Ítems procesados en esta fase.
    pub current: u64,
    /// Total declarado por el proveedor para esta fase, si lo publica.
    pub total: Option<u64>,
    /// Pistas importadas en esta fase.
    pub imported: u64,
    /// Pistas procesadas acumuladas en todas las fases (el callback legacy
    /// mostraba este acumulado, no el de una sola fase).
    pub processed_total: u64,
    pub message: String,
}

/// Resolve the canonical track row for an Apple Music library song.
///
/// `INSERT OR IGNORE` returns no row when `tracks.isrc` is already owned by
/// another service under a different title. The fallback must therefore look up
/// by ISRC, which is the cross-service identity, before the exact title lookup;
/// the old title+ISRC filter silently dropped those songs as `track_id = 0`.
#[cfg(test)]
async fn resolve_apple_music_track_id(
    db: &DbPool,
    title: &str,
    duration_ms: i64,
    isrc: Option<&str>,
) -> Result<i64, String> {
    let mut conn = db.acquire().await.map_err(|e| format!("DB error: {e}"))?;
    resolve_apple_music_track_id_conn(&mut conn, title, duration_ms, isrc).await
}

async fn resolve_apple_music_track_id_conn(
    conn: &mut sqlx::SqliteConnection,
    title: &str,
    duration_ms: i64,
    isrc: Option<&str>,
) -> Result<i64, String> {
    let canonical = crate::services::library_values::canonical_isrc(isrc);
    let isrc = canonical.as_deref();

    if let Some((track_id,)) = sqlx::query_as::<_, (i64,)>(
        "INSERT OR IGNORE INTO tracks (title, duration_ms, isrc) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(title)
    .bind(duration_ms)
    .bind(isrc)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| format!("DB error: {e}"))?
    {
        return Ok(track_id);
    }

    if let Some(isrc) = isrc {
        if let Some((track_id,)) =
            sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE isrc = ? LIMIT 1")
                .bind(isrc)
                .fetch_optional(&mut *conn)
                .await
                .map_err(|e| format!("DB error: {e}"))?
        {
            return Ok(track_id);
        }
    }

    // Legacy rows may predate the unique ISRC constraint; keep the exact
    // lookup as a last resort so an insert ignored for another reason is not
    // turned into a silent skip.
    let track_id =
        sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE title = ? AND isrc IS ? LIMIT 1")
            .bind(title)
            .bind(isrc)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| format!("DB error: {e}"))?
            .map(|(id,)| id)
            .unwrap_or(0);

    if track_id == 0 {
        tracing::warn!(
            "Could not resolve canonical track after insert was ignored: {} (ISRC: {:?})",
            title,
            isrc
        );
    }
    Ok(track_id)
}

/// Import Apple Music library — camino legacy del comando (`import_apple_music_library`
/// e `import_service`): cuenta activa y todas las colecciones que Apple expone.
/// El brazo `apple_music` del motor unificado llama al mismo núcleo con la
/// cuenta elegida y las preferencias de la corrida (issue #68).
async fn run_apple_music_library_import(
    db: &DbPool,
    mut on_progress: impl FnMut(u64) + Send,
) -> Result<AppleMusicImportSummary, String> {
    let (account_id, creds) = load_service_credentials(db, "apple_music").await?;
    let prefs = ImportPreferences {
        service_name: "apple_music".to_string(),
        favorite_tracks: true,
        favorite_albums: true,
        favorite_artists: false,
        playlists: true,
        purchases: false,
        library_history: false,
        include_appearances: false,
        force_retry_unavailable: false,
        only_playlist_ids: None,
        reopen_deleted_mixes: false,
    };
    run_apple_music_library_import_for_account(db, account_id, &creds, &prefs, |progress| {
        on_progress(progress.processed_total)
    })
    .await
}

/// Import Apple Music library for an explicit account and the run's
/// preferences.
/// COMPARTIDO por el comando legacy y el brazo "apple_music" del motor unificado.
/// Requiere music_user_token + developer_token en las credenciales dadas; el
/// storefront se lee de las mismas credenciales (o de `APPLE_MUSIC_STOREFRONT`).
/// Solo recorre las colecciones activadas: favoritos, álbumes y playlists.
async fn run_apple_music_library_import_for_account(
    db: &DbPool,
    account_id: i64,
    creds: &serde_json::Value,
    prefs: &ImportPreferences,
    mut on_progress: impl FnMut(AppleMusicImportProgress) + Send,
) -> Result<AppleMusicImportSummary, String> {
    let music_user_token = creds["music_user_token"]
        .as_str()
        .ok_or("Missing music_user_token in stored credentials")?;
    tracing::info!("music_user_token length: {}", music_user_token.len());

    let developer_token = creds["developer_token"].as_str().ok_or(
        "Missing developer_token in stored credentials - Apple Music requires a developer account",
    )?;
    tracing::info!("developer_token length: {}", developer_token.len());

    // Initialize client (storefront comes from the credentials, then the env).
    let client = crate::services::AppleMusicClient::from_credentials(
        developer_token.to_string(),
        music_user_token.to_string(),
        &creds,
    );
    tracing::info!("Apple Music storefront: {}", client.storefront());

    let mut summary = AppleMusicImportSummary::default();
    let mut imported = 0i64;
    let mut skipped = 0i64;
    let mut processed_total = 0u64;

    let apple_service_id = client.get_service_id(db, "apple_music").await?;
    tracing::info!("Apple Music service_id={}", apple_service_id);

    if prefs.favorite_tracks {
        on_progress(AppleMusicImportProgress {
            phase: AppleMusicImportPhase::FetchingFavoriteTracks,
            current: 0,
            total: None,
            imported: 0,
            processed_total: 0,
            message: "Importing Apple Music favorites...".to_string(),
        });

        let mut offset = 0;
        let limit = 100;

        loop {
            tracing::info!(
                "Fetching Apple Music library songs: offset={}, limit={}",
                offset,
                limit
            );
            let page = match client.get_library_songs(offset, limit).await {
                Ok(p) => p,
                Err(e) => {
                    tracing::error!("Apple Music API error: {}", e);
                    return Err(e);
                }
            };
            if summary.reported_favorites.is_none() {
                summary.reported_favorites = page.meta.as_ref().and_then(|m| m.total);
            }
            let reported_total = summary.reported_favorites.map(|total| total.max(0) as u64);

            let track_count = page.data.as_ref().map(|t| t.len()).unwrap_or(0);
            tracing::info!(
                "Apple Music API returned {} tracks, has_next: {}",
                track_count,
                page.next.is_some()
            );

            let tracks = match page.data {
                Some(t) if !t.is_empty() => t,
                _ => {
                    tracing::info!("No more tracks, breaking loop");
                    break;
                }
            };

            let outcomes = crate::sync::batch::run_chunked_immediate_tx(
                db,
                "apple_music_library_import",
                crate::sync::batch::ENRICHMENT_CHUNK_SIZE,
                &client,
                &tracks,
                |conn, client, _idx, track| {
                    Box::pin(async move {
                        let Some(ref attrs) = track.attributes else {
                            tracing::warn!("Track missing attributes: {:?}", track.id);
                            return Ok(None);
                        };
                        tracing::info!(
                            "Processing track: {} by {} (ISRC: {:?})",
                            &attrs.name,
                            &attrs.artist_name,
                            &attrs.isrc
                        );

                        // Get or create artist
                        let artist_id = client
                            .get_or_create_artist_conn(conn, &attrs.artist_name)
                            .await?;
                        tracing::debug!("Artist ID for {}: {}", &attrs.artist_name, artist_id);

                        // Get or create album so the song keeps its album identity even
                        // before the album expansion pass runs.
                        let apple_album_name = attrs
                            .album_name
                            .as_deref()
                            .map(str::trim)
                            .filter(|n| !n.is_empty());
                        let apple_album_id = if let Some(album_name) = apple_album_name {
                            Some(
                                client
                                    .get_or_create_album_conn(conn, album_name, artist_id)
                                    .await?,
                            )
                        } else {
                            None
                        };

                        // Create/update track. Reuses the canonical row by ISRC when
                        // another service already owns that recording.
                        let duration_ms = attrs.duration_in_millis.unwrap_or(0);
                        let track_id = resolve_apple_music_track_id_conn(
                            conn,
                            &attrs.name,
                            duration_ms,
                            attrs.isrc.as_deref(),
                        )
                        .await?;
                        tracing::debug!("Resolved Apple Music track ID: {}", track_id);

                        if track_id == 0 {
                            tracing::warn!("Skipping track with ID 0: {}", &attrs.name);
                            return Ok(Some(false));
                        }

                        // Beta #42/#43: el álbum que trae Apple Music queda con la pista,
                        // propia o ligada, en vez de quedarse vacío.
                        if let Some(album_db_id) = apple_album_id {
                            crate::services::orphan_albums::settle_imported_track_album_conn(
                                conn,
                                track_id,
                                album_db_id,
                                false,
                            )
                            .await?;
                        }

                        // Do not steal the Apple Music source slot from another edition
                        // that already owns it (neither by track nor by provider item).
                        let existing_apple_source: Option<String> = sqlx::query_scalar(
                            "SELECT service_track_id FROM track_sources WHERE track_id = ? AND service_id = ?",
                        )
                        .bind(track_id)
                        .bind(apple_service_id)
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(|e| format!("DB error: {e}"))?;
                        let source_track_id = track.source_track_id();
                        // Un id de biblioteca (`i.…`, puesto por la reparación de datos o
                        // por una importación sin id de catálogo) cede ante el de
                        // catálogo; nunca al revés.
                        let source_slot_conflict =
                            existing_apple_source.as_deref().is_some_and(|item| {
                                item != source_track_id
                                    && (!item.starts_with("i.") || source_track_id.starts_with("i."))
                            });

                        let existing_item_owner: Option<i64> = sqlx::query_scalar(
                            "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ?",
                        )
                        .bind(apple_service_id)
                        .bind(source_track_id)
                        .fetch_optional(&mut *conn)
                        .await
                        .map_err(|e| format!("DB error: {e}"))?;
                        let item_owner_conflict =
                            existing_item_owner.is_some_and(|owner| owner != track_id);

                        if source_slot_conflict {
                            tracing::warn!(
                                "Apple Music item {} resolves to track {} but that track already has Apple Music source {}; keeping the existing source",
                                track.id,
                                track_id,
                                existing_apple_source.as_deref().unwrap_or("<unknown>")
                            );
                        }
                        if item_owner_conflict {
                            tracing::warn!(
                                "Apple Music item {} is already linked to track {:?}; not moving its source to track {}",
                                track.id,
                                existing_item_owner,
                                track_id
                            );
                        }

                        // Add track-artist relation
                        let _ = crate::db::write_or_log(
                            "run_apple_music_library_import",
                            sqlx::query(
                                "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
                            )
                            .bind(track_id)
                            .bind(artist_id)
                            .execute(&mut *conn),
                        )
                        .await;

                        // Add to library entry (TASK-108: normalized added_at, heals 1970/NULL)
                        let safe_added_at =
                            crate::services::import_pagination::normalize_added_at(
                                attrs.date_added.as_deref(),
                            );
                        let result = sqlx::query(
                            r#"
                            INSERT INTO library_entries (account_id, track_id, is_liked, is_purchased, added_at)
                            VALUES (?, ?, 1, 0, ?)
                            ON CONFLICT(account_id, track_id) DO UPDATE SET
                                is_liked = 1,
                                added_at = CASE
                                    WHEN library_entries.added_at IS NULL OR library_entries.added_at LIKE '1970-01-01%' THEN excluded.added_at
                                    ELSE library_entries.added_at
                                END
                            "#,
                        )
                        .bind(account_id)
                        .bind(track_id)
                        .bind(&safe_added_at)
                        .execute(&mut *conn)
                        .await
                        .map_err(|e| format!("DB error: {}", e))?;

                        let was_imported = result.rows_affected() > 0;
                        if was_imported {
                            tracing::info!("Imported track: {} (ID: {})", &attrs.name, track_id);
                        } else {
                            tracing::info!(
                                "Track already in library: {} (ID: {})",
                                &attrs.name,
                                track_id
                            );
                        }

                        // L00 (#97): la pertenencia conserva el id de BIBLIOTECA
                        // (`track.id`); el id de catálogo es la identidad descargable
                        // y vive en `track_sources`, no aquí.
                        let _ = crate::db::write_or_log(
                            "run_apple_music_library_import",
                            crate::services::library_membership::insert_membership(
                                &mut *conn,
                                &crate::services::library_membership::MembershipWrite {
                                    account_id,
                                    track_id,
                                    collection:
                                        crate::services::library_membership::MembershipCollection::Favorite,
                                    collection_id: None,
                                    provider_item: Some(track.id.clone()),
                                    added_at: attrs.date_added.clone(),
                                },
                            ),
                        )
                        .await;
                        let _ = crate::db::write_or_log(
                            "run_apple_music_library_import",
                            crate::services::library_membership::refresh_track_library_added_at(
                                &mut *conn,
                                track_id,
                            ),
                        )
                        .await;

                        // Add track source, unless another edition already owns this
                        // Apple Music item or this track's Apple Music slot.
                        if !source_slot_conflict && !item_owner_conflict {
                            if let Err(e) = sqlx::query(
                                "INSERT OR REPLACE INTO track_sources (track_id, service_id, service_track_id, format, bit_depth, sample_rate, bitrate, quality_score, available) VALUES (?, ?, ?, 'AAC', 16, 44100, 256, NULL, 1)",
                            )
                            .bind(track_id)
                            .bind(apple_service_id)
                            .bind(source_track_id)
                            .execute(&mut *conn)
                            .await
                            {
                                tracing::warn!(
                                    "Apple Music track source persistence failed for {}: {}",
                                    track.id,
                                    e
                                );
                            }
                        }

                        Ok(Some(was_imported))
                    })
                },
            )
            .await?;

            for (track, outcome) in tracks.iter().zip(outcomes.into_iter()) {
                match outcome {
                    Ok(Some(true)) => {
                        imported += 1;
                    }
                    Ok(Some(false)) => {
                        skipped += 1;
                    }
                    Ok(None) => continue,
                    Err(e) => {
                        tracing::warn!(
                            "Apple Music: Failed to import favorite track {}: {}",
                            track.id,
                            e
                        );
                        skipped += 1;
                    }
                }
                summary.songs_seen += 1;
                processed_total += 1;
                on_progress(AppleMusicImportProgress {
                    phase: AppleMusicImportPhase::ImportingFavoriteTracks,
                    current: summary.songs_seen.max(0) as u64,
                    total: reported_total,
                    imported: imported.max(0) as u64,
                    processed_total,
                    message: format!(
                        "Importing Apple Music favorites ({}/{})",
                        summary.songs_seen,
                        reported_total
                            .map(|total| total.to_string())
                            .unwrap_or_else(|| "?".to_string())
                    ),
                });
            }

            let next_decision = crate::services::import_pagination::next_apple_music_offset(
                offset,
                tracks.len() as i32,
                limit,
                page.next.as_deref(),
                page.meta.as_ref().and_then(|m| m.total),
            );

            match next_decision {
                Some(next_off) => offset = next_off,
                None => break,
            }
        }
    }

    // Also import user's library albums (TASK-108) when the collection is
    // activated. A failure here is reported, never dropped: the songs are
    // already in, the albums simply did not land.
    if prefs.favorite_albums {
        on_progress(AppleMusicImportProgress {
            phase: AppleMusicImportPhase::FetchingFavoriteAlbums,
            current: 0,
            total: None,
            imported: 0,
            processed_total,
            message: "Importing Apple Music favorite albums...".to_string(),
        });
        let processed_before = processed_total;
        match client
            .import_albums_with_progress(db, account_id, |progress| {
                on_progress(AppleMusicImportProgress {
                    phase: AppleMusicImportPhase::ImportingFavoriteAlbums,
                    current: progress.entities_seen,
                    total: progress.reported_total.map(|total| total.max(0) as u64),
                    imported: progress.tracks_imported,
                    processed_total: processed_before + progress.tracks_imported,
                    message: format!(
                        "Importing Apple Music favorite albums ({}/{})",
                        progress.entities_seen,
                        progress
                            .reported_total
                            .map(|total| total.to_string())
                            .unwrap_or_else(|| "?".to_string())
                    ),
                });
            })
            .await
        {
            Ok(albums_res) => {
                imported += albums_res.imported as i64;
                skipped += albums_res.skipped as i64;
                summary.albums_imported = albums_res.entities;
                summary.reported_albums = albums_res.reported_total;
                processed_total = (imported + skipped).max(0) as u64;
                on_progress(AppleMusicImportProgress {
                    phase: AppleMusicImportPhase::ImportingFavoriteAlbums,
                    current: summary.albums_imported.max(0) as u64,
                    total: summary.reported_albums.map(|total| total.max(0) as u64),
                    imported: imported.max(0) as u64,
                    processed_total,
                    message: format!(
                        "Imported Apple Music favorite albums ({})",
                        summary.albums_imported
                    ),
                });
            }
            Err(album_err) => {
                tracing::error!("Apple Music album import failed: {}", album_err);
                summary
                    .warnings
                    .push(format!("Apple Music albums not imported: {}", album_err));
            }
        }
    }

    // Also import user's library playlists (TASK-108) when activated.
    if prefs.playlists {
        on_progress(AppleMusicImportProgress {
            phase: AppleMusicImportPhase::FetchingPlaylists,
            current: 0,
            total: None,
            imported: 0,
            processed_total,
            message: "Importing Apple Music playlists...".to_string(),
        });
        let processed_before = processed_total;
        match client
            .import_playlists_with_progress(db, account_id, |progress| {
                on_progress(AppleMusicImportProgress {
                    phase: AppleMusicImportPhase::ImportingPlaylists,
                    current: progress.entities_seen,
                    total: progress.reported_total.map(|total| total.max(0) as u64),
                    imported: progress.tracks_imported,
                    processed_total: processed_before + progress.tracks_imported,
                    message: format!(
                        "Importing Apple Music playlists ({}/{})",
                        progress.entities_seen,
                        progress
                            .reported_total
                            .map(|total| total.to_string())
                            .unwrap_or_else(|| "?".to_string())
                    ),
                });
            })
            .await
        {
            Ok(playlists_res) => {
                imported += playlists_res.imported as i64;
                skipped += playlists_res.skipped as i64;
                summary.playlists_imported = playlists_res.entities;
                summary.reported_playlists = playlists_res.reported_total;
                processed_total = (imported + skipped).max(0) as u64;
                on_progress(AppleMusicImportProgress {
                    phase: AppleMusicImportPhase::ImportingPlaylists,
                    current: summary.playlists_imported.max(0) as u64,
                    total: summary.reported_playlists.map(|total| total.max(0) as u64),
                    imported: imported.max(0) as u64,
                    processed_total,
                    message: format!(
                        "Imported Apple Music playlists ({})",
                        summary.playlists_imported
                    ),
                });
            }
            Err(playlists_err) => {
                tracing::error!("Apple Music playlist import failed: {}", playlists_err);
                summary.warnings.push(format!(
                    "Apple Music playlists not imported: {}",
                    playlists_err
                ));
            }
        }
    }

    // Update last_synced
    let _ = crate::db::write_or_log(
        "run_apple_music_library_import",
        sqlx::query("UPDATE accounts SET last_synced = CURRENT_TIMESTAMP WHERE id = ?")
            .bind(account_id)
            .execute(db),
    )
    .await;

    tracing::info!(
        "Apple Music import complete: {} imported, {} skipped",
        imported,
        skipped
    );

    summary.imported = imported;
    summary.skipped = skipped;
    Ok(summary)
}

#[tauri::command]
pub async fn import_apple_music_library(
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<ImportResult, String> {
    tracing::info!("import_apple_music_library called");
    emit_import_progress(
        &window,
        "apple_music",
        "started",
        0,
        0,
        "Starting Apple Music import...",
    );
    let summary = run_apple_music_library_import(&state.db, |done| {
        emit_import_progress(
            &window,
            "apple_music",
            "progress",
            done,
            done,
            &format!("Imported {} tracks...", done),
        );
    })
    .await?;
    tracing::info!(
        "Apple Music import complete: {} imported, {} skipped",
        summary.imported,
        summary.skipped
    );
    for warning in &summary.warnings {
        tracing::warn!("{}", warning);
    }
    emit_import_complete(
        &window,
        "apple_music",
        summary.imported as u64,
        summary.skipped as u64,
    );
    Ok(ImportResult {
        imported: summary.imported as i32,
        skipped: summary.skipped as i32,
    })
}

/// Helper to extract user ID from JWT token payload (`sub` or `userId`/`user_id` claim).
pub fn extract_user_id_from_jwt(token: &str) -> Option<String> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() == 3 {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
        let payload = parts[1];
        let decoded = URL_SAFE_NO_PAD
            .decode(payload)
            .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
            .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload))
            .ok()?;
        let json: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
        if let Some(sub) = json.get("sub").and_then(|v| v.as_str()) {
            let trimmed = sub.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if let Some(uid) = json.get("userId").or_else(|| json.get("user_id")) {
            if let Some(s) = uid.as_str() {
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            } else if let Some(n) = uid.as_i64() {
                return Some(n.to_string());
            }
        }
    }
    None
}

/// Resolve credentials for Tidal import:
/// 1. Query active account from `accounts` JOIN `services`
/// 2. If no active account in DB, check dev fallback `TIDAL_ACCESS_TOKEN` (never mock User ID)
/// 3. Returns (account_id, access_token, user_id, country_code)
pub async fn resolve_tidal_import_credentials(
    db: &sqlx::SqlitePool,
) -> Result<(i64, String, String, String), String> {
    use sqlx::Row;

    let account_row = sqlx::query(
        "SELECT a.* FROM accounts a \
         JOIN services s ON s.id = a.service_id \
         WHERE LOWER(s.name) = 'tidal' AND a.is_active = 1 \
         ORDER BY a.id DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database error querying accounts: {}", e))?;

    if let Some(row) = account_row {
        let id: i64 = row.try_get("id").map_err(|e| e.to_string())?;
        let creds_invalid: Option<i64> = row.try_get("credentials_invalid").ok();
        if creds_invalid.unwrap_or(0) != 0 {
            return Err("RequiresAuth: Tidal account credentials marked invalid. Please reconnect in Settings > Accounts.".to_string());
        }

        let col_user_id: Option<String> = row.try_get("user_id").ok().flatten();
        let col_country_code: Option<String> = row.try_get("country_code").ok().flatten();

        let raw_creds: String = row
            .try_get("credentials_json")
            .map_err(|e| format!("Missing credentials_json in account: {}", e))?;

        // Decrypt credentials with transparent plaintext fallback
        let decrypted = crate::crypto::decrypt(&raw_creds).unwrap_or_else(|_| raw_creds.clone());
        let creds_val: serde_json::Value = serde_json::from_str(&decrypted)
            .map_err(|e| format!("Failed to parse Tidal credentials JSON: {}", e))?;

        let token = creds_val
            .get("access_token")
            .or_else(|| creds_val.get("accessToken"))
            .or_else(|| creds_val.get("token"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .ok_or_else(|| "Missing access_token in Tidal credentials".to_string())?;

        let uid = col_user_id
            .or_else(|| {
                creds_val
                    .get("user_id")
                    .or_else(|| creds_val.get("userId"))
                    .or_else(|| creds_val.get("user").and_then(|u| u.get("userId")))
                    .or_else(|| creds_val.get("user").and_then(|u| u.get("id")))
                    .and_then(|v| {
                        if let Some(s) = v.as_str() {
                            let trimmed = s.trim();
                            if !trimmed.is_empty() {
                                Some(trimmed.to_string())
                            } else {
                                None
                            }
                        } else {
                            v.as_i64().map(|n| n.to_string())
                        }
                    })
            })
            .or_else(|| extract_user_id_from_jwt(&token))
            .ok_or_else(|| "Missing user_id in Tidal credentials".to_string())?;

        let country = col_country_code
            .or_else(|| {
                creds_val
                    .get("country_code")
                    .or_else(|| creds_val.get("countryCode"))
                    .or_else(|| creds_val.get("user").and_then(|u| u.get("countryCode")))
                    .or_else(|| creds_val.get("country"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| "US".to_string());

        Ok((id, token, uid, country))
    } else if let Ok(env_token) = std::env::var("TIDAL_ACCESS_TOKEN") {
        // Development fallback: only when no active account exists in database
        let tidal_service_id: (i64,) =
            sqlx::query_as("SELECT id FROM services WHERE LOWER(name) = 'tidal'")
                .fetch_one(db)
                .await
                .map_err(|e| e.to_string())?;

        let id: i64 = insert_synthetic_account(db, tidal_service_id.0, "Tidal User").await?;

        let uid = std::env::var("TIDAL_USER_ID")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| extract_user_id_from_jwt(&env_token))
            .ok_or_else(|| {
                "TIDAL_USER_ID not configured and could not be extracted from TIDAL_ACCESS_TOKEN"
                    .to_string()
            })?;

        let country = std::env::var("TIDAL_COUNTRY_CODE")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "US".to_string());

        Ok((id, env_token, uid, country))
    } else {
        Err("No active account found for service tidal".to_string())
    }
}

/// Inserta la cuenta SINTÉTICA de un fallback por variables de entorno
/// (tidal/qobuz/deezer) y devuelve su id.
///
/// Multi-cuenta: antes cada uno de esos brazos hacía
/// `INSERT OR REPLACE … (service_id, display_name, is_active) VALUES (?, 'X User', 1)`.
/// Con `email` NULL la UNIQUE(service_id, email) de 0002 no bloquea nada, así que
/// la sentencia insertaba una fila nueva en cada importación y dejaba VARIAS
/// cuentas activas del mismo servicio (el resolvedor `is_active = 1 ORDER BY id
/// DESC` empezaba a saltar entre ellas).
///
/// Se mantiene la creación de una fila nueva —no se pasa por
/// `upsert_service_account` a propósito: estas filas son sintéticas y NO tienen
/// credenciales propias, así que revivir una fila real del mismo servicio
/// sobrescribiría sus credenciales con un blob sintético— pero dentro de una
/// transacción que desactiva a las hermanas, que es lo que el upsert del login
/// garantiza para las cuentas reales.
async fn insert_synthetic_account(
    db: &sqlx::SqlitePool,
    service_id: i64,
    display_name: &str,
) -> Result<i64, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to begin synthetic account insert: {}", e))?;

    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active, created_at)
         VALUES (?, ?, 1, CURRENT_TIMESTAMP) RETURNING id",
    )
    .bind(service_id)
    .bind(display_name)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;

    sqlx::query("UPDATE accounts SET is_active = 0 WHERE service_id = ? AND id != ?")
        .bind(service_id)
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(account_id)
}

#[tauri::command]
pub async fn import_service(
    service_name: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    tracing::info!("import_service called for: {}", service_name);

    match service_name.to_lowercase().as_str() {
        "spotify" => {
            // For Spotify, we need OAuth flow - return the auth URL
            // S196: credentials resolved from DB settings first, env fallback (dev).
            let config = crate::commands::resolve_spotify_config(&state.db)
                .await
                .map_err(|e| e.to_string())?;
            let auth_url = config.auth_url(SPOTIFY_SCOPES);
            Ok(format!("Open this URL to login:\n{}", auth_url))
        }
        "qobuz" => {
            // Use env credentials
            let app_id = std::env::var("QOBUZ_APP_ID").map_err(|_| "Qobuz credentials not configured. Set QOBUZ_APP_ID and QOBUZ_APP_SECRET environment variables.")?;
            let app_secret =
                std::env::var("QOBUZ_APP_SECRET").map_err(|_| "Qobuz credentials not configured. Set QOBUZ_APP_ID and QOBUZ_APP_SECRET environment variables.")?;
            let username = std::env::var("QOBUZ_USERNAME").map_err(|_| "QOBUZ_USERNAME not set")?;
            let password = std::env::var("QOBUZ_PASSWORD").map_err(|_| "QOBUZ_PASSWORD not set")?;

            // Login and get user auth token
            let client = crate::services::QobuzClient::new(app_id.clone(), app_secret.clone());
            let user_auth_token = client.login(&username, &password).await?;

            // Get Qobuz account
            let qobuz_service_id: (i64,) =
                sqlx::query_as("SELECT id FROM services WHERE name = 'qobuz'")
                    .fetch_one(&state.db)
                    .await
                    .map_err(|e| e.to_string())?;

            let account_id: i64 =
                insert_synthetic_account(&state.db, qobuz_service_id.0, "Qobuz User").await?;

            // Create client with token and import — reuse already-validated app_id/app_secret
            let authed_client =
                crate::services::QobuzClient::new_with_token(app_id, app_secret, user_auth_token);
            let result = authed_client.import_library(&state.db, account_id).await?;
            Ok(format!(
                "Qobuz: {} imported, {} skipped",
                result.imported, result.skipped
            ))
        }
        "tidal" => {
            let (account_id, access_token, user_id, country_code) =
                resolve_tidal_import_credentials(&state.db).await?;

            let mut client =
                crate::services::TidalClient::new(access_token).with_user(user_id, country_code);

            if let Ok(base_url) = std::env::var("TIDAL_API_BASE_URL") {
                if !base_url.trim().is_empty() {
                    client = client.with_base_url(base_url);
                }
            }

            let result = client.import_favorites(&state.db, account_id, None).await?;
            Ok(format!(
                "Tidal: {} imported, {} skipped",
                result.imported, result.skipped
            ))
        }
        "deezer" => {
            let arl = std::env::var("DEEZER_ARL").map_err(|_| "DEEZER_ARL not set")?;

            let deezer_service_id: (i64,) =
                sqlx::query_as("SELECT id FROM services WHERE name = 'deezer'")
                    .fetch_one(&state.db)
                    .await
                    .map_err(|e| e.to_string())?;

            let account_id: i64 =
                insert_synthetic_account(&state.db, deezer_service_id.0, "Deezer User").await?;

            let mut client = crate::services::DeezerClient::new(arl);
            let result = client.import_library(&state.db, account_id).await?;
            Ok(format!(
                "Deezer: {} imported, {} skipped",
                result.imported, result.skipped
            ))
        }
        "apple_music" => {
            load_service_credentials(&state.db, "apple_music")
                .await
                .map_err(|e| format!("RequiresAuth: {}", e))?;
            let summary = run_apple_music_library_import(&state.db, |_| {}).await?;
            Ok(format!(
                "Apple Music: {} imported, {} skipped ({} albums, {} playlists)",
                summary.imported,
                summary.skipped,
                summary.albums_imported,
                summary.playlists_imported
            ))
        }
        _ => Err(format!("Unknown service: {}", service_name)),
    }
}

/// Perform unified synchronization for a service using real auth checks and granular preferences (delegates to perform_sync_service_with_emitter)
pub async fn perform_sync_service(
    db: &sqlx::SqlitePool,
    service_name: &str,
    account_id_opt: Option<i64>,
    preferences_opt: Option<ImportPreferences>,
) -> Result<ServiceSyncResult, String> {
    perform_sync_service_with_emitter(
        db,
        service_name,
        account_id_opt,
        preferences_opt,
        None::<&()>,
    )
    .await
}

/// S195(c): catalog upsert with retry-on-locked.
///
/// The upsert runs as a DEFERRED transaction that reads and then writes; when the
/// background EnrichmentWorker (or any other pool writer) commits in between,
/// SQLite fails the write upgrade with `SQLITE_BUSY_SNAPSHOT` (code 5) WITHOUT
/// consulting `busy_timeout` (see `db::is_sqlite_locked_error`). The failed
/// transaction rolls back completely, so re-running the whole idempotent upsert
/// is safe. Two bounded attempts after backoff turn the observed
/// "1 failure per ~9k tracks" race into a transparent retry instead of a lost
/// library item; non-locked errors are returned untouched.
/// FIX 2026-08-25 ("credenciales Tidal duran muy poco"): tras un 401 en sync
/// intenta UNA vez un refresh forzado. `Some(nuevo_token)` ⇒ el 401 era
/// recuperable (skew, rotación en vuelo, TTL justo); `None` ⇒ el propio
/// refresh fue rechazado / no hay refresh-token y procede invalidar la cuenta.
async fn tidal_force_refresh_after_401(db: &sqlx::SqlitePool, account_id: i64) -> Option<String> {
    let http_client = crate::download::http_client::create_http_client();
    let (creds_opt, _) =
        crate::services::tidal_pipeline::resolve_and_refresh_gui_credentials_for_account(
            db,
            &http_client,
            Some(account_id),
            true,
        )
        .await;
    creds_opt.map(|c| c.access_token)
}

/// A03-ter (#342): el 401/403 reactivo del sync pasa por la puerta única de
/// `account_refresh` (ADR-0007 decisión 14). En producción el transporte no
/// tiene refresco programático para estos servicios: el intento termina en
/// `NotRefreshable` y la cuenta se marca — el mismo estado final que el
/// `mark_account_credentials_invalid` directo que había, ahora con la puerta
/// anti-bucle compartida (una cuenta ya marcada no se re-marca ni se
/// re-emite) y con la distinción de decisión 12 (un fallo transitorio del
/// refresco no marca). Mejor esfuerzo: un fallo de la puerta no cambia el
/// resultado del brazo.
pub(crate) async fn sync_reactive_credential_rejection(
    db: &sqlx::SqlitePool,
    service: &str,
    account_id: i64,
    status: u16,
    reason: &str,
) {
    sync_reactive_credential_rejection_with_transport(
        db,
        service,
        account_id,
        status,
        reason,
        &account_refresh::ProductionRefreshTransport::default(),
    )
    .await
}

/// Seam de pruebas: la misma puerta con transporte inyectable.
pub(crate) async fn sync_reactive_credential_rejection_with_transport(
    db: &sqlx::SqlitePool,
    service: &str,
    account_id: i64,
    status: u16,
    reason: &str,
    transport: &dyn account_refresh::CredentialRefreshTransport,
) {
    match account_refresh::handle_credential_rejection(
        db, service, account_id, status, transport, reason,
    )
    .await
    {
        Ok(outcome) => tracing::debug!(
            service,
            account_id,
            status,
            ?outcome,
            "reactive credential rejection handled by the shared gate"
        ),
        Err(e) => tracing::warn!(
            service,
            account_id,
            status,
            error = %e,
            "reactive credential rejection could not be recorded"
        ),
    }
}

pub(crate) async fn enrich_persist_with_locked_retry(
    engine: &crate::services::enrichment::EnrichmentEngine,
    db: &sqlx::SqlitePool,
    input: crate::services::enrichment::SyncTrackInput,
) -> Result<crate::services::enrichment::SyncTrackResult, String> {
    let mut attempt: u32 = 0;
    loop {
        match engine
            .enrich_and_persist_sync_track(db, input.clone())
            .await
        {
            Ok(res) => return Ok(res),
            Err(e) if crate::db::is_sqlite_locked_error(&e) && attempt < 5 => {
                attempt += 1;
                // Backoff exponencial: 200/400/800/1600/3200 ms. Con BEGIN
                // IMMEDIATE esto es defensa en profundidad (los escritores ya
                // se hacen fila en busy_timeout), pero cubre colisiones de
                // lectores/checkpoint y BDs externas.
                let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                tracing::warn!(
                    attempt,
                    backoff_ms,
                    error = %e,
                    "[S195] SQLite locked during catalog upsert (BUSY_SNAPSHOT escapes busy_timeout); retrying whole transaction"
                );
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
            }
            Err(e) => return Err(e),
        }
    }
}

/// True when `err` is Spotify's scope-denied response for an endpoint whose
/// scope was never granted to the stored token: HTTP 403 plus the
/// "Insufficient client scope" reason string (e.g. /me/following without
/// `user-follow-read`). A missing scope must degrade to a warning instead of
/// failing the whole sync — tokens issued before the scope existed keep
/// syncing everything else until the user re-authenticates.
fn is_spotify_scope_forbidden_error(err: &str) -> bool {
    crate::download::resolver::mentions_auth_status(err)
        && err.to_lowercase().contains("insufficient client scope")
}

/// True when `err` is SoundCloud's answer to a rejected/expired OAuth token.
/// `SoundCloudClient::get_likes` formats non-success responses as
/// `"SoundCloud API error {status}: {body}"`, so a 401 always carries this
/// prefix; the engine turns it into RequiresAuth + credential invalidation
/// instead of a generic sync error.
fn is_soundcloud_auth_error(err: &str) -> bool {
    err.contains("SoundCloud API error 401")
}

/// True only when Qobuz explicitly rejected the session. The status is read
/// from the client's structured error prefix, never from an arbitrary
/// substring: provider item IDs can contain "401", and matching those used to
/// mark healthy accounts as needing re-authentication.
pub(crate) fn is_qobuz_auth_error(error: &str) -> bool {
    if error == "Authentication required" || error.contains("User authentication is required") {
        return true;
    }
    // `reqwest::StatusCode` renders as "401 Unauthorized", while tests and
    // older logs use "401". Read the status token, not a substring of the
    // provider body (where a track ID may contain "401").
    qobuz_error_status(error) == Some("401")
}

pub(crate) fn qobuz_error_status(error: &str) -> Option<&str> {
    let rest = error.strip_prefix("Qobuz API error (")?;
    rest.split([' ', ')']).next()
}

/// True only when Tidal explicitly rejected the session. Tidal client errors
/// are `"Tidal API error {status}: {body}"`; read the status token so an item
/// ID in the body cannot impersonate a 401.
fn is_tidal_auth_error(error: &str) -> bool {
    if error.starts_with("RequiresAuth:")
        || crate::services::session_verdict::expired_service(error).is_some()
        || crate::services::session_verdict::blocked_service(error).is_some()
    {
        return true;
    }
    let rest = match error.strip_prefix("Tidal API error ") {
        Some(rest) => rest,
        None => return false,
    };
    rest.split([' ', ':']).next() == Some("401")
}

/// Build a bounded, UI-facing summary of per-item sync errors. The full vector
/// stays in `ServiceSyncResult` for diagnostics, but a progress event must not
/// serialize thousands of provider strings into the IPC payload.
fn summarize_sync_errors(errors: &[String], max_items: usize) -> String {
    let mut summary = errors
        .iter()
        .take(max_items)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if errors.len() > max_items {
        summary.push_str(&format!("; … {} more", errors.len() - max_items));
    }
    summary
}

/// Stable grouping reason for a per-item sync error.
///
/// Per-item messages wrap a provider/id prefix around the actual cause
/// ("Tidal playlist track error for 123: needs_review: …"). Keeping only the
/// tail after the last ": " groups thousands of items into a handful of
/// actionable reasons; the full strings are still returned to the caller.
fn sync_error_kind(error: &str) -> String {
    let tail = error
        .rsplit_once(": ")
        .map(|(_, tail)| tail.trim())
        .unwrap_or_else(|| error.trim());
    let mut kind: String = tail.chars().take(120).collect();
    if tail.chars().count() > 120 {
        kind.push('…');
    }
    kind
}

/// Frequency-ordered per-item error reasons (most common first).
fn sync_error_kinds(errors: &[String]) -> Vec<(String, usize)> {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for error in errors {
        *counts.entry(sync_error_kind(error)).or_insert(0) += 1;
    }
    let mut kinds: Vec<(String, usize)> = counts.into_iter().collect();
    kinds.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    kinds
}

fn format_sync_error_kinds(kinds: &[(String, usize)], max: usize) -> String {
    kinds
        .iter()
        .take(max)
        .map(|(kind, count)| format!("{count}x {kind}"))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Retry an idempotent Qobuz GET at the sync boundary.
///
/// Unlike Spotify and Tidal, the Qobuz client has no response-level retry
/// policy. A single transient failure used to abort the remaining pages of a
/// collection. Auth/permission/client errors are terminal; transport, rate
/// limit and server errors get two exponential-backoff retries.
async fn qobuz_sync_with_retry<T, F, Fut>(mut fetch: F) -> Result<T, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>>,
{
    let max_attempts = crate::services::network_settings::max_attempts(3);
    let mut attempt: u32 = 0;
    loop {
        match fetch().await {
            Ok(value) => return Ok(value),
            Err(error) if attempt + 1 < max_attempts && qobuz_error_is_retryable(&error) => {
                let delay = crate::services::network_settings::delay(
                    std::time::Duration::from_millis(500 * 2u64.pow(attempt)),
                );
                tracing::warn!(
                    "Qobuz sync request failed (attempt {}/{}), retrying in {:?}: {}",
                    attempt + 1,
                    max_attempts,
                    delay,
                    error
                );
                tokio::time::sleep(delay).await;
                attempt += 1;
            }
            Err(error) => {
                tracing::error!(
                    "Qobuz sync request failed after {} attempt(s): {}",
                    attempt + 1,
                    error
                );
                return Err(error);
            }
        }
    }
}

fn qobuz_error_is_retryable(error: &str) -> bool {
    // Auth, permission, malformed request and not-found are terminal.
    if is_qobuz_auth_error(error)
        || error.contains("login rejected")
        || error.contains("Failed to parse Qobuz login")
    {
        return false;
    }
    if let Some(status) = qobuz_error_status(error) {
        if matches!(status, "400" | "403" | "404" | "422") {
            return false;
        }
    }
    true
}

/// Perform unified synchronization for a service with explicit progress emitter (S128B)
///
/// BD-9: a service sync is the longest non-download operation in the app (remote
/// fetch, entity expansion, enrichment, thousands of catalog upserts). It is
/// journaled so a crash mid-sync is visible at startup instead of silently
/// leaving a half-imported library. The journal is best-effort: it never turns a
/// successful sync into a failure, and a failure to open it only costs the
/// recovery trail.
pub async fn perform_sync_service_with_emitter<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    service_name: &str,
    account_id_opt: Option<i64>,
    preferences_opt: Option<ImportPreferences>,
    emitter: Option<&E>,
) -> Result<ServiceSyncResult, String> {
    use crate::services::operation_recovery::{
        begin_service_sync_operation, classify_operation_error, JournaledOperation,
    };
    use syncify_core_domain::OperationType;

    let service_normalized = service_name.to_lowercase();

    // #405 (ADR-0006, decisiones 14 y 31): las cuentas del mismo servicio
    // comparten la cuota de aplicación del proveedor, así que sus corridas se
    // serializan aquí, antes de abrir el journal y de tomar el lock de cuenta.
    // Una petición que encuentra el servicio ocupado espera su turno; nunca
    // cancela la corrida en curso. Servicios distintos no comparten puerta.
    let _service_sync_guard =
        crate::services::concurrency_manager::acquire_service_sync_gate(&service_normalized).await;

    // C-39: los corazones que no llegaron se mandan antes de traer la biblioteca.
    crate::commands::retry_pending_favorites_before_sync(db, &service_normalized).await;

    let journal: Option<JournaledOperation> =
        begin_service_sync_operation(db, service_name, account_id_opt).await;

    let result = perform_sync_service_with_emitter_inner(
        db,
        service_name,
        account_id_opt,
        preferences_opt,
        emitter,
        journal.as_ref(),
    )
    .await;

    match result {
        Ok(sync_result) => {
            if let Some(ref j) = journal {
                j.commit(Some(&format!(
                    "service={} success={} imported_tracks={} imported_albums={} total_ms={}",
                    service_normalized,
                    sync_result.success,
                    sync_result.imported_tracks_total,
                    sync_result.albums_total,
                    sync_result
                        .phase_timings
                        .as_ref()
                        .map(|t| t.total_elapsed_ms)
                        .unwrap_or(0)
                )))
                .await;
            }
            Ok(sync_result)
        }
        Err(error) => {
            if let Some(ref j) = journal {
                let taxonomy = classify_operation_error(
                    OperationType::ServiceSync,
                    &service_normalized,
                    &error,
                );
                j.fail(&taxonomy, &error, false).await;
            }
            Err(error)
        }
    }
}

/// Credenciales que el brazo SoundCloud necesita de lo almacenado.
///
/// Función pura: no emite eventos ni escribe. El llamador decide cómo reportar
/// el `Err` (hoy: evento `requires_auth` y retorno del error).
fn soundcloud_credentials(creds: &serde_json::Value) -> Result<(String, i64), String> {
    let oauth_token = creds["oauth_token"]
        .as_str()
        .or_else(|| creds["access_token"].as_str())
        .map(str::trim)
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "RequiresAuth: SoundCloud OAuth token missing".to_string())?;
    let user_id = creds["user_id"].as_i64().ok_or_else(|| {
        "RequiresAuth: SoundCloud user_id missing from stored credentials".to_string()
    })?;
    Ok((oauth_token, user_id))
}

/// Acumuladores que un brazo de sincronización puede tocar, en un sitio.
///
/// Contrato (D-08a): es EL contador único de los cinco brazos del motor
/// (qobuz, tidal, spotify, deezer, soundcloud) y del brazo embebido
/// `apple_music`. El orquestador crea una única instancia
/// (`SyncOutcome::default()`) y cada brazo la recibe por `&mut` y la muta
/// in situ; no hay snapshot por brazo ni volcado campo a campo, y ningún
/// brazo mantiene contadores locales en paralelo: todo lo que un brazo
/// cuenta pasa por aquí. El resto de la función (eventos de progreso,
/// journal, timings y `ServiceSyncResult`) lee de esta instancia. Solo un
/// brazo corre por sincronización (el `match` elige por servicio), así que
/// sus campos le pertenecen en exclusiva mientras tanto.
#[derive(Default)]
pub(crate) struct SyncOutcome {
    pub(crate) tracks_processed: u64,
    pub(crate) tracks_expanded: u64,
    pub(crate) tracks_new_global: u64,
    pub(crate) sources_new_for_service: u64,
    pub(crate) library_entries_new_for_account: u64,
    pub(crate) tracks_already_present: u64,
    pub(crate) tracks_changed_unique: u64,
    pub(crate) imported_tracks_total: u64,
    pub(crate) skipped_tracks_total: u64,
    pub(crate) purchases_total: u64,
    pub(crate) favorite_tracks_total: u64,
    pub(crate) favorites_seen: u64,
    pub(crate) metadata_enriched: u64,
    pub(crate) metadata_partial: u64,
    pub(crate) playlists_seen: u64,
    pub(crate) playlists_total: u64,
    pub(crate) api_fetch_ms: u64,
    pub(crate) enrichment_ms: u64,
    pub(crate) albums_seen: u64,
    pub(crate) availability_checked: u64,
    pub(crate) albums_unavailable: u64,
    pub(crate) tracks_unavailable: u64,
    pub(crate) tracks_expansion_deferred: u64,
    pub(crate) tracks_expansion_failed: u64,
    pub(crate) entity_expansion_ms: u64,
    pub(crate) persistence_ms: u64,
    pub(crate) favorite_albums_total: u64,
    pub(crate) favorite_artists_total: u64,
    pub(crate) reported_favorites: Option<i64>,
    pub(crate) reported_albums: Option<i64>,
    pub(crate) reported_playlists: Option<i64>,
    /// #688: el proveedor dio por acabados los favoritos (página vacía) antes
    /// del total que reporta. La colección no se certifica `complete` y el
    /// barrido no demuestra bajas para el modo espejo.
    pub(crate) favorites_walk_short: bool,
    pub(crate) album_expansion_metrics: crate::commands::types::AlbumSyncExpansionMetrics,
    pub(crate) errors: Vec<String>,
    pub(crate) warnings: Vec<String>,
    /// #889: a qué colección pertenece cada tramo de `errors`: (colección, índice
    /// del primer error del tramo). La escribe [`SyncOutcome::enter_phase`].
    phase_marks: Vec<(Option<&'static str>, usize)>,
}

impl SyncOutcome {
    /// Los huecos que se registren desde aquí son de `collection` («favorites»,
    /// «albums», «playlists»), o de una fase sin contador propio (`None`:
    /// artistas, compras, historial). Los registrados antes de entrar en
    /// ninguna fase son de la corrida entera.
    fn enter_phase(&mut self, collection: Option<&'static str>) {
        self.phase_marks.push((collection, self.errors.len()));
    }

    /// Huecos que impiden certificar `collection`: los de sus fases y los que no
    /// se pueden atribuir a ninguna.
    fn collection_gaps(&self, collection: &str) -> usize {
        let unattributed = self
            .phase_marks
            .first()
            .map_or(self.errors.len(), |&(_, start)| start);
        let own: usize = self
            .phase_marks
            .iter()
            .enumerate()
            .filter(|(_, (phase, _))| *phase == Some(collection))
            .map(|(i, &(_, start))| {
                let end = self
                    .phase_marks
                    .get(i + 1)
                    .map_or(self.errors.len(), |&(_, next)| next);
                end - start
            })
            .sum();
        unattributed + own
    }

    /// Estado del snapshot de UNA colección (#889): lo que falló en otra no la
    /// degrada. Mismo criterio que la corrida: con huecos y algo importado,
    /// `partial`; con huecos y nada, `error`.
    fn collection_state(&self, collection: &str, imported: u64) -> &'static str {
        let state = crate::sync::outcome::RunVerdict::classify(
            self.collection_gaps(collection),
            false,
            imported > 0,
        )
        .snapshot_state();
        if state == "complete" && collection == "favorites" && self.favorites_walk_short {
            return "partial";
        }
        state
    }

    /// Política única de metadatos: `Enriched` suma a enriched; cualquier otro
    /// estado suma a partial. Antes repetida quince veces por los brazos.
    fn record_metadata(&mut self, completeness: syncify_metadata_domain::EnrichmentCompleteness) {
        match completeness {
            syncify_metadata_domain::EnrichmentCompleteness::Enriched => {
                self.metadata_enriched += 1
            }
            _ => self.metadata_partial += 1,
        }
    }

    /// ¿La corrida importó algo? Separa una corrida parcial (huecos con lo
    /// importado conservado) de una fallida (ADR-0006, decisión 17).
    pub(crate) fn imported_anything(&self) -> bool {
        self.tracks_processed > 0
            || self.favorite_tracks_total > 0
            || self.favorite_albums_total > 0
            || self.favorite_artists_total > 0
            || self.playlists_total > 0
            || self.purchases_total > 0
    }

    /// Veredicto de cierre: `errors` son los huecos; `warnings` y álbumes no
    /// disponibles en el proveedor no lo son.
    pub(crate) fn verdict(&self) -> crate::sync::outcome::RunVerdict {
        crate::sync::outcome::RunVerdict::classify(
            self.errors.len(),
            self.albums_unavailable > 0 || !self.warnings.is_empty(),
            self.imported_anything(),
        )
    }
}

/// Sesión de SoundCloud rechazada: marca la cuenta para reautenticar, emite
/// `requires_auth` y devuelve el error con el que el brazo termina (ADR-0006,
/// decisión 20: se detiene solo esta cuenta y se conserva lo importado).
async fn reject_soundcloud_session<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    service_normalized: &str,
    account_id: i64,
    emitter: Option<&E>,
    phase: &str,
    sc_err: &str,
) -> String {
    tracing::warn!(
        "[perform_sync_service/soundcloud] session rejected while {} — marking credentials invalid",
        phase
    );
    if let Err(error) = mark_account_credentials_invalid(
        db,
        "soundcloud",
        "SoundCloud OAuth token rejected or expired",
        Some(account_id),
    )
    .await
    {
        tracing::warn!(
            "[perform_sync_service/soundcloud] could not mark account {} for re-auth: {}",
            account_id,
            error
        );
    }
    let err_msg = format!(
        "RequiresAuth: SoundCloud session rejected while {}: {}",
        phase, sc_err
    );
    if let Some(emitter) = emitter {
        emitter.emit_sync_progress(&SyncProgressEvent::requires_auth(
            service_normalized,
            Some(account_id),
            &err_msg,
        ));
    }
    err_msg
}

/// Brazo SoundCloud del sync: likes y playlists propias por el motor unificado.
async fn sync_soundcloud_arm<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    service_normalized: &str,
    account_id: i64,
    creds: &serde_json::Value,
    prefs: &ImportPreferences,
    emitter: Option<&E>,
    arm: &mut SyncOutcome,
) -> Result<(), String> {
    let emit = |event: SyncProgressEvent| {
        if let Some(e) = emitter {
            e.emit_sync_progress(&event);
        }
    };
    // F3-1/F3-3: brazo propio del motor unificado. Antes delegaba en el
    // importador legacy de likes —CRUD crudo, dedup por título+duración y
    // el username del uploader como artista—. Ahora cada like entra por
    // `EnrichmentEngine` con la identidad canónica y los metadatos que
    // persisten qobuz/tidal/spotify/deezer, y las playlists propias de
    // la cuenta se importan por el mismo motor
    // (`sync_soundcloud_playlists_with_engine`). La ausencia de ISRC en
    // los tracks sin `publisher_metadata` es una limitación de capacidad
    // del servicio, documentada en `sync_soundcloud_likes_with_engine`.
    let (oauth_token, user_id) = match soundcloud_credentials(&creds) {
        Ok(credentials) => credentials,
        Err(err_msg) => {
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                Some(account_id),
                &err_msg,
            ));
            return Err(err_msg);
        }
    };
    let client = crate::services::SoundCloudClient::new(oauth_token).with_user_id(user_id);
    let soundcloud_service_id = client.get_service_id(db, "soundcloud").await?;

    // Phase 1: Favorite Tracks — los likes son toda la biblioteca que
    // SoundCloud expone para una cuenta de usuario.
    if prefs.favorite_tracks {
        arm.enter_phase(Some("favorites"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "fetching_favorite_tracks",
            0,
            None,
            "Importing SoundCloud likes...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        // #412: `likes_count` del objeto de usuario da la cobertura y acota
        // el recorrido; la colección de likes no publica total.
        let plan = match soundcloud_likes_plan(&client).await {
            Ok((plan, warning)) => {
                arm.reported_favorites = plan.reported_track_likes;
                arm.warnings.extend(warning);
                plan
            }
            Err(sc_err) => {
                return Err(reject_soundcloud_session(
                    db,
                    service_normalized,
                    account_id,
                    emitter,
                    "reading the user object",
                    &sc_err,
                )
                .await);
            }
        };
        let outcome = sync_soundcloud_likes_with_engine(
            db,
            account_id,
            soundcloud_service_id,
            &client,
            plan,
            prefs.include_appearances,
            |res, processed, page_finished| {
                arm.tracks_processed += 1;
                if res.is_new_global_track {
                    arm.tracks_new_global += 1;
                }
                if res.is_new_source_for_service {
                    arm.sources_new_for_service += 1;
                }
                if res.is_new_library_entry_for_account {
                    arm.library_entries_new_for_account += 1;
                }
                if res.is_already_present {
                    arm.tracks_already_present += 1;
                }
                if res.is_new_import {
                    arm.tracks_changed_unique += 1;
                    arm.imported_tracks_total += 1;
                } else {
                    arm.skipped_tracks_total += 1;
                }
                arm.favorite_tracks_total += 1;
                arm.favorites_seen += 1;
                arm.record_metadata(res.completeness);
                if page_finished {
                    emit(SyncProgressEvent::running(
                        &service_normalized,
                        Some(account_id),
                        "fetching_favorite_tracks",
                        processed,
                        None,
                        &format!(
                            "Processed {} SoundCloud likes ({} new)",
                            processed, arm.imported_tracks_total
                        ),
                        arm.imported_tracks_total,
                        arm.favorite_tracks_total,
                    ));
                }
            },
        )
        .await;
        match outcome {
            Ok(totals) => {
                arm.api_fetch_ms += totals.api_fetch_ms;
                arm.enrichment_ms += totals.enrichment_ms;
                arm.errors.extend(totals.errors);
            }
            // T02: 401/403 en un endpoint de la cuenta detienen solo esta
            // cuenta y la marcan para reautenticar (ADR-0006, decisión 20).
            Err(sc_err)
                if crate::services::soundcloud::classify_soundcloud_error(&sc_err)
                    == crate::sync::source::SourceErrorKind::AuthExpired =>
            {
                return Err(reject_soundcloud_session(
                    db,
                    service_normalized,
                    account_id,
                    emitter,
                    "fetching likes",
                    &sc_err,
                )
                .await);
            }
            Err(sc_err) => {
                arm.errors.push(format!("SoundCloud likes: {}", sc_err));
            }
        }
    }

    // Fase 2: Playlists — `/me/library/playlists_without_albums` expone
    // las playlists propias de la cuenta (el mismo endpoint que recorre
    // el servicio Python) y `/playlists/{id}/tracks` da las pistas en
    // el orden guardado. El brazo avisaba de que SoundCloud no exponía
    // playlists; el endpoint existe y el cliente lo pagina igual que
    // los likes (ver `SoundCloudClient::get_playlists`).
    if prefs.playlists {
        arm.enter_phase(Some("playlists"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "importing_playlists",
            0,
            None,
            "Importing SoundCloud playlists...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let outcome = sync_soundcloud_playlists_in_scope(
            db,
            account_id,
            soundcloud_service_id,
            &client,
            prefs.include_appearances,
            prefs,
            |res, playlist_title, processed, page_finished| {
                arm.tracks_processed += 1;
                arm.tracks_expanded += 1;
                if res.is_new_global_track {
                    arm.tracks_new_global += 1;
                }
                if res.is_new_source_for_service {
                    arm.sources_new_for_service += 1;
                }
                if res.is_new_library_entry_for_account {
                    arm.library_entries_new_for_account += 1;
                }
                if res.is_already_present {
                    arm.tracks_already_present += 1;
                }
                if res.is_new_import {
                    arm.tracks_changed_unique += 1;
                    arm.imported_tracks_total += 1;
                } else {
                    arm.skipped_tracks_total += 1;
                }
                arm.record_metadata(res.completeness);
                if page_finished {
                    emit(SyncProgressEvent::running(
                        &service_normalized,
                        Some(account_id),
                        "importing_playlists",
                        processed,
                        None,
                        &format!(
                            "Processed {} SoundCloud playlist tracks ({} new)",
                            playlist_title, arm.imported_tracks_total
                        ),
                        arm.imported_tracks_total,
                        arm.favorite_tracks_total,
                    ));
                }
            },
        )
        .await;
        match outcome {
            Ok(totals) => {
                arm.playlists_seen += totals.playlists_seen;
                arm.playlists_total += totals.playlists_synced;
                arm.api_fetch_ms += totals.api_fetch_ms;
                arm.enrichment_ms += totals.enrichment_ms;
                arm.errors.extend(totals.errors);
            }
            // Solo 401: un 403 en las pistas de una playlist ajena con like
            // (privada o retirada) no es una sesión rechazada.
            Err(sc_err) if is_soundcloud_auth_error(&sc_err) => {
                return Err(reject_soundcloud_session(
                    db,
                    service_normalized,
                    account_id,
                    emitter,
                    "fetching playlists",
                    &sc_err,
                )
                .await);
            }
            Err(sc_err) => {
                arm.errors.push(format!("SoundCloud playlists: {}", sc_err));
            }
        }
    }

    // Fases sin endpoint propio: la API de SoundCloud no expone álbumes
    // ni artistas favoritos, compras ni historial de escucha de la
    // cuenta. Los rows de álbum y artista nacen igual de cada pista
    // cuando su `publisher_metadata` los aporta, pero no hay nada
    // adicional que leer — capacidad del servicio, no un hueco del
    // motor.
    if prefs.favorite_albums || prefs.favorite_artists || prefs.purchases || prefs.library_history {
        arm.warnings.push(
            "SoundCloud: the API exposes a user's likes and own playlists — favorite albums/artists, purchases and listen history have no user endpoint; album and artist rows come from each track's own publisher_metadata".to_string(),
        );
    }
    Ok(())
}

/// Brazo Deezer del sync. Recibe el motor de enriquecimiento ya construido por
/// el orquestador porque lo comparte con los demás brazos.
#[allow(clippy::too_many_arguments)]
async fn sync_deezer_arm<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    service_normalized: &str,
    account_id: i64,
    creds: &serde_json::Value,
    prefs: &ImportPreferences,
    emitter: Option<&E>,
    enrichment_engine: &crate::services::enrichment::EnrichmentEngine,
    arm: &mut SyncOutcome,
) -> Result<(), String> {
    let emit = |event: SyncProgressEvent| {
        if let Some(e) = emitter {
            e.emit_sync_progress(&event);
        }
    };
    // S189-Fase-1: real phases for tracks/albums/artists/playlists
    // through the shared EnrichmentEngine (previously only favorite
    // tracks ran, via the legacy raw-dedupe importer, and every other
    // phase emitted an empty progress event).
    let arl = match creds["arl"]
        .as_str()
        .or_else(|| creds["access_token"].as_str())
    {
        Some(a) => a,
        None => {
            let err_msg = "RequiresAuth: Deezer ARL missing".to_string();
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                Some(account_id),
                &err_msg,
            ));
            return Err(err_msg);
        }
    };
    let mut client = crate::services::DeezerClient::new(arl.to_string());
    // Auth parity (Fase-1 item 3): SOLO un rechazo explícito de Deezer
    // invalida las credenciales y produce RequiresAuth. Un 5xx, un 429
    // o un corte de red son fallos de comprobación: se aborta esta
    // sincronización y se deja la cuenta como estaba, porque invalidar
    // por un 503 obligaba a re-loguear con la sesión perfectamente viva.
    // Un 401/403 o una ARL rechazada (2xx sin token de sesión) siguen
    // invalidando exactamente igual que antes.
    let init_result = client.init().await;
    // A-0: un único veredicto para toda la app. La traducción es
    // TIPADA (deezer.rs), no por texto: releer el mensaje para decidir
    // reintroduciría la ambigüedad que este fix elimina, y un rechazo
    // real como "ARL may be invalid" no contiene ningún marcador 401.
    let verdict = crate::worker::AuthVerdict::from_deezer_init(&init_result);
    if let Err(e) = init_result {
        // Solo un rechazo real emite `requires_auth`. Ese evento se
        // traduce en `auth-session-expired` (commands/progress.rs:38) y
        // la UI marca el servicio como `invalid`
        // (AccountsView.vue:1555-1557), así que emitirlo ante un 503
        // volvería a mostrar la sesión como caída aunque la BD esté
        // intacta. Un fallo transitorio solo aborta esta sincronización.
        let err_msg = if verdict.invalidates_session() {
            let _ =
                mark_account_credentials_invalid(db, "deezer", e.message(), Some(account_id)).await;
            let err_msg = format!("RequiresAuth: Deezer session rejected ({})", e);
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                Some(account_id),
                &err_msg,
            ));
            err_msg
        } else {
            format!("Deezer sync failed (transient, session left intact): {}", e)
        };
        return Err(err_msg);
    }
    let user_id = match client.user_id() {
        Some(u) if !u.is_empty() && u != "0" => u,
        _ => {
            let err_msg = "RequiresAuth: Deezer user id unavailable".to_string();
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                Some(account_id),
                &err_msg,
            ));
            return Err(err_msg);
        }
    };
    let deezer_service_id: i64 = client.get_service_id(db, "deezer").await?;

    // Unified page size for every phase (Fase-1 item 4), shared with the
    // synchronization adapter so the two can never drift.
    const DEEZER_PAGE: i32 = crate::sync::deezer_source::DEEZER_PAGE_SIZE as i32;

    // Phase 1: Favorite Tracks
    if prefs.favorite_tracks {
        arm.enter_phase(Some("favorites"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "fetching_favorite_tracks",
            0,
            None,
            "Importing Deezer favorite tracks...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut track_offset: i32 = 0;
        // #405: el total se toma una vez del proveedor y no se reasigna por
        // página; es el valor que alimenta la cobertura de la cuenta.
        let mut reported_favorites: Option<i64> = None;
        loop {
            let t_api = std::time::Instant::now();
            let (tracks, total) = match client
                .get_favorites_public(&user_id, track_offset, DEEZER_PAGE)
                .await
            {
                Ok(v) => v,
                Err(e) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    arm.errors.push(format!(
                        "Deezer favorites error at offset {}: {}",
                        track_offset, e
                    ));
                    break;
                }
            };
            arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
            crate::sync::collection::assign_total(
                &mut reported_favorites,
                (total > 0).then_some(total as i64),
            );
            if tracks.is_empty() {
                break;
            }
            let mut track_batch = crate::sync::batch::SyncTrackBatch::<String>::new();
            for track in &tracks {
                arm.favorite_tracks_total += 1;
                arm.favorites_seen += 1;
                let sync_input = crate::services::enrichment::SyncTrackInput {
                    origin_meta: crate::services::enrichment::OriginTrackMetadata {
                        title: Some(track.title.clone()),
                        artist: Some(
                            track
                                .artist_name
                                .clone()
                                .unwrap_or_else(|| "Unknown".to_string()),
                        ),
                        album: track.album_title.clone(),
                        isrc: track.isrc.clone(),
                        source_name: "deezer".to_string(),
                        ..Default::default()
                    },
                    service_track_id: track.id.clone(),
                    service_name: "deezer".to_string(),
                    service_id: deezer_service_id,
                    account_id,
                    include_appearances: prefs.include_appearances,
                    is_favorite: true,
                    format: Some("FLAC".to_string()),
                    bit_depth: Some(16),
                    sample_rate: Some(44100),
                    audio_quality: Some(
                        classify_audio_tier(Some(16), Some(44100), None, Some("FLAC"))
                            .as_str()
                            .to_string(),
                    ),
                    duration_ms: track.duration.parse::<i64>().ok().map(|d| d * 1000),
                    query_musicbrainz: false,
                    ..Default::default()
                };
                track_batch.push(sync_input, track.id.clone());
            }
            // S189-F2-6: canonical bookkeeping identical to the
            // qobuz/tidal/spotify arms.
            let t_enrich = std::time::Instant::now();
            let (flushed, _) = track_batch.flush(&enrichment_engine, db).await;
            arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
            for item in flushed {
                match item.result {
                    Ok(res) => {
                        arm.tracks_processed += 1;
                        if res.is_new_global_track {
                            arm.tracks_new_global += 1;
                        }
                        if res.is_new_source_for_service {
                            arm.sources_new_for_service += 1;
                        }
                        if res.is_new_library_entry_for_account {
                            arm.library_entries_new_for_account += 1;
                        }
                        if res.is_already_present {
                            arm.tracks_already_present += 1;
                        }
                        if res.is_new_import {
                            arm.tracks_changed_unique += 1;
                            arm.imported_tracks_total += 1;
                        } else {
                            arm.skipped_tracks_total += 1;
                        }
                        arm.availability_checked += 1;
                        arm.record_metadata(res.completeness);
                    }
                    Err(e) => arm
                        .errors
                        .push(format!("Deezer track {}: {}", item.context, e)),
                }
            }
            match crate::services::import_pagination::next_offset(
                track_offset,
                tracks.len() as i32,
                DEEZER_PAGE,
                reported_favorites,
            ) {
                Some(next) => track_offset = next,
                None => break,
            }
        }
        arm.reported_favorites = reported_favorites;
    }

    // Phase 2: Favorite Albums (catalog expansion + favorite marking)
    if prefs.favorite_albums {
        arm.enter_phase(Some("albums"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "importing_favorite_albums",
            0,
            None,
            "Importing Deezer favorite albums...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut album_offset: i32 = 0;
        let mut reported_albums: Option<i64> = None;
        loop {
            let t_api = std::time::Instant::now();
            let (albums, total) = match client
                .get_user_albums_public(&user_id, album_offset, DEEZER_PAGE)
                .await
            {
                Ok(v) => v,
                Err(e) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    arm.errors.push(format!(
                        "Deezer albums error at offset {}: {}",
                        album_offset, e
                    ));
                    break;
                }
            };
            arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
            crate::sync::collection::assign_total(
                &mut reported_albums,
                (total > 0).then_some(total),
            );
            if albums.is_empty() {
                break;
            }
            for album in &albums {
                arm.albums_seen += 1;
                // #887: álbum guardado de esta cuenta con el id de Deezer; la
                // migración por cuenta lee estas filas de `favorites`.
                let _ = crate::db::write_or_log(
                    "perform_sync_service_with_emitter_inner",
                    crate::services::favorite_collections::record_favorite_album(
                        db,
                        account_id,
                        deezer_service_id,
                        crate::services::favorite_collections::FavoriteAlbum {
                            provider_album_id: &album.id,
                            title: &album.title,
                            artist_name: album.artist_name.as_deref(),
                            upc: None,
                            image_url: None,
                        },
                    ),
                )
                .await;
                let album_tracks = match client.get_album_tracks_public(&album.id).await {
                    Ok(t) => t,
                    Err(e) => {
                        arm.album_expansion_metrics.album_detail_failed += 1;
                        arm.errors.push(format!(
                            "Deezer album '{}' expansion failed: {}",
                            album.title, e
                        ));
                        continue;
                    }
                };
                arm.album_expansion_metrics.album_detail_success += 1;
                let mut track_batch = crate::sync::batch::SyncTrackBatch::<String>::new();
                for track in &album_tracks {
                    let sync_input = crate::services::enrichment::SyncTrackInput {
                        origin_meta: crate::services::enrichment::OriginTrackMetadata {
                            title: Some(track.title.clone()),
                            artist: Some(track.artist_name.clone().unwrap_or_else(|| {
                                album
                                    .artist_name
                                    .clone()
                                    .unwrap_or_else(|| "Unknown".to_string())
                            })),
                            album: Some(album.title.clone()),
                            album_artist: album.artist_name.clone(),
                            isrc: track.isrc.clone(),
                            source_name: "deezer".to_string(),
                            ..Default::default()
                        },
                        service_track_id: track.id.clone(),
                        service_name: "deezer".to_string(),
                        service_id: deezer_service_id,
                        account_id,
                        include_appearances: prefs.include_appearances,
                        is_favorite: false,
                        // S198 engine extension works for deezer too:
                        // the ALBUM is a favorite even though no
                        // deezer_id column exists on albums (identity
                        // stays title+artist per canonical matching).
                        album_is_favorite: true,
                        format: Some("FLAC".to_string()),
                        bit_depth: Some(16),
                        sample_rate: Some(44100),
                        audio_quality: Some(
                            classify_audio_tier(Some(16), Some(44100), None, Some("FLAC"))
                                .as_str()
                                .to_string(),
                        ),
                        duration_ms: track.duration.parse::<i64>().ok().map(|d| d * 1000),
                        query_musicbrainz: false,
                        ..Default::default()
                    };
                    track_batch.push(sync_input, track.id.clone());
                }
                // S189-F2-6: canonical bookkeeping (album-expansion shape).
                let t_enrich = std::time::Instant::now();
                let (flushed, _) = track_batch.flush(&enrichment_engine, db).await;
                arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                for item in flushed {
                    match item.result {
                        Ok(res) => {
                            arm.tracks_processed += 1;
                            if res.is_new_global_track {
                                arm.tracks_new_global += 1;
                            }
                            if res.is_new_source_for_service {
                                arm.sources_new_for_service += 1;
                            }
                            if res.is_new_library_entry_for_account {
                                arm.library_entries_new_for_account += 1;
                            }
                            if res.is_already_present {
                                arm.tracks_already_present += 1;
                            }
                            if res.is_new_import {
                                arm.imported_tracks_total += 1;
                            } else {
                                arm.skipped_tracks_total += 1;
                            }
                            arm.availability_checked += 1;
                            arm.record_metadata(res.completeness);
                        }
                        Err(e) => arm
                            .errors
                            .push(format!("Deezer album track {}: {}", item.context, e)),
                    }
                }
                arm.favorite_albums_total += 1;
            }
            match crate::services::import_pagination::next_offset(
                album_offset,
                albums.len() as i32,
                DEEZER_PAGE,
                reported_albums,
            ) {
                Some(next) => album_offset = next,
                None => break,
            }
        }
        arm.reported_albums = reported_albums;
    }

    // Phase 3: Favorite Artists
    if prefs.favorite_artists {
        arm.enter_phase(None);
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "importing_favorite_artists",
            0,
            None,
            "Importing Deezer favorite artists...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut artist_offset: i32 = 0;
        let mut reported_artists: Option<i64> = None;
        loop {
            let t_api = std::time::Instant::now();
            let (artists, total) = match client
                .get_user_artists_public(&user_id, artist_offset, DEEZER_PAGE)
                .await
            {
                Ok(v) => v,
                Err(e) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    arm.errors.push(format!(
                        "Deezer artists error at offset {}: {}",
                        artist_offset, e
                    ));
                    break;
                }
            };
            arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
            crate::sync::collection::assign_total(
                &mut reported_artists,
                (total > 0).then_some(total),
            );
            if artists.is_empty() {
                break;
            }
            if let Ok(outcomes) = crate::sync::batch::run_chunked_immediate_tx(
                db,
                "deezer_favorite_artists",
                crate::sync::batch::ENRICHMENT_CHUNK_SIZE,
                &(),
                &artists,
                |conn, _, _idx, (artist_provider_id, artist_name)| {
                    Box::pin(async move {
                        if let Ok(artist_db_id) =
                            crate::services::catalog_upsert::get_or_create_artist_conn(
                                conn,
                                artist_name,
                                crate::services::catalog_upsert::ArtistUpsertOptions::DEEZER,
                            )
                            .await
                        {
                            let _ = crate::db::write_or_log(
                                "perform_sync_service_with_emitter_inner",
                                sqlx::query(
                                    "UPDATE artists SET is_favorite = 1, favorite_at = COALESCE(favorite_at, CURRENT_TIMESTAMP) WHERE id = ?",
                                )
                                .bind(artist_db_id)
                                .execute(&mut *conn),
                            )
                            .await;
                            // L00 (#97): pertenencia de la colección artista para
                            // las pistas ya conocidas del artista (todos los roles).
                            let _ = crate::db::write_or_log(
                                "perform_sync_service_with_emitter_inner",
                                crate::services::library_membership::record_artist_memberships_conn(
                                    conn,
                                    account_id,
                                    artist_db_id,
                                    Some(artist_provider_id.as_str()),
                                ),
                            )
                            .await;
                            // #887: artista seguido de esta cuenta, para la migración.
                            let _ = crate::db::write_or_log(
                                "perform_sync_service_with_emitter_inner",
                                crate::services::favorite_collections::record_favorite_artist_conn(
                                    conn,
                                    account_id,
                                    deezer_service_id,
                                    artist_provider_id,
                                    artist_name,
                                ),
                            )
                            .await;
                            return Ok(true);
                        }
                        Ok(false)
                    })
                },
            )
            .await
            {
                for outcome in outcomes {
                    if matches!(outcome, Ok(true)) {
                        arm.favorite_artists_total += 1;
                    }
                }
            }
            match crate::services::import_pagination::next_offset(
                artist_offset,
                artists.len() as i32,
                DEEZER_PAGE,
                reported_artists,
            ) {
                Some(next) => artist_offset = next,
                None => break,
            }
        }
    }

    // Phase 4: Playlists (upsert + full expansion via S187 pagination)
    if prefs.playlists {
        arm.enter_phase(Some("playlists"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "importing_playlists",
            0,
            None,
            "Importing Deezer playlists...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut track_memo = crate::sync::batch::RunTrackMemo::new();
        let mut playlist_offset: i32 = 0;
        let mut reported_playlists: Option<i64> = None;
        loop {
            let (playlists, total) = match client
                .get_user_playlists_public(&user_id, playlist_offset, DEEZER_PAGE)
                .await
            {
                Ok(v) => v,
                Err(e) => {
                    arm.errors.push(format!(
                        "Deezer playlists error at offset {}: {}",
                        playlist_offset, e
                    ));
                    break;
                }
            };
            crate::sync::collection::assign_total(
                &mut reported_playlists,
                (total > 0).then_some(total),
            );
            if playlists.is_empty() {
                break;
            }
            for pl in &playlists {
                // #78: refresco de una playlist individual: el listado se recorre,
                // pero solo se expande la playlist pedida.
                if !prefs.includes_playlist(&pl.id) {
                    continue;
                }
                reopen_requested_playlist(db, &prefs, account_id, &pl.id).await?;
                let t_pers = std::time::Instant::now();
                let playlist_db_id: Option<(i64,)> = match upsert_playlist_and_source(
                    db,
                    account_id,
                    &pl.id,
                    &pl.title,
                    pl.description.as_deref(),
                    None,
                    pl.is_public.unwrap_or(true) as i32,
                    pl.is_collaborative.unwrap_or(false) as i32,
                    pl.cover.as_deref(),
                    pl.nb_tracks.unwrap_or(0),
                )
                .await
                {
                    Ok(Some(id)) => Some((id,)),
                    Ok(None) => {
                        tracing::debug!(
                            "Deezer playlist '{}' tombstoneada; el sync la salta",
                            pl.title
                        );
                        None
                    }
                    Err(e) => {
                        arm.errors.push(format!(
                            "Deezer playlist '{}' upsert failed: {}",
                            pl.title, e
                        ));
                        None
                    }
                };
                arm.persistence_ms += t_pers.elapsed().as_millis() as u64;

                if playlist_db_id.is_none() {
                    continue;
                }
                arm.playlists_total += 1;
                arm.playlists_seen += 1;

                if let Some((p_id,)) = playlist_db_id {
                    let declared_total: i64 = pl.nb_tracks.unwrap_or(0).max(0) as i64;
                    // #405: el total de la playlist se fija una vez y nunca
                    // decrece. El conteo de la lista manda como primera
                    // estimación; una página posterior solo puede ampliarlo
                    // (nunca pisarlo con un valor menor o desconocido).
                    let mut playlist_total: Option<i64> =
                        (declared_total > 0).then_some(declared_total);
                    let mut track_offset: i32 = 0;
                    let mut expansion_failed = false;
                    // #403: pertenencia local antes del recorrido y huella
                    // ordenada del proveedor para el modo de conflicto.
                    let local_tracks_before_sync =
                        crate::services::playlist_canonical::read_playlist_track_ids(db, p_id)
                            .await?;
                    let mut provider_tracks: Vec<(i64, Option<String>)> = Vec::new();
                    let mut memberships =
                        crate::sync::batch::PlaylistMembershipBatch::new(account_id, p_id);
                    loop {
                        let t_exp = std::time::Instant::now();
                        let (tracks, page_total) = match client
                            .get_playlist_tracks_public(&pl.id, track_offset, DEEZER_PAGE)
                            .await
                        {
                            Ok(v) => v,
                            Err(e) => {
                                expansion_failed = true;
                                tracing::warn!(
                                    "[S189] Deezer playlist '{}' expansion incomplete at offset {}: {}",
                                    pl.title, track_offset, e
                                );
                                arm.errors.push(format!(
                                    "Deezer playlist '{}' is incomplete: {}",
                                    pl.title, e
                                ));
                                break;
                            }
                        };
                        arm.entity_expansion_ms += t_exp.elapsed().as_millis() as u64;
                        if tracks.is_empty() {
                            break;
                        }
                        if page_total > 0 {
                            playlist_total = Some(
                                playlist_total.map_or(page_total, |known| known.max(page_total)),
                            );
                        }
                        let mut track_batch = crate::sync::batch::SyncTrackBatch::<(
                            i64,
                            String,
                            Option<String>,
                        )>::new();
                        for (idx, track) in tracks.iter().enumerate() {
                            let pos = track_offset as usize + idx;
                            arm.tracks_expanded += 1;
                            let sync_input = crate::services::enrichment::SyncTrackInput {
                                origin_meta: crate::services::enrichment::OriginTrackMetadata {
                                    title: Some(track.title.clone()),
                                    artist: Some(
                                        track
                                            .artist_name
                                            .clone()
                                            .unwrap_or_else(|| "Unknown".to_string()),
                                    ),
                                    album: track.album_title.clone(),
                                    isrc: track.isrc.clone(),
                                    source_name: "deezer".to_string(),
                                    ..Default::default()
                                },
                                service_track_id: track.id.clone(),
                                service_name: "deezer".to_string(),
                                service_id: deezer_service_id,
                                account_id,
                                is_favorite: false,
                                format: Some("FLAC".to_string()),
                                bit_depth: Some(16),
                                sample_rate: Some(44100),
                                audio_quality: Some(
                                    classify_audio_tier(Some(16), Some(44100), None, Some("FLAC"))
                                        .as_str()
                                        .to_string(),
                                ),
                                duration_ms: track.duration.parse::<i64>().ok().map(|d| d * 1000),
                                query_musicbrainz: false,
                                ..Default::default()
                            };
                            track_batch.push(
                                sync_input,
                                (pos as i64 + 1, track.id.clone(), track.added_at.clone()),
                            );
                        }
                        // S189-F2-6: canonical bookkeeping.
                        let t_enrich = std::time::Instant::now();
                        let (flushed, _) = track_batch
                            .flush_with_memo(&enrichment_engine, db, &mut track_memo)
                            .await;
                        arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                        for item in flushed {
                            let (position, provider_item, added_at) = item.context;
                            if let Ok(res) = item.result {
                                memberships.push(
                                    res.track_id,
                                    position,
                                    Some(provider_item),
                                    added_at.clone(),
                                );
                                provider_tracks.push((res.track_id, added_at));
                                arm.tracks_processed += 1;
                                if res.is_new_global_track {
                                    arm.tracks_new_global += 1;
                                }
                                if res.is_new_source_for_service {
                                    arm.sources_new_for_service += 1;
                                }
                                if res.is_new_library_entry_for_account {
                                    arm.library_entries_new_for_account += 1;
                                }
                                if res.is_already_present {
                                    arm.tracks_already_present += 1;
                                }
                                if res.is_new_import {
                                    arm.tracks_changed_unique += 1;
                                    arm.imported_tracks_total += 1;
                                } else {
                                    arm.skipped_tracks_total += 1;
                                }
                                arm.record_metadata(res.completeness);
                            }
                        }
                        match crate::services::import_pagination::next_offset(
                            track_offset,
                            tracks.len() as i32,
                            DEEZER_PAGE,
                            playlist_total,
                        ) {
                            Some(next) => track_offset = next,
                            None => break,
                        }
                    }
                    let t_pl_tracks = std::time::Instant::now();
                    if let Err(e) = memberships.flush(db).await {
                        tracing::warn!(
                            "Deezer playlist '{}': membership batch write failed: {}",
                            pl.title,
                            e
                        );
                        arm.errors.push(format!(
                            "Deezer playlist '{}' memberships not written: {}",
                            pl.title, e
                        ));
                    }
                    arm.persistence_ms += t_pl_tracks.elapsed().as_millis() as u64;
                    // TASK-79: Recompact positions sequentially 1..N and reconcile track_count
                    let _ =
                        crate::commands::playlists::recompact_playlist_positions(db, p_id).await;
                    // #398/#403: aplica el modo de conflicto (solo si el
                    // recorrido terminó), certifica la expansión y recalcula el
                    // grupo canónico al que pertenece la copia.
                    crate::services::playlist_canonical::finish_playlist_import_with_dates(
                        db,
                        p_id,
                        expansion_failed,
                        account_id,
                        &pl.id,
                        &provider_tracks,
                        &local_tracks_before_sync,
                    )
                    .await;
                }
            }
            match crate::services::import_pagination::next_offset(
                playlist_offset,
                playlists.len() as i32,
                DEEZER_PAGE,
                reported_playlists,
            ) {
                Some(next) => playlist_offset = next,
                None => break,
            }
        }
        arm.reported_playlists = reported_playlists;
    }

    // Phase 5: Library history — Deezer's public API exposes no listen
    // history endpoint; documented capacity constant, not an error.
    if prefs.library_history {
        arm.enter_phase(None);
        arm.warnings.push(
            "Deezer: listen history not exposed by the public API (documented capability gap)"
                .to_string(),
        );
    }
    Ok(())
}

/// Brazo Spotify del sync. Comparte el motor de enriquecimiento con los demás
/// brazos y trae los recuentos declarados por el proveedor para el informe.
#[allow(clippy::too_many_arguments)]
async fn sync_spotify_arm<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    service_normalized: &str,
    account_id: i64,
    creds: &serde_json::Value,
    prefs: &ImportPreferences,
    emitter: Option<&E>,
    enrichment_engine: &crate::services::enrichment::EnrichmentEngine,
    arm: &mut SyncOutcome,
) -> Result<(), String> {
    let emit = |event: SyncProgressEvent| {
        if let Some(e) = emitter {
            e.emit_sync_progress(&event);
        }
    };
    let access_token = match get_or_refresh_spotify_token(db, account_id, &creds).await {
        Ok(tok) => tok,
        Err(e) => {
            let err_msg = format!("RequiresAuth: Spotify authentication failed: {}", e);
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                Some(account_id),
                &err_msg,
            ));
            return Err(err_msg);
        }
    };
    let refresh_token = creds["refresh_token"].as_str().map(|s| s.to_string());
    let expires_at = creds["expires_at"].as_i64().unwrap_or(0);
    let client = SpotifyClient::new(access_token, refresh_token, expires_at);
    let spotify_service_id = client.get_service_id(db, "spotify").await.unwrap_or(1);

    // Phase 1: Saved (Favorite) Tracks
    if prefs.favorite_tracks {
        arm.enter_phase(Some("favorites"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "fetching_favorite_tracks",
            0,
            None,
            "Fetching Spotify library...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut offset = 0;
        let limit = 50;
        loop {
            let t_api = std::time::Instant::now();
            match client.get_saved_tracks(offset, limit).await {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    let page_total = page.total as u64;
                    arm.reported_favorites = Some(page_total as i64);
                    if page.items.is_empty() {
                        break;
                    }
                    let mut track_batch = crate::sync::batch::SyncTrackBatch::<String>::new();
                    for item in &page.items {
                        let track = &item.track;
                        let artist_name = track
                            .artists
                            .first()
                            .map(|a| a.name.clone())
                            .unwrap_or_else(|| "Unknown".to_string());
                        let album_title = track.album.as_ref().map(|a| a.name.clone());
                        let album_cover = track
                            .album
                            .as_ref()
                            .and_then(|a| a.images.first())
                            .map(|img| img.url.clone());
                        let isrc = track.external_ids.as_ref().and_then(|e| e.isrc.clone());
                        let barcode = track
                            .album
                            .as_ref()
                            .and_then(|a| a.external_ids.as_ref())
                            .and_then(|e| e.upc.clone().or_else(|| e.ean.clone()));
                        let label = track.album.as_ref().and_then(|a| a.label.clone());
                        let release_date =
                            track.album.as_ref().and_then(|a| a.release_date.clone());
                        let album_artist = track.artists.first().map(|a| a.name.clone());

                        let sync_input = crate::services::enrichment::SyncTrackInput {
                            origin_meta: crate::services::enrichment::OriginTrackMetadata {
                                title: Some(track.name.clone()),
                                artist: Some(artist_name),
                                album: album_title,
                                album_artist,
                                track_number: track.track_number.map(|tn| tn as u32),
                                disc_number: track.disc_number.map(|dn| dn as u32),
                                isrc,
                                barcode,
                                label,
                                release_date,
                                explicit: Some(track.explicit),
                                source_name: "spotify".to_string(),
                                ..Default::default()
                            },
                            service_track_id: track.id.clone(),
                            service_name: "spotify".to_string(),
                            service_id: spotify_service_id,
                            account_id,
                            include_appearances: prefs.include_appearances,
                            is_favorite: true,
                            is_purchased: false,
                            format: Some("OGG".to_string()),
                            bit_depth: None,
                            sample_rate: None,
                            quality_score: None,
                            audio_quality: Some(
                                classify_audio_tier(None, None, None, Some("OGG"))
                                    .as_str()
                                    .to_string(),
                            ),
                            cover_art_url: album_cover,
                            duration_ms: Some(track.duration_ms),
                            query_musicbrainz: false,
                            album_is_favorite: false,
                            album_provider_track_id: None,
                        };
                        track_batch.push(sync_input, track.id.clone());
                    }

                    let t_enrich = std::time::Instant::now();
                    let (flushed, _) = track_batch.flush(&enrichment_engine, db).await;
                    arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                    for item in flushed {
                        match item.result {
                            Ok(res) => {
                                arm.tracks_processed += 1;
                                if res.is_new_global_track {
                                    arm.tracks_new_global += 1;
                                }
                                if res.is_new_source_for_service {
                                    arm.sources_new_for_service += 1;
                                }
                                if res.is_new_library_entry_for_account {
                                    arm.library_entries_new_for_account += 1;
                                }
                                if res.is_already_present {
                                    arm.tracks_already_present += 1;
                                }
                                if res.is_new_import {
                                    arm.tracks_changed_unique += 1;
                                    arm.imported_tracks_total += 1;
                                } else {
                                    arm.skipped_tracks_total += 1;
                                }
                                arm.favorite_tracks_total += 1;
                                arm.availability_checked += 1;
                                arm.record_metadata(res.completeness);
                            }
                            Err(e) => {
                                arm.errors.push(format!(
                                    "Spotify track error for {}: {}",
                                    item.context, e
                                ));
                            }
                        }

                        emit(SyncProgressEvent::running(
                            &service_normalized,
                            Some(account_id),
                            "importing_favorite_tracks",
                            arm.favorite_tracks_total,
                            Some(page_total),
                            format!(
                                "Importing Spotify favorite tracks ({}/{})",
                                arm.favorite_tracks_total, page_total
                            ),
                            arm.imported_tracks_total,
                            arm.favorite_tracks_total,
                        ));
                    }
                    offset += limit;
                    if page.items.len() < limit as usize {
                        break;
                    }
                }
                Err(e) => {
                    tracing::error!(
                        "[sync/spotify] favorite tracks page at offset {} failed after retries: {}",
                        offset,
                        e
                    );
                    arm.errors.push(format!(
                        "Spotify favorite tracks fetch error at offset {}: {}",
                        offset, e
                    ));
                    break;
                }
            }
        }
    }

    // Phase 2: Favorite Albums
    if prefs.favorite_albums {
        arm.enter_phase(Some("albums"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "fetching_favorite_albums",
            0,
            None,
            "Fetching Spotify albums...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut offset = 0;
        let limit = 50;
        loop {
            let t_api = std::time::Instant::now();
            match client.get_saved_albums(offset, limit).await {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    let page_total = page.total as u64;
                    arm.reported_albums = Some(page_total as i64);
                    if page.items.is_empty() {
                        break;
                    }
                    for saved in &page.items {
                        let album = &saved.album;
                        arm.albums_seen += 1;
                        let favorite_artist = album.favorite_artist_name();
                        // #887: álbum guardado de esta cuenta con el id de Spotify; la
                        // migración por cuenta lee estas filas de `favorites`.
                        let recorded = crate::db::write_or_log(
                            "perform_sync_service_with_emitter_inner",
                            crate::services::favorite_collections::record_favorite_album(
                                db,
                                account_id,
                                spotify_service_id,
                                crate::services::favorite_collections::FavoriteAlbum {
                                    provider_album_id: &album.id,
                                    title: &album.name,
                                    artist_name: Some(favorite_artist.as_str()),
                                    upc: album.external_ids.as_ref().and_then(|e| e.upc.as_deref()),
                                    image_url: album.images.first().map(|img| img.url.as_str()),
                                },
                            ),
                        )
                        .await;
                        // #889: único punto que cuenta los álbumes de Spotify. La fase
                        // 3b recorre los mismos para materializarlos y no suma.
                        match recorded {
                            Some(true) => arm.favorite_albums_total += 1,
                            Some(false) => {}
                            None => arm.errors.push(format!(
                                "Spotify saved album {}: could not be recorded",
                                album.id
                            )),
                        }
                        emit(SyncProgressEvent::running(
                            &service_normalized,
                            Some(account_id),
                            "importing_favorite_albums",
                            arm.favorite_albums_total,
                            Some(page_total),
                            format!(
                                "Importing Spotify albums ({}/{})",
                                arm.favorite_albums_total, page_total
                            ),
                            arm.imported_tracks_total,
                            arm.favorite_tracks_total,
                        ));

                        let album_cover = album.images.first().map(|img| img.url.clone());
                        let barcode = album
                            .external_ids
                            .as_ref()
                            .and_then(|e| e.upc.clone().or_else(|| e.ean.clone()));

                        // L-63: álbumes en los que quedaron las pistas de ESTE álbum;
                        // solo esos se marcan favoritos (antes, todo álbum con el
                        // mismo título).
                        let mut favorited_album_ids: std::collections::BTreeSet<i64> =
                            std::collections::BTreeSet::new();
                        let t_exp = std::time::Instant::now();
                        let tracks_res = if let Some(ref tracks_pag) = album.tracks {
                            Ok(tracks_pag.clone())
                        } else {
                            client.get_album_tracks(&album.id, 0, 100).await
                        };

                        if let Ok(tracks_page) = tracks_res {
                            arm.entity_expansion_ms += t_exp.elapsed().as_millis() as u64;
                            let mut track_batch = crate::sync::batch::SyncTrackBatch::<()>::new();
                            for track in &tracks_page.items {
                                arm.tracks_expanded += 1;
                                let artist_name = track
                                    .artists
                                    .first()
                                    .map(|a| a.name.clone())
                                    .unwrap_or_else(|| "Unknown".to_string());
                                let isrc = track.external_ids.as_ref().and_then(|e| e.isrc.clone());

                                let sync_input = crate::services::enrichment::SyncTrackInput {
                                    origin_meta: crate::services::enrichment::OriginTrackMetadata {
                                        title: Some(track.name.clone()),
                                        artist: Some(artist_name),
                                        album: Some(album.name.clone()),
                                        album_artist: None,
                                        track_number: track.track_number.map(|tn| tn as u32),
                                        disc_number: track.disc_number.map(|dn| dn as u32),
                                        isrc,
                                        barcode: barcode.clone(),
                                        label: album.label.clone(),
                                        release_date: album.release_date.clone(),
                                        explicit: Some(track.explicit),
                                        source_name: "spotify".to_string(),
                                        ..Default::default()
                                    },
                                    service_track_id: track.id.clone(),
                                    service_name: "spotify".to_string(),
                                    service_id: spotify_service_id,
                                    account_id,
                                    include_appearances: prefs.include_appearances,
                                    is_favorite: false,
                                    is_purchased: false,
                                    format: Some("OGG".to_string()),
                                    bit_depth: None,
                                    sample_rate: None,
                                    quality_score: None,
                                    audio_quality: Some(
                                        classify_audio_tier(None, None, None, Some("OGG"))
                                            .as_str()
                                            .to_string(),
                                    ),
                                    cover_art_url: album_cover.clone(),
                                    duration_ms: Some(track.duration_ms),
                                    query_musicbrainz: false,
                                    album_is_favorite: false,
                                    album_provider_track_id: None,
                                };
                                track_batch.push(sync_input, ());
                            }

                            let t_enrich = std::time::Instant::now();
                            let (flushed, _) = track_batch.flush(&enrichment_engine, db).await;
                            arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                            for item in flushed {
                                if let Ok(res) = item.result {
                                    if let Some(id) = res.album_id {
                                        favorited_album_ids.insert(id);
                                    }
                                    arm.tracks_processed += 1;
                                    if res.is_new_global_track {
                                        arm.tracks_new_global += 1;
                                    }
                                    if res.is_new_source_for_service {
                                        arm.sources_new_for_service += 1;
                                    }
                                    if res.is_new_library_entry_for_account {
                                        arm.library_entries_new_for_account += 1;
                                    }
                                    if res.is_already_present {
                                        arm.tracks_already_present += 1;
                                    }
                                    if res.is_new_import {
                                        arm.tracks_changed_unique += 1;
                                        arm.imported_tracks_total += 1;
                                    } else {
                                        arm.skipped_tracks_total += 1;
                                    }
                                    arm.availability_checked += 1;
                                    arm.record_metadata(res.completeness);
                                }
                            }
                        }

                        // Mark album as favorite
                        let t_pers = std::time::Instant::now();
                        let favorited_album_ids_vec: Vec<i64> =
                            favorited_album_ids.iter().copied().collect();
                        for chunk in favorited_album_ids_vec
                            .chunks(crate::sync::batch::ENRICHMENT_CHUNK_SIZE)
                        {
                            let _ = crate::sync::batch::run_immediate_tx_with_retry(
                                db,
                                "spotify_favorite_albums_flag",
                                chunk,
                                |conn, chunk| {
                                    Box::pin(async move {
                                        for favorited_album_id in chunk {
                                            let _ = crate::db::write_or_log(
                                                "perform_sync_service_with_emitter_inner",
                                                sqlx::query("UPDATE albums SET is_favorite = 1, favorite_at = COALESCE(favorite_at, CURRENT_TIMESTAMP) WHERE id = ?")
                                                    .bind(favorited_album_id)
                                                    .execute(&mut *conn),
                                            )
                                            .await;
                                        }
                                        Ok(())
                                    })
                                },
                            )
                            .await;
                            tokio::task::yield_now().await;
                        }
                        arm.persistence_ms += t_pers.elapsed().as_millis() as u64;
                    }
                    offset += limit;
                    if page.items.len() < limit as usize {
                        break;
                    }
                }
                Err(e) => {
                    arm.errors
                        .push(format!("Spotify favorite albums fetch error: {}", e));
                    break;
                }
            }
        }
    }

    // Phase 3: Playlists
    if prefs.playlists {
        arm.enter_phase(Some("playlists"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "fetching_playlists",
            0,
            None,
            "Fetching Spotify playlists...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut track_memo = crate::sync::batch::RunTrackMemo::new();
        let mut offset = 0;
        let limit = 50;
        loop {
            let t_api = std::time::Instant::now();
            match client.get_playlists(offset, limit).await {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    let page_total = page.total as u64;
                    arm.reported_playlists = Some(page_total as i64);
                    if page.items.is_empty() {
                        break;
                    }
                    for pl in &page.items {
                        // #78: refresco de una playlist individual: el listado se recorre,
                        // pero solo se expande la playlist pedida.
                        if !prefs.includes_playlist(&pl.id) {
                            continue;
                        }
                        reopen_requested_playlist(db, &prefs, account_id, &pl.id).await?;
                        arm.playlists_total += 1;
                        arm.playlists_seen += 1;
                        emit(SyncProgressEvent::running(
                            &service_normalized,
                            Some(account_id),
                            "importing_playlists",
                            arm.playlists_total,
                            Some(page_total),
                            format!(
                                "Importing Spotify playlist: {} ({}/{})",
                                pl.name, arm.playlists_total, page_total
                            ),
                            arm.imported_tracks_total,
                            arm.favorite_tracks_total,
                        ));

                        let img_url = pl.images.first().map(|i| i.url.as_str());
                        let t_pers = std::time::Instant::now();
                        let playlist_db_id: Option<(i64,)> = match upsert_playlist_and_source(
                            db,
                            account_id,
                            &pl.id,
                            &pl.name,
                            pl.description.as_deref(),
                            None,
                            pl.public.unwrap_or(true) as i32,
                            pl.collaborative as i32,
                            img_url,
                            pl.tracks.as_ref().map(|t| t.total).unwrap_or(0),
                        )
                        .await
                        {
                            Ok(Some(id)) => Some((id,)),
                            Ok(None) => {
                                tracing::debug!(
                                    "Spotify playlist '{}' tombstoneada; el sync la salta",
                                    pl.name
                                );
                                None
                            }
                            Err(e) => {
                                tracing::warn!(
                                    "Failed to upsert Spotify playlist '{}': {}",
                                    pl.name,
                                    e
                                );
                                arm.errors.push(format!(
                                    "Spotify playlist '{}' was not saved: {}",
                                    pl.name, e
                                ));
                                None
                            }
                        };
                        arm.persistence_ms += t_pers.elapsed().as_millis() as u64;

                        // S198: full pagination of Spotify playlist expansion.
                        // Owner live audit (docs/s197_auditoria_importaciones.md §3):
                        // 'Liked Songs Pt. 1' declared 9,946 but imported exactly 99
                        // (single page, offset=0). S187 semantics generalized via
                        // services::import_pagination; client already retries 429 x3.
                        if let Some((p_id,)) = playlist_db_id {
                            let mut track_offset: i32 = 0;
                            let spotify_page_limit: i32 = 100;
                            let mut expansion_failed = false;
                            let mut playlist_provider_total: i64 = pl
                                .tracks
                                .as_ref()
                                .map(|t| t.total.max(0) as i64)
                                .unwrap_or(0);
                            // #403: pertenencia local antes del recorrido y
                            // huella ordenada del proveedor para el modo de conflicto.
                            let local_tracks_before_sync =
                                crate::services::playlist_canonical::read_playlist_track_ids(
                                    db, p_id,
                                )
                                .await?;
                            let mut provider_tracks: Vec<(i64, Option<String>)> = Vec::new();
                            let mut memberships =
                                crate::sync::batch::PlaylistMembershipBatch::new(account_id, p_id);
                            loop {
                                let t_exp = std::time::Instant::now();
                                let tracks_page = match client
                                    .get_playlist_tracks(&pl.id, track_offset, spotify_page_limit)
                                    .await
                                {
                                    Ok(p) => p,
                                    Err(e) => {
                                        expansion_failed = true;
                                        tracing::warn!(
                                            "[S198] Spotify playlist '{}' expansion incomplete at offset {}: {}",
                                            pl.name, track_offset, e
                                        );
                                        arm.errors.push(format!(
                                            "Spotify playlist '{}' is incomplete: {}",
                                            pl.name, e
                                        ));
                                        break;
                                    }
                                };
                                arm.entity_expansion_ms += t_exp.elapsed().as_millis() as u64;
                                if tracks_page.items.is_empty() {
                                    break;
                                }
                                playlist_provider_total =
                                    playlist_provider_total.max(tracks_page.total.max(0) as i64);
                                let mut track_batch = crate::sync::batch::SyncTrackBatch::<(
                                    i64,
                                    String,
                                    Option<String>,
                                )>::new();
                                for (idx, item) in tracks_page.items.iter().enumerate() {
                                    let pos = track_offset as usize + idx;
                                    if let Some(ref track) = item.track {
                                        arm.tracks_expanded += 1;
                                        let artist_name = track
                                            .artists
                                            .first()
                                            .map(|a| a.name.clone())
                                            .unwrap_or_else(|| "Unknown".to_string());
                                        let album_title =
                                            track.album.as_ref().map(|a| a.name.clone());
                                        let album_cover = track
                                            .album
                                            .as_ref()
                                            .and_then(|a| a.images.first())
                                            .map(|img| img.url.clone());
                                        let isrc = track
                                            .external_ids
                                            .as_ref()
                                            .and_then(|e| e.isrc.clone());
                                        let barcode = track
                                            .album
                                            .as_ref()
                                            .and_then(|a| a.external_ids.as_ref())
                                            .and_then(|e| e.upc.clone().or_else(|| e.ean.clone()));
                                        let label =
                                            track.album.as_ref().and_then(|a| a.label.clone());
                                        let release_date = track
                                            .album
                                            .as_ref()
                                            .and_then(|a| a.release_date.clone());
                                        let album_artist =
                                            track.artists.first().map(|a| a.name.clone());

                                        let sync_input = crate::services::enrichment::SyncTrackInput {
                                            origin_meta: crate::services::enrichment::OriginTrackMetadata {
                                                title: Some(track.name.clone()),
                                                artist: Some(artist_name),
                                                album: album_title,
                                                album_artist,
                                                track_number: track.track_number.map(|tn| tn as u32),
                                                disc_number: track.disc_number.map(|dn| dn as u32),
                                                isrc,
                                                barcode,
                                                label,
                                                release_date,
                                                explicit: Some(track.explicit),
                                                source_name: "spotify".to_string(),
                                                ..Default::default()
                                            },
                                            service_track_id: track.id.clone(),
                                            service_name: "spotify".to_string(),
                                            service_id: spotify_service_id,
                                            account_id,
                                            include_appearances: prefs.include_appearances,
                                            is_favorite: false,
                                            is_purchased: false,
                                            format: Some("OGG".to_string()),
                                            bit_depth: None,
                                            sample_rate: None,
                                            quality_score: None,
                                            audio_quality: Some(
                                                classify_audio_tier(None, None, None, Some("OGG"))
                                                    .as_str()
                                                    .to_string(),
                                            ),
                                            cover_art_url: album_cover,
                                            duration_ms: Some(track.duration_ms),
                                            query_musicbrainz: false,
                                            album_is_favorite: false,
                                            album_provider_track_id: None,
                                        };
                                        track_batch.push(
                                            sync_input,
                                            (
                                                pos as i64 + 1,
                                                track.id.clone(),
                                                item.normalized_added_at(),
                                            ),
                                        );
                                    }
                                }
                                let t_enrich = std::time::Instant::now();
                                let (flushed, _) = track_batch
                                    .flush_with_memo(&enrichment_engine, db, &mut track_memo)
                                    .await;
                                arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                                for item in flushed {
                                    let (position, provider_item, added_at) = item.context;
                                    if let Ok(res) = item.result {
                                        memberships.push(
                                            res.track_id,
                                            position,
                                            Some(provider_item),
                                            added_at.clone(),
                                        );
                                        provider_tracks.push((res.track_id, added_at));
                                        arm.tracks_processed += 1;

                                        if res.is_new_global_track {
                                            arm.tracks_new_global += 1;
                                        }
                                        if res.is_new_source_for_service {
                                            arm.sources_new_for_service += 1;
                                        }
                                        if res.is_new_library_entry_for_account {
                                            arm.library_entries_new_for_account += 1;
                                        }
                                        if res.is_already_present {
                                            arm.tracks_already_present += 1;
                                        }
                                        if res.is_new_import {
                                            arm.tracks_changed_unique += 1;
                                            arm.imported_tracks_total += 1;
                                        } else {
                                            arm.skipped_tracks_total += 1;
                                        }
                                        arm.availability_checked += 1;
                                        arm.record_metadata(res.completeness);
                                    }
                                }
                                // S198: advance by the REAL page length; stop at
                                // total or on a page that cannot continue.
                                match crate::services::import_pagination::next_offset(
                                    track_offset,
                                    tracks_page.items.len() as i32,
                                    spotify_page_limit,
                                    Some(playlist_provider_total),
                                ) {
                                    Some(next) => track_offset = next,
                                    None => break,
                                }
                            }
                            let t_pl_tracks = std::time::Instant::now();
                            if let Err(e) = memberships.flush(db).await {
                                tracing::warn!(
                                    "Spotify playlist '{}': membership batch write failed: {}",
                                    pl.name,
                                    e
                                );
                                arm.errors.push(format!(
                                    "Spotify playlist '{}' memberships not written: {}",
                                    pl.name, e
                                ));
                            }
                            arm.persistence_ms += t_pl_tracks.elapsed().as_millis() as u64;
                            // TASK-79: Recompact positions sequentially 1..N and reconcile track_count
                            let _ =
                                crate::commands::playlists::recompact_playlist_positions(db, p_id)
                                    .await;
                            // #398/#403: aplica el modo de conflicto, cierra la
                            // expansión y repara la canónica del grupo.
                            crate::services::playlist_canonical::finish_playlist_import_with_dates(
                                db,
                                p_id,
                                expansion_failed,
                                account_id,
                                &pl.id,
                                &provider_tracks,
                                &local_tracks_before_sync,
                            )
                            .await;
                        }
                    }
                    offset += limit;
                    if page.items.len() < limit as usize {
                        break;
                    }
                }
                Err(e) => {
                    arm.errors
                        .push(format!("Spotify playlists fetch error: {}", e));
                    break;
                }
            }
        }
    }

    // Phase 3b: Favorite Albums (S198 — owner live audit §4: only Tidal
    // ever wrote albums.is_favorite; Spotify had no writer despite
    // sync_albums=1). Materializes saved albums with spotify_id so the
    // favorite flag and provider identity survive for migration/UI.
    if prefs.favorite_albums {
        arm.enter_phase(Some("albums"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "importing_favorite_albums",
            0,
            None,
            "Importing favorite albums (Spotify)...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut albums_offset: i32 = 0;
        let spotify_album_page: i32 = 50;
        loop {
            match client
                .get_saved_albums(albums_offset, spotify_album_page)
                .await
            {
                Ok(page) => {
                    if page.items.is_empty() {
                        break;
                    }
                    for saved in &page.items {
                        let album = &saved.album;
                        if album.id.is_empty() || album.name.is_empty() {
                            continue;
                        }
                        let artist_name = album
                            .artists
                            .first()
                            .map(|a| a.name.clone())
                            .unwrap_or_else(|| "Unknown".to_string());
                        let artist_id = match client.get_or_create_artist(db, &artist_name).await {
                            Ok(id) => id,
                            Err(_) => continue,
                        };
                        let cover = album.images.first().map(|img| img.url.clone());
                        let upc = album.external_ids.as_ref().and_then(|e| e.upc.clone());
                        // Same upsert contract as the Tidal favorite-albums writer:
                        // identity by partial-unique provider id, COALESCE preserves
                        // richer local data, is_favorite is monotonic.
                        let aid_res: Option<(i64,)> = sqlx::query_as(
                            r#"
                            INSERT INTO albums (title, release_date, total_tracks, cover_art_url, spotify_id, upc, label, is_favorite, favorite_at)
                            VALUES (?, ?, ?, ?, ?, ?, ?, 1, CURRENT_TIMESTAMP)
                            ON CONFLICT(spotify_id) WHERE spotify_id IS NOT NULL DO UPDATE SET
                                label = COALESCE(albums.label, excluded.label),
                                upc = COALESCE(albums.upc, excluded.upc),
                                is_favorite = 1,
                                favorite_at = COALESCE(albums.favorite_at, CURRENT_TIMESTAMP)
                            RETURNING id
                            "#
                        )
                        .bind(&album.name)
                        .bind(&album.release_date)
                        .bind(album.total_tracks)
                        .bind(&cover)
                        .bind(&album.id)
                        .bind(upc)
                        .bind(&album.label)
                        .fetch_optional(db)
                        .await
                        .unwrap_or(None);
                        if let Some((album_id,)) = aid_res {
                            let _ = crate::db::write_or_log("perform_sync_service_with_emitter_inner", sqlx::query("INSERT OR IGNORE INTO album_artists (album_id, artist_id) VALUES (?, ?)")
                                .bind(album_id)
                                .bind(artist_id)
                                .execute(db)).await;

                            if let Ok(tracks_page) = client.get_album_tracks(&album.id, 0, 50).await
                            {
                                let mut track_batch =
                                    crate::sync::batch::SyncTrackBatch::<()>::new();
                                for track in &tracks_page.items {
                                    let track_artist = track
                                        .artists
                                        .first()
                                        .map(|a| a.name.clone())
                                        .unwrap_or_else(|| artist_name.clone());
                                    let sync_input = crate::services::enrichment::SyncTrackInput {
                                        origin_meta:
                                            crate::services::enrichment::OriginTrackMetadata {
                                                title: Some(track.name.clone()),
                                                artist: Some(track_artist),
                                                album: Some(album.name.clone()),
                                                album_artist: Some(artist_name.clone()),
                                                track_number: track.track_number.map(|n| n as u32),
                                                disc_number: track.disc_number.map(|n| n as u32),
                                                isrc: track
                                                    .external_ids
                                                    .as_ref()
                                                    .and_then(|e| e.isrc.clone()),
                                                barcode: album
                                                    .external_ids
                                                    .as_ref()
                                                    .and_then(|e| e.upc.clone()),
                                                label: album.label.clone(),
                                                release_date: album.release_date.clone(),
                                                source_name: "spotify".to_string(),
                                                ..Default::default()
                                            },
                                        service_track_id: track.id.clone(),
                                        service_name: "spotify".to_string(),
                                        service_id: spotify_service_id,
                                        account_id,
                                        include_appearances: prefs.include_appearances,
                                        is_favorite: false,
                                        is_purchased: false,
                                        format: Some("OGG_VORBIS".to_string()),
                                        bit_depth: None,
                                        sample_rate: None,
                                        quality_score: None,
                                        audio_quality: Some(
                                            classify_audio_tier(
                                                None,
                                                None,
                                                None,
                                                Some("OGG_VORBIS"),
                                            )
                                            .as_str()
                                            .to_string(),
                                        ),
                                        cover_art_url: cover.clone(),
                                        duration_ms: Some(track.duration_ms),
                                        query_musicbrainz: false,
                                        album_is_favorite: true,
                                        // Spotify track id is not a release id.
                                        album_provider_track_id: None,
                                    };
                                    track_batch.push(sync_input, ());
                                }
                                let _ = track_batch.flush(&enrichment_engine, db).await;
                            }
                        }
                    }
                    match crate::services::import_pagination::next_offset(
                        albums_offset,
                        page.items.len() as i32,
                        spotify_album_page,
                        Some(page.total.max(0) as i64),
                    ) {
                        Some(next) => albums_offset = next,
                        None => break,
                    }
                }
                Err(e) => {
                    arm.errors
                        .push(format!("Spotify saved albums error: {}", e));
                    break;
                }
            }
        }
    }

    // Phase 4: Followed Artists — S189-Fase-2: full cursor iteration
    // (previously only the first 50 followed artists were imported;
    // Spotify's /me/following is cursor-paginated, not offset-based).
    if prefs.favorite_artists {
        arm.enter_phase(None);
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "fetching_favorite_artists",
            0,
            None,
            "Fetching Spotify artists...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut after: Option<String> = None;
        loop {
            let t_api = std::time::Instant::now();
            match client.get_followed_artists(after.as_deref(), 50).await {
                Ok(resp) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    let page_len = resp.artists.items.len();
                    let t_pers = std::time::Instant::now();
                    arm.favorite_artists_total += page_len as u64;
                    let _ = crate::sync::batch::run_chunked_immediate_tx(
                        db,
                        "spotify_favorite_artists",
                        crate::sync::batch::ENRICHMENT_CHUNK_SIZE,
                        &(),
                        &resp.artists.items,
                        |conn, _, _idx, art| {
                            Box::pin(async move {
                                if let Ok(aid) =
                                    crate::services::catalog_upsert::get_or_create_artist_conn(
                                        conn,
                                        &art.name,
                                        crate::services::catalog_upsert::ArtistUpsertOptions::SPOTIFY,
                                    )
                                    .await
                                {
                                    let _ = crate::db::write_or_log(
                                        "perform_sync_service_with_emitter_inner",
                                        sqlx::query(
                                            "UPDATE artists SET is_favorite = 1, favorite_at = COALESCE(favorite_at, CURRENT_TIMESTAMP), spotify_id = COALESCE(spotify_id, ?) WHERE id = ?",
                                        )
                                        .bind(&art.id)
                                        .bind(aid)
                                        .execute(&mut *conn),
                                    )
                                    .await;
                                    // L00 (#97): pertenencia de la colección artista
                                    // para las pistas ya conocidas del artista.
                                    let _ = crate::db::write_or_log(
                                        "perform_sync_service_with_emitter_inner",
                                        crate::services::library_membership::record_artist_memberships_conn(
                                            conn,
                                            account_id,
                                            aid,
                                            Some(&art.id),
                                        ),
                                    )
                                    .await;
                                    // #887: artista seguido de esta cuenta, para la migración.
                                    let _ = crate::db::write_or_log(
                                        "perform_sync_service_with_emitter_inner",
                                        crate::services::favorite_collections::record_favorite_artist_conn(
                                            conn,
                                            account_id,
                                            spotify_service_id,
                                            &art.id,
                                            &art.name,
                                        ),
                                    )
                                    .await;
                                }
                                Ok(())
                            })
                        },
                    )
                    .await;
                    arm.persistence_ms += t_pers.elapsed().as_millis() as u64;
                    // Cursor semantics via the shared S187/S189 policy:
                    // declared total wins over page length; without a
                    // total, only a full page with a cursor continues.
                    let declared_total = resp.artists.total.map(i64::from);
                    after = crate::services::import_pagination::next_cursor(
                        resp.artists.cursors.and_then(|c| c.after),
                        page_len,
                        50,
                        declared_total,
                        arm.favorite_artists_total,
                    );
                    if after.is_none() {
                        break;
                    }
                }
                Err(e) => {
                    if is_spotify_scope_forbidden_error(&e) {
                        // S189-F2 graceful degradation: 403 scope = token
                        // granted before `user-follow-read` was requested.
                        // Omit followed artists (warning) and let the rest
                        // of the sync succeed; re-auth grants the scope.
                        tracing::warn!(
                            "[S189-F2] Spotify followed artists skipped: missing user-follow-read scope; re-authentication required"
                        );
                        arm.warnings.push(
                            "Spotify: followed artists omitted — re-authenticate to grant the new 'user-follow-read' scope (re-autentica para obtener seguidos — scope nuevo requerido)"
                                .to_string(),
                        );
                    } else {
                        arm.errors
                            .push(format!("Spotify followed artists fetch error: {}", e));
                    }
                    break;
                }
            }
        }
    }
    Ok(())
}

/// Brazo TIDAL del sync. Comparte el motor de enriquecimiento y es el que más
/// fases abre: favoritos, álbumes, artistas y playlists.
#[allow(clippy::too_many_arguments)]
async fn sync_tidal_arm<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    service_normalized: &str,
    account_id: i64,
    creds: &serde_json::Value,
    prefs: &ImportPreferences,
    emitter: Option<&E>,
    enrichment_engine: &crate::services::enrichment::EnrichmentEngine,
    arm: &mut SyncOutcome,
) -> Result<(), String> {
    let emit = |event: SyncProgressEvent| {
        if let Some(e) = emitter {
            e.emit_sync_progress(&event);
        }
    };
    // FIX 2026-08-25 ("credenciales de Tidal duran muy poco"): el sync
    // usa la MISMA ruta refresh-aware que las descargas — refresca y
    // PERSISTE tokens rotados ANTES de la primera llamada, de modo que
    // el TTL natural del access token ya no produce un 401 que mate la
    // cuenta en el primer sync.
    let http_client = crate::download::http_client::create_http_client();
    let (resolved_tidal_creds, _) =
        crate::services::tidal_pipeline::resolve_and_refresh_gui_credentials_for_account(
            db,
            &http_client,
            Some(account_id),
            false,
        )
        .await;
    let resolved_tidal_creds = match resolved_tidal_creds {
        Some(c) => c,
        None => {
            // resolve_and_refresh ya distingue "sin cuenta / rechazo
            // real" (invalida ella misma) de fallo transitorio; aquí no
            // re-invalidamos.
            let err_msg = "RequiresAuth: no active or valid Tidal account available. If your connection just dropped, retry — your session may still be valid.".to_string();
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                Some(account_id),
                &err_msg,
            ));
            return Err(crate::ipc_error::IpcError::new(
                crate::ipc_error::IpcErrorCode::SyncAuthRequired,
            )
            .with_param("service", "Tidal")
            .with_detail(err_msg)
            .into_ipc_json("perform_sync_service/tidal"));
        }
    };
    let access_token = resolved_tidal_creds.access_token.clone();
    let user_id = resolved_tidal_creds
        .user_id
        .as_ref()
        .and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.as_i64().map(|n| n.to_string()))
        })
        .or_else(|| creds["user_id"].as_str().map(str::to_string))
        .unwrap_or_else(|| "0".to_string());
    let country = resolved_tidal_creds
        .country_code
        .clone()
        .or_else(|| creds["country_code"].as_str().map(str::to_string))
        .unwrap_or_else(|| "US".to_string());

    // FIX 2026-08-25: token ya refrescado proactivamente (ver arriba);
    // `mut` habilita el hot-swap de token tras un refresh forzado post-401.
    let mut client = crate::services::TidalClient::new(access_token.to_string())
        .with_user(user_id.to_string(), country.to_string());
    if let Ok(base_url) = std::env::var("TIDAL_API_BASE_URL") {
        if !base_url.trim().is_empty() {
            client = client.with_base_url(base_url);
        }
    }
    let tidal_service_id = client.get_service_id(db, "tidal").await.unwrap_or(3);

    // Phase 1: Favorite Tracks
    if prefs.favorite_tracks {
        arm.enter_phase(Some("favorites"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "fetching_favorite_tracks",
            0,
            None,
            "Fetching Tidal favorite tracks...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut offset = 0;
        let limit = 50;
        // S187: provider-reported grand total, for honest X-of-Y reporting.
        let mut favorites_provider_total: i64 = 0;
        // Route 2 (2026-10-18): Tidal repeats items across pages (server-side
        // filtering + offset arithmetic over the filtered subset). De-duplicate
        // by track id so repeats neither inflate the walk nor truncate the
        // tail; the page loop stops only on an empty page (defensive bound
        // below). The old "accumulated >= total" stop let 569 favorites fall
        // off the end of the list.
        let mut favorite_item_ids: std::collections::HashSet<i64> =
            std::collections::HashSet::new();
        let mut favorite_items_duplicated: u64 = 0;
        loop {
            let t_api = std::time::Instant::now();
            match client.get_favorites_with_retry(offset, limit).await {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    let page_total = page.total as u64;
                    favorites_provider_total = favorites_provider_total.max(page.total as i64);
                    arm.reported_favorites = Some(favorites_provider_total);
                    if page.items.is_empty() {
                        break;
                    }
                    let mut track_batch = crate::sync::batch::SyncTrackBatch::<i64>::new();
                    for item in &page.items {
                        if !favorite_item_ids.insert(item.item.id) {
                            favorite_items_duplicated += 1;
                            continue;
                        }
                        arm.favorites_seen += 1;
                        let track = &item.item;
                        let artist_name = track
                            .artist
                            .as_ref()
                            .map(|a| a.name.clone())
                            .unwrap_or_else(|| "Unknown".to_string());
                        let album_title = track.album.as_ref().map(|a| a.title.clone());
                        let album_cover = track.album.as_ref().and_then(|a| a.cover_url());

                        let sync_input = crate::services::enrichment::SyncTrackInput {
                            origin_meta: crate::services::enrichment::OriginTrackMetadata {
                                title: Some(track.title.clone()),
                                artist: Some(artist_name),
                                album: album_title,
                                album_artist: track
                                    .album
                                    .as_ref()
                                    .and_then(|a| a.artist.as_ref().map(|art| art.name.clone())),
                                track_number: track.track_number.map(|tn| tn as u32),
                                disc_number: track.volume_number.map(|dn| dn as u32),
                                isrc: track.isrc.clone(),
                                barcode: track.album.as_ref().and_then(|a| a.upc.clone()),
                                label: track.album.as_ref().and_then(|a| a.label.clone()),
                                release_date: track
                                    .album
                                    .as_ref()
                                    .and_then(|a| a.release_date.clone()),
                                source_name: "tidal".to_string(),
                                ..Default::default()
                            },
                            service_track_id: track.id.to_string(),
                            service_name: "tidal".to_string(),
                            service_id: tidal_service_id,
                            account_id,
                            include_appearances: prefs.include_appearances,
                            is_favorite: true,
                            is_purchased: false,
                            // FIX 2026-08-25 (matriz de metadatos): calidad
                            // declarada por Tidal, no un hardcode.
                            format: Some("FLAC".to_string()),
                            bit_depth: None,
                            sample_rate: None,
                            quality_score: None,
                            audio_quality: Some(
                                classify_audio_tier(
                                    None,
                                    None,
                                    None,
                                    track.audio_quality.as_deref().or(Some("FLAC")),
                                )
                                .as_str()
                                .to_string(),
                            ),
                            cover_art_url: album_cover,
                            duration_ms: Some(i64::from(track.duration) * 1000),
                            query_musicbrainz: false,
                            album_is_favorite: false,
                            album_provider_track_id: None,
                        };

                        track_batch.push(sync_input, track.id);
                    }
                    let t_enrich = std::time::Instant::now();
                    let (flushed, _) = track_batch.flush(&enrichment_engine, db).await;
                    arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                    for entry in flushed {
                        match entry.result {
                            Ok(res) => {
                                arm.tracks_processed += 1;
                                if res.is_new_global_track {
                                    arm.tracks_new_global += 1;
                                }
                                if res.is_new_source_for_service {
                                    arm.sources_new_for_service += 1;
                                }
                                if res.is_new_library_entry_for_account {
                                    arm.library_entries_new_for_account += 1;
                                }
                                if res.is_already_present {
                                    arm.tracks_already_present += 1;
                                }
                                if res.is_new_import {
                                    arm.tracks_changed_unique += 1;
                                    arm.imported_tracks_total += 1;
                                } else {
                                    arm.skipped_tracks_total += 1;
                                }
                                arm.favorite_tracks_total += 1;
                                arm.availability_checked += 1;
                                arm.record_metadata(res.completeness);
                            }
                            Err(e) => {
                                arm.errors.push(format!(
                                    "Tidal favorite track error for {}: {}",
                                    entry.context, e
                                ));
                            }
                        }

                        emit(SyncProgressEvent::running(
                            &service_normalized,
                            Some(account_id),
                            "importing_favorite_tracks",
                            arm.favorite_tracks_total,
                            Some(page_total),
                            format!(
                                "Importing Tidal favorite tracks ({}/{})",
                                arm.favorite_tracks_total, page_total
                            ),
                            arm.imported_tracks_total,
                            arm.favorite_tracks_total,
                        ));
                    }
                    // S187/Route 2: advance by the REAL page length; a short-but-
                    // non-empty page is NOT end-of-data (Tidal sends no `next` and
                    // may return filtered pages). Repeated items are de-duplicated
                    // above, so the walk now ends only on an empty page; the bound
                    // below is pure belt-and-braces against a provider that never
                    // returns one.
                    offset += page.items.len() as i32;
                    if favorites_provider_total > 0
                        && i64::from(offset) > favorites_provider_total + i64::from(limit) * 2
                    {
                        tracing::warn!(
                            "[S187][tidal] favorite tracks pagination ran past the provider total (offset {}, total {}); stopping",
                            offset,
                            favorites_provider_total
                        );
                        break;
                    }
                }
                Err(e) => {
                    tracing::warn!("Tidal favorite tracks fetch error: {}", e);
                    if is_tidal_auth_error(&e) {
                        // FIX 2026-08-25: un 401 ya no condena la cuenta de inmediato. Se
                        // intenta UN refresh forzado; si el proveedor emite token fresco, la
                        // cuenta sigue válida (las descargas tampoco se bloquean) y el hueco
                        // queda registrado (#79: en `errors`, la corrida queda parcial).
                        if let Some(fresh_tok) = tidal_force_refresh_after_401(db, account_id).await
                        {
                            client.set_access_token(fresh_tok);
                            tracing::warn!(
                                "Tidal favorite tracks: session renewed mid-sync after 401: {}",
                                e
                            );
                            arm.errors.push(
                                "Tidal: session renewed mid-sync after an authorization error — run sync again to complete any skipped items.".to_string(),
                            );
                            break;
                        }
                        let _ = mark_account_credentials_invalid(
                            db,
                            "tidal",
                            "HTTP 401: Tidal session unauthorized or expired",
                            Some(account_id),
                        )
                        .await;
                        let err_msg = format!("RequiresAuth: Tidal session rejected (401) while fetching favorites: {}", e);
                        emit(SyncProgressEvent::requires_auth(
                            &service_normalized,
                            Some(account_id),
                            &err_msg,
                        ));
                        return Err(crate::ipc_error::IpcError::new(
                            crate::ipc_error::IpcErrorCode::SyncAuthRequired,
                        )
                        .with_param("service", "Tidal")
                        .with_detail(err_msg)
                        .into_ipc_json("perform_sync_service/tidal/favorites"));
                    }
                    // S187: transient failure survived retries — record the gap
                    // honestly; NEVER silently truncate the import.
                    arm.errors.push(format!(
                        "Tidal favorite tracks incomplete: imported {} of {} provider tracks (page at offset {} failed after retry)",
                        arm.favorites_seen, favorites_provider_total, offset
                    ));
                    tracing::warn!(
                        "[S187][tidal] favorite tracks: importadas {} de {} provider",
                        arm.favorites_seen,
                        favorites_provider_total
                    );
                    break;
                }
            }
        }
        if favorite_items_duplicated > 0 {
            tracing::info!(
                "[S187][tidal] favorite tracks: {} ítems repetidos entre páginas omitidos",
                favorite_items_duplicated
            );
        }
        tracing::info!(
            "[S187][tidal] favorite tracks: importadas {} de {} provider",
            arm.favorites_seen,
            favorites_provider_total
        );
    }

    // Phase 2: Favorite Albums
    if prefs.favorite_albums {
        arm.enter_phase(Some("albums"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "fetching_favorite_albums",
            0,
            None,
            "Fetching Tidal favorite albums...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut offset = 0;
        let limit = 50;
        // S187: provider-reported grand total, for honest X-of-Y reporting.
        let mut albums_provider_total: i64 = 0;
        loop {
            let t_api = std::time::Instant::now();
            match client.get_favorite_albums_with_retry(offset, limit).await {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    let page_total = page.total as u64;
                    albums_provider_total = albums_provider_total.max(page.total as i64);
                    arm.reported_albums = Some(albums_provider_total);
                    if page.items.is_empty() {
                        break;
                    }
                    for item in &page.items {
                        let album = &item.item;
                        arm.favorite_albums_total += 1;
                        arm.albums_seen += 1;
                        emit(SyncProgressEvent::running(
                            &service_normalized,
                            Some(account_id),
                            "importing_favorite_albums",
                            arm.favorite_albums_total,
                            Some(page_total),
                            format!(
                                "Importing Tidal favorite albums ({}/{})",
                                arm.favorite_albums_total, page_total
                            ),
                            arm.imported_tracks_total,
                            arm.favorite_tracks_total,
                        ));

                        let Some(album_tidal_id) = album.id else {
                            tracing::warn!(
                                title = %album.title,
                                "[perform_sync_service/tidal] Skipping favorite album without provider id"
                            );
                            continue;
                        };
                        let album_tidal_id_str = album_tidal_id.to_string();
                        // #887: álbum guardado de esta cuenta con el id de Tidal; la
                        // migración por cuenta lee estas filas de `favorites`.
                        let _ = crate::db::write_or_log(
                            "perform_sync_service_with_emitter_inner",
                            crate::services::favorite_collections::record_favorite_album(
                                db,
                                account_id,
                                tidal_service_id,
                                crate::services::favorite_collections::FavoriteAlbum {
                                    provider_album_id: &album_tidal_id_str,
                                    title: &album.title,
                                    artist_name: album.artist.as_ref().map(|a| a.name.as_str()),
                                    upc: album.upc.as_deref(),
                                    image_url: album.cover_url().as_deref(),
                                },
                            ),
                        )
                        .await;

                        // 1. Ensure artist and album exist in local DB and is marked favorite
                        let artist_id = if let Some(ref artist) = album.artist {
                            let clean_name =
                                syncify_core_domain::metadata::sanitize_artist_name(&artist.name);
                            let artist_res: Option<(i64,)> = sqlx::query_as(
                                "INSERT OR IGNORE INTO artists (name) VALUES (?) RETURNING id",
                            )
                            .bind(&clean_name)
                            .fetch_optional(db)
                            .await
                            .unwrap_or(None);

                            if let Some(row) = artist_res {
                                row.0
                            } else {
                                sqlx::query_as::<_, (i64,)>(
                                    "SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1",
                                )
                                .bind(&clean_name)
                                .fetch_one(db)
                                .await
                                .map(|r| r.0)
                                .unwrap_or(1)
                            }
                        } else {
                            1
                        };

                        let t_pers = std::time::Instant::now();
                        let aid_res: Option<(i64,)> = sqlx::query_as(
                            r#"
                            INSERT INTO albums (title, release_date, total_tracks, cover_art_url, tidal_id, label, upc, is_favorite, favorite_at)
                            VALUES (?, ?, ?, ?, ?, ?, ?, 1, CURRENT_TIMESTAMP)
                            ON CONFLICT(tidal_id) WHERE tidal_id IS NOT NULL DO UPDATE SET
                                label = COALESCE(albums.label, excluded.label),
                                upc = COALESCE(albums.upc, excluded.upc),
                                is_favorite = 1,
                                favorite_at = COALESCE(albums.favorite_at, CURRENT_TIMESTAMP)
                            RETURNING id
                            "#
                        )
                        .bind(&album.title)
                        .bind(&album.release_date)
                        .bind(album.number_of_tracks.map(i64::from))
                        .bind(album.cover_url())
                        .bind(&album_tidal_id_str)
                        .bind(&album.label)
                        .bind(&album.upc)
                        .fetch_optional(db)
                        .await
                        .unwrap_or(None);

                        if let Some((album_id,)) = aid_res {
                            let _ = crate::db::write_or_log("perform_sync_service_with_emitter_inner", sqlx::query("INSERT OR IGNORE INTO album_artists (album_id, artist_id) VALUES (?, ?)")
                                .bind(album_id)
                                .bind(artist_id)
                                .execute(db)).await;
                        }
                        arm.persistence_ms += t_pers.elapsed().as_millis() as u64;

                        // 2. Check cached availability unless force_retry_unavailable is requested
                        let mut is_cached_unavailable = false;
                        if !prefs.force_retry_unavailable {
                            if let Ok(Some((cached_status, reason))) =
                                crate::services::tidal::check_album_availability(
                                    db,
                                    tidal_service_id,
                                    &album_tidal_id_str,
                                    crate::services::tidal::DEFAULT_UNAVAILABLE_ALBUM_TTL_SECS,
                                )
                                .await
                            {
                                is_cached_unavailable = true;
                                arm.albums_unavailable += 1;
                                let exp_count = album.number_of_tracks.unwrap_or(1) as u64;
                                arm.tracks_unavailable += exp_count;
                                arm.tracks_expansion_deferred += exp_count;
                                arm.warnings.push(format!(
                                    "Tidal album '{}' ({}) skipped (cached as {:?}: {})",
                                    album.title, album_tidal_id, cached_status, reason
                                ));
                                tracing::info!(
                                    album_id = album_tidal_id,
                                    title = %album.title,
                                    status = ?cached_status,
                                    "[perform_sync_service/tidal] Album expansion skipped due to active TTL cache"
                                );
                            }
                        }

                        if is_cached_unavailable {
                            continue;
                        }

                        // 3. Expand album tracks from Tidal API
                        let t_exp = std::time::Instant::now();
                        let exp_res = client
                            .get_album_tracks_expanded(album_tidal_id, 0, 100)
                            .await;
                        arm.entity_expansion_ms += t_exp.elapsed().as_millis() as u64;

                        match exp_res {
                            Ok(res) => {
                                match res.status {
                                    crate::services::tidal::TidalAlbumExpansionStatus::Available => {
                                        // Clear previous unavailable record if any
                                        let _ = crate::services::tidal::clear_album_availability(db, tidal_service_id, &album_tidal_id_str).await;

                                        let mut track_batch = crate::sync::batch::SyncTrackBatch::<i64>::new();
                                        for track_item in &res.tracks {
                                            arm.tracks_expanded += 1;
                                            let track = track_item.track();
                                            let artist_name = track.artist.as_ref().map(|a| a.name.clone())
                                                .or_else(|| album.artist.as_ref().map(|a| a.name.clone()))
                                                .unwrap_or_else(|| "Unknown".to_string());
                                            let album_cover = album.cover_url();

                                            let sync_input = crate::services::enrichment::SyncTrackInput {
                                                origin_meta: crate::services::enrichment::OriginTrackMetadata {
                                                    title: Some(track.title.clone()),
                                                    artist: Some(artist_name),
                                                    album: Some(album.title.clone()),
                                                    album_artist: album.artist.as_ref().map(|a| a.name.clone()),
                                                    track_number: track.track_number.map(|tn| tn as u32),
                                                    disc_number: track.volume_number.map(|dn| dn as u32),
                                                    isrc: track.isrc.clone(),
                                                    barcode: album.upc.clone(),
                                                    label: album.label.clone(),
                                                    release_date: album.release_date.clone(),
                                                    source_name: "tidal".to_string(),
                                                    ..Default::default()
                                                },
                                                service_track_id: track.id.to_string(),
                                                service_name: "tidal".to_string(),
                                                service_id: tidal_service_id,
                                                account_id,
                                                include_appearances: prefs.include_appearances,
                                                is_favorite: false,
                                                is_purchased: false,
                                                format: Some("FLAC".to_string()),
                                                bit_depth: None,
                                                sample_rate: None,
                                                quality_score: None,
                                                audio_quality: Some(
                                                    classify_audio_tier(
                                                        None,
                                                        None,
                                                        None,
                                                        track.audio_quality.as_deref().or(Some("FLAC")),
                                                    )
                                                    .as_str()
                                                    .to_string(),
                                                ),
                                                cover_art_url: album_cover,
                                                duration_ms: Some(i64::from(track.duration) * 1000),
                                                query_musicbrainz: false,
                                                album_is_favorite: true,
                                                album_provider_track_id: None,
                                            };

                                            track_batch.push(sync_input, track.id);
                                        }
                                        let t_enrich = std::time::Instant::now();
                                        let (flushed, _) = track_batch.flush(&enrichment_engine, db).await;
                                        arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                                        for entry in flushed {
                                            match entry.result {
                                                Ok(res) => {
                                                    arm.tracks_processed += 1;
                                                    if res.is_new_global_track {
                                                        arm.tracks_new_global += 1;
                                                    }
                                                    if res.is_new_source_for_service {
                                                        arm.sources_new_for_service += 1;
                                                    }
                                                    if res.is_new_library_entry_for_account {
                                                        arm.library_entries_new_for_account += 1;
                                                    }
                                                    if res.is_already_present {
                                                        arm.tracks_already_present += 1;
                                                    }
                                                    if res.is_new_import {
                                                        arm.tracks_changed_unique += 1;
                                                        arm.imported_tracks_total += 1;
                                                    } else {
                                                        arm.skipped_tracks_total += 1;
                                                    }
                                                    arm.availability_checked += 1;
                                                    arm.record_metadata(res.completeness);
                                                }
                                                Err(e) => {
                                                    arm.tracks_expansion_failed += 1;
                                                    arm.errors.push(format!("Tidal album track error for {}: {}", entry.context, e));
                                                }
                                            }
                                        }
                                    }
                                    crate::services::tidal::TidalAlbumExpansionStatus::UnavailableFromProvider
                                    | crate::services::tidal::TidalAlbumExpansionStatus::RegionRestricted => {
                                        let _ = crate::services::tidal::record_album_availability(
                                            db,
                                            tidal_service_id,
                                            &album_tidal_id_str,
                                            res.status,
                                            res.http_status,
                                            res.sub_status,
                                            res.reason.as_deref(),
                                        ).await;

                                        arm.albums_unavailable += 1;
                                        let exp_count = album.number_of_tracks.unwrap_or(1) as u64;
                                        arm.tracks_unavailable += exp_count;
                                        let warn_msg = format!(
                                            "Album '{}' ({}) is unavailable from Tidal ({:?}: {})",
                                            album.title, album_tidal_id, res.status, res.reason.as_deref().unwrap_or("Asset not found")
                                        );
                                        tracing::warn!(
                                            album_id = album_tidal_id,
                                            title = %album.title,
                                            status = ?res.status,
                                            reason = ?res.reason,
                                            "[perform_sync_service/tidal] Album unavailable from provider"
                                        );
                                        arm.warnings.push(warn_msg);
                                    }
                                    crate::services::tidal::TidalAlbumExpansionStatus::AuthFailed => {
                                        let err_msg = format!("RequiresAuth: Tidal session unauthorized (401/403) while expanding album {}: {}", album_tidal_id, res.reason.unwrap_or_default());
                                        // FIX 2026-08-25: un 401 ya no condena la cuenta de inmediato. Se
                                        // intenta UN refresh forzado; si el proveedor emite token fresco, la
                                        // cuenta sigue válida (las descargas tampoco se bloquean) y el hueco
                                        // queda registrado (#79: en `errors`, la corrida queda parcial).
                                        if let Some(fresh_tok) = tidal_force_refresh_after_401(db, account_id).await {
                                            client.set_access_token(fresh_tok);
                                            arm.errors.push(format!(
                                                "Tidal: session renewed mid-sync while expanding album {} — run sync again to complete it.",
                                                album_tidal_id
                                            ));
                                            break;
                                        }
                                        let _ = mark_account_credentials_invalid(
                                            db,
                                            "tidal",
                                            "HTTP 401: Tidal session unauthorized or expired",
                                            Some(account_id),
                                        )
                                        .await;
                                        emit(SyncProgressEvent::requires_auth(&service_normalized, Some(account_id), &err_msg));
                                        return Err(crate::ipc_error::IpcError::new(
                                            crate::ipc_error::IpcErrorCode::SyncAuthRequired,
                                        )
                                        .with_param("service", "Tidal")
                                        .with_detail(err_msg)
                                        .into_ipc_json("perform_sync_service/tidal/album_expansion"));
                                    }
                                    crate::services::tidal::TidalAlbumExpansionStatus::RateLimited
                                    | crate::services::tidal::TidalAlbumExpansionStatus::TemporarilyFailed
                                    | crate::services::tidal::TidalAlbumExpansionStatus::MalformedResponse => {
                                        let exp_count = album.number_of_tracks.unwrap_or(1) as u64;
                                        arm.tracks_expansion_failed += exp_count;
                                        let err_msg = format!("Failed to expand album tracks for {} ({}): {:?}", album.title, album_tidal_id, res.reason);
                                        tracing::error!("[perform_sync_service/tidal] {}", err_msg);
                                        arm.errors.push(err_msg);
                                    }
                                }
                            }
                            Err(e) => {
                                let exp_count = album.number_of_tracks.unwrap_or(1) as u64;
                                arm.tracks_expansion_failed += exp_count;
                                arm.errors.push(format!(
                                    "Failed to expand album tracks for {} ({}): {}",
                                    album.title, album_tidal_id, e
                                ));
                            }
                        }
                    }
                    // S187: advance by the REAL page length; short pages continue.
                    offset += page.items.len() as i32;
                    if !crate::services::tidal::should_continue_tidal_pagination(
                        page.items.len(),
                        arm.albums_seen,
                        page.total as i64,
                    ) {
                        break;
                    }
                }
                Err(e) => {
                    tracing::warn!("Tidal favorite albums fetch error: {}", e);
                    if is_tidal_auth_error(&e) {
                        // FIX 2026-08-25: un 401 ya no condena la cuenta de inmediato. Se
                        // intenta UN refresh forzado; si el proveedor emite token fresco, la
                        // cuenta sigue válida (las descargas tampoco se bloquean) y el hueco
                        // queda registrado (#79: en `errors`, la corrida queda parcial).
                        if let Some(fresh_tok) = tidal_force_refresh_after_401(db, account_id).await
                        {
                            client.set_access_token(fresh_tok);
                            tracing::warn!(
                                "Tidal favorite albums: session renewed mid-sync after 401: {}",
                                e
                            );
                            arm.errors.push(
                                "Tidal: session renewed mid-sync after an authorization error — run sync again to complete any skipped items.".to_string(),
                            );
                            break;
                        }
                        let _ = mark_account_credentials_invalid(
                            db,
                            "tidal",
                            "HTTP 401: Tidal session unauthorized or expired",
                            Some(account_id),
                        )
                        .await;
                        let err_msg = format!("RequiresAuth: Tidal session rejected (401) while fetching favorite albums: {}", e);
                        emit(SyncProgressEvent::requires_auth(
                            &service_normalized,
                            Some(account_id),
                            &err_msg,
                        ));
                        return Err(crate::ipc_error::IpcError::new(
                            crate::ipc_error::IpcErrorCode::SyncAuthRequired,
                        )
                        .with_param("service", "Tidal")
                        .with_detail(err_msg)
                        .into_ipc_json("perform_sync_service/tidal/favorite_albums"));
                    }
                    // S187: record the gap honestly instead of silently truncating.
                    arm.errors.push(format!(
                        "Tidal favorite albums incomplete: imported {} of {} provider albums (page at offset {} failed after retry)",
                        arm.albums_seen, albums_provider_total, offset
                    ));
                    tracing::warn!(
                        "[S187][tidal] favorite albums: importados {} de {} provider",
                        arm.albums_seen,
                        albums_provider_total
                    );
                    break;
                }
            }
        }
        tracing::info!(
            "[S187][tidal] favorite albums: importados {} de {} provider",
            arm.albums_seen,
            albums_provider_total
        );
    }

    // Phase 3: Playlists
    if prefs.playlists {
        arm.enter_phase(Some("playlists"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "fetching_playlists",
            0,
            None,
            "Fetching Tidal playlists...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut offset = 0;
        let limit = 50;
        // S187: provider-reported grand total, for honest X-of-Y reporting.
        let mut playlists_provider_total: i64 = 0;
        // Los mixes pedidos (`mix:<id>`) no salen en el listado de la cuenta:
        // cada uno entra como una página de una sola playlist, con sus pistas
        // ya leídas, y sigue la misma expansión.
        let (mut pending_mixes, wants_account_playlists) = prefs.requested_tidal_mixes();
        let mut mix_session_renewed = false;
        let mut track_memo = crate::sync::batch::RunTrackMemo::new();
        loop {
            let t_api = std::time::Instant::now();
            let mut mix_tracks = None;
            let requested_mix = pending_mixes.last().cloned();
            let listing = match &requested_mix {
                Some(mix_id) => match client.get_mix(mix_id).await {
                    Ok(mix) => {
                        pending_mixes.pop();
                        if mix.skipped > 0 {
                            arm.warnings.push(format!(
                                "Tidal mix '{}': skipped {} videos or unavailable items",
                                mix.playlist.title, mix.skipped
                            ));
                        }
                        if prefs.reopen_deleted_mixes {
                            crate::services::tidal_mix::reopen_deleted_mix(
                                db,
                                account_id,
                                &mix.playlist.uuid,
                            )
                            .await
                            .map_err(|e| {
                                format!("Failed to reopen the deleted Tidal mix: {}", e)
                            })?;
                        }
                        mix_tracks = Some(mix.tracks);
                        Ok(crate::services::tidal::TidalPlaylistsResponse {
                            items: vec![mix.playlist],
                            total: 1,
                        })
                    }
                    Err(e) => {
                        // Un 401 se reintenta una vez con la sesión renovada; el
                        // propio refresco marca la cuenta si Tidal lo rechaza.
                        if is_tidal_auth_error(&e) && !mix_session_renewed {
                            if let Some(fresh_tok) =
                                tidal_force_refresh_after_401(db, account_id).await
                            {
                                client.set_access_token(fresh_tok);
                                mix_session_renewed = true;
                                continue;
                            }
                        }
                        tracing::warn!("Tidal mix {} could not be read: {}", mix_id, e);
                        arm.errors.push(e);
                        pending_mixes.pop();
                        continue;
                    }
                },
                None if !wants_account_playlists => break,
                None => client.get_playlists_with_retry(offset, limit).await,
            };
            match listing {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    let page_total = page.total as u64;
                    playlists_provider_total = playlists_provider_total.max(page.total as i64);
                    arm.reported_playlists = Some(playlists_provider_total);
                    if page.items.is_empty() {
                        break;
                    }
                    for pl in &page.items {
                        // #78: refresco de una playlist individual: el listado se recorre,
                        // pero solo se expande la playlist pedida.
                        if !prefs.includes_playlist(&pl.uuid) {
                            continue;
                        }
                        reopen_requested_playlist(db, &prefs, account_id, &pl.uuid).await?;
                        arm.playlists_total += 1;
                        arm.playlists_seen += 1;
                        emit(SyncProgressEvent::running(
                            &service_normalized,
                            Some(account_id),
                            "importing_playlists",
                            arm.playlists_total,
                            Some(page_total),
                            format!(
                                "Importing Tidal playlist: {} ({}/{})",
                                pl.title, arm.playlists_total, page_total
                            ),
                            arm.imported_tracks_total,
                            arm.favorite_tracks_total,
                        ));

                        let t_pers = std::time::Instant::now();
                        let playlist_db_id: Option<(i64,)> = match upsert_playlist_and_source(
                            db,
                            account_id,
                            &pl.uuid,
                            &pl.title,
                            pl.description.as_deref(),
                            None,
                            pl.public_playlist.unwrap_or(true) as i32,
                            0,
                            None,
                            pl.track_count,
                        )
                        .await
                        {
                            Ok(Some(id)) => Some((id,)),
                            Ok(None) => {
                                tracing::debug!(
                                    "Tidal playlist '{}' tombstoneada; el sync la salta",
                                    pl.title
                                );
                                None
                            }
                            Err(e) => {
                                tracing::warn!(
                                    "Failed to upsert Tidal playlist '{}': {}",
                                    pl.title,
                                    e
                                );
                                arm.errors.push(format!(
                                    "Tidal playlist '{}' was not saved: {}",
                                    pl.title, e
                                ));
                                None
                            }
                        };
                        arm.persistence_ms += t_pers.elapsed().as_millis() as u64;

                        // S187: paginate ALL pages of this playlist's tracks.
                        // Previously a single page (offset always 0, limit 100) was fetched
                        // and never advanced, so every playlist longer than ~100 items lost
                        // its remainder (owner DB: 57 playlists declare 25220 provider tracks
                        // but only 3846 playlist_tracks rows existed).
                        let mut track_offset: i32 = 0;
                        let track_limit: i32 = 100;
                        let mut playlist_tracks_seen: u64 = 0;
                        // Fallback when the API omits totalNumberOfItems: declared count.
                        let mut playlist_provider_total: i64 = pl.track_count as i64;
                        let mut playlist_fetch_error: Option<String> = None;

                        if let Some((p_id,)) = playlist_db_id {
                            // #403: pertenencia local antes del recorrido y
                            // huella ordenada del proveedor para el modo de conflicto.
                            let local_tracks_before_sync =
                                crate::services::playlist_canonical::read_playlist_track_ids(
                                    db, p_id,
                                )
                                .await?;
                            let mut provider_tracks: Vec<(i64, Option<String>)> = Vec::new();
                            let mut memberships =
                                crate::sync::batch::PlaylistMembershipBatch::new(account_id, p_id);
                            loop {
                                let t_exp = std::time::Instant::now();
                                let tracks_page = match mix_tracks.take() {
                                    Some(items) => {
                                        Ok(crate::services::tidal::TidalPlaylistTracksResponse {
                                            total: pl.track_count,
                                            items,
                                        })
                                    }
                                    None => {
                                        client
                                            .get_playlist_tracks_with_retry(
                                                &pl.uuid,
                                                track_offset,
                                                track_limit,
                                            )
                                            .await
                                    }
                                };
                                match tracks_page {
                                    Ok(tracks_page) => {
                                        arm.entity_expansion_ms +=
                                            t_exp.elapsed().as_millis() as u64;
                                        if tracks_page.total > 0 {
                                            playlist_provider_total = playlist_provider_total
                                                .max(tracks_page.total as i64);
                                        }
                                        if tracks_page.items.is_empty() {
                                            break;
                                        }
                                        let mut track_batch = crate::sync::batch::SyncTrackBatch::<(
                                            i64,
                                            String,
                                            Option<String>,
                                        )>::new(
                                        );
                                        for (pos, item) in tracks_page.items.iter().enumerate() {
                                            arm.tracks_expanded += 1;
                                            playlist_tracks_seen += 1;
                                            let track = &item.item;
                                            let artist_name = track
                                                .artist
                                                .as_ref()
                                                .map(|a| a.name.clone())
                                                .unwrap_or_else(|| "Unknown".to_string());
                                            let album_title =
                                                track.album.as_ref().map(|a| a.title.clone());
                                            let album_cover =
                                                track.album.as_ref().and_then(|a| a.cover_url());

                                            let sync_input = crate::services::enrichment::SyncTrackInput {
                                                origin_meta: crate::services::enrichment::OriginTrackMetadata {
                                                    title: Some(track.title.clone()),
                                                    artist: Some(artist_name),
                                                    album: album_title,
                                                    album_artist: track.album.as_ref().and_then(|a| a.artist.as_ref().map(|art| art.name.clone())),
                                                    track_number: track.track_number.map(|tn| tn as u32),
                                                    disc_number: track.volume_number.map(|dn| dn as u32),
                                                    isrc: track.isrc.clone(),
                                                    barcode: track.album.as_ref().and_then(|a| a.upc.clone()),
                                                    label: track.album.as_ref().and_then(|a| a.label.clone()),
                                                    release_date: track.album.as_ref().and_then(|a| a.release_date.clone()),
                                                    source_name: "tidal".to_string(),
                                                    ..Default::default()
                                                },
                                                service_track_id: track.id.to_string(),
                                                service_name: "tidal".to_string(),
                                                service_id: tidal_service_id,
                                                account_id,
                                                include_appearances: prefs.include_appearances,
                                                is_favorite: false,
                                                is_purchased: false,
                                                format: Some("FLAC".to_string()),
                                                bit_depth: None,
                                                sample_rate: None,
                                                quality_score: None,
                                                audio_quality: Some(
                                                    classify_audio_tier(
                                                        None,
                                                        None,
                                                        None,
                                                        track.audio_quality.as_deref().or(Some("FLAC")),
                                                    )
                                                    .as_str()
                                                    .to_string(),
                                                ),
                                                cover_art_url: album_cover,
                                                duration_ms: Some(i64::from(track.duration) * 1000),
                                                query_musicbrainz: false,
                                                album_is_favorite: false,
                                                album_provider_track_id: None,
                                            };

                                            track_batch.push(
                                                sync_input,
                                                (
                                                    (track_offset + pos as i32 + 1) as i64,
                                                    track.id.to_string(),
                                                    item.added_at(),
                                                ),
                                            );
                                        }
                                        let t_enrich = std::time::Instant::now();
                                        let (flushed, _) = track_batch
                                            .flush_with_memo(
                                                &enrichment_engine,
                                                db,
                                                &mut track_memo,
                                            )
                                            .await;
                                        arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                                        for entry in flushed {
                                            let (position, track_id_str, added_at) = entry.context;
                                            match entry.result {
                                                Ok(res) => {
                                                    arm.tracks_processed += 1;
                                                    // L00 (#97): fila de playlist y pertenencia de
                                                    // la colección con su id local, el ítem del
                                                    // proveedor y la fecha real (`dateAdded`) si Tidal la da.
                                                    memberships.push(
                                                        res.track_id,
                                                        position,
                                                        Some(track_id_str),
                                                        added_at.clone(),
                                                    );
                                                    provider_tracks.push((res.track_id, added_at));

                                                    if res.is_new_global_track {
                                                        arm.tracks_new_global += 1;
                                                    }
                                                    if res.is_new_source_for_service {
                                                        arm.sources_new_for_service += 1;
                                                    }
                                                    if res.is_new_library_entry_for_account {
                                                        arm.library_entries_new_for_account += 1;
                                                    }
                                                    if res.is_already_present {
                                                        arm.tracks_already_present += 1;
                                                    }
                                                    if res.is_new_import {
                                                        arm.tracks_changed_unique += 1;
                                                        arm.imported_tracks_total += 1;
                                                    } else {
                                                        arm.skipped_tracks_total += 1;
                                                    }
                                                    arm.availability_checked += 1;
                                                    arm.record_metadata(res.completeness);
                                                }
                                                Err(e) => {
                                                    arm.tracks_expansion_failed += 1;
                                                    arm.errors.push(format!(
                                                        "Tidal playlist track error for {}: {}",
                                                        track_id_str, e
                                                    ));
                                                }
                                            }
                                        }
                                        // S187: advance by the REAL page length; short-but-non-empty
                                        // pages are NOT end-of-data.
                                        track_offset += tracks_page.items.len() as i32;
                                        if !crate::services::tidal::should_continue_tidal_pagination(
                                            tracks_page.items.len(),
                                            playlist_tracks_seen,
                                            tracks_page.total as i64,
                                        ) {
                                            break;
                                        }
                                    }
                                    Err(e) => {
                                        // S187: transient failure survived retries. Record it,
                                        // report X-of-Y below and continue with the next playlist;
                                        // NEVER silently truncate the rest of the import.
                                        playlist_fetch_error = Some(e);
                                        break;
                                    }
                                }
                            }
                            let t_pl_tracks = std::time::Instant::now();
                            if let Err(e) = memberships.flush(db).await {
                                tracing::warn!(
                                    "Tidal playlist '{}': membership batch write failed: {}",
                                    pl.title,
                                    e
                                );
                                arm.errors.push(format!(
                                    "Tidal playlist '{}' memberships not written: {}",
                                    pl.title, e
                                ));
                            }
                            arm.persistence_ms += t_pl_tracks.elapsed().as_millis() as u64;
                            // TASK-79: Recompact positions sequentially 1..N and reconcile track_count
                            let _ =
                                crate::commands::playlists::recompact_playlist_positions(db, p_id)
                                    .await;
                            // #398/#403: un fallo de página deja la fuente
                            // incompleta; el modo solo decide con observación
                            // completa, certifica y recalcula el grupo canónico.
                            crate::services::playlist_canonical::finish_playlist_import_with_dates(
                                db,
                                p_id,
                                playlist_fetch_error.is_some(),
                                account_id,
                                &pl.uuid,
                                &provider_tracks,
                                &local_tracks_before_sync,
                            )
                            .await;
                        }

                        if let Some(fetch_err) = playlist_fetch_error {
                            let missing = (playlist_provider_total - playlist_tracks_seen as i64)
                                .max(0) as u64;
                            arm.tracks_expansion_failed += missing;
                            arm.errors.push(format!(
                                "Failed to expand playlist tracks for {} ({}): {}: imported {} of {} (offset {})",
                                pl.title, pl.uuid, fetch_err, playlist_tracks_seen, playlist_provider_total, track_offset
                            ));
                            tracing::warn!(
                                "[S187][tidal] playlist '{}': importadas {} de {} provider",
                                pl.title,
                                playlist_tracks_seen,
                                playlist_provider_total
                            );
                        } else {
                            tracing::info!(
                                "[S187][tidal] playlist '{}': importadas {} de {} provider",
                                pl.title,
                                playlist_tracks_seen,
                                playlist_provider_total
                            );
                            if playlist_provider_total > 0
                                && (playlist_tracks_seen as i64) < playlist_provider_total
                            {
                                arm.warnings.push(format!(
                                    "Tidal playlist '{}' incomplete: imported {} of {} tracks",
                                    pl.title, playlist_tracks_seen, playlist_provider_total
                                ));
                            }
                        }
                    }
                    if requested_mix.is_some() {
                        continue;
                    }
                    // S187: advance by the REAL page length; short pages continue.
                    offset += page.items.len() as i32;
                    if !crate::services::tidal::should_continue_tidal_pagination(
                        page.items.len(),
                        arm.playlists_seen,
                        page.total as i64,
                    ) {
                        break;
                    }
                }
                Err(e) => {
                    tracing::warn!("Tidal playlists fetch error: {}", e);
                    if is_tidal_auth_error(&e) {
                        // FIX 2026-08-25: un 401 ya no condena la cuenta de inmediato. Se
                        // intenta UN refresh forzado; si el proveedor emite token fresco, la
                        // cuenta sigue válida (las descargas tampoco se bloquean) y el hueco
                        // queda registrado (#79: en `errors`, la corrida queda parcial).
                        if let Some(fresh_tok) = tidal_force_refresh_after_401(db, account_id).await
                        {
                            client.set_access_token(fresh_tok);
                            tracing::warn!(
                                "Tidal playlists: session renewed mid-sync after 401: {}",
                                e
                            );
                            arm.errors.push(
                                "Tidal: session renewed mid-sync after an authorization error — run sync again to complete any skipped items.".to_string(),
                            );
                            break;
                        }
                        let _ = mark_account_credentials_invalid(
                            db,
                            "tidal",
                            "HTTP 401: Tidal session unauthorized or expired",
                            Some(account_id),
                        )
                        .await;
                        let err_msg = format!("RequiresAuth: Tidal session rejected (401) while fetching playlists: {}", e);
                        emit(SyncProgressEvent::requires_auth(
                            &service_normalized,
                            Some(account_id),
                            &err_msg,
                        ));
                        return Err(crate::ipc_error::IpcError::new(
                            crate::ipc_error::IpcErrorCode::SyncAuthRequired,
                        )
                        .with_param("service", "Tidal")
                        .with_detail(err_msg)
                        .into_ipc_json("perform_sync_service/tidal/playlists"));
                    }
                    // S187: record the gap honestly instead of silently truncating.
                    arm.errors.push(format!(
                        "Tidal playlists incomplete: imported {} of {} provider playlists (page at offset {} failed after retry)",
                        arm.playlists_seen, playlists_provider_total, offset
                    ));
                    tracing::warn!(
                        "[S187][tidal] playlists: importadas {} de {} provider",
                        arm.playlists_seen,
                        playlists_provider_total
                    );
                    break;
                }
            }
        }
        tracing::info!(
            "[S187][tidal] playlists: importadas {} de {} provider",
            arm.playlists_seen,
            playlists_provider_total
        );
    }

    // Phase 4: Favorite Artists
    if prefs.favorite_artists {
        arm.enter_phase(None);
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "fetching_favorite_artists",
            0,
            None,
            "Fetching Tidal favorite artists...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
        let mut offset = 0;
        let limit = 50;
        // S187: provider-reported grand total, for honest X-of-Y reporting.
        let mut artists_provider_total: i64 = 0;
        loop {
            let t_api = std::time::Instant::now();
            match client.get_favorite_artists_with_retry(offset, limit).await {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    artists_provider_total = artists_provider_total.max(page.total as i64);
                    if page.items.is_empty() {
                        break;
                    }
                    let t_pers = std::time::Instant::now();
                    arm.favorite_artists_total += page.items.len() as u64;
                    let _ = crate::sync::batch::run_chunked_immediate_tx(
                        db,
                        "tidal_favorite_artists",
                        crate::sync::batch::ENRICHMENT_CHUNK_SIZE,
                        &(),
                        &page.items,
                        |conn, _, _idx, item| {
                            Box::pin(async move {
                                let art = &item.item;
                                if let Ok(aid) =
                                    crate::services::catalog_upsert::get_or_create_artist_conn(
                                        conn,
                                        &art.name,
                                        crate::services::catalog_upsert::ArtistUpsertOptions::TIDAL,
                                    )
                                    .await
                                {
                                    let tidal_id_str = art.id.map(|id| id.to_string());
                                    let _ = crate::db::write_or_log(
                                        "perform_sync_service_with_emitter_inner",
                                        sqlx::query(
                                            "UPDATE artists SET is_favorite = 1, favorite_at = COALESCE(favorite_at, CURRENT_TIMESTAMP), tidal_id = COALESCE(tidal_id, ?) WHERE id = ?",
                                        )
                                        .bind(tidal_id_str.as_deref())
                                        .bind(aid)
                                        .execute(&mut *conn),
                                    )
                                    .await;
                                    // L00 (#97): pertenencia de la colección artista
                                    // para las pistas ya conocidas del artista.
                                    let _ = crate::db::write_or_log(
                                        "perform_sync_service_with_emitter_inner",
                                        crate::services::library_membership::record_artist_memberships_conn(
                                            conn,
                                            account_id,
                                            aid,
                                            tidal_id_str.as_deref(),
                                        ),
                                    )
                                    .await;
                                    // #887: artista seguido de esta cuenta, para la migración.
                                    if let Some(ref tid) = tidal_id_str {
                                        let _ = crate::db::write_or_log(
                                            "perform_sync_service_with_emitter_inner",
                                            crate::services::favorite_collections::record_favorite_artist_conn(
                                                conn,
                                                account_id,
                                                tidal_service_id,
                                                tid,
                                                &art.name,
                                            ),
                                        )
                                        .await;
                                    }
                                }
                                Ok(())
                            })
                        },
                    )
                    .await;
                    arm.persistence_ms += t_pers.elapsed().as_millis() as u64;
                    // S187: advance by the REAL page length; short pages continue.
                    offset += page.items.len() as i32;
                    if !crate::services::tidal::should_continue_tidal_pagination(
                        page.items.len(),
                        arm.favorite_artists_total,
                        page.total as i64,
                    ) {
                        break;
                    }
                }
                Err(e) => {
                    tracing::warn!("Tidal favorite artists fetch error: {}", e);
                    if is_tidal_auth_error(&e) {
                        // FIX 2026-08-25: un 401 ya no condena la cuenta de inmediato. Se
                        // intenta UN refresh forzado; si el proveedor emite token fresco, la
                        // cuenta sigue válida (las descargas tampoco se bloquean) y el hueco
                        // queda registrado (#79: en `errors`, la corrida queda parcial).
                        if let Some(fresh_tok) = tidal_force_refresh_after_401(db, account_id).await
                        {
                            client.set_access_token(fresh_tok);
                            tracing::warn!(
                                "Tidal favorite artists: session renewed mid-sync after 401: {}",
                                e
                            );
                            arm.errors.push(
                                "Tidal: session renewed mid-sync after an authorization error — run sync again to complete any skipped items.".to_string(),
                            );
                            break;
                        }
                        let _ = mark_account_credentials_invalid(
                            db,
                            "tidal",
                            "HTTP 401: Tidal session unauthorized or expired",
                            Some(account_id),
                        )
                        .await;
                        let err_msg = format!("RequiresAuth: Tidal session rejected (401) while fetching favorite artists: {}", e);
                        emit(SyncProgressEvent::requires_auth(
                            &service_normalized,
                            Some(account_id),
                            &err_msg,
                        ));
                        return Err(err_msg);
                    }
                    // S187: record the gap honestly instead of silently truncating.
                    arm.errors.push(format!(
                        "Tidal favorite artists incomplete: imported {} of {} provider artists (page at offset {} failed after retry)",
                        arm.favorite_artists_total, artists_provider_total, offset
                    ));
                    tracing::warn!(
                        "[S187][tidal] favorite artists: importados {} de {} provider",
                        arm.favorite_artists_total,
                        artists_provider_total
                    );
                    break;
                }
            }
        }
        tracing::info!(
            "[S187][tidal] favorite artists: importados {} de {} provider",
            arm.favorite_artists_total,
            artists_provider_total
        );
    }
    Ok(())
}

/// Resultado de la fase de favoritos del brazo Qobuz (issue #65).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum QobuzFavoritesOutcome {
    /// Recorrido completo, con o sin huecos ya registrados en `arm.errors`.
    Completed,
    /// Cancelación atendida en el límite de página: lo importado se conserva.
    Cancelled,
    /// 401/403: la credencial quedó marcada inválida y la cuenta falla sola
    /// (decisión 20 del ADR-0006). El mensaje viaja para el estado de la fila.
    AuthFailed(String),
}

/// Fase de favoritos del brazo Qobuz, extraída del orquestador (issue #65).
///
/// El recorrido pasa por la interfaz `LibrarySource` (seam 2 del contrato
/// ADR-0006): la paginación la declara el adaptador y aquí solo se decide el
/// recorrido. El brazo del orquestador la llama con `cancel: None` —
/// comportamiento idéntico al anterior, vigilado por la caracterización de
/// PR #298 (`qobuz_sync_arm_simulated_provider_test`)— y el job de `SyncRun`
/// la llama con la bandera de cancelación, que se atiende en el límite de
/// página: la página en curso se completa y la siguiente no se pide.
pub(crate) async fn sync_qobuz_favorites_phase<S, E>(
    db: &sqlx::SqlitePool,
    service_normalized: &str,
    account_id: i64,
    qobuz_service_id: i64,
    source: &S,
    prefs: &ImportPreferences,
    emitter: Option<&E>,
    enrichment_engine: &crate::services::enrichment::EnrichmentEngine,
    arm: &mut SyncOutcome,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<QobuzFavoritesOutcome, String>
where
    S: crate::sync::LibrarySource,
    E: SyncProgressEmitter,
{
    let emit = |event: SyncProgressEvent| {
        if let Some(e) = emitter {
            e.emit_sync_progress(&event);
        }
    };

    emit(SyncProgressEvent::running(
        service_normalized,
        Some(account_id),
        "fetching_favorite_tracks",
        0,
        None,
        "Importing favorite tracks...",
        arm.imported_tracks_total,
        arm.favorite_tracks_total,
    ));

    let mut offset = 0i64;
    let limit = source.favorites_page_size();
    loop {
        // Cancelación en el límite de página: la página anterior quedó
        // completa y la siguiente no se pide (regla derivada del ADR-0006).
        if let Some(flag) = cancel {
            if flag.load(std::sync::atomic::Ordering::Relaxed) {
                return Ok(QobuzFavoritesOutcome::Cancelled);
            }
        }
        let t_api = std::time::Instant::now();
        match crate::sync::source::retry_source_page(|| source.fetch_favorites_page(offset)).await {
            Ok(page) => {
                arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                let page_total = page.reported_total.map(|t| t as u64);
                arm.reported_favorites = page.reported_total;
                if page.items.is_empty() {
                    arm.favorites_walk_short =
                        page.reported_total.is_some_and(|total| offset < total);
                    record_account_import_count(
                        db,
                        account_id,
                        "favorites",
                        page.reported_total,
                        arm.favorite_tracks_total as i64,
                        "partial",
                    )
                    .await?;
                    break;
                }
                let mut track_batch = crate::sync::batch::SyncTrackBatch::<i64>::new();
                for item in &page.items {
                    let track: crate::services::qobuz::QobuzTrack =
                        match serde_json::from_value(item.clone()) {
                            Ok(t) => t,
                            Err(e) => {
                                arm.errors
                                    .push(format!("Qobuz favorites item decode error: {}", e));
                                continue;
                            }
                        };
                    let artist_name = track
                        .performer
                        .as_ref()
                        .and_then(|a| a.name.clone())
                        .unwrap_or_else(|| "Unknown".to_string());
                    let album_title = track.album.as_ref().and_then(|a| a.title.clone());
                    let album_cover = track.album.as_ref().and_then(|a| {
                        a.image
                            .as_ref()
                            .and_then(|img| img.large.clone().or_else(|| img.small.clone()))
                    });
                    let (release_date_val, release_year_val) =
                        match track.album.as_ref().and_then(|a| a.released_at) {
                            Some(ts) => {
                                let date_str = crate::services::library_values::date_from_unix(ts);
                                let year_str = date_str
                                    .as_deref()
                                    .map(|d| d.chars().take(4).collect::<String>());
                                (date_str, year_str)
                            }
                            None => (None, None),
                        };
                    let quality_score = crate::services::qobuz::compute_track_quality_score(&track);

                    let sync_input =
                        crate::services::enrichment::SyncTrackInput {
                            origin_meta: crate::services::enrichment::OriginTrackMetadata {
                                title: track.title.clone(),
                                artist: Some(artist_name),
                                album: album_title,
                                album_artist: track.album.as_ref().and_then(|a| {
                                    a.artist.as_ref().and_then(|art| art.name.clone())
                                }),
                                composer: track.composer.as_ref().and_then(|c| c.name.clone()),
                                performers: track.performers.clone().or_else(|| {
                                    track.performer.as_ref().and_then(|p| p.name.clone())
                                }),
                                track_number: track.track_number.map(|tn| tn as u32),
                                track_total: track
                                    .album
                                    .as_ref()
                                    .and_then(|a| a.tracks.as_ref())
                                    .map(|c| c.total as u32),
                                disc_number: track.media_number.map(|dn| dn as u32),
                                isrc: track.isrc.clone(),
                                barcode: track.album.as_ref().and_then(|a| a.upc.clone()),
                                label: track
                                    .album
                                    .as_ref()
                                    .and_then(|a| a.label.as_ref().and_then(|l| l.name.clone())),
                                release_date: release_date_val,
                                release_year: release_year_val,
                                release_country: None,
                                genre: track.album.as_ref().and_then(|a| a.genre_name()),
                                explicit: None,
                                source_name: "qobuz".to_string(),
                                ..Default::default()
                            },
                            service_track_id: track.id.to_string(),
                            service_name: "qobuz".to_string(),
                            service_id: qobuz_service_id,
                            account_id,
                            include_appearances: prefs.include_appearances,
                            is_favorite: true,
                            is_purchased: false,
                            format: Some("FLAC".to_string()),
                            bit_depth: track.maximum_bit_depth,
                            sample_rate: track.maximum_sampling_rate.map(|r| (r * 1000.0) as i32),
                            quality_score: Some(quality_score),
                            audio_quality: Some(
                                classify_audio_tier(
                                    track.maximum_bit_depth,
                                    track.maximum_sampling_rate.map(|r| (r * 1000.0) as i32),
                                    None,
                                    Some("FLAC"),
                                )
                                .as_str()
                                .to_string(),
                            ),
                            cover_art_url: album_cover,
                            duration_ms: Some(track.duration * 1000),
                            query_musicbrainz: false,
                            album_is_favorite: false,
                            album_provider_track_id: None,
                        };

                    track_batch.push(sync_input, track.id);
                }
                let t_enrich = std::time::Instant::now();
                let (flushed, _) = track_batch.flush(enrichment_engine, db).await;
                arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                for entry in flushed {
                    match entry.result {
                        Ok(res) => {
                            arm.tracks_processed += 1;
                            if res.is_new_global_track {
                                arm.tracks_new_global += 1;
                            }
                            if res.is_new_source_for_service {
                                arm.sources_new_for_service += 1;
                            }
                            if res.is_new_library_entry_for_account {
                                arm.library_entries_new_for_account += 1;
                            }
                            if res.is_already_present {
                                arm.tracks_already_present += 1;
                            }
                            if res.is_new_import {
                                arm.tracks_changed_unique += 1;
                                arm.imported_tracks_total += 1;
                            } else {
                                arm.skipped_tracks_total += 1;
                            }
                            arm.favorite_tracks_total += 1;
                            arm.availability_checked += 1;
                            arm.record_metadata(res.completeness);
                        }
                        Err(e) => {
                            arm.errors
                                .push(format!("Qobuz track error for {}: {}", entry.context, e));
                        }
                    }

                    emit(SyncProgressEvent::running(
                        service_normalized,
                        Some(account_id),
                        "importing_favorite_tracks",
                        arm.favorite_tracks_total,
                        page_total,
                        format!(
                            "Importing favorite tracks ({}/{})",
                            arm.favorite_tracks_total,
                            page_total.unwrap_or(0)
                        ),
                        arm.imported_tracks_total,
                        arm.favorite_tracks_total,
                    ));
                }
                // #654: el snapshot de la página se escribe ya procesada, para
                // que una cancelación en el límite no lo deje una página atrás.
                record_account_import_count(
                    db,
                    account_id,
                    "favorites",
                    page.reported_total,
                    arm.favorite_tracks_total as i64,
                    "partial",
                )
                .await?;
                // #654: se avanza por la longitud real; una página corta solo
                // cierra el recorrido si el total reportado no dice que queda más.
                offset += page.items.len() as i64;
                let short_page = page.items.len() < limit as usize;
                let more_reported = page.reported_total.is_some_and(|total| offset < total);
                if short_page && !more_reported {
                    break;
                }
            }
            Err(e) => {
                record_account_import_count(
                    db,
                    account_id,
                    "favorites",
                    arm.reported_favorites,
                    arm.favorite_tracks_total as i64,
                    "error",
                )
                .await?;
                if e.kind == crate::sync::SourceErrorKind::AuthExpired {
                    tracing::warn!("[perform_sync_service/qobuz] 401 on favorites — marking credentials invalid");
                    // A03-ter (#342): puerta única reactivo (decisión 14).
                    sync_reactive_credential_rejection(
                        db,
                        "qobuz",
                        account_id,
                        401,
                        "HTTP 401: User authentication required",
                    )
                    .await;
                    let err_msg = format!(
                        "RequiresAuth: Qobuz session rejected (401) while fetching favorites: {}",
                        e
                    );
                    emit(SyncProgressEvent::requires_auth(
                        service_normalized,
                        Some(account_id),
                        &err_msg,
                    ));
                    return Ok(QobuzFavoritesOutcome::AuthFailed(err_msg));
                }
                arm.errors.push(format!("Qobuz favorites error: {}", e));
                break;
            }
        }
    }

    Ok(QobuzFavoritesOutcome::Completed)
}

/// Brazo Qobuz del sync: el más grande y el que más expansiones de entidad abre
/// (álbumes, artistas, compras y playlists) sobre el motor compartido.
#[allow(clippy::too_many_arguments)]
async fn sync_qobuz_arm<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    service_normalized: &str,
    account_id: i64,
    creds: &serde_json::Value,
    prefs: &ImportPreferences,
    emitter: Option<&E>,
    enrichment_engine: &crate::services::enrichment::EnrichmentEngine,
    arm: &mut SyncOutcome,
) -> Result<(), String> {
    let emit = |event: SyncProgressEvent| {
        if let Some(e) = emitter {
            e.emit_sync_progress(&event);
        }
    };
    let app_id = std::env::var("QOBUZ_APP_ID")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string());
    let app_secret = std::env::var("QOBUZ_APP_SECRET")
        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_SECRET.to_string());

    // S186: resolve the token exactly like the download pipeline — stored token
    // first, then username/password auto-login with the result persisted back.
    let user_auth_token = match resolve_qobuz_user_auth_token(db, account_id, &creds).await {
        Ok(tok) => tok,
        Err(err_msg) => {
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                Some(account_id),
                &err_msg,
            ));
            return Err(err_msg);
        }
    };

    let client = crate::services::QobuzClient::new_with_token(app_id, app_secret, user_auth_token);
    let qobuz_service_id = match client.get_service_id(db, "qobuz").await {
        Ok(id) => id,
        Err(e) => {
            let err_msg = format!("Failed to get Qobuz service id: {}", e);
            emit(SyncProgressEvent::failed(
                &service_normalized,
                Some(account_id),
                "authenticating",
                &err_msg,
                0,
                0,
            ));
            return Err(err_msg);
        }
    };

    // Phase 1: Favorite Tracks — ahora por la interfaz LibrarySource
    // (seam 2 del contrato ADR-0006). El comportamiento sin cancelación es
    // idéntico al del recorrido anterior, vigilado por la caracterización de
    // PR #298 (`qobuz_sync_arm_simulated_provider_test`).
    if prefs.favorite_tracks {
        arm.enter_phase(Some("favorites"));
        let favorites_source = crate::sync::QobuzLibrarySource::new(&client);
        match sync_qobuz_favorites_phase(
            db,
            service_normalized,
            account_id,
            qobuz_service_id,
            &favorites_source,
            prefs,
            emitter,
            enrichment_engine,
            arm,
            None,
        )
        .await?
        {
            QobuzFavoritesOutcome::Completed => {}
            // Sin bandera de cancelación esta fase no puede devolver
            // Cancelled; por simetría de tipos se trata como cierre normal.
            QobuzFavoritesOutcome::Cancelled => {}
            QobuzFavoritesOutcome::AuthFailed(err_msg) => return Err(err_msg),
        }
    }
    // Phase 2: Favorite Albums
    if prefs.favorite_albums {
        arm.enter_phase(Some("albums"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "importing_favorite_albums",
            0,
            None,
            "Importing favorite albums...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));

        let mut offset = 0;
        let limit = 50;
        loop {
            let t_api = std::time::Instant::now();
            match qobuz_sync_with_retry(|| client.get_favorite_albums(offset, limit)).await {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    let page_total = page.albums.total as u64;
                    arm.reported_albums = Some(page_total as i64);
                    let items_len = page.albums.items.len();
                    if items_len == 0 {
                        break;
                    }
                    arm.album_expansion_metrics.albums_received += items_len as u64;
                    // #887: álbum guardado de esta cuenta con el id de Qobuz, antes
                    // de expandirlo, para no perderlo si falla el detalle. La
                    // migración por cuenta lee estas filas de `favorites`.
                    for album_meta in &page.albums.items {
                        let meta_cover = album_meta
                            .image
                            .as_ref()
                            .and_then(|img| img.large.clone().or_else(|| img.small.clone()));
                        let _ = crate::db::write_or_log(
                            "perform_sync_service_with_emitter_inner",
                            crate::services::favorite_collections::record_favorite_album(
                                db,
                                account_id,
                                qobuz_service_id,
                                crate::services::favorite_collections::FavoriteAlbum {
                                    provider_album_id: &album_meta.id,
                                    title: album_meta.title.as_deref().unwrap_or_default(),
                                    artist_name: album_meta
                                        .artist
                                        .as_ref()
                                        .and_then(|a| a.name.as_deref()),
                                    upc: album_meta.upc.as_deref(),
                                    image_url: meta_cover.as_deref(),
                                },
                            ),
                        )
                        .await;
                    }
                    let client_ref = &client;
                    let mut expand_stream = futures::stream::iter(
                        page.albums.items.into_iter().map(|album_meta| async move {
                            let has_tracks = album_meta
                                .tracks
                                .as_ref()
                                .map(|t| !t.items.is_empty())
                                .unwrap_or(false);
                            if has_tracks {
                                (album_meta.id.clone(), Ok(album_meta), false, 0u64)
                            } else {
                                let t_exp = std::time::Instant::now();
                                let res = client_ref.get_album_full(&album_meta.id).await;
                                let elapsed = t_exp.elapsed().as_millis() as u64;
                                (album_meta.id.clone(), res, true, elapsed)
                            }
                        }),
                    )
                    .buffer_unordered(5);

                    while let Some((alb_id, res, was_expansion_request, exp_ms)) =
                        expand_stream.next().await
                    {
                        if was_expansion_request {
                            arm.album_expansion_metrics.albums_needing_expansion += 1;
                            arm.album_expansion_metrics.album_detail_requests += 1;
                            arm.entity_expansion_ms += exp_ms;
                        }

                        let full_album = match res {
                            Ok(album) => {
                                if was_expansion_request {
                                    arm.album_expansion_metrics.album_detail_success += 1;
                                }
                                album
                            }
                            Err(e) => {
                                if was_expansion_request {
                                    arm.album_expansion_metrics.album_detail_failed += 1;
                                    if arm.album_expansion_metrics.first_error_code.is_none() {
                                        arm.album_expansion_metrics.first_error_code =
                                            Some(e.clone());
                                        arm.album_expansion_metrics.first_error_album_id =
                                            Some(alb_id.clone());
                                    }
                                }
                                tracing::error!(
                                    "[perform_sync_service/qobuz] Failed to expand album {}: {}",
                                    alb_id,
                                    e
                                );
                                arm.errors.push(format!(
                                    "Qobuz album detail error for {}: {}",
                                    alb_id, e
                                ));
                                continue;
                            }
                        };

                        arm.favorite_albums_total += 1;
                        emit(SyncProgressEvent::running(
                            &service_normalized,
                            Some(account_id),
                            "importing_favorite_albums",
                            arm.favorite_albums_total,
                            Some(page_total),
                            format!(
                                "Importing favorite albums ({}/{})",
                                arm.favorite_albums_total, page_total
                            ),
                            arm.imported_tracks_total,
                            arm.favorite_tracks_total,
                        ));

                        let album_title = full_album.title.clone();
                        let album_cover = full_album
                            .image
                            .as_ref()
                            .and_then(|img| img.large.clone().or_else(|| img.small.clone()));
                        // #887: con el detalle completo, completa en `favorites` lo que
                        // la página no traía (UPC, portada, título).
                        if was_expansion_request {
                            let _ = crate::db::write_or_log(
                                "perform_sync_service_with_emitter_inner",
                                crate::services::favorite_collections::record_favorite_album(
                                    db,
                                    account_id,
                                    qobuz_service_id,
                                    crate::services::favorite_collections::FavoriteAlbum {
                                        provider_album_id: &alb_id,
                                        title: full_album.title.as_deref().unwrap_or_default(),
                                        artist_name: full_album
                                            .artist
                                            .as_ref()
                                            .and_then(|a| a.name.as_deref()),
                                        upc: full_album.upc.as_deref(),
                                        image_url: album_cover.as_deref(),
                                    },
                                ),
                            )
                            .await;
                        }
                        let (release_date_val, release_year_val) = match full_album.released_at {
                            Some(ts) => {
                                let date_str = crate::services::library_values::date_from_unix(ts);
                                let year_str = date_str
                                    .as_deref()
                                    .map(|d| d.chars().take(4).collect::<String>());
                                (date_str, year_str)
                            }
                            None => (None, None),
                        };
                        let label_val = full_album.label.as_ref().and_then(|l| l.name.clone());

                        // L-63: álbumes en los que quedaron las pistas de ESTE álbum;
                        // solo esos se marcan favoritos (antes, todo álbum con el
                        // mismo título).
                        let mut favorited_album_ids: std::collections::BTreeSet<i64> =
                            std::collections::BTreeSet::new();
                        if let Some(ref container) = full_album.tracks {
                            let mut track_batch = crate::sync::batch::SyncTrackBatch::<i64>::new();
                            for track in &container.items {
                                arm.album_expansion_metrics.tracks_received += 1;
                                if track.id <= 0 {
                                    arm.album_expansion_metrics.tracks_invalid += 1;
                                    continue;
                                }

                                let artist_name = track
                                    .performer
                                    .as_ref()
                                    .and_then(|a| a.name.clone())
                                    .or_else(|| {
                                        full_album.artist.as_ref().and_then(|a| a.name.clone())
                                    })
                                    .unwrap_or_else(|| "Unknown".to_string());
                                let quality_score = client.compute_quality_score(track);

                                let sync_input = crate::services::enrichment::SyncTrackInput {
                                    origin_meta: crate::services::enrichment::OriginTrackMetadata {
                                        title: track.title.clone(),
                                        artist: Some(artist_name),
                                        album: album_title.clone(),
                                        album_artist: full_album
                                            .artist
                                            .as_ref()
                                            .and_then(|a| a.name.clone()),
                                        composer: track
                                            .composer
                                            .as_ref()
                                            .and_then(|c| c.name.clone()),
                                        performers: track.performers.clone().or_else(|| {
                                            track.performer.as_ref().and_then(|p| p.name.clone())
                                        }),
                                        track_number: track.track_number.map(|tn| tn as u32),
                                        track_total: Some(container.total as u32),
                                        disc_number: track.media_number.map(|dn| dn as u32),
                                        isrc: track.isrc.clone(),
                                        barcode: full_album.upc.clone(),
                                        label: label_val.clone(),
                                        release_date: release_date_val.clone(),
                                        release_year: release_year_val.clone(),
                                        release_country: None,
                                        genre: full_album.genre_name(),
                                        explicit: None,
                                        source_name: "qobuz".to_string(),
                                        ..Default::default()
                                    },
                                    service_track_id: track.id.to_string(),
                                    service_name: "qobuz".to_string(),
                                    service_id: qobuz_service_id,
                                    account_id,
                                    include_appearances: prefs.include_appearances,
                                    is_favorite: false,
                                    is_purchased: false,
                                    format: Some("FLAC".to_string()),
                                    bit_depth: track.maximum_bit_depth,
                                    sample_rate: track
                                        .maximum_sampling_rate
                                        .map(|r| (r * 1000.0) as i32),
                                    quality_score: Some(quality_score),
                                    audio_quality: Some(
                                        classify_audio_tier(
                                            track.maximum_bit_depth,
                                            track
                                                .maximum_sampling_rate
                                                .map(|r| (r * 1000.0) as i32),
                                            None,
                                            Some("FLAC"),
                                        )
                                        .as_str()
                                        .to_string(),
                                    ),
                                    cover_art_url: album_cover.clone(),
                                    duration_ms: Some(track.duration * 1000),
                                    query_musicbrainz: false,
                                    // S198: this whole phase IS the favorite-albums pass.
                                    album_is_favorite: true,
                                    album_provider_track_id: Some(alb_id.clone()),
                                };

                                track_batch.push(sync_input, track.id);
                            }
                            let t_enrich = std::time::Instant::now();
                            let (flushed, _) = track_batch.flush(enrichment_engine, db).await;
                            arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                            for entry in flushed {
                                match entry.result {
                                    Ok(res) => {
                                        if let Some(id) = res.album_id {
                                            favorited_album_ids.insert(id);
                                        }
                                        if res.is_new_global_track {
                                            arm.tracks_new_global += 1;
                                        }
                                        if res.is_new_source_for_service {
                                            arm.sources_new_for_service += 1;
                                        }
                                        if res.is_new_library_entry_for_account {
                                            arm.library_entries_new_for_account += 1;
                                        }
                                        if res.is_already_present {
                                            arm.tracks_already_present += 1;
                                        }
                                        if res.is_new_import {
                                            arm.imported_tracks_total += 1;
                                            arm.album_expansion_metrics.tracks_persisted_new += 1;
                                        } else {
                                            arm.skipped_tracks_total += 1;
                                            arm.album_expansion_metrics.tracks_existing += 1;
                                        }
                                        arm.availability_checked += 1;
                                        arm.record_metadata(res.completeness);
                                    }
                                    Err(e) => {
                                        arm.album_expansion_metrics.tracks_invalid += 1;
                                        tracing::warn!("[perform_sync_service/qobuz] track error for track {}: {}", entry.context, e);
                                    }
                                }
                            }
                        }

                        // Mark album as favorite
                        let t_pers = std::time::Instant::now();
                        let favorited_album_ids_vec: Vec<i64> =
                            favorited_album_ids.iter().copied().collect();
                        for chunk in favorited_album_ids_vec
                            .chunks(crate::sync::batch::ENRICHMENT_CHUNK_SIZE)
                        {
                            let _ = crate::sync::batch::run_immediate_tx_with_retry(
                                db,
                                "qobuz_favorite_albums_flag",
                                chunk,
                                |conn, chunk| {
                                    Box::pin(async move {
                                        for favorited_album_id in chunk {
                                            let _ = crate::db::write_or_log(
                                                "perform_sync_service_with_emitter_inner",
                                                sqlx::query("UPDATE albums SET is_favorite = 1, favorite_at = COALESCE(favorite_at, CURRENT_TIMESTAMP) WHERE id = ?")
                                                    .bind(favorited_album_id)
                                                    .execute(&mut *conn),
                                            )
                                            .await;
                                        }
                                        Ok(())
                                    })
                                },
                            )
                            .await;
                            tokio::task::yield_now().await;
                        }
                        arm.persistence_ms += t_pers.elapsed().as_millis() as u64;
                    }
                    offset += limit;
                    if items_len < limit as usize {
                        break;
                    }
                }
                Err(e) => {
                    if is_qobuz_auth_error(&e) {
                        tracing::warn!("[perform_sync_service/qobuz] 401 on favorite albums — marking credentials invalid");
                        // A03-ter (#342): puerta única reactivo (decisión 14).
                        sync_reactive_credential_rejection(
                            db,
                            "qobuz",
                            account_id,
                            401,
                            "HTTP 401: User authentication required",
                        )
                        .await;
                        let err_msg = format!("RequiresAuth: Qobuz session rejected (401) while fetching favorite albums: {}", e);
                        emit(SyncProgressEvent::requires_auth(
                            &service_normalized,
                            Some(account_id),
                            &err_msg,
                        ));
                        return Err(err_msg);
                    }
                    arm.errors
                        .push(format!("Qobuz favorite albums error: {}", e));
                    break;
                }
            }
        }
    }

    // Phase 3: Purchases
    if prefs.purchases {
        arm.enter_phase(None);
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "importing_purchases",
            0,
            None,
            "Importing purchased tracks...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));

        let mut offset = 0;
        let limit = 50;
        loop {
            let t_api = std::time::Instant::now();
            match qobuz_sync_with_retry(|| client.get_purchases(offset, limit)).await {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    let page_total = page.albums.total as u64;
                    let items_len = page.albums.items.len();
                    if items_len == 0 {
                        break;
                    }
                    arm.album_expansion_metrics.albums_received += items_len as u64;
                    let client_ref = &client;
                    let mut expand_stream = futures::stream::iter(
                        page.albums.items.into_iter().map(|purchase| async move {
                            let has_tracks = purchase
                                .tracks
                                .as_ref()
                                .map(|t| !t.items.is_empty())
                                .unwrap_or(false);
                            if has_tracks {
                                (purchase.id.clone(), Ok(purchase), false, 0u64)
                            } else {
                                let t_exp = std::time::Instant::now();
                                let res = client_ref.get_album_full(&purchase.id).await;
                                let elapsed = t_exp.elapsed().as_millis() as u64;
                                (purchase.id.clone(), res, true, elapsed)
                            }
                        }),
                    )
                    .buffer_unordered(5);

                    while let Some((alb_id, res, was_expansion_request, exp_ms)) =
                        expand_stream.next().await
                    {
                        if was_expansion_request {
                            arm.album_expansion_metrics.albums_needing_expansion += 1;
                            arm.album_expansion_metrics.album_detail_requests += 1;
                            arm.entity_expansion_ms += exp_ms;
                        }

                        let full_album = match res {
                            Ok(album) => {
                                if was_expansion_request {
                                    arm.album_expansion_metrics.album_detail_success += 1;
                                }
                                album
                            }
                            Err(e) => {
                                if was_expansion_request {
                                    arm.album_expansion_metrics.album_detail_failed += 1;
                                    if arm.album_expansion_metrics.first_error_code.is_none() {
                                        arm.album_expansion_metrics.first_error_code =
                                            Some(e.clone());
                                        arm.album_expansion_metrics.first_error_album_id =
                                            Some(alb_id.clone());
                                    }
                                }
                                tracing::error!("[perform_sync_service/qobuz] Failed to expand purchase album {}: {}", alb_id, e);
                                arm.errors.push(format!(
                                    "Qobuz purchase album detail error for {}: {}",
                                    alb_id, e
                                ));
                                continue;
                            }
                        };

                        arm.purchases_total += 1;
                        emit(SyncProgressEvent::running(
                            &service_normalized,
                            Some(account_id),
                            "importing_purchases",
                            arm.purchases_total,
                            Some(page_total),
                            format!(
                                "Importing purchases ({}/{})",
                                arm.purchases_total, page_total
                            ),
                            arm.imported_tracks_total,
                            arm.favorite_tracks_total,
                        ));

                        let album_title = full_album.title.clone();
                        let album_cover = full_album
                            .image
                            .as_ref()
                            .and_then(|img| img.large.clone().or_else(|| img.small.clone()));
                        let (release_date_val, release_year_val) = match full_album.released_at {
                            Some(ts) => {
                                let date_str = crate::services::library_values::date_from_unix(ts);
                                let year_str = date_str
                                    .as_deref()
                                    .map(|d| d.chars().take(4).collect::<String>());
                                (date_str, year_str)
                            }
                            None => (None, None),
                        };
                        let label_val = full_album.label.as_ref().and_then(|l| l.name.clone());

                        if let Some(ref container) = full_album.tracks {
                            let mut track_batch = crate::sync::batch::SyncTrackBatch::<i64>::new();
                            for track in &container.items {
                                arm.album_expansion_metrics.tracks_received += 1;
                                if track.id <= 0 {
                                    arm.album_expansion_metrics.tracks_invalid += 1;
                                    continue;
                                }

                                let artist_name = track
                                    .performer
                                    .as_ref()
                                    .and_then(|a| a.name.clone())
                                    .or_else(|| {
                                        full_album.artist.as_ref().and_then(|a| a.name.clone())
                                    })
                                    .unwrap_or_else(|| "Unknown".to_string());
                                let quality_score = client.compute_quality_score(track);

                                let sync_input = crate::services::enrichment::SyncTrackInput {
                                    origin_meta: crate::services::enrichment::OriginTrackMetadata {
                                        title: track.title.clone(),
                                        artist: Some(artist_name),
                                        album: album_title.clone(),
                                        album_artist: full_album
                                            .artist
                                            .as_ref()
                                            .and_then(|a| a.name.clone()),
                                        composer: track
                                            .composer
                                            .as_ref()
                                            .and_then(|c| c.name.clone()),
                                        performers: track.performers.clone().or_else(|| {
                                            track.performer.as_ref().and_then(|p| p.name.clone())
                                        }),
                                        track_number: track.track_number.map(|tn| tn as u32),
                                        track_total: Some(container.total as u32),
                                        disc_number: track.media_number.map(|dn| dn as u32),
                                        isrc: track.isrc.clone(),
                                        barcode: full_album.upc.clone(),
                                        label: label_val.clone(),
                                        release_date: release_date_val.clone(),
                                        release_year: release_year_val.clone(),
                                        release_country: None,
                                        genre: full_album.genre_name(),
                                        explicit: None,
                                        source_name: "qobuz".to_string(),
                                        ..Default::default()
                                    },
                                    service_track_id: track.id.to_string(),
                                    service_name: "qobuz".to_string(),
                                    service_id: qobuz_service_id,
                                    account_id,
                                    include_appearances: prefs.include_appearances,
                                    is_favorite: false,
                                    is_purchased: true,
                                    format: Some("FLAC".to_string()),
                                    bit_depth: track.maximum_bit_depth,
                                    sample_rate: track
                                        .maximum_sampling_rate
                                        .map(|r| (r * 1000.0) as i32),
                                    quality_score: Some(quality_score),
                                    audio_quality: Some(
                                        classify_audio_tier(
                                            track.maximum_bit_depth,
                                            track
                                                .maximum_sampling_rate
                                                .map(|r| (r * 1000.0) as i32),
                                            None,
                                            Some("FLAC"),
                                        )
                                        .as_str()
                                        .to_string(),
                                    ),
                                    cover_art_url: album_cover.clone(),
                                    duration_ms: Some(track.duration * 1000),
                                    query_musicbrainz: false,
                                    album_is_favorite: false,
                                    album_provider_track_id: None,
                                };

                                track_batch.push(sync_input, track.id);
                            }
                            let t_enrich = std::time::Instant::now();
                            let (flushed, _) = track_batch.flush(enrichment_engine, db).await;
                            arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                            for entry in flushed {
                                match entry.result {
                                    Ok(res) => {
                                        if res.is_new_global_track {
                                            arm.tracks_new_global += 1;
                                        }
                                        if res.is_new_source_for_service {
                                            arm.sources_new_for_service += 1;
                                        }
                                        if res.is_new_library_entry_for_account {
                                            arm.library_entries_new_for_account += 1;
                                        }
                                        if res.is_already_present {
                                            arm.tracks_already_present += 1;
                                        }
                                        if res.is_new_import {
                                            arm.imported_tracks_total += 1;
                                            arm.album_expansion_metrics.tracks_persisted_new += 1;
                                        } else {
                                            arm.skipped_tracks_total += 1;
                                            arm.album_expansion_metrics.tracks_existing += 1;
                                        }
                                        arm.availability_checked += 1;
                                        arm.record_metadata(res.completeness);
                                    }
                                    Err(e) => {
                                        arm.album_expansion_metrics.tracks_invalid += 1;
                                        tracing::warn!("[perform_sync_service/qobuz] track error for purchase track {}: {}", entry.context, e);
                                    }
                                }
                            }
                        }
                    }
                    offset += limit;
                    if items_len < limit as usize {
                        break;
                    }
                }
                Err(e) => {
                    if is_qobuz_auth_error(&e) {
                        tracing::warn!("[perform_sync_service/qobuz] 401 on purchases — marking credentials invalid");
                        // A03-ter (#342): puerta única reactivo (decisión 14).
                        sync_reactive_credential_rejection(
                            db,
                            "qobuz",
                            account_id,
                            401,
                            "HTTP 401: User authentication required",
                        )
                        .await;
                        let err_msg = format!("RequiresAuth: Qobuz session rejected (401) while fetching purchases: {}", e);
                        emit(SyncProgressEvent::requires_auth(
                            &service_normalized,
                            Some(account_id),
                            &err_msg,
                        ));
                        return Err(err_msg);
                    }
                    arm.errors.push(format!("Qobuz purchases error: {}", e));
                    break;
                }
            }
        }
    }

    // Phase 4: Playlists
    if prefs.playlists {
        arm.enter_phase(Some("playlists"));
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "importing_playlists",
            0,
            None,
            "Importing playlists...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));

        // #82 (decisión 32): cada pista distinta se persiste una vez por
        // corrida aunque aparezca en muchas playlists.
        let mut track_memo = crate::sync::batch::RunTrackMemo::new();
        let mut offset = 0;
        let limit = 50;
        loop {
            let t_api = std::time::Instant::now();
            match qobuz_sync_with_retry(|| client.get_playlists(offset, limit)).await {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    let page_total = page.playlists.total as u64;
                    arm.reported_playlists = Some(page_total as i64);
                    if page.playlists.items.is_empty() {
                        break;
                    }
                    for pl in &page.playlists.items {
                        // #78: refresco de una playlist individual: el listado se recorre,
                        // pero solo se expande la playlist pedida.
                        if !prefs.includes_playlist(&pl.id.to_string()) {
                            continue;
                        }
                        arm.playlists_total += 1;
                        emit(SyncProgressEvent::running(
                            &service_normalized,
                            Some(account_id),
                            "importing_playlists",
                            arm.playlists_total,
                            Some(page_total),
                            format!(
                                "Importing playlist: {} ({}/{})",
                                pl.name, arm.playlists_total, page_total
                            ),
                            arm.imported_tracks_total,
                            arm.favorite_tracks_total,
                        ));

                        let image_url =
                            pl.images300.as_ref().and_then(|imgs| imgs.first().cloned());
                        let t_pers = std::time::Instant::now();
                        let pl_id_str = pl.id.to_string();
                        reopen_requested_playlist(db, &prefs, account_id, &pl_id_str).await?;
                        let playlist_db_id: Option<(i64,)> = match upsert_playlist_and_source(
                            db,
                            account_id,
                            &pl_id_str,
                            &pl.name,
                            pl.description.as_deref(),
                            None,
                            pl.is_public.unwrap_or(true) as i32,
                            pl.is_collaborative.unwrap_or(false) as i32,
                            image_url.as_deref(),
                            pl.tracks_count.unwrap_or(0),
                        )
                        .await
                        {
                            Ok(Some(id)) => Some((id,)),
                            Ok(None) => {
                                tracing::debug!(
                                    "Qobuz playlist '{}' tombstoneada; el sync la salta",
                                    pl.name
                                );
                                None
                            }
                            Err(e) => {
                                tracing::warn!(
                                    "Failed to upsert Qobuz playlist '{}': {}",
                                    pl.name,
                                    e
                                );
                                arm.errors.push(format!(
                                    "Qobuz playlist '{}' was not saved: {}",
                                    pl.name, e
                                ));
                                None
                            }
                        };
                        arm.persistence_ms += t_pers.elapsed().as_millis() as u64;

                        // S198: full pagination of Qobuz playlist expansion.
                        // Owner live audit (docs/s197_auditoria_importaciones.md §3):
                        // fixed offset=0 capped every mirror at ~199 tracks while
                        // declared totals reached 1,999+. S187 semantics generalized
                        // via services::import_pagination (short page ≠ end when a
                        // total is known; gap logged, never silent abort).
                        if let Some((p_id,)) = playlist_db_id {
                            let mut track_offset: i32 = 0;
                            let qobuz_page_limit: i32 = 200;
                            let mut expansion_failed = false;
                            // Declared fallback when a page omits its total.
                            let mut playlist_provider_total: i64 =
                                pl.tracks_count.map(|c| c.max(0) as i64).unwrap_or(0);
                            // #403: pertenencia local antes del recorrido y
                            // huella ordenada del proveedor para el modo de conflicto.
                            let local_tracks_before_sync =
                                crate::services::playlist_canonical::read_playlist_track_ids(
                                    db, p_id,
                                )
                                .await?;
                            let mut provider_track_ids: Vec<i64> = Vec::new();
                            // #82: pertenencias por lote al cerrar la playlist.
                            let mut memberships =
                                crate::sync::batch::PlaylistMembershipBatch::new(account_id, p_id);
                            loop {
                                let t_exp = std::time::Instant::now();
                                let detail = match qobuz_sync_with_retry(|| {
                                    client.get_playlist_tracks(
                                        pl.id,
                                        track_offset,
                                        qobuz_page_limit,
                                    )
                                })
                                .await
                                {
                                    Ok(d) => d,
                                    Err(e) => {
                                        expansion_failed = true;
                                        tracing::warn!(
                                            "[S198] Qobuz playlist '{}' expansion incomplete at offset {}: {}",
                                            pl.name, track_offset, e
                                        );
                                        arm.errors.push(format!(
                                            "Qobuz playlist '{}' is incomplete: {}",
                                            pl.name, e
                                        ));
                                        break;
                                    }
                                };
                                arm.entity_expansion_ms += t_exp.elapsed().as_millis() as u64;
                                let tracks_container = match detail.tracks {
                                    Some(c) => c,
                                    None => break,
                                };
                                if tracks_container.items.is_empty() {
                                    break;
                                }
                                playlist_provider_total = playlist_provider_total
                                    .max(tracks_container.total.max(0) as i64);
                                if crate::services::import_pagination::is_short_page(
                                    track_offset,
                                    tracks_container.items.len() as i32,
                                    qobuz_page_limit,
                                    Some(playlist_provider_total),
                                ) {
                                    tracing::warn!(
                                        "[S198] Qobuz playlist '{}': short page at offset {} ({}/{} items) — possible server-side filtering gap",
                                        pl.name, track_offset, tracks_container.items.len(), qobuz_page_limit
                                    );
                                }
                                let mut track_batch =
                                    crate::sync::batch::SyncTrackBatch::<(i64, String)>::new();
                                for (idx, track) in tracks_container.items.iter().enumerate() {
                                    let pos = track_offset as usize + idx;
                                    let artist_name = track
                                        .performer
                                        .as_ref()
                                        .and_then(|a| a.name.clone())
                                        .unwrap_or_else(|| "Unknown".to_string());
                                    let album_title =
                                        track.album.as_ref().and_then(|a| a.title.clone());
                                    let album_cover = track.album.as_ref().and_then(|a| {
                                        a.image.as_ref().and_then(|img| {
                                            img.large.clone().or_else(|| img.small.clone())
                                        })
                                    });
                                    let (release_date_val, release_year_val) =
                                        match track.album.as_ref().and_then(|a| a.released_at) {
                                            Some(ts) => {
                                                let date_str =
                                                    crate::services::library_values::date_from_unix(
                                                        ts,
                                                    );
                                                let year_str = date_str
                                                    .as_deref()
                                                    .map(|d| d.chars().take(4).collect::<String>());
                                                (date_str, year_str)
                                            }
                                            None => (None, None),
                                        };
                                    let quality_score = client.compute_quality_score(track);

                                    let sync_input = crate::services::enrichment::SyncTrackInput {
                                        origin_meta:
                                            crate::services::enrichment::OriginTrackMetadata {
                                                title: track.title.clone(),
                                                artist: Some(artist_name),
                                                album: album_title,
                                                album_artist: track.album.as_ref().and_then(|a| {
                                                    a.artist
                                                        .as_ref()
                                                        .and_then(|art| art.name.clone())
                                                }),
                                                composer: track
                                                    .composer
                                                    .as_ref()
                                                    .and_then(|c| c.name.clone()),
                                                performers: track.performers.clone().or_else(
                                                    || {
                                                        track
                                                            .performer
                                                            .as_ref()
                                                            .and_then(|p| p.name.clone())
                                                    },
                                                ),
                                                track_number: track
                                                    .track_number
                                                    .map(|tn| tn as u32),
                                                track_total: track
                                                    .album
                                                    .as_ref()
                                                    .and_then(|a| a.tracks.as_ref())
                                                    .map(|c| c.total as u32),
                                                disc_number: track.media_number.map(|dn| dn as u32),
                                                isrc: track.isrc.clone(),
                                                barcode: track
                                                    .album
                                                    .as_ref()
                                                    .and_then(|a| a.upc.clone()),
                                                label: track.album.as_ref().and_then(|a| {
                                                    a.label.as_ref().and_then(|l| l.name.clone())
                                                }),
                                                release_date: release_date_val,
                                                release_year: release_year_val,
                                                release_country: None,
                                                genre: track
                                                    .album
                                                    .as_ref()
                                                    .and_then(|a| a.genre_name()),
                                                explicit: None,
                                                source_name: "qobuz".to_string(),
                                                ..Default::default()
                                            },
                                        service_track_id: track.id.to_string(),
                                        service_name: "qobuz".to_string(),
                                        service_id: qobuz_service_id,
                                        account_id,
                                        include_appearances: prefs.include_appearances,
                                        is_favorite: false,
                                        is_purchased: false,
                                        format: Some("FLAC".to_string()),
                                        bit_depth: track.maximum_bit_depth,
                                        sample_rate: track
                                            .maximum_sampling_rate
                                            .map(|r| (r * 1000.0) as i32),
                                        quality_score: Some(quality_score),
                                        audio_quality: Some(
                                            classify_audio_tier(
                                                track.maximum_bit_depth,
                                                track
                                                    .maximum_sampling_rate
                                                    .map(|r| (r * 1000.0) as i32),
                                                None,
                                                Some("FLAC"),
                                            )
                                            .as_str()
                                            .to_string(),
                                        ),
                                        cover_art_url: album_cover,
                                        duration_ms: Some(track.duration * 1000),
                                        query_musicbrainz: false,
                                        album_is_favorite: false,
                                        album_provider_track_id: None,
                                    };

                                    track_batch
                                        .push(sync_input, (pos as i64 + 1, track.id.to_string()));
                                }
                                let t_enrich = std::time::Instant::now();
                                let (flushed, _) = track_batch
                                    .flush_with_memo(enrichment_engine, db, &mut track_memo)
                                    .await;
                                arm.enrichment_ms += t_enrich.elapsed().as_millis() as u64;
                                for entry in flushed {
                                    let (position, track_id_str) = entry.context;
                                    if let Ok(res) = entry.result {
                                        // L00 (#97): fila de playlist y
                                        // pertenencia de la colección con su
                                        // id local y el ítem del proveedor
                                        // (Qobuz no trae added_at por ítem).
                                        memberships.push(
                                            res.track_id,
                                            position,
                                            Some(track_id_str),
                                            None,
                                        );
                                        provider_track_ids.push(res.track_id);

                                        if res.is_new_global_track {
                                            arm.tracks_new_global += 1;
                                        }
                                        if res.is_new_source_for_service {
                                            arm.sources_new_for_service += 1;
                                        }
                                        if res.is_new_library_entry_for_account {
                                            arm.library_entries_new_for_account += 1;
                                        }
                                        if res.is_already_present {
                                            arm.tracks_already_present += 1;
                                        }
                                        if res.is_new_import {
                                            arm.imported_tracks_total += 1;
                                        } else {
                                            arm.skipped_tracks_total += 1;
                                        }
                                        arm.availability_checked += 1;
                                        arm.record_metadata(res.completeness);
                                    }
                                }
                                // S198: advance by the REAL page length; stop at
                                // total or on a page that cannot continue.
                                // FIX 2026-08-25: este match estaba DENTRO del bucle
                                // `for` de pistas — tras la pista #1 next_offset
                                // devolvía None (0+len >= total) y el break salía del
                                // for sin que track_offset avanzara jamás: el loop
                                // externo re-descargaba la página 0 infinitamente
                                // (solo la pista 1 se vinculaba y el sync quedaba
                                // "trabado en la primera playlist"). Vive a nivel de
                                // página, como en los brazos spotify/deezer.
                                match crate::services::import_pagination::next_offset(
                                    track_offset,
                                    tracks_container.items.len() as i32,
                                    qobuz_page_limit,
                                    Some(playlist_provider_total),
                                ) {
                                    Some(next) => track_offset = next,
                                    None => break,
                                }
                            }
                            let t_pl_tracks = std::time::Instant::now();
                            if let Err(e) = memberships.flush(db).await {
                                // Un lote perdido es un hueco de la corrida
                                // (decisión 17), no un éxito mudo.
                                tracing::warn!(
                                    "Qobuz playlist '{}': membership batch write failed: {}",
                                    pl.name,
                                    e
                                );
                                arm.errors.push(format!(
                                    "Qobuz playlist '{}' memberships not written: {}",
                                    pl.name, e
                                ));
                            }
                            arm.persistence_ms += t_pl_tracks.elapsed().as_millis() as u64;
                            // TASK-79: Recompact positions sequentially 1..N and reconcile track_count
                            let _ =
                                crate::commands::playlists::recompact_playlist_positions(db, p_id)
                                    .await;
                            // #398/#403: aplica el modo de conflicto, cierra la
                            // expansión de Qobuz y repara la canónica.
                            crate::services::playlist_canonical::finish_playlist_import(
                                db,
                                p_id,
                                expansion_failed,
                                account_id,
                                &pl_id_str,
                                &provider_track_ids,
                                &local_tracks_before_sync,
                            )
                            .await;
                        }
                    }
                    offset += limit;
                    if page.playlists.items.len() < limit as usize {
                        break;
                    }
                }
                Err(e) => {
                    if is_qobuz_auth_error(&e) {
                        tracing::warn!("[perform_sync_service/qobuz] 401 on playlists — marking credentials invalid");
                        // A03-ter (#342): puerta única reactivo (decisión 14).
                        sync_reactive_credential_rejection(
                            db,
                            "qobuz",
                            account_id,
                            401,
                            "HTTP 401: User authentication required",
                        )
                        .await;
                        let err_msg = format!("RequiresAuth: Qobuz session rejected (401) while fetching playlists: {}", e);
                        emit(SyncProgressEvent::requires_auth(
                            &service_normalized,
                            Some(account_id),
                            &err_msg,
                        ));
                        return Err(err_msg);
                    }
                    arm.errors.push(format!("Qobuz playlists error: {}", e));
                    break;
                }
            }
        }
    }

    // Phase 5: Favorite Artists
    if prefs.favorite_artists {
        arm.enter_phase(None);
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "importing_favorite_artists",
            0,
            None,
            "Importing favorite artists...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));

        let mut offset = 0;
        let limit = 50;
        loop {
            let t_api = std::time::Instant::now();
            match qobuz_sync_with_retry(|| client.get_favorite_artists(offset, limit)).await {
                Ok(page) => {
                    arm.api_fetch_ms += t_api.elapsed().as_millis() as u64;
                    if page.artists.items.is_empty() {
                        break;
                    }
                    let t_pers = std::time::Instant::now();
                    let _ = crate::sync::batch::run_chunked_immediate_tx(
                        db,
                        "qobuz_favorite_artists",
                        crate::sync::batch::ENRICHMENT_CHUNK_SIZE,
                        &(),
                        &page.artists.items,
                        |conn, _, _idx, art| {
                            Box::pin(async move {
                                if let Some(ref name) = art.name {
                                    if let Ok(aid) =
                                        crate::services::catalog_upsert::get_or_create_artist_conn(
                                            conn,
                                            name,
                                            crate::services::catalog_upsert::ArtistUpsertOptions::QOBUZ,
                                        )
                                        .await
                                    {
                                        let qobuz_artist_id = art.id.as_ref().map(|id| id.to_string());
                                        let _ = crate::db::write_or_log(
                                            "perform_sync_service_with_emitter_inner",
                                            sqlx::query(
                                                "UPDATE artists SET is_favorite = 1, favorite_at = COALESCE(favorite_at, CURRENT_TIMESTAMP), qobuz_id = COALESCE(qobuz_id, ?) WHERE id = ?",
                                            )
                                            .bind(qobuz_artist_id.as_deref())
                                            .bind(aid)
                                            .execute(&mut *conn),
                                        )
                                        .await;
                                        // L00 (#97): pertenencia de la colección
                                        // artista para las pistas ya conocidas del
                                        // artista, con el ítem del proveedor.
                                        let _ = crate::db::write_or_log(
                                            "perform_sync_service_with_emitter_inner",
                                            crate::services::library_membership::record_artist_memberships_conn(
                                                conn,
                                                account_id,
                                                aid,
                                                qobuz_artist_id.as_deref(),
                                            ),
                                        )
                                        .await;
                                        // #887: artista seguido de esta cuenta, para la migración.
                                        let _ = crate::db::write_or_log(
                                            "perform_sync_service_with_emitter_inner",
                                            crate::services::favorite_collections::record_favorite_artist_conn(
                                                conn,
                                                account_id,
                                                qobuz_service_id,
                                                qobuz_artist_id.as_deref().unwrap_or_default(),
                                                name,
                                            ),
                                        )
                                        .await;
                                    }
                                }
                                Ok(())
                            })
                        },
                    )
                    .await;
                    arm.persistence_ms += t_pers.elapsed().as_millis() as u64;
                    for _ in &page.artists.items {
                        arm.favorite_artists_total += 1;
                        emit(SyncProgressEvent::running(
                            &service_normalized,
                            Some(account_id),
                            "importing_favorite_artists",
                            arm.favorite_artists_total,
                            None,
                            format!(
                                "Importing favorite artists ({})",
                                arm.favorite_artists_total
                            ),
                            arm.imported_tracks_total,
                            arm.favorite_tracks_total,
                        ));
                    }
                    offset += limit;
                    if page.artists.items.len() < limit as usize {
                        break;
                    }
                }
                Err(e) => {
                    if is_qobuz_auth_error(&e) {
                        tracing::warn!("[perform_sync_service/qobuz] 401 on favorite artists — marking credentials invalid");
                        // A03-ter (#342): puerta única reactivo (decisión 14).
                        sync_reactive_credential_rejection(
                            db,
                            "qobuz",
                            account_id,
                            401,
                            "HTTP 401: User authentication required",
                        )
                        .await;
                        let err_msg = format!("RequiresAuth: Qobuz session rejected (401) while fetching favorite artists: {}", e);
                        emit(SyncProgressEvent::requires_auth(
                            &service_normalized,
                            Some(account_id),
                            &err_msg,
                        ));
                        return Err(err_msg);
                    }
                    arm.errors
                        .push(format!("Qobuz favorite artists error: {}", e));
                    break;
                }
            }
        }
    }

    // Phase 6: History (if requested in preferences)
    if prefs.library_history {
        arm.enter_phase(None);
        emit(SyncProgressEvent::running(
            &service_normalized,
            Some(account_id),
            "importing_history",
            0,
            None,
            "Importing library history...",
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
    }
    Ok(())
}

/// Sync body. `journal` is `Some` whenever a recovery-journal entry is open for
/// this sync; milestones are reported through it as the sync advances.
pub(crate) async fn perform_sync_service_with_emitter_inner<E: SyncProgressEmitter>(
    db: &sqlx::SqlitePool,
    service_name: &str,
    account_id_opt: Option<i64>,
    preferences_opt: Option<ImportPreferences>,
    emitter: Option<&E>,
    journal: Option<&crate::services::operation_recovery::JournaledOperation>,
) -> Result<ServiceSyncResult, String> {
    let service_normalized = service_name.to_lowercase();

    // S195-fix: lock de escritor POR servicio+cuenta (flock multi-proceso).
    // Permite sincronizar servicios distintos en paralelo; bloquea solo el
    // mismo servicio+cuenta duplicado (doble clic u otra instancia de la app).
    //
    // La cuenta se resuelve ANTES de tomar el lock (no `account_id_opt.unwrap_or(0)`):
    // con None —el contrato de todos los llamadores legacy: App.vue handleSyncAll,
    // CommandPalette, bandeja, import_qobuz_library/purchases y el wrapper
    // perform_sync_service— la clave debe ser la de la cuenta activa REAL, para
    // que un sync-all y un sync por cuenta de esa misma cuenta no corran en
    // paralelo. Ver `resolve_effective_account_id` para el TOCTOU documentado.
    let effective_account =
        resolve_effective_account_id(db, &service_normalized, account_id_opt).await?;

    // #85 ciclo de vida (ADR-0007 decisión 3): una cuenta desactivada o
    // archivada no sincroniza. Gate explícito sobre la cuenta pedida (el camino
    // legacy ya la excluye vía `is_active = 0` que aplica
    // perform_set_account_state) para que el sync por cuenta concreta falle con
    // un motivo legible y no con un "not connected" ambiguo.
    if account_id_opt.is_some() {
        crate::commands::accounts::ensure_account_can_sync(db, effective_account).await?;
    }

    let _sync_writer_guard =
        crate::db::SyncWriterLock::acquire(db, &service_normalized, effective_account)
            .await
            .map_err(|error| {
                if error.starts_with("Ya existe una sincronización de ") {
                    "SyncWriterBusy: another sync is writing this account; retry after it finishes"
                        .to_string()
                } else {
                    error
                }
            })?;

    let emit = |event: SyncProgressEvent| {
        if let Some(e) = emitter {
            e.emit_sync_progress(&event);
        }
    };

    // 0. Emit started event immediately
    emit(SyncProgressEvent {
        service: service_normalized.clone(),
        account_id: account_id_opt,
        operation: "sync".to_string(),
        phase: "authenticating".to_string(),
        current: 0,
        total: None,
        message: format!("Authenticating {} connection...", service_name),
        imported_tracks_total: 0,
        favorite_tracks_total: 0,
        terminal: false,
        status: "running".to_string(),
    });

    // 1. Verify real auth status before attempting any sync
    let auth_status =
        match perform_get_service_auth_status(db, &service_normalized, account_id_opt).await {
            Ok(s) => s,
            Err(e) => {
                let err_msg = format!(
                    "RequiresAuth: Authentication check failed for {}: {}",
                    service_name, e
                );
                emit(SyncProgressEvent::requires_auth(
                    &service_normalized,
                    account_id_opt,
                    &err_msg,
                ));
                return Err(err_msg);
            }
        };

    if auth_status.status != "connected_valid" {
        let raw_err = auth_status
            .error_message
            .unwrap_or_else(|| "Missing valid authentication".to_string());
        let err_msg = if service_normalized == "qobuz" {
            format!(
                "RequiresAuth: Qobuz user authentication required ({})",
                raw_err
            )
        } else {
            format!(
                "RequiresAuth: {} account authentication required ({})",
                service_name, raw_err
            )
        };
        emit(SyncProgressEvent::requires_auth(
            &service_normalized,
            auth_status.account_id.or(account_id_opt),
            &err_msg,
        ));
        return Err(err_msg);
    }

    let account_id = match auth_status.account_id {
        Some(id) => id,
        None => {
            let err_msg = format!(
                "RequiresAuth: No active account ID found for {}",
                service_name
            );
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                None,
                &err_msg,
            ));
            return Err(err_msg);
        }
    };

    // S168: Acquire AccountSync lock to prevent concurrent overlapping syncs on same account
    let _account_sync_guard = match crate::services::get_global_concurrency_manager()
        .acquire(
            syncify_core_domain::LockScope::AccountSync(account_id),
            Some(&format!("sync-{}-{}", service_normalized, account_id)),
            None,
        )
        .await
    {
        Ok(g) => g,
        Err(e) => {
            let err_msg = format!("Concurrency lock error: {}", e);
            emit(SyncProgressEvent::failed(
                &service_normalized,
                Some(account_id),
                "authenticating",
                &err_msg,
                0,
                0,
            ));
            return Err(err_msg);
        }
    };

    // 2. Load decrypted credentials
    let creds_json_row: Option<(String,)> =
        sqlx::query_as("SELECT credentials_json FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_optional(db)
            .await
            .map_err(|e| {
                let err_msg = format!(
                    "Database error loading credentials for account {}: {}",
                    account_id, e
                );
                emit(SyncProgressEvent::failed(
                    &service_normalized,
                    Some(account_id),
                    "authenticating",
                    &err_msg,
                    0,
                    0,
                ));
                err_msg
            })?;

    let ciphertext = match creds_json_row {
        Some((c,)) if !c.trim().is_empty() => c,
        _ => {
            let err_msg = format!(
                "RequiresAuth: Credentials missing for account {}",
                account_id
            );
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                Some(account_id),
                &err_msg,
            ));
            return Err(err_msg);
        }
    };

    let decrypted = match crate::crypto::decrypt(&ciphertext) {
        Ok(d) => d,
        Err(e) => {
            let err_msg = format!("RequiresAuth: Failed to decrypt account credentials: {}", e);
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                Some(account_id),
                &err_msg,
            ));
            return Err(err_msg);
        }
    };

    let creds: serde_json::Value = match serde_json::from_str(&decrypted) {
        Ok(c) => c,
        Err(e) => {
            let err_msg = format!("RequiresAuth: Malformed credentials JSON: {}", e);
            emit(SyncProgressEvent::requires_auth(
                &service_normalized,
                Some(account_id),
                &err_msg,
            ));
            return Err(err_msg);
        }
    };

    // 3. Resolve import preferences (persisted or passed explicitly)
    let prefs = match preferences_opt {
        Some(p) => p,
        None => match async {
            let mut p = perform_get_service_import_preferences(db, &service_normalized).await?;
            crate::sync::profile::apply_account_collections(db, account_id, &mut p).await?;
            Ok::<_, String>(p)
        }
        .await
        {
            Ok(p) => p,
            Err(e) => {
                let err_msg = format!("Failed to get preferences for {}: {}", service_name, e);
                emit(SyncProgressEvent::failed(
                    &service_normalized,
                    Some(account_id),
                    "authenticating",
                    &err_msg,
                    0,
                    0,
                ));
                return Err(err_msg);
            }
        },
    };

    let enrichment_engine = crate::services::enrichment::EnrichmentEngine::with_db(db.clone());
    let sync_start = std::time::Instant::now();
    let availability_check_ms: u64 = 0;

    // Acumulador único del orquestador: los brazos lo mutan in situ y el
    // resto de la función (mensajes, journal, timings y resultado) lo lee.
    // Sin snapshot por brazo ni volcado campo a campo.
    let mut arm = SyncOutcome::default();

    // A previous completed snapshot cannot certify an in-flight refresh. Keep
    // its reported figure for context, but mark it partial until re-observed.
    // #78: only the collections this run sweeps; a scoped run (favorites
    // only, one playlist) leaves the other snapshots as they were.
    let swept_collections = prefs.swept_count_collections();
    for collection in &swept_collections {
        sqlx::query("UPDATE account_import_counts SET completeness = 'partial', scanned_at = CURRENT_TIMESTAMP WHERE account_id = ? AND collection = ?")
            .bind(account_id)
            .bind(collection)
            .execute(db)
            .await
            .map_err(|e| format!("Import count persistence error: {e}"))?;
    }

    // 4. Dispatch sync by service
    // BD-9: auth resolved and preferences loaded — the sync is about to pull the
    // remote library. Recorded so a crash during the (long) fetch is attributable
    // to this run instead of looking like "no sync ever started".
    if let Some(j) = journal {
        j.checkpoint(
            syncify_core_domain::OperationPhase::Transfer,
            None,
            Some(&format!(
                "authenticated; fetching remote library for account {}",
                account_id
            )),
        )
        .await;
    }

    match service_normalized.as_str() {
        "qobuz" => {
            sync_qobuz_arm(
                db,
                &service_normalized,
                account_id,
                &creds,
                &prefs,
                emitter,
                &enrichment_engine,
                &mut arm,
            )
            .await?;
        }
        "tidal" => {
            sync_tidal_arm(
                db,
                &service_normalized,
                account_id,
                &creds,
                &prefs,
                emitter,
                &enrichment_engine,
                &mut arm,
            )
            .await?;
        }
        "spotify" => {
            sync_spotify_arm(
                db,
                &service_normalized,
                account_id,
                &creds,
                &prefs,
                emitter,
                &enrichment_engine,
                &mut arm,
            )
            .await?;
        }
        "deezer" => {
            sync_deezer_arm(
                db,
                &service_normalized,
                account_id,
                &creds,
                &prefs,
                emitter,
                &enrichment_engine,
                &mut arm,
            )
            .await?;
        }
        "apple_music" => {
            // F3-2/#68: brazo propio del motor unificado. Comparte núcleo con
            // el comando legacy, pero corre con la cuenta elegida (`creds` ya
            // descifradas por el orquestador) y las colecciones activadas.
            // Requiere ambos tokens en credenciales; el storefront sale de las
            // mismas credenciales.
            match run_apple_music_library_import_for_account(
                db,
                account_id,
                &creds,
                &prefs,
                |progress| {
                    emit(SyncProgressEvent::running(
                        &service_normalized,
                        Some(account_id),
                        progress.phase.as_str(),
                        progress.current,
                        progress.total,
                        &progress.message,
                        progress.imported,
                        progress.processed_total,
                    ));
                },
            )
            .await
            {
                Ok(summary) => {
                    arm.imported_tracks_total += summary.imported.max(0) as u64;
                    arm.skipped_tracks_total += summary.skipped.max(0) as u64;
                    arm.tracks_processed += (summary.imported + summary.skipped).max(0) as u64;
                    arm.favorite_tracks_total += summary.songs_seen.max(0) as u64;
                    arm.favorite_albums_total += summary.albums_imported.max(0) as u64;
                    arm.playlists_total += summary.playlists_imported.max(0) as u64;
                    arm.reported_favorites = summary.reported_favorites;
                    arm.reported_albums = summary.reported_albums;
                    arm.reported_playlists = summary.reported_playlists;
                    // Un hueco de colección (álbumes o playlists que no
                    // entraron) es parcial, no un aviso verde.
                    arm.errors.extend(summary.warnings);
                }
                Err(am_err) => {
                    arm.errors.push(format!("Apple Music library: {}", am_err));
                }
            }
        }
        "soundcloud" => {
            sync_soundcloud_arm(
                db,
                &service_normalized,
                account_id,
                &creds,
                &prefs,
                emitter,
                &mut arm,
            )
            .await?;
        }
        _ => {
            let err_msg = format!("Unsupported service for sync: {}", service_name);
            emit(SyncProgressEvent::failed(
                &service_normalized,
                Some(account_id),
                "authenticating",
                &err_msg,
                0,
                0,
            ));
            return Err(err_msg);
        }
    }

    // 5. Update last_synced timestamps in Phase: persisting
    emit(SyncProgressEvent::running(
        &service_normalized,
        Some(account_id),
        "persisting",
        arm.imported_tracks_total,
        Some(arm.imported_tracks_total),
        "Persisting sync metadata and updating timestamps...",
        arm.imported_tracks_total,
        arm.favorite_tracks_total,
    ));

    // BD-9: every track/album/playlist is already in the catalog; what remains is
    // the bookkeeping write. `persisting` is scanned at startup so a crash here is
    // reported as an interrupted sync rather than an unknown one.
    if let Some(j) = journal {
        j.checkpoint_persisting(Some(&format!(
            "imported_tracks={} albums={} playlists={}",
            arm.imported_tracks_total,
            arm.favorite_albums_total + arm.purchases_total,
            arm.playlists_total
        )))
        .await;
    }

    // Check partial failure: If albums were received/requested for sync but 0 tracks were found/persisted/existing due to arm.errors or empty expansions
    if arm.album_expansion_metrics.albums_received > 0
        && arm.album_expansion_metrics.tracks_persisted_new == 0
        && arm.album_expansion_metrics.tracks_existing == 0
    {
        let err_detail = arm
            .album_expansion_metrics
            .first_error_code
            .as_deref()
            .unwrap_or("Albums contained 0 tracks or expansion failed");
        let partial_msg = format!(
            "Qobuz album expansion failed: received {} albums, but 0 tracks imported ({})",
            arm.album_expansion_metrics.albums_received, err_detail
        );
        if !arm.errors.contains(&partial_msg) {
            arm.enter_phase(Some("albums"));
            arm.errors.push(partial_msg);
        }
    }

    // A sync error (including a failed page or entity expansion) never certifies
    // a complete collection. NULL means no provider total was observed this run.
    // Skipped items with imports on the board are a partial collection, not a
    // hard error: the account card must not claim nothing was imported.
    // #79: `verdict` es el de la corrida (`sync_outcome`). #889: el snapshot de
    // cada colección usa la misma clasificación sobre sus propios huecos.
    let verdict = arm.verdict();

    // #654: una corrida fallida (nada importado) no consta como sincronizada.
    if verdict != crate::sync::outcome::RunVerdict::Failed {
        let t_pers = std::time::Instant::now();
        let _ = crate::db::write_or_log(
            "perform_sync_service_with_emitter_inner",
            sqlx::query("UPDATE accounts SET last_synced = CURRENT_TIMESTAMP WHERE id = ?")
                .bind(account_id)
                .execute(db),
        )
        .await;

        let _ = crate::db::write_or_log("perform_sync_service_with_emitter_inner", sqlx::query(
            "UPDATE service_sync_settings SET last_synced = CURRENT_TIMESTAMP WHERE service_name = ?",
        )
        .bind(&service_normalized)
        .execute(db)).await;
        arm.persistence_ms += t_pers.elapsed().as_millis() as u64;
    }
    for (collection, total, imported) in [
        (
            "favorites",
            arm.reported_favorites,
            arm.favorite_tracks_total,
        ),
        ("albums", arm.reported_albums, arm.favorite_albums_total),
        ("playlists", arm.reported_playlists, arm.playlists_total),
    ] {
        if total.is_some() && swept_collections.contains(&collection) {
            let state = arm.collection_state(collection, imported);
            record_account_import_count(db, account_id, collection, total, imported as i64, state)
                .await?;
        }
    }

    let sync_outcome = verdict.sync_outcome().to_string();

    // Per-item skips are arm.warnings, not a dead connection: if anything was
    // imported, the sync ran end-to-end and must be presented as a completed
    // sync with skipped items. Only a run that imported nothing is a hard
    // failure (the UI reserves its connection-error message for that case).
    let success = sync_outcome != "failed";

    let message = if sync_outcome == "success" {
        format!(
            "Sync completed for {}: {} tracks new global, {} sources new, {} library entries new ({} already present, {} favorites, {} albums, {} playlists)",
            service_name,
            arm.tracks_new_global,
            arm.sources_new_for_service,
            arm.library_entries_new_for_account,
            arm.tracks_already_present,
            arm.favorite_tracks_total,
            arm.favorite_albums_total,
            arm.playlists_total
        )
    } else if sync_outcome == "success_with_warnings" {
        format!(
            "Sync completed with warnings for {}: {} favorites, {} albums ({} unavailable from provider), {} playlists",
            service_name,
            arm.favorite_tracks_total,
            arm.favorite_albums_total,
            arm.albums_unavailable,
            arm.playlists_total
        )
    } else if sync_outcome == "partial_failure" {
        format!(
            "Sync completed for {} with {} skipped item(s) ({} expansion failures): {} favorites, {} albums, {} playlists",
            service_name,
            arm.errors.len(),
            arm.tracks_expansion_failed,
            arm.favorite_tracks_total,
            arm.favorite_albums_total,
            arm.playlists_total
        )
    } else {
        format!(
            "Sync failed for {}: {} item(s) could not be imported",
            service_name,
            arm.errors.len()
        )
    };

    // Diagnostics: thousands of per-item strings are never logged one by one.
    // Group them into stable reasons so the next run's log identifies the
    // causes (duplicate editions, identity collisions, DB arm.errors) without
    // dumping the full error list.
    // Cierre observable: la línea se emite siempre. Antes solo aparecía con
    // errores, así que un servicio con cero se leía como un servicio colgado.
    if arm.errors.is_empty() {
        tracing::info!(
            service = %service_normalized,
            arm.tracks_expansion_failed,
            "[sync] 0 item error(s) for {} — servicio completo",
            service_normalized
        );
    } else {
        let kinds = sync_error_kinds(&arm.errors);
        tracing::warn!(
            service = %service_normalized,
            error_count = arm.errors.len(),
            arm.tracks_expansion_failed,
            "[sync] {} item error(s) for {} — top reasons: {}",
            arm.errors.len(),
            service_normalized,
            format_sync_error_kinds(&kinds, 8)
        );
        for sample in arm.errors.iter().take(3) {
            tracing::warn!(
                "[sync/{}] item error sample: {}",
                service_normalized,
                sample
            );
        }
    }

    // ED-02a: cuántas identidades se adoptaron del ledger en esta pasada. Se
    // informa en una línea por servicio, no una por ítem.
    // ED-04: qué añade el álbum de llegada, para decidir la política con datos.
    let rechazos_ed04 = crate::services::enrichment::rechazos_ed04_tomar();
    if rechazos_ed04.iter().any(|n| *n > 0) {
        tracing::info!(
            service = %service_normalized,
            mismo_texto = rechazos_ed04[0],
            subtitulo = rechazos_ed04[1],
            conjunto = rechazos_ed04[2],
            empaquetado = rechazos_ed04[3],
            distinto = rechazos_ed04[4],
            "[ED-04] rechazos en {}: mismo_texto={} subtitulo={} conjunto={} empaquetado={} distinto={}",
            service_normalized,
            rechazos_ed04[0],
            rechazos_ed04[1],
            rechazos_ed04[2],
            rechazos_ed04[3],
            rechazos_ed04[4]
        );
    }

    let adoptados_del_ledger = crate::services::enrichment::adoptados_del_ledger_tomar();
    if adoptados_del_ledger > 0 {
        tracing::info!(
            service = %service_normalized,
            adoptados = adoptados_del_ledger,
            "[ED-02] adoptados del ledger: {} en {}",
            adoptados_del_ledger,
            service_normalized
        );
    }

    // Las smart playlists dependen de lo que se acaba de importar: se recalculan
    // antes del evento de cierre para que la UI que recarga con él las lea al día.
    crate::commands::playlists::refresh_all_smart_playlists(db).await;

    if success {
        emit(SyncProgressEvent::completed(
            &service_normalized,
            Some(account_id),
            &message,
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
            Some(arm.imported_tracks_total),
        ));
    } else {
        tracing::warn!(
            "Sync failed for {} with {} item errors",
            service_name,
            arm.errors.len()
        );
        emit(SyncProgressEvent::failed(
            &service_normalized,
            Some(account_id),
            "completed",
            format!(
                "Sync completed with {} errors: {}",
                arm.errors.len(),
                summarize_sync_errors(&arm.errors, 5)
            ),
            arm.imported_tracks_total,
            arm.favorite_tracks_total,
        ));
    }

    let albums_total = arm.favorite_albums_total + arm.purchases_total;
    let availability_unknown: u64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM track_sources WHERE availability_status = 'unknown_unchecked'",
    )
    .fetch_one(db)
    .await
    .unwrap_or(0) as u64;

    let phase_timings = SyncPhaseTimings {
        api_fetch_ms: arm.api_fetch_ms,
        entity_expansion_ms: arm.entity_expansion_ms,
        enrichment_ms: arm.enrichment_ms,
        persistence_ms: arm.persistence_ms,
        availability_check_ms,
        total_elapsed_ms: sync_start.elapsed().as_millis() as u64,
    };

    tracing::info!(
        "[Sync Timing/{}] Finished in {}ms (API fetch: {}ms, Expansion: {}ms, Enrichment: {}ms, DB Persist: {}ms, Availability: {}ms)",
        service_normalized,
        phase_timings.total_elapsed_ms,
        phase_timings.api_fetch_ms,
        phase_timings.entity_expansion_ms,
        phase_timings.enrichment_ms,
        phase_timings.persistence_ms,
        phase_timings.availability_check_ms
    );

    Ok(ServiceSyncResult {
        service: service_name.to_string(),
        account_id: Some(account_id),
        success,
        message,
        imported_tracks_total: arm.imported_tracks_total,
        favorite_tracks_total: arm.favorite_tracks_total,
        favorite_albums_total: arm.favorite_albums_total,
        favorite_artists_total: arm.favorite_artists_total,
        playlists_total: arm.playlists_total,
        purchases_total: arm.purchases_total,
        skipped_tracks_total: arm.skipped_tracks_total,
        albums_total,
        metadata_enriched: arm.metadata_enriched,
        metadata_partial: arm.metadata_partial,
        availability_unknown,
        availability_checked: arm.availability_checked,
        phase_timings: Some(phase_timings),
        album_expansion_metrics: if arm.album_expansion_metrics.albums_received > 0 {
            Some(arm.album_expansion_metrics)
        } else {
            None
        },
        tracks_processed: arm.tracks_processed,
        tracks_changed_unique: arm.tracks_changed_unique,
        tracks_new_global: arm.tracks_new_global,
        sources_new_for_service: arm.sources_new_for_service,
        library_entries_new_for_account: arm.library_entries_new_for_account,
        tracks_already_present: arm.tracks_already_present,
        favorites_seen: arm.favorites_seen,
        albums_seen: arm.albums_seen,
        playlists_seen: arm.playlists_seen,
        tracks_expanded: arm.tracks_expanded,
        tracks_expansion_failed: arm.tracks_expansion_failed,
        albums_unavailable: arm.albums_unavailable,
        tracks_unavailable: arm.tracks_unavailable,
        tracks_expansion_deferred: arm.tracks_expansion_deferred,
        sync_outcome: Some(sync_outcome),
        warnings: arm.warnings,
        errors: arm.errors,
        ..Default::default()
    })
}

/// Unified sync command for any service with real auth checks & granular preferences
#[tauri::command]
pub async fn sync_service(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    service: String,
    account_id: Option<i64>,
    preferences: Option<ImportPreferences>,
) -> Result<ServiceSyncResult, String> {
    // #463: la petición manual pide turno a la cola por servicio del scheduler;
    // si el servicio ya sincroniza, se anuncia `queued` y espera detrás.
    crate::sync_scheduler::request_manual_turn(
        &service,
        account_id,
        Some(&app),
        perform_sync_service_with_emitter(&state.db, &service, account_id, preferences, Some(&app)),
    )
    .await
}

#[cfg(test)]
mod service_tests {
    use super::*;
    use sqlx::sqlite::SqlitePoolOptions;

    #[test]
    fn el_hueco_de_una_fase_no_degrada_las_demas_colecciones() {
        let mut arm = SyncOutcome::default();
        arm.enter_phase(Some("favorites"));
        arm.enter_phase(Some("albums"));
        arm.errors.push("página de álbumes".into());
        arm.enter_phase(Some("playlists"));
        arm.enter_phase(None);
        arm.errors.push("página de artistas".into());

        assert_eq!(arm.collection_state("favorites", 10), "complete");
        assert_eq!(arm.collection_state("albums", 4), "partial");
        assert_eq!(arm.collection_state("albums", 0), "error");
        assert_eq!(arm.collection_state("playlists", 139), "complete");

        // Volver a una colección (Spotify 3b, expansión de Qobuz) suma a la suya.
        arm.enter_phase(Some("playlists"));
        arm.errors.push("otra página".into());
        assert_eq!(arm.collection_state("playlists", 139), "partial");

        arm.favorites_walk_short = true;
        assert_eq!(arm.collection_state("favorites", 10), "partial");
    }

    #[test]
    fn un_hueco_sin_fase_impide_certificar_cualquier_coleccion() {
        let mut arm = SyncOutcome::default();
        arm.errors.push("Apple Music library: corte".into());
        arm.enter_phase(Some("favorites"));
        assert_eq!(arm.collection_state("favorites", 10), "partial");
        assert_eq!(arm.collection_state("albums", 0), "error");
    }

    #[tokio::test]
    async fn account_count_snapshots_preserve_overlap_remote_total_and_partial_error() {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("PRAGMA foreign_keys = ON")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE accounts (id INTEGER PRIMARY KEY)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO accounts (id) VALUES (1), (2)")
            .execute(&db)
            .await
            .unwrap();
        for statement in include_str!("../../migrations/0099_account_import_counts.sql").split(';')
        {
            if !statement.trim().is_empty() {
                sqlx::query(statement).execute(&db).await.unwrap();
            }
        }
        // Both accounts can contain the same unique track; the provider totals
        // count occurrences per account, and are not inferred from local rows.
        record_account_import_count(&db, 1, "favorites", Some(12001), 2, "complete")
            .await
            .unwrap();
        record_account_import_count(&db, 2, "favorites", Some(5), 1, "partial")
            .await
            .unwrap();
        record_account_import_count(&db, 2, "albums", Some(9), 3, "error")
            .await
            .unwrap();
        let rows: Vec<(i64, String, Option<i64>, i64, String)> = sqlx::query_as(
            "SELECT account_id, collection, reported_total, imported_total, completeness FROM account_import_counts ORDER BY account_id, collection"
        ).fetch_all(&db).await.unwrap();
        assert_eq!(
            rows,
            vec![
                (1, "favorites".into(), Some(12001), 2, "complete".into()),
                (2, "albums".into(), Some(9), 3, "error".into()),
                (2, "favorites".into(), Some(5), 1, "partial".into()),
            ]
        );
        record_account_import_count(&db, 2, "favorites", None, 1, "error")
            .await
            .unwrap();
        let status: (Option<i64>, String) = sqlx::query_as("SELECT reported_total, completeness FROM account_import_counts WHERE account_id = 2 AND collection = 'favorites'").fetch_one(&db).await.unwrap();
        assert_eq!(status, (None, "error".into()));
        assert!(
            record_account_import_count(&db, 1, "other", Some(1), 0, "complete")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn tidal_preimport_writer_contention_and_restart_without_provider() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("synthetic.sqlite");
        let url = format!("sqlite://{}?mode=rwc", path.display());
        let db = sqlx::SqlitePool::connect(&url).await.unwrap();
        let first = crate::db::SyncWriterLock::acquire(&db, "tidal", 7)
            .await
            .unwrap();
        assert!(first.is_some());
        let concurrent = crate::db::SyncWriterLock::acquire(&db, "tidal", 7).await;
        assert!(
            concurrent.is_err(),
            "same account must not enter preimport concurrently"
        );
        // A download has no sync writer lock: a different account/scope proceeds.
        let different_account = crate::db::SyncWriterLock::acquire(&db, "tidal", 8)
            .await
            .unwrap();
        assert!(different_account.is_some());
        drop(different_account);
        drop(first);
        drop(db);
        let restarted = sqlx::SqlitePool::connect(&url).await.unwrap();
        assert!(crate::db::SyncWriterLock::acquire(&restarted, "tidal", 7)
            .await
            .unwrap()
            .is_some());
    }

    /// Create an in-memory test database with schema
    async fn setup_test_db() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("Failed to create test database");

        // Create minimal schema for testing
        sqlx::query(
            r#"
            CREATE TABLE services (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                supports_download INTEGER DEFAULT 0,
                max_quality TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP
            )
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to create services table");

        sqlx::query(
            r#"
            CREATE TABLE accounts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
                display_name TEXT,
                email TEXT,
                is_active INTEGER DEFAULT 1,
                credentials_json TEXT,
                last_synced TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                UNIQUE(service_id, email)
            )
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to create accounts table");

        // Seed services
        sqlx::query(
            r#"
            INSERT INTO services (name, supports_download, max_quality) VALUES
                ('spotify', 0, 'lossy'),
                ('qobuz', 1, 'hires'),
                ('tidal', 1, 'hires')
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to seed services");

        // Create service_preferences table for testing
        sqlx::query(
            r#"
            CREATE TABLE service_preferences (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                service_name TEXT NOT NULL UNIQUE,
                priority INTEGER NOT NULL DEFAULT 1,
                auto_import_enabled INTEGER NOT NULL DEFAULT 1,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP
            )
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to create service_preferences table");

        // Seed service preferences
        sqlx::query(
            r#"
            INSERT INTO service_preferences (service_name, priority, auto_import_enabled) VALUES
                ('spotify', 1, 1),
                ('qobuz', 2, 1),
                ('tidal', 3, 1),
                ('deezer', 4, 0),
                ('soundcloud', 5, 0)
        "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to seed service_preferences");

        pool
    }

    #[test]
    fn test_spotify_scope_forbidden_error_requires_both_markers() {
        // 403 + scope text → IS a scope issue: both markers are present.
        assert!(is_spotify_scope_forbidden_error(
            "Spotify API error (403 Forbidden): Insufficient client scope - {}"
        ));
        // 403 but different reason (e.g. subscription/region) → NOT a scope issue.
        assert!(!is_spotify_scope_forbidden_error(
            "Spotify API error (403 Forbidden): Forbidden - {}"
        ));
        // Scope text but not a 403 → NOT a scope issue.
        assert!(!is_spotify_scope_forbidden_error(
            "Spotify API error (400 Bad Request): Insufficient client scope - {}"
        ));
        // Las cifras dentro de un id no son un status HTTP.
        assert!(!is_spotify_scope_forbidden_error(
            "Spotify API error (400 Bad Request): Insufficient client scope - playlist 142403376"
        ));
        // Plain transport failure → NOT a scope issue.
        assert!(!is_spotify_scope_forbidden_error(
            "Request failed: connection reset"
        ));
    }

    #[tokio::test]
    async fn test_upsert_playlist_and_source_dedup_and_source_registration() {
        let pool = setup_test_db().await;

        sqlx::query(
            r#"
            CREATE TABLE IF NOT EXISTS playlists (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                service_playlist_id TEXT,
                name TEXT NOT NULL,
                description TEXT,
                is_public INTEGER DEFAULT 0,
                track_count INTEGER DEFAULT 0,
                last_synced TEXT,
                local_uuid TEXT,
                deleted_at TEXT,
                created_at TEXT DEFAULT CURRENT_TIMESTAMP,
                owner_name TEXT,
                owner_id TEXT,
                is_collaborative INTEGER DEFAULT 0,
                image_url TEXT,
                updated_at TEXT DEFAULT CURRENT_TIMESTAMP,
                conflict_mode TEXT NOT NULL DEFAULT 'gana_proveedor'
            );
            CREATE UNIQUE INDEX IF NOT EXISTS idx_playlists_unique
            ON playlists(account_id, service_playlist_id);

            CREATE TABLE IF NOT EXISTS playlist_sources (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
                account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                service_id INTEGER NOT NULL REFERENCES services(id) ON DELETE CASCADE,
                service_playlist_id TEXT NOT NULL,
                synced_at TEXT DEFAULT CURRENT_TIMESTAMP,
                snapshot_id TEXT,
                provider_name TEXT,
                provider_track_ids TEXT,
                provider_snapshot_at TEXT,
                UNIQUE(account_id, service_playlist_id)
            );
            "#,
        )
        .execute(&pool)
        .await
        .expect("Failed to create playlists tables");

        // Insert test account
        let (account_id,): (i64,) = sqlx::query_as(
            "INSERT INTO accounts (service_id, display_name, email) VALUES (1, 'Test Account', 'test@example.com') RETURNING id"
        )
        .fetch_one(&pool)
        .await
        .expect("Failed to create account");

        // 1. Initial import of playlist "Rock Classics"
        let pid1 = upsert_playlist_and_source(
            &pool,
            account_id,
            "sp_pl_1",
            "Rock Classics",
            Some("Best rock hits"),
            None,
            1,
            0,
            Some("http://example.com/cover.jpg"),
            50,
        )
        .await
        .expect("Initial upsert failed")
        .expect("Initial upsert returned None (tombstoned)");

        assert!(pid1 > 0);

        // Verify playlist_sources was populated
        let source_row: (i64, i64, String) = sqlx::query_as(
            "SELECT playlist_id, service_id, service_playlist_id FROM playlist_sources WHERE account_id = ? AND service_playlist_id = ?"
        )
        .bind(account_id)
        .bind("sp_pl_1")
        .fetch_one(&pool)
        .await
        .expect("Source record not found");

        assert_eq!(source_row.0, pid1);
        assert_eq!(source_row.1, 1);
        assert_eq!(source_row.2, "sp_pl_1");

        // 2. Re-import SAME playlist with same service_playlist_id ("sp_pl_1") -> should reuse pid1
        let pid_reimport = upsert_playlist_and_source(
            &pool,
            account_id,
            "sp_pl_1",
            "Rock Classics (Remastered)",
            Some("Updated description"),
            None,
            1,
            0,
            None,
            55,
        )
        .await
        .expect("Re-import upsert failed")
        .expect("Re-import upsert returned None (tombstoned)");

        assert_eq!(
            pid1, pid_reimport,
            "Should reuse existing playlist ID when service_playlist_id matches"
        );

        // 3. Import playlist with same name but DIFFERENT service_playlist_id (TASK-78: decoupling remote identities)
        let pid2 = upsert_playlist_and_source(
            &pool,
            account_id,
            "sp_pl_clone_soundiiz",
            "  rock classics  ",
            Some("Separate remote playlist"),
            None,
            1,
            0,
            None,
            30,
        )
        .await
        .expect("Second upsert failed")
        .expect("Second upsert returned None (tombstoned)");

        assert_ne!(pid1, pid2, "Should NOT reuse existing playlist ID when service_playlist_id differs (prevents collision/absorption)");

        // Verify playlists count is now 2
        let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM playlists WHERE account_id = ?")
            .bind(account_id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            count.0, 2,
            "Should create separate playlist row for distinct remote service_playlist_id"
        );

        // Verify playlist_sources has exactly 1 entry per playlist (no collision)
        let s1: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM playlist_sources WHERE playlist_id = ?")
                .bind(pid1)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(s1.0, 1);

        let s2: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM playlist_sources WHERE playlist_id = ?")
                .bind(pid2)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(s2.0, 1);
    }

    #[test]
    fn tidal_auth_detection_ignores_item_ids_containing_401() {
        assert!(!is_tidal_auth_error(
            "Tidal API error 500 Internal Server Error: item 4012345"
        ));
        assert!(!is_tidal_auth_error(
            "Tidal API error 400 Bad Request: item 4012345"
        ));
        assert!(is_tidal_auth_error(
            "Tidal API error 401 Unauthorized: token expired"
        ));
        assert!(is_tidal_auth_error("Tidal API error 401: token expired"));
        assert!(is_tidal_auth_error("RequiresAuth: Tidal session expired"));
    }

    #[test]
    fn qobuz_auth_detection_ignores_item_ids_containing_401() {
        assert!(!is_qobuz_auth_error(
            "Qobuz API error (500): track 4012345 failed"
        ));
        assert!(!is_qobuz_auth_error(
            "Qobuz API error (400): invalid item 4012345"
        ));
        assert!(!is_qobuz_auth_error("Qobuz API error (4012): invalid item"));
        assert!(is_qobuz_auth_error("Qobuz API error (401): token expired"));
        assert!(is_qobuz_auth_error(
            "Qobuz API error (401 Unauthorized): token expired"
        ));
        assert!(is_qobuz_auth_error("Authentication required"));
        assert!(is_qobuz_auth_error(
            "Qobuz API error (400): User authentication is required"
        ));
    }

    #[test]
    fn qobuz_retry_classification_keeps_auth_and_client_errors_terminal() {
        assert!(!qobuz_error_is_retryable("Qobuz API error (401): nope"));
        assert!(!qobuz_error_is_retryable(
            "Qobuz API error (401 Unauthorized): nope"
        ));
        assert!(!qobuz_error_is_retryable("Qobuz API error (403): nope"));
        assert!(!qobuz_error_is_retryable("Qobuz API error (404): nope"));
        assert!(!qobuz_error_is_retryable("Authentication required"));
        assert!(qobuz_error_is_retryable("Qobuz API error (429): slow down"));
        assert!(qobuz_error_is_retryable(
            "Qobuz API error (503): unavailable"
        ));
        assert!(qobuz_error_is_retryable(
            "Qobuz API error (500): track 4012345 failed"
        ));
        assert!(qobuz_error_is_retryable("Request failed: connection reset"));
    }

    #[test]
    fn sync_error_kinds_group_item_ids_into_stable_reasons() {
        let errors = vec![
            "Tidal playlist track error for 111: needs_review: provider item release conflict"
                .to_string(),
            "Tidal playlist track error for 222: needs_review: provider item release conflict"
                .to_string(),
            "Qobuz favorites error: Qobuz API error (500): server unavailable".to_string(),
            "needs_review: provider item identity collision".to_string(),
        ];
        let kinds = sync_error_kinds(&errors);
        assert_eq!(kinds[0], ("provider item release conflict".to_string(), 2));
        assert_eq!(kinds[1].0, "provider item identity collision");
        assert_eq!(kinds[2].0, "server unavailable");
        let summary = format_sync_error_kinds(&kinds, 8);
        assert!(summary.contains("2x provider item release conflict"));
        assert_eq!(format_sync_error_kinds(&[], 8), "");
    }

    #[tokio::test]
    async fn apple_music_identity_reuses_canonical_track_by_isrc_when_title_differs() {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE tracks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                duration_ms INTEGER,
                isrc TEXT UNIQUE
            )",
        )
        .execute(&db)
        .await
        .unwrap();

        let existing: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, duration_ms, isrc)
             VALUES ('Provider Title', 200000, 'APPLEISRC1') RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();

        // The insert is ignored because the ISRC already exists. The old
        // title+ISRC lookup returned 0 and dropped the song.
        let resolved =
            resolve_apple_music_track_id(&db, "Different Title", 200000, Some("APPLEISRC1"))
                .await
                .unwrap();
        assert_eq!(resolved, existing);
        let track_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(track_count, 1);

        // ISRC-less songs must still insert and resolve normally.
        let local = resolve_apple_music_track_id(&db, "Local Only", 1000, None)
            .await
            .unwrap();
        assert!(local > 0);
        assert_ne!(local, existing);

        // A different ISRC is a different canonical recording, even with the
        // same title.
        let other = resolve_apple_music_track_id(&db, "Provider Title", 200000, Some("APPLEISRC2"))
            .await
            .unwrap();
        assert_ne!(other, existing);
        let track_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(track_count, 3);
    }
}

#[cfg(test)]
mod sync_orchestrator_characterization {
    //! Caracterización del orquestador de sincronización (D-08).
    //!
    //! Fija el contrato observable de `perform_sync_service_with_emitter_inner`
    //! ANTES de extraer sus brazos: secuencia de eventos, terminalidad y el
    //! prefijo del error. Solo cubre caminos sin red; si un corte mueve el
    //! comportamiento de estos caminos, el test lo dice.

    use super::*;
    use std::sync::{Arc, Mutex};

    /// Emisor falso: guarda los campos que forman el contrato observable.
    #[derive(Clone, Default)]
    struct RecordingEmitter {
        events: Arc<Mutex<Vec<(String, String, bool, String, Option<i64>)>>>,
    }

    impl RecordingEmitter {
        fn recorded(&self) -> Vec<(String, String, bool, String, Option<i64>)> {
            self.events.lock().unwrap().clone()
        }
    }

    impl SyncProgressEmitter for RecordingEmitter {
        fn emit_sync_progress(&self, event: &SyncProgressEvent) {
            self.events.lock().unwrap().push((
                event.phase.clone(),
                event.status.clone(),
                event.terminal,
                event.service.clone(),
                event.account_id,
            ));
        }
    }

    async fn fixture_pool() -> sqlx::SqlitePool {
        let pool = crate::db::test_migrated_memory_pool().await;
        pool
    }

    #[tokio::test]
    async fn sin_cuenta_autenticada_emite_started_y_requires_auth() {
        let pool = fixture_pool().await;
        let emitter = RecordingEmitter::default();

        let error = perform_sync_service_with_emitter_inner::<RecordingEmitter>(
            &pool,
            "tidal",
            None,
            None,
            Some(&emitter),
            None,
        )
        .await
        .expect_err("sin cuenta autenticada el sync debe fallar");

        assert!(
            error.starts_with("RequiresAuth:"),
            "el contrato del error es RequiresAuth:, llegó: {error}"
        );

        let events = emitter.recorded();
        assert_eq!(
            events.len(),
            2,
            "secuencia esperada: started + requires_auth, llegó: {events:?}"
        );
        assert_eq!(events[0].0, "authenticating");
        assert_eq!(events[0].1, "running");
        assert!(!events[0].2, "el primer evento no es terminal");
        assert_eq!(events[0].3, "tidal");
        assert_eq!(events[1].1, "requires_auth");
        assert!(events[1].2, "el último evento debe ser terminal");
    }
}

#[cfg(test)]
mod sync_arm_contracts {
    //! Contratos offline de los brazos extraídos (D-08): precondiciones y
    //! "sin fases activas no se toca nada", sin red y sin proveedor real.

    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    /// Emisor falso mínimo para el contrato del brazo.
    #[derive(Clone, Default)]
    struct ArmEmitter {
        events: Arc<Mutex<Vec<String>>>,
    }

    impl ArmEmitter {
        fn phases(&self) -> Vec<String> {
            self.events.lock().unwrap().clone()
        }
    }

    impl SyncProgressEmitter for ArmEmitter {
        fn emit_sync_progress(&self, event: &SyncProgressEvent) {
            self.events.lock().unwrap().push(event.phase.clone());
        }
    }

    async fn fixture_pool() -> sqlx::SqlitePool {
        let pool = crate::db::test_migrated_memory_pool().await;
        pool
    }

    #[tokio::test]
    async fn una_cuenta_sin_credenciales_pide_reconectar() {
        let pool = fixture_pool().await;
        for stored in [None, Some("")] {
            let account: i64 = sqlx::query_scalar(
                "INSERT INTO accounts (service_id, display_name, is_active, credentials_json)
                 VALUES ((SELECT id FROM services WHERE name = 'tidal'), 'Sin login', 1, ?)
                 RETURNING id",
            )
            .bind(stored)
            .fetch_one(&pool)
            .await
            .unwrap();
            let active = load_service_credentials(&pool, "tidal").await;
            let chosen = load_service_credentials_for_account(&pool, "tidal", account).await;
            for error in [active.unwrap_err(), chosen.unwrap_err()] {
                assert!(error.starts_with("RequiresAuth:"), "{error}");
            }
        }
    }

    fn prefs_sin_fases() -> ImportPreferences {
        ImportPreferences {
            service_name: "soundcloud".to_string(),
            favorite_tracks: false,
            favorite_albums: false,
            favorite_artists: false,
            playlists: false,
            purchases: false,
            library_history: false,
            include_appearances: false,
            force_retry_unavailable: false,
            only_playlist_ids: None,
            reopen_deleted_mixes: false,
        }
    }

    /// #405: el total del proveedor se reporta una vez y no se reasigna por
    /// página. El mock repite `total: 3` en las dos páginas; si el brazo lo
    /// sumara o lo pisara con la longitud de página, el reporte de cobertura
    /// quedaría mal.
    #[tokio::test]
    async fn deezer_reporta_el_total_del_proveedor_una_vez_y_no_lo_pisa_por_pagina() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        /// `SYNCIFY_DEEZER_*` es global al proceso; serializa los tests que
        /// redirigen el cliente.
        static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _env_guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock");
        let addr = listener.local_addr().unwrap();
        let pages = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let pages_for_server = pages.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let pages = pages_for_server.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 32768];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                    let request_line = raw.lines().next().unwrap_or("");
                    let mut parts = request_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let target = parts.next().unwrap_or("");
                    let body = if method == "POST" {
                        r#"{"results":{"checkForm":"tok","USER":{"USER_ID":4242}}}"#.to_string()
                    } else {
                        assert!(target.starts_with("/user/4242/tracks"), "{target}");
                        pages.lock().unwrap().push(target.to_string());
                        if target.contains("index=0") {
                            r#"{"total":3,"data":[
                                {"id":1,"title":"T1","duration":200,"artist":{"name":"A1"}},
                                {"id":2,"title":"T2","duration":201,"artist":{"name":"A2"}}
                            ]}"#
                            .to_string()
                        } else {
                            r#"{"total":3,"data":[
                                {"id":3,"title":"T3","duration":202,"artist":{"name":"A3"}}
                            ]}"#
                            .to_string()
                        }
                    };
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.flush().await;
                });
            }
        });

        let base = format!("http://{}", addr);
        let old_api = std::env::var(crate::services::deezer::DEEZER_API_BASE_ENV).ok();
        let old_public = std::env::var(crate::services::deezer::DEEZER_PUBLIC_API_BASE_ENV).ok();
        std::env::set_var(crate::services::deezer::DEEZER_API_BASE_ENV, &base);
        std::env::set_var(crate::services::deezer::DEEZER_PUBLIC_API_BASE_ENV, &base);

        let pool = fixture_pool().await;
        let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'deezer'")
            .fetch_one(&pool)
            .await
            .expect("servicio deezer");
        let account_id: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, is_active, credentials_json)
             VALUES (?, 'deezer-405', 1, '{}') RETURNING id",
        )
        .bind(service_id)
        .fetch_one(&pool)
        .await
        .expect("cuenta deezer");

        let emitter = ArmEmitter::default();
        let engine = crate::services::enrichment::EnrichmentEngine::with_db(pool.clone());
        let mut prefs = prefs_sin_fases();
        prefs.service_name = "deezer".to_string();
        prefs.favorite_tracks = true;
        let creds = json!({"arl": "arl-405"});

        let mut arm = SyncOutcome::default();
        let result = sync_deezer_arm(
            &pool,
            "deezer",
            account_id,
            &creds,
            &prefs,
            Some(&emitter),
            &engine,
            &mut arm,
        )
        .await;

        if let Some(value) = old_api {
            std::env::set_var(crate::services::deezer::DEEZER_API_BASE_ENV, value);
        } else {
            std::env::remove_var(crate::services::deezer::DEEZER_API_BASE_ENV);
        }
        if let Some(value) = old_public {
            std::env::set_var(crate::services::deezer::DEEZER_PUBLIC_API_BASE_ENV, value);
        } else {
            std::env::remove_var(crate::services::deezer::DEEZER_PUBLIC_API_BASE_ENV);
        }

        result.expect("brazo Deezer contra el mock");
        assert_eq!(
            arm.reported_favorites,
            Some(3),
            "el total del proveedor se reporta una vez, no por página"
        );
        assert_eq!(arm.favorite_tracks_total, 3);
        assert!(
            arm.errors.is_empty(),
            "sin huecos en el recorrido: {:?}",
            arm.errors
        );
        assert_eq!(
            pages.lock().unwrap().len(),
            2,
            "dos páginas: index=0 e index=2"
        );
    }

    /// `SYNCIFY_SOUNDCLOUD_API_BASE` es global al proceso; serializa los
    /// tests del brazo SoundCloud que redirigen el cliente.
    static SOUNDCLOUD_ENV_MUTEX: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// Mock de SoundCloud para el brazo: `/me` con `me_status` y las páginas
    /// de likes de la fixture de #412. Devuelve la base y el registro de
    /// peticiones.
    async fn spawn_soundcloud_arm_mock(me_status: u16) -> (String, Arc<Mutex<Vec<String>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/sync_adapters/soundcloud.json"
        ))
        .expect("fixture SoundCloud");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock");
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = requests.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let log = log.clone();
                let fixture = fixture.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 32768];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                    let target = raw
                        .lines()
                        .next()
                        .unwrap_or("")
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .to_string();
                    log.lock().unwrap().push(target.clone());
                    let (status, body) = if target == "/me" {
                        (me_status, fixture["me"].to_string())
                    } else if target.contains("offset=page2") {
                        (200, fixture["likes_pages"][1].to_string())
                    } else if target.starts_with("/users/7/likes") {
                        (200, fixture["likes_pages"][0].to_string())
                    } else {
                        (404, "{}".to_string())
                    };
                    let response = format!(
                        "HTTP/1.1 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        status,
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.flush().await;
                });
            }
        });
        (format!("http://{}", addr), requests)
    }

    async fn soundcloud_account(pool: &sqlx::SqlitePool) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, is_active, credentials_json)
             SELECT id, 'soundcloud-412', 1, '{}' FROM services WHERE name = 'soundcloud'
             RETURNING id",
        )
        .fetch_one(pool)
        .await
        .expect("cuenta soundcloud")
    }

    /// Redirige el cliente al mock mientras corre `body` y restaura la
    /// variable al terminar.
    async fn with_soundcloud_base<T>(base: &str, body: impl std::future::Future<Output = T>) -> T {
        let env = crate::services::soundcloud::SOUNDCLOUD_API_BASE_ENV;
        let previous = std::env::var(env).ok();
        std::env::set_var(env, base);
        let result = body.await;
        match previous {
            Some(value) => std::env::set_var(env, value),
            None => std::env::remove_var(env),
        }
        result
    }

    /// #412: la cobertura de likes sale de `likes_count` (`GET /me`), no de
    /// contar lo recorrido, y el recorrido no hace llamadas por pista.
    #[tokio::test]
    async fn soundcloud_reporta_likes_count_como_total_de_favoritos() {
        let _env_guard = SOUNDCLOUD_ENV_MUTEX.lock().await;
        let (base, requests) = spawn_soundcloud_arm_mock(200).await;
        let pool = fixture_pool().await;
        let account_id = soundcloud_account(&pool).await;
        let emitter = ArmEmitter::default();
        let mut prefs = prefs_sin_fases();
        prefs.favorite_tracks = true;
        let creds = json!({"oauth_token": "tok-412", "user_id": 7});

        let mut arm = SyncOutcome::default();
        let result = with_soundcloud_base(
            &base,
            sync_soundcloud_arm(
                &pool,
                "soundcloud",
                account_id,
                &creds,
                &prefs,
                Some(&emitter),
                &mut arm,
            ),
        )
        .await;

        result.expect("brazo SoundCloud contra el mock");
        assert_eq!(
            arm.reported_favorites,
            Some(3),
            "likes_count del objeto de usuario"
        );
        assert_eq!(arm.favorite_tracks_total, 3);
        assert!(arm.errors.is_empty(), "errores: {:?}", arm.errors);
        assert!(arm.warnings.is_empty(), "avisos: {:?}", arm.warnings);
        let requests = requests.lock().unwrap().clone();
        assert_eq!(
            requests.len(),
            3,
            "un /me y dos páginas de likes: {:?}",
            requests
        );
        assert_eq!(requests[0], "/me");
    }

    /// #412/T02: un 403 en el objeto de usuario detiene la cuenta antes de
    /// gastar cuota de likes y la marca para reautenticar.
    #[tokio::test]
    async fn soundcloud_403_en_me_pide_reautenticar_sin_gastar_cuota() {
        let _env_guard = SOUNDCLOUD_ENV_MUTEX.lock().await;
        let (base, requests) = spawn_soundcloud_arm_mock(403).await;
        let pool = fixture_pool().await;
        let account_id = soundcloud_account(&pool).await;
        let emitter = ArmEmitter::default();
        let mut prefs = prefs_sin_fases();
        prefs.favorite_tracks = true;
        let creds = json!({"oauth_token": "tok-412", "user_id": 7});

        let mut arm = SyncOutcome::default();
        let error = with_soundcloud_base(
            &base,
            sync_soundcloud_arm(
                &pool,
                "soundcloud",
                account_id,
                &creds,
                &prefs,
                Some(&emitter),
                &mut arm,
            ),
        )
        .await
        .expect_err("sesión rechazada");

        assert!(error.starts_with("RequiresAuth:"), "llegó: {error}");
        assert!(
            emitter.phases().contains(&"requires_auth".to_string()),
            "fases: {:?}",
            emitter.phases()
        );
        assert_eq!(
            requests.lock().unwrap().clone(),
            vec!["/me".to_string()],
            "ninguna página de likes tras el rechazo"
        );
        let invalid: i64 =
            sqlx::query_scalar("SELECT credentials_invalid FROM accounts WHERE id = ?")
                .bind(account_id)
                .fetch_one(&pool)
                .await
                .expect("cuenta");
        assert_eq!(invalid, 1, "la cuenta queda marcada para reautenticar");
        assert_eq!(arm.reported_favorites, None);
    }

    // ═════════════════════════════════════════════════════════════════════
    // A03-ter (#342): caracterización de `get_or_refresh_spotify_token`.
    // Fija el comportamiento ANTES de sustituir el cuerpo ad-hoc por la
    // puerta de `account_refresh` (ADR-0007 decisión 14). Sin red: la rama de
    // red real no es caracterizable offline; el wire format del refresco ya
    // lo espeja `spotify_refresh_payload` en `account_refresh.rs`.
    // ═════════════════════════════════════════════════════════════════════

    /// Clave falsa del binario de pruebas unitarias (mismo patrón que
    /// `account_profiles.rs` / `download/tidal.rs`): el cifrado global queda
    /// inicializado una vez por proceso y los tests cifran y descifran con la
    /// MISMA clave global, sea quien sea quien la fijara.
    fn characterization_crypto() {
        let _ = crate::crypto::init_crypto([42u8; 32]);
    }

    async fn characterization_db() -> sqlx::SqlitePool {
        let db = crate::db::test_migrated_memory_pool().await;
        db
    }

    async fn insert_spotify_account(db: &sqlx::SqlitePool, creds: &serde_json::Value) -> i64 {
        insert_service_account(db, "spotify", creds).await
    }

    async fn insert_service_account(
        db: &sqlx::SqlitePool,
        service: &str,
        creds: &serde_json::Value,
    ) -> i64 {
        let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
            .bind(service)
            .fetch_one(db)
            .await
            .unwrap();
        let encrypted = crate::crypto::encrypt(&creds.to_string()).unwrap();
        sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, email, is_active, credentials_json) \
             VALUES (?, 'Caracterización', 'char@test.invalid', 1, ?) RETURNING id",
        )
        .bind(service_id)
        .bind(&encrypted)
        .fetch_one(db)
        .await
        .unwrap()
    }

    // ═════════════════════════════════════════════════════════════════════
    // A03-ter (#342): la puerta única en los dos puntos del sync — Spotify
    // (`get_or_refresh_spotify_token`) y el reactivo del brazo Qobuz
    // (`sync_reactive_credential_rejection`). Transporte falso contando
    // llamadas y vencimientos relativos al reloj real: cero red, cero bucle.
    // ═════════════════════════════════════════════════════════════════════

    struct GateTransport {
        outcome: Result<serde_json::Value, crate::commands::account_refresh::RefreshError>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl GateTransport {
        fn ok(payload: serde_json::Value) -> Self {
            Self {
                outcome: Ok(payload),
                calls: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn err(error: crate::commands::account_refresh::RefreshError) -> Self {
            Self {
                outcome: Err(error),
                calls: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl crate::commands::account_refresh::CredentialRefreshTransport for GateTransport {
        fn refresh<'a>(
            &'a self,
            _db: &'a sqlx::SqlitePool,
            _service: &'a str,
            _account_id: i64,
            _creds: &'a serde_json::Value,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<
                            serde_json::Value,
                            crate::commands::account_refresh::RefreshError,
                        >,
                    > + Send
                    + 'a,
            >,
        > {
            Box::pin(async move {
                self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.outcome.clone()
            })
        }
    }

    async fn stored_creds_json(db: &sqlx::SqlitePool, account_id: i64) -> serde_json::Value {
        let encrypted: String =
            sqlx::query_scalar("SELECT credentials_json FROM accounts WHERE id = ?")
                .bind(account_id)
                .fetch_one(db)
                .await
                .unwrap();
        let plain = crate::crypto::decrypt(&encrypted).unwrap();
        serde_json::from_str(&plain).unwrap()
    }

    async fn is_marked(db: &sqlx::SqlitePool, account_id: i64) -> bool {
        let invalid: i64 = sqlx::query_scalar(
            "SELECT COALESCE(credentials_invalid, 0) FROM accounts WHERE id = ?",
        )
        .bind(account_id)
        .fetch_one(db)
        .await
        .unwrap();
        invalid != 0
    }

    /// Con vencimiento vencido la puerta refresca ANTES de usar la credencial:
    /// token nuevo devuelto y persistido en la MISMA fila, una sola llamada.
    #[tokio::test]
    async fn puerta_spotify_refresca_vencido_antes_de_usar() {
        characterization_crypto();
        let db = characterization_db().await;
        let now = crate::commands::account_refresh::now_epoch_secs();
        let creds = json!({
            "access_token": "viejo",
            "refresh_token": "rt",
            "expires_at": now - 100,
        });
        let account_id = insert_spotify_account(&db, &creds).await;
        let transport = GateTransport::ok(json!({
            "access_token": "nuevo",
            "refresh_token": "rt",
            "expires_at": now + 3600,
        }));

        let token =
            get_or_refresh_spotify_token_with_transport(&db, account_id, &creds, &transport)
                .await
                .expect("refresco proactivo con vencimiento publicado");

        assert_eq!(token, "nuevo");
        assert_eq!(transport.call_count(), 1);
        assert_eq!(
            stored_creds_json(&db, account_id).await["access_token"],
            "nuevo"
        );
        assert!(!is_marked(&db, account_id).await);
    }

    /// Rechazo del proveedor: la cuenta se marca AHORA y el siguiente intento
    /// de la puerta no toca el transporte (anti-bucle, decisión 14).
    #[tokio::test]
    async fn puerta_spotify_rechazo_marca_y_no_reintenta() {
        characterization_crypto();
        let db = characterization_db().await;
        let now = crate::commands::account_refresh::now_epoch_secs();
        let creds = json!({
            "access_token": "viejo",
            "refresh_token": "rt",
            "expires_at": now - 100,
        });
        let account_id = insert_spotify_account(&db, &creds).await;
        let transport = GateTransport::err(
            crate::commands::account_refresh::RefreshError::ProviderRejected(
                "invalid_grant".to_string(),
            ),
        );

        let first =
            get_or_refresh_spotify_token_with_transport(&db, account_id, &creds, &transport)
                .await
                .expect_err("el rechazo del proveedor falla");
        let second =
            get_or_refresh_spotify_token_with_transport(&db, account_id, &creds, &transport)
                .await
                .expect_err("la puerta bloqueada también falla");

        assert!(
            first.contains("provider rejected the credential refresh"),
            "llegó: {first}"
        );
        assert!(
            second.contains("provider rejected the credential refresh"),
            "llegó: {second}"
        );
        assert_eq!(transport.call_count(), 1, "sin bucle de reintentos");
        assert!(is_marked(&db, account_id).await);
    }

    /// Cuenta ya marcada: la puerta anti-bucle no recibe ni un intento.
    #[tokio::test]
    async fn puerta_spotify_cuenta_marcada_no_recibe_intentos() {
        characterization_crypto();
        let db = characterization_db().await;
        let now = crate::commands::account_refresh::now_epoch_secs();
        let creds = json!({
            "access_token": "viejo",
            "refresh_token": "rt",
            "expires_at": now - 100,
        });
        let account_id = insert_spotify_account(&db, &creds).await;
        sqlx::query("UPDATE accounts SET credentials_invalid = 1 WHERE id = ?")
            .bind(account_id)
            .execute(&db)
            .await
            .unwrap();
        let transport = GateTransport::ok(json!({ "access_token": "no-debe-persistirse" }));

        let error =
            get_or_refresh_spotify_token_with_transport(&db, account_id, &creds, &transport)
                .await
                .expect_err("una cuenta marcada no produce token");

        assert!(
            error.contains("provider rejected the credential refresh"),
            "llegó: {error}"
        );
        assert_eq!(transport.call_count(), 0, "la cuenta ya estaba marcada");
    }

    /// Reactivo del sync por la puerta: un 401 sobre una credencial sin
    /// vencimiento publicado dispara UN intento; su rechazo marca y la
    /// segunda llamada ya no toca el transporte (anti-bucle compartido).
    #[tokio::test]
    async fn puerta_reactiva_marca_y_no_reemite() {
        characterization_crypto();
        let db = characterization_db().await;
        let creds = json!({ "user_auth_token": "qobuz-token" });
        let account_id = insert_service_account(&db, "qobuz", &creds).await;
        let transport = GateTransport::err(
            crate::commands::account_refresh::RefreshError::NotRefreshable(
                "sin refresco programático".to_string(),
            ),
        );

        sync_reactive_credential_rejection_with_transport(
            &db,
            "qobuz",
            account_id,
            401,
            "HTTP 401: User authentication required",
            &transport,
        )
        .await;
        sync_reactive_credential_rejection_with_transport(
            &db,
            "qobuz",
            account_id,
            401,
            "HTTP 401: User authentication required",
            &transport,
        )
        .await;

        assert_eq!(
            transport.call_count(),
            1,
            "el primer 401 dispara UN intento"
        );
        assert!(is_marked(&db, account_id).await, "el rechazo marca");
    }

    /// Un fallo TRANSITORIO del intento reactivo no envenena credenciales
    /// sanas (decisión 12) — la diferencia clave con la marca directa que
    /// había antes de la puerta.
    #[tokio::test]
    async fn puerta_reactiva_transitorio_no_marca() {
        characterization_crypto();
        let db = characterization_db().await;
        let creds = json!({ "user_auth_token": "qobuz-token" });
        let account_id = insert_service_account(&db, "qobuz", &creds).await;
        let transport = GateTransport::err(
            crate::commands::account_refresh::RefreshError::Transient("red caída".to_string()),
        );

        sync_reactive_credential_rejection_with_transport(
            &db,
            "qobuz",
            account_id,
            401,
            "HTTP 401: User authentication required",
            &transport,
        )
        .await;

        assert_eq!(transport.call_count(), 1);
        assert!(!is_marked(&db, account_id).await, "decisión 12");
    }
}

#[cfg(test)]
mod sync_playlist_canonical_wiring {
    //! Cableado de la canonicalización de playlists en el sync real (#398).
    //!
    //! Caracteriza el hueco que dejó #74: `upsert_playlist_and_source` +
    //! recompactación dejan `expansion_complete` pendiente y dos copias exactas
    //! importadas por el sync NO se fusionan. El cierre explícito de la
    //! expansión (lo que ahora llaman los importadores) es lo que certifica la
    //! fuente y recalcula su grupo canónico.

    use super::*;
    use crate::services::playlist_canonical::{canonicalize_playlists, finish_playlist_expansion};

    async fn fixture_pool() -> sqlx::SqlitePool {
        let pool = crate::db::test_migrated_memory_pool().await;
        pool
    }

    async fn seed_account(pool: &sqlx::SqlitePool, service: &str, label: &str) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, email, is_active)
             SELECT id, ?, ?, 1 FROM services WHERE name = ? RETURNING id",
        )
        .bind(label)
        .bind(format!("{label}@example.test"))
        .bind(service)
        .fetch_one(pool)
        .await
        .expect("cuenta sembrada")
    }

    async fn seed_tracks(pool: &sqlx::SqlitePool, count: i64) -> Vec<i64> {
        let mut ids = Vec::new();
        for index in 0..count {
            let id =
                sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id")
                    .bind(format!("Sync canonical {index}"))
                    .bind(format!("SYNC-CANON-{}-{index}", uuid::Uuid::new_v4()))
                    .fetch_one(pool)
                    .await
                    .expect("track sembrada");
            ids.push(id);
        }
        ids
    }

    /// Misma secuencia que un brazo del sync: upsert con el total declarado por
    /// el proveedor, alta de `playlist_tracks` y recompactación de posiciones.
    async fn import_like_sync(
        pool: &sqlx::SqlitePool,
        account_id: i64,
        remote_id: &str,
        name: &str,
        declared: i32,
        track_ids: &[i64],
    ) -> i64 {
        let playlist_id = upsert_playlist_and_source(
            pool, account_id, remote_id, name, None, None, 1, 0, None, declared,
        )
        .await
        .expect("upsert de sync")
        .expect("playlist no tombstoneada");
        for (position, track_id) in track_ids.iter().enumerate() {
            sqlx::query(
                "INSERT OR IGNORE INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
            )
            .bind(playlist_id)
            .bind(track_id)
            .bind(position as i32 + 1)
            .execute(pool)
            .await
            .expect("pertenencia de sync");
        }
        crate::commands::playlists::recompact_playlist_positions(pool, playlist_id)
            .await
            .expect("recompactación de sync");
        playlist_id
    }

    async fn canonical_id(pool: &sqlx::SqlitePool, playlist_id: i64) -> Option<i64> {
        sqlx::query_scalar(
            "SELECT canonical_id FROM playlist_canonical_members WHERE playlist_id = ?",
        )
        .bind(playlist_id)
        .fetch_optional(pool)
        .await
        .expect("membresía canónica")
    }

    async fn expansion_state(pool: &sqlx::SqlitePool, playlist_id: i64) -> Option<i64> {
        sqlx::query_scalar("SELECT expansion_complete FROM playlist_sources WHERE playlist_id = ?")
            .bind(playlist_id)
            .fetch_one(pool)
            .await
            .expect("estado de expansión")
    }

    #[tokio::test]
    async fn sync_copies_stay_pending_and_unmerged_until_the_expansion_is_closed() {
        let pool = fixture_pool().await;
        let spotify = seed_account(&pool, "spotify", "Wiring Spotify").await;
        let qobuz = seed_account(&pool, "qobuz", "Wiring Qobuz").await;
        let tracks = seed_tracks(&pool, 2).await;
        let first = import_like_sync(&pool, spotify, "wire-sp", "Wiring", 2, &tracks).await;
        let second = import_like_sync(&pool, qobuz, "wire-qb", "wiring", 2, &tracks).await;

        canonicalize_playlists(&pool).await.expect("pasada global");

        assert_eq!(
            canonical_id(&pool, first).await,
            None,
            "sin cierre explícito la fuente queda pendiente y no se fusiona"
        );
        assert_eq!(canonical_id(&pool, second).await, None);
        assert_eq!(
            expansion_state(&pool, first).await,
            None,
            "una fuente reencontrada por el sync no hereda completitud"
        );
    }

    #[tokio::test]
    async fn closing_the_expansion_merges_exact_sync_copies_across_services() {
        let pool = fixture_pool().await;
        let spotify = seed_account(&pool, "spotify", "Closed Spotify").await;
        let qobuz = seed_account(&pool, "qobuz", "Closed Qobuz").await;
        let tracks = seed_tracks(&pool, 2).await;
        let first = import_like_sync(&pool, spotify, "closed-sp", "Closed", 2, &tracks).await;
        let second = import_like_sync(&pool, qobuz, "closed-qb", "closed", 2, &tracks).await;

        assert!(finish_playlist_expansion(&pool, first, false).await);
        assert!(finish_playlist_expansion(&pool, second, false).await);

        let first_canonical = canonical_id(&pool, first).await;
        assert_eq!(first_canonical, canonical_id(&pool, second).await);
        let sources: Vec<(i64,)> = sqlx::query_as(
            "SELECT playlist_id FROM playlist_canonical_members WHERE canonical_id = ? ORDER BY playlist_id",
        )
        .bind(first_canonical.expect("canónica"))
        .fetch_all(&pool)
        .await
        .expect("fuentes de la canónica");
        assert_eq!(sources, vec![(first,), (second,)], "dos fuentes");
        assert_eq!(expansion_state(&pool, first).await, Some(1));
    }

    #[tokio::test]
    async fn a_failed_page_never_merges_with_its_complete_copy() {
        let pool = fixture_pool().await;
        let tidal = seed_account(&pool, "tidal", "Failed Tidal").await;
        let spotify = seed_account(&pool, "spotify", "Failed Spotify").await;
        let tracks = seed_tracks(&pool, 2).await;
        let complete =
            import_like_sync(&pool, tidal, "failed-tidal", "Failed page", 2, &tracks).await;
        let broken = import_like_sync(&pool, spotify, "failed-sp", "failed page", 2, &tracks).await;

        assert!(finish_playlist_expansion(&pool, complete, false).await);
        assert!(!finish_playlist_expansion(&pool, broken, true).await);

        assert_eq!(expansion_state(&pool, broken).await, Some(0));
        assert_eq!(canonical_id(&pool, broken).await, None);
        let complete_canonical = canonical_id(&pool, complete).await;
        let sources: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM playlist_canonical_members WHERE canonical_id = ?",
        )
        .bind(complete_canonical.expect("canónica de la fuente completa"))
        .fetch_one(&pool)
        .await
        .expect("fuentes");
        assert_eq!(sources, 1, "la copia completa queda sola, sin fusionarse");
    }
}

#[cfg(test)]
mod sync_qobuz_favorites_phase_characterization {
    //! Caracterización de la fase de favoritos del brazo Qobuz (issue #65) con
    //! una `LibrarySource` falsa: sin red, fija cancelación, paginación y los
    //! huecos que la fase registra antes de que el orquestador decida el cierre.
    //!
    //! La cancelación no es alcanzable desde `perform_sync_service_with_emitter`
    //! (el brazo llama con `cancel: None`); el job de `SyncRun` es quien pasa la
    //! bandera. Esta suite fija el contrato de la fase directamente.

    use super::*;
    use crate::sync::source::{FavoritesPage, LibrarySource, SourceError, SourceErrorKind};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct PhaseEmitter {
        phases: Arc<Mutex<Vec<String>>>,
    }

    impl PhaseEmitter {
        fn phases(&self) -> Vec<String> {
            self.phases.lock().unwrap().clone()
        }
    }

    impl SyncProgressEmitter for PhaseEmitter {
        fn emit_sync_progress(&self, event: &SyncProgressEvent) {
            self.phases.lock().unwrap().push(event.phase.clone());
        }
    }

    struct FakeSource {
        pages: Vec<Result<FavoritesPage, SourceError>>,
        page_size: i64,
        calls: AtomicUsize,
        offsets: Mutex<Vec<i64>>,
        cancel_after: Option<(usize, Arc<AtomicBool>)>,
    }

    impl FakeSource {
        fn new(pages: Vec<Result<FavoritesPage, SourceError>>, page_size: i64) -> Self {
            Self {
                pages,
                page_size,
                calls: AtomicUsize::new(0),
                offsets: Mutex::new(Vec::new()),
                cancel_after: None,
            }
        }

        fn cancelling_after(mut self, page: usize, flag: Arc<AtomicBool>) -> Self {
            self.cancel_after = Some((page, flag));
            self
        }

        fn offsets(&self) -> Vec<i64> {
            self.offsets.lock().unwrap().clone()
        }
    }

    impl LibrarySource for FakeSource {
        fn service_name(&self) -> &str {
            "qobuz"
        }

        fn favorites_page_size(&self) -> i64 {
            self.page_size
        }

        async fn fetch_favorites_page(&self, offset: i64) -> Result<FavoritesPage, SourceError> {
            let index = self.calls.fetch_add(1, Ordering::SeqCst);
            self.offsets.lock().unwrap().push(offset);
            if let Some((after, flag)) = &self.cancel_after {
                if index == *after {
                    flag.store(true, Ordering::SeqCst);
                }
            }
            match self.pages.get(index) {
                Some(Ok(page)) => Ok(page.clone()),
                Some(Err(error)) => Err(error.clone()),
                None => Ok(FavoritesPage::default()),
            }
        }
    }

    fn favorite_track(id: i64) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "title": format!("Phase Track {id}"),
            "duration": 200,
            "isrc": format!("QZPHASE{:07}", id),
            "track_number": 1,
            "media_number": 1,
            "performer": {"id": 701, "name": "Phase Artist"},
            "album": {
                "id": 7100 + id,
                "title": format!("Phase Album {id}"),
                "released_at": 1_600_000_000i64,
                "artist": {"id": 701, "name": "Phase Artist"},
                "tracks": {"total": 1}
            }
        })
    }

    fn page(ids: &[i64], total: i64) -> FavoritesPage {
        FavoritesPage {
            items: ids.iter().map(|id| favorite_track(*id)).collect(),
            reported_total: Some(total),
        }
    }

    fn prefs() -> ImportPreferences {
        ImportPreferences {
            service_name: "qobuz".to_string(),
            favorite_tracks: true,
            favorite_albums: false,
            favorite_artists: false,
            playlists: false,
            purchases: false,
            library_history: false,
            include_appearances: false,
            force_retry_unavailable: false,
            only_playlist_ids: None,
            reopen_deleted_mixes: false,
        }
    }

    async fn fixture() -> (sqlx::SqlitePool, i64, i64) {
        let _ = crate::crypto::init_crypto([42u8; 32]);
        let pool = crate::db::test_migrated_memory_pool().await;
        let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
            .fetch_one(&pool)
            .await
            .unwrap();
        let encrypted = crate::crypto::encrypt(r#"{"user_auth_token":"tok_0123456789"}"#).unwrap();
        let account_id: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, is_active, credentials_json)
             VALUES (?, 'Phase', 1, ?) RETURNING id",
        )
        .bind(service_id)
        .bind(encrypted)
        .fetch_one(&pool)
        .await
        .unwrap();
        (pool, account_id, service_id)
    }

    async fn run(
        source: &FakeSource,
        cancel: Option<&AtomicBool>,
    ) -> (
        Result<QobuzFavoritesOutcome, String>,
        SyncOutcome,
        PhaseEmitter,
    ) {
        let (pool, account_id, service_id) = fixture().await;
        let engine = crate::services::enrichment::EnrichmentEngine::with_db(pool.clone());
        let emitter = PhaseEmitter::default();
        let mut arm = SyncOutcome::default();
        let result = sync_qobuz_favorites_phase(
            &pool,
            "qobuz",
            account_id,
            service_id,
            source,
            &prefs(),
            Some(&emitter),
            &engine,
            &mut arm,
            cancel,
        )
        .await;
        (result, arm, emitter)
    }

    async fn snapshot(
        pool: &sqlx::SqlitePool,
        account_id: i64,
    ) -> Option<(Option<i64>, i64, String)> {
        sqlx::query_as(
            "SELECT reported_total, imported_total, completeness
             FROM account_import_counts WHERE account_id = ? AND collection = 'favorites'",
        )
        .bind(account_id)
        .fetch_optional(pool)
        .await
        .unwrap()
    }

    /// Cancelación ya pedida antes de la primera página: no se pide nada y no
    /// se escribe snapshot.
    #[tokio::test]
    async fn cancelacion_antes_de_la_primera_pagina_no_pide_nada() {
        let flag = Arc::new(AtomicBool::new(true));
        let source = FakeSource::new(vec![Ok(page(&[1], 1))], 50);
        let (pool, account_id, service_id) = fixture().await;
        let engine = crate::services::enrichment::EnrichmentEngine::with_db(pool.clone());
        let mut arm = SyncOutcome::default();
        let result = sync_qobuz_favorites_phase(
            &pool,
            "qobuz",
            account_id,
            service_id,
            &source,
            &prefs(),
            None::<&PhaseEmitter>,
            &engine,
            &mut arm,
            Some(flag.as_ref()),
        )
        .await
        .unwrap();

        assert_eq!(result, QobuzFavoritesOutcome::Cancelled);
        assert!(source.offsets().is_empty(), "ninguna página pedida");
        assert_eq!(arm.favorite_tracks_total, 0);
        assert_eq!(snapshot(&pool, account_id).await, None);
    }

    /// Cancelación pedida tras una página completa: la página en curso se
    /// termina y se conserva lo importado, pero la siguiente no se pide.
    #[tokio::test]
    async fn cancelacion_tras_una_pagina_conserva_lo_importado_y_no_pide_la_siguiente() {
        let flag = Arc::new(AtomicBool::new(false));
        let source = FakeSource::new(vec![Ok(page(&[1, 2], 10)), Ok(page(&[3, 4], 10))], 2)
            .cancelling_after(0, flag.clone());

        let (result, arm, _emitter) = run(&source, Some(flag.as_ref())).await;

        assert_eq!(result.unwrap(), QobuzFavoritesOutcome::Cancelled);
        assert_eq!(source.offsets(), vec![0], "no se pide offset=2");
        assert_eq!(arm.favorite_tracks_total, 2, "lo importado se conserva");
        assert_eq!(arm.imported_tracks_total, 2);
        assert!(arm.errors.is_empty());
    }

    /// #654: el snapshot de una página se escribe después de procesarla. Una
    /// cancelación tras la primera página deja `imported_total` al día, no una
    /// página por detrás.
    #[tokio::test]
    async fn cancelacion_tras_una_pagina_deja_el_snapshot_al_dia() {
        let flag = Arc::new(AtomicBool::new(false));
        let source = FakeSource::new(vec![Ok(page(&[1, 2], 10)), Ok(page(&[3, 4], 10))], 2)
            .cancelling_after(0, flag.clone());
        let (pool, account_id, service_id) = fixture().await;
        let engine = crate::services::enrichment::EnrichmentEngine::with_db(pool.clone());
        let mut arm = SyncOutcome::default();
        let result = sync_qobuz_favorites_phase(
            &pool,
            "qobuz",
            account_id,
            service_id,
            &source,
            &prefs(),
            None::<&PhaseEmitter>,
            &engine,
            &mut arm,
            Some(flag.as_ref()),
        )
        .await
        .unwrap();

        assert_eq!(result, QobuzFavoritesOutcome::Cancelled);
        assert_eq!(
            snapshot(&pool, account_id).await,
            Some((Some(10), 2, "partial".to_string())),
            "el snapshot cuenta la página ya importada"
        );
    }

    /// #654: una página corta a mitad de lista no es el fin si el total
    /// reportado dice que queda más. Páginas de 50, 10 y 40 con total 100: se
    /// avanza por la longitud real y se recorren las 100.
    #[tokio::test]
    async fn pagina_corta_a_mitad_de_lista_sigue_hasta_el_total_reportado() {
        let first: Vec<i64> = (1..=50).collect();
        let second: Vec<i64> = (51..=60).collect();
        let third: Vec<i64> = (61..=100).collect();
        let source = FakeSource::new(
            vec![
                Ok(page(&first, 100)),
                Ok(page(&second, 100)),
                Ok(page(&third, 100)),
            ],
            50,
        );

        let (result, arm, _emitter) = run(&source, None).await;

        assert_eq!(result.unwrap(), QobuzFavoritesOutcome::Completed);
        assert_eq!(source.offsets(), vec![0, 50, 60]);
        assert_eq!(arm.favorite_tracks_total, 100);
        assert!(arm.errors.is_empty());
    }

    /// Un error permanente se registra como hueco: la fase devuelve `Completed`
    /// y deja el snapshot en `error`, y el orquestador decide después el
    /// veredicto con ese hueco.
    #[tokio::test]
    async fn error_permanente_registra_hueco_y_cierra_con_snapshot_error() {
        let source = FakeSource::new(
            vec![Err(SourceError::new(
                SourceErrorKind::Permanent,
                "malformed page",
            ))],
            50,
        );
        let (pool, account_id, service_id) = fixture().await;
        let engine = crate::services::enrichment::EnrichmentEngine::with_db(pool.clone());
        let mut arm = SyncOutcome::default();
        let result = sync_qobuz_favorites_phase(
            &pool,
            "qobuz",
            account_id,
            service_id,
            &source,
            &prefs(),
            None::<&PhaseEmitter>,
            &engine,
            &mut arm,
            None,
        )
        .await
        .unwrap();

        assert_eq!(result, QobuzFavoritesOutcome::Completed);
        assert_eq!(
            arm.errors,
            vec!["Qobuz favorites error: malformed page".to_string()]
        );
        assert_eq!(
            snapshot(&pool, account_id).await,
            Some((None, 0, "error".to_string()))
        );
    }

    /// Un 401 no es un hueco: la fase marca la cuenta, emite `requires_auth` y
    /// devuelve `AuthFailed` para que el brazo aborte esa cuenta.
    #[tokio::test]
    async fn error_de_autenticacion_devuelve_auth_failed_y_marca_la_cuenta() {
        let source = FakeSource::new(
            vec![Err(SourceError::new(
                SourceErrorKind::AuthExpired,
                "Qobuz API error (401 Unauthorized): unauthorized",
            ))],
            50,
        );
        let (pool, account_id, service_id) = fixture().await;
        let engine = crate::services::enrichment::EnrichmentEngine::with_db(pool.clone());
        let emitter = PhaseEmitter::default();
        let mut arm = SyncOutcome::default();
        let result = sync_qobuz_favorites_phase(
            &pool,
            "qobuz",
            account_id,
            service_id,
            &source,
            &prefs(),
            Some(&emitter),
            &engine,
            &mut arm,
            None,
        )
        .await
        .unwrap();

        match result {
            QobuzFavoritesOutcome::AuthFailed(message) => {
                assert!(message.starts_with("RequiresAuth:"), "llegó: {message}");
            }
            other => panic!("se esperaba AuthFailed, llegó {other:?}"),
        }
        assert_eq!(
            emitter.phases().last().map(String::as_str),
            Some("requires_auth")
        );
        let invalid: i64 = sqlx::query_scalar(
            "SELECT COALESCE(credentials_invalid, 0) FROM accounts WHERE id = ?",
        )
        .bind(account_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(invalid, 1);
    }

    /// El estado HTTP se lee SOLO del prefijo estructurado del cliente: un id de
    /// pista que contenga "401" no puede hacerse pasar por un rechazo de sesión.
    #[test]
    fn qobuz_error_status_solo_lee_el_prefijo_estructurado() {
        assert_eq!(
            qobuz_error_status("Qobuz API error (403): forbidden"),
            Some("403")
        );
        assert_eq!(
            qobuz_error_status("Qobuz API error (401 Unauthorized): x"),
            Some("401")
        );
        assert_eq!(qobuz_error_status("Qobuz track 401 not found"), None);
        assert!(is_qobuz_auth_error("Authentication required"));
        assert!(is_qobuz_auth_error("Qobuz API error (401 Unauthorized): x"));
        assert!(!is_qobuz_auth_error("Qobuz track 401 not found"));
    }

    /// El resumen del evento de fallo acota la lista y anuncia cuántos quedan.
    #[test]
    fn summarize_sync_errors_trunca_y_anuncia_el_resto() {
        let errors: Vec<String> = (1..=7).map(|n| format!("e{n}")).collect();
        assert_eq!(
            summarize_sync_errors(&errors, 5),
            "e1; e2; e3; e4; e5; … 2 more"
        );
        assert_eq!(summarize_sync_errors(&errors[..3], 5), "e1; e2; e3");
    }

    /// Los errores por ítem se agrupan por el motivo final, más frecuente
    /// primero, para que el log no dependa del orden de llegada.
    #[test]
    fn sync_error_kinds_agrupa_por_motivo_y_ordena_por_frecuencia() {
        let errors = vec![
            "Tidal playlist track error for 1: duplicated edition".to_string(),
            "Qobuz track error for 2: duplicated edition".to_string(),
            "Spotify track error for 3: timeout".to_string(),
        ];
        assert_eq!(
            sync_error_kinds(&errors),
            vec![
                ("duplicated edition".to_string(), 2),
                ("timeout".to_string(), 1),
            ]
        );
        assert_eq!(
            format_sync_error_kinds(&sync_error_kinds(&errors), 1),
            "2x duplicated edition"
        );
    }
}

//! Estado y cola del push opt-in de playlists (PL07a, issue #420; ADR-0012
//! decisiones 4 y 5).
//!
//! Este módulo es la única puerta de la tabla `playlist_push_state` y de la
//! cola `playlist_push_queue` (migración 0123). Persiste QUÉ se va a empujar,
//! cuándo y con qué resultado; **no** habla con Qobuz ni con Tidal: decidir el
//! contenido del push y ejecutarlo es del gateway (PL07b).
//!
//! Reglas de habilitación, todas comprobadas aquí aunque la fila ya esté en la
//! cola:
//!
//! ```text
//! playlists.push_mode            = 'push'   (opt-in de la playlist)
//! playlist_sources.push_mode     = 'push'   (opt-in de esa fuente)
//! playlists.conflict_mode        ∈ {'editable', 'gana_local'}
//! playlists.deleted_at           IS NULL
//! ```
//!
//! `gana_proveedor` es solo lectura: no encola y, si el modo cambia después de
//! encolar, el reclamo ignora la fila. Apagar cualquiera de los dos niveles
//! retira el trabajo pendiente de su ámbito; el historial (`last_synced_at`)
//! se conserva.
//!
//! ```text
//! estado         significado
//! idle           nunca empujó o el modo se apagó
//! pending        hay trabajo encolado
//! in_progress    el gateway lo reclamó
//! error          el último intento falló; la cola conserva intentos y espera
//! synced         el último push terminó; `last_synced_at` lo fecha
//! ```

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

use crate::services::playlist_canonical::PlaylistConflictMode;

pub const PUSH_MODE_OFF: &str = "off";
pub const PUSH_MODE_PUSH: &str = "push";

/// Prefijo del error visible cuando el proveedor ya no tiene la playlist.
/// PL07b lo usa como marca durable de huérfana: el esquema no dedica una
/// columna al caso y las migraciones son de otro ticket. Repetir el push no
/// limpia la marca; apagar y volver a activar el modo del push sí (el `off`
/// borra `last_error`).
pub const ORPHAN_ERROR_PREFIX: &str = "huérfana: ";

/// Reintentos automáticos antes de rendirse con el último error visible.
pub const PUSH_MAX_ATTEMPTS: i64 = 5;

/// Backoff exponencial desde 30 s, con techo de una hora. `attempts` es el
/// número de intento que acaba de fallar (1 = primer fallo).
pub const PUSH_BACKOFF_BASE_SECONDS: i64 = 30;
pub const PUSH_BACKOFF_MAX_SECONDS: i64 = 3600;

/// `None` cuando ya no queda presupuesto de reintentos.
pub fn retry_delay_seconds(attempts: i64) -> Option<i64> {
    if attempts < 1 || attempts >= PUSH_MAX_ATTEMPTS {
        return None;
    }
    let exponent = (attempts - 1) as u32;
    Some((PUSH_BACKOFF_BASE_SECONDS << exponent).min(PUSH_BACKOFF_MAX_SECONDS))
}

/// Una fila huérfana se conserva y no se empuja. La marca vive en
/// `playlist_push_state.last_error` porque el esquema fijado por PL07a no
/// tiene una columna propia para el caso.
pub fn is_orphan_error(last_error: Option<&str>) -> bool {
    last_error.is_some_and(|message| message.starts_with(ORPHAN_ERROR_PREFIX))
}

/// Modo de escritura de una playlist o de una fuente remota. El default es
/// `off` y así lo garantiza el esquema de la 0123.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushMode {
    #[default]
    Off,
    Push,
}

impl PushMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            PUSH_MODE_OFF => Some(Self::Off),
            PUSH_MODE_PUSH => Some(Self::Push),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => PUSH_MODE_OFF,
            Self::Push => PUSH_MODE_PUSH,
        }
    }

    pub fn is_push(self) -> bool {
        self == Self::Push
    }
}

/// Estado visible del push de una playlist y cuenta.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushStatus {
    #[default]
    Idle,
    Pending,
    InProgress,
    Error,
    Synced,
}

impl PushStatus {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "idle" => Some(Self::Idle),
            "pending" => Some(Self::Pending),
            "in_progress" => Some(Self::InProgress),
            "error" => Some(Self::Error),
            "synced" => Some(Self::Synced),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::Error => "error",
            Self::Synced => "synced",
        }
    }
}

/// Una fila de `playlist_push_state` tal como la lee la UI.
#[derive(Debug, Clone, PartialEq, Eq, FromRow, Serialize, Deserialize)]
pub struct PlaylistPushState {
    pub playlist_id: i64,
    pub account_id: i64,
    pub status: String,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
    pub updated_at: String,
}

impl PlaylistPushState {
    pub fn status_kind(&self) -> PushStatus {
        PushStatus::parse(&self.status).unwrap_or_default()
    }
}

/// Una fila de la cola de reintentos.
#[derive(Debug, Clone, PartialEq, Eq, FromRow, Serialize, Deserialize)]
pub struct PushQueueEntry {
    pub id: i64,
    pub playlist_id: i64,
    pub account_id: i64,
    pub attempts: i64,
    pub next_attempt_at: String,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Opt-in y modo de conflicto de una fuente concreta. La fuente se identifica
/// por (playlist, cuenta), que es la identidad de `playlist_sources` para una
/// cuenta (`service_playlist_id` es único dentro de ella).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PushEligibility {
    pub playlist_mode: PushMode,
    pub source_mode: PushMode,
    pub conflict_mode: PlaylistConflictMode,
}

impl PushEligibility {
    /// Hay opt-in en los dos niveles y el modo de conflicto admite escritura.
    pub fn allows_push(self) -> bool {
        self.playlist_mode.is_push()
            && self.source_mode.is_push()
            && self.conflict_mode != PlaylistConflictMode::ProviderWins
    }
}

fn parse_mode(value: &str) -> Result<PushMode, String> {
    PushMode::parse(value).ok_or_else(|| format!("modo de push desconocido: {value}"))
}

/// Modo de la playlist. Una playlist inexistente se trata como `off`: el
/// esquema garantiza el default y leer no debe inventar permiso.
pub async fn get_playlist_push_mode(db: &SqlitePool, playlist_id: i64) -> Result<PushMode, String> {
    let value: Option<String> = sqlx::query_scalar("SELECT push_mode FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Failed to read playlist push mode: {e}"))?;
    value
        .as_deref()
        .map(parse_mode)
        .transpose()
        .map(Option::unwrap_or_default)
}

/// Modo de la fuente (playlist, cuenta). `None` si la fuente no existe.
pub async fn get_source_push_mode(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<Option<PushMode>, String> {
    let value: Option<String> = sqlx::query_scalar(
        "SELECT push_mode FROM playlist_sources WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read source push mode: {e}"))?;
    value.as_deref().map(parse_mode).transpose()
}

/// Persiste el opt-in de la playlist. Al apagarlo retira toda la cola de esa
/// playlist para que un `off` no deje trabajo que pueda dispararse después.
/// Devuelve `false` si la playlist no existe.
pub async fn set_playlist_push_mode(
    db: &SqlitePool,
    playlist_id: i64,
    mode: PushMode,
) -> Result<bool, String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open playlist push mode transaction: {e}"))?;

    let updated = sqlx::query(
        "UPDATE playlists SET push_mode = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
    )
    .bind(mode.as_str())
    .bind(playlist_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to persist playlist push mode: {e}"))?
    .rows_affected();

    if updated == 0 {
        tx.rollback()
            .await
            .map_err(|e| format!("Failed to roll back playlist push mode: {e}"))?;
        return Ok(false);
    }

    if !mode.is_push() {
        sqlx::query("DELETE FROM playlist_push_queue WHERE playlist_id = ?")
            .bind(playlist_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to drop playlist push queue: {e}"))?;
        sqlx::query(
            "UPDATE playlist_push_state
             SET status = 'idle', last_error = NULL, updated_at = CURRENT_TIMESTAMP
             WHERE playlist_id = ?",
        )
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to reset playlist push state: {e}"))?;
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist push mode: {e}"))?;
    Ok(true)
}

/// Persiste el opt-in de una fuente. Al apagarlo retira solo el trabajo de esa
/// playlist y cuenta. Devuelve `false` si la fuente no existe.
pub async fn set_source_push_mode(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    mode: PushMode,
) -> Result<bool, String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open source push mode transaction: {e}"))?;

    let updated = sqlx::query(
        "UPDATE playlist_sources SET push_mode = ?
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(mode.as_str())
    .bind(playlist_id)
    .bind(account_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to persist source push mode: {e}"))?
    .rows_affected();

    if updated == 0 {
        tx.rollback()
            .await
            .map_err(|e| format!("Failed to roll back source push mode: {e}"))?;
        return Ok(false);
    }

    if !mode.is_push() {
        sqlx::query("DELETE FROM playlist_push_queue WHERE playlist_id = ? AND account_id = ?")
            .bind(playlist_id)
            .bind(account_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| format!("Failed to drop source push queue: {e}"))?;
        sqlx::query(
            "UPDATE playlist_push_state
             SET status = 'idle', last_error = NULL, updated_at = CURRENT_TIMESTAMP
             WHERE playlist_id = ? AND account_id = ?",
        )
        .bind(playlist_id)
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to reset source push state: {e}"))?;
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit source push mode: {e}"))?;
    Ok(true)
}

/// Opt-in y modo de conflicto vigentes. `None` si la playlist está borrada o
/// la cuenta no tiene fuente para esa playlist.
pub async fn push_eligibility(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<Option<PushEligibility>, String> {
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT p.push_mode, ps.push_mode, p.conflict_mode
         FROM playlists p
         JOIN playlist_sources ps ON ps.playlist_id = p.id
         WHERE p.id = ? AND ps.account_id = ? AND p.deleted_at IS NULL",
    )
    .bind(playlist_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read push eligibility: {e}"))?;

    let Some((playlist_mode, source_mode, conflict_mode)) = row else {
        return Ok(None);
    };

    Ok(Some(PushEligibility {
        playlist_mode: parse_mode(&playlist_mode)?,
        source_mode: parse_mode(&source_mode)?,
        // Un valor ilegible no se interpreta como permiso: cae en «gana el
        // proveedor», que es el default del esquema y no escribe.
        conflict_mode: PlaylistConflictMode::parse(&conflict_mode).unwrap_or_default(),
    }))
}

/// Encola un push para (playlist, cuenta). Rechaza con un mensaje explícito
/// cuando falta cualquiera de los opt-in, cuando no hay fuente o cuando el
/// modo de conflicto es de solo lectura. Repetir la llamada no duplica la
/// fila: conserva los intentos y adelanta el próximo intento si procede.
pub async fn enqueue_push(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    next_attempt_at: Option<&str>,
) -> Result<(), String> {
    let eligibility = push_eligibility(db, playlist_id, account_id)
        .await?
        .ok_or_else(|| {
            format!("no hay fuente de push para la playlist {playlist_id} y la cuenta {account_id}")
        })?;

    if !eligibility.playlist_mode.is_push() {
        return Err("la playlist no tiene el push activado".to_string());
    }
    if !eligibility.source_mode.is_push() {
        return Err("la fuente no tiene el push activado".to_string());
    }
    if !eligibility.allows_push() {
        return Err("el modo de conflicto no permite escribir en el proveedor".to_string());
    }

    let state = get_push_state(db, playlist_id, account_id).await?;
    if state
        .as_ref()
        .is_some_and(|state| is_orphan_error(state.last_error.as_deref()))
    {
        return Err(
            "la playlist está huérfana: el proveedor ya no la tiene; reponer el push con \
             confirmación explícita antes de volver a encolar"
                .to_string(),
        );
    }

    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open push enqueue transaction: {e}"))?;

    sqlx::query(
        "INSERT INTO playlist_push_queue (playlist_id, account_id, next_attempt_at)
         VALUES (?, ?, COALESCE(?, CURRENT_TIMESTAMP))
         ON CONFLICT(playlist_id, account_id) DO UPDATE SET
             next_attempt_at = MIN(playlist_push_queue.next_attempt_at, excluded.next_attempt_at),
             updated_at = CURRENT_TIMESTAMP",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(next_attempt_at)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to enqueue push: {e}"))?;

    sqlx::query(
        "INSERT INTO playlist_push_state (playlist_id, account_id, status)
         VALUES (?, ?, 'pending')
         ON CONFLICT(playlist_id, account_id) DO UPDATE SET
             status = 'pending',
             updated_at = CURRENT_TIMESTAMP",
    )
    .bind(playlist_id)
    .bind(account_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to mark push pending: {e}"))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit push enqueue: {e}"))?;
    Ok(())
}

/// Reintento manual desde la ficha (#422): devuelve el trabajo al frente con
/// el presupuesto de intentos intacto. No empuja desde aquí; el gateway lo
/// reclama como cualquier otro pendiente. Mantiene `last_synced_at` como
/// historial y rechaza el push huérfano igual que [`enqueue_push`].
pub async fn retry_push(db: &SqlitePool, playlist_id: i64, account_id: i64) -> Result<(), String> {
    let eligibility = push_eligibility(db, playlist_id, account_id)
        .await?
        .ok_or_else(|| {
            format!("no hay fuente de push para la playlist {playlist_id} y la cuenta {account_id}")
        })?;

    if !eligibility.playlist_mode.is_push() {
        return Err("la playlist no tiene el push activado".to_string());
    }
    if !eligibility.source_mode.is_push() {
        return Err("la fuente no tiene el push activado".to_string());
    }
    if !eligibility.allows_push() {
        return Err("el modo de conflicto no permite escribir en el proveedor".to_string());
    }

    let state = get_push_state(db, playlist_id, account_id).await?;
    if state
        .as_ref()
        .is_some_and(|state| is_orphan_error(state.last_error.as_deref()))
    {
        return Err(
            "la playlist está huérfana: el proveedor ya no la tiene; apagar y reactivar el \
             push antes de reintentar"
                .to_string(),
        );
    }

    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open push retry transaction: {e}"))?;

    sqlx::query(
        "INSERT INTO playlist_push_queue (playlist_id, account_id, attempts, next_attempt_at)
         VALUES (?, ?, 0, CURRENT_TIMESTAMP)
         ON CONFLICT(playlist_id, account_id) DO UPDATE SET
             attempts = 0,
             next_attempt_at = CURRENT_TIMESTAMP,
             last_error = NULL,
             updated_at = CURRENT_TIMESTAMP",
    )
    .bind(playlist_id)
    .bind(account_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to requeue push: {e}"))?;

    sqlx::query(
        "INSERT INTO playlist_push_state (playlist_id, account_id, status)
         VALUES (?, ?, 'pending')
         ON CONFLICT(playlist_id, account_id) DO UPDATE SET
             status = 'pending',
             last_error = NULL,
             updated_at = CURRENT_TIMESTAMP",
    )
    .bind(playlist_id)
    .bind(account_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to mark push pending after retry: {e}"))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit push retry: {e}"))?;
    Ok(())
}

/// Reclama el próximo push vencido (`next_attempt_at <= now`) que siga siendo
/// elegible y lo marca `in_progress`. Las filas cuya playlist perdió el opt-in
/// o pasó a `gana_proveedor` se ignoran sin borrarse. Un trabajo en curso no se
/// vuelve a reclamar durante 15 minutos; pasado ese plazo se considera huérfano
/// (el gateway pudo caerse antes de registrar el resultado) y vuelve a estar
/// disponible.
pub async fn claim_next_push(db: &SqlitePool, now: &str) -> Result<Option<PushQueueEntry>, String> {
    claim_next_push_filtered(db, now, None).await
}

/// Igual que [`claim_next_push`], limitado a una cuenta. PL07b empuja con un
/// cliente por cuenta y no debe reclamar trabajo que su proveedor no puede
/// ejecutar.
pub async fn claim_next_push_for_account(
    db: &SqlitePool,
    account_id: i64,
    now: &str,
) -> Result<Option<PushQueueEntry>, String> {
    claim_next_push_filtered(db, now, Some(account_id)).await
}

async fn claim_next_push_filtered(
    db: &SqlitePool,
    now: &str,
    account_id: Option<i64>,
) -> Result<Option<PushQueueEntry>, String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open push claim transaction: {e}"))?;

    let entry = sqlx::query_as::<_, PushQueueEntry>(
        "SELECT q.id, q.playlist_id, q.account_id, q.attempts, q.next_attempt_at,
                q.last_error, q.created_at, q.updated_at
         FROM playlist_push_queue q
         JOIN playlists p ON p.id = q.playlist_id
         JOIN playlist_sources ps
              ON ps.playlist_id = q.playlist_id AND ps.account_id = q.account_id
         WHERE q.next_attempt_at <= ?1
           AND (?2 IS NULL OR q.account_id = ?2)
           AND p.push_mode = 'push'
           AND ps.push_mode = 'push'
           AND p.conflict_mode IN ('editable', 'gana_local')
           AND p.deleted_at IS NULL
           AND NOT EXISTS (
               SELECT 1 FROM playlist_push_state orphan
               WHERE orphan.playlist_id = q.playlist_id
                 AND orphan.account_id = q.account_id
                 AND orphan.last_error LIKE 'huérfana:%')
           AND NOT EXISTS (
               SELECT 1 FROM playlist_push_state s
               WHERE s.playlist_id = q.playlist_id
                 AND s.account_id = q.account_id
                 AND s.status = 'in_progress'
                 AND s.updated_at > datetime(?1, '-15 minutes'))
         ORDER BY q.next_attempt_at, q.id
         LIMIT 1",
    )
    .bind(now)
    .bind(account_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("Failed to claim due push: {e}"))?;

    if let Some(entry) = &entry {
        sqlx::query(
            "INSERT INTO playlist_push_state (playlist_id, account_id, status)
             VALUES (?, ?, 'in_progress')
             ON CONFLICT(playlist_id, account_id) DO UPDATE SET
                 status = 'in_progress',
                 updated_at = CURRENT_TIMESTAMP",
        )
        .bind(entry.playlist_id)
        .bind(entry.account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to mark push in progress: {e}"))?;
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit push claim: {e}"))?;
    Ok(entry)
}

/// El push terminó: retira la fila de la cola y deja el estado `synced` con la
/// fecha de la sincronización.
pub async fn mark_push_succeeded(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    synced_at: Option<&str>,
) -> Result<(), String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open push success transaction: {e}"))?;

    sqlx::query("DELETE FROM playlist_push_queue WHERE playlist_id = ? AND account_id = ?")
        .bind(playlist_id)
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to drop succeeded push: {e}"))?;

    sqlx::query(
        "INSERT INTO playlist_push_state
             (playlist_id, account_id, status, last_synced_at, last_error)
         VALUES (?, ?, 'synced', COALESCE(?, CURRENT_TIMESTAMP), NULL)
         ON CONFLICT(playlist_id, account_id) DO UPDATE SET
             status = 'synced',
             last_synced_at = COALESCE(?, CURRENT_TIMESTAMP),
             last_error = NULL,
             updated_at = CURRENT_TIMESTAMP",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(synced_at)
    .bind(synced_at)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to record push success: {e}"))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit push success: {e}"))?;
    Ok(())
}

/// El push falló: suma un intento, fija el próximo intento y conserva el
/// último error. La fila se crea si el trabajo ya no estaba en la cola, para
/// que un fallo nunca se pierda.
pub async fn mark_push_failed(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    error: &str,
    next_attempt_at: &str,
) -> Result<(), String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open push failure transaction: {e}"))?;

    sqlx::query(
        "INSERT INTO playlist_push_queue
             (playlist_id, account_id, attempts, next_attempt_at, last_error)
         VALUES (?, ?, 1, ?, ?)
         ON CONFLICT(playlist_id, account_id) DO UPDATE SET
             attempts = playlist_push_queue.attempts + 1,
             next_attempt_at = excluded.next_attempt_at,
             last_error = excluded.last_error,
             updated_at = CURRENT_TIMESTAMP",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(next_attempt_at)
    .bind(error)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to record push failure: {e}"))?;

    sqlx::query(
        "INSERT INTO playlist_push_state (playlist_id, account_id, status, last_error)
         VALUES (?, ?, 'error', ?)
         ON CONFLICT(playlist_id, account_id) DO UPDATE SET
             status = 'error',
             last_error = excluded.last_error,
             updated_at = CURRENT_TIMESTAMP",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(error)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to mark push error: {e}"))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit push failure: {e}"))?;
    Ok(())
}

/// El push no se reintenta: retira la fila de la cola y deja el error visible
/// para que la ficha muestre por qué no se va a volver a intentar solo.
pub async fn mark_push_given_up(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    error: &str,
) -> Result<(), String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open push give-up transaction: {e}"))?;

    sqlx::query("DELETE FROM playlist_push_queue WHERE playlist_id = ? AND account_id = ?")
        .bind(playlist_id)
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to drop given-up push: {e}"))?;

    sqlx::query(
        "INSERT INTO playlist_push_state (playlist_id, account_id, status, last_error)
         VALUES (?, ?, 'error', ?)
         ON CONFLICT(playlist_id, account_id) DO UPDATE SET
             status = 'error',
             last_error = excluded.last_error,
             updated_at = CURRENT_TIMESTAMP",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(error)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to record push give-up: {e}"))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit push give-up: {e}"))?;
    Ok(())
}

/// El proveedor ya no tiene la playlist: la local se conserva, se avisa y no
/// se vuelve a empujar hasta que el usuario reinicie el modo del push.
pub async fn mark_push_orphaned(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    error: &str,
) -> Result<(), String> {
    let message = if error.starts_with(ORPHAN_ERROR_PREFIX) {
        error.to_string()
    } else {
        format!("{ORPHAN_ERROR_PREFIX}{error}")
    };
    mark_push_given_up(db, playlist_id, account_id, &message).await
}

/// El proveedor volvió a listar la playlist: retira SOLO la marca de huérfana.
/// Un error de push que no sea de huérfana, o un `synced` con su fecha, no se
/// toca; un pull correcto no debe inventar un estado de push.
pub async fn clear_push_orphan(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<(), String> {
    sqlx::query(
        "UPDATE playlist_push_state
         SET status = 'idle', last_error = NULL, updated_at = CURRENT_TIMESTAMP
         WHERE playlist_id = ? AND account_id = ? AND last_error LIKE ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(format!("{ORPHAN_ERROR_PREFIX}%"))
    .execute(db)
    .await
    .map_err(|e| format!("Failed to clear playlist orphan mark: {e}"))?;
    Ok(())
}

/// Un trabajo reclamado dejó de ser elegible antes de escribir (modo apagado,
/// playlist borrada o paso a `gana_proveedor`): se retira sin retry.
pub async fn release_push_claim(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<(), String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to open push release transaction: {e}"))?;

    sqlx::query("DELETE FROM playlist_push_queue WHERE playlist_id = ? AND account_id = ?")
        .bind(playlist_id)
        .bind(account_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to release claimed push: {e}"))?;

    sqlx::query(
        "UPDATE playlist_push_state
         SET status = 'idle', last_error = NULL, updated_at = CURRENT_TIMESTAMP
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to reset released push state: {e}"))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit push release: {e}"))?;
    Ok(())
}

/// Estado de push de una playlist y cuenta, si ya existe una fila.
pub async fn get_push_state(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<Option<PlaylistPushState>, String> {
    sqlx::query_as::<_, PlaylistPushState>(
        "SELECT playlist_id, account_id, status, last_synced_at, last_error, updated_at
         FROM playlist_push_state
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read push state: {e}"))
}

/// Estados de todas las cuentas de una playlist, para la ficha.
pub async fn list_push_states(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<Vec<PlaylistPushState>, String> {
    sqlx::query_as::<_, PlaylistPushState>(
        "SELECT playlist_id, account_id, status, last_synced_at, last_error, updated_at
         FROM playlist_push_state
         WHERE playlist_id = ?
         ORDER BY account_id",
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to list push states: {e}"))
}

/// Fila de la cola de una playlist y cuenta, si hay trabajo pendiente.
pub async fn get_queue_entry(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<Option<PushQueueEntry>, String> {
    sqlx::query_as::<_, PushQueueEntry>(
        "SELECT id, playlist_id, account_id, attempts, next_attempt_at,
                last_error, created_at, updated_at
         FROM playlist_push_queue
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read push queue entry: {e}"))
}

#[cfg(test)]
#[path = "playlist_push_tests.rs"]
mod tests;

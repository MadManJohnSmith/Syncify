//! Journal de migración y undo best-effort (M07a, #425).
//!
//! El journal (`migration_journal`, migración 0124) guarda una fila por objeto
//! de destino que un job tocó: favorito de pista, álbum o artista, playlist o
//! pista dentro de una playlist, con la cuenta en la que se escribió y si ya
//! estaba antes del job. El motor de migración (`commands::migration`) la
//! escribe antes de cerrar cada ítem, así que un resume la repite sin duplicar.
//!
//! El undo se calcula solo sobre lo que el job creó (`preexisting = 0`): lo
//! preexistente y lo de membresía previa desconocida quedan fuera del plan
//! aunque el journal lo haya visto. Cada intento deja su resultado por ítem en
//! la fila (`undone`, `undo_failed` con su error, `undo_unsupported` cuando el
//! proveedor no permite quitar esa clase de objeto) y el informe lo agrega.
//!
//! Sin IPC ni UI: los comandos y la vista van en M07b, que construye el
//! [`UndoGateway`] real sobre los clientes de la cuenta de destino.

use serde::Serialize;
use sqlx::SqlitePool;

/// Colección de destino de una fila del journal; el texto es el de la columna
/// `collection` de 0124.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum JournalCollection {
    Tracks,
    Albums,
    Artists,
    Playlists,
    PlaylistTracks,
}

impl JournalCollection {
    /// Human-readable lowercase label for user-facing messages.
    pub fn display_label(self) -> &'static str {
        match self {
            JournalCollection::Tracks => "favorite track",
            JournalCollection::Albums => "favorite album",
            JournalCollection::Artists => "followed artist",
            JournalCollection::Playlists => "playlist",
            JournalCollection::PlaylistTracks => "playlist track",
        }
    }

    /// Orden de deshacer: el contenido de una playlist sale antes que la
    /// playlist y las playlists antes que los favoritos sueltos.
    fn undo_rank(self) -> u8 {
        match self {
            JournalCollection::PlaylistTracks => 0,
            JournalCollection::Playlists => 1,
            JournalCollection::Tracks => 2,
            JournalCollection::Albums => 3,
            JournalCollection::Artists => 4,
        }
    }
}

/// Lo que el job sabe del objeto antes de su escritura.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Preexistence {
    /// El job lo creó: es lo único que el undo puede quitar.
    Created,
    /// Ya estaba en el destino; el undo nunca lo toca.
    Preexisting,
    /// El job no leyó la membresía previa (pista añadida a una playlist que ya
    /// existía); el undo tampoco lo toca, porque podría ser del usuario.
    Unknown,
}

impl Preexistence {
    fn to_column(self) -> Option<i64> {
        match self {
            Preexistence::Created => Some(0),
            Preexistence::Preexisting => Some(1),
            Preexistence::Unknown => None,
        }
    }

    fn from_column(value: Option<i64>) -> Self {
        match value {
            Some(0) => Preexistence::Created,
            Some(_) => Preexistence::Preexisting,
            None => Preexistence::Unknown,
        }
    }
}

/// Estado de una fila: `active` tal y como la registró el job, y el resultado
/// del último undo intentado sobre ella.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(rename_all = "snake_case")]
pub enum JournalState {
    Active,
    Undone,
    UndoFailed,
    UndoUnsupported,
}

/// Una escritura del motor en el destino, tal y como se registra.
#[derive(Debug, Clone)]
pub struct NewJournalEntry<'a> {
    pub job_id: &'a str,
    pub item_id: Option<i64>,
    pub destination_service: &'a str,
    pub destination_account_id: Option<i64>,
    pub collection: JournalCollection,
    /// Playlist que contiene el objeto; solo para `PlaylistTracks`.
    pub container_id: Option<&'a str>,
    pub destination_id: &'a str,
    pub preexistence: Preexistence,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JournalEntry {
    pub id: i64,
    pub job_id: String,
    pub item_id: Option<i64>,
    pub destination_service: String,
    pub destination_account_id: Option<i64>,
    pub collection: JournalCollection,
    pub container_id: Option<String>,
    pub destination_id: String,
    pub preexistence: Preexistence,
    pub state: JournalState,
    pub undo_error: Option<String>,
    pub undo_attempted_at: Option<String>,
    pub created_at: String,
}

#[derive(sqlx::FromRow)]
struct JournalRow {
    id: i64,
    job_id: String,
    item_id: Option<i64>,
    destination_service: String,
    destination_account_id: Option<i64>,
    collection: JournalCollection,
    container_id: String,
    destination_id: String,
    preexisting: Option<i64>,
    state: JournalState,
    undo_error: Option<String>,
    undo_attempted_at: Option<String>,
    created_at: String,
}

impl From<JournalRow> for JournalEntry {
    fn from(row: JournalRow) -> Self {
        JournalEntry {
            id: row.id,
            job_id: row.job_id,
            item_id: row.item_id,
            destination_service: row.destination_service,
            destination_account_id: row.destination_account_id,
            collection: row.collection,
            container_id: (!row.container_id.is_empty()).then_some(row.container_id),
            destination_id: row.destination_id,
            preexistence: Preexistence::from_column(row.preexisting),
            state: row.state,
            undo_error: row.undo_error,
            undo_attempted_at: row.undo_attempted_at,
            created_at: row.created_at,
        }
    }
}

const JOURNAL_COLUMNS: &str = "id, job_id, item_id, destination_service, destination_account_id, \
     collection, container_id, destination_id, preexisting, state, undo_error, \
     CAST(undo_attempted_at AS TEXT) AS undo_attempted_at, \
     CAST(created_at AS TEXT) AS created_at";

/// Registra una escritura del job. Idempotente por (job, colección,
/// contenedor, id de destino): si la fila ya existe se conserva la primera
/// observación, así que lo que el job creó no pasa a preexistente al verlo
/// otra vez, y lo que vio como preexistente nunca se vuelve deshacible.
/// Devuelve el id de la fila del journal.
pub async fn record_journal_entry(
    db: &SqlitePool,
    entry: &NewJournalEntry<'_>,
) -> Result<i64, String> {
    let container = match (entry.collection, entry.container_id) {
        (JournalCollection::PlaylistTracks, Some(container)) if !container.is_empty() => container,
        (JournalCollection::PlaylistTracks, _) => {
            return Err(format!(
                "Journal entry for job {} needs the playlist that contains '{}'",
                entry.job_id, entry.destination_id
            ))
        }
        (_, None) => "",
        (collection, Some(_)) => {
            return Err(format!(
                "Journal entry for job {}: {:?} items have no container",
                entry.job_id, collection
            ))
        }
    };
    if entry.destination_id.is_empty() {
        return Err(format!(
            "Journal entry for job {} has an empty destination id",
            entry.job_id
        ));
    }
    sqlx::query_scalar(
        r#"INSERT INTO migration_journal
               (job_id, item_id, destination_service, destination_account_id,
                collection, container_id, destination_id, preexisting)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT (job_id, collection, container_id, destination_id) DO UPDATE
               SET item_id = COALESCE(migration_journal.item_id, excluded.item_id)
           RETURNING id"#,
    )
    .bind(entry.job_id)
    .bind(entry.item_id)
    .bind(entry.destination_service)
    .bind(entry.destination_account_id)
    .bind(entry.collection)
    .bind(container)
    .bind(entry.destination_id)
    .bind(entry.preexistence.to_column())
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to record migration journal entry: {}", e))
}

/// El journal de un job en orden de registro.
pub async fn list_journal(db: &SqlitePool, job_id: &str) -> Result<Vec<JournalEntry>, String> {
    let rows: Vec<JournalRow> = sqlx::query_as(&format!(
        "SELECT {JOURNAL_COLUMNS} FROM migration_journal WHERE job_id = ? ORDER BY id"
    ))
    .bind(job_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read migration journal: {}", e))?;
    Ok(rows.into_iter().map(JournalEntry::from).collect())
}

/// Lo que el último undo no pudo quitar, por ítem: rechazos del proveedor
/// (`undo_failed`) y colecciones que no permite deshacer (`undo_unsupported`).
pub async fn list_undo_failures(
    db: &SqlitePool,
    job_id: &str,
) -> Result<Vec<JournalEntry>, String> {
    let rows: Vec<JournalRow> = sqlx::query_as(&format!(
        "SELECT {JOURNAL_COLUMNS} FROM migration_journal
         WHERE job_id = ? AND state IN ('undo_failed', 'undo_unsupported')
         ORDER BY id"
    ))
    .bind(job_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read migration undo failures: {}", e))?;
    Ok(rows.into_iter().map(JournalEntry::from).collect())
}

/// Por qué una fila del journal no entra en el undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UndoSkipReason {
    /// Ya estaba en el destino antes del job.
    Preexisting,
    /// El job no sabe si ya estaba: no se arriesga a quitar algo del usuario.
    UnknownPreexistence,
    /// Un undo anterior ya lo quitó.
    AlreadyUndone,
    /// La cuenta en la que se escribió ya no existe; no se deshace en otra.
    AccountMissing,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SkippedUndoEntry {
    pub entry: JournalEntry,
    pub reason: UndoSkipReason,
}

/// Undo preparado para un job: lo que se intentará quitar, en orden, y lo que
/// queda fuera con su motivo.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UndoPlan {
    pub job_id: String,
    pub to_undo: Vec<JournalEntry>,
    pub skipped: Vec<SkippedUndoEntry>,
}

/// Calcula el undo de un job sin escribir nada. Entran solo las filas que el
/// job creó, con cuenta conocida y aún no deshechas; las que fallaron o no se
/// soportaban en un intento anterior vuelven a entrar. Un job todavía en
/// marcha no se deshace: su journal no está cerrado.
pub async fn prepare_undo(db: &SqlitePool, job_id: &str) -> Result<UndoPlan, String> {
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM migration_jobs WHERE id = ?")
            .bind(job_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Failed to read migration job {}: {}", job_id, e))?;
    match status.as_deref() {
        None => return Err(format!("Migration job {} not found", job_id)),
        Some("pending") | Some("running") => {
            return Err(format!(
                "Migration job {} is still running; undo needs a finished job",
                job_id
            ))
        }
        Some(_) => {}
    }

    let mut to_undo = Vec::new();
    let mut skipped = Vec::new();
    for entry in list_journal(db, job_id).await? {
        let reason = match (entry.preexistence, entry.state) {
            (Preexistence::Preexisting, _) => Some(UndoSkipReason::Preexisting),
            (Preexistence::Unknown, _) => Some(UndoSkipReason::UnknownPreexistence),
            (Preexistence::Created, JournalState::Undone) => Some(UndoSkipReason::AlreadyUndone),
            (Preexistence::Created, _) if entry.destination_account_id.is_none() => {
                Some(UndoSkipReason::AccountMissing)
            }
            (Preexistence::Created, _) => None,
        };
        match reason {
            Some(reason) => skipped.push(SkippedUndoEntry { entry, reason }),
            None => to_undo.push(entry),
        }
    }
    to_undo.sort_by_key(|entry| (entry.collection.undo_rank(), entry.id));
    Ok(UndoPlan {
        job_id: job_id.to_string(),
        to_undo,
        skipped,
    })
}

/// Costura de borrado en el destino. M07b la implementa sobre los clientes de
/// la cuenta del job; los tests inyectan un falso.
pub trait UndoGateway: Send + Sync {
    /// Servicio y cuenta a los que pertenece el cliente: el undo rechaza
    /// ejecutar filas escritas en otra cuenta.
    fn destination_service(&self) -> &str;
    fn destination_account_id(&self) -> i64;

    /// Si el proveedor permite quitar objetos de esta colección.
    fn supports(&self, collection: JournalCollection) -> bool;

    /// Quita un objeto creado por el job.
    fn remove(
        &self,
        entry: &JournalEntry,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send;
}

/// Resultado de un intento sobre una fila.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UndoItemOutcome {
    pub journal_id: i64,
    pub collection: JournalCollection,
    pub destination_id: String,
    pub state: JournalState,
    pub error: Option<String>,
}

/// Informe agregado de un undo, con el detalle por ítem.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct UndoReport {
    pub job_id: String,
    pub undone: usize,
    pub failed: usize,
    pub unsupported: usize,
    pub skipped_preexisting: usize,
    pub skipped_unknown: usize,
    pub skipped_already_undone: usize,
    pub skipped_account_missing: usize,
    pub items: Vec<UndoItemOutcome>,
}

async fn record_undo_outcome(
    db: &SqlitePool,
    journal_id: i64,
    state: JournalState,
    error: Option<&str>,
) -> Result<(), String> {
    let result = sqlx::query(
        "UPDATE migration_journal
         SET state = ?, undo_error = ?, undo_attempted_at = CURRENT_TIMESTAMP
         WHERE id = ?",
    )
    .bind(state)
    .bind(error)
    .bind(journal_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to record undo outcome: {}", e))?;
    if result.rows_affected() != 1 {
        return Err(format!(
            "Migration journal entry {} disappeared while recording its undo",
            journal_id
        ));
    }
    Ok(())
}

/// Ejecuta el undo de un job con `gateway`. Antes de tocar el destino
/// comprueba que todas las filas del plan pertenecen a la cuenta del gateway;
/// si no, no quita nada. Después intenta cada fila una vez, guarda su
/// resultado y sigue con la siguiente: un rechazo del proveedor no corta el
/// resto (best-effort).
pub async fn execute_undo<G: UndoGateway>(
    db: &SqlitePool,
    job_id: &str,
    gateway: &G,
) -> Result<UndoReport, String> {
    let plan = prepare_undo(db, job_id).await?;
    if let Some(foreign) = plan.to_undo.iter().find(|entry| {
        entry.destination_service != gateway.destination_service()
            || entry.destination_account_id != Some(gateway.destination_account_id())
    }) {
        return Err(format!(
            "Undo of job {} needs {} account {:?}, not {} account {}",
            job_id,
            foreign.destination_service,
            foreign.destination_account_id,
            gateway.destination_service(),
            gateway.destination_account_id()
        ));
    }

    let mut report = UndoReport {
        job_id: job_id.to_string(),
        ..UndoReport::default()
    };
    for skipped in &plan.skipped {
        match skipped.reason {
            UndoSkipReason::Preexisting => report.skipped_preexisting += 1,
            UndoSkipReason::UnknownPreexistence => report.skipped_unknown += 1,
            UndoSkipReason::AlreadyUndone => report.skipped_already_undone += 1,
            UndoSkipReason::AccountMissing => report.skipped_account_missing += 1,
        }
    }

    for entry in &plan.to_undo {
        let (state, error) = if !gateway.supports(entry.collection) {
            report.unsupported += 1;
            (
                JournalState::UndoUnsupported,
                Some(format!(
                    "{} does not allow removing {} items",
                    entry.destination_service,
                    entry.collection.display_label()
                )),
            )
        } else {
            match gateway.remove(entry).await {
                Ok(()) => {
                    report.undone += 1;
                    (JournalState::Undone, None)
                }
                // Un rechazo de cuenta corta el deshacer; lo que falta se
                // queda como estaba para repetirlo.
                Err(error)
                    if crate::services::session_verdict::stopped_service(&error).is_some() =>
                {
                    return Err(format!(
                        "Undo stopped after {} items; the rest is unchanged. {error}",
                        report.undone
                    ));
                }
                Err(error) => {
                    tracing::warn!(
                        "Undo of migration job {}: could not remove {:?} '{}': {}",
                        job_id,
                        entry.collection,
                        entry.destination_id,
                        error
                    );
                    report.failed += 1;
                    (JournalState::UndoFailed, Some(error))
                }
            }
        };
        record_undo_outcome(db, entry.id, state, error.as_deref()).await?;
        report.items.push(UndoItemOutcome {
            journal_id: entry.id,
            collection: entry.collection,
            destination_id: entry.destination_id.clone(),
            state,
            error,
        });
    }
    Ok(report)
}

#[cfg(test)]
#[path = "migration_journal_tests.rs"]
mod tests;

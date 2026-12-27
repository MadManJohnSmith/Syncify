//! Acciones por lotes de la biblioteca — L05 (issue #102, spec #96).
//!
//! La selección tiene DOS modos explícitos y no se confunden entre sí:
//!
//! - [`LibrarySelection::Ids`]: los ids que el usuario marcó, tal cual;
//! - [`LibrarySelection::Filter`]: «todo el filtro» + exclusiones. El servidor
//!   resuelve el filtro completo (no la página cargada) y descarta las
//!   exclusiones antes de contar.
//!
//! [`preview_library_action_inner`] devuelve el recuento elegible y los motivos
//! de omisión agregados por acción. [`run_library_action_inner`] vuelve a
//! resolver la selección y vuelve a evaluar la elegibilidad: si el sync cambió
//! la biblioteca entre la vista previa y la ejecución, manda el estado nuevo y
//! `recalculated` lo declara. Nunca se actúa sobre los números que trae la UI.
//!
//! La ejecución va en bloques de [`LIBRARY_ACTION_BLOCK_SIZE`] con UNA
//! transacción por bloque. Un bloque fallido se revierte entero y no impide los
//! siguientes; su recuento va a `failed` y el resumen conserva el error del
//! bloque. Ni la clasificación ni la escritura son una consulta por pista:
//! cada bloque resuelve sus ids con SQL agregado y una sola escritura por
//! acción (la cola de descargas, el flag de favorito y la playlist son las
//! superficies existentes; no hay una segunda cola).
//!
//! Acciones destructivas (borrar audio, restaurar, tocar cuarentena) quedan
//! representadas solo para rechazarlas con un error explícito: son por pista y
//! con confirmación, nunca por lote ni en «seleccionar todo».
//!
//! Los eventos [`LIBRARY_ACTION_PROGRESS_EVENT`] y
//! [`LIBRARY_ACTION_FINISHED_EVENT`] llevan el agregado por bloque / final, no
//! un evento por pista. El emisor es un trait para que las pruebas de
//! integración recojan los eventos sin Tauri.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{FromRow, QueryBuilder, Sqlite, SqliteConnection, SqlitePool};
use tauri::{Emitter, Runtime, State};

use crate::commands::library_query::{fill_identity_duplicates, filter_where, LibraryQuery};
use crate::commands::queue::normalize_quality_preference;
use crate::services::library_membership::LIBRARY_ADDED_AT_SET_SQL;
use crate::services::metadata_review::{resolve_reviews, MetadataResolution};
use crate::AppState;

/// Tamaño de bloque del runner (criterio del issue #102). Publicado para que
/// las pruebas de bloque/eventos no copien el número.
pub const LIBRARY_ACTION_BLOCK_SIZE: usize = 500;

/// Evento agregado de avance (uno por bloque, no uno por pista).
pub const LIBRARY_ACTION_PROGRESS_EVENT: &str = "library-action-progress";
/// Evento final con el resumen agregado.
pub const LIBRARY_ACTION_FINISHED_EVENT: &str = "library-action-finished";

// ==========================================================================
// Contrato
// ==========================================================================

/// Selección por ids explícitos o por «todo el filtro» con exclusiones.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "mode",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum LibrarySelection {
    /// Ids explícitos: la selección es exactamente esta lista (deduplicada).
    Ids { ids: Vec<i64> },
    /// Todo el filtro del servidor, menos las exclusiones. `offset`/`limit`
    /// del filtro se ignoran: la selección no es la página cargada.
    Filter {
        // En caja: `LibraryQuery` es grande y clippy pide no inflar la variante.
        query: Box<LibraryQuery>,
        #[serde(default)]
        excluded_ids: Vec<i64>,
    },
}

impl LibrarySelection {
    fn mode(&self) -> &'static str {
        match self {
            LibrarySelection::Ids { .. } => "ids",
            LibrarySelection::Filter { .. } => "filter",
        }
    }

    fn excluded_ids(&self) -> &[i64] {
        match self {
            LibrarySelection::Ids { .. } => &[],
            LibrarySelection::Filter { excluded_ids, .. } => excluded_ids,
        }
    }
}

/// Acción por lotes. Las destructivas existen en el contrato solo para
/// devolver un error claro: son operaciones por pista con confirmación.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum LibraryBatchAction {
    /// Encola en la cola de descargas existente. Idempotente: no duplica una
    /// entrada ya encolada/descargándose ni una pista ya descargada.
    QueueDownload {
        #[serde(default)]
        priority: Option<i64>,
        #[serde(default)]
        quality_preference: Option<String>,
        #[serde(default)]
        allow_fallback: Option<bool>,
    },
    /// Marca o desmarca favorito. Con `account_id`, escribe además la
    /// pertenencia por cuenta de forma idempotente (índices únicos de
    /// `library_entries`/`library_memberships`).
    SetFavorite {
        favorite: bool,
        #[serde(default)]
        account_id: Option<i64>,
    },
    /// Añade a una playlist local/sincronizada. Ignora lo que ya está en la
    /// playlist y no duplica pertenencias de playlists con dueño.
    AddToPlaylist { playlist_id: i64 },
    /// Edita en bloque solo los campos presentes en `fields`. Las claves
    /// protegidas (ISRC, MusicBrainz e ids de proveedor) se aceptan en el
    /// contrato pero nunca se escriben: la vista previa las omite con su
    /// motivo. Los campos materiales con una contradicción pendiente de #80
    /// no se pisan a ciegas (ver [`plan_metadata_edit`]).
    EditMetadata {
        #[serde(default)]
        fields: BTreeMap<String, Value>,
    },
    /// Solo por pista (`delete_track_audio`), nunca por lote.
    DeleteAudio,
    /// Solo por pista (restauración de cuarentena, #72/L09).
    Restore,
    /// Solo por pista (tocar cuarentena, #72/L09).
    QuarantineTouch,
}

impl LibraryBatchAction {
    fn id(&self) -> &'static str {
        match self {
            LibraryBatchAction::QueueDownload { .. } => "queue_download",
            LibraryBatchAction::SetFavorite { .. } => "set_favorite",
            LibraryBatchAction::AddToPlaylist { .. } => "add_to_playlist",
            LibraryBatchAction::EditMetadata { .. } => "edit_metadata",
            LibraryBatchAction::DeleteAudio => "delete_audio",
            LibraryBatchAction::Restore => "restore",
            LibraryBatchAction::QuarantineTouch => "quarantine_touch",
        }
    }

    fn label(&self) -> &'static str {
        match self {
            LibraryBatchAction::QueueDownload { .. } => "Add to download queue",
            LibraryBatchAction::SetFavorite { favorite: true, .. } => "Mark as favorite",
            LibraryBatchAction::SetFavorite {
                favorite: false, ..
            } => "Remove from favorites",
            LibraryBatchAction::AddToPlaylist { .. } => "Add to playlist",
            LibraryBatchAction::EditMetadata { .. } => "Edit metadata",
            LibraryBatchAction::DeleteAudio => "Delete audio",
            LibraryBatchAction::Restore => "Restore",
            LibraryBatchAction::QuarantineTouch => "Touch quarantine",
        }
    }

    fn per_track_only(&self) -> bool {
        matches!(
            self,
            LibraryBatchAction::DeleteAudio
                | LibraryBatchAction::Restore
                | LibraryBatchAction::QuarantineTouch
        )
    }

    fn playlist_id(&self) -> Option<i64> {
        match self {
            LibraryBatchAction::AddToPlaylist { playlist_id } => Some(*playlist_id),
            _ => None,
        }
    }
}

/// Motivo de omisión agregado (recuento, no una fila por pista).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LibraryActionOmission {
    /// Clave estable para la UI y las pruebas.
    pub reason: String,
    /// Texto humano del motivo.
    pub message: String,
    pub count: i64,
}

/// Vista previa de una acción: recuento elegible y omisiones agregadas.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryActionPreview {
    pub action: String,
    pub label: String,
    pub selection_mode: String,
    /// Tracks de la selección tras aplicar exclusiones.
    pub total: i64,
    pub eligible: i64,
    pub omitted: i64,
    pub omissions: Vec<LibraryActionOmission>,
}

/// Error de un bloque con su recuento de pistas afectadas.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryActionBlockError {
    pub block: i64,
    pub message: String,
    pub tracks: i64,
}

/// Resumen agregado de una ejecución.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryActionSummary {
    pub action: String,
    pub label: String,
    pub selection_mode: String,
    /// Tracks resueltos por el servidor (tras exclusiones) al ejecutar.
    pub total: i64,
    /// Tracks evaluados. Siempre `succeeded + failed + skipped`.
    pub processed: i64,
    /// Tracks que eran elegibles al ejecutar (recalculado, no el de la UI).
    pub eligible: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub skipped: i64,
    pub omissions: Vec<LibraryActionOmission>,
    pub blocks: i64,
    pub blocks_failed: i64,
    pub errors: Vec<LibraryActionBlockError>,
    /// `true` si los totales esperados por la UI no coinciden con los
    /// resueltos al ejecutar (el sync cambió la biblioteca).
    pub recalculated: bool,
    /// Corazón masivo: lo que llegó a los servicios.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorite_sync: Option<super::FavoritePushTally>,
}

/// Envío que nunca se construye: fija el tipo del «sin servicios».
type NoFavoritePush = fn(String, String, String, bool) -> std::future::Ready<Result<(), String>>;

/// Avance agregado por bloque.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryActionProgress {
    pub action: String,
    pub total: i64,
    pub processed: i64,
    pub succeeded: i64,
    pub failed: i64,
    pub skipped: i64,
    pub blocks_done: i64,
    pub blocks_total: i64,
}

/// Emisor de eventos del runner (AppHandle en producción, callback en tests).
pub trait LibraryActionEmitter: Send + Sync {
    fn emit_progress(&self, event: &LibraryActionProgress);
    fn emit_finished(&self, event: &LibraryActionSummary);
}

impl<R: Runtime> LibraryActionEmitter for tauri::AppHandle<R> {
    fn emit_progress(&self, event: &LibraryActionProgress) {
        if let Err(error) = self.emit(LIBRARY_ACTION_PROGRESS_EVENT, event) {
            tracing::warn!("library-action-progress emit failed: {error}");
        }
    }

    fn emit_finished(&self, event: &LibraryActionSummary) {
        if let Err(error) = self.emit(LIBRARY_ACTION_FINISHED_EVENT, event) {
            tracing::warn!("library-action-finished emit failed: {error}");
        }
    }
}

/// Emisor de pruebas: dos closures, sin runtime de Tauri.
#[allow(dead_code)] // Cubierta por `tests/library_actions_test.rs` (el binario no la construye).
pub struct LibraryActionCallback<F, G>(pub F, pub G);

impl<F, G> LibraryActionEmitter for LibraryActionCallback<F, G>
where
    F: Fn(&LibraryActionProgress) + Send + Sync,
    G: Fn(&LibraryActionSummary) + Send + Sync,
{
    fn emit_progress(&self, event: &LibraryActionProgress) {
        (self.0)(event);
    }

    fn emit_finished(&self, event: &LibraryActionSummary) {
        (self.1)(event);
    }
}

// ==========================================================================
// Comandos IPC
// ==========================================================================

/// Vista previa de una acción por lotes (recuento elegible + omisiones).
#[tauri::command]
pub async fn preview_library_action(
    state: State<'_, AppState>,
    selection: LibrarySelection,
    action: LibraryBatchAction,
) -> Result<LibraryActionPreview, String> {
    preview_library_action_inner(&state.db, &selection, &action).await
}

/// Ejecuta una acción por lotes. `expected_total`/`expected_eligible` son los
/// números de la vista previa; solo se usan para declarar `recalculated`.
#[tauri::command]
pub async fn run_library_action(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    selection: LibrarySelection,
    action: LibraryBatchAction,
    expected_total: Option<i64>,
    expected_eligible: Option<i64>,
) -> Result<LibraryActionSummary, String> {
    // #741: descargar tiene un único camino.
    if matches!(action, LibraryBatchAction::QueueDownload { .. }) {
        return Err("downloads are queued through enqueue_downloads".to_string());
    }
    let push = super::production_favorite_push(state.db.clone());
    run_library_action_with_push(
        &state.db,
        selection,
        action,
        expected_total,
        expected_eligible,
        &app,
        Some(push),
    )
    .await
}

// ==========================================================================
// Vista previa
// ==========================================================================

/// Núcleo testeable de la vista previa (pool, no Tauri).
pub async fn preview_library_action_inner(
    db: &SqlitePool,
    selection: &LibrarySelection,
    action: &LibraryBatchAction,
) -> Result<LibraryActionPreview, String> {
    validate_action(action)?;
    if let Some(playlist_id) = action.playlist_id() {
        ensure_playlist(db, playlist_id).await?;
    }

    let mut tally = PreviewTally::default();
    let mut conn = db
        .acquire()
        .await
        .map_err(|e| format!("preview_library_action: no se pudo abrir conexión: {e}"))?;

    match selection {
        LibrarySelection::Ids { ids } => {
            let ids = normalize_ids(ids, selection.excluded_ids());
            tally.total = ids.len() as i64;
            for chunk in ids.chunks(LIBRARY_ACTION_BLOCK_SIZE) {
                let block = classify_block(&mut conn, action, chunk).await?;
                tally.absorb(block);
            }
        }
        LibrarySelection::Filter {
            query,
            excluded_ids,
        } => {
            let mut query: LibraryQuery = (**query).clone();
            if query.duplicates.is_some() {
                fill_identity_duplicates(&mut conn, &mut query).await?;
            }
            let (where_sql, binds) = filter_where(&query)?;
            tally.total = count_matching(&mut conn, &where_sql, &binds, excluded_ids).await?;
            let mut after_id = 0i64;
            loop {
                let page = filter_ids_page(
                    &mut conn,
                    &where_sql,
                    &binds,
                    excluded_ids,
                    after_id,
                    i64::MAX,
                    LIBRARY_ACTION_BLOCK_SIZE,
                )
                .await?;
                if page.is_empty() {
                    break;
                }
                after_id = *page.last().expect("page no vacía");
                let block = classify_block(&mut conn, action, &page).await?;
                tally.absorb(block);
            }
        }
    }

    Ok(LibraryActionPreview {
        action: action.id().to_string(),
        label: action.label().to_string(),
        selection_mode: selection.mode().to_string(),
        total: tally.total,
        eligible: tally.eligible,
        omitted: tally.omissions.values().sum(),
        omissions: omissions_to_vec(&tally.omissions),
    })
}

#[derive(Default)]
struct PreviewTally {
    total: i64,
    eligible: i64,
    omissions: OmissionCounts,
}

impl PreviewTally {
    fn absorb(&mut self, block: BlockClassification) {
        self.eligible += block.eligible.len() as i64;
        merge_omissions(&mut self.omissions, block.omissions);
    }
}

// ==========================================================================
// Ejecución
// ==========================================================================

/// Núcleo testeable de la ejecución. El emisor permite recoger los eventos
/// agregados en pruebas de integración sin levantar Tauri.
pub async fn run_library_action_inner<E: LibraryActionEmitter + ?Sized>(
    db: &SqlitePool,
    selection: LibrarySelection,
    action: LibraryBatchAction,
    expected_total: Option<i64>,
    expected_eligible: Option<i64>,
    emitter: &E,
) -> Result<LibraryActionSummary, String> {
    run_library_action_with_push(
        db,
        selection,
        action,
        expected_total,
        expected_eligible,
        emitter,
        None::<NoFavoritePush>,
    )
    .await
}

/// [`run_library_action_inner`] que además lleva un corazón masivo a los
/// servicios, ya guardado en local.
pub async fn run_library_action_with_push<E, P, Fut>(
    db: &SqlitePool,
    selection: LibrarySelection,
    action: LibraryBatchAction,
    expected_total: Option<i64>,
    expected_eligible: Option<i64>,
    emitter: &E,
    favorite_push: Option<P>,
) -> Result<LibraryActionSummary, String>
where
    E: LibraryActionEmitter + ?Sized,
    P: Fn(String, String, String, bool) -> Fut,
    Fut: std::future::Future<Output = Result<(), String>>,
{
    validate_action(&action)?;
    if let Some(playlist_id) = action.playlist_id() {
        ensure_playlist(db, playlist_id).await?;
    }

    let action_id = action.id().to_string();
    let action_label = action.label().to_string();
    let selection_mode = selection.mode().to_string();
    let excluded = selection.excluded_ids().to_vec();

    // Materializar la selección en bloques. Para el filtro se fija el máximo
    // id al arrancar: el sync puede añadir pistas con ids mayores a mitad de
    // la ejecución y el resumen no debe crecer bajo los pies del usuario.
    let explicit_ids = match &selection {
        LibrarySelection::Ids { ids } => Some(normalize_ids(ids, &excluded)),
        LibrarySelection::Filter { .. } => None,
    };

    let (total, max_id, where_sql, binds) = match &selection {
        LibrarySelection::Ids { .. } => (
            explicit_ids.as_ref().map_or(0, |ids| ids.len()) as i64,
            i64::MAX,
            String::new(),
            Vec::new(),
        ),
        LibrarySelection::Filter { query, .. } => {
            let mut conn = db
                .acquire()
                .await
                .map_err(|e| format!("run_library_action: no se pudo abrir conexión: {e}"))?;
            let mut query: LibraryQuery = (**query).clone();
            if query.duplicates.is_some() {
                fill_identity_duplicates(&mut conn, &mut query).await?;
            }
            let (where_sql, binds) = filter_where(&query)?;
            let max_id = max_matching(&mut conn, &where_sql, &binds, &excluded).await?;
            let total = if max_id == 0 {
                0
            } else {
                count_matching_upto(&mut conn, &where_sql, &binds, &excluded, max_id).await?
            };
            (total, max_id, where_sql, binds)
        }
    };

    let blocks_total = blocks_for(total);
    let mut summary = RunTally {
        total,
        ..RunTally::default()
    };
    let mut after_id = 0i64;
    let mut block_index = 0i64;
    let mut favorite_ids = Vec::new();

    loop {
        let ids: Vec<i64> = if let Some(ids) = &explicit_ids {
            let start = block_index as usize * LIBRARY_ACTION_BLOCK_SIZE;
            if start >= ids.len() {
                break;
            }
            ids[start..(start + LIBRARY_ACTION_BLOCK_SIZE).min(ids.len())].to_vec()
        } else {
            let mut conn = db
                .acquire()
                .await
                .map_err(|e| format!("run_library_action: no se pudo abrir conexión: {e}"))?;
            filter_ids_page(
                &mut conn,
                &where_sql,
                &binds,
                &excluded,
                after_id,
                max_id,
                LIBRARY_ACTION_BLOCK_SIZE,
            )
            .await?
        };

        if ids.is_empty() {
            break;
        }
        if explicit_ids.is_none() {
            after_id = *ids.last().expect("bloque no vacío");
        }

        let outcome = execute_block(db, &action, &ids, block_index).await;
        summary.absorb(&outcome);
        if matches!(action, LibraryBatchAction::SetFavorite { .. }) {
            favorite_ids.extend_from_slice(&outcome.applied_ids);
        }
        block_index += 1;

        let progress = LibraryActionProgress {
            action: action_id.clone(),
            total: summary.total,
            processed: summary.processed(),
            succeeded: summary.succeeded,
            failed: summary.failed,
            skipped: summary.skipped,
            blocks_done: block_index,
            blocks_total,
        };
        emitter.emit_progress(&progress);
    }

    // Una pista que desapareció entre la resolución y su bloque (solo puede
    // pasar en modo filtro con escrituras concurrentes) se contabiliza como
    // omitida, nunca se pierde del resumen.
    if summary.processed() < summary.total {
        let missing = summary.total - summary.processed();
        summary.skipped += missing;
        *summary
            .omissions
            .entry("no_longer_in_library".to_string())
            .or_insert(0) += missing;
    }

    let eligible = summary.eligible;
    let recalculated = expected_total.is_some_and(|expected| expected != summary.total)
        || expected_eligible.is_some_and(|expected| expected != eligible);

    let favorite_sync = match (&action, &favorite_push) {
        (LibraryBatchAction::SetFavorite { favorite, .. }, Some(push)) => {
            Some(super::push_bulk_favorites(db, "track", &favorite_ids, *favorite, push).await)
        }
        _ => None,
    };

    let finished = LibraryActionSummary {
        action: action_id,
        label: action_label,
        selection_mode,
        total: summary.total,
        processed: summary.processed(),
        eligible,
        succeeded: summary.succeeded,
        failed: summary.failed,
        skipped: summary.skipped,
        omissions: omissions_to_vec(&summary.omissions),
        blocks: block_index,
        blocks_failed: summary.blocks_failed,
        errors: summary.errors,
        recalculated,
        favorite_sync,
    };
    emitter.emit_finished(&finished);
    Ok(finished)
}

#[derive(Default)]
struct RunTally {
    total: i64,
    eligible: i64,
    succeeded: i64,
    failed: i64,
    skipped: i64,
    blocks_failed: i64,
    omissions: OmissionCounts,
    errors: Vec<LibraryActionBlockError>,
}

impl RunTally {
    fn absorb(&mut self, outcome: &BlockOutcome) {
        self.eligible += outcome.eligible;
        self.succeeded += outcome.succeeded;
        self.failed += outcome.failed;
        self.skipped += outcome.skipped;
        merge_omissions(&mut self.omissions, outcome.omissions.clone());
        if let Some(error) = &outcome.error {
            self.blocks_failed += 1;
            self.errors.push(error.clone());
        }
    }

    fn processed(&self) -> i64 {
        self.succeeded + self.failed + self.skipped
    }
}

struct BlockOutcome {
    eligible: i64,
    succeeded: i64,
    failed: i64,
    skipped: i64,
    omissions: OmissionCounts,
    error: Option<LibraryActionBlockError>,
    /// Pistas escritas: vacío si el bloque no confirmó.
    applied_ids: Vec<i64>,
}

/// Un bloque = una transacción. Un fallo dentro del bloque se revierte entero
/// y se reporta; los bloques siguientes se ejecutan igual.
async fn execute_block(
    db: &SqlitePool,
    action: &LibraryBatchAction,
    ids: &[i64],
    block_index: i64,
) -> BlockOutcome {
    let mut tx = match db.begin().await {
        Ok(tx) => tx,
        Err(error) => {
            return BlockOutcome {
                eligible: 0,
                succeeded: 0,
                failed: ids.len() as i64,
                skipped: 0,
                omissions: OmissionCounts::new(),
                error: Some(LibraryActionBlockError {
                    block: block_index,
                    message: format!("no se pudo abrir la transacción del bloque: {error}"),
                    tracks: ids.len() as i64,
                }),
                applied_ids: Vec::new(),
            }
        }
    };

    let classification = match classify_block(&mut tx, action, ids).await {
        Ok(classification) => classification,
        Err(error) => {
            rollback_or_log(tx, "clasificación").await;
            return BlockOutcome {
                eligible: 0,
                succeeded: 0,
                failed: ids.len() as i64,
                skipped: 0,
                omissions: OmissionCounts::new(),
                error: Some(LibraryActionBlockError {
                    block: block_index,
                    message: error,
                    tracks: ids.len() as i64,
                }),
                applied_ids: Vec::new(),
            };
        }
    };

    let eligible_ids = classification.eligible.clone();
    let eligible = eligible_ids.len() as i64;
    let skipped = classification.omissions.values().sum();

    let applied = match apply_action(&mut tx, action, &eligible_ids).await {
        Ok(applied) => applied,
        Err(error) => {
            rollback_or_log(tx, "acción").await;
            return BlockOutcome {
                eligible,
                succeeded: 0,
                failed: eligible,
                skipped,
                omissions: classification.omissions,
                error: Some(LibraryActionBlockError {
                    block: block_index,
                    message: error,
                    tracks: eligible,
                }),
                applied_ids: Vec::new(),
            };
        }
    };

    if let Err(error) = tx.commit().await {
        return BlockOutcome {
            eligible,
            succeeded: 0,
            failed: eligible,
            skipped,
            omissions: classification.omissions,
            error: Some(LibraryActionBlockError {
                block: block_index,
                message: format!("no se pudo confirmar la transacción del bloque: {error}"),
                tracks: eligible,
            }),
            applied_ids: Vec::new(),
        };
    }

    // PL07b (#421): añadir pistas es un guardado local; con el push opt-in
    // encola el delta. Sin opt-in no hace nada y no altera el resultado.
    if let LibraryBatchAction::AddToPlaylist { playlist_id } = action {
        if let Err(error) =
            crate::services::playlist_push::enqueue_after_local_save(db, *playlist_id, None).await
        {
            tracing::warn!(
                playlist_id = *playlist_id,
                %error,
                "no se pudo encolar el push tras añadir pistas"
            );
        }
    }

    let mut omissions = classification.omissions;
    let mut applied = applied;
    if applied > eligible {
        applied = eligible;
    }
    if applied < eligible {
        let changed = eligible - applied;
        *omissions.entry("state_changed".to_string()).or_insert(0) += changed;
        return BlockOutcome {
            eligible,
            succeeded: applied,
            failed: 0,
            skipped: skipped + changed,
            omissions,
            error: None,
            applied_ids: eligible_ids,
        };
    }

    BlockOutcome {
        eligible,
        succeeded: applied,
        failed: 0,
        skipped,
        omissions,
        error: None,
        applied_ids: eligible_ids,
    }
}

async fn rollback_or_log(tx: sqlx::Transaction<'_, sqlx::Sqlite>, context: &str) {
    if let Err(error) = tx.rollback().await {
        tracing::warn!("run_library_action: rollback del bloque ({context}) falló: {error}");
    }
}

// ==========================================================================
// Clasificación por bloque (una consulta agregada por bloque y acción)
// ==========================================================================

struct BlockClassification {
    eligible: Vec<i64>,
    omissions: OmissionCounts,
}

async fn classify_block(
    conn: &mut SqliteConnection,
    action: &LibraryBatchAction,
    ids: &[i64],
) -> Result<BlockClassification, String> {
    if ids.is_empty() {
        return Ok(BlockClassification {
            eligible: Vec::new(),
            omissions: OmissionCounts::new(),
        });
    }

    if let LibraryBatchAction::EditMetadata { fields } = action {
        return classify_metadata_edit(conn, fields, ids).await;
    }

    // #828: «ya descargada» solo si el fichero existe; una fila de `downloads`
    // cuyo fichero se borró fuera de la app no excluye la pista.
    let present_downloads = if matches!(action, LibraryBatchAction::QueueDownload { .. }) {
        tracks_with_present_download_file(&mut *conn, ids).await?
    } else {
        Vec::new()
    };
    let sql = classification_sql(action, ids, &present_downloads);
    let mut query = sqlx::query_as::<_, (i64, Option<String>)>(&sql);
    if let Some(playlist_id) = action.playlist_id() {
        query = query.bind(playlist_id);
    }
    let rows = query
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| format!("clasificación del bloque: {e}"))?;

    let mut eligible = Vec::with_capacity(rows.len());
    let mut omissions = OmissionCounts::new();
    for (track_id, omission) in rows {
        match omission {
            Some(reason) => {
                *omissions.entry(reason).or_insert(0) += 1;
            }
            None => eligible.push(track_id),
        }
    }
    let missing = ids.len() as i64 - eligible.len() as i64 - omissions.values().sum::<i64>();
    if missing > 0 {
        *omissions.entry("not_in_library".to_string()).or_insert(0) += missing;
    }

    Ok(BlockClassification {
        eligible,
        omissions,
    })
}

/// Pistas del bloque con al menos una fila de `downloads` cuyo fichero existe
/// en disco (#828). Un fichero no verificable (sin permiso, montaje caído) no
/// cuenta como presente: no debe bloquear una descarga pedida a mano.
async fn tracks_with_present_download_file(
    conn: &mut SqliteConnection,
    ids: &[i64],
) -> Result<Vec<i64>, String> {
    let sql = format!(
        "SELECT track_id, file_path FROM downloads \
         WHERE track_id IN ({}) AND file_path IS NOT NULL AND TRIM(file_path) != ''",
        inline_ids(ids)
    );
    let rows: Vec<(i64, String)> = sqlx::query_as(&sql)
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| format!("ficheros descargados del bloque: {e}"))?;
    let mut present = Vec::new();
    for (track_id, file_path) in rows {
        if present.contains(&track_id) {
            continue;
        }
        if matches!(tokio::fs::metadata(&file_path).await, Ok(m) if m.is_file()) {
            present.push(track_id);
        }
    }
    Ok(present)
}

/// SQL de clasificación. Las listas de ids son `i64` interpolados (no
/// portadores de SQL); la playlist, cuando aplica, va como bind.
/// `present_downloads` son las pistas cuyo fichero descargado existe (#828).
fn classification_sql(
    action: &LibraryBatchAction,
    ids: &[i64],
    present_downloads: &[i64],
) -> String {
    let present = inline_ids(present_downloads);
    let ids = inline_ids(ids);
    match action {
        LibraryBatchAction::QueueDownload { .. } => format!(
            "SELECT t.id, CASE \
               WHEN t.id IN ({present}) THEN 'already_downloaded' \
               WHEN EXISTS (SELECT 1 FROM download_queue dq WHERE dq.track_id = t.id AND dq.status IN ('queued', 'downloading')) THEN 'already_queued' \
               WHEN NOT EXISTS ( \
                   SELECT 1 FROM track_sources ts JOIN services s ON s.id = ts.service_id \
                   WHERE ts.track_id = t.id \
                     AND COALESCE(s.supports_download, 0) = 1 \
                     AND COALESCE(ts.available, 1) = 1 \
                     AND ts.service_track_id IS NOT NULL AND TRIM(ts.service_track_id) != '' \
                     AND EXISTS (SELECT 1 FROM accounts acc \
                         WHERE acc.service_id = s.id AND acc.is_active = 1)) \
                  AND NOT ( \
                   (TRIM(COALESCE(t.isrc, '')) != '' \
                     OR (TRIM(COALESCE(t.title, '')) != '' AND COALESCE(t.duration_ms, 0) > 0 \
                         AND EXISTS (SELECT 1 FROM track_artists ta WHERE ta.track_id = t.id))) \
                   AND EXISTS ( \
                     SELECT 1 FROM services s JOIN accounts acc ON acc.service_id = s.id \
                     WHERE LOWER(s.name) IN ('qobuz', 'tidal') \
                       AND COALESCE(s.supports_download, 0) = 1 AND acc.is_active = 1)) \
                 THEN 'no_downloadable_source' \
               ELSE NULL END \
             FROM tracks t WHERE t.id IN ({ids})"
        ),
        LibraryBatchAction::SetFavorite { favorite: true, .. } => format!(
            "SELECT t.id, CASE WHEN COALESCE(t.is_favorite, 0) = 1 THEN 'already_favorite' ELSE NULL END \
             FROM tracks t WHERE t.id IN ({ids})"
        ),
        LibraryBatchAction::SetFavorite { favorite: false, .. } => format!(
            "SELECT t.id, CASE WHEN COALESCE(t.is_favorite, 0) = 0 THEN 'not_favorite' ELSE NULL END \
             FROM tracks t WHERE t.id IN ({ids})"
        ),
        LibraryBatchAction::AddToPlaylist { .. } => format!(
            "SELECT t.id, CASE WHEN EXISTS ( \
                 SELECT 1 FROM playlist_tracks pt WHERE pt.playlist_id = ? AND pt.track_id = t.id \
             ) THEN 'already_in_playlist' ELSE NULL END \
             FROM tracks t WHERE t.id IN ({ids})"
        ),
        // `classify_block` delega esta acción en `classify_metadata_edit`.
        LibraryBatchAction::EditMetadata { .. } => String::new(),
        // `validate_action` los rechaza antes de llegar aquí.
        LibraryBatchAction::DeleteAudio
        | LibraryBatchAction::Restore
        | LibraryBatchAction::QuarantineTouch => String::new(),
    }
}

// ==========================================================================
// Edición de metadatos por lotes (L06, issue #456)
// ==========================================================================

/// Bloqueo manual de #80: el sync consulta `enrichment_status = 'manual'`
/// antes de tocar una pista (`services/enrichment.rs`). Escribirlo es parte
/// de aplicar una edición, no una acción aparte.
const MANUAL_METADATA_LOCK_SQL: &str = "enrichment_status = 'manual'";

/// Campos del catálogo que la acción de lote puede escribir.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EditableMetadataField {
    Title,
    Artist,
    Album,
    Year,
    Genre,
    Label,
    TrackNumber,
    DiscNumber,
    Explicit,
}

impl EditableMetadataField {
    fn as_str(self) -> &'static str {
        match self {
            EditableMetadataField::Title => "title",
            EditableMetadataField::Artist => "artist",
            EditableMetadataField::Album => "album",
            EditableMetadataField::Year => "year",
            EditableMetadataField::Genre => "genre",
            EditableMetadataField::Label => "label",
            EditableMetadataField::TrackNumber => "track_number",
            EditableMetadataField::DiscNumber => "disc_number",
            EditableMetadataField::Explicit => "explicit",
        }
    }

    /// Campo material del contrato de #80 (ADR-0006 decisión 8). Solo estos
    /// pueden tener una contradicción pendiente en `metadata_reviews`.
    fn material_field(self) -> Option<&'static str> {
        match self {
            EditableMetadataField::Artist => Some("artist"),
            EditableMetadataField::Album => Some("album"),
            EditableMetadataField::Year => Some("year"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MetadataFieldRule {
    Editable(EditableMetadataField),
    Protected,
    Unknown,
}

/// La ÚNICA función que clasifica un campo como protegido. ISRC, MusicBrainz
/// e ids de proveedor (y cualquier otro `*_id`) nunca se escriben desde esta
/// acción; añadir un campo nuevo es tocar esta función, no cada acción.
pub fn is_protected_metadata_field(field: &str) -> bool {
    let field = normalize_metadata_field_key(field);
    matches!(field.as_str(), "isrc" | "id") || field.ends_with("_id")
}

fn metadata_field_rule(field: &str) -> MetadataFieldRule {
    let field = normalize_metadata_field_key(field);
    match field.as_str() {
        "title" => MetadataFieldRule::Editable(EditableMetadataField::Title),
        "artist" | "artist_name" => MetadataFieldRule::Editable(EditableMetadataField::Artist),
        "album" | "album_name" => MetadataFieldRule::Editable(EditableMetadataField::Album),
        "year" | "release_year" => MetadataFieldRule::Editable(EditableMetadataField::Year),
        "genre" => MetadataFieldRule::Editable(EditableMetadataField::Genre),
        "label" | "record_label" => MetadataFieldRule::Editable(EditableMetadataField::Label),
        "track_number" => MetadataFieldRule::Editable(EditableMetadataField::TrackNumber),
        "disc_number" => MetadataFieldRule::Editable(EditableMetadataField::DiscNumber),
        "explicit" => MetadataFieldRule::Editable(EditableMetadataField::Explicit),
        _ if is_protected_metadata_field(&field) => MetadataFieldRule::Protected,
        _ => MetadataFieldRule::Unknown,
    }
}

/// Normaliza `artistName`, `artist_name` y `artist` a la misma clave.
fn normalize_metadata_field_key(field: &str) -> String {
    let mut normalized = String::with_capacity(field.len() + 4);
    let mut previous_was_lower = false;
    for character in field.chars() {
        if character.is_ascii_uppercase() {
            if previous_was_lower && !normalized.ends_with('_') {
                normalized.push('_');
            }
            normalized.push(character.to_ascii_lowercase());
            previous_was_lower = false;
        } else if character.is_ascii_alphanumeric() {
            normalized.push(character.to_ascii_lowercase());
            previous_was_lower = character.is_ascii_lowercase() || character.is_ascii_digit();
        } else {
            if !normalized.is_empty() && !normalized.ends_with('_') {
                normalized.push('_');
            }
            previous_was_lower = false;
        }
    }
    normalized.trim_matches('_').to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MetadataFieldValue {
    Text(String),
    Number(i64),
    Bool(bool),
}

/// Petición ya validada: solo los campos editables, con su valor tipado.
#[derive(Debug, Default)]
struct ParsedMetadataEdit {
    fields: BTreeMap<EditableMetadataField, MetadataFieldValue>,
    protected: Vec<String>,
}

/// Valida y tipa el mapa de campos. Un campo desconocido rechaza la acción
/// entera; uno protegido se acepta pero se ignora (la vista previa lo explica).
fn parse_metadata_edit(fields: &BTreeMap<String, Value>) -> Result<ParsedMetadataEdit, String> {
    let mut parsed = ParsedMetadataEdit::default();
    for (key, value) in fields {
        // `null` y texto en blanco significan «no elegido»: la UI puede
        // mandar el formulario completo y el servidor aplica solo lo que
        // tiene valor.
        if value.is_null() || value.as_str().is_some_and(|text| text.trim().is_empty()) {
            continue;
        }
        match metadata_field_rule(key) {
            MetadataFieldRule::Editable(field) => {
                let value = parse_metadata_field_value(field, key, value)?;
                if parsed.fields.insert(field, value).is_some() {
                    return Err(crate::ipc_error::IpcError::new(
                        crate::ipc_error::IpcErrorCode::MetadataFieldDuplicateAlias,
                    )
                    .with_param("field", field.as_str())
                    .with_detail(format!(
                        "duplicate alias for metadata field '{}'",
                        field.as_str()
                    ))
                    .into_ipc_json("parse_metadata_edit"));
                }
            }
            MetadataFieldRule::Protected => parsed.protected.push(key.clone()),
            MetadataFieldRule::Unknown => {
                return Err(crate::ipc_error::IpcError::new(
                    crate::ipc_error::IpcErrorCode::MetadataFieldUnknown,
                )
                .with_param("field", key)
                .with_detail(format!("unknown batch metadata field '{key}'"))
                .into_ipc_json("parse_metadata_edit"));
            }
        }
    }
    Ok(parsed)
}

fn parse_metadata_field_value(
    field: EditableMetadataField,
    key: &str,
    value: &Value,
) -> Result<MetadataFieldValue, String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    match field {
        EditableMetadataField::Title
        | EditableMetadataField::Artist
        | EditableMetadataField::Album
        | EditableMetadataField::Genre
        | EditableMetadataField::Label => {
            let text = value
                .as_str()
                .ok_or_else(|| {
                    IpcError::new(IpcErrorCode::MetadataFieldInvalidText)
                        .with_param("field", key)
                        .with_detail(format!("metadata field '{key}' must be text"))
                        .into_ipc_json("parse_metadata_field_value")
                })?
                .trim();
            if text.is_empty() {
                return Err(IpcError::new(IpcErrorCode::MetadataFieldEmpty)
                    .with_param("field", key)
                    .with_detail(format!("metadata field '{key}' cannot be empty"))
                    .into_ipc_json("parse_metadata_field_value"));
            }
            Ok(MetadataFieldValue::Text(text.to_string()))
        }
        EditableMetadataField::Year => {
            let year = metadata_integer(value).ok_or_else(|| {
                IpcError::new(IpcErrorCode::MetadataFieldInvalidYear)
                    .with_param("field", key)
                    .with_detail(format!("metadata field '{key}' must be a numeric year"))
                    .into_ipc_json("parse_metadata_field_value")
            })?;
            if !(1000..=9999).contains(&year) {
                return Err(IpcError::new(IpcErrorCode::MetadataFieldYearOutOfRange)
                    .with_param("field", key)
                    .with_detail(format!("year {year} out of range 1000..=9999"))
                    .into_ipc_json("parse_metadata_field_value"));
            }
            Ok(MetadataFieldValue::Number(year))
        }
        EditableMetadataField::TrackNumber | EditableMetadataField::DiscNumber => {
            let number = metadata_integer(value).ok_or_else(|| {
                IpcError::new(IpcErrorCode::MetadataFieldInvalidInteger)
                    .with_param("field", key)
                    .with_detail(format!("metadata field '{key}' must be an integer"))
                    .into_ipc_json("parse_metadata_field_value")
            })?;
            if !(0..=i32::MAX as i64).contains(&number) {
                return Err(IpcError::new(IpcErrorCode::MetadataFieldOutOfRange)
                    .with_param("field", key)
                    .with_detail(format!("metadata field '{key}' out of range: {number}"))
                    .into_ipc_json("parse_metadata_field_value"));
            }
            Ok(MetadataFieldValue::Number(number))
        }
        EditableMetadataField::Explicit => match value {
            Value::Bool(flag) => Ok(MetadataFieldValue::Bool(*flag)),
            Value::Number(number) if number.as_i64().is_some_and(|n| n == 0 || n == 1) => {
                Ok(MetadataFieldValue::Bool(number.as_i64() == Some(1)))
            }
            Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
                "true" | "1" => Ok(MetadataFieldValue::Bool(true)),
                "false" | "0" => Ok(MetadataFieldValue::Bool(false)),
                _ => Err(IpcError::new(IpcErrorCode::MetadataFieldInvalidBoolean)
                    .with_param("field", key)
                    .with_detail(format!("metadata field '{key}' must be boolean"))
                    .into_ipc_json("parse_metadata_field_value")),
            },
            _ => Err(IpcError::new(IpcErrorCode::MetadataFieldInvalidBoolean)
                .with_param("field", key)
                .with_detail(format!("metadata field '{key}' must be boolean"))
                .into_ipc_json("parse_metadata_field_value")),
        },
    }
}

fn metadata_integer(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
}

#[derive(Debug, FromRow)]
struct TrackMetadataSnapshot {
    title: String,
    album_title: Option<String>,
    release_year: Option<i32>,
    genre: Option<String>,
    record_label: Option<String>,
    track_number: Option<i32>,
    disc_number: Option<i32>,
    explicit: Option<i64>,
    artist: Option<String>,
}

#[derive(Debug, FromRow)]
struct PendingMetadataReview {
    id: i64,
    field: String,
    provider_value: String,
}

#[derive(Debug)]
enum MetadataChange {
    Title(String),
    Artist(String),
    Album(String),
    Year(i32),
    Genre(String),
    Label(String),
    TrackNumber(i32),
    DiscNumber(i32),
    Explicit(bool),
}

#[derive(Debug, Default)]
struct MetadataEditPlan {
    changes: Vec<MetadataChange>,
    /// Revisiones de #80 que la edición resuelve con `accept_provider` porque
    /// la persona eligió exactamente el valor del proveedor. Se cierran con
    /// su fila como rastro; el resto de contradicciones siguen pendientes.
    reviews: Vec<(i64, MetadataResolution)>,
}

impl MetadataEditPlan {
    fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.reviews.is_empty()
    }
}

#[derive(Debug)]
enum MetadataEditDecision {
    Missing,
    Omit(&'static str),
    Apply(MetadataEditPlan),
}

async fn classify_metadata_edit(
    conn: &mut SqliteConnection,
    fields: &BTreeMap<String, Value>,
    ids: &[i64],
) -> Result<BlockClassification, String> {
    let edit = parse_metadata_edit(fields)?;
    let mut eligible = Vec::with_capacity(ids.len());
    let mut omissions = OmissionCounts::new();
    for track_id in ids {
        match plan_metadata_edit(conn, *track_id, &edit).await? {
            MetadataEditDecision::Apply(_) => eligible.push(*track_id),
            MetadataEditDecision::Omit(reason) => {
                *omissions.entry(reason.to_string()).or_insert(0) += 1;
            }
            MetadataEditDecision::Missing => {
                *omissions.entry("not_in_library".to_string()).or_insert(0) += 1;
            }
        }
    }
    Ok(BlockClassification {
        eligible,
        omissions,
    })
}

async fn plan_metadata_edit(
    conn: &mut SqliteConnection,
    track_id: i64,
    edit: &ParsedMetadataEdit,
) -> Result<MetadataEditDecision, String> {
    let snapshot: Option<TrackMetadataSnapshot> = sqlx::query_as(
        "SELECT t.title, \
                (SELECT al.title FROM albums al WHERE al.id = t.album_id) AS album_title, \
                t.release_year, t.genre, t.record_label, t.track_number, t.disc_number, \
                t.explicit, \
                (SELECT a.name FROM track_artists ta JOIN artists a ON a.id = ta.artist_id \
                 WHERE ta.track_id = t.id AND COALESCE(ta.role, 'primary') = 'primary' \
                 ORDER BY a.id LIMIT 1) AS artist \
         FROM tracks t WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| {
        crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::MetadataUpdateFailed)
            .with_detail(format!(
                "metadata edit: failed to read track {track_id}: {e}"
            ))
            .into_ipc_json("plan_metadata_edit")
    })?;
    let Some(snapshot) = snapshot else {
        return Ok(MetadataEditDecision::Missing);
    };

    if edit.fields.is_empty() {
        return Ok(MetadataEditDecision::Omit(if edit.protected.is_empty() {
            "no_field_to_edit"
        } else {
            "locked_field"
        }));
    }

    let pending: Vec<PendingMetadataReview> = sqlx::query_as(
        "SELECT id, field, provider_value FROM metadata_reviews \
         WHERE track_id = ? AND status = 'pending'",
    )
    .bind(track_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| {
        crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::MetadataUpdateFailed)
            .with_detail(format!(
                "metadata edit: failed to read reviews for {track_id}: {e}"
            ))
            .into_ipc_json("plan_metadata_edit")
    })?;

    let mut plan = MetadataEditPlan::default();
    let mut blocked_review = false;
    for (field, value) in &edit.fields {
        if let Some(material) = field.material_field() {
            let reviews: Vec<&PendingMetadataReview> = pending
                .iter()
                .filter(|review| review.field == material)
                .collect();
            if !reviews.is_empty() {
                if reviews.iter().all(|review| {
                    metadata_value_matches_provider(*field, value, &review.provider_value)
                }) {
                    // Solo se cierra la contradicción si el valor elegido es
                    // el del proveedor en TODAS las revisiones pendientes de
                    // ese campo; si alguna discrepa, se deja revisable.
                    for review in reviews {
                        plan.reviews
                            .push((review.id, MetadataResolution::AcceptProvider));
                    }
                } else {
                    // Una tercera versión no resuelve la contradicción: se
                    // deja revisable en vez de pisar la evidencia congelada.
                    blocked_review = true;
                }
                continue;
            }
        }
        if let Some(change) = metadata_change(*field, value, &snapshot) {
            plan.changes.push(change);
        }
    }

    if !plan.is_empty() {
        Ok(MetadataEditDecision::Apply(plan))
    } else if blocked_review {
        Ok(MetadataEditDecision::Omit("metadata_review_pending"))
    } else {
        Ok(MetadataEditDecision::Omit("no_field_to_edit"))
    }
}

fn metadata_value_matches_provider(
    field: EditableMetadataField,
    value: &MetadataFieldValue,
    provider_value: &str,
) -> bool {
    match (field, value) {
        (EditableMetadataField::Year, MetadataFieldValue::Number(year)) => provider_value
            .trim()
            .parse::<i64>()
            .is_ok_and(|provider_year| provider_year == *year),
        (_, MetadataFieldValue::Text(text)) => {
            normalize_metadata_text(text) == normalize_metadata_text(provider_value)
        }
        _ => false,
    }
}

fn normalize_metadata_text(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn metadata_change(
    field: EditableMetadataField,
    value: &MetadataFieldValue,
    snapshot: &TrackMetadataSnapshot,
) -> Option<MetadataChange> {
    match (field, value) {
        (EditableMetadataField::Title, MetadataFieldValue::Text(text))
            if text != &snapshot.title =>
        {
            Some(MetadataChange::Title(text.clone()))
        }
        (EditableMetadataField::Artist, MetadataFieldValue::Text(text))
            if snapshot.artist.as_deref().map(str::trim) != Some(text.as_str()) =>
        {
            Some(MetadataChange::Artist(text.clone()))
        }
        (EditableMetadataField::Album, MetadataFieldValue::Text(text))
            if snapshot.album_title.as_deref().map(str::trim) != Some(text.as_str()) =>
        {
            Some(MetadataChange::Album(text.clone()))
        }
        (EditableMetadataField::Year, MetadataFieldValue::Number(year))
            if snapshot.release_year.map(i64::from) != Some(*year) =>
        {
            Some(MetadataChange::Year(*year as i32))
        }
        (EditableMetadataField::Genre, MetadataFieldValue::Text(text))
            if snapshot.genre.as_deref().map(str::trim) != Some(text.as_str()) =>
        {
            Some(MetadataChange::Genre(text.clone()))
        }
        (EditableMetadataField::Label, MetadataFieldValue::Text(text))
            if snapshot.record_label.as_deref().map(str::trim) != Some(text.as_str()) =>
        {
            Some(MetadataChange::Label(text.clone()))
        }
        (EditableMetadataField::TrackNumber, MetadataFieldValue::Number(number))
            if snapshot.track_number.map(i64::from) != Some(*number) =>
        {
            Some(MetadataChange::TrackNumber(*number as i32))
        }
        (EditableMetadataField::DiscNumber, MetadataFieldValue::Number(number))
            if snapshot.disc_number.map(i64::from) != Some(*number) =>
        {
            Some(MetadataChange::DiscNumber(*number as i32))
        }
        (EditableMetadataField::Explicit, MetadataFieldValue::Bool(flag))
            if snapshot.explicit.unwrap_or(0) != i64::from(*flag) =>
        {
            Some(MetadataChange::Explicit(*flag))
        }
        _ => None,
    }
}

async fn apply_metadata_edit(
    conn: &mut SqliteConnection,
    fields: &BTreeMap<String, Value>,
    ids: &[i64],
) -> Result<i64, String> {
    let edit = parse_metadata_edit(fields)?;
    let mut applied = 0i64;
    for track_id in ids {
        let plan = match plan_metadata_edit(conn, *track_id, &edit).await? {
            MetadataEditDecision::Apply(plan) => plan,
            MetadataEditDecision::Omit(_) | MetadataEditDecision::Missing => continue,
        };
        apply_metadata_plan(conn, *track_id, &plan).await?;
        applied += 1;
    }
    Ok(applied)
}

async fn apply_metadata_plan(
    conn: &mut SqliteConnection,
    track_id: i64,
    plan: &MetadataEditPlan,
) -> Result<(), String> {
    let mut artist = None;
    let mut album = None;

    let mut update = QueryBuilder::<Sqlite>::new("UPDATE tracks SET ");
    update.push(MANUAL_METADATA_LOCK_SQL);
    update.push(", updated_at = CURRENT_TIMESTAMP");
    for change in &plan.changes {
        match change {
            MetadataChange::Title(value) => {
                update.push(", title = ").push_bind(value.clone());
            }
            MetadataChange::Artist(value) => artist = Some(value.clone()),
            MetadataChange::Album(value) => album = Some(value.clone()),
            MetadataChange::Year(value) => {
                update.push(", release_year = ").push_bind(*value);
            }
            MetadataChange::Genre(value) => {
                update.push(", genre = ").push_bind(value.clone());
            }
            MetadataChange::Label(value) => {
                update.push(", record_label = ").push_bind(value.clone());
            }
            MetadataChange::TrackNumber(value) => {
                update.push(", track_number = ").push_bind(*value);
            }
            MetadataChange::DiscNumber(value) => {
                update.push(", disc_number = ").push_bind(*value);
            }
            MetadataChange::Explicit(value) => {
                update.push(", explicit = ").push_bind(i64::from(*value));
            }
        }
    }
    update.push(" WHERE id = ").push_bind(track_id);
    let updated = update.build().execute(&mut *conn).await.map_err(|e| {
        crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::MetadataUpdateFailed)
            .with_detail(format!(
                "metadata edit: failed to update track {track_id}: {e}"
            ))
            .into_ipc_json("apply_metadata_edit_plan")
    })?;
    if updated.rows_affected() == 0 {
        return Err(crate::ipc_error::IpcError::new(
            crate::ipc_error::IpcErrorCode::MetadataTrackNotFound,
        )
        .with_detail(format!("metadata edit: track {track_id} no longer exists"))
        .into_ipc_json("apply_metadata_edit_plan"));
    }

    if let Some(name) = artist {
        apply_metadata_artist(conn, track_id, &name).await?;
    }
    if let Some(title) = album {
        apply_metadata_album(conn, track_id, &title).await?;
    }
    if !plan.reviews.is_empty() {
        resolve_reviews(conn, &plan.reviews).await?;
    }
    Ok(())
}

async fn apply_metadata_artist(
    conn: &mut SqliteConnection,
    track_id: i64,
    name: &str,
) -> Result<(), String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    let artist_id = find_or_create_metadata_artist(conn, name).await?;
    sqlx::query(
        "DELETE FROM track_artists WHERE track_id = ? \
         AND COALESCE(role, 'primary') = 'primary'",
    )
    .bind(track_id)
    .execute(&mut *conn)
    .await
    .map_err(|e| {
        IpcError::new(IpcErrorCode::MetadataUpdateFailed)
            .with_detail(format!(
                "metadata edit: failed to replace artist for {track_id}: {e}"
            ))
            .into_ipc_json("apply_metadata_artist")
    })?;
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')")
        .bind(track_id)
        .bind(artist_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| {
            IpcError::new(IpcErrorCode::MetadataUpdateFailed)
                .with_detail(format!(
                    "metadata edit: failed to save artist for {track_id}: {e}"
                ))
                .into_ipc_json("apply_metadata_artist")
        })?;
    Ok(())
}

async fn find_or_create_metadata_artist(
    conn: &mut SqliteConnection,
    name: &str,
) -> Result<i64, String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM artists WHERE LOWER(TRIM(name)) = LOWER(TRIM(?)) ORDER BY id LIMIT 1",
    )
    .bind(name)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| {
        IpcError::new(IpcErrorCode::MetadataUpdateFailed)
            .with_detail(format!("metadata edit: failed to look up artist: {e}"))
            .into_ipc_json("find_or_create_metadata_artist")
    })?;
    if let Some(id) = existing {
        return Ok(id);
    }
    sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
        .bind(name)
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| {
            IpcError::new(IpcErrorCode::MetadataUpdateFailed)
                .with_detail(format!("metadata edit: failed to create artist: {e}"))
                .into_ipc_json("find_or_create_metadata_artist")
        })
}

async fn apply_metadata_album(
    conn: &mut SqliteConnection,
    track_id: i64,
    title: &str,
) -> Result<(), String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    let album_id = find_or_create_metadata_album(conn, title).await?;
    let updated = sqlx::query("UPDATE tracks SET album_id = ? WHERE id = ?")
        .bind(album_id)
        .bind(track_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| {
            IpcError::new(IpcErrorCode::MetadataUpdateFailed)
                .with_detail(format!(
                    "metadata edit: failed to save album for {track_id}: {e}"
                ))
                .into_ipc_json("apply_metadata_album")
        })?;
    if updated.rows_affected() == 0 {
        return Err(IpcError::new(IpcErrorCode::MetadataTrackNotFound)
            .with_detail(format!("metadata edit: track {track_id} no longer exists"))
            .into_ipc_json("apply_metadata_album"));
    }
    Ok(())
}

async fn find_or_create_metadata_album(
    conn: &mut SqliteConnection,
    title: &str,
) -> Result<i64, String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM albums WHERE LOWER(TRIM(title)) = LOWER(TRIM(?)) ORDER BY id LIMIT 1",
    )
    .bind(title)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| {
        IpcError::new(IpcErrorCode::MetadataUpdateFailed)
            .with_detail(format!("metadata edit: failed to look up album: {e}"))
            .into_ipc_json("find_or_create_metadata_album")
    })?;
    if let Some(id) = existing {
        return Ok(id);
    }
    sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| {
            IpcError::new(IpcErrorCode::MetadataUpdateFailed)
                .with_detail(format!("metadata edit: failed to create album: {e}"))
                .into_ipc_json("find_or_create_metadata_album")
        })
}

// ==========================================================================
// Escritura por bloque (una sola sentencia por acción)
// ==========================================================================

async fn apply_action(
    conn: &mut SqliteConnection,
    action: &LibraryBatchAction,
    ids: &[i64],
) -> Result<i64, String> {
    if ids.is_empty() {
        return Ok(0);
    }
    match action {
        LibraryBatchAction::QueueDownload {
            priority,
            quality_preference,
            allow_fallback,
        } => {
            apply_queue_download(
                conn,
                ids,
                *priority,
                quality_preference.as_deref(),
                *allow_fallback,
            )
            .await
        }
        LibraryBatchAction::SetFavorite {
            favorite,
            account_id,
        } => apply_favorite(conn, ids, *favorite, *account_id).await,
        LibraryBatchAction::AddToPlaylist { playlist_id } => {
            apply_add_to_playlist(conn, ids, *playlist_id).await
        }
        LibraryBatchAction::EditMetadata { fields } => apply_metadata_edit(conn, fields, ids).await,
        LibraryBatchAction::DeleteAudio
        | LibraryBatchAction::Restore
        | LibraryBatchAction::QuarantineTouch => Err(crate::ipc_error::IpcError::new(
            crate::ipc_error::IpcErrorCode::LibraryActionPerTrackOnly,
        )
        .with_param("action", action.id())
        .with_detail(format!(
            "destructive action '{}' is per-track only",
            action.id()
        ))
        .into_ipc_json("apply_action")),
    }
}

async fn apply_queue_download(
    conn: &mut SqliteConnection,
    ids: &[i64],
    priority: Option<i64>,
    quality_preference: Option<&str>,
    allow_fallback: Option<bool>,
) -> Result<i64, String> {
    let priority = priority.unwrap_or(50).clamp(0, 100);
    let quality = normalize_quality_preference(quality_preference);
    let fallback = i64::from(allow_fallback.unwrap_or(true));
    let base: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position), 0) FROM download_queue WHERE status = 'queued'",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| {
        crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
            .with_detail(format!("download queue position query failed: {e}"))
            .into_ipc_json("apply_queue_download")
    })?;

    // Una sola sentencia: la pista, la mejor fuente descargable y la posición
    // se resuelven en SQL, no con una consulta por pista. Las entradas de la
    // cola pasan por la misma deduplicación de siempre: la clasificación ya
    // descartó descargadas y activas, y esta transacción no las reintroduce.
    let values = value_pairs(ids.len());
    let sql = format!(
        "WITH candidates(track_id, ord) AS (VALUES {values}) \
         INSERT INTO download_queue ( \
             track_id, priority, quality_preference, status, progress_percent, retry_count, \
             position, resumable, service_id, service_name, service_track_id, \
             target_title, target_artist, target_album, target_isrc, allow_fallback, created_at \
         ) \
         SELECT t.id, ?, ?, 'queued', 0.0, 0, ? + c.ord, 1, \
                ts.service_id, src.name, ts.service_track_id, \
                t.title, \
                (SELECT GROUP_CONCAT(a.name, ', ') FROM track_artists ta \
                 JOIN artists a ON a.id = ta.artist_id WHERE ta.track_id = t.id), \
                (SELECT al.title FROM albums al WHERE al.id = t.album_id), \
                t.isrc, ?, CURRENT_TIMESTAMP \
         FROM candidates c \
         JOIN tracks t ON t.id = c.track_id \
         LEFT JOIN track_sources ts ON ts.id = ( \
             SELECT ts2.id FROM track_sources ts2 JOIN services s2 ON s2.id = ts2.service_id \
             WHERE ts2.track_id = t.id \
               AND COALESCE(s2.supports_download, 0) = 1 \
               AND COALESCE(ts2.available, 1) = 1 \
               AND ts2.service_track_id IS NOT NULL AND TRIM(ts2.service_track_id) != '' \
               AND EXISTS (SELECT 1 FROM accounts acc \
                   WHERE acc.service_id = s2.id AND acc.is_active = 1) \
             ORDER BY ts2.available DESC, ts2.quality_score DESC, ts2.id ASC \
             LIMIT 1) \
         LEFT JOIN services src ON src.id = ts.service_id"
    );
    let mut query = sqlx::query(&sql);
    for (index, track_id) in ids.iter().enumerate() {
        query = query.bind(track_id).bind(index as i64 + 1);
    }
    query
        .bind(priority)
        .bind(quality)
        .bind(base)
        .bind(fallback)
        .execute(&mut *conn)
        .await
        .map(|result| result.rows_affected() as i64)
        .map_err(|e| {
            crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
                .with_detail(format!("failed enqueuing batch downloads: {e}"))
                .into_ipc_json("apply_queue_download")
        })
}

async fn apply_favorite(
    conn: &mut SqliteConnection,
    ids: &[i64],
    favorite: bool,
    account_id: Option<i64>,
) -> Result<i64, String> {
    // L-65: las acciones masivas no pasan por cada servicio; el cambio queda
    // como decisión local que la próxima sync respeta.
    super::record_local_favorite_decision(&mut *conn, "track", ids, favorite).await?;
    let ids_sql = inline_ids(ids);
    let value = i64::from(favorite);
    let favorite_at = if favorite {
        "COALESCE(favorite_at, datetime('now'))"
    } else {
        "NULL"
    };
    let updated = sqlx::query(&format!(
        "UPDATE tracks SET is_favorite = {value}, favorite_at = {favorite_at} \
         WHERE id IN ({ids_sql})"
    ))
    .execute(&mut *conn)
    .await
    .map_err(|e| {
        crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
            .with_detail(format!("updating favorites failed: {e}"))
            .into_ipc_json("apply_favorite")
    })?
    .rows_affected() as i64;

    if let Some(account_id) = account_id {
        if favorite {
            sqlx::query(&format!(
                "INSERT INTO library_entries (account_id, track_id, added_at, is_liked) \
                 SELECT ?, t.id, CURRENT_TIMESTAMP, 1 FROM tracks t WHERE t.id IN ({ids_sql}) \
                 ON CONFLICT(account_id, track_id) DO UPDATE SET is_liked = 1"
            ))
            .bind(account_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| {
                crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
                    .with_detail(format!("updating favorite entry failed: {e}"))
                    .into_ipc_json("apply_favorite")
            })?;

            // Índice único de 0112: repetir el favorito no duplica la fila.
            sqlx::query(&format!(
                "INSERT OR IGNORE INTO library_memberships \
                 (account_id, track_id, collection_type, collection_id, provider_item, added_at) \
                 SELECT ?, t.id, 'favorite', NULL, NULL, CURRENT_TIMESTAMP \
                 FROM tracks t WHERE t.id IN ({ids_sql})"
            ))
            .bind(account_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| {
                crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
                    .with_detail(format!("updating favorite membership failed: {e}"))
                    .into_ipc_json("apply_favorite")
            })?;
        } else {
            sqlx::query(&format!(
                "UPDATE library_entries SET is_liked = 0 \
                 WHERE account_id = ? AND track_id IN ({ids_sql})"
            ))
            .bind(account_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| {
                crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
                    .with_detail(format!("removing favorite entry failed: {e}"))
                    .into_ipc_json("apply_favorite")
            })?;

            sqlx::query(&format!(
                "DELETE FROM library_memberships \
                 WHERE account_id = ? AND collection_type = 'favorite' \
                   AND track_id IN ({ids_sql})"
            ))
            .bind(account_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| {
                crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
                    .with_detail(format!("removing favorite membership failed: {e}"))
                    .into_ipc_json("apply_favorite")
            })?;
        }

        sqlx::query(&format!(
            "UPDATE tracks SET {LIBRARY_ADDED_AT_SET_SQL} WHERE id IN ({ids_sql})"
        ))
        .execute(&mut *conn)
        .await
        .map_err(|e| {
            crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
                .with_detail(format!("recalculating library_added_at failed: {e}"))
                .into_ipc_json("apply_favorite")
        })?;
    }

    Ok(updated)
}

async fn apply_add_to_playlist(
    conn: &mut SqliteConnection,
    ids: &[i64],
    playlist_id: i64,
) -> Result<i64, String> {
    let base: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position), 0) FROM playlist_tracks WHERE playlist_id = ?",
    )
    .bind(playlist_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| {
        crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
            .with_detail(format!(
                "playlist position query failed for {playlist_id}: {e}"
            ))
            .into_ipc_json("apply_add_to_playlist")
    })?;

    // `NOT EXISTS` es la idempotencia de pertenencia: la misma pista no entra
    // dos veces aunque el usuario repita la acción. La posición usa
    // ROW_NUMBER para no dejar huecos si una pista ya estaba.
    let values = value_pairs(ids.len());
    let sql = format!(
        "WITH candidates(track_id, ord) AS (VALUES {values}) \
         INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at) \
         SELECT ?, c.track_id, ? + ROW_NUMBER() OVER (ORDER BY c.ord), CURRENT_TIMESTAMP \
         FROM candidates c \
         WHERE NOT EXISTS ( \
             SELECT 1 FROM playlist_tracks pt \
             WHERE pt.playlist_id = ? AND pt.track_id = c.track_id)"
    );
    let mut query = sqlx::query(&sql);
    for (index, track_id) in ids.iter().enumerate() {
        query = query.bind(track_id).bind(index as i64 + 1);
    }
    let inserted = query
        .bind(playlist_id)
        .bind(base)
        .bind(playlist_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| {
            crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
                .with_detail(format!(
                    "adding tracks to playlist {playlist_id} failed: {e}"
                ))
                .into_ipc_json("apply_add_to_playlist")
        })?
        .rows_affected() as i64;

    // PL02 (#367): el alta por lote comparte el contrato de posiciones 1..N.
    // `base` puede venir de un import 0-based (Apple Music); recompactar al
    // final repara la secuencia entera y deja `track_count` al día.
    crate::commands::recompact_playlist_tracks_in_conn(conn, playlist_id).await?;

    // Pertenencia de playlist con dueño (L00): la playlist local no tiene
    // cuenta y su pertenencia viva es playlist_tracks. `INSERT OR IGNORE`
    // mantiene la idempotencia del índice único de 0112.
    let ids_sql = inline_ids(ids);
    sqlx::query(&format!(
        "INSERT OR IGNORE INTO library_memberships \
         (account_id, track_id, collection_type, collection_id, provider_item, added_at) \
         SELECT p.account_id, pt.track_id, 'playlist', p.id, NULL, pt.added_at \
         FROM playlists p JOIN playlist_tracks pt ON pt.playlist_id = p.id \
         WHERE p.id = ? AND p.account_id IS NOT NULL AND pt.track_id IN ({ids_sql})"
    ))
    .bind(playlist_id)
    .execute(&mut *conn)
    .await
    .map_err(|e| {
        crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
            .with_detail(format!(
                "updating playlist membership for {playlist_id} failed: {e}"
            ))
            .into_ipc_json("apply_add_to_playlist")
    })?;

    sqlx::query(&format!(
        "UPDATE tracks SET {LIBRARY_ADDED_AT_SET_SQL} WHERE id IN ({ids_sql})"
    ))
    .execute(&mut *conn)
    .await
    .map_err(|e| {
        crate::ipc_error::IpcError::new(crate::ipc_error::IpcErrorCode::LibraryActionFailed)
            .with_detail(format!("recalculating library_added_at failed: {e}"))
            .into_ipc_json("apply_add_to_playlist")
    })?;

    Ok(inserted)
}

// ==========================================================================
// Helpers de selección / agregación
// ==========================================================================

fn validate_action(action: &LibraryBatchAction) -> Result<(), String> {
    if action.per_track_only() {
        return Err(crate::ipc_error::IpcError::new(
            crate::ipc_error::IpcErrorCode::LibraryActionPerTrackOnly,
        )
        .with_param("action", action.id())
        .with_detail(format!("action '{}' cannot run in batch mode", action.id()))
        .into_ipc_json("validate_action"));
    }
    if let LibraryBatchAction::EditMetadata { fields } = action {
        parse_metadata_edit(fields)?;
    }
    Ok(())
}

async fn ensure_playlist(db: &SqlitePool, playlist_id: i64) -> Result<(), String> {
    use crate::ipc_error::{IpcError, IpcErrorCode};

    let deleted_at: Option<Option<String>> =
        sqlx::query_scalar("SELECT deleted_at FROM playlists WHERE id = ?")
            .bind(playlist_id)
            .fetch_optional(db)
            .await
            .map_err(|e| {
                IpcError::new(IpcErrorCode::LibraryActionFailed)
                    .with_detail(format!("checking playlist {playlist_id} failed: {e}"))
                    .into_ipc_json("ensure_playlist")
            })?;
    match deleted_at {
        None => Err(IpcError::new(IpcErrorCode::PlaylistNotFound)
            .with_detail(format!("playlist {playlist_id} does not exist"))
            .into_ipc_json("ensure_playlist")),
        Some(Some(_)) => Err(IpcError::new(IpcErrorCode::PlaylistDeleted)
            .with_detail(format!("playlist {playlist_id} was deleted"))
            .into_ipc_json("ensure_playlist")),
        Some(None) => Ok(()),
    }
}

fn normalize_ids(ids: &[i64], excluded: &[i64]) -> Vec<i64> {
    let excluded: std::collections::HashSet<i64> = excluded.iter().copied().collect();
    let mut ids: Vec<i64> = ids
        .iter()
        .copied()
        .filter(|id| !excluded.contains(id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

async fn count_matching(
    conn: &mut SqliteConnection,
    where_sql: &str,
    binds: &[String],
    excluded: &[i64],
) -> Result<i64, String> {
    let sql = format!(
        "SELECT COUNT(*) FROM tracks t WHERE ({where_sql}){}",
        exclusion_sql(excluded)
    );
    run_count(conn, &sql, binds).await
}

async fn count_matching_upto(
    conn: &mut SqliteConnection,
    where_sql: &str,
    binds: &[String],
    excluded: &[i64],
    max_id: i64,
) -> Result<i64, String> {
    let sql = format!(
        "SELECT COUNT(*) FROM tracks t WHERE ({where_sql}) AND t.id <= ?{}",
        exclusion_sql(excluded)
    );
    let mut query = sqlx::query_scalar::<_, i64>(&sql);
    for bind in binds {
        query = query.bind(bind);
    }
    query
        .bind(max_id)
        .fetch_one(conn)
        .await
        .map_err(|e| format!("contando la selección: {e}"))
}

async fn max_matching(
    conn: &mut SqliteConnection,
    where_sql: &str,
    binds: &[String],
    excluded: &[i64],
) -> Result<i64, String> {
    let sql = format!(
        "SELECT COALESCE(MAX(t.id), 0) FROM tracks t WHERE ({where_sql}){}",
        exclusion_sql(excluded)
    );
    run_count(conn, &sql, binds).await
}

async fn run_count(
    conn: &mut SqliteConnection,
    sql: &str,
    binds: &[String],
) -> Result<i64, String> {
    let mut query = sqlx::query_scalar::<_, i64>(sql);
    for bind in binds {
        query = query.bind(bind);
    }
    query
        .fetch_one(conn)
        .await
        .map_err(|e| format!("resolviendo la selección: {e}"))
}

async fn filter_ids_page(
    conn: &mut SqliteConnection,
    where_sql: &str,
    binds: &[String],
    excluded: &[i64],
    after_id: i64,
    max_id: i64,
    limit: usize,
) -> Result<Vec<i64>, String> {
    let sql = format!(
        "SELECT t.id FROM tracks t \
         WHERE ({where_sql}) AND t.id > ? AND t.id <= ?{} \
         ORDER BY t.id ASC LIMIT ?",
        exclusion_sql(excluded)
    );
    let mut query = sqlx::query_scalar::<_, i64>(&sql);
    for bind in binds {
        query = query.bind(bind);
    }
    query
        .bind(after_id)
        .bind(max_id)
        .bind(limit as i64)
        .fetch_all(conn)
        .await
        .map_err(|e| format!("resolviendo ids del filtro: {e}"))
}

fn exclusion_sql(excluded: &[i64]) -> String {
    if excluded.is_empty() {
        String::new()
    } else {
        format!(" AND t.id NOT IN ({})", inline_ids(excluded))
    }
}

fn inline_ids(ids: &[i64]) -> String {
    ids.iter()
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn value_pairs(count: usize) -> String {
    vec!["(?, ?)"; count].join(", ")
}

fn blocks_for(total: i64) -> i64 {
    if total <= 0 {
        0
    } else {
        (total + LIBRARY_ACTION_BLOCK_SIZE as i64 - 1) / LIBRARY_ACTION_BLOCK_SIZE as i64
    }
}

type OmissionCounts = BTreeMap<String, i64>;

fn merge_omissions(target: &mut OmissionCounts, source: OmissionCounts) {
    for (reason, count) in source {
        *target.entry(reason).or_insert(0) += count;
    }
}

fn omissions_to_vec(counts: &OmissionCounts) -> Vec<LibraryActionOmission> {
    counts
        .iter()
        .map(|(reason, count)| LibraryActionOmission {
            reason: reason.clone(),
            message: omission_message(reason).to_string(),
            count: *count,
        })
        .collect()
}

fn omission_message(reason: &str) -> &'static str {
    match reason {
        "already_downloaded" => "Already downloaded",
        "already_queued" => "Already in the download queue",
        "no_downloadable_source" => "No downloadable source",
        "already_favorite" => "Already a favorite",
        "not_favorite" => "Not a favorite",
        "already_in_playlist" => "Already in the playlist",
        "no_field_to_edit" => "No field to edit",
        "locked_field" => "Protected metadata field (ISRC, MusicBrainz or provider id)",
        "metadata_review_pending" => "Metadata contradiction pending review",
        "not_in_library" => "No longer in the library",
        "no_longer_in_library" => "Left the library while the action was running",
        "state_changed" => "Changed while the action was running",
        _ => "Not eligible",
    }
}

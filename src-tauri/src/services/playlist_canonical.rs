//! Canonicalización de playlists por contenido (issue #74, ADR-0006 decisión 34)
//! y modo de conflicto por playlist (issue #403, decisiones 15, 23 y 27-28).
//!
//! Las playlists de origen conservan su identidad remota y su contenido. La
//! canónica es una agrupación persistente de esas copias, no un borrado: así una
//! fuente que diverge después puede separarse sin perder su propio snapshot.
//!
//! El modo de conflicto decide qué parte de esa observación del proveedor se
//! aplica: `gana_proveedor` restaura, `gana_local` solo observa y `editable`
//! aplica si el usuario no tocó lo mismo, dejando el conflicto en
//! `playlist_conflict_reviews` cuando ambos lados cambiaron.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqlitePool};

use crate::services::playlist_duplicates::{
    forget_playlist, reconcile_all_name_groups, reconcile_name_group, union_merged_groups,
    NameGroupMember,
};

/// Modos de conflicto de una playlist remota (ADR-0006 decisión 23).
pub const PLAYLIST_CONFLICT_EDITABLE: &str = "editable";
pub const PLAYLIST_CONFLICT_PROVIDER_WINS: &str = "gana_proveedor";
pub const PLAYLIST_CONFLICT_LOCAL_WINS: &str = "gana_local";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PlaylistConflictMode {
    Editable,
    #[default]
    ProviderWins,
    LocalWins,
}

impl PlaylistConflictMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            PLAYLIST_CONFLICT_EDITABLE => Some(Self::Editable),
            PLAYLIST_CONFLICT_PROVIDER_WINS => Some(Self::ProviderWins),
            PLAYLIST_CONFLICT_LOCAL_WINS => Some(Self::LocalWins),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Editable => PLAYLIST_CONFLICT_EDITABLE,
            Self::ProviderWins => PLAYLIST_CONFLICT_PROVIDER_WINS,
            Self::LocalWins => PLAYLIST_CONFLICT_LOCAL_WINS,
        }
    }
}

/// Qué hacer con el valor local cuando el proveedor vuelve a declarar el suyo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistConflictDecision {
    ApplyProvider,
    KeepLocal,
    Review,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistConflictKind {
    Name,
    Membership,
}

impl PlaylistConflictKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Membership => "membership",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistConflictOutcome {
    /// El valor local ya coincidía con el del proveedor.
    Unchanged,
    /// Se aplicó el valor del proveedor.
    Applied,
    /// Se conservó el valor local (modo local o edición local en editable).
    LocalKept,
    /// Se dejó evidencia `needs_review` y no se pisó el valor local.
    ReviewQueued,
    /// La playlist tiene tombstone: el pull no escribe nada (PL08 #161).
    SkippedDeleted,
}

/// Un tombstone (`playlists.deleted_at`) gana sobre cualquier pull: la fila
/// sigue ocupando su identidad remota para que el sync no la recree, pero su
/// contenido ya no existe para el usuario. Todo punto de entrada del pull lo
/// consulta antes de escribir pistas, fuentes o metadatos (PL08 #161).
pub async fn playlist_is_tombstoned(db: &SqlitePool, playlist_id: i64) -> Result<bool, String> {
    let deleted_at: Option<Option<String>> =
        sqlx::query_scalar("SELECT deleted_at FROM playlists WHERE id = ?")
            .bind(playlist_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Failed to read playlist tombstone: {e}"))?;
    Ok(deleted_at.flatten().is_some())
}

/// Una fila de la cola de revisión de conflictos de playlist (#403).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistConflictReview {
    pub id: i64,
    pub playlist_id: i64,
    pub conflict_kind: String,
    pub local_value: Option<String>,
    pub provider_value: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    pub resolved_at: Option<String>,
}

/// Decide si se aplica el nombre del proveedor, se conserva el local o se
/// manda a revisión. `last_provider_name` es la última observación del
/// proveedor, no el nombre actual de la playlist.
pub fn decide_playlist_name_update(
    mode: PlaylistConflictMode,
    local_name: &str,
    provider_name: &str,
    last_provider_name: Option<&str>,
) -> PlaylistConflictDecision {
    if local_name == provider_name {
        return PlaylistConflictDecision::ApplyProvider;
    }
    match mode {
        PlaylistConflictMode::LocalWins => PlaylistConflictDecision::KeepLocal,
        PlaylistConflictMode::ProviderWins => PlaylistConflictDecision::ApplyProvider,
        PlaylistConflictMode::Editable => match last_provider_name {
            // Solo el proveedor cambió: se aplica.
            Some(last) if local_name == last => PlaylistConflictDecision::ApplyProvider,
            // Solo el usuario cambió: se respeta.
            Some(last) if provider_name == last => PlaylistConflictDecision::KeepLocal,
            // Ambos cambiaron distinto, o no hay huella para decidir.
            _ => PlaylistConflictDecision::Review,
        },
    }
}

/// Misma decisión para la pertenencia ordenada (incluye duplicados legales).
pub fn decide_playlist_membership_update(
    mode: PlaylistConflictMode,
    local_tracks: &[i64],
    provider_tracks: &[i64],
    last_provider_tracks: Option<&[i64]>,
) -> PlaylistConflictDecision {
    if local_tracks == provider_tracks {
        return PlaylistConflictDecision::ApplyProvider;
    }
    // Primera importación de una playlist sin contenido: el proveedor es la
    // base en cualquier modo. `gana_local` protege ediciones posteriores, no
    // impide que una playlist nueva nazca vacía.
    if last_provider_tracks.is_none() && local_tracks.is_empty() {
        return PlaylistConflictDecision::ApplyProvider;
    }
    match mode {
        PlaylistConflictMode::LocalWins => PlaylistConflictDecision::KeepLocal,
        PlaylistConflictMode::ProviderWins => PlaylistConflictDecision::ApplyProvider,
        PlaylistConflictMode::Editable => match last_provider_tracks {
            // Sin huella previa solo hay conflicto si ya había contenido
            // local. Una playlist nueva (o vacía) adopta el del proveedor como
            // base; no se inventa una revisión en su primera importación.
            None if local_tracks.is_empty() => PlaylistConflictDecision::ApplyProvider,
            None => PlaylistConflictDecision::Review,
            Some(last) => {
                let local_changed = local_tracks != last;
                let provider_changed = provider_tracks != last;
                match (local_changed, provider_changed) {
                    // Ambos lados cambiaron: evidencia, sin pisar.
                    (true, true) => PlaylistConflictDecision::Review,
                    // El usuario editó y el proveedor no: se respeta.
                    (true, false) => PlaylistConflictDecision::KeepLocal,
                    // Sin edición local, o solo cambió el proveedor: se aplica.
                    (false, _) => PlaylistConflictDecision::ApplyProvider,
                }
            }
        },
    }
}

pub async fn get_playlist_conflict_mode(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<PlaylistConflictMode, String> {
    let value: Option<String> =
        sqlx::query_scalar("SELECT conflict_mode FROM playlists WHERE id = ?")
            .bind(playlist_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Failed to read playlist conflict mode: {e}"))?;
    Ok(value
        .as_deref()
        .and_then(PlaylistConflictMode::parse)
        .unwrap_or_default())
}

/// Persiste la elección de la ficha. Devuelve `false` si la playlist no existe.
pub async fn set_playlist_conflict_mode(
    db: &SqlitePool,
    playlist_id: i64,
    mode: PlaylistConflictMode,
) -> Result<bool, String> {
    let result = sqlx::query(
        "UPDATE playlists SET conflict_mode = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
    )
    .bind(mode.as_str())
    .bind(playlist_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to persist playlist conflict mode: {e}"))?;
    Ok(result.rows_affected() > 0)
}

pub async fn get_service_playlist_conflict_default(
    db: &SqlitePool,
    service_name: &str,
) -> Result<PlaylistConflictMode, String> {
    let value: Option<String> = sqlx::query_scalar(
        "SELECT playlist_conflict_mode FROM service_preferences WHERE service_name = ?",
    )
    .bind(service_name)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read service playlist conflict default: {e}"))?;
    Ok(value
        .as_deref()
        .and_then(PlaylistConflictMode::parse)
        .unwrap_or_default())
}

/// Fija el default de las playlists NUEVAS del servicio. Las existentes
/// conservan su modo: la decisión del usuario no se reescribe sola.
pub async fn set_service_playlist_conflict_default(
    db: &SqlitePool,
    service_name: &str,
    mode: PlaylistConflictMode,
) -> Result<(), String> {
    let result = sqlx::query(
        "UPDATE service_preferences SET playlist_conflict_mode = ?, updated_at = CURRENT_TIMESTAMP WHERE service_name = ?",
    )
    .bind(mode.as_str())
    .bind(service_name)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to persist service playlist conflict default: {e}"))?;
    if result.rows_affected() == 0 {
        sqlx::query(
            "INSERT INTO service_preferences
                (service_name, priority, auto_import_enabled, playlist_conflict_mode)
             VALUES (?, 999, 0, ?)
             ON CONFLICT(service_name) DO UPDATE SET
                playlist_conflict_mode = excluded.playlist_conflict_mode,
                updated_at = CURRENT_TIMESTAMP",
        )
        .bind(service_name)
        .bind(mode.as_str())
        .execute(db)
        .await
        .map_err(|e| format!("Failed to insert service playlist conflict default: {e}"))?;
    }
    Ok(())
}

async fn read_provider_name_snapshot(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    service_playlist_id: &str,
) -> Result<Option<String>, String> {
    sqlx::query_scalar(
        "SELECT provider_name FROM playlist_sources
         WHERE playlist_id = ? AND account_id = ? AND service_playlist_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(service_playlist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read provider playlist name snapshot: {e}"))
    .map(|value| value.flatten())
}

pub async fn remember_provider_playlist_name(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    service_playlist_id: &str,
    provider_name: &str,
) -> Result<(), String> {
    sqlx::query(
        "UPDATE playlist_sources
         SET provider_name = ?, provider_snapshot_at = CURRENT_TIMESTAMP
         WHERE playlist_id = ? AND account_id = ? AND service_playlist_id = ?",
    )
    .bind(provider_name)
    .bind(playlist_id)
    .bind(account_id)
    .bind(service_playlist_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to remember provider playlist name: {e}"))?;
    Ok(())
}

/// Lee el nombre actual, decide con el modo y la huella del proveedor, deja la
/// revisión si toca y devuelve el nombre que debe quedar en `playlists.name`.
pub async fn observe_provider_playlist_name(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    service_playlist_id: &str,
    provider_name: &str,
) -> Result<String, String> {
    let mode = get_playlist_conflict_mode(db, playlist_id).await?;
    let local_name: Option<String> = sqlx::query_scalar("SELECT name FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Failed to read playlist name: {e}"))?;
    let Some(local_name) = local_name else {
        return Ok(provider_name.to_string());
    };
    let baseline =
        read_provider_name_snapshot(db, playlist_id, account_id, service_playlist_id).await?;
    let decision =
        decide_playlist_name_update(mode, &local_name, provider_name, baseline.as_deref());

    let effective_name = match decision {
        PlaylistConflictDecision::ApplyProvider => provider_name.to_string(),
        PlaylistConflictDecision::KeepLocal | PlaylistConflictDecision::Review => local_name,
    };

    if decision == PlaylistConflictDecision::Review {
        record_playlist_conflict_review(
            db,
            playlist_id,
            PlaylistConflictKind::Name,
            &effective_name,
            provider_name,
        )
        .await?;
    }

    remember_provider_playlist_name(
        db,
        playlist_id,
        account_id,
        service_playlist_id,
        provider_name,
    )
    .await?;
    Ok(effective_name)
}

async fn read_provider_tracks_snapshot(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    service_playlist_id: &str,
) -> Result<Option<Vec<i64>>, String> {
    let raw: Option<Option<String>> = sqlx::query_scalar(
        "SELECT provider_track_ids FROM playlist_sources
         WHERE playlist_id = ? AND account_id = ? AND service_playlist_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(service_playlist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read provider playlist membership snapshot: {e}"))?;
    Ok(raw
        .flatten()
        .and_then(|json| serde_json::from_str::<Vec<i64>>(&json).ok()))
}

async fn remember_provider_playlist_tracks(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    service_playlist_id: &str,
    provider_track_ids: &[i64],
) -> Result<(), String> {
    let encoded = serde_json::to_string(provider_track_ids)
        .map_err(|e| format!("Failed to encode provider playlist membership: {e}"))?;
    sqlx::query(
        "UPDATE playlist_sources
         SET provider_track_ids = ?, provider_snapshot_at = CURRENT_TIMESTAMP
         WHERE playlist_id = ? AND account_id = ? AND service_playlist_id = ?",
    )
    .bind(encoded)
    .bind(playlist_id)
    .bind(account_id)
    .bind(service_playlist_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to remember provider playlist membership: {e}"))?;
    Ok(())
}

async fn record_playlist_conflict_review(
    db: &SqlitePool,
    playlist_id: i64,
    kind: PlaylistConflictKind,
    local_value: &str,
    provider_value: &str,
) -> Result<(), String> {
    let updated = sqlx::query(
        "UPDATE playlist_conflict_reviews
         SET local_value = ?, provider_value = ?, updated_at = CURRENT_TIMESTAMP
         WHERE playlist_id = ? AND conflict_kind = ? AND status = 'needs_review'",
    )
    .bind(local_value)
    .bind(provider_value)
    .bind(playlist_id)
    .bind(kind.as_str())
    .execute(db)
    .await
    .map_err(|e| format!("Failed to refresh playlist conflict review: {e}"))?;
    if updated.rows_affected() == 0 {
        sqlx::query(
            "INSERT INTO playlist_conflict_reviews
                (playlist_id, conflict_kind, local_value, provider_value, status)
             VALUES (?, ?, ?, ?, 'needs_review')",
        )
        .bind(playlist_id)
        .bind(kind.as_str())
        .bind(local_value)
        .bind(provider_value)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to queue playlist conflict review: {e}"))?;
    }
    Ok(())
}

pub async fn list_playlist_conflict_reviews(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<Vec<PlaylistConflictReview>, String> {
    let rows: Vec<(
        i64,
        i64,
        String,
        Option<String>,
        Option<String>,
        String,
        String,
        String,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT id, playlist_id, conflict_kind, local_value, provider_value,
                status, created_at, updated_at, resolved_at
         FROM playlist_conflict_reviews
         WHERE playlist_id = ?
         ORDER BY id",
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to list playlist conflict reviews: {e}"))?;
    Ok(rows
        .into_iter()
        .map(
            |(
                id,
                playlist_id,
                conflict_kind,
                local_value,
                provider_value,
                status,
                created_at,
                updated_at,
                resolved_at,
            )| PlaylistConflictReview {
                id,
                playlist_id,
                conflict_kind,
                local_value,
                provider_value,
                status,
                created_at,
                updated_at,
                resolved_at,
            },
        )
        .collect())
}

/// Aplica el modo de conflicto a la pertenencia que el sync acaba de observar.
/// `provider_track_ids` es la lista ordenada de track_id locales que el
/// proveedor devolvió en el recorrido completo; no debe llamarse con una
/// expansión parcial.
pub async fn apply_provider_playlist_membership(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    service_playlist_id: &str,
    provider_track_ids: &[i64],
) -> Result<PlaylistConflictOutcome, String> {
    let local_tracks = read_playlist_track_ids(db, playlist_id).await?;
    apply_provider_playlist_membership_from_local_snapshot(
        db,
        playlist_id,
        account_id,
        service_playlist_id,
        provider_track_ids,
        &local_tracks,
        true,
    )
    .await
}

/// Variante para el sync: `local_tracks_before_sync` es la pertenencia local
/// capturada ANTES de recorrer al proveedor. El sync inserta las pistas
/// observadas en `playlist_tracks` mientras pagina; sin este snapshot, los
/// modos local y editable confundirían esas altas con ediciones del usuario.
pub async fn apply_provider_playlist_membership_from_local_snapshot(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    service_playlist_id: &str,
    provider_track_ids: &[i64],
    local_tracks_before_sync: &[i64],
    observation_complete: bool,
) -> Result<PlaylistConflictOutcome, String> {
    let provider_tracks: Vec<(i64, Option<String>)> =
        provider_track_ids.iter().map(|&id| (id, None)).collect();
    apply_provider_playlist_membership_from_local_snapshot_with_dates(
        db,
        playlist_id,
        account_id,
        service_playlist_id,
        &provider_tracks,
        local_tracks_before_sync,
        observation_complete,
    )
    .await
}

/// Igual que [`apply_provider_playlist_membership_from_local_snapshot`],
/// recibiendo cada pista del proveedor emparejada con su fecha real `added_at`.
pub async fn apply_provider_playlist_membership_from_local_snapshot_with_dates(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    service_playlist_id: &str,
    provider_tracks: &[(i64, Option<String>)],
    local_tracks_before_sync: &[i64],
    observation_complete: bool,
) -> Result<PlaylistConflictOutcome, String> {
    // PL08 (#161): el tombstone gana antes que cualquier modo de conflicto.
    // Un pull que llegue después del borrado no debe resucitar ni el contenido
    // ni la huella del proveedor.
    if playlist_is_tombstoned(db, playlist_id).await? {
        tracing::debug!(
            playlist_id,
            "pull: playlist tombstoneada; no se aplica la pertenencia del proveedor"
        );
        return Ok(PlaylistConflictOutcome::SkippedDeleted);
    }

    let provider_track_ids: Vec<i64> = provider_tracks.iter().map(|(id, _)| *id).collect();
    let provider_added_at: Vec<Option<String>> =
        provider_tracks.iter().map(|(_, dt)| dt.clone()).collect();

    let mode = get_playlist_conflict_mode(db, playlist_id).await?;
    let current_tracks = read_playlist_track_ids(db, playlist_id).await?;

    // Con una observación parcial no se decide ni se actualiza la huella: el
    // sync ya insertó lo que alcanzó a ver. Local y editable recuperan su
    // pertenencia previa; gana_proveedor conserva lo ya importado (sin borrar).
    if !observation_complete {
        if mode != PlaylistConflictMode::ProviderWins && current_tracks != local_tracks_before_sync
        {
            replace_playlist_tracks(db, playlist_id, local_tracks_before_sync, None).await?;
        }
        return Ok(if mode == PlaylistConflictMode::ProviderWins {
            PlaylistConflictOutcome::Unchanged
        } else {
            PlaylistConflictOutcome::LocalKept
        });
    }

    let baseline =
        read_provider_tracks_snapshot(db, playlist_id, account_id, service_playlist_id).await?;
    let decision = decide_playlist_membership_update(
        mode,
        local_tracks_before_sync,
        &provider_track_ids,
        baseline.as_deref(),
    );

    let outcome = match decision {
        PlaylistConflictDecision::ApplyProvider => {
            if current_tracks == provider_track_ids {
                PlaylistConflictOutcome::Unchanged
            } else {
                replace_playlist_tracks(
                    db,
                    playlist_id,
                    &provider_track_ids,
                    Some(&provider_added_at),
                )
                .await?;
                PlaylistConflictOutcome::Applied
            }
        }
        PlaylistConflictDecision::KeepLocal => {
            if current_tracks != local_tracks_before_sync {
                replace_playlist_tracks(db, playlist_id, local_tracks_before_sync, None).await?;
            }
            PlaylistConflictOutcome::LocalKept
        }
        PlaylistConflictDecision::Review => {
            if current_tracks != local_tracks_before_sync {
                replace_playlist_tracks(db, playlist_id, local_tracks_before_sync, None).await?;
            }
            let local_value = serde_json::to_string(local_tracks_before_sync)
                .map_err(|e| format!("Failed to encode local playlist membership: {e}"))?;
            let provider_value = serde_json::to_string(&provider_track_ids)
                .map_err(|e| format!("Failed to encode provider playlist membership: {e}"))?;
            record_playlist_conflict_review(
                db,
                playlist_id,
                PlaylistConflictKind::Membership,
                &local_value,
                &provider_value,
            )
            .await?;
            PlaylistConflictOutcome::ReviewQueued
        }
    };

    remember_provider_playlist_tracks(
        db,
        playlist_id,
        account_id,
        service_playlist_id,
        &provider_track_ids,
    )
    .await?;
    Ok(outcome)
}

/// Rellena `playlist_tracks.added_at` solo en las filas existentes donde es
/// `NULL`, emparejando ocurrencias por `track_id` en el orden de la playlist.
///
/// Nunca sobrescribe una fecha existente ni altera orden, posiciones,
/// duplicados legítimos o ediciones locales.
pub async fn backfill_null_playlist_track_added_at(
    db: &SqlitePool,
    playlist_id: i64,
    provider_tracks: &[(i64, Option<String>)],
) -> Result<usize, String> {
    if provider_tracks.is_empty() || provider_tracks.iter().all(|(_, dt)| dt.is_none()) {
        return Ok(0);
    }

    let mut provider_dates_by_track: HashMap<i64, VecDeque<Option<String>>> = HashMap::new();
    for (track_id, raw_date) in provider_tracks {
        let normalized =
            crate::services::import_pagination::normalize_optional_added_at(raw_date.as_deref());
        provider_dates_by_track
            .entry(*track_id)
            .or_default()
            .push_back(normalized);
    }

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start playlist added_at backfill: {e}"))?;

    let rows: Vec<(i64, i64, Option<String>)> = sqlx::query_as(
        "SELECT id, track_id, added_at FROM playlist_tracks
         WHERE playlist_id = ?
         ORDER BY position ASC, id ASC",
    )
    .bind(playlist_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Failed to read playlist rows for added_at backfill: {e}"))?;

    let mut updated = 0usize;
    for (row_id, track_id, existing_added_at) in rows {
        let provider_date = provider_dates_by_track
            .get_mut(&track_id)
            .and_then(VecDeque::pop_front)
            .flatten();
        if existing_added_at.is_none() {
            if let Some(date) = provider_date {
                let res = sqlx::query(
                    "UPDATE playlist_tracks SET added_at = ? WHERE id = ? AND added_at IS NULL",
                )
                .bind(date)
                .bind(row_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("Failed to backfill playlist_tracks.added_at: {e}"))?;
                updated += res.rows_affected() as usize;
            }
        }
    }

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist added_at backfill: {e}"))?;
    Ok(updated)
}

pub async fn read_playlist_track_ids(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<Vec<i64>, String> {
    sqlx::query_scalar(
        "SELECT track_id FROM playlist_tracks
         WHERE playlist_id = ?
         ORDER BY position ASC, id ASC",
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read playlist membership: {e}"))
}

async fn replace_playlist_tracks(
    db: &SqlitePool,
    playlist_id: i64,
    track_ids: &[i64],
    provider_added_at: Option<&[Option<String>]>,
) -> Result<(), String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start playlist membership restore: {e}"))?;
    let existing: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT track_id, added_at FROM playlist_tracks
         WHERE playlist_id = ?
         ORDER BY position ASC, id ASC",
    )
    .bind(playlist_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| format!("Failed to read current playlist membership: {e}"))?;

    let previous_track_ids: Vec<i64> = existing.iter().map(|(track_id, _)| *track_id).collect();
    let mut added_at_by_track: HashMap<i64, VecDeque<Option<String>>> = HashMap::new();
    for (track_id, added_at) in existing {
        added_at_by_track
            .entry(track_id)
            .or_default()
            .push_back(added_at);
    }

    sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to clear playlist membership: {e}"))?;

    for (index, track_id) in track_ids.iter().enumerate() {
        let existing_added_at = added_at_by_track
            .get_mut(track_id)
            .and_then(VecDeque::pop_front)
            .flatten();
        let fallback_provider_added_at = provider_added_at
            .and_then(|dates| dates.get(index))
            .and_then(|d| {
                crate::services::import_pagination::normalize_optional_added_at(d.as_deref())
            });
        let added_at = existing_added_at.or(fallback_provider_added_at);
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at)
             VALUES (?, ?, ?, ?)",
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind(index as i64)
        .bind(added_at)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to restore playlist membership: {e}"))?;
    }

    sqlx::query(
        "UPDATE playlists
         SET track_count = (SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = ?),
             updated_at = CURRENT_TIMESTAMP
         WHERE id = ?",
    )
    .bind(playlist_id)
    .bind(playlist_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to reconcile restored playlist track count: {e}"))?;

    // La pertenencia de biblioteca (0112) es un espejo de la playlist: una
    // pista que el modo quitó no puede seguir contando como miembro.
    sqlx::query(
        "DELETE FROM library_memberships
         WHERE collection_type = 'playlist' AND collection_id = ?
           AND track_id NOT IN (
                SELECT track_id FROM playlist_tracks WHERE playlist_id = ?
           )",
    )
    .bind(playlist_id)
    .bind(playlist_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to reconcile playlist library memberships: {e}"))?;

    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist membership restore: {e}"))?;

    let restored: HashSet<i64> = track_ids.iter().copied().collect();
    for track_id in previous_track_ids
        .into_iter()
        .filter(|track_id| !restored.contains(track_id))
    {
        if let Err(error) =
            crate::services::library_membership::refresh_track_library_added_at(db, track_id).await
        {
            tracing::warn!(
                track_id,
                %error,
                "removed playlist membership could not refresh library_added_at"
            );
        }
    }
    Ok(())
}

/// Cierre común de una importación de playlist: aplica el modo de conflicto
/// (con observación parcial, restaura la pertenencia local en los modos que no
/// son «gana el proveedor») y después certifica la expansión canónica.
pub async fn finish_playlist_import(
    db: &SqlitePool,
    playlist_id: i64,
    expansion_failed: bool,
    account_id: i64,
    service_playlist_id: &str,
    provider_track_ids: &[i64],
    local_tracks_before_sync: &[i64],
) -> bool {
    let provider_tracks: Vec<(i64, Option<String>)> =
        provider_track_ids.iter().map(|&id| (id, None)).collect();
    finish_playlist_import_with_dates(
        db,
        playlist_id,
        expansion_failed,
        account_id,
        service_playlist_id,
        &provider_tracks,
        local_tracks_before_sync,
    )
    .await
}

/// Variante de [`finish_playlist_import`] para bucles multi-playlist: cierra
/// conflicto, posiciones y estado de expansión sin lanzar todavía el recálculo
/// de canónicas. El llamador ejecuta [`finalize_deferred_playlist_canonicalization`]
/// una sola vez al terminar el lote.
pub async fn finish_playlist_import_deferred(
    db: &SqlitePool,
    playlist_id: i64,
    expansion_failed: bool,
    account_id: i64,
    service_playlist_id: &str,
    provider_track_ids: &[i64],
    local_tracks_before_sync: &[i64],
) -> bool {
    let provider_tracks: Vec<(i64, Option<String>)> =
        provider_track_ids.iter().map(|&id| (id, None)).collect();
    finish_playlist_import_with_dates_deferred(
        db,
        playlist_id,
        expansion_failed,
        account_id,
        service_playlist_id,
        &provider_tracks,
        local_tracks_before_sync,
    )
    .await
}

/// Igual que [`finish_playlist_import`], recibiendo además las fechas reales
/// `added_at` reportadas por el proveedor para propagarlas al reemplazar y
/// rellenar filas previas con `added_at IS NULL` sin pisar fechas existentes ni
/// alterar orden, duplicados legítimos o ediciones locales.
pub async fn finish_playlist_import_with_dates(
    db: &SqlitePool,
    playlist_id: i64,
    expansion_failed: bool,
    account_id: i64,
    service_playlist_id: &str,
    provider_tracks: &[(i64, Option<String>)],
    local_tracks_before_sync: &[i64],
) -> bool {
    finish_playlist_import_with_dates_inner(
        db,
        playlist_id,
        expansion_failed,
        (account_id, service_playlist_id),
        provider_tracks,
        local_tracks_before_sync,
        true,
    )
    .await
}

/// Variante de [`finish_playlist_import_with_dates`] para bucles multi-playlist:
/// difiere la canonicalización a una sola pasada de lote vía
/// [`finalize_deferred_playlist_canonicalization`].
pub async fn finish_playlist_import_with_dates_deferred(
    db: &SqlitePool,
    playlist_id: i64,
    expansion_failed: bool,
    account_id: i64,
    service_playlist_id: &str,
    provider_tracks: &[(i64, Option<String>)],
    local_tracks_before_sync: &[i64],
) -> bool {
    finish_playlist_import_with_dates_inner(
        db,
        playlist_id,
        expansion_failed,
        (account_id, service_playlist_id),
        provider_tracks,
        local_tracks_before_sync,
        false,
    )
    .await
}

async fn finish_playlist_import_with_dates_inner(
    db: &SqlitePool,
    playlist_id: i64,
    expansion_failed: bool,
    (account_id, service_playlist_id): (i64, &str),
    provider_tracks: &[(i64, Option<String>)],
    local_tracks_before_sync: &[i64],
    canonicalize_immediately: bool,
) -> bool {
    // PL08 (#161): deletion wins. El upsert ya devuelve `None` para una
    // playlist tombstoneada, pero este cierre también lo comprueba: cualquier
    // ruta que llegue aquí con un id borrado no escribe pertenencia, huella,
    // estado de expansión ni canónica.
    match playlist_is_tombstoned(db, playlist_id).await {
        Ok(true) => {
            tracing::debug!(
                playlist_id,
                "pull: playlist tombstoneada; se omite el cierre de la importación"
            );
            return false;
        }
        Ok(false) => {}
        Err(error) => {
            tracing::warn!(
                playlist_id,
                %error,
                "pull: no se pudo comprobar el tombstone; se omite el cierre"
            );
            return false;
        }
    }

    let provider_track_ids: Vec<i64> = provider_tracks.iter().map(|(id, _)| *id).collect();

    // Restaurar pertenencia con una lista a la que le falta una pista
    // (enriquecimiento fallido o página caída) borraría una fila que el
    // proveedor sí tiene. La observación solo se considera completa cuando el
    // declarado y lo recorrido cuadran.
    let observation_complete = if expansion_failed {
        false
    } else {
        match read_reported_track_count(db, account_id, service_playlist_id).await {
            Ok(Some(reported)) => reported == provider_track_ids.len() as i64,
            Ok(reported) => {
                tracing::debug!(
                    playlist_id,
                    reported,
                    observed = provider_track_ids.len(),
                    "playlist conflict mode: declared total is unknown"
                );
                false
            }
            Err(error) => {
                tracing::warn!(
                    playlist_id,
                    %error,
                    "playlist conflict mode could not be verified; local membership is kept"
                );
                false
            }
        }
    };

    // Toda pista vista es evidencia para el enrutado (#77), con o sin modo
    // de conflicto que la aplique a la playlist local.
    if let Err(error) = crate::services::track_appearances::record_playlist_appearances(
        db,
        account_id,
        service_playlist_id,
        &provider_track_ids,
        observation_complete,
    )
    .await
    {
        tracing::warn!(
            playlist_id,
            %error,
            "playlist appearances could not be recorded"
        );
    }

    if let Err(error) = apply_provider_playlist_membership_from_local_snapshot_with_dates(
        db,
        playlist_id,
        account_id,
        service_playlist_id,
        provider_tracks,
        local_tracks_before_sync,
        observation_complete,
    )
    .await
    {
        tracing::warn!(
            playlist_id,
            %error,
            "playlist conflict mode could not be applied; local membership is kept"
        );
    }

    // Rellena filas existentes con `added_at IS NULL` sin pisar fechas previas
    // ni alterar orden, duplicados legítimos o ediciones locales.
    if let Err(error) =
        backfill_null_playlist_track_added_at(db, playlist_id, provider_tracks).await
    {
        tracing::warn!(
            playlist_id,
            %error,
            "playlist added_at backfill could not be applied"
        );
    }

    // PL08 (#161): el pull deja SIEMPRE posiciones canónicas 0..n-1, sea cual
    // sea el brazo del proveedor y aunque su expansión sea parcial. Es
    // idempotente y no cambia el recuento de ocurrencias.
    if let Err(error) = normalize_pulled_playlist_positions(db, playlist_id).await {
        tracing::warn!(
            playlist_id,
            %error,
            "pull: no se pudieron canonizar las posiciones de la playlist"
        );
    }

    // El proveedor volvió a listar la fuente: retira la marca de huérfana.
    if let Err(error) = clear_playlist_source_orphan(db, playlist_id, account_id).await {
        tracing::warn!(
            playlist_id,
            %error,
            "pull: no se pudo retirar la marca de playlist huérfana"
        );
    }

    if canonicalize_immediately {
        finish_playlist_expansion(db, playlist_id, expansion_failed).await
    } else {
        finish_playlist_expansion_deferred(db, playlist_id, expansion_failed).await
    }
}

/// Renumera las ocurrencias de una playlist a 0..n-1 conservando su orden
/// actual. Es la normalización del pull (PL08 #161): el modelo canónico fija
/// posiciones base 0 y los proveedores no tienen por qué publicarlas así.
pub async fn normalize_pulled_playlist_positions(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<usize, String> {
    let mut conn = db
        .acquire()
        .await
        .map_err(|e| format!("Failed to acquire connection to normalize positions: {e}"))?;
    crate::commands::playlists::recompact_playlist_tracks_in_conn(&mut conn, playlist_id).await
}

/// Marca una fuente ausente como huérfana (PL08 #161). La playlist local se
/// conserva: el proveedor ya no la lista, así que no vuelve a empujarse y la
/// vista lo puede avisar con `playlist_push_state.last_error`. La marca de
/// cuarentena (misma tabla que el modo espejo) deja constancia de la ausencia
/// de la fuente sin borrar la playlist ni sus pistas.
///
/// Devuelve `false` si no existe la fuente.
pub async fn mark_playlist_source_orphaned(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
    reason: &str,
) -> Result<bool, String> {
    if playlist_is_tombstoned(db, playlist_id).await? {
        return Ok(false);
    }
    let provider_playlist_id: Option<String> = sqlx::query_scalar(
        "SELECT service_playlist_id FROM playlist_sources
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read playlist source: {e}"))?;
    let Some(provider_playlist_id) = provider_playlist_id else {
        return Ok(false);
    };

    crate::services::sync_quarantine::mark_playlist_source_absent(
        db,
        account_id,
        &provider_playlist_id,
    )
    .await
    .map_err(|e| format!("Failed to quarantine absent playlist source: {e}"))?;
    crate::services::playlist_push::mark_push_orphaned(db, playlist_id, account_id, reason).await?;
    Ok(true)
}

/// Retira la marca de huérfana cuando el proveedor vuelve a listar la fuente.
pub async fn clear_playlist_source_orphan(
    db: &SqlitePool,
    playlist_id: i64,
    account_id: i64,
) -> Result<(), String> {
    let provider_playlist_id: Option<String> = sqlx::query_scalar(
        "SELECT service_playlist_id FROM playlist_sources
         WHERE playlist_id = ? AND account_id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read playlist source: {e}"))?;
    if let Some(provider_playlist_id) = provider_playlist_id {
        crate::services::sync_quarantine::mark_playlist_source_present(
            db,
            account_id,
            &provider_playlist_id,
        )
        .await
        .map_err(|e| format!("Failed to restore playlist source quarantine: {e}"))?;
    }
    crate::services::playlist_push::clear_push_orphan(db, playlist_id, account_id).await
}

async fn read_reported_track_count(
    db: &SqlitePool,
    account_id: i64,
    service_playlist_id: &str,
) -> Result<Option<i64>, String> {
    sqlx::query_scalar(
        "SELECT reported_track_count FROM playlist_sources
         WHERE account_id = ? AND service_playlist_id = ?",
    )
    .bind(account_id)
    .bind(service_playlist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read playlist declared total: {e}"))
    .map(|value| value.flatten())
}

/// Resultado de una pasada completa o incremental. Los contadores se leen de
/// las tablas canónicas al terminar, así que dos pasadas sobre los mismos datos
/// producen el mismo resumen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalizationSummary {
    pub playlists_examined: usize,
    pub canonicals: usize,
    pub playlists_linked: usize,
    pub merged_canonicals: usize,
    pub incomplete_playlists: usize,
    pub empty_playlists: usize,
}

/// Una fuente remota tal como se muestra en la ficha de una canónica.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistCanonicalSource {
    pub source_id: i64,
    pub playlist_id: i64,
    pub account_id: i64,
    pub account_name: Option<String>,
    pub account_email: Option<String>,
    pub service_id: i64,
    pub service_name: String,
    pub service_playlist_id: String,
    pub synced_at: Option<String>,
    pub snapshot_id: Option<String>,
    pub is_primary: bool,
}

/// Pertenencia de una playlist de origen a su canónica, con todas las fuentes
/// del grupo. `is_primary` describe a la playlist pedida, no a la fuente.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaylistCanonicalMembership {
    pub canonical_id: i64,
    pub is_primary: bool,
    pub sources: Vec<PlaylistCanonicalSource>,
}

#[derive(Debug, Clone)]
struct Candidate {
    playlist_id: i64,
    content_hash: String,
    track_count: i64,
    track_ids: BTreeSet<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CandidateSkip {
    Empty,
    Incomplete,
}

#[derive(Debug)]
enum CandidateLoadError {
    Skip(CandidateSkip),
    Database(String),
}

/// Marca la expansión de una fuente como completa solo si el total declarado
/// por el proveedor coincide con las ocurrencias locales. Es la costura que
/// debe llamarse DESPUÉS de recorrer todas las páginas; un fallo de expansión
/// usa [`mark_playlist_source_expansion_incomplete`].
pub async fn record_playlist_source_expansion(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<bool, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start playlist expansion update: {e}"))?;
    let complete = record_playlist_source_expansion_in_conn(&mut tx, playlist_id).await?;
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist expansion update: {e}"))?;
    Ok(complete)
}

/// Variante transaccional de [`record_playlist_source_expansion`].
pub async fn record_playlist_source_expansion_in_conn(
    conn: &mut SqliteConnection,
    playlist_id: i64,
) -> Result<bool, String> {
    let sources: Vec<(i64, Option<i64>)> = sqlx::query_as(
        "SELECT id, reported_track_count FROM playlist_sources
         WHERE playlist_id = ? ORDER BY id",
    )
    .bind(playlist_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("Failed to read playlist expansion sources: {e}"))?;
    let occurrences: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = ?")
            .bind(playlist_id)
            .fetch_one(&mut *conn)
            .await
            .map_err(|e| format!("Failed to count playlist expansion tracks: {e}"))?;
    let complete = occurrences > 0
        && !sources.is_empty()
        && sources
            .iter()
            .all(|(_, reported)| *reported == Some(occurrences));

    sqlx::query("UPDATE playlist_sources SET expansion_complete = ? WHERE playlist_id = ?")
        .bind(complete)
        .bind(playlist_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("Failed to record playlist expansion state: {e}"))?;

    Ok(complete)
}

/// Invalidación explícita para rutas que saben que una página o una playlist
/// falló. Retira la membresía canónica en la misma transacción.
pub async fn mark_playlist_source_expansion_incomplete(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<(), String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start playlist expansion invalidation: {e}"))?;
    mark_playlist_source_expansion_incomplete_in_conn(&mut tx, playlist_id).await?;
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist expansion invalidation: {e}"))?;
    Ok(())
}

/// Variante transaccional de [`mark_playlist_source_expansion_incomplete`].
pub async fn mark_playlist_source_expansion_incomplete_in_conn(
    conn: &mut SqliteConnection,
    playlist_id: i64,
) -> Result<(), String> {
    sqlx::query("UPDATE playlist_sources SET expansion_complete = 0 WHERE playlist_id = ?")
        .bind(playlist_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("Failed to invalidate playlist expansion: {e}"))?;
    canonicalize_playlist_in_conn(conn, playlist_id).await?;
    Ok(())
}

/// Recalcula todas las canónicas en una transacción propia.
pub async fn canonicalize_playlists(db: &SqlitePool) -> Result<CanonicalizationSummary, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start playlist canonicalization: {e}"))?;
    let summary = canonicalize_playlists_in_conn(&mut tx).await?;
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist canonicalization: {e}"))?;
    Ok(summary)
}

/// Cierra la expansión de una playlist al terminar su importación (#398).
///
/// El llamador recorre todas las páginas del proveedor, registra cada pista en
/// `playlist_tracks` y recompacta posiciones; aquí se certifica el total
/// declarado y se recalcula el grupo canónico al que pertenece. Un fallo de
/// expansión (`expansion_failed`) marca la fuente como incompleta y deshace su
/// membresía: una copia a medias nunca se fusiona con una completa. Devuelve
/// `true` solo cuando la fuente quedó certificada.
///
/// Un fallo de base de datos no propaga el error: la playlist queda sin
/// membresía (el estado seguro) y el sync continúa con las demás.
pub async fn finish_playlist_expansion(
    db: &SqlitePool,
    playlist_id: i64,
    expansion_failed: bool,
) -> bool {
    let result: Result<bool, String> = async {
        if expansion_failed {
            mark_playlist_source_expansion_incomplete(db, playlist_id).await?;
            return Ok(false);
        }
        let complete = record_playlist_source_expansion(db, playlist_id).await?;
        canonicalize_playlist(db, playlist_id).await?;
        Ok(complete)
    }
    .await;

    match result {
        Ok(complete) => complete,
        Err(error) => {
            tracing::warn!(
                playlist_id,
                %error,
                "playlist expansion could not be closed; left unmerged"
            );
            false
        }
    }
}

/// Variante de [`finish_playlist_expansion`] para bucles de sync multi-playlist:
/// certifica (o invalida) la expansión de `playlist_id` sin escanear el catálogo.
/// El llamador debe invocar [`finalize_deferred_playlist_canonicalization`] al
/// terminar el lote (también en rutas de error parcial).
pub async fn finish_playlist_expansion_deferred(
    db: &SqlitePool,
    playlist_id: i64,
    expansion_failed: bool,
) -> bool {
    let result: Result<bool, String> = async {
        if expansion_failed {
            let mut tx = db
                .begin_with("BEGIN IMMEDIATE")
                .await
                .map_err(|e| format!("Failed to start playlist expansion invalidation: {e}"))?;
            sqlx::query("UPDATE playlist_sources SET expansion_complete = 0 WHERE playlist_id = ?")
                .bind(playlist_id)
                .execute(&mut *tx)
                .await
                .map_err(|e| format!("Failed to invalidate playlist expansion: {e}"))?;
            remove_member(&mut tx, playlist_id).await?;
            tx.commit()
                .await
                .map_err(|e| format!("Failed to commit playlist expansion invalidation: {e}"))?;
            return Ok(false);
        }
        record_playlist_source_expansion(db, playlist_id).await
    }
    .await;

    match result {
        Ok(complete) => complete,
        Err(error) => {
            tracing::warn!(
                playlist_id,
                %error,
                "playlist expansion could not be closed (deferred); left unmerged"
            );
            false
        }
    }
}

/// Ejecuta una única pasada por lotes de canonicalización al cerrar un bucle
/// multi-playlist que usó las variantes `*_deferred`. Los errores se registran
/// sin abortar el resultado del sync, igual que [`finish_playlist_expansion`].
pub async fn finalize_deferred_playlist_canonicalization(db: &SqlitePool) {
    if let Err(error) = canonicalize_playlists(db).await {
        tracing::warn!(
            %error,
            "deferred batch playlist canonicalization failed; playlists left in safe state"
        );
    }
}

/// Recalcula una playlist y las copias de su nombre. Es la costura que usan los
/// importadores después de recompactar: no escanea todo el catálogo por cada
/// playlist, pero sí repara el grupo completo al que pertenece.
pub async fn canonicalize_playlist(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<CanonicalizationSummary, String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| format!("Failed to start playlist canonicalization: {e}"))?;
    let summary = canonicalize_playlist_in_conn(&mut tx, playlist_id).await?;
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist canonicalization: {e}"))?;
    Ok(summary)
}

/// Variante transaccional para que sanitización, renombrado y borrado confirmen
/// la agrupación en la misma transacción que su cambio de contenido.
pub async fn canonicalize_playlist_in_conn(
    conn: &mut SqliteConnection,
    playlist_id: i64,
) -> Result<CanonicalizationSummary, String> {
    let old_normalized_name: Option<String> = sqlx::query_scalar(
        "SELECT c.normalized_name
         FROM playlist_canonical_members m
         JOIN playlist_canonicals c ON c.id = m.canonical_id
         WHERE m.playlist_id = ?",
    )
    .bind(playlist_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| format!("Failed to read previous playlist canonical: {e}"))?;

    let playlist: Option<(String,)> = sqlx::query_as(
        "SELECT name FROM playlists
         WHERE id = ? AND deleted_at IS NULL AND COALESCE(is_smart, 0) = 0 AND local_uuid IS NULL",
    )
    .bind(playlist_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| format!("Failed to read playlist {playlist_id}: {e}"))?;

    let normalized_name = playlist
        .as_ref()
        .map(|(name,)| normalize_playlist_name(name))
        .or(old_normalized_name);

    // Si la playlist cambió de nombre, de contenido o de elegibilidad, su
    // membresía vieja no puede seguir apuntando a la huella anterior.
    sqlx::query("DELETE FROM playlist_canonical_members WHERE playlist_id = ?")
        .bind(playlist_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("Failed to clear playlist canonical member: {e}"))?;

    let mut incomplete = 0usize;
    let mut empty = 0usize;
    if let Some(normalized_name) = normalized_name.filter(|name| !name.is_empty()) {
        let playlists: Vec<(i64, String)> = sqlx::query_as(
            "SELECT p.id, p.name
             FROM playlists p
             WHERE p.deleted_at IS NULL
               AND COALESCE(p.is_smart, 0) = 0
               AND p.local_uuid IS NULL
               AND EXISTS (SELECT 1 FROM playlist_sources ps WHERE ps.playlist_id = p.id)
             ORDER BY p.id",
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| format!("Failed to list remote playlists: {e}"))?;

        let mut groups: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
        for (candidate_id, candidate_name) in playlists {
            if normalize_playlist_name(&candidate_name) != normalized_name {
                continue;
            }

            match load_candidate(&mut *conn, candidate_id).await {
                Ok(candidate) => groups
                    .entry(candidate.content_hash.clone())
                    .or_default()
                    .push(candidate),
                Err(CandidateLoadError::Skip(CandidateSkip::Empty)) => {
                    remove_member(&mut *conn, candidate_id).await?;
                    if candidate_id == playlist_id {
                        empty += 1;
                    }
                }
                Err(CandidateLoadError::Skip(CandidateSkip::Incomplete)) => {
                    remove_member(&mut *conn, candidate_id).await?;
                    if candidate_id == playlist_id {
                        incomplete += 1;
                    }
                }
                Err(CandidateLoadError::Database(error)) => return Err(error),
            }
        }

        // #75: los casi duplicados (>= 90 % Jaccard) se registran para
        // revisión; solo un par fusionado a mano une sus grupos exactos.
        let members: Vec<NameGroupMember<'_>> = groups
            .values()
            .flatten()
            .map(|candidate| NameGroupMember {
                playlist_id: candidate.playlist_id,
                content_hash: &candidate.content_hash,
                track_ids: &candidate.track_ids,
            })
            .collect();
        let merged_pairs =
            reconcile_name_group(&mut *conn, &normalized_name, playlist_id, &members).await?;
        let groups = union_merged_groups(
            groups.into_values().collect(),
            |candidate: &Candidate| candidate.playlist_id,
            &merged_pairs,
        );

        for candidates in groups {
            persist_group(&mut *conn, &normalized_name, candidates).await?;
        }
    } else {
        forget_playlist(&mut *conn, playlist_id).await?;
    }

    prune_empty_canonicals(&mut *conn).await?;
    read_summary(&mut *conn, 1, incomplete, empty).await
}

/// Recalcula el catálogo dentro de una transacción ya abierta en una sola
/// pasada por lotes (O(N) consultas SQLite en lugar de O(N²)).
pub async fn canonicalize_playlists_in_conn(
    conn: &mut SqliteConnection,
) -> Result<CanonicalizationSummary, String> {
    let eligible_playlists: Vec<(i64, String)> = sqlx::query_as(
        "SELECT p.id, p.name
         FROM playlists p
         WHERE p.deleted_at IS NULL
           AND COALESCE(p.is_smart, 0) = 0
           AND p.local_uuid IS NULL
           AND EXISTS (SELECT 1 FROM playlist_sources ps WHERE ps.playlist_id = p.id)
         ORDER BY p.id",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("Failed to list remote playlists: {e}"))?;

    // Retira cualquier membresía canónica de playlists que dejaron de ser
    // elegibles (tombstoneadas, smart, locales o sin fuentes remotas).
    sqlx::query(
        "DELETE FROM playlist_canonical_members
         WHERE playlist_id NOT IN (
             SELECT p.id
             FROM playlists p
             WHERE p.deleted_at IS NULL
               AND COALESCE(p.is_smart, 0) = 0
               AND p.local_uuid IS NULL
               AND EXISTS (SELECT 1 FROM playlist_sources ps WHERE ps.playlist_id = p.id)
         )",
    )
    .execute(&mut *conn)
    .await
    .map_err(|e| format!("Failed to clear ineligible playlist canonical members: {e}"))?;

    let playlists_examined = eligible_playlists.len();
    let mut name_groups: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    for (playlist_id, name) in eligible_playlists {
        let normalized_name = normalize_playlist_name(&name);
        if normalized_name.is_empty() {
            remove_member(&mut *conn, playlist_id).await?;
            forget_playlist(&mut *conn, playlist_id).await?;
        } else {
            name_groups
                .entry(normalized_name)
                .or_default()
                .push(playlist_id);
        }
    }

    let mut sources_by_playlist: HashMap<i64, Vec<(i64, Option<i64>, Option<i64>)>> =
        HashMap::new();
    let mut tracks_by_playlist: HashMap<i64, Vec<i64>> = HashMap::new();

    if !name_groups.is_empty() {
        let source_rows: Vec<(i64, i64, Option<i64>, Option<i64>)> = sqlx::query_as(
            "SELECT ps.playlist_id, ps.id, ps.reported_track_count, ps.expansion_complete
             FROM playlist_sources ps
             JOIN playlists p ON p.id = ps.playlist_id
             WHERE p.deleted_at IS NULL
               AND COALESCE(p.is_smart, 0) = 0
               AND p.local_uuid IS NULL
             ORDER BY ps.playlist_id, ps.id",
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| format!("Failed to list playlist sources for canonicalization: {e}"))?;
        for (playlist_id, source_id, reported, complete) in source_rows {
            sources_by_playlist
                .entry(playlist_id)
                .or_default()
                .push((source_id, reported, complete));
        }

        let track_rows: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT pt.playlist_id, pt.track_id
             FROM playlist_tracks pt
             JOIN playlists p ON p.id = pt.playlist_id
             WHERE p.deleted_at IS NULL
               AND COALESCE(p.is_smart, 0) = 0
               AND p.local_uuid IS NULL
               AND EXISTS (SELECT 1 FROM playlist_sources ps WHERE ps.playlist_id = p.id)
             ORDER BY pt.playlist_id, pt.track_id",
        )
        .fetch_all(&mut *conn)
        .await
        .map_err(|e| format!("Failed to list playlist tracks for canonicalization: {e}"))?;
        for (playlist_id, track_id) in track_rows {
            tracks_by_playlist
                .entry(playlist_id)
                .or_default()
                .push(track_id);
        }
    }

    let mut incomplete = 0usize;
    let mut empty = 0usize;
    let mut exact_groups_by_name: BTreeMap<String, BTreeMap<String, Vec<Candidate>>> =
        BTreeMap::new();

    for (normalized_name, playlist_ids) in name_groups {
        let mut groups: BTreeMap<String, Vec<Candidate>> = BTreeMap::new();
        for playlist_id in playlist_ids {
            let sources = sources_by_playlist
                .get(&playlist_id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let track_ids = tracks_by_playlist.remove(&playlist_id).unwrap_or_default();
            match build_candidate(playlist_id, sources, track_ids) {
                Ok(candidate) => groups
                    .entry(candidate.content_hash.clone())
                    .or_default()
                    .push(candidate),
                Err(CandidateSkip::Empty) => {
                    remove_member(&mut *conn, playlist_id).await?;
                    empty += 1;
                }
                Err(CandidateSkip::Incomplete) => {
                    remove_member(&mut *conn, playlist_id).await?;
                    incomplete += 1;
                }
            }
        }
        if !groups.is_empty() {
            exact_groups_by_name.insert(normalized_name, groups);
        }
    }

    let merged_by_name = {
        let members_by_name: BTreeMap<String, Vec<NameGroupMember<'_>>> = exact_groups_by_name
            .iter()
            .map(|(normalized_name, groups)| {
                let members = groups
                    .values()
                    .flatten()
                    .map(|candidate| NameGroupMember {
                        playlist_id: candidate.playlist_id,
                        content_hash: &candidate.content_hash,
                        track_ids: &candidate.track_ids,
                    })
                    .collect();
                (normalized_name.clone(), members)
            })
            .collect();
        reconcile_all_name_groups(&mut *conn, &members_by_name).await?
    };

    for (normalized_name, groups) in exact_groups_by_name {
        let merged_pairs = merged_by_name
            .get(&normalized_name)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let groups = union_merged_groups(
            groups.into_values().collect(),
            |candidate: &Candidate| candidate.playlist_id,
            merged_pairs,
        );
        for candidates in groups {
            persist_group(&mut *conn, &normalized_name, candidates).await?;
        }
    }

    prune_empty_canonicals(conn).await?;
    read_summary(conn, playlists_examined, incomplete, empty).await
}

/// Lee la canónica de una playlist y todas sus fuentes. Una playlist local,
/// smart, vacía o incompleta no tiene membresía y devuelve `None`.
pub async fn get_playlist_canonical_membership(
    db: &SqlitePool,
    playlist_id: i64,
) -> Result<Option<PlaylistCanonicalMembership>, String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to start playlist canonical read: {e}"))?;
    let membership = get_playlist_canonical_membership_in_conn(&mut tx, playlist_id).await?;
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit playlist canonical read: {e}"))?;
    Ok(membership)
}

/// Membership read inside the caller's transaction, so playlist fields and
/// canonical sources come from the same SQLite snapshot.
pub async fn get_playlist_canonical_membership_in_conn(
    conn: &mut SqliteConnection,
    playlist_id: i64,
) -> Result<Option<PlaylistCanonicalMembership>, String> {
    // Una sola sentencia: la pertenencia, la primaria derivada y las fuentes
    // salen del mismo snapshot de SQLite, incluso si otra conexión recanonicalza.
    let rows: Vec<(
        i64,
        i64,
        i64,
        i64,
        i64,
        Option<String>,
        Option<String>,
        i64,
        String,
        String,
        Option<String>,
        Option<String>,
        i64,
    )> = sqlx::query_as(
        r#"
        WITH requested AS (
            SELECT canonical_id
            FROM playlist_canonical_members
            WHERE playlist_id = ?
        ),
        canonical AS (
            SELECT c.id,
                   (
                       SELECT primary_member.playlist_id
                       FROM playlist_canonical_members primary_member
                       JOIN playlists primary_playlist
                           ON primary_playlist.id = primary_member.playlist_id
                       WHERE primary_member.canonical_id = c.id
                       ORDER BY COALESCE(primary_playlist.created_at, '9999-12-31 23:59:59'),
                                primary_playlist.id
                       LIMIT 1
                   ) AS primary_playlist_id
            FROM playlist_canonicals c
            JOIN requested r ON r.canonical_id = c.id
        )
        SELECT c.id,
               c.primary_playlist_id,
               ps.id,
               ps.playlist_id,
               ps.account_id,
               COALESCE(NULLIF(TRIM(a.display_name), ''), a.email),
               a.email,
               ps.service_id,
               s.name,
               ps.service_playlist_id,
               ps.synced_at,
               ps.snapshot_id,
               CASE WHEN ps.playlist_id = c.primary_playlist_id
                     AND ps.id = (
                         SELECT MIN(primary_source.id)
                         FROM playlist_sources primary_source
                         WHERE primary_source.playlist_id = c.primary_playlist_id
                     )
                    THEN 1 ELSE 0 END
        FROM canonical c
        JOIN playlist_canonical_members m ON m.canonical_id = c.id
        JOIN playlist_sources ps ON ps.playlist_id = m.playlist_id
        JOIN playlists p ON p.id = ps.playlist_id
        JOIN accounts a ON a.id = ps.account_id
        JOIN services s ON s.id = ps.service_id
        ORDER BY CASE WHEN ps.playlist_id = c.primary_playlist_id
                           AND ps.id = (
                               SELECT MIN(primary_source.id)
                               FROM playlist_sources primary_source
                               WHERE primary_source.playlist_id = c.primary_playlist_id
                           )
                      THEN 0 ELSE 1 END,
                 p.created_at ASC,
                 ps.id ASC
        "#,
    )
    .bind(playlist_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("Failed to list playlist canonical sources: {e}"))?;

    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let canonical_id = first.0;
    let primary_playlist_id = first.1;

    let sources = rows
        .into_iter()
        .map(
            |(
                _canonical_id,
                _primary_playlist_id,
                source_id,
                source_playlist_id,
                account_id,
                account_name,
                account_email,
                service_id,
                service_name,
                service_playlist_id,
                synced_at,
                snapshot_id,
                is_primary,
            )| PlaylistCanonicalSource {
                source_id,
                playlist_id: source_playlist_id,
                account_id,
                account_name,
                account_email,
                service_id,
                service_name,
                service_playlist_id,
                synced_at,
                snapshot_id,
                is_primary: is_primary != 0,
            },
        )
        .collect();

    Ok(Some(PlaylistCanonicalMembership {
        canonical_id,
        is_primary: primary_playlist_id == playlist_id,
        sources,
    }))
}

fn normalize_playlist_name(name: &str) -> String {
    let lowered = name.to_lowercase();
    let folded: String = lowered
        .chars()
        .filter(|character| !is_combining_mark(*character))
        .map(fold_latin_accent)
        .collect();
    let mut normalized = folded.split_whitespace().collect::<Vec<_>>().join(" ");

    loop {
        let without_suffix = COPY_SUFFIXES.iter().find_map(|suffix| {
            normalized
                .strip_suffix(suffix)
                .map(str::trim_end)
                .filter(|base| !base.is_empty())
        });
        match without_suffix {
            Some(base) => normalized = base.to_string(),
            None => return normalized,
        }
    }
}

const COPY_SUFFIXES: &[&str] = &[
    "(copy)",
    "[copy]",
    "- copy",
    "– copy",
    "— copy",
    "(copia)",
    "[copia]",
    " copy",
    " copia",
    "- copia",
    "– copia",
    "— copia",
];

fn is_combining_mark(character: char) -> bool {
    matches!(
        character,
        '\u{0300}'..='\u{036f}'
            | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe20}'..='\u{fe2f}'
    )
}

/// Pliegue de los acentes latinos precompuestos más comunes. Los nombres de
/// playlist llegan en UTF-8 y no conviene añadir una dependencia de Unicode
/// completa para esta normalización acotada.
fn fold_latin_accent(character: char) -> char {
    match character {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ǟ' | 'ǡ' | 'ǻ' | 'ȁ' | 'ȃ'
        | 'ȧ' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ȅ' | 'ȇ' | 'ȩ' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' | 'ǵ' => 'g',
        'ĥ' => 'h',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ǐ' | 'ȉ' | 'ȋ' => 'i',
        'ĵ' | 'ǰ' => 'j',
        'ķ' | 'ǩ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ȴ' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ǹ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ō' | 'ŏ' | 'ő' | 'ơ' | 'ǒ' | 'ǫ' | 'ǭ' | 'ǿ' | 'ȍ' | 'ȏ'
        | 'ȫ' | 'ȭ' | 'ȯ' | 'ȱ' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
        'ţ' | 'ť' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ư' | 'ǔ' | 'ǖ' | 'ǘ' | 'ǚ'
        | 'ǜ' | 'ȕ' | 'ȗ' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

async fn load_candidate(
    conn: &mut SqliteConnection,
    playlist_id: i64,
) -> Result<Candidate, CandidateLoadError> {
    let sources: Vec<(i64, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT id, reported_track_count, expansion_complete FROM playlist_sources
         WHERE playlist_id = ? ORDER BY id",
    )
    .bind(playlist_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| {
        CandidateLoadError::Database(format!(
            "Failed to read playlist sources for {playlist_id}: {e}"
        ))
    })?;

    if sources.is_empty() {
        return Err(CandidateLoadError::Skip(CandidateSkip::Incomplete));
    }

    let track_rows: Vec<(i64,)> = sqlx::query_as(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY track_id",
    )
    .bind(playlist_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| {
        CandidateLoadError::Database(format!(
            "Failed to read playlist tracks for {playlist_id}: {e}"
        ))
    })?;

    let track_ids_vec: Vec<i64> = track_rows.into_iter().map(|(track_id,)| track_id).collect();
    build_candidate(playlist_id, &sources, track_ids_vec).map_err(CandidateLoadError::Skip)
}

fn build_candidate(
    playlist_id: i64,
    sources: &[(i64, Option<i64>, Option<i64>)],
    track_rows: Vec<i64>,
) -> Result<Candidate, CandidateSkip> {
    if sources.is_empty() {
        return Err(CandidateSkip::Incomplete);
    }

    if track_rows.is_empty() {
        return Err(CandidateSkip::Empty);
    }

    let occurrences = track_rows.len() as i64;
    if sources
        .iter()
        .any(|(_, reported, complete)| *reported != Some(occurrences) || *complete != Some(1))
    {
        return Err(CandidateSkip::Incomplete);
    }

    let track_ids: BTreeSet<i64> = track_rows.into_iter().collect();
    let mut hasher = Sha256::new();
    hasher.update(b"syncify.playlist.content.v1\0");
    for track_id in &track_ids {
        hasher.update(track_id.to_be_bytes());
    }

    Ok(Candidate {
        playlist_id,
        content_hash: format!("{:x}", hasher.finalize()),
        track_count: track_ids.len() as i64,
        track_ids,
    })
}

async fn persist_group(
    conn: &mut SqliteConnection,
    normalized_name: &str,
    candidates: Vec<Candidate>,
) -> Result<(), String> {
    let representative = candidates
        .first()
        .ok_or_else(|| "Cannot persist an empty playlist canonical group".to_string())?;

    let canonical_id: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO playlist_canonicals
            (normalized_name, content_hash, track_count)
        VALUES (?, ?, ?)
        ON CONFLICT(normalized_name, content_hash) DO UPDATE SET
            track_count = excluded.track_count,
            updated_at = CASE
                WHEN playlist_canonicals.track_count != excluded.track_count
                THEN CURRENT_TIMESTAMP
                ELSE playlist_canonicals.updated_at
            END
        RETURNING id
        "#,
    )
    .bind(normalized_name)
    .bind(&representative.content_hash)
    .bind(representative.track_count)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| format!("Failed to upsert playlist canonical: {e}"))?;

    for candidate in candidates {
        sqlx::query(
            "INSERT INTO playlist_canonical_members (canonical_id, playlist_id)
             VALUES (?, ?)
             ON CONFLICT(playlist_id) DO UPDATE SET canonical_id = excluded.canonical_id",
        )
        .bind(canonical_id)
        .bind(candidate.playlist_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| format!("Failed to link playlist canonical member: {e}"))?;
    }

    Ok(())
}

async fn remove_member(conn: &mut SqliteConnection, playlist_id: i64) -> Result<(), String> {
    sqlx::query("DELETE FROM playlist_canonical_members WHERE playlist_id = ?")
        .bind(playlist_id)
        .execute(conn)
        .await
        .map_err(|e| format!("Failed to remove ineligible playlist canonical member: {e}"))?;
    Ok(())
}

async fn prune_empty_canonicals(conn: &mut SqliteConnection) -> Result<(), String> {
    sqlx::query(
        "DELETE FROM playlist_canonicals
         WHERE NOT EXISTS (
             SELECT 1 FROM playlist_canonical_members m
             WHERE m.canonical_id = playlist_canonicals.id
         )",
    )
    .execute(conn)
    .await
    .map_err(|e| format!("Failed to prune empty playlist canonicals: {e}"))?;
    Ok(())
}

async fn read_summary(
    conn: &mut SqliteConnection,
    playlists_examined: usize,
    incomplete_playlists: usize,
    empty_playlists: usize,
) -> Result<CanonicalizationSummary, String> {
    let counts: (i64, i64, i64) = sqlx::query_as(
        r#"
        SELECT
            (SELECT COUNT(*) FROM playlist_canonicals c
             WHERE EXISTS (SELECT 1 FROM playlist_canonical_members m WHERE m.canonical_id = c.id)),
            (SELECT COUNT(*) FROM playlist_canonical_members),
            (SELECT COUNT(*) FROM playlist_canonicals c
             WHERE (SELECT COUNT(*) FROM playlist_canonical_members m WHERE m.canonical_id = c.id) > 1)
        "#,
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| format!("Failed to summarize playlist canonicals: {e}"))?;

    Ok(CanonicalizationSummary {
        playlists_examined,
        canonicals: counts.0 as usize,
        playlists_linked: counts.1 as usize,
        merged_canonicals: counts.2 as usize,
        incomplete_playlists,
        empty_playlists,
    })
}

#[cfg(test)]
mod tests {
    use sqlx::{Pool, Sqlite};

    use crate::services::playlist_canonical::{
        canonicalize_playlist, canonicalize_playlists, get_playlist_canonical_membership,
        record_playlist_source_expansion,
    };

    async fn migrated_pool() -> Pool<Sqlite> {
        let pool = crate::db::test_migrated_memory_pool().await;
        pool
    }

    async fn seed_account(pool: &Pool<Sqlite>, service: &str, label: &str) -> i64 {
        sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, email)
             SELECT id, ?, ? FROM services WHERE name = ? RETURNING id",
        )
        .bind(label)
        .bind(format!("{label}@example.test"))
        .bind(service)
        .fetch_one(pool)
        .await
        .expect("cuenta sembrada")
    }

    async fn seed_tracks(pool: &Pool<Sqlite>, count: i64) -> Vec<i64> {
        let mut ids = Vec::new();
        for index in 0..count {
            let id =
                sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id")
                    .bind(format!("Track {index}"))
                    .bind(format!("CANON-{}-{index}", uuid::Uuid::new_v4()))
                    .fetch_one(pool)
                    .await
                    .expect("track sembrada");
            ids.push(id);
        }
        ids
    }

    /// Fuente remota con cuenta, servicio y contenido. `declared_count` es la
    /// declaración del proveedor: diferirlo de las filas simula expansión
    /// incompleta incluso cuando el contador local se reconcilia después.
    async fn seed_remote_playlist(
        pool: &Pool<Sqlite>,
        account_id: i64,
        remote_id: &str,
        name: &str,
        declared_count: i64,
        track_ids: &[i64],
        created_at: &str,
    ) -> i64 {
        let playlist_id = sqlx::query_scalar(
            "INSERT INTO playlists
                (account_id, service_playlist_id, name, track_count, created_at, updated_at)
             VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(account_id)
        .bind(remote_id)
        .bind(name)
        .bind(declared_count)
        .bind(created_at)
        .bind(created_at)
        .fetch_one(pool)
        .await
        .expect("playlist remota sembrada");

        sqlx::query(
            "INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
             SELECT ?, ?, service_id, ? FROM accounts WHERE id = ?",
        )
        .bind(playlist_id)
        .bind(account_id)
        .bind(remote_id)
        .bind(account_id)
        .execute(pool)
        .await
        .expect("fuente remota sembrada");

        for (position, track_id) in track_ids.iter().enumerate() {
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position)
                 VALUES (?, ?, ?)",
            )
            .bind(playlist_id)
            .bind(track_id)
            .bind(position as i64 + 1)
            .execute(pool)
            .await
            .expect("pista enlazada");
        }

        let has_expansion_state: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM pragma_table_info('playlist_sources')
             WHERE name = 'expansion_complete'",
        )
        .fetch_one(pool)
        .await
        .expect("esquema de expansión consultado");
        if has_expansion_state > 0 {
            record_playlist_source_expansion(pool, playlist_id)
                .await
                .expect("estado de expansión registrado");
        }

        playlist_id
    }

    #[tokio::test]
    async fn exact_copies_cross_accounts_and_services_share_the_oldest_source() {
        let pool = migrated_pool().await;
        let spotify_a = seed_account(&pool, "spotify", "Spotify A").await;
        let spotify_b = seed_account(&pool, "spotify", "Spotify B").await;
        let qobuz = seed_account(&pool, "qobuz", "Qobuz").await;
        let tracks = seed_tracks(&pool, 2).await;

        let oldest = seed_remote_playlist(
            &pool,
            spotify_a,
            "sp-road",
            "  Road Trip  ",
            2,
            &[tracks[0], tracks[1]],
            "2024-01-01 00:00:00",
        )
        .await;
        let same_account_copy = seed_remote_playlist(
            &pool,
            spotify_a,
            "sp-road-copy",
            "road trip",
            2,
            &[tracks[1], tracks[0]],
            "2024-02-01 00:00:00",
        )
        .await;
        let other_service = seed_remote_playlist(
            &pool,
            qobuz,
            "qb-road",
            "ROAD TRIP",
            3,
            &[tracks[0], tracks[1], tracks[0]],
            "2024-03-01 00:00:00",
        )
        .await;
        let _other_account = seed_remote_playlist(
            &pool,
            spotify_b,
            "sp-road-b",
            "Road Trip",
            2,
            &[tracks[1], tracks[0]],
            "2024-04-01 00:00:00",
        )
        .await;

        let summary = canonicalize_playlists(&pool)
            .await
            .expect("canonicalización de catálogo");

        assert_eq!(summary.canonicals, 1);
        assert_eq!(summary.merged_canonicals, 1);
        assert_eq!(summary.playlists_linked, 4);

        for playlist_id in [oldest, same_account_copy, other_service] {
            let membership = get_playlist_canonical_membership(&pool, playlist_id)
                .await
                .expect("ficha canónica")
                .expect("playlist participa");
            assert_eq!(membership.sources.len(), 4);
            assert_eq!(membership.is_primary, playlist_id == oldest);
            assert_eq!(
                membership
                    .sources
                    .iter()
                    .filter(|source| source.is_primary)
                    .count(),
                1
            );
            assert_eq!(
                membership
                    .sources
                    .iter()
                    .find(|source| source.is_primary)
                    .unwrap()
                    .playlist_id,
                oldest
            );
            assert!(membership
                .sources
                .iter()
                .any(|source| source.account_id == spotify_a));
            assert!(membership
                .sources
                .iter()
                .any(|source| source.account_id == spotify_b));
            assert!(membership
                .sources
                .iter()
                .any(|source| source.service_name == "qobuz"));
        }
    }

    #[tokio::test]
    async fn same_name_with_different_content_stays_separate() {
        let pool = migrated_pool().await;
        let account = seed_account(&pool, "spotify", "Spotify").await;
        let tracks = seed_tracks(&pool, 3).await;
        let first = seed_remote_playlist(
            &pool,
            account,
            "sp-first",
            "Mix",
            2,
            &tracks[..2],
            "2024-01-01 00:00:00",
        )
        .await;
        let second = seed_remote_playlist(
            &pool,
            account,
            "sp-second",
            " MIX ",
            2,
            &[tracks[0], tracks[2]],
            "2024-01-02 00:00:00",
        )
        .await;

        let summary = canonicalize_playlists(&pool)
            .await
            .expect("canonicalización");

        assert_eq!(summary.canonicals, 2);
        assert_eq!(summary.merged_canonicals, 0);
        let first_membership = get_playlist_canonical_membership(&pool, first)
            .await
            .expect("primera ficha")
            .expect("primera participa");
        let second_membership = get_playlist_canonical_membership(&pool, second)
            .await
            .expect("segunda ficha")
            .expect("segunda participa");
        assert_ne!(
            first_membership.canonical_id,
            second_membership.canonical_id
        );
        assert_eq!(first_membership.sources.len(), 1);
        assert_eq!(second_membership.sources.len(), 1);
    }

    #[tokio::test]
    async fn changed_content_splits_from_its_copy_and_reruns_are_idempotent() {
        let pool = migrated_pool().await;
        let account = seed_account(&pool, "qobuz", "Qobuz").await;
        let tracks = seed_tracks(&pool, 3).await;
        let first = seed_remote_playlist(
            &pool,
            account,
            "qb-first",
            "Split",
            2,
            &[tracks[0], tracks[1]],
            "2024-01-01 00:00:00",
        )
        .await;
        let second = seed_remote_playlist(
            &pool,
            account,
            "qb-second",
            "split",
            2,
            &[tracks[1], tracks[0]],
            "2024-01-02 00:00:00",
        )
        .await;

        canonicalize_playlists(&pool).await.expect("fusión inicial");
        let before = get_playlist_canonical_membership(&pool, second)
            .await
            .expect("antes del cambio")
            .unwrap();
        assert_eq!(before.sources.len(), 2);

        sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
            .bind(second)
            .execute(&pool)
            .await
            .expect("contenido anterior retirado");
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position)
             VALUES (?, ?, 1), (?, ?, 2)",
        )
        .bind(second)
        .bind(tracks[0])
        .bind(second)
        .bind(tracks[2])
        .execute(&pool)
        .await
        .expect("nuevo contenido");
        sqlx::query("UPDATE playlists SET track_count = 2 WHERE id = ?")
            .bind(second)
            .execute(&pool)
            .await
            .expect("declaración actualizada");
        sqlx::query(
            "UPDATE playlist_sources SET synced_at = CURRENT_TIMESTAMP WHERE playlist_id = ?",
        )
        .bind(second)
        .execute(&pool)
        .await
        .expect("fuente reexpandida");
        record_playlist_source_expansion(&pool, second)
            .await
            .expect("expansión reexpandida completa");

        canonicalize_playlist(&pool, second)
            .await
            .expect("separación incremental");

        let first_after = get_playlist_canonical_membership(&pool, first)
            .await
            .expect("primera tras el cambio")
            .unwrap();
        let second_after = get_playlist_canonical_membership(&pool, second)
            .await
            .expect("segunda tras el cambio")
            .unwrap();
        assert_ne!(first_after.canonical_id, second_after.canonical_id);
        assert_eq!(first_after.sources.len(), 1);
        assert_eq!(second_after.sources.len(), 1);

        let once = canonicalize_playlists(&pool)
            .await
            .expect("primera repetición");
        let twice = canonicalize_playlists(&pool)
            .await
            .expect("segunda repetición");
        assert_eq!(once.canonicals, twice.canonicals);
        assert_eq!(once.playlists_linked, twice.playlists_linked);
        assert_eq!(once.merged_canonicals, twice.merged_canonicals);
    }

    #[tokio::test]
    async fn normalization_folds_accents_whitespace_and_explicit_copy_suffixes() {
        let pool = migrated_pool().await;
        let account = seed_account(&pool, "spotify", "Normalization").await;
        let tracks = seed_tracks(&pool, 2).await;
        let first = seed_remote_playlist(
            &pool,
            account,
            "norm-a",
            "  Café   Road (Copy) ",
            2,
            &tracks,
            "2024-01-01 00:00:00",
        )
        .await;
        let second = seed_remote_playlist(
            &pool,
            account,
            "norm-b",
            "CAFE ROAD Copia",
            2,
            &[tracks[1], tracks[0]],
            "2024-01-02 00:00:00",
        )
        .await;
        let numbered = seed_remote_playlist(
            &pool,
            account,
            "norm-numbered",
            "Cafe Road (2)",
            2,
            &tracks,
            "2024-01-03 00:00:00",
        )
        .await;

        let summary = canonicalize_playlists(&pool).await.expect("normalización");

        assert_eq!(summary.canonicals, 2);
        assert_eq!(summary.merged_canonicals, 1);
        assert_eq!(
            get_playlist_canonical_membership(&pool, first)
                .await
                .unwrap()
                .unwrap()
                .canonical_id,
            get_playlist_canonical_membership(&pool, second)
                .await
                .unwrap()
                .unwrap()
                .canonical_id
        );
        assert_ne!(
            get_playlist_canonical_membership(&pool, first)
                .await
                .unwrap()
                .unwrap()
                .canonical_id,
            get_playlist_canonical_membership(&pool, numbered)
                .await
                .unwrap()
                .unwrap()
                .canonical_id
        );
    }

    #[tokio::test]
    async fn distinct_latin_letters_are_not_folded_as_accents() {
        let pool = migrated_pool().await;
        let account = seed_account(&pool, "spotify", "Distinct letters").await;
        let tracks = seed_tracks(&pool, 2).await;
        seed_remote_playlist(
            &pool,
            account,
            "letter-i",
            "I",
            2,
            &tracks,
            "2024-01-01 00:00:00",
        )
        .await;
        seed_remote_playlist(
            &pool,
            account,
            "letter-dotless-i",
            "ı",
            2,
            &tracks,
            "2024-01-02 00:00:00",
        )
        .await;

        let summary = canonicalize_playlists(&pool)
            .await
            .expect("letras distintas");

        assert_eq!(summary.canonicals, 2);
        assert_eq!(summary.merged_canonicals, 0);
    }

    #[tokio::test]
    async fn renaming_primary_keeps_the_surviving_group_consistent() {
        let pool = migrated_pool().await;
        let account = seed_account(&pool, "qobuz", "Rename").await;
        let tracks = seed_tracks(&pool, 2).await;
        let primary = seed_remote_playlist(
            &pool,
            account,
            "rename-primary",
            "Original",
            2,
            &tracks,
            "2024-01-01 00:00:00",
        )
        .await;
        let copy = seed_remote_playlist(
            &pool,
            account,
            "rename-copy",
            "original",
            2,
            &tracks,
            "2024-01-02 00:00:00",
        )
        .await;
        canonicalize_playlists(&pool).await.expect("fusión inicial");
        let original_id = get_playlist_canonical_membership(&pool, copy)
            .await
            .unwrap()
            .unwrap()
            .canonical_id;

        sqlx::query("UPDATE playlists SET name = 'Renamed' WHERE id = ?")
            .bind(primary)
            .execute(&pool)
            .await
            .unwrap();
        canonicalize_playlist(&pool, primary)
            .await
            .expect("rename recanonicalizado");

        let surviving = get_playlist_canonical_membership(&pool, copy)
            .await
            .expect("copia superviviente")
            .expect("la copia sigue participando");
        assert_eq!(surviving.canonical_id, original_id);
        assert!(surviving.is_primary);
        assert_eq!(surviving.sources.len(), 1);
        assert!(surviving.sources[0].is_primary);
        assert_ne!(
            get_playlist_canonical_membership(&pool, primary)
                .await
                .unwrap()
                .unwrap()
                .canonical_id,
            original_id
        );
    }

    #[tokio::test]
    async fn deleting_primary_keeps_copies_from_other_accounts() {
        let pool = migrated_pool().await;
        let spotify = seed_account(&pool, "spotify", "Delete Spotify").await;
        let qobuz = seed_account(&pool, "qobuz", "Delete Qobuz").await;
        let tracks = seed_tracks(&pool, 2).await;
        let primary = seed_remote_playlist(
            &pool,
            spotify,
            "delete-primary",
            "Survivors",
            2,
            &tracks,
            "2024-01-01 00:00:00",
        )
        .await;
        let copy = seed_remote_playlist(
            &pool,
            qobuz,
            "delete-copy",
            "survivors",
            2,
            &tracks,
            "2024-01-02 00:00:00",
        )
        .await;
        canonicalize_playlists(&pool).await.expect("fusión inicial");
        let canonical_id = get_playlist_canonical_membership(&pool, copy)
            .await
            .unwrap()
            .unwrap()
            .canonical_id;

        sqlx::query("DELETE FROM playlists WHERE id = ?")
            .bind(primary)
            .execute(&pool)
            .await
            .expect("primaria borrada");

        let surviving = get_playlist_canonical_membership(&pool, copy)
            .await
            .expect("copia superviviente")
            .expect("el grupo no desaparece");
        assert_eq!(surviving.canonical_id, canonical_id);
        assert!(surviving.is_primary);
        assert_eq!(surviving.sources.len(), 1);
        assert_eq!(surviving.sources[0].account_id, qobuz);
    }

    #[tokio::test]
    async fn reencounter_and_content_mutation_invalidate_membership_until_completed() {
        let pool = migrated_pool().await;
        let account = seed_account(&pool, "spotify", "Invalidation").await;
        let tracks = seed_tracks(&pool, 3).await;
        let first = seed_remote_playlist(
            &pool,
            account,
            "invalidate-a",
            "Invalidate",
            2,
            &tracks[..2],
            "2024-01-01 00:00:00",
        )
        .await;
        let second = seed_remote_playlist(
            &pool,
            account,
            "invalidate-b",
            "invalidate",
            2,
            &tracks[..2],
            "2024-01-02 00:00:00",
        )
        .await;
        canonicalize_playlists(&pool).await.expect("fusión inicial");

        sqlx::query(
            "UPDATE playlist_sources SET synced_at = CURRENT_TIMESTAMP WHERE playlist_id = ?",
        )
        .bind(second)
        .execute(&pool)
        .await
        .expect("fuente reencontrada");
        assert!(get_playlist_canonical_membership(&pool, second)
            .await
            .unwrap()
            .is_none());
        let states: Vec<(i64, Option<i64>)> = sqlx::query_as(
            "SELECT ps.playlist_id, ps.expansion_complete
             FROM playlist_sources ps ORDER BY ps.playlist_id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(states, vec![(first, Some(1)), (second, None)]);
        let during_expansion = canonicalize_playlists(&pool)
            .await
            .expect("durante la expansión");
        assert_eq!(during_expansion.incomplete_playlists, 1);
        assert!(get_playlist_canonical_membership(&pool, second)
            .await
            .unwrap()
            .is_none());

        assert!(record_playlist_source_expansion(&pool, second)
            .await
            .expect("recorrido completo"));
        canonicalize_playlist(&pool, second)
            .await
            .expect("recuperar fusión");
        assert_eq!(
            get_playlist_canonical_membership(&pool, second)
                .await
                .unwrap()
                .unwrap()
                .sources
                .len(),
            2
        );

        sqlx::query(
            "UPDATE playlist_tracks SET track_id = ? WHERE playlist_id = ? AND position = 1",
        )
        .bind(tracks[2])
        .bind(second)
        .execute(&pool)
        .await
        .expect("reidentificación de pista");
        assert!(get_playlist_canonical_membership(&pool, second)
            .await
            .unwrap()
            .is_none());

        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position)
             VALUES (?, ?, 3)",
        )
        .bind(second)
        .bind(tracks[0])
        .execute(&pool)
        .await
        .expect("mutación local");
        assert!(get_playlist_canonical_membership(&pool, second)
            .await
            .unwrap()
            .is_none());
        assert!(get_playlist_canonical_membership(&pool, first)
            .await
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn migrations_0117_0118_drop_fabricated_evidence_and_recover_after_reexpansion() {
        let pool = crate::db::test_memory_pool_through(Some(116), false).await;

        let account = seed_account(&pool, "spotify", "Upgrade").await;
        let tracks = seed_tracks(&pool, 2).await;
        let first = seed_remote_playlist(
            &pool,
            account,
            "upgrade-a",
            "Upgrade",
            2,
            &tracks,
            "2024-01-01 00:00:00",
        )
        .await;
        let second = seed_remote_playlist(
            &pool,
            account,
            "upgrade-b",
            "upgrade",
            2,
            &tracks,
            "2024-01-02 00:00:00",
        )
        .await;
        sqlx::query(
            "INSERT INTO playlist_canonicals
                (normalized_name, content_hash, track_count, primary_playlist_id)
             VALUES ('upgrade', ?, 2, ?)",
        )
        .bind("0".repeat(64))
        .bind(first)
        .execute(&pool)
        .await
        .expect("canónica sembrada bajo 0116");
        let canonical_id: i64 = sqlx::query_scalar(
            "INSERT INTO playlist_canonical_members (canonical_id, playlist_id)
             SELECT id, ? FROM playlist_canonicals
             RETURNING canonical_id",
        )
        .bind(first)
        .fetch_one(&pool)
        .await
        .expect("primera membresía");
        sqlx::query(
            "INSERT INTO playlist_canonical_members (canonical_id, playlist_id) VALUES (?, ?)",
        )
        .bind(canonical_id)
        .bind(second)
        .execute(&pool)
        .await
        .expect("segunda membresía");
        let before = get_playlist_canonical_membership(&pool, first)
            .await
            .unwrap()
            .unwrap();

        crate::db::run_test_migrations_through(&pool, Some(117)).await;

        let after = get_playlist_canonical_membership(&pool, first)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(after.canonical_id, before.canonical_id);
        assert_eq!(after.sources.len(), 2);
        let unknown_totals: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM playlist_sources WHERE reported_track_count IS NULL",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(unknown_totals, 2);

        crate::db::run_test_migrations_through(&pool, Some(118)).await;
        assert!(get_playlist_canonical_membership(&pool, first)
            .await
            .unwrap()
            .is_none());
        let incomplete_states: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM playlist_sources WHERE expansion_complete = 0",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(incomplete_states, 2);

        // El código de canonicalización corre siempre sobre el esquema completo:
        // la app aplica todas las migraciones pendientes antes de usarlo (las
        // posteriores, como 0129 de casi duplicados, son tablas que lee).
        crate::db::run_test_migrations_through(&pool, None).await;

        // Una re-expansión real vuelve a capturar la declaración del proveedor.
        sqlx::query("UPDATE playlist_sources SET synced_at = CURRENT_TIMESTAMP")
            .execute(&pool)
            .await
            .expect("fuentes reexpandidas");
        for playlist_id in [first, second] {
            assert!(record_playlist_source_expansion(&pool, playlist_id)
                .await
                .expect("expansión completa"));
        }
        let recovered = canonicalize_playlists(&pool).await.expect("recuperación");
        assert_eq!(recovered.merged_canonicals, 1);
        assert_eq!(
            get_playlist_canonical_membership(&pool, second)
                .await
                .unwrap()
                .unwrap()
                .sources
                .len(),
            2
        );
    }

    /// Counts every SQL statement executed on `conn` during
    /// `canonicalize_playlists_in_conn` using SQLite's `sqlite3_trace_v2` hook.
    async fn count_canonicalize_playlists_queries(
        conn: &mut sqlx::SqliteConnection,
    ) -> (
        crate::services::playlist_canonical::CanonicalizationSummary,
        usize,
    ) {
        use std::ffi::{c_int, c_uint, c_void};
        use std::sync::atomic::{AtomicUsize, Ordering};

        const SQLITE_TRACE_STMT: c_uint = 0x01;

        extern "C" {
            fn sqlite3_trace_v2(
                db: *mut c_void,
                mask: c_uint,
                callback: Option<
                    unsafe extern "C" fn(c_uint, *mut c_void, *mut c_void, *mut c_void) -> c_int,
                >,
                ctx: *mut c_void,
            ) -> c_int;
        }

        unsafe extern "C" fn trace_stmt_counter(
            _mask: c_uint,
            ctx: *mut c_void,
            _p: *mut c_void,
            _x: *mut c_void,
        ) -> c_int {
            let counter = &*(ctx as *const AtomicUsize);
            counter.fetch_add(1, Ordering::Relaxed);
            0
        }

        let counter = Box::new(AtomicUsize::new(0));
        let counter_ptr = (&*counter as *const AtomicUsize) as *mut c_void;

        {
            let mut handle = conn.lock_handle().await.expect("lock sqlite handle");
            unsafe {
                let raw = handle.as_raw_handle().as_ptr() as *mut c_void;
                sqlite3_trace_v2(
                    raw,
                    SQLITE_TRACE_STMT,
                    Some(trace_stmt_counter),
                    counter_ptr,
                );
            }
        }

        let result = crate::services::playlist_canonical::canonicalize_playlists_in_conn(conn)
            .await
            .expect("batch canonicalization");

        {
            let mut handle = conn.lock_handle().await.expect("unlock sqlite handle");
            unsafe {
                let raw = handle.as_raw_handle().as_ptr() as *mut c_void;
                sqlite3_trace_v2(raw, 0, None, std::ptr::null_mut());
            }
        }

        let count = counter.load(Ordering::Relaxed);
        (result, count)
    }

    /// Seeds `playlist_count` remote playlists across 2 accounts with a mix of
    /// exact-copy pairs, unique playlists, near-duplicate pairs, empty, and
    /// incomplete playlists.
    async fn seed_catalog_for_scale(pool: &Pool<Sqlite>, playlist_count: usize) {
        let spotify = seed_account(pool, "spotify", "ScaleSpotify").await;
        let tidal = seed_account(pool, "tidal", "ScaleTidal").await;
        let tracks = seed_tracks(pool, 60).await;

        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let mut seeded = 0usize;
        let mut group_idx = 0usize;

        while seeded < playlist_count {
            let base = (group_idx * 3) % (tracks.len() - 12);
            if seeded + 2 <= playlist_count && group_idx % 5 == 0 {
                // Exact-copy pair across two services (same normalized name + tracks)
                for (acc, svc_id, name, created_at) in [
                    (
                        spotify,
                        format!("scale-exact-a-{group_idx}"),
                        format!("Exact Mix {group_idx}"),
                        "2024-01-01 00:00:00",
                    ),
                    (
                        tidal,
                        format!("scale-exact-b-{group_idx}"),
                        format!("exact mix {group_idx} (copy)"),
                        "2024-01-02 00:00:00",
                    ),
                ] {
                    let pid: i64 = sqlx::query_scalar(
                        "INSERT INTO playlists (account_id, service_playlist_id, name, track_count, created_at)
                         VALUES (?, ?, ?, 5, ?) RETURNING id",
                    )
                    .bind(acc)
                    .bind(&svc_id)
                    .bind(&name)
                    .bind(created_at)
                    .fetch_one(&mut *tx)
                    .await
                    .unwrap();
                    sqlx::query(
                        "INSERT INTO playlist_sources
                            (playlist_id, account_id, service_id, service_playlist_id, reported_track_count, expansion_complete)
                         SELECT ?, a.id, a.service_id, ?, 5, 1 FROM accounts a WHERE a.id = ?",
                    )
                    .bind(pid)
                    .bind(&svc_id)
                    .bind(acc)
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                    for (pos, &tid) in tracks[base..base + 5].iter().enumerate() {
                        sqlx::query(
                            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
                        )
                        .bind(pid)
                        .bind(tid)
                        .bind(pos as i64)
                        .execute(&mut *tx)
                        .await
                        .unwrap();
                    }
                }
                seeded += 2;
            } else if seeded + 2 <= playlist_count && group_idx % 20 == 1 {
                // Near-duplicate pair (9/10 Jaccard)
                for (acc, svc_id, slice) in [
                    (
                        spotify,
                        format!("scale-near-a-{group_idx}"),
                        &tracks[base..base + 10],
                    ),
                    (
                        tidal,
                        format!("scale-near-b-{group_idx}"),
                        &tracks[base..base + 9],
                    ),
                ] {
                    let pid: i64 = sqlx::query_scalar(
                        "INSERT INTO playlists (account_id, service_playlist_id, name, track_count, created_at)
                         VALUES (?, ?, ?, ?, '2024-01-01 00:00:00') RETURNING id",
                    )
                    .bind(acc)
                    .bind(&svc_id)
                    .bind(format!("Near Mix {group_idx}"))
                    .bind(slice.len() as i64)
                    .fetch_one(&mut *tx)
                    .await
                    .unwrap();
                    sqlx::query(
                        "INSERT INTO playlist_sources
                            (playlist_id, account_id, service_id, service_playlist_id, reported_track_count, expansion_complete)
                         SELECT ?, a.id, a.service_id, ?, ?, 1 FROM accounts a WHERE a.id = ?",
                    )
                    .bind(pid)
                    .bind(&svc_id)
                    .bind(slice.len() as i64)
                    .bind(acc)
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                    for (pos, &tid) in slice.iter().enumerate() {
                        sqlx::query(
                            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
                        )
                        .bind(pid)
                        .bind(tid)
                        .bind(pos as i64)
                        .execute(&mut *tx)
                        .await
                        .unwrap();
                    }
                }
                seeded += 2;
            } else if group_idx % 25 == 2 {
                // Empty playlist
                let svc_id = format!("scale-empty-{group_idx}");
                let pid: i64 = sqlx::query_scalar(
                    "INSERT INTO playlists (account_id, service_playlist_id, name, track_count, created_at)
                     VALUES (?, ?, ?, 0, '2024-01-01 00:00:00') RETURNING id",
                )
                .bind(spotify)
                .bind(&svc_id)
                .bind(format!("Empty Mix {group_idx}"))
                .fetch_one(&mut *tx)
                .await
                .unwrap();
                sqlx::query(
                    "INSERT INTO playlist_sources
                        (playlist_id, account_id, service_id, service_playlist_id, reported_track_count, expansion_complete)
                     SELECT ?, a.id, a.service_id, ?, 0, 1 FROM accounts a WHERE a.id = ?",
                )
                .bind(pid)
                .bind(&svc_id)
                .bind(spotify)
                .execute(&mut *tx)
                .await
                .unwrap();
                seeded += 1;
            } else if group_idx % 25 == 3 {
                // Incomplete playlist
                let svc_id = format!("scale-incomplete-{group_idx}");
                let pid: i64 = sqlx::query_scalar(
                    "INSERT INTO playlists (account_id, service_playlist_id, name, track_count, created_at)
                     VALUES (?, ?, ?, 2, '2024-01-01 00:00:00') RETURNING id",
                )
                .bind(tidal)
                .bind(&svc_id)
                .bind(format!("Incomplete Mix {group_idx}"))
                .fetch_one(&mut *tx)
                .await
                .unwrap();
                sqlx::query(
                    "INSERT INTO playlist_sources
                        (playlist_id, account_id, service_id, service_playlist_id, reported_track_count, expansion_complete)
                     SELECT ?, a.id, a.service_id, ?, 5, 0 FROM accounts a WHERE a.id = ?",
                )
                .bind(pid)
                .bind(&svc_id)
                .bind(tidal)
                .execute(&mut *tx)
                .await
                .unwrap();
                for (pos, &tid) in tracks[base..base + 2].iter().enumerate() {
                    sqlx::query(
                        "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
                    )
                    .bind(pid)
                    .bind(tid)
                    .bind(pos as i64)
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                }
                seeded += 1;
            } else {
                // Unique complete playlist
                let svc_id = format!("scale-unique-{group_idx}");
                let pid: i64 = sqlx::query_scalar(
                    "INSERT INTO playlists (account_id, service_playlist_id, name, track_count, created_at)
                     VALUES (?, ?, ?, 4, '2024-01-01 00:00:00') RETURNING id",
                )
                .bind(spotify)
                .bind(&svc_id)
                .bind(format!("Unique Mix {group_idx}"))
                .fetch_one(&mut *tx)
                .await
                .unwrap();
                sqlx::query(
                    "INSERT INTO playlist_sources
                        (playlist_id, account_id, service_id, service_playlist_id, reported_track_count, expansion_complete)
                     SELECT ?, a.id, a.service_id, ?, 4, 1 FROM accounts a WHERE a.id = ?",
                )
                .bind(pid)
                .bind(&svc_id)
                .bind(spotify)
                .execute(&mut *tx)
                .await
                .unwrap();
                for (pos, &tid) in tracks[base..base + 4].iter().enumerate() {
                    sqlx::query(
                        "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
                    )
                    .bind(pid)
                    .bind(tid)
                    .bind(pos as i64)
                    .execute(&mut *tx)
                    .await
                    .unwrap();
                }
                seeded += 1;
            }
            group_idx += 1;
        }
        tx.commit().await.unwrap();
    }

    #[tokio::test]
    async fn batch_canonicalization_matches_per_playlist_baseline_on_500_playlists() {
        let batch_pool = migrated_pool().await;
        let baseline_pool = migrated_pool().await;

        seed_catalog_for_scale(&batch_pool, 500).await;
        seed_catalog_for_scale(&baseline_pool, 500).await;

        // Run batch implementation on batch_pool
        let mut batch_tx = batch_pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let batch_summary =
            crate::services::playlist_canonical::canonicalize_playlists_in_conn(&mut batch_tx)
                .await
                .expect("batch canonicalization");
        batch_tx.commit().await.unwrap();

        // Run baseline per-playlist loop on baseline_pool
        let mut base_tx = baseline_pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
        let ids: Vec<(i64,)> = sqlx::query_as(
            "SELECT p.id
             FROM playlists p
             WHERE p.deleted_at IS NULL
               AND COALESCE(p.is_smart, 0) = 0
               AND p.local_uuid IS NULL
               AND EXISTS (SELECT 1 FROM playlist_sources ps WHERE ps.playlist_id = p.id)
             ORDER BY p.id",
        )
        .fetch_all(&mut *base_tx)
        .await
        .unwrap();
        let mut base_incomplete = 0usize;
        let mut base_empty = 0usize;
        for (pid,) in &ids {
            let s = crate::services::playlist_canonical::canonicalize_playlist_in_conn(
                &mut base_tx,
                *pid,
            )
            .await
            .expect("baseline per-playlist canonicalization");
            base_incomplete += s.incomplete_playlists;
            base_empty += s.empty_playlists;
        }
        crate::services::playlist_canonical::prune_empty_canonicals(&mut base_tx)
            .await
            .unwrap();
        let baseline_summary = crate::services::playlist_canonical::read_summary(
            &mut base_tx,
            ids.len(),
            base_incomplete,
            base_empty,
        )
        .await
        .unwrap();
        base_tx.commit().await.unwrap();

        assert_eq!(batch_summary, baseline_summary);

        let read_state = |pool: Pool<Sqlite>| async move {
            let canonicals: Vec<(String, String, i64)> = sqlx::query_as(
                "SELECT normalized_name, content_hash, track_count
                 FROM playlist_canonicals
                 ORDER BY normalized_name, content_hash",
            )
            .fetch_all(&pool)
            .await
            .unwrap();
            let members: Vec<(String, String, i64)> = sqlx::query_as(
                "SELECT c.normalized_name, c.content_hash, m.playlist_id
                 FROM playlist_canonical_members m
                 JOIN playlist_canonicals c ON c.id = m.canonical_id
                 ORDER BY m.playlist_id",
            )
            .fetch_all(&pool)
            .await
            .unwrap();
            let reviews: Vec<(i64, i64, String, String, i64, i64)> = sqlx::query_as(
                "SELECT playlist_low_id, playlist_high_id, normalized_name, status, shared_tracks, union_tracks
                 FROM playlist_duplicate_reviews
                 ORDER BY playlist_low_id, playlist_high_id",
            )
            .fetch_all(&pool)
            .await
            .unwrap();
            (canonicals, members, reviews)
        };

        assert_eq!(
            read_state(batch_pool).await,
            read_state(baseline_pool).await
        );
    }

    #[tokio::test]
    async fn canonicalize_playlists_scales_linearly_with_query_count_and_latency() {
        let mut measurements = Vec::new();
        for n in [50usize, 200, 500] {
            let pool = migrated_pool().await;
            seed_catalog_for_scale(&pool, n).await;

            let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
            let started = std::time::Instant::now();
            let (summary, queries) = count_canonicalize_playlists_queries(&mut tx).await;
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            tx.commit().await.unwrap();

            assert_eq!(summary.playlists_examined, n);
            measurements.push((n, queries, elapsed_ms));
        }

        let (_n50, q50, ms50) = measurements[0];
        let (_n200, q200, ms200) = measurements[1];
        let (_n500, q500, ms500) = measurements[2];

        eprintln!(
            "playlist_canonical batch benchmark: N=50 -> {q50} queries ({ms50:.2} ms), \
             N=200 -> {q200} queries ({ms200:.2} ms), N=500 -> {q500} queries ({ms500:.2} ms)"
        );

        // Quadratic scaling would produce ~100x queries between N=50 and N=500.
        // Linear O(N) scaling stays well under 15x.
        assert!(
            q500 < q50 * 15,
            "query count scaled super-linearly: N=50 had {q50} queries, N=500 had {q500} queries"
        );
        assert!(
            q500 < 2_500,
            "expected < 2,500 queries at N=500 playlists, got {q500}"
        );
    }

    #[tokio::test]
    async fn deferred_sync_batch_canonicalizes_once_while_single_expansion_stays_immediate() {
        let pool = migrated_pool().await;
        let spotify = seed_account(&pool, "spotify", "BatchSyncSpotify").await;
        let tidal = seed_account(&pool, "tidal", "BatchSyncTidal").await;
        let tracks = seed_tracks(&pool, 10).await;

        // Seed 3 uncertified remote playlists (2 exact copies + 1 failed expansion)
        let copy_a = seed_remote_playlist(
            &pool,
            spotify,
            "batch-a",
            "Sync Batch Mix",
            3,
            &tracks[..3],
            "2024-01-01 00:00:00",
        )
        .await;
        let copy_b = seed_remote_playlist(
            &pool,
            tidal,
            "batch-b",
            "sync batch mix",
            3,
            &tracks[..3],
            "2024-01-02 00:00:00",
        )
        .await;
        let failed = seed_remote_playlist(
            &pool,
            tidal,
            "batch-failed",
            "Sync Batch Mix",
            3,
            &tracks[..2],
            "2024-01-03 00:00:00",
        )
        .await;
        // Reset expansion_complete to NULL as if freshly synced before closure
        sqlx::query("UPDATE playlist_sources SET expansion_complete = NULL")
            .execute(&pool)
            .await
            .unwrap();

        // Deferred closures record expansion state without running canonicalization yet
        assert!(
            crate::services::playlist_canonical::finish_playlist_expansion_deferred(
                &pool, copy_a, false
            )
            .await
        );
        assert!(
            crate::services::playlist_canonical::finish_playlist_expansion_deferred(
                &pool, copy_b, false
            )
            .await
        );
        assert!(
            !crate::services::playlist_canonical::finish_playlist_expansion_deferred(
                &pool, failed, true
            )
            .await
        );

        let members_before_batch: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM playlist_canonical_members")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            members_before_batch, 0,
            "deferred expansion must not run canonicalization per playlist"
        );

        // Single batch finalization merges exact copies and leaves failed unmerged
        crate::services::playlist_canonical::finalize_deferred_playlist_canonicalization(&pool)
            .await;

        let merged = get_playlist_canonical_membership(&pool, copy_a)
            .await
            .unwrap()
            .expect("exact copies merged in deferred batch pass");
        assert_eq!(merged.sources.len(), 2);
        assert!(get_playlist_canonical_membership(&pool, failed)
            .await
            .unwrap()
            .is_none());

        // Single-playlist finish_playlist_expansion still canonicalizes immediately
        let immediate = seed_remote_playlist(
            &pool,
            spotify,
            "immediate-a",
            "Immediate Mix",
            2,
            &tracks[4..6],
            "2024-01-04 00:00:00",
        )
        .await;
        sqlx::query("UPDATE playlist_sources SET expansion_complete = NULL WHERE playlist_id = ?")
            .bind(immediate)
            .execute(&pool)
            .await
            .unwrap();
        assert!(
            crate::services::playlist_canonical::finish_playlist_expansion(&pool, immediate, false)
                .await
        );
        assert!(
            get_playlist_canonical_membership(&pool, immediate)
                .await
                .unwrap()
                .is_some(),
            "single-playlist finish_playlist_expansion must still canonicalize immediately"
        );
    }
}

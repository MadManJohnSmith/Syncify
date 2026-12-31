use crate::AppState;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, State};
// Migration Commands - submodule of crate::commands
//
// Service-to-service migration, templates, matching

// ==============================================
// SPRINT 6: MIGRATION COMMANDS
// ==============================================

use crate::commands::migration_batch::{
    collect_batch, ensure_membership, membership_contains, membership_insert, retry_gateway,
    retry_track_match, BatchPolicy, DestinationLocks, MembershipSnapshot, RetryPolicy,
};
use crate::models::{
    DestinationTrackMatch, MigrationItem, MigrationItemSummary, MigrationItemsPage, MigrationJob,
    MigrationOptions, MigrationPreviewProgress, MigrationPreviewResult, MigrationProgress,
    MigrationReport, MigrationTemplate, PlaylistPreview,
};
use crate::services::migration_journal::{
    execute_undo, list_journal, record_journal_entry, JournalCollection, JournalEntry,
    NewJournalEntry, Preexistence, UndoGateway, UndoReport,
};
use crate::services::migration_review::{
    clear_decision, collect_review_page, decisions_for_job, decisions_for_scope, record_decision,
    split_decisions, MigrationReviewDecision, MigrationReviewRequest, MigrationReviewScope,
    NewMigrationReviewDecision, REVIEW_ACTION_CLEAR,
};
use crate::services::playlist_migration::{
    filter_missing_playlist_tracks, mirror_playlist_incremental, ExistingPlaylist,
    PlaylistMirrorOptions, PlaylistMirrorRequest, PlaylistMirrorStatus,
    DEFAULT_PLAYLIST_MIRROR_CHUNK,
};
use crate::sync::playlist_write::{
    PlaylistWriteCapabilities, PlaylistWriteError, PlaylistWriteGateway, PlaylistWriteOperation,
    PlaylistWriteProvider,
};

const REQUIRED_AUDIT_TABLES: [&str; 5] = [
    "services",
    "accounts",
    "migration_jobs",
    "migration_items",
    "migration_templates",
];

/// Versión de esquema real de la BD: la mayor migración aplicada
/// (`_sqlx_migrations`), con `PRAGMA user_version` como respaldo. La comparte
/// el manifest de backup para que su `schema_version` se derive del estado
/// real y no de una constante (ADR-0020 decisión 2).
pub async fn detect_schema_version(db: &sqlx::SqlitePool) -> Result<i64, String> {
    match sqlx::query_as::<_, (Option<i64>,)>("SELECT MAX(version) FROM _sqlx_migrations")
        .fetch_one(db)
        .await
    {
        Ok((Some(version),)) => Ok(version),
        Ok((None,)) | Err(_) => sqlx::query_as::<_, (i64,)>("PRAGMA user_version")
            .fetch_one(db)
            .await
            .map(|(version,)| version)
            .map_err(|e| format!("Failed to read schema version: {}", e)),
    }
}

async fn collect_migration_audit(db: &sqlx::SqlitePool) -> Result<MigrationReport, String> {
    let schema_version = detect_schema_version(db).await?;

    let existing_tables: Vec<(String,)> =
        sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'table'")
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to inspect schema tables: {}", e))?;

    let existing_table_set: std::collections::HashSet<String> = existing_tables
        .into_iter()
        .map(|(table_name,)| table_name)
        .collect();

    let missing_tables: Vec<String> = REQUIRED_AUDIT_TABLES
        .iter()
        .filter(|table_name| !existing_table_set.contains(**table_name))
        .map(|table_name| (*table_name).to_string())
        .collect();

    let has_credentials_invalid_column = sqlx::query_as::<_, (i64,)>(
        "SELECT COUNT(*) FROM pragma_table_info('accounts') WHERE name = 'credentials_invalid'",
    )
    .fetch_one(db)
    .await
    .map(|(count,)| count > 0)
    .unwrap_or(false);

    let legacy_services_detected = if has_credentials_invalid_column {
        sqlx::query_as::<_, (String,)>(
            "SELECT s.name FROM accounts a JOIN services s ON s.id = a.service_id WHERE COALESCE(a.credentials_invalid, 0) = 1 GROUP BY s.name ORDER BY s.name",
        )
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to inspect legacy credentials: {}", e))?
        .into_iter()
        .map(|(service_name,)| service_name)
        .collect()
    } else {
        Vec::new()
    };

    let schema_ok = missing_tables.is_empty();
    let summary = format!(
        "Schema v{} {}, {}.",
        schema_version,
        if schema_ok { "OK" } else { "incomplete" },
        if legacy_services_detected.is_empty() {
            "no legacy creds detected"
        } else {
            "legacy creds detected"
        }
    );

    Ok(MigrationReport {
        schema_version,
        schema_ok,
        missing_tables,
        legacy_services_detected,
        summary,
    })
}

/// Run migration schema/state audit for MigrationView
#[tauri::command]
pub async fn run_migration_audit(state: State<'_, AppState>) -> Result<MigrationReport, String> {
    collect_migration_audit(&state.db).await
}

/// Get migration history
#[tauri::command]
pub async fn get_migration_history(
    state: State<'_, AppState>,
    limit: Option<i64>,
    // M-28: older jobs are read page by page.
    offset: Option<i64>,
) -> Result<Vec<MigrationJob>, String> {
    let limit = limit.unwrap_or(50);
    let offset = offset.unwrap_or(0).max(0);
    sqlx::query_as::<_, MigrationJob>(
        r#"SELECT id, source_service, destination_service, source_playlist_ids, collections, options, status,
            total_items, completed_items, failed_items, skipped_items, started_at, completed_at,
            error_message, created_at, source_account_id, destination_account_id FROM migration_jobs ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?"#,
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(&state.db)
    .await
    .map_err(|e| format!("Failed to get migration history: {}", e))
}

/// Get migration job details
#[tauri::command]
pub async fn get_migration_details(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<MigrationJob, String> {
    sqlx::query_as::<_, MigrationJob>("SELECT * FROM migration_jobs WHERE id = ?")
        .bind(&job_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| format!("Database error: {}", e))?
        .ok_or_else(|| format!("Migration job {} not found", job_id))
}

/// Default number of migration items returned per page.
pub const DEFAULT_MIGRATION_ITEMS_PAGE_LIMIT: i64 = 100;
/// Maximum number of migration items returned per page to prevent unbounded IPC payloads.
pub const MAX_MIGRATION_ITEMS_PAGE_LIMIT: i64 = 500;

/// Clamps pagination parameters so no caller can trigger an unbounded fetch.
pub fn clamp_migration_items_page(limit: Option<i64>, offset: Option<i64>) -> (i64, i64) {
    let clamped_limit = limit
        .unwrap_or(DEFAULT_MIGRATION_ITEMS_PAGE_LIMIT)
        .clamp(1, MAX_MIGRATION_ITEMS_PAGE_LIMIT);
    let clamped_offset = offset.unwrap_or(0).max(0);
    (clamped_limit, clamped_offset)
}

/// Core implementation for paginated migration item queries with exact UI filter semantics.
pub async fn get_migration_items_page_core(
    db: &sqlx::SqlitePool,
    job_id: &str,
    filter: Option<&str>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<MigrationItemsPage, String> {
    let (limit, offset) = clamp_migration_items_page(limit, offset);
    let where_clause = match filter.unwrap_or("all") {
        "all" => "job_id = ?",
        "matched" => "job_id = ? AND (destination_track_id IS NOT NULL OR status IN ('transferred', 'matched'))",
        "failed" => "job_id = ? AND status = 'failed'",
        "skipped" => "job_id = ? AND status = 'skipped'",
        "manual_matched" => "job_id = ? AND status = 'matched' AND match_method = 'manual'",
        other => return Err(format!("Unsupported migration item filter: {}", other)),
    };

    let count_sql = format!(
        "SELECT COUNT(*) FROM migration_items WHERE {}",
        where_clause
    );
    let (total,): (i64,) = sqlx::query_as(&count_sql)
        .bind(job_id)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to count migration items: {}", e))?;

    let items_sql = format!(
        "SELECT * FROM migration_items WHERE {} ORDER BY id LIMIT ? OFFSET ?",
        where_clause
    );
    let items = sqlx::query_as::<_, MigrationItem>(&items_sql)
        .bind(job_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to get migration items page: {}", e))?;

    let has_more = offset.saturating_add(items.len() as i64) < total;

    Ok(MigrationItemsPage {
        items,
        total,
        has_more,
    })
}

/// Get a bounded page of migration items for a job using exact UI filter predicates.
#[tauri::command]
pub async fn get_migration_items_page(
    state: State<'_, AppState>,
    job_id: String,
    filter: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<MigrationItemsPage, String> {
    get_migration_items_page_core(&state.db, &job_id, filter.as_deref(), limit, offset).await
}

/// Core implementation for lightweight SQLite aggregate counts of a migration job's items.
pub async fn get_migration_item_summary_core(
    db: &sqlx::SqlitePool,
    job_id: &str,
) -> Result<MigrationItemSummary, String> {
    let (total, matched, failed, skipped, manual_matched): (i64, i64, i64, i64, i64) =
        sqlx::query_as(
            r#"SELECT
                COUNT(*) AS total,
                COALESCE(SUM(CASE WHEN destination_track_id IS NOT NULL OR status IN ('transferred', 'matched') THEN 1 ELSE 0 END), 0) AS matched,
                COALESCE(SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END), 0) AS failed,
                COALESCE(SUM(CASE WHEN status = 'skipped' THEN 1 ELSE 0 END), 0) AS skipped,
                COALESCE(SUM(CASE WHEN status = 'matched' AND match_method = 'manual' THEN 1 ELSE 0 END), 0) AS manual_matched
            FROM migration_items
            WHERE job_id = ?"#,
        )
        .bind(job_id)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to summarize migration items: {}", e))?;

    let kind_rows: Vec<(String, i64)> = sqlx::query_as(
        r#"SELECT COALESCE(kind, 'track') AS kind, COUNT(*) AS cnt
        FROM migration_items
        WHERE job_id = ? AND status = 'transferred'
        GROUP BY COALESCE(kind, 'track')"#,
    )
    .bind(job_id)
    .fetch_all(db)
    .await
    .map_err(|e| {
        format!(
            "Failed to summarize transferred migration items by kind: {}",
            e
        )
    })?;

    let transferred_by_kind = kind_rows.into_iter().collect();

    Ok(MigrationItemSummary {
        total,
        matched,
        failed,
        skipped,
        manual_matched,
        transferred_by_kind,
    })
}

/// Get SQLite aggregate counts for a migration job's items without fetching rows.
#[tauri::command]
pub async fn get_migration_item_summary(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<MigrationItemSummary, String> {
    get_migration_item_summary_core(&state.db, &job_id).await
}

/// Core implementation for backward-compatible status-filtered migration item reads.
pub async fn get_migration_items_by_status_core(
    db: &sqlx::SqlitePool,
    job_id: &str,
    status: Option<&str>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<MigrationItem>, String> {
    let (limit, offset) = clamp_migration_items_page(limit, offset);
    let query = if let Some(s) = status {
        sqlx::query_as::<_, MigrationItem>(
            "SELECT * FROM migration_items WHERE job_id = ? AND status = ? ORDER BY id LIMIT ? OFFSET ?",
        )
        .bind(job_id)
        .bind(s)
        .bind(limit)
        .bind(offset)
        .fetch_all(db)
        .await
    } else {
        sqlx::query_as::<_, MigrationItem>(
            "SELECT * FROM migration_items WHERE job_id = ? ORDER BY id LIMIT ? OFFSET ?",
        )
        .bind(job_id)
        .bind(limit)
        .bind(offset)
        .fetch_all(db)
        .await
    };
    query.map_err(|e| format!("Failed to get migration items: {}", e))
}

/// Get migration items by status (bounded for backward compatibility).
#[tauri::command]
pub async fn get_migration_items_by_status(
    state: State<'_, AppState>,
    job_id: String,
    status: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> Result<Vec<MigrationItem>, String> {
    get_migration_items_by_status_core(&state.db, &job_id, status.as_deref(), limit, offset).await
}

/// Allowed extensions for migration unmatched CSV reports.
pub const ALLOWED_MIGRATION_EXPORT_EXTENSIONS: &[&str] = &["csv"];

/// Result of exporting failed and skipped migration items to CSV.
#[derive(Debug, Clone, serde::Serialize)]
pub struct MigrationUnmatchedExportResult {
    pub job_id: String,
    pub item_count: usize,
    pub failed_count: usize,
    pub skipped_count: usize,
    pub file_path: String,
    pub bytes_written: u64,
}

/// Formats failed/skipped `MigrationItem` rows as RFC 4180 CSV with header
/// `status,kind,playlist,title,artist,album,source_track_id,error_message`.
pub fn build_migration_unmatched_csv(items: &[MigrationItem]) -> String {
    use super::playlists::csv_escape_field;

    let mut lines = Vec::with_capacity(items.len() + 1);
    lines.push("status,kind,playlist,title,artist,album,source_track_id,error_message".to_string());
    for item in items {
        let row = [
            csv_escape_field(&item.status),
            csv_escape_field(&item.kind),
            csv_escape_field(item.source_playlist_name.as_deref().unwrap_or("")),
            csv_escape_field(&item.source_track_title),
            csv_escape_field(&item.source_track_artist),
            csv_escape_field(item.source_track_album.as_deref().unwrap_or("")),
            csv_escape_field(&item.source_track_id),
            csv_escape_field(item.error_message.as_deref().unwrap_or("")),
        ]
        .join(",");
        lines.push(row);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

fn disallowed_migration_csv_extension_error(ext: &str) -> String {
    format!("Access denied: '.{}' files aren't allowed, only .csv", ext)
}

/// Validates that a migration CSV report path conforms to sandbox confinement,
/// path traversal restrictions, and `.csv` extension whitelisting.
pub fn validate_safe_migration_csv_write_path_with_bases(
    target_path: &std::path::Path,
    allowed_bases: &[std::path::PathBuf],
) -> Result<std::path::PathBuf, String> {
    let policy = super::path_confinement::WritePathPolicy {
        allowed_extensions: ALLOWED_MIGRATION_EXPORT_EXTENSIONS,
        missing_extension_error: "Access denied: the file must end in .csv",
        disallowed_extension_error: disallowed_migration_csv_extension_error,
        check_protected_system_paths: true,
    };
    super::path_confinement::validate_safe_write_path_with_policy(
        target_path,
        allowed_bases,
        &policy,
    )
}

/// Testable core for exporting failed and skipped migration items to a `.csv` file.
pub async fn export_migration_unmatched_csv_core_with_bases(
    db: &sqlx::SqlitePool,
    job_id: &str,
    file_path: String,
    allowed_bases: Vec<std::path::PathBuf>,
) -> Result<MigrationUnmatchedExportResult, String> {
    let trimmed = file_path.trim().to_string();
    if trimmed.is_empty() {
        return Err("Access denied: the path is empty".to_string());
    }

    let ext = std::path::Path::new(&trimmed)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .ok_or_else(|| "Access denied: the file must end in .csv".to_string())?;
    if !ALLOWED_MIGRATION_EXPORT_EXTENSIONS.contains(&ext.as_str()) {
        return Err(disallowed_migration_csv_extension_error(&ext));
    }

    let items = sqlx::query_as::<_, MigrationItem>(
        "SELECT * FROM migration_items WHERE job_id = ? AND status IN ('failed', 'skipped') ORDER BY id",
    )
    .bind(job_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to get migration items: {}", e))?;

    if items.is_empty() {
        return Err("This migration job has no failed or skipped items to export.".to_string());
    }

    let failed_count = items.iter().filter(|i| i.status == "failed").count();
    let skipped_count = items.iter().filter(|i| i.status == "skipped").count();
    let item_count = items.len();
    let content = build_migration_unmatched_csv(&items);

    let path_for_write = trimmed.clone();
    let bytes_written = tokio::task::spawn_blocking(move || -> Result<u64, String> {
        let target = std::path::Path::new(&path_for_write);
        let safe_target =
            validate_safe_migration_csv_write_path_with_bases(target, &allowed_bases)?;
        std::fs::write(&safe_target, &content)
            .map_err(|e| format!("Could not write {}: {}", safe_target.display(), e))?;
        Ok(content.len() as u64)
    })
    .await
    .map_err(|e| format!("Error writing migration CSV report: {}", e))??;

    tracing::info!(
        "export_migration_unmatched_csv: job {} ({} failed, {} skipped) -> {} ({} bytes)",
        job_id,
        failed_count,
        skipped_count,
        trimmed,
        bytes_written
    );

    Ok(MigrationUnmatchedExportResult {
        job_id: job_id.to_string(),
        item_count,
        failed_count,
        skipped_count,
        file_path: trimmed,
        bytes_written,
    })
}

/// Export failed and skipped items of a migration job to a `.csv` report.
#[tauri::command]
pub async fn export_migration_unmatched_csv(
    state: State<'_, AppState>,
    grants: State<'_, crate::services::dialog_grants::DialogGrantState>,
    job_id: String,
    file_path: String,
    grant_token: Option<String>,
) -> Result<MigrationUnmatchedExportResult, String> {
    let trimmed = file_path.trim();
    if trimmed.is_empty() {
        return Err("Access denied: the path is empty".to_string());
    }
    let allowed_bases = grants.resolve_allowed_bases(
        std::path::Path::new(trimmed),
        grant_token.as_deref(),
        crate::services::dialog_grants::DialogGrantOp::Write,
        super::playlists::get_allowed_m3u_directories,
    )?;
    export_migration_unmatched_csv_core_with_bases(&state.db, &job_id, file_path, allowed_bases)
        .await
}

/// Preview a migration before starting.
///
pub(crate) async fn prefetch_isrc_map(
    db: &sqlx::SqlitePool,
    tracks: &[MigrationSourceTrack],
) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    for chunk in tracks.chunks(400) {
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT ts.service_track_id, t.isrc FROM tracks t JOIN track_sources ts ON ts.track_id = t.id WHERE t.isrc IS NOT NULL AND ts.service_track_id IN ("
        );
        let mut sep = qb.separated(", ");
        for t in chunk {
            sep.push_bind(&t.external_id);
        }
        qb.push(")");
        if let Ok(rows) = qb.build_query_as::<(String, String)>().fetch_all(db).await {
            for (sid, isrc_val) in rows {
                map.insert(sid, isrc_val);
            }
        }
    }
    map
}

pub(crate) async fn prefetch_local_destination_matches(
    db: &sqlx::SqlitePool,
    destination_service: &str,
    tracks: &[MigrationSourceTrack],
) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    for chunk in tracks.chunks(400) {
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            "SELECT ts1.service_track_id, ts2.service_track_id FROM track_sources ts1 JOIN track_sources ts2 ON ts2.track_id = ts1.track_id JOIN services s ON s.id = ts2.service_id WHERE s.name = "
        );
        qb.push_bind(destination_service);
        qb.push(" AND ts1.service_track_id IN (");
        let mut sep = qb.separated(", ");
        for t in chunk {
            sep.push_bind(&t.external_id);
        }
        qb.push(")");
        if let Ok(rows) = qb.build_query_as::<(String, String)>().fetch_all(db).await {
            for (src_id, dest_id) in rows {
                map.insert(src_id, dest_id);
            }
        }
    }
    map
}

async fn prefetch_manual_matches(
    db: &sqlx::SqlitePool,
    destination_service: &str,
    destination_account_id: Option<i64>,
) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let rows: Result<Vec<(String, String)>, _> = sqlx::query_as(
        r#"SELECT mi.source_track_id, mi.destination_track_id
           FROM migration_items mi
           JOIN migration_jobs mj ON mj.id = mi.job_id
           WHERE mi.match_method = 'manual'
             AND mi.destination_track_id IS NOT NULL
             AND mj.destination_service = ?
             AND mj.destination_account_id IS ?
           ORDER BY mi.id ASC"#,
    )
    .bind(destination_service)
    .bind(destination_account_id)
    .fetch_all(db)
    .await;
    if let Ok(rows) = rows {
        for (src_id, dest_id) in rows {
            map.insert(src_id, dest_id);
        }
    }
    map
}

/// The counts are real: every track the job would process (the same
/// `fetch_migration_source_tracks` selection start_migration uses) is matched
/// against the destination service with the engine's ISRC/metadata search —
/// in a side-effect free dry run, so nothing is added to the destination.
#[tauri::command]
pub async fn preview_migration<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    source_service: String,
    destination_service: String,
    playlist_ids: Option<Vec<String>>,
    options: MigrationOptions,
    source_account_id: Option<i64>,
    destination_account_id: Option<i64>,
    // M01: collections the caller selected. The legacy track-only preview
    // keeps reading tracks when None; an explicit selection without `tracks`
    // previews no track matches, mirroring what the job would transfer.
    collections: Option<Vec<String>>,
    // M-15: lets `cancel_migration_preview` stop this dry run between tracks.
    preview_id: Option<String>,
) -> Result<MigrationPreviewResult, String> {
    // Registered before the first await so an early cancel is never lost.
    let registration = preview_id.map(PreviewRegistration::new);
    validate_migration_account_pair(
        &source_service,
        &destination_service,
        source_account_id,
        destination_account_id,
    )?;
    resolve_migration_account(&state.db, &source_service, source_account_id).await?;
    let effective_destination =
        resolve_migration_account(&state.db, &destination_service, destination_account_id).await?;
    let clients =
        DestinationClients::for_destination(&state.db, &destination_service, effective_destination)
            .await;
    if !clients.available() {
        // Without a destination account no real match count exists; refusing
        // beats reporting a fabricated estimate. An explicitly chosen account
        // can exist but have expired/missing credentials, so name it on failure.
        return Err(match destination_account_id {
            Some(id) => format!(
                "No usable {destination_service} destination account {id} is available to preview matches"
            ),
            None => format!("No connected {destination_service} account is available to preview matches"),
        });
    }

    let requested_collections =
        crate::services::migration_preview::parse_preview_collections(collections.as_deref())?;
    let tracks_requested = requested_collections.is_empty()
        || requested_collections.contains(&MigrationCollection::Tracks);
    let tracks = if tracks_requested {
        fetch_migration_source_tracks(
            &state.db,
            &source_service,
            playlist_ids.as_deref(),
            source_account_id,
        )
        .await?
    } else {
        Vec::new()
    };

    let isrc_map = prefetch_isrc_map(&state.db, &tracks).await;
    let local_dest_matches =
        prefetch_local_destination_matches(&state.db, &destination_service, &tracks).await;
    let mut manual_matches =
        prefetch_manual_matches(&state.db, &destination_service, effective_destination).await;
    // M04: a pre-start manual decision is the newest explicit choice, so it
    // wins over a manual match attached to an older job. A skip removes the
    // item from the matched count: the job will not write it.
    let review_scope = MigrationReviewScope::new(
        &source_service,
        source_account_id,
        &destination_service,
        effective_destination,
    );
    let (review_matches, review_skips) =
        split_decisions(decisions_for_scope(&state.db, &review_scope).await?);
    manual_matches.extend(review_matches);

    // #863: a cross-service preview searches every track on the destination
    // (thousands of requests); the view needs real progress, not a spinner.
    let preview_total = tracks.len() as i64;
    let preview_started_at = std::time::Instant::now();
    let _ = app.emit(
        "migration-preview-progress",
        build_preview_progress(0.0, 0, preview_total),
    );

    let policy = BatchPolicy::for_destination(&destination_service);
    let lookups = PreviewLocalLookups {
        isrc_map: &isrc_map,
        local_dest_matches: &local_dest_matches,
        manual_matches: &manual_matches,
        review_skips: &review_skips,
        match_threshold: options.match_threshold,
    };
    let previewed = resolve_preview_tracks(
        &tracks,
        &lookups,
        &policy,
        || {
            registration
                .as_ref()
                .is_some_and(PreviewRegistration::cancelled)
        },
        |isrc, title, artist| {
            clients
                .remembered_match(isrc, title, artist)
                .map(crate::services::migration_review::TrackMatchOutcome::into_tuple)
        },
        |isrc, title, artist| {
            let clients = &clients;
            async move {
                clients
                    .search_match(isrc.as_deref(), &title, &artist)
                    .await
                    .into_tuple()
            }
        },
        |compared, total| {
            let _ = app.emit(
                "migration-preview-progress",
                build_preview_progress(preview_started_at.elapsed().as_secs_f64(), compared, total),
            );
        },
    )
    .await;
    // Un rechazo de cuenta a mitad no es «sin coincidencia».
    ensure_destination_works(&state.db, &destination_service, effective_destination).await?;
    previewed
}

async fn ensure_destination_works(
    db: &sqlx::SqlitePool,
    service: &str,
    account_id: Option<i64>,
) -> Result<(), String> {
    if crate::services::session_verdict::destination_unusable(db, service, account_id).await {
        return Err(format!(
            "The {service} account cannot be used right now. Check it in Accounts."
        ));
    }
    Ok(())
}

/// Local/pre-fetched lookup tables used to resolve preview tracks before hitting
/// the remote destination service.
struct PreviewLocalLookups<'a> {
    isrc_map: &'a std::collections::HashMap<String, String>,
    local_dest_matches: &'a std::collections::HashMap<String, String>,
    manual_matches: &'a std::collections::HashMap<String, String>,
    review_skips: &'a std::collections::HashSet<String>,
    match_threshold: f64,
}

type PreviewSearchKey = (Option<String>, String, String);

/// Resolve preview track matches: resolve local/cached tracks first, deduplicate
/// remaining uncached `(isrc, title, artist)` keys across playlists, and run
/// remote searches concurrently up to `policy.effective_concurrency()` with
/// `retry_track_match`. Preserves first-seen playlist order and emits monotonic
/// progress as tracks complete.
async fn resolve_preview_tracks<Cancel, Rem, Search, Fut, OnProgress>(
    tracks: &[MigrationSourceTrack],
    lookups: &PreviewLocalLookups<'_>,
    policy: &BatchPolicy,
    is_cancelled: Cancel,
    remembered_match: Rem,
    search_match: Search,
    mut on_progress: OnProgress,
) -> Result<MigrationPreviewResult, String>
where
    Cancel: Fn() -> bool + Sync,
    Rem: Fn(Option<&str>, &str, &str) -> Option<crate::commands::migration_batch::TrackMatch>,
    Search: Fn(Option<String>, String, String) -> Fut,
    Fut: std::future::Future<Output = crate::commands::migration_batch::TrackMatch>,
    OnProgress: FnMut(i64, i64),
{
    use futures::StreamExt;

    let preview_total = tracks.len() as i64;
    let mut matched_tracks = 0i64;
    let mut compared = 0i64;
    // Per-playlist aggregation: (external id, real name, track_count, matched_count)
    let mut playlist_stats: Vec<(String, String, i64, i64)> = Vec::new();
    let mut playlist_index: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();

    // Group uncached track occurrences by (isrc, title, artist) so duplicates
    // across playlists trigger a single remote search within this preview run.
    let mut uncached_groups: Vec<(PreviewSearchKey, Vec<Option<usize>>)> = Vec::new();
    let mut uncached_index: std::collections::HashMap<PreviewSearchKey, usize> =
        std::collections::HashMap::new();

    for track in tracks {
        if is_cancelled() {
            return Err(PREVIEW_CANCELLED.to_string());
        }

        let playlist_idx = if let (Some(playlist_id), Some(playlist_name)) =
            (&track.playlist_id, &track.playlist_name)
        {
            let idx = match playlist_index.get(playlist_id) {
                Some(&idx) => idx,
                None => {
                    let idx = playlist_stats.len();
                    playlist_index.insert(playlist_id.clone(), idx);
                    playlist_stats.push((playlist_id.clone(), playlist_name.clone(), 0, 0));
                    idx
                }
            };
            playlist_stats[idx].2 += 1;
            Some(idx)
        } else {
            None
        };

        let isrc = lookups.isrc_map.get(&track.external_id).map(|s| s.as_str());
        let local_resolution = if lookups.review_skips.contains(&track.external_id) {
            Some((0.0, "skipped", None, None))
        } else if let Some(dest_id) = lookups.manual_matches.get(&track.external_id) {
            Some((1.0, "manual", Some(dest_id.clone()), None))
        } else if let Some(dest_id) = lookups.local_dest_matches.get(&track.external_id) {
            Some((1.0, "isrc", Some(dest_id.clone()), None))
        } else {
            remembered_match(isrc, &track.title, &track.artist)
        };

        if let Some((match_confidence, _method, dest_track_id, _error)) = local_resolution {
            let is_match = match_confidence >= lookups.match_threshold && dest_track_id.is_some();
            if is_match {
                matched_tracks += 1;
                if let Some(idx) = playlist_idx {
                    playlist_stats[idx].3 += 1;
                }
            }
            let prev_compared = compared;
            compared += 1;
            if should_emit_preview_progress_step(prev_compared, compared, preview_total) {
                on_progress(compared, preview_total);
            }
        } else {
            let key: PreviewSearchKey = (
                isrc.map(str::to_owned),
                track.title.clone(),
                track.artist.clone(),
            );
            match uncached_index.get(&key) {
                Some(&group_idx) => uncached_groups[group_idx].1.push(playlist_idx),
                None => {
                    let group_idx = uncached_groups.len();
                    uncached_index.insert(key.clone(), group_idx);
                    uncached_groups.push((key, vec![playlist_idx]));
                }
            }
        }
    }

    if !uncached_groups.is_empty() {
        if is_cancelled() {
            return Err(PREVIEW_CANCELLED.to_string());
        }

        let concurrency = policy.effective_concurrency();
        let retry_policy = &policy.retry;
        let search_ref = &search_match;
        let is_cancelled_ref = &is_cancelled;
        let mut stream = futures::stream::iter(uncached_groups.into_iter().map(
            move |(key, playlist_indices)| async move {
                if is_cancelled_ref() {
                    return Err(PREVIEW_CANCELLED.to_string());
                }
                let (isrc, title, artist) = &key;
                let result = retry_track_match(retry_policy, || {
                    search_ref(isrc.clone(), title.clone(), artist.clone())
                })
                .await;
                if is_cancelled_ref() {
                    return Err(PREVIEW_CANCELLED.to_string());
                }
                Ok((playlist_indices, result))
            },
        ))
        .buffer_unordered(concurrency);

        while let Some(outcome) = stream.next().await {
            if is_cancelled() {
                return Err(PREVIEW_CANCELLED.to_string());
            }
            let (playlist_indices, (match_confidence, _method, dest_track_id, _error)) = outcome?;
            let is_match = match_confidence >= lookups.match_threshold && dest_track_id.is_some();
            if is_match {
                matched_tracks += playlist_indices.len() as i64;
                for idx in playlist_indices.iter().flatten() {
                    playlist_stats[*idx].3 += 1;
                }
            }

            let prev_compared = compared;
            compared += playlist_indices.len() as i64;
            if should_emit_preview_progress_step(prev_compared, compared, preview_total) {
                on_progress(compared, preview_total);
            }
        }
    }

    Ok(MigrationPreviewResult {
        total_tracks: preview_total,
        matched_tracks,
        unmatched_tracks: preview_total - matched_tracks,
        playlists: playlist_stats
            .into_iter()
            .map(|(id, name, track_count, matched_count)| PlaylistPreview {
                id,
                name,
                track_count,
                matched_count,
            })
            .collect(),
    })
}

/// Cancelaciones de previews paginados en vuelo (M03a). El cursor estable
/// frena la siguiente página; este registro permite además que una página en
/// curso abandone antes de leer la siguiente colección.
static PREVIEW_CANCEL_TOKENS: std::sync::LazyLock<
    std::sync::Mutex<
        std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>,
    >,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

fn preview_cancel_token(preview_id: &str) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    let mut tokens = PREVIEW_CANCEL_TOKENS
        .lock()
        .expect("preview cancellation registry poisoned");
    if tokens.len() >= 64 {
        tokens.retain(|_, token| !token.load(std::sync::atomic::Ordering::Relaxed));
    }
    tokens
        .entry(preview_id.to_string())
        .or_insert_with(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))
        .clone()
}

/// Error a cancelled dry run resolves with.
pub const PREVIEW_CANCELLED: &str = "Preview cancelled";

/// Registry entry of one dry run; dropping it (any exit path) frees the slot.
struct PreviewRegistration {
    id: String,
    token: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl PreviewRegistration {
    fn new(id: String) -> Self {
        let token = preview_cancel_token(&id);
        Self { id, token }
    }

    fn cancelled(&self) -> bool {
        self.token.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for PreviewRegistration {
    fn drop(&mut self) {
        if let Ok(mut tokens) = PREVIEW_CANCEL_TOKENS.lock() {
            tokens.remove(&self.id);
        }
    }
}

/// Preflight antes de arrancar (M03a): esquema de migración, credenciales
/// almacenadas y capacidades de cada destino. Devuelve todos los motivos, no
/// solo el primero, para que la vista explique el bloqueo completo.
#[tauri::command]
pub async fn preflight_migration(
    state: State<'_, AppState>,
    source_service: String,
    destinations: Vec<crate::services::migration_preview::MigrationPreviewDestination>,
    options: MigrationOptions,
    source_account_id: Option<i64>,
    collections: Option<Vec<String>>,
) -> Result<crate::services::migration_preview::MigrationPreflightReport, String> {
    let collections =
        crate::services::migration_preview::parse_preview_collections(collections.as_deref())?;
    let request = crate::services::migration_preview::MigrationPreviewRequest {
        source_service,
        source_account_id,
        playlist_ids: None,
        collections,
        destinations,
    };
    crate::services::migration_preview::preflight_migration(
        &state.db,
        &request,
        &options,
        crate::services::migration_preview::MissingDestinationAccount::Block,
    )
    .await
}

/// Primera página (cursor `None`) con los conteos por colección y por destino;
/// las siguientes solo llevan ítems. Cancelable por `preview_id` mediante
/// `cancel_migration_preview`, y sin materializar el universo.
#[tauri::command]
pub async fn preview_migration_page(
    state: State<'_, AppState>,
    source_service: String,
    destinations: Vec<crate::services::migration_preview::MigrationPreviewDestination>,
    playlist_ids: Option<Vec<String>>,
    collections: Option<Vec<String>>,
    source_account_id: Option<i64>,
    cursor: Option<String>,
    limit: Option<u32>,
    preview_id: Option<String>,
) -> Result<crate::services::migration_preview::MigrationPreviewPage, String> {
    let collections =
        crate::services::migration_preview::parse_preview_collections(collections.as_deref())?;
    let request = crate::services::migration_preview::MigrationPreviewRequest {
        source_service,
        source_account_id,
        playlist_ids,
        collections,
        destinations,
    };
    let cancel = preview_id
        .as_deref()
        .map(preview_cancel_token)
        .unwrap_or_else(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
    let outcome = crate::services::migration_preview::preview_migration_page(
        &state.db,
        &request,
        cursor.as_deref(),
        limit,
        &cancel,
    )
    .await;
    if let Some(preview_id) = preview_id.as_deref() {
        let finished = outcome
            .as_ref()
            .map(|page| page.next_cursor.is_none() || page.cancelled)
            .unwrap_or(true);
        if finished {
            PREVIEW_CANCEL_TOKENS
                .lock()
                .expect("preview cancellation registry poisoned")
                .remove(preview_id);
        }
    }
    outcome
}

/// Marca un preview como cancelado. Devuelve `true` si había una sesión de
/// preview registrada; una página ya terminada responde `false`.
#[tauri::command]
pub async fn cancel_migration_preview(preview_id: String) -> Result<bool, String> {
    let tokens = PREVIEW_CANCEL_TOKENS
        .lock()
        .expect("preview cancellation registry poisoned");
    match tokens.get(&preview_id) {
        Some(token) => {
            token.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Services the wizard may offer as migration destinations (data-driven:
/// derived from MIGRATION_CAPABILITIES, so a new backend destination appears
/// in the UI without any frontend change).
#[tauri::command]
pub async fn get_migration_destinations() -> Result<Vec<String>, String> {
    Ok(MIGRATION_DESTINATION_SERVICES
        .iter()
        .map(|service| service.to_string())
        .collect())
}

/// One destination's declared transfer capability: every collection the
/// migration flow tracks, each with whether the engine can carry it there —
/// the wizard renders `supported: false` as not available.
#[derive(Debug, serde::Serialize)]
pub struct MigrationDestinationCapability {
    pub service: String,
    pub collections: Vec<MigrationCollectionSupport>,
}

/// One matrix cell: a collection and whether the destination declares it.
#[derive(Debug, serde::Serialize)]
pub struct MigrationCollectionSupport {
    pub collection: MigrationCollection,
    pub supported: bool,
}

/// The wizard's capability matrix destination × collection (M00): the single
/// source the UI consults to decide what it may offer per destination. The
/// matrix declares what the migration engine can transfer end to end —
/// matching on the destination, writing through its client — never what a
/// client method merely hints at.
#[tauri::command]
pub async fn get_migration_capabilities() -> Result<Vec<MigrationDestinationCapability>, String> {
    Ok(MIGRATION_CAPABILITIES
        .iter()
        .map(|(service, declared)| MigrationDestinationCapability {
            service: service.to_string(),
            collections: MIGRATION_ALL_COLLECTIONS
                .iter()
                .map(|collection| MigrationCollectionSupport {
                    collection: *collection,
                    supported: declared.contains(collection),
                })
                .collect(),
        })
        .collect())
}

/// True when the matrix declares `collection` for `destination_service`
/// (case-insensitive: callers pass service names in any casing; the matrix
/// keys are lowercase).
pub fn migration_supports_collection(
    destination_service: &str,
    collection: MigrationCollection,
) -> bool {
    let service = destination_service.to_lowercase();
    MIGRATION_CAPABILITIES
        .iter()
        .any(|(service_key, collections)| {
            *service_key == service && collections.contains(&collection)
        })
}

/// Tracks compared between two `migration-preview-progress` events: the
/// dry run of a large library must not flood the IPC channel (#863).
const PREVIEW_PROGRESS_EVERY: i64 = 5;

/// Whether the dry run should report after comparing `compared` of `total`
/// tracks: every `PREVIEW_PROGRESS_EVERY` tracks and always on the last one.
fn should_emit_preview_progress(compared: i64, total: i64) -> bool {
    compared > 0 && (compared % PREVIEW_PROGRESS_EVERY == 0 || compared >= total)
}

/// Whether advancing from `prev_compared` to `compared` crosses a
/// `PREVIEW_PROGRESS_EVERY` boundary or reaches `total`.
fn should_emit_preview_progress_step(prev_compared: i64, compared: i64, total: i64) -> bool {
    if compared <= prev_compared || compared <= 0 {
        return false;
    }
    should_emit_preview_progress(compared, total)
        || (compared / PREVIEW_PROGRESS_EVERY) > (prev_compared / PREVIEW_PROGRESS_EVERY)
}

/// Build the `migration-preview-progress` payload from the tracks compared so
/// far; the ETA comes from the observed pace and is absent until it exists.
fn build_preview_progress(
    elapsed_secs: f64,
    compared: i64,
    total: i64,
) -> MigrationPreviewProgress {
    let percent = if total > 0 {
        ((compared as f64 / total as f64) * 100.0 * 10.0).round() / 10.0
    } else {
        0.0
    };
    let eta_seconds = if compared > 0 && total > compared && elapsed_secs > 0.0 {
        Some(((total - compared) as f64 * (elapsed_secs / compared as f64)).round() as i64)
    } else {
        None
    };
    MigrationPreviewProgress {
        compared,
        total,
        percent,
        eta_seconds,
    }
}

/// Format a remaining-time estimate (in seconds) in a human readable form.
fn format_eta(seconds: f64) -> String {
    let total_seconds = seconds.max(0.0).round() as i64;
    if total_seconds < 60 {
        format!("{} s", total_seconds)
    } else if total_seconds < 3600 {
        format!("{} min {} s", total_seconds / 60, total_seconds % 60)
    } else {
        format!(
            "{} h {} min",
            total_seconds / 3600,
            (total_seconds % 3600) / 60
        )
    }
}

/// Items each resumed job had already processed before this run.
static RESUMED_BASELINES: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, i64>>,
> = std::sync::LazyLock::new(Default::default);

/// Build the `migration-progress` payload, deriving `percent`, `speed` and `eta`
/// from the items processed so far and the time elapsed since the job started.
fn build_migration_progress(
    elapsed_secs: f64,
    job_id: &str,
    current_item: i64,
    total_items: i64,
    current_track: String,
    current_action: String,
    status: &str,
    completed_count: i64,
    failed_count: i64,
    skipped_count: i64,
) -> MigrationProgress {
    let processed = completed_count + failed_count + skipped_count;

    let percent = if total_items > 0 {
        ((current_item as f64 / total_items as f64) * 100.0 * 10.0).round() / 10.0
    } else {
        0.0
    };

    // M-18: a resumed job only times what this run processed.
    let timed = RESUMED_BASELINES
        .lock()
        .ok()
        .and_then(|baselines| baselines.get(job_id).copied())
        .map_or(processed, |baseline| (processed - baseline).max(0));
    let speed = if elapsed_secs > 0.0 {
        ((timed as f64 / elapsed_secs) * 60.0 * 10.0).round() / 10.0
    } else {
        0.0
    };

    let eta = if total_items > 0 && processed >= total_items {
        "0 s".to_string()
    } else if speed > 0.0 {
        let remaining_secs = (total_items - processed).max(0) as f64 / speed * 60.0;
        format_eta(remaining_secs)
    } else {
        "calculating...".to_string()
    };

    MigrationProgress {
        job_id: job_id.to_string(),
        current_item,
        total_items,
        current_track,
        status: status.to_string(),
        completed_count,
        failed_count,
        skipped_count,
        percent,
        speed,
        eta,
        current_action,
        // Only the per-item collection phases address the current item's kind;
        // the other emitters leave it absent (start, playlist mirror, close).
        current_kind: None,
        // Only the collection phases emit one event per batch (M06); the other
        // emitters (start, playlist mirror, close) leave the batch counters out.
        batch_index: None,
        batch_total: None,
        batch_created: None,
        batch_preexisting: None,
        batch_failed: None,
        batch_skipped: None,
        preexisting_count: None,
    }
}

/// A source track selected for a migration job, plus the playlist it was
/// pulled from (both playlist fields `None` when the job covers the source
/// service's favorites/likes instead of specific playlists).
#[derive(Debug, Clone)]
pub struct MigrationSourceTrack {
    pub external_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub playlist_id: Option<String>,
    pub playlist_name: Option<String>,
}

/// Rows read per page while the migration source set is walked.
///
/// BD-3: both source queries ended in a hard `LIMIT 1000`, so a service library
/// (or playlist) with more tracks migrated only its first thousand — silently,
/// because the job counted the truncated result and closed as `completed`.
const MIGRATION_SOURCE_PAGE_SIZE: i64 = 500;

/// Resolve the tracks a migration job will process.
///
/// With `playlist_ids` (the external playlist ids the user selected, the same
/// ids stored in `migration_jobs.source_playlist_ids`) only the tracks of
/// those playlists are returned — one deduplicated row per (track, playlist),
/// so a track living in several selected playlists yields one item per
/// playlist with its own attribution. With `None` the whole source-service
/// library (favorites view) is used. BD-6: the selection is actually applied
/// here — before this filter, a playlist-scoped job silently migrated every
/// playlist of the source service.
///
/// BD-1: `library_items` mirrors one row per canonical track and keeps only the
/// track's *best* source, so `library_items.external_id` belongs to whichever
/// service won that ranking — reading it for a job whose source service is a
/// different one either dropped the track (`source_service` filter) or sent an
/// id that means nothing to the source API. The external id comes from the
/// `track_sources` row of the source service instead, which also keeps a track
/// shared between two providers migratable from both.
///
/// BD-3: the result set is walked in pages of `MIGRATION_SOURCE_PAGE_SIZE`
/// until a short page arrives, so the total the job reports is the real one.
pub async fn fetch_migration_source_tracks(
    db: &sqlx::SqlitePool,
    source_service: &str,
    playlist_ids: Option<&[String]>,
    source_account_id: Option<i64>,
) -> Result<Vec<MigrationSourceTrack>, String> {
    let mut tracks: Vec<MigrationSourceTrack> = Vec::new();
    let mut offset = 0i64;
    loop {
        let page = fetch_migration_source_tracks_page(
            db,
            source_service,
            playlist_ids,
            source_account_id,
            offset,
            MIGRATION_SOURCE_PAGE_SIZE,
        )
        .await?;
        let fetched = page.len();
        tracks.extend(page);
        if (fetched as i64) < MIGRATION_SOURCE_PAGE_SIZE {
            break;
        }
        offset += MIGRATION_SOURCE_PAGE_SIZE;
    }
    Ok(tracks)
}

/// One page of the same source selection `fetch_migration_source_tracks`
/// walks. M04 uses it to review doubtful matches without materializing the
/// whole library; the stable order of each branch (a total order, see above)
/// makes `offset` safe across calls.
pub async fn fetch_migration_source_tracks_page(
    db: &sqlx::SqlitePool,
    source_service: &str,
    playlist_ids: Option<&[String]>,
    source_account_id: Option<i64>,
    offset: i64,
    limit: i64,
) -> Result<Vec<MigrationSourceTrack>, String> {
    let playlist_scoped = playlist_ids.is_some();
    let ids: &[String] = playlist_ids.unwrap_or(&[]);
    if playlist_scoped && ids.is_empty() {
        return Ok(Vec::new());
    }

    let page = if playlist_scoped {
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            r#"SELECT DISTINCT ts.service_track_id AS external_id, li.title, li.artist, li.album,
                          li.duration_ms,
                          COALESCE(p.external_id, CAST(p.id AS TEXT)) AS playlist_id,
                          p.name AS playlist_name
                   FROM library_items li
                   JOIN track_sources ts ON ts.track_id = li.id
                   JOIN services s ON s.id = ts.service_id
                   JOIN playlist_tracks pt ON pt.track_id = li.id
                   JOIN playlists p ON p.id = pt.playlist_id
                   WHERE s.name = "#,
        );
        query.push_bind(source_service);
        query.push(" AND p.source_service = ");
        query.push_bind(source_service);
        if let Some(account_id) = source_account_id {
            query.push(" AND p.account_id = ").push_bind(account_id);
        }
        query.push(" AND p.external_id IN (");
        let mut separated = query.separated(", ");
        for id in ids {
            separated.push_bind(id);
        }
        query
            .push(")")
            // Ordering by every selected column gives the pages a total
            // order, so no row is read twice or skipped across page bounds.
            .push(
                " ORDER BY external_id, title, artist, album, duration_ms, playlist_id, playlist_name
                      LIMIT ",
            )
            .push_bind(limit)
            .push(" OFFSET ")
            .push_bind(offset);

        let rows: Vec<(
            String,
            String,
            String,
            Option<String>,
            Option<i64>,
            Option<String>,
            Option<String>,
        )> = query
            .build_query_as()
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to load migration tracks: {}", e))?;

        rows.into_iter()
            .map(
                |(external_id, title, artist, album, duration_ms, playlist_id, playlist_name)| {
                    MigrationSourceTrack {
                        external_id,
                        title,
                        artist,
                        album,
                        duration_ms: duration_ms.filter(|&d| d > 0),
                        playlist_id,
                        playlist_name,
                    }
                },
            )
            .collect::<Vec<_>>()
    } else {
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
            r#"SELECT ts.service_track_id, li.title, li.artist, li.album, li.duration_ms
                   FROM library_items li
                   JOIN track_sources ts ON ts.track_id = li.id
                   JOIN services s ON s.id = ts.service_id
                   WHERE s.name = "#,
        );
        query.push_bind(source_service);
        // library_items and track_sources are a service-wide mirror. For an
        // explicit account only library_entries identifies its own tracks.
        // Tracks without an entry deliberately disappear; None preserves
        // the legacy full-mirror read.
        if let Some(account_id) = source_account_id {
            query.push(" AND EXISTS (SELECT 1 FROM library_entries le WHERE le.track_id = li.id AND le.is_liked = 1 AND le.account_id = ")
                    .push_bind(account_id)
                    .push(")");
        }
        query
            // `track_sources` is UNIQUE on (service_id, service_track_id),
            // so the service_track_id order is already a total order.
            .push(" ORDER BY ts.service_track_id LIMIT ")
            .push_bind(limit)
            .push(" OFFSET ")
            .push_bind(offset);

        let rows: Vec<(String, String, String, Option<String>, Option<i64>)> = query
            .build_query_as()
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to load migration tracks: {}", e))?;

        rows.into_iter()
            .map(
                |(external_id, title, artist, album, duration_ms)| MigrationSourceTrack {
                    external_id,
                    title,
                    artist,
                    album,
                    duration_ms: duration_ms.filter(|&d| d > 0),
                    playlist_id: None,
                    playlist_name: None,
                },
            )
            .collect::<Vec<_>>()
    };

    Ok(page)
}

/// Resolve the durable identity of one item without creating another row.
///
/// M05/ADR-0016: the destination is the parent job's service/account pair; the
/// origin is the source id plus its playlist occurrence when there is one.
/// Keeping the playlist in the origin preserves the existing contract where a
/// track selected from two playlists has two independently auditable rows.
async fn find_migration_item_id(
    db: &sqlx::SqlitePool,
    job_id: &str,
    kind: &str,
    source_id: &str,
    source_playlist_id: Option<&str>,
) -> Result<Option<i64>, String> {
    sqlx::query_scalar(
        r#"SELECT id FROM migration_items
           WHERE job_id = ? AND kind = ? AND source_track_id = ?
             AND source_playlist_id IS ?
           ORDER BY id LIMIT 1"#,
    )
    .bind(job_id)
    .bind(kind)
    .bind(source_id)
    .bind(source_playlist_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to look up migration item identity: {}", e))
}

/// Insert one pending migration item, or return the row already owned by the
/// same `(job, collection, origin, destination)` key.
///
/// BD-7: the row id is what the per-item result update addresses —
/// `source_track_id` is the source service's external id and may repeat within
/// a job (the same track in several selected playlists), and the playlist
/// columns (0017) are written here instead of staying NULL forever.
pub async fn insert_migration_item(
    db: &sqlx::SqlitePool,
    job_id: &str,
    track: &MigrationSourceTrack,
) -> Result<Option<i64>, String> {
    if let Some(item_id) = find_migration_item_id(
        db,
        job_id,
        "track",
        &track.external_id,
        track.playlist_id.as_deref(),
    )
    .await?
    {
        return Ok(Some(item_id));
    }
    sqlx::query_scalar(
        r#"INSERT INTO migration_items (job_id, kind, source_track_id, source_track_title, source_track_artist,
                                        source_track_album, source_playlist_id, source_playlist_name, status)
           VALUES (?, 'track', ?, ?, ?, ?, ?, ?, 'pending')
           RETURNING id"#,
    )
    .bind(job_id)
    .bind(&track.external_id)
    .bind(&track.title)
    .bind(&track.artist)
    .bind(&track.album)
    .bind(&track.playlist_id)
    .bind(&track.playlist_name)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to insert migration item: {}", e))
}

/// Durable `migration_items.id` values collected during [`preinsert_migration_items`]
/// in exact input order for each collection phase.
struct PreinsertedMigrationItemIds {
    tracks: Vec<i64>,
    albums: Vec<i64>,
    artists: Vec<i64>,
}

/// Materialize the complete source snapshot before the first remote write.
///
/// A running job must never depend on re-reading a mutable provider mirror to
/// discover a collection that had not started yet. Returns the durable row IDs
/// in exact input order so the per-phase runners reuse them in memory without
/// repeating per-item write/lookup transactions.
async fn preinsert_migration_items(
    db: &sqlx::SqlitePool,
    job_id: &str,
    tracks: &[MigrationSourceTrack],
    albums: &[MigrationSourceAlbum],
    artists: &[MigrationSourceArtist],
    total_items: i64,
) -> Result<PreinsertedMigrationItemIds, String> {
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to begin migration snapshot: {}", e))?;
    let mut track_ids = Vec::with_capacity(tracks.len());
    for track in tracks {
        let item_id: Option<i64> = sqlx::query_scalar(
            r#"INSERT INTO migration_items (job_id, kind, source_track_id, source_track_title,
                                          source_track_artist, source_track_album,
                                          source_playlist_id, source_playlist_name, status)
               SELECT ?, 'track', ?, ?, ?, ?, ?, ?, 'pending'
               WHERE NOT EXISTS (
                   SELECT 1 FROM migration_items
                   WHERE job_id = ? AND kind = 'track' AND source_track_id = ?
                     AND source_playlist_id IS ?
               )
               RETURNING id"#,
        )
        .bind(job_id)
        .bind(&track.external_id)
        .bind(&track.title)
        .bind(&track.artist)
        .bind(&track.album)
        .bind(&track.playlist_id)
        .bind(&track.playlist_name)
        .bind(job_id)
        .bind(&track.external_id)
        .bind(&track.playlist_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("Failed to snapshot migration track: {}", e))?;
        let item_id = match item_id {
            Some(item_id) => item_id,
            None => sqlx::query_scalar(
                "SELECT id FROM migration_items WHERE job_id = ? AND kind = 'track' AND source_track_id = ? AND source_playlist_id IS ? ORDER BY id LIMIT 1",
            )
            .bind(job_id)
            .bind(&track.external_id)
            .bind(&track.playlist_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("Failed to resolve migration track item: {}", e))?,
        };
        track_ids.push(item_id);
    }
    let mut album_ids = Vec::with_capacity(albums.len());
    for album in albums {
        let item_id: Option<i64> = sqlx::query_scalar(
            r#"INSERT INTO migration_items (job_id, kind, source_track_id, source_track_title,
                                          source_track_artist, status)
               SELECT ?, 'album', ?, ?, ?, 'pending'
               WHERE NOT EXISTS (
                   SELECT 1 FROM migration_items
                   WHERE job_id = ? AND kind = 'album' AND source_track_id = ?
                     AND source_playlist_id IS NULL
               )
               RETURNING id"#,
        )
        .bind(job_id)
        .bind(&album.external_id)
        .bind(&album.title)
        .bind(&album.artist)
        .bind(job_id)
        .bind(&album.external_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("Failed to snapshot migration album: {}", e))?;
        let item_id = match item_id {
            Some(item_id) => item_id,
            None => sqlx::query_scalar(
                "SELECT id FROM migration_items WHERE job_id = ? AND kind = 'album' AND source_track_id = ? AND source_playlist_id IS NULL ORDER BY id LIMIT 1",
            )
            .bind(job_id)
            .bind(&album.external_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("Failed to resolve migration album item: {}", e))?,
        };
        album_ids.push(item_id);
    }
    let mut artist_ids = Vec::with_capacity(artists.len());
    for artist in artists {
        let item_id: Option<i64> = sqlx::query_scalar(
            r#"INSERT INTO migration_items (job_id, kind, source_track_id, source_track_title,
                                          source_track_artist, status)
               SELECT ?, 'artist', ?, ?, ?, 'pending'
               WHERE NOT EXISTS (
                   SELECT 1 FROM migration_items
                   WHERE job_id = ? AND kind = 'artist' AND source_track_id = ?
                     AND source_playlist_id IS NULL
               )
               RETURNING id"#,
        )
        .bind(job_id)
        .bind(&artist.external_id)
        .bind(&artist.name)
        .bind(&artist.name)
        .bind(job_id)
        .bind(&artist.external_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("Failed to snapshot migration artist: {}", e))?;
        let item_id = match item_id {
            Some(item_id) => item_id,
            None => sqlx::query_scalar(
                "SELECT id FROM migration_items WHERE job_id = ? AND kind = 'artist' AND source_track_id = ? AND source_playlist_id IS NULL ORDER BY id LIMIT 1",
            )
            .bind(job_id)
            .bind(&artist.external_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("Failed to resolve migration artist item: {}", e))?,
        };
        artist_ids.push(item_id);
    }
    let snapshot_items: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM migration_items WHERE job_id = ?")
            .bind(job_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("Failed to verify migration snapshot: {}", e))?;
    if snapshot_items != total_items {
        return Err(format!(
            "Migration snapshot has {} items, expected {}",
            snapshot_items, total_items
        ));
    }
    let running = sqlx::query(
        r#"UPDATE migration_jobs
           SET total_items = ?,
               status = 'running',
               started_at = CURRENT_TIMESTAMP
           WHERE id = ? AND status = 'pending'"#,
    )
    .bind(total_items)
    .bind(job_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to mark migration running: {}", e))?;
    if running.rows_affected() != 1 {
        return Err(format!("Migration job {} is not pending", job_id));
    }
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit migration snapshot: {}", e))?;
    Ok(PreinsertedMigrationItemIds {
        tracks: track_ids,
        albums: album_ids,
        artists: artist_ids,
    })
}

/// Collections the migration engine can transfer into a destination, in the
/// order the wizard presents them. The wire names are the matrix's contract
/// with the UI (`get_migration_capabilities`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationCollection {
    /// Saved tracks (track favorites).
    Tracks,
    /// Favorite albums.
    Albums,
    /// Followed artists.
    Artists,
    /// Playlists mirrored on the destination account.
    Playlists,
}

/// The universe of collections the migration flow tracks, in the order the
/// wizard presents them. `get_migration_capabilities` expands every matrix
/// row over this list so the wire carries the full matrix — declared cells
/// and the rest as `supported: false` — instead of leaving the wizard to
/// guess what could exist.
pub const MIGRATION_ALL_COLLECTIONS: &[MigrationCollection] = &[
    MigrationCollection::Tracks,
    MigrationCollection::Albums,
    MigrationCollection::Artists,
    MigrationCollection::Playlists,
];

/// Generate the migration capability matrix and every list derived from it,
/// so the destination × collection table is written exactly once. Adding a
/// destination means adding its client support to `DestinationClients` (and
/// to `search_destination_track`) plus one entry here — no UI change. A
/// collection only enters a row when the engine can transfer it end to end
/// for that destination (match + write through its client); the wizard shows
/// everything else as not available.
macro_rules! migration_capability_matrix {
    ($(($service:literal, [$($collection:ident),* $(,)?])),+ $(,)?) => {
        /// Destination services the migration engine can transfer to (derived
        /// from the same single table as `MIGRATION_CAPABILITIES`; served to
        /// the UI by `get_migration_destinations`).
        pub const MIGRATION_DESTINATION_SERVICES: &[&str] = &[$($service),+];

        /// Capability matrix destination × collection (M00): the single
        /// source of what the wizard may offer per destination, served to the
        /// UI by `get_migration_capabilities` and enforced by
        /// `migration_supports_collection`.
        pub const MIGRATION_CAPABILITIES: &[(&str, &[MigrationCollection])] =
            &[$(($service, &[$(MigrationCollection::$collection),*])),+];
    };
}

migration_capability_matrix! {
    // Real capability today: every destination receives track favorites
    // (`DestinationClients::add_favorite`); Qobuz, Tidal, and Spotify can create
    // and fill remote playlists (`supports_playlist_creation`). Album
    // favorites (M01) and followed artists (M02) check the local mirror first
    // and fall back to live catalogue search on Qobuz, Tidal, and Spotify,
    // writing through each client's favorite-album / follow-artist call.
    // Apple Music has an album write but no artist follow; Deezer and
    // SoundCloud have neither, and remain Tracks-only here.
    ("qobuz", [Tracks, Albums, Artists, Playlists]),
    ("tidal", [Tracks, Albums, Artists, Playlists]),
    ("spotify", [Tracks, Albums, Artists, Playlists]),
    ("deezer", [Tracks]),
    ("soundcloud", [Tracks]),
    ("apple_music", [Tracks]),
}

/// Wire name of a collection — the same strings the capability matrix serves
/// the UI (`get_migration_capabilities`) and the ones `start_migration`
/// accepts in its `collections` argument.
pub(crate) fn migration_collection_wire_name(collection: MigrationCollection) -> &'static str {
    match collection {
        MigrationCollection::Tracks => "tracks",
        MigrationCollection::Albums => "albums",
        MigrationCollection::Artists => "artists",
        MigrationCollection::Playlists => "playlists",
    }
}

/// Inverse of `migration_collection_wire_name`, case-insensitive so a stale
/// or hand-written caller cannot fail on capitalization.
pub(crate) fn parse_migration_collection(name: &str) -> Option<MigrationCollection> {
    match name.trim().to_lowercase().as_str() {
        "tracks" => Some(MigrationCollection::Tracks),
        "albums" => Some(MigrationCollection::Albums),
        "artists" => Some(MigrationCollection::Artists),
        "playlists" => Some(MigrationCollection::Playlists),
        _ => None,
    }
}

/// A source album selected for a migration job (M01): one favorite album of
/// the source service or account, identified by that service's own external
/// id, with optional UPC and track count for remote catalogue matching.
#[derive(Debug, Clone)]
pub struct MigrationSourceAlbum {
    pub external_id: String,
    pub title: String,
    pub artist: String,
    pub upc: Option<String>,
    pub total_tracks: Option<i32>,
}

/// External-id column of the `albums` mirror per service. Only the three
/// services with a canonical-id column (0036 spotify, 0037 tidal,
/// 0063 qobuz) can seed the legacy service-wide album read or match a
/// destination album from the mirror; the rest have no mirror to consult.
pub(crate) fn album_mirror_column(service: &str) -> Option<&'static str> {
    match service.to_lowercase().as_str() {
        "spotify" => Some("spotify_id"),
        "tidal" => Some("tidal_id"),
        "qobuz" => Some("qobuz_id"),
        _ => None,
    }
}

/// Resolve the favorite albums a migration job will process (M01).
///
/// With `source_account_id` the read is the account's own favorites cache
/// (0045): `favorites` rows of kind 'album', which carry the source service's
/// own album id. With `None` the read is the service-wide mirror, the album
/// analogue of `fetch_migration_source_tracks`'s `track_sources` walk: a
/// favorite album of the service is an `albums` row with the service's id
/// column set and `is_favorite = 1` (stubs included — the migration writes
/// the album's destination id, which does not need local tracks). Services
/// without an albums-table id column have no mirror, so the service-wide
/// read is empty for them rather than fabricated.
///
/// Same paging discipline as the track read (BD-3): the result set is walked
/// in pages until a short page arrives, so the total the job reports is the
/// real one.
pub async fn fetch_migration_source_albums(
    db: &sqlx::SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
) -> Result<Vec<MigrationSourceAlbum>, String> {
    const ALBUM_SOURCE_PAGE_SIZE: i64 = 500;
    let mut albums: Vec<MigrationSourceAlbum> = Vec::new();
    let mut offset = 0i64;

    loop {
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new("");
        if let Some(account_id) = source_account_id {
            // Per-account cache (0045): the favorites rows of kind 'album'
            // carry the source service's own album id and optional UPC; when
            // the service has an albums-table mirror column we also enrich UPC
            // (fallback) and total_tracks from `albums` without multiplying rows.
            if let Some(column) = album_mirror_column(source_service) {
                query.push(format!(
                    r#"SELECT f.service_item_id, f.title,
                              COALESCE(NULLIF(f.artist_name, ''), 'Unknown Artist'),
                              COALESCE(
                                  NULLIF(TRIM(f.upc), ''),
                                  (SELECT NULLIF(TRIM(al.upc), '') FROM albums al WHERE al.{column} = f.service_item_id AND al.upc IS NOT NULL LIMIT 1)
                              ),
                              (SELECT al.total_tracks FROM albums al WHERE al.{column} = f.service_item_id AND al.total_tracks IS NOT NULL LIMIT 1)
                       FROM favorites f
                       JOIN services s ON s.id = f.service_id
                       WHERE s.name = "#
                ));
            } else {
                query.push(
                    r#"SELECT f.service_item_id, f.title,
                              COALESCE(NULLIF(f.artist_name, ''), 'Unknown Artist'),
                              NULLIF(TRIM(f.upc), ''),
                              NULL
                       FROM favorites f
                       JOIN services s ON s.id = f.service_id
                       WHERE s.name = "#,
                );
            }
            query.push_bind(source_service);
            query
                .push(" AND f.account_id = ")
                .push_bind(account_id)
                .push(" AND f.item_type = 'album' ORDER BY f.service_item_id LIMIT ");
        } else {
            // Service-wide mirror, the album analogue of the track read's
            // track_sources walk. Only the id columns the albums table
            // actually has; the column name comes from the fixed map above,
            // never from user input.
            let Some(column) = album_mirror_column(source_service) else {
                return Ok(Vec::new());
            };
            query.push(format!(
                r#"SELECT al.{column}, al.title,
                          COALESCE((SELECT a.name FROM album_artists aa JOIN artists a ON a.id = aa.artist_id WHERE aa.album_id = al.id AND aa.is_primary = 1 LIMIT 1), 'Unknown Artist'),
                          NULLIF(TRIM(al.upc), ''),
                          al.total_tracks
                   FROM albums al
                   WHERE al.{column} IS NOT NULL AND al.is_favorite = 1
                   ORDER BY al.{column} LIMIT "#
            ));
        }
        query
            .push_bind(ALBUM_SOURCE_PAGE_SIZE)
            .push(" OFFSET ")
            .push_bind(offset);

        let rows: Vec<(String, String, String, Option<String>, Option<i32>)> = query
            .build_query_as()
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to load migration albums: {}", e))?;
        let fetched = rows.len();
        albums.extend(
            rows.into_iter()
                .map(
                    |(external_id, title, artist, upc, total_tracks)| MigrationSourceAlbum {
                        external_id,
                        title,
                        artist,
                        upc,
                        total_tracks,
                    },
                ),
        );
        if (fetched as i64) < ALBUM_SOURCE_PAGE_SIZE {
            break;
        }
        offset += ALBUM_SOURCE_PAGE_SIZE;
    }
    Ok(albums)
}

/// A source artist selected for a migration job (M02): one followed artist of
/// the source service or account, identified by that service's own external id.
#[derive(Debug, Clone)]
pub struct MigrationSourceArtist {
    pub external_id: String,
    pub name: String,
}

/// External-id column of the `artists` mirror per service. Only the three
/// services whose canonical artist row carries an id column (0002 spotify,
/// 0038 tidal, 0065 qobuz) can seed the service-wide artist read or match a
/// destination artist from the mirror; the rest have no mirror to consult.
pub(crate) fn artist_mirror_column(service: &str) -> Option<&'static str> {
    match service.to_lowercase().as_str() {
        "spotify" => Some("spotify_id"),
        "tidal" => Some("tidal_id"),
        "qobuz" => Some("qobuz_id"),
        _ => None,
    }
}

/// Resolve the followed artists a migration job will process (M02).
///
/// With `source_account_id` the read is the account's own favorites cache
/// (0045): `favorites` rows of kind 'artist', which carry the source service's
/// own artist id. With `None` the read is the service-wide mirror, the artist
/// analogue of the album read: a followed artist of the service is an
/// `artists` row with the service's id column set and `is_favorite = 1`.
/// Services without an artists-table id column have no mirror, so the
/// service-wide read is empty for them rather than fabricated.
///
/// Same paging discipline as the other collection reads (BD-3): the result set
/// is walked in pages until a short page arrives, so the total the job reports
/// is the real one.
pub async fn fetch_migration_source_artists(
    db: &sqlx::SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
) -> Result<Vec<MigrationSourceArtist>, String> {
    const ARTIST_SOURCE_PAGE_SIZE: i64 = 500;
    let mut artists: Vec<MigrationSourceArtist> = Vec::new();
    let mut offset = 0i64;

    loop {
        let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new("");
        if let Some(account_id) = source_account_id {
            // Per-account cache (0045): the favorites rows of kind 'artist'
            // carry the source service's own artist id and the artist's name in
            // `title`; an empty title falls back to the same honest label the
            // album read uses instead of a blank item name.
            query.push(
                r#"SELECT f.service_item_id, COALESCE(NULLIF(f.title, ''), 'Unknown Artist')
                   FROM favorites f
                   JOIN services s ON s.id = f.service_id
                   WHERE s.name = "#,
            );
            query.push_bind(source_service);
            query
                .push(" AND f.account_id = ")
                .push_bind(account_id)
                .push(" AND f.item_type = 'artist' ORDER BY f.service_item_id LIMIT ");
        } else {
            // Service-wide mirror. The column name comes from the fixed map
            // above, never from user input; a service without one has no
            // followed-artist mirror to read.
            let Some(column) = artist_mirror_column(source_service) else {
                return Ok(Vec::new());
            };
            query.push(format!(
                r#"SELECT a.{column}, a.name
                   FROM artists a
                   WHERE a.{column} IS NOT NULL AND a.is_favorite = 1
                   ORDER BY a.{column} LIMIT "#
            ));
        }
        query
            .push_bind(ARTIST_SOURCE_PAGE_SIZE)
            .push(" OFFSET ")
            .push_bind(offset);

        let rows: Vec<(String, String)> = query
            .build_query_as()
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to load migration artists: {}", e))?;
        let fetched = rows.len();
        artists.extend(
            rows.into_iter()
                .map(|(external_id, name)| MigrationSourceArtist { external_id, name }),
        );
        if (fetched as i64) < ARTIST_SOURCE_PAGE_SIZE {
            break;
        }
        offset += ARTIST_SOURCE_PAGE_SIZE;
    }
    Ok(artists)
}

/// #577: un ISRC exacto no prueba la identidad. Los catálogos etiquetan a veces
/// el mismo ISRC en dos grabaciones distintas y `search_by_isrc` devuelve la
/// primera: sin comprobarla se añadía la pista equivocada a favoritos con
/// confianza 1.0.
///
/// Devuelve la confianza del acierto o `None` si el catálogo lo contradice
/// (el título no casa: en tal caso se descarta y se cae a la búsqueda por
/// metadatos). Las pistas de origen de la migración no llevan duración, así
/// que la contradicción por duración (`download::identity`) no se aplica aquí.
///   * título y artista concuerdan → 1.0;
///   * el título concuerda y el artista no (créditos distintos) → 0.9, por
///     encima del umbral habitual pero sin la certeza de una identidad completa;
///   * el título no concuerda → `None`: otro título es otra grabación aunque el
///     artista coincida (decisión del dueño, 2026-12-11);
///   * sin datos que juzgar (título vacío) → 1.0, la tolerancia de siempre.
fn verified_isrc_hit(
    expected_title: &str,
    expected_artist: &str,
    hit_title: &str,
    hit_artist: &str,
) -> Option<f64> {
    use syncify_core_domain::metadata::{artist_matches, title_matches};
    if expected_title.trim().is_empty() || hit_title.trim().is_empty() {
        return Some(1.0);
    }
    let title_ok = title_matches(expected_title, hit_title);
    let artist_ok = artist_matches(expected_artist, hit_artist);
    match (title_ok, artist_ok) {
        (true, true) => Some(1.0),
        (true, false) => Some(0.9),
        (false, _) => None,
    }
}

/// Complete result of one match search, including destination candidate metadata.
pub(crate) type TrackMatch = crate::services::migration_review::TrackMatchOutcome;

fn format_qobuz_quality(bit_depth: Option<i32>, sample_rate: Option<f64>) -> Option<String> {
    if let Some(depth) = bit_depth.filter(|&d| d > 0) {
        Some(format!("{depth}-bit FLAC"))
    } else {
        sample_rate.filter(|&s| s > 0.0).map(|s| {
            if s >= 1000.0 {
                format!("{:.1}kHz", s / 1000.0)
            } else {
                format!("{s:.1}kHz")
            }
        })
    }
}

fn qobuz_candidate(
    r: crate::services::qobuz::QobuzSearchResult,
    confidence: f64,
) -> DestinationTrackMatch {
    DestinationTrackMatch {
        track_id: r.track_id,
        title: r.title,
        artist: r.artist,
        album: r.album.filter(|a| !a.trim().is_empty()),
        duration_ms: r.duration_ms.max(0),
        quality: format_qobuz_quality(r.bit_depth, r.sample_rate),
        confidence,
    }
}

fn tidal_candidate(
    r: crate::services::tidal::TidalSearchResult,
    confidence: f64,
) -> DestinationTrackMatch {
    DestinationTrackMatch {
        track_id: r.track_id,
        title: r.title,
        artist: r.artist,
        album: r.album.filter(|a| !a.trim().is_empty()),
        duration_ms: r.duration_ms.max(0),
        quality: r.quality.filter(|q| !q.trim().is_empty()),
        confidence,
    }
}

fn spotify_candidate(
    r: crate::services::spotify::SpotifySearchResult,
    confidence: f64,
) -> DestinationTrackMatch {
    DestinationTrackMatch {
        track_id: r.track_id,
        title: r.title,
        artist: r.artist,
        album: r.album.filter(|a| !a.trim().is_empty()),
        duration_ms: r.duration_ms.max(0),
        quality: None,
        confidence,
    }
}

fn deezer_candidate(
    r: crate::services::deezer::DeezerSearchResult,
    confidence: f64,
) -> DestinationTrackMatch {
    DestinationTrackMatch {
        track_id: r.track_id,
        title: r.title,
        artist: r.artist,
        album: r.album.filter(|a| !a.trim().is_empty()),
        duration_ms: r.duration_ms.max(0),
        quality: None,
        confidence,
    }
}

fn soundcloud_candidate(
    r: crate::services::soundcloud::SoundCloudSearchResult,
    confidence: f64,
) -> DestinationTrackMatch {
    DestinationTrackMatch {
        track_id: r.track_id,
        title: r.title,
        artist: r.artist,
        album: None,
        duration_ms: r.duration_ms.max(0),
        quality: None,
        confidence,
    }
}

fn apple_music_candidate(
    r: crate::services::apple_music::AppleMusicSearchResult,
    confidence: f64,
) -> DestinationTrackMatch {
    DestinationTrackMatch {
        track_id: r.track_id,
        title: r.title,
        artist: r.artist,
        album: r.album.filter(|a| !a.trim().is_empty()),
        duration_ms: r.duration_ms.max(0),
        quality: None,
        confidence,
    }
}
/// Destination account, ISRC, title and artist.
type MatchKey = (i64, Option<String>, String, String);
const MATCH_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(30 * 60);
const MATCH_CACHE_LIMIT: usize = 100_000;
static MATCH_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<MatchKey, (std::time::Instant, TrackMatch)>>,
> = std::sync::LazyLock::new(Default::default);

/// Keeps the match memory under `limit`: expired answers go first, then the
/// oldest tenth, so a long migration never loses everything it just learned.
fn evict_matches<K: std::hash::Hash + Eq, V>(
    cache: &mut std::collections::HashMap<K, (std::time::Instant, V)>,
    limit: usize,
    ttl: std::time::Duration,
) {
    if cache.len() < limit {
        return;
    }
    cache.retain(|_, (stored_at, _)| stored_at.elapsed() < ttl);
    if cache.len() < limit {
        return;
    }
    let mut ages: Vec<std::time::Instant> =
        cache.values().map(|(stored_at, _)| *stored_at).collect();
    let batch = (limit / 10).clamp(1, ages.len());
    let (_, cutoff, _) = ages.select_nth_unstable(batch - 1);
    let cutoff = *cutoff;
    cache.retain(|_, (stored_at, _)| *stored_at > cutoff);
}

/// An explicit retry searches the provider again.
fn forget_matches(account_id: Option<i64>) {
    if let Ok(mut cache) = MATCH_CACHE.lock() {
        cache.retain(|key, _| Some(key.0) != account_id);
    }
}

/// Plain-language phrase for a destination account in user-facing error messages.
fn format_destination_account_phrase(service: Option<&str>, account_id: Option<i64>) -> String {
    let qualifier = if account_id.is_some() {
        "selected"
    } else {
        "default"
    };
    match service.map(str::trim).filter(|s| !s.is_empty()) {
        Some(service) => format!("the {qualifier} {service} account"),
        None => format!("the {qualifier} destination account"),
    }
}

/// Destination clients used by the migration engine to match and transfer
/// tracks. Every field stays `None` unless the destination service maps to it
/// and a usable account exists; `for_destination` mirrors exactly what
/// `start_migration` used to build inline.
pub(crate) struct DestinationClients {
    // Resolved account, including when the caller chose the active default.
    account_id: Option<i64>,
    pub(crate) qobuz: Option<crate::services::QobuzClient>,
    pub(crate) tidal: Option<crate::services::TidalClient>,
    pub(crate) spotify: Option<crate::services::SpotifyClient>,
    deezer: Option<crate::services::DeezerClient>,
    soundcloud: Option<crate::services::SoundCloudClient>,
    apple_music: Option<crate::services::AppleMusicClient>,
}

impl DestinationClients {
    /// True when at least one destination client could be constructed.
    fn available(&self) -> bool {
        self.qobuz.is_some()
            || self.tidal.is_some()
            || self.spotify.is_some()
            || self.deezer.is_some()
            || self.soundcloud.is_some()
            || self.apple_music.is_some()
    }

    /// An explicitly chosen account may be inactive: credentials, not is_active,
    /// determine whether the migration can use it. Keep all tokens and identity
    /// fields from one row (in particular Tidal's token and user_id).
    pub(crate) async fn for_destination(
        db: &sqlx::SqlitePool,
        destination_service: &str,
        destination_account_id: Option<i64>,
    ) -> Self {
        let service = destination_service.to_lowercase();
        let account_row: Option<(i64, Option<String>)> = if let Some(id) = destination_account_id {
            sqlx::query_as(
                "SELECT a.id, a.credentials_json FROM accounts a JOIN services s ON s.id = a.service_id WHERE a.id = ? AND s.name = ?",
            )
            .bind(id)
            .bind(&service)
            .fetch_optional(db)
            .await
            .ok()
            .flatten()
        } else {
            sqlx::query_as(
                "SELECT a.id, a.credentials_json FROM accounts a JOIN services s ON s.id = a.service_id WHERE s.name = ? AND a.is_active = 1 ORDER BY a.id DESC LIMIT 1",
            )
            .bind(&service)
            .fetch_optional(db)
            .await
            .ok()
            .flatten()
        };
        let account_id = account_row.as_ref().map(|(id, _)| *id);
        // After logout the row can remain while its credentials are NULL. It
        // is not a usable client, even if the account was explicitly chosen.

        let qobuz: Option<crate::services::QobuzClient> = if service == "qobuz" {
            let creds: Option<(String,)> = account_row
                .as_ref()
                .and_then(|(_, json)| json.clone().map(|json| (json,)));

            if let Some((creds_json,)) = creds {
                let decrypted_json = crate::crypto::decrypt(&creds_json).unwrap_or(creds_json);
                if let Ok(creds) = serde_json::from_str::<serde_json::Value>(&decrypted_json) {
                    if let Some(token) = creds.get("user_auth_token").and_then(|v| v.as_str()) {
                        let app_id = std::env::var("QOBUZ_APP_ID")
                            .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string());
                        let app_secret = std::env::var("QOBUZ_APP_SECRET").unwrap_or_default();
                        Some(crate::services::QobuzClient::new_with_token(
                            app_id,
                            app_secret,
                            token.to_string(),
                        ))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let tidal: Option<crate::services::TidalClient> = if service == "tidal" {
            let creds: Option<(String,)> = account_row
                .as_ref()
                .and_then(|(_, json)| json.clone().map(|json| (json,)));

            if let Some((creds_json,)) = creds {
                let decrypted_json = crate::crypto::decrypt(&creds_json).unwrap_or(creds_json);
                if let Ok(creds) = serde_json::from_str::<serde_json::Value>(&decrypted_json) {
                    let access_token = creds.get("access_token").and_then(|v| v.as_str());
                    let user_id = creds.get("user_id").and_then(|v| v.as_str());
                    let country_code = creds
                        .get("country_code")
                        .and_then(|v| v.as_str())
                        .unwrap_or("US");

                    if let (Some(token), Some(uid)) = (access_token, user_id) {
                        Some(
                            crate::services::TidalClient::new(token.to_string())
                                .with_user(uid.to_string(), country_code.to_string()),
                        )
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let spotify: Option<crate::services::SpotifyClient> = if service == "spotify" {
            let creds: Option<(String,)> = account_row
                .as_ref()
                .and_then(|(_, json)| json.clone().map(|json| (json,)));

            if let Some((creds_json,)) = creds {
                let decrypted_json = crate::crypto::decrypt(&creds_json).unwrap_or(creds_json);
                if let Ok(creds) = serde_json::from_str::<serde_json::Value>(&decrypted_json) {
                    creds
                        .get("access_token")
                        .and_then(|v| v.as_str())
                        .map(|token| {
                            // SpotifyClient::new's third argument is token expiry,
                            // NOT account_id. Its refresh write-back receives the
                            // account id separately in ensure_token_valid; migration
                            // only calls search/favorites and never invokes refresh.
                            crate::services::SpotifyClient::new(
                                token.to_string(),
                                creds
                                    .get("refresh_token")
                                    .and_then(|v| v.as_str())
                                    .map(str::to_owned),
                                creds
                                    .get("expires_at")
                                    .and_then(|v| v.as_i64())
                                    .unwrap_or(0),
                            )
                        })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let deezer: Option<crate::services::DeezerClient> = if service == "deezer" {
            let creds: Option<(String,)> = account_row
                .as_ref()
                .and_then(|(_, json)| json.clone().map(|json| (json,)));

            if let Some((creds_json,)) = creds {
                let decrypted_json = crate::crypto::decrypt(&creds_json).unwrap_or(creds_json);
                if let Ok(creds) = serde_json::from_str::<serde_json::Value>(&decrypted_json) {
                    if let Some(arl) = creds.get("arl").and_then(|v| v.as_str()) {
                        let mut client = crate::services::DeezerClient::new(arl.to_string());
                        // Initialize the client to get API token
                        if client.init().await.is_ok() {
                            Some(client)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let soundcloud: Option<crate::services::SoundCloudClient> = if service == "soundcloud" {
            let creds: Option<(String,)> = account_row
                .as_ref()
                .and_then(|(_, json)| json.clone().map(|json| (json,)));

            if let Some((creds_json,)) = creds {
                let decrypted_json = crate::crypto::decrypt(&creds_json).unwrap_or(creds_json);
                if let Ok(creds) = serde_json::from_str::<serde_json::Value>(&decrypted_json) {
                    let oauth_token = creds.get("oauth_token").and_then(|v| v.as_str());
                    let user_id = creds.get("user_id").and_then(|v| v.as_i64());

                    if let (Some(token), Some(uid)) = (oauth_token, user_id) {
                        Some(
                            crate::services::SoundCloudClient::new(token.to_string())
                                .with_user_id(uid),
                        )
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        let apple_music: Option<crate::services::AppleMusicClient> = if service == "apple_music" {
            let creds: Option<(String,)> = account_row
                .as_ref()
                .and_then(|(_, json)| json.clone().map(|json| (json,)));

            if let Some((creds_json,)) = creds {
                let decrypted_json = crate::crypto::decrypt(&creds_json).unwrap_or(creds_json);
                if let Ok(creds) = serde_json::from_str::<serde_json::Value>(&decrypted_json) {
                    let developer_token = creds
                        .get("developer_token")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|t| !t.is_empty());
                    let music_user_token = creds
                        .get("music_user_token")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|t| !t.is_empty());

                    match (developer_token, music_user_token) {
                        (Some(dev), Some(user)) => {
                            Some(crate::services::AppleMusicClient::from_credentials(
                                dev.to_string(),
                                user.to_string(),
                                &creds,
                            ))
                        }
                        _ => None,
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        Self {
            account_id,
            qobuz,
            tidal,
            spotify,
            deezer,
            soundcloud,
            apple_music,
        }
    }

    fn match_key(&self, isrc: Option<&str>, title: &str, artist: &str) -> Option<MatchKey> {
        Some((
            self.account_id?,
            isrc.map(str::to_owned),
            title.to_string(),
            artist.to_string(),
        ))
    }

    /// M-15: the answer an earlier pass (dry run, review queue) already got
    /// from this destination account, so the job does not search again.
    pub(crate) fn remembered_match(
        &self,
        isrc: Option<&str>,
        title: &str,
        artist: &str,
    ) -> Option<TrackMatch> {
        let key = self.match_key(isrc, title, artist)?;
        let cache = MATCH_CACHE.lock().ok()?;
        let (stored_at, found) = cache.get(&key)?;
        (stored_at.elapsed() < MATCH_CACHE_TTL).then(|| found.clone())
    }

    /// [`Self::search_remote`] behind the per-account match memory. Failed
    /// searches are never remembered.
    pub(crate) async fn search_match(
        &self,
        isrc: Option<&str>,
        title: &str,
        artist: &str,
    ) -> TrackMatch {
        if let Some(known) = self.remembered_match(isrc, title, artist) {
            return known;
        }
        let found = self.search_remote(isrc, title, artist).await;
        if found.error.is_none() {
            if let (Some(key), Ok(mut cache)) =
                (self.match_key(isrc, title, artist), MATCH_CACHE.lock())
            {
                evict_matches(&mut cache, MATCH_CACHE_LIMIT, MATCH_CACHE_TTL);
                cache.insert(key, (std::time::Instant::now(), found.clone()));
            }
        }
        found
    }

    /// Search one source track on the destination service with the engine's
    /// ISRC-first / metadata-fallback strategy. No side effects: nothing is
    /// written to the destination, so the preview can count real matches.
    ///
    /// Returns a [`TrackMatch`] retaining the destination candidate metadata
    /// already fetched by the provider search.
    async fn search_remote(&self, isrc: Option<&str>, title: &str, artist: &str) -> TrackMatch {
        if let Some(ref client) = self.qobuz {
            // Real Qobuz matching
            if let Some(track_isrc) = isrc {
                // Try ISRC match first (most reliable)
                match client.search_by_isrc(track_isrc).await.map(|hit| {
                    hit.and_then(|r| {
                        verified_isrc_hit(title, artist, &r.title, &r.artist)
                            .map(|confidence| (confidence, qobuz_candidate(r, confidence)))
                    })
                }) {
                    Ok(Some((confidence, candidate))) => {
                        TrackMatch::matched(confidence, "isrc", candidate)
                    }
                    Ok(None) => {
                        // ISRC not found, try metadata
                        match client.match_by_metadata(title, artist).await {
                            Ok(Some(result)) => {
                                TrackMatch::matched(0.85, "metadata", qobuz_candidate(result, 0.85))
                            }
                            Ok(None) => TrackMatch::unmatched(),
                            Err(e) => {
                                TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e))
                            }
                        }
                    }
                    Err(e) => {
                        tracing::warn!("ISRC search failed: {}", e);
                        TrackMatch::with_error(0.0, "none", format!("ISRC search failed: {}", e))
                    }
                }
            } else {
                // No ISRC, try metadata matching
                match client.match_by_metadata(title, artist).await {
                    Ok(Some(result)) => {
                        TrackMatch::matched(0.80, "metadata", qobuz_candidate(result, 0.80))
                    }
                    Ok(None) => TrackMatch::unmatched(),
                    Err(e) => TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e)),
                }
            }
        } else if let Some(ref client) = self.tidal {
            // Real Tidal matching
            if let Some(track_isrc) = isrc {
                match client.search_by_isrc(track_isrc).await.map(|hit| {
                    hit.and_then(|r| {
                        verified_isrc_hit(title, artist, &r.title, &r.artist)
                            .map(|confidence| (confidence, tidal_candidate(r, confidence)))
                    })
                }) {
                    Ok(Some((confidence, candidate))) => {
                        TrackMatch::matched(confidence, "isrc", candidate)
                    }
                    Ok(None) => match client.match_by_metadata(title, artist).await {
                        Ok(Some(result)) => {
                            TrackMatch::matched(0.85, "metadata", tidal_candidate(result, 0.85))
                        }
                        Ok(None) => TrackMatch::unmatched(),
                        Err(e) => {
                            TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e))
                        }
                    },
                    Err(e) => {
                        tracing::warn!("Tidal ISRC search failed: {}", e);
                        TrackMatch::with_error(0.0, "none", format!("ISRC search failed: {}", e))
                    }
                }
            } else {
                match client.match_by_metadata(title, artist).await {
                    Ok(Some(result)) => {
                        TrackMatch::matched(0.80, "metadata", tidal_candidate(result, 0.80))
                    }
                    Ok(None) => TrackMatch::unmatched(),
                    Err(e) => TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e)),
                }
            }
        } else if let Some(ref client) = self.spotify {
            // Real Spotify matching
            if let Some(track_isrc) = isrc {
                match client.search_by_isrc(track_isrc).await.map(|hit| {
                    hit.and_then(|r| {
                        verified_isrc_hit(title, artist, &r.title, &r.artist)
                            .map(|confidence| (confidence, spotify_candidate(r, confidence)))
                    })
                }) {
                    Ok(Some((confidence, candidate))) => {
                        TrackMatch::matched(confidence, "isrc", candidate)
                    }
                    Ok(None) => match client.match_by_metadata(title, artist).await {
                        Ok(Some(result)) => {
                            TrackMatch::matched(0.85, "metadata", spotify_candidate(result, 0.85))
                        }
                        Ok(None) => TrackMatch::unmatched(),
                        Err(e) => {
                            TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e))
                        }
                    },
                    Err(e) => {
                        tracing::warn!("Spotify ISRC search failed: {}", e);
                        TrackMatch::with_error(0.0, "none", format!("ISRC search failed: {}", e))
                    }
                }
            } else {
                match client.match_by_metadata(title, artist).await {
                    Ok(Some(result)) => {
                        TrackMatch::matched(0.80, "metadata", spotify_candidate(result, 0.80))
                    }
                    Ok(None) => TrackMatch::unmatched(),
                    Err(e) => TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e)),
                }
            }
        } else if let Some(ref client) = self.deezer {
            // Real Deezer matching
            if let Some(track_isrc) = isrc {
                match client.search_by_isrc(track_isrc).await.map(|hit| {
                    hit.and_then(|r| {
                        verified_isrc_hit(title, artist, &r.title, &r.artist)
                            .map(|confidence| (confidence, deezer_candidate(r, confidence)))
                    })
                }) {
                    Ok(Some((confidence, candidate))) => {
                        TrackMatch::matched(confidence, "isrc", candidate)
                    }
                    Ok(None) => match client.match_by_metadata(title, artist).await {
                        Ok(Some(result)) => {
                            TrackMatch::matched(0.85, "metadata", deezer_candidate(result, 0.85))
                        }
                        Ok(None) => TrackMatch::unmatched(),
                        Err(e) => {
                            TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e))
                        }
                    },
                    Err(e) => {
                        tracing::warn!("Deezer ISRC search failed: {}", e);
                        TrackMatch::with_error(0.0, "none", format!("ISRC search failed: {}", e))
                    }
                }
            } else {
                match client.match_by_metadata(title, artist).await {
                    Ok(Some(result)) => {
                        TrackMatch::matched(0.80, "metadata", deezer_candidate(result, 0.80))
                    }
                    Ok(None) => TrackMatch::unmatched(),
                    Err(e) => TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e)),
                }
            }
        } else if let Some(ref client) = self.soundcloud {
            // Real SoundCloud matching (no ISRC support)
            match client.match_by_metadata(title, artist).await {
                Ok(Some(result)) => {
                    TrackMatch::matched(0.75, "metadata", soundcloud_candidate(result, 0.75))
                }
                Ok(None) => TrackMatch::unmatched(),
                Err(e) => TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e)),
            }
        } else if let Some(ref client) = self.apple_music {
            // Real Apple Music matching (ISRC-first, text search fallback)
            if let Some(track_isrc) = isrc {
                match client.search_by_isrc(track_isrc).await.map(|hit| {
                    hit.and_then(|r| {
                        verified_isrc_hit(title, artist, &r.title, &r.artist)
                            .map(|confidence| (confidence, apple_music_candidate(r, confidence)))
                    })
                }) {
                    Ok(Some((confidence, candidate))) => {
                        TrackMatch::matched(confidence, "isrc", candidate)
                    }
                    Ok(None) => match client.match_by_metadata(title, artist).await {
                        Ok(Some(result)) => TrackMatch::matched(
                            0.85,
                            "metadata",
                            apple_music_candidate(result, 0.85),
                        ),
                        Ok(None) => TrackMatch::unmatched(),
                        Err(e) => {
                            TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e))
                        }
                    },
                    Err(e) => {
                        tracing::warn!("Apple Music ISRC search failed: {}", e);
                        TrackMatch::with_error(0.0, "none", format!("ISRC search failed: {}", e))
                    }
                }
            } else {
                match client.match_by_metadata(title, artist).await {
                    Ok(Some(result)) => {
                        TrackMatch::matched(0.80, "metadata", apple_music_candidate(result, 0.80))
                    }
                    Ok(None) => TrackMatch::unmatched(),
                    Err(e) => TrackMatch::with_error(0.0, "none", format!("Search failed: {}", e)),
                }
            }
        } else {
            // No destination client available, use simulated matching
            TrackMatch::with_error(
                0.85,
                "simulated",
                format!(
                    "Destination client unavailable for {}; the track could not be transferred",
                    format_destination_account_phrase(None, self.account_id)
                ),
            )
        }
    }

    /// Add one destination track to the destination account's favorites — the
    /// engine's transfer step. Fails when no destination client is available.
    async fn add_favorite(&self, dest_track_id: &str) -> Result<(), String> {
        if let Some(ref client) = self.qobuz {
            client.add_to_favorites(dest_track_id).await
        } else if let Some(ref client) = self.tidal {
            client.add_to_favorites(dest_track_id).await
        } else if let Some(ref client) = self.spotify {
            client.add_to_favorites(dest_track_id).await
        } else if let Some(ref client) = self.deezer {
            client.add_to_favorites(dest_track_id).await
        } else if let Some(ref client) = self.soundcloud {
            client.add_to_favorites(dest_track_id).await
        } else if let Some(ref client) = self.apple_music {
            client.add_to_favorites(dest_track_id).await
        } else {
            Err(format!(
                "Destination client unavailable for {}; the track could not be transferred",
                format_destination_account_phrase(None, self.account_id)
            ))
        }
    }

    /// True when the destination client can create remote playlists. The
    /// `create_playlists` option only has effect for these services; for the
    /// rest the transfer stays favorites-only.
    fn supports_playlist_creation(&self) -> bool {
        self.playlist_provider_name().is_some()
    }

    /// Nombre estático del proveedor para el gateway de PL06. Qobuz, Tidal y
    /// Spotify tienen la superficie de escritura de playlists en este árbol.
    fn playlist_provider_name(&self) -> Option<&'static str> {
        if self.qobuz.is_some() {
            Some("qobuz")
        } else if self.tidal.is_some() {
            Some("tidal")
        } else if self.spotify.is_some() {
            Some("spotify")
        } else {
            None
        }
    }

    /// Create a playlist owned by the destination account and return its
    /// remote id (the ids the migration recorded for matched tracks are what
    /// goes inside it, so both stay in the service's own id space).
    async fn create_playlist(&self, name: &str, description: &str) -> Result<String, String> {
        if let Some(ref client) = self.qobuz {
            let id = client.create_playlist(name, description).await?;
            Ok(id.to_string())
        } else if let Some(ref client) = self.tidal {
            client.create_playlist(name, description).await
        } else if let Some(ref client) = self.spotify {
            client.create_playlist(name, description).await
        } else {
            Err(
                "Destination service client unavailable; remote playlists cannot be created"
                    .to_string(),
            )
        }
    }

    /// Append destination tracks to a destination playlist.
    async fn add_playlist_tracks(
        &self,
        playlist_id: &str,
        track_ids: &[String],
    ) -> Result<(), String> {
        if let Some(ref client) = self.qobuz {
            // Qobuz ids are numeric; the migration records them as strings.
            // Un id inválido falla la escritura en vez de omitirse en silencio:
            // el informe no puede contar como añadida una ocurrencia que nunca
            // se envió.
            let parsed = track_ids
                .iter()
                .map(|id| {
                    id.parse::<i64>()
                        .map_err(|e| format!("Invalid Qobuz track id '{id}' for playlist: {e}"))
                })
                .collect::<Result<Vec<i64>, String>>()?;
            client
                .add_playlist_tracks(
                    playlist_id.parse::<i64>().map_err(|e| e.to_string())?,
                    &parsed,
                )
                .await
        } else if let Some(ref client) = self.tidal {
            client
                .add_playlist_tracks(playlist_id, track_ids, false)
                .await
        } else if let Some(ref client) = self.spotify {
            // Spotify accepts at most 100 URIs per POST /playlists/{id}/items.
            for chunk in track_ids.chunks(DEFAULT_PLAYLIST_MIRROR_CHUNK) {
                client.add_playlist_items(playlist_id, chunk).await?;
            }
            Ok(())
        } else {
            Err(
                "Destination service client unavailable; remote playlists cannot be filled"
                    .to_string(),
            )
        }
    }

    /// Playlists que ya existen en el destino, para la fusión por nombre de
    /// M08. Es una lectura de cada cliente ya autenticado; los tests no pasan
    /// por aquí porque el servicio recibe el directorio como dato.
    async fn playlist_directory(&self) -> Result<Vec<ExistingPlaylist>, String> {
        let mut directory = Vec::new();
        if let Some(ref client) = self.qobuz {
            let mut offset = 0i32;
            loop {
                let page = client.get_playlists(offset, 50).await?;
                let fetched = page.playlists.items.len();
                directory.extend(page.playlists.items.into_iter().map(|playlist| {
                    ExistingPlaylist {
                        playlist_id: playlist.id.to_string(),
                        name: playlist.name,
                    }
                }));
                if fetched == 0 {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.tidal {
            let mut offset = 0i32;
            loop {
                let page = client.get_playlists_with_retry(offset, 50).await?;
                let fetched = page.items.len();
                directory.extend(page.items.into_iter().map(|playlist| ExistingPlaylist {
                    playlist_id: playlist.uuid,
                    name: playlist.title,
                }));
                if fetched == 0 {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.spotify {
            let mut offset = 0i32;
            loop {
                let page = client.get_playlists(offset, 50).await?;
                let fetched = page.items.len();
                let has_next = page.next.is_some();
                directory.extend(page.items.into_iter().map(|playlist| ExistingPlaylist {
                    playlist_id: playlist.id,
                    name: playlist.name,
                }));
                if fetched == 0 || !has_next {
                    break;
                }
                offset += fetched as i32;
            }
        } else {
            return Err(
                "Destination service client unavailable; playlists cannot be listed".to_string(),
            );
        }
        Ok(directory)
    }

    /// Existing track IDs inside one destination playlist, used by scheduled
    /// add-only sync so tracks already present are never inserted again.
    async fn playlist_track_ids(
        &self,
        playlist_id: &str,
    ) -> Result<std::collections::HashSet<String>, String> {
        const PAGE_SIZE: i32 = 500;
        let mut ids = std::collections::HashSet::new();
        if let Some(ref client) = self.qobuz {
            let numeric_id = playlist_id.parse::<i64>().map_err(|e| {
                format!(
                    "Invalid Qobuz playlist id '{}' for track read: {}",
                    playlist_id, e
                )
            })?;
            let mut offset = 0i32;
            loop {
                let detail = client
                    .get_playlist_tracks(numeric_id, offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Qobuz playlist tracks: {}", e))?;
                let Some(tracks) = detail.tracks else {
                    break;
                };
                let fetched = tracks.items.len();
                ids.extend(tracks.items.into_iter().map(|track| track.id.to_string()));
                if fetched == 0 || ids.len() as i32 >= tracks.total {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.tidal {
            let mut offset = 0i32;
            loop {
                let page = client
                    .get_playlist_tracks_with_retry(playlist_id, offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Tidal playlist tracks: {}", e))?;
                let fetched = page.items.len();
                ids.extend(page.items.into_iter().map(|item| item.item.id.to_string()));
                if !crate::services::tidal::should_continue_tidal_pagination(
                    fetched,
                    ids.len() as u64,
                    page.total as i64,
                ) {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.spotify {
            const SPOTIFY_PAGE_SIZE: i32 = 100;
            let mut offset = 0i32;
            loop {
                let page = client
                    .get_playlist_tracks(playlist_id, offset, SPOTIFY_PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Spotify playlist tracks: {}", e))?;
                let fetched = page.items.len();
                for item in page.items {
                    if let Some(track) = item.track {
                        let id = track.id.trim();
                        if !id.is_empty() {
                            ids.insert(id.to_string());
                        }
                    }
                }
                offset += fetched as i32;
                if fetched == 0 || offset >= page.total {
                    break;
                }
            }
        } else {
            return Err(
                "Destination service client unavailable; playlist tracks cannot be listed"
                    .to_string(),
            );
        }
        Ok(ids)
    }
}

/// M07b (#426): undo gateway over the destination clients already resolved for
/// a finished job. Only collections with a real removal method on the client
/// are declared supported; playlists and playlist memberships have no delete
/// surface in this tree, so undo reports them as `undo_unsupported` instead of
/// pretending they were removed.
struct DestinationUndoGateway {
    clients: DestinationClients,
    service: String,
    account_id: i64,
}

impl DestinationUndoGateway {
    fn new(clients: DestinationClients, service: &str, account_id: i64) -> Self {
        Self {
            clients,
            service: service.to_string(),
            account_id,
        }
    }

    /// Numeric destination ids (Qobuz and Tidal) arrive from the journal as
    /// strings. An id that does not parse fails the item instead of silently
    /// removing something else.
    fn numeric_id(&self, entry: &JournalEntry) -> Result<i64, String> {
        entry.destination_id.parse::<i64>().map_err(|e| {
            format!(
                "{} destination id '{}' is not numeric: {}",
                self.service, entry.destination_id, e
            )
        })
    }
}

impl UndoGateway for DestinationUndoGateway {
    fn destination_service(&self) -> &str {
        &self.service
    }

    fn destination_account_id(&self) -> i64 {
        self.account_id
    }

    fn supports(&self, collection: JournalCollection) -> bool {
        match collection {
            JournalCollection::Tracks => {
                self.clients.qobuz.is_some()
                    || self.clients.tidal.is_some()
                    || self.clients.spotify.is_some()
                    || self.clients.deezer.is_some()
                    || self.clients.soundcloud.is_some()
                    || self.clients.apple_music.is_some()
            }
            JournalCollection::Albums => {
                self.clients.qobuz.is_some()
                    || self.clients.tidal.is_some()
                    || self.clients.spotify.is_some()
                    || self.clients.apple_music.is_some()
            }
            JournalCollection::Artists => {
                self.clients.qobuz.is_some()
                    || self.clients.tidal.is_some()
                    || self.clients.spotify.is_some()
            }
            // No destination client in this tree can delete a playlist or a
            // track inside one, so undo never risks deleting a user playlist.
            JournalCollection::Playlists | JournalCollection::PlaylistTracks => false,
        }
    }

    async fn remove(&self, entry: &JournalEntry) -> Result<(), String> {
        match entry.collection {
            JournalCollection::Tracks => {
                if let Some(ref client) = self.clients.qobuz {
                    client.remove_favorite_track(self.numeric_id(entry)?).await
                } else if let Some(ref client) = self.clients.tidal {
                    client.remove_favorite_track(self.numeric_id(entry)?).await
                } else if let Some(ref client) = self.clients.spotify {
                    client.remove_saved_track(&entry.destination_id).await
                } else if let Some(ref client) = self.clients.deezer {
                    client.remove_from_favorites(&entry.destination_id).await
                } else if let Some(ref client) = self.clients.soundcloud {
                    client.remove_from_favorites(&entry.destination_id).await
                } else if let Some(ref client) = self.clients.apple_music {
                    client.remove_from_favorites(&entry.destination_id).await
                } else {
                    Err(format!(
                        "{} client unavailable; the favorite could not be removed",
                        self.service
                    ))
                }
            }
            JournalCollection::Albums => {
                if let Some(ref client) = self.clients.qobuz {
                    client.remove_favorite_album(&entry.destination_id).await
                } else if let Some(ref client) = self.clients.tidal {
                    client.remove_favorite_album(self.numeric_id(entry)?).await
                } else if let Some(ref client) = self.clients.spotify {
                    client.remove_saved_album(&entry.destination_id).await
                } else if let Some(ref client) = self.clients.apple_music {
                    client
                        .remove_album_from_library(&entry.destination_id)
                        .await
                } else {
                    Err(format!(
                        "{} client unavailable; the album could not be removed",
                        self.service
                    ))
                }
            }
            JournalCollection::Artists => {
                if let Some(ref client) = self.clients.qobuz {
                    client.remove_favorite_artist(self.numeric_id(entry)?).await
                } else if let Some(ref client) = self.clients.tidal {
                    client.remove_favorite_artist(self.numeric_id(entry)?).await
                } else if let Some(ref client) = self.clients.spotify {
                    client.unfollow_artist(&entry.destination_id).await
                } else {
                    Err(format!(
                        "{} client unavailable; the artist could not be unfollowed",
                        self.service
                    ))
                }
            }
            JournalCollection::Playlists | JournalCollection::PlaylistTracks => Err(format!(
                "{} does not allow removing {} items",
                self.service,
                entry.collection.display_label()
            )),
        }
    }
}

/// Resolve the job's destination account and execute the best-effort undo over
/// its real client. Guards run before any destination write: an unknown,
/// unfinished or account-less job never builds a gateway.
pub async fn run_migration_undo(db: &sqlx::SqlitePool, job_id: &str) -> Result<UndoReport, String> {
    // M-11: Undo solo sobre un job terminado y con el cerrojo del ejecutor, para
    // no competir con un escritor que sigue añadiendo filas al diario.
    let lock = migration_runner_lock(job_id);
    let _guard = lock.lock().await;
    let job: Option<(String, Option<i64>, String)> = sqlx::query_as(
        "SELECT destination_service, destination_account_id, status FROM migration_jobs WHERE id = ?",
    )
    .bind(job_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read migration job {}: {}", job_id, e))?;
    let (destination_service, account_id, status) =
        job.ok_or_else(|| format!("Migration job {} not found", job_id))?;
    if !is_terminal_migration_status(&status) {
        return Err(format!(
            "Migration job {} is still {}; wait for it to finish or cancel it before undoing",
            job_id, status
        ));
    }
    let account_id = account_id.ok_or_else(|| {
        format!(
            "Migration job {} has no destination account; its journal cannot be undone",
            job_id
        )
    })?;
    let clients =
        DestinationClients::for_destination(db, &destination_service, Some(account_id)).await;
    if !clients.available() {
        return Err(format!(
            "Destination account {} for {} is unavailable; nothing was undone",
            account_id, destination_service
        ));
    }
    let gateway = DestinationUndoGateway::new(clients, &destination_service, account_id);
    execute_undo(db, job_id, &gateway).await
}

/// Adaptador del gateway de escritura de PL06 (#159) sobre los clientes ya
/// resueltos de la migración. El gateway es el único camino de escritura de
/// M08; esta estructura solo traduce nombres y errores.
struct DestinationPlaylistProvider<'a> {
    clients: &'a DestinationClients,
    service: &'static str,
}

impl<'a> DestinationPlaylistProvider<'a> {
    fn new(clients: &'a DestinationClients, service: &'static str) -> Self {
        Self { clients, service }
    }
}

impl PlaylistWriteProvider for DestinationPlaylistProvider<'_> {
    fn service_name(&self) -> &'static str {
        self.service
    }

    fn capabilities(&self) -> PlaylistWriteCapabilities {
        if self.clients.supports_playlist_creation() {
            PlaylistWriteCapabilities::CREATE_ADD
        } else {
            PlaylistWriteCapabilities::NONE
        }
    }

    async fn create_playlist(
        &self,
        name: String,
        description: String,
    ) -> Result<String, PlaylistWriteError> {
        self.clients
            .create_playlist(&name, &description)
            .await
            .map_err(|message| {
                PlaylistWriteError::from_provider_message(
                    self.service,
                    PlaylistWriteOperation::Create,
                    &message,
                )
            })
    }

    async fn add_tracks(
        &self,
        playlist_id: String,
        track_ids: Vec<String>,
    ) -> Result<(), PlaylistWriteError> {
        self.clients
            .add_playlist_tracks(&playlist_id, &track_ids)
            .await
            .map_err(|message| {
                PlaylistWriteError::from_provider_message(
                    self.service,
                    PlaylistWriteOperation::AddTracks,
                    &message,
                )
            })
    }
}

/// M04 (#169): la revisión de dudosos reutiliza el matcher del motor sin
/// escribir nada. El adaptador real solo lee del destino; los tests inyectan
/// su propio `TrackMatchGateway`.
impl crate::services::migration_review::TrackMatchGateway for DestinationClients {
    async fn match_track(
        &self,
        isrc: Option<&str>,
        title: &str,
        artist: &str,
    ) -> crate::services::migration_review::TrackMatchOutcome {
        self.search_match(isrc, title, artist).await
    }
}

/// Destination seam for track favorites (M05). Matching is side-effect free;
/// the engine checks the destination membership snapshot before every write.
/// Tests inject a fake through the same trait used by `DestinationClients`.
pub trait TrackTransferGateway: Send + Sync {
    fn existing_tracks(
        &self,
    ) -> impl std::future::Future<Output = Result<std::collections::HashSet<String>, String>> + Send;

    fn match_track(
        &self,
        isrc: Option<&str>,
        title: &str,
        artist: &str,
    ) -> impl std::future::Future<Output = (f64, &'static str, Option<String>, Option<String>)> + Send;

    fn write_track(
        &self,
        dest_track_id: &str,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send;
}

/// Destination seam for the album collection (M01): match one source album
/// on the destination and write a matched album to the destination account.
/// The engine's gateway is `DestinationClients`; tests inject fakes through
/// the same trait (the mold of `LibrarySource` + `FakeLibrarySource`).
///
/// Matching is mirror-first by design: the destination-side ids the local
/// mirror already knows (prefetch_local_destination_album_matches) are the
/// real match source, and no client exposes an album search yet, so the real
/// gateway's own pass finds nothing — an album unknown to the mirror lands on
/// the honest unmatched path instead of a fabricated match.
pub trait AlbumTransferGateway: Send + Sync {
    /// Destination album ids already present in this account. The snapshot is
    /// read once per run and extended after each successful write.
    fn existing_albums(
        &self,
    ) -> impl std::future::Future<Output = Result<std::collections::HashSet<String>, String>> + Send;

    /// Look one source album up on the destination service. `Ok(None)` means
    /// no match; the item then follows the threshold/skip mapping like an
    /// unmatched track. A found match carries the destination album id, its
    /// confidence and the method that found it.
    fn match_album(
        &self,
        album: &MigrationSourceAlbum,
    ) -> impl std::future::Future<Output = Result<Option<(String, f64, &'static str)>, String>> + Send;

    /// Write one matched album to the destination account — favorite (Qobuz,
    /// Tidal), saved album (Spotify) or the service's nearest equivalent.
    fn write_album(
        &self,
        dest_album_id: &str,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send;
}

impl TrackTransferGateway for DestinationClients {
    async fn existing_tracks(&self) -> Result<std::collections::HashSet<String>, String> {
        const PAGE_SIZE: i32 = 500;
        let mut ids = std::collections::HashSet::new();
        if let Some(ref client) = self.qobuz {
            let mut offset = 0;
            loop {
                let page = client
                    .get_favorites(offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Qobuz favorite tracks: {}", e))?;
                let fetched = page.tracks.items.len();
                ids.extend(
                    page.tracks
                        .items
                        .into_iter()
                        .map(|track| track.id.to_string()),
                );
                if fetched == 0 || ids.len() as i32 >= page.tracks.total {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.tidal {
            let mut offset = 0;
            loop {
                let page = client
                    .get_favorites_with_retry(offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Tidal favorite tracks: {}", e))?;
                let fetched = page.items.len();
                ids.extend(page.items.into_iter().map(|item| item.item.id.to_string()));
                if !crate::services::tidal::should_continue_tidal_pagination(
                    fetched,
                    ids.len() as u64,
                    page.total as i64,
                ) {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.spotify {
            let mut offset = 0;
            loop {
                let page = client
                    .get_saved_tracks(offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Spotify saved tracks: {}", e))?;
                let fetched = page.items.len();
                ids.extend(page.items.into_iter().map(|item| item.track.id));
                if fetched == 0 || page.next.is_none() {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.deezer {
            let user_id = client
                .user_id()
                .ok_or_else(|| "Deezer user id is unavailable".to_string())?;
            let mut offset = 0;
            loop {
                let (tracks, total) = client
                    .get_favorites_public(&user_id, offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Deezer favorite tracks: {}", e))?;
                let fetched = tracks.len();
                ids.extend(tracks.into_iter().map(|track| track.id));
                if fetched == 0 || ids.len() as i32 >= total {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.soundcloud {
            let mut next_href = None;
            loop {
                let page = client
                    .get_likes(next_href.as_deref())
                    .await
                    .map_err(|e| format!("Failed to read SoundCloud likes: {}", e))?;
                let fetched = page.collection.len();
                ids.extend(
                    page.collection
                        .into_iter()
                        .filter_map(|like| like.track.map(|track| track.id.to_string())),
                );
                next_href = page.next_href;
                if fetched == 0 || next_href.is_none() {
                    break;
                }
            }
        } else if let Some(ref client) = self.apple_music {
            let mut offset = 0;
            loop {
                let page = client
                    .get_library_songs(offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Apple Music library songs: {}", e))?;
                let fetched = page.data.as_ref().map_or(0, Vec::len);
                let provider_total = page.meta.as_ref().and_then(|meta| meta.total);
                let next_url = page.next.as_deref();
                ids.extend(
                    page.data
                        .unwrap_or_default()
                        .into_iter()
                        .map(|track| track.id),
                );
                let Some(next_offset) = crate::services::import_pagination::next_apple_music_offset(
                    offset,
                    fetched as i32,
                    PAGE_SIZE,
                    next_url,
                    provider_total,
                ) else {
                    break;
                };
                offset = next_offset;
            }
        }
        Ok(ids)
    }

    async fn match_track(
        &self,
        isrc: Option<&str>,
        title: &str,
        artist: &str,
    ) -> (f64, &'static str, Option<String>, Option<String>) {
        self.search_match(isrc, title, artist).await.into_tuple()
    }

    async fn write_track(&self, dest_track_id: &str) -> Result<(), String> {
        self.add_favorite(dest_track_id).await
    }
}

/// Results one remote catalogue search asks for. A source album or artist has
/// at most a handful of plausible namesakes; one small page keeps the request
/// count at one per unmatched item.
const REMOTE_SEARCH_LIMIT: i32 = 10;

/// Confidence of a remote album hit whose normalized UPC equals the source's.
/// Higher than a name-only search match (0.95) and below a local mirror id (1.0).
const REMOTE_UPC_MATCH_CONFIDENCE: f64 = 0.99;

/// Confidence of a remote hit whose normalized names equal the source's. It
/// clears the default threshold (0.80) but stays below the 1.0 of an id the
/// mirror already knew: it is a name match, not an identity.
const REMOTE_NAME_MATCH_CONFIDENCE: f64 = 0.95;

/// One album returned by a destination catalogue search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteAlbumCandidate {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub upc: Option<String>,
    pub total_tracks: Option<i32>,
}

/// One artist returned by a destination catalogue search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteArtistCandidate {
    pub id: String,
    pub name: String,
}

/// Normalize a UPC/EAN/GTIN barcode for cross-provider comparison.
///
/// Strips separators and leading zeros on all-digit codes so 12-digit UPC-A,
/// 13-digit EAN-13, and 14-digit GTIN-14 representations of the same release
/// compare equal.
fn normalize_upc(upc: &str) -> Option<String> {
    let cleaned: String = upc
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    if cleaned.chars().all(|c| c.is_ascii_digit()) {
        if !matches!(cleaned.len(), 8 | 12 | 13 | 14) {
            return None;
        }
        let stripped = cleaned.trim_start_matches('0');
        if stripped.is_empty() {
            return None;
        }
        Some(stripped.to_string())
    } else {
        None
    }
}

/// Names compared without case, punctuation or spacing differences.
fn normalize_remote_name(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_lowercase().collect::<String>()
            } else {
                " ".to_string()
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Rank remote album candidates:
/// 1. Exact normalized UPC match first (tie-broken by `total_tracks`, then
///    exact normalized artist + title, then catalogue relevance order).
/// 2. Exact normalized artist and title equality, tie-broken by `total_tracks`
///    when available (catalogue relevance order otherwise).
/// 3. Ambiguous candidates that match neither UPC nor exact normalized artist
///    and title are rejected (`None`) so a wrong edition is never saved silently.
pub fn pick_remote_album_match(
    album: &MigrationSourceAlbum,
    candidates: &[RemoteAlbumCandidate],
) -> Option<(String, f64, &'static str)> {
    let title = normalize_remote_name(&album.title);
    let artist = normalize_remote_name(&album.artist);

    if let Some(source_upc) = album.upc.as_deref().and_then(normalize_upc) {
        let upc_matches: Vec<&RemoteAlbumCandidate> = candidates
            .iter()
            .filter(|candidate| {
                let barcode_ok = candidate
                    .upc
                    .as_deref()
                    .and_then(normalize_upc)
                    .is_some_and(|candidate_upc| candidate_upc == source_upc);
                let artist_ok =
                    artist.is_empty() || normalize_remote_name(&candidate.artist) == artist;
                let cand_title = normalize_remote_name(&candidate.title);
                let title_ok = title.is_empty()
                    || cand_title == title
                    || cand_title.contains(&title)
                    || title.contains(&cand_title);
                barcode_ok && artist_ok && title_ok
            })
            .collect();
        if !upc_matches.is_empty() {
            let best = upc_matches
                .iter()
                .copied()
                .find(|candidate| {
                    album.total_tracks.is_some()
                        && candidate.total_tracks == album.total_tracks
                        && !title.is_empty()
                        && !artist.is_empty()
                        && normalize_remote_name(&candidate.title) == title
                        && normalize_remote_name(&candidate.artist) == artist
                })
                .or_else(|| {
                    upc_matches.iter().copied().find(|candidate| {
                        album.total_tracks.is_some() && candidate.total_tracks == album.total_tracks
                    })
                })
                .or_else(|| {
                    upc_matches.iter().copied().find(|candidate| {
                        !title.is_empty()
                            && !artist.is_empty()
                            && normalize_remote_name(&candidate.title) == title
                            && normalize_remote_name(&candidate.artist) == artist
                    })
                })
                .unwrap_or(upc_matches[0]);
            return Some((best.id.clone(), REMOTE_UPC_MATCH_CONFIDENCE, "upc"));
        }
    }

    if title.is_empty() || artist.is_empty() {
        return None;
    }
    let name_matches: Vec<&RemoteAlbumCandidate> = candidates
        .iter()
        .filter(|candidate| {
            normalize_remote_name(&candidate.title) == title
                && normalize_remote_name(&candidate.artist) == artist
        })
        .collect();
    if name_matches.is_empty() {
        return None;
    }
    let best = album
        .total_tracks
        .and_then(|expected| {
            name_matches
                .iter()
                .copied()
                .find(|candidate| candidate.total_tracks == Some(expected))
        })
        .unwrap_or(name_matches[0]);
    Some((best.id.clone(), REMOTE_NAME_MATCH_CONFIDENCE, "search"))
}

/// First candidate whose normalized name equals the source artist's.
pub fn pick_remote_artist_match(
    artist: &MigrationSourceArtist,
    candidates: &[RemoteArtistCandidate],
) -> Option<(String, f64, &'static str)> {
    let name = normalize_remote_name(&artist.name);
    if name.is_empty() {
        return None;
    }
    candidates
        .iter()
        .find(|candidate| normalize_remote_name(&candidate.name) == name)
        .map(|candidate| (candidate.id.clone(), REMOTE_NAME_MATCH_CONFIDENCE, "search"))
}

impl AlbumTransferGateway for DestinationClients {
    async fn existing_albums(&self) -> Result<std::collections::HashSet<String>, String> {
        const PAGE_SIZE: i32 = 500;
        let mut ids = std::collections::HashSet::new();
        if let Some(ref client) = self.qobuz {
            let mut offset = 0;
            loop {
                let page = client
                    .get_favorite_albums(offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Qobuz favorite albums: {}", e))?;
                let fetched = page.albums.items.len();
                ids.extend(page.albums.items.into_iter().map(|album| album.id));
                if fetched == 0 || ids.len() as i32 >= page.albums.total {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.tidal {
            let mut offset = 0;
            loop {
                let page = client
                    .get_favorite_albums_with_retry(offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Tidal favorite albums: {}", e))?;
                let fetched = page.items.len();
                ids.extend(
                    page.items
                        .into_iter()
                        .filter_map(|item| item.item.id.map(|id| id.to_string())),
                );
                if !crate::services::tidal::should_continue_tidal_pagination(
                    fetched,
                    ids.len() as u64,
                    page.total as i64,
                ) {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.spotify {
            let mut offset = 0;
            loop {
                let page = client
                    .get_saved_albums(offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Spotify saved albums: {}", e))?;
                let fetched = page.items.len();
                ids.extend(page.items.into_iter().map(|item| item.album.id));
                if fetched == 0 || page.next.is_none() {
                    break;
                }
                offset += fetched as i32;
            }
        }
        Ok(ids)
    }

    async fn match_album(
        &self,
        album: &MigrationSourceAlbum,
    ) -> Result<Option<(String, f64, &'static str)>, String> {
        let query = format!("{} {}", album.artist, album.title);
        let text_query = query.trim();
        let upc_query = album
            .upc
            .as_deref()
            .map(|u| {
                u.chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .collect::<String>()
            })
            .filter(|u| !u.is_empty());

        if let Some(ref client) = self.qobuz {
            if !text_query.is_empty() {
                let page = client
                    .search_albums(text_query, REMOTE_SEARCH_LIMIT)
                    .await?;
                let candidates: Vec<RemoteAlbumCandidate> = page
                    .albums
                    .items
                    .into_iter()
                    .map(|candidate| RemoteAlbumCandidate {
                        id: candidate.id,
                        title: candidate.title.unwrap_or_default(),
                        artist: candidate
                            .artist
                            .and_then(|artist| artist.name)
                            .unwrap_or_default(),
                        upc: candidate.upc,
                        total_tracks: candidate
                            .tracks_count
                            .or_else(|| candidate.tracks.map(|tracks| tracks.total)),
                    })
                    .collect();
                if let Some(matched) = pick_remote_album_match(album, &candidates) {
                    return Ok(Some(matched));
                }
            }
            if let Some(ref upc) = upc_query {
                let page = client.search_albums(upc, REMOTE_SEARCH_LIMIT).await?;
                let candidates: Vec<RemoteAlbumCandidate> = page
                    .albums
                    .items
                    .into_iter()
                    .map(|candidate| RemoteAlbumCandidate {
                        id: candidate.id,
                        title: candidate.title.unwrap_or_default(),
                        artist: candidate
                            .artist
                            .and_then(|artist| artist.name)
                            .unwrap_or_default(),
                        upc: candidate.upc,
                        total_tracks: candidate
                            .tracks_count
                            .or_else(|| candidate.tracks.map(|tracks| tracks.total)),
                    })
                    .collect();
                return Ok(pick_remote_album_match(album, &candidates));
            }
            Ok(None)
        } else if let Some(ref client) = self.tidal {
            if !text_query.is_empty() {
                let items = client
                    .search_albums(text_query, REMOTE_SEARCH_LIMIT)
                    .await?;
                let candidates: Vec<RemoteAlbumCandidate> = items
                    .into_iter()
                    .map(|candidate| RemoteAlbumCandidate {
                        id: candidate.id,
                        title: candidate.title,
                        artist: candidate.artist,
                        upc: candidate.upc,
                        total_tracks: candidate.total_tracks,
                    })
                    .collect();
                if let Some(matched) = pick_remote_album_match(album, &candidates) {
                    return Ok(Some(matched));
                }
            }
            if let Some(ref upc) = upc_query {
                let items = client.search_albums(upc, REMOTE_SEARCH_LIMIT).await?;
                let candidates: Vec<RemoteAlbumCandidate> = items
                    .into_iter()
                    .map(|candidate| RemoteAlbumCandidate {
                        id: candidate.id,
                        title: candidate.title,
                        artist: candidate.artist,
                        upc: candidate.upc,
                        total_tracks: candidate.total_tracks,
                    })
                    .collect();
                return Ok(pick_remote_album_match(album, &candidates));
            }
            Ok(None)
        } else if let Some(ref client) = self.spotify {
            if let Some(ref upc) = upc_query {
                let items = client
                    .search_albums_by_upc(upc, REMOTE_SEARCH_LIMIT)
                    .await?;
                let candidates: Vec<RemoteAlbumCandidate> = items
                    .into_iter()
                    .map(|candidate| RemoteAlbumCandidate {
                        id: candidate.id,
                        title: candidate.title,
                        artist: candidate.artist,
                        upc: candidate.upc,
                        total_tracks: candidate.total_tracks,
                    })
                    .collect();
                if let Some(matched) = pick_remote_album_match(album, &candidates) {
                    return Ok(Some(matched));
                }
            }
            if !text_query.is_empty() {
                let items = client
                    .search_albums(text_query, REMOTE_SEARCH_LIMIT)
                    .await?;
                let candidates: Vec<RemoteAlbumCandidate> = items
                    .into_iter()
                    .map(|candidate| RemoteAlbumCandidate {
                        id: candidate.id,
                        title: candidate.title,
                        artist: candidate.artist,
                        upc: candidate.upc,
                        total_tracks: candidate.total_tracks,
                    })
                    .collect();
                return Ok(pick_remote_album_match(album, &candidates));
            }
            Ok(None)
        } else {
            Ok(None)
        }
    }

    async fn write_album(&self, dest_album_id: &str) -> Result<(), String> {
        if let Some(ref client) = self.qobuz {
            client.add_favorite_album(dest_album_id).await
        } else if let Some(ref client) = self.tidal {
            // Tidal album ids are numeric; the mirror stores them as text.
            let album_id: i64 = dest_album_id
                .parse()
                .map_err(|_| format!("Tidal album id '{dest_album_id}' is not numeric"))?;
            client.add_favorite_album(album_id).await
        } else if let Some(ref client) = self.spotify {
            client.save_album(dest_album_id).await
        } else {
            Err(format!(
                "Destination client unavailable for {}; the album could not be transferred",
                format_destination_account_phrase(None, self.account_id)
            ))
        }
    }
}

/// Destination seam for the followed-artist collection (M02): match one source
/// artist on the destination and follow a matched artist there. The engine's
/// gateway is `DestinationClients`; tests inject fakes through the same trait
/// (the mold of `AlbumTransferGateway`).
///
/// Matching is mirror-first by design: the destination-side ids the local
/// mirror already knows (prefetch_local_destination_artist_matches) avoid any
/// network call, and unmirrored artists fall back to a bounded remote catalogue
/// search on Qobuz, Tidal, and Spotify.
pub trait ArtistTransferGateway: Send + Sync {
    /// Destination artist ids already followed/favorited in this account.
    fn existing_artists(
        &self,
    ) -> impl std::future::Future<Output = Result<std::collections::HashSet<String>, String>> + Send;

    /// Look one source artist up on the destination service. `Ok(None)` means
    /// no match; the item then follows the threshold/skip mapping like an
    /// unmatched track. A found match carries the destination artist id, its
    /// confidence and the method that found it.
    fn match_artist(
        &self,
        artist: &MigrationSourceArtist,
    ) -> impl std::future::Future<Output = Result<Option<(String, f64, &'static str)>, String>> + Send;

    /// Follow one matched artist on the destination account — favorite artist
    /// (Qobuz, Tidal), followed artist (Spotify) or the service's nearest
    /// equivalent.
    fn write_artist(
        &self,
        dest_artist_id: &str,
    ) -> impl std::future::Future<Output = Result<(), String>> + Send;
}

impl ArtistTransferGateway for DestinationClients {
    async fn existing_artists(&self) -> Result<std::collections::HashSet<String>, String> {
        const PAGE_SIZE: i32 = 500;
        let mut ids = std::collections::HashSet::new();
        if let Some(ref client) = self.qobuz {
            let mut offset = 0;
            loop {
                let page = client
                    .get_favorite_artists(offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Qobuz favorite artists: {}", e))?;
                let fetched = page.artists.items.len();
                ids.extend(
                    page.artists
                        .items
                        .into_iter()
                        .filter_map(|artist| artist.id.map(|id| id.to_string())),
                );
                if fetched == 0 || ids.len() as i32 >= page.artists.total {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.tidal {
            let mut offset = 0;
            loop {
                let page = client
                    .get_favorite_artists_with_retry(offset, PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Tidal favorite artists: {}", e))?;
                let fetched = page.items.len();
                ids.extend(
                    page.items
                        .into_iter()
                        .filter_map(|item| item.item.id.map(|id| id.to_string())),
                );
                if !crate::services::tidal::should_continue_tidal_pagination(
                    fetched,
                    ids.len() as u64,
                    page.total as i64,
                ) {
                    break;
                }
                offset += fetched as i32;
            }
        } else if let Some(ref client) = self.spotify {
            let mut after = None;
            loop {
                let page = client
                    .get_followed_artists(after.as_deref(), PAGE_SIZE)
                    .await
                    .map_err(|e| format!("Failed to read Spotify followed artists: {}", e))?;
                let fetched = page.artists.items.len();
                ids.extend(page.artists.items.into_iter().map(|artist| artist.id));
                after = page.artists.cursors.and_then(|cursors| cursors.after);
                if fetched == 0 || after.is_none() {
                    break;
                }
            }
        }
        Ok(ids)
    }

    async fn match_artist(
        &self,
        artist: &MigrationSourceArtist,
    ) -> Result<Option<(String, f64, &'static str)>, String> {
        let query = artist.name.trim();
        if query.is_empty() {
            return Ok(None);
        }
        if let Some(ref client) = self.qobuz {
            let page = client.search_artists(query, REMOTE_SEARCH_LIMIT).await?;
            let candidates: Vec<RemoteArtistCandidate> = page
                .artists
                .items
                .into_iter()
                .filter_map(|candidate| {
                    Some(RemoteArtistCandidate {
                        id: candidate.id?.to_string(),
                        name: candidate.name.unwrap_or_default(),
                    })
                })
                .collect();
            Ok(pick_remote_artist_match(artist, &candidates))
        } else if let Some(ref client) = self.tidal {
            let items = client.search_artists(query, REMOTE_SEARCH_LIMIT).await?;
            let candidates: Vec<RemoteArtistCandidate> = items
                .into_iter()
                .map(|candidate| RemoteArtistCandidate {
                    id: candidate.id,
                    name: candidate.name,
                })
                .collect();
            Ok(pick_remote_artist_match(artist, &candidates))
        } else if let Some(ref client) = self.spotify {
            let items = client.search_artists(query, REMOTE_SEARCH_LIMIT).await?;
            let candidates: Vec<RemoteArtistCandidate> = items
                .into_iter()
                .map(|candidate| RemoteArtistCandidate {
                    id: candidate.id,
                    name: candidate.name,
                })
                .collect();
            Ok(pick_remote_artist_match(artist, &candidates))
        } else {
            Ok(None)
        }
    }

    async fn write_artist(&self, dest_artist_id: &str) -> Result<(), String> {
        if let Some(ref client) = self.qobuz {
            // Qobuz artist ids are numeric; the mirror stores them as text.
            let artist_id: i64 = dest_artist_id
                .parse()
                .map_err(|_| format!("Qobuz artist id '{dest_artist_id}' is not numeric"))?;
            client.add_favorite_artist(artist_id).await
        } else if let Some(ref client) = self.tidal {
            // Tidal artist ids are numeric too.
            let artist_id: i64 = dest_artist_id
                .parse()
                .map_err(|_| format!("Tidal artist id '{dest_artist_id}' is not numeric"))?;
            client.add_favorite_artist(artist_id).await
        } else if let Some(ref client) = self.spotify {
            client.follow_artist(dest_artist_id).await
        } else {
            Err(format!(
                "Destination client unavailable for {}; the artist could not be followed",
                format_destination_account_phrase(None, self.account_id)
            ))
        }
    }
}

/// Destination-service album ids the local mirror already knows, keyed by the
/// source album's external id (M01) — the album flow's analogue of
/// `prefetch_local_destination_matches` for tracks. The albums table is one
/// canonical row per album with a column per service, so a row holding both
/// the source and the destination id is a match made without any network
/// call. One side without an id column (service without a mirror) means
/// nothing can match and the map stays empty.
async fn prefetch_local_destination_album_matches(
    db: &sqlx::SqlitePool,
    source_service: &str,
    destination_service: &str,
    albums: &[MigrationSourceAlbum],
) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let (Some(source_column), Some(destination_column)) = (
        album_mirror_column(source_service),
        album_mirror_column(destination_service),
    ) else {
        return map;
    };
    for chunk in albums.chunks(400) {
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
            "SELECT al.{source_column}, al.{destination_column} FROM albums al
             WHERE al.{destination_column} IS NOT NULL AND al.{source_column} IN ("
        ));
        let mut sep = qb.separated(", ");
        for album in chunk {
            sep.push_bind(&album.external_id);
        }
        qb.push(")");
        match qb.build_query_as::<(String, String)>().fetch_all(db).await {
            Ok(rows) => {
                for (src_id, dest_id) in rows {
                    map.insert(src_id, dest_id);
                }
            }
            // A failed read leaves the map empty, so this chunk's albums are
            // matched without the mirror and land as honest no-matches: log
            // it instead of letting every album of the batch look unknown.
            Err(e) => {
                tracing::warn!(
                    "Failed to read the album mirror for {} -> {} ({} albums): {}; they are matched without it",
                    source_service,
                    destination_service,
                    chunk.len(),
                    e
                );
            }
        }
    }
    map
}

/// Destination-service artist ids the local mirror already knows, keyed by the
/// source artist's external id (M02) — the followed-artist analogue of
/// `prefetch_local_destination_album_matches`. The artists table is one
/// canonical row per artist with a column per service, so a row holding both
/// the source and the destination id is a match made without any network call.
/// One side without an id column (service without a mirror) means nothing can
/// match and the map stays empty.
async fn prefetch_local_destination_artist_matches(
    db: &sqlx::SqlitePool,
    source_service: &str,
    destination_service: &str,
    artists: &[MigrationSourceArtist],
) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let (Some(source_column), Some(destination_column)) = (
        artist_mirror_column(source_service),
        artist_mirror_column(destination_service),
    ) else {
        return map;
    };
    for chunk in artists.chunks(400) {
        let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(format!(
            "SELECT a.{source_column}, a.{destination_column} FROM artists a
             WHERE a.{destination_column} IS NOT NULL AND a.{source_column} IN ("
        ));
        let mut sep = qb.separated(", ");
        for artist in chunk {
            sep.push_bind(&artist.external_id);
        }
        qb.push(")");
        match qb.build_query_as::<(String, String)>().fetch_all(db).await {
            Ok(rows) => {
                for (src_id, dest_id) in rows {
                    map.insert(src_id, dest_id);
                }
            }
            // A failed read leaves the map empty, so this chunk's artists are
            // matched without the mirror and land as honest no-matches: log it
            // instead of letting every artist of the batch look unknown.
            Err(e) => {
                tracing::warn!(
                    "Failed to read the artist mirror for {} -> {} ({} artists): {}; they are matched without it",
                    source_service,
                    destination_service,
                    chunk.len(),
                    e
                );
            }
        }
    }
    map
}

/// Most recent match a user attached by hand to this source track on a
/// previous migration job toward the exact destination account. Legacy NULL
/// jobs only match a NULL destination; a concrete account must not inherit
/// an unscoped choice made by a different user.
#[cfg(any(test, feature = "test-helpers"))]
pub async fn find_manual_match(
    db: &sqlx::SqlitePool,
    source_track_id: &str,
    destination_service: &str,
    destination_account_id: Option<i64>,
) -> Result<Option<String>, String> {
    let row: Option<(String,)> = sqlx::query_as(
        r#"SELECT mi.destination_track_id
           FROM migration_items mi
           JOIN migration_jobs mj ON mj.id = mi.job_id
           WHERE mi.source_track_id = ?
             AND mi.match_method = 'manual'
             AND mi.destination_track_id IS NOT NULL
             AND mj.destination_service = ?
             AND mj.destination_account_id IS ?
           ORDER BY mi.id DESC
           LIMIT 1"#,
    )
    .bind(source_track_id)
    .bind(destination_service)
    .bind(destination_account_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to look up manual matches: {}", e))?;
    Ok(row.map(|(dest_track_id,)| dest_track_id))
}

/// Record one item's match outcome on its exact row (by id).
///
/// BD-7: matching by `job_id AND source_track_id` updated every row sharing
/// the external id in one blow and left no room for a per-item error message;
/// `error_message` is written here for failed items (and cleared otherwise).
pub async fn record_migration_item_result(
    db: &sqlx::SqlitePool,
    item_id: i64,
    status: &str,
    match_confidence: f64,
    match_method: &str,
    dest_track_id: Option<&str>,
    error_message: Option<&str>,
) -> Result<(), String> {
    let result = sqlx::query(
        r#"UPDATE migration_items
           SET status = ?, match_confidence = ?, match_method = ?,
               dest_track_id = ?, destination_track_id = ?,
               error_message = ?, processed_at = CURRENT_TIMESTAMP
           WHERE id = ?"#,
    )
    .bind(status)
    .bind(match_confidence)
    .bind(match_method)
    .bind(dest_track_id)
    .bind(dest_track_id)
    .bind(error_message)
    .bind(item_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to update migration item: {}", e))?;
    if result.rows_affected() != 1 {
        return Err(format!(
            "Migration item {} disappeared while recording result",
            item_id
        ));
    }
    Ok(())
}

/// M07a (#425): journals the destination object behind one terminal item
/// status — `transferred` was created by this job, `preexisting` was already
/// there — before the item row closes, so a resume of a still-open row repeats
/// it idempotently. A failed write leaves nothing to journal. Callers hold the
/// destination lock, so the row that wrote the object is the first observation
/// the journal keeps, never a sibling row that then saw it in the snapshot.
#[allow(clippy::too_many_arguments)]
async fn journal_item_outcome(
    db: &sqlx::SqlitePool,
    job_id: &str,
    item_id: i64,
    destination_service: &str,
    destination_account_id: Option<i64>,
    collection: JournalCollection,
    status: &str,
    destination_id: &str,
) -> Result<(), String> {
    let preexistence = match status {
        "transferred" => Preexistence::Created,
        "preexisting" => Preexistence::Preexisting,
        _ => return Ok(()),
    };
    record_journal_entry(
        db,
        &NewJournalEntry {
            job_id,
            item_id: Some(item_id),
            destination_service,
            destination_account_id,
            collection,
            container_id: None,
            destination_id,
            preexistence,
        },
    )
    .await
    .map(|_| ())
}

/// Running job counters shared by the collection phases (tracks, albums and
/// artists): the same three totals `migration_jobs` stores per job, folded by
/// every phase the job runs.
#[derive(Debug, Default)]
pub struct MigrationCounters {
    pub completed: i64,
    pub failed: i64,
    pub skipped: i64,
    /// M-16: parte de `completed` que ya estaba en el destino.
    pub preexisting: i64,
}

impl MigrationCounters {
    fn processed(&self) -> i64 {
        self.completed + self.failed + self.skipped
    }

    /// Folds one terminal item status into the job's running totals. Unknown
    /// statuses are a contract error, not a silent zero.
    fn record(&mut self, status: &str) -> Result<(), String> {
        match status {
            "transferred" => self.completed += 1,
            "preexisting" => {
                self.completed += 1;
                self.preexisting += 1;
            }
            "failed" => self.failed += 1,
            "skipped" => self.skipped += 1,
            other => return Err(format!("Unknown migration item status '{}'", other)),
        }
        Ok(())
    }
}

#[derive(Debug, sqlx::FromRow)]
struct DurableMigrationItem {
    status: String,
    match_confidence: Option<f64>,
    match_method: Option<String>,
    #[sqlx(rename = "destination_track_id")]
    destination_id: Option<String>,
}

async fn durable_migration_item(
    db: &sqlx::SqlitePool,
    item_id: i64,
) -> Result<Option<DurableMigrationItem>, String> {
    sqlx::query_as(
        "SELECT status, match_confidence, match_method, destination_track_id FROM migration_items WHERE id = ?",
    )
    .bind(item_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read migration item {}: {}", item_id, e))
}

/// Persist the exact destination identity before the remote write. A crash or
/// ambiguous timeout after this point resumes this id instead of rematching.
async fn record_migration_item_match(
    db: &sqlx::SqlitePool,
    item_id: i64,
    match_confidence: f64,
    match_method: &str,
    dest_track_id: &str,
) -> Result<(), String> {
    let result = sqlx::query(
        r#"UPDATE migration_items
           SET status = 'matched', match_confidence = ?, match_method = ?,
               dest_track_id = ?, destination_track_id = ?,
               error_message = NULL, processed_at = NULL
           WHERE id = ?"#,
    )
    .bind(match_confidence)
    .bind(match_method)
    .bind(dest_track_id)
    .bind(dest_track_id)
    .bind(item_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to persist migration item match: {}", e))?;
    if result.rows_affected() != 1 {
        return Err(format!(
            "Migration item {} disappeared before its destination write",
            item_id
        ));
    }
    Ok(())
}

async fn persist_migration_counters(
    db: &sqlx::SqlitePool,
    job_id: &str,
    counters: &MigrationCounters,
) -> Result<(), String> {
    let result = sqlx::query(
        "UPDATE migration_jobs SET completed_items = ?, failed_items = ?, skipped_items = ? WHERE id = ?",
    )
    .bind(counters.completed)
    .bind(counters.failed)
    .bind(counters.skipped)
    .bind(job_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to persist migration counters: {}", e))?;
    if result.rows_affected() != 1 {
        return Err(format!(
            "Migration job {} disappeared while persisting counters",
            job_id
        ));
    }
    Ok(())
}

fn migration_status_counters(rows: &[MigrationItem]) -> Result<MigrationCounters, String> {
    let mut counters = MigrationCounters::default();
    for row in rows {
        match row.status.as_str() {
            "transferred" => counters.completed += 1,
            "preexisting" => {
                counters.completed += 1;
                counters.preexisting += 1;
            }
            "failed" => counters.failed += 1,
            "skipped" => counters.skipped += 1,
            "pending" | "matched" => {}
            status => return Err(format!("Unknown migration item status '{}'", status)),
        }
    }
    Ok(counters)
}

/// Outcomes of one batch, as the progress event reports them (ADR-0016 #6):
/// created means written by this job now; preexisting was already in the
/// destination and counts as completed without a write.
#[derive(Debug, Default)]
struct BatchOutcomes {
    created: i64,
    preexisting: i64,
    failed: i64,
    skipped: i64,
}

impl BatchOutcomes {
    fn record(&mut self, status: &str) -> Result<(), String> {
        match status {
            "transferred" => self.created += 1,
            "preexisting" => self.preexisting += 1,
            "failed" => self.failed += 1,
            "skipped" => self.skipped += 1,
            other => return Err(format!("Unknown migration item status '{}'", other)),
        }
        Ok(())
    }
}

/// Cancellation signal of the job, read at every batch boundary. The current
/// batch always finishes; the untouched rows stay `pending` for a resume.
async fn migration_job_cancelled(db: &sqlx::SqlitePool, job_id: &str) -> Result<bool, String> {
    let job: (String,) = sqlx::query_as("SELECT status FROM migration_jobs WHERE id = ?")
        .bind(job_id)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to read migration job status: {}", e))?;
    Ok(job.0 == "cancelled")
}

/// One progress event per batch, never per item: the totals are the job's
/// running counters and `batch_*` is what this batch alone produced.
#[allow(clippy::too_many_arguments)]
fn batch_progress(
    started_at: std::time::Instant,
    job_id: &str,
    kind: &str,
    label: String,
    current_item: i64,
    total_items: i64,
    batch_index: usize,
    batch_total: usize,
    batch: &BatchOutcomes,
    counters: &MigrationCounters,
) -> MigrationProgress {
    let mut progress = build_migration_progress(
        started_at.elapsed().as_secs_f64(),
        job_id,
        current_item,
        total_items,
        label,
        format!(
            "Batch {} of {}: {} created, {} preexisting, {} failed, {} skipped",
            batch_index, batch_total, batch.created, batch.preexisting, batch.failed, batch.skipped
        ),
        "running",
        counters.completed,
        counters.failed,
        counters.skipped,
    );
    progress.current_kind = Some(kind.to_string());
    progress.batch_index = Some(batch_index as i64);
    progress.batch_total = Some(batch_total as i64);
    progress.batch_created = Some(batch.created);
    progress.batch_preexisting = Some(batch.preexisting);
    progress.batch_failed = Some(batch.failed);
    progress.batch_skipped = Some(batch.skipped);
    progress.preexisting_count = Some(counters.preexisting);
    progress
}

#[allow(clippy::too_many_arguments)]
fn emit_batch_progress<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    started_at: std::time::Instant,
    job_id: &str,
    kind: &str,
    label: String,
    current_item: i64,
    total_items: i64,
    batch_index: usize,
    batch_total: usize,
    batch: &BatchOutcomes,
    counters: &MigrationCounters,
) {
    let progress = batch_progress(
        started_at,
        job_id,
        kind,
        label,
        current_item,
        total_items,
        batch_index,
        batch_total,
        batch,
        counters,
    );
    let _ = app.emit("migration-progress", progress);
}

/// Shared state one track batch needs: the durable rows, the prefetched
/// matches, the destination membership snapshot and the per-batch
/// single-flight locks.
struct TrackBatchContext<'a, G: TrackTransferGateway> {
    db: &'a sqlx::SqlitePool,
    job_id: &'a str,
    destination_service: &'a str,
    destination_account_id: Option<i64>,
    gateway: &'a G,
    options: &'a MigrationOptions,
    isrc_map: &'a std::collections::HashMap<String, String>,
    manual_matches: &'a std::collections::HashMap<String, String>,
    /// M04: ítems que la revisión previa marcó como omitidos. Se evalúan
    /// antes que cualquier match; un `skip` no escribe en el destino.
    review_skips: &'a std::collections::HashSet<String>,
    local_matches: &'a std::collections::HashMap<String, String>,
    membership: &'a MembershipSnapshot,
    retry: &'a RetryPolicy,
    locks: &'a DestinationLocks,
}

/// Processes one durable track row: reuses a persisted match, otherwise
/// matches (manual, local mirror, gateway with 429/5xx backoff), checks the
/// destination snapshot and writes at most once. Returns the row's terminal
/// status, or `None` when another runner already closed it.
async fn process_track_item<G: TrackTransferGateway>(
    context: &TrackBatchContext<'_, G>,
    track: &MigrationSourceTrack,
    item_id: i64,
) -> Result<Option<&'static str>, String> {
    let durable = match durable_migration_item(context.db, item_id).await? {
        Some(item) if item.status == "pending" || item.status == "matched" => item,
        Some(_) => return Ok(None),
        None => return Err(format!("Migration track item {} disappeared", item_id)),
    };
    let persisted_destination = durable.destination_id;
    let persisted_confidence = durable.match_confidence;
    let persisted_method = durable.match_method;

    if context.review_skips.contains(&track.external_id) {
        record_migration_item_result(
            context.db,
            item_id,
            "skipped",
            0.0,
            "manual",
            None,
            Some("Skipped during migration review"),
        )
        .await?;
        return Ok(Some("skipped"));
    }

    let manual_dest_id = context.manual_matches.get(&track.external_id).cloned();
    let local_dest_id = context.local_matches.get(&track.external_id).cloned();
    let (match_confidence, match_method, dest_track_id, mut match_error): (
        f64,
        String,
        Option<String>,
        Option<String>,
    ) = if let Some(dest_id) = persisted_destination {
        (
            persisted_confidence.unwrap_or(1.0),
            persisted_method.unwrap_or_else(|| "matched".to_string()),
            Some(dest_id),
            None,
        )
    } else if let Some(dest_id) = manual_dest_id {
        (1.0, "manual".to_string(), Some(dest_id), None)
    } else if let Some(dest_id) = local_dest_id {
        (1.0, "isrc".to_string(), Some(dest_id), None)
    } else {
        let (confidence, method, destination, error) = retry_track_match(context.retry, || {
            context.gateway.match_track(
                context.isrc_map.get(&track.external_id).map(String::as_str),
                &track.title,
                &track.artist,
            )
        })
        .await;
        (confidence, method.to_string(), destination, error)
    };

    if match_confidence >= context.options.match_threshold {
        if let Some(dest_id) = dest_track_id.as_deref() {
            record_migration_item_match(
                context.db,
                item_id,
                match_confidence,
                &match_method,
                dest_id,
            )
            .await?;
        }
    }

    let status = if match_confidence < context.options.match_threshold {
        if context.options.skip_unmatched {
            "skipped"
        } else {
            "failed"
        }
    } else if let Some(dest_id) = dest_track_id.as_deref() {
        // Single-flight per destination id: the same track can appear in two
        // selected playlists, and the check-then-write is one operation for
        // both rows. Distinct ids still run concurrently up to the ceiling.
        let destination_lock = context.locks.lock_for(dest_id);
        let _destination_guard = destination_lock.lock().await;
        ensure_membership(context.membership, || {
            retry_gateway(context.retry, || context.gateway.existing_tracks())
        })
        .await?;
        let status = if membership_contains(context.membership, dest_id).await {
            "preexisting"
        } else {
            match retry_gateway(context.retry, || context.gateway.write_track(dest_id)).await {
                Ok(()) => {
                    membership_insert(context.membership, dest_id).await;
                    "transferred"
                }
                Err(error) => {
                    tracing::warn!("Failed to add to favorites: {}", error);
                    match_error = Some(format!("Failed to add to favorites: {}", error));
                    "failed"
                }
            }
        };
        journal_item_outcome(
            context.db,
            context.job_id,
            item_id,
            context.destination_service,
            context.destination_account_id,
            JournalCollection::Tracks,
            status,
            dest_id,
        )
        .await?;
        status
    } else {
        "failed"
    };

    // Lo que un rechazo de cuenta dejó sin hacer queda pendiente, no fallido.
    if matches!(status, "failed" | "skipped")
        && crate::services::session_verdict::destination_unusable(
            context.db,
            context.destination_service,
            context.destination_account_id,
        )
        .await
    {
        return Ok(None);
    }

    let error_message = if status == "failed" {
        Some(match match_error {
            Some(error) => format!(
                "Transfer failed on {}: {}",
                format_destination_account_phrase(
                    Some(context.destination_service),
                    context.destination_account_id
                ),
                error
            ),
            None => format!(
                "No match found on {}",
                format_destination_account_phrase(
                    Some(context.destination_service),
                    context.destination_account_id
                )
            ),
        })
    } else {
        None
    };
    record_migration_item_result(
        context.db,
        item_id,
        status,
        match_confidence,
        &match_method,
        dest_track_id.as_deref(),
        error_message.as_deref(),
    )
    .await?;
    Ok(Some(status))
}

/// Run the track-favorite collection over durable item rows (M05).
///
/// The source slice is also the resume input: rows already terminal are left
/// untouched, while `pending`/`matched` rows are matched, checked against the
/// destination membership snapshot and written at most once by this runner.
///
/// M06: the work runs in batches with the destination's concurrency ceiling,
/// backoff for 429/5xx, one progress event per batch and cancellation only at a
/// batch boundary; see [`run_track_collection_with_policy`].
pub async fn run_track_collection<G: TrackTransferGateway, R: tauri::Runtime>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job_id: &str,
    destination_service: &str,
    destination_account_id: Option<i64>,
    tracks: &[MigrationSourceTrack],
    gateway: &G,
    options: &MigrationOptions,
    counters: &mut MigrationCounters,
    base_index: i64,
    total_items: i64,
    started_at: std::time::Instant,
) -> Result<bool, String> {
    let policy = BatchPolicy::for_destination(destination_service);
    run_track_collection_with_policy(
        db,
        app,
        job_id,
        destination_service,
        destination_account_id,
        tracks,
        gateway,
        options,
        counters,
        base_index,
        total_items,
        started_at,
        &policy,
    )
    .await
}

/// Shared execution context for the internal collection runners so callers with
/// pre-resolved durable row IDs can skip the redundant startup upsert pass.
struct CollectionRunContext<'a, R: tauri::Runtime> {
    db: &'a sqlx::SqlitePool,
    app: &'a tauri::AppHandle<R>,
    job_id: &'a str,
    destination_service: &'a str,
    destination_account_id: Option<i64>,
    options: &'a MigrationOptions,
    base_index: i64,
    total_items: i64,
    started_at: std::time::Instant,
    policy: &'a BatchPolicy,
}

/// Batch runner behind [`run_track_collection`]; the policy is explicit so a
/// fake-gateway test can shrink the batches and the backoff.
#[allow(clippy::too_many_arguments)]
pub async fn run_track_collection_with_policy<G: TrackTransferGateway, R: tauri::Runtime>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job_id: &str,
    destination_service: &str,
    destination_account_id: Option<i64>,
    tracks: &[MigrationSourceTrack],
    gateway: &G,
    options: &MigrationOptions,
    counters: &mut MigrationCounters,
    base_index: i64,
    total_items: i64,
    started_at: std::time::Instant,
    policy: &BatchPolicy,
) -> Result<bool, String> {
    let run_ctx = CollectionRunContext {
        db,
        app,
        job_id,
        destination_service,
        destination_account_id,
        options,
        base_index,
        total_items,
        started_at,
        policy,
    };
    run_track_collection_inner(&run_ctx, tracks, None, gateway, counters).await
}

async fn run_track_collection_inner<G: TrackTransferGateway, R: tauri::Runtime>(
    run_ctx: &CollectionRunContext<'_, R>,
    tracks: &[MigrationSourceTrack],
    preinserted_item_ids: Option<&[i64]>,
    gateway: &G,
    counters: &mut MigrationCounters,
) -> Result<bool, String> {
    let db = run_ctx.db;
    let app = run_ctx.app;
    let job_id = run_ctx.job_id;
    let destination_service = run_ctx.destination_service;
    let destination_account_id = run_ctx.destination_account_id;
    let options = run_ctx.options;
    let base_index = run_ctx.base_index;
    let total_items = run_ctx.total_items;
    let started_at = run_ctx.started_at;
    let policy = run_ctx.policy;

    let item_ids: std::borrow::Cow<'_, [i64]> = match preinserted_item_ids {
        Some(ids) if ids.len() == tracks.len() => std::borrow::Cow::Borrowed(ids),
        Some(ids) => {
            return Err(format!(
                "Preinserted track item IDs count ({}) does not match tracks count ({})",
                ids.len(),
                tracks.len()
            ));
        }
        None => {
            let mut resolved_ids: Vec<i64> = Vec::with_capacity(tracks.len());
            let mut tx = db
                .begin()
                .await
                .map_err(|e| format!("Failed to begin track item transaction: {}", e))?;
            for track in tracks {
                let item_id = sqlx::query_scalar(
                    r#"INSERT INTO migration_items (job_id, kind, source_track_id, source_track_title,
                                                  source_track_artist, source_track_album,
                                                  source_playlist_id, source_playlist_name, status)
                       SELECT ?, 'track', ?, ?, ?, ?, ?, ?, 'pending'
                       WHERE NOT EXISTS (
                           SELECT 1 FROM migration_items
                           WHERE job_id = ? AND kind = 'track' AND source_track_id = ?
                             AND source_playlist_id IS ?
                       )
                       RETURNING id"#,
                )
                .bind(job_id)
                .bind(&track.external_id)
                .bind(&track.title)
                .bind(&track.artist)
                .bind(&track.album)
                .bind(&track.playlist_id)
                .bind(&track.playlist_name)
                .bind(job_id)
                .bind(&track.external_id)
                .bind(&track.playlist_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| format!("Failed to insert migration track item: {}", e))?;
                let item_id = match item_id {
                    Some(item_id) => item_id,
                    None => sqlx::query_scalar(
                        "SELECT id FROM migration_items WHERE job_id = ? AND kind = 'track' AND source_track_id = ? AND source_playlist_id IS ? ORDER BY id LIMIT 1",
                    )
                    .bind(job_id)
                    .bind(&track.external_id)
                    .bind(&track.playlist_id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|e| format!("Failed to resolve migration track item: {}", e))?,
                };
                resolved_ids.push(item_id);
            }
            tx.commit()
                .await
                .map_err(|e| format!("Failed to commit migration track items: {}", e))?;
            std::borrow::Cow::Owned(resolved_ids)
        }
    };

    let isrc_map = prefetch_isrc_map(db, tracks).await;
    let local_dest_matches =
        prefetch_local_destination_matches(db, destination_service, tracks).await;
    let mut manual_matches =
        prefetch_manual_matches(db, destination_service, destination_account_id).await;
    // M04: the pre-start review decisions apply to this exact job scope and
    // win over manual matches attached to older jobs. The skip set is checked
    // before matching so an omitted item is never written.
    let (review_matches, review_skips) = split_decisions(decisions_for_job(db, job_id).await?);
    manual_matches.extend(review_matches);
    // One membership snapshot per phase: loaded on the first match that may
    // write and extended after each successful one (M05's no-duplicate rule).
    let membership: MembershipSnapshot = tokio::sync::Mutex::new(None);

    let batch_total = policy.total_batches(tracks.len());
    let mut cancelled = false;
    for (batch_position, range) in policy.batches(tracks.len()).enumerate() {
        if crate::services::session_verdict::destination_unusable(
            db,
            destination_service,
            destination_account_id,
        )
        .await
        {
            break;
        }
        // M06: cancellation is observed at the batch boundary. The batch that
        // already started runs to completion; everything after stays `pending`
        // and is resumable.
        if migration_job_cancelled(db, job_id).await? {
            cancelled = true;
            break;
        }
        let locks = DestinationLocks::new();
        let context = TrackBatchContext {
            db,
            job_id,
            destination_service,
            destination_account_id,
            gateway,
            options,
            isrc_map: &isrc_map,
            manual_matches: &manual_matches,
            review_skips: &review_skips,
            local_matches: &local_dest_matches,
            membership: &membership,
            retry: &policy.retry,
            locks: &locks,
        };
        let batch_items = range
            .clone()
            .map(|index| {
                let track = &tracks[index];
                let item_id = item_ids[index];
                let context = &context;
                async move { process_track_item(context, track, item_id).await }
            })
            .collect::<Vec<_>>();
        let outcomes = collect_batch(batch_items, policy.effective_concurrency()).await?;

        let mut batch = BatchOutcomes::default();
        for status in outcomes.into_iter().flatten() {
            counters.record(status)?;
            batch.record(status)?;
        }
        persist_migration_counters(db, job_id, counters).await?;
        let label = range
            .clone()
            .next_back()
            .map(|index| {
                let track = &tracks[index];
                format!("{} - {}", track.artist, track.title)
            })
            .unwrap_or_default();
        emit_batch_progress(
            app,
            started_at,
            job_id,
            "track",
            label,
            base_index + range.end as i64,
            total_items,
            batch_position + 1,
            batch_total,
            &batch,
            counters,
        );
    }
    Ok(cancelled)
}

/// Shared state one album batch needs, same shape as [`TrackBatchContext`].
struct AlbumBatchContext<'a, G: AlbumTransferGateway> {
    db: &'a sqlx::SqlitePool,
    job_id: &'a str,
    destination_service: &'a str,
    destination_account_id: Option<i64>,
    gateway: &'a G,
    options: &'a MigrationOptions,
    mirror_matches: &'a std::collections::HashMap<String, String>,
    membership: &'a MembershipSnapshot,
    retry: &'a RetryPolicy,
    locks: &'a DestinationLocks,
}

/// Processes one durable album row: mirror match first (no network), then the
/// gateway's own search with 429/5xx backoff; the threshold gates the write.
async fn process_album_item<G: AlbumTransferGateway>(
    context: &AlbumBatchContext<'_, G>,
    album: &MigrationSourceAlbum,
    item_id: i64,
) -> Result<Option<&'static str>, String> {
    let durable = match durable_migration_item(context.db, item_id).await? {
        Some(item) if item.status == "pending" || item.status == "matched" => item,
        Some(_) => return Ok(None),
        None => return Err(format!("Migration album item {} disappeared", item_id)),
    };
    let persisted_destination = durable.destination_id;
    let persisted_confidence = durable.match_confidence;
    let persisted_method = durable.match_method;

    let (match_confidence, match_method, dest_album_id, mut match_error): (
        f64,
        String,
        Option<String>,
        Option<String>,
    ) = if let Some(dest_id) = persisted_destination {
        (
            persisted_confidence.unwrap_or(1.0),
            persisted_method.unwrap_or_else(|| "matched".to_string()),
            Some(dest_id),
            None,
        )
    } else if let Some(dest_id) = context.mirror_matches.get(&album.external_id) {
        (1.0, "mirror".to_string(), Some(dest_id.clone()), None)
    } else {
        match retry_gateway(context.retry, || context.gateway.match_album(album)).await {
            Ok(Some((dest_id, confidence, method))) => {
                (confidence, method.to_string(), Some(dest_id), None)
            }
            Ok(None) => (0.0, "none".to_string(), None, None),
            Err(error) => (0.0, "none".to_string(), None, Some(error)),
        }
    };

    if match_confidence >= context.options.match_threshold {
        if let Some(dest_id) = dest_album_id.as_deref() {
            record_migration_item_match(
                context.db,
                item_id,
                match_confidence,
                &match_method,
                dest_id,
            )
            .await?;
        }
    }

    let status = if match_confidence < context.options.match_threshold {
        // A search that failed operationally is retryable, not "no match":
        // `skip_unmatched` only applies to a clean Ok(None)/low-confidence
        // result, so the error is kept and `retry_failed_items` can retry it.
        if match_error.is_none() && context.options.skip_unmatched {
            "skipped"
        } else {
            "failed"
        }
    } else if let Some(dest_id) = dest_album_id.as_deref() {
        let destination_lock = context.locks.lock_for(dest_id);
        let _destination_guard = destination_lock.lock().await;
        ensure_membership(context.membership, || {
            retry_gateway(context.retry, || context.gateway.existing_albums())
        })
        .await?;
        let status = if membership_contains(context.membership, dest_id).await {
            "preexisting"
        } else {
            match retry_gateway(context.retry, || context.gateway.write_album(dest_id)).await {
                Ok(()) => {
                    membership_insert(context.membership, dest_id).await;
                    "transferred"
                }
                Err(error) => {
                    tracing::warn!("Failed to add album to favorites: {}", error);
                    match_error = Some(format!("Failed to add album to favorites: {}", error));
                    "failed"
                }
            }
        };
        journal_item_outcome(
            context.db,
            context.job_id,
            item_id,
            context.destination_service,
            context.destination_account_id,
            JournalCollection::Albums,
            status,
            dest_id,
        )
        .await?;
        status
    } else {
        "failed"
    };

    // Lo que un rechazo de cuenta dejó sin hacer queda pendiente, no fallido.
    if matches!(status, "failed" | "skipped")
        && crate::services::session_verdict::destination_unusable(
            context.db,
            context.destination_service,
            context.destination_account_id,
        )
        .await
    {
        return Ok(None);
    }

    let error_message = if status == "failed" {
        Some(match match_error {
            Some(error) => format!(
                "Album transfer failed on {}: {}",
                format_destination_account_phrase(
                    Some(context.destination_service),
                    context.destination_account_id
                ),
                error
            ),
            None => format!(
                "No album match found on {}",
                format_destination_account_phrase(
                    Some(context.destination_service),
                    context.destination_account_id
                )
            ),
        })
    } else {
        None
    };
    record_migration_item_result(
        context.db,
        item_id,
        status,
        match_confidence,
        &match_method,
        dest_album_id.as_deref(),
        error_message.as_deref(),
    )
    .await?;
    Ok(Some(status))
}

/// Run the album collection of a migration job (M01): insert one item per
/// source album (kind = 'album'), match it — the destination-side mirror
/// first, then the gateway's own search — and write the matched album through
/// the gateway, with the same statuses, threshold/skip mapping, per-item
/// result rows and progress events the track flow uses. The counters are the
/// caller's running totals, so one job's phases add up on the same numbers;
/// `base_index` is the item count already processed by earlier phases, and
/// the returned flag says whether the user cancelled mid-phase (the caller
/// must then close the job as cancelled, never completed).
///
/// M06: batches, provider ceiling, backoff and batch-boundary cancellation,
/// same contract as [`run_album_collection_with_policy`].
pub async fn run_album_collection<G: AlbumTransferGateway, R: tauri::Runtime>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job_id: &str,
    source_service: &str,
    destination_service: &str,
    destination_account_id: Option<i64>,
    albums: &[MigrationSourceAlbum],
    gateway: &G,
    options: &MigrationOptions,
    counters: &mut MigrationCounters,
    base_index: i64,
    total_items: i64,
    started_at: std::time::Instant,
) -> Result<bool, String> {
    let policy = BatchPolicy::for_destination(destination_service);
    run_album_collection_with_policy(
        db,
        app,
        job_id,
        source_service,
        destination_service,
        destination_account_id,
        albums,
        gateway,
        options,
        counters,
        base_index,
        total_items,
        started_at,
        &policy,
    )
    .await
}

/// Batch runner behind [`run_album_collection`]; the policy is explicit so a
/// fake-gateway test can shrink the batches and the backoff.
#[allow(clippy::too_many_arguments)]
pub async fn run_album_collection_with_policy<G: AlbumTransferGateway, R: tauri::Runtime>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job_id: &str,
    source_service: &str,
    destination_service: &str,
    destination_account_id: Option<i64>,
    albums: &[MigrationSourceAlbum],
    gateway: &G,
    options: &MigrationOptions,
    counters: &mut MigrationCounters,
    base_index: i64,
    total_items: i64,
    started_at: std::time::Instant,
    policy: &BatchPolicy,
) -> Result<bool, String> {
    let run_ctx = CollectionRunContext {
        db,
        app,
        job_id,
        destination_service,
        destination_account_id,
        options,
        base_index,
        total_items,
        started_at,
        policy,
    };
    run_album_collection_inner(&run_ctx, source_service, albums, None, gateway, counters).await
}

async fn run_album_collection_inner<G: AlbumTransferGateway, R: tauri::Runtime>(
    run_ctx: &CollectionRunContext<'_, R>,
    source_service: &str,
    albums: &[MigrationSourceAlbum],
    preinserted_item_ids: Option<&[i64]>,
    gateway: &G,
    counters: &mut MigrationCounters,
) -> Result<bool, String> {
    let db = run_ctx.db;
    let app = run_ctx.app;
    let job_id = run_ctx.job_id;
    let destination_service = run_ctx.destination_service;
    let destination_account_id = run_ctx.destination_account_id;
    let options = run_ctx.options;
    let base_index = run_ctx.base_index;
    let total_items = run_ctx.total_items;
    let started_at = run_ctx.started_at;
    let policy = run_ctx.policy;

    // Pending items first, one row per album, same transaction shape as the
    // track phase: the rows are what cancellation and progress address, and
    // `kind` is what makes them album items (0113).
    let item_ids: std::borrow::Cow<'_, [i64]> = match preinserted_item_ids {
        Some(ids) if ids.len() == albums.len() => std::borrow::Cow::Borrowed(ids),
        Some(ids) => {
            return Err(format!(
                "Preinserted album item IDs count ({}) does not match albums count ({})",
                ids.len(),
                albums.len()
            ));
        }
        None => {
            let mut resolved_ids: Vec<i64> = Vec::with_capacity(albums.len());
            let mut tx = db
                .begin()
                .await
                .map_err(|e| format!("Failed to begin album item transaction: {}", e))?;
            for album in albums {
                let item_id = sqlx::query_scalar(
                    r#"INSERT INTO migration_items (job_id, kind, source_track_id, source_track_title,
                                                  source_track_artist, status)
                       SELECT ?, 'album', ?, ?, ?, 'pending'
                       WHERE NOT EXISTS (
                           SELECT 1 FROM migration_items
                           WHERE job_id = ? AND kind = 'album' AND source_track_id = ?
                             AND source_playlist_id IS NULL
                       )
                       RETURNING id"#,
                )
                .bind(job_id)
                .bind(&album.external_id)
                .bind(&album.title)
                .bind(&album.artist)
                .bind(job_id)
                .bind(&album.external_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| format!("Failed to insert migration album item: {}", e))?;
                let item_id = match item_id {
                    Some(item_id) => item_id,
                    None => sqlx::query_scalar(
                        "SELECT id FROM migration_items WHERE job_id = ? AND kind = 'album' AND source_track_id = ? AND source_playlist_id IS NULL ORDER BY id LIMIT 1",
                    )
                    .bind(job_id)
                    .bind(&album.external_id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|e| format!("Failed to resolve migration album item: {}", e))?,
                };
                resolved_ids.push(item_id);
            }
            tx.commit()
                .await
                .map_err(|e| format!("Failed to commit migration album items: {}", e))?;
            std::borrow::Cow::Owned(resolved_ids)
        }
    };

    // Albums the destination side already has in the local mirror: matched
    // without any network call, before the gateway's own pass.
    let mirror_matches =
        prefetch_local_destination_album_matches(db, source_service, destination_service, albums)
            .await;
    // One membership snapshot per phase: loaded on the first match that may
    // write and extended after each successful one (M05's no-duplicate rule).
    let membership: MembershipSnapshot = tokio::sync::Mutex::new(None);

    let batch_total = policy.total_batches(albums.len());
    let mut cancelled = false;
    for (batch_position, range) in policy.batches(albums.len()).enumerate() {
        if crate::services::session_verdict::destination_unusable(
            db,
            destination_service,
            destination_account_id,
        )
        .await
        {
            break;
        }
        // M06: cancellation is observed at the batch boundary. The batch that
        // already started runs to completion; everything after stays `pending`
        // and is resumable.
        if migration_job_cancelled(db, job_id).await? {
            cancelled = true;
            break;
        }
        let locks = DestinationLocks::new();
        let context = AlbumBatchContext {
            db,
            job_id,
            destination_service,
            destination_account_id,
            gateway,
            options,
            mirror_matches: &mirror_matches,
            membership: &membership,
            retry: &policy.retry,
            locks: &locks,
        };
        let batch_items = range
            .clone()
            .map(|index| {
                let album = &albums[index];
                let item_id = item_ids[index];
                let context = &context;
                async move { process_album_item(context, album, item_id).await }
            })
            .collect::<Vec<_>>();
        let outcomes = collect_batch(batch_items, policy.effective_concurrency()).await?;

        let mut batch = BatchOutcomes::default();
        for status in outcomes.into_iter().flatten() {
            counters.record(status)?;
            batch.record(status)?;
        }
        persist_migration_counters(db, job_id, counters).await?;
        let label = range
            .clone()
            .next_back()
            .map(|index| {
                let album = &albums[index];
                format!("{} - {}", album.artist, album.title)
            })
            .unwrap_or_default();
        emit_batch_progress(
            app,
            started_at,
            job_id,
            "album",
            label,
            base_index + range.end as i64,
            total_items,
            batch_position + 1,
            batch_total,
            &batch,
            counters,
        );
    }
    Ok(cancelled)
}

/// Shared state one artist batch needs, same shape as [`AlbumBatchContext`].
struct ArtistBatchContext<'a, G: ArtistTransferGateway> {
    db: &'a sqlx::SqlitePool,
    job_id: &'a str,
    destination_service: &'a str,
    destination_account_id: Option<i64>,
    gateway: &'a G,
    options: &'a MigrationOptions,
    mirror_matches: &'a std::collections::HashMap<String, String>,
    membership: &'a MembershipSnapshot,
    retry: &'a RetryPolicy,
    locks: &'a DestinationLocks,
}

/// Processes one durable artist row: mirror match first (no network), then the
/// gateway's own search with 429/5xx backoff; the threshold gates the follow.
async fn process_artist_item<G: ArtistTransferGateway>(
    context: &ArtistBatchContext<'_, G>,
    artist: &MigrationSourceArtist,
    item_id: i64,
) -> Result<Option<&'static str>, String> {
    let durable = match durable_migration_item(context.db, item_id).await? {
        Some(item) if item.status == "pending" || item.status == "matched" => item,
        Some(_) => return Ok(None),
        None => return Err(format!("Migration artist item {} disappeared", item_id)),
    };
    let persisted_destination = durable.destination_id;
    let persisted_confidence = durable.match_confidence;
    let persisted_method = durable.match_method;

    let (match_confidence, match_method, dest_artist_id, mut match_error): (
        f64,
        String,
        Option<String>,
        Option<String>,
    ) = if let Some(dest_id) = persisted_destination {
        (
            persisted_confidence.unwrap_or(1.0),
            persisted_method.unwrap_or_else(|| "matched".to_string()),
            Some(dest_id),
            None,
        )
    } else if let Some(dest_id) = context.mirror_matches.get(&artist.external_id) {
        (1.0, "mirror".to_string(), Some(dest_id.clone()), None)
    } else {
        match retry_gateway(context.retry, || context.gateway.match_artist(artist)).await {
            Ok(Some((dest_id, confidence, method))) => {
                (confidence, method.to_string(), Some(dest_id), None)
            }
            Ok(None) => (0.0, "none".to_string(), None, None),
            Err(error) => (0.0, "none".to_string(), None, Some(error)),
        }
    };

    if match_confidence >= context.options.match_threshold {
        if let Some(dest_id) = dest_artist_id.as_deref() {
            record_migration_item_match(
                context.db,
                item_id,
                match_confidence,
                &match_method,
                dest_id,
            )
            .await?;
        }
    }

    let status = if match_confidence < context.options.match_threshold {
        // Mismo criterio que en álbumes: un fallo de búsqueda se registra como
        // `failed` con su error para que sea reintentable.
        if match_error.is_none() && context.options.skip_unmatched {
            "skipped"
        } else {
            "failed"
        }
    } else if let Some(dest_id) = dest_artist_id.as_deref() {
        let destination_lock = context.locks.lock_for(dest_id);
        let _destination_guard = destination_lock.lock().await;
        ensure_membership(context.membership, || {
            retry_gateway(context.retry, || context.gateway.existing_artists())
        })
        .await?;
        let status = if membership_contains(context.membership, dest_id).await {
            "preexisting"
        } else {
            match retry_gateway(context.retry, || context.gateway.write_artist(dest_id)).await {
                Ok(()) => {
                    membership_insert(context.membership, dest_id).await;
                    "transferred"
                }
                Err(error) => {
                    tracing::warn!("Failed to follow artist: {}", error);
                    match_error = Some(format!("Failed to follow artist: {}", error));
                    "failed"
                }
            }
        };
        journal_item_outcome(
            context.db,
            context.job_id,
            item_id,
            context.destination_service,
            context.destination_account_id,
            JournalCollection::Artists,
            status,
            dest_id,
        )
        .await?;
        status
    } else {
        "failed"
    };

    // Lo que un rechazo de cuenta dejó sin hacer queda pendiente, no fallido.
    if matches!(status, "failed" | "skipped")
        && crate::services::session_verdict::destination_unusable(
            context.db,
            context.destination_service,
            context.destination_account_id,
        )
        .await
    {
        return Ok(None);
    }

    let error_message = if status == "failed" {
        Some(match match_error {
            Some(error) => format!(
                "Artist transfer failed on {}: {}",
                format_destination_account_phrase(
                    Some(context.destination_service),
                    context.destination_account_id
                ),
                error
            ),
            None => format!(
                "No artist match found on {}",
                format_destination_account_phrase(
                    Some(context.destination_service),
                    context.destination_account_id
                )
            ),
        })
    } else {
        None
    };
    record_migration_item_result(
        context.db,
        item_id,
        status,
        match_confidence,
        &match_method,
        dest_artist_id.as_deref(),
        error_message.as_deref(),
    )
    .await?;
    Ok(Some(status))
}

/// Run the followed-artist collection of a migration job (M02): insert one
/// item per source artist (kind = 'artist'), match it — the destination-side
/// mirror first, then the gateway's own search — and follow the matched artist
/// through the gateway, with the same statuses, threshold/skip mapping,
/// per-item result rows and progress events the other collection flows use.
/// The counters are the caller's running totals, so one job's phases add up on
/// the same numbers; `base_index` is the item count already processed by
/// earlier phases, and the returned flag says whether the user cancelled
/// mid-phase (the caller must then close the job as cancelled, never
/// completed).
///
/// M06: batches, provider ceiling, backoff and batch-boundary cancellation,
/// same contract as [`run_artist_collection_with_policy`].
pub async fn run_artist_collection<G: ArtistTransferGateway, R: tauri::Runtime>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job_id: &str,
    source_service: &str,
    destination_service: &str,
    destination_account_id: Option<i64>,
    artists: &[MigrationSourceArtist],
    gateway: &G,
    options: &MigrationOptions,
    counters: &mut MigrationCounters,
    base_index: i64,
    total_items: i64,
    started_at: std::time::Instant,
) -> Result<bool, String> {
    let policy = BatchPolicy::for_destination(destination_service);
    run_artist_collection_with_policy(
        db,
        app,
        job_id,
        source_service,
        destination_service,
        destination_account_id,
        artists,
        gateway,
        options,
        counters,
        base_index,
        total_items,
        started_at,
        &policy,
    )
    .await
}

/// Batch runner behind [`run_artist_collection`]; the policy is explicit so a
/// fake-gateway test can shrink the batches and the backoff.
#[allow(clippy::too_many_arguments)]
pub async fn run_artist_collection_with_policy<G: ArtistTransferGateway, R: tauri::Runtime>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job_id: &str,
    source_service: &str,
    destination_service: &str,
    destination_account_id: Option<i64>,
    artists: &[MigrationSourceArtist],
    gateway: &G,
    options: &MigrationOptions,
    counters: &mut MigrationCounters,
    base_index: i64,
    total_items: i64,
    started_at: std::time::Instant,
    policy: &BatchPolicy,
) -> Result<bool, String> {
    let run_ctx = CollectionRunContext {
        db,
        app,
        job_id,
        destination_service,
        destination_account_id,
        options,
        base_index,
        total_items,
        started_at,
        policy,
    };
    run_artist_collection_inner(&run_ctx, source_service, artists, None, gateway, counters).await
}

async fn run_artist_collection_inner<G: ArtistTransferGateway, R: tauri::Runtime>(
    run_ctx: &CollectionRunContext<'_, R>,
    source_service: &str,
    artists: &[MigrationSourceArtist],
    preinserted_item_ids: Option<&[i64]>,
    gateway: &G,
    counters: &mut MigrationCounters,
) -> Result<bool, String> {
    let db = run_ctx.db;
    let app = run_ctx.app;
    let job_id = run_ctx.job_id;
    let destination_service = run_ctx.destination_service;
    let destination_account_id = run_ctx.destination_account_id;
    let options = run_ctx.options;
    let base_index = run_ctx.base_index;
    let total_items = run_ctx.total_items;
    let started_at = run_ctx.started_at;
    let policy = run_ctx.policy;

    // Pending items first, one row per artist, same transaction shape as the
    // other collection phases: the rows are what cancellation and progress
    // address, and `kind` is what makes them artist items (0113).
    let item_ids: std::borrow::Cow<'_, [i64]> = match preinserted_item_ids {
        Some(ids) if ids.len() == artists.len() => std::borrow::Cow::Borrowed(ids),
        Some(ids) => {
            return Err(format!(
                "Preinserted artist item IDs count ({}) does not match artists count ({})",
                ids.len(),
                artists.len()
            ));
        }
        None => {
            let mut resolved_ids: Vec<i64> = Vec::with_capacity(artists.len());
            let mut tx = db
                .begin()
                .await
                .map_err(|e| format!("Failed to begin artist item transaction: {}", e))?;
            for artist in artists {
                let item_id = sqlx::query_scalar(
                    r#"INSERT INTO migration_items (job_id, kind, source_track_id, source_track_title,
                                                  source_track_artist, status)
                       SELECT ?, 'artist', ?, ?, ?, 'pending'
                       WHERE NOT EXISTS (
                           SELECT 1 FROM migration_items
                           WHERE job_id = ? AND kind = 'artist' AND source_track_id = ?
                             AND source_playlist_id IS NULL
                       )
                       RETURNING id"#,
                )
                .bind(job_id)
                .bind(&artist.external_id)
                .bind(&artist.name)
                .bind(&artist.name)
                .bind(job_id)
                .bind(&artist.external_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| format!("Failed to insert migration artist item: {}", e))?;
                let item_id = match item_id {
                    Some(item_id) => item_id,
                    None => sqlx::query_scalar(
                        "SELECT id FROM migration_items WHERE job_id = ? AND kind = 'artist' AND source_track_id = ? AND source_playlist_id IS NULL ORDER BY id LIMIT 1",
                    )
                    .bind(job_id)
                    .bind(&artist.external_id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|e| format!("Failed to resolve migration artist item: {}", e))?,
                };
                resolved_ids.push(item_id);
            }
            tx.commit()
                .await
                .map_err(|e| format!("Failed to commit migration artist items: {}", e))?;
            std::borrow::Cow::Owned(resolved_ids)
        }
    };

    // Artists the destination side already has in the local mirror: matched
    // without any network call, before the gateway's own pass.
    let mirror_matches =
        prefetch_local_destination_artist_matches(db, source_service, destination_service, artists)
            .await;
    // One membership snapshot per phase: loaded on the first match that may
    // write and extended after each successful one (M05's no-duplicate rule).
    let membership: MembershipSnapshot = tokio::sync::Mutex::new(None);

    let batch_total = policy.total_batches(artists.len());
    let mut cancelled = false;
    for (batch_position, range) in policy.batches(artists.len()).enumerate() {
        if crate::services::session_verdict::destination_unusable(
            db,
            destination_service,
            destination_account_id,
        )
        .await
        {
            break;
        }
        // M06: cancellation is observed at the batch boundary. The batch that
        // already started runs to completion; everything after stays `pending`
        // and is resumable.
        if migration_job_cancelled(db, job_id).await? {
            cancelled = true;
            break;
        }
        let locks = DestinationLocks::new();
        let context = ArtistBatchContext {
            db,
            job_id,
            destination_service,
            destination_account_id,
            gateway,
            options,
            mirror_matches: &mirror_matches,
            membership: &membership,
            retry: &policy.retry,
            locks: &locks,
        };
        let batch_items = range
            .clone()
            .map(|index| {
                let artist = &artists[index];
                let item_id = item_ids[index];
                let context = &context;
                async move { process_artist_item(context, artist, item_id).await }
            })
            .collect::<Vec<_>>();
        let outcomes = collect_batch(batch_items, policy.effective_concurrency()).await?;

        let mut batch = BatchOutcomes::default();
        for status in outcomes.into_iter().flatten() {
            counters.record(status)?;
            batch.record(status)?;
        }
        persist_migration_counters(db, job_id, counters).await?;
        let label = range
            .clone()
            .next_back()
            .map(|index| artists[index].name.clone())
            .unwrap_or_default();
        emit_batch_progress(
            app,
            started_at,
            job_id,
            "artist",
            label,
            base_index + range.end as i64,
            total_items,
            batch_position + 1,
            batch_total,
            &batch,
            counters,
        );
    }
    Ok(cancelled)
}

/// Destination playlists a finished job should mirror, in playlist order:
/// `(playlist name, destination track ids)` — one entry per source playlist
/// that contributed at least one transferred track. The ids keep the source
/// order and every occurrence: a track repeated in the source playlist appears
/// repeated here, and M08 decides best-effort whether the destination can keep
/// it. The transfer phase deduplicates its own items; this join reads the
/// source `playlist_tracks` occurrences, so the reconstruction stays faithful.
///
/// The join follows the same shape `fetch_migration_source_tracks` reads: the
/// job's source service links `migration_items.source_track_id` (external id)
/// back to the local item via `track_sources`, and from there to the local
/// playlists of that same service (`playlists.source_service`, migration 0067).
async fn fetch_job_destination_playlists(
    db: &sqlx::SqlitePool,
    job_id: &str,
) -> Result<Vec<(String, Vec<String>)>, String> {
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        r#"SELECT p.name, mi.destination_track_id
           FROM migration_items mi
           JOIN migration_jobs mj ON mj.id = mi.job_id
           JOIN track_sources ts ON ts.service_track_id = mi.source_track_id
           JOIN services s ON s.id = ts.service_id AND s.name = mj.source_service
           JOIN library_items li ON li.id = ts.track_id
           JOIN playlist_tracks pt ON pt.track_id = li.id
           JOIN playlists p ON p.id = pt.playlist_id AND p.source_service = mj.source_service
           WHERE mi.job_id = ?
             AND mi.kind = 'track'
             AND mi.status IN ('transferred', 'preexisting')
             AND mi.destination_track_id IS NOT NULL
             AND (mj.source_account_id IS NULL OR p.account_id = mj.source_account_id)
             AND (
                 mj.source_playlist_ids IS NULL
                 OR EXISTS (
                     SELECT 1 FROM json_each(mj.source_playlist_ids) selected
                     WHERE selected.value = COALESCE(p.external_id, CAST(p.id AS TEXT))
                 )
             )
           ORDER BY p.name COLLATE NOCASE, pt.position"#,
    )
    .bind(job_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to collect destination playlists: {}", e))?;

    let mut ordered_names: Vec<String> = Vec::new();
    let mut by_playlist: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    for (name, dest_id) in rows {
        let Some(dest_id) = dest_id else { continue };
        if dest_id.trim().is_empty() {
            continue;
        }
        let entry = by_playlist.entry(name.clone()).or_insert_with(|| {
            ordered_names.push(name.clone());
            Vec::new()
        });
        entry.push(dest_id);
    }

    Ok(ordered_names
        .into_iter()
        .map(|name| {
            let ids = by_playlist.remove(&name).unwrap_or_default();
            (name, ids)
        })
        .collect())
}

/// Scope for resolving tracks of standalone source playlists without mutating
/// destination track favorites.
#[derive(Debug, Clone)]
pub struct StandalonePlaylistScope<'a> {
    pub job_id: &'a str,
    pub source_service: &'a str,
    pub source_account_id: Option<i64>,
    pub playlist_ids: Option<&'a [String]>,
    pub destination_service: &'a str,
    pub destination_account_id: Option<i64>,
}

/// Source playlists and their tracks in playlist order (`p.name`, `pt.position`),
/// preserving repeated track occurrences for standalone playlist migrations.
async fn fetch_standalone_source_playlists(
    db: &sqlx::SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
    playlist_ids: Option<&[String]>,
) -> Result<Vec<(String, String, Vec<MigrationSourceTrack>)>, String> {
    if let Some(ids) = playlist_ids {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
    }

    let mut query = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
        r#"SELECT COALESCE(p.external_id, CAST(p.id AS TEXT)) AS playlist_source_id,
                  p.name AS playlist_name,
                  ts.service_track_id AS track_external_id,
                  li.title,
                  li.artist,
                  li.album
           FROM playlists p
           JOIN playlist_tracks pt ON pt.playlist_id = p.id
           JOIN library_items li ON li.id = pt.track_id
           JOIN track_sources ts ON ts.track_id = li.id
           JOIN services s ON s.id = ts.service_id AND s.name = "#,
    );
    query.push_bind(source_service);
    query.push(" WHERE p.source_service = ");
    query.push_bind(source_service);
    if let Some(account_id) = source_account_id {
        query.push(" AND p.account_id = ").push_bind(account_id);
    }
    if let Some(ids) = playlist_ids {
        query.push(" AND COALESCE(p.external_id, CAST(p.id AS TEXT)) IN (");
        let mut separated = query.separated(", ");
        for id in ids {
            separated.push_bind(id);
        }
        query.push(")");
    }
    query.push(" ORDER BY p.name COLLATE NOCASE, p.id, pt.position");

    let rows: Vec<(String, String, String, String, String, Option<String>)> = query
        .build_query_as()
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to load standalone source playlists: {}", e))?;

    let mut ordered_ids: Vec<String> = Vec::new();
    let mut by_source_id: std::collections::HashMap<String, (String, Vec<MigrationSourceTrack>)> =
        std::collections::HashMap::new();
    for (playlist_source_id, name, external_id, title, artist, album) in rows {
        let entry = by_source_id
            .entry(playlist_source_id.clone())
            .or_insert_with(|| {
                ordered_ids.push(playlist_source_id.clone());
                (name.clone(), Vec::new())
            });
        entry.1.push(MigrationSourceTrack {
            external_id,
            title,
            artist,
            album,
            duration_ms: None,
            playlist_id: Some(playlist_source_id),
            playlist_name: Some(name),
        });
    }

    Ok(ordered_ids
        .into_iter()
        .filter_map(|source_id| {
            by_source_id
                .remove(&source_id)
                .map(|(name, tracks)| (source_id, name, tracks))
        })
        .collect())
}

/// Resolve destination track IDs for standalone playlist migrations without
/// calling `DestinationClients::add_favorite` or mutating track favorites.
///
/// Reads tracks for the selected `source_playlist_ids` (or all playlists of the
/// source service/account when `None`), resolves each unique source track
/// through the existing matcher (`manual/review` -> local mirror -> `gateway`),
/// and reconstructs `JobPlaylist` entries in source track order.
pub async fn resolve_standalone_job_playlists<
    G: crate::services::migration_review::TrackMatchGateway,
>(
    db: &sqlx::SqlitePool,
    scope: &StandalonePlaylistScope<'_>,
    gateway: &G,
    options: &MigrationOptions,
) -> Result<(Vec<JobPlaylist>, bool), String> {
    let source_playlists = fetch_standalone_source_playlists(
        db,
        scope.source_service,
        scope.source_account_id,
        scope.playlist_ids,
    )
    .await?;
    if source_playlists.is_empty() {
        return Ok((Vec::new(), false));
    }

    let mut seen_tracks = std::collections::HashSet::new();
    let mut unique_tracks: Vec<MigrationSourceTrack> = Vec::new();
    for (_, _, tracks) in &source_playlists {
        for track in tracks {
            if seen_tracks.insert(track.external_id.clone()) {
                unique_tracks.push(track.clone());
            }
        }
    }

    let isrc_map = prefetch_isrc_map(db, &unique_tracks).await;
    let local_matches =
        prefetch_local_destination_matches(db, scope.destination_service, &unique_tracks).await;
    let mut manual_matches =
        prefetch_manual_matches(db, scope.destination_service, scope.destination_account_id).await;
    let (review_matches, review_skips) =
        split_decisions(decisions_for_job(db, scope.job_id).await?);
    manual_matches.extend(review_matches);

    let policy = BatchPolicy::for_destination(scope.destination_service);
    let mut resolved: std::collections::HashMap<String, String> = std::collections::HashMap::new();

    for range in policy.batches(unique_tracks.len()) {
        if migration_job_cancelled(db, scope.job_id).await? {
            return Ok((Vec::new(), true));
        }
        let batch_items = range
            .map(|index| {
                let track = &unique_tracks[index];
                let isrc_map = &isrc_map;
                let local_matches = &local_matches;
                let manual_matches = &manual_matches;
                let review_skips = &review_skips;
                let retry = &policy.retry;
                async move {
                    if review_skips.contains(&track.external_id) {
                        return Ok((track.clone(), None, None));
                    }
                    let (dest_id, match_error) =
                        if let Some(dest_id) = manual_matches.get(&track.external_id) {
                            (Some(dest_id.clone()), None)
                        } else if let Some(dest_id) = local_matches.get(&track.external_id) {
                            (Some(dest_id.clone()), None)
                        } else {
                            let (confidence, _method, dest_id, error) =
                                retry_track_match(retry, || async {
                                    gateway
                                        .match_track(
                                            isrc_map.get(&track.external_id).map(String::as_str),
                                            &track.title,
                                            &track.artist,
                                        )
                                        .await
                                        .into_tuple()
                                })
                                .await;
                            if confidence >= options.match_threshold {
                                (dest_id, None)
                            } else {
                                (None, error)
                            }
                        };
                    let dest_id = dest_id.filter(|id| !id.trim().is_empty());
                    Ok::<(MigrationSourceTrack, Option<String>, Option<String>), String>((
                        track.clone(),
                        dest_id,
                        match_error,
                    ))
                }
            })
            .collect::<Vec<_>>();
        let outcomes = collect_batch(batch_items, policy.effective_concurrency()).await?;
        for (track, dest_id, match_error) in outcomes {
            if let Some(dest_id) = dest_id {
                resolved.insert(track.external_id, dest_id);
            } else if let Some(error) = match_error {
                tracing::warn!(
                    job_id = scope.job_id,
                    source_track_id = %track.external_id,
                    error = %error,
                    "Standalone playlist track lookup failed after retries"
                );
                sqlx::query(
                    "INSERT INTO migration_items \
                     (job_id, kind, source_track_id, source_track_title, source_track_artist, \
                      source_track_album, source_playlist_id, source_playlist_name, status, error_message, processed_at) \
                     VALUES (?, 'track', ?, ?, ?, ?, ?, ?, 'failed', ?, CURRENT_TIMESTAMP)",
                )
                .bind(scope.job_id)
                .bind(&track.external_id)
                .bind(&track.title)
                .bind(&track.artist)
                .bind(&track.album)
                .bind(&track.playlist_id)
                .bind(&track.playlist_name)
                .bind(&error)
                .execute(db)
                .await
                .map_err(|e| {
                    format!(
                        "Failed to record standalone playlist track error for {}: {}",
                        track.external_id, e
                    )
                })?;
            }
        }
    }

    let job_playlists = source_playlists
        .into_iter()
        .filter_map(|(source_id, name, tracks)| {
            let dest_ids: Vec<String> = tracks
                .into_iter()
                .filter_map(|track| resolved.get(&track.external_id).cloned())
                .collect();
            if dest_ids.is_empty() {
                None
            } else {
                Some(JobPlaylist {
                    source_id,
                    name,
                    dest_ids,
                })
            }
        })
        .collect();

    Ok((job_playlists, false))
}

/// Same-service transfers cannot use the service-wide source mirror: it mixes
/// accounts, including their playlists, so both ends must be explicit and distinct.
fn validate_migration_account_pair(
    source_service: &str,
    destination_service: &str,
    source_account_id: Option<i64>,
    destination_account_id: Option<i64>,
) -> Result<(), String> {
    if source_service.eq_ignore_ascii_case(destination_service)
        && (source_account_id.is_none()
            || destination_account_id.is_none()
            || source_account_id == destination_account_id)
    {
        return Err(
            "Same-service migration requires two explicitly selected, different accounts".into(),
        );
    }
    Ok(())
}

/// Refuse to start collections the capability matrix does not declare for the
/// destination (M00: an unsupported collection must never reach the engine).
/// Track favorites are the engine's base transfer and are declared for every
/// destination; the one collection flag on the wire is `create_playlists`.
fn validate_migration_options_supported(
    destination_service: &str,
    options: &MigrationOptions,
) -> Result<(), String> {
    if options.create_playlists
        && !migration_supports_collection(destination_service, MigrationCollection::Playlists)
    {
        return Err(format!(
            "Destination '{}' does not support playlist transfer; the migration was not started",
            destination_service
        ));
    }
    Ok(())
}

/// Validate explicit ownership and resolve the default active account.
/// The default is only for destination credentials; a None source reads the
/// full legacy service mirror and is deliberately persisted as NULL.
async fn resolve_migration_account(
    db: &sqlx::SqlitePool,
    service: &str,
    account_id: Option<i64>,
) -> Result<Option<i64>, String> {
    if let Some(id) = account_id {
        let belongs: Option<(i64,)> = sqlx::query_as(
            "SELECT a.id FROM accounts a JOIN services s ON s.id = a.service_id WHERE a.id = ? AND s.name = ?",
        )
        .bind(id)
        .bind(service)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Failed to validate account {id}: {e}"))?;
        return belongs
            .map(|(id,)| Some(id))
            .ok_or_else(|| format!("Account {id} does not belong to {service}"));
    }
    sqlx::query_as::<_, (i64,)>(
        "SELECT a.id FROM accounts a JOIN services s ON s.id = a.service_id WHERE s.name = ? AND a.is_active = 1 ORDER BY a.id DESC LIMIT 1",
    )
    .bind(service)
    .fetch_optional(db)
    .await
    .map(|row| row.map(|(id,)| id))
    .map_err(|e| format!("Failed to resolve active account for {service}: {e}"))
}

/// Parse and gate the requested collections (M01). An absent list keeps the
/// legacy semantics — track favorites (plus the playlist mirror driven by
/// `options.create_playlists`) and nothing else, which is what every caller
/// before M01 asked for. A present list names collections with the
/// capability matrix's wire names; every one of them must be declared for
/// the destination, or nothing starts — the matrix is authoritative even
/// when the UI is stale or bypassed (the M00 rule, now per collection).
/// Returns the deduplicated requested collections, empty for the legacy call.
///
/// Standalone `playlists` requests are supported without `tracks`: the engine
/// resolves source playlist tracks directly without mutating destination track
/// favorites.
fn validate_requested_collections(
    destination_service: &str,
    collections: Option<&[String]>,
) -> Result<Vec<MigrationCollection>, String> {
    let Some(names) = collections else {
        return Ok(Vec::new());
    };
    let mut requested: Vec<MigrationCollection> = Vec::with_capacity(names.len());
    for name in names {
        let collection = parse_migration_collection(name).ok_or_else(|| {
            format!("Unknown migration collection '{name}'; the migration was not started")
        })?;
        if !migration_supports_collection(destination_service, collection) {
            return Err(format!(
                "Destination '{}' does not support the '{}' collection; the migration was not started",
                destination_service, name
            ));
        }
        if !requested.contains(&collection) {
            requested.push(collection);
        }
    }
    if requested.is_empty() {
        return Err("The migration must request at least one collection".to_string());
    }
    Ok(requested)
}

/// Parameters for running a migration job through the canonical preflight and
/// execution pipeline (`start_migration` and scheduled template runs).
pub struct MigrationJobRequest {
    pub source_service: String,
    pub destination_service: String,
    pub playlist_ids: Option<Vec<String>>,
    pub options: MigrationOptions,
    pub source_account_id: Option<i64>,
    pub destination_account_id: Option<i64>,
    pub collections: Option<Vec<String>>,
    /// When true (scheduled playlist sync), destination playlists are merged
    /// incrementally in add-only mode: existing tracks are inspected and
    /// skipped so zero duplicates are inserted, and tracks are never deleted.
    pub incremental_add_only: bool,
}

/// Start a new migration
#[tauri::command]
pub async fn start_migration<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    source_service: String,
    destination_service: String,
    playlist_ids: Option<Vec<String>>,
    options: MigrationOptions,
    source_account_id: Option<i64>,
    destination_account_id: Option<i64>,
    // M01: collections the job carries, in the capability matrix's wire
    // names. None keeps the legacy track-favorites flow.
    collections: Option<Vec<String>>,
) -> Result<String, String> {
    execute_migration_job(
        &app,
        &state.db,
        MigrationJobRequest {
            source_service,
            destination_service,
            playlist_ids,
            options,
            source_account_id,
            destination_account_id,
            collections,
            incremental_add_only: false,
        },
    )
    .await
}

/// Run a saved migration template in scheduled incremental add-only playlist
/// sync mode. Persists a real `migration_jobs` row (so history & undo work)
/// and updates `migration_templates.last_run_at` when the run succeeds.
pub async fn run_scheduled_migration_template<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    db: &sqlx::SqlitePool,
    template_id: i64,
) -> Result<String, String> {
    run_saved_migration_template(app, db, template_id, None).await
}

/// «Run now»: also runs a paused template, and waits its turn on the same
/// service gates the scheduler takes.
pub async fn run_migration_template_on_demand<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    db: &sqlx::SqlitePool,
    template_id: i64,
) -> Result<String, String> {
    let gated: (String, String) = sqlx::query_as(
        "SELECT source_service, destination_service FROM migration_templates WHERE id = ?",
    )
    .bind(template_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to load scheduled template {}: {}", template_id, e))?
    .ok_or_else(|| format!("Scheduled migration template {} not found", template_id))?;
    let _guards = crate::sync_scheduler::acquire_template_sync_gates(&gated.0, &gated.1).await;
    run_saved_migration_template(app, db, template_id, Some(gated)).await
}

async fn run_saved_migration_template<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    db: &sqlx::SqlitePool,
    template_id: i64,
    // `Some` for «Run now»: the services whose gates the caller holds.
    on_demand: Option<(String, String)>,
) -> Result<String, String> {
    let template =
        sqlx::query_as::<_, MigrationTemplate>("SELECT * FROM migration_templates WHERE id = ?")
            .bind(template_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Failed to load scheduled template {}: {}", template_id, e))?
            .ok_or_else(|| format!("Scheduled migration template {} not found", template_id))?;

    if let Some((source, destination)) = &on_demand {
        if template.source_service != *source || template.destination_service != *destination {
            return Err(format!(
                "Migration template {} changed while waiting to run; run it again",
                template_id
            ));
        }
    } else if !template.schedule_enabled {
        return Err(format!(
            "Migration template {} has scheduling disabled",
            template_id
        ));
    }

    let mut options: MigrationOptions = serde_json::from_str(&template.options).map_err(|e| {
        format!(
            "Invalid options JSON on scheduled template {}: {}",
            template_id, e
        )
    })?;
    // Scheduled playlist sync is strictly add-only and always merges into
    // existing destination playlists instead of creating duplicates or deleting.
    options.create_playlists = true;
    options.merge_existing = true;

    let playlist_ids: Option<Vec<String>> = match template.playlist_ids.as_deref() {
        Some(raw) if !raw.trim().is_empty() => {
            let parsed: Vec<String> = serde_json::from_str(raw).map_err(|e| {
                format!(
                    "Invalid playlist_ids JSON on scheduled template {}: {}",
                    template_id, e
                )
            })?;
            if parsed.is_empty() {
                None
            } else {
                Some(parsed)
            }
        }
        _ => None,
    };

    let job_id = execute_migration_job(
        app,
        db,
        MigrationJobRequest {
            source_service: template.source_service,
            destination_service: template.destination_service,
            playlist_ids,
            options,
            source_account_id: template.source_account_id,
            destination_account_id: template.destination_account_id,
            collections: Some(vec!["tracks".to_string(), "playlists".to_string()]),
            incremental_add_only: true,
        },
    )
    .await?;

    let job_outcome: Option<(String, i64, Option<String>)> = sqlx::query_as(
        "SELECT status, COALESCE(failed_items, 0), error_message FROM migration_jobs WHERE id = ?",
    )
    .bind(&job_id)
    .fetch_optional(db)
    .await
    .map_err(|e| {
        format!(
            "Failed to check status for scheduled template job {}: {}",
            job_id, e
        )
    })?;
    if let Some((status, failed_items, error_message)) = job_outcome {
        if status == "cancelled" {
            return Ok(job_id);
        }
        let standalone_failed: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM migration_items WHERE job_id = ? AND status = 'failed'",
        )
        .bind(&job_id)
        .fetch_one(db)
        .await
        .unwrap_or(0);
        if failed_items > 0 || standalone_failed > 0 {
            let total_failed = failed_items.max(standalone_failed);
            return Err(error_message
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    format!(
                        "Scheduled migration template {} finished with {} failed item(s)",
                        template_id, total_failed
                    )
                }));
        }
    }

    sqlx::query("UPDATE migration_templates SET last_run_at = CURRENT_TIMESTAMP WHERE id = ?")
        .bind(template_id)
        .execute(db)
        .await
        .map_err(|e| {
            format!(
                "Failed to persist last_run_at for scheduled template {}: {}",
                template_id, e
            )
        })?;

    Ok(job_id)
}

/// Core migration execution pipeline shared by manual `start_migration` and
/// scheduled template syncs.
pub async fn execute_migration_job<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    db: &sqlx::SqlitePool,
    request: MigrationJobRequest,
) -> Result<String, String> {
    let MigrationJobRequest {
        source_service,
        destination_service,
        playlist_ids,
        options,
        source_account_id,
        destination_account_id,
        collections,
        incremental_add_only,
    } = request;

    // An explicit inactive account is eligible; its credentials may still work.
    validate_migration_account_pair(
        &source_service,
        &destination_service,
        source_account_id,
        destination_account_id,
    )?;
    // M00/M01 gating: every requested collection must be declared for the
    // destination, and a collection flag the destination does not declare
    // is not started, even if the UI is stale or bypassed — the matrix is
    // authoritative.
    let requested_collections =
        validate_requested_collections(&destination_service, collections.as_deref())?;
    validate_migration_options_supported(&destination_service, &options)?;
    resolve_migration_account(db, &source_service, source_account_id).await?;
    let effective_destination =
        resolve_migration_account(db, &destination_service, destination_account_id).await?;
    if crate::services::session_verdict::destination_unusable(
        db,
        &destination_service,
        effective_destination,
    )
    .await
    {
        return Err(format!(
            "The {destination_service} account cannot be used right now. Check it in Accounts."
        ));
    }
    // M03a: schema, stored credentials and capabilities are checked before the
    // first INSERT. A failure leaves no job row behind and returns the readable
    // reason. The legacy no-account path keeps running in its simulated mode
    // (characterization relies on it); a configured account that lost its
    // credentials still blocks.
    let preflight_request = crate::services::migration_preview::MigrationPreviewRequest {
        source_service: source_service.clone(),
        source_account_id,
        playlist_ids: playlist_ids.clone(),
        collections: requested_collections.clone(),
        destinations: vec![
            crate::services::migration_preview::MigrationPreviewDestination {
                service: destination_service.clone(),
                account_id: effective_destination,
            },
        ],
    };
    let preflight = crate::services::migration_preview::preflight_migration(
        db,
        &preflight_request,
        &options,
        crate::services::migration_preview::MissingDestinationAccount::AllowLegacy,
    )
    .await?;
    if !preflight.ready {
        return Err(format!(
            "Migration preflight failed: {}",
            preflight.reason()
        ));
    }
    let job_id = uuid::Uuid::new_v4().to_string();
    // Retry and startup resume take this same per-job lock. Keep it for the
    // whole initial run so a Re-run request cannot reset rows underneath it.
    let runner_lock = migration_runner_lock(&job_id);
    let _runner_guard = runner_lock.lock().await;
    let options_json = serde_json::to_string(&options).map_err(|e| e.to_string())?;
    let playlist_ids_json = playlist_ids
        .as_ref()
        .and_then(|ids| serde_json::to_string(ids).ok());
    // The job records what it carries; NULL keeps meaning the legacy
    // track-favorites flow (same scope rule as source_playlist_ids).
    let collections_json = if requested_collections.is_empty() {
        None
    } else {
        let names: Vec<&str> = requested_collections
            .iter()
            .map(|c| migration_collection_wire_name(*c))
            .collect();
        serde_json::to_string(&names).ok()
    };
    let albums_requested = requested_collections.contains(&MigrationCollection::Albums);
    let artists_requested = requested_collections.contains(&MigrationCollection::Artists);
    let tracks_requested = requested_collections.is_empty()
        || requested_collections.contains(&MigrationCollection::Tracks);

    // Create migration job
    sqlx::query(
        r#"INSERT INTO migration_jobs (id, source_service, destination_service, source_playlist_ids, options, status, source_account_id, destination_account_id, collections)
           VALUES (?, ?, ?, ?, ?, 'pending', ?, ?, ?)"#
    )
    .bind(&job_id)
    .bind(&source_service)
    .bind(&destination_service)
    .bind(&playlist_ids_json)
    .bind(&options_json)
    // None means the source read is service-wide, not an active-account read.
    // Keep NULL so playlist reconstruction also retains the legacy scope.
    .bind(source_account_id)
    .bind(effective_destination)
    .bind(&collections_json)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to create migration job: {}", e))?;

    // Get tracks to migrate. BD-6: when the user selected playlists, filter by
    // them (external ids, same ids saved in source_playlist_ids) instead of
    // migrating every playlist of the source service.
    // BD-4: a failed read used to become an empty list, so the job stored
    // total_items = 0 and closed as `completed`, telling the user everything
    // migrated when not a single track had been read.
    // M01: a job that did not request the tracks collection reads none.
    let tracks = if tracks_requested {
        match fetch_migration_source_tracks(
            db,
            &source_service,
            playlist_ids.as_deref(),
            // None reads the entire legacy service mirror.
            source_account_id,
        )
        .await
        {
            Ok(tracks) => tracks,
            Err(e) => {
                tracing::error!("Migration {} failed reading source tracks: {}", job_id, e);
                let _ = crate::db::write_or_log(
                    "start_migration_mark_failed",
                    sqlx::query(
                        "UPDATE migration_jobs SET status = 'failed', error_message = ?, completed_at = CURRENT_TIMESTAMP WHERE id = ?",
                    )
                    .bind(&e)
                    .bind(&job_id)
                    .execute(db),
                )
                .await;
                return Err(e);
            }
        }
    } else {
        Vec::new()
    };

    // Favorite albums (M01): same read-failure honesty as the track read —
    // a failed read fails the job instead of silently migrating nothing.
    let albums = if albums_requested {
        match fetch_migration_source_albums(db, &source_service, source_account_id).await {
            Ok(albums) => albums,
            Err(e) => {
                tracing::error!("Migration {} failed reading source albums: {}", job_id, e);
                let _ = crate::db::write_or_log(
                    "start_migration_mark_failed",
                    sqlx::query(
                        "UPDATE migration_jobs SET status = 'failed', error_message = ?, completed_at = CURRENT_TIMESTAMP WHERE id = ?",
                    )
                    .bind(&e)
                    .bind(&job_id)
                    .execute(db),
                )
                .await;
                return Err(e);
            }
        }
    } else {
        Vec::new()
    };

    // Followed artists (M02): same read-failure honesty as the other
    // collections — a failed read fails the job instead of silently migrating
    // nothing.
    let artists = if artists_requested {
        match fetch_migration_source_artists(db, &source_service, source_account_id).await {
            Ok(artists) => artists,
            Err(e) => {
                tracing::error!("Migration {} failed reading source artists: {}", job_id, e);
                let _ = crate::db::write_or_log(
                    "start_migration_mark_failed",
                    sqlx::query(
                        "UPDATE migration_jobs SET status = 'failed', error_message = ?, completed_at = CURRENT_TIMESTAMP WHERE id = ?",
                    )
                    .bind(&e)
                    .bind(&job_id)
                    .execute(db),
                )
                .await;
                return Err(e);
            }
        }
    } else {
        Vec::new()
    };

    let total_items = (tracks.len() + albums.len() + artists.len()) as i64;

    // Snapshot insertion and the running transition commit together. A process
    // exit before this commit leaves no running job with a partial snapshot;
    // after it, startup can recover every source row without re-reading a
    // mutable provider mirror.
    let preinserted_ids =
        match preinsert_migration_items(db, &job_id, &tracks, &albums, &artists, total_items).await
        {
            Ok(ids) => ids,
            Err(error) => {
                fail_migration_job(db, &job_id, &error).await;
                return Err(error);
            }
        };

    // The job id reaches the UI (and becomes cancellable) only once its complete
    // durable snapshot is visible.
    let started_at = std::time::Instant::now();
    let _ = app.emit(
        "migration-progress",
        build_migration_progress(
            started_at.elapsed().as_secs_f64(),
            &job_id,
            0,
            total_items,
            "Starting migration...".to_string(),
            "Starting migration...".to_string(),
            "running",
            0,
            0,
            0,
        ),
    );

    // Destination clients for matching/transferring, built from the stored
    // account credentials of the destination service.
    let clients =
        DestinationClients::for_destination(db, &destination_service, effective_destination).await;
    if !clients.available() && !(tracks.is_empty() && albums.is_empty() && artists.is_empty()) {
        tracing::warn!(
            "Migration {} has no usable destination account {:?} for {}",
            job_id,
            clients.account_id,
            destination_service
        );
    }

    // The counters are the job's running totals across every collection phase
    // (tracks, then albums, then artists). Each phase reuses the preinserted
    // durable row IDs in memory without re-querying SQLite.
    let policy = BatchPolicy::for_destination(&destination_service);
    let mut counters = MigrationCounters::default();
    let cancelled = if tracks.is_empty() {
        false
    } else {
        let run_ctx = CollectionRunContext {
            db,
            app,
            job_id: &job_id,
            destination_service: &destination_service,
            destination_account_id: effective_destination,
            options: &options,
            base_index: 0,
            total_items,
            started_at,
            policy: &policy,
        };
        match run_track_collection_inner(
            &run_ctx,
            &tracks,
            Some(&preinserted_ids.tracks),
            &clients,
            &mut counters,
        )
        .await
        {
            Ok(cancelled) => cancelled,
            Err(error) => {
                fail_migration_job(db, &job_id, &error).await;
                return Err(error);
            }
        }
    };

    // Album collection (M01): match and write the job's favorite albums
    // after the track favorites, through the same job, counters and
    // progress stream. A cancelled phase is not processed; its preinserted
    // pending rows remain in the durable snapshot for a future resume.
    let mut album_cancelled = false;
    if albums_requested && !albums.is_empty() && !cancelled {
        let run_ctx = CollectionRunContext {
            db,
            app,
            job_id: &job_id,
            destination_service: &destination_service,
            destination_account_id: effective_destination,
            options: &options,
            base_index: tracks.len() as i64,
            total_items,
            started_at,
            policy: &policy,
        };
        album_cancelled = match run_album_collection_inner(
            &run_ctx,
            &source_service,
            &albums,
            Some(&preinserted_ids.albums),
            &clients,
            &mut counters,
        )
        .await
        {
            Ok(cancelled) => cancelled,
            Err(error) => {
                fail_migration_job(db, &job_id, &error).await;
                return Err(error);
            }
        };
    }

    // Followed-artist collection (M02): same contract as the album phase — it
    // folds into the same job, counters and progress stream. A cancelled job
    // does not process it, but its durable pending rows are retained.
    let mut artist_cancelled = false;
    if artists_requested && !artists.is_empty() && !cancelled && !album_cancelled {
        let run_ctx = CollectionRunContext {
            db,
            app,
            job_id: &job_id,
            destination_service: &destination_service,
            destination_account_id: effective_destination,
            options: &options,
            base_index: (tracks.len() + albums.len()) as i64,
            total_items,
            started_at,
            policy: &policy,
        };
        artist_cancelled = match run_artist_collection_inner(
            &run_ctx,
            &source_service,
            &artists,
            Some(&preinserted_ids.artists),
            &clients,
            &mut counters,
        )
        .await
        {
            Ok(cancelled) => cancelled,
            Err(error) => {
                fail_migration_job(db, &job_id, &error).await;
                return Err(error);
            }
        };
    }

    // `create_playlists` (migration options): when it is on, the source
    // playlists that contributed transferred tracks are mirrored on the
    // destination account; when it is off, the transfer stays favorites-only
    // and no playlist is created. This is the tail of the flag's journey:
    // the UI sends it in `MigrationOptions`, the command stores it with the
    // job, and here is where it finally changes behavior. Failures in this
    // phase never fail a manual job — every track is already transferred and
    // reported — they are logged and the job closes with its real status.
    // For scheduled incremental add-only runs, playlist sync failures are
    // surfaced to the scheduler so backoff and failure classification apply.
    let mut closing_total = total_items;
    let mut playlist_cancelled = false;
    let mut scheduled_playlist_error: Option<String> = None;
    // Una pausa pudo dejar pistas sin hacer y acabar antes de llegar aquí: las
    // playlists saldrían incompletas y constarían como hechas. Quedan
    // pendientes y el reintento las crea cuando terminan las pistas.
    let items_done = match count_unfinished_items(db, &job_id).await {
        Ok(unfinished) => unfinished == 0,
        Err(error) => {
            tracing::warn!("Migration {}: playlists left pending: {}", job_id, error);
            false
        }
    };
    if options.create_playlists && items_done && !cancelled && !album_cancelled && !artist_cancelled
    {
        if !clients.supports_playlist_creation() {
            tracing::info!(
                "Migration {}: destination '{}' does not support remote playlist creation; skipping playlist mirror",
                job_id,
                destination_service
            );
            if incremental_add_only {
                scheduled_playlist_error = Some(format!(
                    "Destination '{}' does not support remote playlist sync",
                    destination_service
                ));
            }
        } else {
            // Fusionar por nombre exige conocer las playlists que ya existen en
            // el destino. Si esa lectura falla no se crea nada para ese job:
            // crear a ciegas duplicaría listas justo cuando el usuario pidió
            // fusionarlas. Los favoritos ya transferidos no se pierden.
            let directory = if options.merge_existing {
                match clients.playlist_directory().await {
                    Ok(directory) => Some(directory),
                    Err(error) => {
                        tracing::warn!(
                            "Migration {}: could not list destination playlists for merge; no playlist was created to avoid duplicates: {}",
                            job_id,
                            error
                        );
                        if incremental_add_only {
                            scheduled_playlist_error = Some(format!(
                                "Could not list destination playlists for scheduled sync: {}",
                                error
                            ));
                        }
                        None
                    }
                }
            } else {
                Some(Vec::new())
            };

            if let Some(directory) = directory {
                let job_playlists = if tracks_requested {
                    match fetch_job_destination_playlists(db, &job_id).await {
                        Ok(playlists) => {
                            let source_ids = fetch_job_playlist_source_ids(db, &job_id)
                                .await
                                .unwrap_or_else(|error| {
                                    tracing::warn!(
                                        "Migration {}: could not read source playlist ids: {}",
                                        job_id,
                                        error
                                    );
                                    std::collections::HashMap::new()
                                });
                            Some(
                                playlists
                                    .into_iter()
                                    .map(|(name, dest_ids)| JobPlaylist {
                                        source_id: source_ids
                                            .get(&name)
                                            .cloned()
                                            .unwrap_or_else(|| name.clone()),
                                        name,
                                        dest_ids,
                                    })
                                    .collect::<Vec<JobPlaylist>>(),
                            )
                        }
                        Err(e) => {
                            tracing::warn!(
                                "Migration {}: could not collect source playlists for the destination mirror: {}",
                                job_id,
                                e
                            );
                            if incremental_add_only {
                                scheduled_playlist_error = Some(e);
                            }
                            None
                        }
                    }
                } else {
                    let scope = StandalonePlaylistScope {
                        job_id: &job_id,
                        source_service: &source_service,
                        source_account_id,
                        playlist_ids: playlist_ids.as_deref(),
                        destination_service: &destination_service,
                        destination_account_id: effective_destination,
                    };
                    match resolve_standalone_job_playlists(db, &scope, &clients, &options).await {
                        Ok((playlists, was_cancelled)) => {
                            playlist_cancelled = was_cancelled;
                            if was_cancelled {
                                None
                            } else {
                                Some(playlists)
                            }
                        }
                        Err(e) => {
                            tracing::warn!(
                                "Migration {}: could not resolve standalone source playlists for the destination mirror: {}",
                                job_id,
                                e
                            );
                            if incremental_add_only {
                                scheduled_playlist_error = Some(e);
                            }
                            None
                        }
                    }
                };

                if let (Some(job_playlists), Some(service_name)) =
                    (job_playlists, clients.playlist_provider_name())
                {
                    let existing_tracks_by_playlist = if incremental_add_only {
                        let needed_names: std::collections::HashSet<String> = job_playlists
                            .iter()
                            .map(|p| p.name.trim().to_lowercase())
                            .collect();
                        let mut map = std::collections::HashMap::new();
                        for existing in &directory {
                            if !needed_names.contains(&existing.name.trim().to_lowercase()) {
                                continue;
                            }
                            match clients.playlist_track_ids(&existing.playlist_id).await {
                                Ok(track_ids) => {
                                    map.insert(existing.playlist_id.clone(), track_ids);
                                }
                                Err(error) => {
                                    tracing::warn!(
                                        "Migration {}: could not read existing tracks for destination playlist '{}' ({}): {}",
                                        job_id,
                                        existing.name,
                                        existing.playlist_id,
                                        error
                                    );
                                    scheduled_playlist_error.get_or_insert(error);
                                }
                            }
                        }
                        Some(map)
                    } else {
                        None
                    };

                    let provider = DestinationPlaylistProvider::new(&clients, service_name);
                    let (recorded, failed_playlists) = run_playlist_phase_with_existing_tracks(
                        db,
                        app,
                        PlaylistPhaseJob {
                            job_id: &job_id,
                            destination_service: &destination_service,
                            destination_account_id: effective_destination,
                            total_items,
                            started_at,
                        },
                        &provider,
                        directory,
                        job_playlists,
                        existing_tracks_by_playlist.as_ref(),
                        &options,
                        &mut counters,
                    )
                    .await;
                    closing_total += recorded;
                    if incremental_add_only && failed_playlists > 0 {
                        scheduled_playlist_error.get_or_insert_with(|| {
                            format!(
                                "{} playlist(s) failed during scheduled sync",
                                failed_playlists
                            )
                        });
                    }
                }
            }
        }
    }

    // Close the job with the status it really ended in: a job the user
    // Cortada por la cuenta, o con trabajo sin hacer aunque ya haya vuelto.
    if options.create_playlists
        && clients.supports_playlist_creation()
        && (crate::services::session_verdict::destination_unusable(
            db,
            &destination_service,
            effective_destination,
        )
        .await
            || matches!(migration_stop_reason(db, &job_id).await, Ok(Some(_))))
    {
        if let Err(error) = keep_unfinished_playlists(db, &job_id).await {
            tracing::warn!(
                "Migration {}: could not keep the unfinished playlists: {}",
                job_id,
                error
            );
        }
    }
    // cancelled stopped early, so writing 'completed' here would claim a
    // transfer that never finished (and the UI would show it as finished).
    let cancelled = cancelled || album_cancelled || artist_cancelled || playlist_cancelled;
    if !tracks_requested {
        let standalone_failed: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM migration_items WHERE job_id = ? AND kind = 'track' AND status = 'failed'",
        )
        .bind(&job_id)
        .fetch_one(db)
        .await
        .unwrap_or(0);
        if standalone_failed > 0 {
            counters.failed += standalone_failed;
            closing_total += standalone_failed;
        }
    }
    let processed = counters.processed();
    if let Some(error) = scheduled_playlist_error {
        let _ = crate::db::write_or_log(
            "migration_runner_scheduled_failed_counters",
            sqlx::query(
                "UPDATE migration_jobs \
                 SET total_items = ?, completed_items = ?, failed_items = ?, skipped_items = ? \
                 WHERE id = ? AND status IN ('pending', 'running')",
            )
            .bind(closing_total)
            .bind(counters.completed)
            .bind(counters.failed)
            .bind(counters.skipped)
            .bind(&job_id)
            .execute(db),
        )
        .await;
        fail_migration_job(db, &job_id, &error).await;
        let mut failed_progress = build_migration_progress(
            started_at.elapsed().as_secs_f64(),
            &job_id,
            processed,
            closing_total,
            error.clone(),
            "Migration failed".to_string(),
            "failed",
            counters.completed,
            counters.failed,
            counters.skipped,
        );
        failed_progress.preexisting_count = Some(counters.preexisting);
        let _ = app.emit("migration-progress", failed_progress);
        return Err(error);
    }
    let requested_status = if cancelled { "cancelled" } else { "completed" };
    let final_status =
        close_migration_job(db, &job_id, requested_status, closing_total, &counters).await?;
    let final_message = if final_status == "cancelled" {
        "Migration cancelled"
    } else if final_status == "failed" {
        "Migration stopped"
    } else {
        "Migration complete"
    };

    // Emit final progress
    let mut final_progress = build_migration_progress(
        started_at.elapsed().as_secs_f64(),
        &job_id,
        processed,
        closing_total,
        final_message.to_string(),
        final_message.to_string(),
        &final_status,
        counters.completed,
        counters.failed,
        counters.skipped,
    );
    final_progress.preexisting_count = Some(counters.preexisting);
    let _ = app.emit("migration-progress", final_progress);

    Ok(job_id)
}

/// Where the playlist a mirror wrote to came from, as the playlist phase of
/// `start_migration` sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlaylistOrigin {
    /// Created by this mirror call.
    CreatedNow,
    /// Created by an earlier mirror call of the same job (merge by name).
    CreatedEarlierByJob,
    /// Listed on the destination before the phase started (merge by name).
    Preexisting,
}

/// M07a (#425): journals one mirrored playlist. A playlist this job created is
/// undone by deleting it, which takes its tracks along, so they are not
/// journaled one by one. A preexisting playlist is journaled as such, and the
/// tracks appended to it with unknown preexistence: the mirror never reads its
/// prior membership, so undo must not remove them. Failures are logged and do
/// not fail the job, the same rule as the rest of the playlist phase.
async fn journal_playlist_mirror(
    db: &sqlx::SqlitePool,
    job_id: &str,
    destination_service: &str,
    destination_account_id: Option<i64>,
    playlist_id: &str,
    origin: PlaylistOrigin,
    appended: &[String],
) {
    let playlist_preexistence = match origin {
        PlaylistOrigin::CreatedNow => Preexistence::Created,
        PlaylistOrigin::CreatedEarlierByJob => return,
        PlaylistOrigin::Preexisting => Preexistence::Preexisting,
    };
    let playlist_entry = NewJournalEntry {
        job_id,
        item_id: None,
        destination_service,
        destination_account_id,
        collection: JournalCollection::Playlists,
        container_id: None,
        destination_id: playlist_id,
        preexistence: playlist_preexistence,
    };
    let mut entries = vec![playlist_entry];
    if origin == PlaylistOrigin::Preexisting {
        entries.extend(appended.iter().map(|track_id| NewJournalEntry {
            job_id,
            item_id: None,
            destination_service,
            destination_account_id,
            collection: JournalCollection::PlaylistTracks,
            container_id: Some(playlist_id),
            destination_id: track_id,
            preexistence: Preexistence::Unknown,
        }));
    }
    for entry in &entries {
        if let Err(error) = record_journal_entry(db, entry).await {
            tracing::warn!(
                "Migration {}: could not journal {:?} '{}' of playlist '{}': {}",
                job_id,
                entry.collection,
                entry.destination_id,
                playlist_id,
                error
            );
        }
    }
}

/// One source playlist the job mirrors on the destination (#873): the source
/// service's own id (what the item row records), its name and the destination
/// track ids in source order.
#[derive(Debug, Clone)]
pub struct JobPlaylist {
    pub source_id: String,
    pub name: String,
    pub dest_ids: Vec<String>,
}

/// External id of every source playlist the job selected, keyed by name — the
/// id `fetch_job_destination_playlists` does not carry. Same scope rule as that
/// read: the job's source service, its account when it has one, and the
/// playlists named in `source_playlist_ids`. A repeated name keeps the first
/// id, matching how the mirror merges same-named playlists into one.
async fn fetch_job_playlist_source_ids(
    db: &sqlx::SqlitePool,
    job_id: &str,
) -> Result<std::collections::HashMap<String, String>, String> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT p.name, COALESCE(p.external_id, CAST(p.id AS TEXT))
           FROM playlists p
           JOIN migration_jobs mj ON mj.id = ? AND p.source_service = mj.source_service
           WHERE (mj.source_account_id IS NULL OR p.account_id = mj.source_account_id)
             AND (
                 mj.source_playlist_ids IS NULL
                 OR EXISTS (
                     SELECT 1 FROM json_each(mj.source_playlist_ids) selected
                     WHERE selected.value = COALESCE(p.external_id, CAST(p.id AS TEXT))
                 )
             )
           ORDER BY p.id"#,
    )
    .bind(job_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read source playlist ids: {}", e))?;
    let mut ids = std::collections::HashMap::new();
    for (name, id) in rows {
        ids.entry(name).or_insert(id);
    }
    Ok(ids)
}

/// Una playlist que el corte dejó sin hacer: queda `pending`, con la playlist
/// remota si llegó a haberla. Lo que ya entró no se anota: se lee del destino.
async fn record_pending_playlist(
    db: &sqlx::SqlitePool,
    job_id: &str,
    source_id: &str,
    name: &str,
    destination_playlist_id: Option<&str>,
) {
    let recorded = record_playlist_item(
        db,
        job_id,
        source_id,
        name,
        "pending",
        destination_playlist_id,
        Some("Stopped before finishing; retry the job to continue"),
    )
    .await;
    if let Err(error) = recorded {
        tracing::warn!(job_id, %error, "Could not record an unfinished playlist");
    }
}

/// Las playlists que el job debe reflejar en el destino.
async fn job_playlists_for<G: crate::services::migration_review::TrackMatchGateway>(
    db: &sqlx::SqlitePool,
    job: &MigrationJob,
    gateway: &G,
    options: &MigrationOptions,
) -> Result<Vec<JobPlaylist>, String> {
    let tracks: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM migration_items WHERE job_id = ? AND kind = 'track'",
    )
    .bind(&job.id)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to read migration items: {}", e))?;
    if tracks > 0 {
        let source_ids = fetch_job_playlist_source_ids(db, &job.id).await?;
        return Ok(fetch_job_destination_playlists(db, &job.id)
            .await?
            .into_iter()
            .map(|(name, dest_ids)| JobPlaylist {
                source_id: source_ids
                    .get(&name)
                    .cloned()
                    .unwrap_or_else(|| name.clone()),
                name,
                dest_ids,
            })
            .collect());
    }
    let selected: Option<Vec<String>> = job
        .source_playlist_ids
        .as_deref()
        .and_then(|json| serde_json::from_str(json).ok());
    let scope = StandalonePlaylistScope {
        job_id: &job.id,
        source_service: &job.source_service,
        source_account_id: job.source_account_id,
        playlist_ids: selected.as_deref(),
        destination_service: &job.destination_service,
        destination_account_id: job.destination_account_id,
    };
    Ok(
        resolve_standalone_job_playlists(db, &scope, gateway, options)
            .await?
            .0,
    )
}

async fn load_migration_job(db: &sqlx::SqlitePool, job_id: &str) -> Result<MigrationJob, String> {
    sqlx::query_as("SELECT * FROM migration_jobs WHERE id = ?")
        .bind(job_id)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Failed to load migration job: {}", e))?
        .ok_or_else(|| format!("Migration job {} not found", job_id))
}

/// Deja `pending` cada playlist del job de la que no quedó constancia. Se
/// anota la playlist de origen aunque no se haya podido transferir ninguna de
/// sus pistas, y sin preguntar nada al destino, que puede no responder.
async fn keep_unfinished_playlists(db: &sqlx::SqlitePool, job_id: &str) -> Result<(), String> {
    let recorded: Vec<String> = sqlx::query_scalar(
        "SELECT source_track_title FROM migration_items WHERE job_id = ? AND kind = 'playlist'",
    )
    .bind(job_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read migration items: {}", e))?;
    for (name, source_id) in fetch_job_playlist_source_ids(db, job_id).await? {
        if !recorded.contains(&name) {
            record_pending_playlist(db, job_id, &source_id, &name, None).await;
        }
    }
    Ok(())
}

/// Pistas, álbumes y artistas del job que un corte dejó sin hacer.
async fn count_unfinished_items(db: &sqlx::SqlitePool, job_id: &str) -> Result<i64, String> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM migration_items WHERE job_id = ? AND kind != 'playlist' \
         AND status IN ('pending', 'matched')",
    )
    .bind(job_id)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to read migration items: {}", e))
}

/// Una fila `pending` de playlist.
struct PendingPlaylist {
    item_id: i64,
    name: String,
    remote_id: Option<String>,
}

/// Continúa las playlists que un corte dejó pendientes: lee lo que el destino
/// tiene de verdad y añade lo que falta. Una fila pendiente no se borra hasta
/// que otra con su resultado está guardada. Devuelve cuántas retomó.
async fn continue_pending_playlists<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    db: &sqlx::SqlitePool,
    job_id: &str,
    clients: &DestinationClients,
) -> Result<i64, String> {
    let lock = migration_runner_lock(job_id);
    let _guard = lock.lock().await;
    let pending: Vec<PendingPlaylist> = sqlx::query_as::<_, (i64, String, Option<String>)>(
        "SELECT id, source_track_title, destination_track_id FROM migration_items \
             WHERE job_id = ? AND kind = 'playlist' AND status = 'pending'",
    )
    .bind(job_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("Failed to read unfinished playlists: {}", e))?
    .into_iter()
    .map(|(item_id, name, remote_id)| PendingPlaylist {
        item_id,
        name,
        remote_id,
    })
    .collect();
    // Con pistas aún por hacer las playlists saldrían incompletas.
    if pending.is_empty() || count_unfinished_items(db, job_id).await? > 0 {
        return Ok(0);
    }
    let job = load_migration_job(db, job_id).await?;
    ensure_destination_works(db, &job.destination_service, job.destination_account_id).await?;
    let options: MigrationOptions = serde_json::from_str(&job.options)
        .map_err(|e| format!("Failed to parse migration options: {}", e))?;
    let service_name = clients
        .playlist_provider_name()
        .ok_or("The destination account cannot write playlists")?;
    let playlists = job_playlists_for(db, &job, clients, &options).await?;
    let directory = clients.playlist_directory().await?;
    sqlx::query(
        "UPDATE migration_jobs SET status = 'running', completed_at = NULL, error_message = NULL \
         WHERE id = ?",
    )
    .bind(job_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to mark migration retry running: {}", e))?;

    let started_at = std::time::Instant::now();
    let phase = PlaylistContinuation {
        app,
        db,
        job: &job,
        clients,
        service_name,
        options: &options,
        directory,
        started_at,
    };
    let resumed = match phase.run(pending, playlists).await {
        Ok(resumed) => resumed,
        Err(error) => {
            fail_migration_job(db, job_id, &error).await;
            return Err(error);
        }
    };
    let items: Vec<MigrationItem> =
        sqlx::query_as("SELECT * FROM migration_items WHERE job_id = ? ORDER BY id")
            .bind(job_id)
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to load durable migration items: {}", e))?;
    let counters = migration_status_counters(&items)?;
    let total_items = items.len() as i64;
    let final_status = close_migration_job(db, job_id, "completed", total_items, &counters).await?;
    let mut final_progress = build_migration_progress(
        started_at.elapsed().as_secs_f64(),
        job_id,
        counters.processed(),
        total_items,
        final_status.clone(),
        final_status.clone(),
        &final_status,
        counters.completed,
        counters.failed,
        counters.skipped,
    );
    final_progress.preexisting_count = Some(counters.preexisting);
    let _ = app.emit("migration-progress", final_progress);
    Ok(resumed)
}

struct PlaylistContinuation<'a, R: tauri::Runtime> {
    app: &'a tauri::AppHandle<R>,
    db: &'a sqlx::SqlitePool,
    job: &'a MigrationJob,
    clients: &'a DestinationClients,
    service_name: &'static str,
    options: &'a MigrationOptions,
    directory: Vec<ExistingPlaylist>,
    started_at: std::time::Instant,
}

impl<R: tauri::Runtime> PlaylistContinuation<'_, R> {
    async fn run(
        self,
        pending: Vec<PendingPlaylist>,
        playlists: Vec<JobPlaylist>,
    ) -> Result<i64, String> {
        let provider = DestinationPlaylistProvider::new(self.clients, self.service_name);
        let mut counters = MigrationCounters::default();
        let mut resumed = 0;
        for row in pending {
            let Some(playlist) = playlists
                .iter()
                .find(|playlist| playlist.name == row.name && !playlist.dest_ids.is_empty())
            else {
                // Todo está transferido y no hay nada que poner en ella.
                self.drop_pending(row.item_id).await?;
                continue;
            };
            resumed += 1;
            let mut options = self.options.clone();
            // La remota de la vez anterior, si sigue existiendo; si no, la
            // regla de siempre.
            let remote = row.remote_id.as_ref().filter(|remote| {
                self.directory
                    .iter()
                    .any(|existing| &existing.playlist_id == *remote)
            });
            let directory: Vec<ExistingPlaylist> = match remote {
                Some(remote) => {
                    options.merge_existing = true;
                    vec![ExistingPlaylist {
                        playlist_id: remote.clone(),
                        name: row.name.clone(),
                    }]
                }
                None if options.merge_existing => self
                    .directory
                    .iter()
                    .filter(|existing| {
                        crate::services::playlist_migration::same_playlist_name(
                            &existing.name,
                            &row.name,
                        )
                    })
                    .cloned()
                    .collect(),
                None => Vec::new(),
            };
            let mut present = std::collections::HashMap::new();
            for existing in &directory {
                present.insert(
                    existing.playlist_id.clone(),
                    self.clients
                        .playlist_track_ids(&existing.playlist_id)
                        .await?,
                );
            }
            run_playlist_phase_with_existing_tracks(
                self.db,
                self.app,
                PlaylistPhaseJob {
                    job_id: &self.job.id,
                    destination_service: &self.job.destination_service,
                    destination_account_id: self.job.destination_account_id,
                    total_items: self.job.total_items,
                    started_at: self.started_at,
                },
                &provider,
                directory,
                vec![playlist.clone()],
                (!present.is_empty()).then_some(&present),
                &options,
                &mut counters,
            )
            .await;
            // La fila vieja solo sobra si ya hay otra con lo que ha pasado.
            sqlx::query(
                "DELETE FROM migration_items WHERE id = ?1 AND EXISTS (SELECT 1 FROM migration_items \
                 newer WHERE newer.job_id = ?2 AND newer.kind = 'playlist' \
                 AND newer.source_track_title = ?3 AND newer.id > ?1)",
            )
            .bind(row.item_id)
            .bind(&self.job.id)
            .bind(&row.name)
            .execute(self.db)
            .await
            .map_err(|e| format!("Failed to replace an unfinished playlist: {}", e))?;
        }
        Ok(resumed)
    }

    async fn drop_pending(&self, item_id: i64) -> Result<(), String> {
        sqlx::query("DELETE FROM migration_items WHERE id = ?")
            .bind(item_id)
            .execute(self.db)
            .await
            .map(|_| ())
            .map_err(|e| format!("Failed to close an unfinished playlist: {}", e))
    }
}

/// Record one mirrored playlist as a terminal `kind = 'playlist'` item (#873).
/// `source_track_id` holds the source playlist's id and the destination
/// playlist id lands in the destination columns, the same convention the album
/// and artist items follow. 0017 declares the artist column NOT NULL, and a
/// playlist has none, so it is empty.
pub async fn record_playlist_item(
    db: &sqlx::SqlitePool,
    job_id: &str,
    source_id: &str,
    name: &str,
    status: &str,
    destination_playlist_id: Option<&str>,
    error_message: Option<&str>,
) -> Result<(), String> {
    sqlx::query(
        r#"INSERT INTO migration_items (job_id, kind, source_track_id, source_track_title,
                                        source_track_artist, status, dest_track_id,
                                        destination_track_id, error_message, processed_at)
           VALUES (?, 'playlist', ?, ?, '', ?, ?, ?, ?, CURRENT_TIMESTAMP)"#,
    )
    .bind(job_id)
    .bind(source_id)
    .bind(name)
    .bind(status)
    .bind(destination_playlist_id)
    .bind(destination_playlist_id)
    .bind(error_message)
    .execute(db)
    .await
    .map(|_| ())
    .map_err(|e| format!("Failed to record migration playlist item: {}", e))
}

/// The playlist phase of a job (M08, #873): mirror each source playlist on the
/// destination through the write gateway, in the source's track order, journal
/// what the destination now holds and record one `kind = 'playlist'` item per
/// playlist with its status and error. `directory` is the destination's
/// playlist list the merge-by-name option compares against (empty when merging
/// is off). `total_items` is the job's snapshot size before this phase.
///
/// A failing playlist is reported on its item and never aborts the rest, and a
/// failed item write is logged and not counted: the phase never fails the job,
/// because every track is already transferred. Returns how many items were
/// recorded, which the caller adds to the job's total.
pub async fn run_playlist_phase<P: PlaylistWriteProvider, R: tauri::Runtime>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job_id: &str,
    destination_service: &str,
    destination_account_id: Option<i64>,
    provider: &P,
    directory: Vec<ExistingPlaylist>,
    playlists: Vec<JobPlaylist>,
    options: &MigrationOptions,
    counters: &mut MigrationCounters,
    total_items: i64,
    started_at: std::time::Instant,
) -> i64 {
    let (recorded, _failed) = run_playlist_phase_with_existing_tracks(
        db,
        app,
        PlaylistPhaseJob {
            job_id,
            destination_service,
            destination_account_id,
            total_items,
            started_at,
        },
        provider,
        directory,
        playlists,
        None,
        options,
        counters,
    )
    .await;
    recorded
}

struct PlaylistPhaseJob<'a> {
    job_id: &'a str,
    destination_service: &'a str,
    destination_account_id: Option<i64>,
    total_items: i64,
    started_at: std::time::Instant,
}

/// Playlist mirror phase with optional destination track membership map for
/// incremental add-only deduplication. Returns `(recorded_items, failed_playlists)`.
async fn run_playlist_phase_with_existing_tracks<P: PlaylistWriteProvider, R: tauri::Runtime>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job: PlaylistPhaseJob<'_>,
    provider: &P,
    mut directory: Vec<ExistingPlaylist>,
    playlists: Vec<JobPlaylist>,
    existing_tracks_by_playlist: Option<
        &std::collections::HashMap<String, std::collections::HashSet<String>>,
    >,
    options: &MigrationOptions,
    counters: &mut MigrationCounters,
) -> (i64, usize) {
    let PlaylistPhaseJob {
        job_id,
        destination_service,
        destination_account_id,
        total_items,
        started_at,
    } = job;
    let gateway = PlaylistWriteGateway::new(provider);
    let phase_total = total_items + playlists.len() as i64;
    let mut created_playlists = std::collections::HashSet::new();
    let mut recorded = 0i64;
    let mut failed_playlists = 0usize;
    let initial_directory_ids: std::collections::HashSet<String> = directory
        .iter()
        .map(|existing| existing.playlist_id.clone())
        .collect();
    for playlist in playlists {
        if playlist.dest_ids.is_empty() {
            continue;
        }
        if crate::services::session_verdict::destination_unusable(
            db,
            destination_service,
            destination_account_id,
        )
        .await
        {
            break;
        }
        let playlist_name = playlist.name.clone();
        let action = if options.merge_existing {
            "Merging"
        } else {
            "Creating"
        };
        let _ = app.emit(
            "migration-progress",
            build_migration_progress(
                started_at.elapsed().as_secs_f64(),
                job_id,
                counters.processed(),
                phase_total,
                format!("{} - {}", destination_service, playlist_name),
                format!("{} playlist '{}'...", action, playlist_name),
                "running",
                counters.completed,
                counters.failed,
                counters.skipped,
            ),
        );

        let request = PlaylistMirrorRequest {
            name: playlist_name.clone(),
            description: String::new(),
            track_ids: playlist.dest_ids.clone(),
        };
        let report = mirror_playlist_incremental(
            &gateway,
            &request,
            &directory,
            existing_tracks_by_playlist,
            PlaylistMirrorOptions {
                merge_by_name: options.merge_existing,
                chunk_size: DEFAULT_PLAYLIST_MIRROR_CHUNK,
            },
        )
        .await;

        for warning in &report.warnings {
            tracing::warn!(
                "Migration {}: playlist '{}': {}",
                job_id,
                playlist_name,
                warning
            );
        }

        if let Some(playlist_id) = &report.playlist_id {
            let candidate_ids = match existing_tracks_by_playlist {
                Some(existing_map) if report.status == PlaylistMirrorStatus::Merged => existing_map
                    .get(playlist_id)
                    .map(|present| filter_missing_playlist_tracks(&request.track_ids, present))
                    .unwrap_or_default(),
                Some(_) => {
                    let empty = std::collections::HashSet::new();
                    filter_missing_playlist_tracks(&request.track_ids, &empty)
                }
                None => request.track_ids.clone(),
            };
            let appended = &candidate_ids[..report.added_tracks.min(candidate_ids.len())];
            let origin = if created_playlists.contains(playlist_id) {
                PlaylistOrigin::CreatedEarlierByJob
            } else if initial_directory_ids.contains(playlist_id) {
                PlaylistOrigin::Preexisting
            } else {
                created_playlists.insert(playlist_id.clone());
                PlaylistOrigin::CreatedNow
            };
            journal_playlist_mirror(
                db,
                job_id,
                destination_service,
                destination_account_id,
                playlist_id,
                origin,
                appended,
            )
            .await;

            // La lista creada en esta pasada entra en el directorio para que
            // otra playlist del mismo job con el nombre equivalente se
            // fusione con ella en vez de crear un duplicado.
            if !directory
                .iter()
                .any(|existing| &existing.playlist_id == playlist_id)
            {
                directory.push(ExistingPlaylist {
                    playlist_id: playlist_id.clone(),
                    name: playlist_name.clone(),
                });
            }
        }

        if report.status == PlaylistMirrorStatus::Failed
            && crate::services::session_verdict::destination_unusable(
                db,
                destination_service,
                destination_account_id,
            )
            .await
        {
            // Lo que entró se anota para continuar desde ahí, no repetirlo.
            record_pending_playlist(
                db,
                job_id,
                &playlist.source_id,
                &playlist.name,
                report.playlist_id.as_deref(),
            )
            .await;
            break;
        }

        let remote_id = report.playlist_id.as_deref().unwrap_or("?");
        let (status, error_message) = match report.status {
            PlaylistMirrorStatus::Created => {
                tracing::info!(
                    "Migration {}: created destination playlist '{}' ({}) with {} of {} tracks",
                    job_id,
                    playlist_name,
                    remote_id,
                    report.added_tracks,
                    report.requested_tracks
                );
                ("transferred", None)
            }
            PlaylistMirrorStatus::Merged => {
                tracing::info!(
                    "Migration {}: merged into destination playlist '{}' ({}) with {} of {} tracks",
                    job_id,
                    playlist_name,
                    remote_id,
                    report.added_tracks,
                    report.requested_tracks
                );
                ("transferred", None)
            }
            PlaylistMirrorStatus::Failed => {
                failed_playlists += 1;
                let detail = match &report.error {
                    Some(error) => error.to_string(),
                    None => "no typed error".to_string(),
                };
                tracing::warn!(
                    "Migration {}: failed to mirror playlist '{}' after {} of {} tracks: {}",
                    job_id,
                    playlist_name,
                    report.added_tracks,
                    report.requested_tracks,
                    detail
                );
                (
                    "failed",
                    Some(format!(
                        "Playlist mirror failed on {} ({} of {} tracks added): {}",
                        format_destination_account_phrase(
                            Some(destination_service),
                            destination_account_id
                        ),
                        report.added_tracks,
                        report.requested_tracks,
                        detail
                    )),
                )
            }
        };

        match record_playlist_item(
            db,
            job_id,
            &playlist.source_id,
            &playlist_name,
            status,
            report.playlist_id.as_deref(),
            error_message.as_deref(),
        )
        .await
        {
            Ok(()) => {
                recorded += 1;
                if let Err(error) = counters.record(status) {
                    tracing::warn!("Migration {}: {}", job_id, error);
                }
            }
            Err(error) => {
                tracing::warn!(
                    "Migration {}: could not record playlist '{}': {}",
                    job_id,
                    playlist_name,
                    error
                );
            }
        }
    }
    (recorded, failed_playlists)
}

fn migration_runner_lock(job_id: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    static LOCKS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
    > = std::sync::OnceLock::new();
    let mut locks = LOCKS
        .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks
        .entry(job_id.to_string())
        .or_insert_with(|| std::sync::Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

async fn fail_migration_job(db: &sqlx::SqlitePool, job_id: &str, error: &str) {
    let _ = crate::db::write_or_log(
        "migration_runner_mark_failed",
        sqlx::query(
            "UPDATE migration_jobs SET status = 'failed', error_message = ?, completed_at = CURRENT_TIMESTAMP WHERE id = ? AND status IN ('pending', 'running')",
        )
        .bind(error)
        .bind(job_id)
        .execute(db),
    )
    .await;
}

/// Por qué un job con trabajo sin hacer no puede darse por completado: su
/// cuenta de destino dejó de servir a mitad.
async fn migration_stop_reason(
    db: &sqlx::SqlitePool,
    job_id: &str,
) -> Result<Option<String>, String> {
    let job: Option<(String, Option<i64>, i64, bool, i64)> = sqlx::query_as(
        "SELECT j.destination_service, j.destination_account_id, \
                (SELECT COUNT(*) FROM migration_items i WHERE i.job_id = j.id \
                   AND i.status IN ('pending', 'matched')), \
                (IFNULL(j.collections, '') LIKE '%playlists%' \
                   OR IFNULL(json_extract(j.options, '$.create_playlists'), 0)), \
                (SELECT COUNT(*) FROM migration_items i WHERE i.job_id = j.id \
                   AND i.kind = 'playlist') \
         FROM migration_jobs j WHERE j.id = ?",
    )
    .bind(job_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to read migration job {}: {}", job_id, e))?;
    let Some((service, account_id, unfinished, playlists_wanted, playlists_done)) = job else {
        return Ok(None);
    };
    // Con ítems sin hacer no se da por completado, aunque la cuenta ya haya
    // vuelto; con playlists pedidas y ninguna anotada, depende de la cuenta.
    let stopped = unfinished > 0
        || (playlists_wanted
            && playlists_done == 0
            && crate::services::session_verdict::destination_unusable(db, &service, account_id)
                .await);
    Ok(stopped.then(|| {
        format!(
            "Stopped: the {service} account stopped working. What is left stays pending; \
             retry the job once the account works."
        )
    }))
}

/// Close a running job without overwriting a cancellation that landed after
/// the runner's last poll. Returns the status that actually won the race.
async fn close_migration_job(
    db: &sqlx::SqlitePool,
    job_id: &str,
    requested_status: &str,
    total_items: i64,
    counters: &MigrationCounters,
) -> Result<String, String> {
    if requested_status == "completed" {
        if let Some(reason) = migration_stop_reason(db, job_id).await? {
            fail_migration_job(db, job_id, &reason).await;
            return Ok("failed".to_string());
        }
    }
    let result = sqlx::query(
        "UPDATE migration_jobs SET status = ?, total_items = ?, completed_items = ?, failed_items = ?, skipped_items = ?, error_message = NULL, completed_at = CURRENT_TIMESTAMP WHERE id = ? AND status = 'running'",
    )
    .bind(requested_status)
    .bind(total_items)
    .bind(counters.completed)
    .bind(counters.failed)
    .bind(counters.skipped)
    .bind(job_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to close migration job: {}", e))?;
    if result.rows_affected() == 1 {
        return Ok(requested_status.to_string());
    }
    let current: Option<(String,)> =
        sqlx::query_as("SELECT status FROM migration_jobs WHERE id = ?")
            .bind(job_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Failed to read migration close status: {}", e))?;
    match current.as_ref().map(|(status,)| status.as_str()) {
        Some("cancelled") => {
            let cancelled = sqlx::query(
                "UPDATE migration_jobs SET total_items = ?, completed_items = ?, failed_items = ?, skipped_items = ? WHERE id = ? AND status = 'cancelled'",
            )
            .bind(total_items)
            .bind(counters.completed)
            .bind(counters.failed)
            .bind(counters.skipped)
            .bind(job_id)
            .execute(db)
            .await
            .map_err(|e| format!("Failed to persist cancelled migration counters: {}", e))?;
            if cancelled.rows_affected() != 1 {
                return Err(format!(
                    "Migration job {} changed status while closing cancellation",
                    job_id
                ));
            }
            Ok("cancelled".to_string())
        }
        Some(status) => Err(format!(
            "Migration job {} could not close from status {}",
            job_id, status
        )),
        None => Err(format!(
            "Migration job {} disappeared while closing",
            job_id
        )),
    }
}

/// Resume one `running` migration from its durable rows. Terminal rows are
/// never re-executed; `pending`/`matched` rows are matched, checked against the
/// destination and written only when absent. This is the single runner used by
/// startup recovery and the retry command.
pub async fn resume_migration_job_with_gateway<
    G: TrackTransferGateway + AlbumTransferGateway + ArtistTransferGateway,
    R: tauri::Runtime,
>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job_id: &str,
    gateway: &G,
) -> Result<(), String> {
    let lock = migration_runner_lock(job_id);
    let _guard = lock.lock().await;
    resume_migration_job_locked(db, app, job_id, gateway).await
}

async fn resume_migration_job_locked<
    G: TrackTransferGateway + AlbumTransferGateway + ArtistTransferGateway,
    R: tauri::Runtime,
>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job_id: &str,
    gateway: &G,
) -> Result<(), String> {
    let result = resume_migration_job_inner(db, app, job_id, gateway).await;
    if let Ok(mut baselines) = RESUMED_BASELINES.lock() {
        baselines.remove(job_id);
    }
    if let Err(error) = &result {
        fail_migration_job(db, job_id, error).await;
        // M-08: sin un evento terminal la interfaz se quedaba en «Transferring…».
        let counts: Option<(i64, i64, i64, i64)> = sqlx::query_as(
            "SELECT total_items, completed_items, failed_items, skipped_items FROM migration_jobs WHERE id = ?",
        )
        .bind(job_id)
        .fetch_optional(db)
        .await
        .ok()
        .flatten();
        let (total, completed, failed, skipped) = counts.unwrap_or((0, 0, 0, 0));
        let _ = app.emit(
            "migration-progress",
            build_migration_progress(
                0.0,
                job_id,
                completed + failed + skipped,
                total,
                error.clone(),
                format!("Failed: {error}"),
                "failed",
                completed,
                failed,
                skipped,
            ),
        );
    }
    result
}

async fn resume_migration_job_inner<
    G: TrackTransferGateway + AlbumTransferGateway + ArtistTransferGateway,
    R: tauri::Runtime,
>(
    db: &sqlx::SqlitePool,
    app: &tauri::AppHandle<R>,
    job_id: &str,
    gateway: &G,
) -> Result<(), String> {
    let job: MigrationJob = sqlx::query_as("SELECT * FROM migration_jobs WHERE id = ?")
        .bind(job_id)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Failed to load migration job: {}", e))?
        .ok_or_else(|| format!("Migration job {} not found", job_id))?;
    if job.status != "running" {
        return Err(format!(
            "Migration job {} is not running (status: {})",
            job_id, job.status
        ));
    }
    let options: MigrationOptions = serde_json::from_str(&job.options)
        .map_err(|e| format!("Failed to parse migration options: {}", e))?;
    let items: Vec<MigrationItem> =
        sqlx::query_as("SELECT * FROM migration_items WHERE job_id = ? ORDER BY id")
            .bind(job_id)
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to load durable migration items: {}", e))?;
    let mut tracks = Vec::new();
    let mut track_ids = Vec::new();
    let mut albums = Vec::new();
    let mut album_ids = Vec::new();
    let mut artists = Vec::new();
    let mut artist_ids = Vec::new();
    for item in &items {
        match item.kind.as_str() {
            "track" => {
                tracks.push(MigrationSourceTrack {
                    external_id: item.source_track_id.clone(),
                    title: item.source_track_title.clone(),
                    artist: item.source_track_artist.clone(),
                    album: item.source_track_album.clone(),
                    duration_ms: None,
                    playlist_id: item.source_playlist_id.clone(),
                    playlist_name: item.source_playlist_name.clone(),
                });
                track_ids.push(item.id);
            }
            "album" => {
                albums.push(MigrationSourceAlbum {
                    external_id: item.source_track_id.clone(),
                    title: item.source_track_title.clone(),
                    artist: item.source_track_artist.clone(),
                    upc: None,
                    total_tracks: None,
                });
                album_ids.push(item.id);
            }
            "artist" => {
                artists.push(MigrationSourceArtist {
                    external_id: item.source_track_id.clone(),
                    name: item.source_track_title.clone(),
                });
                artist_ids.push(item.id);
            }
            // Playlist items are written terminal by the playlist phase (#873),
            // after the favorites; there is nothing to re-run for them.
            "playlist" => {}
            kind => return Err(format!("Unknown migration item kind '{}'", kind)),
        }
    }

    // New jobs persist the complete snapshot before their first write. A
    // legacy running job with a partial snapshot is historical, not safe to
    // expand from a source mirror that may have changed since it started.
    // The playlist phase appends its items after the snapshot and the job's
    // total only grows when it closes, so a job interrupted mid-phase holds
    // the snapshot plus some playlist rows.
    let total_items = items.len() as i64;
    let snapshot_items = items.iter().filter(|item| item.kind != "playlist").count() as i64;
    if total_items != job.total_items && snapshot_items != job.total_items {
        return Err(format!(
            "Migration job {} has an incomplete durable snapshot ({} of {} items)",
            job_id, total_items, job.total_items
        ));
    }

    let mut counters = migration_status_counters(&items)?;
    if let Ok(mut baselines) = RESUMED_BASELINES.lock() {
        baselines.insert(
            job_id.to_string(),
            counters.completed + counters.failed + counters.skipped,
        );
    }
    let started_at = std::time::Instant::now();
    let policy = BatchPolicy::for_destination(&job.destination_service);
    let mut cancelled = false;
    if !tracks.is_empty() {
        let run_ctx = CollectionRunContext {
            db,
            app,
            job_id,
            destination_service: &job.destination_service,
            destination_account_id: job.destination_account_id,
            options: &options,
            base_index: 0,
            total_items,
            started_at,
            policy: &policy,
        };
        cancelled |=
            run_track_collection_inner(&run_ctx, &tracks, Some(&track_ids), gateway, &mut counters)
                .await?;
    }
    if !albums.is_empty() && !cancelled {
        let run_ctx = CollectionRunContext {
            db,
            app,
            job_id,
            destination_service: &job.destination_service,
            destination_account_id: job.destination_account_id,
            options: &options,
            base_index: tracks.len() as i64,
            total_items,
            started_at,
            policy: &policy,
        };
        cancelled |= run_album_collection_inner(
            &run_ctx,
            &job.source_service,
            &albums,
            Some(&album_ids),
            gateway,
            &mut counters,
        )
        .await?;
    }
    if !artists.is_empty() && !cancelled {
        let run_ctx = CollectionRunContext {
            db,
            app,
            job_id,
            destination_service: &job.destination_service,
            destination_account_id: job.destination_account_id,
            options: &options,
            base_index: (tracks.len() + albums.len()) as i64,
            total_items,
            started_at,
            policy: &policy,
        };
        cancelled |= run_artist_collection_inner(
            &run_ctx,
            &job.source_service,
            &artists,
            Some(&artist_ids),
            gateway,
            &mut counters,
        )
        .await?;
    }

    let processed = counters.processed();
    // Las playlists pendientes las retoma quien continúa después; el cierre ya
    // no da el job por completado mientras queden.
    let pending_playlists = items
        .iter()
        .filter(|item| item.kind == "playlist" && item.status == "pending")
        .count() as i64;
    if !cancelled && processed + pending_playlists < total_items {
        return Err(format!(
            "Migration job {} still has {} non-terminal items",
            job_id,
            total_items - processed
        ));
    }
    let requested_status = if cancelled { "cancelled" } else { "completed" };
    let final_status =
        close_migration_job(db, job_id, requested_status, total_items, &counters).await?;
    let mut final_progress = build_migration_progress(
        started_at.elapsed().as_secs_f64(),
        job_id,
        processed,
        total_items,
        final_status.clone(),
        final_status.clone(),
        &final_status,
        counters.completed,
        counters.failed,
        counters.skipped,
    );
    final_progress.preexisting_count = Some(counters.preexisting);
    let _ = app.emit("migration-progress", final_progress);
    Ok(())
}

/// Resume with the production destination gateway. Startup calls this after
/// `operation_recovery` identifies the interrupted jobs.
pub async fn resume_migration_job<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    db: &sqlx::SqlitePool,
    job_id: &str,
) -> Result<(), String> {
    let job: (String, Option<i64>) = sqlx::query_as(
        "SELECT destination_service, destination_account_id FROM migration_jobs WHERE id = ?",
    )
    .bind(job_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to load migration destination: {}", e))?
    .ok_or_else(|| format!("Migration job {} not found", job_id))?;
    let clients = DestinationClients::for_destination(db, &job.0, job.1).await;
    resume_migration_job_with_gateway(db, app, job_id, &clients).await
}

/// Cancel a running migration
#[tauri::command]
pub async fn cancel_migration(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<String, String> {
    perform_cancel_migration(&state.db, &job_id).await
}

/// M-08: cancelar un job que ya no está en marcha no es un éxito; se dice por qué.
pub async fn perform_cancel_migration(
    db: &sqlx::SqlitePool,
    job_id: &str,
) -> Result<String, String> {
    let result = sqlx::query("UPDATE migration_jobs SET status = 'cancelled', completed_at = CURRENT_TIMESTAMP WHERE id = ? AND status = 'running'")
        .bind(job_id)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to cancel migration: {}", e))?;
    if result.rows_affected() == 0 {
        let status: Option<String> =
            sqlx::query_scalar("SELECT status FROM migration_jobs WHERE id = ?")
                .bind(job_id)
                .fetch_optional(db)
                .await
                .map_err(|e| format!("Failed to read migration job {}: {}", job_id, e))?;
        return Err(match status {
            Some(status) => format!(
                "Migration job {} is not running (it is {}); nothing was cancelled",
                job_id, status
            ),
            None => format!("Migration job {} not found; nothing was cancelled", job_id),
        });
    }
    Ok("Migration cancelled".to_string())
}

/// Retry non-terminal items in a migration and drive the job to a terminal state.
/// The state reset and the `running` transition are atomic; a failed write is
/// returned to the caller instead of leaving an orphaned running job (#363).
#[tauri::command]
pub async fn retry_failed_items<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: State<'_, AppState>,
    job_id: String,
) -> Result<i64, String> {
    retry_migration_core(&app, &state.db, job_id).await
}

/// Núcleo de `retry_failed_items`: los ítems y después las playlists que un
/// corte dejó pendientes.
pub async fn retry_migration_core<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    db: &sqlx::SqlitePool,
    job_id: String,
) -> Result<i64, String> {
    let job: (String, Option<i64>) = sqlx::query_as(
        "SELECT destination_service, destination_account_id FROM migration_jobs WHERE id = ?",
    )
    .bind(&job_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to load migration destination: {}", e))?
    .ok_or_else(|| format!("Migration job {} not found", job_id))?;
    let clients = DestinationClients::for_destination(db, &job.0, job.1).await;
    // A job without a stored account searched with the resolved default one.
    forget_matches(job.1.or(clients.account_id));
    // Un corte puede haber dejado el job sin llegar a sus playlists, ni a
    // anotarlas: se reconstruyen desde el origen.
    let before = load_migration_job(db, &job_id).await?;
    let wants_playlists = before.status != "completed"
        && serde_json::from_str::<MigrationOptions>(&before.options)
            .is_ok_and(|options| options.create_playlists)
        && clients.playlist_provider_name().is_some();
    let retried = retry_failed_items_with_gateway(app, db, &job_id, &clients).await?;
    if wants_playlists {
        keep_unfinished_playlists(db, &job_id).await?;
    }
    let playlists = continue_pending_playlists(app, db, &job_id, &clients).await?;
    Ok(retried + playlists)
}

/// Retry seam shared by the IPC command and fake-gateway tests. Every
/// non-terminal row is included: a snapshot failure can leave `matched` with an
/// exact destination id, and an earlier persistence failure can leave `pending`.
/// A job that was already `running` is resumed even when no row needed a reset,
/// so Re-run never leaves `running` without a runner (#363).
pub async fn retry_failed_items_with_gateway<
    G: TrackTransferGateway + AlbumTransferGateway + ArtistTransferGateway,
    R: tauri::Runtime,
>(
    app: &tauri::AppHandle<R>,
    db: &sqlx::SqlitePool,
    job_id: &str,
    gateway: &G,
) -> Result<i64, String> {
    let lock = migration_runner_lock(job_id);
    let _guard = lock.lock().await;
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("Failed to begin migration retry: {}", e))?;
    let job: (String, i64) =
        sqlx::query_as("SELECT status, total_items FROM migration_jobs WHERE id = ?")
            .bind(job_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| format!("Failed to load migration retry state: {}", e))?;
    if !matches!(
        job.0.as_str(),
        "running" | "completed" | "failed" | "cancelled"
    ) {
        return Err(format!(
            "Migration job {} cannot be retried from status {}",
            job_id, job.0
        ));
    }
    let was_running = job.0 == "running";
    // Las filas de playlist se añaden tras la instantánea: el total del job
    // puede incluirlas o no.
    let (all_items, snapshot_items): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(*), COUNT(*) FILTER (WHERE kind != 'playlist') FROM migration_items \
         WHERE job_id = ?",
    )
    .bind(job_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| format!("Failed to verify migration retry snapshot: {}", e))?;
    if all_items != job.1 && snapshot_items != job.1 {
        return Err(format!(
            "Migration job {} has an incomplete durable snapshot ({} of {} items)",
            job_id, snapshot_items, job.1
        ));
    }
    let result = sqlx::query(
        "UPDATE migration_items SET status = 'pending', error_message = NULL, processed_at = NULL WHERE job_id = ? AND kind != 'playlist' AND status IN ('pending', 'matched', 'failed')",
    )
    .bind(job_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to retry items: {}", e))?;
    let retried = result.rows_affected() as i64;
    if retried > 0 {
        let running = sqlx::query(
            "UPDATE migration_jobs SET status = 'running', completed_at = NULL, error_message = NULL WHERE id = ? AND status = ?",
        )
        .bind(job_id)
        .bind(&job.0)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("Failed to mark migration retry running: {}", e))?;
        if running.rows_affected() != 1 {
            return Err(format!(
                "Migration job {} changed status while preparing retry",
                job_id
            ));
        }
    }
    tx.commit()
        .await
        .map_err(|e| format!("Failed to commit migration retry: {}", e))?;
    // A running job always needs a runner (#363). Usually that means the rows
    // just reset to pending; when every row was already terminal, resuming
    // simply walks the durable snapshot and closes the job, so a crash between
    // the last item write and close_migration_job cannot leave it running
    // forever.
    if retried > 0 || was_running {
        resume_migration_job_locked(db, app, job_id, gateway).await?;
    }
    Ok(retried)
}

/// M07b (#426): the destination objects a job wrote, in journal order. Each
/// row carries the destination service, the account and whether the object
/// existed before the job.
#[tauri::command]
pub async fn get_migration_journal(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<Vec<JournalEntry>, String> {
    list_journal(&state.db, &job_id).await
}

/// M07b (#426): best-effort undo of what a finished job created. Only rows the
/// job created are attempted; preexisting and unknown memberships are skipped,
/// and every provider refusal or unsupported collection is reported per item.
#[tauri::command]
pub async fn undo_migration(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<UndoReport, String> {
    run_migration_undo(&state.db, &job_id).await
}

/// Estados en los que un job ya no tiene ejecutor: se puede borrar o deshacer.
fn is_terminal_migration_status(status: &str) -> bool {
    matches!(status, "completed" | "failed" | "cancelled")
}

/// Delete a migration job
#[tauri::command]
pub async fn delete_migration(
    state: State<'_, AppState>,
    job_id: String,
) -> Result<String, String> {
    perform_delete_migration(&state.db, &job_id).await
}

/// M-10: un job pendiente o en marcha no se borra (su ejecutor seguiría
/// escribiendo sin diario). Al borrar uno terminado, CASCADE se lleva sus
/// filas, su diario (y con él Undo) y sus emparejamientos manuales; la
/// confirmación de la interfaz lo dice antes.
pub async fn perform_delete_migration(
    db: &sqlx::SqlitePool,
    job_id: &str,
) -> Result<String, String> {
    let lock = migration_runner_lock(job_id);
    let _guard = lock.lock().await;
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM migration_jobs WHERE id = ?")
            .bind(job_id)
            .fetch_optional(db)
            .await
            .map_err(|e| format!("Failed to read migration job {}: {}", job_id, e))?;
    let status = status.ok_or_else(|| format!("Migration job {} not found", job_id))?;
    if !is_terminal_migration_status(&status) {
        return Err(format!(
            "Migration job {} is still {}; cancel it before deleting it",
            job_id, status
        ));
    }
    sqlx::query("DELETE FROM migration_jobs WHERE id = ?")
        .bind(job_id)
        .execute(db)
        .await
        .map_err(|e| format!("Failed to delete migration: {}", e))?;
    Ok("Migration deleted".to_string())
}

/// Prueba: undo de un job por id (mismo camino que el comando).
pub async fn perform_undo_migration(
    db: &sqlx::SqlitePool,
    job_id: &str,
) -> Result<UndoReport, String> {
    run_migration_undo(db, job_id).await
}

/// Get all migration templates
#[tauri::command]
pub async fn get_migration_templates(
    state: State<'_, AppState>,
) -> Result<Vec<MigrationTemplate>, String> {
    sqlx::query_as::<_, MigrationTemplate>("SELECT * FROM migration_templates ORDER BY name")
        .fetch_all(&state.db)
        .await
        .map_err(|e| format!("Failed to get templates: {}", e))
}

/// Optional recurring schedule settings saved on a migration template.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MigrationTemplateScheduleConfig {
    #[serde(default)]
    pub schedule_enabled: bool,
    #[serde(default)]
    pub schedule_interval_hours: Option<i64>,
    #[serde(default)]
    pub source_account_id: Option<i64>,
    #[serde(default)]
    pub destination_account_id: Option<i64>,
    #[serde(default)]
    pub playlist_ids: Option<Vec<String>>,
}

/// Save a migration template
#[tauri::command]
pub async fn save_migration_template(
    state: State<'_, AppState>,
    name: String,
    description: Option<String>,
    source_service: String,
    destination_service: String,
    options: serde_json::Value,
    schedule_enabled: Option<bool>,
    schedule_interval_hours: Option<i64>,
    source_account_id: Option<i64>,
    destination_account_id: Option<i64>,
    playlist_ids: Option<Vec<String>>,
) -> Result<i64, String> {
    let schedule = MigrationTemplateScheduleConfig {
        schedule_enabled: schedule_enabled.unwrap_or(false),
        schedule_interval_hours,
        source_account_id,
        destination_account_id,
        playlist_ids,
    };
    perform_save_migration_template_with_schedule(
        &state.db,
        &name,
        description.as_deref(),
        &source_service,
        &destination_service,
        options,
        &schedule,
    )
    .await
}

/// M-01/M-02: el preset guarda las opciones tal como las manda la interfaz
/// (contenido, todos los destinos, cuentas y «Skip not found»). Antes se
/// deserializaba a `MigrationOptions` y serde tiraba todo lo que no fueran sus
/// cinco campos. Se exige que traiga esos cinco, para que un job lo pueda usar.
pub async fn perform_save_migration_template(
    db: &sqlx::SqlitePool,
    name: &str,
    description: Option<&str>,
    source_service: &str,
    destination_service: &str,
    options: serde_json::Value,
) -> Result<i64, String> {
    perform_save_migration_template_with_schedule(
        db,
        name,
        description,
        source_service,
        destination_service,
        options,
        &MigrationTemplateScheduleConfig::default(),
    )
    .await
}

/// Persist a migration template along with optional recurring schedule settings.
pub async fn perform_save_migration_template_with_schedule(
    db: &sqlx::SqlitePool,
    name: &str,
    description: Option<&str>,
    source_service: &str,
    destination_service: &str,
    options: serde_json::Value,
    schedule: &MigrationTemplateScheduleConfig,
) -> Result<i64, String> {
    serde_json::from_value::<MigrationOptions>(options.clone())
        .map_err(|e| format!("Invalid migration template options: {}", e))?;
    let interval_hours = if schedule.schedule_enabled {
        let hours = schedule.schedule_interval_hours.unwrap_or(24);
        if hours < 1 {
            return Err(
                "Invalid schedule interval: schedule_interval_hours must be at least 1".to_string(),
            );
        }
        Some(hours)
    } else {
        match schedule.schedule_interval_hours {
            Some(hours) if hours < 1 => {
                return Err(
                    "Invalid schedule interval: schedule_interval_hours must be at least 1"
                        .to_string(),
                );
            }
            other => other,
        }
    };
    let options_json = serde_json::to_string(&options).map_err(|e| e.to_string())?;
    let playlist_ids_json = schedule
        .playlist_ids
        .as_ref()
        .filter(|ids| !ids.is_empty())
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| format!("Invalid playlist_ids: {}", e))?;

    let id: i64 = sqlx::query_scalar(
        r#"INSERT INTO migration_templates (
               name,
               description,
               source_service,
               destination_service,
               options,
               schedule_enabled,
               schedule_interval_hours,
               source_account_id,
               destination_account_id,
               playlist_ids
           )
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT(name) DO UPDATE SET
               description = excluded.description,
               source_service = excluded.source_service,
               destination_service = excluded.destination_service,
               options = excluded.options,
               schedule_enabled = excluded.schedule_enabled,
               schedule_interval_hours = excluded.schedule_interval_hours,
               source_account_id = excluded.source_account_id,
               destination_account_id = excluded.destination_account_id,
               playlist_ids = excluded.playlist_ids,
               updated_at = CURRENT_TIMESTAMP
           RETURNING id"#,
    )
    .bind(name)
    .bind(description)
    .bind(source_service)
    .bind(destination_service)
    .bind(&options_json)
    .bind(schedule.schedule_enabled)
    .bind(interval_hours)
    .bind(schedule.source_account_id)
    .bind(schedule.destination_account_id)
    .bind(&playlist_ids_json)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to save template: {}", e))?;

    Ok(id)
}

/// Run a saved scheduled migration template immediately on demand from the UI.
#[tauri::command]
pub async fn run_scheduled_migration_template_now(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    template_id: i64,
) -> Result<String, String> {
    let interval_hours: Option<i64> =
        sqlx::query_scalar("SELECT schedule_interval_hours FROM migration_templates WHERE id = ?")
            .bind(template_id)
            .fetch_optional(&state.db)
            .await
            .map_err(|e| format!("Failed to load scheduled template {}: {}", template_id, e))?
            .flatten();

    match run_migration_template_on_demand(&app, &state.db, template_id).await {
        Ok(job_id) => {
            let interval = crate::sync_scheduler::interval_duration(
                interval_hours.unwrap_or(24).max(1) as u32,
                "hours",
            );
            let next_run = std::time::SystemTime::now().checked_add(interval);
            crate::sync_scheduler::record_template_manual_run_success(template_id, next_run);
            Ok(job_id)
        }
        Err(err) => {
            crate::sync_scheduler::record_template_manual_run_failure(template_id, &err);
            Err(err)
        }
    }
}

/// Enable or pause automatic scheduling for a saved migration template.
#[tauri::command]
pub async fn set_migration_template_schedule_enabled(
    state: State<'_, AppState>,
    template_id: i64,
    enabled: bool,
) -> Result<bool, String> {
    perform_set_migration_template_schedule_enabled(&state.db, template_id, enabled).await
}

/// Core testable helper for toggling `migration_templates.schedule_enabled`.
pub async fn perform_set_migration_template_schedule_enabled(
    db: &sqlx::SqlitePool,
    template_id: i64,
    enabled: bool,
) -> Result<bool, String> {
    let result = sqlx::query(
        r#"UPDATE migration_templates
           SET schedule_enabled = ?,
               schedule_interval_hours = COALESCE(schedule_interval_hours, 24),
               updated_at = CURRENT_TIMESTAMP
           WHERE id = ?"#,
    )
    .bind(enabled)
    .bind(template_id)
    .execute(db)
    .await
    .map_err(|e| format!("Failed to update template schedule {}: {}", template_id, e))?;

    if result.rows_affected() == 0 {
        return Err(format!("Template {} not found", template_id));
    }

    Ok(enabled)
}

/// Delete a migration template
#[tauri::command]
pub async fn delete_migration_template(
    state: State<'_, AppState>,
    template_id: i64,
) -> Result<String, String> {
    sqlx::query("DELETE FROM migration_templates WHERE id = ?")
        .bind(template_id)
        .execute(&state.db)
        .await
        .map_err(|e| format!("Failed to delete template: {}", e))?;
    Ok("Template deleted".to_string())
}

/// Use a migration template (returns template details)
#[tauri::command]
pub async fn use_migration_template(
    state: State<'_, AppState>,
    template_id: i64,
) -> Result<MigrationTemplate, String> {
    sqlx::query_as::<_, MigrationTemplate>("SELECT * FROM migration_templates WHERE id = ?")
        .bind(template_id)
        .fetch_optional(&state.db)
        .await
        .map_err(|e| format!("Database error: {}", e))?
        .ok_or_else(|| format!("Template {} not found", template_id))
}

/// Search for tracks in destination service for manual matching
#[tauri::command]
pub async fn search_destination_track(
    state: State<'_, AppState>,
    service: String,
    query: String,
    account_id: Option<i64>,
) -> Result<Vec<DestinationTrackMatch>, String> {
    perform_search_destination_track(&state.db, service, query, account_id).await
}

/// Núcleo testeable de `search_destination_track`.
pub async fn perform_search_destination_track(
    db: &sqlx::SqlitePool,
    service: String,
    query: String,
    account_id: Option<i64>,
) -> Result<Vec<DestinationTrackMatch>, String> {
    // X-14: kept so a failed provider search is never reported as "no results".
    let mut provider_failure: Option<String> = None;
    // If destination is Qobuz, try real API search first
    if service.to_lowercase() == "qobuz" {
        // Get Qobuz credentials from database
        let creds: Option<(String,)> = if let Some(id) = account_id {
            sqlx::query_as(
                "SELECT a.credentials_json FROM accounts a JOIN services s ON s.id = a.service_id WHERE a.id = ? AND s.name = 'qobuz'",
            )
            .bind(id)
            .fetch_optional(db)
            .await
            .ok()
            .flatten()
        } else {
            sqlx::query_as(
                "SELECT a.credentials_json FROM accounts a JOIN services s ON s.id = a.service_id WHERE s.name = 'qobuz' AND a.is_active = 1 ORDER BY a.id DESC LIMIT 1",
            )
            .fetch_optional(db)
            .await
            .ok()
            .flatten()
        };

        if let Some((creds_json,)) = creds {
            let decrypted_json = crate::crypto::decrypt(&creds_json).unwrap_or(creds_json);
            if let Ok(creds) = serde_json::from_str::<serde_json::Value>(&decrypted_json) {
                if let Some(token) = creds.get("user_auth_token").and_then(|v| v.as_str()) {
                    // Create authenticated Qobuz client
                    let app_id = std::env::var("QOBUZ_APP_ID")
                        .unwrap_or_else(|_| crate::services::qobuz::QOBUZ_APP_ID.to_string());
                    let app_secret = std::env::var("QOBUZ_APP_SECRET").unwrap_or_default();
                    let client = crate::services::QobuzClient::new_with_token(
                        app_id,
                        app_secret,
                        token.to_string(),
                    );

                    // Search real Qobuz API
                    match client.search_track(&query, 20).await {
                        Ok(results) => {
                            tracing::info!(
                                "Qobuz search for '{}' returned {} results",
                                query,
                                results.len()
                            );
                            return Ok(results
                                .into_iter()
                                .map(|r| {
                                    let quality = r
                                        .bit_depth
                                        .map(|d| format!("{}-bit", d))
                                        .or(r.sample_rate.map(|s| format!("{:.1}kHz", s / 1000.0)));
                                    DestinationTrackMatch {
                                        track_id: r.track_id,
                                        title: r.title,
                                        artist: r.artist,
                                        album: r.album,
                                        duration_ms: r.duration_ms,
                                        quality,
                                        confidence: if r.isrc.is_some() { 0.95 } else { 0.75 },
                                    }
                                })
                                .collect());
                        }
                        Err(e) => {
                            tracing::warn!("Qobuz search failed, falling back to local: {}", e);
                            provider_failure = Some(format!("Qobuz search failed: {}", e));
                        }
                    }
                }
            }
        }
        // A successful search returned above: reaching this point without a
        // provider error means there was no token to search with.
        provider_failure.get_or_insert_with(|| {
            "Qobuz search failed: the account has no usable token. Reconnect it in Accounts."
                .to_string()
        });
    }

    // Fallback: Search our local library for tracks from the destination service
    let results: Vec<(String, String, String, Option<String>, i64, Option<String>)> =
        sqlx::query_as(
            // BD-1: the mirror keeps the track's best source, so the id returned
            // here has to be the destination service's own one, resolved from
            // track_sources instead of read off the mirrored row.
            r#"SELECT ts.service_track_id, li.title, li.artist, li.album, li.duration_ms, li.quality
           FROM library_items li
           JOIN track_sources ts ON ts.track_id = li.id
           JOIN services s ON s.id = ts.service_id
           WHERE s.name = ? AND (li.title LIKE ? OR li.artist LIKE ?)
           ORDER BY li.title LIMIT 20"#,
        )
        .bind(&service)
        .bind(format!("%{}%", query))
        .bind(format!("%{}%", query))
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to search the local library: {}", e))?;

    if let Some(failure) = provider_failure.filter(|_| results.is_empty()) {
        return Err(failure);
    }

    Ok(results
        .into_iter()
        .map(
            |(id, title, artist, album, duration, quality)| DestinationTrackMatch {
                track_id: id,
                title,
                artist,
                album,
                duration_ms: duration,
                quality,
                confidence: 0.80,
            },
        )
        .collect())
}

/// Manually match a migration item to a destination track
#[tauri::command]
pub async fn manual_match_item(
    state: State<'_, AppState>,
    item_id: i64,
    destination_track_id: String,
) -> Result<String, String> {
    let updated = sqlx::query(
        "UPDATE migration_items SET destination_track_id = ?, dest_track_id = ?, match_method = 'manual', match_confidence = 1.0, status = 'matched' WHERE id = ?"
    )
    .bind(&destination_track_id)
    .bind(&destination_track_id)
    .bind(item_id)
    .execute(&state.db)
    .await
    .map_err(|e| format!("Failed to match item: {}", e))?;
    if updated.rows_affected() == 0 {
        return Err(format!("Migration item {} no longer exists", item_id));
    }
    Ok("Item matched".to_string())
}

/// M04 (#169): página de dudosos antes de empezar. Solo devuelve los ítems
/// cuyo match automático quedó por debajo del umbral o no existe; usa el mismo
/// matcher que el job y no escribe nada.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn review_migration_candidates(
    state: State<'_, AppState>,
    source_service: String,
    destination_service: String,
    playlist_ids: Option<Vec<String>>,
    options: MigrationOptions,
    source_account_id: Option<i64>,
    destination_account_id: Option<i64>,
    offset: Option<u32>,
    limit: Option<u32>,
) -> Result<crate::services::migration_review::MigrationReviewQueue, String> {
    validate_migration_account_pair(
        &source_service,
        &destination_service,
        source_account_id,
        destination_account_id,
    )?;
    resolve_migration_account(&state.db, &source_service, source_account_id).await?;
    let effective_destination =
        resolve_migration_account(&state.db, &destination_service, destination_account_id).await?;
    let clients =
        DestinationClients::for_destination(&state.db, &destination_service, effective_destination)
            .await;
    if !clients.available() {
        return Err(match destination_account_id {
            Some(id) => format!(
                "No usable {destination_service} destination account {id} is available to review matches"
            ),
            None => format!(
                "No connected {destination_service} account is available to review matches"
            ),
        });
    }
    let request = MigrationReviewRequest {
        scope: MigrationReviewScope::new(
            source_service,
            source_account_id,
            destination_service.clone(),
            effective_destination,
        ),
        playlist_ids,
        threshold: options.match_threshold,
    };
    let page = collect_review_page(&state.db, &request, &clients, offset.unwrap_or(0), limit).await;
    ensure_destination_works(&state.db, &destination_service, effective_destination).await?;
    page
}

/// M04 (#169): acepta (`match`), omite (`skip`) o borra (`clear`) la decisión
/// de un ítem dudoso. Queda ligada a la ruta exacta origen → destino para que
/// el siguiente job la aplique sin volver a buscar.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn decide_migration_review_item(
    state: State<'_, AppState>,
    source_service: String,
    destination_service: String,
    source_account_id: Option<i64>,
    destination_account_id: Option<i64>,
    source_external_id: String,
    action: String,
    destination_track_id: Option<String>,
) -> Result<MigrationReviewDecision, String> {
    validate_migration_account_pair(
        &source_service,
        &destination_service,
        source_account_id,
        destination_account_id,
    )?;
    resolve_migration_account(&state.db, &source_service, source_account_id).await?;
    let effective_destination =
        resolve_migration_account(&state.db, &destination_service, destination_account_id).await?;
    let scope = MigrationReviewScope::new(
        source_service,
        source_account_id,
        destination_service,
        effective_destination,
    );
    if action == REVIEW_ACTION_CLEAR {
        clear_decision(&state.db, &scope, &source_external_id).await?;
        return Ok(MigrationReviewDecision {
            source_external_id,
            action: action.clone(),
            destination_track_id: None,
        });
    }
    record_decision(
        &state.db,
        NewMigrationReviewDecision {
            scope,
            source_external_id,
            action,
            destination_track_id,
        },
    )
    .await
}

#[cfg(test)]
mod migration_tests {
    use super::*;
    use crate::services::migration_journal::JournalState;
    use sqlx::sqlite::SqlitePoolOptions;

    /// Minimal schema for `DestinationClients::for_destination`: only the two
    /// tables it reads (an active account of a service and its credentials).
    async fn setup_destination_db() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("Failed to create test database");

        sqlx::query("CREATE TABLE services (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE)")
            .execute(&pool)
            .await
            .expect("Failed to create services table");

        sqlx::query(
            "CREATE TABLE accounts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                service_id INTEGER NOT NULL,
                credentials_json TEXT,
                is_active INTEGER DEFAULT 1
            )",
        )
        .execute(&pool)
        .await
        .expect("Failed to create accounts table");

        pool
    }

    // ===== #577: un ISRC exacto no prueba la identidad =====

    #[test]
    fn verified_isrc_hit_rejects_a_different_recording_and_grades_partial_agreement() {
        // Mismo caso real que #607/#577: «After Dark» y «Run River» comparten ISRC.
        assert_eq!(
            verified_isrc_hit("After Dark", "Mang Dynasty", "Run River", "Mozez"),
            None
        );
        assert_eq!(
            verified_isrc_hit("After Dark", "Mang Dynasty", "After Dark", "Mang Dynasty"),
            Some(1.0)
        );
        // Otro título del mismo artista es otra grabación: se rechaza y se
        // cae a la búsqueda por metadatos (decisión del dueño, 2026-12-11).
        assert_eq!(
            verified_isrc_hit("After Dark", "Mang Dynasty", "Run River", "Mang Dynasty"),
            None
        );
        // Mismo título con otros créditos: concuerda, sin confianza completa.
        assert_eq!(
            verified_isrc_hit("After Dark", "Mang Dynasty", "After Dark", "Mozez"),
            Some(0.9)
        );
        // Sin título que juzgar se conserva la tolerancia de siempre.
        assert_eq!(verified_isrc_hit("", "x", "Run River", "Mozez"), Some(1.0));
    }

    /// Servidor Tidal mínimo: el filtro `isrc=` devuelve siempre «Run River»
    /// (Mozez); la búsqueda de texto no encuentra nada.
    async fn spawn_duplicate_isrc_tidal() -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock");
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                    let target = raw
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("")
                        .to_string();
                    let body = if target.contains("isrc=") {
                        serde_json::json!({"items": [{
                            "id": 111, "title": "Run River", "duration": 459,
                            "isrc": "GB53R1200006", "audioQuality": "LOSSLESS",
                            "artist": {"id": 1, "name": "Mozez"},
                            "album": {"id": 2, "title": "Compilation"},
                            "trackNumber": 1
                        }]})
                    } else {
                        serde_json::json!({"items": []})
                    }
                    .to_string();
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });
        base
    }

    fn tidal_destination(base: String) -> DestinationClients {
        DestinationClients {
            account_id: None,
            qobuz: None,
            tidal: Some(
                crate::services::TidalClient::new("test-token".to_string())
                    .with_user("1".to_string(), "US".to_string())
                    .with_base_url(base),
            ),
            spotify: None,
            deezer: None,
            soundcloud: None,
            apple_music: None,
        }
    }

    #[tokio::test]
    async fn search_match_does_not_trust_an_isrc_that_returns_another_recording() {
        let clients = tidal_destination(spawn_duplicate_isrc_tidal().await);
        let outcome = clients
            .search_match(Some("GB53R1200006"), "After Dark", "Mang Dynasty")
            .await;

        assert!(
            outcome.destination_track_id.is_none(),
            "the wrong recording must not be accepted"
        );
        assert!(outcome.suggested_destination.is_none());
        assert!(
            outcome.confidence < 0.80,
            "got confidence {} via {}",
            outcome.confidence,
            outcome.method
        );
    }

    #[tokio::test]
    async fn search_match_still_gives_full_confidence_to_the_recording_that_agrees() {
        let clients = tidal_destination(spawn_duplicate_isrc_tidal().await);
        let outcome = clients
            .search_match(Some("GB53R1200006"), "Run River", "Mozez")
            .await;

        assert_eq!((outcome.confidence, outcome.method), (1.0, "isrc"));
        assert_eq!(outcome.destination_track_id.as_deref(), Some("111"));
        let suggested = outcome
            .suggested_destination
            .expect("matched candidate metadata must be retained");
        assert_eq!(suggested.track_id, "111");
        assert_eq!(suggested.title, "Run River");
        assert_eq!(suggested.artist, "Mozez");
    }

    #[test]
    fn provider_candidate_converters_preserve_metadata_and_omit_missing_fields() {
        let qobuz = qobuz_candidate(
            crate::services::qobuz::QobuzSearchResult {
                release_type: None,
                release_artist: None,
                track_id: "qb-1".to_string(),
                title: "Everything In Its Right Place".to_string(),
                artist: "Radiohead".to_string(),
                album: Some("Kid A Mnesia".to_string()),
                isrc: None,
                duration_ms: 251_000,
                bit_depth: Some(24),
                sample_rate: Some(96.0),
                version: None,
            },
            0.82,
        );
        assert_eq!(qobuz.quality.as_deref(), Some("24-bit FLAC"));
        assert_eq!(qobuz.album.as_deref(), Some("Kid A Mnesia"));
        assert_eq!(qobuz.duration_ms, 251_000);

        let tidal = tidal_candidate(
            crate::services::tidal::TidalSearchResult {
                track_id: "td-1".to_string(),
                title: "Breathe".to_string(),
                artist: "Pink Floyd".to_string(),
                album: Some("The Dark Side of the Moon".to_string()),
                isrc: None,
                duration_ms: 169_000,
                quality: Some("LOSSLESS".to_string()),
                track_number: None,
                hires: false,
                version: None,
                album_id: None,
                release_type: None,
                release_artist: None,
            },
            0.85,
        );
        assert_eq!(tidal.quality.as_deref(), Some("LOSSLESS"));

        let spotify = spotify_candidate(
            crate::services::spotify::SpotifySearchResult {
                track_id: "sp-1".to_string(),
                title: "Time".to_string(),
                artist: "Pink Floyd".to_string(),
                album: Some("The Dark Side of the Moon".to_string()),
                isrc: None,
                duration_ms: 413_000,
            },
            0.80,
        );
        assert!(spotify.quality.is_none());

        let deezer = deezer_candidate(
            crate::services::deezer::DeezerSearchResult {
                track_id: "dz-1".to_string(),
                title: "Time".to_string(),
                artist: "Pink Floyd".to_string(),
                album: Some("The Dark Side of the Moon".to_string()),
                isrc: None,
                duration_ms: 413_000,
            },
            0.80,
        );
        assert!(deezer.quality.is_none());

        let soundcloud = soundcloud_candidate(
            crate::services::soundcloud::SoundCloudSearchResult {
                track_id: "sc-1".to_string(),
                title: "Demo".to_string(),
                artist: "Indie Artist".to_string(),
                duration_ms: 185_000,
                permalink_url: None,
            },
            0.75,
        );
        assert!(soundcloud.album.is_none());
        assert!(soundcloud.quality.is_none());

        let apple = apple_music_candidate(
            crate::services::apple_music::AppleMusicSearchResult {
                track_id: "am-1".to_string(),
                title: "Time".to_string(),
                artist: "Pink Floyd".to_string(),
                album: Some("The Dark Side of the Moon".to_string()),
                isrc: None,
                duration_ms: 413_000,
            },
            0.80,
        );
        assert_eq!(apple.album.as_deref(), Some("The Dark Side of the Moon"));
        assert!(apple.quality.is_none());
    }

    // ===== M-15: one search per track across preview, review and job =====

    #[tokio::test]
    async fn search_match_asks_the_provider_once_per_track_and_account_until_retry() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let requests = std::sync::Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock");
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = requests.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = vec![0u8; 8192];
                let _ = socket.read(&mut buf).await;
                seen.fetch_add(1, Ordering::SeqCst);
                let body = r#"{"items":[]}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        let mut clients = tidal_destination(base);
        clients.account_id = Some(915_001);

        let first = clients.search_match(None, "Once Only", "M15").await;
        let after_first = requests.load(Ordering::SeqCst);
        assert!(after_first > 0, "the first pass really searches");
        assert_eq!(clients.search_match(None, "Once Only", "M15").await, first);
        assert_eq!(requests.load(Ordering::SeqCst), after_first);

        forget_matches(Some(915_001));
        clients.search_match(None, "Once Only", "M15").await;
        assert!(requests.load(Ordering::SeqCst) > after_first);
    }

    #[test]
    fn a_full_match_memory_drops_expired_then_oldest_entries() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let mut cache: std::collections::HashMap<u32, (Instant, ())> = (0..20)
            .map(|n| (n, (now - Duration::from_millis(100 - u64::from(n)), ())))
            .collect();

        evict_matches(&mut cache, 20, Duration::from_secs(60));

        assert_eq!(cache.len(), 18);
        assert!(!cache.contains_key(&0) && !cache.contains_key(&1));
    }

    // ===== M-18: speed after a resume =====

    #[test]
    fn resumed_job_speed_ignores_items_processed_before_the_restart() {
        RESUMED_BASELINES
            .lock()
            .unwrap()
            .insert("job-resumed-speed".to_string(), 90);
        let progress = build_migration_progress(
            60.0,
            "job-resumed-speed",
            100,
            110,
            String::new(),
            String::new(),
            "running",
            100,
            0,
            0,
        );
        RESUMED_BASELINES
            .lock()
            .unwrap()
            .remove("job-resumed-speed");
        assert_eq!(progress.speed, 10.0);
        assert_eq!(progress.eta, "1 min 0 s");
    }

    // ===== M00: capability matrix and gating =====

    /// M00 gating: a collection the destination does not declare must refuse
    /// to start, before any job or account lookup happens.
    #[test]
    fn migration_options_reject_playlists_for_destinations_without_support() {
        let with_playlists = MigrationOptions {
            create_playlists: true,
            ..Default::default()
        };
        assert!(validate_migration_options_supported("qobuz", &with_playlists).is_ok());
        assert!(validate_migration_options_supported("tidal", &with_playlists).is_ok());
        assert!(validate_migration_options_supported("spotify", &with_playlists).is_ok());
        assert!(
            validate_migration_options_supported("deezer", &with_playlists).is_err(),
            "deezer must not start a playlist transfer before Phase 2"
        );
        assert!(
            validate_migration_options_supported("soundcloud", &with_playlists).is_err(),
            "soundcloud must not start a playlist transfer before Phase 2"
        );
        assert!(
            validate_migration_options_supported("apple_music", &with_playlists).is_err(),
            "apple_music must not start a playlist transfer before Phase 2"
        );
        assert!(
            validate_migration_options_supported("napster", &with_playlists).is_err(),
            "an unknown destination declares nothing and starts nothing"
        );

        let favorites_only = MigrationOptions {
            create_playlists: false,
            ..Default::default()
        };
        assert!(validate_migration_options_supported("deezer", &favorites_only).is_ok());
        assert!(validate_migration_options_supported("spotify", &favorites_only).is_ok());
    }

    #[tokio::test]
    async fn playlist_reconstruction_preserves_global_legacy_scope() {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT OR IGNORE INTO services (id, name) VALUES (1, 'spotify')")
            .execute(&db)
            .await
            .unwrap();
        let a: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, email, is_active) VALUES (1, 'first@test.dev', 1) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let b: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, email, is_active) VALUES (1, 'second@test.dev', 0) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let album: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Album') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        let artist: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Artist') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        let track: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id) VALUES ('Song', ?) RETURNING id",
        )
        .bind(album)
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(track)
        .bind(artist)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 1, 'sp-song')",
        )
        .bind(track)
        .execute(&db)
        .await
        .unwrap();
        for (account, name) in [(a, "First playlist"), (b, "Second playlist")] {
            let playlist: i64 = sqlx::query_scalar(
                "INSERT INTO playlists (account_id, name, source_service) VALUES (?, ?, 'spotify') RETURNING id",
            )
            .bind(account)
            .bind(name)
            .fetch_one(&db)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 1)",
            )
            .bind(playlist)
            .bind(track)
            .execute(&db)
            .await
            .unwrap();
        }
        for (job, account) in [("legacy-global", None), ("explicit-first", Some(a))] {
            let selected: Vec<String> = sqlx::query_scalar::<_, i64>(
                "SELECT id FROM playlists WHERE source_service = 'spotify' AND (? IS NULL OR account_id = ?) ORDER BY id",
            )
            .bind(account)
            .bind(account)
            .fetch_all(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|id| id.to_string())
            .collect();
            sqlx::query(
                "INSERT INTO migration_jobs (id, source_service, destination_service, options, status, source_account_id, source_playlist_ids) VALUES (?, 'spotify', 'qobuz', '{}', 'running', ?, ?)",
            )
            .bind(job)
            .bind(account)
            .bind(serde_json::to_string(&selected).unwrap())
            .execute(&db)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO migration_items (job_id, source_track_id, source_track_title, source_track_artist, status, destination_track_id) VALUES (?, 'sp-song', 'Song', 'Artist', 'transferred', 'qb-song')",
            )
            .bind(job)
            .execute(&db)
            .await
            .unwrap();
        }
        let all = fetch_job_destination_playlists(&db, "legacy-global")
            .await
            .unwrap();
        assert_eq!(
            all.len(),
            2,
            "NULL reads both playlists, including the inactive account"
        );
        assert_eq!(all[0], ("First playlist".into(), vec!["qb-song".into()]));
        assert_eq!(all[1], ("Second playlist".into(), vec!["qb-song".into()]));
        let scoped = fetch_job_destination_playlists(&db, "explicit-first")
            .await
            .unwrap();
        assert_eq!(
            scoped,
            vec![("First playlist".into(), vec!["qb-song".into()])]
        );
        let first_id: i64 =
            sqlx::query_scalar("SELECT id FROM playlists WHERE name = 'First playlist'")
                .fetch_one(&db)
                .await
                .unwrap();
        sqlx::query("UPDATE migration_jobs SET source_playlist_ids = ? WHERE id = 'legacy-global'")
            .bind(serde_json::json!([first_id.to_string()]).to_string())
            .execute(&db)
            .await
            .unwrap();
        let selected = fetch_job_destination_playlists(&db, "legacy-global")
            .await
            .unwrap();
        assert_eq!(
            selected,
            vec![("First playlist".into(), vec!["qb-song".into()])]
        );

        // La UI arranca con `playlist_ids = undefined`: el job guarda NULL y
        // eso significa «todas las playlists de la cuenta de origen», no
        // «ninguna». Las dos consultas de la fase de playlists lo entienden y
        // el espejo crea sus ítems.
        sqlx::query(
            "INSERT INTO migration_jobs (id, source_service, destination_service, options, status, source_account_id, source_playlist_ids) VALUES ('legacy-null', 'spotify', 'qobuz', '{}', 'running', NULL, NULL)",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO migration_items (job_id, source_track_id, source_track_title, source_track_artist, status, destination_track_id) VALUES ('legacy-null', 'sp-song', 'Song', 'Artist', 'transferred', 'qb-song')",
        )
        .execute(&db)
        .await
        .unwrap();
        let null_playlists = fetch_job_destination_playlists(&db, "legacy-null")
            .await
            .unwrap();
        assert_eq!(
            null_playlists, all,
            "NULL reads every playlist of the source account"
        );
        let null_source_ids = fetch_job_playlist_source_ids(&db, "legacy-null")
            .await
            .unwrap();
        assert_eq!(null_source_ids.len(), 2, "both source playlist ids resolve");

        let app = tauri::test::mock_app();
        let provider = crate::sync::playlist_write::FakePlaylistWriteProvider::new();
        let job_playlists: Vec<JobPlaylist> = null_playlists
            .iter()
            .map(|(name, dest_ids)| JobPlaylist {
                source_id: null_source_ids
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| name.clone()),
                name: name.clone(),
                dest_ids: dest_ids.clone(),
            })
            .collect();
        let mut counters = MigrationCounters::default();
        let recorded = run_playlist_phase(
            &db,
            app.handle(),
            "legacy-null",
            "qobuz",
            None,
            &provider,
            Vec::new(),
            job_playlists,
            &MigrationOptions {
                create_playlists: true,
                ..Default::default()
            },
            &mut counters,
            0,
            std::time::Instant::now(),
        )
        .await;
        assert_eq!(recorded, 2, "both playlists reach the destination mirror");
        let playlist_items: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM migration_items WHERE job_id = 'legacy-null' AND kind = 'playlist'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(playlist_items, 2);
    }

    #[tokio::test]
    async fn playlist_reconstruction_preserves_source_occurrences_in_order() {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query("INSERT OR IGNORE INTO services (id, name) VALUES (1, 'spotify')")
            .execute(&db)
            .await
            .unwrap();
        let account: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, email, is_active) VALUES (1, 'repeat@test.dev', 1) RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let album: i64 =
            sqlx::query_scalar("INSERT INTO albums (title) VALUES ('Album') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        let artist: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES ('Artist') RETURNING id")
                .fetch_one(&db)
                .await
                .unwrap();
        let track: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, album_id) VALUES ('Song', ?) RETURNING id",
        )
        .bind(album)
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
        )
        .bind(track)
        .bind(artist)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, 1, 'sp-song')",
        )
        .bind(track)
        .execute(&db)
        .await
        .unwrap();
        let playlist: i64 = sqlx::query_scalar(
            "INSERT INTO playlists (account_id, name, source_service) VALUES (?, 'Repeated', 'spotify') RETURNING id",
        )
        .bind(account)
        .fetch_one(&db)
        .await
        .unwrap();
        for position in 1..=2 {
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
            )
            .bind(playlist)
            .bind(track)
            .bind(position)
            .execute(&db)
            .await
            .unwrap();
        }
        sqlx::query(
            "INSERT INTO migration_jobs (id, source_service, destination_service, options, status, source_account_id, source_playlist_ids) VALUES ('repeat-job', 'spotify', 'qobuz', '{}', 'running', ?, ?)",
        )
        .bind(account)
        .bind(serde_json::json!([playlist.to_string()]).to_string())
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO migration_items (job_id, source_track_id, source_track_title, source_track_artist, status, destination_track_id) VALUES ('repeat-job', 'sp-song', 'Song', 'Artist', 'transferred', 'qb-song')",
        )
        .execute(&db)
        .await
        .unwrap();

        let playlists = fetch_job_destination_playlists(&db, "repeat-job")
            .await
            .unwrap();
        assert_eq!(
            playlists,
            vec![(
                "Repeated".to_string(),
                vec!["qb-song".to_string(), "qb-song".to_string()]
            )],
            "a repeated source track must reach the mirror twice, in place"
        );
    }

    #[tokio::test]
    async fn chosen_destination_is_from_one_row_even_when_inactive() {
        let pool = setup_destination_db().await;
        sqlx::query("INSERT INTO services (id, name) VALUES (1, 'tidal'), (2, 'spotify')")
            .execute(&pool)
            .await
            .unwrap();
        let a: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, credentials_json, is_active) VALUES (1, '{\"access_token\":\"token-a\",\"user_id\":\"user-a\"}', 1) RETURNING id",
        ).fetch_one(&pool).await.unwrap();
        let b: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, credentials_json, is_active) VALUES (1, '{\"access_token\":\"token-b\",\"user_id\":\"user-b\"}', 0) RETURNING id",
        ).fetch_one(&pool).await.unwrap();
        let spotify: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, credentials_json, is_active) VALUES (2, '{\"access_token\":\"sp-b\",\"expires_at\":123456}', 1) RETURNING id",
        ).fetch_one(&pool).await.unwrap();
        let default = DestinationClients::for_destination(&pool, "tidal", None).await;
        assert!(default.available());
        assert_eq!(default.account_id, Some(a));
        let chosen = DestinationClients::for_destination(&pool, "tidal", Some(b)).await;
        assert!(chosen.available());
        assert_eq!(chosen.account_id, Some(b));
        // Exercise the selected client's token + user_id together against a
        // local listener: a mixed row would point at user-a or use token-a.
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = r#"{"uuid":"new-playlist"}"#;
            socket.write_all(format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(), body
            ).as_bytes()).await.unwrap();
            request
        });
        let playlist = chosen
            .tidal
            .unwrap()
            .with_base_url(base)
            .create_playlist("selected account", "")
            .await
            .unwrap();
        assert_eq!(playlist, "new-playlist");
        let request = server.await.unwrap();
        assert!(
            request.starts_with("POST /users/user-b/playlists"),
            "{request}"
        );
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer token-b"),
            "{request}"
        );
        assert!(
            DestinationClients::for_destination(&pool, "tidal", Some(spotify))
                .await
                .tidal
                .is_none()
        );
        let chosen_spotify =
            DestinationClients::for_destination(&pool, "spotify", Some(spotify)).await;
        assert_eq!(chosen_spotify.account_id, Some(spotify));
        assert_eq!(chosen_spotify.spotify.unwrap().expires_at, 123456);
    }

    #[tokio::test]
    async fn test_apple_music_destination_requires_both_tokens() {
        let pool = setup_destination_db().await;
        sqlx::query("INSERT INTO services (id, name) VALUES (7, 'apple_music')")
            .execute(&pool)
            .await
            .expect("insert service");
        // developer_token only: not enough to talk to the API.
        sqlx::query(
            "INSERT INTO accounts (service_id, credentials_json, is_active)
             VALUES (7, ?, 1)",
        )
        .bind(serde_json::json!({ "developer_token": "dev-token" }).to_string())
        .execute(&pool)
        .await
        .expect("insert account");

        let clients = DestinationClients::for_destination(&pool, "apple_music", None).await;
        assert!(
            clients.apple_music.is_none(),
            "an account without music_user_token must not produce a client"
        );
        assert!(!clients.available());
    }

    #[tokio::test]
    async fn test_collect_migration_audit_reports_missing_tables() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("Failed to create test database");

        sqlx::query("CREATE TABLE _sqlx_migrations (version BIGINT PRIMARY KEY)")
            .execute(&pool)
            .await
            .expect("Failed to create _sqlx_migrations table");

        sqlx::query("INSERT INTO _sqlx_migrations (version) VALUES (30)")
            .execute(&pool)
            .await
            .expect("Failed to insert migration version");

        let report = collect_migration_audit(&pool)
            .await
            .expect("Expected migration audit to succeed with missing tables");

        assert_eq!(report.schema_version, 30);
        assert!(!report.schema_ok);
        assert!(report.missing_tables.contains(&"services".to_string()));
        assert!(report.missing_tables.contains(&"accounts".to_string()));
        assert!(report.summary.contains("incomplete"));
    }

    /// #863: the dry-run event carries real compared/total counters, a
    /// percentage and an ETA derived from the observed pace.
    #[test]
    fn test_build_preview_progress_reports_compared_total_percent_and_eta() {
        // 250 of 1000 tracks compared in 50 s -> 25 %, 750 left at 0.2 s each
        // -> 150 s remaining.
        let progress = build_preview_progress(50.0, 250, 1000);
        assert_eq!(progress.compared, 250);
        assert_eq!(progress.total, 1000);
        assert_eq!(progress.percent, 25.0);
        assert_eq!(progress.eta_seconds, Some(150));

        // Before the first comparison there is no pace, hence no ETA.
        let started = build_preview_progress(0.0, 0, 1000);
        assert_eq!(started.percent, 0.0);
        assert_eq!(started.eta_seconds, None);

        // Done: nothing left to wait for. An empty selection never divides by 0.
        assert_eq!(build_preview_progress(80.0, 1000, 1000).eta_seconds, None);
        assert_eq!(build_preview_progress(0.0, 0, 0).percent, 0.0);

        // The wire names the UI listens to.
        let json = serde_json::to_value(&progress).expect("payload serializes");
        assert_eq!(json["compared"], 250);
        assert_eq!(json["total"], 1000);
        assert_eq!(json["eta_seconds"], 150);
    }

    #[test]
    fn test_preview_progress_throttle_reports_every_batch_and_the_last_track() {
        let reported: Vec<i64> = (1..=12)
            .filter(|compared| should_emit_preview_progress(*compared, 12))
            .collect();
        assert_eq!(reported, vec![5, 10, 12]);
        assert!(!should_emit_preview_progress(0, 0));
        assert!(should_emit_preview_progress(1, 1));
    }

    fn preview_test_track(
        external_id: &str,
        title: &str,
        artist: &str,
        playlist: Option<(&str, &str)>,
    ) -> MigrationSourceTrack {
        MigrationSourceTrack {
            external_id: external_id.to_string(),
            title: title.to_string(),
            artist: artist.to_string(),
            album: None,
            duration_ms: None,
            playlist_id: playlist.map(|(id, _)| id.to_string()),
            playlist_name: playlist.map(|(_, name)| name.to_string()),
        }
    }

    #[tokio::test]
    async fn test_resolve_preview_tracks_enforces_bounded_concurrency() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let tracks: Vec<MigrationSourceTrack> = (0..12)
            .map(|i| preview_test_track(&format!("src-{i}"), &format!("Track {i}"), "Artist", None))
            .collect();
        let empty_map = std::collections::HashMap::new();
        let empty_skips = std::collections::HashSet::new();
        let lookups = PreviewLocalLookups {
            isrc_map: &empty_map,
            local_dest_matches: &empty_map,
            manual_matches: &empty_map,
            review_skips: &empty_skips,
            match_threshold: 0.8,
        };
        let policy = BatchPolicy::for_tests(50, 3);
        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let mut progress_events: Vec<(i64, i64)> = Vec::new();

        let result = resolve_preview_tracks(
            &tracks,
            &lookups,
            &policy,
            || false,
            |_, _, _| None,
            |_, title, _| {
                let in_flight = Arc::clone(&in_flight);
                let max_in_flight = Arc::clone(&max_in_flight);
                async move {
                    let current = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    max_in_flight.fetch_max(current, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                    in_flight.fetch_sub(1, Ordering::SeqCst);
                    (1.0, "isrc", Some(format!("dest-{title}")), None)
                }
            },
            |compared, total| progress_events.push((compared, total)),
        )
        .await
        .expect("preview should succeed");

        let peak = max_in_flight.load(Ordering::SeqCst);
        assert!(
            peak >= 2 && peak <= 3,
            "expected bounded concurrency in 2..=3, got peak={peak}"
        );
        assert_eq!(result.total_tracks, 12);
        assert_eq!(result.matched_tracks, 12);
        assert_eq!(result.unmatched_tracks, 0);
        assert_eq!(progress_events, vec![(5, 12), (10, 12), (12, 12)]);
    }

    #[tokio::test]
    async fn test_resolve_preview_tracks_deduplicates_across_playlists_and_skips_local() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let tracks = vec![
            preview_test_track("skip-1", "Skipped", "Artist", Some(("pl-1", "One"))),
            preview_test_track("manual-1", "Manual", "Artist", Some(("pl-1", "One"))),
            preview_test_track("local-1", "Local", "Artist", Some(("pl-1", "One"))),
            preview_test_track("cached-1", "Cached", "Artist", Some(("pl-1", "One"))),
            // Uncached matched track duplicated across 3 playlists (same ISRC/title/artist).
            preview_test_track("dup-a", "Shared Hit", "Band", Some(("pl-1", "One"))),
            preview_test_track("dup-b", "Shared Hit", "Band", Some(("pl-2", "Two"))),
            preview_test_track("dup-c", "Shared Hit", "Band", Some(("pl-3", "Three"))),
            // Uncached failed lookup duplicated across 2 playlists (must still only search once).
            preview_test_track("fail-a", "Permanent Err", "Band", Some(("pl-2", "Two"))),
            preview_test_track("fail-b", "Permanent Err", "Band", Some(("pl-3", "Three"))),
        ];

        let mut isrc_map = std::collections::HashMap::new();
        for id in ["dup-a", "dup-b", "dup-c"] {
            isrc_map.insert(id.to_string(), "USRC17607839".to_string());
        }
        let mut local_dest_matches = std::collections::HashMap::new();
        local_dest_matches.insert("local-1".to_string(), "dest-local".to_string());
        let mut manual_matches = std::collections::HashMap::new();
        manual_matches.insert("manual-1".to_string(), "dest-manual".to_string());
        let mut review_skips = std::collections::HashSet::new();
        review_skips.insert("skip-1".to_string());

        let lookups = PreviewLocalLookups {
            isrc_map: &isrc_map,
            local_dest_matches: &local_dest_matches,
            manual_matches: &manual_matches,
            review_skips: &review_skips,
            match_threshold: 0.8,
        };
        let policy = BatchPolicy::for_tests(50, 4);
        let remote_calls = Arc::new(AtomicUsize::new(0));
        let mut progress_events: Vec<(i64, i64)> = Vec::new();

        let result = resolve_preview_tracks(
            &tracks,
            &lookups,
            &policy,
            || false,
            |_, title, _| {
                if title == "Cached" {
                    Some((1.0, "isrc", Some("dest-cached".to_string()), None))
                } else {
                    None
                }
            },
            |_, title, _| {
                let remote_calls = Arc::clone(&remote_calls);
                async move {
                    remote_calls.fetch_add(1, Ordering::SeqCst);
                    if title == "Shared Hit" {
                        (1.0, "isrc", Some("dest-shared".to_string()), None)
                    } else {
                        (
                            0.0,
                            "none",
                            None,
                            Some("HTTP 404 track not found".to_string()),
                        )
                    }
                }
            },
            |compared, total| progress_events.push((compared, total)),
        )
        .await
        .expect("preview should succeed");

        assert_eq!(
            remote_calls.load(Ordering::SeqCst),
            2,
            "local/cached tracks skip remote and duplicates share one remote lookup"
        );
        assert_eq!(result.total_tracks, 9);
        assert_eq!(result.matched_tracks, 6);
        assert_eq!(result.unmatched_tracks, 3);

        // Progress must be strictly monotonic, emit when crossing PREVIEW_PROGRESS_EVERY (5),
        // and finish at preview_total (9).
        assert!(progress_events.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(progress_events
            .iter()
            .any(|(c, _)| *c >= PREVIEW_PROGRESS_EVERY && *c < 9));
        assert_eq!(progress_events.last(), Some(&(9, 9)));

        // Playlist totals match occurrences and preserve first-seen order.
        let summary: Vec<(&str, i64, i64)> = result
            .playlists
            .iter()
            .map(|p| (p.id.as_str(), p.track_count, p.matched_count))
            .collect();
        assert_eq!(
            summary,
            vec![("pl-1", 5, 4), ("pl-2", 2, 1), ("pl-3", 2, 1)]
        );
    }

    #[tokio::test]
    async fn test_resolve_preview_tracks_respects_preview_registration_cancellation() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let tracks: Vec<MigrationSourceTrack> = (0..20)
            .map(|i| preview_test_track(&format!("src-{i}"), &format!("Track {i}"), "Artist", None))
            .collect();
        let empty_map = std::collections::HashMap::new();
        let empty_skips = std::collections::HashSet::new();
        let lookups = PreviewLocalLookups {
            isrc_map: &empty_map,
            local_dest_matches: &empty_map,
            manual_matches: &empty_map,
            review_skips: &empty_skips,
            match_threshold: 0.8,
        };
        let policy = BatchPolicy::for_tests(50, 2);
        let registration = PreviewRegistration::new("test-concurrent-preview-cancel".to_string());
        let remote_calls = Arc::new(AtomicUsize::new(0));

        let outcome = resolve_preview_tracks(
            &tracks,
            &lookups,
            &policy,
            || registration.cancelled(),
            |_, _, _| None,
            |_, title, _| {
                let remote_calls = Arc::clone(&remote_calls);
                async move {
                    if remote_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                        let _ =
                            cancel_migration_preview("test-concurrent-preview-cancel".to_string())
                                .await;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    (1.0, "isrc", Some(format!("dest-{title}")), None)
                }
            },
            |_, _| {},
        )
        .await;

        assert_eq!(outcome.err().as_deref(), Some(PREVIEW_CANCELLED));
        assert!(
            remote_calls.load(Ordering::SeqCst) < tracks.len(),
            "cancellation should stop launching remaining uncached lookups"
        );
    }

    #[tokio::test]
    async fn test_resolve_preview_tracks_preserves_first_seen_playlist_order_out_of_order() {
        let tracks = vec![
            preview_test_track("t1", "Slow", "Artist", Some(("pl-c", "Charlie"))),
            preview_test_track("t2", "Medium", "Artist", Some(("pl-a", "Alpha"))),
            preview_test_track("t3", "Fast", "Artist", Some(("pl-b", "Bravo"))),
        ];
        let empty_map = std::collections::HashMap::new();
        let empty_skips = std::collections::HashSet::new();
        let lookups = PreviewLocalLookups {
            isrc_map: &empty_map,
            local_dest_matches: &empty_map,
            manual_matches: &empty_map,
            review_skips: &empty_skips,
            match_threshold: 0.8,
        };
        let policy = BatchPolicy::for_tests(50, 3);

        let result = resolve_preview_tracks(
            &tracks,
            &lookups,
            &policy,
            || false,
            |_, _, _| None,
            |_, title, _| async move {
                let delay_ms = match title.as_str() {
                    "Slow" => 40,
                    "Medium" => 20,
                    _ => 1,
                };
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                (1.0, "isrc", Some(format!("dest-{title}")), None)
            },
            |_, _| {},
        )
        .await
        .expect("preview should succeed");

        let order: Vec<(&str, &str, i64, i64)> = result
            .playlists
            .iter()
            .map(|p| {
                (
                    p.id.as_str(),
                    p.name.as_str(),
                    p.track_count,
                    p.matched_count,
                )
            })
            .collect();
        assert_eq!(
            order,
            vec![
                ("pl-c", "Charlie", 1, 1),
                ("pl-a", "Alpha", 1, 1),
                ("pl-b", "Bravo", 1, 1),
            ]
        );
    }

    #[tokio::test]
    async fn test_resolve_preview_tracks_retries_transient_search_errors() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let tracks = vec![preview_test_track("t1", "Flaky", "Artist", None)];
        let empty_map = std::collections::HashMap::new();
        let empty_skips = std::collections::HashSet::new();
        let lookups = PreviewLocalLookups {
            isrc_map: &empty_map,
            local_dest_matches: &empty_map,
            manual_matches: &empty_map,
            review_skips: &empty_skips,
            match_threshold: 0.8,
        };
        let policy = BatchPolicy::for_tests(50, 3);
        let attempts = Arc::new(AtomicUsize::new(0));

        let result = resolve_preview_tracks(
            &tracks,
            &lookups,
            &policy,
            || false,
            |_, _, _| None,
            |_, _, _| {
                let attempts = Arc::clone(&attempts);
                async move {
                    if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                        (
                            0.0,
                            "none",
                            None,
                            Some("Qobuz API error (429): rate limit".to_string()),
                        )
                    } else {
                        (1.0, "isrc", Some("dest-1".to_string()), None)
                    }
                }
            },
            |_, _| {},
        )
        .await
        .expect("preview should succeed after transient retry");

        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert_eq!(result.matched_tracks, 1);
    }

    #[tokio::test]
    async fn test_resolve_preview_tracks_concurrent_latency_speedup_over_sequential() {
        let tracks: Vec<MigrationSourceTrack> = (0..15)
            .map(|i| {
                preview_test_track(&format!("bench-{i}"), &format!("Track {i}"), "Artist", None)
            })
            .collect();
        let empty_map = std::collections::HashMap::new();
        let empty_skips = std::collections::HashSet::new();
        let lookups = PreviewLocalLookups {
            isrc_map: &empty_map,
            local_dest_matches: &empty_map,
            manual_matches: &empty_map,
            review_skips: &empty_skips,
            match_threshold: 0.8,
        };
        let per_track_latency = std::time::Duration::from_millis(20);

        // Baseline ("before"): sequential per-track search + 20 ms sleep.
        let sequential_start = std::time::Instant::now();
        for _ in &tracks {
            tokio::time::sleep(per_track_latency).await;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let sequential_elapsed = sequential_start.elapsed();

        // New ("after"): bounded concurrent resolution with destination policy (spotify = 5).
        let policy = BatchPolicy::for_destination("spotify");
        let concurrent_start = std::time::Instant::now();
        let result = resolve_preview_tracks(
            &tracks,
            &lookups,
            &policy,
            || false,
            |_, _, _| None,
            |_, title, _| async move {
                tokio::time::sleep(per_track_latency).await;
                (1.0, "isrc", Some(format!("dest-{title}")), None)
            },
            |_, _| {},
        )
        .await
        .expect("concurrent preview should succeed");
        let concurrent_elapsed = concurrent_start.elapsed();

        assert_eq!(result.matched_tracks, 15);
        assert!(
            concurrent_elapsed * 3 < sequential_elapsed,
            "expected at least 3x latency speedup: concurrent={concurrent_elapsed:?}, sequential={sequential_elapsed:?}"
        );
    }

    #[test]
    fn test_build_migration_progress_derives_percent_speed_and_eta() {
        // 25 of 100 items processed in 60 s -> 25 %, 25 items/min, 75 items left
        // -> 75 / 25 * 60 = 180 s remaining.
        let progress = build_migration_progress(
            60.0,
            "job-1",
            25,
            100,
            "Queen - Bohemian Rhapsody".to_string(),
            "Transferring Bohemian Rhapsody".to_string(),
            "running",
            20,
            3,
            2,
        );

        assert_eq!(progress.current_item, 25);
        assert_eq!(progress.total_items, 100);
        assert_eq!(progress.status, "running");
        assert_eq!(progress.percent, 25.0);
        assert_eq!(progress.speed, 25.0);
        assert_eq!(progress.eta, "3 min 0 s");
        assert_eq!(progress.current_action, "Transferring Bohemian Rhapsody");
    }

    /// M06 (#171): the per-batch event carries this batch's creados,
    /// existentes, fallidos y omitidos, alongside the job's running totals.
    #[test]
    fn test_batch_progress_carries_the_batch_outcomes() {
        let counters = MigrationCounters {
            completed: 10,
            failed: 2,
            skipped: 1,
            preexisting: 3,
        };
        let batch = BatchOutcomes {
            created: 4,
            preexisting: 1,
            failed: 2,
            skipped: 1,
        };
        let progress = batch_progress(
            std::time::Instant::now(),
            "job-1",
            "track",
            "Queen - Bohemian Rhapsody".to_string(),
            50,
            30_000,
            2,
            600,
            &batch,
            &counters,
        );

        assert_eq!(progress.batch_index, Some(2));
        assert_eq!(progress.batch_total, Some(600));
        assert_eq!(progress.batch_created, Some(4));
        assert_eq!(progress.batch_preexisting, Some(1));
        assert_eq!(progress.preexisting_count, Some(3));
        assert_eq!(progress.batch_failed, Some(2));
        assert_eq!(progress.batch_skipped, Some(1));
        assert_eq!(progress.completed_count, 10);
        assert_eq!(progress.current_kind.as_deref(), Some("track"));
        assert!(progress.current_action.contains("4 created"));

        let json = serde_json::to_value(&progress).expect("payload must serialize");
        assert_eq!(json["batch_created"], serde_json::json!(4));
        assert_eq!(json["batch_skipped"], serde_json::json!(1));
    }

    /// M07a (#425): a playlist the job created is journaled alone (deleting it
    /// undoes its tracks), a merge into a preexisting one journals the
    /// appended tracks with unknown preexistence, and a merge into a playlist
    /// the job created earlier adds nothing.
    #[tokio::test]
    async fn playlist_mirror_journal_separates_created_and_merged_playlists() {
        use crate::services::migration_journal::{list_journal, prepare_undo};

        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        let account: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, email) SELECT id, 'dest@test.dev' FROM services WHERE name = 'qobuz' RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO migration_jobs (id, source_service, destination_service, options, status, destination_account_id) VALUES ('pl-job', 'spotify', 'qobuz', '{}', 'completed', ?)",
        )
        .bind(account)
        .execute(&db)
        .await
        .unwrap();
        let tracks = vec!["t-1".to_string(), "t-2".to_string()];

        for (playlist, origin) in [
            ("created", PlaylistOrigin::CreatedNow),
            ("created", PlaylistOrigin::CreatedEarlierByJob),
            ("users", PlaylistOrigin::Preexisting),
        ] {
            journal_playlist_mirror(
                &db,
                "pl-job",
                "qobuz",
                Some(account),
                playlist,
                origin,
                &tracks,
            )
            .await;
        }

        let rows: Vec<_> = list_journal(&db, "pl-job")
            .await
            .unwrap()
            .into_iter()
            .map(|e| {
                (
                    e.collection,
                    e.container_id,
                    e.destination_id,
                    e.preexistence,
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    JournalCollection::Playlists,
                    None,
                    "created".to_string(),
                    Preexistence::Created
                ),
                (
                    JournalCollection::Playlists,
                    None,
                    "users".to_string(),
                    Preexistence::Preexisting
                ),
                (
                    JournalCollection::PlaylistTracks,
                    Some("users".to_string()),
                    "t-1".to_string(),
                    Preexistence::Unknown
                ),
                (
                    JournalCollection::PlaylistTracks,
                    Some("users".to_string()),
                    "t-2".to_string(),
                    Preexistence::Unknown
                ),
            ]
        );
        let plan = prepare_undo(&db, "pl-job").await.unwrap();
        let planned: Vec<_> = plan
            .to_undo
            .iter()
            .map(|e| e.destination_id.as_str())
            .collect();
        assert_eq!(planned, vec!["created"]);
    }

    // ===== M07b (#426): journal and undo IPC =====

    async fn setup_journal_ipc_db() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("Failed to create test database");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("Failed to migrate test database");
        pool
    }

    fn mock_journal_app(pool: sqlx::SqlitePool) -> tauri::App<tauri::test::MockRuntime> {
        use tauri::Manager;

        let app = tauri::test::mock_app();
        app.manage(crate::AppState {
            db: pool,
            worker_state: crate::worker::DownloadWorkerState::new(2),
            enrichment_state: crate::EnrichmentWorkerState::new(),
            concurrency_manager: std::sync::Arc::new(crate::services::ConcurrencyManager::new()),
            identity_duplicates_cache: Default::default(),
            storage_stats_cache: Default::default(),
            local_sync_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            local_sync_running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        app
    }

    async fn seed_journal_job(
        pool: &sqlx::SqlitePool,
        status: &str,
        with_destination_account: bool,
        credentials_json: Option<&str>,
    ) -> Option<i64> {
        let account: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, credentials_json, email)
             SELECT id, ?, 'dest@test.dev' FROM services WHERE name = 'qobuz' RETURNING id",
        )
        .bind(credentials_json)
        .fetch_one(pool)
        .await
        .expect("destination account");
        let destination_account_id = with_destination_account.then_some(account);
        sqlx::query(
            "INSERT INTO migration_jobs
                 (id, source_service, destination_service, options, status, destination_account_id)
             VALUES ('ipc-job', 'spotify', 'qobuz', '{}', ?, ?)",
        )
        .bind(status)
        .bind(destination_account_id)
        .execute(pool)
        .await
        .expect("migration job");
        destination_account_id
    }

    async fn record_ipc_entries(pool: &sqlx::SqlitePool, account: Option<i64>) {
        for (destination_id, preexistence) in [
            ("qb-created", Preexistence::Created),
            ("qb-owned", Preexistence::Preexisting),
        ] {
            record_journal_entry(
                pool,
                &NewJournalEntry {
                    job_id: "ipc-job",
                    item_id: None,
                    destination_service: "qobuz",
                    destination_account_id: account,
                    collection: JournalCollection::Tracks,
                    container_id: None,
                    destination_id,
                    preexistence,
                },
            )
            .await
            .expect("journal entry");
        }
    }

    #[tokio::test]
    async fn get_migration_journal_ipc_lists_destination_account_and_preexistence() {
        use tauri::Manager;

        let db = setup_journal_ipc_db().await;
        let account = seed_journal_job(&db, "completed", true, Some("{}"))
            .await
            .expect("destination account");
        record_ipc_entries(&db, Some(account)).await;
        let app = mock_journal_app(db);

        let entries = get_migration_journal(app.state::<crate::AppState>(), "ipc-job".to_string())
            .await
            .expect("journal IPC");
        assert_eq!(entries.len(), 2);
        assert!(entries
            .iter()
            .all(|entry| entry.destination_service == "qobuz"
                && entry.destination_account_id == Some(account)));
        assert_eq!(entries[0].destination_id, "qb-created");
        assert_eq!(entries[0].preexistence, Preexistence::Created);
        assert_eq!(entries[1].destination_id, "qb-owned");
        assert_eq!(entries[1].preexistence, Preexistence::Preexisting);
    }

    #[tokio::test]
    async fn undo_migration_ipc_reports_errors_without_writing_the_journal() {
        use tauri::Manager;

        // (caso, estado del job, credenciales, fragmento del error)
        let cases: [(&str, &str, Option<&str>, &str); 2] = [
            (
                "job en curso",
                "running",
                Some(r#"{"user_auth_token":"test-token"}"#),
                "still running",
            ),
            ("cliente no disponible", "completed", None, "unavailable"),
        ];

        for (label, status, credentials, expected) in cases {
            let db = setup_journal_ipc_db().await;
            let account = seed_journal_job(&db, status, true, credentials)
                .await
                .expect("destination account");
            record_ipc_entries(&db, Some(account)).await;
            let app = mock_journal_app(db.clone());

            let error = undo_migration(app.state::<crate::AppState>(), "ipc-job".to_string())
                .await
                .expect_err("un undo imposible no puede fingir una retirada");
            assert!(
                error.contains(expected),
                "caso {label}: unexpected error: {error}"
            );

            let states: Vec<JournalState> = list_journal(&db, "ipc-job")
                .await
                .unwrap()
                .into_iter()
                .map(|entry| entry.state)
                .collect();
            assert_eq!(
                states,
                vec![JournalState::Active, JournalState::Active],
                "caso {label}: el undo fallido no escribe el journal"
            );
        }
    }

    #[test]
    fn destination_account_phrase_uses_plain_language_without_debug_syntax() {
        let selected_tidal = format_destination_account_phrase(Some("tidal"), Some(11));
        assert_eq!(selected_tidal, "the selected tidal account");
        assert!(!selected_tidal.contains("Some("));
        assert!(!selected_tidal.contains("11"));

        let default_tidal = format_destination_account_phrase(Some("tidal"), None);
        assert_eq!(default_tidal, "the default tidal account");
        assert!(!default_tidal.contains("None"));

        let selected_generic = format_destination_account_phrase(None, Some(11));
        assert_eq!(selected_generic, "the selected destination account");
        assert!(!selected_generic.contains("Some("));

        let default_generic = format_destination_account_phrase(None, None);
        assert_eq!(default_generic, "the default destination account");
        assert!(!default_generic.contains("None"));
    }

    #[test]
    fn journal_collection_display_labels_avoid_pascal_case_enum_names() {
        let cases = [
            (JournalCollection::Tracks, "favorite track"),
            (JournalCollection::Albums, "favorite album"),
            (JournalCollection::Artists, "followed artist"),
            (JournalCollection::Playlists, "playlist"),
            (JournalCollection::PlaylistTracks, "playlist track"),
        ];

        for (collection, expected) in cases {
            let label = collection.display_label();
            assert_eq!(label, expected);
            let error = format!("qobuz does not allow removing {} items", label);
            assert!(!error.contains("Tracks"));
            assert!(!error.contains("Albums"));
            assert!(!error.contains("Artists"));
            assert!(!error.contains("Playlists"));
            assert!(!error.contains("PlaylistTracks"));
        }
    }

    #[tokio::test]
    async fn unavailable_destination_client_errors_omit_debug_option_syntax() {
        let selected_clients = DestinationClients {
            account_id: Some(11),
            qobuz: None,
            tidal: None,
            spotify: None,
            deezer: None,
            soundcloud: None,
            apple_music: None,
        };
        let default_clients = DestinationClients {
            account_id: None,
            qobuz: None,
            tidal: None,
            spotify: None,
            deezer: None,
            soundcloud: None,
            apple_music: None,
        };

        for clients in [&selected_clients, &default_clients] {
            let (_, _, _, match_err) = clients.match_track(None, "Song", "Artist").await;
            let fav_err = clients.add_favorite("track-1").await.unwrap_err();
            let album_err = clients.write_album("album-1").await.unwrap_err();
            let artist_err = clients.write_artist("artist-1").await.unwrap_err();

            for msg in [match_err.unwrap(), fav_err, album_err, artist_err] {
                assert!(msg.contains("client unavailable"), "unexpected: {msg}");
                assert!(!msg.contains("Some("), "leaked Some(): {msg}");
                assert!(!msg.contains("None"), "leaked None: {msg}");
                assert!(!msg.contains("11"), "leaked numeric id: {msg}");
            }
        }
    }

    #[test]
    fn validate_requested_collections_allows_standalone_playlists_and_enforces_phase2_gates() {
        for supported in ["qobuz", "tidal", "spotify"] {
            let parsed =
                validate_requested_collections(supported, Some(&["playlists".to_string()]))
                    .unwrap_or_else(|e| {
                        panic!("{supported} should allow standalone playlists: {e}")
                    });
            assert_eq!(parsed, vec![MigrationCollection::Playlists]);
        }
        for phase2 in ["deezer", "soundcloud", "apple_music"] {
            let err = validate_requested_collections(phase2, Some(&["playlists".to_string()]))
                .expect_err(&format!("{phase2} must reject playlists until Phase 2"));
            assert!(
                err.contains("does not support") && err.contains("playlists"),
                "unexpected error for {phase2}: {err}"
            );
        }
    }

    /// Minimal loopback HTTP responder for Spotify playlist write/list tests.
    async fn spawn_spotify_mock<F>(handler: F) -> (String, tokio::task::JoinHandle<()>)
    where
        F: Fn(&str, &str, &str) -> (u16, String) + Send + Sync + 'static,
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = std::sync::Arc::new(handler);
        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let handler = std::sync::Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let mut header_end = None;
                    let mut content_length = 0usize;
                    loop {
                        let n = match stream.read(&mut chunk).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        buf.extend_from_slice(&chunk[..n]);
                        if header_end.is_none() {
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                header_end = Some(pos + 4);
                                let headers_str = String::from_utf8_lossy(&buf[..pos]);
                                for line in headers_str.lines() {
                                    if let Some((k, v)) = line.split_once(':') {
                                        if k.eq_ignore_ascii_case("content-length") {
                                            content_length = v.trim().parse().unwrap_or(0);
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(end) = header_end {
                            if buf.len() >= end + content_length {
                                break;
                            }
                        }
                    }
                    let Some(end) = header_end else { return };
                    let head = String::from_utf8_lossy(&buf[..end]);
                    let first_line = head.lines().next().unwrap_or_default();
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or_default();
                    let path = parts.next().unwrap_or_default();
                    let body = String::from_utf8_lossy(&buf[end..end + content_length]).to_string();
                    let (status, resp_body) = handler(method, path, &body);
                    let response = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                        resp_body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn spotify_destination_clients_create_and_chunk_playlist_items_above_100() {
        let recorded_creates =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
        let recorded_batches =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<String>>::new()));
        let creates_ref = std::sync::Arc::clone(&recorded_creates);
        let batches_ref = std::sync::Arc::clone(&recorded_batches);

        let (base, server) = spawn_spotify_mock(move |method, path, body| {
            if method == "POST" && path == "/me/playlists" {
                let parsed: serde_json::Value = serde_json::from_str(body).unwrap();
                creates_ref.lock().unwrap().push(parsed);
                (201, r#"{"id":"sp-pl-created"}"#.to_string())
            } else if method == "POST" && path == "/playlists/sp-pl-created/items" {
                let parsed: serde_json::Value = serde_json::from_str(body).unwrap();
                let uris = parsed["uris"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect();
                batches_ref.lock().unwrap().push(uris);
                (201, r#"{"snapshot_id":"snap-1"}"#.to_string())
            } else {
                (404, r#"{"error":"unexpected"}"#.to_string())
            }
        })
        .await;

        let client = crate::services::SpotifyClient::new("test-token".to_string(), None, i64::MAX)
            .with_api_base(base);
        let clients = DestinationClients {
            account_id: Some(7),
            qobuz: None,
            tidal: None,
            spotify: Some(client),
            deezer: None,
            soundcloud: None,
            apple_music: None,
        };

        assert!(clients.supports_playlist_creation());
        assert_eq!(clients.playlist_provider_name(), Some("spotify"));

        let playlist_id = clients
            .create_playlist("Long Road Trip", "Weekend mix")
            .await
            .expect("spotify create_playlist should succeed");
        assert_eq!(playlist_id, "sp-pl-created");

        let track_ids: Vec<String> = (1..=205).map(|i| format!("trk-{i}")).collect();
        clients
            .add_playlist_tracks(&playlist_id, &track_ids)
            .await
            .expect("spotify add_playlist_tracks should chunk >100 items");

        server.abort();

        let creates = recorded_creates.lock().unwrap();
        assert_eq!(creates.len(), 1);
        assert_eq!(creates[0]["name"], "Long Road Trip");
        assert_eq!(creates[0]["public"], false);

        let batches = recorded_batches.lock().unwrap();
        let sizes: Vec<usize> = batches.iter().map(Vec::len).collect();
        assert_eq!(sizes, vec![100, 100, 5]);
        assert_eq!(batches[0][0], "spotify:track:trk-1");
        assert_eq!(batches[0][99], "spotify:track:trk-100");
        assert_eq!(batches[1][0], "spotify:track:trk-101");
        assert_eq!(batches[2][4], "spotify:track:trk-205");
    }

    #[tokio::test]
    async fn spotify_destination_clients_playlist_directory_paginates_and_supports_merge_existing()
    {
        let created_names = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let added_targets =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, Vec<String>)>::new()));
        let created_ref = std::sync::Arc::clone(&created_names);
        let added_ref = std::sync::Arc::clone(&added_targets);

        let (base, server) = spawn_spotify_mock(move |method, path, body| {
            if method == "GET" && path == "/me/playlists?offset=0&limit=50" {
                (
                    200,
                    r#"{"items":[{"id":"sp-existing-1","name":"Chill Vibes"}],"next":"http://next-page","total":2}"#
                        .to_string(),
                )
            } else if method == "GET" && path == "/me/playlists?offset=1&limit=50" {
                (
                    200,
                    r#"{"items":[{"id":"sp-existing-2","name":"Workout"}],"next":null,"total":2}"#
                        .to_string(),
                )
            } else if method == "POST" && path == "/me/playlists" {
                let parsed: serde_json::Value = serde_json::from_str(body).unwrap();
                created_ref
                    .lock()
                    .unwrap()
                    .push(parsed["name"].as_str().unwrap().to_string());
                (201, r#"{"id":"sp-new-1"}"#.to_string())
            } else if method == "POST" && path.starts_with("/playlists/") && path.ends_with("/items")
            {
                let pid = path
                    .trim_start_matches("/playlists/")
                    .trim_end_matches("/items")
                    .to_string();
                let parsed: serde_json::Value = serde_json::from_str(body).unwrap();
                let uris = parsed["uris"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect();
                added_ref.lock().unwrap().push((pid, uris));
                (201, r#"{"snapshot_id":"snap-2"}"#.to_string())
            } else {
                (404, format!(r#"{{"error":"unexpected {method} {path}"}}"#))
            }
        })
        .await;

        let client = crate::services::SpotifyClient::new("test-token".to_string(), None, i64::MAX)
            .with_api_base(base);
        let clients = DestinationClients {
            account_id: Some(8),
            qobuz: None,
            tidal: None,
            spotify: Some(client),
            deezer: None,
            soundcloud: None,
            apple_music: None,
        };

        let directory = clients
            .playlist_directory()
            .await
            .expect("spotify playlist_directory should paginate");
        assert_eq!(
            directory,
            vec![
                ExistingPlaylist {
                    playlist_id: "sp-existing-1".to_string(),
                    name: "Chill Vibes".to_string(),
                },
                ExistingPlaylist {
                    playlist_id: "sp-existing-2".to_string(),
                    name: "Workout".to_string(),
                },
            ]
        );

        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        sqlx::query(
            "INSERT INTO migration_jobs (id, source_service, destination_service, options, status) VALUES ('sp-merge-job', 'qobuz', 'spotify', '{}', 'running')",
        )
        .execute(&db)
        .await
        .unwrap();

        let app = tauri::test::mock_app();
        let provider = DestinationPlaylistProvider::new(&clients, "spotify");
        let mut counters = MigrationCounters::default();
        let options = MigrationOptions {
            create_playlists: true,
            merge_existing: true,
            ..Default::default()
        };
        let recorded = run_playlist_phase(
            &db,
            app.handle(),
            "sp-merge-job",
            "spotify",
            Some(8),
            &provider,
            directory,
            vec![
                JobPlaylist {
                    source_id: "qb-pl-1".to_string(),
                    name: "chill vibes".to_string(),
                    dest_ids: vec!["sp-t1".to_string(), "sp-t2".to_string()],
                },
                JobPlaylist {
                    source_id: "qb-pl-2".to_string(),
                    name: "Brand New".to_string(),
                    dest_ids: vec!["sp-t3".to_string()],
                },
            ],
            &options,
            &mut counters,
            0,
            std::time::Instant::now(),
        )
        .await;

        server.abort();

        assert_eq!(recorded, 2);
        assert_eq!((counters.completed, counters.failed), (2, 0));
        assert_eq!(
            *created_names.lock().unwrap(),
            vec!["Brand New".to_string()],
            "existing playlist must be merged instead of duplicated"
        );
        assert_eq!(
            *added_targets.lock().unwrap(),
            vec![
                (
                    "sp-existing-1".to_string(),
                    vec![
                        "spotify:track:sp-t1".to_string(),
                        "spotify:track:sp-t2".to_string(),
                    ],
                ),
                (
                    "sp-new-1".to_string(),
                    vec!["spotify:track:sp-t3".to_string()],
                ),
            ]
        );
    }

    #[tokio::test]
    async fn destination_clients_match_and_write_empty_tidal_account() {
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let writes: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let writes_server = Arc::clone(&writes);

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let writes_req = Arc::clone(&writes_server);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                    let first_line = raw.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let target = parts.next().unwrap_or("");

                    let body = if method == "GET"
                        && (target.starts_with("/users/1/favorites/albums")
                            || target.starts_with("/users/1/favorites/artists"))
                    {
                        serde_json::json!({"items": [], "totalNumberOfItems": 0}).to_string()
                    } else if method == "GET" && target.starts_with("/search/albums") {
                        serde_json::json!({
                            "items": [
                                {
                                    "id": 7001,
                                    "title": "Random Access Memories",
                                    "numberOfTracks": 13,
                                    "upc": "0886443927087",
                                    "artist": {"id": 501, "name": "Daft Punk"}
                                },
                                {
                                    "id": 7002,
                                    "title": "Random Access Memories (10th Anniversary Edition)",
                                    "numberOfTracks": 22,
                                    "upc": "0196587737320",
                                    "artist": {"id": 501, "name": "Daft Punk"}
                                }
                            ]
                        })
                        .to_string()
                    } else if method == "GET" && target.starts_with("/search/artists") {
                        serde_json::json!({
                            "items": [{"id": 501, "name": "Daft Punk"}]
                        })
                        .to_string()
                    } else if method == "POST" && target.starts_with("/users/1/favorites/") {
                        writes_req.lock().unwrap().push(raw.clone());
                        "{}".to_string()
                    } else {
                        "{}".to_string()
                    };

                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });

        let clients = DestinationClients {
            account_id: None,
            qobuz: None,
            tidal: Some(
                crate::services::TidalClient::new("test-token".to_string())
                    .with_user("1".to_string(), "US".to_string())
                    .with_base_url(base),
            ),
            spotify: None,
            deezer: None,
            soundcloud: None,
            apple_music: None,
        };

        let album = MigrationSourceAlbum {
            external_id: "sp-alb-ram-10".to_string(),
            title: "Random Access Memories".to_string(),
            artist: "Daft Punk".to_string(),
            upc: Some("196587737320".to_string()),
            total_tracks: Some(22),
        };
        let matched_album = clients.match_album(&album).await.unwrap();
        assert_eq!(
            matched_album,
            Some(("7002".to_string(), REMOTE_UPC_MATCH_CONFIDENCE, "upc"))
        );

        let artist = MigrationSourceArtist {
            external_id: "sp-art-dp".to_string(),
            name: "daft punk".to_string(),
        };
        let matched_artist = clients.match_artist(&artist).await.unwrap();
        assert_eq!(
            matched_artist,
            Some(("501".to_string(), REMOTE_NAME_MATCH_CONFIDENCE, "search"))
        );

        assert!(clients.existing_albums().await.unwrap().is_empty());
        assert!(clients.existing_artists().await.unwrap().is_empty());
        clients.write_album("7002").await.unwrap();
        clients.write_artist("501").await.unwrap();
        let recorded = writes.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert!(recorded[0].contains("albumId=7002"));
        assert!(recorded[1].contains("artistId=501"));
    }

    #[tokio::test]
    async fn destination_clients_match_and_write_empty_spotify_account() {
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let requests_server = Arc::clone(&requests);

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let requests_req = Arc::clone(&requests_server);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                    let first_line = raw.lines().next().unwrap_or("").to_string();
                    requests_req.lock().unwrap().push(first_line.clone());
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let target = parts.next().unwrap_or("");

                    let body = if method == "GET" && target.starts_with("/me/albums") {
                        serde_json::json!({"items": [], "total": 0, "limit": 50, "offset": 0, "next": null}).to_string()
                    } else if method == "GET" && target.starts_with("/me/following") {
                        serde_json::json!({"artists": {"items": [], "total": 0, "next": null, "cursors": null}}).to_string()
                    } else if method == "GET"
                        && target.contains("type=album")
                        && target.contains("upc%3A")
                    {
                        serde_json::json!({
                            "albums": {
                                "items": [{
                                    "id": "sp-alb-upc-hit",
                                    "name": "Discovery (2001 Edition)",
                                    "total_tracks": 14,
                                    "artists": [{"id": "sp-art-dp", "name": "Daft Punk"}]
                                }],
                                "total": 1, "limit": 10, "offset": 0, "next": null
                            }
                        })
                        .to_string()
                    } else if method == "GET" && target.contains("type=album") {
                        serde_json::json!({
                            "albums": {
                                "items": [
                                    {
                                        "id": "sp-alb-10",
                                        "name": "Homework",
                                        "total_tracks": 10,
                                        "artists": [{"id": "sp-art-dp", "name": "Daft Punk"}]
                                    },
                                    {
                                        "id": "sp-alb-16",
                                        "name": "Homework",
                                        "total_tracks": 16,
                                        "artists": [{"id": "sp-art-dp", "name": "Daft Punk"}]
                                    }
                                ],
                                "total": 2, "limit": 10, "offset": 0, "next": null
                            }
                        })
                        .to_string()
                    } else if method == "GET" && target.contains("type=artist") {
                        serde_json::json!({
                            "artists": {
                                "items": [{"id": "sp-art-dp", "name": "Daft Punk"}],
                                "total": 1, "limit": 10, "offset": 0, "next": null
                            }
                        })
                        .to_string()
                    } else {
                        "{}".to_string()
                    };

                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });

        let clients = DestinationClients {
            account_id: None,
            qobuz: None,
            tidal: None,
            spotify: Some(
                crate::services::SpotifyClient::new("test-token".to_string(), None, 9_999_999_999)
                    .with_api_base(base),
            ),
            deezer: None,
            soundcloud: None,
            apple_music: None,
        };

        let upc_album = MigrationSourceAlbum {
            external_id: "td-alb-1".to_string(),
            title: "Discovery".to_string(),
            artist: "Daft Punk".to_string(),
            upc: Some("0724384960650".to_string()),
            total_tracks: Some(14),
        };
        assert_eq!(
            clients.match_album(&upc_album).await.unwrap(),
            Some((
                "sp-alb-upc-hit".to_string(),
                REMOTE_UPC_MATCH_CONFIDENCE,
                "upc"
            ))
        );

        let track_count_album = MigrationSourceAlbum {
            external_id: "td-alb-2".to_string(),
            title: "Homework".to_string(),
            artist: "Daft Punk".to_string(),
            upc: None,
            total_tracks: Some(16),
        };
        assert_eq!(
            clients.match_album(&track_count_album).await.unwrap(),
            Some((
                "sp-alb-16".to_string(),
                REMOTE_NAME_MATCH_CONFIDENCE,
                "search"
            ))
        );

        let artist = MigrationSourceArtist {
            external_id: "td-art-1".to_string(),
            name: "Daft Punk".to_string(),
        };
        assert_eq!(
            clients.match_artist(&artist).await.unwrap(),
            Some((
                "sp-art-dp".to_string(),
                REMOTE_NAME_MATCH_CONFIDENCE,
                "search"
            ))
        );

        assert!(clients.existing_albums().await.unwrap().is_empty());
        assert!(clients.existing_artists().await.unwrap().is_empty());
        clients.write_album("sp-alb-upc-hit").await.unwrap();
        clients.write_artist("sp-art-dp").await.unwrap();

        let logged = requests.lock().unwrap();
        assert!(logged
            .iter()
            .any(|line| line.starts_with("PUT /me/albums?ids=sp-alb-upc-hit")));
        assert!(logged
            .iter()
            .any(|line| line.starts_with("PUT /me/following?type=artist&ids=sp-art-dp")));
    }

    #[tokio::test]
    async fn destination_clients_qobuz_uses_upc_and_track_count_tie_breaker() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());

        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let raw = String::from_utf8_lossy(&buf[..n]).to_string();
                    let target = raw
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("");

                    let body = if target.contains("album/search") {
                        serde_json::json!({
                            "albums": {
                                "items": [
                                    {
                                        "id": "qb-std",
                                        "title": "Discovery",
                                        "artist": {"id": 1, "name": "Daft Punk"},
                                        "tracks_count": 10,
                                        "upc": "0000000000001"
                                    },
                                    {
                                        "id": "qb-deluxe",
                                        "title": "Discovery (Deluxe)",
                                        "artist": {"id": 1, "name": "Daft Punk"},
                                        "tracks_count": 14,
                                        "upc": "0724384960650"
                                    },
                                    {
                                        "id": "qb-14",
                                        "title": "Discovery",
                                        "artist": {"id": 1, "name": "Daft Punk"},
                                        "tracks_count": 14,
                                        "upc": "0000000000002"
                                    }
                                ],
                                "total": 3
                            }
                        })
                        .to_string()
                    } else {
                        "{}".to_string()
                    };

                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                });
            }
        });

        let clients = DestinationClients {
            account_id: None,
            qobuz: Some(
                crate::services::QobuzClient::new_with_token(
                    "app-id".to_string(),
                    "secret".to_string(),
                    "token".to_string(),
                )
                .with_base_url(base),
            ),
            tidal: None,
            spotify: None,
            deezer: None,
            soundcloud: None,
            apple_music: None,
        };

        let by_upc = MigrationSourceAlbum {
            external_id: "sp-1".to_string(),
            title: "Discovery".to_string(),
            artist: "Daft Punk".to_string(),
            upc: Some("724384960650".to_string()),
            total_tracks: Some(14),
        };
        assert_eq!(
            clients.match_album(&by_upc).await.unwrap(),
            Some(("qb-deluxe".to_string(), REMOTE_UPC_MATCH_CONFIDENCE, "upc"))
        );

        let by_track_count = MigrationSourceAlbum {
            external_id: "sp-2".to_string(),
            title: "Discovery".to_string(),
            artist: "Daft Punk".to_string(),
            upc: None,
            total_tracks: Some(14),
        };
        assert_eq!(
            clients.match_album(&by_track_count).await.unwrap(),
            Some(("qb-14".to_string(), REMOTE_NAME_MATCH_CONFIDENCE, "search"))
        );
    }

    #[tokio::test]
    async fn preinsert_migration_items_returns_distinct_ids_for_playlist_duplicates_in_order() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("connect in-memory sqlite");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("run migrations");

        sqlx::query(
            r#"INSERT INTO migration_jobs
                   (id, source_service, destination_service, options, status, total_items, collections)
               VALUES ('job-preinsert', 'spotify', 'qobuz', '{}', 'pending', 5, '["tracks","albums","artists"]')"#,
        )
        .execute(&pool)
        .await
        .expect("insert job");

        let tracks = vec![
            MigrationSourceTrack {
                external_id: "sp-dup".to_string(),
                title: "Shared Track".to_string(),
                artist: "Artist".to_string(),
                album: Some("Album".to_string()),
                duration_ms: None,
                playlist_id: None,
                playlist_name: None,
            },
            MigrationSourceTrack {
                external_id: "sp-dup".to_string(),
                title: "Shared Track".to_string(),
                artist: "Artist".to_string(),
                album: Some("Album".to_string()),
                duration_ms: None,
                playlist_id: Some("pl-a".to_string()),
                playlist_name: Some("Playlist A".to_string()),
            },
            MigrationSourceTrack {
                external_id: "sp-dup".to_string(),
                title: "Shared Track".to_string(),
                artist: "Artist".to_string(),
                album: Some("Album".to_string()),
                duration_ms: None,
                playlist_id: Some("pl-b".to_string()),
                playlist_name: Some("Playlist B".to_string()),
            },
        ];
        let albums = vec![MigrationSourceAlbum {
            external_id: "sp-alb-1".to_string(),
            title: "Album 1".to_string(),
            artist: "Artist".to_string(),
            upc: None,
            total_tracks: None,
        }];
        let artists = vec![MigrationSourceArtist {
            external_id: "sp-art-1".to_string(),
            name: "Artist 1".to_string(),
        }];

        let ids = preinsert_migration_items(&pool, "job-preinsert", &tracks, &albums, &artists, 5)
            .await
            .expect("preinsert must succeed");

        assert_eq!(ids.tracks.len(), 3);
        assert_eq!(ids.albums.len(), 1);
        assert_eq!(ids.artists.len(), 1);
        assert_ne!(ids.tracks[0], ids.tracks[1]);
        assert_ne!(ids.tracks[1], ids.tracks[2]);
        assert_ne!(ids.tracks[0], ids.tracks[2]);

        let db_rows: Vec<(i64, String, String, Option<String>)> = sqlx::query_as(
            "SELECT id, kind, source_track_id, source_playlist_id FROM migration_items WHERE job_id = 'job-preinsert' ORDER BY id",
        )
        .fetch_all(&pool)
        .await
        .expect("query inserted rows");

        assert_eq!(
            db_rows,
            vec![
                (
                    ids.tracks[0],
                    "track".to_string(),
                    "sp-dup".to_string(),
                    None
                ),
                (
                    ids.tracks[1],
                    "track".to_string(),
                    "sp-dup".to_string(),
                    Some("pl-a".to_string())
                ),
                (
                    ids.tracks[2],
                    "track".to_string(),
                    "sp-dup".to_string(),
                    Some("pl-b".to_string())
                ),
                (
                    ids.albums[0],
                    "album".to_string(),
                    "sp-alb-1".to_string(),
                    None
                ),
                (
                    ids.artists[0],
                    "artist".to_string(),
                    "sp-art-1".to_string(),
                    None
                ),
            ]
        );
    }
}

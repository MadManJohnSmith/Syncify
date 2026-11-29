/**
 * Migration API wrappers - Sprint 6
 */
import { invoke } from '@tauri-apps/api/core';
import { asArray, asNumber, asRecord, asString, optionalNumber, optionalString } from './normalize';
import type {
    MigrationJob,
    MigrationItem,
    MigrationJournalEntry,
    MigrationUndoReport,
    MigrationTemplate,
    MigrationOptions,
    MigrationPreviewResult,
    MigrationDestinationCapability,
    MigrationCollectionSupport,
    DestinationTrackMatch,
    PlaylistPreview
} from './types';

// ==============================================
// MIGRATION HISTORY
// ==============================================

export async function getMigrationHistory(limit?: number): Promise<MigrationJob[]> {
    const raw = await invoke<unknown>('get_migration_history', { limit });
    return asArray<MigrationJob>(raw);
}

export async function getMigrationDetails(jobId: string): Promise<MigrationJob> {
    return invoke('get_migration_details', { jobId });
}

export async function getMigrationItemsByStatus(
    jobId: string,
    status?: string
): Promise<MigrationItem[]> {
    const raw = await invoke<unknown>('get_migration_items_by_status', { jobId, status });
    return asArray<MigrationItem>(raw);
}

export async function deleteMigration(jobId: string): Promise<string> {
    return invoke('delete_migration', { jobId });
}

// ==============================================
// MIGRATION EXECUTION
// ==============================================

/**
 * Services the backend engine can migrate TO (data-driven destination list).
 * A new destination only needs backend support; the wizard renders whatever
 * this returns (intersected with the user's connected accounts).
 */
export async function getMigrationDestinations(): Promise<string[]> {
    const raw = await invoke<unknown>('get_migration_destinations');
    return asArray<string>(raw).map(service => String(service).toLowerCase());
}

/**
 * Capability matrix destination × collection (M00): what the backend engine
 * declares per destination. The wizard offers only `supported: true`
 * collections and renders the rest as not available.
 */
export async function getMigrationCapabilities(): Promise<MigrationDestinationCapability[]> {
    const raw = await invoke<unknown>('get_migration_capabilities');
    return asArray<Record<string, unknown>>(raw).map(row => ({
        service: String(row.service ?? '').toLowerCase(),
        collections: asArray<Record<string, unknown>>(row.collections).map(cell => ({
            collection: String(cell.collection ?? '') as MigrationCollectionSupport['collection'],
            supported: cell.supported === true,
        })),
    }));
}

function validateMigrationAccounts(
    sourceService: string,
    destinationService: string,
    sourceAccountId?: number | null,
    destinationAccountId?: number | null
): void {
    if (sourceService.toLowerCase() !== destinationService.toLowerCase()) return;
    // null is the global legacy source (library_items plus every playlist),
    // never a safe alias for the active account of this same service.
    if (sourceAccountId == null || destinationAccountId == null || sourceAccountId === destinationAccountId) {
        throw new Error('Same-service migration requires two explicit, distinct accounts');
    }
}

export async function previewMigration(
    sourceService: string,
    destinationService: string,
    playlistIds?: string[],
    options?: MigrationOptions,
    sourceAccountId?: number | null,
    destinationAccountId?: number | null
): Promise<MigrationPreviewResult> {
    validateMigrationAccounts(sourceService, destinationService, sourceAccountId, destinationAccountId);
    return invoke('preview_migration', {
        sourceService,
        destinationService,
        playlistIds,
        sourceAccountId: sourceAccountId ?? null,
        destinationAccountId: destinationAccountId ?? null,
        options: options || {
            match_threshold: 0.80,
            skip_unmatched: true,
            create_playlists: true,
            merge_existing: false,
            download_matched: true
        }
    }).then(normalizePreviewMigration);
}

/**
 * M03a backend bridge: preflight de esquema, credenciales y capacidades antes
 * de arrancar. La vista paginada (M03b) consumirá estos wrappers; de momento
 * solo se expone el contrato.
 */
export async function preflightMigration(
    sourceService: string,
    destinations: Array<{ service: string; accountId?: number | null }>,
    options?: MigrationOptions,
    sourceAccountId?: number | null,
    collections?: string[]
): Promise<unknown> {
    return invoke('preflight_migration', {
        sourceService,
        destinations,
        sourceAccountId: sourceAccountId ?? null,
        collections,
        options: options || {
            match_threshold: 0.80,
            skip_unmatched: true,
            create_playlists: true,
            merge_existing: false,
            download_matched: true
        }
    });
}

/** M03a backend bridge: una página del preview con cursor estable. */
export async function previewMigrationPage(
    sourceService: string,
    destinations: Array<{ service: string; accountId?: number | null }>,
    playlistIds?: string[],
    collections?: string[],
    sourceAccountId?: number | null,
    cursor?: string | null,
    limit?: number,
    previewId?: string | null
): Promise<unknown> {
    return invoke('preview_migration_page', {
        sourceService,
        destinations,
        playlistIds,
        collections,
        sourceAccountId: sourceAccountId ?? null,
        cursor: cursor ?? null,
        limit,
        previewId: previewId ?? null
    });
}

/** M03a backend bridge: cancela la sesión de preview en curso. */
export async function cancelMigrationPreview(previewId: string): Promise<boolean> {
    return invoke('cancel_migration_preview', { previewId });
}

function normalizePreviewMigration(raw: unknown): MigrationPreviewResult {
    const rec = asRecord(raw);
    return {
        total_tracks: asNumber(rec?.total_tracks),
        matched_tracks: asNumber(rec?.matched_tracks),
        unmatched_tracks: asNumber(rec?.unmatched_tracks),
        playlists: asArray<PlaylistPreview>(rec?.playlists),
    };
}

export async function startMigration(
    sourceService: string,
    destinationService: string,
    playlistIds?: string[],
    options?: MigrationOptions,
    sourceAccountId?: number | null,
    destinationAccountId?: number | null,
    collections?: string[]
): Promise<string> {
    validateMigrationAccounts(sourceService, destinationService, sourceAccountId, destinationAccountId);
    return invoke('start_migration', {
        sourceService,
        destinationService,
        playlistIds,
        sourceAccountId: sourceAccountId ?? null,
        destinationAccountId: destinationAccountId ?? null,
        // Collections the job carries (0113); undefined keeps the legacy
        // track-favorites flow, the same wire shape as before M01.
        collections: collections && collections.length > 0 ? collections : undefined,
        options: options || {
            match_threshold: 0.80,
            skip_unmatched: true,
            create_playlists: true,
            merge_existing: false,
            download_matched: true
        }
    });
}

export async function cancelMigration(jobId: string): Promise<string> {
    return invoke('cancel_migration', { jobId });
}

export async function retryFailedItems(jobId: string): Promise<number> {
    const retried = await invoke<unknown>('retry_failed_items', { jobId });
    return typeof retried === 'number' ? retried : 0;
}

// ==============================================
// JOURNAL AND BEST-EFFORT UNDO (M07b)
// ==============================================

/**
 * Destination objects a migration job wrote, in journal order. Each row says
 * where it went (service and account) and whether it existed before the job.
 */
export async function getMigrationJournal(jobId: string): Promise<MigrationJournalEntry[]> {
    const raw = await invoke<unknown>('get_migration_journal', { jobId });
    return asArray<Record<string, unknown>>(raw).map(normalizeJournalEntry);
}

/**
 * Best-effort undo of what a finished job created. The backend only attempts
 * rows the job created; provider refusals and unsupported collections come
 * back per item, never as a fake removal.
 */
export async function undoMigration(jobId: string): Promise<MigrationUndoReport> {
    const raw = await invoke<unknown>('undo_migration', { jobId });
    return normalizeUndoReport(raw);
}

function normalizeJournalEntry(raw: Record<string, unknown>): MigrationJournalEntry {
    return {
        id: asNumber(raw.id),
        job_id: asString(raw.job_id),
        item_id: optionalNumber(raw.item_id) ?? null,
        destination_service: asString(raw.destination_service),
        destination_account_id: optionalNumber(raw.destination_account_id) ?? null,
        collection: asString(raw.collection, 'tracks') as MigrationJournalEntry['collection'],
        container_id: optionalString(raw.container_id),
        destination_id: asString(raw.destination_id),
        preexistence: asString(raw.preexistence, 'unknown') as MigrationJournalEntry['preexistence'],
        state: asString(raw.state, 'active') as MigrationJournalEntry['state'],
        undo_error: optionalString(raw.undo_error),
        undo_attempted_at: optionalString(raw.undo_attempted_at),
        created_at: asString(raw.created_at),
    };
}

function normalizeUndoReport(raw: unknown): MigrationUndoReport {
    const rec = asRecord(raw) ?? {};
    return {
        job_id: asString(rec.job_id),
        undone: asNumber(rec.undone),
        failed: asNumber(rec.failed),
        unsupported: asNumber(rec.unsupported),
        skipped_preexisting: asNumber(rec.skipped_preexisting),
        skipped_unknown: asNumber(rec.skipped_unknown),
        skipped_already_undone: asNumber(rec.skipped_already_undone),
        skipped_account_missing: asNumber(rec.skipped_account_missing),
        items: asArray<Record<string, unknown>>(rec.items).map(item => ({
            journal_id: asNumber(item.journal_id),
            collection: asString(item.collection, 'tracks') as MigrationJournalEntry['collection'],
            destination_id: asString(item.destination_id),
            state: asString(item.state, 'active') as MigrationJournalEntry['state'],
            error: optionalString(item.error),
        })),
    };
}

// ==============================================
// MIGRATION TEMPLATES
// ==============================================

export async function getMigrationTemplates(): Promise<MigrationTemplate[]> {
    const raw = await invoke<unknown>('get_migration_templates');
    return asArray<MigrationTemplate>(raw);
}

export async function saveMigrationTemplate(
    name: string,
    description: string | null,
    sourceService: string,
    destinationService: string,
    options: MigrationOptions
): Promise<number> {
    return invoke('save_migration_template', {
        name,
        description,
        sourceService,
        destinationService,
        options
    });
}

export async function deleteMigrationTemplate(templateId: number): Promise<string> {
    return invoke('delete_migration_template', { templateId });
}

export async function useMigrationTemplate(templateId: number): Promise<MigrationTemplate> {
    return invoke('use_migration_template', { templateId });
}

// ==============================================
// MANUAL MATCHING
// ==============================================

export async function searchDestinationTrack(
    service: string,
    query: string,
    accountId?: number | null
): Promise<DestinationTrackMatch[]> {
    const raw = await invoke<unknown>('search_destination_track', { service, query, accountId: accountId ?? null });
    return asArray<DestinationTrackMatch>(raw);
}

export async function manualMatchItem(
    itemId: number,
    destinationTrackId: string
): Promise<string> {
    return invoke('manual_match_item', { itemId, destinationTrackId });
}

/** Migration schema/state audit report (matches Rust MigrationReport). */
export interface MigrationReport {
    schema_version: number;
    schema_ok: boolean;
    missing_tables: string[];
    legacy_services_detected: string[];
    summary: string;
}

/**
 * Run the migration schema/state audit shown in MigrationView (IN-5).
 */
export async function runMigrationAudit(): Promise<MigrationReport> {
    const raw = await invoke<unknown>('run_migration_audit');
    const rec = asRecord(raw);
    return {
        schema_version: asNumber(rec?.schema_version),
        schema_ok: rec?.schema_ok === true,
        missing_tables: asArray<string>(rec?.missing_tables),
        legacy_services_detected: asArray<string>(rec?.legacy_services_detected),
        summary: typeof rec?.summary === 'string' ? rec.summary : '',
    };
}

// Export as namespace
export const migrationApi = {
    getMigrationHistory,
    getMigrationDetails,
    getMigrationItemsByStatus,
    deleteMigration,
    getMigrationDestinations,
    previewMigration,
    startMigration,
    cancelMigration,
    retryFailedItems,
    getMigrationJournal,
    undoMigration,
    getMigrationTemplates,
    saveMigrationTemplate,
    deleteMigrationTemplate,
    useMigrationTemplate,
    searchDestinationTrack,
    manualMatchItem,
    runMigrationAudit,
};

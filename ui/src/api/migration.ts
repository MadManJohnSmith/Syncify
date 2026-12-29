/**
 * Migration API wrappers - Sprint 6
 */
import { invoke } from '@tauri-apps/api/core';
import { displayPlaylistName } from '@/utils/playlistCatalog';
import { asArray, asNumber, asRecord, asString, optionalNumber, optionalString } from './normalize';
import type {
    MigrationJob,
    MigrationItem,
    MigrationItemFilter,
    MigrationItemsPage,
    MigrationItemSummary,
    MigrationJournalEntry,
    MigrationUndoReport,
    MigrationTemplate,
    MigrationTemplateScheduleInput,
    MigrationOptions,
    MigrationPreviewResult,
    MigrationDestinationCapability,
    MigrationCollectionSupport,
    MigrationCollection,
    MigrationPreviewDestination,
    MigrationPreviewPage,
    MigrationPreviewItem,
    MigrationCollectionCount,
    MigrationDestinationCount,
    MigrationDestinationCollectionCount,
    MigrationPreflightReport,
    MigrationPreflightIssue,
    MigrationPreflightCheck,
    MigrationReviewAction,
    MigrationReviewDecision,
    MigrationReviewItem,
    MigrationReviewQueue,
    DestinationTrackMatch,
    PlaylistPreview
} from './types';

// ==============================================
// MIGRATION HISTORY
// ==============================================

export async function getMigrationHistory(limit?: number, offset?: number): Promise<MigrationJob[]> {
    const raw = await invoke<unknown>('get_migration_history', { limit, offset });
    return asArray<MigrationJob>(raw);
}

export async function getMigrationDetails(jobId: string): Promise<MigrationJob> {
    return invoke('get_migration_details', { jobId });
}

export async function getMigrationItemsByStatus(
    jobId: string,
    status?: string,
    limit?: number,
    offset?: number
): Promise<MigrationItem[]> {
    const raw = await invoke<unknown>('get_migration_items_by_status', { jobId, status, limit, offset });
    return asArray<MigrationItem>(raw);
}

export async function getMigrationItemsPage(
    jobId: string,
    filter?: MigrationItemFilter,
    limit?: number,
    offset?: number
): Promise<MigrationItemsPage> {
    const raw = await invoke<unknown>('get_migration_items_page', { jobId, filter, limit, offset });
    const rec = asRecord(raw);
    return {
        items: asArray<MigrationItem>(rec?.items),
        total: asNumber(rec?.total),
        has_more: rec?.has_more === true,
    };
}

export async function getMigrationItemSummary(
    jobId: string
): Promise<MigrationItemSummary> {
    const raw = await invoke<unknown>('get_migration_item_summary', { jobId });
    const rec = asRecord(raw);
    const kindRec = asRecord(rec?.transferred_by_kind);
    const transferredByKind: Record<string, number> = {};
    if (kindRec) {
        for (const [kind, count] of Object.entries(kindRec)) {
            transferredByKind[kind] = asNumber(count);
        }
    }
    return {
        total: asNumber(rec?.total),
        matched: asNumber(rec?.matched),
        failed: asNumber(rec?.failed),
        skipped: asNumber(rec?.skipped),
        manual_matched: asNumber(rec?.manual_matched),
        transferred_by_kind: transferredByKind,
    };
}

export interface MigrationUnmatchedExportResult {
    job_id: string;
    item_count: number;
    failed_count: number;
    skipped_count: number;
    file_path: string;
    bytes_written: number;
}

export async function exportMigrationUnmatchedCsv(
    jobId: string,
    filePath: string,
    grantToken?: string | null,
): Promise<MigrationUnmatchedExportResult> {
    const raw = await invoke<unknown>('export_migration_unmatched_csv', {
        jobId,
        filePath,
        grantToken: grantToken ?? null,
    });
    const rec = asRecord(raw);
    return {
        job_id: asString(rec?.job_id, jobId),
        item_count: asNumber(rec?.item_count),
        failed_count: asNumber(rec?.failed_count),
        skipped_count: asNumber(rec?.skipped_count),
        file_path: asString(rec?.file_path, filePath),
        bytes_written: asNumber(rec?.bytes_written),
    };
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
    destinationAccountId?: number | null,
    collections?: string[],
    previewId?: string
): Promise<MigrationPreviewResult> {
    validateMigrationAccounts(sourceService, destinationService, sourceAccountId, destinationAccountId);
    return invoke('preview_migration', {
        sourceService,
        destinationService,
        playlistIds,
        sourceAccountId: sourceAccountId ?? null,
        destinationAccountId: destinationAccountId ?? null,
        collections,
        previewId,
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
 * M03a (#423): preflight de esquema, credenciales y capacidades antes de
 * arrancar. Devuelve todos los motivos del bloqueo, listos para mostrar. Una
 * respuesta que no sea un informe (p. ej. un backend anterior) resuelve
 * `null`: la vista no inventa un veredicto.
 */
export async function preflightMigration(
    sourceService: string,
    destinations: MigrationPreviewDestination[],
    options?: MigrationOptions,
    sourceAccountId?: number | null,
    collections?: string[]
): Promise<MigrationPreflightReport | null> {
    const raw = await invoke<unknown>('preflight_migration', {
        sourceService,
        destinations: destinations.map(destination => ({
            service: destination.service,
            accountId: destination.accountId ?? null
        })),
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
    return normalizePreflightReport(raw);
}

/**
 * M03b (#424): una página del preview con cursor estable. La primera página
 * (cursor `null`) trae además los conteos por colección y por destino.
 */
export async function previewMigrationPage(
    sourceService: string,
    destinations: MigrationPreviewDestination[],
    playlistIds?: string[],
    collections?: string[],
    sourceAccountId?: number | null,
    cursor?: string | null,
    limit?: number,
    previewId?: string | null
): Promise<MigrationPreviewPage> {
    const raw = await invoke<unknown>('preview_migration_page', {
        sourceService,
        destinations: destinations.map(destination => ({
            service: destination.service,
            accountId: destination.accountId ?? null
        })),
        playlistIds,
        collections,
        sourceAccountId: sourceAccountId ?? null,
        cursor: cursor ?? null,
        limit,
        previewId: previewId ?? null
    });
    return normalizePreviewPage(raw);
}

/** M03b (#424): cancela la sesión de preview en curso. */
export async function cancelMigrationPreview(previewId: string): Promise<boolean> {
    const raw = await invoke<unknown>('cancel_migration_preview', { previewId });
    return raw === true;
}

/**
 * Motivo legible de un preflight fallido, con el mismo orden y prefijos que
 * el backend usa en `start_migration`: esquema, cuenta de origen y un bloque
 * por destino. Un informe listo devuelve "preflight passed".
 */
export function migrationPreflightReason(report: MigrationPreflightReport): string {
    const parts: string[] = [];
    for (const issue of report.schema_issues) parts.push(`schema: ${issue.message}`);
    for (const issue of report.source_issues) parts.push(`credentials: ${issue.message}`);
    for (const destination of report.destinations) {
        for (const issue of destination.issues) {
            if (issue.check === 'credentials') {
                parts.push(`${destination.destination_service} credentials: ${issue.message}`);
            } else if (issue.check === 'capability') {
                parts.push(`${destination.destination_service} capability: ${issue.message}`);
            } else {
                parts.push(`${destination.destination_service}: ${issue.message}`);
            }
        }
    }
    return parts.length > 0 ? parts.join('; ') : 'preflight passed';
}

function normalizePreviewMigration(raw: unknown): MigrationPreviewResult {
    const rec = asRecord(raw);
    return {
        total_tracks: asNumber(rec?.total_tracks),
        matched_tracks: asNumber(rec?.matched_tracks),
        unmatched_tracks: asNumber(rec?.unmatched_tracks),
        playlists: asArray<PlaylistPreview>(rec?.playlists).map((p) => ({
            ...p,
            name: displayPlaylistName(p.name),
        })),
    };
}

const MIGRATION_COLLECTION_NAMES: readonly MigrationCollection[] = ['tracks', 'albums', 'artists', 'playlists'];

/** Unknown collection names are dropped, never relabeled as another one. */
function normalizeCollection(value: unknown): MigrationCollection | null {
    const name = asString(value) as MigrationCollection;
    return MIGRATION_COLLECTION_NAMES.includes(name) ? name : null;
}

function normalizeCollectionCounts(raw: unknown): MigrationCollectionCount[] {
    return asArray<unknown>(raw).flatMap(entry => {
        const rec = asRecord(entry);
        const collection = normalizeCollection(rec?.collection);
        if (!collection) return [];
        return [{ collection, total: asNumber(rec?.total) }];
    });
}

function normalizeDestinationCounts(raw: unknown): MigrationDestinationCount[] {
    return asArray<unknown>(raw).map(entry => {
        const rec = asRecord(entry);
        return {
            destination_service: asString(rec?.destination_service),
            destination_account_id: optionalNumber(rec?.destination_account_id) ?? null,
            total: asNumber(rec?.total),
            collections: asArray<unknown>(rec?.collections).flatMap(cell => {
                const cellRec = asRecord(cell);
                const collection = normalizeCollection(cellRec?.collection);
                if (!collection) return [];
                const normalized: MigrationDestinationCollectionCount = {
                    collection,
                    total: asNumber(cellRec?.total),
                    supported: cellRec?.supported === true,
                    requested: cellRec?.requested === true,
                    reason: optionalString(cellRec?.reason),
                };
                return [normalized];
            }),
        };
    });
}

function normalizePreviewItems(raw: unknown): MigrationPreviewItem[] {
    return asArray<unknown>(raw).flatMap(entry => {
        const rec = asRecord(entry);
        const collection = normalizeCollection(rec?.collection);
        if (!collection) return [];
        return [{
            collection,
            external_id: asString(rec?.external_id),
            title: asString(rec?.title),
            subtitle: optionalString(rec?.subtitle),
            playlist_id: optionalString(rec?.playlist_id),
            playlist_name: optionalString(rec?.playlist_name),
        }];
    });
}

function normalizePreviewPage(raw: unknown): MigrationPreviewPage {
    const rec = asRecord(raw);
    return {
        items: normalizePreviewItems(rec?.items),
        next_cursor: optionalString(rec?.next_cursor),
        cancelled: rec?.cancelled === true,
        counts: normalizeCollectionCounts(rec?.counts),
        destinations: normalizeDestinationCounts(rec?.destinations),
    };
}

function normalizePreflightIssue(raw: unknown): MigrationPreflightIssue {
    const rec = asRecord(raw);
    const check = asString(rec?.check) as MigrationPreflightCheck;
    return {
        check: check === 'credentials' || check === 'capability' ? check : 'schema',
        message: asString(rec?.message),
    };
}

function normalizePreflightIssues(raw: unknown): MigrationPreflightIssue[] {
    return asArray<unknown>(raw).map(normalizePreflightIssue);
}

function normalizePreflightReport(raw: unknown): MigrationPreflightReport | null {
    const rec = asRecord(raw);
    if (!rec) return null;
    return {
        schema_version: asNumber(rec.schema_version),
        ready: rec.ready === true,
        schema_issues: normalizePreflightIssues(rec.schema_issues),
        source_issues: normalizePreflightIssues(rec.source_issues),
        destinations: asArray<unknown>(rec.destinations).map(entry => {
            const destination = asRecord(entry);
            return {
                destination_service: asString(destination?.destination_service),
                destination_account_id: optionalNumber(destination?.destination_account_id) ?? null,
                ready: destination?.ready === true,
                issues: normalizePreflightIssues(destination?.issues),
            };
        }),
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
    options: MigrationOptions,
    schedule?: MigrationTemplateScheduleInput
): Promise<number> {
    const payload: Record<string, unknown> = {
        name,
        description,
        sourceService,
        destinationService,
        options,
    };
    if (schedule) {
        payload.scheduleEnabled = schedule.schedule_enabled ?? false;
        payload.scheduleIntervalHours = schedule.schedule_interval_hours ?? null;
        payload.sourceAccountId = schedule.source_account_id ?? null;
        payload.destinationAccountId = schedule.destination_account_id ?? null;
        payload.playlistIds = schedule.playlist_ids ?? null;
    }
    return invoke('save_migration_template', payload);
}

export async function deleteMigrationTemplate(templateId: number): Promise<string> {
    return invoke('delete_migration_template', { templateId });
}

export async function runScheduledMigrationTemplateNow(templateId: number): Promise<string> {
    return invoke('run_scheduled_migration_template_now', { templateId });
}

export async function setMigrationTemplateScheduleEnabled(
    templateId: number,
    enabled: boolean
): Promise<boolean> {
    const raw = await invoke<unknown>('set_migration_template_schedule_enabled', {
        templateId,
        enabled,
    });
    return raw === true;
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

/**
 * M04 (#169): una página de dudosos. El backend solo devuelve los ítems sin
 * match o por debajo del umbral; el resto lo procesa el job automáticamente.
 */
export async function reviewMigrationCandidates(
    sourceService: string,
    destinationService: string,
    playlistIds: string[] | null,
    options: MigrationOptions | undefined,
    sourceAccountId: number | null,
    destinationAccountId: number | null,
    offset?: number,
    limit?: number
): Promise<MigrationReviewQueue> {
    validateMigrationAccounts(sourceService, destinationService, sourceAccountId, destinationAccountId);
    const raw = await invoke<unknown>('review_migration_candidates', {
        sourceService,
        destinationService,
        playlistIds,
        options: options || {
            match_threshold: 0.80,
            skip_unmatched: true,
            create_playlists: true,
            merge_existing: false,
            download_matched: true
        },
        sourceAccountId,
        destinationAccountId,
        offset: offset ?? 0,
        limit: limit ?? null,
    });
    return normalizeReviewQueue(raw);
}

/**
 * M04 (#169): acepta un destino, omite el ítem o borra la decisión. Queda
 * ligada a la ruta exacta origen → destino y el siguiente job la aplica.
 */
export async function decideMigrationReviewItem(
    sourceService: string,
    destinationService: string,
    sourceAccountId: number | null,
    destinationAccountId: number | null,
    sourceExternalId: string,
    action: MigrationReviewAction,
    destinationTrackId?: string | null
): Promise<MigrationReviewDecision> {
    validateMigrationAccounts(sourceService, destinationService, sourceAccountId, destinationAccountId);
    const raw = await invoke<unknown>('decide_migration_review_item', {
        sourceService,
        destinationService,
        sourceAccountId,
        destinationAccountId,
        sourceExternalId,
        action,
        destinationTrackId: destinationTrackId ?? null,
    });
    return normalizeReviewDecision(raw);
}

function normalizeReviewAction(value: unknown): MigrationReviewAction | null {
    return value === 'match' || value === 'skip' || value === 'clear' ? value : null;
}

function normalizeDestinationTrackMatch(raw: unknown): DestinationTrackMatch | null {
    const rec = asRecord(raw);
    const trackId = optionalString(rec?.track_id);
    if (!trackId) return null;
    const rawDuration = optionalNumber(rec?.duration_ms);
    return {
        track_id: trackId,
        title: asString(rec?.title),
        artist: asString(rec?.artist),
        album: optionalString(rec?.album),
        duration_ms: rawDuration !== undefined && rawDuration > 0 ? rawDuration : 0,
        quality: optionalString(rec?.quality),
        confidence: asNumber(rec?.confidence),
    };
}

function normalizeReviewItem(raw: unknown): MigrationReviewItem {
    const rec = asRecord(raw);
    const rawDuration = optionalNumber(rec?.duration_ms);
    return {
        source_external_id: asString(rec?.source_external_id),
        title: asString(rec?.title),
        artist: asString(rec?.artist),
        album: optionalString(rec?.album),
        duration_ms: rawDuration !== undefined && rawDuration > 0 ? rawDuration : null,
        playlist_id: optionalString(rec?.playlist_id),
        playlist_name: optionalString(rec?.playlist_name),
        match_confidence: asNumber(rec?.match_confidence),
        match_method: asString(rec?.match_method),
        suggested_destination_track_id: optionalString(rec?.suggested_destination_track_id),
        suggested_destination: normalizeDestinationTrackMatch(rec?.suggested_destination),
        decision_action: normalizeReviewAction(rec?.decision_action),
        decision_destination_track_id: optionalString(rec?.decision_destination_track_id),
    };
}

function normalizeReviewQueue(raw: unknown): MigrationReviewQueue {
    const rec = asRecord(raw);
    return {
        items: asArray<Record<string, unknown>>(rec?.items).map(normalizeReviewItem),
        scanned: asNumber(rec?.scanned),
        total: asNumber(rec?.total),
        threshold: asNumber(rec?.threshold),
        next_offset: optionalNumber(rec?.next_offset) ?? null,
    };
}

function normalizeReviewDecision(raw: unknown): MigrationReviewDecision {
    const rec = asRecord(raw);
    return {
        source_external_id: asString(rec?.source_external_id),
        action: normalizeReviewAction(rec?.action) ?? 'match',
        destination_track_id: optionalString(rec?.destination_track_id),
    };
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
    getMigrationItemsPage,
    getMigrationItemSummary,
    exportMigrationUnmatchedCsv,
    deleteMigration,
    getMigrationDestinations,
    previewMigration,
    preflightMigration,
    previewMigrationPage,
    cancelMigrationPreview,
    migrationPreflightReason,
    startMigration,
    cancelMigration,
    retryFailedItems,
    getMigrationJournal,
    undoMigration,
    getMigrationTemplates,
    saveMigrationTemplate,
    deleteMigrationTemplate,
    runScheduledMigrationTemplateNow,
    setMigrationTemplateScheduleEnabled,
    useMigrationTemplate,
    searchDestinationTrack,
    manualMatchItem,
    reviewMigrationCandidates,
    decideMigrationReviewItem,
    runMigrationAudit,
};

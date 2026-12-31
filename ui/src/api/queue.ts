/**
 * Queue API
 * 
 * Tauri commands for download queue management.
 */

import { invokeCommand } from './tauri';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';
import { asArray, asNumber, asRecord, pick, pickNumber, pickArray, optionalNumber, optionalBoolean } from './normalize';
import type {
    QueueItem,
    QueueStats,
    WorkerStatus,
    DownloadItem,
    PreflightBatchResponse,
    TrackPreflightResult,
    PreflightSummaryCounts,
    DownloadPreflightStatus,
} from './types';

export type {
    PreflightBatchResponse,
    TrackPreflightResult,
    PreflightSummaryCounts,
    DownloadPreflightStatus,
};

/**
 * Normalize quality labels to DB-valid values.
 * DB CHECK constraint accepts: 'hires', 'lossless', 'high', 'any', or NULL.
 */
const QUALITY_MAP: Record<string, string> = {
    'HI_RES_LOSSLESS': 'hires',
    'HI_RES': 'hires',
    '24-96': 'hires',
    '24-192': 'hires',
    'LOSSLESS': 'lossless',
    '16-44': 'lossless',
    'HIGH': 'high',
    'ANY': 'any',
    // Pass through already-valid values
    'hires': 'hires',
    'lossless': 'lossless',
    'high': 'high',
    'any': 'any',
};

function normalizeQuality(q?: string | null): string | undefined {
    if (!q) return undefined;
    // D-30: un valor desconocido ya no sube a Hi-Res; sin valor, manda Settings.
    return QUALITY_MAP[q] || QUALITY_MAP[q.toUpperCase()] || undefined;
}

function normalizePreflightSummary(raw: unknown): PreflightSummaryCounts {
    return {
        requested_total: pickNumber(raw, ['requested_total', 'requestedTotal']),
        eligible_total: pickNumber(raw, ['eligible_total', 'eligibleTotal']),
        ready_exact: pickNumber(raw, ['ready_exact', 'readyExact']),
        ready_fallback: pickNumber(raw, ['ready_fallback', 'readyFallback']),
        already_downloaded: pickNumber(raw, ['already_downloaded', 'alreadyDownloaded']),
        already_queued: pickNumber(raw, ['already_queued', 'alreadyQueued']),
        no_download_provider: pickNumber(raw, ['no_download_provider', 'noDownloadProvider']),
        ambiguous_source: pickNumber(raw, ['ambiguous_source', 'ambiguousSource']),
        rejected_quality: pickNumber(raw, ['rejected_quality', 'rejectedQuality']),
        stale_source: pickNumber(raw, ['stale_source', 'staleSource']),
        requires_auth: pickNumber(raw, ['requires_auth', 'requiresAuth']),
        network_retryable: pickNumber(raw, ['network_retryable', 'networkRetryable']),
    };
}

/**
 * Run preflight analysis on a batch of tracks without downloading audio (S138A)
 */
export async function preflightDownloadBatch(params: {
    trackIds: number[];
    serviceName?: string;
    qualityPreference?: string;
    strictQuality?: boolean;
    allowFallback?: boolean;
    // Legacy compatibility fields
    service?: string;
    quality?: string;
}): Promise<PreflightBatchResponse> {
    const raw = await invokeCommand<unknown>('preflight_download_batch', {
        trackIds: params.trackIds,
        serviceName: params.serviceName || params.service || undefined,
        qualityPreference: normalizeQuality(params.qualityPreference || params.quality),
        strictQuality: params.strictQuality ?? false,
        allowFallback: params.allowFallback ?? true,
    });
    return {
        summary: normalizePreflightSummary(pick(raw, ['summary'])),
        tracks: pickArray<TrackPreflightResult>(raw, ['tracks']),
        estimated_size_mb: pickNumber(raw, ['estimated_size_mb', 'estimatedSizeMb']),
    };
}

/** D-02/D-31: lectura de la fila más nueva a la más vieja. */
export interface QueueHistoryQuery {
    /** Solo filas con id menor: la página siguiente. */
    beforeId?: number;
    /** Texto buscado en título, artista, álbum, servicio y error. */
    search?: string;
    /** Solo filas de este trabajo de descarga. */
    jobId?: number;
    /** Solo filas del servicio indicado (normalizado en minúsculas). */
    service?: string;
    /** Solo filas `failed` cuya clase de fallo coincide (incluyendo `unknown`). */
    failureClasses?: string[];
}

/**
 * Get all items in the queue
 */
export async function getQueue(
    statuses?: string[] | string,
    limit?: number,
    afterId?: number,
    orderById?: boolean,
    history?: QueueHistoryQuery,
): Promise<QueueItem[]> {
    const statusFilter = Array.isArray(statuses) ? (statuses.length > 0 ? statuses[0] : undefined) : statuses;
    // `afterId`: solo filas con id mayor (los ids de la cola son crecientes).
    // `orderById` (#609): orden por id ascendente; el historial pagina con un
    // cursor `id > ?` y el orden de página y el cursor deben compartir clave,
    // o una página se salta filas.
    const raw = await invokeCommand<unknown>('get_queue', { statusFilter, statuses, limit, afterId, orderById, history });
    // Array identity is preserved intentionally: consumers mutate fetched queue
    // items (live progress updates) across polling refreshes.
    return asArray<QueueItem>(raw);
}

/** Filas concretas de la cola, por id. */
export async function getQueueRows(ids: number[]): Promise<QueueItem[]> {
    return asArray<QueueItem>(await invokeCommand<unknown>('get_queue', { ids }));
}

function normalizeFailureClasses(raw: unknown): Record<string, number> {
    return Object.fromEntries(
        Object.entries(asRecord(raw) ?? {}).map(([name, count]) => [name, asNumber(count)]),
    );
}

/**
 * Normalize queue statistics so every rendered counter has a safe numeric default.
 */
function normalizeQueueStats(raw: unknown): QueueStats {
    return {
        total: pickNumber(raw, ['total']),
        queued: pickNumber(raw, ['queued']),
        downloading: pickNumber(raw, ['downloading']),
        // Canonical backend key is 'completed'; older payloads used 'complete'.
        completed: pickNumber(raw, ['completed', 'complete']),
        failed: pickNumber(raw, ['failed']),
        paused: pickNumber(raw, ['paused']),
        cancelled: optionalNumber(pick(raw, ['cancelled'])),
        submitted: optionalNumber(pick(raw, ['submitted'])),
        active: optionalNumber(pick(raw, ['active'])),
        skipped: optionalNumber(pick(raw, ['skipped'])),
        deduplicated: optionalNumber(pick(raw, ['deduplicated'])),
        job_selected: optionalNumber(pick(raw, ['job_selected', 'jobSelected'])),
        job_eligible: optionalNumber(pick(raw, ['job_eligible', 'jobEligible'])),
        retry_scheduled: optionalNumber(pick(raw, ['retry_scheduled', 'retryScheduled'])),
        missing_sources: optionalNumber(pick(raw, ['missing_sources', 'missingSources'])),
        physical_files: optionalNumber(pick(raw, ['physical_files', 'physicalFiles'])),
        downloads_count: optionalNumber(pick(raw, ['downloads_count', 'downloadsCount'])),
        success_rate: optionalNumber(pick(raw, ['success_rate', 'successRate'])),
        failure_classes: normalizeFailureClasses(pick(raw, ['failure_classes', 'failureClasses'])),
    };
}

/**
 * Get queue statistics
 */
export async function getQueueStats(): Promise<QueueStats> {
    return normalizeQueueStats(await invokeCommand<unknown>('get_queue_stats'));
}

/**
 * Get download queue (legacy)
 */
export async function getDownloadQueue(): Promise<DownloadItem[]> {
    return invokeCommand<DownloadItem[]>('get_download_queue');
}

/**
 * Get failed downloads
 */
export async function getFailedDownloads(): Promise<DownloadItem[]> {
    return invokeCommand<DownloadItem[]>('get_failed_downloads');
}

/**
 * Update queue item priority
 */
export async function updatePriority(id: number, priority: number): Promise<void> {
    return invokeCommand<void>('update_queue_priority', { queueId: id, priority });
}


/**
 * Cancel a queue item
 */
export async function cancelItem(id: number): Promise<void> {
    await invokeCommand<void>('cancel_queue_item', { queueId: id });
    invalidateLibraryPages('download');
}


/**
 * Retry a failed queue item
 */
export async function retryItem(id: number): Promise<void> {
    await invokeCommand<void>('retry_queue_item', { queueId: id });
    invalidateLibraryPages('download');
}


/**
 * Retry all failed items
 */
export async function retryAllFailed(): Promise<number> {
    return asNumber(await invokeCommand<unknown>('retry_failed_downloads'));
}

/** #766: reintenta las filas fallidas de unas clases de fallo; devuelve cuántas. */
export async function retryFailedByClass(classes: string[]): Promise<number> {
    return asNumber(await invokeCommand<unknown>('retry_failed_by_class', { classes }));
}

/**
 * Clear all failed downloads
 */
export async function clearAllFailed(): Promise<string> {
    return invokeCommand<string>('clear_failed_downloads');
}

/**
 * Clear queue items by status
 */
export async function clearQueue(status?: string): Promise<number> {
    const cleared = await invokeCommand<unknown>('clear_queue', { status });
    return typeof cleared === 'number' ? cleared : 0;
}

/**
 * Clear download history records (finished queue entries: complete/failed/cancelled),
 * optionally scoped to specific tracks. Preserves the downloads ledger.
 */
export async function clearDownloadHistory(trackIds?: number[]): Promise<number> {
    const cleared = await invokeCommand<unknown>('clear_download_history', {
        trackIds: trackIds ?? null
    });
    return typeof cleared === 'number' ? cleared : 0;
}

/**
 * Remove specific item from queue
 */
export async function removeFromQueue(id: number): Promise<void> {
    return invokeCommand<void>('remove_from_queue', { queueId: id });
}

/**
 * Count completed queue rows whose final file (downloads ledger) no longer
 * exists on disk. Read-only: never deletes anything.
 */
export async function countMissingDownloadFiles(): Promise<number> {
    const count = await invokeCommand<unknown>('count_missing_download_files');
    return typeof count === 'number' ? count : 0;
}

/**
 * Delete only the completed queue rows whose final file no longer exists.
 * Files on disk and the downloads ledger are untouched.
 */
export async function removeMissingDownloadRows(): Promise<number> {
    const removed = await invokeCommand<unknown>('remove_missing_download_rows');
    return typeof removed === 'number' ? removed : 0;
}


/**
 * Restore interrupted downloads
 */
export async function restoreInterrupted(): Promise<number> {
    const restored = await invokeCommand<unknown>('restore_interrupted_downloads');
    return typeof restored === 'number' ? restored : 0;
}

// ==============================================
// WORKER CONTROL
// ==============================================

/**
 * Get worker status
 */
export async function getWorkerStatus(): Promise<WorkerStatus> {
    const raw = await invokeCommand<unknown>('get_worker_status');
    return {
        running: pick(raw, ['running']) === true,
        paused: pick(raw, ['paused']) === true,
        active_downloads: pickNumber(raw, ['active_downloads', 'activeDownloads']),
        max_concurrent: pickNumber(raw, ['max_concurrent', 'maxConcurrent']),
        is_running: optionalBoolean(pick(raw, ['is_running', 'isRunning'])),
        is_paused: optionalBoolean(pick(raw, ['is_paused', 'isPaused'])),
        current_downloads: optionalNumber(pick(raw, ['current_downloads', 'currentDownloads'])),
        total_processed: optionalNumber(pick(raw, ['total_processed', 'totalProcessed'])),
        total_failed: optionalNumber(pick(raw, ['total_failed', 'totalFailed'])),
    };
}

/**
 * Pause all downloads
 */
export async function pauseDownloads(): Promise<void> {
    return invokeCommand<void>('pause_downloads');
}

/**
 * Resume all downloads
 */
export async function resumeDownloads(): Promise<void> {
    return invokeCommand<void>('resume_downloads');
}

/**
 * Set max concurrent downloads
 */
export async function setMaxConcurrent(count: number): Promise<void> {
    return invokeCommand<void>('set_max_concurrent_downloads', { max: count });
}

/**
 * Start worker (alias for resume)
 */
export async function startWorker(): Promise<void> {
    return invokeCommand<void>('start_worker');
}

/**
 * Resume worker (alias)
 */
export async function resumeWorker(): Promise<void> {
    return invokeCommand<void>('resume_worker');
}

/**
 * Pause worker (alias)
 */
export async function pauseWorker(): Promise<void> {
    return invokeCommand<void>('pause_worker');
}

// Export as namespace
export const queueApi = {
    getQueue,
    getQueueRows,
    getQueueStats,
    getDownloadQueue,
    getFailedDownloads,
    updatePriority,
    cancelItem,
    retryItem,
    retryAllFailed,
    clearAllFailed,
    clearQueue,
    clearDownloadHistory,
    removeFromQueue,
    countMissingDownloadFiles,
    removeMissingDownloadRows,
    restoreInterrupted,
    getWorkerStatus,
    pauseDownloads,
    resumeDownloads,
    startWorker,
    resumeWorker,
    pauseWorker,
    setMaxConcurrent,
    retryFailedByClass,
};



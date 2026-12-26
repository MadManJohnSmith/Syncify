/**
 * The only way into the download queue (#741).
 *
 * Every view, component and composable calls `enqueueDownloads`, and only this
 * file invokes the `enqueue_downloads` command. The gate in
 * `__tests__/api/download_enqueue_single_path.spec.ts` fails on any other path.
 */

import { invokeCommand } from './tauri'
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation'
import { asArray, asString, pick, pickArray, pickNumber } from './normalize'
import type { TrackPreflightResult } from './types'
import type { LibraryActionSummary, LibraryBatchAction, LibrarySelection } from './types/library'
import type {
    CreateCatalogDownloadJobRequest,
    CreateCatalogDownloadJobResponse,
    CreateDownloadJobResponse,
    DownloadJobRequest,
} from './downloadJobs'
import type { UrlParseResult } from './types'

export interface TracksDownloadRequest {
    target: 'tracks'
    trackIds: number[]
    priority?: number
    qualityPreference?: string
    /** Only this provider; omit to follow the configured download priority. */
    serviceName?: string
    allowFallback?: boolean
    smartStudioOrigin?: boolean
    /** How the download job groups the rows. */
    jobKind?: 'single' | 'selection' | 'album' | 'artist' | 'playlist'
    /** Playlist of origin: closing the job writes its .m3u8 into the library. */
    playlistId?: number
    /** C-47: the job's name in Downloads (the album or artist). */
    jobLabel?: string
}

export interface RedownloadRequest {
    target: 'redownload'
    trackIds: number[]
    priority?: number
    qualityPreference?: string
}

export interface SelectionDownloadRequest {
    target: 'selection'
    selection: LibrarySelection
    action: LibraryBatchAction
    previewedTotal?: number | null
    previewedEligible?: number | null
}

export type EnqueueDownloadsRequest =
    | TracksDownloadRequest
    | RedownloadRequest
    | SelectionDownloadRequest
    | { target: 'job'; request: DownloadJobRequest }
    | { target: 'catalog'; request: CreateCatalogDownloadJobRequest }
    | { target: 'url'; url: string }
    /** A cancelled queue row again, with the options it was asked with. */
    | { target: 'requeue'; queueId: number }

export interface EnqueueTracksResult {
    jobId: number
    selected: number
    enqueued: number
    /** Already downloaded or already in the queue. */
    deduplicated: number
    /** No downloadable source, no account, or the row could not be written. */
    skipped: number
    /** One reason per track that did not enter the queue. */
    skipReasons: string[]
    tracks: TrackPreflightResult[]
}

/** DB CHECK constraint accepts: 'hires', 'lossless', 'high', 'any', or NULL. */
const QUALITY_MAP: Record<string, string> = {
    HI_RES_LOSSLESS: 'hires',
    HI_RES: 'hires',
    '24-96': 'hires',
    '24-192': 'hires',
    LOSSLESS: 'lossless',
    '16-44': 'lossless',
    HIGH: 'high',
    ANY: 'any',
    hires: 'hires',
    lossless: 'lossless',
    high: 'high',
    any: 'any',
}

function normalizeQuality(q?: string | null): string | undefined {
    if (!q) return undefined
    // D-30: un valor desconocido ya no sube a Hi-Res; sin valor, manda Settings.
    return QUALITY_MAP[q] || QUALITY_MAP[q.toUpperCase()] || undefined
}

function normalizeTracksResult(raw: unknown, requested: number): EnqueueTracksResult {
    return {
        jobId: pickNumber(raw, ['jobId', 'job_id']),
        selected: pickNumber(raw, ['selected']) || requested,
        enqueued: pickNumber(raw, ['enqueued']),
        deduplicated: pickNumber(raw, ['deduplicated']),
        skipped: pickNumber(raw, ['skipped']),
        skipReasons: asArray<unknown>(pick(raw, ['skipReasons', 'skip_reasons']))
            .map((reason) => asString(reason))
            .filter((reason) => reason.length > 0),
        tracks: pickArray<TrackPreflightResult>(raw, ['tracks']),
    }
}

export function enqueueDownloads(request: TracksDownloadRequest): Promise<EnqueueTracksResult>
export function enqueueDownloads(request: RedownloadRequest): Promise<{ jobId: number }>
export function enqueueDownloads(request: SelectionDownloadRequest): Promise<LibraryActionSummary>
export function enqueueDownloads(request: { target: 'job'; request: DownloadJobRequest }): Promise<CreateDownloadJobResponse>
export function enqueueDownloads(request: { target: 'catalog'; request: CreateCatalogDownloadJobRequest }): Promise<CreateCatalogDownloadJobResponse>
export function enqueueDownloads(request: { target: 'url'; url: string }): Promise<UrlParseResult>
export function enqueueDownloads(request: { target: 'requeue'; queueId: number }): Promise<{ jobId: number }>
export async function enqueueDownloads(request: EnqueueDownloadsRequest): Promise<unknown> {
    const wire =
        request.target === 'tracks' || request.target === 'redownload'
            ? { ...request, qualityPreference: normalizeQuality(request.qualityPreference) }
            : request
    const raw = await invokeCommand<unknown>('enqueue_downloads', { request: wire })
    // L13/L14 (#109, #110): las filas pasan a «queued»; la caché de páginas de
    // la biblioteca deja de servir las anteriores.
    invalidateLibraryPages('download')
    return request.target === 'tracks' ? normalizeTracksResult(raw, request.trackIds.length) : raw
}

/**
 * El backend no crea un job cuando todo lo pedido ya está en cola o en curso
 * (`JobError::AlreadyQueued`).
 */
export function isAlreadyQueued(error: unknown): boolean {
    return String(error).includes('AlreadyQueued:')
}

/** Why nothing entered the queue, or `null` when something did. */
export function enqueueRefusal(result: EnqueueTracksResult): string | null {
    if (result.enqueued > 0) return null
    return result.skipReasons[0] ?? 'No track was queued'
}

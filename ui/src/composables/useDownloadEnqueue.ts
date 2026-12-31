import {
    enqueueDownloads,
    enqueueRefusal,
    type EnqueueTracksResult,
    type TracksDownloadRequest,
} from '@/api/downloadEnqueue'
import { useToast } from './useToast'
import { reportSourceAwareError } from './useActionError'

export type DownloadSuccessMessage = string | ((result: EnqueueTracksResult) => string)

export interface BaseDownloadEnqueueOptions {
    /** Optional quality preference; omitted from the request payload when not provided. */
    qualityPreference?: string
    /** Only this provider; omit to follow the configured download priority. */
    serviceName?: string
    /** Queue priority for the download job. */
    priority?: number
    /** Allow fallback to other providers (defaults to true). */
    allowFallback?: boolean
    /** How the download job groups the rows. */
    jobKind?: TracksDownloadRequest['jobKind']
    /** Human-readable job label shown in Downloads. */
    jobLabel?: string
    /** Playlist of origin: closing the job writes its .m3u8 into the library. */
    playlistId?: number
    /** Custom success toast title. */
    successTitle?: string
    /** Custom success toast description or formatter receiving the enqueue result. */
    successDescription?: DownloadSuccessMessage
    /** Custom fallback error toast title when the error is not SourceIdentityMissing. */
    errorTitle?: string
    /** Custom description when SourceIdentityMissing is detected. */
    missingSourceMessage?: string
}

export interface EnqueueTrackDownloadOptions extends BaseDownloadEnqueueOptions {
    trackId: number
    /** Optional track title used in success, refusal, and missing-source toasts. */
    title?: string
}

export interface EnqueueTrackBatchDownloadOptions extends BaseDownloadEnqueueOptions {
    trackIds: number[]
}

function buildTracksRequest(
    trackIds: number[],
    options: BaseDownloadEnqueueOptions,
): TracksDownloadRequest {
    const request: TracksDownloadRequest = {
        target: 'tracks',
        trackIds,
        allowFallback: options.allowFallback ?? true,
    }
    if (options.qualityPreference !== undefined) {
        request.qualityPreference = options.qualityPreference
    }
    if (options.serviceName !== undefined) {
        request.serviceName = options.serviceName
    }
    if (options.priority !== undefined) {
        request.priority = options.priority
    }
    if (options.jobKind !== undefined) {
        request.jobKind = options.jobKind
    }
    if (options.jobLabel !== undefined) {
        request.jobLabel = options.jobLabel
    }
    if (options.playlistId !== undefined) {
        request.playlistId = options.playlistId
    }
    return request
}

function resolveSuccessDescription(
    custom: DownloadSuccessMessage | undefined,
    result: EnqueueTracksResult,
    fallback?: string,
): string | undefined {
    if (typeof custom === 'function') {
        return custom(result)
    }
    if (custom !== undefined) {
        return custom
    }
    return fallback
}

export function useDownloadEnqueue() {
    const toast = useToast()

    async function enqueueTrackDownload(
        options: EnqueueTrackDownloadOptions,
    ): Promise<EnqueueTracksResult | null> {
        try {
            const res = await enqueueDownloads(buildTracksRequest([options.trackId], options))
            const refusal = enqueueRefusal(res)
            if (refusal) {
                const detail = options.title ? `${options.title}: ${refusal}` : refusal
                toast.warning('Not queued', detail)
            } else {
                const description = resolveSuccessDescription(
                    options.successDescription,
                    res,
                    options.title,
                )
                toast.success(options.successTitle ?? 'Queued for download', description)
            }
            return res
        } catch (error) {
            const defaultMissingMessage = options.title
                ? `Track "${options.title}" has no available streaming provider source.`
                : 'This track has no available streaming provider source.'
            reportSourceAwareError({
                error,
                fallbackTitle: options.errorTitle ?? 'Failed to queue download',
                missingSourceMessage: options.missingSourceMessage ?? defaultMissingMessage,
            })
            return null
        }
    }

    async function enqueueTrackBatchDownload(
        options: EnqueueTrackBatchDownloadOptions,
    ): Promise<EnqueueTracksResult | null> {
        try {
            const res = await enqueueDownloads(buildTracksRequest(options.trackIds, options))
            const refusal = enqueueRefusal(res)
            if (refusal) {
                toast.warning('Nothing queued', refusal)
            } else {
                const defaultDescription = `${res.enqueued} track${res.enqueued === 1 ? '' : 's'}`
                const description = resolveSuccessDescription(
                    options.successDescription,
                    res,
                    defaultDescription,
                )
                toast.success(options.successTitle ?? 'Queued for download', description)
            }
            return res
        } catch (error) {
            reportSourceAwareError({
                error,
                fallbackTitle: options.errorTitle ?? 'Failed to queue download',
                missingSourceMessage: options.missingSourceMessage,
            })
            return null
        }
    }

    return {
        enqueueTrackDownload,
        enqueueTrackBatchDownload,
    }
}

/** Una fila de la cola, tal como la pintan la lista y el panel de Descargas. */
import { parseSqliteUtc } from '@/utils/statusTelemetry'
import type { QueueItem } from '@/api/types'
import { formatServiceName } from '@/composables/useGlobalTasks'
import { formatDownloadPhase } from '@/utils/downloadPhase'
import { deliveredSpec, formatQualityLabel } from '@/utils/downloadQuality'
import { describeFailure, type FailureAction, type FailureInfo } from '@/utils/downloadFailure'

export interface DownloadTimelineEntry {
    phase: string
    timestamp: number
    message?: string | null
}

export interface PhaseTimings {
    transfer_ms?: number
    validate_audio_ms?: number
    metadata_duration_ms?: number
    lyrics_duration_ms?: number
    cover_duration_ms?: number
    tagging_duration_ms?: number
    total_duration_ms?: number
    throughput_mibps?: number
    [key: string]: number | undefined
}

/** La fila de `get_queue` más lo que traen los eventos de progreso. */
export interface EnrichedQueueItem extends QueueItem {
    percent?: number | null
    bytes_downloaded?: number | null
    total_bytes?: number | null
    instant_kbps?: number | null
    average_kbps?: number | null
    phase?: string | null
    message?: string | null
    timeline?: DownloadTimelineEntry[]
    phase_timings?: PhaseTimings | null
    /** Filled by `get_queue` when the backend resolves the cover art from disk. */
    cover_art_url?: string | null
}

export type RowStatus = 'downloading' | 'queued' | 'failed' | 'complete' | 'skipped' | 'cancelled'

const STATUS_LABEL: Record<RowStatus, string> = {
    downloading: 'Downloading',
    queued: 'Queued',
    failed: 'Failed',
    complete: 'Done',
    skipped: 'Skipped',
    cancelled: 'Cancelled',
}

/**
 * D-03: un fallo con reintento automático programado (`next_attempt_at` en el
 * futuro, en UTC) no es un fallo final: el worker lo volverá a intentar solo.
 */
export function scheduledRetryAt(item: { status?: string | null; next_attempt_at?: string | null }, now = Date.now()): Date | null {
    if (item.status !== 'failed' || !item.next_attempt_at) return null
    const at = parseSqliteUtc(item.next_attempt_at)
    return at && at.getTime() > now ? at : null
}

export function rowStatus(item: EnrichedQueueItem): RowStatus | null {
    switch (item.status) {
        case 'failed':
            return scheduledRetryAt(item) ? 'queued' : 'failed'
        case 'downloading':
        case 'queued':
            return item.status
        case 'complete':
        case 'completed':
            return 'complete'
        case 'cancelled':
            return item.failure_class === 'no_provider' ? 'skipped' : 'cancelled'
        default:
            return null
    }
}

export interface DownloadRow {
    id: number
    trackId: number
    status: RowStatus
    statusLabel: string
    title: string
    artist: string
    album: string
    serviceLabel: string
    /** El servicio tal como lo guarda el backend, en minúsculas. */
    serviceId: string
    /** D-04: por qué una fila en cola no avanza aunque haya hueco. */
    blocked: 'auth' | 'provider_down' | null
    /** D-29: completada, pero el fichero ya no está. */
    missing: boolean
    requestedLabel: string
    /** Del fichero verificado; `null` mientras no conste. */
    deliveredLabel: string | null
    /** La entrega quedó por debajo de lo pedido. */
    belowRequest: boolean
    accountLabel: string
    jobId: number | null
    failure: FailureInfo | null
    /** Columna «Progress / what to do». */
    note: string
    percent: number | null
    resultLabel: string | null
}

export interface RowContext {
    accountLabel: (item: EnrichedQueueItem) => string
    /** Velocidad global, para filas cuyo aviso no trae la suya. */
    throughputKbps: number
    paused: boolean
}

export function formatBytes(bytes: number | undefined | null): string {
    if (!bytes || bytes <= 0) return '0 B'
    const kb = bytes / 1024
    if (kb < 1024) return `${kb.toFixed(1)} KB`
    const mb = kb / 1024
    if (mb < 1024) return `${mb.toFixed(1)} MB`
    return `${(mb / 1024).toFixed(2)} GB`
}

export function formatSpeed(kbps: number | undefined | null): string {
    if (!kbps || kbps <= 0) return '0 KB/s'
    if (kbps >= 1024) return `${(kbps / 1024).toFixed(1)} MB/s`
    return `${Math.round(kbps)} KB/s`
}

export function itemTitle(item: EnrichedQueueItem): string {
    return item.target_title || item.title || 'Unknown Track'
}

export function itemArtist(item: EnrichedQueueItem): string {
    return item.target_artist || item.artist || 'Unknown Artist'
}

export function itemAlbum(item: EnrichedQueueItem): string {
    return item.album || item.target_album || ''
}

export function itemService(item: EnrichedQueueItem): string {
    return item.effective_service || item.service_name || item.service || ''
}

function resultLabel(item: EnrichedQueueItem, providerFallback: boolean, belowRequest: boolean): string {
    const decision = item.quality_decision
    if (decision === 'CompletedWithQualityFallback') return 'Completed with quality fallback'
    if (decision === 'CompletedWithProviderFallback') return 'Completed with provider fallback'
    if (decision === 'CompletedExactQuality') return 'Completed exact quality'
    if (decision === 'CompletedWithQualityShortfall') return 'Completed below requested quality'
    if (belowRequest) return 'Completed with quality fallback'
    if (providerFallback) return 'Completed with provider fallback'
    return 'Completed exact quality'
}

export function usedProviderFallback(item: EnrichedQueueItem): boolean {
    const effective = itemService(item)
    const original = item.original_service || item.service_name || item.service || effective
    return Boolean(item.provider_fallback_used) || original.toLowerCase() !== effective.toLowerCase()
}

/** «1m 05s», «42s»; `null` si no hay dato para calcularlo. */
export function formatEta(seconds: number | null | undefined): string | null {
    if (seconds == null || !Number.isFinite(seconds) || seconds < 0) return null
    const total = Math.ceil(seconds)
    if (total < 60) return `${Math.max(1, total)}s`
    const minutes = Math.floor(total / 60)
    const rest = total % 60
    if (minutes < 60) return rest > 0 ? `${minutes}m ${String(rest).padStart(2, '0')}s` : `${minutes}m`
    const hours = Math.floor(minutes / 60)
    return `${hours}h ${String(minutes % 60).padStart(2, '0')}m`
}

/**
 * Lo que falta de una pista: bytes restantes entre la velocidad. Solo con
 * tamaño total y velocidad medida; sin ellos no se inventa un tiempo.
 */
export function trackEtaSeconds(item: EnrichedQueueItem, kbps: number): number | null {
    if (!item.total_bytes || item.total_bytes <= 0 || kbps <= 0) return null
    const remaining = item.total_bytes - (item.bytes_downloaded ?? 0)
    if (remaining <= 0) return null
    return remaining / (kbps * 1024)
}

function activeNote(item: EnrichedQueueItem, _context: RowContext): string {
    // D-05: cada fila con su velocidad; sin la suya muestra «—», no la de otra pista.
    const kbps = item.instant_kbps || 0
    const speed = kbps > 0 ? formatSpeed(kbps) : '—'
    if (item.total_bytes) {
        const eta = formatEta(trackEtaSeconds(item, kbps))
        const progress = `${formatBytes(item.bytes_downloaded)} / ${formatBytes(item.total_bytes)} • ${speed}`
        return eta ? `${progress} • ${eta} left` : progress
    }
    if (item.bytes_downloaded) return `${formatBytes(item.bytes_downloaded)} downloaded • ${speed}`
    return formatDownloadPhase(item.phase || 'downloading', {
        status: item.status,
        message: item.message,
        instantKbps: item.instant_kbps || undefined,
    })
}

function queuedNote(item: EnrichedQueueItem, context: RowContext): string {
    const service = itemService(item)
    const name = service ? formatServiceName(service) : 'The provider'
    if (item.blocked_reason === 'auth') return `Waiting: ${name} sign-in expired`
    if (item.blocked_reason === 'provider_down') return `Waiting: ${name} is not responding, retrying shortly`
    const retryAt = scheduledRetryAt(item)
    if (retryAt) return `Retrying at ${retryAt.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}`
    if (item.next_attempt_at) return 'Retries automatically'
    if (item.error_message) return `Waiting: ${item.error_message}`
    return context.paused ? 'Queue paused' : 'Waiting for a slot'
}

export function toDownloadRow(item: EnrichedQueueItem, status: RowStatus, context: RowContext): DownloadRow {
    const service = itemService(item)
    const serviceLabel = service ? formatServiceName(service) : 'Auto'
    const requestedLabel = formatQualityLabel(item.requested_quality || item.quality_preference || item.quality)
    const deliveredLabel = deliveredSpec(item)
    // `quality_fallback_used` también marca un FLAC por debajo de lo pedido:
    // «con pérdida» lo dice el formato entregado, no esa bandera.
    const lossyFallback = item.effective_format === 'AAC' || item.quality_decision === 'CompletedWithQualityFallback'
    const belowRequest =
        status === 'complete' && (lossyFallback || item.quality_decision === 'CompletedWithQualityShortfall')
    const failure =
        status === 'failed' || status === 'skipped'
            ? describeFailure(item.failure_class, {
                  service: service ? formatServiceName(service) : 'Provider',
                  requested: requestedLabel,
                  message: item.error_message,
                  detail: item.failure_detail,
              })
            : null
    const missing = status === 'complete' && Boolean(item.missing_since)
    const result = status === 'complete' ? resultLabel(item, usedProviderFallback(item), lossyFallback) : null
    const percent =
        status !== 'downloading'
            ? null
            : item.percent !== undefined
              ? item.percent
              : item.total_bytes
                ? item.progress_percent
                : null

    let note = ''
    if (failure) note = failure.title
    else if (status === 'downloading') note = activeNote(item, context)
    else if (status === 'queued') note = queuedNote(item, context)
    else if (status === 'cancelled') note = 'Cancelled'
    else note = missing ? 'The file was moved or deleted outside Syncify' : (result ?? '')

    return {
        id: item.id,
        trackId: item.track_id,
        status,
        statusLabel: missing ? 'File missing' : STATUS_LABEL[status],
        title: itemTitle(item),
        artist: itemArtist(item),
        album: itemAlbum(item),
        serviceLabel,
        serviceId: service.toLowerCase(),
        blocked: status === 'queued' ? (item.blocked_reason ?? null) : null,
        missing,
        requestedLabel,
        deliveredLabel,
        belowRequest,
        accountLabel: context.accountLabel(item),
        jobId: item.job_id ?? null,
        failure,
        note,
        percent,
        resultLabel: result,
    }
}

export function actionLabel(action: FailureAction, row: DownloadRow): string {
    switch (action) {
        case 'retry':
            return 'Retry'
        case 'accounts':
            return (row.failure?.cause === 'auth' || row.blocked === 'auth') && row.serviceLabel !== 'Auto'
                ? `Reconnect ${row.serviceLabel}`
                : 'Open Accounts'
        case 'search':
            return 'Search catalog'
        case 'settings':
            return 'Download settings'
        case 'review':
            return 'Review matches'
    }
}

export function attemptsLabel(item: EnrichedQueueItem): string {
    const count = item.retry_count ?? 0
    return count < 99 ? String(count) : 'Stopped after a terminal failure (attempt count unavailable)'
}

/** «Copy report»: sin cuenta ni rutas, que se puede pegar en un issue. */
export function buildDownloadReport(row: DownloadRow, item: EnrichedQueueItem): string {
    const lines: Array<[string, string | null | undefined]> = [
        ['Track', `${row.artist} - ${row.title}`],
        ['Album', row.album],
        ['Status', row.statusLabel],
        ['Problem', row.failure?.title],
        ['Failure class', item.failure_class],
        ['Service', row.serviceLabel],
        ['Asked for', row.requestedLabel],
        ['Delivered', row.deliveredLabel],
        ['Attempts', attemptsLabel(item)],
        ['Error', item.error_message],
        ['Last error', item.last_error],
        ['Decision', item.decision_reason],
        ['Timeline', item.timeline?.map((step) => step.phase).join(' > ')],
    ]
    return lines
        .filter(([, value]) => Boolean(value))
        .map(([label, value]) => `${label}: ${value}`)
        .join('\n')
}

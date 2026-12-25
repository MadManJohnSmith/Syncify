/**
 * Reviews → Downloads (#939, puntos 3 y 4): entregas que el gate de entrega no
 * pudo confirmar. El fichero está en la cuarentena de rechazos y espera
 * «Keep anyway» (vuelve a su sitio y la descarga se completa) o «Reject» (se
 * borra de la cuarentena).
 */
import { invoke } from '@tauri-apps/api/core'
import { asArray, asBoolean, asNumber, asRecord, asString, optionalString } from './normalize'

/** `edition_variant`: misma pista en otra edición o master. `identity_conflict`: el gate pidió revisión. */
export type DownloadReviewKind = 'edition_variant' | 'identity_conflict'
export type DownloadReviewAction = 'keep' | 'reject'

export interface DownloadReview {
    id: number
    queueId: number
    trackId: number
    kind: DownloadReviewKind
    title: string
    artist: string
    service: string | null
    serviceTrackId: string | null
    /** El veredicto del gate tal como lo escribió. */
    evidence: string
    quarantinedPath: string
    destinationPath: string
    createdAt: string
    /** El fichero sigue en la cuarentena. */
    filePresent: boolean
}

function review(raw: unknown): DownloadReview | null {
    const rec = asRecord(raw)
    if (!rec) return null
    const kind = asString(rec.kind)
    return {
        id: asNumber(rec.id),
        queueId: asNumber(rec.queue_id),
        trackId: asNumber(rec.track_id),
        kind: kind === 'identity_conflict' ? 'identity_conflict' : 'edition_variant',
        title: asString(rec.title),
        artist: asString(rec.artist),
        service: optionalString(rec.service),
        serviceTrackId: optionalString(rec.service_track_id),
        evidence: asString(rec.evidence),
        quarantinedPath: asString(rec.quarantined_path),
        destinationPath: asString(rec.destination_path),
        createdAt: asString(rec.created_at),
        filePresent: asBoolean(rec.file_present),
    }
}

export async function listDownloadReviews(): Promise<DownloadReview[]> {
    return asArray(await invoke<unknown>('list_download_reviews'))
        .map(review)
        .filter((r): r is DownloadReview => r !== null)
}

export async function resolveDownloadReview(reviewId: number, action: DownloadReviewAction): Promise<void> {
    await invoke('resolve_download_review', { reviewId, action })
}

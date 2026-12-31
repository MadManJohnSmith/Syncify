/**
 * Qué significa cada `download_queue.failure_class` para la persona (#766).
 *
 * La clase la fija el backend (`worker::failure_class_for`) y es estable; aquí
 * solo se traduce. No se deduce nada del texto de `error_message`.
 */

import type { FailureDetail } from '@/api/types/downloads'

export type FailureCause =
    | 'auth'
    | 'account'
    | 'identity'
    | 'quality'
    | 'no_source'
    | 'network'
    | 'timeout'
    | 'verification'
    | 'disk'
    | 'other'

export type FailureAction = 'retry' | 'accounts' | 'search' | 'settings' | 'review'

export interface FailureInfo {
    cause: FailureCause
    title: string
    /** Qué pasó. */
    what: string
    /** Specific plain-language reasons emitted by the backend (optional). */
    reasons?: string[]
    /** Qué puede hacer la persona. */
    todo: string
    /** La primera es la principal. */
    actions: FailureAction[]
}

/** La clase con la que el backend cuenta las filas sin clasificar. */
export const UNCLASSIFIED_FAILURE = 'unknown'

/** Orden y etiqueta de los chips «Problems». */
export const FAILURE_CAUSES: ReadonlyArray<{ cause: FailureCause; label: string }> = [
    { cause: 'auth', label: 'Sign-in expired' },
    { cause: 'account', label: 'Account problem' },
    { cause: 'identity', label: 'No certain match' },
    { cause: 'quality', label: 'Quality not available' },
    { cause: 'no_source', label: 'No source' },
    { cause: 'network', label: 'Network' },
    { cause: 'timeout', label: 'Timed out' },
    { cause: 'verification', label: 'Failed verification' },
    { cause: 'disk', label: 'Folder or tags' },
    { cause: 'other', label: 'Unexpected' },
]

interface FailureContext {
    /** Nombre visible del servicio, p. ej. «Qobuz». */
    service: string
    /** Calidad pedida, tal como se muestra. */
    requested: string
    /** Mensaje guardado por el backend; solo se muestra, no se interpreta. */
    message?: string | null
    /** Detalle estructurado emitido por el backend; se muestra sin interpretar `error_message`. */
    detail?: FailureDetail | null
}

type Describe = (context: FailureContext) => Omit<FailureInfo, 'cause'>

const unexpected: Describe = ({ service }) => ({
    title: `Unexpected error from ${service}`,
    what: 'The download stopped with an error that has no known fix.',
    todo: 'Retry. If it fails again, copy the report.',
    actions: ['retry'],
})

const signInExpired: Describe = ({ service }) => ({
    title: `${service} sign-in expired`,
    what: `${service} rejected the saved sign-in.`,
    todo: 'Reconnect the account, then retry.',
    actions: ['accounts', 'retry'],
})

const CATALOG: Record<string, { cause: FailureCause; describe: Describe }> = {
    auth_invalid: { cause: 'auth', describe: signInExpired },
    auth_refreshable: { cause: 'auth', describe: signInExpired },
    account_unavailable: {
        cause: 'account',
        // El backend ya nombra servicio y causa en el mensaje (#545).
        describe: ({ message }) => ({
            title: 'No account can get this track',
            what: message || 'No configured account can download this track.',
            todo: 'Check your accounts, then retry.',
            actions: ['accounts', 'retry'],
        }),
    },
    entitlement_denied: {
        cause: 'account',
        describe: ({ service }) => ({
            title: `${service} refused playback`,
            what: 'The account plan does not allow this track.',
            todo: 'Use another account or plan, then retry.',
            actions: ['accounts', 'retry'],
        }),
    },
    qobuz_preview_payload: {
        cause: 'account',
        describe: () => ({
            title: 'Only a 30 s preview arrived',
            what: 'Qobuz sent a preview instead of the full track.',
            todo: 'Check the account plan or use another account.',
            actions: ['accounts', 'retry'],
        }),
    },
    identity_conflict: {
        cause: 'identity',
        describe: () => ({
            title: 'No certain edition match',
            what: 'The edition could not be confirmed, so nothing was downloaded.',
            todo: 'Find the edition you want, or check the review queue. Retrying alone gives the same result.',
            actions: ['search', 'review', 'retry'],
        }),
    },
    needs_review: {
        cause: 'identity',
        // #939: el fichero está en la cuarentena y espera Keep anyway / Reject.
        describe: () => ({
            title: 'Waiting for your decision in Reviews',
            what: 'The file could not be confirmed as this exact track, so it was kept aside in Rejected downloads.',
            todo: 'Open Reviews → Downloads and choose Keep anyway or Reject.',
            actions: ['review'],
        }),
    },
    metadata_resolution_failed: {
        cause: 'identity',
        describe: () => ({
            title: 'Track details could not be resolved',
            what: 'The information needed to match this track is missing.',
            todo: 'Find the edition you want, or retry later.',
            actions: ['search', 'review', 'retry'],
        }),
    },
    rejected_quality: {
        cause: 'quality',
        describe: ({ requested }) => ({
            title: `Not available in ${requested}`,
            what: 'The provider cannot deliver the requested quality. No file was saved.',
            todo: 'Allow a lower quality in Settings › Audio Quality, then retry.',
            actions: ['settings', 'retry'],
        }),
    },
    no_downloadable_source: {
        cause: 'no_source',
        describe: () => ({
            title: 'No service has a downloadable copy',
            what: 'None of your services offers this track for download.',
            todo: 'Look for another edition.',
            actions: ['search', 'retry'],
        }),
    },
    unavailable_from_provider: {
        cause: 'no_source',
        describe: ({ service }) => ({
            title: `Removed from ${service}`,
            what: `${service} no longer offers this edition.`,
            todo: 'Look for another edition.',
            actions: ['search', 'retry'],
        }),
    },
    region_restricted: {
        cause: 'no_source',
        describe: () => ({
            title: 'Not available in your region',
            what: 'The provider does not offer this track where the account is registered.',
            todo: 'Look for it on another service.',
            actions: ['search', 'retry'],
        }),
    },
    rate_limited: {
        cause: 'network',
        describe: ({ service }) => ({
            title: `${service} asked to slow down`,
            what: 'Too many requests in a short time.',
            todo: 'Wait a moment, then retry.',
            actions: ['retry'],
        }),
    },
    temporary_network_failure: {
        cause: 'network',
        describe: () => ({
            title: 'Connection dropped',
            what: 'The connection to the provider was interrupted.',
            todo: 'Check your network, then retry.',
            actions: ['retry'],
        }),
    },
    network_exhausted: {
        cause: 'network',
        describe: () => ({
            title: 'Connection dropped',
            what: 'Every automatic retry failed.',
            todo: 'Check your network, then retry.',
            actions: ['retry'],
        }),
    },
    timeout: {
        cause: 'timeout',
        describe: () => ({
            title: 'Stalled and stopped',
            what: 'The download stopped making progress; the partial file was removed.',
            todo: 'Retry.',
            actions: ['retry'],
        }),
    },
    database_failed: {
        cause: 'other',
        describe: ({ detail }) => ({
            title: 'The library could not save it',
            what: detail?.summary || 'Syncify could not write this download to its library database.',
            reasons: detail?.reasons?.length ? detail.reasons : undefined,
            todo: 'Check that the disk has free space and the library database is writable, then retry.',
            actions: ['retry'],
        }),
    },
    internal_error: {
        cause: 'other',
        describe: ({ detail }) => ({
            title: 'Syncify stopped this download',
            what: detail?.summary || 'An unexpected internal error interrupted this download.',
            reasons: detail?.reasons?.length ? detail.reasons : undefined,
            todo: 'Retry. If it happens again, copy the report and send it.',
            actions: ['retry'],
        }),
    },
    repair_input_changed: {
        cause: 'other',
        describe: () => ({
            title: 'Track file changed before completion',
            what: 'The file or library entry changed while this repair or download was queued, so Syncify stopped to avoid overwriting newer changes.',
            todo: 'Retry to run it again with the current file state.',
            actions: ['retry'],
        }),
    },
    malformed_provider_payload: {
        cause: 'verification',
        describe: ({ service }) => ({
            title: `${service} sent something unreadable`,
            what: 'The answer from the service was not a valid audio file or description.',
            todo: 'Retry. If it happens again, look for another edition.',
            actions: ['retry', 'search'],
        }),
    },
    audio_validation_failed: {
        cause: 'verification',
        describe: () => ({
            title: 'The file arrived corrupt',
            what: 'The audio did not pass the integrity check. It was not added to the library.',
            todo: 'Retry.',
            actions: ['retry'],
        }),
    },
    delivery_verification_failed: {
        cause: 'verification',
        describe: ({ detail }) => ({
            title: 'The file did not pass verification',
            what: detail?.summary || 'The downloaded file did not match the expected track, so it was not added to the library.',
            reasons: detail?.reasons?.length ? detail.reasons : undefined,
            todo: 'Retry, or look for another edition of this track.',
            actions: ['retry', 'search'],
        }),
    },
    file_verification_failed: {
        cause: 'verification',
        describe: () => ({
            title: 'The file is missing or empty',
            what: 'The download finished but there is no usable file on disk.',
            todo: 'Check the download folder, then retry.',
            actions: ['retry', 'settings'],
        }),
    },
    filesystem_failed: {
        cause: 'disk',
        describe: () => ({
            title: 'Cannot write to the download folder',
            what: 'The file could not be saved.',
            todo: 'Change the folder or its permissions, then retry.',
            actions: ['settings', 'retry'],
        }),
    },
    tagging_failed: {
        cause: 'disk',
        describe: () => ({
            title: 'Tags could not be written',
            what: 'The metadata could not be saved into the file.',
            todo: 'Retry.',
            actions: ['retry'],
        }),
    },
    cancelled: {
        cause: 'other',
        describe: () => ({
            title: 'Cancelled by you',
            what: 'The download was cancelled.',
            todo: 'Retry to queue it again.',
            actions: ['retry'],
        }),
    },
    no_provider: {
        cause: 'no_source',
        describe: ({ message }) => ({
            title: 'Skipped: no download source',
            what: message || 'No download service offers this track.',
            todo: 'Look for it on a download service.',
            actions: ['search'],
        }),
    },
}

export function causeOfClass(failureClass: string | null | undefined): FailureCause {
    return CATALOG[failureClass ?? '']?.cause ?? 'other'
}

/** Clases conocidas del catálogo para una causa (más `unknown` en `other`). */
export function classesForCause(cause: FailureCause): string[] {
    const classes = Object.entries(CATALOG)
        .filter(([, entry]) => entry.cause === cause)
        .map(([name]) => name)
    if (cause === 'other') classes.push(UNCLASSIFIED_FAILURE)
    return classes
}

export function describeFailure(
    failureClass: string | null | undefined,
    context: FailureContext,
): FailureInfo {
    const entry = CATALOG[failureClass ?? '']
    return {
        cause: entry?.cause ?? 'other',
        ...(entry?.describe ?? unexpected)(context),
    }
}

/**
 * Lo que se le dice a la persona de un grupo entero de fallos (el chip
 * «Problems»), y qué puede hacer con todos a la vez. La primera acción es la
 * principal; `retry` reintenta las filas del grupo.
 */
export interface CauseGuide {
    /** Qué les pasó a estas descargas. */
    what: string
    /** Qué hacer. */
    todo: string
    actions: FailureAction[]
}

export const CAUSE_GUIDE: Record<FailureCause, CauseGuide> = {
    auth: {
        what: 'The service rejected the saved sign-in, so nothing could be downloaded.',
        todo: 'Reconnect the account, then retry these.',
        actions: ['accounts', 'retry'],
    },
    account: {
        what: 'No configured account can download these tracks (plan, region or preview-only).',
        todo: 'Check your accounts or use another one, then retry.',
        actions: ['accounts', 'retry'],
    },
    identity: {
        what: 'The edition could not be confirmed, so nothing was downloaded.',
        todo: 'Check the review queue or pick the edition yourself. Retrying alone gives the same result.',
        actions: ['review', 'search', 'retry'],
    },
    quality: {
        what: 'The provider cannot deliver the quality you asked for. No file was saved.',
        todo: 'Allow a lower quality in Settings › Audio Quality, then retry.',
        actions: ['settings', 'retry'],
    },
    no_source: {
        what: 'No service you have offers these tracks for download.',
        todo: 'Look for another edition or another service.',
        actions: ['search', 'retry'],
    },
    network: {
        what: 'The connection to the provider dropped or it asked us to slow down.',
        todo: 'Check your network, then retry these.',
        actions: ['retry'],
    },
    timeout: {
        what: 'The download stopped making progress and the partial file was removed.',
        todo: 'Retry these.',
        actions: ['retry'],
    },
    verification: {
        what: 'What arrived did not pass the integrity or identity check, so it was kept out of the library.',
        todo: 'Open a track to see what differed, then retry or look for another edition.',
        actions: ['retry'],
    },
    disk: {
        what: 'The file could not be saved or tagged in the download folder.',
        todo: 'Check the folder and its permissions, then retry.',
        actions: ['settings', 'retry'],
    },
    other: {
        what: 'The download stopped with an error that has no known fix.',
        todo: 'Retry. If it fails again, open a track and copy the report.',
        actions: ['retry'],
    },
}

export interface FailureCauseCount {
    cause: FailureCause
    label: string
    count: number
    /** Clases que suman en este chip: lo que reintenta «los de esta causa». */
    classes: string[]
}

/** Agrupa por causa el recuento por clase que da `get_queue_stats`. */
export function countByCause(classCounts: Record<string, number>): FailureCauseCount[] {
    return FAILURE_CAUSES.map(({ cause, label }) => {
        const classes = Object.keys(classCounts).filter(
            (name) => classCounts[name] > 0 && causeOfClass(name) === cause,
        )
        return {
            cause,
            label,
            classes,
            count: classes.reduce((sum, name) => sum + classCounts[name], 0),
        }
    }).filter((entry) => entry.count > 0)
}

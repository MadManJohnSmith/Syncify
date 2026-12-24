/** Descargas rechazadas en cuarentena y sus límites (#891, #675). */
import { invoke } from '@tauri-apps/api/core'
import { asArray, asNumber, asRecord, asString } from './normalize'
import { trackSave } from './saveStatus'

/** `0` es sin límite. */
export interface RejectedDownloadsLimits {
    maxAgeDays: number
    maxSizeGb: number
}

export interface RejectedDownloadsStatus {
    files: number
    bytes: number
    /** Segundos epoch del rechazo más antiguo. */
    oldestAt: number | null
    /** Lo que borrarían los límites consultados. */
    expiredFiles: number
    expiredBytes: number
    limits: RejectedDownloadsLimits
    folder: string
}

export interface RejectedDownloadsRemoval {
    removedFiles: number
    removedBytes: number
    errors: string[]
}

/** Con `limits`, vista previa de lo que borrarían; sin ellos, los guardados. */
export async function getRejectedDownloadsStatus(
    limits?: RejectedDownloadsLimits,
): Promise<RejectedDownloadsStatus> {
    const rec = asRecord(await invoke<unknown>('get_rejected_downloads_status', {
        maxAgeDays: limits?.maxAgeDays ?? null,
        maxSizeGb: limits?.maxSizeGb ?? null,
    }))
    const policy = asRecord(rec?.policy)
    return {
        files: asNumber(rec?.files),
        bytes: asNumber(rec?.bytes),
        oldestAt: typeof rec?.oldest_at === 'number' ? rec.oldest_at : null,
        expiredFiles: asNumber(rec?.expired_files),
        expiredBytes: asNumber(rec?.expired_bytes),
        limits: {
            maxAgeDays: asNumber(policy?.max_age_days),
            maxSizeGb: asNumber(policy?.max_size_gb),
        },
        folder: asString(rec?.folder),
    }
}

function removal(raw: unknown): RejectedDownloadsRemoval {
    const rec = asRecord(raw)
    return {
        removedFiles: asNumber(rec?.removed_files),
        removedBytes: asNumber(rec?.removed_bytes),
        errors: asArray<string>(rec?.errors),
    }
}

/** Guarda los límites y los aplica ya. */
export async function saveRejectedDownloadsLimits(
    limits: RejectedDownloadsLimits,
): Promise<RejectedDownloadsRemoval> {
    return removal(await trackSave(invoke<unknown>('save_rejected_downloads_limits', { ...limits })))
}

export async function deleteRejectedDownloads(): Promise<RejectedDownloadsRemoval> {
    return removal(await invoke<unknown>('delete_rejected_downloads'))
}

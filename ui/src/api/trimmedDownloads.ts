/** Descargas a las que se les recortó el audio (ADR-0030). */
import { invoke } from '@tauri-apps/api/core'
import { asArray, asNumber, asRecord, asString } from './normalize'

export interface TrimmedDownload {
    trackId: number
    title: string
    artist: string
    /** Lo que le falta, inicio y final juntos. */
    missingMs: number
}

export interface TrimmedDownloads {
    /** Todas; `listed` es solo la parte que se enseña. */
    trackIds: number[]
    listed: TrimmedDownload[]
    /** Ficheros que no se pudieron leer: no se sabe si están recortados. */
    unreadable: number
}

/** Mira los ficheros descargados, sin cambiar nada. */
export async function findTrimmedDownloads(): Promise<TrimmedDownloads> {
    const rec = asRecord(await invoke<unknown>('find_trimmed_downloads'))
    return {
        trackIds: asArray<number>(rec?.track_ids),
        listed: asArray<unknown>(rec?.listed).map(raw => {
            const item = asRecord(raw)
            return {
                trackId: asNumber(item?.track_id),
                title: asString(item?.title),
                artist: asString(item?.artist),
                missingMs: asNumber(item?.missing_ms),
            }
        }),
        unreadable: asNumber(rec?.unreadable),
    }
}

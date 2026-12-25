/** Descargas cuyo fichero ya no está en disco (#674). */
import { invoke } from '@tauri-apps/api/core'
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation'
import { asArray, asNumber, asRecord, asString } from './normalize'

export interface MissingDownload {
    trackId: number
    title: string
    artist: string
    filePath: string
}

export interface MissingDownloads {
    /** Todas; `listed` es solo la parte que se enseña. */
    trackIds: number[]
    listed: MissingDownload[]
    /** Fecha de la más reciente. */
    latest: string
}

/** Con `recheck` mira antes el disco. */
export async function getMissingDownloads(recheck = false): Promise<MissingDownloads> {
    const rec = asRecord(await invoke<unknown>('get_missing_downloads', { recheck }))
    // Los ficheros que han vuelto cuentan otra vez como descargados.
    if (recheck) invalidateLibraryPages('download')
    return {
        trackIds: asArray<number>(rec?.track_ids),
        listed: asArray<unknown>(rec?.listed).map(raw => {
            const item = asRecord(raw)
            return {
                trackId: asNumber(item?.track_id),
                title: asString(item?.title),
                artist: asString(item?.artist),
                filePath: asString(item?.file_path),
            }
        }),
        latest: asString(rec?.latest),
    }
}

/** Las quita del registro de descargas; las pistas siguen en la biblioteca. */
export async function forgetMissingDownloads(trackIds: number[]): Promise<number> {
    const removed = asNumber(await invoke<unknown>('forget_missing_downloads', { trackIds }))
    invalidateLibraryPages('download')
    return removed
}

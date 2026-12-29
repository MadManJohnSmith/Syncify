/**
 * Lecturas de favoritos sin dependencias de vistas ni de la caché de
 * biblioteca: las usa el estado compartido de corazones.
 */
import { invokeCommand } from './tauri'
import { asArray, pickNumber } from './normalize'
import type { QueueTrack } from './types'

export type FavoriteKind = 'track' | 'album' | 'artist'

/** De `ids`, los que son favoritos ahora. */
export async function getFavoriteIds(entityType: FavoriteKind, ids: number[]): Promise<number[]> {
    const raw = await invokeCommand<unknown>('get_favorite_ids', { entityType, ids })
    // Una respuesta que no es lista no significa «ninguno es favorito».
    if (!Array.isArray(raw)) throw new Error('get_favorite_ids did not return a list')
    return raw as number[]
}

export interface FavoritesCounts {
    tracks: number
    albums: number
    artists: number
}

/** Totales exactos por pestaña con el filtro de servicio y la búsqueda dados. */
export async function getFavoritesCounts(service?: string, search?: string): Promise<FavoritesCounts | null> {
    const raw = await invokeCommand<unknown>('get_favorites_counts', { service, search, includeStubs: true })
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
    return {
        tracks: pickNumber(raw, ['tracks']),
        albums: pickNumber(raw, ['albums']),
        artists: pickNumber(raw, ['artists']),
    }
}

/** Lightweight queue rows for all matching favorite tracks (no pagination cap). */
export async function getFavoriteQueueTracks(
    service?: string,
    search?: string,
    sort?: string,
): Promise<QueueTrack[]> {
    const raw = await invokeCommand<unknown>('get_favorite_queue_tracks', { service, search, sort })
    return asArray<QueueTrack>(raw)
}

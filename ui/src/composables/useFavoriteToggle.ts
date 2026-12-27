/**
 * El corazón, desde cualquier superficie: cambia al momento, lo lleva a los
 * servicios y cuenta qué pasó (aceptado, fallido o solo local).
 */
import { useToast } from './useToast'
import { favoriteState, recordFavorite } from './favoriteState'
import { getFavoriteIds, type FavoriteKind } from '@/api/favorites'
import { setFavorite } from '@/api/library'
import type { SetFavoriteResult } from '@/api/types'
import { formatServiceName } from './useGlobalTasks'

export function useFavoriteToggle() {
    const toast = useToast()

    function announce(result: SetFavoriteResult, name: string): void {
        const services = (list: string[]) => list.map(formatServiceName).join(', ')
        if (result.failed.length > 0) {
            const reasons = result.failed.map(f => `${formatServiceName(f.service)}: ${f.message}`).join(' · ')
            const sent = result.pushed.length > 0 ? ` Sent to ${services(result.pushed)}.` : ''
            toast.warning('Saved, but not on every service', `${reasons}.${sent} Syncify retries on the next favorites sync.`)
        } else if (result.localOnly) {
            toast.info(
                result.isFavorite ? 'Saved as a local favorite' : 'Removed here only',
                `No connected service took ${name}.`,
            )
        } else {
            const skipped = result.unsupported.length > 0 ? ` Not supported on ${services(result.unsupported)}.` : ''
            toast.success(
                result.isFavorite ? 'Added to favorites' : 'Removed from favorites',
                `${name} on ${services(result.pushed)}.${skipped}`,
            )
        }
    }

    /** Fija el estado; si falla, vuelve al anterior y devuelve `null`. */
    async function apply(kind: FavoriteKind, id: number, next: boolean, name: string): Promise<SetFavoriteResult | null> {
        const previous = favoriteState(kind, id) ?? !next
        recordFavorite(kind, id, next)
        try {
            const result = await setFavorite(kind, id, next)
            announce(result, name)
            return result
        } catch (error) {
            recordFavorite(kind, id, previous)
            toast.error('Could not update the favorite', error instanceof Error ? error.message : String(error))
            return null
        }
    }

    /** Invierte; `current` sirve mientras no se conoce el estado. */
    async function toggle(kind: FavoriteKind, id: number, name: string, current?: boolean): Promise<SetFavoriteResult | null> {
        let on = favoriteState(kind, id) ?? current
        if (on === undefined) {
            try {
                on = (await getFavoriteIds(kind, [id])).includes(id)
            } catch (error) {
                toast.error('Could not update the favorite', error instanceof Error ? error.message : String(error))
                return null
            }
        }
        return apply(kind, id, !on, name)
    }

    return { apply, toggle }
}

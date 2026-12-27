/**
 * Estado compartido de los corazones (C-39): filas, reproductores, menús y
 * Favoritos leen de aquí, así un cambio en cualquier sitio se ve en todos.
 *
 * Los wrappers de `@/api/library` registran cada cambio; las sync y las
 * acciones por lotes vuelven a preguntar al backend por lo ya conocido.
 */
import { reactive } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { getFavoriteIds, type FavoriteKind } from '@/api/favorites'
import { TauriEvents } from '@/api/tauri'
import { onLibraryPagesInvalidated, type LibraryCacheInvalidationReason } from './libraryCacheInvalidation'

const KINDS: FavoriteKind[] = ['track', 'album', 'artist']
const REFRESH_REASONS: LibraryCacheInvalidationReason[] = ['sync', 'import', 'library-action', 'library-reset', 'manual']

const states = reactive(new Map<string, boolean>())
/** Último cambio registrado por clave: una respuesta anterior no lo pisa. */
const writes = new Map<string, number>()
let changes = 0
const queued = new Map<string, { kind: FavoriteKind; id: number }>()
const inFlight = new Set<string>()
let flushScheduled = false
let watching = false

const keyOf = (kind: FavoriteKind, id: number) => `${kind}:${id}`

export function favoriteState(kind: FavoriteKind, id: number): boolean | undefined {
    return states.get(keyOf(kind, id))
}

export function recordFavorite(kind: FavoriteKind, id: number, value: boolean): void {
    const key = keyOf(kind, id)
    writes.set(key, ++changes)
    states.set(key, value)
}

/** Marca para `seedFavorites`: se toma antes de pedir la lista. */
export function favoriteMark(): number {
    return changes
}

/** Una lista de favoritos manda sobre sus filas, salvo cambio posterior a `mark`. */
export function seedFavorites(kind: FavoriteKind, ids: number[], mark: number): void {
    watchChanges()
    for (const id of ids) {
        const key = keyOf(kind, id)
        if ((writes.get(key) ?? 0) <= mark) states.set(key, true)
    }
}

/** Pide el estado de una entidad; las peticiones del mismo turno van juntas. */
export function ensureFavorite(kind: FavoriteKind, id: number): void {
    const key = keyOf(kind, id)
    if (!(id > 0) || states.has(key) || inFlight.has(key)) return
    watchChanges()
    queued.set(key, { kind, id })
    if (flushScheduled) return
    flushScheduled = true
    queueMicrotask(() => {
        flushScheduled = false
        const batch = Array.from(queued.values())
        queued.clear()
        for (const kind of KINDS) {
            void fetchStates(kind, batch.filter(e => e.kind === kind).map(e => e.id))
        }
    })
}

async function fetchStates(kind: FavoriteKind, ids: number[]): Promise<void> {
    if (ids.length === 0) return
    const before = ids.map(id => writes.get(keyOf(kind, id)) ?? 0)
    ids.forEach(id => inFlight.add(keyOf(kind, id)))
    try {
        const on = new Set(await getFavoriteIds(kind, ids))
        ids.forEach((id, i) => {
            const key = keyOf(kind, id)
            if ((writes.get(key) ?? 0) === before[i]) states.set(key, on.has(id))
        })
    } catch (error) {
        console.warn(`[favorites] could not read ${kind} favorites:`, error)
    } finally {
        ids.forEach(id => inFlight.delete(keyOf(kind, id)))
    }
}

/** Vuelve a preguntar por todo lo conocido (sync, acción por lotes). */
export function refreshFavorites(): void {
    const known = Array.from(states.keys(), key => key.split(':') as [FavoriteKind, string])
    for (const kind of KINDS) {
        void fetchStates(kind, known.filter(([k]) => k === kind).map(([, id]) => Number(id)))
    }
}

function watchChanges(): void {
    if (watching) return
    watching = true
    onLibraryPagesInvalidated(reason => {
        if (REFRESH_REASONS.includes(reason)) refreshFavorites()
    })
    try {
        void Promise.resolve(listen(TauriEvents.FAVORITES_SYNC_COMPLETED, () => refreshFavorites()))
            .catch(() => { /* sin Tauri no hay eventos */ })
    } catch {
        /* sin Tauri no hay eventos */
    }
}

export function resetFavoriteStateForTests(): void {
    states.clear()
    writes.clear()
    changes = 0
    queued.clear()
    inFlight.clear()
    watching = false
}

if (import.meta.env.MODE === 'test') {
    (globalThis as { __syncifyResetFavoriteState?: () => void }).__syncifyResetFavoriteState =
        resetFavoriteStateForTests
}

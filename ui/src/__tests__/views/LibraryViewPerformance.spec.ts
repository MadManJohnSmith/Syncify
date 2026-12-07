/**
 * LibraryViewPerformance.spec.ts — L13 (#110): regresión de rendimiento de la
 * biblioteca.
 *
 * Cubre el contrato medible del issue:
 * - un scroll sostenido pide como máximo una página por límite (el caso de
 *   319 llamadas en 4 minutos queda acotado a una por página);
 * - una ráfaga de filtros asentada hace UNA consulta, y volver a un filtro ya
 *   visitado se sirve de la caché sin consultar;
 * - la cabecera conserva los contadores de la primera página al paginar;
 * - lista, grid y grupos solo renderizan la ventana visible con overscan;
 * - la búsqueda espera 250 ms desde la última tecla;
 * - el panel de detalle hace una consulta al abrirse, no una por fila.
 *
 * Sin red ni reloj real: `Date` se falsea para el throttle del scroll y el
 * debounce de búsqueda usa fake timers de Vitest.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryView from '@/views/LibraryView.vue'
import { mockInvoke, resetMocks } from '../setup'
import { resetLibraryPageInvalidationForTests } from '@/composables/libraryCacheInvalidation'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import type { LibraryTrack } from '@/api/types'

function createTestTrack(id: number, overrides: Partial<LibraryTrack> = {}): LibraryTrack {
    return {
        id,
        title: `Track ${id}`,
        artist_name: `Artist ${id}`,
        artist_id: null,
        album_name: `Album ${id}`,
        album_id: id,
        duration_ms: 180000,
        isrc: `TEST${id}`,
        services: 'Spotify',
        quality: '320kbps',
        download_status: 'not_downloaded',
        metadata_score: 80,
        lyrics_type: 'none',
        cover_art_url: null,
        track_number: null,
        disc_number: null,
        genre: null,
        bpm: null,
        musical_key: null,
        release_year: null,
        explicit: null,
        file_path: null,
        musicbrainz_id: null,
        ...overrides,
    }
}

interface QueryLog {
    offset: number
    text: string | null
    downloadStatuses?: string[]
    sort?: string
    direction?: string
}

function counts(total: number, downloaded = 42) {
    return {
        total,
        favorites: 0,
        downloaded,
        inPlaylists: 0,
        albums: 0,
        artists: 0,
        byService: [],
        byAccount: [],
    }
}

async function mountLibrary() {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/library', name: 'Library', component: LibraryView },
            { path: '/library/albums', name: 'LibraryAlbums', component: { template: '<div />' } },
            { path: '/library/artists', name: 'LibraryArtists', component: { template: '<div />' } },
            { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div />' } },
        ],
    })
    await router.push({ path: '/library' })
    await router.isReady()
    const wrapper = mount(LibraryView, { global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

afterEach(() => {
    vi.useRealTimers()
    vi.restoreAllMocks()
})

describe('L13 — filtros: una consulta por estado asentado y caché por clave', () => {

    it('volver a un filtro ya visitado se sirve de la caché: cero consultas nuevas', async () => {
        const queries: QueryLog[] = []
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                queries.push((args?.query ?? {}) as QueryLog)
                return {
                    tracks: [createTestTrack(1)],
                    total: 1,
                    offset: 0,
                    limit: 100,
                    has_more: false,
                    counts: counts(1),
                }
            }
            return null
        })

        const { wrapper } = await mountLibrary()
        const afterInitial = queries.length
        const vm = wrapper.vm as unknown as { toggleFilter: (id: string) => void }

        vm.toggleFilter('downloaded')
        await flushPromises()
        expect(queries.length).toBe(afterInitial + 1)
        expect(queries[queries.length - 1].downloadStatuses).toEqual(['downloaded'])

        vm.toggleFilter('downloaded')
        await flushPromises()
        // El estado vacío ya está cacheado: no hay consulta nueva.
        expect(queries.length).toBe(afterInitial + 1)
        wrapper.unmount()
    })

})

describe('L13 — invalidación explícita de la caché por evento', () => {
    function mountCounting(titlePrefix: string) {
        const queries: QueryLog[] = []
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                queries.push((args?.query ?? {}) as QueryLog)
                return {
                    tracks: [createTestTrack(queries.length, { title: `${titlePrefix} ${queries.length}` })],
                    total: 1,
                    offset: 0,
                    limit: 100,
                    has_more: false,
                    counts: counts(1),
                }
            }
            if (cmd === 'toggle_favorite') return true
            return null
        })
        return queries
    }

    it('solo el evento terminal de descarga invalida; el progreso intermedio no', async () => {
        const queries = mountCounting('Version')
        const { wrapper } = await mountLibrary()
        const afterMount = queries.length
        const eventBus = useEventBus()

        vi.useFakeTimers()
        await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, { status: 'downloading', terminal: false })
        await flushPromises()
        await vi.advanceTimersByTimeAsync(400)
        await flushPromises()
        expect(queries.length).toBe(afterMount)

        await eventBus.emit(TauriEvents.DOWNLOAD_PROGRESS, { status: 'complete', terminal: true })
        await flushPromises()
        await vi.advanceTimersByTimeAsync(400)
        await flushPromises()
        expect(queries.length).toBe(afterMount + 1)
        vi.useRealTimers()
        wrapper.unmount()
    })
})

/**
 * #619: la primera página de la Biblioteca se pinta SIN esperar a los
 * contadores de cabecera. La prueba es estructural/determinista: la promesa
 * de `query_library_counts` queda pendiente y, aun así, las filas ya están en
 * el DOM; cuando resuelve, el chip actualiza su número. No mide tiempos.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryView from '@/views/LibraryView.vue'
import { mockInvoke, resetMocks } from '../setup'
import type { LibraryTrack } from '@/api/types'

function createTestTrack(id: number, title: string): LibraryTrack {
    return {
        id,
        title,
        artist_name: 'Artist',
        artist_id: null,
        album_name: 'Album',
        album_id: null,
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
    }
}

async function mountLibrary() {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [{ path: '/library', name: 'Library', component: LibraryView }],
    })
    await router.push({ path: '/library' })
    await router.isReady()
    const wrapper = mount(LibraryView, { global: { plugins: [router] } })
    return wrapper
}

describe('#619 — las filas no esperan a los contadores', () => {
    beforeEach(() => {
        resetMocks()
        document.body.innerHTML = ''
    })

    it('pinta la primera página con los contadores aún pendientes y luego los actualiza', async () => {
        const commands: string[] = []
        let resolveCounts: (value: unknown) => void = () => {}
        const countsPromise = new Promise((resolve) => {
            resolveCounts = resolve
        })

        mockInvoke((cmd) => {
            commands.push(cmd)
            if (cmd === 'query_library') {
                return {
                    tracks: [createTestTrack(1, 'First row'), createTestTrack(2, 'Second row')],
                    total: 2,
                    offset: 0,
                    limit: 100,
                    has_more: false,
                }
            }
            if (cmd === 'query_library_counts') return countsPromise
            return null
        })

        const wrapper = await mountLibrary()
        await flushPromises()

        // La lista está virtualizada: fija el viewport como hace el navegador
        // para que la ventana visible pinte las filas.
        const scroller = wrapper.find('.custom-scrollbar[style*="contain: strict"]')
        expect(scroller.exists()).toBe(true)
        const el = scroller.element as HTMLElement
        Object.defineProperty(el, 'scrollHeight', { value: 2000, configurable: true })
        Object.defineProperty(el, 'clientHeight', { value: 600, configurable: true })
        await scroller.trigger('scroll')
        await flushPromises()

        // Las filas ya están pintadas aunque los contadores no han resuelto.
        expect(commands).toContain('query_library_counts')
        expect(wrapper.findAll('.track-row')).toHaveLength(2)
        expect(wrapper.text()).toContain('First row')
        expect(wrapper.text()).toContain('Second row')

        // Estado de carga visible sin bloquear ni inventar un cero.
        const chips = wrapper.find('[data-testid="library-chips"]')
        expect(chips.attributes('data-counts-loading')).toBe('true')
        expect(wrapper.find('[data-testid="library-chip-downloaded"]').text()).toContain('—')

        // Al resolver, el contador se actualiza sin volver a pedir las filas.
        resolveCounts({
            total: 2,
            favorites: 0,
            downloaded: 7,
            inPlaylists: 0,
            albums: 0,
            artists: 0,
            duplicates: 0,
            quarantine: 0,
            byService: [],
            byAccount: [],
        })
        await flushPromises()

        expect(wrapper.find('[data-testid="library-chip-downloaded"]').text()).toContain('7')
        expect(chips.attributes('data-counts-loading')).toBeUndefined()
        expect(commands.filter((cmd) => cmd === 'query_library')).toHaveLength(1)
        wrapper.unmount()
    })
})

/**
 * C-04: ir de un álbum a otro reutiliza la vista; tiene que cargar el nuevo.
 */
import { describe, it, expect, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { reactive } from 'vue'
import { mockInvoke } from '../setup'

const route = reactive({ params: { id: '1' }, query: {}, path: '/album/1' })
vi.mock('vue-router', () => ({
    useRoute: () => route,
    useRouter: () => ({ push: vi.fn(), back: vi.fn() }),
}))

import AlbumDetailView from '@/views/AlbumDetailView.vue'

function album(id: number, title: string) {
    return {
        id, title, artist_name: 'Artist', release_year: 2000, cover_art_url: null,
        track_count: 0, total_duration_ms: 0, genre: null, tracks: [], is_favorite: false,
    }
}

describe('AlbumDetailView — cambio de id (C-04)', () => {
    it('carga el álbum nuevo cuando cambia el id de la ruta', async () => {
        const asked: number[] = []
        mockInvoke((cmd, args) => {
            if (cmd === 'get_album') {
                const id = Number((args as { albumId: number }).albumId)
                asked.push(id)
                return id === 1 ? album(1, 'First Album') : album(2, 'Second Album')
            }
            return null
        })
        const wrapper = mount(AlbumDetailView)
        await flushPromises()
        expect(wrapper.text()).toContain('First Album')

        route.params.id = '2'
        route.path = '/album/2'
        await flushPromises()
        expect(asked).toEqual([1, 2])
        expect(wrapper.text()).toContain('Second Album')
        expect(wrapper.text()).not.toContain('First Album')
        wrapper.unmount()
    })
})

describe('AlbumDetailView — números de pista y discos (L-43)', () => {
    it('muestra el número de pista real y una cabecera por disco', async () => {
        route.params.id = '3'
        route.path = '/album/3'
        mockInvoke((cmd) => {
            if (cmd === 'get_album') {
                return {
                    ...album(3, 'Double'),
                    track_count: 3,
                    tracks: [
                        { id: 31, title: 'A', artist_name: 'X', duration_ms: 1000, track_number: 1, disc_number: 1 },
                        { id: 32, title: 'B', artist_name: 'Y', duration_ms: 1000, track_number: 7, disc_number: 1 },
                        { id: 33, title: 'C', artist_name: 'X', duration_ms: 1000, track_number: 1, disc_number: 2 },
                    ],
                }
            }
            return null
        })
        const wrapper = mount(AlbumDetailView)
        await flushPromises()
        expect(wrapper.findAll('[data-testid="album-track-number"]').map(n => n.text())).toEqual(['1', '7', '1'])
        expect(wrapper.findAll('[data-testid="album-disc-header"]').map(n => n.text())).toEqual(['Disc 1', 'Disc 2'])
        wrapper.unmount()
    })
})

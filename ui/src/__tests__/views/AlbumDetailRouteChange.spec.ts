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

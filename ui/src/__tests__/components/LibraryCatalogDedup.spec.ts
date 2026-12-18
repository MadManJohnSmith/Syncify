/**
 * LibraryCatalogDedup.spec.ts — #815/#816: álbumes y artistas repetidos.
 *
 * Contrato:
 * - «Find duplicates» pide la vista previa y NO aplica nada;
 * - la fusión solo viaja al backend al confirmar el diálogo, por grupo o en
 *   conjunto, y lleva los ids que la vista previa mostró;
 * - cancelar el diálogo no escribe;
 * - un rechazo del backend (vista previa caducada) recarga la lista y lo dice.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import LibraryCatalogDedup from '@/components/LibraryCatalogDedup.vue'
import { mockInvoke, resetMocks } from '../setup'

function album(id: number, title: string, extra: Record<string, unknown> = {}) {
    return {
        id,
        title,
        artist: 'Fixture Band',
        upc: null,
        releaseYear: 2018,
        trackCount: 14,
        declaredTracks: 14,
        isFavorite: false,
        isStub: false,
        ...extra,
    }
}

function artist(id: number, name: string, extra: Record<string, unknown> = {}) {
    return {
        id,
        name,
        trackCount: 3,
        albumCount: 1,
        isFavorite: false,
        hasExternalId: false,
        ...extra,
    }
}

const PREVIEW = {
    albums: [
        {
            basis: 'upc',
            keep: album(1, 'Trench'),
            merge: [album(2, 'Trench (Deluxe)', { isFavorite: true, trackCount: 0 })],
        },
    ],
    artists: [
        {
            keep: artist(10, 'Albert Hammond Jr.'),
            merge: [artist(11, 'Albert Hammond Jr')],
            evidence: ['are credited on the same track'],
        },
    ],
    hiddenEmptyAlbums: 12,
}

describe('LibraryCatalogDedup — vista previa y fusión confirmada (#815, #816)', () => {
    beforeEach(() => {
        resetMocks()
        document.body.innerHTML = ''
    })

    it('lista la vista previa sin aplicar y solo escribe lo confirmado', async () => {
        const applied: unknown[] = []
        let preview = PREVIEW
        mockInvoke((cmd, args) => {
            if (cmd === 'preview_library_dedup') return preview
            if (cmd === 'apply_library_dedup') {
                applied.push(args)
                preview = { albums: [], artists: [], hiddenEmptyAlbums: 12 }
                return { albumsMerged: 1, artistsMerged: 1 }
            }
            return null
        })
        const wrapper = mount(LibraryCatalogDedup, { global: { stubs: { teleport: true } } })

        await wrapper.find('[data-testid="catalog-dedup-find"]').trigger('click')
        await flushPromises()
        expect(applied).toEqual([])
        expect(wrapper.findAll('[data-testid="catalog-dedup-album"]')).toHaveLength(1)
        expect(wrapper.findAll('[data-testid="catalog-dedup-album-row"]')[1].text()).toContain('Merges in')
        expect(wrapper.find('[data-testid="catalog-dedup-evidence"]').text()).toContain(
            'credited on the same track'
        )
        expect(wrapper.find('[data-testid="catalog-dedup-hidden"]').text()).toContain('12 albums')

        // Cancelar no escribe.
        await wrapper.find('[data-testid="catalog-dedup-all"]').trigger('click')
        expect(wrapper.find('[data-testid="catalog-dedup-confirm"]').exists()).toBe(true)
        await wrapper.find('[data-testid="catalog-dedup-cancel"]').trigger('click')
        expect(applied).toEqual([])

        // Confirmar viaja con los ids de la vista previa.
        await wrapper.find('[data-testid="catalog-dedup-all"]').trigger('click')
        await wrapper.find('[data-testid="catalog-dedup-confirm-button"]').trigger('click')
        await flushPromises()
        expect(applied).toEqual([
            {
                albums: [{ keepId: 1, mergeIds: [2] }],
                artists: [{ keepId: 10, mergeIds: [11] }],
            },
        ])
        expect(wrapper.find('[data-testid="catalog-dedup-notice"]').text()).toContain(
            'Merged 1 albums and 1 artists'
        )
        expect(wrapper.find('[data-testid="catalog-dedup-empty"]').exists()).toBe(true)
    })

    it('fusiona un solo grupo de artistas sin tocar los álbumes', async () => {
        const applied: unknown[] = []
        mockInvoke((cmd, args) => {
            if (cmd === 'preview_library_dedup') return PREVIEW
            if (cmd === 'apply_library_dedup') {
                applied.push(args)
                return { albumsMerged: 0, artistsMerged: 1 }
            }
            return null
        })
        const wrapper = mount(LibraryCatalogDedup, { global: { stubs: { teleport: true } } })
        await wrapper.find('[data-testid="catalog-dedup-find"]').trigger('click')
        await flushPromises()

        await wrapper.find('[data-testid="catalog-dedup-artist-one"]').trigger('click')
        await wrapper.find('[data-testid="catalog-dedup-confirm-button"]').trigger('click')
        await flushPromises()
        expect(applied).toEqual([{ albums: [], artists: [{ keepId: 10, mergeIds: [11] }] }])
    })

    it('una vista previa caducada muestra el error y recarga la lista', async () => {
        let previews = 0
        mockInvoke((cmd) => {
            if (cmd === 'preview_library_dedup') {
                previews += 1
                return PREVIEW
            }
            if (cmd === 'apply_library_dedup') {
                throw new Error('the proposed merges changed since the preview; reload and review them again')
            }
            return null
        })
        const wrapper = mount(LibraryCatalogDedup, { global: { stubs: { teleport: true } } })
        await wrapper.find('[data-testid="catalog-dedup-find"]').trigger('click')
        await flushPromises()
        await wrapper.find('[data-testid="catalog-dedup-all"]').trigger('click')
        await wrapper.find('[data-testid="catalog-dedup-confirm-button"]').trigger('click')
        await flushPromises()

        expect(wrapper.find('[data-testid="catalog-dedup-error"]').text()).toContain('changed since the preview')
        expect(wrapper.find('[data-testid="catalog-dedup-confirm"]').exists()).toBe(false)
        expect(previews).toBe(2)
    })
})

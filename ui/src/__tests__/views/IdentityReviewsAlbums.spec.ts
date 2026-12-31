/**
 * Reviews → Albums (ADR-0027 §6): empty albums with a barcode.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import IdentityReviewsView from '@/views/IdentityReviewsView.vue'
import { mockInvoke, resetMocks } from '../setup'

const push = vi.fn()
vi.mock('vue-router', () => ({ useRouter: () => ({ push }), useRoute: () => ({ query: { tab: 'album' } }) }))

const ref = (id: number, trackCount = 0) => ({ id, title: `Album ${id}`, artist: 'A', upc: '123', trackCount, isFavorite: false })
const linkable = { album: ref(1), class: 'linkable', twins: [ref(9, 10)], decision: null }
const lonely = { album: ref(2), class: 'no_twin', twins: [], decision: null }
const kept = { album: ref(3), class: 'ambiguous', twins: [], decision: { id: 5, albumId: 3, decision: 'kept' } }

type Call = { command: string; args?: Record<string, unknown> }

function backend(calls: Call[]) {
    mockInvoke((command, args) => {
        calls.push({ command, args: args as Record<string, unknown> | undefined })
        if (command !== 'list_empty_upc_albums') return null
        const include = (args as { includeDecided: boolean }).includeDecided
        return { albums: [linkable, lonely], totalPending: 2, decided: include ? [kept] : [], decidedCount: 1 }
    })
}

async function mountView() {
    const wrapper = mount(IdentityReviewsView)
    await flushPromises()
    await flushPromises()
    return wrapper
}

const sent = (calls: Call[], command: string) => calls.filter(call => call.command === command).map(call => call.args)

describe('IdentityReviewsView — empty albums', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
    })

    it('offers the link only for a single safe twin and needs a second click', async () => {
        const calls: Call[] = []
        backend(calls)
        const wrapper = await mountView()

        expect(wrapper.findAll('[data-testid="reviews-queue-item"]')).toHaveLength(2)
        expect(wrapper.find('[data-testid="reviews-album-link-2"]').exists()).toBe(false)
        const link = wrapper.find('[data-testid="reviews-album-link-1"]')
        await link.trigger('click')
        expect(link.attributes('data-confirming')).toBe('true')
        expect(sent(calls, 'link_empty_upc_album')).toEqual([])
        await link.trigger('click')
        await flushPromises()
        expect(sent(calls, 'link_empty_upc_album')).toEqual([{ albumId: 1, twinId: 9 }])
    })

    it('keeps, dismisses and undoes', async () => {
        const calls: Call[] = []
        backend(calls)
        const wrapper = await mountView()

        await wrapper.find('[data-testid="reviews-album-keep-1"]').trigger('click')
        await flushPromises()
        await wrapper.find('[data-testid="reviews-album-dismiss-2"]').trigger('click')
        await flushPromises()
        expect(sent(calls, 'decide_empty_upc_album')).toEqual([
            { albumId: 1, decision: 'kept' },
            { albumId: 2, decision: 'dismissed' },
        ])

        expect(wrapper.find('[data-testid="reviews-album-decided"]').exists()).toBe(false)
        await wrapper.find('[data-testid="reviews-album-decided-toggle"]').trigger('click')
        await flushPromises()
        await wrapper.find('[data-testid="reviews-album-undo-3"]').trigger('click')
        await flushPromises()
        expect(sent(calls, 'undo_empty_upc_album_decision')).toEqual([{ decisionId: 5 }])
    })

    it('virtualizes 2,000 empty albums and 2,000 decided albums while keeping full counts', async () => {
        const manyPending = Array.from({ length: 2000 }, (_, i) => ({
            album: ref(i + 1),
            class: 'no_twin',
            twins: [],
            decision: null,
        }))
        const manyDecided = Array.from({ length: 2000 }, (_, i) => ({
            album: ref(5000 + i),
            class: 'ambiguous',
            twins: [],
            decision: { id: 100 + i, albumId: 5000 + i, decision: 'kept' },
        }))
        mockInvoke((command, args) => {
            if (command !== 'list_empty_upc_albums') return null
            const include = (args as { includeDecided: boolean }).includeDecided
            return {
                albums: manyPending,
                totalPending: 2000,
                decided: include ? manyDecided : [],
                decidedCount: 2000,
            }
        })

        const wrapper = await mountView()
        const pendingRows = wrapper.findAll('[data-testid="reviews-queue-item"]')
        expect(pendingRows.length).toBeGreaterThan(0)
        expect(pendingRows.length).toBeLessThan(60)
        expect(wrapper.get('[data-testid="reviews-tab-album"]').text()).toMatch(/\(2000\)/)

        await wrapper.get('[data-testid="reviews-album-decided-toggle"]').trigger('click')
        await flushPromises()

        const decidedRows = wrapper.findAll('[data-testid="reviews-album-decided"]')
        expect(decidedRows.length).toBeGreaterThan(0)
        expect(decidedRows.length).toBeLessThan(60)
        wrapper.unmount()
    })

    it('scoped-reloads only list_empty_upc_albums on decide, link, undo, toggleDecided, and showMoreAlbums', async () => {
        let tracking = false
        const callsAfterMount: string[] = []
        mockInvoke((command, args) => {
            if (tracking) callsAfterMount.push(command)
            if (command !== 'list_empty_upc_albums') return null
            const include = (args as { includeDecided: boolean }).includeDecided
            return { albums: [linkable, lonely], totalPending: 250, decided: include ? [kept] : [], decidedCount: 1 }
        })

        const wrapper = await mountView()
        tracking = true

        // decideAlbum
        await wrapper.find('[data-testid="reviews-album-keep-1"]').trigger('click')
        await flushPromises()
        expect(callsAfterMount).toEqual(['decide_empty_upc_album', 'list_empty_upc_albums'])

        // linkAlbum (two clicks)
        callsAfterMount.length = 0
        await wrapper.find('[data-testid="reviews-album-link-1"]').trigger('click')
        await wrapper.find('[data-testid="reviews-album-link-1"]').trigger('click')
        await flushPromises()
        expect(callsAfterMount).toEqual(['link_empty_upc_album', 'list_empty_upc_albums'])

        // showMoreAlbums
        callsAfterMount.length = 0
        await wrapper.find('[data-testid="reviews-album-more"]').trigger('click')
        await flushPromises()
        expect(callsAfterMount).toEqual(['list_empty_upc_albums'])

        // toggleDecided
        callsAfterMount.length = 0
        await wrapper.find('[data-testid="reviews-album-decided-toggle"]').trigger('click')
        await flushPromises()
        expect(callsAfterMount).toEqual(['list_empty_upc_albums'])

        // undoAlbum
        callsAfterMount.length = 0
        await wrapper.find('[data-testid="reviews-album-undo-3"]').trigger('click')
        await flushPromises()
        expect(callsAfterMount).toEqual(['undo_empty_upc_album_decision', 'list_empty_upc_albums'])

        expect(wrapper.find('[data-testid="identity-reviews-loading"]').exists()).toBe(false)
        wrapper.unmount()
    })
})

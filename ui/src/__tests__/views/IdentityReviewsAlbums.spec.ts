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
})

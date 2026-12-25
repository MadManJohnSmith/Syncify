/**
 * Quality tab of the Reviews inbox (#527, #529, #532): signals are listed and
 * nothing is written until a button is pressed.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import IdentityReviewsView from '@/views/IdentityReviewsView.vue'
import { mockInvoke, resetMocks } from '../setup'

vi.mock('vue-router', () => ({
    useRouter: () => ({ push: vi.fn() }),
    useRoute: () => ({ query: { tab: 'quality' } }),
}))

const signal = {
    track_id: 5,
    code: 'qualifier_in_title',
    evidence: 'Heroes - 2017 Remaster',
    title: 'Heroes - 2017 Remaster',
    artist: 'Bowie',
    proposed_title: 'Heroes',
    can_accept: true,
}

const resolved: unknown[] = []

describe('Reviews · Quality', () => {
    beforeEach(() => {
        resetMocks()
        resolved.length = 0
        mockInvoke((command, args) => {
            if (command === 'list_library_signals') return { total: 1, signals: [signal] }
            if (command === 'resolve_library_signal') {
                resolved.push(args)
                return null
            }
            return []
        })
    })

    it('lists the signal and applies it only on press', async () => {
        const wrapper = mount(IdentityReviewsView)
        await flushPromises()
        expect(wrapper.get('[data-testid="reviews-signal"]').attributes('data-code')).toBe(signal.code)
        expect(resolved).toEqual([])

        await wrapper.get('[data-testid="reviews-signal-accept"]').trigger('click')
        await flushPromises()
        expect(resolved[0]).toMatchObject({ trackId: 5, code: 'qualifier_in_title', accept: true })
    })
})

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

const siblingSignal = {
    track_id: 5,
    code: 'all_caps_title',
    evidence: 'HEROES - 2017 REMASTER',
    title: 'HEROES - 2017 REMASTER',
    artist: 'Bowie',
    proposed_title: 'Heroes - 2017 Remaster',
    can_accept: true,
}

const otherSignal = {
    track_id: 9,
    code: 'lyrics_filler',
    evidence: 'abc123',
    title: 'Another Song',
    artist: 'Queen',
    proposed_title: null,
    can_accept: false,
}

const resolved: unknown[] = []
const listCalls: unknown[] = []

describe('Reviews · Quality', () => {
    beforeEach(() => {
        resetMocks()
        resolved.length = 0
        listCalls.length = 0
        mockInvoke((command, args) => {
            if (command === 'list_library_signals') {
                listCalls.push(args)
                if (args && typeof args === 'object' && 'trackId' in args) {
                    return { total: 0, signals: [] }
                }
                return { total: 1, signals: [signal] }
            }
            if (command === 'resolve_library_signal') {
                resolved.push(args)
                return null
            }
            return []
        })
    })

    it('lists the signal and applies it only on press without a full-catalog reload', async () => {
        const wrapper = mount(IdentityReviewsView)
        await flushPromises()
        expect(wrapper.get('[data-testid="reviews-signal"]').attributes('data-code')).toBe(signal.code)
        expect(resolved).toEqual([])
        expect(listCalls).toEqual([undefined])

        await wrapper.get('[data-testid="reviews-signal-accept"]').trigger('click')
        await flushPromises()
        expect(resolved[0]).toMatchObject({ trackId: 5, code: 'qualifier_in_title', accept: true })
        expect(listCalls).toEqual([undefined, { trackId: 5 }])
        expect(wrapper.findAll('[data-testid="reviews-signal"]')).toHaveLength(0)
        expect(wrapper.get('[data-testid="reviews-tab-quality"] .view-tab__count').text()).toBe('(0)')
    })

    it('replaces only the accepted track signals and updates total by the count delta', async () => {
        const refreshedSibling = {
            ...siblingSignal,
            evidence: 'HEROES',
            title: 'HEROES',
            proposed_title: 'Heroes',
        }
        mockInvoke((command, args) => {
            if (command === 'list_library_signals') {
                listCalls.push(args)
                if (args && typeof args === 'object' && 'trackId' in args) {
                    return { total: 1, signals: [refreshedSibling] }
                }
                return { total: 3, signals: [signal, siblingSignal, otherSignal] }
            }
            if (command === 'resolve_library_signal') {
                resolved.push(args)
                return null
            }
            return []
        })

        const wrapper = mount(IdentityReviewsView)
        await flushPromises()
        expect(wrapper.findAll('[data-testid="reviews-signal"]')).toHaveLength(3)

        await wrapper.findAll('[data-testid="reviews-signal-accept"]')[0].trigger('click')
        await flushPromises()
        expect(listCalls).toEqual([undefined, { trackId: 5 }])
        const rows = wrapper.findAll('[data-testid="reviews-signal"]')
        expect(rows).toHaveLength(2)
        expect(rows[0].attributes('data-code')).toBe('all_caps_title')
        expect(rows[1].attributes('data-code')).toBe('lyrics_filler')
        expect(wrapper.get('[data-testid="reviews-tab-quality"] .view-tab__count').text()).toBe('(2)')
    })

    it('removes a dismissed signal locally without calling list_library_signals', async () => {
        mockInvoke((command, args) => {
            if (command === 'list_library_signals') {
                listCalls.push(args)
                return { total: 2, signals: [signal, otherSignal] }
            }
            if (command === 'resolve_library_signal') {
                resolved.push(args)
                return null
            }
            return []
        })

        const wrapper = mount(IdentityReviewsView)
        await flushPromises()
        expect(listCalls).toEqual([undefined])

        await wrapper.findAll('[data-testid="reviews-signal-dismiss"]')[0].trigger('click')
        await flushPromises()
        expect(resolved[0]).toMatchObject({ trackId: 5, code: 'qualifier_in_title', accept: false })
        expect(listCalls).toEqual([undefined])
        const rows = wrapper.findAll('[data-testid="reviews-signal"]')
        expect(rows).toHaveLength(1)
        expect(rows[0].attributes('data-code')).toBe('lyrics_filler')
        expect(wrapper.get('[data-testid="reviews-tab-quality"] .view-tab__count').text()).toBe('(1)')
    })

    it('reloads the next page if the visible list empties while signalTotal remains positive', async () => {
        let fullCalls = 0
        mockInvoke((command, args) => {
            if (command === 'list_library_signals') {
                listCalls.push(args)
                fullCalls += 1
                if (fullCalls === 1) {
                    return { total: 2, signals: [signal] }
                }
                return { total: 1, signals: [otherSignal] }
            }
            if (command === 'resolve_library_signal') {
                resolved.push(args)
                return null
            }
            return []
        })

        const wrapper = mount(IdentityReviewsView)
        await flushPromises()
        expect(listCalls).toEqual([undefined])

        await wrapper.get('[data-testid="reviews-signal-dismiss"]').trigger('click')
        await flushPromises()
        expect(listCalls).toEqual([undefined, undefined])
        const rows = wrapper.findAll('[data-testid="reviews-signal"]')
        expect(rows).toHaveLength(1)
        expect(rows[0].attributes('data-code')).toBe('lyrics_filler')
        expect(wrapper.get('[data-testid="reviews-tab-quality"] .view-tab__count').text()).toBe('(1)')
    })

    it('virtualizes 2,000 quality signals while keeping full tab count intact', async () => {
        const manySignals = Array.from({ length: 2000 }, (_, i) => ({
            ...signal,
            track_id: i + 1,
            evidence: `Track ${i + 1} - 2017 Remaster`,
            title: `Track ${i + 1} - 2017 Remaster`,
            proposed_title: `Track ${i + 1}`,
        }))
        mockInvoke((command) => {
            if (command === 'list_library_signals') {
                return { total: 2000, signals: manySignals }
            }
            return []
        })

        const wrapper = mount(IdentityReviewsView)
        await flushPromises()

        const rows = wrapper.findAll('[data-testid="reviews-signal"]')
        expect(rows.length).toBeGreaterThan(0)
        expect(rows.length).toBeLessThan(60)
        expect(wrapper.get('[data-testid="reviews-tab-quality"] .view-tab__count').text()).toBe('(2000)')
        expect(wrapper.get('[data-testid="identity-reviews-pending"]').text()).toMatch(/^2000/)
        wrapper.unmount()
    })
})

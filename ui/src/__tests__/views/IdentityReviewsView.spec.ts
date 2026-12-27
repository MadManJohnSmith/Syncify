/**
 * IdentityReviewsView.spec.ts — T08b (#383).
 *
 * Contract:
 * - the view loads pending reviews through `list_track_identity_reviews`;
 * - it renders the provider item and the local candidates side by side;
 * - merge is a two-step action and only sends the selected candidate;
 * - separate/dismiss close the review without any track id;
 * - loading, error/retry and empty states are honest;
 * - nothing is written until an explicit button is pressed.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import IdentityReviewsView from '@/views/IdentityReviewsView.vue'
import { mockInvoke, resetMocks } from '../setup'

const push = vi.fn()
vi.mock('vue-router', () => ({ useRouter: () => ({ push, replace: vi.fn() }), useRoute: () => ({ query: {} }) }))

interface ReviewFixture {
    id: number
    incoming_title: string
    incoming_artist: string
    service_track_id: string
    linked_track_id: number | null
    candidates: Array<Record<string, unknown>>
    [key: string]: unknown
}

function review(overrides: Partial<ReviewFixture> = {}): ReviewFixture & Record<string, unknown> {
    return {
        id: 7,
        service_id: 2,
        service_name: 'qobuz',
        account_id: 3,
        account_name: 'Main account',
        service_track_id: 'qobuz-item-7',
        reason: 'fingerprint_multiple_candidates',
        status: 'pending',
        incoming_title: 'Same Song',
        incoming_artist: 'Twice',
        incoming_album: 'Album',
        incoming_duration_ms: 200400,
        incoming_isrc: null,
        linked_track_id: 42,
        candidates: [
            {
                track_id: 11,
                title: 'Same Song',
                artist: 'Twice',
                album: 'Album',
                duration_ms: 200000,
                isrc: 'USAAA0000001',
                duration_delta_ms: 400,
            },
            {
                track_id: 12,
                title: 'Same Song',
                artist: 'Twice',
                album: null,
                duration_ms: 200900,
                isrc: null,
                duration_delta_ms: 500,
            },
        ],
        created_at: '2026-11-23 10:00:00',
        updated_at: '2026-11-23 10:00:00',
        ...overrides,
    }
}

const mergedResult = {
    review_id: 7,
    status: 'resolved_merged',
    merged_track_id: 11,
    merge: {
        sources_moved: 1,
        library_entries_moved: 1,
        memberships_moved: 1,
        playlist_entries_moved: 2,
        edition_links_moved: 1,
    },
}

async function mountView() {
    const wrapper = mount(IdentityReviewsView)
    await flushPromises()
    await flushPromises()
    return wrapper
}

describe('IdentityReviewsView (#383)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
    })

    it('shows the backend error and retries from the error state', async () => {
        let calls = 0
        mockInvoke((command) => {
            if (command !== 'list_track_identity_reviews') return null
            calls += 1
            if (calls === 1) throw new Error('database is locked')
            return []
        })

        const wrapper = await mountView()
        expect(wrapper.find('[data-testid="identity-reviews-error"]').exists()).toBe(true)
        expect(wrapper.text()).toContain('database is locked')

        await wrapper.find('[data-testid="identity-reviews-retry"]').trigger('click')
        await flushPromises()
        await flushPromises()
        expect(wrapper.find('[data-testid="identity-reviews-empty"]').exists()).toBe(true)
    })

    it('renders both sides and merges only after selecting and confirming a candidate', async () => {
        let listCalls = 0
        const invocations: Array<{ command: string; args?: Record<string, unknown> }> = []
        mockInvoke((command, args) => {
            invocations.push({ command, args })
            if (command === 'list_track_identity_reviews') {
                listCalls += 1
                return listCalls === 1 ? [review()] : []
            }
            if (command === 'resolve_track_identity_review') return mergedResult
            return null
        })

        const wrapper = await mountView()

        expect(wrapper.find('[data-testid="identity-review-item-7"]').exists()).toBe(true)
        expect(wrapper.text()).toContain('Provider item')
        expect(wrapper.text()).toContain('Local candidates')
        expect(wrapper.text()).toContain('track #11')
        expect(wrapper.text()).toContain('track #12')
        expect(wrapper.text()).toContain('±0.4 s')

        const merge = wrapper.find('[data-testid="identity-merge"]')
        expect(merge.attributes('disabled')).toBeDefined()

        await wrapper.find('[data-testid="identity-candidate-11"] input').setValue()
        expect(merge.attributes('disabled')).toBeUndefined()

        await merge.trigger('click')
        expect(wrapper.find('[data-testid="identity-merge-confirmation"]').exists()).toBe(true)
        expect(
            invocations.some((invocation) => invocation.command === 'resolve_track_identity_review'),
        ).toBe(false)

        await wrapper.find('[data-testid="identity-confirm-merge"]').trigger('click')
        await flushPromises()
        await flushPromises()

        const resolution = invocations.find(
            (invocation) => invocation.command === 'resolve_track_identity_review',
        )
        expect(resolution?.args).toEqual({
            reviewId: 7,
            resolution: 'merged',
            trackId: 11,
        })
        expect(wrapper.find('[data-testid="identity-resolution-notice"]').text()).toContain(
            'Merged “Same Song” into track #11',
        )
        expect(wrapper.find('[data-testid="identity-reviews-empty"]').exists()).toBe(true)
    })

    it('closes as separate without selecting a candidate or touching a track', async () => {
        let listCalls = 0
        const invocations: Array<{ command: string; args?: Record<string, unknown> }> = []
        mockInvoke((command, args) => {
            invocations.push({ command, args })
            if (command === 'list_track_identity_reviews') {
                listCalls += 1
                return listCalls === 1 ? [review()] : []
            }
            if (command === 'resolve_track_identity_review') {
                return {
                    review_id: 7,
                    status: 'resolved_separate',
                    merged_track_id: null,
                    merge: null,
                }
            }
            return null
        })

        const wrapper = await mountView()
        await wrapper.find('[data-testid="identity-resolve-separate"]').trigger('click')
        await flushPromises()
        await flushPromises()

        const resolution = invocations.find(
            (invocation) => invocation.command === 'resolve_track_identity_review',
        )
        expect(resolution?.args).toEqual({
            reviewId: 7,
            resolution: 'separate',
            trackId: null,
        })
        expect(wrapper.find('[data-testid="identity-resolution-notice"]').text()).toContain(
            'No track was changed',
        )
    })

    it('lets another review be selected without inheriting the previous candidate', async () => {
        const second = review({
            id: 8,
            incoming_title: 'Other Song',
            service_track_id: 'qobuz-item-8',
            candidates: [
                {
                    track_id: 21,
                    title: 'Other Song',
                    artist: 'Twice',
                    album: null,
                    duration_ms: 180000,
                    isrc: null,
                    duration_delta_ms: null,
                },
            ],
        })
        mockInvoke((command) => {
            if (command === 'list_track_identity_reviews') return [review(), second]
            return null
        })

        const wrapper = await mountView()
        await wrapper.find('[data-testid="identity-candidate-11"] input').setValue()
        await wrapper.find('[data-testid="identity-review-item-8"]').trigger('click')
        await flushPromises()

        expect(wrapper.find('[data-testid="identity-merge"]').attributes('disabled')).toBeDefined()
        expect(wrapper.text()).toContain('Other Song')
    })
})

describe('IdentityReviewsView — cola unificada (Stitch 05)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
        document.body.innerHTML = ''
    })

    const conflict = { id: 5, playlist_id: 9, playlist_name: 'Late Night', service_name: 'tidal', conflict_kind: 'name', local_value: 'a', provider_value: 'b', status: 'pending', created_at: '', updated_at: '', resolved_at: null, local_track_ids: null, provider_track_ids: null }
    const metadata = { id: 3, track_id: 77, field: 'year', service_id: 1, service_name: 'spotify', account_id: null, account_name: null, service_track_id: 'x', local_value: '2019', provider_value: '2020', status: 'pending', resolved_value: null, created_at: '', updated_at: '', resolved_at: null }

    function backend(overrides: Record<string, () => unknown> = {}) {
        mockInvoke((command) => {
            if (overrides[command]) return overrides[command]()
            if (command === 'list_track_identity_reviews') return [review()]
            if (command === 'list_playlist_conflict_reviews') return [conflict]
            if (command === 'list_metadata_reviews') return [metadata]
            if (command === 'get_track_duplicate_clusters') return []
            return null
        })
    }

    it('cuenta cada tipo, suma el total y filtra por pestaña', async () => {
        backend()
        const wrapper = mount(IdentityReviewsView)
        await flushPromises()

        expect(wrapper.find('[data-testid="identity-reviews-pending"]').text()).toMatch(/^3/)
        expect(wrapper.find('[data-testid="reviews-tab-all"]').text()).toMatch(/\(3\)/)
        expect(wrapper.findAll('[data-testid="reviews-queue-item"]')).toHaveLength(2)

        await wrapper.find('[data-testid="reviews-tab-conflict"]').trigger('click')
        const rows = wrapper.findAll('[data-testid="reviews-queue-item"]')
        expect(rows.map(r => r.attributes('data-kind'))).toEqual(['conflict'])
        expect(wrapper.find('[data-testid="identity-review-detail"]').exists()).toBe(false)

        await wrapper.find('[data-testid="reviews-tab-identity"]').trigger('click')
        expect(wrapper.find('[data-testid="reviews-queue"]').exists()).toBe(false)
        expect(wrapper.find('[data-testid="identity-review-detail"]').exists()).toBe(true)
    })

    it('un elemento de otro tipo lleva a la pantalla donde se resuelve', async () => {
        backend()
        const wrapper = mount(IdentityReviewsView)
        await flushPromises()
        await wrapper.find('[data-testid="reviews-tab-metadata"]').trigger('click')
        await wrapper.find('[data-testid="reviews-queue-item"] button').trigger('click')
        expect(push).toHaveBeenCalledWith({ name: 'Metadata', query: { reviews: 'pending', review: expect.any(String) } })
    })

    it('si una fuente falla, las demás colas siguen y se avisa de que el recuento puede ser parcial', async () => {
        backend({ list_metadata_reviews: () => { throw new Error('boom') } })
        const wrapper = mount(IdentityReviewsView)
        await flushPromises()
        expect(wrapper.findAll('[data-testid="reviews-queue-item"]')).toHaveLength(1)
        expect(wrapper.find('[data-testid="reviews-queue-partial"]').exists()).toBe(true)
    })

    it('sin nada pendiente en ningún tipo muestra el estado vacío', async () => {
        backend({
            list_track_identity_reviews: () => [],
            list_playlist_conflict_reviews: () => [],
            list_metadata_reviews: () => [],
        })
        const wrapper = mount(IdentityReviewsView)
        await flushPromises()
        expect(wrapper.find('[data-testid="identity-reviews-empty"]').exists()).toBe(true)
    })

    it('si fallan las identidades, las demás colas se cargan y no se muestra error global', async () => {
        backend({ list_track_identity_reviews: () => { throw new Error('boom') } })
        const wrapper = mount(IdentityReviewsView)
        await flushPromises()
        expect(wrapper.findAll('[data-testid="reviews-queue-item"]')).toHaveLength(2)
        expect(wrapper.find('[data-testid="identity-reviews-retry"]').exists()).toBe(false)
        expect(wrapper.find('[data-testid="reviews-queue-partial"]').exists()).toBe(true)
    })

    it('el vacío de una pestaña habla de ese tipo y avisa si una fuente falló', async () => {
        backend({
            list_playlist_conflict_reviews: () => [],
            list_metadata_reviews: () => { throw new Error('boom') },
        })
        const wrapper = mount(IdentityReviewsView)
        await flushPromises()
        await wrapper.find('[data-testid="reviews-tab-metadata"]').trigger('click')
        const empty = wrapper.get('[data-testid="identity-reviews-empty"]')
        expect(empty.text()).toMatch(/metadata/i)
        expect(empty.text()).not.toMatch(/ambiguous identities/i)
        expect(wrapper.find('[data-testid="reviews-queue-partial"]').exists()).toBe(true)
    })
})

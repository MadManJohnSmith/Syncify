/**
 * Reviews → Downloads (#939, puntos 3 y 4).
 *
 * Contrato:
 * - la bandeja lista las descargas en espera con `list_download_reviews` y las
 *   cuenta en su pestaña y en «All»;
 * - el veredicto del gate se muestra entero;
 * - Keep anyway manda `resolve_download_review` con `keep` y recarga;
 * - Reject pide confirmación antes de mandar `reject`;
 * - sin el fichero en la cuarentena, Keep anyway no se puede pulsar.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import IdentityReviewsView from '@/views/IdentityReviewsView.vue'
import { mockInvoke, resetMocks } from '../setup'

vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn() }), useRoute: () => ({ query: {} }) }))

function downloadReview(overrides: Record<string, unknown> = {}) {
    return {
        id: 5,
        queue_id: 40,
        track_id: 9,
        kind: 'edition_variant',
        title: 'Burn',
        artist: 'Call Me Karizma',
        service: 'qobuz',
        service_track_id: '12345',
        evidence: "EditionVariant: isrc mismatch: delivered item 'USEP41429017' vs catalog 'USEP41429003'",
        quarantined_path: '/music/.rejected/Burn.rejected-q40.flac',
        destination_path: '/music/Call Me Karizma/Francis/01 Burn.flac',
        created_at: '2026-12-24 20:00:00',
        file_present: true,
        ...overrides,
    }
}

async function mountView() {
    const wrapper = mount(IdentityReviewsView)
    await flushPromises()
    await flushPromises()
    return wrapper
}

describe('Reviews → Downloads (#939)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
    })

    it('lists the waiting download with its verdict and counts it', async () => {
        mockInvoke((command) => (command === 'list_download_reviews' ? [downloadReview()] : null))
        const wrapper = await mountView()

        expect(wrapper.find('[data-testid="download-review-item"]').exists()).toBe(true)
        expect(wrapper.text()).toContain('Different edition')
        expect(wrapper.find('[data-testid="download-review-evidence"]').text()).toContain(
            "isrc mismatch: delivered item 'USEP41429017' vs catalog 'USEP41429003'",
        )
        expect(wrapper.find('[data-testid="reviews-tab-download"]').text()).toContain('(1)')
        expect(wrapper.find('[data-testid="reviews-tab-all"]').text()).toContain('(1)')
        expect(wrapper.find('[data-testid="identity-reviews-pending"]').text()).toContain('1 pending')
    })

    it('keeps the file and reloads the queue', async () => {
        let lists = 0
        const resolved: Array<Record<string, unknown> | undefined> = []
        mockInvoke((command, args) => {
            if (command === 'list_download_reviews') {
                lists += 1
                return lists === 1 ? [downloadReview()] : []
            }
            if (command === 'resolve_download_review') {
                resolved.push(args)
                return null
            }
            return null
        })
        const wrapper = await mountView()

        await wrapper.find('[data-testid="download-review-keep"]').trigger('click')
        await flushPromises()
        await flushPromises()

        expect(resolved).toEqual([{ reviewId: 5, action: 'keep' }])
        expect(lists).toBe(2)
        expect(wrapper.find('[data-testid="identity-resolution-notice"]').text()).toContain('Kept “Burn”')
        expect(wrapper.find('[data-testid="download-review-item"]').exists()).toBe(false)
    })

    it('asks before deleting on Reject', async () => {
        const resolved: Array<Record<string, unknown> | undefined> = []
        mockInvoke((command, args) => {
            if (command === 'list_download_reviews') return [downloadReview({ kind: 'identity_conflict' })]
            if (command === 'resolve_download_review') resolved.push(args)
            return null
        })
        const wrapper = await mountView()
        expect(wrapper.text()).toContain('Identity conflict')

        await wrapper.find('[data-testid="download-review-reject"]').trigger('click')
        expect(resolved).toEqual([])
        expect(wrapper.find('[data-testid="download-review-confirm-reject"]').exists()).toBe(true)

        await wrapper.find('[data-testid="download-review-delete"]').trigger('click')
        await flushPromises()
        expect(resolved).toEqual([{ reviewId: 5, action: 'reject' }])
    })

    it('shows the backend error when keeping fails', async () => {
        mockInvoke((command) => {
            if (command === 'list_download_reviews') return [downloadReview()]
            if (command === 'resolve_download_review') throw new Error("'/music/x.flac' already exists; nothing was replaced.")
            return null
        })
        const wrapper = await mountView()
        await wrapper.find('[data-testid="download-review-keep"]').trigger('click')
        await flushPromises()

        expect(wrapper.find('[data-testid="identity-resolution-error"]').text()).toContain('already exists')
        expect(wrapper.find('[data-testid="download-review-item"]').exists()).toBe(true)
    })

    it('cannot keep a file that is no longer in the quarantine', async () => {
        mockInvoke((command) => (command === 'list_download_reviews' ? [downloadReview({ file_present: false })] : null))
        const wrapper = await mountView()

        expect(wrapper.find('[data-testid="download-review-missing"]').exists()).toBe(true)
        expect(wrapper.find('[data-testid="download-review-keep"]').attributes('disabled')).toBeDefined()
    })
})

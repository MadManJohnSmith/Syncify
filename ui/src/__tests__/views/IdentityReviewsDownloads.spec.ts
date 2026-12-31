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

vi.mock('vue-router', () => ({ useRouter: () => ({ push: vi.fn(), replace: vi.fn() }), useRoute: () => ({ query: {} }) }))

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

/** El número que muestra una pestaña o el resumen. */
function countIn(wrapper: Awaited<ReturnType<typeof mountView>>, testid: string): number {
    return Number(/\d+/.exec(wrapper.find(`[data-testid="${testid}"]`).text())?.[0])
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

        expect(wrapper.find('[data-testid="download-review-item"]').attributes('data-kind')).toBe('edition_variant')
        expect(wrapper.find('[data-testid="download-review-evidence"]').text()).toBe(downloadReview().evidence)
        expect(countIn(wrapper, 'reviews-tab-download')).toBe(1)
        expect(countIn(wrapper, 'reviews-tab-all')).toBe(1)
        expect(countIn(wrapper, 'identity-reviews-pending')).toBe(1)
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
        expect(wrapper.find('[data-testid="identity-resolution-notice"]').text()).toContain(downloadReview().title)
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
        expect(wrapper.find('[data-testid="download-review-item"]').attributes('data-kind')).toBe('identity_conflict')

        await wrapper.find('[data-testid="download-review-reject"]').trigger('click')
        expect(resolved).toEqual([])
        expect(wrapper.find('[data-testid="download-review-confirm-reject"]').exists()).toBe(true)

        await wrapper.find('[data-testid="download-review-delete"]').trigger('click')
        await flushPromises()
        expect(resolved).toEqual([{ reviewId: 5, action: 'reject' }])
    })

    it('shows the backend error when keeping fails', async () => {
        const reason = "'/music/x.flac' already exists; nothing was replaced."
        mockInvoke((command) => {
            if (command === 'list_download_reviews') return [downloadReview()]
            if (command === 'resolve_download_review') throw new Error(reason)
            return null
        })
        const wrapper = await mountView()
        await wrapper.find('[data-testid="download-review-keep"]').trigger('click')
        await flushPromises()

        expect(wrapper.find('[data-testid="identity-resolution-error"]').text()).toContain(reason)
        expect(wrapper.find('[data-testid="download-review-item"]').exists()).toBe(true)
    })

    it('cannot keep a file that is no longer in the quarantine', async () => {
        mockInvoke((command) => (command === 'list_download_reviews' ? [downloadReview({ file_present: false })] : null))
        const wrapper = await mountView()

        expect(wrapper.find('[data-testid="download-review-missing"]').exists()).toBe(true)
        expect(wrapper.find('[data-testid="download-review-keep"]').attributes('disabled')).toBeDefined()
    })

    it('virtualizes 2,000 download reviews while preserving full tab and header counts', async () => {
        const many = Array.from({ length: 2000 }, (_, i) =>
            downloadReview({ id: i + 1, title: `Download ${i + 1}` }),
        )
        mockInvoke((command) => (command === 'list_download_reviews' ? many : null))
        const wrapper = await mountView()

        const rendered = wrapper.findAll('[data-testid="download-review-item"]')
        expect(rendered.length).toBeGreaterThan(0)
        expect(rendered.length).toBeLessThan(60)
        expect(countIn(wrapper, 'reviews-tab-download')).toBe(2000)
        expect(countIn(wrapper, 'reviews-tab-all')).toBe(2000)
        expect(countIn(wrapper, 'identity-reviews-pending')).toBe(2000)
        wrapper.unmount()
    })

    it('adjusts virtual row height when expanding gate verdict or opening reject confirmation', async () => {
        mockInvoke((command) => (command === 'list_download_reviews' ? [downloadReview({ id: 5 }), downloadReview({ id: 6, title: 'Second' })] : null))
        const wrapper = await mountView()

        const firstArticle = () => wrapper.findAll('[data-testid="download-review-item"]')[0]
        const initialHeight = parseInt(firstArticle().attributes('style')?.match(/min-height:\s*(\d+)px/)?.[1] ?? '0', 10)
        expect(initialHeight).toBeGreaterThan(0)

        const details = firstArticle().get('details')
        ;(details.element as HTMLDetailsElement).open = true
        await details.trigger('toggle')
        await flushPromises()

        const expandedHeight = parseInt(firstArticle().attributes('style')?.match(/min-height:\s*(\d+)px/)?.[1] ?? '0', 10)
        expect(expandedHeight).toBeGreaterThan(initialHeight)

        await firstArticle().get('[data-testid="download-review-reject"]').trigger('click')
        await flushPromises()

        const confirmingHeight = parseInt(firstArticle().attributes('style')?.match(/min-height:\s*(\d+)px/)?.[1] ?? '0', 10)
        expect(confirmingHeight).toBeGreaterThan(expandedHeight)
        wrapper.unmount()
    })

    it('scoped-reloads only list_download_reviews when resolving a download review', async () => {
        let tracking = false
        const callsAfterMount: string[] = []
        let listCalls = 0
        mockInvoke((command) => {
            if (tracking) callsAfterMount.push(command)
            if (command === 'list_download_reviews') {
                listCalls += 1
                return listCalls === 1 ? [downloadReview()] : []
            }
            if (command === 'resolve_download_review') return null
            return null
        })

        const wrapper = await mountView()
        tracking = true

        await wrapper.find('[data-testid="download-review-keep"]').trigger('click')
        await flushPromises()
        await flushPromises()

        expect(wrapper.find('[data-testid="identity-reviews-loading"]').exists()).toBe(false)
        expect(callsAfterMount).toEqual(['resolve_download_review', 'list_download_reviews'])
        wrapper.unmount()
    })
})

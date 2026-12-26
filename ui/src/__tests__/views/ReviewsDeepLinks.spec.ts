/**
 * QA WP-20: what Playlists and Metadata do with the Reviews inbox links, and
 * how merged playlists render and match the search.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import PlaylistView from '@/views/PlaylistView.vue'
import MetadataView from '@/views/MetadataView.vue'
import { mockInvoke, resetMocks } from '../setup'

const route = { query: {} as Record<string, string>, params: {} }
const replace = vi.fn()
vi.mock('vue-router', () => ({
    useRouter: () => ({ push: vi.fn(), replace }),
    useRoute: () => route,
}))

const playlist = (id: number, name: string, merged_into: number | null = null) => ({
    id,
    name,
    track_count: 1,
    account_id: 1,
    service_name: 'spotify',
    is_smart: false,
    merged_into,
})

const conflict = (id: number) => ({
    id,
    playlist_id: 1,
    playlist_name: 'Run',
    service_name: 'spotify',
    conflict_kind: 'name',
    local_value: 'Run',
    provider_value: 'Running',
    status: 'needs_review',
})

async function settle() {
    for (let i = 0; i < 6; i++) await flushPromises()
}

const body = (testId: string) => document.body.querySelector<HTMLElement>(`[data-testid="${testId}"]`)

describe('Reviews deep links (WP-20)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
        document.body.innerHTML = ''
        route.query = {}
    })

    it('opens the conflicts dialog on the linked conflict and consumes the query', async () => {
        route.query = { playlist: '1', conflicts: '1', conflict: '12' }
        mockInvoke((command) => {
            if (command === 'get_playlists') return [playlist(1, 'Run')]
            if (command === 'list_playlist_conflict_reviews') return [conflict(11), conflict(12)]
            return null
        })
        const wrapper = mount(PlaylistView, { attachTo: document.body })
        await settle()

        const linked = body('playlist-conflict-review-12')
        expect(linked?.getAttribute('aria-current')).toBe('true')
        expect(document.activeElement).toBe(linked)
        expect(body('playlist-conflict-review-11')?.hasAttribute('aria-current')).toBe(false)
        expect(replace).toHaveBeenCalledWith({ query: {} })
        wrapper.unmount()
    })

    it('opens the metadata reviews on the linked row and consumes the query', async () => {
        route.query = { reviews: 'pending', review: '7' }
        const review = (id: number) => ({
            id,
            track_id: id,
            field: 'genre',
            status: 'pending',
            service_name: 'qobuz',
            local_value: 'Rock',
            provider_value: 'Pop',
        })
        mockInvoke((command) => (command === 'list_metadata_reviews' ? [review(6), review(7)] : null))
        const wrapper = mount(MetadataView, { attachTo: document.body })
        await settle()

        const row = document.body.querySelector<HTMLElement>('[data-review-id="7"]')
        expect(row).not.toBeNull()
        expect(document.activeElement).toBe(row)
        expect(replace).toHaveBeenCalledWith({ query: {} })
        wrapper.unmount()
    })

    it('renders merged sources under their entry and finds the entry by a source name', async () => {
        mockInvoke((command) => {
            if (command === 'get_playlists') {
                return [playlist(1, 'Morning'), playlist(2, 'Sunrise', 1), playlist(3, 'Other')]
            }
            return null
        })
        const wrapper = mount(PlaylistView)
        await settle()
        const search = wrapper.find('input[aria-label="Search playlists by name"]')

        await search.setValue('sunr')
        await settle()
        expect(wrapper.find('[data-testid="playlist-merged-source-2"]').exists()).toBe(true)
        expect(wrapper.find('[data-testid="playlists-no-match"]').exists()).toBe(false)

        await wrapper.find('[data-testid="playlist-merged-source-2"]').trigger('click')
        await settle()
        expect(wrapper.find('[data-testid="playlist-merged-source-2"]').attributes('aria-current')).toBe('true')

        await search.setValue('zzz')
        await settle()
        expect(wrapper.find('[data-testid="playlist-merged-source-2"]').exists()).toBe(false)
        wrapper.unmount()
    })
})

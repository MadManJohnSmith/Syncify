/**
 * QA WP-20: the Reviews inbox deep-links, keeps its tab in the URL, is keyboard
 * navigable and ignores late answers; merged playlists collapse into one entry.
 */
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import IdentityReviewsView from '@/views/IdentityReviewsView.vue'
import { resolveTrackIdentityReview } from '@/api/trackIdentityReviews'
import { applyTrackMergeProposals, mergeTrackDuplicates, undoTrackMerge } from '@/api/trackDuplicates'
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation'
import { aggregatePlaylists } from '@/utils/playlistCatalog'
import { filterUncoveredProposals } from '@/utils/reviewDeduplication'
import { mockInvoke, resetMocks } from '../setup'

const push = vi.fn()
const replace = vi.fn()
vi.mock('vue-router', () => ({ useRouter: () => ({ push, replace }), useRoute: () => ({ query: {} }) }))

const track = (id: number) => ({ id, title: `Song ${id}`, artistName: 'Artist' })

function backend() {
    mockInvoke((command) => {
        if (command === 'get_track_duplicate_clusters') return [{ clusterId: 9, tracks: [track(9), track(10)] }]
        if (command === 'get_track_merge_proposals') return [{ rule: 'same_song', keep: track(4), merge: [track(5)] }]
        if (command === 'get_pending_playlist_duplicates') {
            return [{ review_id: 1, playlist_id: 3, playlist_name: 'Run', other_playlist_name: 'run', shared_tracks: 9, union_tracks: 10 }]
        }
        if (command === 'list_playlist_conflict_reviews') {
            return [{ id: 2, playlist_id: 8, playlist_name: 'Gym', conflict_kind: 'membership', service_name: 'qobuz' }]
        }
        return null
    })
}

async function mountView() {
    const wrapper = mount(IdentityReviewsView, { attachTo: document.body })
    await flushPromises()
    await flushPromises()
    return wrapper
}

describe('Reviews inbox (WP-20)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
        document.body.innerHTML = ''
    })

    it('opens each queue item at its own target', async () => {
        backend()
        const wrapper = await mountView()
        for (const row of wrapper.findAll('[data-testid="reviews-queue-item"]')) {
            await row.find('button').trigger('click')
        }
        expect(push.mock.calls.map(([to]) => to)).toEqual([
            { name: 'Playlists', query: { playlist: '8', conflicts: '1', conflict: '2' } },
            { name: 'LibraryDuplicates', query: { cluster: '9' } },
            { name: 'LibraryDuplicates', query: { proposal: 'same_song-4' } },
            { name: 'Playlists', query: { playlist: '3', duplicates: '1' } },
        ])
    })

    it('lists a clustered pair once, not again as a merge proposal', async () => {
        mockInvoke((command) => {
            if (command === 'get_track_duplicate_clusters') return [{ clusterId: 9, tracks: [track(9), track(10)] }]
            if (command === 'get_track_merge_proposals') return [{ rule: 'same_song', keep: track(9), merge: [track(10)] }]
            return null
        })
        const wrapper = await mountView()
        expect(wrapper.findAll('[data-testid="reviews-queue-item"]')).toHaveLength(1)
        wrapper.unmount()
    })

    it('writes the tab to the URL and moves between tabs with the arrow keys', async () => {
        backend()
        const wrapper = await mountView()
        const all = wrapper.find('[data-testid="reviews-tab-all"]')
        await all.trigger('keydown', { key: 'ArrowRight' })
        const identity = wrapper.find('[data-testid="reviews-tab-identity"]')
        expect(identity.attributes('aria-selected')).toBe('true')
        expect(identity.attributes('tabindex')).toBe('0')
        expect(document.activeElement).toBe(identity.element)
        expect(replace).toHaveBeenLastCalledWith({ query: { tab: 'identity' } })

        await identity.trigger('keydown', { key: 'End' })
        expect(wrapper.find('[data-testid="reviews-tab-quality"]').attributes('aria-selected')).toBe('true')
        wrapper.unmount()
    })

    it('drops an album page that answers after a newer one', async () => {
        const album = (id: number) => ({ album: { id, title: `A${id}` }, class: 'no_twin', twins: [], decision: null })
        const pending: Array<(value: unknown) => void> = []
        mockInvoke((command) => {
            if (command !== 'list_empty_upc_albums') return null
            return new Promise((resolve) => pending.push(resolve))
        })
        const wrapper = await mountView()
        pending.shift()!({ albums: [album(1)], totalPending: 300, decided: [], decidedCount: 0 })
        await flushPromises()

        const more = wrapper.find('[data-testid="reviews-album-more"]')
        await more.trigger('click')
        await more.trigger('click')
        const [older, newer] = pending
        newer({ albums: [album(1), album(2), album(3)], totalPending: 300, decided: [], decidedCount: 0 })
        await flushPromises()
        older({ albums: [album(1)], totalPending: 300, decided: [], decidedCount: 0 })
        await flushPromises()

        expect(wrapper.findAll('[data-testid="reviews-queue-item"]')).toHaveLength(3)
        wrapper.unmount()
    })
})

describe('library cache after track merges (S-69)', () => {
    it('marks library pages dirty only when rows changed', async () => {
        resetMocks()
        mockInvoke(() => null)
        const dirty = vi.fn()
        const off = onLibraryPagesInvalidated(dirty)

        await resolveTrackIdentityReview(1, 'separate')
        expect(dirty).not.toHaveBeenCalled()

        await resolveTrackIdentityReview(1, 'merged', 2)
        await applyTrackMergeProposals([])
        await mergeTrackDuplicates(1, 2)
        await undoTrackMerge(1)
        expect(dirty).toHaveBeenCalledTimes(4)
        off()
    })
})

describe('merged playlists (P-29)', () => {
    it('lists a merged playlist under its primary entry only', () => {
        const playlist = (id: number, merged_into: number | null) =>
            ({ id, name: 'Run', description: null, track_count: 1, service_name: 'spotify', merged_into })
        const catalog = aggregatePlaylists([playlist(1, null), playlist(2, 1)], {})
        expect(catalog.services[0].playlists.map(p => p.id)).toEqual([1])
        expect(catalog.services[0].playlists[0].mergedSources.map(p => p.id)).toEqual([2])
    })
})

describe('indexed proposal deduplication', () => {
    it('matches the nested scan across 2,000 clusters and 2,000 proposals and runs significantly faster', () => {
        const clusters = Array.from({ length: 2000 }, (_, i) => ({
            clusterId: i + 1,
            tracks: [track(i * 3 + 1), track(i * 3 + 2), track(i * 3 + 3)],
        }))
        // Half covered by an existing cluster, half uncovered (cross-cluster or new tracks).
        const proposals = Array.from({ length: 2000 }, (_, i) => {
            if (i % 2 === 0) {
                return { rule: 'same_song', keep: track(i * 3 + 1), merge: [track(i * 3 + 2)] }
            }
            return { rule: 'same_recording', keep: track(i * 3 + 1), merge: [track(100000 + i)] }
        })

        const baselineStart = performance.now()
        const clustered = clusters.map(d => new Set(d.tracks.map(t => t.id)))
        const baselineResult = proposals.filter(
            p => !clustered.some(ids => [p.keep, ...p.merge].every(t => ids.has(t.id))),
        )
        const baselineMs = performance.now() - baselineStart

        const indexedStart = performance.now()
        const indexedResult = filterUncoveredProposals(proposals, clusters)
        const indexedMs = performance.now() - indexedStart

        expect(indexedResult).toEqual(baselineResult)
        expect(indexedResult).toHaveLength(1000)
        expect(indexedMs).toBeLessThan(baselineMs)
    })
})

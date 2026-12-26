/**
 * C-52: grid/list toggle on the Albums and Artists tabs — remembered between
 * visits, keyboard reachable, and keeping what the list rows offer.
 */
import { beforeEach, describe, expect, it } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import type { Component } from 'vue'
import LibraryAlbumsView from '@/views/LibraryAlbumsView.vue'
import LibraryArtistsView from '@/views/LibraryArtistsView.vue'
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'
import { mockInvoke, resetMocks } from '../setup'

const shared = {
    accounts: [{ accountId: 1, displayName: 'A1', serviceName: 'spotify' }],
    services: [{ serviceId: 1, serviceName: 'spotify' }],
    dateAdded: '2026-01-01T00:00:00Z',
}
const album = {
    ...shared,
    albumId: 7,
    title: 'Album 7',
    artistName: 'Artist 7',
    releaseYear: 1999,
    trackCount: 10,
    downloadedCount: 4,
    queuedCount: 1,
    downloadingCount: 0,
    failedCount: 0,
    notDownloadedCount: 5,
    coverage: 0.4,
    coverArtUrl: null,
}
const artist = {
    ...shared,
    artistId: 7,
    name: 'Artist 7',
    imageUrl: null,
    trackCount: 1,
    albumCount: 1,
    collaborationCount: 0,
}

const cases = [
    { tab: 'albums', item: 'album', view: LibraryAlbumsView as Component, detail: '/album/7' },
    { tab: 'artists', item: 'artist', view: LibraryArtistsView as Component, detail: '/artist/7' },
]

async function mountTab(tab: string, view: Component) {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: `/library/${tab}`, component: view },
            { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div />' } },
            { path: '/artist/:id', name: 'ArtistDetail', component: { template: '<div />' } },
        ],
    })
    await router.push(`/library/${tab}`)
    await router.isReady()
    const wrapper = mount(view, { global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

describe.each(cases)('Library $tab grid view (C-52)', ({ tab, item, view, detail }) => {
    beforeEach(() => {
        localStorage.clear()
        resetMocks()
        resetLibraryTabCachesForTests()
        mockInvoke((cmd) => {
            if (cmd === 'query_library_albums') return { albums: [album], total: 1, offset: 0, limit: 100, hasMore: false }
            if (cmd === 'query_library_artists') return { artists: [artist], total: 1, offset: 0, limit: 100, hasMore: false }
            return []
        })
    })

    it('switches to cards and remembers the choice on the next visit', async () => {
        const first = await mountTab(tab, view)
        expect(first.wrapper.find(`[data-testid="${item}-row"]`).exists()).toBe(true)
        await first.wrapper.find('[data-testid="view-mode-grid"]').trigger('click')
        await flushPromises()
        expect(first.wrapper.find(`[data-testid="${item}-row"]`).exists()).toBe(false)
        first.wrapper.unmount()

        const { wrapper } = await mountTab(tab, view)
        expect(wrapper.find('[data-testid="view-mode-grid"]').attributes('aria-pressed')).toBe('true')
        const card = wrapper.find(`[data-testid="${item}-card"]`)
        expect(card.attributes('tabindex')).toBe('0')
        for (const part of ['accounts', 'services']) {
            expect(card.find(`[data-testid="${item}-${part}"]`).exists()).toBe(true)
        }
    })

    it('opens the detail page with Enter on a card', async () => {
        localStorage.setItem(`view-mode:library:${tab}`, '"grid"')
        const { wrapper, router } = await mountTab(tab, view)
        await wrapper.find(`[data-testid="${item}-card"]`).trigger('keydown', { key: 'Enter' })
        await flushPromises()
        expect(router.currentRoute.value.path).toBe(detail)
    })
})

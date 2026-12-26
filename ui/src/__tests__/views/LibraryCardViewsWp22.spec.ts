/**
 * C-52: grid/list toggle on the Albums and Artists tabs — remembered between
 * visits, keyboard reachable, and keeping what the list rows offer — with
 * nothing cut off. jsdom does no layout, so the last part pins the contract:
 * one reserved line per badge, no clipping rows, summaries with full names.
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
    { tab: 'albums', item: 'album', view: LibraryAlbumsView as Component },
    { tab: 'artists', item: 'artist', view: LibraryArtistsView as Component },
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
    return { wrapper }
}

describe.each(cases)('Library $tab grid view (C-52)', ({ tab, item, view }) => {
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
        for (const part of ['accounts', 'services']) {
            expect(card.find(`[data-testid="${item}-${part}"]`).exists()).toBe(true)
        }
    })

})

const many = {
    accounts: [1, 2].map((accountId) => ({ accountId, displayName: `A${accountId}`, serviceName: 'spotify' })),
    services: ['spotify', 'qobuz', 'tidal'].map((serviceName, index) => ({ serviceId: index + 1, serviceName })),
    dateAdded: '2026-01-01T00:00:00Z',
}
const fitAlbum = (albumId: number, states: number) => ({
    ...many,
    albumId,
    title: `Album ${albumId}`,
    artistName: 'Someone',
    releaseYear: 1999,
    trackCount: 10,
    downloadedCount: 0,
    queuedCount: states > 0 ? 1 : 0,
    downloadingCount: states > 1 ? 1 : 0,
    failedCount: states > 2 ? 1 : 0,
    notDownloadedCount: states > 3 ? 4 : 0,
    coverage: 0.4,
    coverArtUrl: null,
})
const fitArtist = { ...many, artistId: 1, name: 'Someone', imageUrl: null, trackCount: 1, albumCount: 1, collaborationCount: 0 }

async function mountGrid(tab: string, view: Component) {
    localStorage.setItem(`view-mode:library:${tab}`, '"grid"')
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

describe('Library grid cards keep every piece of information (C-52)', () => {
    beforeEach(() => {
        localStorage.clear()
        resetMocks()
        resetLibraryTabCachesForTests()
        mockInvoke((cmd) => {
            // Four columns in jsdom: the four-badge card shares a row with a
            // badgeless one; the fifth card starts a row of its own.
            if (cmd === 'query_library_albums') {
                const albums = [fitAlbum(1, 4), fitAlbum(2, 0), fitAlbum(3, 0), fitAlbum(4, 0), fitAlbum(5, 0)]
                return { albums, total: 5, offset: 0, limit: 100, hasMore: false }
            }
            if (cmd === 'query_library_artists') return { artists: [fitArtist], total: 1, offset: 0, limit: 100, hasMore: false }
            return []
        })
    })

    it('reserves one line per download-state badge and sizes the row to fit', async () => {
        const { wrapper } = await mountGrid('albums', LibraryAlbumsView)
        const cards = wrapper.findAll('[data-testid="album-card"]')
        const states = cards[0]!.find('[data-testid="album-download-states"]')
        expect(states.findAll('[data-testid^="album-state-"]')).toHaveLength(4)
        expect(states.element.classList.contains('flex-col')).toBe(true)
        expect(states.element.classList.contains('overflow-hidden')).toBe(false)
        expect((states.element as HTMLElement).style.height).toBe('104px')
        const heights = cards.map((card) => parseInt((card.element as HTMLElement).style.height, 10))
        expect(heights[1]).toBe(heights[0])
        expect(heights[0]! - heights[4]!).toBe(104)
    })

    it.each([
        ['albums', 'album', LibraryAlbumsView as Component],
        ['artists', 'artist', LibraryArtistsView as Component],
    ])('summarises several accounts and services on %s cards', async (tab, item, view) => {
        const { wrapper } = await mountGrid(tab, view)
        const card = wrapper.find(`[data-testid="${item}-card"]`)
        for (const [chip, count] of [['accounts-summary', 2], ['services-summary', 3]] as const) {
            const summary = card.find(`[data-testid="${chip}"]`)
            expect(summary.attributes('aria-label')!.split(', ')).toHaveLength(count)
            expect(summary.attributes('tabindex')).toBe('0')
        }
    })

    it.each([
        ['albums', 'album', LibraryAlbumsView as Component, '/album/1'],
        ['artists', 'artist', LibraryArtistsView as Component, '/artist/1'],
    ])('opens %s cards through a named native button', async (tab, item, view, detail) => {
        const { wrapper, router } = await mountGrid(tab, view)
        const open = wrapper.find(`[data-testid="${item}-card-open"]`)
        // A native button gives Enter and Space without key handlers.
        expect(open.element.tagName).toBe('BUTTON')
        expect(open.attributes('type')).toBe('button')
        expect(open.attributes('aria-label')).toBeTruthy()
        // The card clips overflow, so the focus ring has to be drawn inside.
        expect(open.element.classList.contains('focus-visible:-outline-offset-2')).toBe(true)
        await open.trigger('click')
        await flushPromises()
        expect(router.currentRoute.value.path).toBe(detail)
    })
})

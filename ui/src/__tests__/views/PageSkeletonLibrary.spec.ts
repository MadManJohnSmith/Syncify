/**
 * PageSkeletonLibrary.spec.ts — esqueleto común (styles/page.css) en las vistas
 * de biblioteca y colección: cabecera primera en `.page-top`, pestañas dentro
 * de la cabecera (a la derecha, como en el diseño 02/04) y filas que siguen a
 * Cozy/Compact.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import type { Component } from 'vue'
import LibraryView from '@/views/LibraryView.vue'
import LibraryAlbumsView from '@/views/LibraryAlbumsView.vue'
import LibraryArtistsView from '@/views/LibraryArtistsView.vue'
import LibraryDuplicatesView from '@/views/LibraryDuplicatesView.vue'
import FavoritesView from '@/views/FavoritesView.vue'
import PlaylistView from '@/views/PlaylistView.vue'
import ArtistDetailView from '@/views/ArtistDetailView.vue'
import { resetDensityForTests, useDensity } from '@/composables/useDensity'
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'
import { mockInvoke, resetMocks } from '../setup'

vi.mock('@/composables/usePlayer', () => ({ usePlayer: () => ({}) }))

const emptyPage = { tracks: [], albums: [], artists: [], total: 0, offset: 0, limit: 100, has_more: false, hasMore: false }

const mounted: VueWrapper[] = []

async function mountView(component: Component, path = '/view') {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [{ path: '/:pathMatch(.*)*', component: { template: '<div />' } }, { path: '/artist/:id', component: { template: '<div />' } }],
    })
    await router.push(path)
    await router.isReady()
    const wrapper = mount(component, { global: { plugins: [router] } })
    mounted.push(wrapper)
    await flushPromises()
    return wrapper
}

describe('esqueleto de página — biblioteca y colección', () => {
    beforeEach(() => {
        resetMocks()
        resetDensityForTests()
        resetLibraryTabCachesForTests()
        mockInvoke((cmd) => {
            if (cmd === 'query_library' || cmd === 'query_library_albums' || cmd === 'query_library_artists') return emptyPage
            if (cmd === 'get_local_playlist_tracks') {
                return { ...emptyPage, tracks: [{ id: 1, position: 1, title: 'T1', duration_ms: 1000 }], total: 1 }
            }
            if (cmd === 'get_playlists') return [{ id: 1, name: 'Mix', track_count: 1, is_favorite: false, account_id: 1 }]
            if (cmd === 'get_artist') {
                return {
                    id: 42, name: 'A', image_url: null, album_count: 0, tracks_total: 1, albums: [],
                    top_tracks: [{ id: 1, title: 'T1', album: 'X', duration_ms: 1000 }],
                }
            }
            if (cmd === 'query_library_artist_tracks') return emptyPage
            return []
        })
    })

    afterEach(() => {
        mounted.splice(0).forEach((wrapper) => wrapper.unmount())
        resetDensityForTests()
    })

    it.each([
        ['Tracks', LibraryView, true],
        ['Albums', LibraryAlbumsView, true],
        ['Artists', LibraryArtistsView, true],
        ['Duplicates', LibraryDuplicatesView, true],
        ['Favorites', FavoritesView, true],
        ['Playlists', PlaylistView, false],
    ])('%s: la cabecera abre .page-top y las pestañas van dentro de la cabecera', async (_name, component, hasTabs) => {
        const wrapper = await mountView(component)
        const top = wrapper.get('.page-top').element
        const header = wrapper.get('[data-testid="page-header"]').element
        expect(top.firstElementChild).toBe(header)
        expect(header.querySelector('.page-header__actions .view-tabs') !== null).toBe(hasTabs)
        expect(wrapper.find('.page-top > .page-tabs').exists()).toBe(false)
    })

    it('Playlist: la fila mide 52 en Cozy y 38 en Compact', async () => {
        const wrapper = await mountView(PlaylistView)
        const item = wrapper.findAll('.playlist-item').find((el) => el.text().includes('Mix'))
        await item!.trigger('click')
        await flushPromises()
        const rowHeight = () => wrapper.get<HTMLElement>('.track-row').element.style.height
        expect(rowHeight()).toBe('52px')
        useDensity().setDensity('compact')
        await flushPromises()
        expect(rowHeight()).toBe('38px')
    })

    it('ArtistDetail: la fila mide 64 en Cozy y 48 en Compact', async () => {
        const wrapper = await mountView(ArtistDetailView, '/artist/42')
        await wrapper.findAll('[role="tab"]')[1].trigger('click')
        await flushPromises()
        // Regla del usuario (22 dic): las pestañas viven dentro de la tarjeta de título.
        expect(wrapper.find('.page-top header [role="tablist"]').exists()).toBe(true)
        const rowHeight = () => wrapper.get<HTMLElement>('[data-testid="artist-track-row"]').element.style.height
        expect(rowHeight()).toBe('64px')
        useDensity().setDensity('compact')
        await flushPromises()
        expect(rowHeight()).toBe('48px')
    })
})

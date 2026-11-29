/**
 * LibraryViewPlaylists.spec.ts — #108: playlists y apariciones en la
 * biblioteca.
 *
 * Criterios cubiertos:
 * - el filtro «en playlist» viaja al contrato como `inPlaylists: true` y a la
 *   URL como `pl=1`;
 * - el badge de la fila muestra el número de playlists vivas;
 * - el panel lista nombres y cuentas de las playlists, con posición y fechas
 *   de la aparición de #77;
 * - añadir a playlist desde la biblioteca usa el runner de L05 (idempotente)
 *   y no el comando directo `add_to_playlist`.
 */
import { describe, it, expect, beforeAll, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryView from '@/views/LibraryView.vue'
import { mockInvoke, resetMocks } from '../setup'
import type { LibraryTrack } from '@/api/types'

function createTestTrack(overrides: Partial<LibraryTrack> = {}): LibraryTrack {
    return {
        id: 1,
        title: 'Playlist Track',
        artist_name: 'Artist',
        artist_id: null,
        album_name: 'Album',
        album_id: null,
        duration_ms: 180000,
        isrc: 'TEST108',
        services: 'Spotify',
        quality: '320kbps',
        download_status: 'not_downloaded',
        metadata_score: 80,
        lyrics_type: 'none',
        cover_art_url: null,
        track_number: null,
        disc_number: null,
        genre: null,
        bpm: null,
        musical_key: null,
        release_year: null,
        explicit: null,
        file_path: null,
        musicbrainz_id: null,
        ...overrides,
    }
}

function pageWithTrack(track: LibraryTrack, counts: Record<string, unknown> = {}) {
    return {
        tracks: [track],
        total: 1,
        offset: 0,
        limit: 100,
        has_more: false,
        counts: {
            total: 1,
            favorites: 0,
            downloaded: 0,
            inPlaylists: 1,
            albums: 0,
            artists: 0,
            duplicates: 0,
            quarantine: 0,
            byService: [],
            byAccount: [],
            ...counts,
        },
    }
}

const detailFixture = {
    track: createTestTrack({ playlist_count: 2 }),
    sources: [],
    memberships: [
        {
            accountId: 2,
            displayName: 'A2',
            serviceName: 'qobuz',
            collection: 'playlist',
            collectionId: 1,
            collectionName: 'A2 list',
            addedAt: '2026-02-01',
            position: 3,
            firstSeenAt: '2026-02-01',
            lastSeenAt: '2026-03-01',
            quarantined: false,
        },
    ],
    download: null,
    quarantine: null,
    duplicateGroup: null,
}

async function mountLibrary(query: Record<string, string> = {}) {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [{ path: '/library', name: 'Library', component: LibraryView }],
    })
    await router.push({ path: '/library', query })
    await router.isReady()
    const wrapper = mount(LibraryView, { attachTo: document.body, global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

describe('LibraryView playlists (#108)', () => {
    beforeAll(() => {
        Element.prototype.scrollIntoView = vi.fn()
    })

    beforeEach(() => {
        resetMocks()
        document.body.innerHTML = ''
    })

    it('el filtro «en playlist» viaja al servidor y a la URL', async () => {
        const queries: Record<string, unknown>[] = []
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                queries.push((args?.query ?? {}) as Record<string, unknown>)
                return pageWithTrack(createTestTrack({ playlist_count: 2 }))
            }
            if (cmd === 'get_playlists') return []
            return null
        })

        const { wrapper, router } = await mountLibrary()
        const pill = wrapper.findAll('button').find((button) => button.text() === 'In Playlist')
        expect(pill).toBeDefined()

        await pill!.trigger('click')
        await flushPromises()
        await flushPromises()

        expect(queries[queries.length - 1].inPlaylists).toBe(true)
        expect(router.currentRoute.value.query.pl).toBe('1')
        expect(pill!.text()).toContain('×')
    })

    it('muestra el número de playlists en el badge y los nombres/cuentas en el panel', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library') return pageWithTrack(createTestTrack({ playlist_count: 2 }))
            if (cmd === 'get_library_track_detail') return JSON.parse(JSON.stringify(detailFixture))
            if (cmd === 'get_playlists') return []
            return null
        })

        const { wrapper } = await mountLibrary()
        const badge = wrapper.find('[data-testid="track-in-playlist-badge"]')
        expect(badge.exists()).toBe(true)
        expect(badge.attributes('data-playlist-count')).toBe('2')
        expect(badge.text()).toContain('2')

        const open = wrapper.find('[data-testid="track-detail-open-1"]')
        await open.trigger('click')
        await flushPromises()
        await flushPromises()

        const panel = document.querySelector('[data-testid="track-detail-panel"]')
        expect(panel).not.toBeNull()
        const text = panel!.textContent ?? ''
        expect(text).toContain('A2 list')
        expect(text).toContain('A2')
        expect(text).toContain('qobuz')
        expect(text).toContain('#3')
        expect(text).toContain('first 2026-02-01')
        expect(text).toContain('last 2026-03-01')
    })

    it('añadir a playlist desde la biblioteca usa el runner idempotente de L05', async () => {
        const commands: string[] = []
        mockInvoke((cmd) => {
            commands.push(cmd)
            if (cmd === 'query_library') return pageWithTrack(createTestTrack({ playlist_count: 1 }))
            if (cmd === 'get_library_track_detail') return JSON.parse(JSON.stringify(detailFixture))
            if (cmd === 'get_playlists') return [{ id: 7, name: 'Local list', track_count: 0 }]
            if (cmd === 'run_library_action') {
                return {
                    action: 'add_to_playlist',
                    label: 'Add to playlist',
                    selectionMode: 'ids',
                    total: 1,
                    processed: 1,
                    eligible: 1,
                    succeeded: 1,
                    failed: 0,
                    skipped: 0,
                    omissions: [],
                    blocks: 1,
                    blocksFailed: 0,
                    errors: [],
                    recalculated: false,
                }
            }
            return null
        })

        const { wrapper } = await mountLibrary()
        await wrapper.find('[data-testid="track-detail-open-1"]').trigger('click')
        await flushPromises()
        await flushPromises()

        const select = wrapper.find('[data-testid="track-detail-playlist-select"]')
        await select.setValue('7')
        await wrapper.find('[data-testid="track-detail-playlist-add"]').trigger('click')
        await flushPromises()
        await flushPromises()

        expect(commands).toContain('run_library_action')
        expect(commands).not.toContain('add_to_playlist')
    })
})

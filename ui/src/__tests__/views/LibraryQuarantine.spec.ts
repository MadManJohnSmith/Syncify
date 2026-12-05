/**
 * LibraryQuarantine.spec.ts — L09 (#457/#466): cuarentena en la biblioteca.
 *
 * Contrato cubierto:
 * - chip con contador y selector de modo; el contador es el conjunto `only`
 *   con el filtro actual y coincide con el total al aplicarlo;
 * - el modo por defecto (`exclude`) no cuenta la cuarentena;
 * - bajo `include` las pistas marcadas llevan badge (también la parcial);
 * - el panel dice qué cuenta o playlist ya no devuelve la pista cuando
 *   conserva otra pertenencia viva;
 * - restaurar es por pista, pide confirmación y, al refrescar, refleja la
 *   retirada de la marca sin reimportar.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryView from '@/views/LibraryView.vue'
import { emitMockEvent, mockInvoke, resetMocks } from '../setup'
import { TauriEvents } from '@/composables/useEventBus'
import type { LibraryTrack } from '@/api/types'

function createTrack(id: number, title: string, quarantined = false): LibraryTrack {
    return {
        id,
        title,
        artist_name: 'Artist',
        artist_id: null,
        album_name: 'Album',
        album_id: null,
        duration_ms: 180000,
        isrc: `TEST${id}`,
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
        quarantined,
        quarantine_reason: quarantined ? 'favorite_removed' : null,
        quarantine_last_seen_at: quarantined ? '2026-01-05' : null,
    }
}

function counts(quarantine: number, total: number) {
    return {
        total,
        favorites: 0,
        downloaded: 0,
        inPlaylists: 0,
        albums: 0,
        artists: 0,
        duplicates: 0,
        quarantine,
        byService: [],
        byAccount: [],
    }
}

/** Fixture del panel: 3 es parcial (una viva y otra en cuarentena); 2 es
 * una pista que ya no conserva ninguna pertenencia viva. */
function detailFixture(trackId: number, restored = false) {
    const track = createTrack(trackId, `Track ${trackId}`, trackId !== 1 && !restored)
    if (trackId === 3) {
        return {
            track,
            sources: [],
            memberships: [
                {
                    accountId: 1,
                    displayName: 'A1',
                    serviceName: 'spotify',
                    collection: 'favorite',
                    collectionId: null,
                    collectionName: null,
                    addedAt: '2026-01-01',
                    quarantined: false,
                },
                {
                    accountId: 2,
                    displayName: 'A2',
                    serviceName: 'qobuz',
                    collection: 'playlist',
                    collectionId: 8,
                    collectionName: 'Road trip',
                    addedAt: '2026-01-02',
                    quarantined: true,
                },
            ],
            download: null,
            quarantine: {
                reason: 'playlist_track_removed',
                collection: 'playlist',
                collectionId: 8,
                accountId: 2,
                serviceName: 'qobuz',
                collectionName: 'Road trip',
                lastSeenAt: '2026-01-05',
            },
            duplicateGroup: null,
        }
    }
    return {
        track,
        sources: [],
        memberships: [
            {
                accountId: 2,
                displayName: 'A2',
                serviceName: 'qobuz',
                collection: 'playlist',
                collectionId: 9,
                collectionName: 'Gone list',
                addedAt: '2026-01-02',
                quarantined: !restored,
            },
        ],
        download: null,
        quarantine: restored
            ? null
            : {
                  reason: 'playlist_removed',
                  collection: 'playlist',
                  collectionId: 9,
                  accountId: 2,
                  serviceName: 'qobuz',
                  collectionName: 'Gone list',
                  lastSeenAt: '2026-01-06',
              },
        duplicateGroup: null,
    }
}

function installMocks() {
    const calls: Array<{ command: string; args?: Record<string, unknown> }> = []
    let restored = false
    /** Simula que #72 retira la marca en el siguiente barrido. */
    const markRestored = () => {
        restored = true
    }
    const modeTracks = (mode: string) => {
        const live = [createTrack(1, 'Live')]
        const partial = createTrack(3, 'Partial', !restored)
        const gone = restored ? [] : [createTrack(2, 'Gone', true)]
        const recovered = restored ? [createTrack(2, 'Gone')] : []
        const tracks =
            mode === 'only'
                ? gone
                : mode === 'include'
                  ? [...live, ...gone, ...recovered, partial]
                  : [...live, ...recovered, partial]
        return { tracks, gone }
    }
    mockInvoke((cmd, args) => {
        calls.push({ command: cmd, args })
        if (cmd === 'query_library') {
            const mode = String((args?.query as Record<string, unknown> | undefined)?.quarantine ?? 'exclude')
            const { tracks } = modeTracks(mode)
            return {
                tracks,
                total: tracks.length,
                offset: 0,
                limit: 100,
                has_more: false,
            }
        }
        if (cmd === 'query_library_counts') {
            const mode = String((args?.query as Record<string, unknown> | undefined)?.quarantine ?? 'exclude')
            const { tracks, gone } = modeTracks(mode)
            return counts(gone.length, tracks.length)
        }
        if (cmd === 'get_library_track_detail') {
            return JSON.parse(JSON.stringify(detailFixture(Number(args?.trackId), restored)))
        }
        if (cmd === 'restore_track_from_quarantine') {
            restored = true
            return { trackId: Number(args?.trackId), membershipsRestored: 1, playlistSourcesRestored: 0 }
        }
        if (cmd === 'get_playlists') return []
        return null
    })
    return { calls, markRestored }
}

async function mountLibrary() {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/library', name: 'Library', component: LibraryView },
            { path: '/metadata', name: 'Metadata', component: { template: '<div />' } },
        ],
    })
    await router.push({ path: '/library' })
    await router.isReady()
    const wrapper = mount(LibraryView, { attachTo: document.body, global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return wrapper
}

async function selectMode(wrapper: ReturnType<typeof mount>, mode: 'exclude' | 'only' | 'include') {
    await wrapper.find('[data-testid="library-quarantine-mode"]').setValue(mode)
    await flushPromises()
    await flushPromises()
}

async function openPanel(trackId: number) {
    const button = document.querySelector(`[data-testid="track-detail-open-${trackId}"]`) as HTMLButtonElement | null
    expect(button).not.toBeNull()
    button!.click()
    await flushPromises()
    await flushPromises()
}

describe('Library quarantine — chip, badge, panel y restauración (L09 #457/#466)', () => {
    beforeEach(() => {
        resetMocks()
        document.body.innerHTML = ''
    })

    afterEach(() => {
        vi.restoreAllMocks()
        vi.useRealTimers()
    })

    it('el chip cuenta el conjunto only, no cuenta por defecto y coincide al aplicarlo', async () => {
        installMocks()
        const wrapper = await mountLibrary()
        const chip = () => wrapper.find('[data-testid="library-chip-quarantine"]')

        // Por defecto `exclude`: la cuarentena no suma al total, pero el
        // contador del chip sí la cuenta (una pista sin pertenencia viva).
        expect(chip().text()).toContain('1')
        expect(wrapper.text()).toContain('2 Tracks')
        expect(chip().attributes('aria-pressed')).toBe('false')

        await selectMode(wrapper, 'only')
        expect(chip().text()).toContain('1')
        expect(wrapper.text()).toContain('1 Tracks')
        expect(chip().attributes('aria-pressed')).toBe('true')

        await selectMode(wrapper, 'include')
        expect(chip().text()).toContain('1')
        expect(wrapper.text()).toContain('3 Tracks')
    })

    it('bajo include las pistas marcadas llevan badge con motivo y última fecha', async () => {
        installMocks()
        const wrapper = await mountLibrary()

        // En el modo por defecto no se pinta badge de cuarentena.
        expect(wrapper.findAll('[data-testid="track-quarantine-badge"]')).toHaveLength(0)

        await selectMode(wrapper, 'include')
        const badges = wrapper.findAll('[data-testid="track-quarantine-badge"]')
        expect(badges).toHaveLength(2)
        expect(badges[0].text()).toBe('Quarantined')
        expect(badges[0].attributes('title')).toContain('No longer in favorites')
        expect(badges[0].attributes('title')).toContain('Last seen 2026-01-05')
    })

    it('el panel dice qué cuenta o playlist ya no devuelve una pista parcial', async () => {
        installMocks()
        const wrapper = await mountLibrary()

        await openPanel(3)

        const partial = document.querySelector('[data-testid="track-detail-quarantine-partial"]')
        expect(partial).not.toBeNull()
        expect(partial!.textContent).toContain('Still live')

        const memberships = document.querySelectorAll('[data-testid="track-detail-quarantine-membership"]')
        expect(memberships).toHaveLength(1)
        expect(memberships[0].textContent).toContain('A2')
        expect(memberships[0].textContent).toContain('playlist "Road trip"')
        expect(memberships[0].textContent).toContain('no longer returns this track')
        // La pertenencia viva no se presenta como ausente.
        expect(memberships[0].textContent).not.toContain('A1')

        expect(document.querySelector('[data-testid="track-detail-quarantine-reason"]')?.textContent)
            .toContain('No longer in the playlist')
        expect(document.querySelector('[data-testid="track-detail-restore-quarantine"]')).not.toBeNull()
        wrapper.unmount()
    })

    it('la retirada de la marca por #72 se refleja en el siguiente evento, sin reimportar', async () => {
        const { calls, markRestored } = installMocks()
        const wrapper = await mountLibrary()
        expect(wrapper.find('[data-testid="library-chip-quarantine"]').text()).toContain('1')
        expect(wrapper.text()).toContain('2 Tracks')

        // #72 retira la marca en el siguiente barrido y emite library-updated.
        markRestored()
        vi.useFakeTimers()
        emitMockEvent(TauriEvents.LIBRARY_UPDATED, { source: 'mirror' })
        await vi.advanceTimersByTimeAsync(400)
        await flushPromises()
        await flushPromises()

        // El refresco relee contador y filas: la pista recuperada vuelve y el
        // chip deja de contarla. Nada se reimporta para reflejarlo.
        expect(wrapper.find('[data-testid="library-chip-quarantine"]').text()).toContain('0')
        expect(wrapper.text()).toContain('3 Tracks')
        expect(calls.some((call) => call.command.startsWith('import_') || call.command.includes('sync'))).toBe(false)
        wrapper.unmount()
    })

    it('restaurar es por pista, pide confirmación y no toca nada si se cancela', async () => {
        const { calls } = installMocks()
        const wrapper = await mountLibrary()
        await selectMode(wrapper, 'only')
        await openPanel(2)

        const confirmSpy = vi.spyOn(window, 'confirm').mockReturnValue(false)
        ;(document.querySelector('[data-testid="track-detail-restore-quarantine"]') as HTMLButtonElement).click()
        await flushPromises()

        expect(confirmSpy).toHaveBeenCalledTimes(1)
        expect(confirmSpy.mock.calls[0][0]).toContain('Restore "Track 2" from quarantine?')
        expect(confirmSpy.mock.calls[0][0]).toContain('Gone list')
        expect(calls.some((call) => call.command === 'restore_track_from_quarantine')).toBe(false)
        wrapper.unmount()
    })

    it('al confirmar restaura solo esa pista y el refresco retira marca y contador sin reimportar', async () => {
        const { calls } = installMocks()
        const wrapper = await mountLibrary()
        await selectMode(wrapper, 'only')
        expect(wrapper.find('[data-testid="library-chip-quarantine"]').text()).toContain('1')

        await openPanel(2)
        vi.spyOn(window, 'confirm').mockReturnValue(true)
        ;(document.querySelector('[data-testid="track-detail-restore-quarantine"]') as HTMLButtonElement).click()
        await flushPromises()
        await flushPromises()
        await flushPromises()

        const restore = calls.find((call) => call.command === 'restore_track_from_quarantine')
        expect(restore?.args).toEqual({ trackId: 2, confirm: true })
        // El refresco relee la lista y el contador: la marca ya no está.
        expect(wrapper.find('[data-testid="library-chip-quarantine"]').text()).toContain('0')
        expect(wrapper.findAll('[data-testid="track-quarantine-badge"]')).toHaveLength(0)
        // Nada se reimporta para reflejar la retirada de la marca.
        expect(calls.some((call) => call.command.startsWith('import_') || call.command.includes('sync'))).toBe(false)
        wrapper.unmount()
    })
})

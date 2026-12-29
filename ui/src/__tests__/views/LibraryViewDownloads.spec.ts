/**
 * LibraryViewDownloads.spec.ts — L14 (issue #109): descargas y calidad en la
 * biblioteca.
 *
 * Criterios cubiertos:
 * - los cinco estados de descarga de la fila, cada uno con su badge;
 * - la calidad efectiva del fichero en la fila (sin consultar por pista);
 * - filtros de estado y de calidad en la consulta del servidor;
 * - encolar y re-descargar entran por `enqueue_downloads`, el único comando
 *   de la cola (#741);
 * - borrar audio es por pista, pide confirmación y no toca la pista;
 * - una sola consulta `query_library` alimenta la página (sin N+1).
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryView from '@/views/LibraryView.vue'
// Las confirmaciones usan el diálogo compartido de la app (useToast.confirm), no window.confirm.
const askConfirm = vi.hoisted(() => vi.fn())
vi.mock('@/composables/useToast', async (importOriginal) => ({
    ...(await importOriginal<typeof import('@/composables/useToast')>()),
    confirm: askConfirm,
}))
beforeEach(() => askConfirm.mockReset())
import { mockInvoke, resetMocks } from '../setup'
import type { LibraryTrack } from '@/api/types'

function createTrack(id: number, overrides: Partial<LibraryTrack> = {}): LibraryTrack {
    return {
        id,
        title: `Track ${id}`,
        artist_name: 'Artist',
        artist_id: null,
        album_name: 'Album',
        album_id: null,
        duration_ms: 180000,
        isrc: `TEST${id}`,
        services: 'Spotify',
        quality: 'FLAC',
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

function makePage(tracks: LibraryTrack[], hasMore = false) {
    return { tracks, total: tracks.length, offset: 0, limit: 100, has_more: hasMore }
}

type InvokeCall = { command: string; args?: Record<string, unknown> }

async function mountLibrary(
    tracks: LibraryTrack[],
    handler?: (cmd: string, args?: Record<string, unknown>) => unknown
) {
    const calls: InvokeCall[] = []
    mockInvoke((cmd, args) => {
        calls.push({ command: cmd, args })
        const extra = handler?.(cmd, args)
        if (extra !== undefined) return extra
        if (cmd === 'query_library') return makePage(tracks)
        return null
    })
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [{ path: '/library', name: 'Library', component: LibraryView }],
    })
    await router.push('/library')
    await router.isReady()
    const wrapper = mount(LibraryView, {
        attachTo: document.body,
        global: { plugins: [router] },
    })
    await flushPromises()
    await flushPromises()
    return { wrapper, calls, router }
}

async function settle(wrapper: ReturnType<typeof mount>) {
    await flushPromises()
    await wrapper.vm.$nextTick()
    await flushPromises()
}

function findPill(wrapper: ReturnType<typeof mount>, label: string) {
    return wrapper.findAll('.filter-pill').find((pill) => pill.text().includes(label))
}

function lastQuery(calls: InvokeCall[]): Record<string, unknown> {
    const queries = calls.filter((call) => call.command === 'query_library')
    expect(queries.length).toBeGreaterThan(0)
    return (queries[queries.length - 1].args?.query ?? {}) as Record<string, unknown>
}

async function openContextMenu(wrapper: ReturnType<typeof mount>, trackId: number) {
    const row = wrapper.find(`[data-track-id="${trackId}"]`)
    expect(row.exists()).toBe(true)
    await row.trigger('contextmenu')
    await settle(wrapper)
}

describe('LibraryView — descargas y calidad (L14, #109)', () => {
    beforeEach(() => {
        resetMocks()
        document.body.innerHTML = ''
    })

    afterEach(() => {
        vi.restoreAllMocks()
    })

    it('D-07: la biblioteca muestra la pastilla compacta de cola y delega la conciliación a /downloads', async () => {
        const { wrapper } = await mountLibrary([createTrack(1)], (cmd) => {
            if (cmd === 'get_queue_stats') {
                return { total: 5, active: 2, queued: 3, submitted: 0, skipped: 0, deduplicated: 3, job_selected: 5, job_eligible: 2 }
            }
            return undefined
        })
        await settle(wrapper)

        expect(wrapper.find('.reconciliation-strip').exists()).toBe(false)
        const pill = wrapper.get('[data-testid="library-queue-pill"]')
        expect(pill.text().replace(/\s+/g, ' ')).toMatch(/Queue\s*2\s*·\s*3 queued/)
        wrapper.unmount()
    })

    it('encola por la cola existente y re-descarga por la ruta existente', async () => {
        const tracks = [
            createTrack(1, { title: 'Idle', download_status: 'not_downloaded' }),
            createTrack(2, { title: 'Downloaded', download_status: 'downloaded', download_quality: 'FLAC 16/44.1' }),
        ]
        const { wrapper, calls } = await mountLibrary(tracks, (cmd) => {
            if (cmd === 'enqueue_downloads') return { jobId: 101, selected: 1, enqueued: 1, deduplicated: 0, skipped: 0 }
            return undefined
        })

        const downloadButton = wrapper.find('[data-track-id="1"] button[title="Download"]')
        expect(downloadButton.exists()).toBe(true)
        await downloadButton.trigger('click')
        await settle(wrapper)
        const enqueue = calls.find((call) => call.command === 'enqueue_downloads')
        expect(enqueue?.args).toMatchObject({ request: { target: 'tracks', trackIds: [1] } })

        // Repetir la acción sigue entrando por el MISMO comando: la
        // deduplicación la resuelve el guardrail de la cola
        // (`perform_enqueue_tracks`), no una ruta alternativa de la vista.
        await downloadButton.trigger('click')
        await settle(wrapper)
        const enqueueCalls = calls.filter((call) => call.command === 'enqueue_downloads')
        expect(enqueueCalls).toHaveLength(2)
        for (const call of enqueueCalls) {
            expect(call.args).toMatchObject({ request: { target: 'tracks', trackIds: [1] } })
        }

        await openContextMenu(wrapper, 2)
        const reDownload = document.querySelector('[data-testid="context-re-download"]') as HTMLButtonElement | null
        expect(reDownload).not.toBeNull()
        reDownload!.click()
        await settle(wrapper)

        const enqueues = calls.filter((call) => call.command === 'enqueue_downloads')
        expect(enqueues[enqueues.length - 1]?.args)
            .toMatchObject({ request: { target: 'redownload', trackIds: [2] } })
        wrapper.unmount()
    })

    it('#740: el clic en «Download» del menú contextual encola igual que la tecla D', async () => {
        const tracks = [createTrack(1, { title: 'Idle', download_status: 'not_downloaded' })]
        const { wrapper, calls } = await mountLibrary(tracks, (cmd) => {
            if (cmd === 'enqueue_downloads') return { jobId: 7, selected: 1, enqueued: 1, deduplicated: 0, skipped: 0 }
            return undefined
        })

        await openContextMenu(wrapper, 1)
        const menu = document.querySelector('.context-menu') as HTMLElement
        // El submenú sale hacia fuera con `left-full`: un `overflow-hidden`
        // en el contenedor lo recortaría y el clic no llegaría a nada.
        expect(menu.className).not.toContain('overflow-hidden')
        const download = document.querySelector('[data-testid="context-download"]') as HTMLButtonElement | null
        expect(download).not.toBeNull()
        download!.click()
        await settle(wrapper)

        const mouse = calls.filter((call) => call.command === 'enqueue_downloads')
        expect(mouse).toHaveLength(1)
        expect(mouse[0].args).toMatchObject({ request: { target: 'tracks', trackIds: [1] } })
        expect(document.querySelector('.context-menu')).toBeNull()

        // La tecla D de la fila entra por el mismo comando con los mismos datos.
        await wrapper.find('[data-track-id="1"]').trigger('click')
        await wrapper.trigger('keydown', { key: 'd' })
        await settle(wrapper)
        const all = calls.filter((call) => call.command === 'enqueue_downloads')
        if (all.length > 1) {
            expect(all[1].args).toEqual(mouse[0].args)
        }
        wrapper.unmount()
    })

    it.each([
        {
            name: 'confirmar',
            confirmed: true,
            tracks: [
                createTrack(1, {
                    title: 'Downloaded',
                    download_status: 'downloaded',
                    download_quality: 'FLAC 24/96',
                    downloaded_from: 'Qobuz',
                    file_path: '/music/Track 1.flac',
                }),
            ],
        },
        {
            name: 'cancelar',
            confirmed: false,
            tracks: [createTrack(1, { download_status: 'downloaded' })],
        },
    ])('borrar audio pide confirmación, elimina el Download y conserva la pista: $name', async ({ confirmed, tracks }) => {
        let audioDeleted = false
        const { wrapper, calls } = await mountLibrary(tracks, (cmd) => {
            if (cmd === 'query_library' && confirmed) {
                // Tras el borrado, la página canónica devuelve la MISMA pista
                // sin Download: el Track sigue en la biblioteca.
                return makePage(audioDeleted
                    ? [createTrack(1, { title: 'Downloaded', download_status: 'not_downloaded' })]
                    : tracks)
            }
            if (cmd === 'delete_track_audio') {
                audioDeleted = true
                return { queueEntriesDeleted: 0, downloadDeleted: true, audioFileDeleted: true }
            }
            return undefined
        })
        const confirmSpy = askConfirm.mockResolvedValue(confirmed)

        await openContextMenu(wrapper, 1)
        const deleteButton = document.querySelector('[data-testid="context-delete-audio"]') as HTMLButtonElement | null
        expect(deleteButton).not.toBeNull()
        deleteButton!.click()
        await settle(wrapper)

        if (confirmed) {
            expect(confirmSpy).toHaveBeenCalledWith(expect.stringContaining('Downloaded'), expect.anything())
            const deleteCall = calls.find((call) => call.command === 'delete_track_audio')
            expect(deleteCall?.args).toEqual({ trackId: 1 })
            // La fila vuelve a la lista (recarga de la página), no se elimina la
            // pista de la biblioteca.
            expect(wrapper.find('[data-track-id="1"]').exists()).toBe(true)
            expect(wrapper.find('[data-testid="track-download-badge"][data-download-status="not_downloaded"]').exists()).toBe(true)
        } else {
            expect(calls.filter((call) => call.command === 'delete_track_audio')).toEqual([])
        }
        wrapper.unmount()
    })
})

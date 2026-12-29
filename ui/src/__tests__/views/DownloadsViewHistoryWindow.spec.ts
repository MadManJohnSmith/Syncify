/**
 * #609: revisión de la paginación del historial introducida en #601.
 *
 * A1: el historial se lee de lo más nuevo a lo más viejo (D-02) y el cursor
 *     `beforeId` comparte esa clave (id).
 * A2: el cursor se guarda de la página realmente cargada, no del máximo id de
 *     lo que la vista tiene (una activa que termina lo adelantaría).
 * A3: una respuesta de «Show More» que llega tras Clear All no se añade.
 * A4: el progreso de una fila desconocida por debajo del watermark (o un
 *     reintento) recarga el conjunto de trabajo, no solo ids mayores.
 * A5: con búsqueda activa se pregunta al backend (D-31) para no decir que no
 *     hay nada sobre filas no cargadas.
 */
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import DownloadsView from '@/views/DownloadsView.vue'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'

vi.mock('vue-router', () => ({
    useRouter: () => ({ push: vi.fn() }),
    useRoute: () => ({ query: {} }),
}))

const confirmMock = vi.hoisted(() => vi.fn<(...args: unknown[]) => Promise<boolean>>())
vi.mock('@/composables/useToast', async (importOriginal) => {
    const actual = await importOriginal<typeof import('@/composables/useToast')>()
    return { ...actual, confirm: confirmMock, confirmDestructive: confirmMock }
})

function historyRow(id: number): Record<string, unknown> {
    return {
        id,
        track_id: 1000 + id,
        status: 'complete',
        target_title: `History ${id}`,
        target_artist: 'Artist',
        target_album: 'Album',
        service_name: 'qobuz',
        quality_preference: 'lossless',
        progress_percent: 100,
        error_message: null,
        created_at: '2026-12-01T00:00:00Z',
        completed_at: '2026-12-01T01:00:00Z',
    }
}

/** Una página como la da el backend: de `top` hacia abajo. */
function newestRows(top: number, count: number) {
    return Array.from({ length: count }, (_, i) => historyRow(top - i))
}

const stats = { total: 300, queued: 0, downloading: 0, completed: 300, failed: 0, paused: 0 }
const worker = { running: true, paused: false, active_downloads: 0, max_concurrent: 3 }

interface QueueCall {
    statusFilter: string | undefined
    limit: number | undefined
    afterId: number | undefined
    orderById: boolean | undefined
    beforeId: number | undefined
    history: { beforeId?: number; search?: string } | undefined
}

/**
 * Backend con historial paginado. `completePages` responde por llamada:
 * primera página (sin beforeId) y páginas siguientes (con beforeId).
 */
function installBackend(handlers: {
    active?: unknown[]
    queued?: unknown[]
    queuedPage?: (call: QueueCall) => unknown[] | Promise<unknown[]>
    afterIdRows?: (call: QueueCall) => unknown[] | Promise<unknown[]>
    completePage?: (call: QueueCall, index: number) => unknown[] | Promise<unknown[]>
    failedPage?: (call: QueueCall, index: number) => unknown[] | Promise<unknown[]>
    stats?: Record<string, number>
    searchRows?: unknown[]
    jobs?: unknown[]
}) {
    const calls: QueueCall[] = []
    const completePageIndex = new Map<string, number>()
    mockInvoke((command, args) => {
        const a = (args ?? {}) as Record<string, unknown>
        if (command === 'get_queue') {
            const call: QueueCall = {
                statusFilter: a.statusFilter as string | undefined,
                limit: a.limit as number | undefined,
                afterId: a.afterId as number | undefined,
                orderById: a.orderById as boolean | undefined,
                beforeId: (a.history as { beforeId?: number } | undefined)?.beforeId,
                history: a.history as QueueCall['history'],
            }
            calls.push(call)
            if (call.statusFilter === 'downloading') return handlers.active ?? []
            if (call.statusFilter === 'queued') return handlers.queuedPage ? handlers.queuedPage(call) : (handlers.queued ?? [])
            if (call.statusFilter === undefined && call.afterId !== undefined) return handlers.afterIdRows ? handlers.afterIdRows(call) : []
            if (call.history?.search) return handlers.searchRows ?? []
            if (call.statusFilter === 'retry_scheduled' || call.statusFilter === 'cancelled') return []
            const page = (call.statusFilter === 'complete' ? handlers.completePage : handlers.failedPage)
                ?? (() => [] as unknown[])
            const key = `${call.statusFilter}:${call.beforeId ?? 'first'}`
            const index = completePageIndex.get(key) ?? 0
            completePageIndex.set(key, index + 1)
            return page(call, index)
        }
        if (command === 'get_queue_stats') return handlers.stats ?? stats
        if (command === 'get_worker_status') return worker
        if (command === 'get_download_jobs') return handlers.jobs ?? []
        if (command === 'retry_download_job_failed') {
            return (handlers.jobs ?? [])[0]
        }
        if (command === 'get_accounts') return []
        return null
    })
    return calls
}

const historyBackend = () =>
    installBackend({
        completePage: (call) => (call.beforeId === undefined ? newestRows(350, 250) : []),
    })

function findShowMore(wrapper: ReturnType<typeof mount>) {
    const button = wrapper.find('[data-testid="show-more-complete"]')
    return button.exists() ? button : undefined
}

/** La lista es virtual: para ver el final hay que llevar el scroll allí. */
// Alto de fila de la vista en Cozy; el test calcula el scroll a partir de él.
const ROW_HEIGHT = DENSITY_ROW_HEIGHTS.download.cozy

async function scrollToRow(wrapper: ReturnType<typeof mount>, index: number) {
    const list = wrapper.find('[data-testid="download-list"]')
    ;(list.element as HTMLElement).scrollTop = index * ROW_HEIGHT
    await list.trigger('scroll')
}

beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    confirmMock.mockReset()
    confirmMock.mockResolvedValue(true)
})

afterEach(() => {
    vi.useRealTimers()
})

describe('DownloadsView — historial paginado (#609)', () => {
    it('A1: las lecturas del historial piden de lo más nuevo a lo más viejo', async () => {
        const calls = historyBackend()
        const wrapper = mount(DownloadsView)
        await flushPromises()

        const historyCalls = calls.filter((c) => ['complete', 'failed', 'cancelled'].includes(c.statusFilter ?? ''))
        expect(historyCalls.map((c) => c.statusFilter).sort()).toEqual(['cancelled', 'complete', 'failed'])
        expect(historyCalls.every((c) => c.history !== undefined && c.beforeId === undefined)).toBe(true)
        wrapper.unmount()
    })

    const activeRow = () => ({
        id: 50,
        track_id: 2000,
        status: 'downloading',
        target_title: 'Live Track',
        target_artist: 'Artist',
        target_album: 'Album',
        service_name: 'tidal',
        quality_preference: 'lossless',
        progress_percent: 40,
        error_message: null,
        created_at: '2026-12-02T00:00:00Z',
    })

    const cursorCases: Array<{ name: string; scenario: () => Promise<void> }> = [
        {
            name: 'una activa que termina no adelanta el cursor de «Show More»',
            scenario: async () => {
                const calls = installBackend({
                    active: [activeRow()],
                    completePage: (call) =>
                        call.beforeId === undefined
                            ? newestRows(600, 250)
                            : newestRows(call.beforeId - 1, 50),
                })
                const wrapper = mount(DownloadsView)
                await flushPromises()

                // La activa id 50 termina en vivo: entra en completadas con un id muy
                // por debajo del cursor real (351). El cursor no debe moverse.
                emitMockEvent('syncify:download_progress', {
                    queue_id: 50,
                    status: 'completed',
                    percent: 100,
                    terminal: true,
                })
                await flushPromises()

                const showMore = findShowMore(wrapper)
                expect(showMore).toBeDefined()
                await showMore!.trigger('click')
                await flushPromises()

                const pageCall = calls.find((c) => c.statusFilter === 'complete' && c.beforeId !== undefined)
                expect(pageCall?.beforeId).toBe(351)
                // La fila completada en vivo sigue en la lista…
                expect(wrapper.text()).toContain('Live Track')
                // …y la página pedida aterrizó, sin quedar nada más que pedir.
                await scrollToRow(wrapper, 251)
                expect(wrapper.text()).toContain('History 350')
                expect(findShowMore(wrapper)).toBeUndefined()
                expect(calls.filter((c) => c.beforeId !== undefined).length).toBe(1)
                wrapper.unmount()
            },
        },
        {
            name: 'una respuesta vacía del cursor real marca agotado, sin saltar filas',
            scenario: async () => {
                const calls = installBackend({
                    active: [activeRow()],
                    completePage: (call) =>
                        call.beforeId === undefined
                            ? newestRows(600, 250)
                            : call.beforeId > 101
                                ? newestRows(call.beforeId - 1, 250)
                                : [],
                    stats: { ...stats, completed: 600, total: 600 },
                })
                const wrapper = mount(DownloadsView)
                await flushPromises()

                emitMockEvent('syncify:download_progress', {
                    queue_id: 50,
                    status: 'completed',
                    percent: 100,
                    terminal: true,
                })
                await flushPromises()

                // Click 1 trae la página real (ids 101-350) y deja el cursor en 101;
                // click 2 pide la siguiente y recibe una página vacía: agotado, no error.
                const showMore = findShowMore(wrapper)
                await showMore!.trigger('click')
                await flushPromises()
                const afterFirst = calls.filter((c) => c.beforeId !== undefined).length
                expect(afterFirst).toBe(1)

                await findShowMore(wrapper)!.trigger('click')
                await flushPromises()
                const pageCalls = calls.filter((c) => c.beforeId !== undefined)
                expect(pageCalls.length).toBe(2)
                expect(pageCalls[1]?.beforeId).toBe(101)

                // La página vacía marca el historial agotado: no hay más que pedir.
                expect(findShowMore(wrapper)).toBeUndefined()
                wrapper.unmount()
            },
        },
    ]

    it.each(cursorCases)('A2: $name', async ({ scenario }) => {
        await scenario()
    })

    it('A3: una respuesta de «Show More» que llega tras Clear All no se añade', async () => {
        let cleared = false
        let releasePage2: ((rows: unknown[]) => void) | null = null
        const calls = installBackend({
            completePage: (call) => {
                if (call.beforeId === undefined) {
                    return cleared ? [] : newestRows(600, 250)
                }
                return new Promise((resolve) => {
                    releasePage2 = resolve
                })
            },
            stats: { ...stats },
        })
        const wrapper = mount(DownloadsView)
        await flushPromises()

        const showMore = findShowMore(wrapper)
        await showMore!.trigger('click')
        // La página 2 sigue en vuelo: mientras, se limpia el historial.
        await wrapper.find('[data-testid="clear-completed"]').trigger('click')
        await flushPromises()
        cleared = true

        // La búsqueda está activa cuando la respuesta aterriza: sin el guard
        // de generación, las filas obsoletas entran en lo filtrado y se pintan
        // (la porción sin filtro no llega tan lejos y el fallo sería mudo).
        const searchInput = wrapper.find('input[placeholder*="Filter queue"]')
        await searchInput.setValue('History 34')
        await flushPromises()

        releasePage2!(newestRows(350, 50))
        await flushPromises()

        expect(wrapper.text()).not.toContain('History 349')
        wrapper.unmount()
    })

    const workSetCases: Array<{ name: string; scenario: () => Promise<void> }> = [
        {
            name: 'el progreso de una fila desconocida bajo el watermark recarga el conjunto de trabajo',
            scenario: async () => {
                const workingSet: unknown[] = []
                const calls = installBackend({
                    active: workingSet,
                    completePage: (call) => (call.beforeId === undefined ? newestRows(350, 250) : []),
                })
                const wrapper = mount(DownloadsView)
                await flushPromises()

                // Un reintento reencola la fila id 5 (por debajo del watermark 350);
                // `id > ?` no la trae nunca: hace falta releer activos + en cola.
                workingSet.push({
                    id: 5,
                    track_id: 2005,
                    status: 'downloading',
                    target_title: 'Retried Track',
                    target_artist: 'Artist',
                    target_album: 'Album',
                    service_name: 'tidal',
                    quality_preference: 'lossless',
                    progress_percent: 10,
                    error_message: null,
                    created_at: '2026-12-02T00:00:00Z',
                })
                vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
                emitMockEvent('syncify:download_progress', {
                    queue_id: 5,
                    status: 'downloading',
                    percent: 10,
                    phase: 'transfer',
                })
                await vi.runAllTimersAsync()
                await flushPromises()

                expect(wrapper.find('[data-testid="active-download-5"]').exists()).toBe(true)
                const workReads = calls.filter(
                    (c) =>
                        c.beforeId === undefined &&
                        ((c.statusFilter === 'downloading' && c.limit === undefined) ||
                            (c.statusFilter === 'queued' && c.limit === 250)),
                )
                expect(workReads.length).toBeGreaterThan(2) // 2 de la carga inicial + releído
                wrapper.unmount()
                vi.useRealTimers()
            },
        },
        {
            name: 'tras reintentar un job, las filas reencoladas aparecen en Up Next',
            scenario: async () => {
                const workingSet: unknown[] = []
                const job = {
                    id: 7,
                    kind: 'album',
                    label: 'Job Seven',
                    status: 'partial',
                    allowFallback: 1,
                    requestedCount: 3,
                    estimatedCount: 3,
                    completedCount: 2,
                    failedCount: 1,
                    skippedCount: 0,
                    createdAt: '2026-12-02T00:00:00Z',
                    updatedAt: '2026-12-02T00:01:00Z',
                }
                const calls = installBackend({
                    active: workingSet,
                    completePage: (call) => (call.beforeId === undefined ? newestRows(350, 250) : []),
                    jobs: [job],
                    stats: { ...stats },
                })
                const wrapper = mount(DownloadsView)
                await flushPromises()

                const retry = wrapper.find('[data-testid="job-retry"]')
                expect(retry.exists()).toBe(true)
                workingSet.push({
                    id: 5,
                    track_id: 2005,
                    status: 'queued',
                    target_title: 'Retried Track',
                    target_artist: 'Artist',
                    target_album: 'Album',
                    service_name: 'tidal',
                    quality_preference: 'lossless',
                    progress_percent: 0,
                    error_message: null,
                    created_at: '2026-12-02T00:00:00Z',
                })

                await retry.trigger('click')
                await flushPromises()

                expect(wrapper.text()).toContain('Retried Track')
                const workReads = calls.filter(
                    (c) =>
                        c.beforeId === undefined &&
                        ((c.statusFilter === 'downloading' && c.limit === undefined) ||
                            (c.statusFilter === 'queued' && c.limit === 250)),
                )
                expect(workReads.length).toBeGreaterThan(2)
                wrapper.unmount()
            },
        },
    ]

    it.each(workSetCases)('A4: $name', async ({ scenario }) => {
        await scenario()
    })

    it('A5/D-31: una búsqueda pregunta una vez al backend, sin releer el historial', async () => {
        const calls = installBackend({
            completePage: (call) => (call.beforeId === undefined ? newestRows(600, 250) : []),
            searchRows: [historyRow(99)],
            stats: { ...stats, completed: 600, total: 600 },
        })
        const wrapper = mount(DownloadsView)
        await flushPromises()

        vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
        const searchInput = wrapper.find('input[placeholder*="Filter queue"]')
        await searchInput.setValue('History 9')
        await searchInput.setValue('History 99')
        // X-57: mientras se busca no se afirma que no haya coincidencias.
        expect(wrapper.find('[data-testid="downloads-empty-title"]').text()).toBe('Searching…')
        await vi.runAllTimersAsync()
        await flushPromises()

        expect(wrapper.text()).toContain('History 99')
        const searches = calls.filter((c) => c.history?.search !== undefined)
        expect(searches.map((c) => c.history?.search)).toEqual(['History 99'])
        expect(searches[0]?.limit).toBe(2000)
        expect(calls.filter((c) => c.beforeId !== undefined)).toHaveLength(0)
        wrapper.unmount()
    })

    it('D-02: tras borrar la búsqueda el historial sigue de lo más nuevo a lo más viejo', async () => {
        installBackend({
            completePage: (call) => (call.beforeId === undefined ? newestRows(600, 250) : []),
            searchRows: [historyRow(99)],
            stats: { ...stats, completed: 600, total: 600 },
        })
        const wrapper = mount(DownloadsView)
        await flushPromises()

        vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
        const searchInput = wrapper.find('input[placeholder*="Filter queue"]')
        await searchInput.setValue('History 99')
        await vi.runAllTimersAsync()
        await flushPromises()
        await searchInput.setValue('')
        await scrollToRow(wrapper, 249)

        const ids = wrapper.findAll('.queue-row').map((row) => Number(row.attributes('data-row-id')))
        expect(ids[ids.length - 1]).toBe(351)
        wrapper.unmount()
    })

    function queuedRow(id: number): Record<string, unknown> {
        return {
            id,
            track_id: 5000 + id,
            status: 'queued',
            target_title: `Queued ${id}`,
            target_artist: 'Artist',
            target_album: 'Album',
            service_name: 'tidal',
            quality_preference: 'lossless',
            progress_percent: 0,
            error_message: null,
            created_at: '2026-12-01T00:00:00Z',
            completed_at: null,
        }
    }

    it('acota las lecturas de queued y afterId a HISTORY_PAGE (250) y pagina queued bajo demanda', async () => {
        const allQueued = Array.from({ length: 300 }, (_, i) => queuedRow(i + 1))
        const calls = installBackend({
            queuedPage: (call) => {
                const start = call.afterId ? allQueued.findIndex((r) => Number(r.id) > call.afterId!) : 0
                if (start === -1) return []
                return allQueued.slice(start, start + (call.limit ?? 250))
            },
            afterIdRows: (call) => [queuedRow((call.afterId ?? 0) + 1)],
            stats: { total: 10_000, queued: 10_000, downloading: 0, completed: 0, failed: 0, paused: 0 },
        })
        const wrapper = mount(DownloadsView)
        await flushPromises()

        // Lectura inicial: queued acotado a 250 y conserva orden por prioridad/posición (sin orderById).
        const initialQueued = calls.find((c) => c.statusFilter === 'queued')
        expect(initialQueued?.limit).toBe(250)
        expect(initialQueued?.orderById).toBeUndefined()

        // El contador de la pestaña Queued sale de get_queue_stats (10,000), no de las 250 cargadas.
        const queuedTab = wrapper.find('[data-testid="tab-queued"]')
        expect(queuedTab.text()).toMatch(/10[,.]000/)

        // «Show more queued» aparece y pide páginas siguientes con afterId y orderById=true.
        const showMoreQueued = wrapper.find('[data-testid="show-more-queued"]')
        expect(showMoreQueued.exists()).toBe(true)
        await showMoreQueued.trigger('click')
        await flushPromises()

        const pagedQueued = calls.filter((c) => c.statusFilter === 'queued' && c.orderById === true)
        expect(pagedQueued.length).toBeGreaterThanOrEqual(1)
        expect(pagedQueued.every((c) => c.limit === 250)).toBe(true)
        expect(pagedQueued.some((c) => c.afterId === 250)).toBe(true)
        expect(wrapper.find('[data-testid="show-more-queued"]').exists()).toBe(false)

        // Un evento de progreso para un id desconocido > maxKnownQueueId dispara fetchNewRows acotado a 250 + orderById=true.
        vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
        emitMockEvent('syncify:download_progress', {
            queue_id: 9999,
            status: 'downloading',
            percent: 5,
            phase: 'transfer',
        })
        await vi.runAllTimersAsync()
        await flushPromises()

        const incremental = calls.find((c) => c.statusFilter === undefined && c.afterId !== undefined)
        expect(incremental?.limit).toBe(250)
        expect(incremental?.orderById).toBe(true)
        expect(incremental?.afterId).toBe(300)
        wrapper.unmount()
    })
})

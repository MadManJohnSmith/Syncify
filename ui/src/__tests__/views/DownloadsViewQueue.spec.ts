/**
 * DownloadsViewQueue.spec.ts — regresión de auditoría 27 y de R11.
 *
 * 27: un fallo al leer la cola se muestra como error, no como «no tienes
 *     descargas».
 * R11: la cola se guarda como datos planos con un aviso de cambio explícito, y
 *      las listas largas solo materializan la porción que se pinta.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import DownloadsView from '@/views/DownloadsView.vue';
import { mockInvoke, resetMocks, emitMockEvent } from '../setup';

vi.mock('vue-router', () => ({
    useRouter: () => ({ push: vi.fn() }),
    useRoute: () => ({ query: {} }),
}));

function queueItem(overrides: Record<string, unknown> = {}) {
    return {
        id: 1,
        track_id: 101,
        status: 'downloading',
        title: 'Track One',
        artist: 'Artist One',
        service: 'tidal',
        quality: 'FLAC',
        progress_percent: 0,
        ...overrides,
    };
}

async function mountView(invoke: (cmd: string, args?: any) => unknown) {
    mockInvoke(invoke as any);
    const wrapper = mount(DownloadsView);
    await flushPromises();
    return wrapper;
}

const baseInvoke = (items: any[]) => (cmd: string) => {
    if (cmd === 'get_queue') return items;
    if (cmd === 'get_queue_stats') return { total: items.length, queued: 0, downloading: 1, completed: 0, failed: 0, paused: 0 };
    if (cmd === 'get_worker_status') return { running: true, paused: false, active_downloads: 1, max_concurrent: 3 };
    if (cmd === 'get_download_settings') return {};
    return null;
};

describe('DownloadsView — estados de carga y error (auditoría 27)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('muestra un error reintentable cuando la cola no se puede leer', async () => {
        let fail = true;
        const wrapper = await mountView((cmd) => {
            if (fail) throw new Error('worker offline');
            return baseInvoke([queueItem()])(cmd);
        });

        const errorBox = wrapper.find('[data-testid="downloads-load-error"]');
        expect(errorBox.exists()).toBe(true);
        expect(errorBox.text()).toContain('worker offline');
        // Un fallo no puede aterrizar en el estado vacío de la cola.
        expect(wrapper.text()).not.toContain('No active downloads running');

        fail = false;
        await wrapper.find('[data-testid="downloads-load-error"] button').trigger('click');
        await flushPromises();

        expect(wrapper.find('[data-testid="downloads-load-error"]').exists()).toBe(false);
        expect(wrapper.text()).toContain('Track One');
    });
});

describe('DownloadsView — la cola no es un ref profundo (R11)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    /**
     * La cola se guarda como datos planos y el aviso de cambio llega por un
     * contador explícito. Si ese aviso se perdiera, la fila se quedaría
     * congelada: esta prueba falla si el progreso deja de pintarse.
     */
    it.each([
        {
            name: 'progreso: sigue actualizando la fila visible',
            event: {
                queue_id: 1,
                percent: 42,
                status: 'downloading',
                total_bytes: 1000,
                bytes_downloaded: 420,
            },
            verify: (wrapper: any) => {
                const item = wrapper.find('.download-item')
                expect(item.exists()).toBe(true)
                expect(item.text()).toContain('42%')
            },
        },
        {
            name: 'terminal: mueve la descarga de activas a completadas',
            event: {
                queue_id: 1,
                percent: 100,
                status: 'completed',
                total_bytes: 1000,
                bytes_downloaded: 1000,
            },
            verify: async (wrapper: any) => {
                // Deja de estar activa y aparece como hecha...
                expect(wrapper.find('.download-item').exists()).toBe(false);
                const completed = wrapper.findAll('.completed-item');
                expect(completed.length).toBe(1);
                expect(completed[0].text()).toContain('Track One');
                // ...y el filtro «Active» queda vacío.
                await wrapper.find('[data-testid="tab-active"]').trigger('click');
                expect(wrapper.text()).toContain('No active downloads running');
            },
        },
    ])('un evento de $name', async ({ event, verify }) => {
        const wrapper = await mountView(baseInvoke([queueItem()]));

        emitMockEvent('syncify:download_progress', event)
        await flushPromises()

        await verify(wrapper)
    })
});

describe('DownloadsView — historial en ventana (#601)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    function completedRows(from: number, count: number) {
        return Array.from({ length: count }, (_, i) => ({
            id: from + i,
            track_id: 1000 + from + i,
            status: 'complete',
            target_title: `History ${from + i}`,
            target_artist: 'Artist',
            target_album: 'Album',
            service_name: 'qobuz',
            progress_percent: 100,
            error_message: null,
            created_at: '2026-12-01T00:00:00Z',
            completed_at: '2026-12-01T01:00:00Z',
        }));
    }

    /** Backend que distingue los estados: activos/en cola vacíos, historial paginado. */
    function installWindowedBackend(secondPage: unknown[]) {
        const calls: Array<Record<string, unknown>> = [];
        mockInvoke((cmd, args) => {
            const a = (args ?? {}) as Record<string, unknown>;
            if (cmd === 'get_queue') {
                calls.push(a);
                const status = a.statusFilter as string;
                if (status === 'downloading' || status === 'queued') return [];
                if ((a.history as { beforeId?: number } | undefined)?.beforeId) return secondPage;
                const limit = (a.limit as number) ?? 0;
                if (status === 'failed') return completedRows(1, Math.min(limit, 0));
                return completedRows(101, Math.min(limit, 250));
            }
            if (cmd === 'get_queue_stats') return { total: 300, queued: 0, downloading: 0, completed: 300, failed: 0, paused: 0 };
            if (cmd === 'get_worker_status') return { running: true, paused: false, active_downloads: 0, max_concurrent: 3 };
            if (cmd === 'list_download_jobs') return [];
            return null;
        });
        return calls;
    }

    it('lee la cola por estados: activos/en cola completos e historial acotado', async () => {
        const calls = installWindowedBackend([]);
        const wrapper = mount(DownloadsView);
        await flushPromises();

        const reads = calls.filter((a) => a.statusFilter !== undefined);
        expect(reads.map((a) => a.statusFilter)).toEqual(['downloading', 'queued', 'retry_scheduled', 'failed', 'complete', 'cancelled']);
        // Activos y reintentos programados van completos; cola e historial, en ventana.
        expect(reads[0]?.limit).toBeUndefined();
        expect(reads[1]?.limit).toBe(250);
        expect(reads[2]?.limit).toBeUndefined();
        expect(reads.slice(3).map((a) => a.limit)).toEqual([250, 250, 250]);
        // El contador visible de Completed es el real (stats), no lo cargado.
        expect(wrapper.text()).toContain('300');
        wrapper.unmount();
    });

    it('Show More pide la página siguiente del historial con beforeId', async () => {
        const secondPage = completedRows(51, 50);
        const calls = installWindowedBackend(secondPage);
        const wrapper = mount(DownloadsView);
        await flushPromises();

        // Ventana inicial: 250 cargadas, 50 pintadas. Un clic revela otras 50
        // y, como quedan más en el backend (300 > 250), trae la página 2.
        const showMore = wrapper.find('[data-testid="show-more-complete"]');
        expect(showMore.text()).toContain('50 remaining');
        // Virtualizada: 250 cargadas, solo una ventana en el DOM.
        expect(wrapper.findAll('.completed-item').length).toBeLessThan(60);
        await showMore.trigger('click');
        await flushPromises();

        const pageCall = calls.find(
            (a) => a.statusFilter === 'complete' && (a.history as { beforeId?: number }).beforeId,
        );
        expect((pageCall?.history as { beforeId?: number }).beforeId).toBe(101);
        expect(pageCall?.limit).toBe(250);
        // Con la segunda página ya agotada no queda nada que pedir.
        expect(wrapper.find('[data-testid="show-more-complete"]').exists()).toBe(false);
        wrapper.unmount();
    });
});

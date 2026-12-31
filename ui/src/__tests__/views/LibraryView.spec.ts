/**
 * LibraryView.spec.ts
 * Component tests for LibraryView.vue
 */
import { describe, it, expect, vi, beforeAll, beforeEach, afterEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import { createRouter, createMemoryHistory } from 'vue-router';
import LibraryView from '@/views/LibraryView.vue';
import { usePlayer } from '@/composables/usePlayer';
import {
    resetSingleKeyShortcutsForTests,
    setSingleKeyShortcutsEnabled,
} from '@/composables/useKeyboardShortcuts';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';
import { clampContextMenuPosition } from '@/composables/useContextMenuPosition';
import { mockInvoke, resetMocks } from '../setup';
import type { LibraryTrack } from '@/api/types';

// Create test track factory
function createTestTrack(overrides: Partial<LibraryTrack> = {}): LibraryTrack {
    return {
        id: Math.floor(Math.random() * 10000),
        title: 'Test Track',
        artist_name: 'Test Artist',
        artist_id: null,
        album_name: 'Test Album',
        album_id: null,
        duration_ms: 180000,
        isrc: `TEST${Date.now()}`,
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
        ...overrides
    };
}

describe('LibraryView', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('omits the unavailable complete-library button and never triggers bulk playlist batches on mount', async () => {
        const ids = Array.from({ length: 30_000 }, (_, index) => index % 15_000);
        expect(new Set(ids).size).toBe(15_000);
        const commands: string[] = [];
        mockInvoke((cmd) => {
            commands.push(cmd);
            if (cmd === 'query_library') return { tracks: [createTestTrack({ id: ids[0] })], total: ids.length, offset: 0, limit: 50, has_more: true };
            return null;
        });
        const wrapper = mount(LibraryView);
        await flushPromises();
        expect(wrapper.find('button[aria-label="Download complete library including playlists unavailable"]').exists()).toBe(false);
        wrapper.unmount();
        expect(commands.filter(cmd => /enqueue|download|playlist_tracks/.test(cmd))).toEqual([]);
    });

    const qualityCases: Array<{
        name: string;
        track: ReturnType<typeof createTestTrack>;
        preferences: unknown;
        verify: (args: any) => void;
    }> = [
        {
            name: 'without preferences asks for hires and forbids fallback',
            track: createTestTrack({ id: 101, title: 'Audited Track', artist_name: 'Audited Artist', album_name: 'Audited Album' }),
            preferences: null,
            verify: (args) => {
                // TIDAL-QUAL: the library no longer hardcodes 'hires' + allowFallback
                // when settings can't be read (the mock returns null for
                // get_effective_download_preferences here). It asks for the top tier
                // and stops allowing a silent downgrade, so a Tidal answer of AAC
                // fails loudly instead of being written as m4a.
                expect(args).toEqual({
                    target: 'tracks',
                    trackIds: [101],
                    qualityPreference: 'hires',
                    allowFallback: false,
                });
            },
        },
        {
            name: 'honours the configured lossless ceiling and downgrade policy',
            track: createTestTrack({ id: 201, title: 'Ceiled Track', artist_name: 'Artist' }),
            preferences: {
                maxQuality: 'lossless',
                strictQuality: true,
                fallbackAction: 'skip',
                allowDowngrade: false,
                preferredFormat: 'flac',
                serviceQualities: [],
            },
            verify: (args) => {
                // The ceiling chosen in Settings wins over the view's "ask for max".
                expect(args.qualityPreference).toBe('lossless');
                expect(args.allowFallback).toBe(false);
            },
        },
    ];

    it.each(qualityCases)('handles single track download action and sends exact IPC payload: $name', async ({ track, preferences, verify }) => {
        const invokeCalls: { cmd: string; args: any }[] = [];

        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: [track], total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'get_effective_download_preferences') return preferences;
            if (cmd === 'enqueue_downloads') return { jobId: 1, selected: 1, enqueued: 1, deduplicated: 0, skipped: 0 };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Find download button on track row
        const downloadBtn = wrapper.find('button[title="Download"]');
        expect(downloadBtn.exists()).toBe(true);
        await downloadBtn.trigger('click');
        await flushPromises();

        const addCall = invokeCalls.find(c => c.cmd === 'enqueue_downloads');
        expect(addCall).toBeDefined();
        expect(addCall?.args.request.target).toBe('tracks');
        verify(addCall?.args.request);
        wrapper.unmount();
    });
});

describe('LibraryView context menu playback & shortcuts (FE-9)', () => {
    beforeAll(() => {
        // jsdom does not implement media playback; stub the prototype like
        // usePlayer.spec.ts so the player composable can run.
        Object.defineProperty(window.HTMLMediaElement.prototype, 'play', {
            configurable: true,
            value: vi.fn(() => Promise.resolve()),
        });
        Object.defineProperty(window.HTMLMediaElement.prototype, 'pause', {
            configurable: true,
            value: vi.fn(),
        });
        Object.defineProperty(window.HTMLMediaElement.prototype, 'load', {
            configurable: true,
            value: vi.fn(),
        });
    });

    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        usePlayer().stop();
    });

    async function mountWithTrack(overrides: Partial<LibraryTrack> = {}) {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = [
            createTestTrack({ id: 301, title: 'Playable Track', download_status: 'downloaded', quality: 'FLAC', ...overrides }),
        ];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'player_load_track') return { seq: 1, duration_sec: 180, stream: null };
            if (cmd === 'enqueue_downloads') return { jobId: 1, selected: 1, enqueued: 1, deduplicated: 0, skipped: 0 };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const row = wrapper.find('.track-row');
        await row.trigger('contextmenu', { clientX: 100, clientY: 100 });

        const menu = document.querySelector('.context-menu') as HTMLElement;
        expect(menu).not.toBeNull();

        return { invokeCalls, menu };
    }

    function menuButton(menu: HTMLElement, label: string): HTMLButtonElement {
        const btn = [...menu.querySelectorAll('button')].find(b => b.textContent?.includes(label));
        expect(btn, `context menu button "${label}"`).toBeDefined();
        return btn as HTMLButtonElement;
    }

    it('grid tile play button starts playback of the album instead of navigating', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = [
            createTestTrack({ id: 401, title: 'Album Opener', album_name: 'Nightcall', album_id: 77, download_status: 'downloaded', quality: 'FLAC' }),
        ];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'player_load_track') return { seq: 1, duration_sec: 180, stream: null };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const gridBtn = wrapper.findAll('.view-toggle button')[1];
        expect(gridBtn).toBeDefined();
        await gridBtn.trigger('click');
        await flushPromises();

        const playBtn = wrapper.findAll('.tile-overlay button').find(b => b.text().includes('play_arrow'));
        expect(playBtn).toBeDefined();

        await playBtn!.trigger('click');
        await flushPromises();

        const call = invokeCalls.find(c => c.cmd === 'player_load_track');
        expect(call).toBeDefined();
        expect(call?.args).toEqual({ trackId: 401, autoplay: true, volume: 1 });
    });

    it('context menu "Play now" starts real playback of the track', async () => {
        const { invokeCalls, menu } = await mountWithTrack();

        menuButton(menu, 'Play now').dispatchEvent(new MouseEvent('click', { bubbles: true }));
        await flushPromises();

        const call = invokeCalls.find(c => c.cmd === 'player_load_track');
        expect(call).toBeDefined();
        expect(call?.args).toEqual({ trackId: 301, autoplay: true, volume: 1 });
    });
});

// L01: el filtro de calidad vive en el servidor. El mock simula la consulta:
// responde según `query.qualityBuckets` para verificar que el deep-link
// llega a la consulta y no a un filtro de renderer.
const QUALITY_LABELS: Record<string, string> = {
    hi_res: 'Hi-Res (24-bit+)',
    cd_quality: 'CD Quality',
    lossy: 'Lossy',
};
function mockQueryLibraryServer(all: LibraryTrack[]) {
    return (cmd: string, args?: Record<string, unknown>) => {
        if (cmd !== 'query_library') return null;
        const q = (args?.query ?? {}) as { offset?: number; qualityBuckets?: string[] };
        let tracks = all;
        if (q.qualityBuckets?.length) {
            tracks = tracks.filter((t) =>
                q.qualityBuckets!.some((b) => t.quality_bucket === QUALITY_LABELS[b])
            );
        }
        return { tracks, total: tracks.length, offset: q.offset ?? 0, limit: 100, has_more: false };
    };
}

describe('LibraryView quality deep-link (FE-10)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('re-applies the deep-link when the query changes on the same route', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Hi-Res Song', download_status: 'downloaded', quality: 'FLAC', quality_bucket: 'Hi-Res (24-bit+)' }),
            createTestTrack({ id: 2, title: 'Lossy Song', download_status: 'downloaded', quality: 'MP3', quality_bucket: 'Lossy' }),
        ];
        mockInvoke(mockQueryLibraryServer(mockTracks));

        const router = createRouter({
            history: createMemoryHistory(),
            routes: [{ path: '/library', component: LibraryView }],
        });
        await router.push('/library?filter=quality&quality=Hi-Res%20(24-bit%2B)');
        await router.isReady();

        const wrapper = mount(LibraryView, { global: { plugins: [router] } });
        await flushPromises();
        expect(wrapper.text()).not.toContain('Lossy Song');

        // Same route, different bucket: without a query watcher the mount-time
        // filter would stick.
        await router.push('/library?filter=quality&quality=Lossy');
        await flushPromises();

        expect(wrapper.text()).toContain('Lossy Song');
        expect(wrapper.text()).not.toContain('Hi-Res Song');
    });
});

describe('LibraryView performance and UI improvements (PR-01, PR-02, L-11, L-12)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('FE-PERF-02: appends a page and preserves stable title order across pagination', async () => {
        const pages = [
            [createTestTrack({ id: 1, title: 'Zulu' }), createTestTrack({ id: 2, title: 'Alpha' })],
            [createTestTrack({ id: 3, title: 'Alpha' }), createTestTrack({ id: 4, title: 'Bravo' })],
        ];
        const calls: number[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                const q = (args?.query ?? {}) as { offset?: number; sort?: string; direction?: string };
                const offset = Number(q.offset ?? 0);
                calls.push(offset);
                // L01: el orden lo calcula el servidor; con title/asc la página
                // 0 ya viene reordenada y la 1 continúa ese orden global.
                const page = offset !== 0
                    ? pages[1]
                    : (q.sort === 'title' && q.direction === 'asc')
                    ? [pages[0][1], pages[0][0]]
                    : pages[0];
                return { tracks: page, total: 4, offset, limit: 100, has_more: offset === 0 };
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        // Change the key before appending to exercise merging, including equal-key stability.
        const vm = wrapper.vm as any;
        vm.sortBy = 'title';
        vm.sortDirection = 'asc';
        await flushPromises();
        expect(wrapper.findAll('.track-row').map(row => Number(row.attributes('data-track-id')))).toEqual([2, 1]);

        const scroller = wrapper.find('.custom-scrollbar[style*="contain: strict"]');
        const el = scroller.element as HTMLElement;
        Object.defineProperty(el, 'scrollHeight', { value: 1000, configurable: true });
        Object.defineProperty(el, 'clientHeight', { value: 600, configurable: true });
        Object.defineProperty(el, 'scrollTop', { value: 500, writable: true, configurable: true });
        await scroller.trigger('scroll');
        await flushPromises();

        // L13 (#110): las dos cargas iniciales (setup + onMounted) de la
        // MISMA clave comparten una sola petición deduplicada; el cambio de
        // orden pide su página 0 y el append va a offset 2.
        expect(calls).toEqual([0, 0, 2]);
        // L01: el orden lo fija el servidor — concatenar páginas conserva el
        // orden devuelto y no duplica ni pierde filas con datos estáticos.
        expect(wrapper.findAll('.track-row').map(row => Number(row.attributes('data-track-id')))).toEqual([2, 1, 3, 4]);
        wrapper.unmount();
    });

    it('PR-01: handleScroll updates virtual position and throttles loadMore calls', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = Array.from({ length: 20 }, (_, i) =>
            createTestTrack({ id: i + 1, title: `Track ${i + 1}` })
        );

        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 100, offset: 0, limit: 100, has_more: true };
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        const scroller = wrapper.find('.custom-scrollbar[style*="contain: strict"]');
        expect(scroller.exists()).toBe(true);

        // Simulate scroll event with low scrollBottom (< 300)
        const el = scroller.element as HTMLElement;
        Object.defineProperty(el, 'scrollHeight', { value: 2000, configurable: true });
        Object.defineProperty(el, 'clientHeight', { value: 600, configurable: true });
        Object.defineProperty(el, 'scrollTop', { value: 1350, writable: true, configurable: true });

        // Use a fixed clock for the burst: on a loaded CI runner, ten synchronous
        // events can span >120ms of real time and legitimately trigger another
        // throttle window. We want to check one window, not CPU speed.
        const clock = vi.spyOn(Date, 'now').mockReturnValue(1_000_000);
        try {
            for (let i = 0; i < 10; i++) {
                scroller.trigger('scroll');
            }
            await flushPromises();

            const getLibraryCalls = invokeCalls.filter(c => c.cmd === 'query_library');
            // mount (first), plus at most one leading and one trailing load.
            expect(getLibraryCalls.length).toBeLessThanOrEqual(3);
        } finally {
            clock.mockRestore();
            wrapper.unmount();
        }
    });

    it('Q-04: batch action reports in-flight state and recovers', async () => {
        const mockTracks = [
            createTestTrack({ id: 1, title: 'Track One' }),
        ];
        let resolveRun: ((v: unknown) => void) | null = null;
        let previewCalls = 0;
        let runCalls = 0;

        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 100, has_more: false };
            if (cmd === 'preview_library_action') {
                previewCalls += 1;
                return {
                    action: 'queue_download',
                    label: 'Add to download queue',
                    selectionMode: 'filter',
                    total: 1,
                    eligible: 1,
                    omitted: 0,
                    omissions: [],
                };
            }
            // #741: la descarga por lotes entra por el comando único de la cola.
            if (cmd === 'enqueue_downloads') {
                runCalls += 1;
                return new Promise((res) => { resolveRun = res; });
            }
            return null;
        });

        const wrapper = mount(LibraryView, { global: { stubs: { teleport: true } } });
        await flushPromises();
        await wrapper.findAll('input[type="checkbox"]')[0].setValue(true);
        await flushPromises();

        const downloadButton = wrapper.findAll('.batch-bar button').find(b => b.text().includes('Download'))!;
        expect(downloadButton.exists()).toBe(true);
        expect(downloadButton.text()).not.toContain('Working');
        expect((downloadButton.element as HTMLButtonElement).disabled).toBe(false);

        // L05 (#102): el click previsualiza; ejecutar exige confirmar el
        // recuento exacto en el diálogo.
        await downloadButton.trigger('click');
        await flushPromises();
        expect(previewCalls).toBe(1);
        expect(runCalls).toBe(0);
        expect(wrapper.find('[data-testid="library-bulk-confirm"]').text()).toContain('1 of 1 selected tracks');

        const runButton = wrapper.findAll('[data-testid="library-bulk-confirm"] button').find(b => b.text().includes('Run on 1'))!;
        expect(runButton.exists()).toBe(true);
        await runButton.trigger('click');
        await flushPromises();
        expect(runCalls).toBe(1);

        const busy = wrapper.findAll('[data-testid="library-bulk-confirm"] button').find(b => b.text().includes('Running…'))!;
        expect(busy.exists()).toBe(true);
        expect((busy.element as HTMLButtonElement).disabled).toBe(true);
        const barBusy = wrapper.findAll('.batch-bar button').find(b => b.text().includes('Working…'))!;
        expect((barBusy.element as HTMLButtonElement).disabled).toBe(true);
        await busy.trigger('click');
        await flushPromises();
        expect(runCalls).toBe(1);

        // Resolve: the selection is cleared, so the bar goes away entirely and
        // the pending state cannot linger.
        resolveRun!({
            action: 'queue_download',
            label: 'Add to download queue',
            selectionMode: 'filter',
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
        });
        await flushPromises();
        expect(wrapper.findAll('.batch-bar button').some(b => b.text().includes('Working'))).toBe(false);
        expect(wrapper.find('.batch-bar').exists()).toBe(false);
        wrapper.unmount();
    });

    it('#767: la flecha del botón de descarga pide otra calidad para el lote', async () => {
        const previews: any[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library') return { tracks: [createTestTrack({ id: 1 })], total: 1, offset: 0, limit: 100, has_more: false };
            if (cmd === 'preview_library_action') {
                previews.push(args);
                return { action: 'queue_download', label: 'Add to download queue', selectionMode: 'ids', total: 1, eligible: 1, omitted: 0, omissions: [] };
            }
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        await wrapper.findAll('input[type="checkbox"]')[0].setValue(true);
        await flushPromises();

        await wrapper.find('[data-testid="library-bulk-download-quality"]').trigger('click');
        await flushPromises();
        await wrapper.find('[data-testid="quality-option-lossless"]').trigger('click');
        await flushPromises();

        expect(previews[0]?.action).toMatchObject({ action: 'queue_download', qualityPreference: 'lossless' });
        wrapper.unmount();
    });

    // L02 (#99): la búsqueda alimenta query_library.text en servidor; el
    // ritmo en la vista es 250 ms desde la ÚLTIMA tecla y el token de
    // secuencia descarta la respuesta vieja.
    const SEARCH_INPUT = 'input[placeholder^="Filter by title"]';
    const emptyPage = (title: string, id: number) => ({
        tracks: [createTestTrack({ id, title })],
        total: 1,
        offset: 0,
        limit: 100,
        has_more: false,
    });

    it('L02: descarta la respuesta vieja con el token de secuencia', async () => {
        let call = 0;
        let releaseFirst: (page: unknown) => void = () => {};
        const firstPending = new Promise(resolve => { releaseFirst = resolve; });
        mockInvoke((cmd) => {
            if (cmd !== 'query_library') return null;
            call++;
            if (call === 1) return firstPending; // carga inicial: lenta
            return emptyPage('Respuesta Rapida', 2);
        });

        const wrapper = mount(LibraryView);
        await flushPromises(); // la carga inicial sigue en vuelo

        const input = wrapper.find(SEARCH_INPUT);
        vi.useFakeTimers();
        try {
            await input.setValue('midnight');
            await vi.advanceTimersByTimeAsync(250);
        } finally {
            vi.useRealTimers();
        }
        await flushPromises();
        expect(wrapper.text()).toContain('Respuesta Rapida');

        // La respuesta vieja llega DESPUÉS que la vigente: no pisa la lista.
        releaseFirst(emptyPage('Respuesta Lenta', 1));
        await flushPromises();
        expect(wrapper.text()).toContain('Respuesta Rapida');
        expect(wrapper.text()).not.toContain('Respuesta Lenta');
    });

    it('L06 (#465): la selección elige solo los campos a editar y previsualiza el lote', async () => {
        const previewCalls: Array<{ selection: unknown; action: unknown }> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                return {
                    tracks: [createTestTrack({ id: 1, title: 'One' }), createTestTrack({ id: 2, title: 'Two' })],
                    total: 2,
                    offset: 0,
                    limit: 100,
                    has_more: false,
                };
            }
            if (cmd === 'preview_library_action') {
                previewCalls.push(args as { selection: unknown; action: unknown });
                return {
                    action: 'edit_metadata',
                    label: 'Edit metadata',
                    selectionMode: 'ids',
                    total: 1,
                    eligible: 1,
                    omitted: 0,
                    omissions: [],
                };
            }
            return null;
        });

        const wrapper = mount(LibraryView, { global: { stubs: { teleport: true } } });
        await flushPromises();
        // Índice 0 es «todo el filtro»; la fila 1 es una selección por ids.
        await wrapper.findAll('input[type="checkbox"]')[1].trigger('click');
        await flushPromises();
        expect(wrapper.get('.batch-bar').text()).toContain('Edit metadata');

        await wrapper.get('[data-testid="library-batch-edit-metadata"]').trigger('click');
        await flushPromises();
        expect(wrapper.find('[data-testid="library-metadata-edit-dialog"]').exists()).toBe(true);
        // ISRC/MusicBrainz/ids no se ofrecen: el servidor los bloquea y la
        // vista lo explica, pero no los convierte en campos editables.
        expect(wrapper.find('[data-testid="metadata-edit-row-isrc"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="metadata-edit-row-musicbrainzId"]').exists()).toBe(false);

        // Sin campos marcados no se puede previsualizar.
        const previewButton = wrapper.get('[data-testid="metadata-edit-preview"]');
        expect((previewButton.element as HTMLButtonElement).disabled).toBe(true);

        await wrapper.get('[data-testid="metadata-edit-toggle-title"]').setValue(true);
        await wrapper.get('[data-testid="metadata-edit-value-title"]').setValue('New title');

        // Un campo marcado pero vacío se valida en la vista, sin llamar al servidor.
        await wrapper.get('[data-testid="metadata-edit-toggle-genre"]').setValue(true);
        await previewButton.trigger('click');
        await flushPromises();
        expect(wrapper.get('[data-testid="metadata-edit-error"]').text()).toContain('Enter a value for Genre.');
        expect(previewCalls).toHaveLength(0);

        await wrapper.get('[data-testid="metadata-edit-toggle-genre"]').setValue(false);
        await wrapper.get('[data-testid="metadata-edit-preview"]').trigger('click');
        await flushPromises();

        expect(previewCalls).toHaveLength(1);
        expect(previewCalls[0]).toMatchObject({
            selection: { mode: 'ids', ids: [1] },
            action: { action: 'edit_metadata', fields: { title: 'New title' } },
        });
        expect(wrapper.get('[data-testid="metadata-edit-preview-count"]').text()).toContain('1 of 1');
        wrapper.unmount();
    });
});

describe('LibraryView selección (#746, #747)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    async function mountWithRows() {
        const tracks = [1, 2, 3, 4].map(id => createTestTrack({ id, title: `Track ${id}` }));
        mockInvoke((cmd) => {
            if (cmd === 'query_library') return { tracks, total: 4, offset: 0, limit: 100, has_more: false };
            return null;
        });
        const wrapper = mount(LibraryView);
        await flushPromises();
        return wrapper;
    }

    const checked = (wrapper: ReturnType<typeof mount>) =>
        wrapper.findAll('.track-row input[type="checkbox"]').map(box => (box.element as HTMLInputElement).checked);

    it('Shift+clic marca el rango y Ctrl+clic alterna una sola', async () => {
        const wrapper = await mountWithRows();
        const rows = wrapper.findAll('.track-row');

        await rows[0].trigger('click');
        await rows[2].trigger('click', { shiftKey: true });
        expect(checked(wrapper)).toEqual([true, true, true, false]);

        await rows[1].trigger('click', { ctrlKey: true });
        expect(checked(wrapper)).toEqual([true, false, true, false]);

        await rows[3].find('input[type="checkbox"]').trigger('click', { shiftKey: true });
        expect(checked(wrapper)).toEqual([true, true, true, true]);
    });

    it('seleccionar no añade nada a la barra de filtros', async () => {
        const wrapper = await mountWithRows();
        const buttons = () => wrapper.findAll('.library-toolbar button').map(b => b.text());
        const before = buttons();

        await wrapper.findAll('.track-row')[0].trigger('click');

        expect(wrapper.find('.batch-bar').exists()).toBe(true);
        expect(buttons()).toEqual(before);
        expect(wrapper.find('[data-testid="library-batch-unfavorite"]').exists()).toBe(true);
    });
});

// #825: la selección se guarda por id de pista y sobrevive a un refresco por
// notificación (descarga terminada, sincronización); las pistas que ya no
// existen salen de ella y el ancla de Shift se conserva si su pista sigue ahí.
describe('LibraryView: la selección sobrevive al refresco de la lista (#825)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    });
    afterEach(() => {
        vi.useRealTimers();
    });

    async function mountWith(initialIds: number[]) {
        let ids = initialIds;
        mockInvoke((cmd) => {
            if (cmd === 'query_library') {
                const tracks = ids.map(id => createTestTrack({ id, title: `Track ${id}` }));
                return { tracks, total: tracks.length, offset: 0, limit: 100, has_more: false };
            }
            return null;
        });
        const wrapper = mount(LibraryView);
        await flushPromises();
        return {
            wrapper,
            setLibrary: (next: number[]) => {
                ids = next;
            },
        };
    }

    const checkedIds = (wrapper: ReturnType<typeof mount>) =>
        wrapper
            .findAll('.track-row')
            .filter(row => (row.find('input[type="checkbox"]').element as HTMLInputElement).checked)
            .map(row => row.text().match(/Track (\d+)/)?.[1]);

    async function refreshByNotification() {
        invalidateLibraryPages('download');
        await vi.advanceTimersByTimeAsync(400);
        await flushPromises();
    }

    it('una descarga terminada refresca la lista y la selección sigue marcada', async () => {
        const { wrapper } = await mountWith([1, 2, 3, 4]);
        const rows = wrapper.findAll('.track-row');
        await rows[1].trigger('click');
        await rows[2].trigger('click', { ctrlKey: true });
        expect(checkedIds(wrapper)).toEqual(['2', '3']);

        await refreshByNotification();

        expect(checkedIds(wrapper)).toEqual(['2', '3']);
        wrapper.unmount();
    });

    it('las pistas que desaparecen salen de la selección y el resto se conserva', async () => {
        const { wrapper, setLibrary } = await mountWith([1, 2, 3, 4]);
        const rows = wrapper.findAll('.track-row');
        await rows[0].trigger('click');
        await rows[1].trigger('click', { ctrlKey: true });
        await rows[2].trigger('click', { ctrlKey: true });

        setLibrary([2, 3, 4, 5]); // la 1 desaparece, entra la 5

        await refreshByNotification();

        expect(checkedIds(wrapper)).toEqual(['2', '3']);
        expect(wrapper.text()).toContain('2 tracks selected');
        wrapper.unmount();
    });

    it('el ancla de Shift sobrevive al refresco si su pista sigue visible', async () => {
        const { wrapper } = await mountWith([1, 2, 3, 4]);
        await wrapper.findAll('.track-row')[1].trigger('click'); // ancla = pista 2

        await refreshByNotification();

        await wrapper.findAll('.track-row')[3].trigger('click', { shiftKey: true });
        expect(checkedIds(wrapper)).toEqual(['2', '3', '4']);
        wrapper.unmount();
    });
});

describe('clampContextMenuPosition', () => {
    it('clamps near the bottom-right edge and flips submenus inward', () => {
        const pos = clampContextMenuPosition({
            anchorX: 1180,
            anchorY: 790,
            menuWidth: 224,
            menuHeight: 360,
            viewportWidth: 1200,
            viewportHeight: 800,
            padding: 8,
        });
        expect(pos.x).toBeGreaterThanOrEqual(8);
        expect(pos.y).toBeGreaterThanOrEqual(8);
        expect(pos.x + 224).toBeLessThanOrEqual(1192);
        expect(pos.y + 360).toBeLessThanOrEqual(792);
        expect(pos.openSubmenuLeft).toBe(true);
        expect(pos.openSubmenuUp).toBe(true);
    });

    it('clamps near the top-left edge and opens submenus outward', () => {
        const pos = clampContextMenuPosition({
            anchorX: 2,
            anchorY: 3,
            menuWidth: 224,
            menuHeight: 360,
            viewportWidth: 1200,
            viewportHeight: 800,
            padding: 8,
        });
        expect(pos.x).toBe(8);
        expect(pos.y).toBe(8);
        expect(pos.openSubmenuLeft).toBe(false);
        expect(pos.openSubmenuUp).toBe(false);
    });
});

describe('LibraryView — WCAG 2.2 SC 2.1.4 single-key shortcut guards', () => {
    afterEach(() => {
        resetSingleKeyShortcutsForTests();
        resetMocks();
    });

    it('blocks D, Q, N, F, and V when single-key shortcuts are disabled or focus is on an interactive control, while keeping Escape active', async () => {
        const track = createTestTrack({ id: 501, title: 'Guarded Track', artist_name: 'Artist' });
        const invokeCalls: string[] = [];
        mockInvoke((cmd) => {
            invokeCalls.push(cmd);
            if (cmd === 'query_library') {
                return { tracks: [track], total: 1, offset: 0, limit: 50, has_more: false };
            }
            if (cmd === 'get_library_query_counts') {
                return { total: 1, downloaded: 0, not_downloaded: 1, failed: 0, favorites: 0, duplicates: 0, quarantine: 0 };
            }
            return null;
        });

        const router = createRouter({
            history: createMemoryHistory(),
            routes: [{ path: '/library', component: LibraryView }],
        });
        await router.push('/library');
        await router.isReady();

        const wrapper = mount(LibraryView, {
            attachTo: document.body,
            global: { plugins: [router] },
        });
        await flushPromises();

        // Select the track so D, Q, N, F would act on it if not guarded
        const row = wrapper.find('.track-row');
        expect(row.exists()).toBe(true);
        await row.trigger('click');
        await flushPromises();

        invokeCalls.length = 0;

        // 1. With toggle ON, focus on an interactive control blocks D, Q, N, F, V
        const button = document.createElement('button');
        document.body.appendChild(button);
        for (const key of ['d', 'q', 'n', 'f', 'v']) {
            button.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
        }
        await flushPromises();

        expect(invokeCalls.filter(c => /enqueue|favorite|queue_add/i.test(c))).toEqual([]);
        expect(wrapper.find('.track-row').exists()).toBe(true);

        // 2. With toggle OFF, non-interactive target still blocks D, Q, N, F, V
        setSingleKeyShortcutsEnabled(false);
        for (const key of ['d', 'q', 'n', 'f', 'v']) {
            document.body.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }));
        }
        await flushPromises();

        expect(invokeCalls.filter(c => /enqueue|favorite|queue_add/i.test(c))).toEqual([]);
        expect(wrapper.find('.track-row').exists()).toBe(true);

        // Escape still clears selection when single-key shortcuts are disabled
        document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
        await flushPromises();
        expect(wrapper.findAll('input[type="checkbox"]:checked').length).toBe(0);

        // 3. Re-enabling single-key shortcuts allows V on non-interactive target to toggle list -> grid
        setSingleKeyShortcutsEnabled(true);
        document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'v', bubbles: true, cancelable: true }));
        await flushPromises();
        expect(wrapper.find('.track-row').exists()).toBe(false);

        button.remove();
        wrapper.unmount();
    });
});

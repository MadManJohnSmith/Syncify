/**
 * LibraryView.spec.ts
 * Component tests for LibraryView.vue
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import { createRouter, createMemoryHistory } from 'vue-router';
import LibraryView from '@/views/LibraryView.vue';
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

    it('handles single track download action and sends exact IPC payload', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = [
            createTestTrack({ id: 101, title: 'Audited Track', artist_name: 'Audited Artist', album_name: 'Audited Album' }),
        ];

        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'add_to_queue') return 1;
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();

        // Find download button on track row
        const downloadBtn = wrapper.find('button[title="Download"]');
        expect(downloadBtn.exists()).toBe(true);
        await downloadBtn.trigger('click');
        await flushPromises();

        const addCall = invokeCalls.find(c => c.cmd === 'add_to_queue');
        expect(addCall).toBeDefined();
        // TIDAL-QUAL: the library no longer hardcodes 'hires' + allowFallback
        // when settings can't be read (the mock returns null for
        // get_effective_download_preferences here). It asks for the top tier
        // and stops allowing a silent downgrade, so a Tidal answer of AAC
        // fails loudly instead of being written as m4a.
        expect(addCall?.args).toEqual({
            trackId: 101,
            targetTitle: 'Audited Track',
            targetArtist: 'Audited Artist',
            targetAlbum: 'Audited Album',
            qualityPreference: 'hires',
            allowFallback: false,
        });
    });

    it('TIDAL-QUAL: honours the configured quality ceiling and downgrade policy', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        const mockTracks = [
            createTestTrack({ id: 201, title: 'Ceiled Track', artist_name: 'Artist' }),
        ];

        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'query_library') return { tracks: mockTracks, total: 1, offset: 0, limit: 50, has_more: false };
            if (cmd === 'get_effective_download_preferences') {
                return {
                    maxQuality: 'lossless',
                    strictQuality: true,
                    fallbackAction: 'skip',
                    allowDowngrade: false,
                    preferredFormat: 'flac',
                    serviceQualities: [],
                };
            }
            if (cmd === 'add_to_queue') return 1;
            return null;
        });

        const wrapper = mount(LibraryView);
        await flushPromises();
        await wrapper.find('button[title="Download"]').trigger('click');
        await flushPromises();

        const addCall = invokeCalls.find(c => c.cmd === 'add_to_queue');
        // The ceiling chosen in Settings wins over the view's "ask for max".
        expect(addCall?.args.qualityPreference).toBe('lossless');
        expect(addCall?.args.allowFallback).toBe(false);
        wrapper.unmount();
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
            if (cmd === 'run_library_action') {
                runCalls += 1;
                return new Promise((res) => { resolveRun = res; });
            }
            return null;
        });

        const wrapper = mount(LibraryView);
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

        const wrapper = mount(LibraryView);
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

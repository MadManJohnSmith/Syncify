/**
 * AlbumDetailView.spec.ts
 * Tests for AlbumDetailView.vue download actions and IPC payloads
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import AlbumDetailView from '@/views/AlbumDetailView.vue';
import { favoriteState } from '@/composables/favoriteState';
import { useToast } from '@/composables/useToast';
import { mockInvoke, resetMocks } from '../setup';

const { mockRouterReplace } = vi.hoisted(() => ({ mockRouterReplace: vi.fn() }));
vi.mock('vue-router', () => ({
    useRoute: () => ({
        params: { id: '77' },
        query: {},
    }),
    useRouter: () => ({
        push: vi.fn(),
        back: vi.fn(),
        replace: mockRouterReplace,
    }),
}));

describe('AlbumDetailView', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    const mockAlbum = {
        id: 77,
        title: 'Dark Side of the Moon',
        artist_name: 'Pink Floyd',
        artist_id: 12,
        release_year: 1973,
        track_count: 2,
        duration_ms: 500000,
        cover_art_url: null,
        tracks: [
            { id: 701, title: 'Speak to Me', duration_ms: 90000, track_number: 1, artist_name: 'Pink Floyd' },
            { id: 702, title: 'Breathe', duration_ms: 163000, track_number: 2, artist_name: 'Pink Floyd' }
        ]
    };

    // L-65 / C-01: el corazón fija el estado (no lo invierte a ciegas), va a
    // los servicios y, si ninguno lo acepta, se marca «Local favorite».
    it('sets the album favorite explicitly and labels it local when no service took it', async () => {
        const sets: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_album') return { ...mockAlbum, is_favorite: false };
            if (cmd === 'set_favorite') {
                sets.push(args);
                return { entityType: 'album', entityId: 77, isFavorite: true, localOnly: true, pushed: [], failed: [{ service: 'qobuz', message: 'offline' }], unsupported: [] };
            }
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        expect(wrapper.find('[data-testid="local-favorite-label"]').exists()).toBe(false);
        await wrapper.find('button[aria-label="Add to favorites"]').trigger('click');
        await flushPromises();
        expect(sets).toEqual([{ entityType: 'album', entityId: 77, isFavorite: true }]);
        expect(wrapper.find('[data-testid="local-favorite-label"]').text()).toBe('Local favorite');
        expect(wrapper.find('button[aria-label="Remove from favorites"]').exists()).toBe(true);
    });

    // L-75: «Refresh Album» pide la lista de pistas, no solo relee la base.
    it('Refresh Album hydrates the stub and shows the tracks it found', async () => {
        const calls: string[] = [];
        let hydrated = false;
        mockInvoke((cmd, args) => {
            calls.push(cmd);
            if (cmd === 'get_album') return hydrated ? mockAlbum : { ...mockAlbum, tracks: [] };
            if (cmd === 'hydrate_stub_album') {
                expect(args).toEqual({ albumId: 77 });
                hydrated = true;
                return { duplicate_stubs_merged: 0, albums_hydrated: 1, tracks_inserted: 2, total_processed: 1 };
            }
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        await wrapper.find('[data-testid="album-refresh-tracklist"]').trigger('click');
        await flushPromises();
        expect(calls.includes('hydrate_stub_album')).toBe(true);
        expect(wrapper.text().includes('Breathe')).toBe(true);
    });

    it('Refresh Album opens the album with the same barcode', async () => {
        mockRouterReplace.mockClear();
        mockInvoke((cmd) => {
            if (cmd === 'get_album') return { ...mockAlbum, tracks: [] };
            if (cmd === 'hydrate_stub_album') {
                return { duplicate_stubs_merged: 0, albums_hydrated: 0, tracks_inserted: 0, total_processed: 1, same_album_id: 12 };
            }
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        await wrapper.find('[data-testid="album-refresh-tracklist"]').trigger('click');
        await flushPromises();
        expect(mockRouterReplace).toHaveBeenCalledWith({ name: 'AlbumDetail', params: { id: '12' } });
    });

    it('Refresh Album says so when no tracklist was found', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_album') return { ...mockAlbum, tracks: [] };
            if (cmd === 'hydrate_stub_album') return { duplicate_stubs_merged: 0, albums_hydrated: 0, tracks_inserted: 0, total_processed: 1 };
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        await wrapper.find('[data-testid="album-refresh-tracklist"]').trigger('click');
        await flushPromises();
        expect(useToast().toasts.value.some((t) => t.title === 'No tracklist found yet')).toBe(true);
    });

    it('Refresh Album does not blame MusicBrainz when nothing was processed', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_album') return { ...mockAlbum, tracks: [] };
            if (cmd === 'hydrate_stub_album') return { duplicate_stubs_merged: 0, albums_hydrated: 0, tracks_inserted: 0, total_processed: 0 };
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        const toast = useToast();
        for (const t of [...toast.toasts.value]) toast.dismiss(t.id);
        await wrapper.find('[data-testid="album-refresh-tracklist"]').trigger('click');
        await flushPromises();
        const titles = toast.toasts.value.map((t) => t.title);
        expect(titles.includes('Nothing to refresh')).toBe(true);
        expect(titles.includes('No tracklist found yet')).toBe(false);
    });

    it('enqueues album download through enqueue_downloads', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_album') return mockAlbum;
            if (cmd === 'enqueue_downloads') return { jobId: 1, selected: 2, enqueued: 2, deduplicated: 0, skipped: 0 };
            return null;
        });

        const wrapper = mount(AlbumDetailView);
        await flushPromises();

        const downloadBtn = wrapper.findAll('button').find(b => b.text().includes('Download All'));
        expect(downloadBtn).toBeDefined();
        await downloadBtn!.trigger('click');
        await flushPromises();

        const batchCall = invokeCalls.find(c => c.cmd === 'enqueue_downloads');
        expect(batchCall).toBeDefined();
        expect(batchCall?.args).toEqual({
            request: { target: 'tracks', trackIds: [701, 702], allowFallback: true, jobKind: 'album', jobLabel: 'Dark Side of the Moon', qualityPreference: 'hires' },
        });
    });

    it('#767: the arrow next to Download All asks for another quality for this job', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_album') return mockAlbum;
            if (cmd === 'enqueue_downloads') return { jobId: 1, selected: 2, enqueued: 2, deduplicated: 0, skipped: 0 };
            return null;
        });

        const wrapper = mount(AlbumDetailView);
        await flushPromises();

        await wrapper.find('[data-testid="album-download-quality"]').trigger('click');
        await flushPromises();
        await wrapper.find('[data-testid="quality-option-high"]').trigger('click');
        await flushPromises();

        const call = invokeCalls.find(c => c.cmd === 'enqueue_downloads');
        expect(call?.args.request).toMatchObject({ target: 'tracks', qualityPreference: 'high', jobKind: 'album' });
    });

    it('enqueues single track download through enqueue_downloads', async () => {
        const invokeCalls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            invokeCalls.push({ cmd, args });
            if (cmd === 'get_album') return mockAlbum;
            if (cmd === 'enqueue_downloads') return { jobId: 1, selected: 1, enqueued: 1, deduplicated: 0, skipped: 0 };
            return null;
        });

        const wrapper = mount(AlbumDetailView);
        await flushPromises();

        const trackDownloadBtn = wrapper.find('button[title="Download Track"]');
        expect(trackDownloadBtn.exists()).toBe(true);
        await trackDownloadBtn.trigger('click');
        await flushPromises();

        const addCall = invokeCalls.find(c => c.cmd === 'enqueue_downloads');
        expect(addCall).toBeDefined();
        expect(addCall?.args).toEqual({
            request: { target: 'tracks', trackIds: [701], allowFallback: true },
        });
    });

    it('handles SourceIdentityMissing error on album download gracefully', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_album') return mockAlbum;
            if (cmd === 'enqueue_downloads') {
                throw new Error('SourceIdentityMissing: album tracks have no streaming source');
            }
            return null;
        });

        const wrapper = mount(AlbumDetailView);
        await flushPromises();

        const downloadBtn = wrapper.findAll('button').find(b => b.text().includes('Download All'));
        expect(downloadBtn).toBeDefined();
        await downloadBtn!.trigger('click');
        await flushPromises();

        expect(wrapper.exists()).toBe(true);
        // El fallo no es silencioso: hay aviso visible de error...
        expect(useToast().toasts.value.some(
            t => t.type === 'error' && t.title === 'Source identity missing'
        )).toBe(true);
        // ...y el botón no queda bloqueado/deshabilitado tras el fallo.
        const after = wrapper.findAll('button').find(b => b.text().includes('Download All'));
        expect(after!.attributes('disabled')).toBeUndefined();
    });

    it('C-39: las filas del álbum tienen corazón y leen el estado del backend', async () => {
        const sent: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_album') return mockAlbum;
            if (cmd === 'get_favorite_ids') return args?.entityType === 'track' ? [702] : [];
            if (cmd === 'set_favorite') {
                sent.push(args);
                return { entityType: 'track', entityId: 701, isFavorite: true, localOnly: false, pushed: ['qobuz'], failed: [], unsupported: [] };
            }
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        const hearts = wrapper.findAll('[data-testid="album-track-row"] [data-testid="favorite-button"]');
        expect(hearts.map((h) => h.attributes('aria-pressed'))).toEqual(['false', 'true']);
        await hearts[0].trigger('click');
        await flushPromises();
        expect(sent).toEqual([{ entityType: 'track', entityId: 701, isFavorite: true }]);
    });

    it('guards rapid header heart clicks with busy, exposes aria-pressed, updates favoriteState, and formats service names', async () => {
        for (const t of [...useToast().toasts.value]) useToast().dismiss(t.id);
        let resolveSet: ((value: unknown) => void) | null = null;
        const sets: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_album') return { ...mockAlbum, is_favorite: false };
            if (cmd === 'set_favorite') {
                sets.push(args);
                return new Promise((resolve) => {
                    resolveSet = resolve;
                });
            }
            return null;
        });

        const wrapper = mount(AlbumDetailView);
        await flushPromises();

        const heart = wrapper.find('button[aria-label="Add to favorites"]');
        expect(heart.attributes('aria-pressed')).toBe('false');
        expect(heart.attributes('disabled')).toBeUndefined();

        await heart.trigger('click');
        await heart.trigger('click');
        await flushPromises();

        expect(sets).toHaveLength(1);
        expect(wrapper.find('button[aria-label="Remove from favorites"]').attributes('disabled')).toBeDefined();
        expect(wrapper.find('button[aria-label="Remove from favorites"]').attributes('aria-pressed')).toBe('true');
        expect(favoriteState('album', 77)).toBe(true);

        resolveSet!({
            entityType: 'album',
            entityId: 77,
            isFavorite: true,
            localOnly: true,
            pushed: [],
            failed: [{ service: 'apple_music', message: 'offline' }],
            unsupported: [],
        });
        await flushPromises();

        expect(wrapper.find('button[aria-label="Remove from favorites"]').attributes('disabled')).toBeUndefined();
        expect(wrapper.find('[data-testid="local-favorite-label"]').exists()).toBe(true);
        const warning = useToast().toasts.value.find((t) => t.type === 'warning');
        expect(warning?.description).toMatch(/Apple Music: offline/);
        expect(warning?.description?.includes('apple_music')).toBe(false);
    });
});

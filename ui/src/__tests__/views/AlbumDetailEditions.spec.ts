/**
 * Mixed album editions (0167): the per-album mode and the per-track version are
 * saved through their commands, and export previews before it applies or undoes.
 */
import { reactive } from 'vue';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import AlbumDetailView from '@/views/AlbumDetailView.vue';
import { mockInvoke, resetMocks } from '../setup';

const route = reactive({ path: '', params: { id: '77' }, query: {} });

vi.mock('vue-router', () => ({
    useRoute: () => route,
    useRouter: () => ({ push: vi.fn(), back: vi.fn(), replace: vi.fn() }),
}));
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({ current: { value: null }, playFrom: vi.fn(), playProviderItem: vi.fn() }),
}));
const toast = { success: vi.fn(), warning: vi.fn(), error: vi.fn(), info: vi.fn() };
vi.mock('@/composables/useToast', () => ({ useToast: () => toast }));

const album = {
    id: 77,
    title: 'Album',
    artist_name: 'Band',
    track_count: 1,
    cover_art_url: null,
    tracks: [{ id: 701, title: 'One', duration_ms: 200000, track_number: 1, artist_name: 'Band' }],
};

const version = (trackId: number, albumTitle: string) => ({
    trackId, albumTitle, title: 'One', explicit: false, durationMs: 200000, downloaded: true,
});

const list = {
    albumId: 77,
    service: null,
    serviceAlbumId: null,
    serviceAlbumTitle: null,
    error: 'offline',
    tracks: [{
        title: 'One', artist: 'Band', durationMs: 200000, trackNumber: 1, discNumber: 1,
        libraryTrackId: 701, libraryAlbumId: 77, libraryAlbumTitle: 'Album', matchedBy: null,
        service: null, serviceId: null, serviceTrackId: null, isrc: null, explicit: false,
        slotKey: 'one#1', versions: [version(701, 'Album'), version(801, 'Album (Deluxe)')],
    }],
};

const settings = {
    albumId: 77,
    mode: 'unified_auto',
    baseAlbumId: null,
    exportLayout: 'unified',
    editions: [
        { albumId: 77, title: 'Album', trackCount: 1, declaredTracks: 1, explicit: false },
        { albumId: 88, title: 'Album (Deluxe)', trackCount: 1, declaredTracks: 2, explicit: false },
    ],
    lastExport: { id: 9, layout: 'unified', status: 'applied', createdAt: '2026-12-26', files: 2 },
};

const plan = {
    albumId: 77,
    layout: 'unified',
    libraryRoot: '/music',
    folders: ['/music/Band/Album'],
    items: [{
        kind: 'audio', downloadId: 1, title: 'One', editionTitle: 'Album (Deluxe)',
        oldPath: '/music/Band/Album (Deluxe)/01 - One.flac', newPath: '/music/Band/Album/01 - One.flac',
        discNumber: 1, trackNumber: 1,
        tagChanges: [{ tag: 'ALBUM', from: 'Album (Deluxe)', to: 'Album' }],
    }],
    unchanged: 0,
    warnings: [],
    token: 'plan-token',
};

describe('AlbumDetailView — mixed editions', () => {
    let calls: { cmd: string; args: any }[] = [];

    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
        calls = [];
        mockInvoke((cmd, args: any) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return list;
            if (cmd === 'get_album_edition_settings') return settings;
            if (cmd === 'preview_album_export') return plan;
            if (cmd === 'apply_album_export' || cmd === 'undo_album_export') {
                return { operationId: 9, files: 1, warnings: [] };
            }
            return null;
        });
    });

    const argsOf = (cmd: string) => calls.filter((c) => c.cmd === cmd).map((c) => c.args);

    async function view() {
        const wrapper = mount(AlbumDetailView, { attachTo: document.body });
        await flushPromises();
        return wrapper;
    }

    function inModal(testid: string): HTMLElement {
        const element = document.body.querySelector<HTMLElement>(`[data-testid="${testid}"]`);
        if (!element) throw new Error(`missing ${testid}`);
        return element;
    }

    it('saves the album mode and the version of one track', async () => {
        const wrapper = await view();
        await wrapper.get('[data-testid="album-edition-mode"]').setValue('separate');
        await flushPromises();
        expect(argsOf('set_album_edition_settings')).toEqual([
            { albumId: 77, mode: 'separate', baseAlbumId: null, exportLayout: 'unified' },
        ]);

        await wrapper.get('[data-testid="album-track-version"]').setValue('801');
        await flushPromises();
        expect(argsOf('set_album_track_version')).toEqual([{ albumId: 77, slotKey: 'one#1', trackId: 801 }]);
    });

    it('previews the move, applies only that plan and offers undo', async () => {
        const wrapper = await view();
        await wrapper.get('[data-testid="album-export-open"]').trigger('click');
        await flushPromises();
        expect(argsOf('preview_album_export')).toEqual([{ albumId: 77, layout: 'unified' }]);
        expect(argsOf('apply_album_export')).toEqual([]);
        expect(inModal('export-item').textContent).toContain(plan.items[0].title);

        inModal('export-apply').click();
        await flushPromises();
        expect(argsOf('apply_album_export')).toEqual([{ albumId: 77, layout: 'unified', token: 'plan-token' }]);

        inModal('export-undo').click();
        await flushPromises();
        expect(argsOf('undo_album_export')).toEqual([{ operationId: 9 }]);
    });
});

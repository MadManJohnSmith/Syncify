/**
 * Las smart playlists se recalculan en el backend al abrirlas y al cerrar un
 * sync. La vista relee la lista con cada cierre y repinta la playlist abierta
 * solo si su contenido cambió.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import PlaylistView from '@/views/PlaylistView.vue';
import { emitMockEvent, mockInvoke, resetMocks } from '../setup';

vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({ play: vi.fn(), playNext: vi.fn() }),
}));
vi.mock('vue-router', () => ({
    useRouter: () => ({ push: vi.fn(), back: vi.fn(), replace: () => Promise.resolve() }),
    useRoute: () => ({ query: {}, params: {} }),
}));

const smart = { id: 7, name: 'Loved lately', track_count: 1, is_smart: true, rules_json: '[]' };
const imported = { id: 8, name: 'Road trip', track_count: 1, is_smart: false };
const track = (id: number) => ({
    id, position: id, title: `Song ${id}`, artist_name: 'A', album_name: 'B', duration_ms: 1000, cover_art_url: null,
});

let smartTracks: ReturnType<typeof track>[];

async function openPlaylist(name: string) {
    const wrapper = mount(PlaylistView);
    await flushPromises();
    const vm = wrapper.vm as unknown as {
        playlists: { name: string }[];
        selectPlaylist: (playlist: unknown) => Promise<void>;
        playlistTracks: { title: string }[];
        selectedPlaylist: { track_count: number };
    };
    await vm.selectPlaylist(vm.playlists.find((p) => p.name === name));
    await flushPromises();
    return { wrapper, vm };
}

describe('PlaylistView: smart playlists al día tras un sync', () => {
    beforeEach(() => {
        resetMocks();
        smartTracks = [track(1)];
        mockInvoke(async (cmd: string, args?: any) => {
            if (cmd === 'get_playlists') return [smart, imported].map((p) => ({ ...p }));
            if (cmd === 'get_local_playlist_tracks') {
                const tracks = args?.playlistId === 7 ? smartTracks : [track(50)];
                return { tracks, total: tracks.length, offset: 0, limit: 100, has_more: false };
            }
            if (cmd === 'get_favorite_tracks') {
                return { tracks: [], total: 0, offset: 0, limit: 100, has_more: false };
            }
            return [];
        });
    });
    afterEach(() => resetMocks());

    it.each(['sync-complete', 'sync-run-finished'])('repinta la abierta con %s', async (event) => {
        const { wrapper, vm } = await openPlaylist('Loved lately');
        expect(vm.playlistTracks.map((t) => t.title)).toEqual(['Song 1']);

        smartTracks = [track(1), track(2)];
        emitMockEvent(event, {});
        await flushPromises();

        expect(vm.playlistTracks.map((t) => t.title)).toEqual(['Song 1', 'Song 2']);
        expect(vm.selectedPlaylist.track_count).toBe(2);
        wrapper.unmount();
    });

    it('no repinta si el sync no la cambió', async () => {
        const { wrapper, vm } = await openPlaylist('Loved lately');
        const before = vm.playlistTracks;
        emitMockEvent('sync-complete', {});
        await flushPromises();
        expect(vm.playlistTracks).toBe(before);
        wrapper.unmount();
    });

    it('una playlist normal abierta no se repinta sola', async () => {
        const { wrapper, vm } = await openPlaylist('Road trip');
        const before = vm.playlistTracks;
        smartTracks = [track(1), track(2)];
        emitMockEvent('sync-complete', {});
        await flushPromises();
        expect(vm.playlistTracks).toBe(before);
        wrapper.unmount();
    });
});

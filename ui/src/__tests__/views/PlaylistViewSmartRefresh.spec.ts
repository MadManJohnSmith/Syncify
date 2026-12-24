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
/** Retiene la respuesta con las pistas ya leídas, como un backend lento. */
let beforePage: (() => Promise<void>) | null;

async function openPlaylist(name: string) {
    const wrapper = mount(PlaylistView);
    await flushPromises();
    const vm = wrapper.vm as unknown as {
        playlists: { name: string }[];
        selectPlaylist: (playlist: unknown) => Promise<void>;
        loadMorePlaylistTracks: () => Promise<void>;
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
        beforePage = null;
        mockInvoke(async (cmd: string, args?: any) => {
            if (cmd === 'get_playlists') return [smart, imported].map((p) => ({ ...p }));
            if (cmd === 'get_local_playlist_tracks') {
                const all = args?.playlistId === 7 ? smartTracks : [track(50)];
                const offset = args?.offset ?? 0;
                const tracks = all.slice(offset, offset + (args?.limit ?? 100));
                await beforePage?.();
                return { tracks, total: all.length, offset, limit: args?.limit, has_more: offset + tracks.length < all.length };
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

    it('repinta si el cambio está más abajo de la primera página', async () => {
        smartTracks = Array.from({ length: 200 }, (_, i) => track(i + 1));
        const { wrapper, vm } = await openPlaylist('Loved lately');
        await vm.loadMorePlaylistTracks();
        expect(vm.playlistTracks).toHaveLength(200);

        smartTracks = [...smartTracks.slice(0, 199), track(201)];
        emitMockEvent('sync-complete', {});
        await flushPromises();
        await vm.loadMorePlaylistTracks();

        expect(vm.playlistTracks[199].title).toBe('Song 201');
        wrapper.unmount();
    });

    it('un sync que cierra mientras carga se aplica al terminar la carga', async () => {
        const { wrapper, vm } = await openPlaylist('Loved lately');
        let release = () => {};
        const held = new Promise<void>((resolve) => { release = resolve; });
        beforePage = () => held;
        const loading = vm.selectPlaylist(vm.playlists.find((p) => p.name === 'Loved lately'));
        await flushPromises();

        smartTracks = [track(1), track(2)];
        emitMockEvent('sync-complete', {});
        await flushPromises();
        beforePage = null;
        release();
        await loading;
        await flushPromises();

        expect(vm.playlistTracks.map((t) => t.title)).toEqual(['Song 1', 'Song 2']);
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

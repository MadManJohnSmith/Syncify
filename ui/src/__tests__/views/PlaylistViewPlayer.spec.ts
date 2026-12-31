/**
 * PlaylistViewPlayer.spec.ts
 * Tests for usePlayer integration in PlaylistView.vue (TASK-22)
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import PlaylistView from '@/views/PlaylistView.vue';
import { mockInvoke, resetMocks } from '../setup';

const mockPlayerPlay = vi.fn().mockResolvedValue(undefined);
const mockPlayerPlayNext = vi.fn().mockResolvedValue('queued');
const mockPlayerReplaceQueue = vi.fn().mockResolvedValue(undefined);
const mockPlayerPlayFrom = vi.fn().mockResolvedValue(undefined);
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({
        play: mockPlayerPlay,
        playNext: mockPlayerPlayNext,
        replaceQueueAndPlay: mockPlayerReplaceQueue,
        playFrom: mockPlayerPlayFrom,
    }),
}));

describe('PlaylistView Player Integration', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    const mockPlaylists = [
        { id: 1, name: 'Chill Vibes', track_count: 2, is_favorite: false, account_id: 1 }
    ];

    function makePage(tracks: any[]) {
        return { tracks, total: tracks.length, offset: 0, limit: 500, has_more: false };
    }

    const mockTracks = [
        { id: 301, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000, cover_art_url: 'http://img1.jpg' },
        { id: 302, title: 'Chill Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000, cover_art_url: 'http://img2.jpg' },
    ];

    async function setupPlaylistViewWithTracks() {
        mockInvoke((cmd) => {
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') return makePage(mockTracks);
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();

        // Select the playlist
        const playlistItem = wrapper.findAll('.playlist-item').find(el => el.text().includes('Chill Vibes'));
        expect(playlistItem).toBeDefined();
        await playlistItem!.trigger('click');
        await flushPromises();

        return wrapper;
    }

    it('keeps the playback sort for later windows after the view sort changes', async () => {
        const pageArgs: Record<string, unknown>[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') {
                pageArgs.push(args as Record<string, unknown>);
                return { ...makePage(mockTracks), total: 501, has_more: true };
            }
            return null;
        });
        const wrapper = mount(PlaylistView);
        await flushPromises();
        await wrapper.findAll('.playlist-item').find(el => el.text().includes('Chill Vibes'))!.trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="playlist-sort-title"]').trigger('click');
        await flushPromises();
        await wrapper.find('button[aria-label^="Play track"]').trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="playlist-sort-title"]').trigger('click');
        await flushPromises();

        const [, options] = mockPlayerPlayFrom.mock.calls[0] as [unknown, { loadMore: () => Promise<unknown> }];
        await options.loadMore();

        expect(pageArgs.pop()).toMatchObject({ sortBy: 'title', direction: 'asc' });
    });

    // P-06: Shuffle pone en cola la playlist entera, barajada.
    it('shuffle play queues every track in a shuffled order', async () => {
        const wrapper = await setupPlaylistViewWithTracks();
        await wrapper.find('button[aria-label="Shuffle play"]').trigger('click');
        await flushPromises();
        expect(mockPlayerPlay).not.toHaveBeenCalled();
        expect(mockPlayerReplaceQueue).toHaveBeenCalledTimes(1);
        const queued = (mockPlayerReplaceQueue.mock.calls[0][0] as Array<{ id: number }>).map(t => t.id).sort();
        expect(queued).toEqual([301, 302]);
    });

    it('playAll() plays the first track and queues the rest via replaceQueueAndPlay', async () => {
        const wrapper = await setupPlaylistViewWithTracks();

        // Find Play All button
        const playAllBtn = wrapper.findAll('button').find(b => b.text().includes('Play All'));
        expect(playAllBtn).toBeDefined();
        await playAllBtn!.trigger('click');
        await flushPromises();

        expect(mockPlayerReplaceQueue).toHaveBeenCalledTimes(1);
        expect(mockPlayerReplaceQueue).toHaveBeenCalledWith([
            {
                id: 301,
                title: 'Chill Track 1',
                artist: 'Artist 1',
                album: 'Album 1',
                coverUrl: 'http://img1.jpg',
                durationMs: 180000,
            },
            {
                id: 302,
                title: 'Chill Track 2',
                artist: 'Artist 2',
                album: 'Album 2',
                coverUrl: 'http://img2.jpg',
                durationMs: 200000,
            },
        ]);
        // El orden de la playlist se conserva en la cola (fase 1 corrige la
        // inversión de playNext).
        const queuedIds = mockPlayerReplaceQueue.mock.calls[0][0].map((t: { id: number }) => t.id);
        expect(queuedIds).toEqual([301, 302]);
    });

    it('playAll() fetches the full playlist queue in a single query without paging sequentially', async () => {
        const tracks = Array.from({ length: 250 }, (_, index) => ({
            ...mockTracks[0],
            id: index === 99 ? 7 : index + 1,
            position: index + 1,
            title: `Track ${index + 1}`,
        }));
        const offsets: number[] = [];
        const queueCalls: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') {
                const offset = Number(args?.offset ?? 0);
                if (Number(args?.limit) === 100) offsets.push(offset);
                const pageTracks = tracks.slice(offset, offset + 100);
                return {
                    tracks: pageTracks,
                    total: tracks.length,
                    offset,
                    limit: 100,
                    has_more: offset + pageTracks.length < tracks.length,
                };
            }
            if (cmd === 'get_playlist_queue_tracks') {
                queueCalls.push(args);
                return tracks;
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        await wrapper.findAll('.playlist-item').find(el => el.text().includes('Chill Vibes'))!.trigger('click');
        await flushPromises();

        const playAllBtn = wrapper.findAll('button').find(b => b.text().includes('Play All'));
        await playAllBtn!.trigger('click');
        await flushPromises();

        expect(offsets).toEqual([0]);
        expect(queueCalls).toEqual([{ playlistId: 1 }]);
        expect(mockPlayerReplaceQueue).toHaveBeenCalledTimes(1);
        const queuedIds = mockPlayerReplaceQueue.mock.calls[0][0].map((track: { id: number }) => track.id);
        expect(queuedIds).toEqual(tracks.map(track => track.id));
    });

    it('playAll() on paged Favorites queues every favorite, not the synthetic playlist id', async () => {
        const favorites = Array.from({ length: 150 }, (_, index) => ({
            ...mockTracks[0],
            id: index + 1,
            title: `Favorite ${index + 1}`,
        }));
        const queueCommands: string[] = [];
        mockInvoke((cmd) => {
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_favorite_tracks') {
                return { tracks: favorites.slice(0, 100), total: 150, offset: 0, limit: 100, has_more: true };
            }
            if (cmd === 'get_favorite_queue_tracks') {
                queueCommands.push(cmd);
                return favorites;
            }
            if (cmd === 'get_playlist_queue_tracks') {
                queueCommands.push(cmd);
                return [];
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        await wrapper.findAll('.playlist-item').find(el => el.text().includes('Favorites'))!.trigger('click');
        await flushPromises();
        await wrapper.findAll('button').find(b => b.text().includes('Play All'))!.trigger('click');
        await flushPromises();

        expect(queueCommands).toEqual(['get_favorite_queue_tracks']);
        expect(mockPlayerReplaceQueue.mock.calls[0][0]).toHaveLength(150);
    });

    it('ignores stale Play All work after changing playlist and deduplicates repeated clicks', async () => {
        let resolveOldQueue!: (value: any) => void;
        const calls: { cmd: string; args: any }[] = [];
        const playlists = [
            { id: 1, name: 'First Playlist', track_count: 200 },
            { id: 2, name: 'Second Playlist', track_count: 1 },
        ];
        const firstPage = Array.from({ length: 100 }, (_, index) => ({
            ...mockTracks[0],
            id: index + 1,
            position: index + 1,
            title: `First ${index + 1}`,
        }));
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_playlists') return playlists;
            if (cmd === 'get_playlist_queue_tracks') {
                if (Number(args?.playlistId) === 1) {
                    return new Promise(resolve => { resolveOldQueue = resolve; });
                }
                return [{ ...mockTracks[0], id: 201, title: 'Second only' }];
            }
            if (cmd === 'get_local_playlist_tracks') {
                const playlistId = Number(args?.playlistId);
                const offset = Number(args?.offset ?? 0);
                if (playlistId === 2) {
                    return {
                        tracks: [{ ...mockTracks[0], id: 201, position: 1, title: 'Second only' }],
                        total: 1,
                        offset: 0,
                        limit: 100,
                        has_more: false,
                    };
                }
                return { tracks: firstPage, total: 200, offset, limit: 100, has_more: true };
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await flushPromises();
        await wrapper.findAll('.playlist-item').find(el => el.text().includes('First Playlist'))!.trigger('click');
        await flushPromises();

        const firstPlayAll = wrapper.findAll('button').find(b => b.text().includes('Play All'))!;
        await firstPlayAll.trigger('click');
        await firstPlayAll.trigger('click');
        await flushPromises();

        expect(calls.filter(call => call.cmd === 'get_playlist_queue_tracks' && call.args.playlistId === 1)).toHaveLength(1);
        expect(wrapper.findAll('button').find(b => b.text().includes('Loading…'))?.attributes('disabled')).toBeDefined();

        await wrapper.findAll('.playlist-item').find(el => el.text().includes('Second Playlist'))!.trigger('click');
        await flushPromises();
        resolveOldQueue([{ ...mockTracks[0], id: 101, title: 'Stale tail' }]);
        await flushPromises();

        expect(mockPlayerReplaceQueue).not.toHaveBeenCalled();
        const secondPlayAll = wrapper.findAll('button').find(b => b.text().includes('Play All'))!;
        expect(secondPlayAll.attributes('disabled')).toBeUndefined();
        await secondPlayAll.trigger('click');
        await flushPromises();

        expect(mockPlayerReplaceQueue).toHaveBeenCalledTimes(1);
        expect(mockPlayerReplaceQueue.mock.calls[0][0].map((track: { id: number }) => track.id)).toEqual([201]);
    });

    it('C-39: cada fila tiene un corazón que fija el favorito sin reproducir', async () => {
        const sent: unknown[] = [];
        const wrapper = await setupPlaylistViewWithTracks();
        mockInvoke((cmd, args) => {
            if (cmd !== 'set_favorite') return null;
            sent.push(args);
            return { entityType: 'track', entityId: 301, isFavorite: true, localOnly: false, pushed: ['qobuz'], failed: [], unsupported: [] };
        });
        const heart = wrapper.find('[data-track-id="301"] [data-testid="favorite-button"]');
        await heart.trigger('click');
        await flushPromises();
        expect(sent).toEqual([{ entityType: 'track', entityId: 301, isFavorite: true }]);
        expect(heart.attributes('aria-pressed')).toBe('true');
        expect(mockPlayerPlay).not.toHaveBeenCalled();
        expect(mockPlayerReplaceQueue).not.toHaveBeenCalled();
    });
});

/**
 * Álbum completo bajo pedido (2026-12-25): lo propio se ve al instante, la
 * lista del servicio llega después con las pistas que faltan atenuadas y su
 * servicio, «Play all» solo toca lo propio y el corazón trae la pista.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import AlbumDetailView from '@/views/AlbumDetailView.vue';
import { mockInvoke, resetMocks } from '../setup';

vi.mock('vue-router', () => ({
    useRoute: () => ({ params: { id: '77' }, query: {} }),
    useRouter: () => ({ push: vi.fn(), back: vi.fn(), replace: vi.fn() }),
}));

const album = {
    id: 77,
    title: 'Album',
    artist_name: 'Band',
    track_count: 2,
    cover_art_url: null,
    tracks: [
        { id: 701, title: 'One', duration_ms: 200000, track_number: 1, artist_name: 'Band' },
        { id: 703, title: 'Three', duration_ms: 180000, track_number: 3, artist_name: 'Band' },
    ],
};

function track(over: Record<string, unknown>) {
    return {
        title: '', artist: 'Band', durationMs: 200000, trackNumber: 1, discNumber: 1,
        libraryTrackId: null, libraryAlbumId: null, libraryAlbumTitle: null, matchedBy: null,
        service: 'qobuz', serviceTrackId: null, isrc: null, ...over,
    };
}

const fullList = {
    albumId: 77,
    service: 'qobuz',
    serviceAlbumId: 'q-album',
    serviceAlbumTitle: 'Album (Deluxe)',
    error: null,
    tracks: [
        track({ title: 'One', trackNumber: 1, libraryTrackId: 701, libraryAlbumId: 77, libraryAlbumTitle: 'Album', matchedBy: 'isrc' }),
        track({ title: 'Two', trackNumber: 2, libraryTrackId: 702, libraryAlbumId: 88, libraryAlbumTitle: 'Album (Explicit)', matchedBy: 'title' }),
        track({ title: 'Three', trackNumber: 3, libraryTrackId: 703, libraryAlbumId: 77, libraryAlbumTitle: 'Album' }),
        track({ title: 'Four', trackNumber: 4, serviceTrackId: 'q4' }),
    ],
};

describe('AlbumDetailView — full album on demand', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('shows own tracks first, then the full list with missing tracks dimmed and their service', async () => {
        let release: (v: unknown) => void = () => {};
        mockInvoke((cmd) => {
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return new Promise((r) => { release = r; });
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        expect(wrapper.findAll('[data-testid="album-track-row"]')).toHaveLength(2);
        expect(wrapper.find('[data-testid="album-full-loading"]').exists()).toBe(true);

        release(fullList);
        await flushPromises();
        expect(wrapper.findAll('[data-testid="album-track-row"]')).toHaveLength(3);
        const missing = wrapper.findAll('[data-testid="album-missing-row"]');
        expect(missing).toHaveLength(1);
        expect(missing[0].text().includes('Four')).toBe(true);
        expect(missing[0].find('[data-testid="album-missing-service"]').text()).toBe('Qobuz');
        const edition = wrapper.findAll('[data-testid="album-track-edition"]');
        expect(edition.map((e) => e.text())).toEqual(['Album (Explicit)']);
    });

    it('offline it keeps only the own tracks with a small notice', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') {
                return { albumId: 77, service: null, serviceAlbumId: null, serviceAlbumTitle: null, error: 'qobuz: offline', tracks: [] };
            }
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        expect(wrapper.findAll('[data-testid="album-track-row"]')).toHaveLength(2);
        expect(wrapper.find('[data-testid="album-missing-row"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="album-full-notice"]').exists()).toBe(true);
    });

    it('Play Album queues only the own tracks, in album order', async () => {
        const queued: unknown[] = [];
        mockInvoke((cmd, args: any) => {
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return fullList;
            if (cmd.startsWith('playback_queue') || cmd.startsWith('player_')) queued.push({ cmd, args });
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        const play = wrapper.findAll('button').find((b) => b.text().includes('Play Album'))!;
        await play.trigger('click');
        await flushPromises();
        const ids = JSON.stringify(queued);
        expect(ids.includes('701') && ids.includes('702') && ids.includes('703')).toBe(true);
        expect(ids.includes('q4')).toBe(false);
    });

    it('the heart on a missing track favorites it on its service and reloads the album', async () => {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args: any) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return fullList;
            if (cmd === 'push_favorite_to_service') return { service: 'qobuz', status: 'ok' };
            if (cmd === 'sync_favorites') return { imported: 1 };
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        await wrapper.find('[data-testid="album-missing-add"]').trigger('click');
        await flushPromises();
        const push = calls.find((c) => c.cmd === 'push_favorite_to_service');
        expect(push?.args).toEqual({ service: 'qobuz', itemType: 'track', serviceItemId: 'q4', isFavorite: true });
        expect(calls.some((c) => c.cmd === 'sync_favorites' && c.args.service === 'qobuz')).toBe(true);
        expect(calls.some((c) => c.cmd === 'get_full_album_tracklist' && c.args.refresh === true)).toBe(true);
    });
});

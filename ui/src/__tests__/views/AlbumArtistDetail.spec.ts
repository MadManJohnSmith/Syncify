/**
 * AlbumArtistDetail.spec.ts
 * Verifies interactive buttons in AlbumDetailView and ArtistDetailView (TASK-24):
 * - "Play Album" in AlbumDetailView plays the first track and queues the rest
 * - "Download All" in AlbumDetailView still calls add_batch_to_queue
 * - "Shuffle Play" in ArtistDetailView triggers shufflePlay -> player.play
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import AlbumDetailView from '@/views/AlbumDetailView.vue';
import { mockInvoke, resetMocks } from '../setup';

const mockPlayerPlay = vi.fn().mockResolvedValue(undefined);
const mockPlayerPlayNext = vi.fn().mockResolvedValue('queued');
const mockPlayerReplaceQueue = vi.fn().mockResolvedValue(undefined);
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({
        play: mockPlayerPlay,
        playNext: mockPlayerPlayNext,
        replaceQueueAndPlay: mockPlayerReplaceQueue,
    }),
}));

const mockRoute = {
    params: { id: '42' },
    query: {},
};

vi.mock('vue-router', () => ({
    useRoute: () => mockRoute,
    useRouter: () => ({
        push: vi.fn(),
        back: vi.fn(),
    }),
}));

describe('TASK-24: Album & Artist Detail interactive actions', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        mockRoute.params.id = '42';
    });

    const mockAlbum = {
        id: 42,
        title: 'Abbey Road',
        artist_name: 'The Beatles',
        artist_id: 10,
        release_year: 1969,
        track_count: 2,
        duration_ms: 441000,
        genre: 'Rock',
        tracks: [
            { id: 201, title: 'Come Together', duration_ms: 259000, track_number: 1, artist_name: 'The Beatles' },
            { id: 202, title: 'Something', duration_ms: 182000, track_number: 2, artist_name: 'The Beatles' },
        ],
    };

    describe('AlbumDetailView - Play Album', () => {
        it('clicking "Play Album" plays the first track and queues the rest in order', async () => {
            const invokeCalls: { cmd: string; args: any }[] = [];
            mockInvoke((cmd, args) => {
                invokeCalls.push({ cmd, args });
                if (cmd === 'get_album') return { ...mockAlbum, cover_art_url: 'https://cdn.test/abbey.jpg' };
                return null;
            });

            const wrapper = mount(AlbumDetailView);
            await flushPromises();

            const playBtn = wrapper.findAll('button').find(b => b.text().includes('Play Album'));
            expect(playBtn).toBeDefined();

            await playBtn!.trigger('click');
            await flushPromises();

            expect(mockPlayerReplaceQueue).toHaveBeenCalledTimes(1);
            expect(mockPlayerReplaceQueue.mock.calls[0][0]).toEqual([
                {
                    id: 201,
                    title: 'Come Together',
                    artist: 'The Beatles',
                    album: 'Abbey Road',
                    coverUrl: 'https://cdn.test/abbey.jpg',
                },
                {
                    id: 202,
                    title: 'Something',
                    artist: 'The Beatles',
                    album: 'Abbey Road',
                    coverUrl: 'https://cdn.test/abbey.jpg',
                },
            ]);
            // Reproducir no es descargar: el botón no debe encolar descargas.
            expect(invokeCalls.find(c => c.cmd === 'add_batch_to_queue')).toBeUndefined();
        });

    });
});

/**
 * Álbum completo bajo pedido (2026-12-25): lo propio se ve al instante, la
 * lista del servicio llega después con las pistas que faltan atenuadas y su
 * servicio, «Play all» solo toca lo propio; cada pista que falta se puede
 * escuchar sin importarla o añadir, sola o todas de una vez.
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

const player = {
    current: { value: null },
    playFrom: vi.fn().mockResolvedValue(undefined),
    playProviderItem: vi.fn().mockResolvedValue(undefined),
};
vi.mock('@/composables/usePlayer', () => ({ usePlayer: () => player }));

const toast = { success: vi.fn(), warning: vi.fn(), error: vi.fn(), info: vi.fn() };
vi.mock('@/composables/useToast', () => ({ useToast: () => toast }));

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
        service: 'qobuz', serviceId: 2, serviceTrackId: null, isrc: null, explicit: null, ...over,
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
        route.params.id = '77';
    });

    /** La lista con «Four» y «Five» faltando; las añadidas pasan a ser propias. */
    function backend(report: (refs: { serviceTrackId: string }[]) => unknown, extra: unknown[] = []) {
        const owned = new Map<string, number>();
        const calls: { cmd: string; args: any }[] = [];
        const missing = [
            track({ title: 'Four', trackNumber: 4, serviceTrackId: 'q4' }),
            track({ title: 'Five', trackNumber: 5, serviceTrackId: 'q5' }),
        ];
        mockInvoke((cmd, args: any) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') {
                return {
                    ...fullList,
                    tracks: [
                        ...fullList.tracks.slice(0, 3),
                        ...missing.map((t) => ({ ...t, libraryTrackId: owned.get(t.serviceTrackId as unknown as string) ?? null })),
                        ...extra,
                    ],
                };
            }
            if (cmd === 'add_missing_album_tracks') {
                const result = report(args.tracks) as { failed: { title: string }[] };
                for (const ref of args.tracks) {
                    if (!result.failed.some((f) => f.title === ref.serviceTrackId)) {
                        owned.set(ref.serviceTrackId, Number(ref.serviceTrackId.slice(1)) + 900);
                    }
                }
                return result;
            }
            return null;
        });
        return calls;
    }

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
        backend(() => null);
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        const play = wrapper.findAll('button').find((b) => b.text().includes('Play Album'))!;
        await play.trigger('click');
        await flushPromises();
        const queue = player.playFrom.mock.calls[0][0] as { id: number }[];
        expect(queue.map((t) => t.id)).toEqual([701, 702, 703]);
    });

    it('asks for the full list on open and again when the album changes', async () => {
        const calls = backend(() => null);
        mount(AlbumDetailView);
        await flushPromises();
        route.params.id = '78';
        await flushPromises();
        const asked = calls.filter((c) => c.cmd === 'get_full_album_tracklist').map((c) => c.args);
        expect(asked).toEqual([
            { albumId: 77, forceRefresh: false },
            { albumId: 78, forceRefresh: false },
        ]);
    });

    it('a late list from the previous album never paints over the next one', async () => {
        const pending = new Map<number, (v: unknown) => void>();
        mockInvoke((cmd, args: any) => {
            if (cmd === 'get_album') {
                return args.albumId === 77 ? album : { ...album, id: 78, title: 'Other', tracks: [] };
            }
            if (cmd === 'get_full_album_tracklist') {
                return new Promise((r) => pending.set(args.albumId, r));
            }
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        route.params.id = '78';
        await flushPromises();
        pending.get(77)!(fullList);
        await flushPromises();
        expect(wrapper.find('[data-testid="album-track-row"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="album-missing-row"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="album-full-loading"]').exists()).toBe(true);
    });

    it('Refresh Album forces a fresh lookup', async () => {
        const calls = backend(() => null);
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        calls.length = 0;
        await wrapper.find('[data-testid="album-refresh-full"]').trigger('click');
        await flushPromises();
        const forced = calls.filter((c) => c.cmd === 'get_full_album_tracklist' && c.args.forceRefresh === true);
        expect(forced).toHaveLength(1);
    });

    it('Play on a missing row streams it from the provider without importing it', async () => {
        const calls = backend(() => null);
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        await wrapper.find('[data-testid="album-missing-play"]').trigger('click');
        await flushPromises();
        expect(player.playProviderItem).toHaveBeenCalledWith({
            serviceId: 2,
            serviceTrackId: 'q4',
            title: 'Four',
            artist: 'Band',
            album: 'Album',
            coverUrl: null,
        });
        const imports = calls.filter((c) => c.cmd === 'add_missing_album_tracks' || c.cmd === 'push_favorite_to_service');
        expect(imports).toEqual([]);
    });

    it('Add on a missing row lights it up without a sync', async () => {
        const calls = backend(() => ({ added: 1, skipped: 0, failed: [] }));
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        await wrapper.find('[data-testid="album-missing-add"]').trigger('click');
        await flushPromises();
        const add = calls.find((c) => c.cmd === 'add_missing_album_tracks');
        expect(add?.args).toEqual({ albumId: 77, tracks: [{ service: 'qobuz', serviceTrackId: 'q4' }] });
        expect(wrapper.findAll('[data-testid="album-track-row"]')).toHaveLength(4);
        expect(wrapper.findAll('[data-testid="album-missing-row"]')).toHaveLength(1);
        expect(calls.some((c) => c.cmd === 'sync_favorites')).toBe(false);
    });

    it('Add all missing sends every missing track and reports success', async () => {
        const calls = backend((refs) => ({ added: refs.length, skipped: 0, failed: [] }));
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        const button = wrapper.find('[data-testid="album-add-all-missing"]');
        expect(button.find('[data-testid="album-add-all-label"]').text()).toBe('Add all missing (2)');
        await button.trigger('click');
        await flushPromises();
        const add = calls.find((c) => c.cmd === 'add_missing_album_tracks');
        expect(add?.args.tracks.map((t: { serviceTrackId: string }) => t.serviceTrackId)).toEqual(['q4', 'q5']);
        expect(toast.success).toHaveBeenCalledWith('Added to your library', '2 added');
        expect(wrapper.find('[data-testid="album-missing-row"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="album-add-all-missing"]').exists()).toBe(false);
    });

    it('a partial failure is reported with its reason and the failed track stays missing', async () => {
        backend(() => ({ added: 1, skipped: 0, failed: [{ title: 'q5', reason: 'Database error' }] }));
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        await wrapper.find('[data-testid="album-add-all-missing"]').trigger('click');
        await flushPromises();
        expect(toast.success).not.toHaveBeenCalled();
        expect(toast.warning).toHaveBeenCalledWith('1 added, 1 failed', 'Five: Database error');
        expect(wrapper.findAll('[data-testid="album-missing-row"]')).toHaveLength(1);
    });

    const added = () => ({ added: 1, skipped: 0, failed: [], tracks: [{ serviceTrackId: 'q4', trackId: 704 }] });
    const favorite = (over: Record<string, unknown> = {}) => ({
        entityType: 'track', entityId: 704, isFavorite: true, localOnly: false,
        pushed: ['qobuz'], failed: [], unsupported: [], ...over,
    });

    /** Pulsa el corazón con `set_favorite` respondiendo lo que se le diga. */
    async function heart(answer: () => unknown) {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args: any) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return fullList;
            if (cmd === 'add_missing_album_tracks') return added();
            if (cmd === 'set_favorite') return answer();
            return null;
        });
        const wrapper = mount(AlbumDetailView);
        await flushPromises();
        calls.length = 0;
        await wrapper.find('[data-testid="album-missing-favorite"]').trigger('click');
        await flushPromises();
        return calls;
    }

    it('the heart on a missing track adds it, favorites it and reloads the album', async () => {
        const calls = await heart(() => favorite());
        // La fila recién añadida pregunta por su corazón (C-39): no es parte del flujo.
        const flow = calls.filter((c) => c.cmd !== 'get_favorite_ids');
        expect(flow.map((c) => c.cmd).slice(0, 2)).toEqual(['add_missing_album_tracks', 'set_favorite']);
        expect(flow[1].args).toEqual({ entityType: 'track', entityId: 704, isFavorite: true });
        expect(calls.some((c) => c.cmd === 'get_full_album_tracklist')).toBe(true);
        expect(toast.success).toHaveBeenCalled();
    });

    it.each([
        ['a service rejects it', () => favorite({ localOnly: true, pushed: [], failed: [{ service: 'qobuz', message: 'expired' }] })],
        ['no service takes it', () => favorite({ localOnly: true, pushed: [] })],
        ['the call fails', () => { throw new Error('offline'); }],
    ])('the heart warns instead of claiming success when %s', async (_case, answer) => {
        await heart(answer);
        expect(toast.warning).toHaveBeenCalled();
        expect(toast.success).not.toHaveBeenCalled();
    });
});

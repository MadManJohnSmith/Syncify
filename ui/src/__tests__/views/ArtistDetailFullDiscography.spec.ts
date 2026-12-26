/**
 * Discografía completa bajo pedido (2026-12-25): los álbumes propios se ven al
 * instante, los que faltan llegan después atenuados con su servicio, y se
 * pueden añadir sin esperar una sincronización.
 */
import { reactive } from 'vue';
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import ArtistDetailView from '@/views/ArtistDetailView.vue';
import { mockInvoke, resetMocks } from '../setup';

const route = reactive({ params: { id: '5' }, query: {} });
const push = vi.fn();

vi.mock('vue-router', () => ({
    useRoute: () => route,
    useRouter: () => ({ push, back: vi.fn(), replace: vi.fn() }),
}));

function artist(id: number, albums: { id: number; title: string }[]) {
    return {
        id,
        name: `Artist ${id}`,
        image_url: null,
        album_count: albums.length,
        tracks_total: 0,
        top_tracks: [],
        albums: albums.map((a) => ({ ...a, cover_url: null, release_year: 2000, track_count: 10 })),
    };
}

function release(title: string, id: string) {
    return {
        title, releaseYear: 2001, trackCount: 12, coverUrl: null, upc: null, explicit: false,
        service: 'tidal', serviceAlbumId: id,
    };
}

describe('ArtistDetailView — full discography on demand', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        route.params.id = '5';
    });

    const missing = () => ({ artistId: 5, releases: [release('Second', 't2')], error: null });

    it('shows owned albums first, then the missing releases dimmed with their service', async () => {
        let answer: (v: unknown) => void = () => {};
        mockInvoke((cmd) => {
            if (cmd === 'get_artist') return artist(5, [{ id: 1, title: 'First' }]);
            if (cmd === 'get_full_artist_discography') return new Promise((r) => { answer = r; });
            return null;
        });
        const wrapper = mount(ArtistDetailView);
        await flushPromises();
        expect(wrapper.find('[data-testid="artist-albums"] h4').text()).toBe('First');
        expect(wrapper.find('[data-testid="artist-discography-loading"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="artist-missing-release"]').exists()).toBe(false);

        answer(missing());
        await flushPromises();
        const rows = wrapper.findAll('[data-testid="artist-missing-release"]');
        expect(rows).toHaveLength(1);
        expect(rows[0].find('[data-testid="artist-missing-title"]').text()).toBe('Second');
        expect(rows[0].find('[data-testid="artist-missing-service"]').text()).toBe('Tidal');
        expect(rows[0].find('.opacity-55').exists()).toBe(true);
    });

    it.each([true, false])('shows the truncation note only when truncated is %s', async (truncated) => {
        mockInvoke((cmd) => {
            if (cmd === 'get_artist') return artist(5, [{ id: 1, title: 'Owned' }]);
            if (cmd === 'get_full_artist_discography') return { artistId: 5, releases: [], error: null, truncated };
            return null;
        });
        const wrapper = mount(ArtistDetailView);
        await flushPromises();
        expect(wrapper.find('[data-testid="artist-discography-truncated"]').exists()).toBe(truncated);
    });

    it('offline keeps the owned albums with a notice, and Retry forces a new lookup', async () => {
        const asked: boolean[] = [];
        mockInvoke((cmd, args: any) => {
            if (cmd === 'get_artist') return artist(5, [{ id: 1, title: 'First' }]);
            if (cmd === 'get_full_artist_discography') {
                asked.push(args.forceRefresh);
                return args.forceRefresh ? missing() : { artistId: 5, releases: [], error: 'qobuz: offline' };
            }
            return null;
        });
        const wrapper = mount(ArtistDetailView);
        await flushPromises();
        expect(wrapper.find('[data-testid="artist-albums"] h4').text()).toBe('First');
        expect(wrapper.find('[data-testid="artist-discography-notice"]').exists()).toBe(true);

        await wrapper.find('[data-testid="artist-discography-retry"]').trigger('click');
        await flushPromises();
        expect(asked).toEqual([false, true]);
        expect(wrapper.find('[data-testid="artist-discography-notice"]').exists()).toBe(false);
        expect(wrapper.findAll('[data-testid="artist-missing-release"]')).toHaveLength(1);
    });

    it('a late discography from the previous artist is discarded', async () => {
        const pending = new Map<number, (v: unknown) => void>();
        mockInvoke((cmd, args: any) => {
            if (cmd === 'get_artist') return artist(args.artistId, []);
            if (cmd === 'get_full_artist_discography') {
                return new Promise((r) => pending.set(args.artistId, r));
            }
            return null;
        });
        const wrapper = mount(ArtistDetailView);
        await flushPromises();
        route.params.id = '6';
        await flushPromises();
        pending.get(5)!(missing());
        await flushPromises();
        expect(wrapper.find('[data-testid="artist-missing-release"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="artist-discography-loading"]').exists()).toBe(true);
    });

    function library() {
        const calls: { cmd: string; args: any }[] = [];
        let added = false;
        mockInvoke((cmd, args: any) => {
            calls.push({ cmd, args });
            if (cmd === 'get_artist') {
                return artist(5, added ? [{ id: 1, title: 'First' }, { id: 9, title: 'Second' }] : [{ id: 1, title: 'First' }]);
            }
            if (cmd === 'get_full_artist_discography') {
                return added ? { artistId: 5, releases: [], error: null } : missing();
            }
            if (cmd === 'add_missing_artist_album') {
                added = true;
                return { albumId: 9, created: true };
            }
            return null;
        });
        return calls;
    }

    it('Add moves the release to the owned albums right away', async () => {
        const calls = library();
        const wrapper = mount(ArtistDetailView);
        await flushPromises();
        await wrapper.find('[data-testid="artist-missing-add"]').trigger('click');
        await flushPromises();
        const add = calls.find((c) => c.cmd === 'add_missing_artist_album');
        expect(add?.args).toEqual({ artistId: 5, service: 'tidal', serviceAlbumId: 't2' });
        expect(wrapper.findAll('[data-testid="artist-albums"] h4').map((h) => h.text())).toEqual(['First', 'Second']);
        expect(wrapper.find('[data-testid="artist-missing-release"]').exists()).toBe(false);
        expect(push).not.toHaveBeenCalled();
    });

    it('Add & open goes to the new album page', async () => {
        library();
        const wrapper = mount(ArtistDetailView);
        await flushPromises();
        await wrapper.find('[data-testid="artist-missing-open"]').trigger('click');
        await flushPromises();
        expect(push).toHaveBeenCalledWith({ name: 'AlbumDetail', params: { id: '9' } });
    });
});

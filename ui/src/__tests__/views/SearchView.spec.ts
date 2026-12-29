/**
 * SearchView.spec.ts
 * Tests for SearchView.vue (modal, R17) — download actions, playback and IPC payloads.
 *
 * The view renders through `<Teleport to="body">`, so its DOM lives in the
 * document, not inside the wrapper returned by `mount`.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import SearchView from '@/views/SearchView.vue';
import { mockInvoke, resetMocks } from '../setup';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';

const mockPush = vi.fn();
vi.mock('vue-router', () => ({
    useRouter: () => ({
        push: mockPush,
    }),
}));

const mockPlayerPlay = vi.fn().mockResolvedValue(undefined);
const mockCloseFullscreen = vi.fn();
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({
        play: mockPlayerPlay,
        closeFullscreen: mockCloseFullscreen,
    }),
}));

function modal() {
    return document.body.querySelector('[data-testid="search-modal"]') as HTMLElement;
}

describe('SearchView', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    afterEach(() => {
        document.body.innerHTML = '';
    });

    const mockSearchResults = {
        tracks: [
            { id: 501, title: 'Search Hit Track', artist_name: 'Search Hit Artist', album_name: 'Search Hit Album', duration_ms: 210000, isrc: 'US1234567890', cover_art_url: null }
        ],
        total: 1,
        offset: 0,
        limit: 50,
        has_more: false
    };

    async function openWithQuery(query: string) {
        const wrapper = mount(SearchView);
        await flushPromises();

        const input = modal().querySelector('input[type="text"]') as HTMLInputElement;
        vi.useFakeTimers();
        try {
            input.value = query;
            input.dispatchEvent(new Event('input'));
            await vi.advanceTimersByTimeAsync(600);
        } finally {
            vi.useRealTimers();
        }
        await flushPromises();

        return wrapper;
    }

    it('shows a search failure instead of "no results" when the query fails', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'search_tracks') throw new Error('Search backend unavailable');
            return null;
        });

        await openWithQuery('Boom');

        expect(document.body.querySelector('[data-testid="search-modal-error"]')).not.toBeNull();
        expect(modal().textContent).not.toContain('No results found');
    });

    it('plays track via usePlayer when clicking on track row in search results', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'search_tracks') return mockSearchResults;
            return null;
        });

        await openWithQuery('Search Hit');

        const trackRow = modal().querySelector('.cursor-pointer.group') as HTMLElement;
        expect(trackRow).not.toBeNull();
        trackRow.click();
        await flushPromises();

        expect(mockPlayerPlay).toHaveBeenCalledTimes(1);
        expect(mockPlayerPlay).toHaveBeenCalledWith({
            id: 501,
            title: 'Search Hit Track',
            artist: 'Search Hit Artist',
            album: 'Search Hit Album',
            coverUrl: null,
            durationMs: 210000,
        });
    });

    const twoResults = {
        ...mockSearchResults,
        tracks: [mockSearchResults.tracks[0], { ...mockSearchResults.tracks[0], id: 502, title: 'Second Hit' }],
        total: 2,
    };

    function press(key: string, extra: KeyboardEventInit = {}) {
        modal().querySelector('input')!.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, ...extra }));
    }

    function currentRow() {
        return [...modal().querySelectorAll('[data-testid="search-result-row"]')]
            .findIndex(row => row.querySelector('[role="option"]')?.getAttribute('aria-selected') === 'true');
    }

    it('moves the selection with the arrows and plays it with Enter (X-05)', async () => {
        mockInvoke((cmd) => (cmd === 'search_tracks' ? twoResults : null));
        const wrapper = await openWithQuery('Hit');
        expect(currentRow()).toBe(0);

        press('ArrowDown');
        press('ArrowDown');
        await flushPromises();
        expect(currentRow()).toBe(1);

        press('Enter');
        await flushPromises();
        expect(mockPlayerPlay).toHaveBeenCalledWith(expect.objectContaining({ id: 502 }));

        press('ArrowUp');
        await flushPromises();
        expect(currentRow()).toBe(0);
        wrapper.unmount();
    });

    it('shows the selection in Library with Shift+Enter, leaving the full player (C-45b, X-59)', async () => {
        mockInvoke((cmd) => (cmd === 'search_tracks' ? twoResults : null));
        const wrapper = await openWithQuery('Hit');

        press('Enter', { shiftKey: true });
        await flushPromises();

        expect(mockPlayerPlay).not.toHaveBeenCalled();
        expect(mockCloseFullscreen).toHaveBeenCalled();
        expect(mockPush).toHaveBeenCalledWith({ path: '/library', query: { track: '501' } });
        expect(wrapper.emitted('close')).toHaveLength(1);
        wrapper.unmount();
    });

    it('re-reads the shown results when the library changes (X-62)', async () => {
        let page = twoResults;
        mockInvoke((cmd) => (cmd === 'search_tracks' ? page : null));
        const wrapper = await openWithQuery('Hit');

        page = mockSearchResults;
        invalidateLibraryPages();
        await flushPromises();

        expect(modal().querySelectorAll('[data-testid="search-result-row"]')).toHaveLength(1);
        wrapper.unmount();
    });

    it('does not scroll the list on a background refresh, only on keyboard moves', async () => {
        const scrollIntoView = vi.fn();
        const original = Element.prototype.scrollIntoView;
        Element.prototype.scrollIntoView = scrollIntoView;
        mockInvoke((cmd) => (cmd === 'search_tracks' ? twoResults : null));
        const wrapper = await openWithQuery('Hit');

        invalidateLibraryPages('download');
        await flushPromises();
        expect(scrollIntoView).not.toHaveBeenCalled();

        press('ArrowDown');
        await flushPromises();
        expect(scrollIntoView).toHaveBeenCalledTimes(1);

        Element.prototype.scrollIntoView = original;
        wrapper.unmount();
    });

    it('C-39: el corazón de un resultado no lo reproduce', async () => {
        const sent: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'search_tracks') return mockSearchResults;
            if (cmd === 'get_favorite_ids') return [];
            if (cmd === 'set_favorite') {
                sent.push(args);
                return { entityType: 'track', entityId: 501, isFavorite: true, localOnly: false, pushed: ['qobuz'], failed: [], unsupported: [] };
            }
            return null;
        });
        await openWithQuery('Search Hit');
        const heart = modal().querySelector('[data-testid="search-result-row"] [data-testid="favorite-button"]') as HTMLElement;
        heart.click();
        await flushPromises();
        expect(sent).toEqual([{ entityType: 'track', entityId: 501, isFavorite: true }]);
        expect(mockPlayerPlay).not.toHaveBeenCalled();
    });

    const mockArtistsResult = {
        artists: [
            { artistId: 11, name: 'Miles Davis', imageUrl: null, trackCount: 48, albumCount: 14, collaborationCount: 0, accounts: [], services: [], dateAdded: null },
            { artistId: 12, name: 'Miles Davis Quintet', imageUrl: null, trackCount: 20, albumCount: 6, collaborationCount: 0, accounts: [], services: [], dateAdded: null },
        ],
        total: 2,
        offset: 0,
        limit: 6,
        hasMore: false,
    };

    const mockAlbumsResult = {
        albums: [
            { albumId: 21, title: 'Kind of Blue', artistName: 'Miles Davis', releaseYear: 1959, trackCount: 5, downloadedCount: 5, queuedCount: 0, downloadingCount: 0, failedCount: 0, notDownloadedCount: 0, coverage: 1, accounts: [], services: [], dateAdded: null, coverArtUrl: null },
            { albumId: 22, title: 'Bitches Brew', artistName: 'Miles Davis', releaseYear: 1970, trackCount: 6, downloadedCount: 6, queuedCount: 0, downloadingCount: 0, failedCount: 0, notDownloadedCount: 0, coverage: 1, accounts: [], services: [], dateAdded: null, coverArtUrl: null },
        ],
        total: 2,
        offset: 0,
        limit: 6,
        hasMore: false,
    };

    it('renders grouped local Artists, Albums, and Tracks and hides empty sections', async () => {
        const seenQueries: Record<string, unknown> = {};
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library_artists') {
                seenQueries.artists = args;
                return mockArtistsResult;
            }
            if (cmd === 'query_library_albums') {
                seenQueries.albums = args;
                return { albums: [], total: 0, offset: 0, limit: 6, hasMore: false };
            }
            if (cmd === 'search_tracks') {
                seenQueries.tracks = args;
                return mockSearchResults;
            }
            return null;
        });

        const wrapper = await openWithQuery('Miles');

        expect(seenQueries.artists).toMatchObject({ query: { text: 'Miles', offset: 0, limit: 6 } });
        expect(seenQueries.albums).toMatchObject({ query: { text: 'Miles', offset: 0, limit: 6 } });
        expect(modal().querySelectorAll('[data-testid="search-artist-chip"]')).toHaveLength(2);
        expect(modal().querySelector('[data-testid="search-section-albums"]')).toBeNull();
        expect(modal().querySelectorAll('[data-testid="search-result-row"]')).toHaveLength(1);
        wrapper.unmount();
    });

    it('navigates to ArtistDetail and AlbumDetail on click and closes the modal', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library_artists') return mockArtistsResult;
            if (cmd === 'query_library_albums') return mockAlbumsResult;
            if (cmd === 'search_tracks') return mockSearchResults;
            return null;
        });

        const wrapper1 = await openWithQuery('Miles');
        (modal().querySelector('[data-testid="search-artist-chip"]') as HTMLButtonElement).click();
        await flushPromises();

        expect(mockCloseFullscreen).toHaveBeenCalled();
        expect(mockPush).toHaveBeenCalledWith({ name: 'ArtistDetail', params: { id: '11' } });
        expect(wrapper1.emitted('close')).toHaveLength(1);
        wrapper1.unmount();

        vi.clearAllMocks();
        const wrapper2 = await openWithQuery('Miles');
        (modal().querySelector('[data-testid="search-album-card"]') as HTMLButtonElement).click();
        await flushPromises();

        expect(mockCloseFullscreen).toHaveBeenCalled();
        expect(mockPush).toHaveBeenCalledWith({ name: 'AlbumDetail', params: { id: '21' } });
        expect(wrapper2.emitted('close')).toHaveLength(1);
        wrapper2.unmount();
    });

    it('navigates uniformly across Artists, Albums, and Tracks with arrow keys, Enter, and Shift+Enter', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library_artists') return { ...mockArtistsResult, artists: [mockArtistsResult.artists[0]], total: 1 };
            if (cmd === 'query_library_albums') return { ...mockAlbumsResult, albums: [mockAlbumsResult.albums[0]], total: 1 };
            if (cmd === 'search_tracks') return mockSearchResults;
            return null;
        });

        const wrapper = await openWithQuery('Miles');

        // Index 0 = first artist
        const artistChip = modal().querySelector('[data-testid="search-artist-chip"]') as HTMLElement;
        expect(artistChip.getAttribute('aria-selected')).toBe('true');

        // Enter on artist opens ArtistDetail
        press('Enter');
        await flushPromises();
        expect(mockPush).toHaveBeenCalledWith({ name: 'ArtistDetail', params: { id: '11' } });
        expect(wrapper.emitted('close')).toHaveLength(1);

        // ArrowDown moves to index 1 = first album
        vi.clearAllMocks();
        press('ArrowDown');
        await flushPromises();
        const albumCard = modal().querySelector('[data-testid="search-album-card"]') as HTMLElement;
        expect(albumCard.getAttribute('aria-selected')).toBe('true');

        press('Enter');
        await flushPromises();
        expect(mockPush).toHaveBeenCalledWith({ name: 'AlbumDetail', params: { id: '21' } });

        // ArrowDown moves to index 2 = first track
        vi.clearAllMocks();
        press('ArrowDown');
        await flushPromises();
        expect(currentRow()).toBe(0);

        press('Enter', { shiftKey: true });
        await flushPromises();
        expect(mockPush).toHaveBeenCalledWith({ path: '/library', query: { track: '501' } });
        expect(mockPlayerPlay).not.toHaveBeenCalled();

        press('Enter');
        await flushPromises();
        expect(mockPlayerPlay).toHaveBeenCalledWith(expect.objectContaining({ id: 501 }));
        wrapper.unmount();
    });

    it('keeps successful entity sections visible with an inline notice when one section fails', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library_artists') throw new Error('Artists FTS timeout');
            if (cmd === 'query_library_albums') return mockAlbumsResult;
            if (cmd === 'search_tracks') return mockSearchResults;
            return null;
        });

        const wrapper = await openWithQuery('Miles');

        expect(modal().querySelector('[data-testid="search-modal-error"]')).toBeNull();
        expect(modal().querySelector('[data-testid="search-artists-error"]')).not.toBeNull();
        expect(modal().querySelectorAll('[data-testid="search-album-card"]')).toHaveLength(2);
        expect(modal().querySelectorAll('[data-testid="search-result-row"]')).toHaveLength(1);
        wrapper.unmount();
    });

    it('ignores stale responses from an earlier parallel search query', async () => {
        let resolveSlowArtists!: (value: unknown) => void;
        let resolveSlowAlbums!: (value: unknown) => void;
        let resolveSlowTracks!: (value: unknown) => void;
        let callIndex = 0;

        mockInvoke((cmd) => {
            if (cmd === 'query_library_artists') {
                callIndex += 1;
                if (callIndex === 1) return new Promise((resolve) => { resolveSlowArtists = resolve; });
                return { ...mockArtistsResult, artists: [{ ...mockArtistsResult.artists[0], artistId: 99, name: 'Fresh Artist' }], total: 1 };
            }
            if (cmd === 'query_library_albums') {
                if (!resolveSlowAlbums) return new Promise((resolve) => { resolveSlowAlbums = resolve; });
                return { albums: [], total: 0, offset: 0, limit: 6, hasMore: false };
            }
            if (cmd === 'search_tracks') {
                if (!resolveSlowTracks) return new Promise((resolve) => { resolveSlowTracks = resolve; });
                return { tracks: [], total: 0, offset: 0, limit: 50, has_more: false };
            }
            return null;
        });

        const wrapper = mount(SearchView);
        await flushPromises();
        const input = modal().querySelector('input[type="text"]') as HTMLInputElement;

        vi.useFakeTimers();
        try {
            input.value = 'Old Query';
            input.dispatchEvent(new Event('input'));
            await vi.advanceTimersByTimeAsync(600);

            input.value = 'Fresh Query';
            input.dispatchEvent(new Event('input'));
            await vi.advanceTimersByTimeAsync(600);
        } finally {
            vi.useRealTimers();
        }
        await flushPromises();

        // Now resolve the slower first query; it must NOT overwrite the newer results.
        resolveSlowArtists(mockArtistsResult);
        resolveSlowAlbums(mockAlbumsResult);
        resolveSlowTracks(mockSearchResults);
        await flushPromises();

        const chips = modal().querySelectorAll('[data-testid="search-artist-chip"]');
        expect(chips).toHaveLength(1);
        expect(chips[0]?.textContent?.includes('Fresh Artist')).toBe(true);
        expect(modal().querySelector('[data-testid="search-section-albums"]')).toBeNull();
        expect(modal().querySelector('[data-testid="search-section-tracks"]')).toBeNull();
        wrapper.unmount();
    });
});

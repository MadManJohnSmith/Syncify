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
import { useToast } from '@/composables/useToast';
import { mockInvoke, resetMocks } from '../setup';
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation';

const mockPush = vi.fn();
vi.mock('vue-router', () => ({
    useRouter: () => ({
        push: mockPush,
    }),
}));

const mockPlayerPlay = vi.fn().mockResolvedValue(undefined);
const mockPlayProviderItem = vi.fn().mockResolvedValue(undefined);
const mockEnqueueProvider = vi.fn().mockResolvedValue('queued');
const mockCloseFullscreen = vi.fn();
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({
        play: mockPlayerPlay,
        playProviderItem: mockPlayProviderItem,
        enqueueProvider: mockEnqueueProvider,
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
        for (const toast of [...useToast().toasts.value]) useToast().dismiss(toast.id);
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
        const thirtyResults = {
            tracks: Array.from({ length: 30 }, (_, i) => ({
                id: 600 + i,
                title: `Hit Track ${i + 1}`,
                artist_name: 'Hit Artist',
                album_name: 'Hit Album',
                duration_ms: 180000,
                cover_art_url: null,
            })),
            total: 30,
            offset: 0,
            limit: 50,
            has_more: false,
        };
        mockInvoke((cmd) => (cmd === 'search_tracks' ? thirtyResults : null));
        const wrapper = await openWithQuery('Hit');
        const body = modal().querySelector('.page-body') as HTMLElement;
        Object.defineProperty(body, 'clientHeight', { value: 200, configurable: true });
        body.scrollTop = 0;

        invalidateLibraryPages('download');
        await flushPromises();
        expect(body.scrollTop).toBe(0);

        for (let i = 0; i < 6; i++) {
            press('ArrowDown');
        }
        await flushPromises();
        expect(body.scrollTop).toBeGreaterThan(0);

        wrapper.unmount();
    });

    it('virtualizes 10 pages (500 tracks) so mounted DOM rows stay bounded', async () => {
        const total = 500;
        mockInvoke((cmd, args) => {
            if (cmd === 'search_tracks') {
                const offset = Number((args as Record<string, unknown>)?.offset ?? 0);
                const limit = Number((args as Record<string, unknown>)?.limit ?? 50);
                const count = Math.max(0, Math.min(limit, total - offset));
                return {
                    tracks: Array.from({ length: count }, (_, idx) => ({
                        id: offset + idx + 1,
                        title: `Track ${offset + idx + 1}`,
                        artist_name: 'Artist',
                        album_name: 'Album',
                        duration_ms: 180000,
                        cover_art_url: null,
                    })),
                    total,
                    offset,
                    limit,
                    has_more: offset + count < total,
                };
            }
            return null;
        });

        const wrapper = await openWithQuery('Track');
        const body = modal().querySelector('.page-body') as HTMLElement;
        Object.defineProperty(body, 'clientHeight', { value: 520, configurable: true });

        // Load 9 additional 50-track pages (10 pages = 500 tracks total) via bottom scroll threshold
        for (let page = 1; page < 10; page++) {
            const loaded = page * 50;
            const totalHeight = loaded * 56;
            Object.defineProperty(body, 'scrollHeight', { value: totalHeight, configurable: true });
            body.scrollTop = totalHeight - 520 - 100;
            body.dispatchEvent(new Event('scroll'));
            await flushPromises();
        }

        const countHeader = modal().querySelector('[data-testid="search-tracks-count"]')?.textContent ?? '';
        expect(countHeader.includes('500')).toBe(true);
        const mountedRows = modal().querySelectorAll('[data-testid="search-result-row"]').length;
        expect(mountedRows).toBeGreaterThan(0);
        expect(mountedRows).toBeLessThan(40);
        wrapper.unmount();
    });

    it('navigates virtualized rows with ArrowDown/ArrowUp via offset math without document.querySelectorAll', async () => {
        const total = 80;
        mockInvoke((cmd, args) => {
            if (cmd === 'search_tracks') {
                const offset = Number((args as Record<string, unknown>)?.offset ?? 0);
                const limit = Number((args as Record<string, unknown>)?.limit ?? 50);
                const count = Math.max(0, Math.min(limit, total - offset));
                return {
                    tracks: Array.from({ length: count }, (_, idx) => ({
                        id: offset + idx + 1,
                        title: `Row ${offset + idx + 1}`,
                        artist_name: 'Artist',
                        album_name: 'Album',
                        duration_ms: 200000,
                        cover_art_url: null,
                    })),
                    total,
                    offset,
                    limit,
                    has_more: offset + count < total,
                };
            }
            return null;
        });

        const wrapper = await openWithQuery('Row');
        const body = modal().querySelector('.page-body') as HTMLElement;
        Object.defineProperty(body, 'clientHeight', { value: 224, configurable: true }); // 4 cozy rows (56px each)
        body.scrollTop = 0;

        const input = modal().querySelector('[data-testid="search-modal-input"]') as HTMLInputElement;
        const qsaSpy = vi.spyOn(document, 'querySelectorAll');

        // Move down 10 rows (past viewport height)
        for (let i = 0; i < 10; i++) {
            press('ArrowDown');
        }
        await flushPromises();

        expect(qsaSpy).not.toHaveBeenCalled();
        // Row 10 bottom = 11 * 56 = 616; viewport = 224 => scrollTop = 392
        expect(body.scrollTop).toBe(11 * 56 - 224);

        const activeDownId = input.getAttribute('aria-activedescendant')!;
        const activeDownEl = document.getElementById(activeDownId);
        expect(activeDownEl?.getAttribute('role')).toBe('option');
        expect(activeDownEl?.getAttribute('aria-selected')).toBe('true');

        // Move back up 8 rows (to index 2, above current scrollTop 392)
        for (let i = 0; i < 8; i++) {
            press('ArrowUp');
        }
        await flushPromises();

        expect(qsaSpy).not.toHaveBeenCalled();
        // Row 2 top = 2 * 56 = 112
        expect(body.scrollTop).toBe(2 * 56);

        const activeUpId = input.getAttribute('aria-activedescendant')!;
        const activeUpEl = document.getElementById(activeUpId);
        expect(activeUpEl?.getAttribute('role')).toBe('option');
        expect(activeUpEl?.getAttribute('aria-selected')).toBe('true');

        qsaSpy.mockRestore();
        wrapper.unmount();
    });

    it('measures the track window from below the artist and album sections', async () => {
        mockInvoke((cmd) => (cmd === 'search_tracks'
            ? {
                tracks: Array.from({ length: 50 }, (_, i) => ({ id: i + 1, title: `Track ${i + 1}`, duration_ms: 1000 })),
                total: 50,
                offset: 0,
                limit: 50,
                has_more: false,
            }
            : null));
        const wrapper = await openWithQuery('Track');
        const body = modal().querySelector('.page-body') as HTMLElement;
        const list = modal().querySelector('[data-testid="search-section-tracks"] .rounded-lg') as HTMLElement;
        Object.defineProperty(body, 'clientHeight', { value: 224, configurable: true });
        Object.defineProperty(body, 'scrollHeight', { value: 600 + 50 * 56, configurable: true });
        Object.defineProperty(list, 'offsetTop', { value: 600, configurable: true });

        // Row 20 is the first one on screen: it and its overscan are mounted.
        body.scrollTop = 600 + 20 * 56;
        body.dispatchEvent(new Event('scroll'));
        await flushPromises();
        const titles = Array.from(modal().querySelectorAll('[data-testid="search-result-row"]')).map(r => r.textContent ?? '');
        expect(titles[0]).toMatch(/Track 15(?!\d)/);
        expect(titles).toHaveLength(6 + 4 + 6);

        // The keyboard brings the selected row fully into view, header included.
        press('ArrowDown');
        await flushPromises();
        expect(body.scrollTop).toBe(600 + 56);
        wrapper.unmount();
    });

    it('re-reads the rows a capped refresh skipped once they show', async () => {
        const total = 250;
        let removed = 0;
        const offsets: number[] = [];
        mockInvoke((cmd, args) => {
            if (cmd !== 'search_tracks') return null;
            const { offset = 0, limit = 50 } = (args ?? {}) as { offset?: number; limit?: number };
            offsets.push(offset);
            const all = Array.from({ length: total }, (_, i) => i + 1).filter(id => id !== removed);
            const page = all.slice(offset, offset + limit);
            return {
                tracks: page.map(id => ({ id, title: `Track ${id}`, duration_ms: 1000 })),
                total: all.length,
                offset,
                limit,
                has_more: offset + page.length < all.length,
            };
        });
        const wrapper = await openWithQuery('Track');
        const body = modal().querySelector('.page-body') as HTMLElement;
        Object.defineProperty(body, 'clientHeight', { value: 520, configurable: true });
        const scrollTo = async (top: number, loaded: number) => {
            Object.defineProperty(body, 'scrollHeight', { value: loaded * 56, configurable: true });
            body.scrollTop = top;
            body.dispatchEvent(new Event('scroll'));
            await flushPromises();
        };
        for (let loaded = 50; loaded < total; loaded += 50) await scrollTo(loaded * 56 - 620, loaded);
        await scrollTo(150 * 56, total);

        // Track 5 goes away while the list shows rows around 150.
        removed = 5;
        invalidateLibraryPages('sync');
        await flushPromises();
        offsets.length = 0;
        await scrollTo(0, total);

        const rows = Array.from(modal().querySelectorAll('[data-testid="search-result-row"]')).map(r => r.textContent ?? '');
        expect(offsets).toEqual([0]);
        expect(rows.some(text => /Track 4(?!\d)/.test(text))).toBe(true);
        expect(rows.some(text => /Track 5(?!\d)/.test(text))).toBe(false);
        wrapper.unmount();
    });

    it('bounds refreshResults to a capped window around the active scroll position', async () => {
        const total = 500;
        const searchCalls: Array<{ offset: number; limit: number }> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'search_tracks') {
                const rec = (args as Record<string, unknown>) ?? {};
                const offset = Number(rec.offset ?? 0);
                const limit = Number(rec.limit ?? 50);
                searchCalls.push({ offset, limit });
                const count = Math.max(0, Math.min(limit, total - offset));
                return {
                    tracks: Array.from({ length: count }, (_, idx) => ({
                        id: offset + idx + 1,
                        title: `Track ${offset + idx + 1}`,
                        artist_name: 'Artist',
                        album_name: 'Album',
                        duration_ms: 180000,
                        cover_art_url: null,
                    })),
                    total,
                    offset,
                    limit,
                    has_more: offset + count < total,
                };
            }
            return null;
        });

        const wrapper = await openWithQuery('Track');
        const body = modal().querySelector('.page-body') as HTMLElement;
        Object.defineProperty(body, 'clientHeight', { value: 520, configurable: true });

        // Load 5 pages (250 tracks)
        for (let page = 1; page < 5; page++) {
            const totalHeight = page * 50 * 56;
            Object.defineProperty(body, 'scrollHeight', { value: totalHeight, configurable: true });
            body.scrollTop = totalHeight - 520 - 100;
            body.dispatchEvent(new Event('scroll'));
            await flushPromises();
        }

        // Scroll to around track index 150
        Object.defineProperty(body, 'scrollHeight', { value: 250 * 56, configurable: true });
        body.scrollTop = 150 * 56;
        body.dispatchEvent(new Event('scroll'));
        await flushPromises();

        searchCalls.length = 0;
        invalidateLibraryPages('sync');
        await flushPromises();

        expect(searchCalls).toHaveLength(1);
        expect(searchCalls[0].limit).toBeLessThanOrEqual(100);
        expect(searchCalls[0].offset).toBeGreaterThan(0);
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

    function makeArtists(startId: number, count: number) {
        return Array.from({ length: count }, (_, i) => ({
            artistId: startId + i,
            name: `Miles Artist ${startId + i}`,
            imageUrl: null,
            trackCount: 10,
            albumCount: 3,
            collaborationCount: 0,
            accounts: [],
            services: [],
            dateAdded: null,
        }));
    }

    function makeAlbums(startId: number, count: number) {
        return Array.from({ length: count }, (_, i) => ({
            albumId: startId + i,
            title: `Miles Album ${startId + i}`,
            artistName: 'Miles Davis',
            releaseYear: 1960 + i,
            trackCount: 5,
            downloadedCount: 5,
            queuedCount: 0,
            downloadingCount: 0,
            failedCount: 0,
            notDownloadedCount: 0,
            coverage: 1,
            accounts: [],
            services: [],
            dateAdded: null,
            coverArtUrl: null,
        }));
    }

    it('loads more local artists and albums inline, deduplicates by ID, and hides buttons once complete', async () => {
        const artistCalls: Array<{ offset: number; limit: number }> = [];
        const albumCalls: Array<{ offset: number; limit: number }> = [];

        mockInvoke((cmd, args) => {
            const q = ((args as Record<string, unknown>)?.query ?? {}) as { offset?: number; limit?: number };
            if (cmd === 'query_library_artists') {
                const offset = Number(q.offset ?? 0);
                const limit = Number(q.limit ?? 6);
                artistCalls.push({ offset, limit });
                if (offset === 0) {
                    return { artists: makeArtists(1, 6), total: 8, offset: 0, limit: 6, hasMore: true };
                }
                // Include one duplicate ID (6) alongside 2 new IDs (7, 8)
                return { artists: [...makeArtists(6, 1), ...makeArtists(7, 2)], total: 8, offset, limit, hasMore: false };
            }
            if (cmd === 'query_library_albums') {
                const offset = Number(q.offset ?? 0);
                const limit = Number(q.limit ?? 6);
                albumCalls.push({ offset, limit });
                if (offset === 0) {
                    return { albums: makeAlbums(101, 6), total: 9, offset: 0, limit: 6, hasMore: true };
                }
                // Include one duplicate ID (106) alongside 3 new IDs (107, 108, 109)
                return { albums: [...makeAlbums(106, 1), ...makeAlbums(107, 3)], total: 9, offset, limit, hasMore: false };
            }
            if (cmd === 'search_tracks') return mockSearchResults;
            return null;
        });

        const wrapper = await openWithQuery('Miles');

        // Initial page size stays at 6
        expect(modal().querySelectorAll('[data-testid="search-artist-chip"]')).toHaveLength(6);
        expect(modal().querySelector('[data-testid="search-artists-count"]')?.textContent?.includes('6 of 8')).toBe(true);
        const artistsLoadMore = modal().querySelector('[data-testid="search-artists-load-more"]') as HTMLButtonElement;
        expect(artistsLoadMore).not.toBeNull();
        expect(artistsLoadMore.textContent?.includes('2 left')).toBe(true);

        expect(modal().querySelectorAll('[data-testid="search-album-card"]')).toHaveLength(6);
        expect(modal().querySelector('[data-testid="search-albums-count"]')?.textContent?.includes('6 of 9')).toBe(true);
        const albumsLoadMore = modal().querySelector('[data-testid="search-albums-load-more"]') as HTMLButtonElement;
        expect(albumsLoadMore).not.toBeNull();
        expect(albumsLoadMore.textContent?.includes('3 left')).toBe(true);

        // Expand artists
        artistsLoadMore.click();
        await flushPromises();
        expect(artistCalls).toEqual([{ offset: 0, limit: 6 }, { offset: 6, limit: 6 }]);
        expect(modal().querySelectorAll('[data-testid="search-artist-chip"]')).toHaveLength(8);
        expect(modal().querySelector('[data-testid="search-artists-count"]')?.textContent?.includes('(8)')).toBe(true);
        expect(modal().querySelector('[data-testid="search-artists-load-more"]')).toBeNull();
        expect(modal().querySelector('[data-testid="search-artists-view-all"]')).toBeNull();

        // Expand albums
        albumsLoadMore.click();
        await flushPromises();
        expect(albumCalls).toEqual([{ offset: 0, limit: 6 }, { offset: 6, limit: 6 }]);
        expect(modal().querySelectorAll('[data-testid="search-album-card"]')).toHaveLength(9);
        expect(modal().querySelector('[data-testid="search-albums-count"]')?.textContent?.includes('(9)')).toBe(true);
        expect(modal().querySelector('[data-testid="search-albums-load-more"]')).toBeNull();
        expect(modal().querySelector('[data-testid="search-albums-view-all"]')).toBeNull();

        wrapper.unmount();
    });

    it('opens filtered /library/artists and /library/albums views from View all in Library links and closes modal', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library_artists') {
                return { artists: makeArtists(1, 6), total: 42, offset: 0, limit: 6, hasMore: true };
            }
            if (cmd === 'query_library_albums') {
                return { albums: makeAlbums(101, 6), total: 18, offset: 0, limit: 6, hasMore: true };
            }
            if (cmd === 'search_tracks') return mockSearchResults;
            return null;
        });

        const wrapper1 = await openWithQuery('Miles');
        const viewAllArtists = modal().querySelector('[data-testid="search-artists-view-all"]') as HTMLButtonElement;
        expect(viewAllArtists).not.toBeNull();
        viewAllArtists.click();
        await flushPromises();

        expect(mockCloseFullscreen).toHaveBeenCalled();
        expect(mockPush).toHaveBeenCalledWith({ path: '/library/artists', query: { q: 'Miles' } });
        expect(wrapper1.emitted('close')).toHaveLength(1);
        wrapper1.unmount();

        vi.clearAllMocks();
        const wrapper2 = await openWithQuery('Miles');
        const viewAllAlbums = modal().querySelector('[data-testid="search-albums-view-all"]') as HTMLButtonElement;
        expect(viewAllAlbums).not.toBeNull();
        viewAllAlbums.click();
        await flushPromises();

        expect(mockCloseFullscreen).toHaveBeenCalled();
        expect(mockPush).toHaveBeenCalledWith({ path: '/library/albums', query: { q: 'Miles' } });
        expect(wrapper2.emitted('close')).toHaveLength(1);
        wrapper2.unmount();
    });

    it('normalizes local and catalog search errors with formatActionError without Error: prefixes or stack frames', async () => {
        const stackyError = new Error('Artists FTS timeout\n    at query_library_artists (search.rs:42)\nstack backtrace:\n0: frame');
        mockInvoke((cmd) => {
            if (cmd === 'query_library_artists') throw stackyError;
            if (cmd === 'query_library_albums') return mockAlbumsResult;
            if (cmd === 'search_tracks') return mockSearchResults;
            if (cmd === 'catalog_search') {
                throw new Error('Catalog gateway timed out\n    at catalog_search (gateway.rs:91)');
            }
            return null;
        });

        const wrapper = await openWithQuery('Miles');
        const artistsBannerText = modal().querySelector('[data-testid="search-artists-error"]')?.textContent ?? '';
        expect(artistsBannerText.includes('Artists FTS timeout')).toBe(true);
        expect(artistsBannerText.includes('Error:')).toBe(false);
        expect(artistsBannerText.includes('at query_library_artists')).toBe(false);
        expect(artistsBannerText.includes('stack backtrace')).toBe(false);

        // Switch to Providers tab and check normalized catalog error
        const providersTab = modal().querySelector('[data-testid="search-tab-providers"]') as HTMLButtonElement;
        providersTab.click();
        await flushPromises();

        const catalogErrorText = modal().querySelector('[data-testid="catalog-search-error"]')?.textContent ?? '';
        expect(catalogErrorText.includes('Catalog gateway timed out')).toBe(true);
        expect(catalogErrorText.includes('Error:')).toBe(false);
        expect(catalogErrorText.includes('at catalog_search')).toBe(false);

        wrapper.unmount();
    });

    it('supports ArrowDown, ArrowUp, and Enter keyboard navigation on the Providers tab and detail views', async () => {
        const catalogTrack1 = {
            id: 'q-t1',
            title: 'So What',
            artist: 'Miles Davis',
            album: 'Kind of Blue',
            isrc: 'US111',
            duration_ms: 562000,
            bit_depth: 24,
            sample_rate: 96,
        };
        const catalogAlbum1 = {
            id: 'q-a1',
            title: 'Kind of Blue',
            artist: 'Miles Davis',
            track_count: 5,
            released_at: null,
            cover_url: null,
        };
        const catalogArtist1 = {
            id: 'q-ar1',
            name: 'Miles Davis',
            image_url: null,
            album_count: 14,
        };

        mockInvoke((cmd) => {
            if (cmd === 'catalog_search') {
                return {
                    query: 'Miles',
                    page: { offset: 0, limit: 20 },
                    providers: [
                        {
                            provider: 'qobuz',
                            service_id: 2,
                            account_id: 7,
                            supports_playback: true,
                            supports_download: true,
                            tracks: { page: { items: [catalogTrack1], total: 1, offset: 0, limit: 20 } },
                            albums: { page: { items: [catalogAlbum1], total: 1, offset: 0, limit: 20 } },
                            artists: { page: { items: [catalogArtist1], total: 1, offset: 0, limit: 20 } },
                        },
                    ],
                };
            }
            if (cmd === 'catalog_album_tracks') {
                return { page: { items: [catalogTrack1], total: 1, offset: 0, limit: 100 } };
            }
            if (cmd === 'catalog_artist_albums') {
                return { page: { items: [catalogAlbum1], total: 1, offset: 0, limit: 100 } };
            }
            return null;
        });

        const wrapper = mount(SearchView);
        await flushPromises();
        (modal().querySelector('[data-testid="search-tab-providers"]') as HTMLButtonElement).click();
        await flushPromises();

        // Footer shows active keyboard hints on Providers tab
        expect(modal().textContent?.includes('↑↓ to select · Enter to open or play')).toBe(true);

        const input = modal().querySelector('[data-testid="search-modal-input"]') as HTMLInputElement;
        vi.useFakeTimers();
        try {
            input.value = 'Miles';
            input.dispatchEvent(new Event('input'));
            await vi.advanceTimersByTimeAsync(600);
        } finally {
            vi.useRealTimers();
        }
        await flushPromises();

        // Index 0 = first catalog track
        const trackEl = modal().querySelector('[data-testid="catalog-track"]') as HTMLElement;
        expect(trackEl.getAttribute('aria-selected')).toBe('true');

        // Enter plays catalog track
        press('Enter');
        await flushPromises();
        expect(mockPlayProviderItem).toHaveBeenCalledWith(expect.objectContaining({
            serviceId: 2,
            serviceTrackId: 'q-t1',
            title: 'So What',
        }));

        // ArrowDown moves to index 1 = catalog album
        press('ArrowDown');
        await flushPromises();
        const albumEl = modal().querySelector('[data-testid="catalog-album"]') as HTMLElement;
        expect(albumEl.getAttribute('aria-selected')).toBe('true');

        // ArrowDown moves to index 2 = catalog artist
        press('ArrowDown');
        await flushPromises();
        const artistEl = modal().querySelector('[data-testid="catalog-artist"]') as HTMLElement;
        expect(artistEl.getAttribute('aria-selected')).toBe('true');

        // Enter opens artist detail; then Enter opens album detail; then Enter plays track from detail
        press('Enter');
        await flushPromises();
        const detailAlbumEl = modal().querySelector('[data-testid="catalog-detail-album"]') as HTMLElement;
        expect(detailAlbumEl).not.toBeNull();
        expect(detailAlbumEl.getAttribute('aria-selected')).toBe('true');

        press('Enter');
        await flushPromises();
        const detailTrackEl = modal().querySelector('[data-testid="catalog-detail-track"]') as HTMLElement;
        expect(detailTrackEl).not.toBeNull();
        expect(detailTrackEl.getAttribute('aria-selected')).toBe('true');

        mockPlayProviderItem.mockClear();
        press('Enter');
        await flushPromises();
        expect(mockPlayProviderItem).toHaveBeenCalledWith(expect.objectContaining({
            serviceId: 2,
            serviceTrackId: 'q-t1',
        }));

        // Catalog playback error toast uses formatActionError (no Error: prefix or stack frames)
        mockPlayProviderItem.mockRejectedValueOnce(new Error('Stream URL expired\n    at play_provider_item (player.rs:77)'));
        press('Enter');
        await flushPromises();
        const errorToast = useToast().toasts.value.find(t => t.type === 'error');
        expect(errorToast?.description?.includes('Stream URL expired')).toBe(true);
        expect(errorToast?.description?.includes('Error:')).toBe(false);
        expect(errorToast?.description?.includes('at play_provider_item')).toBe(false);

        wrapper.unmount();
    });
});

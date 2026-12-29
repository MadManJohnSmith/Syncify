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
});

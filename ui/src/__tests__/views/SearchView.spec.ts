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

vi.mock('vue-router', () => ({
    useRouter: () => ({
        push: vi.fn(),
    }),
}));

const mockPlayerPlay = vi.fn().mockResolvedValue(undefined);
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({
        play: mockPlayerPlay,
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
        input.value = query;
        input.dispatchEvent(new Event('input'));
        await new Promise(r => setTimeout(r, 600));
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
        });
    });
});
/**
 * PlaylistViewDuplicates.spec.ts
 *
 * #75: la ficha muestra los casi duplicados (mismo nombre, >= 90 % Jaccard)
 * con el diff de pistas y solo fusiona con una decisión manual.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import PlaylistView from '@/views/PlaylistView.vue';
import { mockInvoke, resetMocks } from '../setup';

const PLAYLIST = {
    id: 1,
    name: 'Workout',
    track_count: 20,
    account_id: 1,
    service_name: 'spotify',
    is_smart: false,
};

const PAGE = { tracks: [], total: 0, offset: 0, limit: 100, has_more: false };

function candidate(status: 'possible_duplicate' | 'merged') {
    return {
        review_id: 7,
        playlist_id: 1,
        other_playlist_id: 2,
        other_playlist_name: 'workout (copy)',
        other_service_name: 'qobuz',
        other_account_name: 'Qobuz',
        status,
        shared_tracks: 19,
        union_tracks: 21,
        similarity_permille: 904,
        only_in_playlist: [{ track_id: 10, title: 'Only Here', artist_name: 'Artist A' }],
        only_in_other: [{ track_id: 30, title: 'Only There', artist_name: null }],
        detected_at: '2026-11-28 10:00:00',
        decided_at: status === 'merged' ? '2026-11-28 10:05:00' : null,
    };
}

function bodyElement(testId: string): HTMLElement | null {
    return document.body.querySelector(`[data-testid="${testId}"]`);
}

async function selectWorkout(wrapper: any) {
    await flushPromises();
    const item = wrapper.findAll('.group').find((el: any) => el.text().includes('Workout'));
    expect(item).toBeDefined();
    await item!.trigger('click');
    await flushPromises();
}

describe('PlaylistView near-duplicates (#75)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('shows the diff and merges only after an explicit decision', async () => {
        let status: 'possible_duplicate' | 'merged' = 'possible_duplicate';
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_playlists') return [PLAYLIST];
            if (cmd === 'get_local_playlist_tracks') return PAGE;
            if (cmd === 'get_playlist_duplicates') return [candidate(status)];
            if (cmd === 'resolve_playlist_duplicate') {
                status = 'merged';
                return [candidate(status)];
            }
            return null;
        });

        const wrapper = mount(PlaylistView);
        await selectWorkout(wrapper);

        expect(calls.find(call => call.cmd === 'get_playlist_duplicates')?.args).toEqual({ playlistId: 1 });
        const banner = wrapper.find('[data-testid="playlist-duplicate-banner"]');
        expect(banner.exists()).toBe(true);
        expect(banner.text()).toContain('workout (copy)');
        expect(calls.find(call => call.cmd === 'resolve_playlist_duplicate')).toBeUndefined();

        await wrapper.find('[data-testid="playlist-duplicate-review-button"]').trigger('click');
        await flushPromises();
        expect(bodyElement('playlist-duplicates-dialog')).not.toBeNull();
        expect(bodyElement('playlist-duplicate-similarity')!.textContent).toContain('90.4%');
        expect(bodyElement('playlist-duplicate-only-here-2')!.textContent).toContain('Only Here — Artist A');
        expect(bodyElement('playlist-duplicate-only-other-2')!.textContent).toContain('Only There');

        bodyElement('duplicate-merge-2')!.click();
        await flushPromises();

        expect(calls.find(call => call.cmd === 'resolve_playlist_duplicate')?.args).toEqual({
            playlistId: 1,
            otherPlaylistId: 2,
            decision: 'merge',
        });
        expect(wrapper.find('[data-testid="playlist-duplicate-banner"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="playlist-merged-duplicates-button"]').exists()).toBe(true);
        expect(bodyElement('duplicate-merge-2')).toBeNull();
        expect(bodyElement('duplicate-dismiss-2')!.textContent).toContain('Separate');
    });

    it('dismissing a pair hides it without merging', async () => {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_playlists') return [PLAYLIST];
            if (cmd === 'get_local_playlist_tracks') return PAGE;
            if (cmd === 'get_playlist_duplicates') return [candidate('possible_duplicate')];
            if (cmd === 'resolve_playlist_duplicate') return [];
            return null;
        });

        const wrapper = mount(PlaylistView);
        await selectWorkout(wrapper);
        await wrapper.find('[data-testid="playlist-duplicate-review-button"]').trigger('click');
        await flushPromises();

        bodyElement('duplicate-dismiss-2')!.click();
        await flushPromises();

        expect(calls.find(call => call.cmd === 'resolve_playlist_duplicate')?.args).toEqual({
            playlistId: 1,
            otherPlaylistId: 2,
            decision: 'dismiss',
        });
        expect(bodyElement('playlist-duplicates-dialog')).toBeNull();
        expect(wrapper.find('[data-testid="playlist-duplicate-banner"]').exists()).toBe(false);
    });

    it('shows nothing when the playlist has no near-duplicates', async () => {
        mockInvoke(cmd => {
            if (cmd === 'get_playlists') return [PLAYLIST];
            if (cmd === 'get_local_playlist_tracks') return PAGE;
            return null;
        });

        const wrapper = mount(PlaylistView);
        await selectWorkout(wrapper);
        expect(wrapper.find('[data-testid="playlist-duplicate-banner"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="playlist-merged-duplicates-button"]').exists()).toBe(false);
    });
});

/** WP-11 (auditoría QA 2026-12-22): P-02/X-64, P-05, P-08, P-16, P-26 y X-56. */
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import PlaylistView from '@/views/PlaylistView.vue';
import PlaylistConflictReviewsDialog from '@/components/PlaylistConflictReviewsDialog.vue';
import { listPlaylistConflictReviews } from '@/api/playlists';
import { useDensity, resetDensityForTests } from '@/composables/useDensity';
import { useToast } from '@/composables/useToast';
import { mockInvoke, resetMocks } from '../setup';

const RULES = '{"version":2,"match":"all","rules":[{"field":"genre","operator":"contains","value":"rock"}]}';

const PLAYLISTS = [
    { id: 1, name: 'Road Trip', track_count: 1, account_id: null },
    { id: 2, name: 'Rock Rules', track_count: 1, is_smart: true, rules_json: RULES },
];

const TRACK = {
    id: 301,
    position: 0,
    title: 'Raw Title',
    display_title: 'Shown Title',
    explicit: true,
    download_status: 'downloaded',
    artist_name: 'Artist',
    album_name: 'Album',
    duration_ms: 1000,
};

let calls: { cmd: string; args: any }[] = [];

function mockBackend() {
    mockInvoke((cmd, args) => {
        calls.push({ cmd, args });
        if (cmd === 'get_playlists') return PLAYLISTS.map(playlist => ({ ...playlist }));
        if (cmd === 'get_local_playlist_tracks') {
            return { tracks: [TRACK], total: 1, offset: 0, limit: args?.limit ?? 100, has_more: false };
        }
        if (cmd === 'update_playlist') return { ...PLAYLISTS[1], name: args?.name };
        if (cmd === 'search_tracks') {
            return { tracks: [{ ...TRACK, id: 900, display_title: 'Found Song' }], total: 1, offset: 0, limit: 50 };
        }
        if (cmd === 'import_playlist_url') {
            return {
                playlist_id: 1, name: 'Road Trip', service: 'qobuz', account_id: 7, account_name: 'Home',
                track_count: 1, already_imported: false, changed: true, problems: [],
            };
        }
        if (cmd === 'get_accounts') return [];
        return null;
    });
}

async function open(name: string) {
    const wrapper = mount(PlaylistView, { attachTo: document.body });
    await flushPromises();
    const row = wrapper.findAll('.playlist-item').find(item => item.text().includes(name));
    if (!row) throw new Error(`no row ${name}: ${wrapper.text()}`);
    await row.trigger('click');
    await flushPromises();
    return wrapper;
}

function inBody<T extends HTMLElement = HTMLElement>(testid: string): T {
    return document.body.querySelector(`[data-testid="${testid}"]`) as T;
}

describe('PlaylistView WP-11', () => {
    beforeEach(() => {
        resetMocks();
        vi.useRealTimers();
        document.body.innerHTML = '';
        calls = [];
        mockBackend();
    });

    it('P-02: a smart playlist offers no hand edits of its tracks', async () => {
        const wrapper = await open('Rock Rules');

        expect(wrapper.find('[aria-label="Remove Shown Title from playlist"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="playlist-add-tracks"]').exists()).toBe(false);
        wrapper.unmount();
    });

    it('X-64: renaming a smart playlist keeps it smart', async () => {
        const wrapper = await open('Rock Rules');

        await wrapper.find('[data-testid="playlist-name-heading"]').trigger('click');
        const input = wrapper.find('[data-testid="playlist-name-input"]');
        await input.setValue('Renamed');
        await input.trigger('keyup.enter');
        await flushPromises();

        expect(calls.find(call => call.cmd === 'update_playlist')?.args).toMatchObject({ id: 2, name: 'Renamed' });
        expect(wrapper.find('[data-testid="smart-playlist-edit"]').exists()).toBe(true);
        wrapper.unmount();
    });

    it('P-26: rows show the display title, explicit mark and download status', async () => {
        const wrapper = await open('Road Trip');

        expect(wrapper.find('[data-testid="playlist-track-title"]').text()).toBe('Shown Title');
        expect(wrapper.find('[data-testid="playlist-track-explicit"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="playlist-track-download-status"]').attributes('data-download-status'))
            .toBe('downloaded');
        wrapper.unmount();
    });

    it('P-08: Add Tracks searches the library and adds what is picked', async () => {
        vi.useFakeTimers();
        const wrapper = await open('Road Trip');

        await wrapper.find('[data-testid="playlist-add-tracks"]').trigger('click');
        const search = inBody<HTMLInputElement>('add-tracks-search');
        search.value = 'found';
        search.dispatchEvent(new Event('input'));
        await vi.advanceTimersByTimeAsync(300);
        await flushPromises();
        inBody<HTMLInputElement>('add-tracks-option-900').click();
        await flushPromises();
        inBody('add-tracks-confirm').click();
        await flushPromises();

        expect(calls.find(call => call.cmd === 'add_to_playlist')?.args)
            .toEqual({ playlistId: 1, trackIds: [900] });
        wrapper.unmount();
    });

    it('P-08: a track dragged onto a sidebar playlist is added to it', async () => {
        const wrapper = await open('Rock Rules');
        const data: Record<string, string> = {};
        const dataTransfer = {
            setData: (type: string, value: string) => { data[type] = value; },
            getData: (type: string) => data[type] ?? '',
            get types() { return Object.keys(data); },
        };

        await wrapper.find('[data-track-id="301"]').trigger('dragstart', { dataTransfer });
        await wrapper.findAll('.playlist-item').find(item => item.text().includes('Road Trip'))!
            .trigger('drop', { dataTransfer });
        await flushPromises();

        expect(calls.find(call => call.cmd === 'add_to_playlist')?.args)
            .toEqual({ playlistId: 1, trackIds: [301] });
        wrapper.unmount();
    });

    it('P-05: Import URL sends the pasted playlist, not a whole-service import', async () => {
        const wrapper = mount(PlaylistView, { attachTo: document.body });
        await flushPromises();

        await wrapper.findAll('button').find(button => button.text().includes('Import URL'))!.trigger('click');
        const input = inBody<HTMLInputElement>('import-playlist-url') ?? document.getElementById('import-playlist-url');
        (input as HTMLInputElement).value = 'https://play.qobuz.com/playlist/702';
        input!.dispatchEvent(new Event('input'));
        await flushPromises();
        Array.from(document.body.querySelectorAll('button'))
            .find(button => button.textContent?.trim() === 'Import')!.click();
        await flushPromises();

        expect(calls.find(call => call.cmd === 'import_playlist_url')?.args)
            .toEqual({ url: 'https://play.qobuz.com/playlist/702', accountId: null });
        expect(calls.some(call => call.cmd === 'import_qobuz_playlists')).toBe(false);
        wrapper.unmount();
    });

    it('X-56: section and tab counts follow the search', async () => {
        const wrapper = mount(PlaylistView);
        await flushPromises();

        await wrapper.find('input[aria-label="Search playlists by name"]').setValue('road');
        await flushPromises();

        expect(wrapper.find('[data-testid="playlist-kind-all"]').text()).toMatch(/\(1\)$/);
        expect(wrapper.find('[data-testid="playlist-kind-smart"]').text()).toMatch(/\(0\)$/);
        expect(wrapper.find('[data-testid="playlist-section-local"]').attributes('data-count')).toBe('1');
        expect(wrapper.find('[data-testid="playlist-section-smart"]').attributes('data-count')).toBe('0');

        await wrapper.find('input[aria-label="Search playlists by name"]').setValue('zzz');
        expect(wrapper.find('[data-testid="playlists-no-match"]').exists()).toBe(true);
        wrapper.unmount();
    });

    it('P-16: the conflict dialog names the changed tracks and can dismiss', async () => {
        const wrapper = mount(PlaylistConflictReviewsDialog, {
            attachTo: document.body,
            props: {
                open: true,
                reviews: [{
                    id: 5, playlist_id: 1, playlist_name: 'Road Trip', service_name: 'qobuz',
                    conflict_kind: 'membership' as const, local_value: '[1,2]', provider_value: '[1,3]',
                    status: 'needs_review' as const, created_at: '', updated_at: '', resolved_at: null,
                    local_track_ids: [1, 2], provider_track_ids: [1, 3],
                    provider_added: [{ track_id: 3, title: 'New Song', artist_name: null }],
                    provider_removed: [{ track_id: 2, title: 'Old Song', artist_name: null }],
                }],
            },
        });
        await flushPromises();

        expect(inBody('conflict-added-5').textContent).toMatch(/New Song/);
        expect(inBody('conflict-removed-5').textContent).toMatch(/Old Song/);
        inBody('conflict-dismiss-5').click();

        expect(wrapper.emitted('resolve')).toEqual([[5, 'dismiss']]);
        wrapper.unmount();
    });

    function dragData() {
        const data: Record<string, string> = {};
        return {
            setData: (type: string, value: string) => { data[type] = value; },
            getData: (type: string) => data[type] ?? '',
            get types() { return Object.keys(data); },
        };
    }

    it('a drop stays on its target when another playlist is opened while it loads', async () => {
        let releaseTarget = () => {};
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_playlists') {
                return [...PLAYLISTS.map(playlist => ({ ...playlist })), { id: 3, name: 'Other', track_count: 1 }];
            }
            if (cmd === 'get_local_playlist_tracks') {
                const page = { tracks: [TRACK], total: 1, offset: 0, limit: args?.limit ?? 100, has_more: false };
                if (args?.playlistId !== 1 || args?.limit !== 100) return page;
                return new Promise(resolve => { releaseTarget = () => resolve(page); });
            }
            return null;
        });
        const wrapper = await open('Rock Rules');
        const dataTransfer = dragData();
        const row = (name: string) => wrapper.findAll('.playlist-item').find(item => item.text().includes(name))!;

        await wrapper.find('[data-track-id="301"]').trigger('dragstart', { dataTransfer });
        await row('Road Trip').trigger('drop', { dataTransfer });
        await flushPromises();
        await row('Other').trigger('click');
        await flushPromises();
        releaseTarget();
        await flushPromises();

        expect(calls.filter(call => call.cmd === 'add_to_playlist').map(call => call.args))
            .toEqual([{ playlistId: 1, trackIds: [301] }]);
        expect(wrapper.find('[data-testid="playlist-name-heading"]').text()).toMatch(/Other/);
        wrapper.unmount();
    });

    it('a second drop whose target loads during an add is not lost silently', async () => {
        const releaseTargets: Array<() => void> = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_playlists') {
                return [...PLAYLISTS.map(playlist => ({ ...playlist })), { id: 3, name: 'Other', track_count: 1 }];
            }
            if (cmd === 'add_to_playlist') return new Promise(() => {});
            if (cmd === 'get_local_playlist_tracks') {
                const page = { tracks: [TRACK], total: 1, offset: 0, limit: args?.limit ?? 100, has_more: false };
                if (args?.playlistId === 2 || args?.limit !== 100) return page;
                return new Promise(resolve => { releaseTargets.push(() => resolve(page)); });
            }
            return null;
        });
        const wrapper = await open('Rock Rules');
        const dataTransfer = dragData();
        const row = (name: string) => wrapper.findAll('.playlist-item').find(item => item.text().includes(name))!;

        await wrapper.find('[data-track-id="301"]').trigger('dragstart', { dataTransfer });
        await row('Road Trip').trigger('drop', { dataTransfer });
        await row('Other').trigger('drop', { dataTransfer });
        await flushPromises();
        for (const release of releaseTargets) {
            release();
            await flushPromises();
        }

        expect(calls.filter(call => call.cmd === 'add_to_playlist').map(call => call.args))
            .toEqual([{ playlistId: 1, trackIds: [301] }]);
        expect(useToast().toasts.value.some(toast => toast.type === 'info')).toBe(true);
        wrapper.unmount();
    });

    it('a page requested before a removal is discarded and asked again', async () => {
        const row = (index: number, position: number) => ({ ...TRACK, id: index, position, display_title: `Song ${index}` });
        let removed = false;
        let releaseStale = () => {};
        const offsets: number[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_playlists') return PLAYLISTS.map(playlist => ({ ...playlist }));
            if (cmd === 'remove_from_playlist') { removed = true; return 1; }
            if (cmd !== 'get_local_playlist_tracks' || args?.limit !== 100) return null;
            const ids = Array.from({ length: 150 }, (_, i) => i + 1).filter(id => !removed || id !== 1);
            const offset = Number(args?.offset ?? 0);
            const page = {
                tracks: ids.slice(offset, offset + 100).map((id, i) => row(id, offset + i)),
                total: ids.length, offset, limit: 100, has_more: offset + 100 < ids.length,
            };
            if (offset === 0) return page;
            offsets.push(offset);
            if (offsets.length > 1) return page;
            return new Promise(resolve => { releaseStale = () => resolve(page); });
        });
        const wrapper = await open('Road Trip');
        const view = (wrapper.vm as any).$.setupState;

        const loading = view.loadMorePlaylistTracks();
        await view.removeTrack(view.playlistTracks[0]);
        releaseStale();
        await loading;
        await flushPromises();

        expect(offsets).toEqual([100, 99]);
        expect(view.playlistTracks.map((track: any) => track.id))
            .toEqual(Array.from({ length: 149 }, (_, i) => i + 2));
        wrapper.unmount();
    });

    it('the conflict details survive the API normalizer', async () => {
        mockInvoke(() => [{
            id: 5, playlist_id: 1, conflict_kind: 'membership', status: 'needs_review',
            provider_added: [{ track_id: 3, title: 'New Song', artist_name: null }],
            provider_removed: [{ track_id: 2, title: 'Old Song', artist_name: 'Someone' }],
        }]);

        const [review] = await listPlaylistConflictReviews();

        expect(review.provider_added).toEqual([{ track_id: 3, title: 'New Song', artist_name: null }]);
        expect(review.provider_removed).toEqual([{ track_id: 2, title: 'Old Song', artist_name: 'Someone' }]);
    });

    it('a Tidal mix link offers no account choice, the import ignores it', async () => {
        mockInvoke(cmd => {
            if (cmd === 'get_playlists') return [];
            if (cmd === 'get_accounts') {
                return [1, 2].map(id => ({ id, service_name: 'tidal', is_active: true, display_name: `T${id}` }));
            }
            return null;
        });
        const wrapper = mount(PlaylistView, { attachTo: document.body });
        await flushPromises();
        await wrapper.findAll('button').find(button => button.text().includes('Import URL'))!.trigger('click');
        const input = document.getElementById('import-playlist-url') as HTMLInputElement;
        const paste = async (url: string) => {
            input.value = url;
            input.dispatchEvent(new Event('input'));
            await flushPromises();
        };

        await paste('https://tidal.com/browse/playlist/1b418bb8-90a7-4f87-901d-707993838346');
        expect(inBody('import-playlist-account')).not.toBeNull();
        await paste('https://tidal.com/browse/mix/001cef7389daa048adc4e5f9f1c7fd');
        expect(inBody('import-playlist-account')).toBeNull();
        wrapper.unmount();
    });

    it('compact rows grow to the touch target with a coarse pointer', async () => {
        const original = window.matchMedia;
        window.matchMedia = ((query: string) => ({
            matches: query === '(pointer: coarse)', addEventListener() {}, removeEventListener() {},
        })) as unknown as typeof window.matchMedia;
        useDensity().setDensity('compact');
        try {
            const wrapper = await open('Road Trip');
            expect((wrapper.find('[data-track-id="301"]').element as HTMLElement).style.height).toBe('44px');
            wrapper.unmount();
        } finally {
            window.matchMedia = original;
            resetDensityForTests();
        }
    });
});

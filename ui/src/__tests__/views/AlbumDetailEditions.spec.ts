/**
 * Mixed album editions (0167): the per-album mode and the per-track version are
 * saved through their commands, and export previews before it applies or undoes.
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
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({ current: { value: null }, playFrom: vi.fn(), playProviderItem: vi.fn() }),
}));
const toast = { success: vi.fn(), warning: vi.fn(), error: vi.fn(), info: vi.fn() };
vi.mock('@/composables/useToast', () => ({ useToast: () => toast }));

const album = {
    id: 77,
    title: 'Album',
    artist_name: 'Band',
    track_count: 1,
    cover_art_url: null,
    tracks: [{ id: 701, title: 'One', duration_ms: 200000, track_number: 1, artist_name: 'Band' }],
};

const version = (trackId: number, albumTitle: string) => ({
    trackId, albumTitle, title: 'One', explicit: false, durationMs: 200000, downloaded: true,
});

const list = {
    albumId: 77,
    service: null,
    serviceAlbumId: null,
    serviceAlbumTitle: null,
    error: 'offline',
    tracks: [{
        title: 'One', artist: 'Band', durationMs: 200000, trackNumber: 1, discNumber: 1,
        libraryTrackId: 701, libraryAlbumId: 77, libraryAlbumTitle: 'Album', matchedBy: null,
        service: null, serviceId: null, serviceTrackId: null, isrc: null, explicit: false,
        slotKey: 'one#1', versions: [version(701, 'Album'), version(801, 'Album (Deluxe)')],
    }],
};

const settings = {
    albumId: 77,
    mode: 'unified_auto',
    baseAlbumId: null,
    exportLayout: 'unified',
    editions: [
        { albumId: 77, title: 'Album', trackCount: 1, declaredTracks: 1, explicit: false },
        { albumId: 88, title: 'Album (Deluxe)', trackCount: 1, declaredTracks: 2, explicit: false },
    ],
    lastExport: { id: 9, layout: 'unified', status: 'applied', createdAt: '2026-12-26', files: 2 },
};

const plan = {
    albumId: 77,
    layout: 'unified',
    libraryRoot: '/music',
    folders: ['/music/Band/Album'],
    items: [{
        kind: 'audio', downloadId: 1, title: 'One', editionTitle: 'Album (Deluxe)',
        oldPath: '/music/Band/Album (Deluxe)/01 - One.flac', newPath: '/music/Band/Album/01 - One.flac',
        discNumber: 1, trackNumber: 1,
        tagChanges: [{ tag: 'ALBUM', from: 'Album (Deluxe)', to: 'Album' }],
    }],
    unchanged: 0,
    warnings: [],
    token: 'plan-token',
};

describe('AlbumDetailView — mixed editions', () => {
    let calls: { cmd: string; args: any }[] = [];

    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
        calls = [];
        mockInvoke((cmd, args: any) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return list;
            if (cmd === 'get_album_edition_settings') return settings;
            if (cmd === 'preview_album_export') return plan;
            if (cmd === 'apply_album_export' || cmd === 'undo_album_export') {
                return { operationId: 9, files: 1, warnings: [] };
            }
            return null;
        });
    });

    const argsOf = (cmd: string) => calls.filter((c) => c.cmd === cmd).map((c) => c.args);

    async function view() {
        const wrapper = mount(AlbumDetailView, { attachTo: document.body });
        await flushPromises();
        return wrapper;
    }

    function inModal(testid: string): HTMLElement {
        const element = document.body.querySelector<HTMLElement>(`[data-testid="${testid}"]`);
        if (!element) throw new Error(`missing ${testid}`);
        return element;
    }

    it('saves the album mode and the version of one track', async () => {
        const wrapper = await view();
        await wrapper.get('[data-testid="album-edition-mode"]').setValue('separate');
        await flushPromises();
        expect(argsOf('set_album_edition_settings')).toEqual([
            { albumId: 77, mode: 'separate', baseAlbumId: null, exportLayout: 'unified' },
        ]);

        await wrapper.get('[data-testid="album-track-version"]').setValue('801');
        await flushPromises();
        expect(argsOf('set_album_track_version')).toEqual([{ albumId: 77, slotKey: 'one#1', trackId: 801 }]);
    });

    it('previews the move, applies only that plan and offers undo', async () => {
        const wrapper = await view();
        await wrapper.get('[data-testid="album-export-open"]').trigger('click');
        await flushPromises();
        expect(argsOf('preview_album_export')).toEqual([{ albumId: 77, layout: 'unified' }]);
        expect(argsOf('apply_album_export')).toEqual([]);
        expect(inModal('export-item').textContent).toContain(plan.items[0].title);

        inModal('export-apply').click();
        await flushPromises();
        expect(argsOf('apply_album_export')).toEqual([{ albumId: 77, layout: 'unified', token: 'plan-token' }]);

        inModal('export-undo').click();
        await flushPromises();
        expect(argsOf('undo_album_export')).toEqual([{ operationId: 9 }]);
    });

    it('queues exact ownedRows track IDs on Download All with mixed editions and overrides', async () => {
        const mixedList = {
            ...list,
            tracks: [
                {
                    ...list.tracks[0],
                    libraryTrackId: 801,
                    libraryAlbumId: 88,
                    libraryAlbumTitle: 'Album (Deluxe)',
                    matchedBy: 'choice',
                },
                {
                    title: 'Missing', artist: 'Band', durationMs: 180000, trackNumber: 2, discNumber: 1,
                    libraryTrackId: null, libraryAlbumId: null, libraryAlbumTitle: null, matchedBy: null,
                    service: 'qobuz', serviceId: 1, serviceTrackId: 'q-2', isrc: null, explicit: false,
                    slotKey: 'missing#1', versions: [],
                },
                {
                    title: 'Bonus', artist: 'Band', durationMs: 210000, trackNumber: 3, discNumber: 1,
                    libraryTrackId: 902, libraryAlbumId: 88, libraryAlbumTitle: 'Album (Deluxe)', matchedBy: 'isrc',
                    service: null, serviceId: null, serviceTrackId: null, isrc: null, explicit: false,
                    slotKey: 'bonus#1', versions: [],
                },
            ],
        };
        mockInvoke((cmd, args: unknown) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return mixedList;
            if (cmd === 'get_album_edition_settings') return { ...settings, mode: 'mixed' };
            if (cmd === 'enqueue_downloads') return { jobId: 1, selected: 2, enqueued: 2, deduplicated: 0, skipped: 0 };
            return null;
        });

        const wrapper = await view();
        await wrapper.get('[data-testid="album-download"]').trigger('click');
        await flushPromises();

        expect(argsOf('enqueue_downloads')).toEqual([{
            request: {
                target: 'tracks',
                trackIds: [801, 902],
                allowFallback: true,
                jobKind: 'album',
                jobLabel: 'Album',
                qualityPreference: 'hires',
            },
        }]);
    });

    it('shows a warning toast on Download All when ownedRows is empty', async () => {
        mockInvoke((cmd, args: unknown) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return { ...album, tracks: [] };
            if (cmd === 'get_full_album_tracklist') {
                return {
                    ...list,
                    service: 'qobuz',
                    error: null,
                    tracks: [{
                        title: 'Unowned', artist: 'Band', durationMs: 180000, trackNumber: 1, discNumber: 1,
                        libraryTrackId: null, libraryAlbumId: null, libraryAlbumTitle: null, matchedBy: null,
                        service: 'qobuz', serviceId: 1, serviceTrackId: 'q-1', isrc: null, explicit: false,
                        slotKey: 'unowned#1', versions: [],
                    }],
                };
            }
            if (cmd === 'get_album_edition_settings') return settings;
            return null;
        });

        const wrapper = await view();
        await wrapper.get('[data-testid="album-download"]').trigger('click');
        await flushPromises();

        expect(argsOf('enqueue_downloads')).toEqual([]);
        expect(toast.warning).toHaveBeenCalledTimes(1);
    });

    it('disables edition and version selectors until reload finishes', async () => {
        let resolveSave!: () => void;
        let resolveReload!: (v: unknown) => void;
        let reloadCount = 0;

        mockInvoke((cmd, args: unknown) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_album_edition_settings') return settings;
            if (cmd === 'get_full_album_tracklist') {
                reloadCount += 1;
                if (reloadCount === 1) return list;
                return new Promise((resolve) => { resolveReload = resolve; });
            }
            if (cmd === 'set_album_edition_settings' || cmd === 'set_album_track_version') {
                return new Promise<void>((resolve) => { resolveSave = resolve; });
            }
            return null;
        });

        const wrapper = await view();
        const modeSelect = wrapper.get('[data-testid="album-edition-mode"]');
        const baseSelect = wrapper.get('[data-testid="album-base-edition"]');
        const versionSelect = wrapper.get('[data-testid="album-track-version"]');

        await modeSelect.setValue('mixed');
        expect((modeSelect.element as HTMLSelectElement).disabled).toBe(true);
        expect((baseSelect.element as HTMLSelectElement).disabled).toBe(true);
        expect((versionSelect.element as HTMLSelectElement).disabled).toBe(true);

        resolveSave();
        await flushPromises();
        // Still disabled while loadFullTracklist is in flight
        expect((modeSelect.element as HTMLSelectElement).disabled).toBe(true);
        expect((versionSelect.element as HTMLSelectElement).disabled).toBe(true);

        resolveReload(list);
        await flushPromises();
        expect((modeSelect.element as HTMLSelectElement).disabled).toBe(false);
        expect((baseSelect.element as HTMLSelectElement).disabled).toBe(false);
        expect((versionSelect.element as HTMLSelectElement).disabled).toBe(false);

        await versionSelect.setValue('801');
        expect((modeSelect.element as HTMLSelectElement).disabled).toBe(true);
        expect((versionSelect.element as HTMLSelectElement).disabled).toBe(true);

        resolveSave();
        await flushPromises();
        resolveReload(list);
        await flushPromises();
        expect((modeSelect.element as HTMLSelectElement).disabled).toBe(false);
        expect((versionSelect.element as HTMLSelectElement).disabled).toBe(false);
    });

    it('shows accurate empty copy for undownloaded vs already-laid-out albums', async () => {
        let currentPlan = { ...plan, items: [], unchanged: 0 };
        mockInvoke((cmd, args: unknown) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return list;
            if (cmd === 'get_album_edition_settings') return settings;
            if (cmd === 'preview_album_export') return currentPlan;
            return null;
        });

        const wrapper = await view();
        await wrapper.get('[data-testid="album-export-open"]').trigger('click');
        await flushPromises();
        expect(inModal('export-nothing').textContent).toMatch(/No downloaded files exist/i);

        currentPlan = { ...plan, items: [], unchanged: 3 };
        inModal('export-layout-by-edition').click();
        await flushPromises();
        expect(inModal('export-nothing').textContent).toMatch(/already laid out this way/i);
    });

    it('renders a Retry button on export preview error and reloads when clicked', async () => {
        let shouldFail = true;
        mockInvoke((cmd, args: unknown) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return list;
            if (cmd === 'get_album_edition_settings') return settings;
            if (cmd === 'preview_album_export') {
                if (shouldFail) throw new Error('Disk offline');
                return plan;
            }
            return null;
        });

        const wrapper = await view();
        await wrapper.get('[data-testid="album-export-open"]').trigger('click');
        await flushPromises();

        expect(inModal('export-error').textContent).toMatch(/Disk offline/);
        const retryBtn = inModal('export-retry');
        expect(retryBtn.textContent?.trim()).toBe('Retry');

        shouldFail = false;
        retryBtn.click();
        await flushPromises();

        expect(argsOf('preview_album_export')).toHaveLength(2);
        expect(inModal('export-item').textContent).toMatch(/One/);
    });

    it('formats Vorbis tag keys as human-readable labels in export preview', async () => {
        const taggedPlan = {
            ...plan,
            items: [{
                ...plan.items[0],
                tagChanges: [
                    { tag: 'ALBUM', from: 'Old', to: 'Album' },
                    { tag: 'ALBUMARTIST', from: null, to: 'Band' },
                    { tag: 'TRACKNUMBER', from: '2', to: '1' },
                    { tag: 'DISCNUMBER', from: null, to: '1' },
                    { tag: 'RELEASE_DATE', from: null, to: '2026' },
                ],
            }],
        };
        mockInvoke((cmd, args: unknown) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return list;
            if (cmd === 'get_album_edition_settings') return settings;
            if (cmd === 'preview_album_export') return taggedPlan;
            return null;
        });

        const wrapper = await view();
        await wrapper.get('[data-testid="album-export-open"]').trigger('click');
        await flushPromises();

        const itemText = inModal('export-item').textContent ?? '';
        expect(itemText).toMatch(/Album: Old → Album/);
        expect(itemText).toMatch(/Album artist: \(empty\) → Band/);
        expect(itemText).toMatch(/Track number: 2 → 1/);
        expect(itemText).toMatch(/Disc number: \(empty\) → 1/);
        expect(itemText).toMatch(/Release Date: \(empty\) → 2026/);
        expect(itemText).not.toMatch(/ALBUMARTIST|TRACKNUMBER|DISCNUMBER/);
    });

    it('shows spinning icon and busy label on Apply and Undo while running', async () => {
        let resolveApply!: (v: unknown) => void;
        let resolveUndo!: (v: unknown) => void;

        mockInvoke((cmd, args: unknown) => {
            calls.push({ cmd, args });
            if (cmd === 'get_album') return album;
            if (cmd === 'get_full_album_tracklist') return list;
            if (cmd === 'get_album_edition_settings') return settings;
            if (cmd === 'preview_album_export') return plan;
            if (cmd === 'apply_album_export') {
                return new Promise((resolve) => { resolveApply = resolve; });
            }
            if (cmd === 'undo_album_export') {
                return new Promise((resolve) => { resolveUndo = resolve; });
            }
            return null;
        });

        const wrapper = await view();
        await wrapper.get('[data-testid="album-export-open"]').trigger('click');
        await flushPromises();

        const applyBtn = inModal('export-apply');
        applyBtn.click();
        await flushPromises();

        expect(applyBtn.textContent).toMatch(/Moving and retagging\.\.\./);
        expect(applyBtn.querySelector('.animate-spin')).not.toBeNull();
        expect((applyBtn as HTMLButtonElement).disabled).toBe(true);
        expect((inModal('export-undo') as HTMLButtonElement).disabled).toBe(true);

        resolveApply({ operationId: 9, files: 1, warnings: [] });
        await flushPromises();
        expect(applyBtn.textContent).toMatch(/Move and retag/);
        expect(applyBtn.querySelector('.animate-spin')).toBeNull();

        const undoBtn = inModal('export-undo');
        undoBtn.click();
        await flushPromises();

        expect(undoBtn.textContent).toMatch(/Undoing export\.\.\./);
        expect(undoBtn.querySelector('.animate-spin')).not.toBeNull();
        expect((undoBtn as HTMLButtonElement).disabled).toBe(true);

        resolveUndo({ operationId: 9, files: 1, warnings: [] });
        await flushPromises();
        expect(undoBtn.textContent).toMatch(/Undo last export/);
        expect(undoBtn.querySelector('.animate-spin')).toBeNull();
    });
});

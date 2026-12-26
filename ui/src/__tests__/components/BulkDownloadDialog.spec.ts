/**
 * Descarga masiva (2026-12-25): favoritas y biblioteca comparten un flujo que
 * sincroniza primero, cuenta lo que falta, avisa del disco y, con favoritas,
 * baja solo las playlists que el usuario marque.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import BulkDownloadDialog from '@/components/BulkDownloadDialog.vue';
import { mockInvoke, resetMocks } from '../setup';

const accounts = [
    { id: 3, service_id: 1, service_name: 'qobuz', display_name: 'Main', email: null, is_active: true, last_synced: null, created_at: null },
    { id: 4, service_id: 2, service_name: 'tidal', display_name: 'Off', email: null, is_active: false, last_synced: null, created_at: null },
];

function estimate(total: number) {
    return { total, bySource: [], byDestination: [], byCapacity: { hires: 0, lossless: total, high: 0, lossy: 0, unknown: 0 }, estimatedSizeMb: total * 30 };
}

function setup(opts: { freeBytes?: number } = {}) {
    const calls: { cmd: string; args: any }[] = [];
    mockInvoke((cmd, args: any) => {
        calls.push({ cmd, args });
        if (cmd === 'get_global_max_quality') return 'lossless';
        if (cmd === 'get_accounts') return accounts;
        if (cmd === 'sync_favorites') return { service: args.service, imported: 0 };
        if (cmd === 'estimate_download_job') return estimate(args.request.filter?.skipDownloaded ? 10 : 25);
        if (cmd === 'get_download_free_space') return { path: '/music', availableBytes: opts.freeBytes ?? 1e12 };
        if (cmd === 'get_favorite_track_playlists') {
            return [{ playlistId: 9, name: 'Road trip', serviceName: 'qobuz', trackCount: 40, favoriteTracks: 2, missingTracks: 30 }];
        }
        if (cmd === 'get_auto_download_new_favorites') return false;
        if (cmd === 'set_auto_download_new_favorites') return args.enabled;
        if (cmd === 'enqueue_downloads') return { jobId: calls.length, enqueued: 1 };
        return null;
    });
    return calls;
}

async function open(scope: 'favorites' | 'library') {
    const wrapper = mount(BulkDownloadDialog, { props: { modelValue: true, scope }, attachTo: document.body });
    await flushPromises();
    return wrapper;
}

describe('BulkDownloadDialog', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('syncs favorites from active accounts first and counts missing and downloaded tracks', async () => {
        const calls = setup();
        await open('favorites');
        const syncs = calls.filter((c) => c.cmd === 'sync_favorites');
        expect(syncs.map((c) => c.args.accountId)).toEqual([3]);
        expect(syncs[0].args.favType).toBe('tracks');
        const firstEstimate = calls.findIndex((c) => c.cmd === 'estimate_download_job');
        expect(firstEstimate).toBeGreaterThan(calls.findIndex((c) => c.cmd === 'sync_favorites'));
        const summary = document.querySelector('[data-testid="bulk-download-summary"]')?.textContent ?? '';
        expect(summary.includes('10 tracks to download')).toBe(true);
        expect(summary.includes('15 already downloaded')).toBe(true);
        expect(document.querySelector('[data-testid="bulk-download-space-warning"]')).toBeNull();
    });

    it('starts only the favorite-tracks job when no playlist is ticked', async () => {
        const calls = setup();
        await open('favorites');
        const box = document.querySelector<HTMLInputElement>('[data-testid="bulk-download-playlist-9"]');
        expect(box?.checked).toBe(false);
        document.querySelector<HTMLButtonElement>('[data-testid="bulk-download-start"]')!.click();
        await flushPromises();
        const jobs = calls.filter((c) => c.cmd === 'enqueue_downloads').map((c) => c.args.request.request);
        expect(jobs).toHaveLength(1);
        expect(jobs[0].kind).toBe('favorites');
        expect(jobs[0].filter).toEqual({ itemType: 'tracks', skipDownloaded: true });
        expect(jobs[0].destinationService).toBeUndefined();
        expect(jobs[0].accountId).toBeUndefined();
        expect(jobs[0].limit).toBeUndefined();
    });

    it('adds one playlist job per ticked playlist, skipping downloaded tracks', async () => {
        const calls = setup();
        const wrapper = await open('favorites');
        const box = document.querySelector<HTMLInputElement>('[data-testid="bulk-download-playlist-9"]')!;
        box.checked = true;
        box.dispatchEvent(new Event('change'));
        await wrapper.vm.$nextTick();
        document.querySelector<HTMLButtonElement>('[data-testid="bulk-download-start"]')!.click();
        await flushPromises();
        const jobs = calls.filter((c) => c.cmd === 'enqueue_downloads').map((c) => c.args.request.request);
        expect(jobs.map((j) => j.kind)).toEqual(['favorites', 'playlist']);
        expect(jobs[1].filter).toEqual({ playlistId: 9, skipDownloaded: true });
    });

    it('warns before starting when the download will not fit', async () => {
        setup({ freeBytes: 100 * 1024 * 1024 });
        await open('favorites');
        expect(document.querySelector('[data-testid="bulk-download-space-warning"]')).not.toBeNull();
        const start = document.querySelector('[data-testid="bulk-download-start"]')?.textContent ?? '';
        expect(start.includes('Download anyway')).toBe(true);
    });

    it('downloads the whole library through the library scope without syncing or playlists', async () => {
        const calls = setup();
        await open('library');
        expect(calls.some((c) => c.cmd === 'sync_favorites')).toBe(false);
        expect(document.querySelector('[data-testid="bulk-download-playlists"]')).toBeNull();
        document.querySelector<HTMLButtonElement>('[data-testid="bulk-download-start"]')!.click();
        await flushPromises();
        const jobs = calls.filter((c) => c.cmd === 'enqueue_downloads').map((c) => c.args.request.request);
        expect(jobs).toHaveLength(1);
        expect(jobs[0].kind).toBe('selection');
        expect(jobs[0].filter).toEqual({ scope: 'library', skipDownloaded: true });
    });

    it('auto-download of new favorites starts off and saves when ticked', async () => {
        const calls = setup();
        const wrapper = await open('favorites');
        const box = document.querySelector<HTMLInputElement>('[data-testid="bulk-download-auto"]')!;
        expect(box.checked).toBe(false);
        box.checked = true;
        box.dispatchEvent(new Event('change'));
        await flushPromises();
        await wrapper.vm.$nextTick();
        const set = calls.find((c) => c.cmd === 'set_auto_download_new_favorites');
        expect(set?.args).toEqual({ enabled: true });
    });
});

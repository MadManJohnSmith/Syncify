/**
 * LyricsView.spec.ts
 * Component tests for the fully-wired Lyrics tab: real player bindings,
 * fetch dialog, batch operations, sync editor, quality report, providers.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import { createRouter, createMemoryHistory } from 'vue-router';
import LyricsView from '@/views/LyricsView.vue';
import EmptyState from '@/components/ui/EmptyState.vue';
import ErrorMessage from '@/components/ui/ErrorMessage.vue';
import { useGlobalTasks } from '@/composables/useGlobalTasks';
import { useDialog } from '@/composables/useToast';
import { mockInvoke, resetMocks, emitMockEvent } from '../setup';
import type { LibraryTrack, Lyrics } from '@/api/types';

function createTestTrack(overrides: Partial<LibraryTrack> = {}): LibraryTrack {
    return {
        id: 1,
        title: 'Test Track',
        artist_name: 'Test Artist',
        artist_id: null,
        album_name: 'Test Album',
        album_id: null,
        duration_ms: 180000,
        isrc: null,
        services: 'Spotify',
        quality: '320kbps',
        download_status: 'downloaded',
        metadata_score: 80,
        lyrics_type: 'none',
        cover_art_url: null,
        track_number: null,
        disc_number: null,
        genre: null,
        bpm: null,
        musical_key: null,
        release_year: null,
        explicit: null,
        file_path: '/music/test.flac',
        musicbrainz_id: null,
        ...overrides
    };
}

function lrcLyrics(trackId: number): Lyrics {
    return {
        id: 10,
        track_id: trackId,
        format: 'lrc',
        sync_level: 'line',
        source: 'lrclib',
        content: '[00:01.00]First line\n[00:05.50]Second line\n[00:09.00]Third line',
        language: 'en',
        embedded_in_file: false,
        created_at: '2026-08-25T10:00:00Z',
    };
}

function plainLyrics(trackId: number): Lyrics {
    return {
        id: 11,
        track_id: trackId,
        format: 'plain',
        sync_level: 'none',
        source: 'genius',
        content: 'Verse one text\n\nChorus text',
        language: 'en',
        embedded_in_file: false,
        created_at: '2026-08-24T10:00:00Z',
    };
}

const PROVIDERS = [
    { id: 1, provider_id: 'lrclib', provider_name: 'LRCLIB', enabled: true, priority: 1, sync_level: 'line', test_supported: true },
    { id: 2, provider_id: 'musixmatch', provider_name: 'Musixmatch', enabled: false, priority: 2, sync_level: 'line', test_supported: true },
];

const CONFIG = {
    id: 1, min_sync_level: 'none', preferred_language: '', storage_format: 'lrc',
    auto_fetch_on_import: false, retry_failed: false, retry_frequency: 'always',
};

describe('LyricsView (fully wired tab)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    // #885: el barrido de letras en disco se ve en curso y se puede parar.
    it('shows the disk scan running and cancels it', async () => {
        let finish: (value: unknown) => void = () => {};
        const cancels: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ lyrics_type: 'none' })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 0, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            if (cmd === 'harvest_missing_lyrics') return new Promise((resolve) => { finish = resolve; });
            if (cmd === 'cancel_library_sweep') { cancels.push(args); return null; }
            return null;
        });
        const wrapper = mount(LyricsView);
        await flushPromises();
        await wrapper.findAll('button').find(b => b.text().trim().endsWith('Scan disk'))!.trigger('click');
        await flushPromises();
        await wrapper.find('[data-testid="sweep-cancel-lyrics"]').trigger('click');
        await flushPromises();
        expect(cancels).toEqual([{ kind: 'lyrics' }]);
        finish({ scanned: 3, sidecar_found: 0, embedded_found: 0, failed: 0, cancelled: true });
        await flushPromises();
        expect(wrapper.find('[data-testid="sweep-cancel-lyrics"]').exists()).toBe(false);
    });

    // #885: Sidecars .lrc muestra progreso en vivo, se registra en useGlobalTasks y se puede cancelar.
    it('tracks LRC sidecar materialization in useGlobalTasks, updates live counts, and cancels cleanly', async () => {
        let finish: (value: unknown) => void = () => {};
        const cancels: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ lyrics_type: 'synced' })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 1, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            if (cmd === 'materialize_missing_lrc_sidecars') return new Promise((resolve) => { finish = resolve; });
            if (cmd === 'cancel_library_sweep') { cancels.push(args); return null; }
            return null;
        });
        const wrapper = mount(LyricsView);
        await flushPromises();

        const sidecarBtn = () => wrapper.findAll('button').find(b => b.attributes('title')?.includes('Write missing .lrc sidecars'))!;
        await sidecarBtn().trigger('click');
        await flushPromises();

        expect(wrapper.find('[data-testid="sweep-cancel-lrc_sidecars"]').exists()).toBe(true);
        const taskBefore = useGlobalTasks().tasks.value.get('library-sweep-lrc-sidecars');
        expect(taskBefore?.status).toBe('running');

        emitMockEvent('library-sweep-progress', {
            kind: 'lrc_sidecars',
            current: 25,
            total: 100,
            done: false,
            cancelled: false,
        });
        await flushPromises();

        expect(sidecarBtn().text()).toMatch(/25\s*\/\s*100/);
        const taskDuring = useGlobalTasks().tasks.value.get('library-sweep-lrc-sidecars');
        expect(taskDuring?.current).toBe(25);
        expect(taskDuring?.total).toBe(100);
        expect(taskDuring?.progress).toBe(25);

        await wrapper.find('[data-testid="sweep-cancel-lrc_sidecars"]').trigger('click');
        await flushPromises();
        expect(cancels).toEqual([{ kind: 'lrc_sidecars' }]);

        finish({ scanned: 25, materialized: 10, already_present: 15, missing_audio_file: 0, failed: 0, cancelled: true });
        await flushPromises();

        expect(wrapper.find('[data-testid="sweep-cancel-lrc_sidecars"]').exists()).toBe(false);
        // X-31: a user-initiated cancel removes the task instead of marking it failed.
        expect(useGlobalTasks().tasks.value.get('library-sweep-lrc-sidecars')).toBeUndefined();
    });

    // #852: una letra que sigue tapada tras descensurar lleva la marca; una
    // limpia no.
    it.each([[2, true], [0, false]] as const)('marks lyrics that stay censored (%i masked words)', async (masked, shown) => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ lyrics_type: 'synced' })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics') return { ...lrcLyrics(1), censored_words: masked };
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 1, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });
        const wrapper = mount(LyricsView);
        await flushPromises();
        await wrapper.findAll('.lyrics-track-list .cursor-pointer')[0].trigger('click');
        await flushPromises();
        const badge = wrapper.find('[data-testid="active-lyrics-censored"]');
        expect(badge.exists()).toBe(shown);
        if (shown) expect(badge.text()).toBe('visibility_off Censored');
    });

    it.each(['word', 'syllable'] as const)('edits %s tokens, rejects invalid timestamps, saves at original granularity and cancels without writes', async (level) => {
        const content = level === 'word'
            ? '[00:01.00][00:02.00] <00:01.00>你好 <00:01.50>café'
            : '[1000,2400]<0,500,0>你<500,700,0>好';
        const lyric = { ...lrcLyrics(1), sync_level: level, content };
        const writes: unknown[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ lyrics_type: 'synced' })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics') return lyric;
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 1, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            if (cmd === 'save_lyrics') { writes.push(args); return { ...lyric, content: (args as { params: { content: string } }).params.content }; }
            return null;
        });
        const wrapper = mount(LyricsView);
        await flushPromises();
        await wrapper.findAll('.lyrics-track-list .cursor-pointer')[0].trigger('click');
        await flushPromises();
        const badge = wrapper.find('[data-testid="active-lyrics-type"]');
        expect(badge.attributes('data-lyrics-type')).toBe('synced');
        expect(badge.text()).toBe(level === 'word' ? 'lyricsWord' : 'lyricsSyllable');
        expect(wrapper.text()).not.toContain('Synced · line');
        await wrapper.find('button[title="Edit"]').trigger('click');
        expect(wrapper.find('[data-testid="token-editor"]').exists()).toBe(true);
        await wrapper.find('input[aria-label="Text token 1-1"]').setValue('改 ');
        await wrapper.findAll('.lyrics-editor button').find(b => b.text().includes('Cancel'))!.trigger('click');
        expect(writes).toHaveLength(0);
        await wrapper.find('button[title="Edit"]').trigger('click');
        expect((wrapper.find('input[aria-label="Text token 1-1"]').element as HTMLInputElement).value).not.toBe('改 ');
        await wrapper.find('input[aria-label="Timestamp token 1-1"]').setValue('bad');
        await wrapper.findAll('.lyrics-editor button').find(b => b.text().includes('Save Changes'))!.trigger('click');
        expect(writes).toHaveLength(0);
        await wrapper.find('input[aria-label="Timestamp token 1-1"]').setValue(level === 'word' ? '00:01.20' : '100,500,0');
        await wrapper.find('input[aria-label="Text token 1-1"]').setValue('改 ');
        await wrapper.findAll('.lyrics-editor button').find(b => b.text().includes('Save Changes'))!.trigger('click');
        await flushPromises();
        expect(writes).toHaveLength(1);
        expect((writes[0] as { params: { syncLevel: string; content: string } }).params).toMatchObject({ syncLevel: level });
        expect((writes[0] as { params: { content: string } }).params.content).toContain('改 ');
    });

    it('exports the current lyrics to a dialog-resolved path via write_text_file', async () => {
        const writes: Array<{ path: string; contents: string; grantToken?: string | null }> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 1, lyrics_type: 'synced' })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics') return lrcLyrics(1);
            if (cmd === 'pick_save_file_path') {
                return { path: '/Users/tardis/Music/backup.lrc', grantToken: 'grant-lrc-1' };
            }
            if (cmd === 'write_text_file') {
                const a = args as { path: string; contents: string; grantToken?: string | null };
                writes.push({ path: a.path, contents: a.contents, grantToken: a.grantToken });
                return a.contents.length;
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 1, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();
        await wrapper.findAll('.lyrics-track-list .cursor-pointer')[0].trigger('click');
        await flushPromises();

        await wrapper.find('[title="Export lyrics in their native format"]').trigger('click');
        await flushPromises();

        expect(writes.length).toBe(1);
        expect(writes[0].path).toBe('/Users/tardis/Music/backup.lrc');
        expect(writes[0].grantToken).toBe('grant-lrc-1');
        expect(writes[0].contents).toContain('[00:05.50]Second line');
        expect(writes[0].contents).toContain('[00:01.00]First line');
    });

    it('the cancel button stops the backend loop after the track in flight', async () => {
        let resolveBatch!: (value: unknown) => void;
        const batch = new Promise((resolve) => { resolveBatch = resolve; });
        const invoked: string[] = [];
        mockInvoke((cmd) => {
            invoked.push(cmd);
            if (cmd === 'get_library') return {
                tracks: [createTestTrack({ id: 5, title: 'Batch Song', lyrics_type: 'none' })],
                total: 1, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'update_lyrics_config') return { ...CONFIG };
            if (cmd === 'batch_fetch_lyrics_with_progress') return batch;
            if (cmd === 'cancel_batch_fetch_lyrics') return true;
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 0, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();
        await wrapper.find('input[type="checkbox"]').trigger('click');
        await flushPromises();
        const fetchBtn = wrapper.findAll('button').find(b => b.text().includes('Fetch Lyrics'))!;
        await fetchBtn.trigger('click');
        await wrapper.findAll('button').find(b => b.text().trim() === 'Prefer synced')!.trigger('click');
        await flushPromises();

        expect(document.body.textContent).toContain('Fetching Lyrics');
        const cancelBtn = document.querySelector('[data-testid="batch-cancel"]') as HTMLButtonElement;
        cancelBtn.click();
        await flushPromises();

        // The dialog stays open, visibly waiting for the in-flight track, and
        // the backend was actually asked to stop.
        expect(invoked).toContain('cancel_batch_fetch_lyrics');
        expect(document.body.textContent).toContain('Cancelling after the current track');
        expect(cancelBtn.disabled).toBe(true);

        emitMockEvent('lyrics-fetch-progress', {
            status: 'cancelled', current: 1, total: 2, track: 'Batch Song', message: '',
        });
        resolveBatch({ fetched: 1, failed: 0, skipped: 0, cancelled: true });
        await flushPromises();

        // A cancelled run ends without the running dialog lingering.
        expect(document.body.textContent).not.toContain('Fetching Lyrics');
        expect(document.querySelector('[data-testid="batch-cancel"]')).toBeNull();
    });

    // PL-44: el modo vale solo para la corrida; Settings > Lyrics no se toca.
    it('"Synced only" fetch mode delegates pruning to Rust with zero post-fetch get_lyrics or delete_lyrics calls', async () => {
        const configUpdates: Array<Record<string, unknown>> = [];
        const batchCalls: Array<Record<string, unknown>> = [];
        const invoked: string[] = [];
        mockInvoke((cmd, args) => {
            invoked.push(cmd);
            if (cmd === 'get_library') return {
                tracks: [createTestTrack({ id: 5, title: 'Batch Song', lyrics_type: 'none' })],
                total: 1, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'batch_fetch_lyrics_with_progress') {
                batchCalls.push(args as Record<string, unknown>);
                return { fetched: 0, failed: 1, skipped: 0, cancelled: false, pruned: 1 };
            }
            if (cmd === 'update_lyrics_config') {
                configUpdates.push((args as { config: Record<string, unknown> }).config);
                return { ...CONFIG, ...(args as { config: Record<string, unknown> }).config };
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 0, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();

        const checkbox = wrapper.find('input[type="checkbox"]');
        await checkbox.trigger('click');
        await flushPromises();

        // Open fetch dropdown and pick "Synced only"
        const fetchBtn = wrapper.findAll('button').find(b => b.text().includes('Fetch Lyrics'))!;
        await fetchBtn.trigger('click');
        const syncedOnly = wrapper.findAll('button')
            .find(b => b.text().trim() === 'Synced only');
        expect(syncedOnly).toBeDefined();
        await syncedOnly!.trigger('click');
        await flushPromises();

        expect(configUpdates.length).toBe(0);
        expect(batchCalls).toHaveLength(1);
        expect(batchCalls[0]).toMatchObject({
            trackIds: [5],
            minSyncLevel: 'word',
            syncedOnly: true,
            upgradeUnsynced: false,
        });
        expect(invoked.filter(c => c === 'get_lyrics')).toEqual([]);
        expect(invoked.filter(c => c === 'delete_lyrics')).toEqual([]);
    });

    it('#378 H5: a cancelled "Synced only" batch neither prunes nor deletes lyrics', async () => {
        const deletedTracks: number[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return {
                tracks: [createTestTrack({ id: 5, title: 'Batch Song', lyrics_type: 'none' })],
                total: 1, offset: 0, limit: 500, has_more: false,
            };
            // An unsynced payload is stored, but the run was cancelled: it must
            // survive because the batch never reached every target.
            if (cmd === 'get_lyrics') return plainLyrics(5);
            if (cmd === 'batch_fetch_lyrics_with_progress') {
                return { fetched: 1, failed: 0, skipped: 0, cancelled: true };
            }
            if (cmd === 'delete_lyrics') { deletedTracks.push(Number((args as { trackId: number }).trackId)); return null; }
            if (cmd === 'update_lyrics_config') return { ...CONFIG, min_sync_level: 'word' };
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();
        await wrapper.find('input[type="checkbox"]').trigger('click');
        await flushPromises();
        await wrapper.findAll('button').find(b => b.text().includes('Fetch Lyrics'))!.trigger('click');
        await wrapper.findAll('button').find(b => b.text().trim() === 'Synced only')!.trigger('click');
        await flushPromises();

        expect(deletedTracks).toEqual([]);
    });

    it('#378: a cancel names the running batch id and the next batch gets a fresh one', async () => {
        const batchRunIds: number[] = [];
        const cancelRunIds: number[] = [];
        const deferred: Array<(value: unknown) => void> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return {
                tracks: [createTestTrack({ id: 5, title: 'Batch Song', lyrics_type: 'none' })],
                total: 1, offset: 0, limit: 500, has_more: false,
            };
            if (cmd === 'update_lyrics_config') return { ...CONFIG };
            if (cmd === 'batch_fetch_lyrics_with_progress') {
                batchRunIds.push(Number((args as { runId: number }).runId));
                return new Promise((resolve) => { deferred.push(resolve); });
            }
            if (cmd === 'cancel_batch_fetch_lyrics') {
                cancelRunIds.push(Number((args as { runId: number }).runId));
                return true;
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 0, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();

        const startBatch = async () => {
            await wrapper.find('input[type="checkbox"]').trigger('click');
            await flushPromises();
            await wrapper.findAll('button').find(b => b.text().includes('Fetch Lyrics'))!.trigger('click');
            await wrapper.findAll('button').find(b => b.text().trim() === 'Prefer synced')!.trigger('click');
            await flushPromises();
        };

        await startBatch();
        (document.querySelector('[data-testid="batch-cancel"]') as HTMLButtonElement).click();
        await flushPromises();
        // The cancel carries the id of the run it wants to stop, so the backend
        // can honour it even if it lands before the command did.
        expect(batchRunIds[0]).toBeGreaterThan(0);
        expect(cancelRunIds).toEqual([batchRunIds[0]]);

        deferred[0]({ fetched: 0, failed: 0, skipped: 0, cancelled: true });
        await flushPromises();

        // A new batch never reuses the previous id (a late cancel cannot kill it).
        await startBatch();
        expect(batchRunIds[1]).not.toBe(batchRunIds[0]);
        deferred[1]({ fetched: 1, failed: 0, skipped: 0, cancelled: false });
        await flushPromises();
    });
});

describe('S200: local lyrics harvest', () => {
    it('probes the local file (embedded/sidecar) when the DB has no lyrics', async () => {
        const embedded = plainLyrics(7);
        embedded.source = 'sidecar';
        const probeCalls: number[] = [];
        mockInvoke((cmd, args) => {
            // After a successful probe the refreshed list reports the lyrics.
            if (cmd === 'get_library' && probeCalls.length > 0) return { tracks: [createTestTrack({ id: 7, lyrics_type: 'plain' })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 7, lyrics_type: 'none' })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics') return null;
            if (cmd === 'probe_track_lyrics') { probeCalls.push(Number((args as { trackId: number }).trackId)); return embedded; }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();
        await wrapper.findAll('.lyrics-track-list .cursor-pointer')[0].trigger('click');
        await flushPromises();

        expect(probeCalls).toEqual([7]);
        expect(wrapper.text()).toContain('Chorus text');
        expect(wrapper.text()).toContain('Lyrics found as an .lrc file next to the audio');
    });

    it('"Escanear disco" sweeps sidecars + embedded lyrics and refreshes stats', async () => {
        const harvests: Array<Record<string, unknown>> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 1 })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'harvest_missing_lyrics') { harvests.push(args ?? {}); return { scanned: 12, sidecar_found: 3, embedded_found: 2, failed: 0 }; }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 3, with_lyrics: 2, synced_lyrics: 1, embedded_lyrics: 2 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();
        // The feedback banner renders inside the viewer pane → select a track first.
        await wrapper.findAll('.lyrics-track-list .cursor-pointer')[0].trigger('click');
        await flushPromises();

        const scanBtn = wrapper.findAll('button').find(b => b.text().includes('Scan disk'))!;
        expect(scanBtn).toBeTruthy();
        await scanBtn.trigger('click');
        await flushPromises();

        expect(harvests).toHaveLength(1);
        expect(wrapper.text()).toContain('Scan: 5 lyrics recovered (3 sidecar, 2 embedded) from 12 tracks');
    });
});

describe('LY09b: persisted version listing and pin', () => {
    function persistedVersions(pinnedId: number | null) {
        const activeId = pinnedId ?? -6;
        return [
            {
                id: -5, track_id: 1, provider_id: 'lrclib_synced', source: 'lrclib_synced',
                language: 'en', format: 'lrc', sync_level: 'line', embedded_in_file: false,
                obtained_at: '2026-08-25T10:00:00Z', pinned: pinnedId === -5,
                pinned_at: pinnedId === -5 ? '2026-08-26 10:00:00' : null, active: activeId === -5,
            },
            {
                id: -6, track_id: 1, provider_id: 'apple_music_ttml', source: 'apple_music_ttml',
                language: 'es', format: 'ttml', sync_level: 'word', embedded_in_file: false,
                obtained_at: '2026-08-24T10:00:00Z', pinned: pinnedId === -6,
                pinned_at: pinnedId === -6 ? '2026-08-26 10:00:00' : null, active: activeId === -6,
            },
        ];
    }

    it('shows the persisted source, language and format, and pins/unpins from the UI', async () => {
        const lrc = lrcLyrics(1);
        const ttml = {
            ...lrcLyrics(1),
            id: -6,
            format: 'ttml' as const,
            sync_level: 'word' as const,
            source: 'apple_music_ttml',
            language: 'es',
            content: '<00:01.00>hola',
        };
        const providerList = [
            { ...PROVIDERS[0], provider_id: 'lrclib_synced', provider_name: 'LRCLIB (synced)' },
            { id: 3, provider_id: 'apple_music_ttml', provider_name: 'Apple Music', enabled: true, priority: 2, sync_level: 'word' },
        ];
        let pinnedId: number | null = null;
        const pinCalls: Array<Record<string, unknown>> = [];
        const unpinCalls: Array<Record<string, unknown>> = [];

        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 1, lyrics_type: 'synced' })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics') return pinnedId === -5 ? lrc : ttml;
            if (cmd === 'get_lyrics_versions') return persistedVersions(pinnedId);
            if (cmd === 'pin_lyrics_version') {
                pinCalls.push(args ?? {});
                pinnedId = (args as { versionId: number }).versionId;
                return persistedVersions(pinnedId);
            }
            if (cmd === 'unpin_lyrics_version') {
                unpinCalls.push(args ?? {});
                pinnedId = null;
                return persistedVersions(pinnedId);
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 1, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return providerList;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();
        await wrapper.findAll('.lyrics-track-list .cursor-pointer')[0].trigger('click');
        await flushPromises();

        // The badge reads the persisted listing, not the row the user clicked.
        expect(wrapper.find('[data-testid="active-version-badge"]').text()).toContain('Active · Apple Music · ttml');

        await wrapper.find('button[title="Saved versions of these lyrics"]').trigger('click');
        await flushPromises();

        const rows = () => Array.from(document.body.querySelectorAll('[data-testid="lyrics-version-row"]'));
        expect(rows()).toHaveLength(2);
        const listingText = rows().map(row => row.textContent ?? '').join(' ');
        expect(listingText).toContain('LRCLIB (synced)');
        expect(listingText).toContain('Apple Music');
        expect(listingText).toContain('es');
        expect(listingText).toContain('lrc');
        expect(listingText).toContain('ttml');
        expect(listingText).toContain('Current');
        expect(document.body.querySelector('[data-testid="version-pinned"]')).toBeNull();

        const lrcRow = rows().find(row => row.textContent?.includes('LRCLIB (synced)'))!;
        (lrcRow.querySelector('[data-testid="pin-version"]') as HTMLButtonElement).click();
        await flushPromises();

        expect(pinCalls).toEqual([{ trackId: 1, versionId: -5 }]);
        expect(wrapper.find('[data-testid="active-version-badge"]').text()).toContain('Pinned · LRCLIB (synced) · lrc');
        const pinnedRow = rows().find(row => row.querySelector('[data-testid="version-pinned"]'))!;
        expect(pinnedRow.textContent).toContain('LRCLIB (synced)');

        (pinnedRow.querySelector('[data-testid="unpin-version"]') as HTMLButtonElement).click();
        await flushPromises();

        expect(unpinCalls).toEqual([{ trackId: 1 }]);
        expect(wrapper.find('[data-testid="active-version-badge"]').text()).toContain('Active · Apple Music · ttml');
        expect(document.body.querySelector('[data-testid="version-pinned"]')).toBeNull();
        expect(rows()).toHaveLength(2);
    });
});

describe('selección por rango (#747)', () => {
    it('Shift+clic marca desde la pista abierta hasta la pulsada', async () => {
        resetMocks();
        mockInvoke((cmd) => {
            if (cmd === 'get_library') {
                return { tracks: [1, 2, 3].map(id => createTestTrack({ id, title: `Song ${id}` })), total: 3, offset: 0, limit: 500, has_more: false };
            }
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });
        const wrapper = mount(LyricsView);
        await flushPromises();
        const rows = wrapper.findAll('.lyrics-track-list input[type="checkbox"]').map(box => box.element.parentElement!);
        const click = async (index: number, init: MouseEventInit = {}) => {
            rows[index].dispatchEvent(new MouseEvent('click', { bubbles: true, ...init }));
            await flushPromises();
        };

        await click(0);
        await click(2, { shiftKey: true });

        expect(wrapper.text()).toContain('3 tracks selected');
    });
});

describe('LyricsView error and empty states', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('renders ErrorMessage with retry when initial load fails and recovers on retry', async () => {
        let shouldFail = true;
        let loadCalls = 0;
        mockInvoke((cmd) => {
            if (cmd === 'get_library') {
                loadCalls++;
                if (shouldFail) throw new Error('lyrics db unavailable');
                return { tracks: [createTestTrack({ id: 1, title: 'Loaded Song' })], total: 1, offset: 0, limit: 500, has_more: false };
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 0, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();

        const errorContainer = wrapper.find('[data-testid="lyrics-load-error"]');
        expect(errorContainer.exists()).toBe(true);
        expect(wrapper.find('[data-testid="lyrics-empty-library"]').exists()).toBe(false);
        const errorComponent = errorContainer.findComponent(ErrorMessage);
        expect(errorComponent.exists()).toBe(true);
        expect(errorComponent.props('retryLabel')).toBe('Try Again');

        shouldFail = false;
        await wrapper.find('[data-testid="lyrics-load-retry"]').trigger('click');
        await flushPromises();

        expect(loadCalls).toBe(2);
        expect(wrapper.find('[data-testid="lyrics-load-error"]').exists()).toBe(false);
        expect(wrapper.findAll('.lyrics-track-list input[type="checkbox"]')).toHaveLength(1);
    });

    it('keeps loaded tracks visible and shows retryable ErrorMessage when refreshTracks fails', async () => {
        let loadCalls = 0;
        mockInvoke((cmd) => {
            if (cmd === 'get_library') {
                loadCalls++;
                if (loadCalls === 2) throw new Error('refresh failed');
                return { tracks: [createTestTrack({ id: 1, title: 'Song One', lyrics_type: 'none' })], total: 1, offset: 0, limit: 500, has_more: false };
            }
            if (cmd === 'get_lyrics') return null;
            if (cmd === 'probe_track_lyrics') return { ...lrcLyrics(1), source: 'sidecar' };
            if (cmd === 'get_track_lyrics_versions') return [];
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 0, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();
        expect(wrapper.findAll('.lyrics-track-list input[type="checkbox"]')).toHaveLength(1);

        // Selecting a track whose local probe succeeds triggers refreshTracks()
        await wrapper.findAll('.lyrics-track-list .cursor-pointer')[0].trigger('click');
        await flushPromises();

        expect(loadCalls).toBe(2);
        expect(wrapper.find('[data-testid="lyrics-refresh-error"]').exists()).toBe(true);
        expect(wrapper.findAll('.lyrics-track-list input[type="checkbox"]')).toHaveLength(1);

        await wrapper.find('[data-testid="lyrics-load-retry"]').trigger('click');
        await flushPromises();

        expect(loadCalls).toBe(3);
        expect(wrapper.find('[data-testid="lyrics-refresh-error"]').exists()).toBe(false);
        expect(wrapper.findAll('.lyrics-track-list input[type="checkbox"]')).toHaveLength(1);
    });

    it('routes to /accounts from empty library state and clears filter from filtered empty state', async () => {
        let rows: LibraryTrack[] = [];
        mockInvoke((cmd) => {
            if (cmd === 'get_library') {
                return { tracks: rows, total: rows.length, offset: 0, limit: 500, has_more: false };
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: rows.length, with_lyrics: 0, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const router = createRouter({
            history: createMemoryHistory(),
            routes: [
                { path: '/lyrics', component: LyricsView },
                { path: '/accounts', component: { template: '<div data-testid="accounts-stub" />' } },
            ],
        });
        await router.push('/lyrics');
        await router.isReady();

        const wrapper = mount(LyricsView, { global: { plugins: [router] } });
        await flushPromises();

        const emptyContainer = wrapper.find('[data-testid="lyrics-empty-library"]');
        expect(emptyContainer.exists()).toBe(true);
        const emptyState = emptyContainer.findComponent(EmptyState);
        expect(emptyState.props('kind')).toBe('empty');
        expect(emptyState.props('actionLabel')).toBe('Connect Services');

        await emptyContainer.find('button').trigger('click');
        await flushPromises();
        expect(router.currentRoute.value.path).toBe('/accounts');

        // Filtered empty state when tracks exist but none match the selected filter tab
        rows = [createTestTrack({ id: 1, lyrics_type: 'none' })];
        const filteredWrapper = mount(LyricsView, { global: { plugins: [router] } });
        await flushPromises();
        await filteredWrapper.find('[data-testid="lyrics-filter-synced"]').trigger('click');
        await flushPromises();

        const filteredEmpty = filteredWrapper.findComponent(EmptyState);
        expect(filteredEmpty.exists()).toBe(true);
        expect(filteredEmpty.props('kind')).toBe('filtered');
        await filteredEmpty.find('button').trigger('click');
        await flushPromises();
        expect(filteredWrapper.findAll('.lyrics-track-list input[type="checkbox"]')).toHaveLength(1);
    });
});

describe('Lyrics Quality Report (Rust backend)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('invokes get_lyrics_quality_report and get_lyrics_stats without calling get_all_lyrics, and refreshes on bulk actions', async () => {
        const invokedCommands: string[] = [];
        const embeddedBatches: number[][] = [];
        let reportCalls = 0;

        mockInvoke((cmd, args) => {
            invokedCommands.push(cmd);
            if (cmd === 'get_library') {
                return {
                    tracks: [
                        createTestTrack({ id: 101, title: 'Track A', lyrics_type: 'synced', download_status: 'downloaded' }),
                        createTestTrack({ id: 102, title: 'Track B', lyrics_type: 'plain', download_status: 'downloaded' }),
                    ],
                    total: 2,
                    offset: 0,
                    limit: 500,
                    has_more: false,
                };
            }
            if (cmd === 'get_lyrics_stats') {
                return {
                    total_tracks: 2,
                    with_lyrics: 2,
                    synced_lyrics: 1,
                    embedded_lyrics: 0,
                    syllable_tracks: 0,
                    word_tracks: 0,
                    line_tracks: 1,
                };
            }
            if (cmd === 'get_lyrics_quality_report') {
                reportCalls++;
                return reportCalls === 1
                    ? {
                        invalid_timestamp_track_ids: [101],
                        missing_timestamp_track_ids: [102],
                        not_embedded_track_ids: [101, 102],
                    }
                    : {
                        invalid_timestamp_track_ids: [101],
                        missing_timestamp_track_ids: [],
                        not_embedded_track_ids: [],
                    };
            }
            if (cmd === 'batch_embed_lyrics') {
                embeddedBatches.push((args as { trackIds: number[] }).trackIds);
                return { embedded: 2, failed: 0, skipped: 0 };
            }
            if (cmd === 'fetch_missing_lyrics') {
                return { fetched: 0, failed: 0, skipped: 0, cancelled: false };
            }
            if (cmd === 'fetch_and_save_lyrics') return null;
            if (cmd === 'get_lyrics') return null;
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView, { attachTo: document.body });
        await flushPromises();

        // Open Lyrics Quality Report modal
        const reportBtn = wrapper.find('button[title="Lyrics Quality Report"]');
        expect(reportBtn.exists()).toBe(true);
        await reportBtn.trigger('click');
        await flushPromises();

        expect(invokedCommands.includes('get_lyrics_quality_report')).toBe(true);
        expect(invokedCommands.includes('get_lyrics_stats')).toBe(true);
        expect(invokedCommands.includes('get_all_lyrics')).toBe(false);

        const bodyText = document.body.textContent ?? '';
        expect(bodyText.includes('1 tracks')).toBe(true);
        expect(bodyText.includes('2 tracks')).toBe(true);

        // Trigger "Embed 2 lyrics into their files" -> Run button
        const embedRunBtn = Array.from(document.body.querySelectorAll('button'))
            .find((b) => b.textContent?.trim() === 'Run' && b.parentElement?.textContent?.includes('Embed'));
        expect(embedRunBtn).toBeTruthy();
        embedRunBtn!.click();
        await flushPromises();

        expect(embeddedBatches).toEqual([[101, 102]]);
        expect(reportCalls).toBe(2);
        expect(invokedCommands.includes('get_all_lyrics')).toBe(false);

        // Trigger "Auto-Fix All"
        const autoFixBtn = Array.from(document.body.querySelectorAll('button'))
            .find((b) => b.textContent?.includes('Auto-Fix All'));
        expect(autoFixBtn).toBeTruthy();
        while (useDialog().activeDialog.value) useDialog().resolveDialog(null);
        autoFixBtn!.click();
        await flushPromises();
        expect(useDialog().activeDialog.value?.title).toBe('Run Auto-Fix All?');
        useDialog().resolveDialog('confirm');
        await flushPromises();

        expect(reportCalls).toBe(3);
        expect(invokedCommands.includes('get_all_lyrics')).toBe(false);

        wrapper.unmount();
    });

    it('cleans the saved lyrics batch by batch from the report and says what it left alone', async () => {
        const cursors: number[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') {
                return {
                    tracks: [createTestTrack({ id: 301, title: 'Paper Boats', lyrics_type: 'synced' })],
                    total: 1, offset: 0, limit: 500, has_more: false,
                };
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 1 };
            if (cmd === 'clean_stored_lyrics') {
                const after = (args as { after: number }).after;
                cursors.push(after);
                return after === 0
                    ? { checked: 200, cleaned: 3, files_updated: 3, kept_user: 1, kept_empty: 0, failed: 0, next_after: 412 }
                    : { checked: 7, cleaned: 1, files_updated: 1, kept_user: 0, kept_empty: 0, failed: 0, next_after: null };
            }
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });
        const wrapper = mount(LyricsView, { attachTo: document.body });
        await flushPromises();
        await wrapper.find('button[title="Lyrics Quality Report"]').trigger('click');
        await flushPromises();

        const row = document.body.querySelector('[data-testid="lyrics-cleanup"]')!;
        // Sin diálogos que hayan dejado abiertos otros tests.
        while (useDialog().activeDialog.value) useDialog().resolveDialog(null);
        row.querySelector('button')!.click();
        await flushPromises();
        // Nada se reescribe hasta confirmar.
        expect(cursors).toEqual([]);
        expect(useDialog().activeDialog.value?.title).toBe('Clean saved lyrics?');
        useDialog().resolveDialog('confirm');
        await flushPromises();

        expect(cursors).toEqual([0, 412]);
        expect(row.querySelector('[role="status"]')!.textContent).toBe(
            'Cleaned the lyrics of 4 tracks · 1 edited or pinned by you left alone',
        );
        expect(row.querySelector('button')!.disabled).toBe(false);
        wrapper.unmount();
    });

    it.each([
        ['lyrics-cleanup row', 'Clean saved lyrics?'],
        ['Auto-Fix All button', 'Run Auto-Fix All?'],
    ])('the %s rewrites nothing when the confirmation is cancelled', async (entry, title) => {
        const invoked: string[] = [];
        mockInvoke((cmd) => {
            invoked.push(cmd);
            if (cmd === 'get_library') {
                return {
                    tracks: [createTestTrack({ id: 301, title: 'Paper Boats', lyrics_type: 'synced' })],
                    total: 1, offset: 0, limit: 500, has_more: false,
                };
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 1 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });
        while (useDialog().activeDialog.value) useDialog().resolveDialog(null);
        const wrapper = mount(LyricsView, { attachTo: document.body });
        await flushPromises();
        await wrapper.find('button[title="Lyrics Quality Report"]').trigger('click');
        await flushPromises();

        const button = entry === 'lyrics-cleanup row'
            ? document.body.querySelector<HTMLButtonElement>('[data-testid="lyrics-cleanup"] button')!
            : [...document.body.querySelectorAll('button')].find(b => b.textContent?.includes('Auto-Fix All'))!;
        button.click();
        await flushPromises();

        expect(useDialog().activeDialog.value?.title).toBe(title);
        useDialog().resolveDialog(null);
        await flushPromises();
        expect(invoked.filter(c => c === 'clean_stored_lyrics' || c === 'fetch_missing_lyrics')).toEqual([]);
        wrapper.unmount();
    });

    it('lazily loads get_lyrics_quality_report when activating Timestamp issues filter before opening the modal', async () => {
        const invokedCommands: string[] = [];

        mockInvoke((cmd) => {
            invokedCommands.push(cmd);
            if (cmd === 'get_library') {
                return {
                    tracks: [
                        createTestTrack({ id: 201, title: 'Valid Track', lyrics_type: 'synced' }),
                        createTestTrack({ id: 202, title: 'Broken TS Track', lyrics_type: 'synced' }),
                    ],
                    total: 2,
                    offset: 0,
                    limit: 500,
                    has_more: false,
                };
            }
            if (cmd === 'get_lyrics_stats') {
                return { total_tracks: 2, with_lyrics: 2, synced_lyrics: 2, embedded_lyrics: 2 };
            }
            if (cmd === 'get_lyrics_quality_report') {
                return {
                    invalid_timestamp_track_ids: [202],
                    missing_timestamp_track_ids: [],
                    not_embedded_track_ids: [],
                };
            }
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();

        // Report has not been fetched on initial mount
        expect(invokedCommands.includes('get_lyrics_quality_report')).toBe(false);

        // Activate "Timestamp issues" filter tab before ever opening the quality report modal
        await wrapper.find('[data-testid="lyrics-filter-invalid-ts"]').trigger('click');
        await flushPromises();

        expect(invokedCommands.includes('get_lyrics_quality_report')).toBe(true);
        expect(invokedCommands.includes('get_all_lyrics')).toBe(false);

        const rowsText = wrapper.find('.lyrics-track-list').text();
        expect(rowsText.includes('Broken TS Track')).toBe(true);
        expect(rowsText.includes('Valid Track')).toBe(false);
    });

    it('bulk delete invokes batch_delete_lyrics once without per-track delete_lyrics loops', async () => {
        const invoked: string[] = [];
        const batchDeleteCalls: Array<Record<string, unknown>> = [];
        mockInvoke((cmd, args) => {
            invoked.push(cmd);
            if (cmd === 'get_library') {
                return {
                    tracks: [
                        createTestTrack({ id: 10, title: 'Song A', lyrics_type: 'synced' }),
                        createTestTrack({ id: 11, title: 'Song B', lyrics_type: 'unsynced' }),
                    ],
                    total: 2,
                    offset: 0,
                    limit: 500,
                    has_more: false,
                };
            }
            if (cmd === 'batch_delete_lyrics') {
                batchDeleteCalls.push(args as Record<string, unknown>);
                return { deleted: 2, failed: 0, errors: [] };
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 2, with_lyrics: 2, synced_lyrics: 1, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView, { attachTo: document.body });
        await flushPromises();

        const checkboxes = wrapper.findAll('.lyrics-track-list input[type="checkbox"]');
        expect(checkboxes.length).toBe(2);
        await checkboxes[0].trigger('click');
        await checkboxes[1].trigger('click');
        await flushPromises();

        const deleteBtn = wrapper.findAll('button').find(b => b.text().trim().endsWith('Delete'))!;
        while (useDialog().activeDialog.value) {
            useDialog().resolveDialog(null);
        }
        await deleteBtn.trigger('click');
        await flushPromises();

        // Confirm danger dialog via useDialog queue
        expect(useDialog().activeDialog.value?.title).toBe('Delete Lyrics');
        useDialog().resolveDialog('confirm');
        await flushPromises();

        expect(batchDeleteCalls).toHaveLength(1);
        expect(batchDeleteCalls[0]).toMatchObject({ trackIds: [10, 11], format: null });
        expect(invoked.filter(c => c === 'delete_lyrics')).toEqual([]);

        wrapper.unmount();
    });

    it('multi-file export invokes batch_export_lyrics once without per-track get_lyrics or write_text_file loops', async () => {
        const invoked: string[] = [];
        const batchExportCalls: Array<Record<string, unknown>> = [];
        mockInvoke((cmd, args) => {
            invoked.push(cmd);
            if (cmd === 'get_library') {
                return {
                    tracks: [
                        createTestTrack({ id: 20, title: 'Track 20', lyrics_type: 'synced' }),
                        createTestTrack({ id: 21, title: 'Track 21', lyrics_type: 'synced' }),
                    ],
                    total: 2,
                    offset: 0,
                    limit: 500,
                    has_more: false,
                };
            }
            if (cmd === 'pick_export_directory_path') {
                return { path: '/tmp/lyrics-export', grantToken: 'dir-grant-1' };
            }
            if (cmd === 'batch_export_lyrics') {
                batchExportCalls.push(args as Record<string, unknown>);
                return { written: 2, skipped: 0, failed: 0, errors: [] };
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 2, with_lyrics: 2, synced_lyrics: 2, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();

        const checkboxes = wrapper.findAll('.lyrics-track-list input[type="checkbox"]');
        await checkboxes[0].trigger('click');
        await checkboxes[1].trigger('click');
        await flushPromises();

        const exportBtn = wrapper.findAll('button').find(b => b.text().includes('Export'))!;
        await exportBtn.trigger('click');
        await flushPromises();

        const lrcOpt = wrapper.findAll('button').find(b => b.text().includes('LRC'));
        expect(lrcOpt).toBeDefined();
        await lrcOpt!.trigger('click');
        await flushPromises();

        expect(invoked.filter(c => c === 'pick_export_directory_path')).toHaveLength(1);
        expect(batchExportCalls).toHaveLength(1);
        expect(batchExportCalls[0]).toEqual({
            trackIds: [20, 21],
            format: 'lrc',
            directoryPath: '/tmp/lyrics-export',
            grantToken: 'dir-grant-1',
        });
        expect(invoked.filter(c => c === 'get_lyrics')).toEqual([]);
        expect(invoked.filter(c => c === 'write_text_file')).toEqual([]);
    });

    it('bulk upgrade actions invoke batch_fetch_lyrics_with_progress once with upgradeUnsynced=true', async () => {
        const invoked: string[] = [];
        const batchFetchCalls: Array<Record<string, unknown>> = [];
        mockInvoke((cmd, args) => {
            invoked.push(cmd);
            if (cmd === 'get_library') {
                return {
                    tracks: [
                        createTestTrack({ id: 30, title: 'Unsynced A', lyrics_type: 'plain' }),
                        createTestTrack({ id: 31, title: 'Unsynced B', lyrics_type: 'plain' }),
                        createTestTrack({ id: 32, title: 'Synced C', lyrics_type: 'synced' }),
                    ],
                    total: 3,
                    offset: 0,
                    limit: 500,
                    has_more: false,
                };
            }
            if (cmd === 'batch_fetch_lyrics_with_progress') {
                batchFetchCalls.push(args as Record<string, unknown>);
                return { fetched: 1, failed: 1, skipped: 1, cancelled: false, pruned: 0 };
            }
            if (cmd === 'get_lyrics_quality_report') {
                return {
                    invalid_timestamp_track_ids: [],
                    missing_timestamp_track_ids: [],
                    not_embedded_track_ids: [],
                };
            }
            if (cmd === 'fetch_missing_lyrics') {
                return { fetched: 0, failed: 0, skipped: 0, cancelled: false, pruned: 0 };
            }
            if (cmd === 'get_lyrics_stats') {
                return { total_tracks: 3, with_lyrics: 3, synced_lyrics: 1, embedded_lyrics: 0 };
            }
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView, { attachTo: document.body });
        await flushPromises();

        // 1. Toolbar Upgrade Selected
        const checkboxes = wrapper.findAll('.lyrics-track-list input[type="checkbox"]');
        await checkboxes[0].trigger('click');
        await checkboxes[1].trigger('click');
        await checkboxes[2].trigger('click');
        await flushPromises();

        const upgradeBtn = wrapper.findAll('button').find(b => b.text().includes('Upgrade'))!;
        await upgradeBtn.trigger('click');
        await flushPromises();

        expect(batchFetchCalls).toHaveLength(1);
        expect(batchFetchCalls[0]).toMatchObject({
            trackIds: [30, 31, 32],
            minSyncLevel: 'line',
            syncedOnly: false,
            upgradeUnsynced: true,
        });

        // 2. Quality Report: Run Upgrade Unsynced + Auto-Fix All
        await wrapper.find('button[title="Lyrics Quality Report"]').trigger('click');
        await flushPromises();

        const upgradeReportBtn = Array.from(document.body.querySelectorAll('button'))
            .find(b => b.textContent?.trim() === 'Run' && b.parentElement?.textContent?.includes('to synced lyrics'));
        expect(upgradeReportBtn).toBeTruthy();
        upgradeReportBtn!.click();
        await flushPromises();

        expect(batchFetchCalls).toHaveLength(2);
        expect(batchFetchCalls[1]).toMatchObject({
            trackIds: [30, 31],
            minSyncLevel: 'line',
            syncedOnly: false,
            upgradeUnsynced: true,
        });

        const autoFixBtn = Array.from(document.body.querySelectorAll('button'))
            .find(b => b.textContent?.includes('Auto-Fix All'));
        expect(autoFixBtn).toBeTruthy();
        while (useDialog().activeDialog.value) useDialog().resolveDialog(null);
        autoFixBtn!.click();
        await flushPromises();
        expect(useDialog().activeDialog.value?.title).toBe('Run Auto-Fix All?');
        useDialog().resolveDialog('confirm');
        await flushPromises();

        expect(batchFetchCalls).toHaveLength(3);
        expect(batchFetchCalls[2]).toMatchObject({
            trackIds: [30, 31],
            minSyncLevel: 'line',
            syncedOnly: false,
            upgradeUnsynced: true,
        });

        expect(invoked.filter(c => c === 'fetch_and_save_lyrics')).toEqual([]);
        expect(invoked.filter(c => c === 'get_lyrics')).toEqual([]);

        wrapper.unmount();
    });

    it('does not re-render LyricsView across 20 consecutive player:tick updates in synced view and sync editor', async () => {
        const { nextTick } = await import('vue');
        const { usePlayer } = await import('@/composables/usePlayer');
        const player = usePlayer();

        mockInvoke((cmd) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 42, lyrics_type: 'synced', duration_ms: 180000 })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics') return lrcLyrics(42);
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 1, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        player.current.value = { id: 42, title: 'Test Track', artist: 'Test Artist' };
        player.durationSec.value = 180;
        player.positionSec.value = 1;
        player.isPlaying.value = true;

        let lyricsViewUpdates = 0;
        const wrapper = mount(LyricsView, {
            attachTo: document.body,
            global: {
                mixins: [{
                    updated() {
                        const type = this.$?.type as { name?: string; __name?: string } | undefined;
                        if (type === LyricsView || type?.__name === 'LyricsView') {
                            lyricsViewUpdates += 1;
                        }
                    },
                }],
            },
        });
        await flushPromises();
        await wrapper.findAll('.lyrics-track-list .cursor-pointer')[0].trigger('click');
        await flushPromises();
        await nextTick();

        lyricsViewUpdates = 0;
        for (let i = 1; i <= 20; i += 1) {
            player.positionSec.value = 1 + i * 0.25;
            await nextTick();
        }

        expect(lyricsViewUpdates).toBe(0);
        // Active line advances to second line ([00:05.50]Second line) at 6.0s
        const activeLine = wrapper.find('[data-line-index="1"]');
        expect(activeLine.classes('bg-accent-soft')).toBe(true);
        expect(wrapper.find('.w-28.text-right').text()).toBe('0:06 / 3:00');

        // Enter Edit mode, open Sync Editor, and verify waveform slider + sync-editor scrubber update with 0 parent re-renders
        const editBtn = wrapper.find('button[title="Edit"]');
        expect(editBtn.exists()).toBe(true);
        await editBtn.trigger('click');
        await flushPromises();
        await nextTick();

        const syncBtn = wrapper.findAll('button').find(b => b.text().includes('Sync Timestamps'));
        expect(syncBtn).toBeTruthy();
        await syncBtn!.trigger('click');
        await flushPromises();
        await nextTick();

        lyricsViewUpdates = 0;
        for (let i = 1; i <= 20; i += 1) {
            player.positionSec.value = 6 + i * 0.25;
            await nextTick();
        }

        expect(lyricsViewUpdates).toBe(0);
        const waveform = document.body.querySelector('.waveform-display');
        expect(waveform).not.toBeNull();
        expect(waveform!.getAttribute('aria-valuenow')).toBe('11');
        expect(waveform!.getAttribute('aria-valuetext')).toBe('00:11.00 of 03:00.00');
        const syncClock = document.body.querySelector('.w-24.text-right');
        expect(syncClock?.textContent?.trim()).toBe('0:11 / 3:00');

        wrapper.unmount();
    });

    it('focuses the sync editor dialog container on open and preserves Space/Enter activation on interactive buttons', async () => {
        const { nextTick } = await import('vue');
        const { usePlayer } = await import('@/composables/usePlayer');
        const player = usePlayer();

        const threePlainLines: Lyrics = {
            ...plainLyrics(42),
            content: 'First line\nSecond line\nThird line',
        };
        const savedCalls: unknown[] = [];

        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 42, lyrics_type: 'unsynced', duration_ms: 180000 })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics') return threePlainLines;
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            if (cmd === 'save_lyrics') { savedCalls.push(args); return threePlainLines; }
            return null;
        });

        player.current.value = { id: 42, title: 'Test Track', artist: 'Test Artist' };
        player.durationSec.value = 180;
        player.positionSec.value = 12.5;
        player.isPlaying.value = true;

        const wrapper = mount(LyricsView, { attachTo: document.body });
        await flushPromises();
        await wrapper.findAll('.lyrics-track-list .cursor-pointer')[0].trigger('click');
        await flushPromises();
        await nextTick();

        await wrapper.find('button[title="Edit"]').trigger('click');
        await flushPromises();
        await nextTick();

        const syncBtn = wrapper.findAll('button').find(b => b.text().includes('Sync Timestamps'));
        expect(syncBtn).toBeTruthy();
        await syncBtn!.trigger('click');
        await flushPromises();
        await nextTick();

        const dialog = document.body.querySelector<HTMLElement>('.sync-editor[role="dialog"]');
        expect(dialog).not.toBeNull();
        expect(document.activeElement).toBe(dialog);

        const getTimeInput = (lineNum: number) =>
            dialog!.querySelector<HTMLInputElement>(`input[aria-label="Timestamp for line ${lineNum}"]`)!;
        const getRows = () =>
            Array.from(dialog!.querySelectorAll<HTMLElement>('.timestamp-editor .space-y-2 > div'));
        const getSelectedIdx = () =>
            getRows().findIndex(row => row.classList.contains('bg-accent-soft'));

        expect(getSelectedIdx()).toBe(0);
        expect(getTimeInput(1).value).toBe('—');

        const buttons = Array.from(dialog!.querySelectorAll<HTMLButtonElement>('button'));
        const findBtn = (label: string) => buttons.find(b => b.textContent?.includes(label));

        const cancelBtn = findBtn('Cancel');
        const saveBtn = findBtn('Save & Close');
        const addLineBtn = findBtn('Add Line');
        const stretchedBtn = dialog!.querySelector<HTMLButtonElement>('button[aria-label="Select sync line 1"]');
        const shiftAllBtn = findBtn('Shift all');
        const snapToGridBtn = findBtn('Snap to grid');
        const validateBtn = findBtn('Validate timing');
        const clearAllBtn = findBtn('Clear timestamps');
        const saveIconSpan = saveBtn?.querySelector<HTMLElement>('span');

        const interactiveTargets: HTMLElement[] = [
            cancelBtn!,
            saveBtn!,
            addLineBtn!,
            stretchedBtn!,
            shiftAllBtn!,
            snapToGridBtn!,
            validateBtn!,
            clearAllBtn!,
            saveIconSpan!,
        ];
        expect(interactiveTargets.every(Boolean)).toBe(true);

        for (const target of interactiveTargets) {
            if (target instanceof HTMLButtonElement) target.focus();
            for (const key of [' ', 'Enter']) {
                const ev = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true });
                target.dispatchEvent(ev);
                await nextTick();
                expect(ev.defaultPrevented).toBe(false);
                expect(getTimeInput(1).value).toBe('—');
                expect(getSelectedIdx()).toBe(0);
            }
        }

        // Ctrl+S still saves from a focused interactive button once a line is marked.
        dialog!.focus();
        dialog!.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true }));
        await nextTick();
        expect(getTimeInput(1).value).toBe('00:12.50');

        cancelBtn!.focus();
        const saveShortcut = new KeyboardEvent('keydown', { key: 's', ctrlKey: true, bubbles: true, cancelable: true });
        cancelBtn!.dispatchEvent(saveShortcut);
        await flushPromises();
        expect(saveShortcut.defaultPrevented).toBe(true);
        expect(savedCalls).toHaveLength(1);

        wrapper.unmount();
    });

    it('runs sync editor shortcuts on the dialog container and ignores them inside text and number inputs', async () => {
        const { nextTick } = await import('vue');
        const { usePlayer } = await import('@/composables/usePlayer');
        const player = usePlayer();

        const threePlainLines: Lyrics = {
            ...plainLyrics(42),
            content: 'First line\nSecond line\nThird line',
        };

        mockInvoke((cmd) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack({ id: 42, lyrics_type: 'unsynced', duration_ms: 180000 })], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics') return threePlainLines;
            if (cmd === 'get_lyrics_stats') return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        player.current.value = { id: 42, title: 'Test Track', artist: 'Test Artist' };
        player.durationSec.value = 180;
        player.positionSec.value = 12.5;
        player.isPlaying.value = true;

        const wrapper = mount(LyricsView, { attachTo: document.body });
        await flushPromises();
        await wrapper.findAll('.lyrics-track-list .cursor-pointer')[0].trigger('click');
        await flushPromises();
        await nextTick();

        await wrapper.find('button[title="Edit"]').trigger('click');
        await flushPromises();
        await nextTick();

        const syncBtn = wrapper.findAll('button').find(b => b.text().includes('Sync Timestamps'));
        await syncBtn!.trigger('click');
        await flushPromises();
        await nextTick();

        const dialog = document.body.querySelector<HTMLElement>('.sync-editor[role="dialog"]')!;
        const getTimeInput = (lineNum: number) =>
            dialog.querySelector<HTMLInputElement>(`input[aria-label="Timestamp for line ${lineNum}"]`)!;
        const getRows = () =>
            Array.from(dialog.querySelectorAll<HTMLElement>('.timestamp-editor .space-y-2 > div'));
        const getSelectedIdx = () =>
            getRows().findIndex(row => row.classList.contains('bg-accent-soft'));

        // Focus sits on syncEditorRef: Space marks line 1 and advances to line 2
        dialog.focus();
        const spaceEv = new KeyboardEvent('keydown', { key: ' ', bubbles: true, cancelable: true });
        dialog.dispatchEvent(spaceEv);
        await nextTick();
        expect(spaceEv.defaultPrevented).toBe(true);
        expect(getTimeInput(1).value).toBe('00:12.50');
        expect(getSelectedIdx()).toBe(1);

        // Enter advances to line 3
        const enterEv = new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true });
        dialog.dispatchEvent(enterEv);
        await nextTick();
        expect(enterEv.defaultPrevented).toBe(true);
        expect(getSelectedIdx()).toBe(2);

        // ArrowUp moves back to line 2
        const upEv = new KeyboardEvent('keydown', { key: 'ArrowUp', bubbles: true, cancelable: true });
        dialog.dispatchEvent(upEv);
        await nextTick();
        expect(upEv.defaultPrevented).toBe(true);
        expect(getSelectedIdx()).toBe(1);

        // ArrowDown moves to line 3
        const downEv = new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true });
        dialog.dispatchEvent(downEv);
        await nextTick();
        expect(downEv.defaultPrevented).toBe(true);
        expect(getSelectedIdx()).toBe(2);

        // Backspace removes the last marked timestamp (line 1)
        const backspaceEv = new KeyboardEvent('keydown', { key: 'Backspace', bubbles: true, cancelable: true });
        dialog.dispatchEvent(backspaceEv);
        await nextTick();
        expect(backspaceEv.defaultPrevented).toBe(true);
        expect(getTimeInput(1).value).toBe('—');

        // Text and number inputs still ignore editor shortcuts
        const lyricInput = dialog.querySelector<HTMLInputElement>('input[aria-label="Lyric text for line 1"]')!;
        const shiftInput = dialog.querySelector<HTMLInputElement>('input[aria-label="Shift timestamps in seconds"]')!;
        expect(lyricInput).toBeTruthy();
        expect(shiftInput).toBeTruthy();

        for (const input of [lyricInput, shiftInput]) {
            input.focus();
            for (const key of [' ', 'Enter', 'Backspace', 'ArrowDown', 'ArrowUp']) {
                const ev = new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true });
                input.dispatchEvent(ev);
                await nextTick();
                expect(ev.defaultPrevented).toBe(false);
                expect(getTimeInput(1).value).toBe('—');
                expect(getSelectedIdx()).toBe(2);
            }
        }

        wrapper.unmount();
    });
});

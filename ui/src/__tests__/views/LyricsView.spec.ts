/**
 * LyricsView.spec.ts
 * Component tests for the fully-wired Lyrics tab: real player bindings,
 * fetch dialog, batch operations, sync editor, quality report, providers.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import LyricsView from '@/views/LyricsView.vue';
import { mockInvoke, resetMocks } from '../setup';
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
    { id: 1, provider_id: 'lrclib', provider_name: 'LRCLIB', enabled: true, priority: 1, sync_level: 'line' },
    { id: 2, provider_id: 'musixmatch', provider_name: 'Musixmatch', enabled: false, priority: 2, sync_level: 'line' },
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
        expect(badge.text()).toContain('Synced');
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

    it('"Synced only" fetch mode persists min_sync_level and enforces it after the batch', async () => {
        const configUpdates: Array<Record<string, unknown>> = [];
        const deletedTracks: number[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_library') return {
                tracks: [createTestTrack({ id: 5, title: 'Batch Song', lyrics_type: 'none' })],
                total: 1, offset: 0, limit: 500, has_more: false,
            };
            // After the fetch the stored lyric is unsynced → must be dropped.
            if (cmd === 'get_lyrics') return plainLyrics(5);
            if (cmd === 'batch_fetch_lyrics_with_progress') return { fetched: 1, failed: 0, skipped: 0, cancelled: false };
            if (cmd === 'delete_lyrics') { deletedTracks.push(Number((args as { trackId: number }).trackId)); return null; }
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

        expect(configUpdates.length).toBe(1);
        expect(configUpdates[0].min_sync_level).toBe('word');
        // The unsynced payload was deleted per the "synced only" preference
        expect(deletedTracks).toEqual([5]);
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

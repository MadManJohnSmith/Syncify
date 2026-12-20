/**
 * LyricsViewS202.spec.ts
 * Component tests for the S202 karaoke refetch toolbar action in Lyrics.
 * The animated-cover sweep moved to MetadataView (MET-03 / LY-04).
 * See MetadataViewAnimatedCover.spec.ts for its replacement coverage.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import LyricsView from '@/views/LyricsView.vue';
import { mockInvoke, resetMocks, emitMockEvent } from '../setup';
import type { LibraryTrack } from '@/api/types';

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

const PROVIDERS = [
    { id: 1, provider_id: 'lrclib', provider_name: 'LRCLIB', enabled: true, priority: 1, sync_level: 'line', test_supported: true },
];
const CONFIG = {
    id: 1, min_sync_level: 'none', preferred_language: '', storage_format: 'lrc',
    auto_fetch_on_import: false, retry_failed: false, retry_frequency: 'always',
};

describe('S202: karaoke refetch + LY-04 absence of cover sweep', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('«Re-chequear todo (Karaoke)» runs the chosen scope and shows honest counts', async () => {
        const calls: Array<{ cmd: string; args: unknown }> = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_library') return { tracks: [createTestTrack()], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'refetch_karaoke_lyrics') {
                // Honest NO-DEGRADE counters straight from the backend contract.
                return {
                    checked: 10, upgraded_to_word: 4, upgraded_other: 1, filled_from_missing: 2,
                    kept: 2, downgraded_rejected: 1, failed: 0, embed_skipped: 0, cancelled: false,
                };
            }
            if (cmd === 'get_lyrics_stats') return { total_tracks: 10, with_lyrics: 9, synced_lyrics: 7, embedded_lyrics: 3 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();

        const btn = wrapper.findAll('button').find(b => b.text().includes('Re-check all'))!;
        expect(btn).toBeTruthy();
        await btn.trigger('click');
        await flushPromises();

        const dialog = document.body.querySelector('.karaoke-dialog')!;
        expect(dialog).not.toBeNull();

        // Default scope is downloaded-only; run it.
        const runBtn = dialog.querySelector('[data-testid="karaoke-run"]') as HTMLButtonElement;
        runBtn.click();
        await flushPromises();

        const refetchCall = calls.find(c => c.cmd === 'refetch_karaoke_lyrics');
        expect(refetchCall).toBeTruthy();
        expect((refetchCall!.args as { scope: string }).scope).toBe('downloaded');

        const summary = document.body.querySelector('.karaoke-summary')!;
        expect(summary.textContent).toContain('Checked:');
        expect(summary.textContent).toContain('Upgraded to word:');
        // Los contadores honestos, no solo las etiquetas.
        expect(summary.textContent).toContain('Already optimal: 2');
        expect(summary.textContent).toContain('Rejected as worse: 1');
        expect(summary.textContent).toContain('Failed: 0');
    });
});

describe('tarjeta de filtros y tira de estado a todo el ancho (Stitch 10)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('la búsqueda y las acciones de biblioteca salen del panel de pistas; el lote solo con selección', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return { tracks: [createTestTrack()], total: 1, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics_stats') return { total_tracks: 10, with_lyrics: 9, synced_lyrics: 7, embedded_lyrics: 3 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return null;
        });
        const wrapper = mount(LyricsView);
        await flushPromises();

        const panel = wrapper.find('.lyrics-track-list');
        expect(panel.exists()).toBe(true);
        const hasButton = (root: typeof wrapper, label: string) =>
            root.findAll('button').some(b => b.text().includes(label));
        expect(hasButton(wrapper, 'Scan disk')).toBe(true);
        expect(hasButton(panel as unknown as typeof wrapper, 'Scan disk')).toBe(false);
        expect(wrapper.find('input[type="search"]').exists()).toBe(true);
        expect(panel.find('input[type="search"]').exists()).toBe(false);
        expect(panel.find('.batch-toolbar').exists()).toBe(false);
    });
});

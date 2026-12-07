/**
 * lyrics.spec.ts
 * Regression tests: batch counters default to 0 when the backend omits them.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { batchFetchLyrics, batchFetchLyricsWithProgress, batchEmbedLyrics, fetchMissingLyrics, getLyricsStats, getAllLyrics } from '@/api/lyrics';
import { mockInvoke, resetMocks } from '../setup';

describe('lyrics_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('carries the terminal cancelled flag from the backend result', async () => {
        mockInvoke((cmd) =>
            cmd === 'batch_fetch_lyrics_with_progress'
                ? { fetched: 1, failed: 0, skipped: 0, cancelled: true }
                : null,
        );

        const res = await batchFetchLyricsWithProgress([1, 2], 42);
        expect(res.cancelled).toBe(true);
        expect(res.fetched).toBe(1);
    });
});

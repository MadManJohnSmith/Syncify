/**
 * enrichment.spec.ts
 * Regression tests: enrichment preview/status payloads normalize defensively.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    previewLibraryEnrichment,
    startLibraryEnrichment,
    getLibraryEnrichmentStatus,
} from '@/api/enrichment';
import { mockInvoke, resetMocks } from '../setup';

describe('enrichment_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('start_library_enrichment normalizes snake_case legacy payloads too', async () => {
        mockInvoke((cmd) => (cmd === 'start_library_enrichment'
            ? { job_id: 'legacy', mode: 'selection', total_tracks: 3, processed_tracks: 1 }
            : null));

        const summary = await startLibraryEnrichment('selection', [1]);

        expect(summary.jobId).toBe('legacy');
        expect(summary.mode).toBe('selection');
        expect(summary.totalTracks).toBe(3);
        expect(summary.processedTracks).toBe(1);
        expect(summary.modifiedTracks).toBe(0);
        expect(summary.status).toBe('queued');
    });
});

/**
 * dashboard.spec.ts
 * Regression tests: missing fields in dashboard command responses must default safely.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    getDashboardStats,
    getHealthChecks,
    getServiceHealth,
    getLibrarySnapshots,
    getDuplicateStats,
    autoResolveDuplicates,
} from '@/api/dashboard';
import { mockInvoke, resetMocks } from '../setup';

describe('dashboard_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('normalizes auto_resolve_duplicates counters', async () => {
        mockInvoke((cmd) => (cmd === 'auto_resolve_duplicates' ? { groups_resolved: 3, tracksRemoved: 5 } : null));
        const res = await autoResolveDuplicates();
        expect(res.groups_resolved).toBe(3);
        expect(res.tracks_removed).toBe(5);

        mockInvoke(() => null);
        const empty = await autoResolveDuplicates();
        expect(empty.groups_resolved).toBe(0);
        expect(empty.tracks_removed).toBe(0);
    });
});

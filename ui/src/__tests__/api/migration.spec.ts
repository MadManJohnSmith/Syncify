/**
 * migration.spec.ts
 * Regression tests: migration lists and preview totals default safely.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    getMigrationDestinations,
    previewMigration,
    startMigration,
} from '@/api/migration';
import { mockInvoke, resetMocks } from '../setup';

describe('migration_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('normalizes get_migration_destinations to lowercase service ids (4.2)', async () => {
        mockInvoke((cmd) => (cmd === 'get_migration_destinations'
            ? ['Qobuz', 'TIDAL', 'Spotify', 'deezer', 'soundcloud']
            : null));

        expect(await getMigrationDestinations()).toEqual(['qobuz', 'tidal', 'spotify', 'deezer', 'soundcloud']);
    });

    it('rejects same-service global or identical accounts in preview and start', async () => {
        const calls: string[] = [];
        mockInvoke((cmd) => { calls.push(cmd); return cmd === 'start_migration' ? 'job-1' : {}; });
        for (const ids of [[null, null], [1, null], [null, 2], [1, 1]] as const) {
            await expect(previewMigration('spotify', 'spotify', undefined, undefined, ...ids)).rejects.toThrow('explicit, distinct accounts');
            await expect(startMigration('spotify', 'spotify', undefined, undefined, ...ids)).rejects.toThrow('explicit, distinct accounts');
        }
        expect(calls).toEqual([]);
        await previewMigration('spotify', 'spotify', undefined, undefined, 1, 2);
        await startMigration('spotify', 'spotify', undefined, undefined, 1, 2);
        expect(calls).toEqual(['preview_migration', 'start_migration']);
    });
});

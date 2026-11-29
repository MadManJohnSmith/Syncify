/**
 * migration.spec.ts
 * Regression tests: migration lists and preview totals default safely.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    getMigrationHistory,
    getMigrationTemplates,
    getMigrationDestinations,
    getMigrationJournal,
    undoMigration,
    retryFailedItems,
    previewMigration,
    startMigration,
    searchDestinationTrack,
    reviewMigrationCandidates,
    decideMigrationReviewItem,
} from '@/api/migration';
import { mockInvoke, resetMocks } from '../setup';

describe('migration_handles_missing_fields_test', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('coerces non-array list responses to empty arrays', async () => {
        mockInvoke(() => null);
        expect(await getMigrationHistory(10)).toEqual([]);
        expect(await getMigrationTemplates()).toEqual([]);
        expect(await getMigrationDestinations()).toEqual([]);
    });

    it('normalizes get_migration_destinations to lowercase service ids (4.2)', async () => {
        mockInvoke((cmd) => (cmd === 'get_migration_destinations'
            ? ['Qobuz', 'TIDAL', 'Spotify', 'deezer', 'soundcloud']
            : null));

        expect(await getMigrationDestinations()).toEqual(['qobuz', 'tidal', 'spotify', 'deezer', 'soundcloud']);
    });

    it('coerces retry_failed_items count to a number', async () => {
        mockInvoke(() => null);
        expect(await retryFailedItems('job-1')).toBe(0);

        mockInvoke((cmd) => (cmd === 'retry_failed_items' ? 6 : null));
        expect(await retryFailedItems('job-1')).toBe(6);
    });

    it('passes selected account IDs and explicit null defaults to migration commands', async () => {
        const calls: Array<[string, Record<string, unknown> | undefined]> = [];
        mockInvoke((cmd, args) => { calls.push([cmd, args]); return cmd === 'start_migration' ? 'job-1' : []; });
        await previewMigration('spotify', 'tidal', undefined, undefined, 5, 8);
        await startMigration('spotify', 'tidal', undefined, undefined, 5, 8);
        await searchDestinationTrack('tidal', 'song', 8);
        expect(calls.find(([cmd]) => cmd === 'preview_migration')?.[1]).toMatchObject({ sourceAccountId: 5, destinationAccountId: 8 });
        expect(calls.find(([cmd]) => cmd === 'start_migration')?.[1]).toMatchObject({ sourceAccountId: 5, destinationAccountId: 8 });
        expect(calls.find(([cmd]) => cmd === 'search_destination_track')?.[1]).toMatchObject({ accountId: 8 });
        calls.length = 0;
        await previewMigration('spotify', 'tidal');
        await startMigration('spotify', 'tidal');
        await searchDestinationTrack('tidal', 'song');
        expect(calls.find(([cmd]) => cmd === 'preview_migration')?.[1]).toMatchObject({ sourceAccountId: null, destinationAccountId: null });
        expect(calls.find(([cmd]) => cmd === 'start_migration')?.[1]).toMatchObject({ sourceAccountId: null, destinationAccountId: null });
        expect(calls.find(([cmd]) => cmd === 'search_destination_track')?.[1]).toMatchObject({ accountId: null });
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

    it('preserves source/destination account IDs on migration jobs', async () => {
        const job = { id: 'job-1', source_account_id: 5, destination_account_id: 8 };
        mockInvoke(() => [job]);
        expect(await getMigrationHistory()).toEqual([job]);
    });

    it('defaults preview_migration totals and playlist list', async () => {
        mockInvoke((cmd) => (cmd === 'preview_migration'
            ? { total_tracks: 20, matched_tracks: 15, unmatched_tracks: 5, playlists: [{ id: 'p1', name: 'Mix', track_count: 10, matched_count: 8 }] }
            : null));

        const preview = await previewMigration('spotify', 'tidal');
        expect(preview.total_tracks).toBe(20);
        expect(preview.matched_tracks).toBe(15);
        expect(preview.unmatched_tracks).toBe(5);
        expect(preview.playlists).toHaveLength(1);

        mockInvoke(() => null);
        const zeroed = await previewMigration('spotify', 'tidal');
        expect(zeroed.total_tracks).toBe(0);
        expect(zeroed.matched_tracks).toBe(0);
        expect(zeroed.unmatched_tracks).toBe(0);
        expect(zeroed.playlists).toEqual([]);
    });

    it('asks for a review page and stores the manual decision with the exact route', async () => {
        const calls: Array<[string, Record<string, unknown> | undefined]> = [];
        mockInvoke((cmd, args) => {
            calls.push([cmd, args]);
            if (cmd === 'review_migration_candidates') {
                return {
                    items: [{ source_external_id: 'sp-2', title: 'Doubtful', artist: 'A', match_confidence: 0.4, suggested_destination_track_id: 'qb-1' }],
                    scanned: 1,
                    total: 3,
                    threshold: 0.8,
                    next_offset: 1,
                };
            }
            if (cmd === 'decide_migration_review_item') {
                return { source_external_id: 'sp-2', action: 'match', destination_track_id: 'qb-1' };
            }
            return null;
        });

        const queue = await reviewMigrationCandidates(
            'spotify', 'qobuz', ['pl-1'], undefined, 5, 8, 2, 25,
        );
        expect(queue.items).toHaveLength(1);
        expect(queue.items[0]).toMatchObject({ source_external_id: 'sp-2', match_confidence: 0.4, suggested_destination_track_id: 'qb-1' });
        expect(queue.next_offset).toBe(1);
        expect(calls.find(([cmd]) => cmd === 'review_migration_candidates')?.[1]).toMatchObject({
            sourceService: 'spotify', sourceAccountId: 5, destinationService: 'qobuz',
            destinationAccountId: 8, playlistIds: ['pl-1'], offset: 2, limit: 25,
        });

        const decision = await decideMigrationReviewItem('spotify', 'qobuz', 5, 8, 'sp-2', 'match', 'qb-1');
        expect(decision).toMatchObject({ source_external_id: 'sp-2', action: 'match', destination_track_id: 'qb-1' });
        expect(calls.find(([cmd]) => cmd === 'decide_migration_review_item')?.[1]).toMatchObject({
            sourceExternalId: 'sp-2', action: 'match', destinationTrackId: 'qb-1',
        });
    });

    it('lists the job journal with destination, account and preexistence', async () => {
        const calls: Array<[string, Record<string, unknown> | undefined]> = [];
        mockInvoke((cmd, args) => {
            calls.push([cmd, args]);
            if (cmd !== 'get_migration_journal') return null;
            return [
                {
                    id: 7,
                    job_id: 'job-1',
                    item_id: null,
                    destination_service: 'qobuz',
                    destination_account_id: 3,
                    collection: 'tracks',
                    container_id: null,
                    destination_id: 'qb-1',
                    preexistence: 'created',
                    state: 'active',
                    undo_error: null,
                    undo_attempted_at: null,
                    created_at: '2026-01-01',
                },
                {
                    id: 8,
                    job_id: 'job-1',
                    item_id: 2,
                    destination_service: 'qobuz',
                    destination_account_id: null,
                    collection: 'albums',
                    container_id: '',
                    destination_id: 'qb-album',
                    preexistence: 'preexisting',
                    state: 'active',
                },
            ];
        });

        const journal = await getMigrationJournal('job-1');
        expect(calls).toEqual([['get_migration_journal', { jobId: 'job-1' }]]);
        expect(journal).toHaveLength(2);
        expect(journal[0].destination_service).toBe('qobuz');
        expect(journal[0].destination_account_id).toBe(3);
        expect(journal[0].preexistence).toBe('created');
        expect(journal[1].destination_account_id).toBeNull();
        expect(journal[1].container_id).toBeNull();
        expect(journal[1].undo_error).toBeNull();
        expect(journal[1].created_at).toBe('');
    });

    it('coerces a missing journal response to an empty list', async () => {
        mockInvoke(() => null);
        expect(await getMigrationJournal('job-1')).toEqual([]);
    });

    it('executes the best-effort undo and normalizes the per-item report', async () => {
        const calls: Array<[string, Record<string, unknown> | undefined]> = [];
        mockInvoke((cmd, args) => {
            calls.push([cmd, args]);
            if (cmd !== 'undo_migration') return null;
            return {
                job_id: 'job-1',
                undone: 1,
                failed: 1,
                unsupported: 1,
                skipped_preexisting: 2,
                skipped_unknown: 1,
                skipped_already_undone: 0,
                skipped_account_missing: 0,
                items: [
                    { journal_id: 7, collection: 'tracks', destination_id: 'qb-1', state: 'undone', error: null },
                    { journal_id: 8, collection: 'albums', destination_id: 'qb-2', state: 'undo_failed', error: 'provider rejected' },
                    { journal_id: 9, collection: 'playlists', destination_id: 'pl-1', state: 'undo_unsupported', error: 'not allowed' },
                ],
            };
        });

        const report = await undoMigration('job-1');
        expect(calls).toEqual([['undo_migration', { jobId: 'job-1' }]]);
        expect(report).toMatchObject({
            job_id: 'job-1',
            undone: 1,
            failed: 1,
            unsupported: 1,
            skipped_preexisting: 2,
            skipped_unknown: 1,
        });
        expect(report.items).toHaveLength(3);
        expect(report.items[1]).toMatchObject({ journal_id: 8, state: 'undo_failed', error: 'provider rejected' });
        expect(report.items[2].state).toBe('undo_unsupported');
    });

    it('defaults a missing undo report instead of fabricating success', async () => {
        mockInvoke(() => null);
        const report = await undoMigration('job-1');
        expect(report).toMatchObject({ undone: 0, failed: 0, unsupported: 0, items: [] });
        expect(report.items).toEqual([]);
    });
});

/**
 * Unit tests for useMigration composable (TASK-57)
 * Tests auto-cleanup of Tauri event listeners on component unmount and state updates.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { defineComponent } from 'vue';
import { mount } from '@vue/test-utils';
import * as tauriEvent from '@tauri-apps/api/event';
import * as migrationApi from '@/api/migration';
import { useMigration } from '@/composables/useMigration';
import { resetMocks, emitMockEvent } from '../setup';

describe('useMigration Composable (TASK-57)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('manually calling cleanup() triggers unlisten and prevents double unlistening', async () => {
        // #863: setupProgressListener registers the transfer and the preview
        // listeners; each one is released exactly once.
        const unlistenByEvent = new Map<string, ReturnType<typeof vi.fn>>();
        vi.spyOn(tauriEvent, 'listen').mockImplementation(async (name) => {
            const fn = vi.fn();
            unlistenByEvent.set(String(name), fn);
            return fn;
        });

        const migration = useMigration();
        await migration.setupProgressListener();

        expect(unlistenByEvent.size).toBe(2);
        for (const fn of unlistenByEvent.values()) expect(fn).not.toHaveBeenCalled();

        // Manual cleanup
        migration.cleanup();
        for (const fn of unlistenByEvent.values()) expect(fn).toHaveBeenCalledTimes(1);

        // Calling cleanup a second time does not re-invoke unlisten
        migration.cleanup();
        for (const fn of unlistenByEvent.values()) expect(fn).toHaveBeenCalledTimes(1);
    });

    it('cleans up previous listener when setupProgressListener is called consecutively', async () => {
        const registered: Array<ReturnType<typeof vi.fn>> = [];
        vi.spyOn(tauriEvent, 'listen').mockImplementation(async () => {
            const fn = vi.fn();
            registered.push(fn);
            return fn;
        });

        const migration = useMigration();
        await migration.setupProgressListener();
        const first = registered.slice();
        expect(first).toHaveLength(2);
        for (const fn of first) expect(fn).not.toHaveBeenCalled();

        // Second call should cleanup the first pair of listeners
        await migration.setupProgressListener();
        const second = registered.slice(2);
        for (const fn of first) expect(fn).toHaveBeenCalledTimes(1);
        for (const fn of second) expect(fn).not.toHaveBeenCalled();

        migration.cleanup();
        for (const fn of second) expect(fn).toHaveBeenCalledTimes(1);
    });

    it('updates progress state and triggers history reload on completed status', async () => {
        let listenerHandler!: (event: { payload: any }) => void;
        vi.spyOn(tauriEvent, 'listen').mockImplementation(async (_name, handler) => {
            listenerHandler = handler as any;
            return () => {};
        });

        const migration = useMigration();
        const getHistorySpy = vi.spyOn(migrationApi, 'getMigrationHistory').mockResolvedValue([]);

        await migration.setupProgressListener();
        expect(listenerHandler).toBeDefined();

        listenerHandler({
            payload: {
                job_id: 'job-123',
                current_item: 5,
                total_items: 10,
                current_track: 'Test Song',
                status: 'running',
                completed_count: 4,
                failed_count: 1,
                skipped_count: 0,
            },
        });

        expect(migration.progress.job_id).toBe('job-123');
        expect(migration.progress.current_item).toBe(5);
        expect(migration.progress.total_items).toBe(10);
        expect(migration.progress.current_track).toBe('Test Song');
        expect(migration.progress.status).toBe('running');
        expect(getHistorySpy).not.toHaveBeenCalled();

        // Emit completed status
        listenerHandler({
            payload: {
                job_id: 'job-123',
                current_item: 10,
                total_items: 10,
                current_track: 'Finished Song',
                status: 'completed',
                completed_count: 9,
                failed_count: 1,
                skipped_count: 0,
            },
        });

        expect(migration.progress.status).toBe('completed');
        expect(getHistorySpy).toHaveBeenCalledTimes(1);
    });

    it('maps derived payload fields (percent, speed, eta, current_action) into progress state', async () => {
        // Regression for FE-1: the migration-progress payload carries the
        // derived metrics the MigrationView progress screen consumes.
        let listenerHandler!: (event: { payload: any }) => void;
        vi.spyOn(tauriEvent, 'listen').mockImplementation(async (_name, handler) => {
            listenerHandler = handler as any;
            return () => {};
        });

        const migration = useMigration();
        await migration.setupProgressListener();
        expect(listenerHandler).toBeDefined();

        listenerHandler({
            payload: {
                job_id: 'job-456',
                current_item: 25,
                total_items: 100,
                current_track: 'Queen - Bohemian Rhapsody',
                status: 'running',
                completed_count: 20,
                failed_count: 3,
                skipped_count: 2,
                percent: 25.0,
                speed: 25.0,
                eta: '3 min 0 s',
                current_action: 'Transferring Bohemian Rhapsody',
            },
        });

        expect(migration.progress.percent).toBe(25.0);
        expect(migration.progress.speed).toBe(25.0);
        expect(migration.progress.eta).toBe('3 min 0 s');
        expect(migration.progress.current_action).toBe('Transferring Bohemian Rhapsody');

        // Values are replaced on every event, not merged
        listenerHandler({
            payload: {
                job_id: 'job-456',
                current_item: 100,
                total_items: 100,
                current_track: 'Migration complete',
                status: 'completed',
                completed_count: 97,
                failed_count: 2,
                skipped_count: 1,
                percent: 100,
                speed: 50.0,
                eta: '0 s',
                current_action: 'Migration complete',
            },
        });

        expect(migration.progress.percent).toBe(100);
        expect(migration.progress.speed).toBe(50.0);
        expect(migration.progress.eta).toBe('0 s');
        expect(migration.progress.current_action).toBe('Migration complete');
    });

    it('records auditError on runAudit rejection, resets loading state, and clears it on retry success', async () => {
        const auditReport = {
            schema_ok: true,
            schema_version: 12,
            missing_tables: [],
            legacy_services_detected: [],
            summary: 'Database is healthy',
        };
        const auditSpy = vi.spyOn(migrationApi, 'runMigrationAudit')
            .mockRejectedValueOnce(new Error('SQLite database is locked'))
            .mockResolvedValueOnce(auditReport);

        const migration = useMigration();
        await expect(migration.runAudit()).rejects.toThrow('SQLite database is locked');
        expect(migration.isRunningAudit.value).toBe(false);
        expect(migration.auditError.value).toBe('SQLite database is locked');
        expect(migration.migrationAudit.value).toBeNull();

        const report = await migration.runAudit();
        expect(auditSpy).toHaveBeenCalledTimes(2);
        expect(migration.isRunningAudit.value).toBe(false);
        expect(migration.auditError.value).toBeNull();
        expect(report).toEqual(auditReport);
        expect(migration.migrationAudit.value).toEqual(auditReport);
    });

    it('loadJobDetails fetches summary without unbounded item fetch and supports lazy section pagination', async () => {
        const jobDetails = {
            id: 'job-paginated',
            source_service: 'spotify',
            destination_service: 'qobuz',
            source_account_id: 1,
            destination_account_id: 2,
            source_playlist_ids: null,
            collections: null,
            options: '{}',
            status: 'completed',
            total_items: 300,
            completed_items: 195,
            failed_items: 105,
            skipped_items: 0,
            started_at: null,
            completed_at: null,
            error_message: null,
            created_at: '2026-01-01 00:00:00',
        };
        const getDetailsSpy = vi.spyOn(migrationApi, 'getMigrationDetails').mockResolvedValue(jobDetails);
        const getSummarySpy = vi.spyOn(migrationApi, 'getMigrationItemSummary').mockResolvedValue({
            total: 300,
            matched: 195,
            failed: 105,
            skipped: 0,
            manual_matched: 0,
            transferred_by_kind: { track: 195 },
        });
        const getPageSpy = vi.spyOn(migrationApi, 'getMigrationItemsPage')
            .mockResolvedValueOnce({
                items: [{ id: 1, job_id: 'job-paginated', source_track_id: 's1', source_track_title: 'T1', source_track_artist: 'A1', source_track_album: null, source_playlist_id: null, source_playlist_name: null, kind: 'track', destination_track_id: null, match_confidence: null, match_method: null, status: 'failed', error_message: 'err', processed_at: null, created_at: '' }],
                total: 105,
                has_more: true,
            })
            .mockResolvedValueOnce({
                items: [{ id: 2, job_id: 'job-paginated', source_track_id: 's2', source_track_title: 'T2', source_track_artist: 'A2', source_track_album: null, source_playlist_id: null, source_playlist_name: null, kind: 'track', destination_track_id: null, match_confidence: null, match_method: null, status: 'failed', error_message: 'err', processed_at: null, created_at: '' }],
                total: 105,
                has_more: false,
            });
        const legacySpy = vi.spyOn(migrationApi, 'getMigrationItemsByStatus');

        const migration = useMigration();
        await migration.loadJobDetails('job-paginated');

        expect(getDetailsSpy).toHaveBeenCalledWith('job-paginated');
        expect(getSummarySpy).toHaveBeenCalledWith('job-paginated');
        expect(getPageSpy).not.toHaveBeenCalled();
        expect(legacySpy).not.toHaveBeenCalled();
        expect(migration.selectedJobSummary.value?.failed).toBe(105);
        expect(migration.selectedJobFailedLoaded.value).toBe(false);

        await migration.loadJobDetailsSection('job-paginated', 'failed', 100, 0, false);
        expect(migration.selectedJobFailedItems.value).toHaveLength(1);
        expect(migration.selectedJobFailedHasMore.value).toBe(true);
        expect(migration.selectedJobFailedLoaded.value).toBe(true);

        await migration.loadJobDetailsSection('job-paginated', 'failed', 100, 1, true);
        expect(migration.selectedJobFailedItems.value).toHaveLength(2);
        expect(migration.selectedJobFailedHasMore.value).toBe(false);
    });
});

/**
 * Unit tests for useMigration composable (TASK-57)
 * Tests auto-cleanup of Tauri event listeners on component unmount and state updates.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import * as tauriEvent from '@tauri-apps/api/event';
import * as migrationApi from '@/api/migration';
import { useMigration } from '@/composables/useMigration';
import { resetMocks } from '../setup';

describe('useMigration Composable (TASK-57)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('cleans up previous listener when setupProgressListener is called consecutively', async () => {
        const firstUnlisten = vi.fn();
        const secondUnlisten = vi.fn();

        vi.spyOn(tauriEvent, 'listen')
            .mockResolvedValueOnce(firstUnlisten)
            .mockResolvedValueOnce(secondUnlisten);

        const migration = useMigration();
        await migration.setupProgressListener();
        expect(firstUnlisten).not.toHaveBeenCalled();

        // Second call should cleanup first listener
        await migration.setupProgressListener();
        expect(firstUnlisten).toHaveBeenCalledTimes(1);
        expect(secondUnlisten).not.toHaveBeenCalled();

        migration.cleanup();
        expect(secondUnlisten).toHaveBeenCalledTimes(1);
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
});

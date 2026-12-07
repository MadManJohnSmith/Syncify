/**
 * downloadJobs.spec.ts — D02 IPC contract for the four download-job commands.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    createDownloadJob,
    estimateDownloadJob,
    getDownloadJobs,
    getDownloadJob,
    cancelDownloadJob,
    retryDownloadJobFailed,
    clearDownloadJobs,
    onDownloadJobProgress,
    type DownloadJobProgress,
} from '@/api/downloadJobs';
import { TauriEvents } from '@/api/tauri';
import { mockInvoke, resetMocks, emitMockEvent } from '../setup';


describe('Download Jobs lifecycle and event contract (D07, spec #111 / issue #119)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
    });

    it('onDownloadJobProgress receives the snake_case payload of the D07 event', async () => {
        const received: DownloadJobProgress[] = [];
        const unlisten = await onDownloadJobProgress((payload) => received.push(payload));

        emitMockEvent(TauriEvents.DOWNLOAD_JOB_PROGRESS, {
            job_id: 42,
            label: 'Favoritos',
            status: 'partial',
            total: 3,
            queued: 0,
            downloading: 0,
            completed: 1,
            failed: 1,
            cancelled: 1,
            skipped: 0,
            percent: 100,
            terminal: true,
        });

        expect(received).toHaveLength(1);
        expect(received[0].job_id).toBe(42);
        expect(received[0].status).toBe('partial');
        expect(received[0].percent).toBe(100);
        expect(received[0].terminal).toBe(true);

        unlisten();
        emitMockEvent(TauriEvents.DOWNLOAD_JOB_PROGRESS, {
            job_id: 7,
            label: null,
            status: 'running',
            total: 1,
            queued: 1,
            downloading: 0,
            completed: 0,
            failed: 0,
            cancelled: 0,
            skipped: 0,
            percent: 0,
            terminal: false,
        });
        expect(received).toHaveLength(1); // unlisten corta la suscripción
    });
});

import { describe, it, expect, vi, beforeEach } from 'vitest';
import { getActiveConcurrencyLocks } from '../../api/metadata';
import { createConcurrencyGuard } from '../../api/concurrency';
import * as tauri from '../../api/tauri';

describe('Concurrency Diagnostics & Asynchronous Flow Controls (TASK-29)', () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    describe('Concurrency Guards & Serialization', () => {
        it('releases lock cleanly in finally block even when a guarded task throws an error', async () => {
            const guard = createConcurrencyGuard({ maxConcurrent: 1 });

            // Run a task that rejects
            await expect(
                guard.run(async () => {
                    throw new Error('Task internal failure');
                })
            ).rejects.toThrow('Task internal failure');

            // Guard must not be locked or deadlocked
            expect(guard.isBusy()).toBe(false);
            expect(guard.activeCount()).toBe(0);

            // Next call must succeed
            const nextResult = await guard.run(async () => 'recovered_call');
            expect(nextResult).toBe('recovered_call');
        });
    });

    describe('getActiveConcurrencyLocks Sanitization', () => {
        it('normalizes lock list, filtering out nulls, non-strings, and whitespace entries', async () => {
            const rawLocks = [
                'lock:1234567890abcdef',
                null,
                '',
                '   ',
                'lock:fedcba0987654321',
                12345, // invalid type
            ];

            const invokeSpy = vi.spyOn(tauri, 'invokeCommand').mockResolvedValue(rawLocks);

            const result = await getActiveConcurrencyLocks();

            expect(invokeSpy).toHaveBeenCalledWith('get_active_concurrency_locks');
            expect(result).toHaveLength(2);
            expect(result[0]).toBe('lock:1234567890abcdef');
            expect(result[1]).toBe('lock:fedcba0987654321');

            invokeSpy.mockRestore();
        });
    });
});

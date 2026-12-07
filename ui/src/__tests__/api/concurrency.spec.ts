import { describe, it, expect, vi, beforeEach } from 'vitest';
import {
    getConcurrencyStatsSummary,
    getActiveConcurrencyLocks,
    normalizeConcurrencyStatsSummary,
} from '../../api/metadata';
import {
    createConcurrencyGuard,
    createLatestAsyncCaller,
    createAsyncQueue,
} from '../../api/concurrency';
import * as tauri from '../../api/tauri';

describe('Concurrency Diagnostics & Asynchronous Flow Controls (TASK-29)', () => {
    beforeEach(() => {
        vi.clearAllMocks();
    });

    describe('Race Conditions & Out-of-Order Response Discarding', () => {
        it('discards stale out-of-order responses when a slower initial request resolves after a faster subsequent request', async () => {
            // Each query resolves only when its deferred is released by the test.
            const pending = new Map<string, (value: string) => void>();
            const queryCatalog = (query: string) =>
                new Promise<string>((resolve) => {
                    pending.set(query, resolve);
                });

            const latestCaller = createLatestAsyncCaller(queryCatalog);
            let currentState = '';

            // Request A is initiated first
            const promiseA = latestCaller.call('queryA').then((res) => {
                if (res.status === 'resolved') {
                    currentState = res.data;
                }
                return res;
            });

            // Request B is initiated shortly after
            const promiseB = latestCaller.call('queryB').then((res) => {
                if (res.status === 'resolved') {
                    currentState = res.data;
                }
                return res;
            });

            // B resolves first even though A was requested first
            pending.get('queryB')!('results_for_queryB');
            const resB = await promiseB;

            pending.get('queryA')!('results_for_queryA');
            const resA = await promiseA;

            // Request B should have resolved and updated state
            expect(resB.status).toBe('resolved');
            if (resB.status === 'resolved') {
                expect(resB.data).toBe('results_for_queryB');
            }

            // Request A should have been safely discarded as stale
            expect(resA.status).toBe('discarded');
            if (resA.status === 'discarded') {
                expect(resA.reason).toBe('stale');
            }

            // State reflects the newest request (B), NOT overwritten by slow request (A)
            expect(currentState).toBe('results_for_queryB');
        });

        it('discards in-flight responses when explicitly cancelled', async () => {
            let releaseSlow!: (value: string) => void;
            const slowOperation = () =>
                new Promise<string>((resolve) => {
                    releaseSlow = resolve;
                });

            const latestCaller = createLatestAsyncCaller(slowOperation);
            let state = 'initial';

            const callPromise = latestCaller.call().then((res) => {
                if (res.status === 'resolved') {
                    state = res.data;
                }
                return res;
            });

            expect(latestCaller.isPending()).toBe(true);

            // Cancel immediately while in-flight
            latestCaller.cancel();

            // The operation finishes after cancellation
            releaseSlow('sensitive_completed_data');
            const result = await callPromise;

            expect(result.status).toBe('discarded');
            if (result.status === 'discarded') {
                expect(result.reason).toBe('cancelled');
            }
            // State remains untouched
            expect(state).toBe('initial');
            expect(latestCaller.isPending()).toBe(false);
        });
    });

    describe('Concurrency Guards & Serialization', () => {
        it('guards against concurrent overlapping executions and blocks secondary invocations', async () => {
            const guard = createConcurrencyGuard({ maxConcurrent: 1 });
            let runningCount = 0;
            let peakConcurrent = 0;

            let releaseFirst!: () => void;
            const firstGate = new Promise<void>((resolve) => {
                releaseFirst = resolve;
            });

            const executeGuarded = async (id: number, gate: Promise<void>) => {
                return guard.run(async () => {
                    runningCount++;
                    peakConcurrent = Math.max(peakConcurrent, runningCount);
                    await gate;
                    runningCount--;
                    return `done_${id}`;
                });
            };

            // Start first task, held open by its gate
            const task1Promise = executeGuarded(1, firstGate);

            // Attempt overlapping task 2 immediately
            await expect(executeGuarded(2, Promise.resolve())).rejects.toThrow(
                /ConcurrencyLimitExceeded: Maximum concurrent executions \(1\) reached/i
            );

            // Release task 1 and wait for it to complete
            releaseFirst();
            const result1 = await task1Promise;
            expect(result1).toBe('done_1');
            expect(peakConcurrent).toBe(1);
            expect(guard.isBusy()).toBe(false);

            // Subsequent task 3 can now proceed
            const result3 = await executeGuarded(3, Promise.resolve());
            expect(result3).toBe('done_3');
        });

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

        it('serializes async tasks in strict FIFO order using createAsyncQueue', async () => {
            const queue = createAsyncQueue(1);
            const executionOrder: number[] = [];

            const makeDeferred = () => {
                let resolve!: () => void;
                const promise = new Promise<void>((r) => {
                    resolve = r;
                });
                return { promise, resolve };
            };

            const gates = new Map<number, ReturnType<typeof makeDeferred>>();
            const enqueueTask = (id: number) => {
                const gate = makeDeferred();
                gates.set(id, gate);
                return queue.enqueue(async () => {
                    await gate.promise;
                    executionOrder.push(id);
                    return id;
                });
            };

            const p1 = enqueueTask(1);
            const p2 = enqueueTask(2);
            const p3 = enqueueTask(3);

            // Release the gates in reverse order: the queue still runs 1, 2, 3
            gates.get(3)!.resolve();
            gates.get(2)!.resolve();
            gates.get(1)!.resolve();

            await Promise.all([p1, p2, p3]);

            // Strict FIFO order preserved despite out-of-order releases
            expect(executionOrder).toEqual([1, 2, 3]);
            expect(queue.isIdle()).toBe(true);
        });
    });


});

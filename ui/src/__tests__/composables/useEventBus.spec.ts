import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { useEventBus, resetLocalListeners, TauriEvents } from '@/composables/useEventBus';
import { resetMocks, emitMockEvent } from '../setup';
import * as tauriEventModule from '@tauri-apps/api/event';

describe('useEventBus Composable (TASK-14)', () => {
    let eventBus: ReturnType<typeof useEventBus>;

    beforeEach(() => {
        resetMocks();
        resetLocalListeners();
        // Reset window.__TAURI__ to default (undefined)
        delete (window as any).__TAURI__;
        eventBus = useEventBus();
    });

    afterEach(() => {
        eventBus.offAll();
        resetLocalListeners();
        delete (window as any).__TAURI__;
    });

    describe('Single Invocation & Duplication Prevention', () => {

        it('falls back to local dispatch if tauriEmit throws in Tauri environment', async () => {
            (window as any).__TAURI__ = {};
            const handler = vi.fn();
            await eventBus.on('test:fallback', handler);

            // Force tauriEmit mock to reject once
            const tauriEmitSpy = vi.spyOn(tauriEventModule, 'emit').mockRejectedValueOnce(new Error('IPC disconnected'));

            await eventBus.emit('test:fallback', { retry: true });

            expect(handler).toHaveBeenCalledTimes(1);
            expect(handler).toHaveBeenCalledWith({ retry: true });

            tauriEmitSpy.mockRestore();
        });
    });

    describe('Unregistration (unlisten / off / offAll)', () => {
        it('unregisters listener via unlisten without leaving active handlers', async () => {
            const handler = vi.fn();
            const unlisten = await eventBus.on('test:unlisten', handler);

            expect(eventBus.listenerCount()).toBeGreaterThan(0);
            expect(eventBus.isListening.value).toBe(true);

            unlisten();

            expect(eventBus.listenerCount()).toBe(0);
            expect(eventBus.isListening.value).toBe(false);

            await eventBus.emit('test:unlisten', { afterUnlisten: true });
            expect(handler).not.toHaveBeenCalled();
        });
    });

    describe('50ms Deduplication Window', () => {
        it.each([
            {
                name: 'mismo payload x3 dentro de la ventana: solo 1',
                event: 'test:dedupe_window_table',
                payloads: [{ id: 100 }, { id: 100 }, { id: 100 }],
                expected: [{ id: 100 }],
            },
            {
                name: 'payloads distintos: 2',
                event: 'test:distinct_payloads_table',
                payloads: [{ step: 1 }, { step: 2 }],
                expected: [{ step: 1 }, { step: 2 }],
            },
        ])('allows immediate consecutive events if payloads are distinct ($name)', async ({ event, payloads, expected }) => {
            const handler = vi.fn();
            await eventBus.on(event, handler);

            for (const payload of payloads) {
                await eventBus.emit(event, payload);
            }

            expect(handler).toHaveBeenCalledTimes(expected.length);
            expected.forEach((payload, index) => {
                expect(handler).toHaveBeenNthCalledWith(index + 1, payload);
            });
        });

        it('avoids JSON.stringify for distinct concurrent ticks differing by queue_id or item_id within 50ms', async () => {
            const handler1 = vi.fn();
            const handler2 = vi.fn();
            await eventBus.on(TauriEvents.DOWNLOAD_PROGRESS, handler1);
            await eventBus.on(TauriEvents.DOWNLOAD_PROGRESS, handler2);

            const stringifySpy = vi.spyOn(JSON, 'stringify');

            emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: 1,
                status: 'downloading',
                progress_percent: 20,
            });
            emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, {
                queue_id: 2,
                status: 'downloading',
                progress_percent: 20,
            });
            emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, {
                item_id: 'track-a',
                status: 'downloading',
                progress_percent: 30,
            });
            emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, {
                item_id: 'track-b',
                status: 'downloading',
                progress_percent: 30,
            });

            expect(stringifySpy).not.toHaveBeenCalled();
            expect(handler1).toHaveBeenCalledTimes(4);
            expect(handler2).toHaveBeenCalledTimes(4);

            stringifySpy.mockRestore();
        });
    });

    describe('Multiplexed Tauri Listener Bridge', () => {
        it('invokes Tauri listen() once for multiple DOWNLOAD_PROGRESS handlers and removes bridge only after all unsubscribe', async () => {
            // Wrap setup.ts listen() mock to observe shared bridge teardown
            const rawListen = vi.mocked(tauriEventModule.listen);
            const originalImpl = rawListen.getMockImplementation();
            const bridgeUnlistenCalls: Array<ReturnType<typeof vi.fn>> = [];
            rawListen.mockImplementation((eventName, handler) => {
                const promise = originalImpl ? originalImpl(eventName, handler) : Promise.resolve(() => {});
                return promise.then((realUnlisten) => {
                    const spy = vi.fn(() => realUnlisten());
                    bridgeUnlistenCalls.push(spy);
                    return spy;
                });
            });
            rawListen.mockClear();

            const busA = useEventBus();
            const busB = useEventBus();
            const handler1 = vi.fn();
            const handler2 = vi.fn();
            const handler3 = vi.fn();

            const [u1, u2, u3] = await Promise.all([
                busA.on(TauriEvents.DOWNLOAD_PROGRESS, handler1),
                busA.on(TauriEvents.DOWNLOAD_PROGRESS, handler2),
                busB.on(TauriEvents.DOWNLOAD_PROGRESS, handler3),
            ]);

            expect(rawListen).toHaveBeenCalledTimes(1);
            expect(rawListen).toHaveBeenCalledWith(TauriEvents.DOWNLOAD_PROGRESS, expect.any(Function));
            expect(bridgeUnlistenCalls).toHaveLength(1);

            emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, { queue_id: 42, status: 'downloading', progress_percent: 50 });
            expect(handler1).toHaveBeenCalledTimes(1);
            expect(handler2).toHaveBeenCalledTimes(1);
            expect(handler3).toHaveBeenCalledTimes(1);

            // Unsubscribe first two handlers: bridge must stay active for handler3
            u1();
            u2();
            expect(bridgeUnlistenCalls[0]).not.toHaveBeenCalled();

            emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, { queue_id: 43, status: 'downloading', progress_percent: 75 });
            expect(handler1).toHaveBeenCalledTimes(1);
            expect(handler2).toHaveBeenCalledTimes(1);
            expect(handler3).toHaveBeenCalledTimes(2);

            // Unsubscribe last handler: bridge must be torn down now
            u3();
            expect(bridgeUnlistenCalls[0]).toHaveBeenCalledTimes(1);

            // Restore original mock implementation
            if (originalImpl) {
                rawListen.mockImplementation(originalImpl);
            }
        });
    });
});

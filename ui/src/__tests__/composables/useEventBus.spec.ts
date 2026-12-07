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
    });
});

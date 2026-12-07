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
        it('discards duplicate identical events emitted within 50ms', async () => {
            const handler = vi.fn();
            await eventBus.on('test:dedupe_window', handler);

            // Immediate identical emits
            await eventBus.emit('test:dedupe_window', { id: 100 });
            await eventBus.emit('test:dedupe_window', { id: 100 });
            await eventBus.emit('test:dedupe_window', { id: 100 });

            // Only the first one should have been handled
            expect(handler).toHaveBeenCalledTimes(1);
            expect(handler).toHaveBeenCalledWith({ id: 100 });
        });

        it('allows immediate consecutive events if payloads are distinct', async () => {
            const handler = vi.fn();
            await eventBus.on('test:distinct_payloads', handler);

            await eventBus.emit('test:distinct_payloads', { step: 1 });
            await eventBus.emit('test:distinct_payloads', { step: 2 });

            expect(handler).toHaveBeenCalledTimes(2);
            expect(handler).toHaveBeenNthCalledWith(1, { step: 1 });
            expect(handler).toHaveBeenNthCalledWith(2, { step: 2 });
        });

        it('does not serialize payloads that arrive outside the window', async () => {
            const handler = vi.fn();
            await eventBus.on('test:spaced', handler);
            const now = vi.spyOn(Date, 'now');
            const stringify = vi.spyOn(JSON, 'stringify');
            try {
                for (let i = 0; i < 5; i++) {
                    now.mockReturnValue(10_000 + i * 250);
                    await eventBus.emit('test:spaced', { queue_id: 1, percent: i * 10 });
                }
                expect(handler).toHaveBeenCalledTimes(5);
                expect(stringify).not.toHaveBeenCalled();
            } finally {
                stringify.mockRestore();
                now.mockRestore();
            }
        });
    });
});

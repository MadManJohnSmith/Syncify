import { listen, emit as tauriEmit, type UnlistenFn, type Event } from '@tauri-apps/api/event';
import { ref, onUnmounted, getCurrentInstance } from 'vue';
import { isTauri } from '@/api/tauri';

type LocalHandler = (payload: any) => void | Promise<void>;

interface HandlerEntry {
    fn: LocalHandler;
}

interface EventChannel {
    handlers: Set<HandlerEntry>;
    tauriUnlisten: UnlistenFn | null;
    tauriListenPromise: Promise<UnlistenFn | null> | null;
    lastPayload: unknown;
    lastPayloadKey: string | null;
    lastInvocationTime: number;
}

const eventChannels = new Map<string, EventChannel>();

const DEDUPE_WINDOW_MS = 50;

function serializePayload(payload: unknown): string {
    if (payload === undefined) {
        return '__undefined__';
    }
    try {
        return JSON.stringify(payload);
    } catch {
        return String(payload);
    }
}

/**
 * Fast-path discriminator to avoid JSON.stringify on distinct concurrent
 * payloads (e.g., interleaved download ticks differing by queue_id or item_id).
 */
function arePayloadsDefinitelyDistinct(prev: unknown, next: unknown): boolean {
    if (prev === next) {
        return false;
    }
    if (typeof prev !== typeof next) {
        return true;
    }
    if (prev === null || next === null) {
        return true;
    }
    if (typeof prev !== 'object') {
        return true;
    }
    if (Array.isArray(prev) || Array.isArray(next)) {
        return Array.isArray(prev) !== Array.isArray(next);
    }
    const prevObj = prev as Record<string, unknown>;
    const nextObj = next as Record<string, unknown>;

    if (('queue_id' in prevObj || 'queue_id' in nextObj) && prevObj.queue_id !== nextObj.queue_id) {
        return true;
    }
    if (('item_id' in prevObj || 'item_id' in nextObj) && prevObj.item_id !== nextObj.item_id) {
        return true;
    }
    if ('status' in prevObj && 'status' in nextObj && prevObj.status !== nextObj.status) {
        return true;
    }
    if ('progress_percent' in prevObj && 'progress_percent' in nextObj && prevObj.progress_percent !== nextObj.progress_percent) {
        return true;
    }
    if ('bytes_downloaded' in prevObj && 'bytes_downloaded' in nextObj && prevObj.bytes_downloaded !== nextObj.bytes_downloaded) {
        return true;
    }
    return false;
}

function getOrCreateChannel(event: string): EventChannel {
    let channel = eventChannels.get(event);
    if (!channel) {
        channel = {
            handlers: new Set(),
            tauriUnlisten: null,
            tauriListenPromise: null,
            lastPayload: undefined,
            lastPayloadKey: null,
            lastInvocationTime: Number.NEGATIVE_INFINITY,
        };
        eventChannels.set(event, channel);
    }
    return channel;
}

function cleanupChannelIfEmpty(event: string, channel: EventChannel): void {
    if (channel.handlers.size > 0) {
        return;
    }
    if (eventChannels.get(event) === channel) {
        eventChannels.delete(event);
    }
    if (channel.tauriUnlisten) {
        const unlisten = channel.tauriUnlisten;
        channel.tauriUnlisten = null;
        unlisten();
    }
}

async function dispatchToChannel(event: string, payload: unknown): Promise<void> {
    const channel = eventChannels.get(event);
    if (!channel || channel.handlers.size === 0) {
        return;
    }

    const now = Date.now();
    if (now - channel.lastInvocationTime < DEDUPE_WINDOW_MS) {
        if (arePayloadsDefinitelyDistinct(channel.lastPayload, payload)) {
            channel.lastPayloadKey = null;
        } else {
            const previousKey = channel.lastPayloadKey ?? serializePayload(channel.lastPayload);
            const payloadKey = serializePayload(payload);
            if (payloadKey === previousKey) {
                channel.lastPayloadKey = previousKey;
                return;
            }
            channel.lastPayloadKey = payloadKey;
        }
    } else {
        channel.lastPayloadKey = null;
    }
    channel.lastPayload = payload;
    channel.lastInvocationTime = now;

    let pendingPromises: Array<Promise<unknown>> | null = null;
    for (const entry of Array.from(channel.handlers)) {
        try {
            const result = entry.fn(payload);
            if (result && typeof (result as Promise<unknown>).then === 'function') {
                if (!pendingPromises) pendingPromises = [];
                pendingPromises.push(
                    Promise.resolve(result).catch((e) => {
                        console.error(`Error in local handler for event ${event}:`, e);
                    })
                );
            }
        } catch (e) {
            console.error(`Error in local handler for event ${event}:`, e);
        }
    }
    if (pendingPromises) {
        await Promise.all(pendingPromises);
    }
}

function ensureTauriBridge(event: string, channel: EventChannel): Promise<UnlistenFn | null> {
    if (channel.tauriUnlisten) {
        return Promise.resolve(channel.tauriUnlisten);
    }
    if (channel.tauriListenPromise) {
        return channel.tauriListenPromise;
    }

    const promise = listen<unknown>(event, (e: Event<unknown>) => {
        void dispatchToChannel(event, e.payload);
    }).then((unlistenFn) => {
        // If all handlers unsubscribed while listen() was resolving, tear down immediately.
        if (eventChannels.get(event) !== channel || channel.handlers.size === 0) {
            unlistenFn();
            return null;
        }
        channel.tauriUnlisten = unlistenFn;
        channel.tauriListenPromise = null;
        return unlistenFn;
    }).catch(() => {
        // In non-tauri or unit-test environments, fallback to local bus
        channel.tauriListenPromise = null;
        return null;
    });

    channel.tauriListenPromise = promise;
    return promise;
}

/**
 * Composable for managing Tauri & internal event listeners
 * Automatically cleans up listeners on component unmount
 */
export function useEventBus() {
    const registeredHandlers: Array<{ event: string; entry: HandlerEntry; unlisten: UnlistenFn }> = [];
    const isListening = ref(false);

    /**
     * Subscribe to a Tauri or local event
     */
    async function on<T>(
        event: string,
        handler: (payload: T) => void | Promise<void>
    ): Promise<UnlistenFn> {
        const channel = getOrCreateChannel(event);
        const entry: HandlerEntry = { fn: handler as LocalHandler };
        channel.handlers.add(entry);

        let active = true;
        const unlisten: UnlistenFn = () => {
            if (!active) return;
            active = false;

            channel.handlers.delete(entry);
            cleanupChannelIfEmpty(event, channel);

            const regIndex = registeredHandlers.findIndex(
                item => item.event === event && item.entry === entry
            );
            if (regIndex > -1) {
                registeredHandlers.splice(regIndex, 1);
            }
            if (registeredHandlers.length === 0) {
                isListening.value = false;
            }
        };

        registeredHandlers.push({ event, entry, unlisten });
        isListening.value = true;

        await ensureTauriBridge(event, channel);

        return unlisten;
    }

    /**
     * Emit an event locally and across Tauri
     */
    async function emit<T>(event: string, payload?: T): Promise<void> {
        if (isTauri()) {
            try {
                await tauriEmit(event, payload);
                return;
            } catch (err) {
                console.warn(`[useEventBus] tauriEmit failed for event "${event}", falling back to local dispatch:`, err);
            }
        }

        // Dispatch to local subscribers (in non-Tauri / test mode, or if tauriEmit failed)
        await dispatchToChannel(event, payload);
    }

    /**
     * Unsubscribe from a specific listener
     */
    function off(unlisten: UnlistenFn): void {
        unlisten();
        if (registeredHandlers.length === 0) {
            isListening.value = false;
        }
    }

    /**
     * Unsubscribe from all listeners
     */
    function offAll(): void {
        const toRemove = registeredHandlers.slice();
        for (const item of toRemove) {
            item.unlisten();
        }
        registeredHandlers.length = 0;
        isListening.value = false;
    }

    // Auto-cleanup on component unmount if within active component
    try {
        if (getCurrentInstance()) {
            onUnmounted(() => {
                offAll();
            });
        }
    } catch {
        // Ignored when called outside component context
    }

    return {
        on,
        emit,
        off,
        offAll,
        isListening,
        listenerCount: () => registeredHandlers.length,
    };
}

/**
 * Utility to reset local listeners map (for testing/cleanup)
 */
export function resetLocalListeners(): void {
    for (const channel of eventChannels.values()) {
        if (channel.tauriUnlisten) {
            channel.tauriUnlisten();
            channel.tauriUnlisten = null;
        }
        channel.handlers.clear();
    }
    eventChannels.clear();
}

export { TauriEvents, type TauriEventName } from '@/api/tauri';


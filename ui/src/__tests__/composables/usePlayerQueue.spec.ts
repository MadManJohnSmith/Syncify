/**
 * FE-9 regression — usePlayer up-next playback queue (native engine).
 *
 * The Library context menu "Play Next" inserts a track into an up-next
 * queue; queueing with an idle player starts the track right away so the
 * action always has an audible effect. Since #132 (P01) the BACKEND advances
 * on the natural end of a track and notifies through `player:advanced`: the
 * UI does not advance on `ended` anymore, it syncs its projection from the
 * backend event.
 *
 * The engine transport (`api/player`) is mocked; `player:ended` and
 * `player:advanced` are delivered through the captured subscriptions, like
 * the Rust ticker.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { watch } from 'vue'
import { flushPromises } from '@vue/test-utils'

vi.mock('../../api/tauri', () => ({
    invokeCommand: vi.fn(),
}));

vi.mock('../../api/player', async (importOriginal) =>
    (await import('../mocks/playerApi')).stubPlayerApi(await importOriginal()));

import { invokeCommand } from '../../api/tauri'
import * as playerApi from '../../api/player'
import type { PlayerTick } from '../../api/player'
import { usePlayer } from '../../composables/usePlayer'

const mockInvoke = vi.mocked(invokeCommand);
const engine = vi.mocked(playerApi);

// The load sequence the fake engine reports; `ended()` uses the current one.
let seq = 0;
let tickCb: ((tick: PlayerTick) => void) | null = null;
let endedCb: ((seq: number) => void) | null = null;
let advancedCb: ((advanced: import('../../api/player').PlayerAdvanced) => void) | null = null;
let queueEntryCb: ((entry: import('../../api/types').PlaybackQueueEntryDto) => void) | null = null;

function configureEngineMocks(): void {
    seq = 0;
    engine.playerLoadTrack.mockReset().mockImplementation(() =>
        Promise.resolve({ seq: ++seq, durationSec: 200, stream: null }));
    engine.playerLoadQueueEntry.mockReset().mockImplementation(() =>
        Promise.resolve({ seq: ++seq, durationSec: 200, stream: null }));
    engine.playerPause.mockReset().mockResolvedValue(undefined);
    engine.playerResume.mockReset().mockResolvedValue(undefined);
    engine.playerStop.mockReset().mockResolvedValue(undefined);
    engine.playerSeek.mockReset().mockResolvedValue(undefined);
    engine.playerSetVolume.mockReset().mockResolvedValue(undefined);
    engine.playerSetRate.mockReset().mockResolvedValue(undefined);
    engine.onPlayerTick.mockReset().mockImplementation((cb) => {
        tickCb = cb;
        return Promise.resolve(() => {});
    });
    engine.onPlayerStreamState.mockReset().mockResolvedValue(() => {});
    engine.onPlayerEnded.mockReset().mockImplementation((cb) => {
        endedCb = cb;
        return Promise.resolve(() => {});
    });
    engine.onPlayerAdvanced.mockReset().mockImplementation((cb) => {
        advancedCb = cb;
        return Promise.resolve(() => {});
    });
    engine.onPlayerQueueEntryChanged.mockReset().mockImplementation((cb) => {
        queueEntryCb = cb;
        return Promise.resolve(() => {});
    });
}

function ended(): void {
    endedCb?.(seq);
}

function advanced(trackId: number, entryId: string): void {
    advancedCb?.({ seq: ++seq, trackId, entryId });
}

describe('usePlayer playback queue (FE-9)', () => {
    beforeEach(() => {
        mockInvoke.mockReset();
        configureEngineMocks();
        usePlayer().stop();
        mockInvoke.mockClear();
    });

    it('does NOT advance on ended (P01): the backend advances and notifies with player:advanced', async () => {
        mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'playback_queue_enqueue') {
                return Promise.resolve([`be-${(args?.trackIds as number[])[0]}`]);
            }
            if (cmd === 'get_track_metadata') {
                const trackId = (args?.trackId as number) ?? 0;
                return Promise.resolve({
                    track_id: trackId,
                    title: `Song ${trackId}`,
                    artist_name: 'Artist',
                    album_name: null,
                    cover_art_url: null,
                    sources: [],
                });
            }
            return Promise.resolve(undefined);
        });
        const player = usePlayer();
        await player.play({ id: 1, title: 'One', artist: 'X' });
        await player.playNext({ id: 2, title: 'Two', artist: 'X' });
        expect(player.upNext.value).toHaveLength(1);

        ended();
        await flushPromises();

        // The UI stays where it was: no new load, still on track 1.
        expect(engine.playerLoadTrack).toHaveBeenCalledTimes(1);
        expect(player.current.value?.id).toBe(1);

        // The backend decides the next track, loads it in the engine and
        // notifies; the UI syncs its projection from the event.
        advanced(2, 'be-2');
        await flushPromises();

        expect(player.current.value?.id).toBe(2);
        expect(player.isPlaying.value).toBe(true);
        expect(player.queue.value).toHaveLength(0);
        expect(player.history.value[player.history.value.length - 1]?.trackId).toBe(1);
    });

    it('proyecta player:advanced de proveedor sin pedir metadatos de biblioteca', async () => {
        const player = usePlayer();
        await player.play({ id: 1, title: 'One', artist: 'X' });
        mockInvoke.mockClear();
        engine.playerLoadTrack.mockClear();
        engine.playerLoadQueueEntry.mockClear();

        advancedCb?.({
            seq: ++seq,
            trackId: 0,
            entryId: 'provider-1',
            serviceId: 2,
            serviceTrackId: 'qobuz-9',
        });
        await flushPromises();

        expect(player.current.value?.id).toBe(0);
        expect(player.current.value?.title).toBe('Catalog track');
        expect(player.history.value.map(entry => entry.entryId)).toHaveLength(1);
        expect(mockInvoke.mock.calls.some(([cmd]) => cmd === 'get_track_metadata')).toBe(false);

        mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'get_track_metadata') {
                return Promise.resolve({
                    track_id: args?.trackId,
                    title: 'Promoted song',
                    artist_name: 'Artist',
                    album_name: null,
                    cover_art_url: null,
                    sources: [],
                });
            }
            return Promise.resolve(undefined);
        });
        queueEntryCb?.({
            entry_id: 'provider-1',
            track_id: 42,
            service_id: null,
            service_track_id: null,
            kind: 'current',
            position: 0,
            promotion_error: null,
        });
        await flushPromises();

        expect(player.current.value?.id).toBe(42);
        expect(player.current.value?.title).toBe('Promoted song');
        expect(engine.playerLoadTrack).not.toHaveBeenCalled();
        expect(engine.playerLoadQueueEntry).not.toHaveBeenCalled();
    });
});

describe('usePlayer.enqueueMany (batch enqueue)', () => {
    const mkTrack = (id: number) => ({ id, title: `Track ${id}`, artist: 'Artist' });

    beforeEach(() => {
        mockInvoke.mockReset();
        configureEngineMocks();
        const player = usePlayer();
        player.setAutoplay(false);
        player.stop();
        player.clearQueue();
        if (player.shuffle.value) player.toggleShuffle();
        mockInvoke.mockClear();
    });

    it('batches N tracks while playing into one IPC call and one reactive queue update', async () => {
        mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'playback_queue_enqueue') {
                const trackIds = args?.trackIds as number[];
                return Promise.resolve(trackIds.map(id => `be-${id}`));
            }
            return Promise.resolve(undefined);
        });
        const player = usePlayer();
        await player.play(mkTrack(1));
        mockInvoke.mockClear();

        const queueUpdates = vi.fn();
        const stopWatch = watch(player.queue, queueUpdates, { flush: 'sync' });

        const batch = [mkTrack(2), mkTrack(3), mkTrack(4), mkTrack(5)];
        const outcome = await player.enqueueMany(batch);
        stopWatch();

        expect(outcome).toBe('queued');
        const enqueueCalls = mockInvoke.mock.calls.filter(([cmd]) => cmd === 'playback_queue_enqueue');
        expect(enqueueCalls).toHaveLength(1);
        expect(enqueueCalls[0][1]).toEqual({ trackIds: [2, 3, 4, 5], atFront: false });
        expect(player.queue.value.map(e => e.entryId)).toEqual(['be-2', 'be-3', 'be-4', 'be-5']);
        expect(player.queue.value.map(e => e.trackId)).toEqual([2, 3, 4, 5]);
        expect(queueUpdates).toHaveBeenCalledTimes(1);

        // Verify baseOrder recorded all batch entry IDs in order (shuffle on -> off restores order).
        player.toggleShuffle();
        player.toggleShuffle();
        expect(player.queue.value.map(e => e.entryId)).toEqual(['be-2', 'be-3', 'be-4', 'be-5']);
    });

    it('starts tracks[0] and batch-enqueues tracks.slice(1) when idle', async () => {
        mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'playback_queue_enqueue') {
                const trackIds = args?.trackIds as number[];
                return Promise.resolve(trackIds.map(id => `be-${id}`));
            }
            return Promise.resolve(undefined);
        });
        const player = usePlayer();

        const outcome = await player.enqueueMany([mkTrack(10), mkTrack(11), mkTrack(12)]);

        expect(outcome).toBe('started');
        expect(engine.playerLoadTrack).toHaveBeenCalledTimes(1);
        expect(player.current.value?.id).toBe(10);
        const enqueueCalls = mockInvoke.mock.calls.filter(([cmd]) => cmd === 'playback_queue_enqueue');
        expect(enqueueCalls).toHaveLength(1);
        expect(enqueueCalls[0][1]).toEqual({ trackIds: [11, 12], atFront: false });
        expect(player.queue.value.map(e => e.entryId)).toEqual(['be-11', 'be-12']);
    });

    it('starts the only track without calling playback_queue_enqueue when idle with 1 track', async () => {
        const player = usePlayer();

        const outcome = await player.enqueueMany([mkTrack(20)]);

        expect(outcome).toBe('started');
        expect(engine.playerLoadTrack).toHaveBeenCalledTimes(1);
        expect(player.current.value?.id).toBe(20);
        const enqueueCalls = mockInvoke.mock.calls.filter(([cmd]) => cmd === 'playback_queue_enqueue');
        expect(enqueueCalls).toHaveLength(0);
        expect(player.queue.value).toHaveLength(0);
    });

    it('aborts without enqueueing remaining tracks if playTrack fails in idle mode', async () => {
        engine.playerLoadTrack.mockRejectedValueOnce(new Error('decode error'));
        const player = usePlayer();

        await expect(player.enqueueMany([mkTrack(30), mkTrack(31), mkTrack(32)])).rejects.toThrow('decode error');

        const enqueueCalls = mockInvoke.mock.calls.filter(([cmd]) => cmd === 'playback_queue_enqueue');
        expect(enqueueCalls).toHaveLength(0);
        expect(player.queue.value).toHaveLength(0);
    });

    it('is a no-op with no IPC call when given an empty track list', async () => {
        const player = usePlayer();
        await player.play(mkTrack(1));
        mockInvoke.mockClear();

        const outcome = await player.enqueueMany([]);

        expect(outcome).toBe('queued');
        expect(mockInvoke).not.toHaveBeenCalled();
        expect(player.queue.value).toHaveLength(0);
    });

    it('falls back to local UUIDs and warns when playback_queue_enqueue rejects', async () => {
        const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {});
        const player = usePlayer();
        await player.play(mkTrack(1));
        mockInvoke.mockReset();
        mockInvoke.mockImplementation((cmd: string) => {
            if (cmd === 'playback_queue_enqueue') return Promise.reject(new Error('db locked'));
            return Promise.resolve(undefined);
        });

        const outcome = await player.enqueueMany([mkTrack(40), mkTrack(41)]);

        expect(outcome).toBe('queued');
        expect(player.queue.value.map(e => e.trackId)).toEqual([40, 41]);
        expect(player.queue.value[0].entryId).toBeTruthy();
        expect(player.queue.value[1].entryId).toBeTruthy();
        expect(player.queue.value[0].entryId).not.toBe(player.queue.value[1].entryId);
        expect(warnSpy).toHaveBeenCalledWith(expect.stringContaining('[player] enqueue not persisted:'));
        warnSpy.mockRestore();
    });

    it('falls back to local UUIDs for missing entries and warns when backend returns fewer IDs', async () => {
        const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {});
        const player = usePlayer();
        await player.play(mkTrack(1));
        mockInvoke.mockReset();
        mockInvoke.mockImplementation((cmd: string) => {
            if (cmd === 'playback_queue_enqueue') return Promise.resolve(['be-50']);
            return Promise.resolve(undefined);
        });

        const outcome = await player.enqueueMany([mkTrack(50), mkTrack(51), mkTrack(52)]);

        expect(outcome).toBe('queued');
        expect(player.queue.value.map(e => e.trackId)).toEqual([50, 51, 52]);
        expect(player.queue.value[0].entryId).toBe('be-50');
        expect(player.queue.value[1].entryId).toBeTruthy();
        expect(player.queue.value[2].entryId).toBeTruthy();
        expect(player.queue.value[1].entryId).not.toBe(player.queue.value[2].entryId);
        expect(warnSpy).toHaveBeenCalledWith(expect.stringContaining('enqueue returned 1 ids for 3 tracks'));
        warnSpy.mockRestore();
    });

    it('drops autoplay entries once and updates queue in a single batch watcher flush', async () => {
        mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'get_similar_tracks') {
                return Promise.resolve([
                    { track_id: 101, title: 'Auto 1', artist_name: 'A' },
                    { track_id: 102, title: 'Auto 2', artist_name: 'A' },
                ]);
            }
            if (cmd === 'playback_queue_enqueue') {
                const trackIds = args?.trackIds as number[];
                return Promise.resolve(trackIds.map(id => `be-${id}`));
            }
            return Promise.resolve(undefined);
        });

        const player = usePlayer();
        player.setAutoplay(true);
        await player.play(mkTrack(1));
        await flushPromises();
        expect(player.queue.value.map(e => e.trackId)).toEqual([101, 102]);

        mockInvoke.mockClear();
        const queueFlush = vi.fn();
        const stopWatch = watch(player.queue, queueFlush);

        await player.enqueueMany([mkTrack(60), mkTrack(61), mkTrack(62)]);
        await flushPromises();
        stopWatch();

        expect(player.queue.value.map(e => e.trackId)).toEqual([60, 61, 62]);
        const enqueueCalls = mockInvoke.mock.calls.filter(([cmd]) => cmd === 'playback_queue_enqueue');
        expect(enqueueCalls).toHaveLength(1);
        expect(enqueueCalls[0][1]).toEqual({ trackIds: [60, 61, 62], atFront: false });
        const removeCalls = mockInvoke.mock.calls.filter(([cmd]) => cmd === 'playback_queue_remove');
        expect(removeCalls).toHaveLength(2);
        expect(queueFlush).toHaveBeenCalledTimes(1);
    });

    it('serializes shuffle reorder ahead of feeder enqueue to prevent QueueReorderMismatch', async () => {
        const player = usePlayer();
        player.toggleShuffle();
        await flushPromises();

        const callOrder: string[] = [];
        let releaseReorder!: () => void;
        const reorderGate = new Promise<void>(resolve => {
            releaseReorder = resolve;
        });

        mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'playback_queue_enqueue') {
                const trackIds = args?.trackIds as number[];
                callOrder.push(`enqueue:${[...trackIds].sort((a, b) => a - b).join(',')}`);
                return Promise.resolve(trackIds.map(id => `be-${id}`));
            }
            if (cmd === 'playback_queue_reorder') {
                callOrder.push('reorder-start');
                return reorderGate.then(() => {
                    callOrder.push('reorder-end');
                });
            }
            return Promise.resolve(undefined);
        });

        let feederCalls = 0;
        const loadMore = vi.fn(async () => {
            feederCalls += 1;
            return feederCalls === 1 ? [mkTrack(4), mkTrack(5)] : [];
        });

        await player.replaceQueueAndPlay([mkTrack(1), mkTrack(2), mkTrack(3)], { loadMore });
        await flushPromises();

        // Feeder must not invoke playback_queue_enqueue before reorder-shuffle finishes.
        expect(callOrder).toEqual(['enqueue:2,3', 'reorder-start']);

        releaseReorder();
        await flushPromises();

        expect(callOrder).toEqual(['enqueue:2,3', 'reorder-start', 'reorder-end', 'enqueue:4,5']);
    });
});

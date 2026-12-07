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
import { flushPromises } from '@vue/test-utils'

vi.mock('../../api/tauri', () => ({
    invokeCommand: vi.fn(),
}));

vi.mock('../../api/player', async (importOriginal) =>
    (await import('../mocks/playerApi')).stubPlayerApi(await importOriginal()));

import { invokeCommand } from '../../api/tauri'
import * as playerApi from '../../api/player'
import { usePlayer } from '../../composables/usePlayer'

const mockInvoke = vi.mocked(invokeCommand);
const engine = vi.mocked(playerApi);

// The load sequence the fake engine reports; the engine reports the current one.
let seq = 0;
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
    engine.onPlayerTick.mockReset().mockResolvedValue(() => {});
    engine.onPlayerStreamState.mockReset().mockResolvedValue(() => {});
    engine.onPlayerEnded.mockReset().mockResolvedValue(() => {});
    engine.onPlayerAdvanced.mockReset().mockImplementation((cb) => {
        advancedCb = cb;
        return Promise.resolve(() => {});
    });
    engine.onPlayerQueueEntryChanged.mockReset().mockImplementation((cb) => {
        queueEntryCb = cb;
        return Promise.resolve(() => {});
    });
}

describe('usePlayer playback queue (FE-9)', () => {
    beforeEach(() => {
        mockInvoke.mockReset();
        configureEngineMocks();
        usePlayer().stop();
        mockInvoke.mockClear();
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
        expect(player.current.value?.title).toBe('Provider item qobuz-9');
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

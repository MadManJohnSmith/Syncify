/**
 * S194 residual — usePlayer composable tests (native engine transport).
 *
 * The engine transport (`api/player`) is mocked at module level; the Tauri
 * command layer (`api/tauri`) is mocked too. jsdom plays no audio and there
 * is no HTMLAudioElement: the composable is driven exactly like the Rust
 * backend would (commands in, events out).
 */
import { describe, it, expect, vi, beforeEach } from 'vitest'

vi.mock('../../api/tauri', () => ({
    invokeCommand: vi.fn(),
}));

vi.mock('../../api/player', async (importOriginal) =>
    (await import('../mocks/playerApi')).stubPlayerApi(await importOriginal()));

import { invokeCommand } from '../../api/tauri'
import * as playerApi from '../../api/player'
import { usePlayer } from '../../composables/usePlayer'
import { useToast } from '../../composables/useToast'

const mockInvoke = vi.mocked(invokeCommand);
const engine = vi.mocked(playerApi);

/** Engine mocks with resolved defaults; `playerLoadTrack` assigns increasing seqs. */
function configureEngineMocks(): void {
    let seq = 0;
    engine.playerLoadTrack.mockReset().mockImplementation(() =>
        Promise.resolve({ seq: ++seq, durationSec: 180, stream: null }));
    engine.playerLoadQueueEntry.mockReset().mockImplementation(() =>
        Promise.resolve({ seq: ++seq, durationSec: 180, stream: null }));
    engine.playerPause.mockReset().mockResolvedValue(undefined);
    engine.playerResume.mockReset().mockResolvedValue(undefined);
    engine.playerStop.mockReset().mockResolvedValue(undefined);
    engine.playerSeek.mockReset().mockResolvedValue(undefined);
    engine.playerSetVolume.mockReset().mockResolvedValue(undefined);
    engine.playerSetRate.mockReset().mockResolvedValue(undefined);
    engine.onPlayerTick.mockReset().mockResolvedValue(() => {});
    engine.onPlayerStreamState.mockReset().mockResolvedValue(() => {});
    engine.onPlayerAdvanced.mockReset().mockResolvedValue(() => {});
    engine.onPlayerQueueEntryChanged.mockReset().mockResolvedValue(() => {});
    engine.onPlayerEnded.mockReset().mockResolvedValue(() => {});
}

describe('usePlayer', () => {
    beforeEach(() => {
        mockInvoke.mockReset();
        configureEngineMocks();
        // The composable is a module-level singleton: clear its state so
        // tests stay independent (stop() itself commands the engine).
        usePlayer().stop();
        engine.playerStop.mockClear();
    });

    it('exposes the honest stream quality and buffering state', async () => {
        engine.playerLoadTrack.mockResolvedValueOnce({
            seq: 3,
            durationSec: 210,
            stream: {
                serviceName: 'qobuz',
                serviceTrackId: '123',
                format: 'FLAC',
                codec: 'flac',
                container: 'FLAC',
                extension: 'flac',
                bitDepth: 24,
                sampleRate: 192000,
                qualityLabel: 'FLAC 24 bits / 192 kHz',
                qualityTier: 'hires',
                sourceName: 'Qobuz API oficial',
                matchMethod: 'direct',
            },
        });
        const player = usePlayer();

        await player.play({ id: 11, title: 'Hi-Res', artist: 'Artist' });

        expect(player.streamQuality.value).toEqual({
            serviceName: 'qobuz',
            qualityLabel: 'FLAC 24 bits / 192 kHz',
            qualityTier: 'hires',
            matchMethod: 'direct',
        });
        // The buffering flag is honest too: a finished load is not buffering.
        expect(player.isBuffering.value).toBe(false);
    });

    it('surfaces backend errors honestly when no source can be resolved', async () => {
        engine.playerLoadTrack.mockRejectedValueOnce(
            new Error('No se pudo resolver ninguna fuente reproducible: qobuz: cuenta Qobuz desconectada')
        );
        const player = usePlayer();

        await expect(
            player.play({ id: 9, title: 'X', artist: 'Y' })
        ).rejects.toThrow(/ninguna fuente reproducible/);

        expect(player.error.value).toContain('ninguna fuente reproducible');
        expect(player.current.value).toBeNull();
    });

    it('shows the engine failure sanitized by the backend (never a path)', async () => {
        engine.playerLoadTrack.mockRejectedValueOnce(new Error('audio output unavailable: device busy'));
        const player = usePlayer();

        await expect(
            player.play({ id: 8, title: 'Broken', artist: 'Artist' })
        ).rejects.toThrow(/audio output unavailable/);

        expect(player.error.value).toContain('audio output unavailable');
        expect(player.error.value).not.toContain('/private');
        expect(player.isPlaying.value).toBe(false);
        expect(player.current.value).toBeNull();
    });

    it('reports a failed automatic advance instead of staying in loading (#492)', async () => {
        const player = usePlayer();
        await player.play({ id: 11, title: 'First', artist: 'Artist' });
        const calls = engine.onPlayerAdvanceFailed.mock.calls;
        const onFailed = calls[calls.length - 1]?.[0] as
            | ((failure: { seq: number; error: string }) => void)
            | undefined;
        expect(onFailed).toBeTypeOf('function');

        onFailed!({ seq: Number.MAX_SAFE_INTEGER, error: 'tidal: stream unavailable' });

        expect(player.error.value).toContain('tidal: stream unavailable');
        expect(player.isPlaying.value).toBe(false);
        expect(player.isLoadingSource.value).toBe(false);
        // La UI no se queda en silencio: el toast dice que la cola se detuvo.
        const { toasts } = useToast();
        expect(
            toasts.value.some(
                toast =>
                    toast.title === 'Playback stopped' &&
                    toast.description?.includes('tidal: stream unavailable'),
            ),
        ).toBe(true);
    });
});

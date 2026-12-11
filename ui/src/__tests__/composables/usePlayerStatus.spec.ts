/**
 * #799 — máquina de estados del mini reproductor: cada evento del motor lleva
 * al estado visible correcto y el final de pista ya no deja «Buffering…».
 *
 * El transporte (`api/player`) está mockeado y los eventos (`player:tick`,
 * `stream-state`, `ended`, `queue-ended`, `advanced`, `advance-failed`) llegan
 * por las suscripciones capturadas, como desde el ticker de Rust.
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
import type { PlayerAdvanced, PlayerStreamState, PlayerTick } from '../../api/player'
import { usePlayer } from '../../composables/usePlayer'

const mockInvoke = vi.mocked(invokeCommand);
const engine = vi.mocked(playerApi);

const A = { id: 1, title: 'One', artist: 'X' };
const B = { id: 2, title: 'Two', artist: 'X' };

let seq = 0;
let tickCb: ((tick: PlayerTick) => void) | null = null;
let streamCb: ((state: PlayerStreamState) => void) | null = null;
let endedCb: ((seq: number) => void) | null = null;
let queueEndedCb: ((seq: number) => void) | null = null;
let advancedCb: ((advanced: PlayerAdvanced) => void) | null = null;
let advanceFailedCb: ((failure: { seq: number; error: string }) => void) | null = null;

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
    engine.onPlayerStreamState.mockReset().mockImplementation((cb) => {
        streamCb = cb;
        return Promise.resolve(() => {});
    });
    engine.onPlayerEnded.mockReset().mockImplementation((cb) => {
        endedCb = cb;
        return Promise.resolve(() => {});
    });
    engine.onPlayerQueueEnded.mockReset().mockImplementation((cb) => {
        queueEndedCb = cb;
        return Promise.resolve(() => {});
    });
    engine.onPlayerAdvanced.mockReset().mockImplementation((cb) => {
        advancedCb = cb;
        return Promise.resolve(() => {});
    });
    engine.onPlayerAdvanceFailed.mockReset().mockImplementation((cb) => {
        advanceFailedCb = cb;
        return Promise.resolve(() => {});
    });
    engine.onPlayerQueueEntryChanged.mockReset().mockResolvedValue(() => {});
}

function tick(state: 'playing' | 'paused' | 'stopped'): void {
    tickCb?.({ seq, state, positionSec: 10, durationSec: 200, crossfade: 'off' });
}

function stream(buffering: boolean, error: string | null = null): void {
    streamCb?.({
        seq,
        trackId: 1,
        buffering,
        downloadedBytes: 0,
        totalBytes: null,
        complete: false,
        pendingSeekSec: null,
        error,
        serviceName: 'qobuz',
        qualityLabel: 'FLAC',
        qualityTier: 'cd',
        matchMethod: 'direct',
    });
}

function metadataInvoke(): void {
    mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
        if (cmd === 'playback_queue_enqueue') {
            return Promise.resolve((args?.trackIds as number[]).map(id => `be-${id}`));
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
}

describe('usePlayer — estado visible del mini reproductor (#799)', () => {
    beforeEach(() => {
        mockInvoke.mockReset();
        configureEngineMocks();
        usePlayer().stop();
        metadataInvoke();
    });

    it('sin pista ni cola el estado es inactivo', () => {
        expect(usePlayer().playbackStatus.value).toBe('idle');
    });

    it('cargar → cargando; con la pista sonando → reproduciendo', async () => {
        let release!: (v: { seq: number; durationSec: number; stream: null }) => void;
        engine.playerLoadTrack.mockImplementationOnce(() =>
            new Promise(resolve => { release = resolve; }));
        const player = usePlayer();

        const pending = player.play(A);
        await flushPromises();
        expect(player.playbackStatus.value).toBe('loading');

        release({ seq: ++seq, durationSec: 200, stream: null });
        await pending;
        expect(player.playbackStatus.value).toBe('playing');
    });

    it('pausa por buffer del stream → buffering y vuelve a reproduciendo', async () => {
        const player = usePlayer();
        await player.play(A);

        stream(true);
        expect(player.playbackStatus.value).toBe('buffering');

        stream(false);
        expect(player.playbackStatus.value).toBe('playing');
    });

    it('pausar → en pausa', async () => {
        const player = usePlayer();
        await player.play(A);

        player.toggle();
        await flushPromises();

        expect(player.playbackStatus.value).toBe('paused');
    });

    it('el fin natural sin cola ya no deja «Buffering»: termina, aunque el buffer siguiera marcado', async () => {
        const player = usePlayer();
        await player.play(A);
        stream(true);
        expect(player.playbackStatus.value).toBe('buffering');

        endedCb?.(seq);

        expect(player.isBuffering.value).toBe(false);
        expect(player.playbackStatus.value).toBe('ended');
        // Un evento de buffer tardío de la pista terminada no revive el spinner.
        stream(true);
        expect(player.playbackStatus.value).toBe('ended');
        // Un tick `stopped` tardío tampoco cambia el estado.
        tick('stopped');
        expect(player.playbackStatus.value).toBe('ended');
    });

    it('fin de cola (player:queue-ended) → terminado, y reproducir reinicia la pista', async () => {
        const player = usePlayer();
        await player.play(A);
        await player.playNext(B);

        endedCb?.(seq);
        // Con pendientes, el backend está abriendo la siguiente: cargando.
        expect(player.playbackStatus.value).toBe('loading');

        queueEndedCb?.(seq);
        expect(player.playbackStatus.value).toBe('ended');

        engine.playerLoadTrack.mockClear();
        player.toggle();
        await flushPromises();
        expect(engine.playerLoadTrack).toHaveBeenCalledTimes(1);
        expect(player.playbackStatus.value).toBe('playing');
    });

    it('fin de pista con siguiente: cargando hasta player:advanced y luego reproduciendo', async () => {
        const player = usePlayer();
        await player.play(A);
        await player.playNext(B);

        endedCb?.(seq);
        expect(player.playbackStatus.value).toBe('loading');

        advancedCb?.({ seq: ++seq, trackId: 2, entryId: 'be-2' });
        await flushPromises();
        expect(player.playbackStatus.value).toBe('playing');
    });

    it('un queue-ended de una carga ya sustituida se ignora', async () => {
        const player = usePlayer();
        await player.play(A);

        await player.play(B);

        queueEndedCb?.(seq - 1);

        expect(player.playbackStatus.value).toBe('playing');
    });

    it('un fallo del motor → error con el motivo para el tooltip', async () => {
        engine.playerLoadTrack.mockRejectedValueOnce(new Error('audio output unavailable: device busy'));
        const player = usePlayer();

        await expect(player.play(A)).rejects.toThrow();

        expect(player.playbackStatus.value).toBe('error');
        expect(player.playbackStatusDetail.value).toContain('device busy');
    });

    it('sin fuente reproducible → fuente no disponible', async () => {
        const player = usePlayer();
        await player.play(A);
        await player.playNext(B);
        endedCb?.(seq);

        advanceFailedCb?.({
            seq,
            error: 'No se pudo resolver ninguna fuente reproducible: qobuz: sin cuenta conectada',
        });

        expect(player.playbackStatus.value).toBe('unavailable');
        expect(player.playbackStatusDetail.value).toContain('fuente reproducible');
    });

    it('un error de descarga del stream se muestra como error', async () => {
        const player = usePlayer();
        await player.play(A);

        stream(false, 'HTTP 500 al descargar el stream');

        expect(player.playbackStatus.value).toBe('error');
        expect(player.playbackStatusDetail.value).toContain('HTTP 500');
    });

    it('stop() devuelve el reproductor a inactivo desde cualquier estado', async () => {
        const player = usePlayer();
        await player.play(A);
        endedCb?.(seq);
        expect(player.playbackStatus.value).toBe('ended');

        player.stop();

        expect(player.playbackStatus.value).toBe('idle');
    });
});

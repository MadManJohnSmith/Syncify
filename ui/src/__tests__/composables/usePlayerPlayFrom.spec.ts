/**
 * #798 — «Reproducir desde aquí»: `playFrom` reproduce desde una pista y deja
 * el resto en cola, salta las pistas que fallan (con tope de fallos seguidos,
 * y un aviso discreto) y rellena la cola por ventanas desde la consulta.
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
import type { PlayerAdvanced } from '../../api/player'
import {
    MAX_CONSECUTIVE_PLAY_FAILURES,
    QUEUE_REFILL_THRESHOLD,
    usePlayer,
    type PlayerTrack,
} from '../../composables/usePlayer'
import { useToast } from '../../composables/useToast'

const mockInvoke = vi.mocked(invokeCommand);
const engine = vi.mocked(playerApi);

const NO_SOURCE = 'No se pudo resolver ninguna fuente reproducible: qobuz: sin cuenta conectada';

function track(id: number): PlayerTrack {
    return { id, title: `Song ${id}`, artist: 'X' };
}

function tracks(from: number, to: number): PlayerTrack[] {
    return Array.from({ length: to - from + 1 }, (_, i) => track(from + i));
}

let seq = 0;
let failing = new Set<number>();
let endedCb: ((seq: number) => void) | null = null;
let advancedCb: ((advanced: PlayerAdvanced) => void) | null = null;
let advanceFailedCb: ((failure: { seq: number; error: string }) => void) | null = null;

function configureEngineMocks(): void {
    seq = 0;
    failing = new Set();
    engine.playerLoadTrack.mockReset().mockImplementation((trackId: number) =>
        failing.has(trackId)
            ? Promise.reject(new Error(NO_SOURCE))
            : Promise.resolve({ seq: ++seq, durationSec: 200, stream: null }));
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
    engine.onPlayerEnded.mockReset().mockImplementation((cb) => {
        endedCb = cb;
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

function configureInvoke(): void {
    mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
        if (cmd === 'playback_queue_enqueue') {
            return Promise.resolve((args?.trackIds as number[]).map(id => `be-${id}`));
        }
        if (cmd === 'get_track_metadata') {
            const trackId = (args?.trackId as number) ?? 0;
            return Promise.resolve({
                track_id: trackId,
                title: `Song ${trackId}`,
                artist_name: 'X',
                album_name: null,
                cover_art_url: null,
                sources: [],
            });
        }
        return Promise.resolve(undefined);
    });
}

function toastTitles(): string[] {
    return useToast().toasts.value.map(t => t.title);
}

describe('usePlayer.playFrom (#798)', () => {
    beforeEach(() => {
        mockInvoke.mockReset();
        configureEngineMocks();
        usePlayer().stop();
        configureInvoke();
        for (const t of useToast().toasts.value) useToast().dismiss(t.id);
    });

    it('reproduce la primera pista y deja el resto en cola, en orden', async () => {
        const player = usePlayer();

        await player.playFrom(tracks(5, 8));

        expect(player.current.value?.id).toBe(5);
        expect(player.queue.value.map(e => e.trackId)).toEqual([6, 7, 8]);
        const enqueue = mockInvoke.mock.calls.find(([cmd]) => cmd === 'playback_queue_enqueue');
        expect(enqueue?.[1]).toMatchObject({ trackIds: [6, 7, 8], atFront: false });
    });

    it('una cola que se estaba guardando no pisa la reproducción que la relevó', async () => {
        let releaseSetCurrent: () => void = () => {};
        let first = true;
        mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'playback_queue_set_current' && first) {
                first = false;
                return new Promise(resolve => { releaseSetCurrent = () => resolve(undefined); });
            }
            if (cmd === 'playback_queue_enqueue') {
                return Promise.resolve((args?.trackIds as number[]).map(id => `be-${id}`));
            }
            return Promise.resolve(undefined);
        });
        const player = usePlayer();

        const stale = player.playFrom(tracks(5, 8));
        await flushPromises();
        await player.playFrom(tracks(20, 22));
        const sent = mockInvoke.mock.calls.length;
        releaseSetCurrent();
        await stale;
        await flushPromises();

        expect(player.current.value?.id).toBe(20);
        expect(player.queue.value.map(e => e.trackId)).toEqual([21, 22]);
        // La relevada no vacía ni rellena la cola guardada de la nueva.
        expect(mockInvoke.mock.calls.slice(sent)
            .map(([cmd]) => cmd as string)
            .filter(cmd => cmd.startsWith('playback_queue_') || cmd === 'playback_history_clear'))
            .toEqual([]);
    });

    it('las escrituras sin enviar de la cola anterior se descartan al reemplazarla', async () => {
        const player = usePlayer();
        await player.playFrom(tracks(5, 9));
        const [first, second] = player.queue.value.map(e => e.entryId);
        let release: () => void = () => {};
        mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'playback_queue_remove' && args?.entryId === first) {
                return new Promise(resolve => { release = () => resolve(undefined); });
            }
            if (cmd === 'playback_queue_enqueue') {
                return Promise.resolve((args?.trackIds as number[]).map(id => `be-${id}`));
            }
            return Promise.resolve(undefined);
        });
        player.removeEntry(first);
        player.removeEntry(second);
        await flushPromises();

        await player.playFrom(tracks(20, 22));
        release();
        await flushPromises();

        const removed = mockInvoke.mock.calls
            .filter(([cmd]) => cmd === 'playback_queue_remove')
            .map(([, args]) => (args as { entryId: string }).entryId);
        expect(removed).toEqual([first]);
    });

    it('si la primera pista falla, salta a la siguiente y avisa', async () => {
        failing.add(5);
        const player = usePlayer();

        await player.playFrom(tracks(5, 8));

        expect(player.current.value?.id).toBe(6);
        expect(player.queue.value.map(e => e.trackId)).toEqual([7, 8]);
        expect(player.error.value).toBeNull();
        expect(toastTitles()).toContain('Skipped "Song 5"');
    });

    it('una pista que falla a mitad de cola se salta con next() y la reproducción sigue', async () => {
        failing.add(6);
        failing.add(7);
        const player = usePlayer();
        await player.playFrom(tracks(5, 9));
        expect(player.current.value?.id).toBe(5);

        player.next();
        await flushPromises();

        expect(player.current.value?.id).toBe(8);
        expect(player.queue.value.map(e => e.trackId)).toEqual([9]);
        expect(player.error.value).toBeNull();
        expect(toastTitles()).toContain('Skipped 2 tracks');
        // Las saltadas se quitan también de la cola persistida.
        const removed = mockInvoke.mock.calls
            .filter(([cmd]) => cmd === 'playback_queue_remove')
            .map(([, args]) => (args as { entryId: string }).entryId);
        expect(removed).toEqual(['be-6', 'be-7']);
    });

    it('con todo fallando se detiene tras el tope de fallos seguidos, sin bucle', async () => {
        const player = usePlayer();
        await player.playFrom(tracks(1, 30));
        for (let id = 2; id <= 30; id++) failing.add(id);
        engine.playerLoadTrack.mockClear();

        player.next();
        await flushPromises();

        expect(engine.playerLoadTrack).toHaveBeenCalledTimes(MAX_CONSECUTIVE_PLAY_FAILURES);
        expect(player.current.value?.id).toBe(1);
        expect(player.isPlaying.value).toBe(false);
        expect(toastTitles()).toContain('Playback stopped');
        expect(player.queue.value.length).toBe(29 - MAX_CONSECUTIVE_PLAY_FAILURES);
    });

    it('si fallan todas las de la ventana inicial, playFrom lanza el error', async () => {
        for (let id = 1; id <= 3; id++) failing.add(id);
        const player = usePlayer();

        await expect(player.playFrom(tracks(1, 3))).rejects.toThrow(/fuente reproducible/);

        expect(engine.playerLoadTrack).toHaveBeenCalledTimes(3);
        expect(player.current.value).toBeNull();
    });

    it('el contador de fallos seguidos se reinicia cuando una pista suena', async () => {
        const player = usePlayer();
        // 9 fallos, una que suena, otros 9 fallos: nunca llega a 10 seguidos.
        await player.playFrom(tracks(1, 40));
        for (let id = 2; id <= 10; id++) failing.add(id);
        for (let id = 12; id <= 20; id++) failing.add(id);

        player.next();
        await flushPromises();
        expect(player.current.value?.id).toBe(11);

        player.next();
        await flushPromises();
        expect(player.current.value?.id).toBe(21);
        expect(toastTitles()).not.toContain('Playback stopped');
    });

    it('cuando el backend no abre la siguiente (advance-failed), la salta y sigue con la que viene', async () => {
        const player = usePlayer();
        await player.playFrom(tracks(1, 4));
        failing.add(2);

        endedCb?.(seq);
        advanceFailedCb?.({ seq, error: NO_SOURCE });
        await flushPromises();

        expect(player.current.value?.id).toBe(3);
        expect(player.queue.value.map(e => e.trackId)).toEqual([4]);
        expect(toastTitles()).toContain('Skipped "Song 2"');
        expect(toastTitles()).not.toContain('Playback stopped');
    });

    it('sin «reproducir desde aquí», un fallo sigue deteniendo la cadena (cola normal)', async () => {
        const player = usePlayer();
        await player.replaceQueueAndPlay(tracks(1, 3));
        failing.add(2);

        player.next();
        await flushPromises();

        expect(player.current.value?.id).toBe(1);
        expect(player.error.value).toContain('fuente reproducible');
        expect(player.queue.value.map(e => e.trackId)).toEqual([2, 3]);
    });

    describe('cola por ventanas (loadMore)', () => {
        it('rellena la cola con la siguiente ventana cuando baja del umbral, hasta agotar la consulta', async () => {
            const windows = [tracks(101, 150), tracks(151, 160), []];
            const loadMore = vi.fn(() => Promise.resolve(windows.shift() ?? []));
            const player = usePlayer();

            await player.playFrom(tracks(1, 5), { loadMore });
            await flushPromises();

            // 4 pendientes < umbral: se pidió la primera ventana y se encoló al final.
            expect(loadMore).toHaveBeenCalledTimes(1);
            expect(player.queue.value.length).toBe(4 + 50);
            expect(player.queue.value[player.queue.value.length - 1]?.trackId).toBe(150);
            const enqueues = mockInvoke.mock.calls.filter(([cmd]) => cmd === 'playback_queue_enqueue');
            const lastEnqueue = enqueues[enqueues.length - 1];
            expect(lastEnqueue?.[1]).toMatchObject({ atFront: false });
            expect((lastEnqueue?.[1] as { trackIds: number[] }).trackIds).toHaveLength(50);

            // Con la cola por encima del umbral no se pide nada más al avanzar.
            expect(player.queue.value.length).toBeGreaterThanOrEqual(QUEUE_REFILL_THRESHOLD);
            advancedCb?.({ seq: ++seq, trackId: 2, entryId: 'be-2' });
            await flushPromises();
            expect(loadMore).toHaveBeenCalledTimes(1);
        });

        it('cuando la consulta se agota deja de pedir', async () => {
            const loadMore = vi.fn(() => Promise.resolve([] as PlayerTrack[]));
            const player = usePlayer();

            await player.playFrom(tracks(1, 3), { loadMore });
            await flushPromises();
            advancedCb?.({ seq: ++seq, trackId: 2, entryId: 'be-2' });
            await flushPromises();

            expect(loadMore).toHaveBeenCalledTimes(1);
        });

        it('stop() descarta el alimentador: no se encola nada después', async () => {
            let release!: (more: PlayerTrack[]) => void;
            const loadMore = vi.fn(() => new Promise<PlayerTrack[]>(resolve => { release = resolve; }));
            const player = usePlayer();
            await player.playFrom(tracks(1, 3), { loadMore });
            await flushPromises();

            player.stop();
            release(tracks(50, 60));
            await flushPromises();

            expect(player.queue.value).toEqual([]);
        });
    });
});

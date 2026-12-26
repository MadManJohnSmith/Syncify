/**
 * Autoplay y radio de canción: la cola sigue con pistas parecidas, sin pisar lo
 * que el usuario encola o vacía.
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
    usePlayer,
    type PlayerTrack,
} from '../../composables/usePlayer'

let mockInvoke = vi.mocked(invokeCommand);
let engine = vi.mocked(playerApi);

const NO_SOURCE = 'No se pudo resolver ninguna fuente reproducible: qobuz: sin cuenta conectada';

function track(id: number): PlayerTrack {
    return { id, title: `Song ${id}`, artist: 'X' };
}

let seq = 0;
let failing = new Set<number>();
let endedCb: ((seq: number) => void) | null = null;
let advancedCb: ((advanced: PlayerAdvanced) => void) | null = null;
let queueEndedCb: ((seq: number) => void) | null = null;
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
    engine.onPlayerQueueEnded.mockReset().mockImplementation((cb) => {
        queueEndedCb = cb;
        return Promise.resolve(() => {});
    });
    engine.onPlayerQueueEntryChanged.mockReset().mockResolvedValue(() => {});
}

function configureInvoke(): void {
    mockInvoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
        if (cmd === 'get_similar_tracks') {
            const exclude = (args?.excludeIds as number[]) ?? [];
            const ids = [101, 102, 103].filter(id => !exclude.includes(id) && id !== args?.trackId);
            return Promise.resolve(ids.map(id => ({ track_id: id, title: `Song ${id}`, artist_name: 'X' })));
        }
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

describe('usePlayer: autoplay y radio de canción', () => {
    beforeEach(async () => {
        mockInvoke.mockReset();
        configureEngineMocks();
        configureInvoke();
        usePlayer().setAutoplay(false);
        usePlayer().stop();
        usePlayer().clearQueue();
        await flushPromises();
    });

    const queued = () => usePlayer().queue.value.map(e => e.trackId);

    it('apagado no añade nada', async () => {
        await usePlayer().playFrom([track(1)]);
        await flushPromises();
        expect(queued()).toEqual([]);
    });

    it('encendido rellena la cola vacía y se retira al apagarlo', async () => {
        const player = usePlayer();
        await player.playFrom([track(2)]);
        player.setAutoplay(true);
        await flushPromises();
        expect(queued()).toEqual([101, 102, 103]);
        player.setAutoplay(false);
        expect(queued()).toEqual([]);
    });

    it('lo que encola el usuario sustituye a las sugerencias', async () => {
        const player = usePlayer();
        player.setAutoplay(true);
        await player.playFrom([track(3)]);
        await flushPromises();
        await player.enqueue(track(9));
        await flushPromises();
        expect(queued()).toEqual([9]);
    });

    it('vaciar la cola la deja vacía en esa pista', async () => {
        const player = usePlayer();
        player.setAutoplay(true);
        await player.playFrom([track(4)]);
        await flushPromises();
        player.clearQueue();
        await flushPromises();
        expect(queued()).toEqual([]);
    });

    it('si la cola cambia mientras se guardan las sugerencias, se retiran', async () => {
        const player = usePlayer();
        await player.playFrom([track(6)]);
        const answer = mockInvoke.getMockImplementation()!;
        let persist: (ids: string[]) => void = () => {};
        mockInvoke.mockImplementation((cmd, args) => cmd === 'playback_queue_enqueue'
            ? new Promise<string[]>(resolve => { persist = resolve; })
            : answer(cmd, args));
        player.setAutoplay(true);
        await flushPromises();
        player.clearQueue();
        persist(['be-101']);
        await flushPromises();
        expect(queued()).toEqual([]);
        expect(mockInvoke).toHaveBeenCalledWith('playback_queue_remove', { entryId: 'be-101' });
    });

    it.each([
        ['con «siguiente»', async () => { usePlayer().next(); }],
        ['al acabar la pista (avance del backend)', async () => {
            endedCb!(seq);
            advanceFailedCb!({ seq, error: NO_SOURCE });
        }],
    ])('una sugerencia que falla se salta %s', async (_name, advance) => {
        const player = usePlayer();
        player.setAutoplay(true);
        await player.play(track(7));
        await flushPromises();
        expect(queued()).toEqual([101, 102, 103]);
        failing.add(101);
        await advance();
        await flushPromises();
        expect(player.current.value?.id).toBe(102);
        expect(player.isPlaying.value).toBe(true);
    });

    it('reponer la cola en el backend conserva la marca de las sugerencias', async () => {
        const player = usePlayer();
        player.setAutoplay(true);
        await player.play(track(7));
        await flushPromises();
        const answer = mockInvoke.getMockImplementation()!;
        mockInvoke.mockImplementation((cmd, args) => cmd === 'playback_queue_enqueue'
            ? Promise.resolve((args?.trackIds as number[]).map(id => `re-${id}`))
            : answer(cmd, args));
        queueEndedCb!(seq);
        await flushPromises();
        expect(player.current.value?.id).toBe(101);
        player.setAutoplay(false);
        await flushPromises();
        expect(queued()).toEqual([]);
    });

    /** Deja la próxima búsqueda de parecidas en el aire hasta llamar a lo devuelto. */
    function holdSimilar(): () => void {
        const answer = mockInvoke.getMockImplementation()!;
        const held: Array<() => void> = [];
        mockInvoke.mockImplementation((cmd, args) => cmd === 'get_similar_tracks'
            ? new Promise(resolve => { held.push(() => resolve(answer(cmd, args))); })
            : answer(cmd, args));
        return () => held.splice(0).forEach(release => release());
    }

    it('si la pista acaba mientras se buscan sugerencias, suena la primera', async () => {
        const player = usePlayer();
        await player.play(track(7));
        const release = holdSimilar();
        player.setAutoplay(true);
        await flushPromises();
        endedCb!(seq);
        queueEndedCb!(seq);
        release();
        await flushPromises();
        expect(player.current.value?.id).toBe(101);
        expect(queued()).toEqual([102, 103]);
    });

    it('un stop mientras se busca la radio manda', async () => {
        const player = usePlayer();
        const release = holdSimilar();
        const radio = player.startRadio(track(5));
        player.stop();
        release();
        await radio;
        await flushPromises();
        expect(player.current.value).toBeNull();
        expect(queued()).toEqual([]);
    });

    it('la radio pone la semilla y detrás las parecidas', async () => {
        const player = usePlayer();
        expect(await player.startRadio(track(5))).toBe(true);
        expect(player.current.value?.id).toBe(5);
        expect(queued()).toEqual([101, 102, 103]);
    });
});

describe('usePlayer: las sugerencias sobreviven al reinicio', () => {
    const stored = () => JSON.parse(localStorage.getItem('syncify:autoplay-entry-ids') ?? '[]') as string[];

    /** Módulo recién cargado sobre una cola guardada con una sugerencia (be-101). */
    async function restarted() {
        localStorage.clear();
        localStorage.setItem('syncify:autoplay', '1');
        localStorage.setItem('syncify:autoplay-entry-ids', JSON.stringify(['be-101', 'ya-no-esta']));
        vi.resetModules();
        mockInvoke = vi.mocked((await import('../../api/tauri')).invokeCommand);
        engine = vi.mocked(await import('../../api/player'));
        configureEngineMocks();
        configureInvoke();
        const answer = mockInvoke.getMockImplementation()!;
        mockInvoke.mockImplementation((cmd, args) => cmd === 'playback_queue_get'
            ? Promise.resolve({
                pending: [
                    { entry_id: 'mia', track_id: 8, kind: 'pending', position: 0 },
                    { entry_id: 'be-101', track_id: 101, kind: 'pending', position: 1 },
                ],
                history: [],
                current: { entry_id: 'cur', track_id: 7, kind: 'current', position: 0 },
                position_sec: 0,
                shuffle: false,
                repeat: 'off',
                volume: 1,
                muted: false,
            })
            : answer(cmd, args));
        const player = (await import('../../composables/usePlayer')).usePlayer();
        await player.restoreFromPersistence();
        await flushPromises();
        return player;
    }

    it('poda las marcas viejas y cede el sitio a lo que encola el usuario', async () => {
        const player = await restarted();
        expect(stored()).toEqual(['be-101']);
        await player.enqueue(track(9));
        await flushPromises();
        expect(player.queue.value.map(e => e.trackId)).toEqual([8, 9]);
        expect(stored()).toEqual([]);
    });

    it('al apagar Autoplay se retiran', async () => {
        const player = await restarted();
        player.setAutoplay(false);
        await flushPromises();
        expect(player.queue.value.map(e => e.trackId)).toEqual([8]);
        expect(mockInvoke).toHaveBeenCalledWith('playback_queue_remove', { entryId: 'be-101' });
        expect(stored()).toEqual([]);
    });
});

/**
 * QA WP-16 (PL-21..24, PL-29, PL-33, PL-55): cola, avances y cargas fallidas
 * del reproductor.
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
import type { PlayerAdvanced, PlayerTick, PlayerTrackLoadResult } from '../../api/player'
import { usePlayer, type PlayerTrack } from '../../composables/usePlayer'
import { useToast } from '../../composables/useToast'

const invoke = vi.mocked(invokeCommand);
const engine = vi.mocked(playerApi);

function track(id: number): PlayerTrack {
    return { id, title: `Song ${id}`, artist: 'X' };
}

let seq = 0;
let holding = false;
let held: Array<{ resolve: () => void; reject: (err: Error) => void }> = [];
let tickCb: ((tick: PlayerTick) => void) | null = null;
let advancedCb: ((advanced: PlayerAdvanced) => void) | null = null;
let endedCb: ((seq: number) => void) | null = null;
let queueEndedCb: ((seq: number) => void) | null = null;

function load(): Promise<PlayerTrackLoadResult> {
    if (!holding) return Promise.resolve({ seq: ++seq, durationSec: 200, stream: null });
    return new Promise((resolve, reject) => {
        held.push({ resolve: () => resolve({ seq: ++seq, durationSec: 200, stream: null }), reject });
    });
}

function tick(overrides: Partial<PlayerTick>): void {
    tickCb!({ seq, state: 'playing', positionSec: 1, durationSec: 200, crossfade: 'off', ...overrides });
}

beforeEach(async () => {
    seq = 0;
    holding = false;
    held = [];
    localStorage.clear();
    let queued = 0;
    invoke.mockReset().mockImplementation((cmd: string, args?: Record<string, unknown>) => {
        if (cmd === 'playback_queue_enqueue') {
            return Promise.resolve((args?.trackIds as number[]).map(id => `be-${id}`));
        }
        if (cmd === 'playback_queue_enqueue_provider_item') return Promise.resolve(`provider-${++queued}`);
        if (cmd === 'get_similar_tracks') {
            return Promise.resolve([{ track_id: 101, title: 'Song 101', artist_name: 'X' }]);
        }
        return Promise.resolve(undefined);
    });
    engine.playerLoadTrack.mockReset().mockImplementation(load);
    engine.playerLoadQueueEntry.mockReset().mockImplementation(load);
    for (const fn of [engine.playerPause, engine.playerResume, engine.playerStop, engine.playerSeek,
        engine.playerSetVolume, engine.playerSetRate]) {
        fn.mockReset().mockResolvedValue(undefined);
    }
    engine.onPlayerTick.mockImplementation(cb => { tickCb = cb; return Promise.resolve(() => {}); });
    engine.onPlayerAdvanced.mockImplementation(cb => { advancedCb = cb; return Promise.resolve(() => {}); });
    engine.onPlayerEnded.mockImplementation(cb => { endedCb = cb; return Promise.resolve(() => {}); });
    engine.onPlayerQueueEnded.mockImplementation(cb => { queueEndedCb = cb; return Promise.resolve(() => {}); });
    engine.onPlayerStreamState.mockResolvedValue(() => {});
    engine.onPlayerQueueEntryChanged.mockResolvedValue(() => {});
    const player = usePlayer();
    player.setAutoplay(false);
    player.stop();
    if (player.shuffle.value) player.toggleShuffle();
    while (player.repeat.value !== 'off') player.cycleRepeat();
    await flushPromises();
});

const queuedIds = () => usePlayer().queue.value.map(e => e.trackId);
const historyIds = () => usePlayer().history.value.map(e => e.trackId);
const currentId = () => usePlayer().current.value?.id;
const activated = () => invoke.mock.calls
    .filter(([cmd]) => cmd === 'playback_queue_set_current_entry')
    .map(([, args]) => (args as { entryId: string }).entryId);

describe('PL-21: shuffle en las ventanas siguientes', () => {
    it('baraja la ventana que llega y conserva el orden de la consulta al apagarlo', async () => {
        const player = usePlayer();
        player.toggleShuffle();
        const random = vi.spyOn(Math, 'random').mockReturnValue(0);
        const window = [3, 4, 5, 6].map(track);
        let served = false;
        await player.playFrom([track(1), track(2)], {
            loadMore: async () => {
                if (served) return [];
                served = true;
                return window;
            },
        });
        await flushPromises();
        random.mockRestore();

        expect(queuedIds().slice(1)).not.toEqual([3, 4, 5, 6]);
        expect([...queuedIds().slice(1)].sort()).toEqual([3, 4, 5, 6]);
        player.toggleShuffle();
        expect(queuedIds()).toEqual([2, 3, 4, 5, 6]);
    });
});

describe('PL-24: «next» repetido', () => {
    it('cada pulsación durante la carga salta una pista más', async () => {
        const player = usePlayer();
        await player.playFrom([1, 2, 3, 4, 5].map(track));
        holding = true;
        player.next();
        await flushPromises();
        player.next();
        await flushPromises();
        player.next();
        await flushPromises();
        expect(currentId()).toBe(1);
        invoke.mockClear();
        held.forEach(h => h.resolve());
        await flushPromises();

        expect(currentId()).toBe(4);
        expect(queuedIds()).toEqual([5]);
        expect(historyIds()).toEqual([1, 2, 3]);
        expect(activated()).toEqual(['be-2', 'be-3', 'be-4']);
    });
});

describe('PL-23: «previous» que no abre', () => {
    it.each([1, 2])('tras %i pulsaciones vuelve a mostrar lo que suena', async (presses) => {
        const player = usePlayer();
        await player.playFrom([1, 2, 3, 4].map(track));
        player.next();
        await flushPromises();
        player.next();
        await flushPromises();
        const queueBefore = queuedIds();
        holding = true;
        for (let i = 0; i < presses; i++) {
            void player.previous();
            await flushPromises();
        }
        held.forEach(h => h.reject(new Error('offline')));
        await flushPromises();

        expect(currentId()).toBe(3);
        expect(queuedIds()).toEqual(queueBefore);
        expect(historyIds()).toEqual([1, 2]);
        expect(activated().slice(-1)).toEqual(['be-3']);
    });
});

describe('PL-29: la pista anterior sigue sonando tras una carga fallida', () => {
    it('acepta sus ticks con la generación nueva y limpia el error', async () => {
        const player = usePlayer();
        await player.play(track(1));
        await player.enqueue(track(2));
        tick({ positionSec: 10 });
        holding = true;
        player.next();
        await flushPromises();
        held[0].reject(new Error('stream failed'));
        await flushPromises();
        expect(player.error.value).not.toBeNull();

        tick({ seq: seq + 1, positionSec: 11 });
        expect(player.positionSec.value).toBe(11);
        expect(player.isPlaying.value).toBe(true);
        expect(player.error.value).toBeNull();
        endedCb!(seq + 1);
        expect(player.playbackStatus.value).toBe('loading');
    });

    it('un tick de otra pista no se adopta', async () => {
        const player = usePlayer();
        await player.play(track(1));
        await player.enqueue(track(2));
        tick({ positionSec: 10 });
        holding = true;
        player.next();
        await flushPromises();
        held[0].reject(new Error('stream failed'));
        await flushPromises();

        tick({ seq: seq + 1, positionSec: 0, durationSec: 31 });
        expect(player.positionSec.value).toBe(10);
    });
});

describe('carga reemplazada por el backend', () => {
    it.each([
        ['next', async () => { usePlayer().next(); }],
        ['previous', async () => { void usePlayer().previous(); }],
        ['play now', async () => { void usePlayer().playEntryNow(usePlayer().queue.value[0].entryId); }],
    ])('«%s» no enseña error ni aviso', async (_name, act) => {
        const player = usePlayer();
        const toasts = useToast();
        await player.play(track(1));
        await player.enqueue(track(2));
        player.next();
        await flushPromises();
        await player.enqueue(track(3));
        toasts.toasts.value.forEach(t => toasts.dismiss(t.id));
        toasts.clearAllHistory();
        holding = true;
        await act();
        await flushPromises();
        held[0].reject(new Error('carga reemplazada por otra pista'));
        await flushPromises();

        expect(player.error.value).toBeNull();
        expect(toasts.history.value).toHaveLength(0);
    });
});

describe('PL-55: «Play now» de una fila de la cola', () => {
    it('no rehace el orden original', async () => {
        const player = usePlayer();
        await player.playFrom([1, 2, 3, 4].map(track));
        const random = vi.spyOn(Math, 'random').mockReturnValue(0);
        player.toggleShuffle();
        random.mockRestore();
        await player.playEntryNow(player.queue.value.find(e => e.trackId === 4)!.entryId);
        await flushPromises();

        expect(currentId()).toBe(4);
        player.toggleShuffle();
        expect(queuedIds()).toEqual([2, 3]);
    });
});

describe('cola terminada', () => {
    async function endQueue() {
        const player = usePlayer();
        await player.playFrom([track(1)]);
        endedCb!(seq);
        queueEndedCb!(seq);
        await flushPromises();
        engine.playerLoadTrack.mockClear();
        return player;
    }

    it('activar autoplay después rellena la cola sin arrancar', async () => {
        const player = await endQueue();
        player.setAutoplay(true);
        await flushPromises();
        expect(queuedIds()).toEqual([101]);
        expect(engine.playerLoadTrack).not.toHaveBeenCalled();
    });

    it('volver a «repeat off» después tampoco arranca', async () => {
        const player = usePlayer();
        player.cycleRepeat();
        player.setAutoplay(true);
        await endQueue();
        player.cycleRepeat();
        player.cycleRepeat();
        await flushPromises();
        expect(player.repeat.value).toBe('off');
        expect(queuedIds()).toEqual([101]);
        expect(engine.playerLoadTrack).not.toHaveBeenCalled();
    });
});

describe('PL-22 / PL-33: identidad al avanzar el backend', () => {
    const ITEM = { serviceId: 2, serviceTrackId: '123456', title: 'Catalog Song', artist: 'Band' };

    it('una entrada de catálogo conserva título y artista', async () => {
        const player = usePlayer();
        await player.play(track(1));
        await player.enqueueProvider(ITEM);
        const entry = player.queue.value[0];
        advancedCb!({ seq: ++seq, trackId: 0, entryId: entry.entryId, serviceId: 2, serviceTrackId: '123456' });
        await flushPromises();

        expect(player.current.value).toMatchObject({ title: 'Catalog Song', artist: 'Band' });
    });

    it('también cuando la UI ya no tiene la entrada en memoria', async () => {
        const player = usePlayer();
        await player.play(track(1));
        await player.enqueueProvider(ITEM);
        player.clearQueue();
        advancedCb!({ seq: ++seq, trackId: 0, entryId: 'otra', serviceId: 2, serviceTrackId: '123456' });
        await flushPromises();

        expect(player.current.value?.title).toBe('Catalog Song');
    });

    it('repeat one no deja el reproductor sin pista', async () => {
        const player = usePlayer();
        await player.play(track(1));
        const entryId = invoke.mock.calls
            .filter(([cmd]) => cmd === 'playback_queue_set_current')
            .map(([, args]) => (args as { entryId: string }).entryId)
            .slice(-1)[0];
        advancedCb!({ seq: ++seq, trackId: 1, entryId });
        expect(player.current.value?.title).toBe('Song 1');
    });
});

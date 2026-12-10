/**
 * Fase 1 — cola (identidades, replaceQueueAndPlay, reordenación), modos
 * repeat/shuffle, next/previous, fallos de avance y carreras resolver–stop,
 * sobre el motor nativo.
 *
 * El transporte del motor (`api/player`) está mockeado: los ticks, el
 * `ended` y el `player:advanced` del backend (#132) llegan por las
 * suscripciones capturadas, como desde el ticker real.
 * Cada test reimporta el módulo bajo test (estado del singleton fresco).
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { flushPromises } from '@vue/test-utils'

vi.mock('../../api/tauri', () => ({
    invokeCommand: vi.fn(),
}));

vi.mock('../../api/player', async (importOriginal) =>
    (await import('../mocks/playerApi')).stubPlayerApi(await importOriginal()));

const A = { id: 1, title: 'One', artist: 'X' };
const B = { id: 2, title: 'Two', artist: 'X' };
const C = { id: 3, title: 'Three', artist: 'X' };

type TauriModule = typeof import('../../api/tauri');
type PlayerModule = typeof import('../../api/player');
type UsePlayerModule = typeof import('../../composables/usePlayer');

let tauriApi: TauriModule;
let playerApi: PlayerModule;
let usePlayer: UsePlayerModule['usePlayer'];

let seq = 0;
let tickCb: ((tick: import('../../api/player').PlayerTick) => void) | null = null;
let endedCb: ((seq: number) => void) | null = null;
let advancedCb: ((advanced: import('../../api/player').PlayerAdvanced) => void) | null = null;

function mockInvoke(): ReturnType<typeof vi.mocked<TauriModule['invokeCommand']>> {
    return vi.mocked(tauriApi.invokeCommand);
}

function engine(): ReturnType<typeof vi.mocked<PlayerModule>> {
    return vi.mocked(playerApi);
}

function configureEngineMocks(): void {
    seq = 0;
    engine().playerLoadTrack.mockReset().mockImplementation(() =>
        Promise.resolve({ seq: ++seq, durationSec: 200, stream: null }));
    engine().playerLoadQueueEntry.mockReset().mockImplementation(() =>
        Promise.resolve({ seq: ++seq, durationSec: 200, stream: null }));
    engine().playerPause.mockReset().mockResolvedValue(undefined);
    engine().playerResume.mockReset().mockResolvedValue(undefined);
    engine().playerStop.mockReset().mockResolvedValue(undefined);
    engine().playerSeek.mockReset().mockResolvedValue(undefined);
    engine().playerSetVolume.mockReset().mockResolvedValue(undefined);
    engine().playerSetRate.mockReset().mockResolvedValue(undefined);
    engine().onPlayerTick.mockReset().mockImplementation((cb) => {
        tickCb = cb;
        return Promise.resolve(() => {});
    });
    engine().onPlayerStreamState.mockReset().mockResolvedValue(() => {});
    engine().onPlayerAdvanced.mockReset().mockImplementation((cb) => {
        advancedCb = cb;
        return Promise.resolve(() => {});
    });
    engine().onPlayerEnded.mockReset().mockImplementation((cb) => {
        endedCb = cb;
        return Promise.resolve(() => {});
    });
    engine().onPlayerQueueEntryChanged.mockReset().mockResolvedValue(() => {});
}

function tick(positionSec: number): void {
    tickCb?.({ seq, state: 'playing', positionSec, durationSec: 200, crossfade: 'off' });
}

function ended(): void {
    endedCb?.(seq);
}

/** El backend cargó la pista siguiente (#132) y notifica con la generación nueva. */
function advanced(trackId: number, entryId: string): void {
    advancedCb?.({ seq: ++seq, trackId, entryId });
}

function resolveByTrackId(): void {
    mockInvoke().mockImplementation((cmd: string, args?: Record<string, unknown>) => {
        if (cmd === 'get_track_metadata') {
            // DTO mínimo para la validación justamente-antes-de-sonar (entradas
            // del historial/restauradas sin proyección).
            return Promise.resolve({
                track_id: args?.trackId,
                title: `Track ${args?.trackId}`,
                artist_name: 'X',
                album_name: null,
                cover_art_url: null,
                file_path: `/lib/${args?.trackId}.flac`,
            });
        }
        if (cmd === 'playback_queue_enqueue') {
            const ids = (args?.trackIds as number[] | undefined) ?? [];
            return Promise.resolve(ids.map(id => `be-${id}`));
        }
        return Promise.resolve(null);
    });
}

/** Una carga del motor por pista: `player_load_track` decide local o streaming. */
function resolveCalls(): number[] {
    return engine().playerLoadTrack.mock.calls.map(c => c[0] as number);
}

describe('usePlayer — cola, modos, next/previous y carreras (fase 1)', () => {
    beforeEach(async () => {
        localStorage.clear();
        vi.resetModules();
        // Reimportar los módulos mockeados para enlazar con las mismas
        // instancias que verá el módulo bajo test tras el reset.
        tauriApi = await import('../../api/tauri');
        playerApi = await import('../../api/player');
        mockInvoke().mockReset();
        configureEngineMocks();
        ({ usePlayer } = await import('../../composables/usePlayer'));
        usePlayer().stop();
        mockInvoke().mockClear();
    });
    afterEach(() => {
        tickCb = null;
        endedCb = null;
    });

    it('replaceQueueAndPlay reproduce la primera y encola el resto en su orden', async () => {
        resolveByTrackId();
        const player = usePlayer();

        await player.replaceQueueAndPlay([A, B, C]);

        expect(player.current.value?.id).toBe(1);
        expect(player.upNext.value.map(t => t.id)).toEqual([2, 3]);
        // Solo la primera se resuelve: el resto se resolverá al avanzar.
        expect(resolveCalls()).toEqual([1]);
    });

    it('la UI sincroniza el ciclo repeat-all decidido por el backend sin crecer la cola', async () => {
        resolveByTrackId();
        const player = usePlayer();
        player.cycleRepeat(); // off → all

        await player.replaceQueueAndPlay([A, B, C]);
        // Vuelta 1: el backend consume la cola que la UI conoce.
        ended(); advanced(2, 'be-2'); await flushPromises(); // A termina → B
        expect(player.current.value?.id).toBe(2);
        expect(player.upNext.value.map(t => t.id)).toEqual([3]);
        ended(); advanced(3, 'be-3'); await flushPromises(); // B termina → C
        expect(player.current.value?.id).toBe(3);
        expect(player.upNext.value).toHaveLength(0);

        // Vuelta 2: el backend reconstruyó el ciclo (entradas que la UI ya
        // había sacado de pendientes); la sincronización no crece la cola.
        ended(); advanced(1, 'be-1'); await flushPromises();
        expect(player.current.value?.id).toBe(1);
        ended(); advanced(2, 'be-2'); await flushPromises();
        ended(); advanced(3, 'be-3'); await flushPromises();
        expect(player.current.value?.id).toBe(3);
        expect(player.queue.value).toHaveLength(0);
        // Cada sincronización archiva la pista anterior en el historial local,
        // igual que el agregado del backend lo hace con set_current.
        expect(player.history.value.some(e => e.trackId === 2)).toBe(true);
    });

    it('al ended la UI no avanza: el backend decide (la cola manda sobre repeat-one) y sincroniza', async () => {
        resolveByTrackId();
        const player = usePlayer();
        player.cycleRepeat(); // off → all
        player.cycleRepeat(); // all → one

        await player.play(A);
        await player.playNext(B);
        ended(); await flushPromises();

        // La UI no resuelve nada por su cuenta (#132): ni con pendientes ni en
        // repeat-one.
        expect(player.current.value?.id).toBe(1);
        expect(resolveCalls()).toEqual([1]);

        // El backend consume la cola (repeat-one sólo aplica al agotarse) y
        // notifica; la UI se sincroniza sin nueva resolución local.
        advanced(2, 'be-2'); await flushPromises();
        expect(player.current.value?.id).toBe(2);
        expect(player.positionSec.value).toBe(0);
        expect(player.upNext.value).toHaveLength(0);
        expect(resolveCalls()).toEqual([1]);

        // Cola agotada + repeat-one: el reinicio también es del backend.
        ended(); await flushPromises();
        advanced(2, 'be-2'); await flushPromises();
        expect(player.current.value?.id).toBe(2);
        expect(resolveCalls()).toEqual([1]);
    });

    it('previous(): posición > 3 s reinicia a 0; si no, pop del historial y la actual vuelve al frente', async () => {
        resolveByTrackId();
        const player = usePlayer();

        await player.play(A);
        await player.playNext(B);
        ended(); advanced(2, 'be-2'); await flushPromises(); // el backend avanza: current B, history [A]

        const historyEntry = player.history.value[0]?.entryId;
        expect(historyEntry).toBeTruthy();
        mockInvoke().mockClear();
        player.previous();
        await flushPromises();
        // positionSec 0 (≤ 3 s) → pop del historial: suena A y B vuelve al frente.
        expect(player.current.value?.id).toBe(1);
        expect(player.upNext.value.map(t => t.id)).toEqual([2]);
        // Persistido como en MPRIS: la que sonaba (B) vuelve a pendientes y A
        // pasa a actual; no se manda B al historial con set-current.
        expect(mockInvoke()).toHaveBeenCalledWith(
            'playback_queue_return_to_pending_and_set_current_entry',
            { entryId: historyEntry },
        );
        expect(mockInvoke()).not.toHaveBeenCalledWith(
            'playback_queue_set_current_entry',
            expect.anything(),
        );

        // Posición > 3 s → seek(0), sin nueva resolución.
        tick(5);
        player.seek(5);
        const before = resolveCalls().length;
        player.previous();
        await flushPromises();
        expect(player.positionSec.value).toBe(0);
        expect(player.current.value?.id).toBe(1);
        expect(resolveCalls().length).toBe(before);
        expect(engine().playerSeek).toHaveBeenLastCalledWith(0);
    });

    it('#644: el ciclo repeat-all reconstruido repuebla «a continuación» con los pendientes del evento', async () => {
        resolveByTrackId();
        const player = usePlayer();
        player.cycleRepeat(); // off → all

        await player.replaceQueueAndPlay([A, B, C]);
        ended(); advanced(2, 'be-2'); await flushPromises();
        ended(); advanced(3, 'be-3'); await flushPromises();
        expect(player.upNext.value).toHaveLength(0);

        // El backend reconstruyó el ciclo: suena A y B, C vuelven a pendientes.
        ended();
        advancedCb?.({ seq: ++seq, trackId: 1, entryId: 'be-1', pendingEntryIds: ['be-2', 'be-3'] });
        await flushPromises();
        expect(player.current.value?.id).toBe(1);
        expect(player.upNext.value.map(t => t.id)).toEqual([2, 3]);
        expect(player.history.value).toHaveLength(0);

        // El siguiente avance consume la cabeza que la UI ya conoce.
        ended(); advanced(2, 'be-2'); await flushPromises();
        expect(player.upNext.value.map(t => t.id)).toEqual([3]);
    });

    it('#684: previous() persiste la transición antes de cargar la pista (el prefetch lee la cola nueva)', async () => {
        resolveByTrackId();
        const player = usePlayer();

        await player.play(A);
        await player.playNext(B);
        await player.playNext(C);
        ended(); advanced(2, 'be-2'); await flushPromises(); // history [A], current B, pendiente C

        let confirm: (() => void) | null = null;
        const baseImpl = mockInvoke().getMockImplementation();
        mockInvoke().mockImplementation((cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'playback_queue_return_to_pending_and_set_current_entry') {
                return new Promise(resolve => { confirm = () => resolve(null); });
            }
            return baseImpl ? baseImpl(cmd, args) : Promise.resolve(null);
        });
        const loadsBefore = resolveCalls().length;

        player.previous();
        await flushPromises();
        expect(confirm).not.toBeNull();
        expect(resolveCalls().length).toBe(loadsBefore);

        confirm!();
        await flushPromises();
        expect(resolveCalls().slice(loadsBefore)).toEqual([1]);
        expect(player.current.value?.id).toBe(1);
        expect(player.upNext.value.map(t => t.id)).toEqual([2, 3]);
    });

    it('previous() sin nada cargado no pide un seek al motor (lo rechazaría)', async () => {
        resolveByTrackId();
        const player = usePlayer();
        player.previous();
        await flushPromises();
        expect(engine().playerSeek).not.toHaveBeenCalled();
        expect(player.current.value).toBeNull();
    });

    it('fallo de avance conserva la cabeza, detiene la cadena y muestra el error', async () => {
        mockInvoke().mockImplementation((cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'get_track_metadata') {
                return Promise.resolve({ track_id: args?.trackId, title: `Track ${args?.trackId}`, artist_name: 'X', album_name: null, cover_art_url: null, file_path: null });
            }
            return Promise.resolve(null);
        });
        engine().playerLoadTrack.mockImplementation((trackId: number) => {
            if (trackId === 2) {
                return Promise.reject(new Error('No se pudo resolver ninguna fuente reproducible: qobuz: sin cuenta conectada'));
            }
            return Promise.resolve({ seq: ++seq, durationSec: 200, stream: null });
        });
        const player = usePlayer();

        await player.play(A);
        await player.playNext(B);
        player.next(); await flushPromises();

        expect(player.error.value).toContain('ninguna fuente reproducible');
        expect(player.current.value?.id).toBe(1); // la actual no se toca
        expect(player.upNext.value.map(t => t.id)).toEqual([2]); // la cabeza se conserva
    });

    it('carrera playerLoadTrack–stop: la carga que llega tarde no toca el estado', async () => {
        resolveByTrackId();
        let releaseLoad!: (v: import('../../api/player').PlayerTrackLoadResult) => void;
        engine().playerLoadTrack.mockImplementationOnce(() =>
            new Promise<import('../../api/player').PlayerTrackLoadResult>(res => { releaseLoad = res; }));
        const player = usePlayer();

        const pending = player.play(A);
        await flushPromises(); // carga pendiente
        player.stop();
        releaseLoad({ seq: 99, durationSec: 100, stream: null });
        await pending;
        await flushPromises();

        expect(player.error.value).toBeNull();
        expect(player.current.value).toBeNull();
        expect(player.isPlaying.value).toBe(false);
    });

    it('con MediaSession presente: metadatos, playbackState, posición con guard de valores finitos y handlers que delegan', async () => {
        resolveByTrackId();
        const setActionHandler = vi.fn((action: string, handler: (details?: unknown) => void) => { handlers[action] = handler; });
        const setPositionState = vi.fn();
        const handlers: Record<string, (details?: unknown) => void> = {};
        Object.defineProperty(navigator, 'mediaSession', {
            configurable: true,
            value: { setActionHandler, playbackState: 'none' as string, setPositionState, metadata: null },
        });
        class MediaMetadataStub {
            constructor(public init: unknown) {}
        }
        vi.stubGlobal('MediaMetadata', MediaMetadataStub);
        const player = usePlayer();

        try {
            await player.play(A);
            await flushPromises();
            const ms = (navigator as unknown as { mediaSession: { metadata: MediaMetadataStub | null; playbackState: string; setPositionState: ReturnType<typeof vi.fn> } }).mediaSession;

            // Metadatos al confirmar el inicio.
            expect(ms.metadata).toBeInstanceOf(MediaMetadataStub);
            expect((ms.metadata?.init as { title: string }).title).toBe('One');
            expect(ms.playbackState).toBe('playing');

            // setPositionState solo con valores finitos: sin tick con duración → no se llama.
            expect(ms.setPositionState).not.toHaveBeenCalled();
            tick(10); // el tick entrega duración 200
            expect(ms.setPositionState).toHaveBeenCalledWith({ duration: 200, position: 10, playbackRate: 1 });

            // Handlers registrados y delegación en las acciones del player.
            for (const action of ['play', 'pause', 'previoustrack', 'nexttrack', 'seekto']) {
                expect(handlers[action]).toBeDefined();
            }
            await player.playNext(B);
            handlers['nexttrack']!();
            await flushPromises();
            expect(player.current.value?.id).toBe(2);
            handlers['previoustrack']!();
            await flushPromises();
            expect(player.current.value?.id).toBe(1);

            // stop limpia metadatos y estado.
            player.stop();
            expect(ms.metadata).toBeNull();
            expect(ms.playbackState).toBe('none');
        } finally {
            delete (navigator as unknown as Record<string, unknown>).mediaSession;
            vi.unstubAllGlobals();
        }
    });

    it('tras stop() los handlers de MediaSession se re-registran al volver a reproducir', async () => {
        // Regresión: stop() → clearMediaSession() desregistraba los action
        // handlers y el bind inicial (bindEngineEvents, guard de módulo) no se
        // repetía: PlayPause/Next/Prev por tecla multimedia o D-Bus/MPRIS
        // quedaban muertos hasta reiniciar la app.
        resolveByTrackId();
        const handlers: Record<string, ((details?: unknown) => void) | null> = {};
        Object.defineProperty(navigator, 'mediaSession', {
            configurable: true,
            value: {
                setActionHandler: vi.fn((action: string, handler: ((details?: unknown) => void) | null) => {
                    handlers[action] = handler;
                }),
                playbackState: 'none' as string,
                metadata: null,
            },
        });
        const player = usePlayer();
        const actions = ['play', 'pause', 'previoustrack', 'nexttrack', 'seekto'] as const;

        try {
            await player.play(A);
            await flushPromises();
            for (const action of actions) {
                expect(typeof handlers[action]).toBe('function');
            }

            player.stop();
            for (const action of actions) {
                expect(handlers[action]).toBeNull();
            }

            await player.play(B);
            await flushPromises();
            for (const action of actions) {
                expect(typeof handlers[action]).toBe('function');
            }
        } finally {
            delete (navigator as unknown as Record<string, unknown>).mediaSession;
        }
    });
});

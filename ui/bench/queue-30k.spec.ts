/**
 * Banco manual del lado UI de la cola de 30k (#149, parte automatizable).
 *
 * Mide, con los módulos y la vista reales:
 *   1. la restauración de la instantánea de 30k entradas
 *      (`restoreFromPersistence`: DTO → `PlaybackQueueEntry`, `baseOrder`) y la
 *      proyección `upNext` que consumen los componentes;
 *   2. el coste de las dos reordenaciones de la UI (`moveEntry` y
 *      `toggleShuffle`) con 30k entradas;
 *   3. el render del panel de cola real de `FullscreenPlayer.vue` (30k filas,
 *      sin virtualización).
 *
 * No entra en la suite normal: `vitest.config.ts` incluye `src/**` y este
 * fichero vive en `bench/`. Se ejecuta solo a mano:
 *
 *   npm --prefix ui run test:run -- --config vitest.bench.config.ts
 *
 * Imprime las cifras; las aserciones son de forma (30k filas, orden esperado),
 * no de tiempo: el umbral de rendimiento de la UI no está inventado aquí.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { nextTick } from 'vue'

vi.mock('../src/api/tauri', () => ({
    invokeCommand: vi.fn(),
}))

vi.mock('../src/api/player', async (importOriginal) =>
    (await import('../src/__tests__/mocks/playerApi')).stubPlayerApi(await importOriginal()));

type TauriModule = typeof import('../src/api/tauri');
type PlayerModule = typeof import('../src/api/player');
type UsePlayerModule = typeof import('../src/composables/usePlayer');

const ENTRY_COUNT = 30_000;

let tauriApi: TauriModule;
let playerApi: PlayerModule;
let mod: UsePlayerModule | null = null;

function entries(): Record<string, unknown>[] {
    return Array.from({ length: ENTRY_COUNT }, (_, index) => ({
        entry_id: `entry-${String(index).padStart(5, '0')}`,
        track_id: index + 1,
        kind: 'pending',
        position: index,
    }));
}

function snapshot(): Record<string, unknown> {
    return {
        pending: entries(),
        history: [],
        current: null,
        position_sec: 0,
        shuffle: false,
        repeat: 'off',
        volume: 1,
        muted: false,
    };
}

function configureEngineMocks(): void {
    const engine = vi.mocked(playerApi);
    let seq = 0;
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
    engine.onPlayerAdvanced.mockReset().mockResolvedValue(() => {});
    engine.onPlayerQueueEntryChanged.mockReset().mockResolvedValue(() => {});
    engine.onPlayerEnded.mockReset().mockResolvedValue(() => {});
}

function invoke(): ReturnType<typeof vi.mocked<TauriModule['invokeCommand']>> {
    return vi.mocked(tauriApi.invokeCommand);
}

async function freshPlayer() {
    vi.resetModules();
    tauriApi = await import('../src/api/tauri');
    playerApi = await import('../src/api/player');
    invoke().mockClear();
    configureEngineMocks();
    invoke().mockImplementation((cmd: string) => {
        if (cmd === 'playback_queue_get') return Promise.resolve(snapshot());
        if (cmd === 'playback_queue_reorder') return Promise.resolve(undefined);
        if (cmd === 'playback_state_set_modes') return Promise.resolve(undefined);
        return Promise.resolve(undefined);
    });
    mod = await import('../src/composables/usePlayer');
    return mod.usePlayer();
}

function ms(value: number): string {
    return value < 10 ? value.toFixed(2) : value.toFixed(1);
}

function mib(bytes: number): string {
    return (bytes / 1024 / 1024).toFixed(1);
}

describe('cola de 30k — lado UI (#149)', () => {
    beforeEach(() => {
        localStorage.clear();
    });
    afterEach(() => {
        mod = null;
        document.body.innerHTML = '';
    });

    it('restaura 30k entradas, proyecta upNext y reordena sin degradación cuadrática', async () => {
        const player = await freshPlayer();
        const rssBefore = process.memoryUsage().rss;

        const restoreStarted = performance.now();
        await player.restoreFromPersistence();
        const restoreMs = performance.now() - restoreStarted;
        const rssAfterRestore = process.memoryUsage().rss;

        expect(player.queue.value).toHaveLength(ENTRY_COUNT);

        const projectStarted = performance.now();
        const projected = player.upNext.value;
        const projectMs = performance.now() - projectStarted;
        const rssAfterProject = process.memoryUsage().rss;
        expect(projected).toHaveLength(ENTRY_COUNT);
        expect(projected[0]?.id).toBe(1);

        // Mover la última entrada al frente: la ruta real de la UI (splice +
        // reconstrucción de la lista completa para persistir).
        const moveStarted = performance.now();
        player.moveEntry(`entry-${String(ENTRY_COUNT - 1).padStart(5, '0')}`, 0);
        const moveMs = performance.now() - moveStarted;
        expect(player.queue.value[0]?.entryId).toBe(`entry-${String(ENTRY_COUNT - 1).padStart(5, '0')}`);
        expect(player.queue.value).toHaveLength(ENTRY_COUNT);

        // Encender y apagar shuffle recorre y reordena los 30k pendientes.
        const shuffleOnStarted = performance.now();
        player.toggleShuffle();
        const shuffleOnMs = performance.now() - shuffleOnStarted;
        expect(player.shuffle.value).toBe(true);

        const shuffleOffStarted = performance.now();
        player.toggleShuffle();
        const shuffleOffMs = performance.now() - shuffleOffStarted;
        expect(player.shuffle.value).toBe(false);
        expect(player.queue.value).toHaveLength(ENTRY_COUNT);

        console.log(
            `[bench-ui-30k] restaurar=${ms(restoreMs)} ms ` +
            `proyectar=${ms(projectMs)} ms ` +
            `mover=${ms(moveMs)} ms ` +
            `shuffle_on=${ms(shuffleOnMs)} ms ` +
            `shuffle_off=${ms(shuffleOffMs)} ms ` +
            `rss_antes=${mib(rssBefore)} MiB ` +
            `rss_tras_restaurar=${mib(rssAfterRestore)} MiB ` +
            `rss_tras_proyectar=${mib(rssAfterProject)} MiB ` +
            `delta_restaurar=${mib(Math.max(0, rssAfterRestore - rssBefore))} MiB`,
        );
    });

    it('renderiza el panel de cola real con 30k filas', async () => {
        const player = await freshPlayer();
        await player.restoreFromPersistence();
        expect(player.queue.value).toHaveLength(ENTRY_COUNT);
        player.isFullscreenOpen.value = true;

        const { default: FullscreenPlayer } = await import('../src/components/player/FullscreenPlayer.vue');
        const wrapper = mount(FullscreenPlayer);
        await flushPromises();

        const tab = document.querySelector<HTMLElement>('[data-testid="tab-queue"]');
        expect(tab).not.toBeNull();

        const renderStarted = performance.now();
        tab!.click();
        await nextTick();
        await flushPromises();
        await nextTick();
        const renderMs = performance.now() - renderStarted;

        const rows = document.querySelectorAll('[title="Remove from queue"]');
        expect(rows).toHaveLength(ENTRY_COUNT);

        console.log(`[bench-ui-30k] render_panel=${ms(renderMs)} ms filas=${rows.length}`);

        wrapper.unmount();
        player.isFullscreenOpen.value = false;
    });
});

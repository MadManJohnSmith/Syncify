/**
 * QA WP-16 (PL-28, PL-31/X-22, PL-32, PL-35, PL-54, PL-56): reproductor de
 * pantalla completa.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick, ref } from 'vue'

const player = {
    current: ref<{ id: number; title: string; artist: string } | null>(null),
    isPlaying: ref(false),
    positionSec: ref(30),
    durationSec: ref(120),
    volume: ref(0.5),
    muted: ref(false),
    queue: ref<Array<{ entryId: string; trackId: number; track: { id: number; title: string; artist: string } }>>([]),
    playbackStatus: ref('paused'),
    playbackStatusDetail: ref<string | null>(null),
    isFullscreenOpen: ref(false),
    closeFullscreen: vi.fn(),
    seek: vi.fn(),
    setVolume: vi.fn(),
    setMuted: vi.fn(),
    removeEntry: vi.fn(),
    moveEntry: vi.fn(),
    playEntryNow: vi.fn(),
};

vi.mock('@/composables/usePlayer', () => ({ usePlayer: () => player }));
vi.mock('@/api/tauri', () => ({ invokeCommand: vi.fn(async () => null) }));

import FullscreenPlayer from '@/components/player/FullscreenPlayer.vue'
import SeekBar from '@/components/ui/SeekBar.vue'

const entry = (id: number) => ({ entryId: `e${id}`, trackId: id, track: { id, title: `Song ${id}`, artist: 'X' } });

async function paint(): Promise<void> {
    await flushPromises();
    await nextTick();
}

function el<T extends HTMLElement = HTMLElement>(testid: string): T {
    return document.querySelector<T>(`[data-testid="${testid}"]`)!;
}

function press(target: Element, key: string, init: KeyboardEventInit = {}): void {
    target.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init }));
}

let wrapper: ReturnType<typeof mount> | null = null;

async function open(): Promise<void> {
    player.isFullscreenOpen.value = true;
    wrapper = mount(FullscreenPlayer, { attachTo: document.body });
    await paint();
}

beforeEach(() => {
    vi.clearAllMocks();
    player.current.value = { id: 1, title: 'One', artist: 'X' };
    player.queue.value = [entry(2), entry(3)];
    player.playbackStatus.value = 'paused';
    player.muted.value = false;
});

afterEach(() => {
    wrapper?.unmount();
    wrapper = null;
    document.body.innerHTML = '';
});

describe('X-22 / PL-31: Escape atiende a la capa de arriba', () => {
    it('sin nada encima cierra el reproductor', async () => {
        await open();
        press(el('fullscreen-player'), 'Escape');
        expect(player.closeFullscreen).toHaveBeenCalledTimes(1);
    });

    it.each([
        ['otro modal', '<div aria-modal="true"></div>'],
        ['un menú', '<div role="menu"></div>'],
    ])('con %s encima no se cierra', async (_name, layer) => {
        await open();
        document.body.insertAdjacentHTML('beforeend', layer);
        press(el('fullscreen-player'), 'Escape');
        expect(player.closeFullscreen).not.toHaveBeenCalled();
    });

    it.each([
        ['display: none (v-show)', '<div role="menu" style="display: none"></div>'],
        ['un ancestro oculto', '<div style="display: none"><div role="menu"></div></div>'],
        ['hidden', '<div role="menu" hidden></div>'],
        ['visibility: hidden', '<div role="menu" style="visibility: hidden"></div>'],
    ])('un menú oculto con %s no retiene el Escape', async (_name, layer) => {
        await open();
        document.body.insertAdjacentHTML('beforeend', layer);
        press(el('fullscreen-player'), 'Escape');
        expect(player.closeFullscreen).toHaveBeenCalledTimes(1);
    });

    it('respeta un Escape ya atendido y sale primero de un campo de texto', async () => {
        await open();
        const handled = new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true });
        handled.preventDefault();
        el('fullscreen-player').dispatchEvent(handled);
        const input = document.createElement('input');
        el('fullscreen-player').appendChild(input);
        input.focus();
        press(input, 'Escape');
        expect(document.activeElement).not.toBe(input);
        expect(player.closeFullscreen).not.toHaveBeenCalled();
    });
});

describe('PL-28: estado del botón principal', () => {
    it.each(['loading', 'error', 'unavailable'])('refleja «%s»', async (status) => {
        player.playbackStatus.value = status;
        await open();
        expect(el('fullscreen-toggle').dataset.status).toBe(status);
        expect(el('fullscreen-toggle').querySelector('.animate-spin') !== null).toBe(status === 'loading');
    });
});

describe('PL-35: nada sonando', () => {
    it('ofrece ir a la biblioteca y desactiva el transporte', async () => {
        player.current.value = null;
        player.queue.value = [];
        await open();
        expect(el('fullscreen-nothing-playing')).not.toBeNull();
        for (const id of ['fullscreen-prev', 'fullscreen-toggle', 'fullscreen-next']) {
            expect(el<HTMLButtonElement>(id).disabled).toBe(true);
        }
    });
});

describe('PL-32: volumen en silencio', () => {
    it('arrastrar quita el silencio y solo guarda al soltar', async () => {
        player.muted.value = true;
        await open();
        const slider = el<HTMLInputElement>('fullscreen-volume');
        slider.value = '0.7';
        slider.dispatchEvent(new Event('input'));
        expect(player.setVolume).toHaveBeenLastCalledWith(0.7, { persist: false });
        expect(player.setMuted).toHaveBeenCalledWith(false);
        slider.dispatchEvent(new Event('change'));
        expect(player.setVolume).toHaveBeenLastCalledWith(0.7);
    });
});

describe('PL-54: barra de avance', () => {
    it('busca al soltar, no en cada paso del arrastre', async () => {
        const bar = mount(SeekBar, { props: { value: 30, max: 120 } });
        const slider = bar.get('input');
        const input = slider.element;
        input.value = '60';
        await slider.trigger('input');
        await bar.setProps({ value: 31 });
        expect(input.value).toBe('60');
        expect(bar.emitted('seek')).toBeUndefined();
        await slider.trigger('change');
        expect(bar.emitted('seek')).toEqual([[60]]);
    });

    it('soltar sin «change» libera el mando', async () => {
        vi.useFakeTimers();
        const bar = mount(SeekBar, { props: { value: 30, max: 120 } });
        const slider = bar.get('input');
        slider.element.value = '60';
        await slider.trigger('input');
        await slider.trigger('pointerup');
        vi.runAllTimers();
        await bar.setProps({ value: 41 });
        expect(slider.element.value).toBe('41');
        expect(bar.emitted('seek')).toBeUndefined();
        vi.useRealTimers();
    });

    it('las flechas saltan 5 segundos', async () => {
        const bar = mount(SeekBar, { props: { value: 30, max: 120 } });
        await bar.get('input').trigger('keydown', { key: 'ArrowRight' });
        await bar.get('input').trigger('keydown', { key: 'ArrowLeft' });
        expect(bar.emitted('seek')).toEqual([[35], [25]]);
    });
});

describe('PL-56: la cola se maneja con el teclado', () => {
    it('Enter reproduce, Espacio selecciona, Supr quita y Alt+flecha reordena', async () => {
        await open();
        el('tab-queue').click();
        await paint();
        const row = el('queue-row');
        expect(row.getAttribute('tabindex')).toBe('0');
        press(row, 'Enter');
        expect(player.playEntryNow).toHaveBeenCalledWith('e2');
        press(row, ' ');
        await nextTick();
        expect(row.getAttribute('aria-selected')).toBe('true');
        press(row, 'Delete');
        expect(player.removeEntry).toHaveBeenCalledWith('e2');
        press(row, 'ArrowDown', { altKey: true });
        expect(player.moveEntry).toHaveBeenCalledWith('e2', 1);
    });
});

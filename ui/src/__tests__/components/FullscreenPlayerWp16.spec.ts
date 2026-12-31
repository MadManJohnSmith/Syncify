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
    shuffle: ref(false),
    repeat: ref<'off' | 'one' | 'all'>('off'),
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
    player.shuffle.value = false;
    player.repeat.value = 'off';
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

describe('ARIA semantics & SeekBar step (WCAG 2.2 SC 4.1.2)', () => {
    it('SeekBar uses step="1" and formats aria-valuetext as mm:ss of mm:ss', () => {
        const bar = mount(SeekBar, { props: { value: 30, max: 120 } });
        const input = bar.get('input');
        expect(input.attributes('step')).toBe('1');
        expect(input.attributes('aria-valuetext')).toBe('0:30 of 2:00');
    });

    it('exposes dialog, tablist/tab/tabpanel, toggle states, and accessible names', async () => {
        await open();
        const dialog = el('fullscreen-player');
        expect(dialog.getAttribute('role')).toBe('dialog');
        expect(dialog.getAttribute('aria-modal')).toBe('true');
        expect(dialog.getAttribute('aria-label')).toBeTruthy();

        const tablist = document.querySelector('[role="tablist"]');
        expect(tablist).not.toBeNull();
        expect(el('tab-lyrics').getAttribute('role')).toBe('tab');
        expect(el('tab-lyrics').getAttribute('aria-selected')).toBe('true');
        expect(el('panel-lyrics').getAttribute('role')).toBe('tabpanel');
        expect(el('panel-lyrics').getAttribute('aria-labelledby')).toBe('fullscreen-player-tab-lyrics');

        el('tab-metadata').click();
        await paint();
        expect(el('tab-metadata').getAttribute('aria-selected')).toBe('true');
        expect(el('panel-metadata').getAttribute('role')).toBe('tabpanel');
        expect(el('panel-metadata').getAttribute('aria-labelledby')).toBe('fullscreen-player-tab-metadata');

        el('tab-queue').click();
        await paint();
        expect(el('tab-queue').getAttribute('aria-selected')).toBe('true');
        expect(el('panel-queue').getAttribute('role')).toBe('tabpanel');
        expect(el('panel-queue').getAttribute('aria-labelledby')).toBe('fullscreen-player-tab-queue');

        // Refresh lyrics & remove from queue buttons have accessible names
        expect(document.querySelector('button[aria-label="Refresh lyrics"]')).not.toBeNull();
        expect(document.querySelector('button[aria-label="Remove from queue"]')).not.toBeNull();

        // Shuffle, Repeat, and Mute expose pressed states and dynamic labels
        const shuffleBtn = el('fullscreen-shuffle');
        expect(shuffleBtn.getAttribute('aria-pressed')).toBe('false');
        player.shuffle.value = true;
        await nextTick();
        expect(shuffleBtn.getAttribute('aria-pressed')).toBe('true');

        const repeatBtn = el('fullscreen-repeat');
        expect(repeatBtn.getAttribute('aria-label')).toBe('Repeat mode: off');
        player.repeat.value = 'one';
        await nextTick();
        expect(repeatBtn.getAttribute('aria-label')).toBe('Repeat mode: one track');
        player.repeat.value = 'all';
        await nextTick();
        expect(repeatBtn.getAttribute('aria-label')).toBe('Repeat mode: all');

        const muteBtn = el('fullscreen-mute');
        expect(muteBtn.getAttribute('aria-pressed')).toBe('false');
        expect(muteBtn.getAttribute('aria-label')).toBe('Mute');
        player.muted.value = true;
        await nextTick();
        expect(muteBtn.getAttribute('aria-pressed')).toBe('true');
        expect(muteBtn.getAttribute('aria-label')).toBe('Unmute');
    });
});

describe('FullscreenPlayer output device switcher', () => {
    it('refreshes devices on open, switches output, and Escape closes only the popover without closing FullscreenPlayer', async () => {
        const { invokeCommand } = await import('@/api/tauri');
        const mockCmd = vi.mocked(invokeCommand);
        const listState = {
            devices: [
                { id: 'alsa:default', name: 'Built-in Speakers', is_default: true },
                { id: 'alsa:headphones', name: 'Sony WH-1000XM5', is_default: false },
            ],
            selected_device_id: null,
            selected_device_name: null,
            active_device_id: 'alsa:default',
            active_device_name: 'Built-in Speakers',
            using_default: true,
            fallback_reason: null,
        };
        const switchedState = {
            devices: listState.devices,
            selected_device_id: 'alsa:headphones',
            selected_device_name: 'Sony WH-1000XM5',
            active_device_id: 'alsa:headphones',
            active_device_name: 'Sony WH-1000XM5',
            using_default: false,
            fallback_reason: null,
        };
        mockCmd.mockImplementation(async (cmd) => {
            if (cmd === 'player_list_output_devices') return listState;
            if (cmd === 'player_set_output_device') return switchedState;
            return null;
        });

        await open();
        const trigger = el('fullscreen-output-device-trigger');
        expect(trigger).not.toBeNull();
        expect(trigger.getAttribute('aria-expanded')).toBe('false');

        trigger.click();
        await paint();

        expect(mockCmd).toHaveBeenCalledWith('player_list_output_devices');
        const popover = el('fullscreen-output-device-popover');
        expect(popover).not.toBeNull();
        expect(popover.getAttribute('role')).toBe('menu');

        // Pressing Escape inside the open popover closes only the popover, not FullscreenPlayer
        press(popover, 'Escape');
        await paint();
        expect(document.querySelector('[data-testid="fullscreen-output-device-popover"]')).toBeNull();
        expect(player.closeFullscreen).not.toHaveBeenCalled();
        expect(document.activeElement).toBe(trigger);

        // Reopen and switch to headphones
        trigger.click();
        await paint();
        el('output-option-alsa:headphones').click();
        await paint();

        expect(mockCmd).toHaveBeenCalledWith('player_set_output_device', { deviceId: 'alsa:headphones' });
        expect(document.querySelector('[data-testid="fullscreen-output-device-popover"]')).toBeNull();
        expect(trigger.getAttribute('aria-label')).toBe('Audio output: Sony WH-1000XM5 (custom device)');
    });
});

describe('Playback clock isolation (FullscreenPlayer)', () => {
    it('does not re-render FullscreenPlayer or its overlay Transition across 20 playback ticks while updating clock and SeekBar', async () => {
        player.isFullscreenOpen.value = true;
        player.positionSec.value = 30;
        player.durationSec.value = 120;

        let rootUpdates = 0;
        let transitionUpdates = 0;
        wrapper = mount(FullscreenPlayer, {
            attachTo: document.body,
            global: {
                mixins: [{
                    updated() {
                        const type = this.$?.type as { name?: string; __name?: string } | undefined;
                        if (type === FullscreenPlayer || type?.__name === 'FullscreenPlayer') {
                            rootUpdates += 1;
                        } else if (type?.name === 'Transition' || type?.__name === 'transition' || type?.name === 'transition') {
                            transitionUpdates += 1;
                        }
                    },
                }],
            },
        });
        await paint();
        rootUpdates = 0;
        transitionUpdates = 0;

        for (let i = 1; i <= 20; i += 1) {
            player.positionSec.value = 30 + i * 0.25;
            await nextTick();
        }

        expect(rootUpdates).toBe(0);
        expect(transitionUpdates).toBe(0);
        expect(wrapper.findComponent(SeekBar).props('value')).toBe(35);
        expect(document.body.textContent).toContain('0:35');
    });
});

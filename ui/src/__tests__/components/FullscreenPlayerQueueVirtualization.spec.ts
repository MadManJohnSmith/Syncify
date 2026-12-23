/**
 * #614 — el panel de cola de FullscreenPlayer no puede montar una fila por
 * cada entrada pendiente. Con 30 000 pendientes el DOM tenía 30 000 filas
 * (cada una con portada, título, artista y botón de quitar); el estado de la
 * cola ya era barato. La ventana virtual del kernel compartido
 * (`useVirtualWindow`, ADR-0025) decide qué filas se montan y cada fila
 * conserva su índice ABSOLUTO en la cola para quitar, reordenar y saltar.
 */
import { describe, it, expect, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import { nextTick } from 'vue';
import FullscreenPlayer from '@/components/player/FullscreenPlayer.vue';
import { usePlayer, type PlaybackQueueEntry } from '@/composables/usePlayer';

const ENTRY_COUNT = 30_000;
const ROW_HEIGHT = 56;
const OVERSCAN = 10;
const VIEWPORT_HEIGHT = 480;

/** Entrada sintética con proyección: el panel no tiene que pedir metadata. */
function entries(count: number): PlaybackQueueEntry[] {
  return Array.from({ length: count }, (_, index) => ({
    entryId: `entry-${String(index).padStart(5, '0')}`,
    trackId: index + 1,
    track: {
      id: index + 1,
      title: `Track ${index + 1}`,
      artist: `Artist ${index + 1}`,
      album: null,
      coverUrl: null,
    },
  }));
}

function queueRows(): HTMLElement[] {
  return Array.from(document.querySelectorAll<HTMLElement>('[data-testid="queue-row"]'));
}

function removeButtons(): HTMLElement[] {
  return Array.from(document.querySelectorAll<HTMLElement>('[title="Remove from queue"]'));
}

function rowAt(absoluteIndex: number): HTMLElement | null {
  return document.querySelector<HTMLElement>(`[data-testid="queue-row"][data-absolute-index="${absoluteIndex}"]`);
}

async function paint(): Promise<void> {
  await flushPromises();
  await nextTick();
}

/** Monta el reproductor con la pestaña de cola activa y las entradas dadas. */
async function mountQueuePanel(list: PlaybackQueueEntry[]) {
  const player = usePlayer();
  player.queue.value = list;
  player.current.value = null;
  player.isFullscreenOpen.value = true;

  const wrapper = mount(FullscreenPlayer, { attachTo: document.body });
  await paint();

  const tab = document.querySelector<HTMLElement>('[data-testid="tab-queue"]');
  expect(tab).not.toBeNull();
  tab!.click();
  await paint();
  return { player, wrapper };
}

/** Coloca el scroll del contenedor en una fila y deja correr el evento. */
async function scrollToIndex(absoluteIndex: number): Promise<void> {
  const container = document.querySelector<HTMLElement>('[data-testid="queue-scroll"]');
  expect(container).not.toBeNull();
  container!.scrollTop = absoluteIndex * ROW_HEIGHT;
  container!.dispatchEvent(new Event('scroll'));
  await paint();
}

// El render de 30k filas sin virtualizar tarda ~78 s en jsdom: este margen deja
// que el test falle por la aserción de filas, no por el timeout de Vitest.
describe('FullscreenPlayer — cola virtualizada con 30k pendientes (#614)', { timeout: 180_000 }, () => {
  beforeEach(() => {
    const player = usePlayer();
    player.queue.value = [];
    player.current.value = null;
    player.closeFullscreen();
  });

  it('monta una ventana acotada de filas en vez de una por entrada pendiente', async () => {
    const { wrapper } = await mountQueuePanel(entries(ENTRY_COUNT));

    const buttons = removeButtons();
    expect(buttons.length).toBeGreaterThan(0);
    expect(buttons.length).toBeLessThan(200);

    // El resto de la lista vive en el spacer: 30k × 56 px.
    const spacer = document.querySelector<HTMLElement>('[data-testid="queue-spacer"]');
    expect(spacer).not.toBeNull();
    expect(spacer!.style.height).toBe(`${ENTRY_COUNT * ROW_HEIGHT}px`);

    // Cada fila montada sigue llevando su índice real en la cola.
    const indexes = queueRows().map((row) => Number(row.dataset.absoluteIndex));
    expect(indexes[0]).toBe(0);
    expect(indexes).toEqual(Array.from({ length: indexes.length }, (_, i) => i));

    wrapper.unmount();
  });

  it.each([
    { index: 10_000, label: '10001' },
    { index: ENTRY_COUNT - 1, label: '30000' },
  ])('salta a una entrada lejana sin montar la lista entera: $index', async ({ index, label }) => {
    const { wrapper } = await mountQueuePanel(entries(ENTRY_COUNT));

    await scrollToIndex(index);

    const target = rowAt(index);
    expect(target).not.toBeNull();
    expect(target!.textContent).toContain(label);
    expect(target!.textContent).toContain(`Track ${label}`);
    expect(queueRows().length).toBeLessThan(200);

    wrapper.unmount();
  });

  it('al volver a la pestaña de cola vuelve a empezar por la primera fila', async () => {
    const { wrapper } = await mountQueuePanel(entries(ENTRY_COUNT));

    await scrollToIndex(10_000);
    expect(Number(queueRows()[0].dataset.absoluteIndex)).toBe(10_000 - OVERSCAN);

    document.querySelector<HTMLElement>('[data-testid="tab-lyrics"]')!.click();
    await paint();
    document.querySelector<HTMLElement>('[data-testid="tab-queue"]')!.click();
    await paint();

    const rows = queueRows();
    expect(rows.length).toBeGreaterThan(0);
    expect(Number(rows[0].dataset.absoluteIndex)).toBe(0);
    expect(rows[0].textContent).toContain('1');

    wrapper.unmount();
  });

  it('quita la entrada correcta usando su índice absoluto', async () => {
    const { player, wrapper } = await mountQueuePanel(entries(ENTRY_COUNT));

    const target = 10_000;
    await scrollToIndex(target);

    const targetRow = rowAt(target);
    expect(targetRow).not.toBeNull();
    const remove = targetRow!.querySelector<HTMLElement>('[title="Remove from queue"]');
    expect(remove).not.toBeNull();
    remove!.click();
    await paint();

    expect(player.queue.value).toHaveLength(ENTRY_COUNT - 1);
    // La entrada 10 000 desaparece; la que estaba en 10 001 ocupa su sitio.
    expect(player.queue.value[target]?.entryId).toBe('entry-10001');
    expect(rowAt(target)).not.toBeNull();
    expect(rowAt(target)!.textContent).toContain('Track 10002');

    wrapper.unmount();
  });

  it('#57: Ctrl+clic selecciona y la barra quita las seleccionadas; vaciar deja la cola en cero', async () => {
    const { player, wrapper } = await mountQueuePanel(entries(20));

    rowAt(2)!.dispatchEvent(new MouseEvent('click', { bubbles: true, ctrlKey: true }));
    rowAt(5)!.dispatchEvent(new MouseEvent('click', { bubbles: true, ctrlKey: true }));
    await paint();
    expect(document.querySelector('[data-testid="queue-selection-bar"]')?.textContent).toContain('2 selected');

    document.querySelector<HTMLElement>('[data-testid="queue-selection-remove"]')!.click();
    await paint();
    expect(player.queue.value).toHaveLength(18);
    expect(player.queue.value.some(e => e.entryId === 'entry-00002' || e.entryId === 'entry-00005')).toBe(false);

    document.querySelector<HTMLElement>('[data-testid="queue-clear"]')!.click();
    await paint();
    expect(player.queue.value).toHaveLength(0);

    wrapper.unmount();
  });
});

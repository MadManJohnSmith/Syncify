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

  it('al hacer scroll aparecen las filas de esa zona con su índice absoluto', async () => {
    const { wrapper } = await mountQueuePanel(entries(ENTRY_COUNT));

    const target = 10_000;
    await scrollToIndex(target);

    const rows = queueRows();
    expect(rows.length).toBeGreaterThan(0);
    expect(rows.length).toBeLessThan(200);

    const first = Math.floor(target - OVERSCAN);
    expect(Number(rows[0].dataset.absoluteIndex)).toBe(first);
    expect(rows.map((row) => Number(row.dataset.absoluteIndex))).toEqual(
      Array.from({ length: rows.length }, (_, i) => first + i),
    );

    const targetRow = rowAt(target);
    expect(targetRow).not.toBeNull();
    expect(targetRow!.textContent).toContain('10001');
    expect(targetRow!.textContent).toContain('Track 10001');

    wrapper.unmount();
  });

  it('salta a una entrada lejana sin montar la lista entera', async () => {
    const { wrapper } = await mountQueuePanel(entries(ENTRY_COUNT));

    await scrollToIndex(ENTRY_COUNT - 1);

    const last = rowAt(ENTRY_COUNT - 1);
    expect(last).not.toBeNull();
    expect(last!.textContent).toContain('30000');
    expect(last!.textContent).toContain('Track 30000');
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

  it('reordena con drag-and-drop entre índices absolutos de la ventana', async () => {
    const { player, wrapper } = await mountQueuePanel(entries(ENTRY_COUNT));

    const from = 10_000;
    const to = 10_003;
    await scrollToIndex(from);

    const source = rowAt(from);
    const target = rowAt(to);
    expect(source).not.toBeNull();
    expect(target).not.toBeNull();

    source!.dispatchEvent(new Event('dragstart'));
    target!.dispatchEvent(new Event('drop'));
    await paint();

    // La entrada 10 000 se coloca en 10 003; el resto se desplaza una posición.
    expect(player.queue.value).toHaveLength(ENTRY_COUNT);
    expect(player.queue.value[to]?.entryId).toBe('entry-10000');
    expect(player.queue.value[from]?.entryId).toBe('entry-10001');
    expect(rowAt(to)).not.toBeNull();
    expect(rowAt(to)!.textContent).toContain('Track 10001');

    wrapper.unmount();
  });
});

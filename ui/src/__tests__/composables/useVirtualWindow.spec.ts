/**
 * useVirtualWindow.spec.ts — caracterización del kernel de ventana virtual
 * (ADR-0025, decisión 1: paridad estricta).
 *
 * Congela el comportamiento exacto de las tres configuraciones que hoy usan
 * LibraryView, MetadataView y DownloadsView: índices de ventana, altura total
 * con/sin footer, throttle de scroll sí/no, reset sí/no y overscan. Si una
 * vista real se desvía de lo que aquí se exige, gana la vista: corregir el
 * test, no la vista.
 */
import { describe, it, expect, vi, afterEach } from 'vitest';
import { computed, effectScope, nextTick, ref } from 'vue';
import { useVirtualWindow } from '@/composables/useVirtualWindow';

interface Row {
    id: number;
}

function rows(n: number): Row[] {
    return Array.from({ length: n }, (_, i) => ({ id: i + 1 }));
}

/** Contenedor de scroll simulado: jsdom no hace layout, se fijan las medidas. */
function makeScroller(measures: { scrollHeight?: number; clientHeight?: number; scrollTop?: number } = {}) {
    const el = document.createElement('div');
    Object.defineProperty(el, 'scrollHeight', { value: measures.scrollHeight ?? 0, configurable: true });
    Object.defineProperty(el, 'clientHeight', { value: measures.clientHeight ?? 0, configurable: true });
    Object.defineProperty(el, 'scrollTop', { value: measures.scrollTop ?? 0, writable: true, configurable: true });
    return el;
}

/** Enlaza el contenedor y registra el handler, igual que `ref` + `@scroll` en el template. */
function bindScroller(
    w: ReturnType<typeof useVirtualWindow>,
    measures: { scrollHeight?: number; clientHeight?: number; scrollTop?: number } = {}
) {
    const el = makeScroller(measures);
    el.addEventListener('scroll', w.handleScroll);
    w.containerRef.value = el;
    return el;
}

function scroll(el: HTMLElement) {
    el.dispatchEvent(new Event('scroll'));
}

// Configs congeladas por vista. LibraryView pasa además el footer como getter
// (48 px solo cuando no hay más páginas) y el callback de loadMore.
const LIBRARY_BASE = { rowHeight: 56, overscan: 10, scrollThrottleMs: 120 } as const;
const METADATA_CONFIG = { rowHeight: 64, overscan: 5, emptyViewportHeight: 800 } as const;
const DOWNLOADS_CONFIG = { rowHeight: 60, overscan: 10, initialViewportHeight: 520, emptyViewportHeight: 520 } as const;

afterEach(() => {
    vi.useRealTimers();
});

describe('useVirtualWindow — LibraryView (56 px / overscan 10 / footer 48 / throttle 120)', () => {

    it.each([
        {
            name: 'ventana a media lista: scrollTop 1400 recorta 10 filas por lado',
            count: 100,
            scrollTop: 1400,
            start: 15, // floor(1400/56)=25, -10
            end: 50,   // ceil(2200/56)=40, +10
            extra: (w: ReturnType<typeof useVirtualWindow>, items: { value: Row[] }) => {
                expect(w.offsetY.value).toBe(15 * 56);
                expect((w.visibleItems.value as Row[]).map(r => r.id)).toEqual(items.value.slice(15, 50).map(r => r.id));
            },
        },
        {
            name: 'el overscan no baja de 0',
            count: 30,
            scrollTop: 100, // floor(100/56)=1, -10 → negativo
            start: 0,
            end: 27, // ceil(900/56)=17, +10 = 27 (aún sin recorte)
            extra: () => {},
        },
        {
            name: 'endIndex se recorta al total',
            count: 30,
            scrollTop: 800, // ceil(1600/56)=29, +10 = 39 → recortado al total
            start: 4,
            end: 30,
            extra: (w: ReturnType<typeof useVirtualWindow>) => {
                expect(w.visibleItems.value.length).toBe(26);
            },
        },
    ])('$name', ({ count, scrollTop, start, end, extra }) => {
        const items = ref(rows(count));
        const w = useVirtualWindow(items, { ...LIBRARY_BASE });

        w.scrollTop.value = scrollTop;
        expect(w.startIndex.value).toBe(start);
        expect(w.endIndex.value).toBe(end);
        extra(w, items);
    });

    it('altura total: 48 px de footer solo mientras no haya más páginas', async () => {
        const items = ref(rows(100));
        const hasMore = ref(true);
        const tracks = ref(rows(100));
        const w = useVirtualWindow(items, {
            ...LIBRARY_BASE,
            footerHeight: () => (!hasMore.value && tracks.value.length > 0 ? 48 : 0),
        });

        expect(w.totalHeight.value).toBe(100 * 56); // hasMore: sin footer
        hasMore.value = false;
        await nextTick();
        expect(w.totalHeight.value).toBe(100 * 56 + 48); // fin de lista: con footer
    });

    it('clientHeight 0 conserva la última medición del viewport (sin emptyViewportHeight)', () => {
        const items = ref(rows(100));
        const w = useVirtualWindow(items, { ...LIBRARY_BASE });
        const el = bindScroller(w, { scrollHeight: 5000, clientHeight: 600 });

        scroll(el);
        expect(w.viewportHeight.value).toBe(600);

        Object.defineProperty(el, 'clientHeight', { value: 0, configurable: true });
        scroll(el);
        expect(w.viewportHeight.value).toBe(600); // Library no repone el viewport
    });

    it('throttle 120 ms: primera medición inmediata y la siguiente por el corte, con scrollBottom medido dentro', () => {
        vi.useFakeTimers({ now: 1_000_000 });
        const items = ref(rows(100));
        const measured: number[] = [];
        const w = useVirtualWindow(items, { ...LIBRARY_BASE, onScrollMeasured: (sb) => measured.push(sb) });
        const el = bindScroller(w, { scrollHeight: 2000, clientHeight: 600, scrollTop: 1350 });

        // Primer evento: sin medición previa → leading call inmediata.
        scroll(el);
        expect(measured).toEqual([2000 - 1350 - 600]); // 50, bajo el umbral 300 de la vista

        // Ráfaga dentro de la ventana: una sola medición trailing pendiente.
        el.scrollTop = 1400;
        scroll(el);
        el.scrollTop = 1450;
        scroll(el);
        expect(measured.length).toBe(1);

        vi.advanceTimersByTime(119);
        expect(measured.length).toBe(1);
        vi.advanceTimersByTime(1);
        expect(measured.length).toBe(2);
        expect(measured[1]).toBe(2000 - 1450 - 600);
    });

    it('la posición reactiva se actualiza en cada evento aunque la medición se throttle', () => {
        vi.useFakeTimers({ now: 1_000_000 });
        const items = ref(rows(100));
        const w = useVirtualWindow(items, { ...LIBRARY_BASE, onScrollMeasured: () => {} });
        const el = bindScroller(w, { scrollHeight: 5000, clientHeight: 800, scrollTop: 0 });

        scroll(el); // leading
        el.scrollTop = 1400;
        scroll(el); // dentro del corte
        expect(w.scrollTop.value).toBe(1400);
        expect(w.startIndex.value).toBe(15);
        expect(w.endIndex.value).toBe(50);
    });

    it('el timer de throttle pendiente muere con el scope (paridad del onUnmounted de LibraryView)', () => {
        vi.useFakeTimers({ now: 1_000_000 });
        const items = ref(rows(100));
        const measured: number[] = [];
        const scope = effectScope();
        const w = scope.run(() =>
            useVirtualWindow(items, { ...LIBRARY_BASE, onScrollMeasured: (sb) => measured.push(sb) })
        )!;
        const el = bindScroller(w, { scrollHeight: 2000, clientHeight: 600, scrollTop: 0 });

        scroll(el); // leading
        scroll(el); // trailing pendiente
        scope.stop();
        vi.advanceTimersByTime(500);
        expect(measured.length).toBe(1); // el trailing se canceló
    });
});

describe('useVirtualWindow — MetadataView (64 px / overscan 5 / sin throttle / reset explícito)', () => {

    it('clientHeight 0 repone el viewport a 800 (emptyViewportHeight)', () => {
        const items = ref(rows(500));
        const w = useVirtualWindow(items, { ...METADATA_CONFIG });
        const el = bindScroller(w, { scrollHeight: 32000, clientHeight: 600 });

        scroll(el);
        expect(w.viewportHeight.value).toBe(600);

        Object.defineProperty(el, 'clientHeight', { value: 0, configurable: true });
        scroll(el);
        expect(w.viewportHeight.value).toBe(800);
    });

    it('reset() vuelve a cero el estado y el contenedor; sin contenedor no lanza', () => {
        const items = ref(rows(500));
        const w = useVirtualWindow(items, { ...METADATA_CONFIG });
        const el = bindScroller(w, { scrollHeight: 32000, clientHeight: 800, scrollTop: 0 });

        el.scrollTop = 1280;
        scroll(el);
        expect(w.scrollTop.value).toBe(1280);

        w.reset();
        expect(w.scrollTop.value).toBe(0);
        expect(el.scrollTop).toBe(0);
        expect(w.startIndex.value).toBe(0);

        // El watch de MetadataView puede disparar el reset con la lista vacía
        // (contenedor desmontado): no debe lanzar.
        w.containerRef.value = null;
        w.scrollTop.value = 999;
        expect(() => w.reset()).not.toThrow();
        expect(w.scrollTop.value).toBe(0);
    });
});

describe('useVirtualWindow — DownloadsView (60 px / overscan 10 / viewport 520 / sin reset)', () => {

    it('visibleItems son los mismos objetos del array (R11: sin clonar) y absoluteIndex se adjunta en la vista', () => {
        const items = ref(rows(1000));
        const w = useVirtualWindow(items, { ...DOWNLOADS_CONFIG });
        w.scrollTop.value = 3000;

        // La cola guarda datos planos: el kernel solo recorta, nunca envuelve.
        expect(w.visibleItems.value[0]).toBe(items.value[40]);

        // Patrón de DownloadsView: mapear la ventana adjuntando absoluteIndex.
        const visibleQueueItems = w.visibleItems.value.map((item, idx) => ({
            ...item,
            absoluteIndex: w.startIndex.value + idx,
        }));
        expect(visibleQueueItems.map(i => i.absoluteIndex)).toEqual(
            Array.from({ length: w.visibleItems.value.length }, (_, i) => 40 + i)
        );
    });

    it('cambiar la fuente NO resetea el scroll (el reset no es del kernel)', async () => {
        const items = ref(rows(1000));
        const w = useVirtualWindow(items, { ...DOWNLOADS_CONFIG });
        w.scrollTop.value = 3000;
        expect(w.startIndex.value).toBe(40);

        items.value = rows(50); // nuevo filtro/recorte: la vista decide si resetea
        await nextTick();
        expect(w.scrollTop.value).toBe(3000);
        expect(w.startIndex.value).toBe(40); // paridad: sin clamp superior
        expect(w.endIndex.value).toBe(50);   // recortado al nuevo total
        expect(w.totalHeight.value).toBe(50 * 60);
    });
});


describe('useVirtualWindow — L13 (#110): alturas reactivas y filas heterogéneas', () => {
    it('rowHeight como getter: el grid recalcula altura total y ventana al cambiar de columnas', async () => {
        const items = ref(rows(30));
        const rowHeight = ref(286);
        const w = useVirtualWindow(items, { rowHeight, overscan: 3, initialViewportHeight: 800 });

        expect(w.totalHeight.value).toBe(30 * 286);
        expect(w.endIndex.value).toBe(Math.ceil(800 / 286) + 3);

        rowHeight.value = 180; // más columnas → filas más bajas
        await nextTick();
        expect(w.totalHeight.value).toBe(30 * 180);
        expect(w.endIndex.value).toBe(Math.ceil(800 / 180) + 3);
    });

    it('rowHeightFor: cabeceras de 64 px y pistas de 52 px con prefijos acumulados', () => {
        const items = ref([
            { kind: 'header' }, { kind: 'track' }, { kind: 'track' }, { kind: 'header' },
        ]);
        const heights = [64, 52, 52, 64];
        const w = useVirtualWindow(items, {
            rowHeight: 52,
            rowHeightFor: (index) => heights[index],
            overscan: 0,
            initialViewportHeight: 100,
        });

        // offsets: [0, 64, 116, 168, 232]
        expect(w.totalHeight.value).toBe(232);

        w.scrollTop.value = 100; // dentro del primer tramo de pistas
        expect(w.startIndex.value).toBe(1); // fila 1: offset 64 <= 100
        expect(w.endIndex.value).toBe(4);   // fila 3 cruza 200 → entra completa
        expect(w.offsetY.value).toBe(64);
        expect(w.visibleItems.value.map(item => item.kind)).toEqual(['track', 'track', 'header']);
    });

    it('rowHeightFor con overscan recorta por ambos lados y no baja de 0', () => {
        const items = ref(rows(10));
        const w = useVirtualWindow(items, {
            rowHeight: 50,
            rowHeightFor: () => 50,
            overscan: 2,
            initialViewportHeight: 100,
        });

        w.scrollTop.value = 250;
        expect(w.startIndex.value).toBe(3); // floor(250/50)=5, -2
        expect(w.endIndex.value).toBe(10);  // indexAt(350)=7 → +1 +2 (tope 10)
        expect(w.offsetY.value).toBe(150);
    });

    it('rowHeightFor con footer reactivo mantiene la altura total de la vista agrupada', async () => {
        const items = ref([{ kind: 'header' }, { kind: 'track' }]);
        const hasMore = ref(true);
        const w = useVirtualWindow(items, {
            rowHeight: 52,
            rowHeightFor: (index) => (index === 0 ? 64 : 52),
            overscan: 0,
            footerHeight: () => (hasMore.value ? 0 : 48),
        });

        expect(w.totalHeight.value).toBe(116);
        hasMore.value = false;
        await nextTick();
        expect(w.totalHeight.value).toBe(164);
    });
});

describe('useVirtualWindow — #11 (pruebas v0.6.6): la lista encoge sin evento scroll', () => {
    it('si la recarga deja menos filas y el navegador recorta el scroll en silencio, la ventana vuelve a tener filas', async () => {
        const items = ref(rows(1000));
        const onScrollMeasured = vi.fn();
        const scope = effectScope();
        const w = scope.run(() => useVirtualWindow(items, { rowHeight: 50, overscan: 2, onScrollMeasured }))!;
        const el = bindScroller(w, { clientHeight: 500, scrollTop: 40_000 });
        el.dispatchEvent(new Event('scroll'));
        expect(w.visibleItems.value[0].id).toBeGreaterThan(700);

        // Recarga silenciosa a la primera página: el contenedor recorta a su máximo
        // (100 filas × 50 − 500 de viewport) y WebKitGTK no emite `scroll`.
        el.scrollTop = 4_500;
        items.value = rows(100);
        await nextTick();
        await nextTick();

        expect(w.scrollTop.value).toBe(4_500);
        expect(w.visibleItems.value.length).toBeGreaterThan(0);
        expect(w.visibleItems.value[w.visibleItems.value.length - 1].id).toBe(100);
        expect(onScrollMeasured).toHaveBeenCalled();
        scope.stop();
    });

    it('oculto (clientHeight 0, KeepAlive desactivado) no toca la posición guardada', async () => {
        const items = ref(rows(1000));
        const scope = effectScope();
        const w = scope.run(() => useVirtualWindow(items, { rowHeight: 50, overscan: 2 }))!;
        const el = bindScroller(w, { clientHeight: 500, scrollTop: 10_000 });
        el.dispatchEvent(new Event('scroll'));
        Object.defineProperty(el, 'clientHeight', { value: 0, configurable: true });
        el.scrollTop = 0;
        items.value = rows(999);
        await nextTick();
        await nextTick();
        expect(w.scrollTop.value).toBe(10_000);
        scope.stop();
    });
});

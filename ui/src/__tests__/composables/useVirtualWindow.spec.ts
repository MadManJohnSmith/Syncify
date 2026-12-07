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
import { describe, it, expect } from 'vitest';
import { nextTick, ref } from 'vue';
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

describe('useVirtualWindow — LibraryView (56 px / overscan 10 / footer 48 / throttle 120)', () => {
    it('ventana a media lista: scrollTop 1400 recorta 10 filas por lado', () => {
        const items = ref(rows(100));
        const w = useVirtualWindow(items, { ...LIBRARY_BASE });

        w.scrollTop.value = 1400;
        expect(w.startIndex.value).toBe(15); // floor(1400/56)=25, -10
        expect(w.endIndex.value).toBe(50);   // ceil(2200/56)=40, +10
        expect(w.offsetY.value).toBe(15 * 56);
        expect(w.visibleItems.value.map(r => r.id)).toEqual(items.value.slice(15, 50).map(r => r.id));
    });

    it('el overscan no baja de 0 y endIndex se recorta al total', () => {
        const items = ref(rows(30));
        const w = useVirtualWindow(items, { ...LIBRARY_BASE });

        w.scrollTop.value = 100; // floor(100/56)=1, -10 → negativo
        expect(w.startIndex.value).toBe(0);
        expect(w.endIndex.value).toBe(27); // ceil(900/56)=17, +10 = 27 (aún sin recorte)

        w.scrollTop.value = 800; // ceil(1600/56)=29, +10 = 39 → recortado al total
        expect(w.startIndex.value).toBe(4);
        expect(w.endIndex.value).toBe(30);
        expect(w.visibleItems.value.length).toBe(26);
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
});

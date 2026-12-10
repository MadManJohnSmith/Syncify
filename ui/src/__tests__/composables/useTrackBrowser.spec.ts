/**
 * useTrackBrowser.spec.ts — caracterización del composable de navegador de
 * pistas (ADR-0025, decisiones 2 y 3: paridad estricta con lo que hoy viven
 * LibraryView y MetadataView).
 *
 * Congela: paginación offset/has_more de la fuente declarada (y su cambio en
 * caliente), la página fija de MetadataView, la búsqueda FTS con query
 * prefijado y loadMore, la aplicación del mapeo inyectado y la selección por
 * ids con la semántica exacta de MetadataView. Si un test exige algo que la
 * vista real no hace, gana la vista: corregir el test, no la vista.
 */
import { describe, it, expect, vi, afterEach } from 'vitest';
import { useTrackBrowser, toFtsPrefixQuery } from '@/composables/useTrackBrowser';
import type { BrowserSourcePage } from '@/composables/useTrackBrowser';

interface Item {
    id: number;
    name: string;
}

interface Row {
    id: number;
    label: string;
}

function items(...ids: number[]): Item[] {
    return ids.map(id => ({ id, name: `item-${id}` }));
}

function mapRow(item: Item, index: number): Row {
    return { id: item.id, label: `${item.name}#${index}` };
}

function page(ids: number[], total: number, offset: number, hasMore: boolean): BrowserSourcePage<Item> {
    return { tracks: items(...ids), total, offset, has_more: hasMore };
}

afterEach(() => {
    vi.restoreAllMocks();
});

describe('useTrackBrowser — fuente paginada (LibraryView: PAGE_SIZE 100)', () => {
    it('load pide la página 0 con el pageSize declarado, mapea y registra total/hasMore/offset', async () => {
        const source = vi.fn(async (offset: number, limit: number) => {
            expect([offset, limit]).toEqual([0, 100]);
            return page([1, 2, 3], 250, 0, true);
        });
        const browser = useTrackBrowser<Item, Row>({ source: { kind: 'paged', load: source }, mapRow, pageSize: 100 });

        expect(browser.isLoading.value).toBe(false);
        const loading = browser.load();
        expect(browser.isLoading.value).toBe(true); // se enciende antes del await
        await loading;

        expect(source).toHaveBeenCalledTimes(1);
        expect(browser.rows.value.map(r => r.id)).toEqual([1, 2, 3]);
        expect(browser.rows.value[0].label).toBe('item-1#0'); // mapeo con índice de página
        expect(browser.total.value).toBe(250);
        expect(browser.hasMore.value).toBe(true);
        expect(browser.currentOffset.value).toBe(3); // page.offset + tracks.length
        expect(browser.isLoading.value).toBe(false);
        expect(browser.loadError.value).toBeNull();
    });

    it('loadMore solo avanza con hasMore y fuera de una carga; añade al MISMO array (invariante del prefijo ordenado)', async () => {
        const source = vi.fn(async (offset: number) =>
            offset === 0 ? page([1, 2], 4, 0, true) : page([3, 4], 4, 2, false)
        );
        const browser = useTrackBrowser<Item, Row>({ source: { kind: 'paged', load: source }, mapRow, pageSize: 100 });
        await browser.load();

        // Guardas: sin hasMore o con carga en vuelo no se pide página.
        browser.hasMore.value = false;
        await browser.loadMore();
        expect(source).toHaveBeenCalledTimes(1);
        browser.hasMore.value = true;
        browser.isLoadingMore.value = true;
        await browser.loadMore();
        expect(source).toHaveBeenCalledTimes(1);
        browser.isLoadingMore.value = false;

        const sameArray = browser.rows.value;
        await browser.loadMore();

        expect(source).toHaveBeenLastCalledWith(2, 100);
        expect(browser.rows.value).toBe(sameArray); // push en sitio: la identidad prueba el append
        expect(browser.rows.value.map(r => r.id)).toEqual([1, 2, 3, 4]);
        expect(browser.pageAppendCount.value).toBe(1);
        expect(browser.currentOffset.value).toBe(4);
        expect(browser.hasMore.value).toBe(false);
        expect(browser.isLoadingMore.value).toBe(false);
        expect(browser.total.value).toBe(4); // loadMore no toca el total (paridad con loadLibrary/loadMore)
    });

    it('load reemplaza el array (identidad nueva): la vista debe reordenar completo tras una recarga', async () => {
        let generation = 0;
        const source = vi.fn(async () => {
            const id = ++generation;
            return page([id], 1, 0, false);
        });
        const browser = useTrackBrowser<Item, Row>({ source: { kind: 'paged', load: source }, mapRow, pageSize: 100 });
        await browser.load();
        const first = browser.rows.value;
        await browser.load();

        expect(browser.rows.value).not.toBe(first);
        expect(browser.rows.value.map(r => r.id)).toEqual([2]);
    });

    it('la fuente se invoca de nuevo en cada loadMore con el offset vigente: el cambio en caliente lo decide su closure', async () => {
        // La triple fuente de LibraryView lee los filtros en cada llamada. Aquí
        // se congela el contrato: el composable no cachea la fuente ni el
        // offset, así un closure que cambia de criterio cambia la fuente al
        // vuelo (quirk preservado: una página en curso puede venir del otro
        // criterio, como hoy).
        let useFavorites = false;
        const source = vi.fn(async (offset: number) =>
            useFavorites ? page([100 + offset], 300, offset, offset < 200) : page([offset + 1], 3, offset, offset < 2)
        );
        const browser = useTrackBrowser<Item, Row>({ source: { kind: 'paged', load: source }, mapRow, pageSize: 100 });
        await browser.load();

        useFavorites = true;
        await browser.loadMore();

        expect(browser.rows.value.map(r => r.id)).toEqual([1, 101]);
        expect(browser.hasMore.value).toBe(true);
    });

    it('fallo de load: loadError = String(error), NO limpia las filas y avisa a la vista vía onLoadError', async () => {
        const consoleSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
        const onLoadError = vi.fn();
        let fail = false;
        const source = vi.fn(async () => {
            if (fail) throw new Error('library table locked');
            return page([1, 2], 2, 0, false);
        });
        const browser = useTrackBrowser<Item, Row>({
            source: { kind: 'paged', load: source },
            mapRow,
            pageSize: 100,
            onLoadError,
        });
        await browser.load();
        const stale = browser.rows.value;

        fail = true;
        await browser.load();

        expect(browser.loadError.value).toBe('Error: library table locked');
        expect(browser.isLoading.value).toBe(false);
        expect(browser.rows.value).toBe(stale); // paridad: el fallo no vacía la lista
        expect(onLoadError).toHaveBeenCalledTimes(1);
        expect(consoleSpy).toHaveBeenCalled();
    });

    it('fallo de loadMore: solo consola; ni loadError ni el estado de paginación cambian', async () => {
        const consoleSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
        let fail = false;
        const source = vi.fn(async (offset: number) => {
            if (fail) throw new Error('boom');
            return offset === 0 ? page([1], 3, 0, true) : page([2], 3, 1, true);
        });
        const browser = useTrackBrowser<Item, Row>({ source: { kind: 'paged', load: source }, mapRow, pageSize: 100 });
        await browser.load();

        fail = true;
        await browser.loadMore();

        expect(browser.loadError.value).toBeNull();
        expect(browser.rows.value.map(r => r.id)).toEqual([1]);
        expect(browser.currentOffset.value).toBe(1);
        expect(browser.hasMore.value).toBe(true);
        expect(browser.isLoadingMore.value).toBe(false);
        expect(consoleSpy).toHaveBeenCalled();
    });

    it('#656: una página mermada por un borrado concurrente continúa por filas devueltas, sin saltar ni duplicar', async () => {
        // Servidor real: la consulta de ids ve [4, 5, 6] para la ventana
        // [3, 6) y la 5 se borra antes de leer las filas, así que llegan 2.
        // Tras el borrado la lista se corre una posición: el siguiente offset
        // por filas devueltas (5) es la pista 7; avanzar por la ventana pedida
        // (6) se la saltaría.
        let library = [1, 2, 3, 4, 5, 6, 7, 8, 9];
        const source = vi.fn(async (offset: number, limit: number) => {
            const windowIds = library.slice(offset, offset + limit);
            if (windowIds.includes(5)) library = library.filter(id => id !== 5);
            const served = windowIds.filter(id => library.includes(id));
            return page(served, library.length, offset, offset + served.length < library.length);
        });
        const browser = useTrackBrowser<Item, Row>({ source: { kind: 'paged', load: source }, mapRow, pageSize: 3 });
        await browser.load();
        await browser.loadMore();
        await browser.loadMore();

        const ids = browser.rows.value.map(r => r.id);
        expect(ids).toEqual([1, 2, 3, 4, 6, 7, 8, 9]);
        expect(new Set(ids).size).toBe(ids.length);
        expect(browser.hasMore.value).toBe(false);
    });
});


describe('useTrackBrowser — búsqueda FTS (LibraryView: paginador propio de 100)', () => {
    it('toFtsPrefixQuery prefija * por palabra y tira símbolos', () => {
        expect(toFtsPrefixQuery('  Neon   Nights! ')).toBe('Neon* Nights*');
        expect(toFtsPrefixQuery('AC/DC')).toBe('ACDC*');
        expect(toFtsPrefixQuery('!!!')).toBe('');
        expect(toFtsPrefixQuery('   ')).toBe('');
    });

    it('run normaliza la consulta, pagina desde 0 y mapea los resultados', async () => {
        const searchSource = vi.fn(async (ftsQuery: string, offset: number, limit: number) => {
            expect([ftsQuery, offset, limit]).toEqual(['Neon* Nights*', 0, 100]);
            return page([9], 40, 0, true);
        });
        const browser = useTrackBrowser<Item, Row>({
            source: { kind: 'paged', load: async () => page([], 0, 0, false) },
            searchSource: { load: searchSource },
            mapRow,
            pageSize: 100,
            searchPageSize: 100,
        });

        const run = browser.search!.run('Neon Nights!');
        expect(browser.search!.isSearching.value).toBe(true);
        await run;

        expect(browser.search!.rows.value.map(r => r.id)).toEqual([9]);
        expect(browser.search!.ftsQuery.value).toBe('Neon* Nights*');
        expect(browser.search!.total.value).toBe(40);
        expect(browser.search!.hasMore.value).toBe(true);
        expect(browser.search!.offset.value).toBe(1);
        expect(browser.search!.isSearching.value).toBe(false);
    });

    it('consulta solo de símbolos: vacía resultados y corta el giro sin tocar el resto (paridad)', async () => {
        const searchSource = vi.fn(async () => page([9], 40, 0, true));
        const browser = useTrackBrowser<Item, Row>({
            source: { kind: 'paged', load: async () => page([], 0, 0, false) },
            searchSource: { load: searchSource },
            mapRow,
            pageSize: 100,
        });
        await browser.search!.run('neon');
        searchSource.mockClear();

        await browser.search!.run('!!!');

        expect(searchSource).not.toHaveBeenCalled();
        expect(browser.search!.rows.value).toEqual([]);
        expect(browser.search!.ftsQuery.value).toBe('neon*');
        expect(browser.search!.total.value).toBe(40);
        expect(browser.search!.hasMore.value).toBe(true);
        expect(browser.search!.isSearching.value).toBe(false);
    });

    it('fallo de la búsqueda: mueren los resultados, el resto del estado queda como estaba (paridad)', async () => {
        const consoleSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
        const searchSource = vi.fn(async (q: string) => {
            if (q === 'neon*') return page([9], 40, 0, true);
            throw new Error('fts exploded');
        });
        const browser = useTrackBrowser<Item, Row>({
            source: { kind: 'paged', load: async () => page([], 0, 0, false) },
            searchSource: { load: searchSource },
            mapRow,
            pageSize: 100,
        });
        await browser.search!.run('neon');

        await browser.search!.run('badger');

        expect(browser.search!.rows.value).toEqual([]);
        expect(browser.search!.ftsQuery.value).toBe('badger*'); // se fijó antes del fetch
        expect(browser.search!.offset.value).toBe(0);
        expect(browser.search!.total.value).toBe(40); // del intento anterior
        expect(browser.search!.hasMore.value).toBe(true);
        expect(browser.search!.isSearching.value).toBe(false);
        expect(consoleSpy).toHaveBeenCalled();
    });

    it('loadMore del buscador: guarda por consulta/hasMore/isSearching, añade y avanza el offset', async () => {
        const searchSource = vi.fn(async (q: string, offset: number) =>
            offset === 0 ? page([1, 2], 3, 0, true) : page([3], 3, 2, false)
        );
        const browser = useTrackBrowser<Item, Row>({
            source: { kind: 'paged', load: async () => page([], 0, 0, false) },
            searchSource: { load: searchSource },
            mapRow,
            pageSize: 100,
            searchPageSize: 100,
        });

        // Sin consulta previa: no hay nada que paginar.
        await browser.search!.loadMore();
        expect(searchSource).not.toHaveBeenCalled();

        await browser.search!.run('neon');
        await browser.search!.loadMore();

        expect(searchSource).toHaveBeenLastCalledWith('neon*', 2, 100);
        expect(browser.search!.rows.value.map(r => r.id)).toEqual([1, 2, 3]);
        expect(browser.search!.offset.value).toBe(3);
        expect(browser.search!.hasMore.value).toBe(false);

        await browser.search!.loadMore();
        expect(searchSource).toHaveBeenCalledTimes(2); // sin hasMore, no vuelve a pedir
    });

    it('fallo del loadMore del buscador conserva los resultados ya listados', async () => {
        const consoleSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
        const searchSource = vi.fn(async (_q: string, offset: number) => {
            if (offset === 0) return page([1], 2, 0, true);
            throw new Error('page 2 failed');
        });
        const browser = useTrackBrowser<Item, Row>({
            source: { kind: 'paged', load: async () => page([], 0, 0, false) },
            searchSource: { load: searchSource },
            mapRow,
            pageSize: 100,
        });
        await browser.search!.run('neon');

        await browser.search!.loadMore();

        expect(browser.search!.rows.value.map(r => r.id)).toEqual([1]);
        expect(browser.search!.isSearching.value).toBe(false);
    });
});

describe('useTrackBrowser — selección por ids (semántica exacta de MetadataView)', () => {
    function makeBrowser(rowsIds: number[]) {
        return useTrackBrowser<Item, Row>({
            source: { kind: 'fixed', load: async () => ({ tracks: items(...rowsIds), total: rowsIds.length }) },
            mapRow,
            pageSize: 500,
        });
    }

    it('preserve deja solo los ids vivos, conservando el orden de selección', async () => {
        const browser = makeBrowser([1, 2, 3]);
        await browser.load();
        const selection = browser.selection;

        selection.toggle(5);
        selection.toggle(2);
        selection.toggle(9);
        expect(selection.selectedIds.value).toEqual([5, 2, 9]);

        selection.preserve([2, 9, 12]); // 5 murió en la recarga; 2 y 9 siguen vivos
        expect(selection.selectedIds.value).toEqual([2, 9]);
        expect(selection.selectedCount.value).toBe(2);
    });
});


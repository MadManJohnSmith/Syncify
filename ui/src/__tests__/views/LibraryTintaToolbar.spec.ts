/**
 * LibraryTintaToolbar.spec.ts — vista de pistas con el rediseño Tinta.
 *
 * La barra de filtros es una sola línea; las acciones secundarias viven en el
 * menú «Más»; las cabeceras de columna ordenan en el servidor y el sentido del
 * orden se puede invertir. «Sin resultados» y «biblioteca vacía» son estados
 * distintos: antes el segundo repetía la condición del primero y nunca se veía.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils';

let invokeHandler: (cmd: string, args?: Record<string, unknown>) => unknown = () => null;

vi.mock('@tauri-apps/api/core', () => ({
    invoke: vi.fn(async (cmd: string, args?: Record<string, unknown>) => invokeHandler(cmd, args)),
    convertFileSrc: (p: string) => `asset://${p}`,
}));

vi.mock('@tauri-apps/api/event', () => ({
    listen: vi.fn(async () => () => {}),
}));

const routerPush = vi.fn(async () => {});
const routerReplace = vi.fn(async () => {});

vi.mock('vue-router', () => ({
    useRouter: () => ({ push: routerPush, replace: routerReplace }),
    useRoute: () => ({ query: {}, params: {} }),
}));

import LibraryView from '@/views/LibraryView.vue';

interface Query {
    sort?: string;
    direction?: string;
    favoritesOnly?: boolean;
}

const track = {
    id: 301,
    title: 'Library Track',
    artist_name: 'Artist 1',
    album_name: 'Album 1',
    duration_ms: 180000,
    cover_art_url: null,
    download_status: 'downloaded',
};

function page(tracks: unknown[]) {
    return { tracks, total: tracks.length, offset: 0, limit: 100, has_more: false };
}

async function mountView(rows: (q: Query) => unknown[]) {
    const queries: Query[] = [];
    invokeHandler = (cmd, args) => {
        if (cmd === 'query_library') {
            const q = (args?.query ?? {}) as Query;
            queries.push(q);
            return page(rows(q));
        }
        return null;
    };
    const wrapper = mount(LibraryView, { attachTo: document.body });
    await flushPromises();
    return { wrapper, queries };
}

async function settle() {
    await flushPromises();
    await flushPromises();
}

function lastQuery(queries: Query[]): Query {
    return queries[queries.length - 1];
}

function pillByText(wrapper: VueWrapper, label: string) {
    return wrapper.findAll('.filter-pill').find((b) => b.text() === label);
}

describe('LibraryView — barra Tinta', () => {
    beforeEach(() => {
        document.body.innerHTML = '';
        routerPush.mockClear();
        routerReplace.mockClear();
    });

    afterEach(() => {
        document.body.innerHTML = '';
    });

    it('sin filtros y sin pistas muestra la biblioteca vacía, no «sin resultados»', async () => {
        const { wrapper } = await mountView(() => []);

        expect(wrapper.find('[data-testid="library-no-results"]').exists()).toBe(false);
        const headings = wrapper.findAll('.library-empty h3').map((h) => h.text());
        expect(headings).toEqual(['Your library is empty']);
        wrapper.unmount();
    });

    it('con un filtro sin coincidencias muestra «sin resultados» y lo limpia', async () => {
        const { wrapper, queries } = await mountView((q) => (q.favoritesOnly ? [] : [track]));
        expect(wrapper.findAll('.track-row')).toHaveLength(1);

        const favorites = pillByText(wrapper, 'Favorites');
        expect(favorites).toBeDefined();
        await favorites!.trigger('click');
        await settle();

        expect(lastQuery(queries).favoritesOnly).toBe(true);
        expect(favorites!.attributes('aria-pressed')).toBe('true');
        const noResults = wrapper.find('[data-testid="library-no-results"]');
        expect(noResults.exists()).toBe(true);

        await noResults.find('button').trigger('click');
        await settle();

        // La página sin filtro sigue en la caché de páginas (L13): el estado se
        // comprueba en la vista, no exigiendo otra consulta.
        expect(favorites!.attributes('aria-pressed')).toBe('false');
        expect(wrapper.find('[data-testid="library-no-results"]').exists()).toBe(false);
        expect(wrapper.findAll('.track-row')).toHaveLength(1);
        wrapper.unmount();
    });

    it('no repite como pill lo que ya es chip ni ofrece Multi-Source', async () => {
        const { wrapper } = await mountView(() => [track]);
        const labels = wrapper.findAll('.filter-pill').map((b) => b.text());

        expect(labels).toEqual([
            'All', 'Favorites', 'Hi-Res', 'Lossless', 'Lossy', 'In Playlist',
            'Queued', 'Downloading', 'Failed', 'Not Downloaded',
        ]);
        wrapper.unmount();
    });

    it('la cabecera de una columna ordena y una segunda pulsación invierte el sentido', async () => {
        const { wrapper, queries } = await mountView(() => [track]);
        expect(lastQuery(queries).sort).toBe('dateAdded');

        const title = wrapper.get('[data-testid="library-sort-title"]');
        await title.trigger('click');
        await settle();
        expect(lastQuery(queries)).toMatchObject({ sort: 'title', direction: 'asc' });
        expect(title.attributes('aria-label')).toBe('Title, sorted ascending. Click to reverse');

        await title.trigger('click');
        await settle();
        expect(lastQuery(queries)).toMatchObject({ sort: 'title', direction: 'desc' });

        // Las columnas sin orden en el servidor no ofrecen botón.
        expect(wrapper.find('[data-testid="library-sort-lyrics"]').exists()).toBe(false);
        wrapper.unmount();
    });

    it('el menú de orden permite invertir el sentido', async () => {
        const { wrapper, queries } = await mountView(() => [track]);
        expect(lastQuery(queries).direction).toBe('desc');

        await wrapper.get('.sort-dropdown button').trigger('click');
        const menu = wrapper.get('[data-testid="library-sort-menu"]');
        await menu.get('[data-testid="library-sort-direction"]').trigger('click');
        await settle();

        expect(lastQuery(queries).direction).toBe('asc');
        wrapper.unmount();
    });

    it('las acciones secundarias viven en el menú «Más», que se cierra con Escape o fuera', async () => {
        const { wrapper } = await mountView(() => [track]);
        const more = wrapper.get('[data-testid="library-more"]');
        const panel = wrapper.get('#library-more-menu');

        expect(more.attributes('aria-expanded')).toBe('false');
        expect(panel.isVisible()).toBe(false);

        await more.trigger('click');
        expect(more.attributes('aria-expanded')).toBe('true');
        expect(panel.isVisible()).toBe(true);
        expect(panel.find('button[title="Enrich metadata using MusicBrainz"]').exists()).toBe(true);
        expect(panel.find('button[title="Import a local MusicBrainz mbdump catalog"]').exists()).toBe(false);
        expect(panel.find('button[aria-label="Download complete library including playlists unavailable"]').exists()).toBe(false);
        expect(panel.findAll('button[disabled]')).toHaveLength(0);
        expect(panel.find('[data-testid="library-download-favorites"]').exists()).toBe(true);
        expect(panel.find('[data-testid="library-download-all"]').exists()).toBe(true);
        expect(panel.find('button[title="Reset Columns Order"]').exists()).toBe(true);

        await panel.trigger('keydown', { key: 'Escape' });
        expect(panel.isVisible()).toBe(false);

        await more.trigger('click');
        expect(panel.isVisible()).toBe(true);
        document.body.click();
        await flushPromises();
        expect(panel.isVisible()).toBe(false);
        wrapper.unmount();
    });

    it('la pastilla de cola muestra activos/en cola y navega a /downloads sin abrir panel inline', async () => {
        invokeHandler = (cmd) => {
            if (cmd === 'query_library') return page([track]);
            if (cmd === 'get_queue_stats') {
                return { total: 5, queued: 3, downloading: 2, active: 2, completed: 0, failed: 0, paused: 0 };
            }
            return null;
        };
        const wrapper = mount(LibraryView, { attachTo: document.body });
        await flushPromises();

        const pill = wrapper.get('[data-testid="library-queue-pill"]');
        expect(wrapper.find('#library-queue-panel').exists()).toBe(false);
        expect(wrapper.findAll('button[title*="concurrent download thread"]')).toHaveLength(0);
        expect(wrapper.find('.reconciliation-strip').exists()).toBe(false);
        expect(pill.attributes('aria-label')).toBe('Downloads queue: 2 active, 3 queued. Open Downloads');

        await pill.trigger('click');
        expect(routerPush).toHaveBeenCalledWith('/downloads');
        expect(wrapper.find('#library-queue-panel').exists()).toBe(false);
        wrapper.unmount();
    });
});

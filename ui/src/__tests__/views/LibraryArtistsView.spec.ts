/**
 * LibraryArtistsView.spec.ts — L08 (#105, spec #96): pestaña de artistas.
 *
 * Contrato:
 * - una fila por artista con pistas, álbumes, colaboraciones, cuentas y
 *   servicios;
 * - filtros de texto, cuenta y servicio viajan al servidor;
 * - orden por nombre/pistas/fecha añadida en el servidor;
 * - paginación en servidor (offset 0 y 100) y lista virtualizada (no se
 *   renderizan todos los artistas cargados);
 * - un click abre el detalle /artist/:id.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryArtistsView from '@/views/LibraryArtistsView.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import { mockInvoke, resetMocks } from '../setup'
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'
import type { LibraryArtistRow } from '@/api/types'

function artistRow(id: number, overrides: Partial<LibraryArtistRow> = {}): LibraryArtistRow {
    return {
        artistId: id,
        name: `Artist ${id}`,
        imageUrl: null,
        trackCount: 8,
        albumCount: 3,
        collaborationCount: 1,
        accounts: [
            { accountId: 1, displayName: 'A1', serviceName: 'spotify' },
        ],
        services: [
            { serviceId: 1, serviceName: 'spotify' },
            { serviceId: 2, serviceName: 'qobuz' },
        ],
        dateAdded: '2026-01-01T00:00:00Z',
        ...overrides,
    }
}

function artistsPage(artists: LibraryArtistRow[], total = artists.length, hasMore = false) {
    return {
        artists,
        total,
        offset: 0,
        limit: 100,
        hasMore,
    }
}

async function mountArtists(query: Record<string, string> = {}) {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/library/artists', name: 'LibraryArtists', component: LibraryArtistsView },
            { path: '/artist/:id', name: 'ArtistDetail', component: { template: '<div data-testid="artist-detail-stub" />' } },
            { path: '/accounts', name: 'Accounts', component: { template: '<div data-testid="accounts-stub" />' } },
        ],
    })
    await router.push({ path: '/library/artists', query })
    await router.isReady()
    const wrapper = mount(LibraryArtistsView, { global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

describe('LibraryArtistsView — pestaña de artistas (L08 #105)', () => {
    beforeEach(() => {
        resetMocks()
        resetLibraryTabCachesForTests()
        document.body.innerHTML = ''
    })

    it('pagina en servidor y no renderiza todos los artistas cargados', async () => {
        const queries: any[] = [];
        const firstPage = Array.from({ length: 100 }, (_, index) => artistRow(index + 1));
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library_artists') {
                const query = args?.query as { offset: number };
                queries.push(query);
                if (query.offset === 0) return artistsPage(firstPage, 103, true);
                return artistsPage([artistRow(101), artistRow(102), artistRow(103)], 103, false);
            }
            return null;
        });

        const { wrapper } = await mountArtists();
        expect(queries[0].offset).toBe(0);
        // Virtualización: la ventana inicial renderiza una porción, no 100.
        const rendered = wrapper.findAll('[data-testid="artist-row"]').length;
        expect(rendered).toBeGreaterThan(0);
        expect(rendered).toBeLessThan(100);

        await wrapper.find('[data-testid="artists-scroll"]').trigger('scroll');
        await flushPromises();
        await flushPromises();

        expect(queries.some((query) => query.offset === 100)).toBe(true);
        expect(wrapper.find('[data-testid="library-artists-total"]').text()).toContain('103 Artists');
    });

    it('normaliza un sort de pistas que no aplica y conserva la dirección', async () => {
        const queries: any[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library_artists') {
                queries.push(args?.query);
                return artistsPage([]);
            }
            return null;
        });

        await mountArtists({ sort: 'title', dir: 'desc' });
        expect(queries[0].sort).toBe('name');
        expect(queries[0].direction).toBe('desc');
    });

    it('renders ErrorMessage on load failure and recovers on retry', async () => {
        let shouldFail = true;
        let calls = 0;
        mockInvoke((cmd) => {
            if (cmd === 'query_library_artists') {
                calls++;
                if (shouldFail) throw new Error('artists query failed');
                return artistsPage([artistRow(1)], 1);
            }
            if (cmd === 'get_accounts' || cmd === 'get_services') return [];
            return null;
        });

        const { wrapper } = await mountArtists();
        const errorBox = wrapper.find('[data-testid="artists-error"]');
        expect(errorBox.exists()).toBe(true);
        expect(errorBox.findComponent(ErrorMessage).exists()).toBe(true);

        shouldFail = false;
        await errorBox.find('button.is-primary').trigger('click');
        await flushPromises();
        await flushPromises();

        expect(calls).toBe(2);
        expect(wrapper.find('[data-testid="artists-error"]').exists()).toBe(false);
        expect(wrapper.findAll('[data-testid="artist-row"]')).toHaveLength(1);
    });

    it('shows unfiltered empty state routing to /accounts when library has no artists', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library_artists') return artistsPage([]);
            if (cmd === 'get_accounts' || cmd === 'get_services') return [];
            return null;
        });

        const { wrapper, router } = await mountArtists();
        const emptyBox = wrapper.find('[data-testid="artists-empty"]');
        expect(emptyBox.exists()).toBe(true);
        const emptyState = emptyBox.findComponent(EmptyState);
        expect(emptyState.props('kind')).toBe('empty');
        expect(emptyState.props('actionLabel')).toBe('Connect Services');
        expect(emptyState.props('hint')).not.toMatch(/filter/i);

        await emptyBox.find('button').trigger('click');
        await flushPromises();
        expect(router.currentRoute.value.path).toBe('/accounts');
    });

    it('shows filtered empty state for dropdown or text filters and clears all filters in one click', async () => {
        const queries: Array<{ text: string | null; serviceIds: number[] }> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library_artists') {
                const q = args?.query as { text: string | null; serviceIds: number[] };
                queries.push(q);
                if (q.text || q.serviceIds.length > 0) return artistsPage([]);
                return artistsPage([artistRow(1)], 1);
            }
            if (cmd === 'get_accounts') return [];
            if (cmd === 'get_services') {
                return [{ id: 1, name: 'spotify', supports_download: 1, max_quality: null }];
            }
            return null;
        });

        const { wrapper } = await mountArtists({ q: 'nonexistent' });
        await wrapper.find('[data-testid="filter-more"]').trigger('click');
        await wrapper.find('[data-testid="artists-filter-service"]').setValue('1');
        await flushPromises();
        await flushPromises();

        const emptyBox = wrapper.find('[data-testid="artists-empty"]');
        expect(emptyBox.exists()).toBe(true);
        const emptyState = emptyBox.findComponent(EmptyState);
        expect(emptyState.props('kind')).toBe('filtered');
        expect(emptyState.props('actionLabel')).toBe('Clear filters');

        await emptyBox.find('button').trigger('click');
        await flushPromises();
        await flushPromises();

        const lastQuery = queries[queries.length - 1];
        expect(lastQuery.text).toBeNull();
        expect(lastQuery.serviceIds).toEqual([]);
        expect(wrapper.find('[data-testid="artists-empty"]').exists()).toBe(false);
        expect(wrapper.findAll('[data-testid="artist-row"]')).toHaveLength(1);
    });
});

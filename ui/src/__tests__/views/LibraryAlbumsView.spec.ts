/**
 * LibraryAlbumsView.spec.ts — L07 (#104, spec #96): pestaña de álbumes.
 *
 * Contrato:
 * - una fila por álbum con artista/año, pistas, descargadas, cobertura,
 *   cuentas y servicios;
 * - la cobertura nula (total cero) se muestra como '—', nunca como 0 %;
 * - filtros de texto, cuenta, servicio y cobertura viajan al servidor;
 * - orden por título/artista/año/fecha añadida en el servidor;
 * - paginación en servidor (offset 0 y 100) y lista virtualizada (no se
 *   renderizan todos los álbumes cargados);
 * - un click abre el detalle /album/:id.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryAlbumsView from '@/views/LibraryAlbumsView.vue'
import LibraryArtistsView from '@/views/LibraryArtistsView.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import { mockInvoke, resetMocks } from '../setup'
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'
import type { LibraryAlbumRow, LibraryArtistRow } from '@/api/types'

function albumRow(id: number, overrides: Partial<LibraryAlbumRow> = {}): LibraryAlbumRow {
    return {
        albumId: id,
        title: `Album ${id}`,
        artistName: `Artist ${id}`,
        releaseYear: 1999,
        trackCount: 10,
        downloadedCount: 4,
        queuedCount: 0,
        downloadingCount: 0,
        failedCount: 0,
        notDownloadedCount: 6,
        coverage: 0.4,
        accounts: [
            { accountId: 1, displayName: 'A1', serviceName: 'spotify' },
        ],
        services: [
            { serviceId: 1, serviceName: 'spotify' },
            { serviceId: 2, serviceName: 'qobuz' },
        ],
        dateAdded: '2026-01-01T00:00:00Z',
        coverArtUrl: null,
        ...overrides,
    }
}

function albumsPage(albums: LibraryAlbumRow[], total = albums.length, hasMore = false) {
    return {
        albums,
        total,
        offset: 0,
        limit: 100,
        hasMore,
    }
}

function artistRow(id: number): LibraryArtistRow {
    return {
        artistId: id,
        name: `Artist ${id}`,
        imageUrl: null,
        trackCount: 1,
        albumCount: 1,
        collaborationCount: 0,
        accounts: [{ accountId: 1, displayName: 'A1', serviceName: 'spotify' }],
        services: [{ serviceId: 1, serviceName: 'spotify' }],
        dateAdded: '2026-01-01T00:00:00Z',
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

async function mountAlbums(query: Record<string, string> = {}) {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/library/albums', name: 'LibraryAlbums', component: LibraryAlbumsView },
            { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div data-testid="album-detail-stub" />' } },
            { path: '/accounts', name: 'Accounts', component: { template: '<div data-testid="accounts-stub" />' } },
        ],
    })
    await router.push({ path: '/library/albums', query })
    await router.isReady()
    const wrapper = mount(LibraryAlbumsView, { global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

async function mountArtists(query: Record<string, string> = {}) {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/library/artists', name: 'LibraryArtists', component: LibraryArtistsView },
            { path: '/artist/:id', name: 'ArtistDetail', component: { template: '<div data-testid="artist-detail-stub" />' } },
        ],
    })
    await router.push({ path: '/library/artists', query })
    await router.isReady()
    const wrapper = mount(LibraryArtistsView, { global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

interface PaginationCase {
    name: string;
    command: string;
    mount: () => Promise<{ wrapper: any; router: any }>;
    page: (rows: any[], total?: number, hasMore?: boolean) => any;
    row: (id: number) => any;
    rowSelector: string;
    scrollSelector: string;
    totalSelector: string;
    totalLabel: string;
}

describe('LibraryAlbumsView — pestaña de álbumes (L07 #104)', () => {
    beforeEach(() => {
        resetMocks()
        resetLibraryTabCachesForTests()
        document.body.innerHTML = ''
    })

    it('L14: expone los cinco estados de descarga del álbum en la misma fila', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library_albums') {
                return albumsPage([
                    albumRow(1, {
                        trackCount: 6,
                        downloadedCount: 2,
                        queuedCount: 1,
                        downloadingCount: 1,
                        failedCount: 1,
                        notDownloadedCount: 1,
                        coverage: 2 / 6,
                    }),
                ], 1);
            }
            if (cmd === 'get_accounts' || cmd === 'get_services') return [];
            return null;
        });

        const { wrapper } = await mountAlbums();
        const states = wrapper.find('[data-testid="album-download-states"]');
        expect(states.find('[data-testid="album-state-queued"]').text()).toContain('1 queued');
        expect(states.find('[data-testid="album-state-downloading"]').text()).toContain('1 downloading');
        expect(states.find('[data-testid="album-state-failed"]').text()).toContain('1 failed');
        expect(states.find('[data-testid="album-state-not-downloaded"]').text()).toContain('1 not downloaded');
        // La cobertura sigue siendo 2/6: cola y fallo no cuentan como descarga.
        expect(wrapper.find('[data-testid="album-coverage"]').text()).toContain('33% downloaded');
    });

    it('envía texto, cuenta, servicio y cobertura al servidor', async () => {
        const queries: any[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library_albums') {
                queries.push(args?.query);
                return albumsPage([albumRow(1)]);
            }
            if (cmd === 'get_accounts') {
                return [{ id: 2, display_name: 'A2', service_name: 'qobuz', email: null, is_active: true }];
            }
            if (cmd === 'get_services') {
                return [
                    { id: 1, name: 'spotify', supports_download: 1, max_quality: null },
                    { id: 2, name: 'qobuz', supports_download: 1, max_quality: null },
                ];
            }
            return null;
        });

        const { wrapper } = await mountAlbums();
        await wrapper.find('[data-testid="filter-more"]').trigger('click');
        await wrapper.find('[data-testid="albums-filter-account"]').setValue('2');
        await flushPromises();
        await wrapper.find('[data-testid="albums-filter-service"]').setValue('1');
        await flushPromises();
        await wrapper.find('[data-testid="albums-filter-coverage"]').setValue('none');
        await flushPromises();
        vi.useFakeTimers();
        try {
            await wrapper.find('[data-testid="albums-filter-text"]').setValue('nightfall');
            await vi.advanceTimersByTimeAsync(300);
        } finally {
            vi.useRealTimers();
        }
        await flushPromises();

        const last = queries[queries.length - 1];
        expect(last.text).toBe('nightfall');
        expect(last.accountIds).toEqual([2]);
        expect(last.serviceIds).toEqual([1]);
        expect(last.coverage).toEqual(['none']);
        // Primera página del servidor desde offset 0.
        expect(last.offset).toBe(0);
        expect(last.limit).toBe(100);
    });

    it.each([
        {
            name: 'albums',
            command: 'query_library_albums',
            mount: mountAlbums,
            page: albumsPage,
            row: albumRow,
            rowSelector: '[data-testid="album-row"]',
            scrollSelector: '[data-testid="albums-scroll"]',
            totalSelector: '[data-testid="library-albums-total"]',
            totalLabel: '103 Albums',
        },
        {
            name: 'artists',
            command: 'query_library_artists',
            mount: mountArtists,
            page: artistsPage,
            row: artistRow,
            rowSelector: '[data-testid="artist-row"]',
            scrollSelector: '[data-testid="artists-scroll"]',
            totalSelector: '[data-testid="library-artists-total"]',
            totalLabel: '103 Artists',
        },
    ] as PaginationCase[])('pagina en servidor y no renderiza todos los $name cargados', async ({ command, mount, page, row, rowSelector, scrollSelector, totalSelector, totalLabel }) => {
        const queries: any[] = [];
        const firstPage = Array.from({ length: 100 }, (_, index) => row(index + 1));
        mockInvoke((cmd, args) => {
            if (cmd === command) {
                const query = args?.query as { offset: number };
                queries.push(query);
                if (query.offset === 0) return page(firstPage, 103, true);
                return page([row(101), row(102), row(103)], 103, false);
            }
            return null;
        });

        const { wrapper } = await mount();
        expect(queries[0].offset).toBe(0);
        // Virtualización: la ventana inicial renderiza una porción, no 100.
        const rendered = wrapper.findAll(rowSelector).length;
        expect(rendered).toBeGreaterThan(0);
        expect(rendered).toBeLessThan(100);

        await wrapper.find(scrollSelector).trigger('scroll');
        await flushPromises();
        await flushPromises();

        expect(queries.some((query) => query.offset === 100)).toBe(true);
        expect(wrapper.find(totalSelector).text()).toContain(totalLabel);
    });
});

describe('#656: el texto diferido no sobrevive al desmontaje', () => {
    beforeEach(() => {
        resetMocks()
        resetLibraryTabCachesForTests()
        document.body.innerHTML = ''
    })

    it.each([
        { name: 'álbumes', command: 'query_library_albums', page: () => albumsPage([albumRow(1)]), mount: mountAlbums, input: 'albums-filter-text' },
        { name: 'artistas', command: 'query_library_artists', page: () => artistsPage([artistRow(1)]), mount: mountArtists, input: 'artists-filter-text' },
    ])('$name: desmontar antes del debounce no consulta ni reescribe la URL', async ({ command, page, mount, input }) => {
        const texts: Array<string | null | undefined> = [];
        mockInvoke((cmd, args) => {
            if (cmd === command) {
                texts.push((args?.query as { text?: string | null } | undefined)?.text);
                return page();
            }
            if (cmd === 'get_accounts' || cmd === 'get_services') return [];
            return null;
        });

        const { wrapper, router } = await mount();
        const replace = vi.spyOn(router, 'replace');
        vi.useFakeTimers();
        try {
            await wrapper.find(`[data-testid="${input}"]`).setValue('nightfall');
            wrapper.unmount();
            await vi.advanceTimersByTimeAsync(300);
        } finally {
            vi.useRealTimers();
        }
        await flushPromises();

        expect(texts).not.toContain('nightfall');
        expect(replace).not.toHaveBeenCalled();
    });
});

describe('LibraryAlbumsView error and empty states', () => {
    beforeEach(() => {
        resetMocks()
        resetLibraryTabCachesForTests()
        document.body.innerHTML = ''
    })

    it('renders ErrorMessage on load failure and recovers on retry', async () => {
        let shouldFail = true;
        let calls = 0;
        mockInvoke((cmd) => {
            if (cmd === 'query_library_albums') {
                calls++;
                if (shouldFail) throw new Error('albums query failed');
                return albumsPage([albumRow(1)], 1);
            }
            if (cmd === 'get_accounts' || cmd === 'get_services') return [];
            return null;
        });

        const { wrapper } = await mountAlbums();
        const errorBox = wrapper.find('[data-testid="albums-error"]');
        expect(errorBox.exists()).toBe(true);
        expect(errorBox.findComponent(ErrorMessage).exists()).toBe(true);

        shouldFail = false;
        await errorBox.find('button.is-primary').trigger('click');
        await flushPromises();
        await flushPromises();

        expect(calls).toBe(2);
        expect(wrapper.find('[data-testid="albums-error"]').exists()).toBe(false);
        expect(wrapper.findAll('[data-testid="album-row"]')).toHaveLength(1);
    });

    it('shows unfiltered empty state routing to /accounts when library has no albums', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'query_library_albums') return albumsPage([]);
            if (cmd === 'get_accounts' || cmd === 'get_services') return [];
            return null;
        });

        const { wrapper, router } = await mountAlbums();
        const emptyBox = wrapper.find('[data-testid="albums-empty"]');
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
        const queries: Array<{ text: string | null; coverage: string[] }> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library_albums') {
                const q = args?.query as { text: string | null; coverage: string[] };
                queries.push(q);
                if (q.text || q.coverage.length > 0) return albumsPage([]);
                return albumsPage([albumRow(1)], 1);
            }
            if (cmd === 'get_accounts' || cmd === 'get_services') return [];
            return null;
        });

        const { wrapper } = await mountAlbums({ q: 'nonexistent' });
        await wrapper.find('[data-testid="filter-more"]').trigger('click');
        await wrapper.find('[data-testid="albums-filter-coverage"]').setValue('complete');
        await flushPromises();
        await flushPromises();

        const emptyBox = wrapper.find('[data-testid="albums-empty"]');
        expect(emptyBox.exists()).toBe(true);
        const emptyState = emptyBox.findComponent(EmptyState);
        expect(emptyState.props('kind')).toBe('filtered');
        expect(emptyState.props('actionLabel')).toBe('Clear filters');

        await emptyBox.find('button').trigger('click');
        await flushPromises();
        await flushPromises();

        const lastQuery = queries[queries.length - 1];
        expect(lastQuery.text).toBeNull();
        expect(lastQuery.coverage).toEqual([]);
        expect(wrapper.find('[data-testid="albums-empty"]').exists()).toBe(false);
        expect(wrapper.findAll('[data-testid="album-row"]')).toHaveLength(1);
    });
});

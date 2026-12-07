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
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryAlbumsView from '@/views/LibraryAlbumsView.vue'
import { mockInvoke, resetMocks } from '../setup'
import type { LibraryAlbumRow } from '@/api/types'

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

async function mountAlbums(query: Record<string, string> = {}) {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/library/albums', name: 'LibraryAlbums', component: LibraryAlbumsView },
            { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div data-testid="album-detail-stub" />' } },
        ],
    })
    await router.push({ path: '/library/albums', query })
    await router.isReady()
    const wrapper = mount(LibraryAlbumsView, { global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

describe('LibraryAlbumsView — pestaña de álbumes (L07 #104)', () => {
    beforeEach(() => {
        resetMocks()
        document.body.innerHTML = ''
    })

    it('pagina en servidor y no renderiza todos los álbumes cargados', async () => {
        const queries: any[] = [];
        const firstPage = Array.from({ length: 100 }, (_, index) => albumRow(index + 1));
        mockInvoke((cmd, args) => {
            if (cmd === 'query_library_albums') {
                const query = args?.query as { offset: number };
                queries.push(query);
                if (query.offset === 0) return albumsPage(firstPage, 103, true);
                return albumsPage([albumRow(101), albumRow(102), albumRow(103)], 103, false);
            }
            return null;
        });

        const { wrapper } = await mountAlbums();
        expect(queries[0].offset).toBe(0);
        // Virtualización: la ventana inicial renderiza una porción, no 100.
        const rendered = wrapper.findAll('[data-testid="album-row"]').length;
        expect(rendered).toBeGreaterThan(0);
        expect(rendered).toBeLessThan(100);

        await wrapper.find('[data-testid="albums-scroll"]').trigger('scroll');
        await flushPromises();
        await flushPromises();

        expect(queries.some((query) => query.offset === 100)).toBe(true);
        expect(wrapper.find('[data-testid="library-albums-total"]').text()).toContain('103 Albums');
    });
});

/**
 * LibraryHeaderChips.spec.ts — L03 (#100, spec #96): cabecera con 5 chips
 * de estado sobre la biblioteca.
 *
 * Contrato:
 * - cinco chips: Álbumes, Artistas, Descargadas, Cuarentena, Duplicados;
 * - Descargadas aplica y retira su filtro (descarga), y su contador es el
 *   que L01 pide con la primera página (calculado en servidor SIN la
 *   condición del propio chip, para que el número coincida con el total al
 *   aplicarlo);
 * - Álbumes (L07, #104) cuenta álbumes distintos con pistas vivas y navega
 *   a su pestaña;
 * - Artistas (L08, #105) cuenta artistas distintos con pistas vivas y navega
 *   a su pestaña;
 * - los chips cuya dependencia no existe (#72 cuarentena) van DESHABILITADOS
 *   con su motivo y su contador no se inventa ('—');
 * - duplicados (107b/#447) aplica su filtro y cuenta pistas con ISRC/huella;
 * - los contadores se conservan al paginar (no se recalculan con scroll).
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryView from '@/views/LibraryView.vue'
import { mockInvoke, resetMocks } from '../setup'
import type { LibraryTrack } from '@/api/types'

function createTestTrack(id: number, title: string, download_status: LibraryTrack['download_status'] = 'not_downloaded'): LibraryTrack {
    return {
        id,
        title,
        artist_name: 'Artist',
        artist_id: null,
        album_name: 'Album',
        album_id: null,
        duration_ms: 180000,
        isrc: `TEST${id}`,
        services: 'Spotify',
        quality: '320kbps',
        download_status,
        metadata_score: 80,
        lyrics_type: 'none',
        cover_art_url: null,
        track_number: null,
        disc_number: null,
        genre: null,
        bpm: null,
        musical_key: null,
        release_year: null,
        explicit: null,
        file_path: null,
        musicbrainz_id: null,
    };
}

// #619: los contadores llegan en `query_library_counts`, no en la página.
// `pageWithCounts` los deja listos para la llamada aparte.
let lastCounts: Record<string, unknown> | null = null;
function pageWithCounts(tracks: LibraryTrack[], counts: Record<string, unknown>) {
    lastCounts = counts;
    return { tracks, total: tracks.length, offset: 0, limit: 100, has_more: false };
}

function mockLibraryInvoke(handler: (cmd: string, args?: Record<string, unknown>) => unknown) {
    mockInvoke((cmd, args) => {
        if (cmd === 'query_library_counts') {
            return handler(cmd, args) ?? lastCounts ?? {};
        }
        return handler(cmd, args);
    });
}

async function mountLibrary(query: Record<string, string> = {}) {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/library', name: 'Library', component: LibraryView },
            {
                path: '/library/albums',
                name: 'LibraryAlbums',
                component: { template: '<div data-testid="albums-stub" />' },
            },
            {
                path: '/library/artists',
                name: 'LibraryArtists',
                component: { template: '<div data-testid="artists-stub" />' },
            },
        ],
    })
    await router.push({ path: '/library', query })
    await router.isReady()
    const wrapper = mount(LibraryView, { global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

describe('LibraryHeaderChips — cinco chips de estado (L03 #100)', () => {
    beforeEach(() => {
        resetMocks()
        lastCounts = null
        document.body.innerHTML = ''
    })

    it('renderiza los cinco chips con el total y los contadores de L01', async () => {
        mockLibraryInvoke((cmd) => {
            if (cmd === 'query_library') {
                return pageWithCounts([createTestTrack(1, 'One')], {
                    total: 31,
                    favorites: 8,
                    downloaded: 12,
                    inPlaylists: 5,
                    albums: 7,
                    byService: [],
                    byAccount: [],
                });
            }
            return null;
        });

        const { wrapper } = await mountLibrary();

        expect(wrapper.find('[data-testid="library-chips"]').exists()).toBe(true);
        for (const id of ['albums', 'artists', 'downloaded', 'quarantine', 'duplicates']) {
            expect(wrapper.find(`[data-testid="library-chip-${id}"]`).exists()).toBe(true);
        }
        // El contador del chip Descargadas sale de los contadores de la
        // primera página (guardados por L01), no de la cola de descargas.
        const downloaded = wrapper.find('[data-testid="library-chip-downloaded"]');
        expect(downloaded.text()).toContain('Downloaded');
        expect(downloaded.text()).toContain('12');
    });

    it('el contador del chip se calcula sin su propia condición y coincide con el total al aplicarlo', async () => {
        // Servidor: 2 pistas; SIN el filtro de descarga hay 12 descargadas.
        // Al aplicar el chip la lista pasa a 2 y el chip DEBE seguir
        // mostrando 12 (contador sin su propia dimensión), no 2.
        const all = [createTestTrack(1, 'One', 'downloaded'), createTestTrack(2, 'Two', 'downloaded')];
        lastCounts = { total: all.length, favorites: 0, downloaded: 12, inPlaylists: 0, albums: 0, byService: [], byAccount: [] };
        mockLibraryInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                const q = (args?.query ?? {}) as { offset?: number; downloadStatuses?: string[] };
                const filtered = q.downloadStatuses?.length
                    ? all.filter((t) => q.downloadStatuses!.includes(t.download_status as string))
                    : all;
                if ((q.offset ?? 0) === 0) {
                    return {
                        tracks: filtered,
                        total: filtered.length,
                        offset: 0,
                        limit: 100,
                        has_more: false,
                        counts: { total: all.length, favorites: 0, downloaded: 12, inPlaylists: 0, albums: 0, byService: [], byAccount: [] },
                    };
                }
                return { tracks: filtered, total: filtered.length, offset: q.offset ?? 0, limit: 100, has_more: false };
            }
            return null;
        });

        const { wrapper } = await mountLibrary();
        const chip = () => wrapper.find('[data-testid="library-chip-downloaded"]');
        expect(chip().text()).toContain('12');

        // Aplicar el chip: la consulta lleva la dimensión y el total de la
        // cabecera cambia, pero el contador del chip no se recalcula.
        await chip().trigger('click');
        await flushPromises();
        await flushPromises();
        expect(chip().attributes('aria-pressed')).toBe('true');
        expect(chip().text()).toContain('12');
        expect(wrapper.text()).toContain('2 Tracks');

        // Retirarlo: vuelve el filtro fuera y el contador sigue siendo el
        // del servidor sin la condición.
        await chip().trigger('click');
        await flushPromises();
        await flushPromises();
        expect(chip().attributes('aria-pressed')).toBe('false');
        expect(chip().text()).toContain('12');
        expect(wrapper.text()).toContain('2 Tracks');
    });

    it('el chip Álbumes cuenta álbumes distintos y navega a su pestaña', async () => {
        mockLibraryInvoke((cmd) => {
            if (cmd === 'query_library') {
                return pageWithCounts([createTestTrack(1, 'One')], {
                    total: 1, favorites: 0, downloaded: 0, inPlaylists: 0, albums: 7, byService: [], byAccount: [],
                });
            }
            return null;
        });

        const { wrapper, router } = await mountLibrary({ q: 'amo', sort: 'title' });
        const albums = wrapper.find('[data-testid="library-chip-albums"]');
        expect(albums.attributes('disabled')).toBeUndefined();
        expect(albums.text()).toContain('Albums');
        expect(albums.text()).toContain('7');

        await albums.trigger('click');
        await flushPromises();
        expect(router.currentRoute.value.path).toBe('/library/albums');
        // Compatibles con la lista de álbumes: texto y orden.
        expect(router.currentRoute.value.query.q).toBe('amo');
        expect(router.currentRoute.value.query.sort).toBe('title');
    });

    it('el chip Artistas cuenta artistas distintos y navega a su pestaña', async () => {
        mockLibraryInvoke((cmd) => {
            if (cmd === 'query_library') {
                return pageWithCounts([createTestTrack(1, 'One')], {
                    total: 1, favorites: 0, downloaded: 0, inPlaylists: 0, albums: 4, artists: 9, byService: [], byAccount: [],
                });
            }
            return null;
        });

        const { wrapper, router } = await mountLibrary({ q: 'amo', sort: 'title' });
        const artists = wrapper.find('[data-testid="library-chip-artists"]');
        expect(artists.attributes('disabled')).toBeUndefined();
        expect(artists.text()).toContain('Artists');
        expect(artists.text()).toContain('9');

        await artists.trigger('click');
        await flushPromises();
        expect(router.currentRoute.value.path).toBe('/library/artists');
        // Compatibles con la lista de artistas: texto y orden.
        expect(router.currentRoute.value.query.q).toBe('amo');
        expect(router.currentRoute.value.query.sort).toBe('title');
    });

    // #336: el tooltip del chip Artistas ya no promete «el filtro actual»: al
    // abrir la lista solo heredan texto y orden (sin estado de descarga,
    // calidad ni favoritos), y eso es lo que dice.
    it('el tooltip del chip Artistas dice qué estado viaja de verdad', async () => {
        mockLibraryInvoke((cmd) => {
            if (cmd === 'query_library') {
                return pageWithCounts([createTestTrack(1, 'One')], {
                    total: 1, favorites: 0, downloaded: 0, inPlaylists: 0, albums: 4, artists: 9, byService: [], byAccount: [],
                });
            }
            return null;
        });

        const { wrapper } = await mountLibrary({ q: 'amo', sort: 'title' });
        const artists = wrapper.find('[data-testid="library-chip-artists"]');
        expect(artists.attributes('title')).toBe(
            'Browse artists with at least one live track; only the search text and order carry over to the artists list'
        );
        expect(artists.attributes('title')).not.toContain('current filter');
    });

    it('cuarentena aplica su modo con el contador real y duplicados filtra con el suyo', async () => {
        const queries: Record<string, unknown>[] = [];
        mockLibraryInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                queries.push((args?.query ?? {}) as Record<string, unknown>);
                return pageWithCounts([createTestTrack(1, 'One')], {
                    total: 1, favorites: 0, downloaded: 0, inPlaylists: 0, albums: 0, artists: 0, duplicates: 2, quarantine: 3, byService: [], byAccount: [],
                });
            }
            return null;
        });

        const { wrapper, router } = await mountLibrary();

        // Cuarentena (L09, #457/#466): el contador es el conjunto `only` con
        // el filtro actual y el chip aplica/retira ese modo. Duplicados
        // (107b/#447) cuenta las pistas con ISRC/huella compartidos.
        const quarantine = wrapper.find('[data-testid="library-chip-quarantine"]');
        const duplicates = wrapper.find('[data-testid="library-chip-duplicates"]');
        expect(quarantine.attributes('disabled')).toBeUndefined();
        expect(quarantine.attributes('title')).not.toContain('#72');
        expect(quarantine.text()).toContain('3');

        expect(duplicates.attributes('disabled')).toBeUndefined();
        expect(duplicates.attributes('title')).toContain('ISRC');
        expect(duplicates.text()).toContain('2');

        // El chip de cuarentena aplica `only` (modo por defecto: exclude).
        await quarantine.trigger('click');
        await flushPromises();
        await flushPromises();
        expect((queries[queries.length - 1] as Record<string, unknown>).quarantine).toBe('only');
        expect(quarantine.attributes('aria-pressed')).toBe('true');
        // El contador no cambia al aplicar el modo: coincide con el total.
        expect(quarantine.text()).toContain('3');

        // El selector cubre `include` sin inventar otra dimensión.
        await wrapper.find('[data-testid="library-quarantine-mode"]').setValue('include');
        await flushPromises();
        await flushPromises();
        expect((queries[queries.length - 1] as Record<string, unknown>).quarantine).toBe('include');

        // Volver al defecto retira el filtro. La página de `exclude` sigue en
        // la caché de páginas (L13): el estado se comprueba por el chip, no
        // exigiendo otra consulta.
        await wrapper.find('[data-testid="library-quarantine-mode"]').setValue('exclude');
        await flushPromises();
        await flushPromises();
        expect(quarantine.attributes('aria-pressed')).toBe('false');
        expect(wrapper.text()).toContain('1 Tracks');

        // Duplicados escribe la dimensión en la consulta y en la URL.
        await duplicates.trigger('click');
        await flushPromises();
        await flushPromises();
        expect((queries[queries.length - 1] as Record<string, unknown>).duplicates).toBe('only');
        expect(router.currentRoute.value.query.duplicates).toBe('only');
    });

    it('el contador del chip aparece como — hasta que resuelven los contadores aparte (#619)', async () => {
        // La página no trae contadores (#619) y la llamada aparte sigue
        // pendiente: el chip no muestra un cero inventado.
        mockLibraryInvoke((cmd) => {
            if (cmd === 'query_library_counts') return new Promise(() => {});
            if (cmd === 'query_library') {
                return { tracks: [createTestTrack(1, 'One')], total: 1, offset: 0, limit: 100, has_more: false };
            }
            return null;
        });
        const { wrapper } = await mountLibrary();
        const counts = wrapper.findAll('[data-testid="library-chip-count"]');
        expect(counts.length).toBe(5);
        for (const el of counts) {
            expect(el.text()).toBe('—');
        }
    });

    it('el chip Descargadas escribe la dimensión en la consulta y en la URL', async () => {
        const queries: Record<string, unknown>[] = [];
        mockLibraryInvoke((cmd, args) => {
            if (cmd === 'query_library') {
                queries.push((args?.query ?? {}) as Record<string, unknown>);
                return pageWithCounts([createTestTrack(1, 'One', 'downloaded')], {
                    total: 1, favorites: 0, downloaded: 1, inPlaylists: 0, albums: 0, byService: [], byAccount: [],
                });
            }
            return null;
        });

        const { wrapper, router } = await mountLibrary();

        await wrapper.find('[data-testid="library-chip-downloaded"]').trigger('click');
        await flushPromises();
        await flushPromises();

        const last = queries[queries.length - 1] as { downloadStatuses?: string[] };
        expect(last.downloadStatuses).toEqual(['downloaded']);
        expect(router.currentRoute.value.query.dl).toBe('downloaded');

        await wrapper.find('[data-testid="library-chip-downloaded"]').trigger('click');
        await flushPromises();
        await flushPromises();
        // L13 (#110): volver al filtro anterior se sirve de la caché de
        // páginas — no hay una consulta nueva. Lo que debe volver es el
        // estado: la URL queda sin la dimensión y las filas son las del
        // filtro vacío (la primera página ya pedida).
        const emptyStatusQueries = queries.filter((query) => {
            const statuses = (query as { downloadStatuses?: string[] }).downloadStatuses;
            return Array.isArray(statuses) && statuses.length === 0;
        });
        expect(emptyStatusQueries.length).toBeGreaterThanOrEqual(1);
        expect(router.currentRoute.value.query.dl).toBeUndefined();
        expect(wrapper.text()).toContain('One');
    });
});

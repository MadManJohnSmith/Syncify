/**
 * LibraryTabRoutes.spec.ts — L03 (#100, spec #96): armazón de pestañas de
 * la biblioteca.
 *
 * - /library sigue siendo la vista de pistas;
 * - /library/albums ya es la lista real de L07 (#104), /library/artists la
 *   de L08 (#105) y /library/duplicates la vista real de 107b (#447);
 * - el cambio de pestaña conserva los filtros compatibles (texto y orden)
 *   y descarta los que no aplican;
 * - Playlists y descargas conservan sus vistas y rutas actuales.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory, RouterView } from 'vue-router'
import { defineComponent, h } from 'vue'
import { routes } from '@/main'
import { mockInvoke, resetMocks } from '../setup'
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'
import type { LibraryTrack } from '@/api/types'

function createTestTrack(id: number): LibraryTrack {
    return {
        id,
        title: `Track ${id}`,
        artist_name: 'Artist',
        artist_id: null,
        album_name: 'Album',
        album_id: null,
        duration_ms: 180000,
        isrc: `TEST${id}`,
        services: 'Spotify',
        quality: '320kbps',
        download_status: 'not_downloaded',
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

function libraryHandler() {
    return (cmd: string) => {
        if (cmd === 'query_library') {
            return { tracks: [createTestTrack(1)], total: 1, offset: 0, limit: 100, has_more: false };
        }
        if (cmd === 'query_library_albums') {
            return { albums: [], total: 0, offset: 0, limit: 100, hasMore: false };
        }
        if (cmd === 'query_library_artists') {
            return { artists: [], total: 0, offset: 0, limit: 100, hasMore: false };
        }
        return [];
    };
}

/** Host mínimo con <router-view>: el wiring de rutas es el real (`routes`
 * de main.ts) sin el shell de App — su <transition mode="out-in"> no
 * completa en jsdom y bloquearía el intercambio de vista tras navegar. */
const RouterHost = defineComponent({
    name: 'RouterHost',
    setup: () => () => h('div', [h(RouterView)]),
})

async function mountAt(path: string) {
    const router = createRouter({ history: createMemoryHistory(), routes })
    await router.push(path)
    await router.isReady()
    const wrapper = mount(RouterHost, { global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

/** La navegación con componentes asíncronos necesita más vueltas del loop
 * de eventos de las que da flushPromises: se espera activamente al path. */
async function waitForNavigation(router: ReturnType<typeof createRouter>, path: string) {
    for (let i = 0; i < 100; i++) {
        if (router.currentRoute.value.path === path) {
            await flushPromises()
            await flushPromises()
            return
        }
        await new Promise((resolve) => setTimeout(resolve, 20))
    }
    throw new Error(`la navegación a ${path} no completó`)
}

describe('LibraryTabRoutes — armazón de pestañas (L03 #100)', () => {
    beforeEach(() => {
        resetMocks()
        resetLibraryTabCachesForTests()
        mockInvoke(libraryHandler())
        document.body.innerHTML = ''
    })

    it('/library/duplicates es la vista real de duplicados (107b #447), no el placeholder', async () => {
        const { wrapper } = await mountAt('/library/duplicates');
        expect(wrapper.find('[data-testid="library-tab-placeholder"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="library-duplicates-view"]').exists()).toBe(true);
        // Sin clústeres en el mock, la vista no inventa filas de pista.
        expect(wrapper.find('[data-testid="duplicates-empty"]').exists()).toBe(true);
        expect(wrapper.findAll('.track-row').length).toBe(0);
    });

    it('volver a pistas desde la pestaña de duplicados restaura la vista de biblioteca', async () => {
        const { wrapper, router } = await mountAt('/library/duplicates');
        const calls: string[] = [];
        const handler = libraryHandler();
        mockInvoke((cmd) => {
            calls.push(cmd);
            return handler(cmd);
        });
        await wrapper.find('[data-testid="library-tab-tracks"]').trigger('click');
        await waitForNavigation(router, '/library');
        expect(router.currentRoute.value.path).toBe('/library');
        expect(wrapper.find('[data-testid="library-tabs"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="library-chips"]').exists()).toBe(true);
        // No basta con los contenedores: la lista de pistas se vuelve a cargar.
        expect(calls).toContain('query_library');
        const rows = wrapper.findAll('.track-row');
        expect(rows.length).toBeGreaterThan(0);
        expect(rows[0].text()).toContain('Track 1');
    });

    it('cambiar a una pestaña de armazón conserva el texto y descarta las dimensiones de pista', async () => {
        const { wrapper, router } = await mountAt('/library?q=amo&sort=title&dir=asc&dl=downloaded&fav=1');
        await wrapper.find('[data-testid="library-tab-albums"]').trigger('click');
        await waitForNavigation(router, '/library/albums');

        expect(router.currentRoute.value.path).toBe('/library/albums');
        // Compatibles: texto y orden. No compatibles con la lista de
        // álbumes: estado de descarga y favoritos.
        expect(router.currentRoute.value.query.q).toBe('amo');
        expect(router.currentRoute.value.query.sort).toBe('title');
        expect(router.currentRoute.value.query.dir).toBe('asc');
        expect(router.currentRoute.value.query.dl).toBeUndefined();
        expect(router.currentRoute.value.query.fav).toBeUndefined();
    });
});

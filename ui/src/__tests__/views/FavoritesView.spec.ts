/**
 * FavoritesView.spec.ts — P16 (#147, spec #130): vista de Favoritos.
 *
 * Contrato:
 * - las dos rejillas cargan datos reales del backend (`get_favorites_albums`
 *   con stubs incluidos y `get_favorites_artists`), con paginación por
 *   offset/limit y el filtro de servicio viajando al backend;
 * - reproducir un álbum carga sus pistas (get_album) y las encola en orden
 *   vía replaceQueueAndPlay; encolar las añade al final con enqueue;
 * - un álbum sin tracklist expandida no llama al player: avisa;
 * - abrir ficha va a /album/:id y el artista a /artist/:id (sin top-tracks
 *   inventados: el detalle pide los suyos);
 * - estado vacío honesto por rejilla y «N+» cuando puede haber más páginas.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import FavoritesView from '@/views/FavoritesView.vue'
import { useToast } from '@/composables/useToast'
import { emitMockEvent, mockInvoke, resetMocks } from '../setup'
import type { FavoriteAlbumItem } from '@/api/library'

const mockPlayerReplaceQueue = vi.fn().mockResolvedValue(undefined)
const mockPlayerEnqueue = vi.fn().mockResolvedValue('queued')
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({
        replaceQueueAndPlay: mockPlayerReplaceQueue,
        enqueue: mockPlayerEnqueue,
    }),
}))

function favoriteAlbum(id: number, overrides: Partial<FavoriteAlbumItem> = {}): FavoriteAlbumItem {
    return {
        id,
        service_album_id: `svc-${id}`,
        title: `Album ${id}`,
        artist: `Artist ${id}`,
        upc: null,
        cover_art_url: null,
        service: 'spotify',
        total_tracks: 10,
        release_date: '2020-01-01',
        favorited_at: '2026-01-01T00:00:00Z',
        ...overrides,
    }
}

async function mountFavorites() {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/favorites', name: 'Favorites', component: FavoritesView },
            { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div data-testid="album-detail-stub" />' } },
            { path: '/artist/:id', name: 'ArtistDetail', component: { template: '<div data-testid="artist-detail-stub" />' } },
        ],
    })
    await router.push('/favorites')
    await router.isReady()
    const wrapper = mount(FavoritesView, { global: { plugins: [router] } })
    await flushPromises()
    await flushPromises()
    return { wrapper, router }
}

describe('FavoritesView — rejillas de favoritos (P16 #147)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
        // El toast es un singleton de módulo: se vacía para asertar sin ruido.
        for (const t of [...useToast().toasts.value]) useToast().dismiss(t.id)
        document.body.innerHTML = ''
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_albums') return [];
            if (cmd === 'get_favorites_artists') return [];
            if (cmd === 'get_services') return [];
            return null;
        })
    })

    it('recarga las rejillas cuando termina una sincronización de favoritos', async () => {
        let albums = [favoriteAlbum(1)];
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_albums') return albums;
            if (cmd === 'get_favorites_artists') return [];
            return null;
        });
        const { wrapper } = await mountFavorites();
        expect(wrapper.findAll('[data-testid="favorites-album-card"]')).toHaveLength(1);

        albums = [favoriteAlbum(1), favoriteAlbum(2)];
        emitMockEvent('syncify:favorites_sync_completed', { service: 'tidal' });
        await flushPromises();
        await flushPromises();

        expect(wrapper.findAll('[data-testid="favorites-album-card"]')).toHaveLength(2);
    });

    it('reproducir un álbum encola sus pistas en orden vía replaceQueueAndPlay', async () => {
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(42, { title: 'Favourite', artist: 'Iron Maiden', cover_art_url: 'https://cdn.test/cover.jpg' })];
            if (cmd === 'get_album') {
                expect(args).toMatchObject({ albumId: 42 });
                return {
                    id: 42,
                    title: 'Favourite',
                    artist_name: 'Iron Maiden',
                    cover_art_url: 'https://cdn.test/cover.jpg',
                    tracks: [
                        { id: 201, title: 'Track A', artist_name: 'Iron Maiden' },
                        { id: 202, title: 'Track B', artist_name: 'Iron Maiden' },
                    ],
                };
            }
            return null;
        });

        const { wrapper } = await mountFavorites();
        await wrapper.find('[data-testid="favorites-album-play"]').trigger('click');
        await flushPromises();

        expect(mockPlayerReplaceQueue).toHaveBeenCalledTimes(1);
        expect(mockPlayerReplaceQueue.mock.calls[0][0]).toEqual([
            { id: 201, title: 'Track A', artist: 'Iron Maiden', album: 'Favourite', coverUrl: 'https://cdn.test/cover.jpg' },
            { id: 202, title: 'Track B', artist: 'Iron Maiden', album: 'Favourite', coverUrl: 'https://cdn.test/cover.jpg' },
        ]);
        // Reproducir no es descargar (eso es P17).
        expect(mockPlayerEnqueue).not.toHaveBeenCalled();
    });

    it('un álbum sin pistas indexadas avisa y no toca el player', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(5, { title: 'Stub album' })];
            if (cmd === 'get_album') return { id: 5, title: 'Stub album', artist_name: 'X', tracks: [] };
            return null;
        });

        const { wrapper } = await mountFavorites();
        await wrapper.find('[data-testid="favorites-album-play"]').trigger('click');
        await flushPromises();

        expect(mockPlayerReplaceQueue).not.toHaveBeenCalled();
        expect(mockPlayerEnqueue).not.toHaveBeenCalled();
        expect(useToast().toasts.value.some((t) => t.type === 'warning' && t.title === 'No indexed tracks')).toBe(true);
    });

    it('pide la página siguiente solo cuando la página vino completa, y el contador marca el truncajo con «+»', async () => {
        const albumCalls: any[] = [];
        const fullPage = Array.from({ length: 100 }, (_, i) => favoriteAlbum(i + 1));
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_albums') {
                albumCalls.push(args);
                if ((args?.offset ?? 0) === 0) return fullPage;
                return [favoriteAlbum(101), favoriteAlbum(102)];
            }
            return null;
        });

        const { wrapper } = await mountFavorites();
        expect(wrapper.find('[data-testid="favorites-total"]').text()).toContain('100+ albums');
        expect(wrapper.find('[data-testid="favorites-albums-more"]').exists()).toBe(true);

        await wrapper.find('[data-testid="favorites-albums-more"]').trigger('click');
        await flushPromises();

        expect(albumCalls[1]).toMatchObject({ offset: 100, limit: 100 });
        // Página parcial: ya no hay «más» ni truncajo.
        expect(wrapper.find('[data-testid="favorites-albums-more"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="favorites-total"]').text()).toContain('102 albums');
    });

    it('descargar un álbum favorito crea UN job D07 visible en la vista', async () => {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(42, { title: 'Favourite' })];
            if (cmd === 'get_favorites_artists') return [];
            if (cmd === 'estimate_download_job') {
                return {
                    total: 12,
                    bySource: [],
                    byDestination: [],
                    byCapacity: { hires: 0, lossless: 12, high: 0, lossy: 0, unknown: 0 },
                    estimatedSizeMb: 420,
                };
            }
            if (cmd === 'create_download_job') return { jobId: 77 };
            return null;
        });

        const { wrapper } = await mountFavorites();
        await wrapper.find('[data-testid="favorites-album-download"]').trigger('click');
        await flushPromises();

        const estimate = calls.find(call => call.cmd === 'estimate_download_job');
        expect(estimate?.args?.request).toMatchObject({
            kind: 'album',
            filter: { albumId: 42 },
        });
        expect(estimate?.args?.request?.sourceService).toBeUndefined();
        const create = calls.find(call => call.cmd === 'create_download_job');
        expect(create?.args?.request).toMatchObject({
            kind: 'album',
            label: 'Favourite',
            // #606: sin techo global, el job pide la mejor calidad; nunca
            // vuelve a fijar `lossless` a mano.
            qualityPreference: 'hires',
            filter: { albumId: 42 },
        });
        expect(wrapper.find('[data-testid="download-job-status"][data-job-id="77"]').exists()).toBe(true);
        expect(useToast().toasts.value.some(t => t.title === 'Download job created')).toBe(true);
    });

    it('respeta el techo global de calidad al descargar un favorito', async () => {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(43, { title: 'Capped' })];
            if (cmd === 'get_favorites_artists') return [];
            if (cmd === 'get_global_max_quality') return 'lossless';
            if (cmd === 'estimate_download_job') {
                return {
                    total: 4,
                    bySource: [],
                    byDestination: [],
                    byCapacity: { hires: 0, lossless: 4, high: 0, lossy: 0, unknown: 0 },
                    estimatedSizeMb: 140,
                };
            }
            if (cmd === 'create_download_job') return { jobId: 79 };
            return null;
        });

        const { wrapper } = await mountFavorites();
        await wrapper.find('[data-testid="favorites-album-download"]').trigger('click');
        await flushPromises();

        const create = calls.find(call => call.cmd === 'create_download_job');
        expect(create?.args?.request).toMatchObject({
            kind: 'album',
            qualityPreference: 'lossless',
            filter: { albumId: 43 },
        });
    });
});

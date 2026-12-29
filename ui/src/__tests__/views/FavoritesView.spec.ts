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
import type { FavoriteAlbumItem, FavoriteArtistItem, FavoriteTrackItem } from '@/api/library'
import { clearScrollPositionsForTests } from '@/utils/scrollMemory'

const mockPlayerReplaceQueue = vi.fn().mockResolvedValue(undefined)
const mockPlayerEnqueue = vi.fn().mockResolvedValue('queued')
const mockPlayerEnqueueMany = vi.fn().mockResolvedValue('queued')
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({
        replaceQueueAndPlay: mockPlayerReplaceQueue,
        enqueue: mockPlayerEnqueue,
        enqueueMany: mockPlayerEnqueueMany,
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

function favoriteArtist(id: number, overrides: Partial<FavoriteArtistItem> = {}): FavoriteArtistItem {
    return {
        id,
        service_artist_id: `svc-${id}`,
        name: `Artist ${id}`,
        image_url: null,
        service: 'tidal',
        favorited_at: '2026-01-01T00:00:00Z',
        ...overrides,
    }
}

/** Filas cargadas en la lista virtual (vista de lista): alto del espaciador / alto de fila. */
function loadedRowCount(wrapper: { find: (selector: string) => { element: Element } }, rowSelector: string): number {
    const row = wrapper.find(rowSelector).element as HTMLElement
    const spacer = row.parentElement!.parentElement as HTMLElement
    return parseFloat(spacer.style.height) / parseFloat(row.style.height)
}

async function mountFavorites(path = '/favorites') {
    const router = createRouter({
        history: createMemoryHistory(),
        routes: [
            { path: '/favorites', name: 'Favorites', component: FavoritesView },
            { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div data-testid="album-detail-stub" />' } },
            { path: '/artist/:id', name: 'ArtistDetail', component: { template: '<div data-testid="artist-detail-stub" />' } },
        ],
    })
    await router.push(path)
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
        clearScrollPositionsForTests()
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

    it('al volver de una ficha restaura el scroll y la pestaña activa (#797)', async () => {
        const albumsPage = Array.from({ length: 100 }, (_, i) => favoriteAlbum(i + 1))
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_albums') return albumsPage;
            if (cmd === 'get_favorites_artists') return [favoriteArtist(7)];
            return null;
        });
        const sizes = { scrollHeight: 5000, clientHeight: 500 }
        const spy = (el: HTMLElement) => {
            Object.defineProperty(el, 'scrollHeight', { configurable: true, get: () => sizes.scrollHeight })
            Object.defineProperty(el, 'clientHeight', { configurable: true, get: () => sizes.clientHeight })
        }
        const first = await mountFavorites('/favorites?tab=artists');
        const main1 = first.wrapper.find('[data-testid="favorites-scroller"]').element as HTMLElement
        spy(main1)
        main1.scrollTop = 1234
        await first.wrapper.find('[data-testid="favorites-scroller"]').trigger('scroll')
        // Abrir una ficha desmonta la vista.
        first.wrapper.unmount()

        const second = await mountFavorites('/favorites?tab=artists');
        // jsdom crea el elemento nuevo sin altura: se simula como el navegador.
        const main2 = second.wrapper.find('[data-testid="favorites-scroller"]').element as HTMLElement
        expect(second.router.currentRoute.value.query.tab).toBe('artists')
        spy(main2)
        // El contenido ya está cargado: restaurar tras el primer render usable.
        await flushPromises()
        expect(main2.scrollTop).toBe(1234)
    });

    it('no restaura nada si la pestaña no tenía scroll guardado', async () => {
        const { wrapper } = await mountFavorites();
        expect((wrapper.find('[data-testid="favorites-scroller"]').element as HTMLElement).scrollTop).toBe(0)
    });

    it('recarga las rejillas cuando termina una sincronización de favoritos', async () => {
        let albums = [favoriteAlbum(1)];
        const albumCalls: Array<Record<string, unknown> | undefined> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_albums') {
                albumCalls.push(args);
                return albums;
            }
            if (cmd === 'get_favorites_artists') return [];
            return null;
        });
        const { wrapper } = await mountFavorites('/favorites?tab=albums');
        expect(wrapper.findAll('[data-testid="favorites-album-card"]')).toHaveLength(1);
        albumCalls.length = 0;

        // L-83: tres cuentas que terminan casi a la vez dan un solo refresco
        // silencioso (sin esqueletos).
        vi.useFakeTimers();
        try {
            albums = [favoriteAlbum(1), favoriteAlbum(2)];
            emitMockEvent('syncify:favorites_sync_completed', { service: 'tidal' });
            emitMockEvent('syncify:favorites_sync_completed', { service: 'qobuz' });
            emitMockEvent('syncify:favorites_sync_completed', { service: 'spotify' });
            await vi.advanceTimersByTimeAsync(400);
        } finally {
            vi.useRealTimers();
        }
        expect(wrapper.find('[data-testid="favorites-albums-loading"]').exists()).toBe(false);
        await flushPromises();

        expect(albumCalls).toHaveLength(1);
        expect(albumCalls[0]?.offset).toBe(0);
        expect(albumCalls[0]?.limit).toBe(100);
        expect(wrapper.findAll('[data-testid="favorites-album-card"]')).toHaveLength(2);
    });

    it('carga ambas rejillas del backend con stubs incluidos y paginación por página completa', async () => {
        const albumCalls: any[] = [];
        const artistCalls: any[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_albums') {
                albumCalls.push(args);
                return [favoriteAlbum(1), favoriteAlbum(2, { service: 'qobuz' }), favoriteAlbum(3, { service: 'tidal', favorite_services: ['qobuz', 'tidal'] })];
            }
            if (cmd === 'get_favorites_artists') {
                artistCalls.push(args);
                return [favoriteArtist(7, { local_only: true })];
            }
            return null;
        });

        const { wrapper } = await mountFavorites('/favorites?tab=albums');
        expect(wrapper.findAll('[data-testid="favorites-album-card"]')).toHaveLength(3);
        expect(wrapper.findAll('[data-testid="favorites-artist-card"]')).toHaveLength(0);
        expect(wrapper.find('[data-testid="favorites-total"]').text()).toContain('3 albums');
        expect(wrapper.find('[data-testid="favorites-total"]').text()).toContain('1 artists');

        // Datos reales en pantalla, no decoraciones.
        const cards = wrapper.findAll('[data-testid="favorites-album-card"]');
        expect(cards[0].text()).toContain('Album 1');
        expect(cards[0].text()).toContain('Artist 1');
        expect(cards[0].find('[data-testid="favorites-album-service"]').text()).toBe('spotify');
        expect(cards[1].find('[data-testid="favorites-album-service"]').text()).toBe('qobuz');
        // L-67: con orígenes reales se ven los logos de cada servicio.
        const origins = cards[2].find('[data-testid="favorites-album-service"]');
        expect(origins.attributes('title')).toBe('Favorite on Qobuz, Tidal');
        expect(origins.findAll('[data-service-logo]').map(l => l.attributes('data-service-logo'))).toEqual(['qobuz', 'tidal']);
        // L-65: un corazón que ningún servicio aceptó se marca como «Local favorite».
        await wrapper.find('[data-testid="favorites-tab-artists"]').trigger('click');
        await flushPromises();
        expect(wrapper.findAll('[data-testid="favorites-artist-card"]')).toHaveLength(1);
        const artistBadge = wrapper.find('[data-testid="favorites-artist-service"]');
        expect(artistBadge.attributes('data-local-favorite')).toBe('true');

        // Contrato IPC: stubs incluidos, primera página, tamaño de página fijo.
        expect(albumCalls[0]).toMatchObject({ offset: 0, limit: 100, includeStubs: true });
        expect(artistCalls[0]).toMatchObject({ offset: 0, limit: 100 });
    });

    it.each([
        {
            name: 'con pistas',
            favorite: { title: 'Favourite', artist: 'Iron Maiden', cover_art_url: 'https://cdn.test/cover.jpg' },
            album: {
                id: 42,
                title: 'Favourite',
                artist_name: 'Iron Maiden',
                cover_art_url: 'https://cdn.test/cover.jpg',
                tracks: [
                    { id: 201, title: 'Track A', artist_name: 'Iron Maiden' },
                    { id: 202, title: 'Track B', artist_name: 'Iron Maiden' },
                ],
            },
            check: () => {
                expect(mockPlayerReplaceQueue).toHaveBeenCalledTimes(1);
                expect(mockPlayerReplaceQueue.mock.calls[0][0]).toEqual([
                    { id: 201, title: 'Track A', artist: 'Iron Maiden', album: 'Favourite', coverUrl: 'https://cdn.test/cover.jpg' },
                    { id: 202, title: 'Track B', artist: 'Iron Maiden', album: 'Favourite', coverUrl: 'https://cdn.test/cover.jpg' },
                ]);
                // Reproducir no es descargar (eso es P17).
                expect(mockPlayerEnqueue).not.toHaveBeenCalled();
            },
        },
        {
            name: 'sin pistas indexadas',
            favorite: { title: 'Stub album' },
            album: { id: 5, title: 'Stub album', artist_name: 'X', tracks: [] },
            check: () => {
                expect(mockPlayerReplaceQueue).not.toHaveBeenCalled();
                expect(mockPlayerEnqueue).not.toHaveBeenCalled();
                expect(useToast().toasts.value.some((t) => t.type === 'warning' && t.title === 'No indexed tracks')).toBe(true);
            },
        },
    ])('un álbum sin pistas indexadas avisa y no toca el player: $name', async ({ favorite, album, check }) => {
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(album.id, favorite)];
            if (cmd === 'get_album') {
                expect(args).toMatchObject({ albumId: album.id });
                return album;
            }
            return null;
        });

        const { wrapper } = await mountFavorites('/favorites?tab=albums');
        await wrapper.find('[data-testid="favorites-album-play"]').trigger('click');
        await flushPromises();

        check();
    });

    it('L-87: las tarjetas de álbum y artista se abren con el teclado', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(5)];
            if (cmd === 'get_favorites_artists') return [favoriteArtist(7)];
            return null;
        });
        const { wrapper, router } = await mountFavorites('/favorites?tab=albums');
        const card = wrapper.find('[data-testid="favorites-album-card"]');
        const trigger = card.find('button[type="button"]');
        expect(trigger.exists()).toBe(true);
        expect(trigger.attributes('aria-label')).toBe('Open album Album 5');
        await trigger.trigger('click');
        await flushPromises();
        expect(router.currentRoute.value.fullPath).toBe('/album/5');
    });

    it('L-82: filtro, búsqueda, orden y vista sobreviven a volver a la vista', async () => {
        const trackCalls: Array<Record<string, unknown> | undefined> = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_tracks') {
                trackCalls.push(args);
                return [favoriteTrack(1, { title: 'Beta' }), favoriteTrack(2, { title: 'Alpha' })];
            }
            return [];
        });
        const { wrapper, router } = await mountFavorites('/favorites?tab=tracks&service=qobuz&q=a&sort=title');
        expect(trackCalls[0]).toMatchObject({ service: 'qobuz', search: 'a', sort: 'title' });
        expect((wrapper.find('[data-testid="favorites-tracks-filter"]').element as HTMLInputElement).value).toBe('a');
        expect((wrapper.find('[data-testid="favorites-tracks-sort"]').element as HTMLSelectElement).value).toBe('title');
        const ids = wrapper.findAll('[data-testid="favorites-track-row"]').map((r) => r.attributes('data-track-id'));
        // El orden es el del backend: la vista no reordena las filas cargadas.
        expect(ids).toEqual(['1', '2']);

        await wrapper.find('[data-testid="favorites-tracks-sort"]').setValue('artist');
        await flushPromises();
        expect(router.currentRoute.value.query.sort).toBe('artist');
        expect(router.currentRoute.value.query.service).toBe('qobuz');
    });

    it('L-88: mientras carga, el conteo no dice «0»', async () => {
        mockInvoke((cmd) => (cmd === 'get_favorites_tracks' ? new Promise(() => {}) : []));
        const { wrapper } = await mountFavorites();
        expect(wrapper.find('[data-testid="favorites-total"]').text().startsWith('… tracks')).toBe(true);
    });

    it('L-81: reproducir un álbum usa el artista de cada pista', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(5, { artist: 'Various Artists' })];
            if (cmd === 'get_album') {
                return {
                    id: 5, title: 'Album 5', artist_name: 'Various Artists', release_year: null, cover_art_url: null,
                    track_count: 2, total_duration_ms: 0, genre: null,
                    tracks: [
                        { id: 51, title: 'One', artist_name: 'Singer A', duration_ms: null, track_number: 1 },
                        { id: 52, title: 'Two', artist_name: null, duration_ms: null, track_number: 2 },
                    ],
                };
            }
            return null;
        });
        const { wrapper } = await mountFavorites('/favorites?tab=albums');
        await wrapper.find('[data-testid="favorites-album-play"]').trigger('click');
        await flushPromises();
        const queued = mockPlayerReplaceQueue.mock.calls[0][0] as Array<{ artist: string }>;
        expect(queued.map((t) => t.artist)).toEqual(['Singer A', 'Various Artists']);
    });

    it('el filtro de servicio viaja al backend y recarga ambas rejillas desde offset 0', async () => {
        const albumCalls: any[] = [];
        const artistCalls: any[] = [];
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_albums') {
                albumCalls.push(args);
                return albumCalls.length > 1 ? [favoriteAlbum(2, { service: 'qobuz' })] : [favoriteAlbum(1)];
            }
            if (cmd === 'get_favorites_artists') {
                artistCalls.push(args);
                return [];
            }
            if (cmd === 'get_services') {
                return [
                    { id: 1, name: 'spotify', supports_download: 1, max_quality: null },
                    { id: 2, name: 'qobuz', supports_download: 1, max_quality: null },
                    { id: 3, name: 'local', supports_download: 0, max_quality: null },
                ];
            }
            if (cmd === 'get_accounts') {
                return [
                    { id: 1, service_id: 2, service_name: 'qobuz', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                    { id: 2, service_id: 1, service_name: 'spotify', display_name: null, email: null, is_active: false, last_synced: null, created_at: null },
                    { id: 3, service_id: 3, service_name: 'local', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                ];
            }
            return null;
        });

        const { wrapper } = await mountFavorites('/favorites?tab=albums');
        // La píldora muestra el nombre del servicio; al backend viaja su clave («qobuz», abajo).
        const filterText = wrapper.find('[data-testid="favorites-filter-service"]').text();
        expect(filterText).toContain('Qobuz');
        // L-79: sin píldora para un servicio sin cuenta activa, y «Local» una sola vez.
        expect(filterText.includes('Spotify')).toBe(false);
        expect(filterText.match(/Local/g)?.length).toBe(1);
        // La pestaña de Spotify no existe, así que el resto del test usa Qobuz.

        // El servicio es una píldora del filtro estándar (06 · Downloads).
        await wrapper.get('[data-testid="favorites-service-qobuz"]').trigger('click');
        await flushPromises();

        expect(albumCalls[albumCalls.length - 1]).toMatchObject({ service: 'qobuz', offset: 0, includeStubs: true });
        expect(artistCalls[artistCalls.length - 1]).toMatchObject({ service: 'qobuz', offset: 0 });
        // El filtro aplica a ambas rejillas: la de álbumes se recargó con la página nueva.
        const cards = wrapper.findAll('[data-testid="favorites-album-card"]');
        expect(cards).toHaveLength(1);
        expect(cards[0].text()).toContain('Album 2');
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

        const { wrapper } = await mountFavorites('/favorites?tab=albums');
        expect(wrapper.find('[data-testid="favorites-total"]').text()).toContain('100+ albums');
        expect(wrapper.find('[data-testid="favorites-albums-more"]').exists()).toBe(true);

        await wrapper.find('[data-testid="favorites-albums-more"]').trigger('click');
        await flushPromises();

        expect(albumCalls[1]).toMatchObject({ offset: 100, limit: 100 });
        // Página parcial: ya no hay «más» ni truncajo.
        expect(wrapper.find('[data-testid="favorites-albums-more"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="favorites-total"]').text()).toContain('102 albums');
    });

    it.each([
        {
            name: 'sin techo (hires)',
            albumId: 42,
            title: 'Favourite',
            maxQuality: null,
            estimate: {
                total: 12,
                bySource: [],
                byDestination: [],
                byCapacity: { hires: 0, lossless: 12, high: 0, lossy: 0, unknown: 0 },
                estimatedSizeMb: 420,
            },
            jobId: 77,
            expectedQuality: 'hires',
            expectNoSourceService: true,
            checkExtra: (wrapper: any) => {
                expect(wrapper.find('[data-testid="download-job-status"][data-job-id="77"]').exists()).toBe(true);
                expect(useToast().toasts.value.some(t => t.title === 'Download job created')).toBe(true);
            },
        },
        {
            name: 'con techo global lossless',
            albumId: 43,
            title: 'Capped',
            maxQuality: 'lossless',
            estimate: {
                total: 4,
                bySource: [],
                byDestination: [],
                byCapacity: { hires: 0, lossless: 4, high: 0, lossy: 0, unknown: 0 },
                estimatedSizeMb: 140,
            },
            jobId: 79,
            expectedQuality: 'lossless',
            expectNoSourceService: false,
            checkExtra: () => {},
        },
    ])('descargar un álbum favorito crea UN job D07 visible en la vista: $name', async ({ albumId, title, maxQuality, estimate, jobId, expectedQuality, expectNoSourceService, checkExtra }) => {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(albumId, { title })];
            if (cmd === 'get_favorites_artists') return [];
            if (cmd === 'get_global_max_quality' && maxQuality !== null) return maxQuality;
            if (cmd === 'estimate_download_job') return estimate;
            if (cmd === 'enqueue_downloads') return { jobId };
            return null;
        });

        const { wrapper } = await mountFavorites('/favorites?tab=albums');
        await wrapper.find('[data-testid="favorites-album-download"]').trigger('click');
        await flushPromises();

        const estimateCall = calls.find(call => call.cmd === 'estimate_download_job');
        expect(estimateCall?.args?.request).toMatchObject({
            kind: 'album',
            filter: { albumId },
        });
        if (expectNoSourceService) {
            expect(estimateCall?.args?.request?.sourceService).toBeUndefined();
        }
        const create = calls.find(call => call.cmd === 'enqueue_downloads');
        expect(create?.args?.request).toMatchObject({
            target: 'job',
            request: {
                kind: 'album',
                label: title,
                qualityPreference: expectedQuality,
                filter: { albumId },
            },
        });
        checkExtra(wrapper);
    });

    const estimateOfThree = {
        total: 3,
        bySource: [],
        byDestination: [],
        byCapacity: { hires: 0, lossless: 3, high: 0, lossy: 0, unknown: 0 },
        estimatedSizeMb: 105,
    };

    it('#767: la flecha del álbum pide otra calidad sin abrir el álbum', async () => {
        const calls: { cmd: string; args: any }[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(7)];
            if (cmd === 'get_favorites_artists') return [];
            if (cmd === 'estimate_download_job') return estimateOfThree;
            if (cmd === 'enqueue_downloads') return { jobId: 5 };
            return null;
        });

        const { wrapper, router } = await mountFavorites('/favorites?tab=albums');
        const before = router.currentRoute.value.fullPath;
        await wrapper.find('[data-testid="favorites-album-download-quality"]').trigger('click');
        await flushPromises();
        await wrapper.find('[data-testid="quality-option-high"]').trigger('click');
        await flushPromises();

        const create = calls.find(call => call.cmd === 'enqueue_downloads');
        expect(create?.args.request.request.qualityPreference).toBe('high');
        expect(router.currentRoute.value.fullPath).toBe(before);
    });

    it('#766: si todo el álbum ya está en cola avisa sin tratarlo como error', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(7)];
            if (cmd === 'get_favorites_artists') return [];
            if (cmd === 'estimate_download_job') return estimateOfThree;
            if (cmd === 'enqueue_downloads') {
                throw new Error('enqueue_downloads: AlreadyQueued: all 3 requested tracks are already queued or downloading');
            }
            return null;
        });

        const { wrapper } = await mountFavorites('/favorites?tab=albums');
        await wrapper.find('[data-testid="favorites-album-download"]').trigger('click');
        await flushPromises();

        expect(wrapper.find('[data-testid="favorites-download-error"]').exists()).toBe(false);
        expect(useToast().toasts.value.some(t => t.type === 'info' && t.title === 'Already in the queue')).toBe(true);
    });

    it('un fallo de derecho al descargar un favorito se muestra sin romper la vista', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(7)];
            if (cmd === 'get_favorites_artists') return [];
            if (cmd === 'estimate_download_job') {
                return {
                    total: 3,
                    bySource: [],
                    byDestination: [],
                    byCapacity: { hires: 0, lossless: 3, high: 0, lossy: 0, unknown: 0 },
                    estimatedSizeMb: 105,
                };
            }
            if (cmd === 'enqueue_downloads') {
                throw new Error('RequiresAuth: account has no right to download this album');
            }
            return null;
        });

        const { wrapper } = await mountFavorites('/favorites?tab=albums');
        await wrapper.find('[data-testid="favorites-album-download"]').trigger('click');
        await flushPromises();

        expect(wrapper.find('[data-testid="favorites-download-error"]').text()).toContain('RequiresAuth');
        expect(wrapper.findAll('[data-testid="favorites-album-card"]')).toHaveLength(1);
        expect(wrapper.find('[data-testid="download-job-status"][data-job-id]').exists()).toBe(false);
    });
});

describe('FavoritesView — pestañas Álbumes / Artistas (#743)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
        document.body.innerHTML = ''
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(1)];
            if (cmd === 'get_favorites_artists') return [favoriteArtist(7)];
            if (cmd === 'get_services') return [];
            return null;
        })
    })

    const shown = (wrapper: Awaited<ReturnType<typeof mountFavorites>>['wrapper'], section: string) =>
        wrapper.find(`[data-testid="favorites-${section}-section"]`).exists()

    it('muestra una sección cada vez y la pestaña de artistas llega con un clic', async () => {
        const { wrapper, router } = await mountFavorites()
        // Como en el diseño Stitch, Tracks es la pestaña de entrada.
        expect(shown(wrapper, 'tracks')).toBe(true)
        expect(shown(wrapper, 'albums')).toBe(false)
        expect(shown(wrapper, 'artists')).toBe(false)

        const artistsTab = wrapper.find('[data-testid="favorites-tab-artists"]')
        expect(artistsTab.attributes('role')).toBe('tab')
        await artistsTab.trigger('click')
        await flushPromises()

        expect(artistsTab.attributes('aria-selected')).toBe('true')
        expect(shown(wrapper, 'tracks')).toBe(false)
        expect(shown(wrapper, 'albums')).toBe(false)
        expect(shown(wrapper, 'artists')).toBe(true)
        // La pestaña vive en la URL: volver desde la ficha de un artista la conserva.
        expect(router.currentRoute.value.query.tab).toBe('artists')
    })

    it('abre en la pestaña que dice la URL', async () => {
        const { wrapper } = await mountFavorites('/favorites?tab=artists')
        expect(shown(wrapper, 'artists')).toBe(true)
        expect(shown(wrapper, 'albums')).toBe(false)
        const albums = await mountFavorites('/favorites?tab=albums')
        expect(shown(albums.wrapper, 'albums')).toBe(true)
        expect(shown(albums.wrapper, 'tracks')).toBe(false)
    })
})

function favoriteTrack(id: number, overrides: Partial<FavoriteTrackItem> = {}): FavoriteTrackItem {
    return {
        id,
        service_track_id: `svc-${id}`,
        title: `Track ${id}`,
        artist: `Artist ${id}`,
        album: `Album ${id}`,
        isrc: null,
        cover_art_url: null,
        service: 'qobuz',
        favorited_at: '2026-01-01T00:00:00Z',
        ...overrides,
    }
}

describe('FavoritesView — pestaña Tracks, filtro, orden y cabecera (Stitch)', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
        clearScrollPositionsForTests()
        for (const t of [...useToast().toasts.value]) useToast().dismiss(t.id)
        document.body.innerHTML = ''
    })

    const rows = (wrapper: Awaited<ReturnType<typeof mountFavorites>>['wrapper']) =>
        wrapper.findAll('[data-testid="favorites-track-row"]').map((r) => r.attributes('data-track-id'))

    it('lista los favoritos de pista del backend y pide el filtro de servicio', async () => {
        const calls: Array<Record<string, unknown> | undefined> = []
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_tracks') { calls.push(args); return [favoriteTrack(1), favoriteTrack(2)] }
            return []
        })
        const { wrapper } = await mountFavorites()
        expect(rows(wrapper)).toEqual(['1', '2'])
        expect(wrapper.find('[data-testid="favorites-tab-tracks"]').text()).toMatch(/\(2\)/)
        expect(calls[0]).toMatchObject({ offset: 0, limit: 100 })
    })

    it('búsqueda y orden viajan al backend y abarcan todos los favoritos (C-51)', async () => {
        const calls: Array<Record<string, unknown> | undefined> = []
        mockInvoke((cmd, args) => {
            if (cmd !== 'get_favorites_tracks') return []
            calls.push(args)
            if (args?.search === 'nothing-here') return []
            // 'Alpha' no está en la primera página: solo el backend la encuentra.
            return args?.search === 'alph' ? [favoriteTrack(900, { title: 'Alpha' })] : [favoriteTrack(1), favoriteTrack(2)]
        })
        const { wrapper } = await mountFavorites()
        await wrapper.find('[data-testid="favorites-tracks-sort"]').setValue('title')
        await flushPromises()
        expect(calls[calls.length - 1]).toMatchObject({ sort: 'title', offset: 0 })

        vi.useFakeTimers()
        try {
            await wrapper.find('[data-testid="favorites-tracks-filter"]').setValue('alph')
            await vi.advanceTimersByTimeAsync(200)
            await flushPromises()
            expect(calls[calls.length - 1]).toMatchObject({ search: 'alph', offset: 0 })
            expect(rows(wrapper)).toEqual(['900'])

            await wrapper.find('[data-testid="favorites-tracks-filter"]').setValue('nothing-here')
            await vi.advanceTimersByTimeAsync(200)
            await flushPromises()
            expect(wrapper.find('[data-testid="favorites-tracks-empty"]').exists()).toBe(true)
        } finally {
            vi.useRealTimers()
        }
    })

    it('C-21: las pestañas muestran los totales exactos del backend, no «100+»', async () => {
        const page = Array.from({ length: 100 }, (_, i) => favoriteTrack(i + 1))
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_counts') return { tracks: 1234, albums: 56, artists: 7 }
            return cmd === 'get_favorites_tracks' ? page : []
        })
        const { wrapper } = await mountFavorites()
        const total = wrapper.find('[data-testid="favorites-total"]').text()
        expect(total.match(/\d+\+?/g)).toEqual(['1234', '56', '7'])
    })

    it('quitar de favoritos desde el corazón saca la fila y fija false', async () => {
        const sent: unknown[] = []
        mockInvoke((cmd, args) => {
            if (cmd === 'set_favorite') {
                sent.push(args)
                return {
                    entityType: 'track', entityId: 1, isFavorite: false, localOnly: false,
                    pushed: ['qobuz'], failed: [], unsupported: [],
                }
            }
            return cmd === 'get_favorites_tracks' ? [favoriteTrack(1), favoriteTrack(2)] : []
        })
        const { wrapper } = await mountFavorites()
        await wrapper.find('[data-testid="favorites-track-row"] [data-testid="favorite-button"]').trigger('click')
        await flushPromises()
        expect(sent).toEqual([{ entityType: 'track', entityId: 1, isFavorite: false }])
        expect(rows(wrapper)).toEqual(['2'])
    })

    it('álbumes y artistas también tienen corazón para quitarlos', async () => {
        const sent: Array<Record<string, unknown> | undefined> = []
        mockInvoke((cmd, args) => {
            if (cmd === 'set_favorite') {
                sent.push(args)
                return {
                    entityType: args?.entityType, entityId: args?.entityId, isFavorite: false, localOnly: false,
                    pushed: ['qobuz'], failed: [], unsupported: [],
                }
            }
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(5)]
            if (cmd === 'get_favorites_artists') return [favoriteArtist(7)]
            return []
        })
        const { wrapper } = await mountFavorites()
        for (const [tab, card] of [
            ['albums', 'favorites-album-card'],
            ['artists', 'favorites-artist-card'],
        ] as const) {
            await wrapper.find(`[data-testid="favorites-tab-${tab}"]`).trigger('click')
            await flushPromises()
            await wrapper.find(`[data-testid="${card}"] [data-testid="favorite-button"]`).trigger('click')
            await flushPromises()
            expect(wrapper.find(`[data-testid="${card}"]`).exists()).toBe(false)
        }
        expect(sent.map((a) => [a?.entityType, a?.entityId, a?.isFavorite])).toEqual([
            ['album', 5, false],
            ['artist', 7, false],
        ])
    })

    it('reproducir una pista encola desde ella hasta el final de la lista visible', async () => {
        mockInvoke((cmd) => (cmd === 'get_favorites_tracks' ? [favoriteTrack(1), favoriteTrack(2), favoriteTrack(3)] : []))
        const { wrapper } = await mountFavorites()
        await wrapper.findAll('[data-testid="favorites-track-play"]')[1].trigger('click')
        await flushPromises()
        const queued = mockPlayerReplaceQueue.mock.calls[0][0] as Array<{ id: number }>
        expect(queued.map((t) => t.id)).toEqual([2, 3])
    })

    it('L-86: Play all usa get_favorite_queue_tracks en una sola consulta sin bucle de páginas', async () => {
        const offsets: unknown[] = []
        const queueCalls: unknown[] = []
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_tracks') {
                offsets.push(args?.offset)
                return Array.from({ length: 100 }, (_, i) => favoriteTrack(i + 1))
            }
            if (cmd === 'get_favorite_queue_tracks') {
                queueCalls.push(args)
                return Array.from({ length: 102 }, (_, i) => ({
                    id: i + 1,
                    title: `Track ${i + 1}`,
                    artist_name: `Artist ${i + 1}`,
                    album_name: `Album ${i + 1}`,
                    cover_art_url: null,
                    duration_ms: 180000,
                    explicit: false,
                }))
            }
            return []
        })
        const { wrapper } = await mountFavorites()
        await wrapper.find('[data-testid="favorites-tracks-play-all"]').trigger('click')
        await flushPromises()
        expect(offsets).toEqual([0])
        expect(queueCalls).toHaveLength(1)
        const queued = mockPlayerReplaceQueue.mock.calls[0][0] as Array<{ id: number }>
        expect(queued).toHaveLength(102)
        expect(queued[0].id).toBe(1)
    })

    it('L-86: Shuffle pone en cola todos los favoritos en una sola consulta', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_tracks') return [favoriteTrack(1), favoriteTrack(2), favoriteTrack(3)]
            if (cmd === 'get_favorite_queue_tracks') {
                return [1, 2, 3].map((id) => ({
                    id,
                    title: `Track ${id}`,
                    artist_name: `Artist ${id}`,
                    album_name: `Album ${id}`,
                    cover_art_url: null,
                    duration_ms: 180000,
                    explicit: false,
                }))
            }
            return []
        })
        const { wrapper } = await mountFavorites()
        await wrapper.find('[data-testid="favorites-tracks-shuffle"]').trigger('click')
        await flushPromises()
        const queued = mockPlayerReplaceQueue.mock.calls[0][0] as Array<{ id: number }>
        expect(queued.map((t) => t.id).sort()).toEqual([1, 2, 3])
    })

    it('L-80: sin filtro, el estado vacío no habla de un filtro', async () => {
        mockInvoke(() => [])
        const { wrapper } = await mountFavorites()
        const empty = wrapper.find('[data-testid="favorites-tracks-empty"]').text()
        expect(empty.includes('No favorite tracks yet.')).toBe(true)
        expect(empty.includes('match this filter')).toBe(false)
    })

    it('«Sync favorites» sincroniza cada cuenta activa y sigue si una falla', async () => {
        const synced: Array<Record<string, unknown> | undefined> = []
        mockInvoke((cmd, args) => {
            if (cmd === 'get_accounts') {
                return [
                    { id: 1, service_id: 1, service_name: 'qobuz', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                    { id: 2, service_id: 2, service_name: 'tidal', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                    { id: 3, service_id: 3, service_name: 'spotify', display_name: null, email: null, is_active: false, last_synced: null, created_at: null },
                    // L-70: la Local Library no tiene sync de favoritos.
                    { id: 4, service_id: 4, service_name: 'local', display_name: null, email: null, is_active: true, last_synced: null, created_at: null },
                ]
            }
            if (cmd === 'sync_favorites') {
                synced.push(args)
                if (args?.service === 'tidal') throw new Error('Missing access token for Tidal')
                return { service: 'qobuz', item_type: 'all', total_found: 3, imported: 3, cached: 0, message: 'ok' }
            }
            return []
        })
        const { wrapper } = await mountFavorites()
        await wrapper.find('[data-testid="favorites-sync"]').trigger('click')
        await flushPromises()
        expect(synced.map((a) => a?.service)).toEqual(['qobuz', 'tidal'])
        const toast = useToast().toasts.value.find((t) => t.title === 'Favorites sync incomplete')
        expect(toast?.description).toMatch(/tidal \(reconnect it in Accounts\)/)
        expect(toast?.description?.includes('local')).toBe(false)
    })

    it('«Sync favorites» no da por buena una sincronización con favoritos sin guardar', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_accounts') {
                return [{ id: 1, service_id: 1, service_name: 'deezer', display_name: null, email: null, is_active: true, last_synced: null, created_at: null }]
            }
            if (cmd === 'sync_favorites') {
                return {
                    service: 'deezer', item_type: 'all', total_found: 9, imported: 8, cached: 9, message: '',
                    failed: [{ item_type: 'track', service_item_id: '42', title: 'Paper Boats', error: 'constraint' }],
                }
            }
            return []
        })
        const { wrapper } = await mountFavorites()
        await wrapper.find('[data-testid="favorites-sync"]').trigger('click')
        await flushPromises()
        const descriptions = useToast().toasts.value.map((t) => String(t.description))
        expect(descriptions).toContainEqual(expect.stringMatching(/deezer: 1 favorite could not be saved \(Paper Boats\)\. Imported 8 items/))
    })

    it.each([
        {
            tab: 'tracks',
            cmd: 'get_favorites_tracks',
            rowSelector: '[data-testid="favorites-track-row"]',
            moreSelector: '[data-testid="favorites-tracks-more"]',
            fullErrorSelector: '[data-testid="favorites-tracks-error"]',
            inlineErrorSelector: '[data-testid="favorites-tracks-load-more-error"]',
            retrySelector: '[data-testid="favorites-tracks-retry-more"]',
            makePage: (start: number, count: number) => Array.from({ length: count }, (_, i) => favoriteTrack(start + i)),
        },
        {
            tab: 'albums',
            cmd: 'get_favorites_albums',
            rowSelector: '[data-testid="favorites-album-card"]',
            moreSelector: '[data-testid="favorites-albums-more"]',
            fullErrorSelector: '[data-testid="favorites-albums-error"]',
            inlineErrorSelector: '[data-testid="favorites-albums-load-more-error"]',
            retrySelector: '[data-testid="favorites-albums-retry-more"]',
            makePage: (start: number, count: number) => Array.from({ length: count }, (_, i) => favoriteAlbum(start + i)),
        },
        {
            tab: 'artists',
            cmd: 'get_favorites_artists',
            rowSelector: '[data-testid="favorites-artist-card"]',
            moreSelector: '[data-testid="favorites-artists-more"]',
            fullErrorSelector: '[data-testid="favorites-artists-error"]',
            inlineErrorSelector: '[data-testid="favorites-artists-load-more-error"]',
            retrySelector: '[data-testid="favorites-artists-retry-more"]',
            makePage: (start: number, count: number) => Array.from({ length: count }, (_, i) => favoriteArtist(start + i)),
        },
    ])('preserves loaded rows and shows inline retry when $tab load(more) fails', async ({ tab, cmd, rowSelector, moreSelector, fullErrorSelector, inlineErrorSelector, retrySelector, makePage }) => {
        let shouldFailSecondPage = true
        mockInvoke((invokedCmd, args) => {
            if (invokedCmd === cmd) {
                if (args?.offset === 0) return makePage(1, 100)
                if (shouldFailSecondPage) throw new Error('page timeout')
                return makePage(101, 2)
            }
            return []
        })

        const { wrapper } = await mountFavorites(`/favorites?tab=${tab}`)
        // Las pistas son siempre una lista; álbumes y artistas se miden en vista de lista.
        if (tab !== 'tracks') await wrapper.find('[data-testid="favorites-view-list"]').trigger('click')
        await flushPromises()
        expect(loadedRowCount(wrapper, rowSelector)).toBe(100)

        await wrapper.find(moreSelector).trigger('click')
        await flushPromises()

        // Existing rows remain rendered and full-tab ErrorMessage does not wipe the tab.
        expect(loadedRowCount(wrapper, rowSelector)).toBe(100)
        expect(wrapper.find(fullErrorSelector).exists()).toBe(false)
        expect(wrapper.find(inlineErrorSelector).exists()).toBe(true)
        expect(wrapper.find(inlineErrorSelector).text()).toMatch(/page timeout/)

        // Clicking Retry recovers and appends the second page.
        shouldFailSecondPage = false
        await wrapper.find(retrySelector).trigger('click')
        await flushPromises()

        expect(wrapper.find(inlineErrorSelector).exists()).toBe(false)
        expect(loadedRowCount(wrapper, rowSelector)).toBe(102)
    })

    it('keeps all three tabs populated and emits a warning toast when quiet refresh fails', async () => {
        let failRefresh = false
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorite_ids') {
                if (failRefresh) throw new Error('sync backend busy')
                if (args?.entityType === 'track') return [1, 2]
                if (args?.entityType === 'album') return [10]
                if (args?.entityType === 'artist') return [20]
                return []
            }
            if (cmd === 'get_favorites_tracks') {
                if (failRefresh) throw new Error('sync backend busy')
                return [favoriteTrack(1), favoriteTrack(2)]
            }
            if (cmd === 'get_favorites_albums') {
                if (failRefresh) throw new Error('sync backend busy')
                return [favoriteAlbum(10)]
            }
            if (cmd === 'get_favorites_artists') {
                if (failRefresh) throw new Error('sync backend busy')
                return [favoriteArtist(20)]
            }
            return []
        })

        const { wrapper } = await mountFavorites()
        // Las pestañas inactivas se desmontan: cada una se comprueba al visitarla.
        const tabs = [
            { tab: 'tracks', row: 'favorites-track-row', count: 2 },
            { tab: 'albums', row: 'favorites-album-card', count: 1 },
            { tab: 'artists', row: 'favorites-artist-card', count: 1 },
        ]
        const expectTabsPopulated = async () => {
            for (const { tab, row, count } of tabs) {
                await wrapper.find(`[data-testid="favorites-tab-${tab}"]`).trigger('click')
                await flushPromises()
                expect(wrapper.findAll(`[data-testid="${row}"]`)).toHaveLength(count)
                expect(wrapper.find(`[data-testid="favorites-${tab}-error"]`).exists()).toBe(false)
            }
        }
        await expectTabsPopulated()

        vi.useFakeTimers()
        try {
            failRefresh = true
            emitMockEvent('syncify:favorites_sync_completed', { service: 'qobuz' })
            await vi.advanceTimersByTimeAsync(400)
        } finally {
            vi.useRealTimers()
        }
        await flushPromises()

        await expectTabsPopulated()
        expect(useToast().toasts.value.some((t) => t.type === 'warning' && t.description?.includes('sync backend busy'))).toBe(true)
    })

    it('shows spinner and loading label on the active Play all or Shuffle button while the queue loads and stops cleanly on error', async () => {
        let rejectQueue: ((err: Error) => void) | null = null
        let resolveQueue: ((rows: FavoriteTrackItem[]) => void) | null = null
        let queueCalls = 0
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_tracks') return Array.from({ length: 100 }, (_, i) => favoriteTrack(i + 1))
            if (cmd === 'get_favorite_queue_tracks') {
                queueCalls += 1
                return new Promise((resolve, reject) => {
                    if (queueCalls === 1) rejectQueue = reject
                    else resolveQueue = resolve
                })
            }
            return []
        })

        const { wrapper } = await mountFavorites()
        const playAllBtn = wrapper.find('[data-testid="favorites-tracks-play-all"]')
        const shuffleBtn = wrapper.find('[data-testid="favorites-tracks-shuffle"]')

        await playAllBtn.trigger('click')
        await flushPromises()

        expect(playAllBtn.attributes('disabled')).toBeDefined()
        expect(shuffleBtn.attributes('disabled')).toBeDefined()
        expect(playAllBtn.text()).toMatch(/Loading tracks…/)
        expect(playAllBtn.find('.animate-spin').exists()).toBe(true)
        expect(shuffleBtn.text()).toMatch(/Shuffle/)
        expect(shuffleBtn.find('.animate-spin').exists()).toBe(false)

        rejectQueue!(new Error('queue query failed'))
        await flushPromises()

        expect(playAllBtn.attributes('disabled')).toBeUndefined()
        expect(playAllBtn.text()).toMatch(/Play all/)
        expect(wrapper.find('[data-testid="favorites-tracks-error"]').exists()).toBe(false)
        expect(useToast().toasts.value.some((t) => t.title === 'Could not play favorites')).toBe(true)
        expect(mockPlayerReplaceQueue).not.toHaveBeenCalled()

        // Shuffle mode shows spinner and loading label on Shuffle button while Play all stays idle.
        await shuffleBtn.trigger('click')
        await flushPromises()

        expect(shuffleBtn.attributes('disabled')).toBeDefined()
        expect(shuffleBtn.text()).toMatch(/Loading tracks…/)
        expect(shuffleBtn.find('.animate-spin').exists()).toBe(true)
        expect(playAllBtn.text()).toMatch(/Play all/)
        expect(playAllBtn.find('.animate-spin').exists()).toBe(false)

        resolveQueue!(Array.from({ length: 101 }, (_, i) => favoriteTrack(i + 1)))
        await flushPromises()

        expect(shuffleBtn.attributes('disabled')).toBeUndefined()
        expect(shuffleBtn.text()).toMatch(/Shuffle/)
        expect(mockPlayerReplaceQueue).toHaveBeenCalledTimes(1)
        expect((mockPlayerReplaceQueue.mock.calls[0][0] as Array<{ id: number }>)).toHaveLength(101)
    })

    it.each([
        { outcome: 'started' as const, expectedTitle: 'Playing album', expectedDesc: 'Batch Album · 2 tracks queued' },
        { outcome: 'queued' as const, expectedTitle: 'Queued for playback', expectedDesc: 'Batch Album · 2 tracks' },
    ])('queueAlbum calls player.enqueueMany once and preserves toast for $outcome', async ({ outcome, expectedTitle, expectedDesc }) => {
        mockPlayerEnqueueMany.mockResolvedValueOnce(outcome)
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_albums') {
                return [favoriteAlbum(77, { title: 'Batch Album', artist: 'Band', cover_art_url: 'https://cdn.test/b.jpg' })]
            }
            if (cmd === 'get_album') {
                return {
                    id: 77,
                    title: 'Batch Album',
                    artist_name: 'Band',
                    cover_art_url: 'https://cdn.test/b.jpg',
                    tracks: [
                        { id: 301, title: 'First', artist_name: 'Band' },
                        { id: 302, title: 'Second', artist_name: 'Band' },
                    ],
                }
            }
            return []
        })

        const { wrapper } = await mountFavorites('/favorites?tab=albums')
        await wrapper.find('[data-testid="favorites-album-queue"]').trigger('click')
        await flushPromises()

        expect(mockPlayerEnqueueMany).toHaveBeenCalledTimes(1)
        expect(mockPlayerEnqueueMany).toHaveBeenCalledWith([
            { id: 301, title: 'First', artist: 'Band', album: 'Batch Album', coverUrl: 'https://cdn.test/b.jpg' },
            { id: 302, title: 'Second', artist: 'Band', album: 'Batch Album', coverUrl: 'https://cdn.test/b.jpg' },
        ])
        expect(mockPlayerEnqueue).not.toHaveBeenCalled()
        const toast = useToast().toasts.value.find((t) => t.title === expectedTitle)
        expect(toast?.description).toBe(expectedDesc)
    })
})

describe('FavoritesView — virtualización de pestañas y Play all desacoplado', () => {
    beforeEach(() => {
        resetMocks()
        vi.clearAllMocks()
        clearScrollPositionsForTests()
        for (const t of [...useToast().toasts.value]) useToast().dismiss(t.id)
        document.body.innerHTML = ''
    })

    it('virtualiza la lista de pistas con 1.000 filas cargadas y conserva el índice al desplazarse', async () => {
        const allTracks = Array.from({ length: 1000 }, (_, i) => favoriteTrack(i + 1))
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_tracks') {
                const offset = Number(args?.offset ?? 0)
                const limit = Number(args?.limit ?? 100)
                return allTracks.slice(offset, offset + limit)
            }
            return []
        })

        const { wrapper } = await mountFavorites('/favorites?tab=tracks')
        for (let page = 1; page < 10; page++) {
            await wrapper.find('[data-testid="favorites-tracks-more"]').trigger('click')
            await flushPromises()
        }

        // Con 1.000 pistas cargadas en un viewport de 800 px solo se monta la ventana virtual.
        const initialRows = wrapper.findAll('[data-testid="favorites-track-row"]')
        expect(initialRows.length).toBeGreaterThan(0)
        expect(initialRows.length).toBeLessThanOrEqual(40)
        expect(initialRows[0].attributes('data-track-id')).toBe('1')
        expect(initialRows[0].find('span').text()).toBe('1')

        // Desplazar el contenedor actualiza la ventana y el índice visible (startIndex + index + 1).
        const mainEl = wrapper.find('[data-testid="favorites-scroller"]').element as HTMLElement
        Object.defineProperty(mainEl, 'clientHeight', { configurable: true, get: () => 800 })
        mainEl.scrollTop = 56 * 200
        await wrapper.find('[data-testid="favorites-scroller"]').trigger('scroll')
        await flushPromises()

        const scrolledRows = wrapper.findAll('[data-testid="favorites-track-row"]')
        expect(scrolledRows.length).toBeGreaterThan(0)
        expect(scrolledRows.length).toBeLessThanOrEqual(40)
        const firstVisibleIndex = Number(scrolledRows[0].find('span').text())
        expect(firstVisibleIndex).toBeGreaterThan(180)
        expect(scrolledRows[0].attributes('data-track-id')).toBe(String(firstVisibleIndex))
    })

    it('desmonta las pestañas inactivas con v-if y no retiene nodos DOM al cambiar de pestaña', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_favorites_tracks') return [favoriteTrack(1), favoriteTrack(2)]
            if (cmd === 'get_favorites_albums') return [favoriteAlbum(10), favoriteAlbum(11)]
            if (cmd === 'get_favorites_artists') return [favoriteArtist(20), favoriteArtist(21)]
            return []
        })

        const { wrapper } = await mountFavorites('/favorites?tab=tracks')
        expect(wrapper.findAll('[data-testid="favorites-track-row"]')).toHaveLength(2)
        expect(wrapper.findAll('[data-testid="favorites-album-card"]')).toHaveLength(0)
        expect(wrapper.findAll('[data-testid="favorites-artist-card"]')).toHaveLength(0)

        await wrapper.find('[data-testid="favorites-tab-albums"]').trigger('click')
        await flushPromises()
        expect(wrapper.findAll('[data-testid="favorites-track-row"]')).toHaveLength(0)
        expect(wrapper.findAll('[data-testid="favorites-album-card"]')).toHaveLength(2)
        expect(wrapper.findAll('[data-testid="favorites-artist-card"]')).toHaveLength(0)

        await wrapper.find('[data-testid="favorites-tab-artists"]').trigger('click')
        await flushPromises()
        expect(wrapper.findAll('[data-testid="favorites-track-row"]')).toHaveLength(0)
        expect(wrapper.findAll('[data-testid="favorites-album-card"]')).toHaveLength(0)
        expect(wrapper.findAll('[data-testid="favorites-artist-card"]')).toHaveLength(2)
    })

    it('Play all usa get_favorite_queue_tracks en una sola consulta sin aumentar filas montadas', async () => {
        const allTracks = Array.from({ length: 650 }, (_, i) => favoriteTrack(i + 1))
        const trackCalls: Array<{ offset: number; limit: number }> = []
        const queueCalls: unknown[] = []
        mockInvoke((cmd, args) => {
            if (cmd === 'get_favorites_tracks') {
                const offset = Number(args?.offset ?? 0)
                const limit = Number(args?.limit ?? 100)
                trackCalls.push({ offset, limit })
                return allTracks.slice(offset, offset + limit)
            }
            if (cmd === 'get_favorite_queue_tracks') {
                queueCalls.push(args)
                return allTracks.map((t) => ({
                    id: t.id,
                    title: t.title,
                    artist_name: t.artist,
                    album_name: t.album,
                    cover_art_url: t.cover_art_url,
                    duration_ms: t.duration_ms,
                    explicit: t.explicit,
                }))
            }
            return []
        })

        const { wrapper } = await mountFavorites('/favorites?tab=tracks')
        const mountedBefore = wrapper.findAll('[data-testid="favorites-track-row"]').length
        expect(mountedBefore).toBeLessThanOrEqual(40)

        await wrapper.find('[data-testid="favorites-tracks-play-all"]').trigger('click')
        await flushPromises()

        expect(trackCalls).toEqual([{ offset: 0, limit: 100 }])
        expect(queueCalls).toHaveLength(1)
        const queued = mockPlayerReplaceQueue.mock.calls[0][0] as Array<{ id: number }>
        expect(queued).toHaveLength(650)
        expect(queued[0].id).toBe(1)
        expect(queued[649].id).toBe(650)
        expect(wrapper.findAll('[data-testid="favorites-track-row"]')).toHaveLength(mountedBefore)
    })

    it('virtualiza Álbumes y Artistas en modo cuadrícula y modo lista', async () => {
        const allAlbums = Array.from({ length: 200 }, (_, i) => favoriteAlbum(i + 1))
        const allArtists = Array.from({ length: 200 }, (_, i) => favoriteArtist(i + 1))
        mockInvoke((cmd, args) => {
            const offset = Number(args?.offset ?? 0)
            const limit = Number(args?.limit ?? 100)
            if (cmd === 'get_favorites_albums') return allAlbums.slice(offset, offset + limit)
            if (cmd === 'get_favorites_artists') return allArtists.slice(offset, offset + limit)
            return []
        })

        const { wrapper } = await mountFavorites('/favorites?tab=albums')
        await wrapper.find('[data-testid="favorites-albums-more"]').trigger('click')
        await flushPromises()

        // Modo cuadrícula: acotado a filas visibles + overscan (muy por debajo de 200).
        const albumGridCards = wrapper.findAll('[data-testid="favorites-album-card"]')
        expect(albumGridCards.length).toBeGreaterThan(0)
        expect(albumGridCards.length).toBeLessThan(60)

        // Modo lista: acotado a filas visibles + overscan.
        await wrapper.find('[data-testid="favorites-view-list"]').trigger('click')
        await flushPromises()
        const albumListRows = wrapper.findAll('[data-testid="favorites-album-card"]')
        expect(albumListRows.length).toBeGreaterThan(0)
        expect(albumListRows.length).toBeLessThanOrEqual(25)

        // Pestaña de artistas en modo lista y cuadrícula.
        await wrapper.find('[data-testid="favorites-tab-artists"]').trigger('click')
        await flushPromises()
        await wrapper.find('[data-testid="favorites-artists-more"]').trigger('click')
        await flushPromises()

        const artistListRows = wrapper.findAll('[data-testid="favorites-artist-card"]')
        expect(artistListRows.length).toBeGreaterThan(0)
        expect(artistListRows.length).toBeLessThanOrEqual(25)

        await wrapper.find('[data-testid="favorites-view-grid"]').trigger('click')
        await flushPromises()
        const artistGridCards = wrapper.findAll('[data-testid="favorites-artist-card"]')
        expect(artistGridCards.length).toBeGreaterThan(0)
        expect(artistGridCards.length).toBeLessThan(60)
    })
})

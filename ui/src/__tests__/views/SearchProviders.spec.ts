/**
 * SearchProviders.spec.ts — P10b (#409): pestaña Proveedores de SearchView.
 *
 * Contrato:
 * - los resultados se agrupan por proveedor y por tipo, y un fallo parcial
 *   queda visible sin ocultar las secciones sanas;
 * - reproducir/encolar una pista usa una entrada efímera (`service_id` +
 *   `service_track_id`), nunca un `tracks.id` de biblioteca;
 * - la ficha de álbum pide sus pistas y la de artista sus álbumes al gateway;
 * - un fallo completo de la búsqueda se pinta como error, no como «sin
 *   resultados».
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import SearchView from '@/views/SearchView.vue';
import { useToast } from '@/composables/useToast';
import { emitMockEvent, mockInvoke, resetMocks } from '../setup';
import type {
    CatalogAlbum,
    CatalogArtist,
    CatalogSearchResponse,
    CatalogSection,
    CatalogTrack,
} from '@/api/types/catalogSearch';

vi.mock('vue-router', () => ({
    useRouter: () => ({ push: vi.fn() }),
}));

const mockPlayerPlay = vi.fn().mockResolvedValue(undefined);
const mockPlayProviderItem = vi.fn().mockResolvedValue(undefined);
const mockEnqueueProvider = vi.fn().mockResolvedValue('queued');
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({
        play: mockPlayerPlay,
        playProviderItem: mockPlayProviderItem,
        enqueueProvider: mockEnqueueProvider,
    }),
}));

const discoveryTrack: CatalogTrack = {
    id: 'q-track-1',
    title: 'One More Time',
    artist: 'Daft Punk',
    album: 'Discovery',
    isrc: 'GBDUW0000059',
    duration_ms: 320_000,
    bit_depth: 24,
    sample_rate: 96,
};

const homeworkTrack: CatalogTrack = {
    ...discoveryTrack,
    id: 'q-track-2',
    title: 'Around the World',
    album: 'Homework',
};

const discoveryAlbum: CatalogAlbum = {
    id: 'q-alb-1',
    title: 'Discovery',
    artist: 'Daft Punk',
    track_count: 14,
    released_at: 981_158_400,
    cover_url: 'https://example.invalid/discovery.jpg',
};

const daftPunk: CatalogArtist = {
    id: 'q-art-1',
    name: 'Daft Punk',
    image_url: null,
    album_count: 8,
};

function page<T>(items: T[]): CatalogSection<T> {
    return { page: { items, total: items.length, offset: 0, limit: 20 } };
}

function searchResponse(): CatalogSearchResponse {
    return {
        query: 'daft punk',
        page: { offset: 0, limit: 20 },
        providers: [
            {
                provider: 'qobuz',
                service_id: 2,
                account_id: 7,
                supports_playback: true,
                supports_download: true,
                tracks: page([discoveryTrack, homeworkTrack]),
                albums: page([discoveryAlbum]),
                artists: page([daftPunk]),
            },
            {
                provider: 'tidal',
                service_id: 3,
                account_id: null,
                supports_playback: true,
                supports_download: true,
                tracks: page([] as CatalogTrack[]),
                albums: {
                    error: {
                        provider: 'tidal',
                        kind: 'auth_expired',
                        message: 'Tidal session expired',
                    },
                },
                artists: page([] as CatalogArtist[]),
            },
        ],
    };
}

const spotifyTrack: CatalogTrack = {
    ...discoveryTrack,
    id: 'sp-track-1',
    isrc: 'GBDUW0000059',
};

function searchResponseWithSpotify(): CatalogSearchResponse {
    return {
        query: 'daft punk',
        page: { offset: 0, limit: 20 },
        providers: [
            ...searchResponse().providers,
            {
                provider: 'spotify',
                service_id: 6,
                account_id: 9,
                supports_playback: false,
                supports_download: false,
                tracks: page([spotifyTrack]),
                albums: page([discoveryAlbum]),
                artists: page([daftPunk]),
            },
        ],
    };
}

function searchResponseWithAppleMusic(): CatalogSearchResponse {
    return {
        query: 'daft punk',
        page: { offset: 0, limit: 20 },
        providers: [
            ...searchResponse().providers,
            {
                provider: 'apple_music',
                service_id: 7,
                account_id: 12,
                supports_playback: false,
                supports_download: false,
                tracks: page([{ ...discoveryTrack, id: 'am-track-1' }]),
                albums: page([{ ...discoveryAlbum, id: 'am-alb-1' }]),
                artists: page([{ ...daftPunk, id: 'am-art-1' }]),
            },
        ],
    };
}

const albumTracks: CatalogSection<CatalogTrack> = {
    page: { items: [discoveryTrack, homeworkTrack], total: null, offset: 0, limit: 100 },
};

const artistAlbums: CatalogSection<CatalogAlbum> = {
    page: { items: [discoveryAlbum], total: null, offset: 0, limit: 100 },
};

type Call = { cmd: string; args: Record<string, unknown> | undefined };

async function openProviders(
    query: string,
    calls: Call[] = [],
    response: CatalogSearchResponse = searchResponse(),
) {
    mockInvoke((cmd, args) => {
        calls.push({ cmd, args });
        if (cmd === 'catalog_search') return response;
        if (cmd === 'catalog_album_tracks') return albumTracks;
        if (cmd === 'catalog_artist_albums') return artistAlbums;
        return null;
    });

    const wrapper = mount(SearchView);
    await flushPromises();

    const tab = document.body.querySelector('[data-testid="search-tab-providers"]') as HTMLButtonElement;
    expect(tab).not.toBeNull();
    tab.click();
    await flushPromises();

    const input = document.body.querySelector('[data-testid="search-modal-input"]') as HTMLInputElement;
    input.value = query;
    input.dispatchEvent(new Event('input'));
    await new Promise(resolve => setTimeout(resolve, 600));
    await flushPromises();
    await flushPromises();

    return wrapper;
}

function first(testId: string): HTMLElement | null {
    return document.body.querySelector(`[data-testid="${testId}"]`) as HTMLElement | null;
}

function all(testId: string): HTMLElement[] {
    return Array.from(document.body.querySelectorAll(`[data-testid="${testId}"]`)) as HTMLElement[];
}

describe('SearchView — pestaña Proveedores (P10b #409)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        for (const toast of [...useToast().toasts.value]) useToast().dismiss(toast.id);
        document.body.innerHTML = '';
    });

    afterEach(() => {
        document.body.innerHTML = '';
    });

    it('agrupa por proveedor y tipo y muestra el fallo parcial sin ocultar lo sano', async () => {
        await openProviders('daft punk');

        const providers = all('catalog-provider');
        expect(providers.map(provider => provider.getAttribute('data-provider'))).toEqual([
            'qobuz',
            'tidal',
        ]);

        const qobuz = document.body.querySelector('[data-provider="qobuz"]') as HTMLElement;
        expect(qobuz.querySelector('[data-testid="catalog-provider-status"]')?.textContent).toContain('connected');
        expect(qobuz.querySelector('[data-testid="catalog-section-tracks"]')?.textContent).toContain('One More Time');
        expect(qobuz.querySelector('[data-testid="catalog-section-albums"]')?.textContent).toContain('Discovery');
        expect(qobuz.querySelector('[data-testid="catalog-section-artists"]')?.textContent).toContain('Daft Punk');

        const tidal = document.body.querySelector('[data-provider="tidal"]') as HTMLElement;
        expect(tidal.textContent).not.toContain('No results');
        expect(tidal.querySelector('[data-testid="catalog-provider-status"]')?.textContent).toContain('expired');
        expect(tidal.querySelector('[data-testid="catalog-section-error"]')?.textContent).toContain('Session expired');
        expect(tidal.querySelector('[data-testid="catalog-section-error"]')?.textContent).toContain('Tidal session expired');

        // El proveedor sano sigue mostrando sus pistas aunque el otro falle.
        expect(all('catalog-track').some(row => row.textContent?.includes('One More Time'))).toBe(true);
    });

    it('reproduce un resultado como entrada efímera, sin id de biblioteca', async () => {
        await openProviders('daft punk');

        first('catalog-play-track')!.click();
        await flushPromises();

        expect(mockPlayProviderItem).toHaveBeenCalledTimes(1);
        expect(mockPlayProviderItem).toHaveBeenCalledWith({
            serviceId: 2,
            serviceTrackId: 'q-track-1',
            title: 'One More Time',
            artist: 'Daft Punk',
            album: 'Discovery',
            coverUrl: null,
        });
        expect(mockPlayerPlay).not.toHaveBeenCalled();
    });

    it('encola un resultado en la cola de reproducción del proveedor', async () => {
        await openProviders('daft punk');

        all('catalog-queue-track')[0].click();
        await flushPromises();

        expect(mockEnqueueProvider).toHaveBeenCalledWith({
            serviceId: 2,
            serviceTrackId: 'q-track-1',
            title: 'One More Time',
            artist: 'Daft Punk',
            album: 'Discovery',
            coverUrl: null,
        });
    });

    it('abre la ficha de álbum con sus pistas y reproduce desde ella', async () => {
        const calls: Call[] = [];
        await openProviders('daft punk', calls);

        first('catalog-album')!.click();
        await flushPromises();
        await flushPromises();

        const albumCall = calls.find(call => call.cmd === 'catalog_album_tracks');
        expect(albumCall?.args).toEqual({
            provider: 'qobuz',
            title: 'Discovery',
            artist: 'Daft Punk',
        });
        expect(first('catalog-album-title')?.textContent).toContain('Discovery');
        expect(all('catalog-detail-track')).toHaveLength(2);

        first('catalog-detail-play')!.click();
        await flushPromises();

        expect(mockPlayProviderItem).toHaveBeenLastCalledWith({
            serviceId: 2,
            serviceTrackId: 'q-track-1',
            title: 'One More Time',
            artist: 'Daft Punk',
            album: 'Discovery',
            coverUrl: 'https://example.invalid/discovery.jpg',
        });
    });

    it('abre la ficha de artista con sus álbumes y navega al álbum', async () => {
        const calls: Call[] = [];
        await openProviders('daft punk', calls);

        first('catalog-artist')!.click();
        await flushPromises();
        await flushPromises();

        const artistCall = calls.find(call => call.cmd === 'catalog_artist_albums');
        expect(artistCall?.args).toEqual({ provider: 'qobuz', name: 'Daft Punk' });
        expect(first('catalog-artist-title')?.textContent).toContain('Daft Punk');
        expect(all('catalog-detail-album')).toHaveLength(1);

        first('catalog-detail-album')!.click();
        await flushPromises();
        await flushPromises();

        expect(calls.filter(call => call.cmd === 'catalog_album_tracks')).toHaveLength(1);
        expect(first('catalog-album-title')?.textContent).toContain('Discovery');
    });

    it('no ofrece reproducir en Spotify y muestra su capacidad real', async () => {
        await openProviders('daft punk', [], searchResponseWithSpotify());

        const spotify = document.body.querySelector('[data-provider="spotify"]') as HTMLElement;
        expect(spotify).not.toBeNull();
        expect(
            spotify.querySelector('[data-testid="catalog-provider-capability"]')?.textContent,
        ).toContain('catalog only');
        expect(spotify.querySelector('[data-testid="catalog-play-track"]')).toBeNull();
        expect(spotify.querySelector('[data-testid="catalog-queue-track"]')).toBeNull();
        const download = spotify.querySelector(
            '[data-testid="catalog-download-track"]',
        ) as HTMLButtonElement;
        expect(download.disabled).toBe(true);
        expect(download.getAttribute('title')).toContain("can't deliver downloads");

        // El proveedor con stream conserva sus acciones.
        const qobuz = document.body.querySelector('[data-provider="qobuz"]') as HTMLElement;
        expect(qobuz.querySelector('[data-testid="catalog-play-track"]')).not.toBeNull();
    });

    it('muestra Apple Music con sus tres tipos y sin acciones que la beta no puede ejecutar', async () => {
        await openProviders('daft punk', [], searchResponseWithAppleMusic());

        const apple = document.body.querySelector('[data-provider="apple_music"]') as HTMLElement;
        expect(apple).not.toBeNull();
        expect(
            apple.querySelector('[data-testid="catalog-provider-capability"]')?.textContent,
        ).toContain('catalog only');
        expect(apple.querySelector('[data-testid="catalog-section-tracks"]')?.textContent).toContain('One More Time');
        expect(apple.querySelector('[data-testid="catalog-section-albums"]')?.textContent).toContain('Discovery');
        expect(apple.querySelector('[data-testid="catalog-section-artists"]')?.textContent).toContain('Daft Punk');
        expect(apple.querySelector('[data-testid="catalog-play-track"]')).toBeNull();
        expect(apple.querySelector('[data-testid="catalog-queue-track"]')).toBeNull();
        const download = apple.querySelector(
            '[data-testid="catalog-download-track"]',
        ) as HTMLButtonElement;
        expect(download.disabled).toBe(true);
        expect(download.getAttribute('title')).toContain("can't deliver downloads");
    });

    it('la ficha de un álbum Spotify no ofrece reproducir y marca la descarga como no disponible', async () => {
        await openProviders('daft punk', [], searchResponseWithSpotify());

        const spotify = document.body.querySelector('[data-provider="spotify"]') as HTMLElement;
        (spotify.querySelector('[data-testid="catalog-album"]') as HTMLElement).click();
        await flushPromises();
        await flushPromises();

        expect(first('catalog-detail-capability')?.textContent).toContain('catalog only');
        expect(first('catalog-detail-play')).toBeNull();
        expect(first('catalog-detail-queue')).toBeNull();
        expect((first('catalog-detail-download') as HTMLButtonElement).disabled).toBe(true);
        expect((first('catalog-detail-download-album') as HTMLButtonElement).disabled).toBe(true);
    });

    it('muestra un fallo completo como error y permite reintentar', async () => {
        let attempts = 0;
        mockInvoke((cmd) => {
            if (cmd === 'catalog_search') {
                attempts += 1;
                if (attempts === 1) throw new Error('Catalog gateway unavailable');
                return searchResponse();
            }
            if (cmd === 'catalog_album_tracks') return albumTracks;
            if (cmd === 'catalog_artist_albums') return artistAlbums;
            return null;
        });

        const wrapper = mount(SearchView);
        await flushPromises();
        (first('search-tab-providers') as HTMLButtonElement).click();
        await flushPromises();
        const input = first('search-modal-input') as HTMLInputElement;
        input.value = 'daft punk';
        input.dispatchEvent(new Event('input'));
        await new Promise(resolve => setTimeout(resolve, 600));
        await flushPromises();

        expect(first('catalog-search-error')?.textContent).toContain('Catalog gateway unavailable');
        expect(first('catalog-no-results')).toBeNull();

        first('catalog-retry')!.click();
        await flushPromises();
        await flushPromises();

        expect(attempts).toBe(2);
        expect(first('catalog-search-error')).toBeNull();
        expect(all('catalog-provider')).toHaveLength(2);
        expect(wrapper.exists()).toBe(true);
    });

    it('descarga una pista del catálogo como UN job D07 y muestra su estado', async () => {
        await openProviders('daft punk');

        const calls: Call[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_accounts') return [];
            if (cmd === 'create_catalog_download_job') {
                return { jobId: 61, accountId: 7, requested: 1, skipped: 0 };
            }
            return null;
        });

        first('catalog-download-track')!.click();
        await flushPromises();

        const jobCall = calls.find(call => call.cmd === 'create_catalog_download_job');
        expect(jobCall?.args).toEqual({
            request: {
                serviceId: 2,
                accountId: 7,
                label: 'One More Time',
                // #606: sin topes, el job pide la mejor calidad disponible.
                qualityPreference: 'hires',
                allowFallback: true,
                items: [{
                    serviceTrackId: 'q-track-1',
                    title: 'One More Time',
                    artist: 'Daft Punk',
                    album: 'Discovery',
                    isrc: 'GBDUW0000059',
                    durationMs: 320_000,
                }],
            },
        });

        const row = document.body.querySelector(
            '[data-testid="download-job-status"][data-job-id="61"]',
        ) as HTMLElement | null;
        expect(row).not.toBeNull();
        expect(row?.getAttribute('data-terminal')).toBe('false');
        expect(row?.textContent).toContain('One More Time');
    });

    it('respeta el tope de calidad del proveedor al descargar del catálogo', async () => {
        await openProviders('daft punk');

        const calls: Call[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_accounts') return [];
            if (cmd === 'get_global_max_quality') return 'any';
            if (cmd === 'get_quality_preferences') {
                return [
                    { service_name: 'qobuz', max_quality: 'lossless' },
                    { service_name: 'tidal', max_quality: 'master' },
                ];
            }
            if (cmd === 'create_catalog_download_job') {
                return { jobId: 64, accountId: 7, requested: 1, skipped: 0 };
            }
            return null;
        });

        first('catalog-download-track')!.click();
        await flushPromises();

        const jobCall = calls.find(call => call.cmd === 'create_catalog_download_job');
        expect(jobCall?.args).toMatchObject({
            request: {
                serviceId: 2,
                qualityPreference: 'lossless',
            },
        });
    });

    it('descarga un álbum del catálogo con todas sus pistas en el mismo job', async () => {
        await openProviders('daft punk');

        const calls: Call[] = [];
        mockInvoke((cmd, args) => {
            calls.push({ cmd, args });
            if (cmd === 'get_accounts') return [];
            if (cmd === 'catalog_album_tracks') return albumTracks;
            if (cmd === 'create_catalog_download_job') {
                return { jobId: 62, accountId: 7, requested: 2, skipped: 0 };
            }
            return null;
        });

        first('catalog-download-album')!.click();
        await flushPromises();
        await flushPromises();

        const jobCall = calls.find(call => call.cmd === 'create_catalog_download_job');
        const request = (jobCall?.args as { request: { label: string; items: unknown[] } }).request;
        expect(request.label).toBe('Discovery — Daft Punk');
        expect(request.items).toHaveLength(2);

        expect(document.body.querySelector(
            '[data-testid="download-job-status"][data-job-id="62"]',
        )).not.toBeNull();
    });

    it('un fallo de derecho se pinta sin romper los resultados del catálogo', async () => {
        await openProviders('daft punk');

        mockInvoke((cmd) => {
            if (cmd === 'get_accounts') return [];
            if (cmd === 'create_catalog_download_job') {
                throw new Error('NotEntitled: account 7 has no streaming entitlement for qobuz');
            }
            return null;
        });

        first('catalog-download-track')!.click();
        await flushPromises();

        expect(first('catalog-download-error')?.textContent).toContain('streaming entitlement');
        expect(all('catalog-provider')).toHaveLength(2);
        expect(document.body.querySelector('[data-testid="download-job-status"][data-job-id]')).toBeNull();
    });

    it('el error terminal del job se muestra con su estado', async () => {
        await openProviders('daft punk');

        mockInvoke((cmd) => {
            if (cmd === 'get_accounts') return [];
            if (cmd === 'create_catalog_download_job') {
                return { jobId: 63, accountId: 7, requested: 1, skipped: 0 };
            }
            if (cmd === 'get_download_job') {
                return {
                    id: 63,
                    kind: 'selection',
                    status: 'failed',
                    allowFallback: 1,
                    requestedCount: 1,
                    estimatedCount: 1,
                    completedCount: 0,
                    failedCount: 1,
                    skippedCount: 0,
                    createdAt: '2026-01-01T00:00:00Z',
                    updatedAt: '2026-01-01T00:00:00Z',
                    error: 'RequiresAuth: account cannot stream this track',
                };
            }
            return null;
        });

        first('catalog-download-track')!.click();
        await flushPromises();

        emitMockEvent('syncify:download_job_progress', {
            job_id: 63,
            label: 'One More Time',
            status: 'failed',
            total: 1,
            queued: 0,
            downloading: 0,
            completed: 0,
            failed: 1,
            cancelled: 0,
            skipped: 0,
            percent: 100,
            terminal: true,
        });
        await flushPromises();

        const row = document.body.querySelector(
            '[data-testid="download-job-status"][data-job-id="63"]',
        ) as HTMLElement | null;
        expect(row?.getAttribute('data-terminal')).toBe('true');
        expect(row?.textContent).toContain('RequiresAuth');
    });
});

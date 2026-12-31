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
import { mockInvoke, resetMocks } from '../setup';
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

const spotifyTrack: CatalogTrack = {
    ...discoveryTrack,
    id: 'sp-track-1',
    isrc: 'GBDUW0000059',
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
    vi.useFakeTimers();
    try {
        input.value = query;
        input.dispatchEvent(new Event('input'));
        await vi.advanceTimersByTimeAsync(600);
    } finally {
        vi.useRealTimers();
    }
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
        vi.useFakeTimers();
        try {
            input.value = 'daft punk';
            input.dispatchEvent(new Event('input'));
            // Cruza el debounce de la búsqueda sin esperar 600 ms reales.
            await vi.advanceTimersByTimeAsync(600);
        } finally {
            vi.useRealTimers();
        }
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
            if (cmd === 'enqueue_downloads') {
                return { jobId: 61, accountId: 7, requested: 1, skipped: 0 };
            }
            return null;
        });

        first('catalog-download-track')!.click();
        await flushPromises();

        const jobCall = calls.find(call => call.cmd === 'enqueue_downloads');
        expect(jobCall?.args?.request).toEqual({
            target: 'catalog',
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
            if (cmd === 'enqueue_downloads') {
                return { jobId: 64, accountId: 7, requested: 1, skipped: 0 };
            }
            return null;
        });

        first('catalog-download-track')!.click();
        await flushPromises();

        const jobCall = calls.find(call => call.cmd === 'enqueue_downloads');
        expect(jobCall?.args?.request).toMatchObject({
            target: 'catalog',
            request: {
                serviceId: 2,
                qualityPreference: 'lossless',
            },
        });
    });

    it('resolves provider account display_name, masked email, and Connected account fallback without numeric IDs', async () => {
        const response: CatalogSearchResponse = {
            query: 'daft punk',
            page: { offset: 0, limit: 20 },
            providers: [
                {
                    provider: 'qobuz',
                    service_id: 2,
                    account_id: 7,
                    supports_playback: true,
                    supports_download: true,
                    tracks: page([discoveryTrack]),
                    albums: page([]),
                    artists: page([]),
                },
                {
                    provider: 'spotify',
                    service_id: 6,
                    account_id: 9,
                    supports_playback: false,
                    supports_download: false,
                    tracks: page([spotifyTrack]),
                    albums: page([]),
                    artists: page([]),
                },
                {
                    provider: 'apple_music',
                    service_id: 7,
                    account_id: 12,
                    supports_playback: false,
                    supports_download: false,
                    tracks: page([{ ...discoveryTrack, id: 'am-track-1' }]),
                    albums: page([]),
                    artists: page([]),
                },
            ],
        };

        mockInvoke((cmd) => {
            if (cmd === 'get_accounts') {
                return [
                    { id: 7, service_id: 2, service_name: 'qobuz', display_name: 'Studio Qobuz', email: 'qobuz.user@example.com', is_active: true, last_synced: null, created_at: null },
                    { id: 9, service_id: 6, service_name: 'spotify', display_name: null, email: 'spotify.user@example.com', is_active: true, last_synced: null, created_at: null },
                    { id: 12, service_id: 7, service_name: 'apple_music', display_name: '   ', email: null, is_active: true, last_synced: null, created_at: null },
                ];
            }
            if (cmd === 'catalog_search') return response;
            return null;
        });

        const wrapper = mount(SearchView);
        await flushPromises();

        (first('search-tab-providers') as HTMLButtonElement).click();
        await flushPromises();

        const input = first('search-modal-input') as HTMLInputElement;
        vi.useFakeTimers();
        try {
            input.value = 'daft punk';
            input.dispatchEvent(new Event('input'));
            await vi.advanceTimersByTimeAsync(600);
        } finally {
            vi.useRealTimers();
        }
        await flushPromises();

        const qobuzAccount = document.body.querySelector('[data-provider="qobuz"] [data-testid="catalog-provider-account"]')?.textContent?.trim();
        const spotifyAccount = document.body.querySelector('[data-provider="spotify"] [data-testid="catalog-provider-account"]')?.textContent?.trim();
        const appleAccount = document.body.querySelector('[data-provider="apple_music"] [data-testid="catalog-provider-account"]')?.textContent?.trim();

        expect(qobuzAccount).toBe('Studio Qobuz');
        expect(spotifyAccount).toBe('sp•••@example.com');
        expect(appleAccount).toBe('Connected account');
        expect(document.body.textContent?.includes('account #')).toBe(false);
        expect(document.body.textContent?.includes('spotify.user@example.com')).toBe(false);
        wrapper.unmount();
    });

    it('explains that Syncify is checking the account instead of demanding reconnection when check_pending is active', async () => {
        const response: CatalogSearchResponse = {
            query: 'daft punk',
            page: { offset: 0, limit: 20 },
            providers: [
                {
                    provider: 'qobuz',
                    service_id: 2,
                    account_id: 7,
                    supports_playback: true,
                    supports_download: true,
                    tracks: page([discoveryTrack]),
                    albums: page([]),
                    artists: page([]),
                },
            ],
        };

        const enqueueCalls: string[] = [];
        mockInvoke((cmd) => {
            if (cmd === 'enqueue_downloads') enqueueCalls.push(cmd);
            if (cmd === 'get_accounts') {
                return [
                    {
                        id: 7,
                        service_id: 2,
                        service_name: 'qobuz',
                        display_name: 'Studio Qobuz',
                        email: 'qobuz.user@example.com',
                        is_active: true,
                        state: 'enabled',
                        credentials_invalid: true,
                        invalid_reason: 'check_pending',
                        last_synced: null,
                        created_at: null,
                    },
                ];
            }
            if (cmd === 'catalog_search') return response;
            return null;
        });

        const wrapper = mount(SearchView);
        await flushPromises();

        (first('search-tab-providers') as HTMLButtonElement).click();
        await flushPromises();

        const input = first('search-modal-input') as HTMLInputElement;
        vi.useFakeTimers();
        try {
            input.value = 'daft punk';
            input.dispatchEvent(new Event('input'));
            await vi.advanceTimersByTimeAsync(600);
        } finally {
            vi.useRealTimers();
        }
        await flushPromises();

        const downloadBtn = first('catalog-download-track') as HTMLButtonElement;
        expect(downloadBtn).not.toBeNull();
        const reason = downloadBtn.title || '';
        downloadBtn.click();
        await flushPromises();

        expect(enqueueCalls).toHaveLength(0);
        const reported = `${reason} ${document.body.textContent ?? ''}`;
        expect(reported).toMatch(/Checking your qobuz account/i);
        expect(reported).toMatch(/retry on its own/i);
        expect(reported).not.toMatch(/needs to be reconnected/i);

        wrapper.unmount();
    });
});

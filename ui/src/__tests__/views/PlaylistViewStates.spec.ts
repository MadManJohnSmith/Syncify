/**
 * PlaylistViewStates.spec.ts — regresión de auditoría 5, 24, 26 y 46.
 *
 * 5:  la vista distingue «cargando» y «falló» de «esta vacía».
 * 24: Favoritos se lee de la biblioteca (id sintético -1), no de `playlists`.
 * 26: el botón de opciones abre un menú; no borra nada por su cuenta.
 * 46: `/playlists?create=1` abre el formulario de creación y limpia el query.
 * R13: el borrado pide la confirmación unificada de la app, no window.confirm.
 * PL05 (#158): agrupación, portadas de proveedor/mosaico y recuentos reconciliados.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import PlaylistView from '@/views/PlaylistView.vue';
import { mockInvoke, resetMocks } from '../setup';
import { useDialog } from '@/composables/useToast';

const mockPlayerPlay = vi.fn().mockResolvedValue(undefined);
const mockPlayerPlayNext = vi.fn().mockResolvedValue('queued');
vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({
        play: mockPlayerPlay,
        playNext: mockPlayerPlayNext,
    }),
}));

// Estado hoisted: la factoría del mock se evalúa al importar la vista, antes
// de que el cuerpo del módulo declare sus variables, así que vive aquí.
const routerState = vi.hoisted(() => ({
    query: {} as Record<string, unknown>,
    replace: undefined as undefined | ((query: unknown) => Promise<void>),
}));

vi.mock('vue-router', () => ({
    useRouter: () => ({
        push: vi.fn(),
        back: vi.fn(),
        replace: (query: unknown) =>
            routerState.replace ? routerState.replace(query) : Promise.resolve(),
    }),
    useRoute: () => ({ query: routerState.query, params: {} }),
}));

const mockPlaylists = [
    { id: 1, name: 'Chill Vibes', track_count: 2, is_favorite: false, account_id: 1, is_smart: false },
];

const mockTracks = [
    { id: 301, title: 'Chill Track 1', artist_name: 'Artist 1', album_name: 'Album 1', duration_ms: 180000, cover_art_url: 'http://img1.jpg' },
    { id: 302, title: 'Chill Track 2', artist_name: 'Artist 2', album_name: 'Album 2', duration_ms: 200000, cover_art_url: null },
];

function page(tracks: any[], total = tracks.length) {
    return { tracks, total, offset: 0, limit: 500, has_more: false };
}

function covers(prefix: string, count: number) {
    return Array.from({ length: count }, (_, index) => ({
        id: index + 1,
        position: index + 1,
        title: `Track ${index + 1}`,
        artist_name: 'Artist',
        album_name: `Album ${index + 1}`,
        duration_ms: 1000,
        cover_art_url: `https://cdn.test/${prefix}-${index + 1}.jpg`,
    }));
}

function mosaicSources(wrapper: { findAll: (selector: string) => Array<{ attributes: (name: string) => string | undefined }> }): string[] {
    return wrapper.findAll('[data-testid="playlist-cover-mosaic"] [data-testid="track-cover-img"]')
        .map(image => image.attributes('src'))
        .filter((src): src is string => typeof src === 'string');
}

async function mountView(invoke: (cmd: string, args?: any) => unknown) {
    mockInvoke(invoke as any);
    const wrapper = mount(PlaylistView, { attachTo: document.body });
    await flushPromises();
    return wrapper;
}

async function openPlaylist(name: string, wrapper: any) {
    const item = wrapper.findAll('.playlist-item').find((el: any) => el.text().includes(name));
    expect(item).toBeDefined();
    await item!.trigger('click');
    await flushPromises();
}

describe('PlaylistView — estados de carga y error (auditoría 5)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        routerState.query = {};
        document.body.innerHTML = '';
    });

    afterEach(() => {
        document.body.innerHTML = '';
    });

    it('un fallo de carga muestra un error reintentable, no una lista vacía', async () => {
        let fail = true;
        const wrapper = await mountView((cmd) => {
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') {
                if (fail) throw new Error('database is locked');
                return page(mockTracks);
            }
            return null;
        });

        await openPlaylist('Chill Vibes', wrapper);

        expect(wrapper.find('[data-testid="playlist-tracks-error"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="playlist-tracks-empty"]').exists()).toBe(false);
        expect(wrapper.find('[data-testid="playlist-tracks-error"]').text()).toContain('database is locked');

        // El reintento del propio estado de error recupera la lista.
        fail = false;
        await wrapper.find('[data-testid="playlist-tracks-error"] button').trigger('click');
        await flushPromises();

        expect(wrapper.find('[data-testid="playlist-tracks-error"]').exists()).toBe(false);
        expect(wrapper.findAll('.track-row').length).toBe(2);
    });
});

describe('PlaylistView — Favoritos reales (auditoría 24)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        routerState.query = {};
        document.body.innerHTML = '';
    });

    afterEach(() => {
        document.body.innerHTML = '';
    });

    it('lee Favoritos de la biblioteca y no de get_local_playlist_tracks(-1)', async () => {
        const calls: { cmd: string; args: any }[] = [];
        const wrapper = await mountView((cmd, args) => {
            calls.push({ cmd, args: args ?? {} });
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_favorite_tracks') return page(mockTracks, 7);
            if (cmd === 'get_local_playlist_tracks') return page([]);
            return null;
        });

        await openPlaylist('Favorites', wrapper);

        expect(calls.some(c => c.cmd === 'get_favorite_tracks')).toBe(true);
        // El id sintético -1 nunca debe llegar a la consulta de playlists.
        expect(calls.some(c => c.cmd === 'get_local_playlist_tracks' && c.args.playlistId === -1)).toBe(false);
        expect(wrapper.findAll('.track-row').length).toBe(2);

        // El contador de la entrada Favoritos es el real, no 0.
        const favoritesRow = wrapper.findAll('.playlist-item').find((el: any) => el.text().includes('Favorites'));
        expect(favoritesRow!.text()).toContain('7 tracks');
    });
});

describe('PlaylistView — menú de opciones (auditoría 26)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        routerState.query = {};
        document.body.innerHTML = '';
        vi.spyOn(window, 'confirm').mockReturnValue(false);
    });

    afterEach(() => {
        // El diálogo unificado es un singleton de módulo: cierra lo pendiente
        // para no contaminar el test siguiente.
        const { dialogQueue, resolveDialog } = useDialog();
        while (dialogQueue.value.length > 0) resolveDialog(null);
        vi.restoreAllMocks();
        document.body.innerHTML = '';
    });

    function menuButton(wrapper: any, name: string) {
        const row = wrapper.findAll('.playlist-item').find((el: any) => el.text().includes(name));
        const btns = row!.findAll('button');
        return btns[btns.length - 1];
    }

    it('Delete pide la confirmación unificada de la app (no window.confirm) y no borra hasta aceptar', async () => {
        const calls: { cmd: string; args: any }[] = [];
        const wrapper = await mountView((cmd, args) => {
            calls.push({ cmd, args: args ?? {} });
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') return page(mockTracks);
            if (cmd === 'delete_playlist') return null;
            return null;
        });

        await openPlaylist('Chill Vibes', wrapper);
        await menuButton(wrapper, 'Chill Vibes').trigger('click');
        await flushPromises();

        const menu = document.body.querySelector('[data-testid="playlist-options-menu"]') as HTMLElement;
        const deleteBtn = Array.from(menu.querySelectorAll('button'))
            .find(b => (b.textContent ?? '').endsWith('Delete'))!;
        deleteBtn.click();
        await flushPromises();

        // R13: nada de confirm nativo; el diálogo interno queda encolado y la
        // playlist NO se borra mientras está pendiente.
        expect(window.confirm).not.toHaveBeenCalled();
        const { dialogQueue, resolveDialog } = useDialog();
        expect(dialogQueue.value.length).toBe(1);
        expect(calls.some(c => c.cmd === 'delete_playlist')).toBe(false);

        // Al aceptar el diálogo unificado, el borrado sí viaja al backend.
        resolveDialog('confirm');
        await flushPromises();
        expect(calls.some(c => c.cmd === 'delete_playlist')).toBe(true);
    });
});

describe('PlaylistView — acción rápida /playlists?create=1 (auditoría 46)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    afterEach(() => {
        routerState.query = {};
        document.body.innerHTML = '';
    });

    it('montar con ?create=1 abre el formulario y limpia el query del router', async () => {
        routerState.query = { create: '1' };
        const replace = vi.fn().mockResolvedValue(undefined);
        routerState.replace = replace;

        const wrapper = await mountView((cmd) => {
            if (cmd === 'get_playlists') return mockPlaylists;
            if (cmd === 'get_local_playlist_tracks') return page(mockTracks);
            return null;
        });

        // El formulario de creación está abierto sin ningún clic. El modal es
        // un <Teleport to="body">, así que se consulta el body (texto único
        // del modal; el encabezado de la página también dice «Create Playlist»).
        expect(document.body.textContent).toContain('Make playlist public');

        // El parámetro se consume: el replace va sin `create`.
        expect(replace).toHaveBeenCalledTimes(1);
        expect(replace.mock.calls[0][0]).toEqual({ query: {} });
    });
});

describe('PlaylistView — catálogo y portadas PL05', () => {
    beforeEach(() => {
        resetMocks();
        document.body.innerHTML = '';
    });

    const cases: Array<{ name: string; run: () => Promise<void> }> = [
        {
            name: 'reconcilia track_count con las filas y cuenta ocurrencias repetidas',
            run: async () => {
                mockInvoke((cmd) => {
                    if (cmd === 'get_playlists') {
                        return [{ id: 1, name: 'Repetida', track_count: 99, image_url: null, service_name: null }];
                    }
                    if (cmd === 'get_local_playlist_tracks') {
                        return page([
                            { id: 7, position: 1, title: 'Misma', duration_ms: 1000 },
                            { id: 7, position: 2, title: 'Misma', duration_ms: 1000 },
                        ], 2);
                    }
                    return null;
                });

                const wrapper = mount(PlaylistView);
                await flushPromises();
                const item = wrapper.findAll('.playlist-item').find(row => row.text().includes('Repetida'))!;
                await item.trigger('click');
                await flushPromises();

                expect(wrapper.findAll('.track-row')).toHaveLength(2);
                expect(item.text()).toContain('2 tracks');
                expect(wrapper.find('.playlist-header').text()).toContain('2 tracks');
            },
        },
        {
            name: 'quitar una ocurrencia invalida el mosaico y el recuento',
            run: async () => {
                const initial = covers('local', 4);
                let afterRemoval = false;
                mockInvoke((cmd) => {
                    if (cmd === 'get_playlists') {
                        return [{ id: 1, name: 'Local', description: null, track_count: 4, image_url: null }];
                    }
                    if (cmd === 'get_local_playlist_tracks') {
                        return afterRemoval ? page(initial.slice(1), 3) : page(initial, 4);
                    }
                    if (cmd === 'remove_from_playlist') {
                        afterRemoval = true;
                        return 1;
                    }
                    return null;
                });

                const wrapper = mount(PlaylistView);
                await flushPromises();
                const item = wrapper.findAll('.playlist-item').find(row => row.text().includes('Local'))!;
                await item.trigger('click');
                await flushPromises();
                expect(mosaicSources(wrapper.get('.playlist-header'))).toEqual(initial.map(track => track.cover_art_url));

                await wrapper.get('button[aria-label="Remove Track 1 from playlist"]').trigger('click');
                await flushPromises();

                expect(mosaicSources(wrapper.get('.playlist-header'))).toEqual(initial.slice(1).map(track => track.cover_art_url));
                expect(mosaicSources(item)).toEqual(initial.slice(1).map(track => track.cover_art_url));
                expect(item.text()).toContain('3 tracks');
            },
        },
    ];

    it.each(cases)('al quitar una ocurrencia se invalida el mosaico y el recuento de la selección ($name)', async ({ run }) => {
        await run();
    });

    it('links #split-value to a persistent role="alert" error region when split input is invalid', async () => {
        const tracks = covers('split', 4);
        const wrapper = await mountView((cmd) => {
            if (cmd === 'get_playlists') {
                return [{ id: 1, name: 'Split Target', description: null, track_count: 4, image_url: null }];
            }
            if (cmd === 'get_local_playlist_tracks') {
                return page(tracks, 4);
            }
            return null;
        });

        await openPlaylist('Split Target', wrapper);
        await wrapper.get('[data-testid="playlist-tools-button"]').trigger('click');
        await flushPromises();

        const splitItem = document.body.querySelector('[data-testid="playlist-tools-split"]') as HTMLButtonElement | null;
        expect(splitItem).not.toBeNull();
        splitItem!.click();
        await flushPromises();

        const input = document.body.querySelector('#split-value') as HTMLInputElement | null;
        const liveRegion = document.body.querySelector('[data-testid="split-value-error-live"]') as HTMLElement | null;
        expect(input).not.toBeNull();
        expect(liveRegion).not.toBeNull();
        expect(liveRegion!.getAttribute('role')).toBe('alert');
        expect(input!.getAttribute('aria-invalid')).toBeNull();
        expect(input!.getAttribute('aria-describedby')).toBe('split-value-hint');
        expect(document.body.querySelector('[data-testid="split-value-error"]')).toBeNull();

        input!.value = '1';
        input!.dispatchEvent(new Event('input'));
        await flushPromises();

        const errorEl = document.body.querySelector('[data-testid="split-value-error"]') as HTMLElement | null;
        expect(errorEl).not.toBeNull();
        expect(liveRegion!.contains(errorEl)).toBe(true);
        expect(errorEl!.id).toBe('split-value-error');
        expect(input!.getAttribute('aria-invalid')).toBe('true');
        expect(input!.getAttribute('aria-describedby')).toBe('split-value-error');

        wrapper.unmount();
    });
});
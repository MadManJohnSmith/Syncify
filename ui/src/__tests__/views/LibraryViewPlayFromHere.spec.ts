/**
 * #798 — «Reproducir desde aquí» en el menú contextual de Biblioteca: encola
 * la biblioteca con el filtro y orden actuales empezando por la pista
 * pulsada, sin cargarla entera (el resto se pide por páginas a la consulta).
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import LibraryView from '@/views/LibraryView.vue';
import { mockInvoke, resetMocks } from '../setup';
import type { LibraryTrack } from '@/api/types';

const player = vi.hoisted(() => ({
    current: { value: null },
    play: vi.fn(),
    playFrom: vi.fn(),
    playNext: vi.fn(),
    enqueue: vi.fn(),
}));

vi.mock('@/composables/usePlayer', () => ({
    usePlayer: () => ({
        play: player.play,
        playFrom: player.playFrom,
        playNext: player.playNext,
        enqueue: player.enqueue,
        toggle: vi.fn(),
        current: player.current,
    }),
}));

function libraryTrack(id: number): LibraryTrack {
    return {
        id,
        title: `Song ${id}`,
        artist_name: 'Test Artist',
        artist_id: null,
        album_name: 'Test Album',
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
    } as LibraryTrack;
}

const queries: Array<Record<string, unknown>> = [];

async function mountLibrary() {
    queries.length = 0;
    mockInvoke((cmd, args) => {
        if (cmd === 'query_library') {
            const query = (args as { query: Record<string, unknown> }).query;
            queries.push(query);
            if ((query.offset as number) > 0) {
                return { tracks: [libraryTrack(40), libraryTrack(41)], total: 5, offset: query.offset, limit: query.limit, has_more: false };
            }
            return { tracks: [1, 2, 3].map(libraryTrack), total: 5, offset: 0, limit: 100, has_more: true };
        }
        return null;
    });
    const wrapper = mount(LibraryView, { attachTo: document.body });
    await flushPromises();
    return wrapper;
}

describe('LibraryView — Reproducir desde aquí (#798)', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        player.playFrom.mockResolvedValue(undefined);
    });

    it('X-15: con varias pistas elegidas, el menú de una de ellas actúa sobre toda la selección', async () => {
        const wrapper = await mountLibrary();
        await wrapper.find('[data-track-id="1"] input[type="checkbox"]').trigger('click');
        await wrapper.find('[data-track-id="2"] input[type="checkbox"]').trigger('click');
        await flushPromises();

        await wrapper.find('[data-track-id="2"]').trigger('contextmenu');
        await flushPromises();
        expect(document.querySelector('[data-testid="context-selection-download"]')?.textContent).toContain('Download 2 tracks');
        expect(document.querySelector('[data-testid="context-play-from-here"]')).toBeNull();

        // Sobre una fila no elegida, el menú es el de esa pista.
        await wrapper.find('[data-track-id="3"]').trigger('contextmenu');
        await flushPromises();
        expect(document.querySelector('[data-testid="context-selection-download"]')).toBeNull();
        expect(document.querySelector('[data-testid="context-play-from-here"]')).not.toBeNull();
        wrapper.unmount();
    });

    it('el menú contextual ofrece la opción junto a Play y encola desde la pista pulsada', async () => {
        const wrapper = await mountLibrary();

        await wrapper.find('[data-track-id="2"]').trigger('contextmenu');
        await flushPromises();
        const item = document.querySelector<HTMLElement>('[data-testid="context-play-from-here"]');
        expect(item, 'opción Play From Here').not.toBeNull();
        item!.click();
        await flushPromises();

        expect(player.playFrom).toHaveBeenCalledTimes(1);
        const [list, options] = player.playFrom.mock.calls[0];
        // Empieza en la pista pulsada y sigue el orden de la lista (sin la 1).
        expect(list.map((t: { id: number }) => t.id)).toEqual([2, 3]);
        expect(list[0]).toMatchObject({ title: 'Song 2', artist: 'Test Artist' });
        // La primera pista NO se reproduce sola: es la cola completa desde aquí.
        expect(player.play).not.toHaveBeenCalled();

        // El resto se pide por páginas a la consulta de la vista (mismo filtro y
        // orden), desde la posición siguiente a la última encolada.
        const base = queries[0];
        const more = await options.loadMore();
        expect(more.map((t: { id: number }) => t.id)).toEqual([40, 41]);
        const paged = queries[queries.length - 1];
        expect(paged.offset).toBe(3);
        expect(paged.sort).toBe(base.sort);
        expect(paged.direction).toBe(base.direction);
        expect(paged.text).toBe(base.text);
        // Agotada la consulta no se vuelve a pedir.
        expect(await options.loadMore()).toEqual([]);
        wrapper.unmount();
    });
});

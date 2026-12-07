/**
 * TrackCover.spec.ts — regresión de R14 (portadas en todas las pantallas).
 *
 * La portada es el componente que decide cómo se ve una carátula en Library,
 * Playlists, Descargas, Búsqueda, las fichas de álbum/artista y Ahora suena.
 * PlaylistCover añade la precedencia de imagen del proveedor y el mosaico.
 */
import { describe, it, expect } from 'vitest';
import { mount } from '@vue/test-utils';
import TrackCover from '@/components/TrackCover.vue';
import PlaylistCover from '@/components/PlaylistCover.vue';

function coverClasses(wrapper: ReturnType<typeof mount>) {
    return wrapper.find('[data-testid="track-cover"]').classes().join(' ');
}

describe('TrackCover', () => {

    it('cae al gradiente si la URL existe pero el fichero ya no se puede cargar', async () => {
        const wrapper = mount(TrackCover, { props: { src: 'https://cdn.test/missing.jpg', itemId: 1 } });
        expect(wrapper.find('[data-testid="track-cover-img"]').exists()).toBe(true);

        await wrapper.find('[data-testid="track-cover-img"]').trigger('error');

        expect(wrapper.find('[data-testid="track-cover-img"]').exists()).toBe(false);
        expect(coverClasses(wrapper)).toContain('bg-gradient-to-br');
    });

    it('reintenta cuando llega una URL nueva tras un fallo', async () => {
        const wrapper = mount(TrackCover, { props: { src: 'https://cdn.test/missing.jpg', itemId: 1 } });
        await wrapper.find('[data-testid="track-cover-img"]').trigger('error');
        expect(wrapper.find('[data-testid="track-cover-img"]').exists()).toBe(false);

        await wrapper.setProps({ src: 'https://cdn.test/fixed.jpg' });

        const img = wrapper.find('[data-testid="track-cover-img"]');
        expect(img.exists()).toBe(true);
        expect(img.attributes('src')).toBe('https://cdn.test/fixed.jpg');
    });
});

const playlistCoverTiles = [
    { src: 'https://cdn.test/a.jpg', itemId: 1 },
    { src: 'https://cdn.test/b.jpg', itemId: 2 },
    { src: 'https://cdn.test/c.jpg', itemId: 3 },
    { src: 'https://cdn.test/d.jpg', itemId: 4 },
];

describe('PlaylistCover', () => {

    it('cae al mosaico si la imagen del proveedor no carga', async () => {
        const wrapper = mount(PlaylistCover, {
            props: { src: 'https://cdn.test/missing.jpg', itemId: 10, tiles: playlistCoverTiles },
        });

        await wrapper.get('[data-testid="playlist-cover-provider-img"]').trigger('error');

        expect(wrapper.find('[data-testid="playlist-cover-provider-img"]').exists()).toBe(false);
        expect(wrapper.findAll('[data-testid="playlist-cover-mosaic"] [data-testid="track-cover-img"]')).toHaveLength(4);
    });

    it('reintenta una imagen nueva después de un fallo', async () => {
        const wrapper = mount(PlaylistCover, {
            props: { src: 'https://cdn.test/missing.jpg', itemId: 10, tiles: playlistCoverTiles },
        });
        await wrapper.get('[data-testid="playlist-cover-provider-img"]').trigger('error');

        await wrapper.setProps({ src: 'https://cdn.test/fixed.jpg' });

        expect(wrapper.get('[data-testid="playlist-cover-provider-img"]').attributes('src')).toBe('https://cdn.test/fixed.jpg');
    });
});
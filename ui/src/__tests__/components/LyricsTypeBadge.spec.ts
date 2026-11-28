/**
 * LyricsTypeBadge.spec.ts — el campo de tipo de letra nunca miente.
 *
 * Pintar el tipo real de la Versión activa (o `Unknown` si no hay ninguna)
 * es lo que separa este campo de un placeholder.
 */
import { describe, it, expect } from 'vitest';
import { mount } from '@vue/test-utils';
import LyricsTypeBadge from '@/components/LyricsTypeBadge.vue';

describe('LyricsTypeBadge', () => {
    it('muestra el tipo derivado del Nivel de sincronía', () => {
        const wrapper = mount(LyricsTypeBadge, { props: { syncLevel: 'word' } });
        expect(wrapper.attributes('data-lyrics-type')).toBe('synced');
        expect(wrapper.text()).toContain('Synced');
    });

    it('distingue timed de synced', () => {
        const wrapper = mount(LyricsTypeBadge, { props: { syncLevel: 'line' } });
        expect(wrapper.attributes('data-lyrics-type')).toBe('timed');
        expect(wrapper.text()).toContain('Timed');
    });

    it('acepta la proyección de biblioteca cuando no hay versión cargada', () => {
        const wrapper = mount(LyricsTypeBadge, { props: { lyricsType: 'plain' } });
        expect(wrapper.text()).toContain('Plain');
    });

    it('sin versión activa muestra Unknown, no None ni un tipo inventado', () => {
        const wrapper = mount(LyricsTypeBadge, { props: { lyricsType: 'none' } });
        expect(wrapper.attributes('data-lyrics-type')).toBe('unknown');
        expect(wrapper.text()).toContain('Unknown');
        expect(wrapper.text()).not.toContain('None');
        expect(wrapper.attributes('title')).toContain('no active version');
    });

    it('modo iconOnly conserva el tipo en el DOM sin texto', () => {
        const wrapper = mount(LyricsTypeBadge, {
            props: { syncLevel: 'syllable', iconOnly: true },
        });
        expect(wrapper.attributes('data-lyrics-type')).toBe('synced');
        expect(wrapper.text()).not.toContain('Synced');
    });
});

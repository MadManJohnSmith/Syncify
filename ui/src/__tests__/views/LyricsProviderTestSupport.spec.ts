/**
 * #564: el botón «Test» del diálogo de fuentes de letras solo se ofrece en las
 * fuentes que `test_lyrics_provider` puede sondear, las que declaran sonda en
 * el motor. En el resto el usuario pulsaba un botón condenado a fallar.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import LyricsView from '@/views/LyricsView.vue';
import { mockInvoke, resetMocks } from '../setup';
import { useToast } from '@/composables/useToast';

const PROVIDERS = [
    {
        id: 1,
        provider_id: 'lrclib_synced',
        provider_name: 'LRCLIB (synced)',
        enabled: true,
        priority: 1,
        sync_level: 'line',
        test_supported: false,
    },
    {
        id: 2,
        provider_id: 'spotify_color',
        provider_name: 'Spotify Color Lyrics',
        enabled: true,
        priority: 2,
        sync_level: 'line',
        test_supported: true,
    },
];

const CONFIG = {
    id: 1, min_sync_level: 'none', preferred_language: '', storage_format: 'lrc',
    auto_fetch_on_import: false, retry_failed: false, retry_frequency: 'always',
};

function testButtons(row: Element): HTMLButtonElement[] {
    return Array.from(row.querySelectorAll('button')).filter(
        button => button.getAttribute('title') === 'Test provider connection',
    );
}

describe('#564: «Test» solo en fuentes con prueba de conectividad', () => {
    beforeEach(() => {
        resetMocks();
        vi.clearAllMocks();
        document.body.innerHTML = '';
    });

    it('oculta «Test» en las Fuentes sin sonda y lo mantiene en las que la declaran', async () => {
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return { tracks: [], total: 0, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics_stats') return { total_tracks: 0, with_lyrics: 0, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            return undefined;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();

        const openSources = wrapper.find('button[title="Lyrics sources and preferences"]');
        expect(openSources.exists()).toBe(true);
        await openSources.trigger('click');
        await flushPromises();

        const dialog = document.body.querySelector('.provider-settings');
        expect(dialog).not.toBeNull();
        const rows = Array.from(dialog!.querySelectorAll('.provider-list > div'));

        const rowWithoutProbe = rows.find(row => row.textContent?.includes('LRCLIB (synced)'));
        expect(rowWithoutProbe).toBeTruthy();
        expect(testButtons(rowWithoutProbe!)).toHaveLength(0);

        const rowWithProbe = rows.find(row => row.textContent?.includes('Spotify Color Lyrics'));
        expect(rowWithProbe).toBeTruthy();
        expect(testButtons(rowWithProbe!)).toHaveLength(1);
    });

    it('una prueba fallida dice por qué en un aviso', async () => {
        const detail = 'Spotify needs a saved sp_dc cookie';
        mockInvoke((cmd) => {
            if (cmd === 'get_library') return { tracks: [], total: 0, offset: 0, limit: 500, has_more: false };
            if (cmd === 'get_lyrics_stats') return { total_tracks: 0, with_lyrics: 0, synced_lyrics: 0, embedded_lyrics: 0 };
            if (cmd === 'get_lyrics_providers') return PROVIDERS;
            if (cmd === 'get_lyrics_config') return CONFIG;
            if (cmd === 'test_lyrics_provider') throw new Error(detail);
            return undefined;
        });

        const wrapper = mount(LyricsView);
        await flushPromises();
        await wrapper.find('button[title="Lyrics sources and preferences"]').trigger('click');
        await flushPromises();
        testButtons(document.body.querySelector('.provider-settings')!)[0].click();
        await flushPromises();

        const shown = useToast().toasts.value.map(toast => `${toast.type} ${toast.description}`);
        expect(shown.some(text => text.includes('error') && text.includes(detail))).toBe(true);
    });
});

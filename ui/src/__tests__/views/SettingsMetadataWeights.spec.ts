/**
 * #886: el simulador de pesos da lo que la biblioteca mostrará, y guardar los
 * pesos refresca las páginas de biblioteca ya cargadas.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import SettingsMetadata from '@/views/settings/SettingsMetadata.vue';
import { useMetadataSettings } from '@/composables/useMetadataSettings';
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation';
import * as settingsApi from '@/api/settings';
import { mockInvoke, resetMocks } from '../setup';

const FACTORY = {
    weight_album: 1, weight_isrc: 1, weight_mb_id: 1, weight_cover: 1, weight_year: 1, weight_genre: 1,
};
let stored: Record<string, number>;

async function resultingScore(weights: Partial<typeof FACTORY>): Promise<string> {
    stored = { ...FACTORY, ...weights };
    const wrapper = mount(SettingsMetadata, { shallow: true });
    await flushPromises();
    const text = wrapper.text().match(/Resulting score:\s*(\d+)%/)?.[1] ?? 'missing';
    wrapper.unmount();
    return text;
}

describe('Settings → Metadata: pesos de la puntuación (#886)', () => {
    beforeEach(() => {
        resetMocks();
        mockInvoke(async (cmd: string, args?: any) => {
            if (cmd === 'get_metadata_preferences') return { id: 1, ...stored };
            if (cmd === 'update_metadata_preferences') return args.settings;
            return [];
        });
    });
    afterEach(() => resetMocks());

    it('la muestra usa los puntos de la biblioteca', async () => {
        // Título, artista, álbum, año, portada y género: 60 con los de fábrica.
        expect(await resultingScore({})).toBe('60');
        expect(await resultingScore({ weight_isrc: 0, weight_mb_id: 0 })).toBe('100');
        // 40 de 40 + 200 + 20.
        expect(await resultingScore({ weight_isrc: 10 })).toBe('32');
    });

    it('guardar los pesos invalida las páginas de biblioteca', async () => {
        const onInvalidated = vi.fn();
        const off = onLibraryPagesInvalidated(onInvalidated);
        await useMetadataSettings().saveSettings();
        expect(onInvalidated).toHaveBeenCalledWith('metadata');
        off();
    });

    it('restablecer todo también las invalida: devuelve los pesos de fábrica', async () => {
        const onInvalidated = vi.fn();
        const off = onLibraryPagesInvalidated(onInvalidated);
        await settingsApi.resetToDefaults('advanced');
        expect(onInvalidated).not.toHaveBeenCalled();
        await settingsApi.resetToDefaults('all');
        expect(onInvalidated).toHaveBeenCalledWith('metadata');
        off();
    });

    it('renders no historical repair sections or modals in everyday metadata settings', async () => {
        stored = { ...FACTORY };
        const wrapper = mount(SettingsMetadata, { shallow: true });
        await flushPromises();
        expect(wrapper.findComponent({ name: 'TidalRepairReviewModal' }).exists()).toBe(false);
        expect(wrapper.findComponent({ name: 'DisambiguationRepairReviewModal' }).exists()).toBe(false);
        expect(wrapper.findComponent({ name: 'UuidRenameRevertModal' }).exists()).toBe(false);
        expect(wrapper.findComponent({ name: 'RepairHistoryModal' }).exists()).toBe(false);
        wrapper.unmount();
    });
});

describe('Settings → Metadata: opciones del análisis de tempo', () => {
    it('«only missing» y «force re-analyze» no quedan encendidos a la vez', async () => {
        resetMocks();
        mockInvoke(async () => []);
        const wrapper = mount(SettingsMetadata);
        await flushPromises();
        const view = wrapper.vm as unknown as {
            tempo: { onlyMissing: { value: boolean }, forceReanalyze: { value: boolean } },
            toggleTempoScope: (a: { value: boolean }, b: { value: boolean }) => void,
        };
        view.tempo.onlyMissing.value = true;
        view.tempo.forceReanalyze.value = false;

        view.toggleTempoScope(view.tempo.forceReanalyze, view.tempo.onlyMissing);

        expect(view.tempo.forceReanalyze.value).toBe(true);
        expect(view.tempo.onlyMissing.value).toBe(false);
        wrapper.unmount();
    });
});

/**
 * #886: el simulador de pesos da lo que la biblioteca mostrará, y guardar los
 * pesos refresca las páginas de biblioteca ya cargadas.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import SettingsMetadata from '@/views/settings/SettingsMetadata.vue';
import { resetLiveAnnouncer, useLiveAnnouncer } from '@/composables/useLiveAnnouncer';
import { useMetadataSettings } from '@/composables/useMetadataSettings';
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation';
import * as settingsApi from '@/api/settings';
import { open } from '@tauri-apps/plugin-dialog';
import { TauriEvents } from '@/api/tauri';
import { mockInvoke, emitMockEvent, resetMocks } from '../setup';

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

describe('Settings → Metadata: Offline MusicBrainz Catalog', () => {
    beforeEach(() => {
        resetMocks();
        vi.mocked(open).mockReset();
    });
    afterEach(() => resetMocks());

    it('renders plain-language catalog summary without raw database column names', async () => {
        mockInvoke(async (cmd: string) => {
            if (cmd === 'get_metadata_preferences') return { id: 1, ...FACTORY };
            if (cmd === 'get_mb_dump_state') {
                return {
                    dump_path: '/data/mbdump.tar.bz2',
                    dump_timestamp: '2026-10-01T12:00:00Z',
                    schema_version: 1,
                    recording_rows: 12500,
                    isrc_rows: 8400,
                    artist_rows: 2100,
                    artist_credit_name_rows: 3200,
                    status: 'completed',
                    error: null,
                    imported_at: '2026-10-02T14:30:00Z',
                };
            }
            return [];
        });

        const wrapper = mount(SettingsMetadata);
        await flushPromises();

        const section = wrapper.get('[data-testid="offline-mb-catalog"]');
        expect(section.find('input[type="text"]').exists()).toBe(false);
        expect(section.get('[data-testid="mb-catalog-status"]').text()).toBe('Completed');
        expect(section.get('[data-testid="mb-catalog-counts"]').text()).toMatch(
            /12[,.]500 recordings · 3[,.]200 artist credits · 8[,.]400 ISRCs/
        );
        expect(section.get('[data-testid="mb-catalog-last-import"]').text()).toMatch(/^Last imported /);
        expect(section.text()).not.toMatch(/recording_rows|artist_credit_name_rows|isrc_rows/);
        wrapper.unmount();
    });

    it('picks an archive via native dialog, tracks live progress, imports, and cleans up listener on unmount', async () => {
        let resolveImport: ((val: unknown) => void) | null = null;
        const importedPaths: string[] = [];

        vi.mocked(open).mockResolvedValue('/archives/mbdump-2026.tar.xz');
        mockInvoke(async (cmd: string, args?: Record<string, unknown>) => {
            if (cmd === 'get_metadata_preferences') return { id: 1, ...FACTORY };
            if (cmd === 'get_mb_dump_state') return null;
            if (cmd === 'import_mb_dump') {
                importedPaths.push(String(args?.dumpPath ?? ''));
                return new Promise((res) => {
                    resolveImport = res;
                });
            }
            return [];
        });

        const wrapper = mount(SettingsMetadata);
        await flushPromises();

        const importBtn = wrapper.get('[data-testid="mb-catalog-import"]');
        expect((importBtn.element as HTMLButtonElement).disabled).toBe(true);

        await wrapper.get('[data-testid="mb-catalog-choose-archive"]').trigger('click');
        await flushPromises();

        expect(open).toHaveBeenCalledWith(expect.objectContaining({
            directory: false,
            multiple: false,
            filters: [{ name: 'MusicBrainz Archive', extensions: ['tar', 'bz2', 'xz'] }],
        }));
        expect(wrapper.get('[data-testid="mb-catalog-selected-file"]').text()).toBe('mbdump-2026.tar.xz');
        expect((importBtn.element as HTMLButtonElement).disabled).toBe(false);

        await importBtn.trigger('click');
        await flushPromises();
        expect(importedPaths).toEqual(['/archives/mbdump-2026.tar.xz']);

        emitMockEvent(TauriEvents.MB_DUMP_PROGRESS, {
            table: 'artist_credit_name',
            rows: 500,
            expected: 1000,
        });
        await flushPromises();

        const progress = wrapper.get('[data-testid="mb-catalog-progress"]');
        expect(progress.text()).toMatch(/Importing Artist credits: 500 of 1[,.]000 entries/);
        expect(progress.text()).toMatch(/50%/);

        resolveImport!({
            recording: 1200,
            artist: 300,
            artist_credit_name: 450,
            isrc: 900,
        });
        await flushPromises();

        const success = wrapper.get('[data-testid="mb-catalog-success"]');
        expect(useLiveAnnouncer().politeMessage.value).toMatch(/1[,.]200 recordings/);
        expect(success.text()).toMatch(/1[,.]200 recordings/);
        expect(wrapper.find('[data-testid="mb-catalog-progress"]').exists()).toBe(false);
        resetLiveAnnouncer();

        wrapper.unmount();

        // After unmount, emitting MB_DUMP_PROGRESS must not throw or leave active listeners
        emitMockEvent(TauriEvents.MB_DUMP_PROGRESS, {
            table: 'recording',
            rows: 10,
            expected: 100,
        });
    });

    it('surfaces import errors in an alert banner', async () => {
        vi.mocked(open).mockResolvedValue('/archives/bad.tar');
        mockInvoke(async (cmd: string) => {
            if (cmd === 'get_metadata_preferences') return { id: 1, ...FACTORY };
            if (cmd === 'get_mb_dump_state') return null;
            if (cmd === 'import_mb_dump') throw new Error('Corrupted archive');
            return [];
        });

        const wrapper = mount(SettingsMetadata);
        await flushPromises();

        await wrapper.get('[data-testid="mb-catalog-choose-archive"]').trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="mb-catalog-import"]').trigger('click');
        await flushPromises();

        const alert = wrapper.get('[data-testid="mb-catalog-error"]');
        expect(useLiveAnnouncer().assertiveMessage.value).toMatch(/Corrupted archive/);
        expect(alert.text()).toMatch(/Corrupted archive/);
        resetLiveAnnouncer();
        wrapper.unmount();
    });
});

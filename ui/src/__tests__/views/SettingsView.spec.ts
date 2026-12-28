/**
 * Unit tests for SettingsView.vue
 * Tests component rendering and navigation, matching the current sidebar-based structure
 */
import { describe, it, expect, beforeEach, vi } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import SettingsView from '../../views/SettingsView.vue';
import { mockInvoke, resetMocks } from '../setup';

describe('SettingsView', () => {
    beforeEach(() => {
        resetMocks();
        // Mock all the settings commands
        mockInvoke((command) => {
            // Services and accounts for dynamic UI
            if (command === 'get_services') return [
                { id: 1, name: 'spotify', display_name: 'Spotify' },
                { id: 2, name: 'apple_music', display_name: 'Apple Music' },
                { id: 3, name: 'tidal', display_name: 'Tidal' },
                { id: 4, name: 'qobuz', display_name: 'Qobuz' },
                { id: 5, name: 'deezer', display_name: 'Deezer' },
                { id: 6, name: 'soundcloud', display_name: 'SoundCloud' },
            ];
            if (command === 'get_accounts') return [];
            // Sync settings composable
            if (command === 'get_service_preferences') return [];
            if (command === 'get_service_sync_settings') return [];
            if (command === 'get_sync_settings') return null;
            // Download settings composable
            if (command === 'get_quality_preferences') return [];
            if (command === 'get_folder_settings') return null;
            if (command === 'get_audio_processing_settings') return null;
            // Lyrics settings composable
            if (command === 'get_lyrics_providers') return [];
            if (command === 'get_lyrics_config') return null;
            // Advanced settings composable
            if (command === 'get_advanced_settings') return null;
            // WK03b (#434): composition preference
            if (command === 'get_composition_mode') return 'compatible';
            // Health check
            if (command === 'health_check') return {
                database_ok: true,
                python_ok: true,
                ffmpeg_available: true,
                chromaprint_available: false,
                services_configured: ['spotify'],
                errors: []
            };
            return null;
        });
    });

    const saveStatusOf = (wrapper: ReturnType<typeof mount>) =>
        wrapper.find('[data-testid="settings-save-status"]').text();

    it('opens without waiting for a health check it does not show', async () => {
        const { invoke } = await import('@tauri-apps/api/core');
        vi.mocked(invoke).mockClear();
        const wrapper = mount(SettingsView);
        await flushPromises();

        expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === 'run_health_check')).toBe(false);
        wrapper.unmount();
    });

    it('has no Save Changes button: a toggle saves itself and the status says so', async () => {
        const batches: unknown[] = [];
        mockInvoke((command, args) => {
            if (command === 'get_services') return [];
            if (command === 'get_accounts') return [];
            if (command === 'save_settings_batch') batches.push(args?.settings);
            return null;
        });

        const wrapper = mount(SettingsView);
        await flushPromises();

        expect(wrapper.findAll('button').some(b => b.text().includes('Save Changes'))).toBe(false);
        // Abrir Ajustes no es guardar nada.
        expect(saveStatusOf(wrapper)).toBe('');

        await wrapper.findAll('[role="switch"]')[0].trigger('click');
        await flushPromises();

        expect(batches).toContainEqual({ start_on_boot: 'true' });
        expect(saveStatusOf(wrapper)).toBe('Changes saved');
        wrapper.unmount();
    });

    it('shows a failed autosave in the single status indicator', async () => {
        mockInvoke((command) => {
            if (command === 'save_settings_batch') throw new Error('Database write error');
            if (command === 'get_services') return [];
            if (command === 'get_accounts') return [];
            return null;
        });

        const wrapper = mount(SettingsView);
        await flushPromises();

        await wrapper.findAll('[role="switch"]')[0].trigger('click');
        await flushPromises();

        expect(saveStatusOf(wrapper)).toContain('Could not save: Database write error');
        expect(wrapper.findAll('[role="switch"]')[0].attributes('aria-checked')).toBe('false');
        wrapper.unmount();
    });

    it('does not write a stale sync_settings concurrency value when a sync field autosaves', async () => {
        // Concurrency has a single source of truth: the KV key dl_concurrent_downloads,
        // which only SettingsDownloads.vue writes (settingsApi.setMaxConcurrentDownloads).
        // update_sync_settings mirrors that value for compatibility, so it must send the
        // value the worker is actually running with, never useSyncSettings' cached copy.
        const workerConcurrency = 7;
        const syncSettingsPayloads: Record<string, unknown>[] = [];

        mockInvoke((command, args) => {
            if (command === 'get_services') return [];
            if (command === 'get_accounts') return [];
            if (command === 'get_service_preferences') return [];
            if (command === 'get_service_sync_settings') return [];
            if (command === 'get_sync_settings') {
                return {
                    id: 1,
                    auto_sync_enabled: true,
                    sync_interval_value: 1,
                    sync_interval_unit: 'hours',
                    sync_on_startup: true,
                    background_download: true,
                    max_concurrent_downloads: 2,
                    rate_limit_delay_ms: 500,
                    pause_on_metered: true,
                    pause_on_low_battery: true,
                };
            }
            if (command === 'get_quality_preferences') return [];
            if (command === 'get_folder_settings') return null;
            if (command === 'get_audio_processing_settings') return null;
            if (command === 'get_lyrics_providers') return [];
            if (command === 'get_lyrics_config') return null;
            if (command === 'get_advanced_settings') return null;
            if (command === 'get_effective_download_preferences') {
                return { maxConcurrentDownloads: workerConcurrency };
            }
            if (command === 'update_sync_settings') {
                syncSettingsPayloads.push((args as { settings?: Record<string, unknown> })?.settings ?? {});
            }
            return null;
        });

        const wrapper = mount(SettingsView);
        await flushPromises();

        const syncTab = wrapper.findAll('nav[aria-label="Settings categories"] button').find(b => b.text().includes('Sync & Scheduling'));
        await syncTab!.trigger('click');
        await flushPromises();
        await wrapper.get('#rate-limit-delay').setValue('800');
        await flushPromises();

        expect(syncSettingsPayloads.length).toBeGreaterThan(0);
        syncSettingsPayloads.forEach(payload => {
            expect(payload.max_concurrent_downloads).toBe(workerConcurrency);
        });

        wrapper.unmount();
    });

    it('shows Appearance only in its own category, not inside General (#51)', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        expect(wrapper.find('[data-testid="settings-general-appearance"]').exists()).toBe(false);
        expect(wrapper.findAll('h3').some(h => h.text() === 'Appearance')).toBe(false);

        const appearanceTab = wrapper.findAll('nav[aria-label="Settings categories"] button').find(b => b.text().includes('Appearance'));
        await appearanceTab!.trigger('click');
        await flushPromises();
        expect(wrapper.find('h2').text()).toBe('Appearance');
        wrapper.unmount();
    });
});
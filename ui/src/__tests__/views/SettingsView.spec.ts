/**
 * Unit tests for SettingsView.vue
 * Tests component rendering and navigation, matching the current sidebar-based structure
 */
import { describe, it, expect, beforeEach } from 'vitest';
import { mount, flushPromises } from '@vue/test-utils';
import SettingsView from '../../views/SettingsView.vue';
import { mockInvoke, resetMocks } from '../setup';
import { useToast } from '@/composables/useToast';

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

    it('renders the Settings header', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();
        expect(wrapper.text()).toContain('Settings');
    });

    it('renders sidebar with settings categories', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        // Check for some expected category buttons
        expect(wrapper.text()).toContain('General');
        expect(wrapper.text()).toContain('Services');
        expect(wrapper.text()).toContain('Advanced');
    });

    it('#197: does not render the retired Duplicates category', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        // Retired in #197 (SB02): the duplicate settings had no consumer and
        // their whole tab went away with them (reopening row in the matrix).
        expect(wrapper.text()).not.toContain('Duplicates');
    });

    it('renders Save Changes button in sidebar', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        const saveButton = wrapper.findAll('button').find(b => b.text().includes('Save Changes'));
        expect(saveButton).toBeDefined();
    });

    it('renders Reset to Defaults button in sidebar', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        const resetButton = wrapper.findAll('button').find(b => b.text().includes('Reset to Defaults'));
        expect(resetButton).toBeDefined();
    });

    it('starts with General category active by default', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        // General category content should be visible
        expect(wrapper.text()).toContain('Application behavior');
    });

    it('navigates to Services category when clicked', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        // Find and click Services button
        const buttons = wrapper.findAll('button');
        const servicesButton = buttons.find(b => b.text().includes('Services'));
        expect(servicesButton).toBeDefined();

        await servicesButton!.trigger('click');
        await flushPromises();

        // Should now show Services content
        expect(wrapper.text()).toContain('Services & Priorities');
        expect(wrapper.text()).toContain('Manage connections');
    });

    it('renders the composition controls in the Appearance category (#434)', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        const buttons = wrapper.findAll('button');
        const appearanceButton = buttons.find(b => b.text().includes('Appearance'));
        expect(appearanceButton).toBeDefined();

        await appearanceButton!.trigger('click');
        await flushPromises();

        expect(wrapper.text()).toContain('Rendering composition');
        expect(wrapper.find('[data-testid="composition-settings"]').exists()).toBe(true);
        expect(wrapper.get('[data-testid="composition-mode-accelerated"]').text()).toContain('Accelerated');
    });

    it('navigates to Advanced category when clicked', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        // Find and click Advanced button
        const buttons = wrapper.findAll('button');
        const advancedButton = buttons.find(b => b.text().includes('Advanced'));
        expect(advancedButton).toBeDefined();

        await advancedButton!.trigger('click');
        await flushPromises();

        // Should now show Advanced content
        expect(wrapper.text()).toContain('Database, networking, and debug');
        expect(wrapper.text()).toContain('Advanced');
    });

    it('renders service cards in Services category', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        // Navigate to Services
        const buttons = wrapper.findAll('button');
        const servicesButton = buttons.find(b => b.text().includes('Services'));
        await servicesButton!.trigger('click');
        await flushPromises();

        // Should show services section heading
        expect(wrapper.text()).toContain('Services & Priorities');
    });

    it('does not contain hardcoded static "Last saved: Just now" text', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        expect(wrapper.text()).not.toContain('Last saved: Just now');
        expect(wrapper.html()).not.toContain('Last saved: Just now');
    });

    it('emits error notification when saving settings fails', async () => {
        const toast = useToast();
        toast.clearAllHistory();

        mockInvoke((command) => {
            if (command === 'save_settings_batch' || command === 'save_general_settings' || command === 'update_sync_settings') {
                throw new Error('Database write error');
            }
            if (command === 'get_services') return [];
            if (command === 'get_accounts') return [];
            return null;
        });

        const wrapper = mount(SettingsView);
        await flushPromises();

        const saveButton = wrapper.findAll('button').find(b => b.text().includes('Save Changes'));
        expect(saveButton).toBeDefined();

        await saveButton!.trigger('click');
        await flushPromises();

        const hasErrorToast = toast.toasts.value.some(t => t.type === 'error' && t.title.includes('Failed to save settings'));
        expect(hasErrorToast).toBe(true);
    });

    it('does not write a stale sync_settings concurrency value on Save Changes', async () => {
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

        const saveButton = wrapper.findAll('button').find(b => b.text().includes('Save Changes'));
        await saveButton!.trigger('click');
        await flushPromises();

        expect(syncSettingsPayloads.length).toBeGreaterThan(0);
        syncSettingsPayloads.forEach(payload => {
            expect(payload.max_concurrent_downloads).toBe(workerConcurrency);
        });

        wrapper.unmount();
    });
});
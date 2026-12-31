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

    it('filters all categories by keyword, name, and description across groups and restores group filter on clear', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        // Select Core & UI group first (does not include Audio Quality or Audio Processing)
        await wrapper.get('[data-testid="settings-group-core"]').trigger('click');
        await flushPromises();
        expect(wrapper.findAll('.settings-nav nav button')).toHaveLength(3);

        // Search by keyword "flac" finds Audio Quality across all groups
        const searchInput = wrapper.get('[data-testid="settings-search-input"]');
        await searchInput.setValue('flac');
        await flushPromises();
        const flacItems = wrapper.findAll('.settings-nav-item');
        expect(flacItems).toHaveLength(1);
        expect(flacItems[0].text()).toMatch(/Audio Quality/);
        expect(wrapper.get('h2').text()).toBe('Audio Quality');
        expect(wrapper.find('[data-testid="settings-search-clear"]').exists()).toBe(true);

        // Search by keyword "replaygain" finds Audio Processing
        await searchInput.setValue('replaygain');
        await flushPromises();
        const replaygainItems = wrapper.findAll('.settings-nav-item');
        expect(replaygainItems).toHaveLength(1);
        expect(replaygainItems[0].text()).toMatch(/Audio Processing/);

        // Search by keyword "proxy" finds Advanced
        await searchInput.setValue('proxy');
        await flushPromises();
        const proxyItems = wrapper.findAll('.settings-nav-item');
        expect(proxyItems).toHaveLength(1);
        expect(proxyItems[0].text()).toMatch(/Advanced/);

        // Zero matches shows empty state with Clear search button
        await searchInput.setValue('zzzz-no-match');
        await flushPromises();
        expect(wrapper.find('[data-testid="settings-search-empty"]').exists()).toBe(true);
        await wrapper.get('[data-testid="settings-search-clear-empty"]').trigger('click');
        await flushPromises();

        // Clearing search restores the selected Core & UI group tab filter
        expect((searchInput.element as HTMLInputElement).value).toBe('');
        expect(wrapper.findAll('.settings-nav-item')).toHaveLength(3);
        wrapper.unmount();
    });

    it('separates Downloads & Output and Folder Structure into distinct categories', async () => {
        const wrapper = mount(SettingsView);
        await flushPromises();

        const navItems = wrapper.findAll('.settings-nav-item');
        expect(navItems).toHaveLength(13);

        const downloadsTab = navItems.find(b => b.text().includes('Downloads & Output'));
        const foldersTab = navItems.find(b => b.text().includes('Folder Structure'));
        expect(downloadsTab).toBeDefined();
        expect(foldersTab).toBeDefined();

        await downloadsTab!.trigger('click');
        await flushPromises();
        expect(wrapper.get('h2').text()).toBe('Downloads & Output');
        expect(wrapper.find('[data-testid="sidecar-settings"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="preset-template-select"]').exists()).toBe(false);

        await foldersTab!.trigger('click');
        await flushPromises();
        expect(wrapper.get('h2').text()).toBe('Folder Structure');
        expect(wrapper.find('[data-testid="preset-template-select"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="sidecar-settings"]').exists()).toBe(false);
        wrapper.unmount();
    });

    it('indexes rendered sections across categories, jumps to anchors on click, and excludes hidden transcoding terms', async () => {
        const scrollIntoViewMock = vi.fn();
        const originalScrollIntoView = Element.prototype.scrollIntoView;
        Element.prototype.scrollIntoView = scrollIntoViewMock;

        const wrapper = mount(SettingsView, { attachTo: document.body });
        await flushPromises();

        const searchInput = wrapper.get('[data-testid="settings-search-input"]');

        const expectedMatches: Array<[string, string, string]> = [
            ['silence', 'Downloads & Output', 'downloads-silence'],
            ['trim', 'Downloads & Output', 'downloads-silence'],
            ['rejected', 'Downloads & Output', 'downloads-rejected'],
            ['auto-download', 'Downloads & Output', 'downloads-favorites'],
            ['symfonium', 'Metadata & Tags', 'metadata-symfonium'],
            ['notifications', 'General', 'general-notifications'],
            ['bpm', 'Metadata & Tags', 'metadata-bpm'],
            ['tempo', 'Metadata & Tags', 'metadata-bpm'],
            ['repair', 'Advanced', 'advanced-repairs'],
            ['vacuum', 'Advanced', 'advanced-debug'],
            ['reconcile', 'Backup & Restore', 'backup-integrity'],
            ['concurrency', 'Sync & Scheduling', 'sync-downloads'],
        ];

        for (const [query, expectedCategory, expectedSectionId] of expectedMatches) {
            await searchInput.setValue(query);
            await flushPromises();
            const matchedCategories = wrapper.findAll('.settings-nav-item').map(el => el.text());
            expect(matchedCategories.some(text => text.includes(expectedCategory)), query).toBe(true);
            const jumpLink = wrapper.find(`[data-testid="settings-section-jump-${expectedSectionId}"]`);
            expect(jumpLink.exists(), `Missing jump link for ${query} -> ${expectedSectionId}`).toBe(true);
        }

        // Searching "sidecar" matches both Downloads & Output and Lyrics with section jump links
        await searchInput.setValue('sidecar');
        await flushPromises();
        const sidecarCategories = wrapper.findAll('.settings-nav-item').map(el => el.text());
        expect(sidecarCategories.some(text => text.includes('Downloads & Output'))).toBe(true);
        expect(sidecarCategories.some(text => text.includes('Lyrics'))).toBe(true);
        expect(wrapper.find('[data-testid="settings-section-jump-downloads-sidecars"]').exists()).toBe(true);
        expect(wrapper.find('[data-testid="settings-section-jump-lyrics-storage"]').exists()).toBe(true);

        // Clicking a section jump link opens its category, scrolls to the anchor, and highlights it
        await wrapper.get('[data-testid="settings-section-jump-lyrics-storage"]').trigger('click');
        await flushPromises();
        expect(wrapper.get('h2').text()).toBe('Lyrics');
        const targetSection = document.getElementById('lyrics-storage');
        expect(targetSection).not.toBeNull();
        expect(scrollIntoViewMock).toHaveBeenCalled();
        expect(targetSection!.classList.contains('settings-section-highlighted')).toBe(true);

        // Hidden transcoding controls must not produce false-positive search matches
        for (const hiddenTerm of ['transcoding', 'ffmpeg']) {
            await searchInput.setValue(hiddenTerm);
            await flushPromises();
            expect(wrapper.find('[data-testid="settings-search-empty"]').exists(), hiddenTerm).toBe(true);
            expect(wrapper.findAll('.settings-nav-item')).toHaveLength(0);
        }

        Element.prototype.scrollIntoView = originalScrollIntoView;
        wrapper.unmount();
    });

    it('renders an inline error banner with a working Retry button when initial settings load fails', async () => {
        const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
        const { useAdvancedSettings } = await import('@/composables/useAdvancedSettings');
        const loadSpy = vi
            .spyOn(useAdvancedSettings(), 'loadSettings')
            .mockRejectedValueOnce(new Error('Settings store unreachable'))
            .mockResolvedValueOnce(undefined);

        const wrapper = mount(SettingsView);
        await flushPromises();

        const errorBanner = wrapper.find('[data-testid="settings-load-error"]');
        expect(errorBanner.exists()).toBe(true);
        expect(errorBanner.text()).toMatch(/Settings store unreachable/);

        await wrapper.get('[data-testid="settings-load-retry"]').trigger('click');
        await flushPromises();

        expect(loadSpy).toHaveBeenCalledTimes(2);
        expect(wrapper.find('[data-testid="settings-load-error"]').exists()).toBe(false);

        loadSpy.mockRestore();
        errorSpy.mockRestore();
        wrapper.unmount();
    });

    it('updates settings-save-status for notification, quality, and service preference writes', async () => {
        const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});
        let failTray = false;
        let finishQualitySave: ((value: unknown) => void) | null = null;
        mockInvoke((command) => {
            if (command === 'get_services') return [
                { id: 1, name: 'qobuz', display_name: 'Qobuz', supports_download: 1 },
            ];
            if (command === 'get_accounts') return [
                { id: 10, service_id: 1, service_name: 'qobuz', username: 'alice', email: 'alice@example.com', is_active: true, state: 'enabled' },
            ];
            if (command === 'get_service_statuses') return [
                { name: 'qobuz', connected: true, credentials_invalid: false, account_email: 'alice@example.com' },
            ];
            if (command === 'get_service_preferred_accounts') return [];
            if (command === 'set_service_preferred_account') return { service_name: 'qobuz', account_id: 10 };
            if (command === 'get_service_preferences') return [
                { id: 1, service_name: 'qobuz', priority: 1, auto_import_enabled: true },
            ];
            if (command === 'update_service_preference') return { id: 1, service_name: 'qobuz', priority: 1, auto_import_enabled: false };
            if (command === 'get_service_sync_settings') return [];
            if (command === 'get_sync_settings') return null;
            if (command === 'get_kv_settings') return {};
            if (command === 'save_setting') return null;
            if (command === 'get_tray_settings') {
                return {
                    closeToTray: true, startMinimized: false, startOnBoot: false,
                    notificationsEnabled: true, notifyDownloadComplete: true,
                    notifySyncComplete: true, notifyErrors: true, notifyUpdates: true,
                    notificationSound: false, notifyWhenVisible: false,
                    showTrayIcon: true, trayIconStyle: 'color',
                };
            }
            if (command === 'update_tray_settings') {
                if (failTray) throw new Error('Tray write failed');
                return null;
            }
            if (command === 'get_global_max_quality') return 'any';
            if (command === 'set_global_max_quality') {
                return new Promise((resolve) => { finishQualitySave = resolve; });
            }
            if (command === 'get_quality_preferences') return [
                { id: 1, service_name: 'qobuz', max_quality: 'hires', preferred_format: 'flac', fallback_quality: 'high', fallback_format: 'mp3' },
            ];
            if (command === 'get_available_qualities_for_service') return ['inherit', 'high', 'lossless', 'hires'];
            if (command === 'update_quality_preference') return { id: 1, service_name: 'qobuz', max_quality: 'lossless', preferred_format: 'flac', fallback_quality: 'high', fallback_format: 'mp3' };
            return null;
        });

        const wrapper = mount(SettingsView);
        await flushPromises();

        // 1. General notification toggle -> Changes saved, then error -> Could not save
        const notifSwitch = wrapper
            .get('[data-testid="notification-preferences"]')
            .findAll('button[role="switch"]')
            .find(b => b.attributes('aria-label') === 'Errors');
        await notifSwitch!.trigger('click');
        await flushPromises();
        expect(saveStatusOf(wrapper)).toBe('Changes saved');

        failTray = true;
        await notifSwitch!.trigger('click');
        await flushPromises();
        expect(saveStatusOf(wrapper)).toMatch(/Could not save: Tray write failed/);
        failTray = false;

        // 2. Quality tab global ceiling -> Saving… -> Changes saved
        const qualityTab = wrapper.findAll('.settings-nav nav button').find(b => b.text().includes('Audio Quality'));
        await qualityTab!.trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="global-max-quality-select"]').setValue('lossless');
        await flushPromises();
        expect(saveStatusOf(wrapper)).toBe('Saving…');
        finishQualitySave!('lossless');
        await flushPromises();
        expect(saveStatusOf(wrapper)).toBe('Changes saved');

        // 3. Services tab preferred account -> Changes saved
        const servicesTab = wrapper.findAll('.settings-nav nav button').find(b => b.text().includes('Services & Priorities'));
        await servicesTab!.trigger('click');
        await flushPromises();
        await wrapper.get('[data-testid="preferred-account-qobuz"]').setValue('10');
        await flushPromises();
        expect(saveStatusOf(wrapper)).toBe('Changes saved');

        errorSpy.mockRestore();
        wrapper.unmount();
    });
});
import { reactive, ref } from 'vue'
import { settingsApi, deriveStagingRoot } from '@/api/settings'
import { trayApi, type TraySettings } from '@/api/tray'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { useTheme } from '@/composables/useTheme'
import { useDensity } from '@/composables/useDensity'
import { DESIGN_SYSTEM_DEFAULT_DENSITY } from '@/design/system'
import { reapplyTraySettings } from '@/composables/reloadSettings'

export function useGeneralSettings() {
    const isLoading = ref(false)
    const isSaving = ref(false)
    const downloadSettings = useDownloadSettings()

    const settings = reactive({
        start_on_boot: false,
        start_minimized: false,
        close_to_tray: true,
        download_dir: '',
        temp_dir: '',
    })

    /**
     * Push the persisted startup preferences into the backend tray state (IN-5):
     * the tray only learns these values through update_tray_settings, which is
     * also what registers the OS autostart entry.
     */
    async function syncTraySettings(closeToTray: boolean, silent = false): Promise<void> {
        try {
            const current: TraySettings = await trayApi.getTraySettings()
            await trayApi.updateTraySettings({
                ...current,
                closeToTray,
                startOnBoot: settings.start_on_boot,
                startMinimized: settings.start_minimized,
            }, { silent })
        } catch (err) {
            console.warn('[useGeneralSettings] Failed to sync tray settings:', err)
        }
    }

    async function loadSettings() {
        isLoading.value = true
        try {
            const keys = [
                'start_on_boot',
                'start_minimized',
                'close_to_tray',
                'download_dir',
                'dl_download_path',
                'temp_dir',
                'dl_temp_dir'
            ]
            const [rawValues, unifiedDto] = await Promise.all([
                settingsApi.getSettingsByKeys(keys).catch(() => ({} as Record<string, string>)),
                settingsApi.getUnifiedDownloadSettings().catch(() => null),
            ])
            const values = (rawValues || {}) as Record<string, string>

            if (values['start_on_boot']) settings.start_on_boot = values['start_on_boot'] === 'true'
            if (values['start_minimized']) settings.start_minimized = values['start_minimized'] === 'true'
            if (values['close_to_tray']) settings.close_to_tray = values['close_to_tray'] === 'true'

            // Keep the tray behavior in sync with the persisted preference (IN-5).
            void syncTraySettings(settings.close_to_tray, true)

            // Single Source of Truth for Download & Temporary Paths via unified contract
            let canonicalDownloadPath = unifiedDto?.library_root || ''
            let canonicalTempPath = unifiedDto?.staging_root || ''

            if (!canonicalDownloadPath) {
                try {
                    const dl = await settingsApi.getDownloadSettings()
                    if (dl) {
                        canonicalDownloadPath = dl.download_path || ''
                        canonicalTempPath = dl.temporary_root || ''
                    }
                } catch (err) {
                    console.warn('[useGeneralSettings] Failed to fetch download settings:', err)
                }
            }

            if (!canonicalDownloadPath) {
                try {
                    canonicalDownloadPath = await settingsApi.getDefaultDownloadPath()
                } catch {
                    // Fallback to stored settings if default path cannot be resolved
                }
            }

            const finalDownloadPath = canonicalDownloadPath || values['dl_download_path'] || values['download_dir'] || ''
            const finalTempPath = canonicalTempPath || deriveStagingRoot(finalDownloadPath) || values['dl_temp_dir'] || values['temp_dir'] || ''

            settings.download_dir = finalDownloadPath
            settings.temp_dir = finalTempPath

            // Synchronize global singleton
            downloadSettings.downloadDto.library_root = finalDownloadPath
            downloadSettings.downloadDto.staging_root = finalTempPath
        } catch (err) {
            console.error('Failed to load general settings:', err)
        } finally {
            isLoading.value = false
        }
    }

    async function saveSettings() {
        isSaving.value = true
        try {
            const batch: Record<string, string> = {
                'start_on_boot': settings.start_on_boot.toString(),
                'start_minimized': settings.start_minimized.toString(),
                'close_to_tray': settings.close_to_tray.toString(),
            }

            if (settings.download_dir) {
                batch['dl_download_path'] = settings.download_dir
                batch['download_dir'] = settings.download_dir

                // Keep folder_settings table synchronized as the canonical base_folder
                try {
                    const folder = await settingsApi.getFolderSettings()
                    if (folder) {
                        await settingsApi.updateFolderSettings({
                            ...folder,
                            base_folder: settings.download_dir
                        })
                    }
                } catch (e) {
                    console.warn('[useGeneralSettings] Failed to sync folder_settings base_folder:', e)
                }
            }

            const staging = settings.temp_dir || deriveStagingRoot(settings.download_dir)
            if (staging) {
                settings.temp_dir = staging
                batch['dl_temp_dir'] = staging
                batch['temp_dir'] = staging
            }

            await settingsApi.saveSettingsBatch(batch)

            // Apply the close-to-tray behavior to the tray immediately (IN-5).
            await syncTraySettings(settings.close_to_tray)

            // Re-read and propagate to all views
            await loadSettings()
            await downloadSettings.loadSettings()
        } catch (err) {
            console.error('Failed to save general settings:', err)
            throw err
        } finally {
            isSaving.value = false
        }
    }

    /** Invierte un interruptor de arranque, lo guarda y lo aplica a la bandeja. */
    async function toggleStartupPreference(
        key: 'start_on_boot' | 'start_minimized' | 'close_to_tray',
    ) {
        settings[key] = !settings[key]
        try {
            await settingsApi.saveSettingsBatch({ [key]: settings[key].toString() })
        } catch (err) {
            // La vista no enseña un valor que no se guardó.
            settings[key] = !settings[key]
            console.error(`Failed to save ${key}:`, err)
            return
        }
        await syncTraySettings(settings.close_to_tray)
    }

    /**
     * Restore every backend-owned settings table (advanced, sync, folders,
     * duplicates, audio processing and lyrics config) and then the general
     * keys and download paths.
     *
     * The confirmation in SettingsView promises *all* settings; without the
     * backend call only this composable's own keys were being restored and the
     * rest stayed exactly as the user had left them.
     */
    async function resetToDefaults() {
        await settingsApi.resetToDefaults('all')

        settings.start_on_boot = false
        settings.start_minimized = false
        settings.close_to_tray = true
        try {
            settings.download_dir = await settingsApi.getDefaultDownloadPath()
            settings.temp_dir = deriveStagingRoot(settings.download_dir)
        } catch {
            // Keep current path if default path lookup fails
        }
        await saveSettings()
        // S-10: tema y densidad viven en la KV; sin fila el backend no dice
        // nada, así que aquí se vuelve a fábrica.
        const theme = useTheme()
        theme.setTheme('syncify')
        theme.setDynamicCover(false)
        useDensity().setDensity(DESIGN_SYSTEM_DEFAULT_DENSITY)
        await reapplyTraySettings().catch(error => console.error('Failed to re-apply tray settings:', error))
    }

    return {
        settings,
        isLoading,
        isSaving,
        loadSettings,
        saveSettings,
        toggleStartupPreference,
        resetToDefaults
    }
}

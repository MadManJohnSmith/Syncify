/**
 * #759: cada ajuste aparece una sola vez y en su categoría. Estas secciones
 * vivían en la pestaña «Folder Structure»; ahora cuelgan de su pestaña propia
 * y la de carpetas ya no las muestra.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsDownloads from '../../views/settings/SettingsDownloads.vue'
import SettingsFolders from '../../views/settings/SettingsFolders.vue'
import SettingsQuality from '../../views/settings/SettingsQuality.vue'
import SettingsSync from '../../views/settings/SettingsSync.vue'
import SettingsMetadata from '../../views/settings/SettingsMetadata.vue'
import { mockInvoke, resetMocks } from '../setup'
import { invoke } from '@tauri-apps/api/core'

const folderSettings = {
  id: 1,
  base_folder: '/music',
  folder_template: '{AlbumArtist}/{Album}',
  file_template: '{TrackNumber:pad2} - {Title}',
  artist_separator: ', ',
  replace_spaces_with: null,
  max_path_length: 255,
  fallback_action: 'try_next',
}

const qualityPreferences = [
  { id: 1, service_name: 'qobuz', max_quality: 'inherit', preferred_format: 'flac', fallback_quality: 'lossless', fallback_format: 'flac' },
]

let kv: Record<string, string> = {}

beforeEach(() => {
  resetMocks()
  kv = { dl_concurrent_downloads: '3' }
  mockInvoke((command) => {
    if (command === 'get_folder_settings' || command === 'update_folder_settings') return folderSettings
    if (command === 'get_quality_preferences') return qualityPreferences
    if (command === 'get_kv_settings') return kv
    if (command === 'get_global_max_quality') return 'any'
    if (command === 'get_available_qualities_for_service') return ['inherit', 'hires']
    if (command === 'update_fallback_action') return folderSettings
    return null
  })
})

describe('Downloads & Output and Folder Structure tabs stay focused on their own controls (#759)', () => {
  it('keeps download pipeline controls in SettingsDownloads and folder templates in SettingsFolders', async () => {
    const downloadsWrapper = mount(SettingsDownloads)
    await flushPromises()

    expect(downloadsWrapper.find('[data-testid="quality-preset-select"]').exists()).toBe(false)
    expect(downloadsWrapper.find('[data-testid="fallback-action-select"]').exists()).toBe(false)
    expect(downloadsWrapper.find('button[title*="concurrent download thread"]').exists()).toBe(false)
    expect(downloadsWrapper.text()).not.toContain('Storage Directory')
    expect(downloadsWrapper.text()).not.toContain('Analyze BPM')
    expect(downloadsWrapper.text()).not.toContain('Allow Quality Downgrade')
    expect(downloadsWrapper.find('[data-testid="sidecar-settings"]').exists()).toBe(true)
    expect(downloadsWrapper.find('[data-testid="preset-template-select"]').exists()).toBe(false)
    downloadsWrapper.unmount()

    const foldersWrapper = mount(SettingsFolders)
    await flushPromises()

    expect(foldersWrapper.find('[data-testid="preset-template-select"]').exists()).toBe(true)
    expect(foldersWrapper.find('[data-testid="sidecar-settings"]').exists()).toBe(false)
    expect(foldersWrapper.find('[data-testid="quality-preset-select"]').exists()).toBe(false)
    foldersWrapper.unmount()
  })
})

describe('Audio Quality tab', () => {
  it('hosts the quality preset and the single fallback control', async () => {
    const wrapper = mount(SettingsQuality)
    await flushPromises()

    expect(wrapper.find('[data-testid="quality-preset-select"]').exists()).toBe(true)
    const fallback = wrapper.find('[data-testid="fallback-action-select"]')
    expect(fallback.exists()).toBe(true)
    // Un solo control para fallback_action: sin el interruptor redundante.
    expect(wrapper.findAll('[data-testid="fallback-action-select"]').length).toBe(1)
    expect(wrapper.text()).not.toContain('Allow Quality Downgrade')

    await fallback.setValue('skip')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('update_fallback_action', { fallbackAction: 'skip' })
    wrapper.unmount()
  })
})

describe('Sync & Scheduling tab', () => {
  it('hosts the download concurrency (1 to 10 threads)', async () => {
    const wrapper = mount(SettingsSync)
    await flushPromises()

    const threadButtons = wrapper.findAll('button[title*="concurrent download thread"]')
    expect(threadButtons.length).toBe(10) // un solo rango: 1-10 (D-25)
    await threadButtons[threadButtons.length - 1].trigger('click')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('set_max_concurrent_downloads', { max: 10 })
    expect(invoke).toHaveBeenCalledWith('save_setting', { key: 'dl_concurrent_downloads', value: '10' })
    wrapper.unmount()
  })
})

describe('Metadata & Tags tab', () => {
  it('hosts the analyze-BPM-on-download switch and persists it', async () => {
    const wrapper = mount(SettingsMetadata)
    await flushPromises()

    const toggle = wrapper.find('[data-testid="analyze-bpm-on-download"]')
    expect(toggle.exists()).toBe(true)
    expect(toggle.attributes('aria-checked')).toBe('false')
    await toggle.trigger('click')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('save_setting', { key: 'dl_analyze_bpm_on_download', value: 'true' })
    expect(toggle.attributes('aria-checked')).toBe('true')
    wrapper.unmount()
  })
})

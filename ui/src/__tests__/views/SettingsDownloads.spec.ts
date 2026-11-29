/**
 * Unit tests for SettingsDownloads.vue
 * Tests library location, quality selection, fallback policies, concurrency controls, and persistence
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsDownloads from '../../views/settings/SettingsDownloads.vue'
import { mockInvoke, resetMocks } from '../setup'
import { invoke } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'

const mockFolderSettings = {
  id: 1,
  base_folder: '/Users/tardis/Music/Syncify',
  folder_template: '{AlbumArtist}/{Album}',
  file_template: '{TrackNumber:pad2} - {Title}',
  artist_separator: ', ',
  replace_spaces_with: null,
  max_path_length: 255,
  fallback_action: 'try_next',
}

const mockQualityPreferences = [
  {
    id: 1,
    service_name: 'qobuz',
    max_quality: 'hires',
    preferred_format: 'flac',
    fallback_quality: 'high',
    fallback_format: 'mp3',
  },
  {
    id: 2,
    service_name: 'tidal',
    max_quality: 'lossless',
    preferred_format: 'flac',
    fallback_quality: 'high',
    fallback_format: 'mp3',
  },
  {
    id: 3,
    service_name: 'spotify',
    max_quality: 'high',
    preferred_format: 'mp3',
    fallback_quality: 'normal',
    fallback_format: 'ogg',
  }
]

const mockKvSettings = {
  dl_concurrent_downloads: '3',
  dl_retry_failed: '3',
  dl_download_path: '/Users/tardis/Music/Syncify',
  dl_create_artist_folder: 'true',
  dl_create_album_folder: 'true',
}

describe('SettingsDownloads.vue', () => {
  beforeEach(() => {
    resetMocks()
    mockInvoke((command) => {
      if (command === 'get_folder_settings') return mockFolderSettings
      if (command === 'update_folder_settings') return mockFolderSettings
      if (command === 'get_quality_preferences') return mockQualityPreferences
      if (command === 'update_quality_preference') return mockQualityPreferences[0]
      if (command === 'get_kv_settings') return mockKvSettings
      if (command === 'save_settings_batch') return null
      if (command === 'save_setting') return null
      if (command === 'set_max_concurrent_downloads') return null
      if (command === 'get_default_download_path') return '/Users/tardis/Music/Syncify'
      if (command === 'get_audio_processing_settings') return null
      return null
    })
  })

  it('renders all download controls and sections without disabled state', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    // Section 1: Library location
    expect(wrapper.text()).toContain('Library & Download Location')
    const pathInput = wrapper.find('input[type="text"]')
    expect(pathInput.exists()).toBe(true)
    expect(pathInput.attributes('disabled')).toBeUndefined()
    expect((pathInput.element as HTMLInputElement).value).toBe('/Users/tardis/Music/Syncify')

    const browseBtn = wrapper.findAll('button').find(b => b.text().includes('Browse'))
    expect(browseBtn).toBeDefined()
    expect(browseBtn?.attributes('disabled')).toBeUndefined()

    // Section 2: Quality preferences
    expect(wrapper.text()).toContain('Audio Quality Preferences')
    const selects = wrapper.findAll('select')
    expect(selects.length).toBeGreaterThanOrEqual(3)

    // Section 3: Fallback policy
    expect(wrapper.text()).toContain('Service & Quality Fallback Policy')
    expect(wrapper.text()).toContain('Allow Quality Downgrade')

    // Section 4: Concurrency
    expect(wrapper.text()).toContain('Download Concurrency')
    const threadButtons = wrapper.findAll('button[title*="concurrent download thread"]')
    expect(threadButtons.length).toBe(8) // S203: 1,2,3,4,5,6,8,10

    // FS-02 & AQ-01: Global download ceiling is in SettingsQuality.vue, not here
    expect(wrapper.find('select[data-testid="global-max-quality-select"]').exists()).toBe(false)
  })

  it('allows editing library path and browsing via native dialog', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    const browseBtn = wrapper.findAll('button').find(b => b.text().includes('Browse'))
    expect(browseBtn).toBeDefined()

    await browseBtn!.trigger('click')
    await flushPromises()

    expect(open).toHaveBeenCalledWith(expect.objectContaining({
      directory: true,
      multiple: false,
    }))
  })

  it('updates fallback action and toggles downgrade allowance', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    // Find downgrade switch
    const switchBtn = wrapper.find('button[role="switch"]')
    expect(switchBtn.exists()).toBe(true)

    // Initially true ('try_next')
    expect(switchBtn.attributes('aria-checked')).toBe('true')

    // Toggle switch to false ('skip')
    await switchBtn.trigger('click')
    await flushPromises()

    expect(switchBtn.attributes('aria-checked')).toBe('false')
  })

  it('offers only the fallback actions the worker applies', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    const select = wrapper.find('[data-testid="fallback-action-select"]')
    expect(select.exists()).toBe(true)
    expect(select.findAll('option').map(option => option.attributes('value'))).toEqual([
      'try_next',
      'skip',
    ])
    // `prompt` was never implemented by the worker: the UI must not promise it.
    expect(wrapper.text()).not.toContain('Prompt user')
  })

  it('folds a legacy prompt fallback into try_next', async () => {
    mockInvoke((command) => {
      if (command === 'get_folder_settings') return { ...mockFolderSettings, fallback_action: 'prompt' }
      if (command === 'update_folder_settings') return mockFolderSettings
      if (command === 'get_quality_preferences') return mockQualityPreferences
      if (command === 'get_kv_settings') return mockKvSettings
      if (command === 'get_audio_processing_settings') return null
      return null
    })

    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    const select = wrapper.find('[data-testid="fallback-action-select"]')
    expect((select.element as HTMLSelectElement).value).toBe('try_next')
  })

  it('does not offer a preferred format or a quality tier the worker folds away', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    // `preferred_format` has no reader in the worker; `normal` is folded to
    // high by service_max_quality_rank, so it is not a separate tier.
    expect(wrapper.text()).not.toContain('Preferred Format')
    const quality = wrapper.find('[data-testid="quality-preset-select"]')
    expect(quality.findAll('option').map(option => option.attributes('value'))).toEqual([
      'inherit',
      'hires',
      'lossless',
      'high',
    ])
  })

  it('allows changing download concurrency between 1 and 10 threads', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    const threadButtons = wrapper.findAll('button[title*="concurrent download thread"]')
    expect(threadButtons.length).toBe(8) // S203: 1,2,3,4,5,6,8,10

    // Click 10 threads (last button)
    await threadButtons[threadButtons.length - 1].trigger('click')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('set_max_concurrent_downloads', { max: 10 })
    expect(invoke).toHaveBeenCalledWith('save_setting', { key: 'dl_concurrent_downloads', value: '10' })
  })

  it('FS-02 & AQ-01: global ceiling select is not present in folder settings', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    expect(wrapper.find('select[data-testid="global-max-quality-select"]').exists()).toBe(false)
  })

  it('#261: the retired dl_retry_count/dl_retry_delay settings are not rendered', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    // Retired in #261: the worker ignores these keys (fixed backoff from #260),
    // so no retry count/delay control may come back in this view.
    expect(wrapper.html()).not.toMatch(/retry[-_ ]?(count|delay)/i)
    expect(wrapper.findAll('input[id*="retry"], select[id*="retry"], [data-testid*="retry"]').length).toBe(0)
  })

  it('does not write service presets merely by editing the target selects', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()
    vi.mocked(invoke).mockClear()

    await wrapper.findAll('select')[0].setValue('lossless')
    await wrapper.findAll('select')[1].setValue('mp3')
    await flushPromises()

    expect(invoke).not.toHaveBeenCalledWith('update_quality_preference', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('set_global_max_quality', expect.anything())
  })

  it('keeps folder templates in shared state for global Save Changes, without a duplicate save button', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()
    expect(wrapper.findAll('button').some(b => b.text().includes('Save Settings'))).toBe(false)
    expect(wrapper.text()).toContain('global Save Changes')
  })

  it('loads and persists boolean sidecar flags independently, including false after remount', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()
    const toggle = wrapper.find('[data-testid="sidecar-dl_generate_cover_art"]')
    expect((toggle.element as HTMLInputElement).checked).toBe(true)
    await toggle.setValue(false)
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('save_setting', { key: 'dl_generate_cover_art', value: 'false' })
    wrapper.unmount()
    mockInvoke((command) => {
      if (command === 'get_kv_settings') return { ...mockKvSettings, dl_generate_cover_art: 'false' }
      if (command === 'get_folder_settings' || command === 'update_folder_settings') return mockFolderSettings
      if (command === 'get_quality_preferences') return mockQualityPreferences
      return null
    })
    const restarted = mount(SettingsDownloads)
    await flushPromises()
    expect((restarted.find('[data-testid="sidecar-dl_generate_cover_art"]').element as HTMLInputElement).checked).toBe(false)
    const preset = restarted.findAll('button').find(button => button.text().includes('Symfonium sidecar preset'))
    expect(preset).toBeDefined()
    await preset!.trigger('click')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('save_settings_batch', { settings: expect.objectContaining({ dl_generate_cover_art: 'true', dl_generate_animated_cover: 'true', dl_generate_lyrics_lrc: 'true' }) })
    expect((restarted.find('[data-testid="sidecar-dl_generate_cover_art"]').element as HTMLInputElement).checked).toBe(true)
  })

  it('restores persisted settings upon remounting view', async () => {
    mockInvoke((command) => {
      if (command === 'get_folder_settings') return {
        ...mockFolderSettings,
        base_folder: '/Volumes/Audio/Lossless',
        fallback_action: 'skip',
      }
      if (command === 'get_kv_settings') return {
        ...mockKvSettings,
        dl_download_path: '/Volumes/Audio/Lossless',
        dl_concurrent_downloads: '5',
      }
      if (command === 'get_quality_preferences') return mockQualityPreferences
      return null
    })

    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    const pathInput = wrapper.find('input[type="text"]')
    expect((pathInput.element as HTMLInputElement).value).toBe('/Volumes/Audio/Lossless')
    expect(wrapper.text()).toContain('5 parallel threads')
  })

  it('offers only presets whose variables the renderer substitutes', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    const presetSelect = wrapper.find('[data-testid="preset-template-select"]')
    const presets = presetSelect.findAll('option').map(option => option.element.value).filter(value => value !== 'Custom')
    expect(presets).toContain('Archival')

    for (const preset of presets) {
      await presetSelect.setValue(preset)
      await flushPromises()
      expect(wrapper.find('[data-testid="unknown-template-variables"]').exists(), preset).toBe(false)
      const folder = (wrapper.find('[data-testid="folder-template-input"]').element as HTMLInputElement).value
      const file = (wrapper.find('[data-testid="file-template-input"]').element as HTMLInputElement).value
      expect(`${folder}/${file}`, preset).not.toMatch(/\{(Bitrate|Codec|Conductor|Orchestra|Opus)\}/)
    }
    wrapper.unmount()
  })

  it('substitutes extended template variables and flags unsupported ones', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    await wrapper.find('[data-testid="folder-template-input"]').setValue('{Quality}/{AlbumArtist}/{Album}')
    await wrapper.find('[data-testid="file-template-input"]').setValue('{TrackNumber:pad2} - {Title} [{ISRC}]')
    await flushPromises()

    expect(wrapper.text()).toContain('24-96/Queen/A Night at the Opera')
    expect(wrapper.text()).toContain('01 - Bohemian Rhapsody [GBUM71029604]')

    await wrapper.find('[data-testid="folder-template-input"]').setValue('{AccountEmail}/{Album}')
    await flushPromises()

    expect(wrapper.text()).toContain('Unknown variables are removed from the generated path:')
    expect(wrapper.text()).toContain('{AccountEmail}')
    expect(wrapper.text()).not.toContain('{AccountEmail}/A Night at the Opera')
    wrapper.unmount()
  })
})

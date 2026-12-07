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

  it('keeps the animated FLAC embed opt-in, gated by the animated sidecar', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    const embed = wrapper.find('[data-testid="sidecar-dl_embed_animated_cover"]')
    expect((embed.element as HTMLInputElement).checked).toBe(false)
    expect((embed.element as HTMLInputElement).disabled).toBe(false)

    await embed.setValue(true)
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('save_setting', { key: 'dl_embed_animated_cover', value: 'true' })

    const animated = wrapper.find('[data-testid="sidecar-dl_generate_animated_cover"]')
    await animated.setValue(false)
    await flushPromises()
    expect((embed.element as HTMLInputElement).disabled).toBe(true)
    wrapper.unmount()
  })

  it('does not let the Symfonium preset enable the animated FLAC embed', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()
    vi.mocked(invoke).mockClear()
    const preset = wrapper.findAll('button').find(button => button.text().includes('Symfonium sidecar preset'))
    await preset!.trigger('click')
    await flushPromises()

    expect(invoke).not.toHaveBeenCalledWith('save_setting', { key: 'dl_embed_animated_cover', value: 'true' })
    expect(invoke).toHaveBeenCalledWith('save_settings_batch', {
      settings: expect.not.objectContaining({ dl_embed_animated_cover: expect.anything() }),
    })
    const embed = wrapper.find('[data-testid="sidecar-dl_embed_animated_cover"]')
    expect((embed.element as HTMLInputElement).checked).toBe(false)
    wrapper.unmount()
  })
})

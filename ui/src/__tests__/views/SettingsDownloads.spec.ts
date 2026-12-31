/**
 * Unit tests for SettingsDownloads.vue
 * Tests folder templates, sidecar switches and their persistence
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsDownloads from '../../views/settings/SettingsDownloads.vue'
import SettingsFolders from '../../views/settings/SettingsFolders.vue'
import { mockInvoke, resetMocks } from '../setup'
import { invoke } from '@tauri-apps/api/core'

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
    const wrapper = mount(SettingsFolders)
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
    const wrapper = mount(SettingsFolders)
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

  it('offers opt-in switches to skip the .lrc and cover file when already embedded (#760)', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    for (const key of ['dl_skip_lrc_when_embedded', 'dl_skip_cover_when_embedded']) {
      const box = wrapper.find(`[data-testid="sidecar-${key}"]`)
      expect(box.exists(), key).toBe(true)
      expect((box.element as HTMLInputElement).checked, `${key} off by default`).toBe(false)
      await box.setValue(true)
      await flushPromises()
      expect(invoke).toHaveBeenCalledWith('save_setting', { key, value: 'true' })
    }

    // El preset Symfonium (todo a true) no las toca: son independientes.
    vi.mocked(invoke).mockClear()
    const preset = wrapper.findAll('button').find(button => button.text().includes('Symfonium sidecar preset'))
    await preset!.trigger('click')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('save_settings_batch', {
      settings: expect.not.objectContaining({ dl_skip_lrc_when_embedded: expect.anything() }),
    })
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

  it('autosaves a template on blur and never saves an invalid one (#782)', async () => {
    const wrapper = mount(SettingsFolders)
    await flushPromises()
    const writes = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'update_folder_settings')
    // Cargar la pestaña no escribe nada.
    expect(writes()).toHaveLength(0)

    const folder = wrapper.find('[data-testid="folder-template-input"]')
    await folder.setValue('{AlbumArtist}/{Album')
    await folder.trigger('blur')
    await flushPromises()
    expect(wrapper.find('[data-testid="template-error"]').text()).toContain('unclosed')
    expect(writes()).toHaveLength(0)

    await folder.setValue('{Genre}/{Album}')
    await folder.trigger('blur')
    await flushPromises()
    expect(wrapper.find('[data-testid="template-error"]').exists()).toBe(false)
    expect(writes()).toHaveLength(1)
    expect(writes()[0][1]).toEqual({ settings: expect.objectContaining({ folder_template: '{Genre}/{Album}' }) })
    wrapper.unmount()
  })

  it('saves a typed template after a pause without leaving the field (#782)', async () => {
    const wrapper = mount(SettingsFolders)
    await flushPromises()
    vi.mocked(invoke).mockClear()
    vi.useFakeTimers()
    try {
      await wrapper.find('[data-testid="file-template-input"]').setValue('{Title}')
      expect(invoke).not.toHaveBeenCalledWith('update_folder_settings', expect.anything())
      await vi.advanceTimersByTimeAsync(700)
      expect(invoke).toHaveBeenCalledWith('update_folder_settings', {
        settings: expect.objectContaining({ file_template: '{Title}' }),
      })
    } finally {
      vi.useRealTimers()
      wrapper.unmount()
    }
  })

  it('persists animated/static cover coexistence mode and explains when folder covers are disabled (ADR-0032)', async () => {
    const wrapper = mount(SettingsDownloads)
    await flushPromises()

    const fieldset = wrapper.find('[data-testid="animated-cover-coexistence"]')
    expect(fieldset.exists()).toBe(true)
    expect((fieldset.element as HTMLFieldSetElement).disabled).toBe(true)

    const defaultRadio = wrapper.find('[data-testid="coexistence-animated_in_static_out"]')
    const bothRadio = wrapper.find('[data-testid="coexistence-both_embedded"]')
    expect((defaultRadio.element as HTMLInputElement).checked).toBe(true)
    expect((bothRadio.element as HTMLInputElement).checked).toBe(false)
    expect(wrapper.find('[data-testid="animated-cover-static-folder-disabled-note"]').exists()).toBe(false)

    // Enable animated cover embedding -> coexistence fieldset becomes active.
    await wrapper.find('[data-testid="sidecar-dl_embed_animated_cover"]').setValue(true)
    await flushPromises()
    expect((fieldset.element as HTMLFieldSetElement).disabled).toBe(false)

    // Disabling folder cover art in animated_in_static_out shows the explicit explanation.
    await wrapper.find('[data-testid="sidecar-dl_generate_cover_art"]').setValue(false)
    await flushPromises()
    expect(wrapper.find('[data-testid="animated-cover-static-folder-disabled-note"]').exists()).toBe(true)

    // Switching to both_embedded persists the KV setting and hides the folder-disabled notice.
    await bothRadio.setValue(true)
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('save_setting', {
      key: 'dl_animated_cover_coexistence',
      value: 'both_embedded',
    })
    expect(wrapper.find('[data-testid="animated-cover-static-folder-disabled-note"]').exists()).toBe(false)
    wrapper.unmount()
  })
})

/**
 * Unit tests for SettingsDownloads.vue
 * Tests library location, quality selection, fallback policies, concurrency controls, and persistence
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsDownloads from '../../views/settings/SettingsDownloads.vue'
import { mockInvoke, resetMocks } from '../setup'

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

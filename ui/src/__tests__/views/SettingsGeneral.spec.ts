import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsGeneral from '../../views/settings/SettingsGeneral.vue'
import { useToast } from '@/composables/useToast'
import { mockInvoke, resetMocks } from '../setup'
import { open } from '@tauri-apps/plugin-dialog'

describe('SettingsGeneral.vue & PathSelector Integration', () => {
  beforeEach(() => {
    resetMocks()
    mockInvoke((command, args) => {
      if (command === 'get_kv_settings') {
        return {
          start_on_boot: 'true',
          start_minimized: 'false',
          close_to_tray: 'true',
          auto_updates: 'true',
          anonymous_stats: 'false',
          download_dir: 'D:\\Media\\SyncifyMusic',
          dl_download_path: 'D:\\Media\\SyncifyMusic',
          temp_dir: 'D:\\Media\\SyncifyTemp',
          dl_temp_dir: 'D:\\Media\\SyncifyTemp',
        }
      }
      if (command === 'get_download_settings') {
        return {
          download_path: 'D:\\Media\\SyncifyMusic',
          temporary_root: 'D:\\Media\\SyncifyTemp',
          folder_template: '{AlbumArtist}/{Album}',
          file_template: '{TrackNumber:pad2} - {Title}',
          artist_separator: ', ',
          replace_spaces_with: null,
          max_path_length: 255,
          fallback_action: 'try_next',
          max_concurrent_downloads: 3,
          retry_failed: true,
          organize_by_artist: true,
          organize_by_album: true,
          generate_lyrics_lrc: true,
          generate_cover_art: true,
          generate_animated_cover: true,
          generate_booklet: true,
          generate_artist_sidecars: true,
        }
      }
      if (command === 'get_folder_settings') {
        return {
          id: 1,
          base_folder: 'D:\\Media\\SyncifyMusic',
          folder_template: '{AlbumArtist}/{Album}',
          file_template: '{TrackNumber:pad2} - {Title}',
          artist_separator: ', ',
          replace_spaces_with: null,
          max_path_length: 255,
          fallback_action: 'try_next',
        }
      }
      if (command === 'validate_directory_path') {
        const path = (args as { path: string })?.path || ''
        if (path.includes('unmounted')) {
          return {
            valid: false,
            exists: false,
            is_dir: false,
            is_writable: false,
            available_bytes: 0,
            drive_mounted: false,
            canonical_path: path,
            error_message: 'Drive not mounted',
          }
        }
        if (path.includes('read_only')) {
          return {
            valid: false,
            exists: true,
            is_dir: true,
            is_writable: false,
            available_bytes: 50000000,
            drive_mounted: true,
            canonical_path: path,
            error_message: 'Directory is not writable',
          }
        }
        return {
          valid: true,
          exists: true,
          is_dir: true,
          is_writable: true,
          available_bytes: 10000000000,
          drive_mounted: true,
          canonical_path: path,
          error_message: null,
        }
      }
      if (command === 'get_default_download_path') return 'C:\\Users\\User\\Music\\Syncify'
      if (command === 'get_default_temp_path') return 'C:\\Users\\User\\AppData\\Local\\Temp\\Syncify'
      if (command === 'save_settings_batch') return null
      if (command === 'update_folder_settings') return null
      return null
    })
  })

  it('#197: the retired db_location viewer is not rendered and is never saved', async () => {
    const wrapper = mount(SettingsGeneral)
    await flushPromises()

    // Retired in #197 (SB02): the engine manages the DB location itself and
    // the db_location KV had no reader (AJ-01 in the matrix).
    expect(wrapper.text()).not.toContain('Library database location')

    const { invoke } = await import('@tauri-apps/api/core')
    vi.mocked(invoke).mockClear()
    const { useGeneralSettings } = await import('@/composables/useGeneralSettings')
    const general = useGeneralSettings()
    await general.loadSettings()
    await general.saveSettings()

    const batch = vi.mocked(invoke).mock.calls.find(([cmd]) => cmd === 'save_settings_batch')
    expect(batch).toBeDefined()
    const settings = (batch?.[1] as { settings?: Record<string, string> })?.settings ?? {}
    expect(settings.db_location).toBeUndefined()
  })

  it('shows a persistent retryable error toast when resetting download directory fails', async () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const { clearAllHistory, toasts, dismiss } = useToast()
    clearAllHistory()
    toasts.value.forEach(t => dismiss(t.id))

    let resetCalls = 0
    let savedDownloadDir: string | undefined
    mockInvoke((command, args) => {
      if (command === 'get_default_download_path') {
        resetCalls++
        if (resetCalls === 1) throw new Error('Default path unavailable')
        return 'C:\\Users\\User\\Music\\Syncify'
      }
      if (command === 'validate_directory_path') {
        return {
          valid: true,
          exists: true,
          is_dir: true,
          is_writable: true,
          available_bytes: 10000000000,
          drive_mounted: true,
          canonical_path: 'C:\\Users\\User\\Music\\Syncify',
          error_message: null,
        }
      }
      if (command === 'get_kv_settings') return {}
      if (command === 'save_settings_batch') {
        savedDownloadDir = (args as { settings?: Record<string, string> })?.settings?.download_dir
        return null
      }
      if (command === 'update_folder_settings') return null
      return null
    })

    const wrapper = mount(SettingsGeneral)
    await flushPromises()
    resetCalls = 0

    const resetBtn = wrapper.findAll('button').find(b => b.attributes('title')?.toLowerCase().includes('reset') || b.text().toLowerCase().includes('reset'))
    expect(resetBtn).toBeDefined()
    await resetBtn!.trigger('click')
    await flushPromises()

    expect(resetCalls).toBe(1)
    expect(toasts.value).toHaveLength(1)
    expect(toasts.value[0].type).toBe('error')
    expect(toasts.value[0].autoDismiss).toBe(false)
    expect(toasts.value[0].description).toBe('Default path unavailable')
    expect(toasts.value[0].actions?.[0]?.kind).toBe('retry')

    await toasts.value[0].actions?.[0]?.handler()
    await flushPromises()
    expect(resetCalls).toBeGreaterThanOrEqual(2)
    expect(savedDownloadDir).toBe('C:\\Users\\User\\Music\\Syncify')

    errorSpy.mockRestore()
    wrapper.unmount()
  })

  it('does not render the destructive Reset Database action in General', async () => {
    const wrapper = mount(SettingsGeneral)
    await flushPromises()

    expect(wrapper.find('[data-testid="reset-database"]').exists()).toBe(false)
    wrapper.unmount()
  })
})

/**
 * Output Device selector in Settings -> Audio Processing.
 *
 * Verifies:
 * - Renders System Default, detected OS output devices, Refresh button, and active output status.
 * - Selecting an external DAC calls `player_set_output_device` via the API wrapper and updates status.
 * - Clicking Refresh calls `player_list_output_devices` and refreshes newly connected devices.
 * - Disconnected saved device surfaces the fallback notice cleanly.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsProcessing from '../../views/settings/SettingsProcessing.vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { mockInvoke, resetMocks } from '../setup'
import { invoke } from '@tauri-apps/api/core'
import type { AudioOutputDevicesState } from '@/api/types'

const audioProcessing = {
  id: 1,
  replay_gain_mode: 'off',
  target_loudness_lufs: -14,
  transcode_enabled: false,
  transcode_format: 'mp3',
  transcode_bitrate: 320,
  keep_original_after_transcode: true,
  embed_lyrics: true,
  embed_artwork: true,
  artwork_max_size: 1200,
}

const effective = {
  downloadPath: '/music',
  stagingPath: '/music/.staging',
  pathStatus: 'valid',
  freeSpaceBytes: null,
  maxQuality: 'hires',
  preferredFormat: 'flac',
  fallbackAction: 'try_next',
  allowDowngrade: true,
  strictQuality: false,
  preferredDownloadService: null,
  servicePriorityOrder: [],
  serviceQualities: [],
  maxConcurrentDownloads: 3,
  rateLimitDelayMs: 0,
  maxRetries: 3,
  retryDelaySeconds: 5,
  generateLyricsLrc: true,
  generateCoverArt: true,
  generateAnimatedCover: false,
  generateBooklet: false,
  generateArtistSidecars: false,
  autoSyncEnabled: false,
  syncIntervalValue: 24,
  syncIntervalUnit: 'hours',
  syncOnStartup: false,
  backgroundDownload: false,
  pauseOnMetered: false,
  pauseOnLowBattery: false,
  folderTemplate: '{AlbumArtist}/{Album}',
  fileTemplate: '{TrackNumber:pad2} - {Title}',
  artistSeparator: ', ',
  replaceSpacesWith: null,
  maxPathLength: 255,
}

function installMocks(
  initialState: AudioOutputDevicesState,
  onSet?: (deviceId: string | null) => AudioOutputDevicesState,
  onRefresh?: () => AudioOutputDevicesState,
) {
  let current = initialState
  resetMocks()
  mockInvoke((command, args) => {
    if (command === 'get_effective_download_preferences') return effective
    if (command === 'get_audio_processing_settings') return audioProcessing
    if (command === 'get_crossfade_settings') return { seconds: 0 }
    if (command === 'get_playback_gain_settings') return { mode: 'off', target_lufs: -18 }
    if (command === 'get_player_eq_settings') return { bands: [] }
    if (command === 'player_list_output_devices') {
      if (onRefresh) {
        current = onRefresh()
      }
      return current
    }
    if (command === 'player_set_output_device') {
      const deviceId = (args as { deviceId: string | null }).deviceId
      current = onSet ? onSet(deviceId) : current
      return current
    }
    return null
  })
}

async function mountProcessing(
  initialState: AudioOutputDevicesState,
  onSet?: (deviceId: string | null) => AudioOutputDevicesState,
  onRefresh?: () => AudioOutputDevicesState,
) {
  installMocks(initialState, onSet, onRefresh)
  await useDownloadSettings().loadSettings()
  const wrapper = mount(SettingsProcessing)
  await flushPromises()
  return wrapper
}

describe('SettingsProcessing output device selector', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('lists System Default and detected devices and switches to an external USB DAC', async () => {
    const initial: AudioOutputDevicesState = {
      devices: [
        { id: 'alsa:default', name: 'Built-in Speakers', is_default: true },
        { id: 'alsa:usb-dac', name: 'Schiit Modi USB DAC', is_default: false },
      ],
      selected_device_id: null,
      active_device_id: 'alsa:default',
      active_device_name: 'Built-in Speakers',
      using_default: true,
      fallback_reason: null,
    }

    const wrapper = await mountProcessing(initial, (deviceId) => ({
      devices: initial.devices,
      selected_device_id: deviceId,
      active_device_id: deviceId ?? 'alsa:default',
      active_device_name: deviceId === 'alsa:usb-dac' ? 'Schiit Modi USB DAC' : 'Built-in Speakers',
      using_default: deviceId === null,
      fallback_reason: null,
    }))

    const select = wrapper.get('[data-testid="output-device-select"]')
    const options = select.findAll('option').map((o) => o.attributes('value'))
    expect(options).toEqual(['', 'alsa:default', 'alsa:usb-dac'])
    expect(wrapper.get('[data-testid="output-device-status"]').text()).toBe(
      'Built-in Speakers (System Default)',
    )
    expect(wrapper.find('[data-testid="output-device-fallback"]').exists()).toBe(false)

    await select.setValue('alsa:usb-dac')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('player_set_output_device', {
      deviceId: 'alsa:usb-dac',
    })
    expect(wrapper.get('[data-testid="output-device-status"]').text()).toBe(
      'Schiit Modi USB DAC',
    )
  })

  it('shows a fallback notice when the saved DAC is disconnected and refreshes on demand', async () => {
    let calls = 0
    const disconnectedState: AudioOutputDevicesState = {
      devices: [{ id: 'alsa:default', name: 'Built-in Speakers', is_default: true }],
      selected_device_id: 'alsa:usb-dac',
      active_device_id: 'alsa:default',
      active_device_name: 'Built-in Speakers',
      using_default: true,
      fallback_reason: 'Saved output device is unavailable; fell back to system default.',
    }
    const reconnectedState: AudioOutputDevicesState = {
      devices: [
        { id: 'alsa:default', name: 'Built-in Speakers', is_default: true },
        { id: 'alsa:usb-dac', name: 'Schiit Modi USB DAC', is_default: false },
      ],
      selected_device_id: 'alsa:usb-dac',
      active_device_id: 'alsa:usb-dac',
      active_device_name: 'Schiit Modi USB DAC',
      using_default: false,
      fallback_reason: null,
    }

    const wrapper = await mountProcessing(disconnectedState, undefined, () => {
      calls += 1
      return calls === 1 ? disconnectedState : reconnectedState
    })

    expect(wrapper.get('[data-testid="output-device-fallback"]').text()).toBe(
      'Saved output device is unavailable; fell back to system default.',
    )

    await wrapper.get('[data-testid="output-device-refresh"]').trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="output-device-fallback"]').exists()).toBe(false)
    expect(wrapper.get('[data-testid="output-device-status"]').text()).toBe(
      'Schiit Modi USB DAC',
    )
  })
})

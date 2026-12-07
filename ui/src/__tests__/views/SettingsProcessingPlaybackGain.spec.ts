/**
 * P07b (#415) y P08 (#139): the playback gain control in Settings → Processing.
 *
 * The engine (#408) knows off/track/album and the AGC engine (#139) adds the
 * alternative `agc` mode. The view must show the persisted state, expose a
 * bounded -35..-6 LUFS target, let the user choose exactly one mode, persist
 * through the API wrapper — never through a direct `invoke` from the view — and
 * never send a mode or target outside the legal range.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsProcessing from '../../views/settings/SettingsProcessing.vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { mockInvoke, resetMocks } from '../setup'
import { invoke } from '@tauri-apps/api/core'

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

function installMocks(mode: string, target: number) {
  resetMocks()
  mockInvoke((command, args) => {
    if (command === 'get_effective_download_preferences') return effective
    if (command === 'get_audio_processing_settings') return audioProcessing
    if (command === 'get_crossfade_settings') return { seconds: 0 }
    if (command === 'get_playback_gain_settings') return { mode, target_lufs: target }
    if (command === 'set_playback_gain_settings') {
      return (args as { settings: unknown }).settings
    }
    return null
  })
}

async function mountProcessing(mode: string, target: number) {
  installMocks(mode, target)
  await useDownloadSettings().loadSettings()
  const wrapper = mount(SettingsProcessing)
  await flushPromises()
  return wrapper
}

describe('SettingsProcessing playback gain (#415)', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('never persists a target outside -35..-6 LUFS', async () => {
    const wrapper = await mountProcessing('track', -18)

    const slider = wrapper.get('[data-testid="playback-gain-target-slider"]')
    // Force an out-of-range value past the DOM's own range clamp: the view
    // must still hand the backend a value inside the range.
    ;(slider.element as HTMLInputElement).value = '30'
    await slider.trigger('input')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('set_playback_gain_settings', {
      settings: { mode: 'track', target_lufs: -6 },
    })
    expect(wrapper.get('[data-testid="playback-gain-target"]').text()).toBe('-6 LUFS')
  })

})

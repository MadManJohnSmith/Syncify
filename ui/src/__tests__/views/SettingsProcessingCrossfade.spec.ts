/**
 * P06b (#414): the crossfade control in Settings → Processing.
 *
 * The view must show the persisted state (off/gapless or N seconds), expose
 * the legal 0–12 s range, and persist through the API wrapper — never through
 * a direct `invoke` from the view.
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

function installMocks(initialSeconds: number) {
  resetMocks()
  mockInvoke((command, args) => {
    if (command === 'get_effective_download_preferences') return effective
    if (command === 'get_audio_processing_settings') return audioProcessing
    if (command === 'get_crossfade_settings') return { seconds: initialSeconds }
    if (command === 'set_crossfade_settings') {
      return { seconds: (args as { seconds: number }).seconds }
    }
    return null
  })
}

async function mountProcessing(initialSeconds: number) {
  installMocks(initialSeconds)
  await useDownloadSettings().loadSettings()
  const wrapper = mount(SettingsProcessing)
  await flushPromises()
  return wrapper
}

describe('SettingsProcessing crossfade (#414)', () => {
  beforeEach(() => {
    resetMocks()
  })

  it('shows the off/gapless state and persists the toggle without clamping surprises', async () => {
    const wrapper = await mountProcessing(0)

    expect(wrapper.get('[data-testid="crossfade-state"]').text()).toBe('Off · gapless')
    const toggle = wrapper.get('[data-testid="crossfade-toggle"]')
    expect(toggle.attributes('aria-checked')).toBe('false')
    // Off hides the duration slider: there is nothing to tune.
    expect(wrapper.find('input[aria-label="Crossfade duration"]').exists()).toBe(false)

    await toggle.trigger('click')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('set_crossfade_settings', { seconds: 6 })
    expect(wrapper.get('[data-testid="crossfade-state"]').text()).toBe('6.0 s')
    expect(wrapper.get('[data-testid="crossfade-toggle"]').attributes('aria-checked')).toBe('true')
  })

  it('renders the persisted duration and bounds the slider to 0–12 s', async () => {
    const wrapper = await mountProcessing(7.5)

    expect(wrapper.get('[data-testid="crossfade-state"]').text()).toBe('7.5 s')
    expect(wrapper.get('[data-testid="crossfade-toggle"]').attributes('aria-checked')).toBe('true')

    const slider = wrapper.get('input[aria-label="Crossfade duration"]')
    expect(slider.attributes('min')).toBe('0')
    expect(slider.attributes('max')).toBe('12')
    expect(slider.attributes('step')).toBe('0.5')
    expect((slider.element as HTMLInputElement).value).toBe('7.5')
  })

  it('persists an in-range slider change and shows the new state', async () => {
    const wrapper = await mountProcessing(7.5)
    const slider = wrapper.get('input[aria-label="Crossfade duration"]')

    await slider.setValue('9.5')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('set_crossfade_settings', { seconds: 9.5 })
    expect(wrapper.get('[data-testid="crossfade-state"]').text()).toBe('9.5 s')
  })

  it('never persists a value above the maximum', async () => {
    const wrapper = await mountProcessing(7.5)
    const slider = wrapper.get('input[aria-label="Crossfade duration"]')

    // Force an out-of-range value past the DOM's own range clamp: the view
    // must still hand the backend a value inside 0–12 s.
    ;(slider.element as HTMLInputElement).value = '30'
    await slider.trigger('input')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('set_crossfade_settings', { seconds: 12 })
  })
})

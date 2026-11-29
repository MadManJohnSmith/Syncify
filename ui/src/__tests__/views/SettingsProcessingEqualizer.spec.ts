/**
 * P09b (#428): the equalizer editor in Settings → Processing.
 *
 * The engine (#427) accepts up to ten bands and treats an empty curve as flat.
 * The view edits frequency, Q and gain, adds/removes bands, flattens the curve
 * and persists through the API wrapper — never through a direct `invoke`.
 */
import { readFileSync } from 'node:fs'
import path from 'node:path'
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsProcessing from '../../views/settings/SettingsProcessing.vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { mockInvoke, resetMocks } from '../setup'
import { invoke } from '@tauri-apps/api/core'

const processingSource = readFileSync(
  path.resolve(process.cwd(), 'src/views/settings/SettingsProcessing.vue'),
  'utf8',
)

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

type Band = { kind: string; frequency_hz: number; q: number; gain_db: number }

function installMocks(bands: Band[]) {
  resetMocks()
  mockInvoke((command, args) => {
    if (command === 'get_effective_download_preferences') return effective
    if (command === 'get_audio_processing_settings') return audioProcessing
    if (command === 'get_crossfade_settings') return { seconds: 0 }
    if (command === 'get_playback_gain_settings') return { mode: 'off', target_lufs: -18 }
    if (command === 'get_player_eq_settings') return { bands }
    if (command === 'set_player_eq_settings') {
      return (args as { settings: { bands: Band[] } }).settings
    }
    return null
  })
}

async function mountProcessing(bands: Band[]) {
  installMocks(bands)
  await useDownloadSettings().loadSettings()
  const wrapper = mount(SettingsProcessing)
  await flushPromises()
  return wrapper
}

function invokedBands(): Band[] {
  const calls = vi.mocked(invoke).mock.calls.filter(([command]) => command === 'set_player_eq_settings')
  expect(calls.length, 'set_player_eq_settings must have been invoked').toBeGreaterThan(0)
  return (calls[calls.length - 1][1] as { settings: { bands: Band[] } }).settings.bands
}

describe('SettingsProcessing equalizer (#428)', () => {
  beforeEach(() => {
    resetMocks()
    vi.mocked(invoke).mockClear()
  })

  it('renders the persisted curve and does not call invoke from the view', async () => {
    const wrapper = await mountProcessing([
      { kind: 'peak', frequency_hz: 1_200, q: 1.4, gain_db: 4.5 },
    ])

    expect(wrapper.get('[data-testid="eq-state"]').text()).toBe('1 band')
    expect(wrapper.findAll('[data-testid="eq-band-row"]')).toHaveLength(1)
    expect((wrapper.get('[data-testid="eq-band-0-frequency"]').element as HTMLInputElement).value).toBe('1200')
    expect((wrapper.get('[data-testid="eq-band-0-q"]').element as HTMLInputElement).value).toBe('1.4')
    expect((wrapper.get('[data-testid="eq-band-0-gain"]').element as HTMLInputElement).value).toBe('4.5')
    expect(processingSource).not.toMatch(/\binvoke\s*\(/)
  })

  it('shows flat with no rows, disables flatten and adds a default peak band', async () => {
    const wrapper = await mountProcessing([])

    expect(wrapper.get('[data-testid="eq-state"]').text()).toBe('Flat')
    expect(wrapper.find('[data-testid="eq-band-row"]').exists()).toBe(false)
    expect(wrapper.get('[data-testid="eq-flat"]').text()).toContain('Flat response')
    expect(wrapper.get('[data-testid="eq-flatten"]').attributes('disabled')).toBeDefined()

    await wrapper.get('[data-testid="eq-add-band"]').trigger('click')
    await flushPromises()

    expect(invokedBands()).toEqual([
      { kind: 'peak', frequency_hz: 1000, q: Math.SQRT1_2, gain_db: 0 },
    ])
    expect(wrapper.get('[data-testid="eq-state"]').text()).toBe('1 band')
    expect(wrapper.findAll('[data-testid="eq-band-row"]')).toHaveLength(1)
  })

  it('persists frequency, Q and gain edits', async () => {
    const wrapper = await mountProcessing([
      { kind: 'peak', frequency_hz: 1_000, q: 1, gain_db: 0 },
    ])

    const frequency = wrapper.get('[data-testid="eq-band-0-frequency"]')
    await frequency.setValue('2500')
    await frequency.trigger('change')
    await flushPromises()
    expect(invokedBands()[0].frequency_hz).toBe(2500)

    const q = wrapper.get('[data-testid="eq-band-0-q"]')
    await q.setValue('2.5')
    await q.trigger('change')
    await flushPromises()
    expect(invokedBands()[0].q).toBe(2.5)

    const gain = wrapper.get('[data-testid="eq-band-0-gain"]')
    await gain.setValue('-6')
    await gain.trigger('change')
    await flushPromises()
    expect(invokedBands()[0].gain_db).toBe(-6)
  })

  it('clamps out-of-range edits before they reach the backend', async () => {
    const wrapper = await mountProcessing([
      { kind: 'peak', frequency_hz: 1_000, q: 1, gain_db: 0 },
    ])

    const gain = wrapper.get('[data-testid="eq-band-0-gain"]')
    await gain.setValue('99')
    await gain.trigger('change')
    await flushPromises()

    expect(invokedBands()[0].gain_db).toBe(24)
    expect((wrapper.get('[data-testid="eq-band-0-gain"]').element as HTMLInputElement).value).toBe('24')
  })

  it('removes a band and flattens the curve', async () => {
    const wrapper = await mountProcessing([
      { kind: 'peak', frequency_hz: 500, q: 1, gain_db: 3 },
      { kind: 'peak', frequency_hz: 4_000, q: 1, gain_db: -3 },
    ])

    await wrapper.get('[data-testid="eq-band-0-remove"]').trigger('click')
    await flushPromises()
    expect(invokedBands()).toHaveLength(1)
    expect(wrapper.get('[data-testid="eq-state"]').text()).toBe('1 band')

    await wrapper.get('[data-testid="eq-flatten"]').trigger('click')
    await flushPromises()
    expect(invokedBands()).toEqual([])
    expect(wrapper.get('[data-testid="eq-state"]').text()).toBe('Flat')
    expect(wrapper.get('[data-testid="eq-flatten"]').attributes('disabled')).toBeDefined()
  })

  it('caps the editor at ten bands', async () => {
    const ten = Array.from({ length: 10 }, (_value, index) => ({
      kind: 'peak',
      frequency_hz: 100 + index * 10,
      q: 1,
      gain_db: 0,
    }))
    const wrapper = await mountProcessing(ten)

    expect(wrapper.findAll('[data-testid="eq-band-row"]')).toHaveLength(10)
    expect(wrapper.get('[data-testid="eq-state"]').text()).toBe('10 bands')
    expect(wrapper.get('[data-testid="eq-add-band"]').attributes('disabled')).toBeDefined()
  })
})

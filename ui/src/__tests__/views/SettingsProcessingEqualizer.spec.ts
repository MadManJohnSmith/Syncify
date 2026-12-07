/**
 * P09b (#428): the equalizer editor in Settings → Processing.
 *
 * The engine (#427) accepts up to ten bands and treats an empty curve as flat.
 * The view edits frequency, Q and gain, adds/removes bands, flattens the curve
 * and persists through the API wrapper — never through a direct `invoke`.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsProcessing from '../../views/settings/SettingsProcessing.vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { clampCrossfadeSeconds, clampPlaybackGainTargetLufs } from '@/api/settings'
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

  const clampCases: Array<{ name: string; check: () => Promise<void> | void }> = [
    {
      name: 'crossfade 12 s',
      check: () => expect(clampCrossfadeSeconds(99)).toBe(12),
    },
    {
      name: 'EQ 24 dB',
      check: async () => {
        const wrapper = await mountProcessing([
          { kind: 'peak', frequency_hz: 1_000, q: 1, gain_db: 0 },
        ])

        const gain = wrapper.get('[data-testid="eq-band-0-gain"]')
        await gain.setValue('99')
        await gain.trigger('change')
        await flushPromises()

        expect(invokedBands()[0].gain_db).toBe(24)
        expect((wrapper.get('[data-testid="eq-band-0-gain"]').element as HTMLInputElement).value).toBe('24')
      },
    },
    {
      name: 'ganancia -6 LUFS',
      check: () => expect(clampPlaybackGainTargetLufs(0)).toBe(-6),
    },
  ]

  it.each(clampCases)('clamps out-of-range edits before they reach the backend: $name', async ({ check }) => {
    await check()
  })

})

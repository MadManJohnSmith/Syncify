import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { nextTick, ref } from 'vue'
import axe from 'axe-core'
import { mockInvoke, resetMocks } from '../setup'

const mockSetRate = vi.fn()
const mockSeek = vi.fn().mockResolvedValue(undefined)
const mockPlay = vi.fn().mockResolvedValue(undefined)
const mockPlayer = {
  current: ref<{ id: number; title: string; artist: string } | null>({ id: 1, title: 'Track 1', artist: 'Artist 1' }),
  isPlaying: ref(false),
  positionSec: ref(83),
  durationSec: ref(245),
  playbackRate: ref(1),
  volume: ref(0.73),
  muted: ref(false),
  shuffle: ref(false),
  repeat: ref<'off' | 'one' | 'all'>('off'),
  queue: ref([]),
  playbackStatus: ref('paused'),
  playbackStatusDetail: ref<string | null>(null),
  isFullscreenOpen: ref(true),
  closeFullscreen: vi.fn(),
  play: mockPlay,
  seek: mockSeek,
  setRate: mockSetRate,
  setVolume: vi.fn(),
  setMuted: vi.fn(),
  toggle: vi.fn(),
  togglePlayPause: vi.fn(),
  replaceQueueAndPlay: vi.fn().mockResolvedValue(undefined),
  enqueue: vi.fn().mockResolvedValue('queued'),
  removeEntry: vi.fn(),
  moveEntry: vi.fn(),
  playEntryNow: vi.fn(),
}

vi.mock('@/composables/usePlayer', () => ({ usePlayer: () => mockPlayer }))

import SliderInput from '@/views/settings/SliderInput.vue'
import SettingsMetadata from '@/views/settings/SettingsMetadata.vue'
import SettingsProcessing from '@/views/settings/SettingsProcessing.vue'
import SettingsAppearance from '@/views/settings/SettingsAppearance.vue'
import FullscreenPlayer from '@/components/player/FullscreenPlayer.vue'
import LyricsView from '@/views/LyricsView.vue'
import { useDownloadSettings } from '@/composables/useDownloadSettings'
import { setTintIntensity } from '@/composables/useTint'
import { graphicBands } from '@/utils/eqPresets'

const AXE_RULES = [
  'aria-valid-attr',
  'aria-valid-attr-value',
  'aria-allowed-attr',
  'aria-roles',
  'button-name',
]

async function expectNoAxeViolations(el: Element) {
  const results = await axe.run(el as HTMLElement, { runOnly: AXE_RULES })
  expect(results.violations).toEqual([])
}

describe('Slider aria-valuetext and adjacent button aria-pressed accessibility', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    localStorage.clear()
    document.body.innerHTML = ''
    mockPlayer.current.value = { id: 1, title: 'Track 1', artist: 'Artist 1' }
    mockPlayer.positionSec.value = 83
    mockPlayer.durationSec.value = 245
    mockPlayer.playbackRate.value = 1
    mockPlayer.volume.value = 0.73
    mockPlayer.muted.value = false
    mockPlayer.isFullscreenOpen.value = true
  })

  afterEach(() => {
    document.body.innerHTML = ''
  })

  it('SliderInput binds aria-valuetext with default fallback, unit prop, and custom formatValueText', () => {
    const defaultWrapper = mount(SliderInput, {
      props: { label: 'Default slider', modelValue: 5, max: 10 },
    })
    expect(defaultWrapper.get('input[type="range"]').attributes('aria-valuetext')).toBe('5 of 10')

    const percentWrapper = mount(SliderInput, {
      props: { label: 'Confidence', modelValue: 40, min: 10, max: 90, unit: '%' },
    })
    expect(percentWrapper.get('input[type="range"]').attributes('aria-valuetext')).toBe('40%')

    const unitWrapper = mount(SliderInput, {
      props: { label: 'Weight', modelValue: 8, min: 0, max: 10, unit: 'of 10' },
    })
    expect(unitWrapper.get('input[type="range"]').attributes('aria-valuetext')).toBe('8 of 10')

    const customWrapper = mount(SliderInput, {
      props: {
        label: 'Custom',
        modelValue: 3,
        min: 0,
        max: 10,
        formatValueText: (value, _min, max) => `Level ${value} / ${max}`,
      },
    })
    expect(customWrapper.get('input[type="range"]').attributes('aria-valuetext')).toBe('Level 3 / 10')

    // Never emit an empty string even if a custom formatter returns whitespace
    const emptyGuardWrapper = mount(SliderInput, {
      props: {
        label: 'Guard',
        modelValue: 4,
        max: 10,
        formatValueText: () => '   ',
      },
    })
    expect(emptyGuardWrapper.get('input[type="range"]').attributes('aria-valuetext')).toBe('4 of 10')
  })

  it('SettingsMetadata exposes meaningful aria-valuetext on all 7 SliderInput controls', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_metadata_preferences') {
        return {
          id: 1,
          weight_album: 8,
          weight_isrc: 10,
          weight_mb_id: 6,
          weight_cover: 4,
          weight_year: 5,
          weight_genre: 3,
        }
      }
      return []
    })

    const wrapper = mount(SettingsMetadata, { attachTo: document.body })
    await flushPromises()

    const sliders = wrapper.findAll('input[type="range"]')
    expect(sliders).toHaveLength(7)
    expect(sliders.slice(0, 6).map(s => s.attributes('aria-valuetext'))).toEqual([
      '8 of 10',
      '10 of 10',
      '6 of 10',
      '4 of 10',
      '5 of 10',
      '3 of 10',
    ])
    expect(sliders[6].attributes('aria-valuetext')).toBe('40%')

    await expectNoAxeViolations(wrapper.element)
    wrapper.unmount()
  })

  it('FullscreenPlayer volume slider announces percentage when unmuted and "Muted" when muted', async () => {
    const wrapper = mount(FullscreenPlayer, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    const volumeSlider = document.body.querySelector('[data-testid="fullscreen-volume"]') as HTMLInputElement
    expect(volumeSlider).not.toBeNull()
    expect(volumeSlider.getAttribute('aria-valuetext')).toBe('73%')

    mockPlayer.muted.value = true
    await nextTick()
    expect(volumeSlider.getAttribute('aria-valuetext')).toBe('Muted')

    mockPlayer.muted.value = false
    mockPlayer.volume.value = 0
    await nextTick()
    expect(volumeSlider.getAttribute('aria-valuetext')).toBe('0%')

    wrapper.unmount()
  })

  it('SettingsProcessing exposes LUFS, signed dB, and crossfade seconds aria-valuetext on all 4 DSP slider groups', async () => {
    const eqGains = [2.5, 0, -3, 1, 0, 0, 0, 0, 0, 0]
    mockInvoke((cmd) => {
      if (cmd === 'get_audio_processing_settings') {
        return {
          id: 1,
          replay_gain_mode: 'track',
          target_loudness_lufs: -14,
          transcode_enabled: false,
          transcode_format: 'mp3',
          transcode_bitrate: 320,
          keep_original_after_transcode: true,
          embed_lyrics: true,
          embed_artwork: true,
          artwork_max_size: 1200,
        }
      }
      if (cmd === 'get_playback_gain_settings') {
        return { mode: 'agc', target_lufs: -16 }
      }
      if (cmd === 'get_player_eq_settings') {
        return { bands: graphicBands(eqGains) }
      }
      if (cmd === 'get_crossfade_settings') {
        return { seconds: 4 }
      }
      return null
    })

    await useDownloadSettings().loadSettings()
    const wrapper = mount(SettingsProcessing, { attachTo: document.body })
    await flushPromises()

    const rgSlider = wrapper.get('input[aria-describedby^="rg-lufs-tip"]')
    expect(rgSlider.attributes('aria-valuetext')).toBe('-14.0 LUFS')

    const pgSlider = wrapper.get('[data-testid="playback-gain-target-slider"]')
    expect(pgSlider.attributes('aria-valuetext')).toBe('-16.0 LUFS')

    expect(wrapper.get('[data-testid="eq-graphic-0"]').attributes('aria-valuetext')).toBe('+2.5 dB')
    expect(wrapper.get('[data-testid="eq-graphic-1"]').attributes('aria-valuetext')).toBe('0 dB')
    expect(wrapper.get('[data-testid="eq-graphic-2"]').attributes('aria-valuetext')).toBe('-3 dB')

    const crossfadeSlider = wrapper.get('#crossfade-duration')
    expect(crossfadeSlider.attributes('aria-valuetext')).toBe('4.0 seconds')

    await expectNoAxeViolations(wrapper.element)
    wrapper.unmount()
  })

  it('SettingsAppearance Chameleon tint slider exposes percentage aria-valuetext', async () => {
    setTintIntensity(0.6)
    const wrapper = mount(SettingsAppearance, { attachTo: document.body })
    await flushPromises()

    const tintSlider = wrapper.get('[data-testid="tint-intensity"]')
    expect(tintSlider.attributes('aria-valuetext')).toBe('60%')

    setTintIntensity(0)
    await nextTick()
    expect(tintSlider.attributes('aria-valuetext')).toBe('0%')

    await expectNoAxeViolations(wrapper.element)
    wrapper.unmount()
  })

  it('LyricsView reuses SeekBar for both synced scrubbers and exposes aria-pressed on auto-scroll and rate buttons', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_library') {
        return {
          tracks: [{
            id: 1,
            title: 'Track 1',
            artist_name: 'Artist 1',
            album_name: 'Album 1',
            duration_ms: 245000,
            lyrics_type: 'synced',
            cover_art_url: null,
          }],
          total: 1,
          offset: 0,
          limit: 500,
          has_more: false,
        }
      }
      if (cmd === 'get_lyrics') {
        return {
          id: 10,
          track_id: 1,
          content: '[00:10.00]First line\n[00:20.00]Second line',
          format: 'lrc',
          sync_level: 'line',
          source: 'lrclib',
          language: 'en',
          embedded_in_file: false,
          created_at: '2026-08-25T10:00:00Z',
        }
      }
      if (cmd === 'get_lyrics_stats') {
        return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 1, embedded_lyrics: 0 }
      }
      if (cmd === 'get_lyrics_providers') return []
      if (cmd === 'get_lyrics_config') {
        return {
          id: 1, min_sync_level: 'none', preferred_language: '', storage_format: 'lrc',
          auto_fetch_on_import: false, retry_failed: false, retry_frequency: 'always',
        }
      }
      return null
    })

    const wrapper = mount(LyricsView, { attachTo: document.body })
    await flushPromises()
    await flushPromises()

    await wrapper.get('button[aria-label="Select Track 1 by Artist 1"]').trigger('click')
    await flushPromises()

    // Main synced-lyrics scrubber uses SeekBar with formatted clock aria-valuetext
    const mainSeekBar = wrapper.get('input[type="range"][aria-label="Playback position"]')
    expect(mainSeekBar.classes()).toContain('seek-bar')
    expect(mainSeekBar.attributes('aria-valuetext')).toBe('1:23 of 4:05')

    // Auto-scroll toggle button exposes aria-pressed and toggles cleanly
    const autoScrollBtn = wrapper.get('button[aria-label="Auto-scroll"]')
    expect(autoScrollBtn.attributes('aria-pressed')).toBe('true')
    await autoScrollBtn.trigger('click')
    expect(autoScrollBtn.attributes('aria-pressed')).toBe('false')

    // Open sync editor (teleported to document.body) and check second SeekBar + rate buttons
    await wrapper.get('button[title="Edit"]').trigger('click')
    await flushPromises()
    const openSyncBtn = wrapper.findAll('button').find(b => b.text().includes('Sync Timestamps'))
    expect(openSyncBtn).toBeDefined()
    await openSyncBtn!.trigger('click')
    await flushPromises()

    const allSeekBars = Array.from(document.body.querySelectorAll('input[type="range"][aria-label="Playback position"]'))
    expect(allSeekBars.length).toBeGreaterThanOrEqual(1)
    const syncSeekBar = allSeekBars[allSeekBars.length - 1] as HTMLInputElement
    expect(syncSeekBar.classList.contains('seek-bar')).toBe(true)
    expect(syncSeekBar.getAttribute('aria-valuetext')).toBe('1:23 of 4:05')

    const rateButtons = Array.from(document.body.querySelectorAll('button')).filter(b =>
      ['0.5x', '1x', '1.5x'].includes(b.textContent?.trim() ?? '')
    )
    expect(rateButtons).toHaveLength(3)
    expect(rateButtons.map(b => b.getAttribute('aria-pressed'))).toEqual(['false', 'true', 'false'])

    mockPlayer.playbackRate.value = 1.5
    await nextTick()
    expect(rateButtons.map(b => b.getAttribute('aria-pressed'))).toEqual(['false', 'false', 'true'])

    wrapper.unmount()
  })
})

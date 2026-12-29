/**
 * Reproductor de la barra lateral: barra de avance real de la pista (no el
 * borde de la tarjeta) y letras que emergen encima al pasar el cursor.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { ref } from 'vue'
import { mockInvoke } from '../setup'

const positionSec = ref(30)
const durationSec = ref(120)
const isPlaying = ref(true)
const playbackStatus = ref<'idle' | 'loading' | 'buffering' | 'playing' | 'paused' | 'ended' | 'error' | 'unavailable'>('playing')
const playbackStatusDetail = ref<string | null>(null)
const seek = vi.fn()
const toggle = vi.fn()
const retryCurrent = vi.fn()
const next = vi.fn()

vi.mock('@/composables/usePlayer', () => ({
  usePlayer: () => ({
    positionSec,
    durationSec,
    isPlaying,
    playbackRate: ref(1),
    playbackStatus,
    playbackStatusDetail,
    toggle,
    retryCurrent,
    next,
    previous: vi.fn(),
    seek,
  }),
}))

const getLyrics = vi.fn()
const resolveTrackLyrics = vi.fn()
vi.mock('@/api/lyrics', () => ({
  getLyrics: (id: number) => getLyrics(id),
  resolveTrackLyrics: (args: unknown) => resolveTrackLyrics(args),
}))

import SidebarPlayerDock from '@/components/shell/SidebarPlayerDock.vue'

const track = { id: 7, title: 'Starboy', artist: 'The Weeknd', album: 'Starboy', coverUrl: null }
const SYNCED = { content: '[00:10.00]First line\n[00:30.00]Second line\n[00:50.00]Third line', format: 'lrc' }

function mountDock(props: Partial<{ track: typeof track | null; collapsed: boolean }> = {}) {
  return mount(SidebarPlayerDock, {
    props: { track, collapsed: false, ...props },
    attachTo: document.body,
  })
}

describe('SidebarPlayerDock', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    positionSec.value = 30
    durationSec.value = 120
    playbackStatus.value = 'playing'
    playbackStatusDetail.value = null
    seek.mockClear()
    toggle.mockClear()
    retryCurrent.mockClear()
    next.mockClear()
    getLyrics.mockReset()
    getLyrics.mockResolvedValue(SYNCED)
    resolveTrackLyrics.mockReset()
    resolveTrackLyrics.mockResolvedValue({ status: 'not_found', provider: '', strategy: '' })
  })
  afterEach(() => {
    vi.useRealTimers()
    document.body.innerHTML = ''
  })

  it('shows a real progress bar for the song, not a filled card border', () => {
    const wrapper = mountDock()
    const bar = wrapper.find('[data-testid="sidebar-player-seek"]')
    expect(bar.exists()).toBe(true)
    expect(bar.attributes('max')).toBe('120')
    expect((bar.element as HTMLInputElement).value).toBe('30')
    expect(bar.attributes('aria-valuetext')).toBe('0:30 of 2:00')
    expect(wrapper.find('[data-testid="sidebar-player-dock"]').attributes('style') ?? '').not.toContain('conic-gradient')
  })

  it('seeks when the bar is moved', async () => {
    const wrapper = mountDock()
    const bar = wrapper.find('[data-testid="sidebar-player-seek"]')
    ;(bar.element as HTMLInputElement).value = '75'
    await bar.trigger('change')
    expect(seek).toHaveBeenCalledWith(75)
  })

  it('has no progress bar when nothing is playing', () => {
    const wrapper = mountDock({ track: null })
    expect(wrapper.find('[data-testid="sidebar-player-seek"]').exists()).toBe(false)
  })

  // Pruebas v0.6.6: las letras ya no se abren al pasar el cursor; las abre y
  // cierra el botón de letras y se quedan aunque el cursor salga.
  it('hovering only prefetches the lyrics; it does not open them', async () => {
    const wrapper = mountDock()
    const dock = wrapper.find('[data-testid="sidebar-player-dock"]')
    await dock.trigger('pointerenter', { pointerType: 'mouse' })
    expect(getLyrics).toHaveBeenCalledWith(7)
    await vi.advanceTimersByTimeAsync(500)
    await flushPromises()
    expect(wrapper.find('[data-testid="sidebar-lyrics-peek"]').exists()).toBe(false)
  })

  it('the lyrics button raises the synced lyrics and keeps them pinned until pressed again', async () => {
    const wrapper = mountDock()
    const dock = wrapper.find('[data-testid="sidebar-player-dock"]')
    const button = wrapper.find('[data-testid="sidebar-player-lyrics"]')
    await button.trigger('click')
    await flushPromises()
    const peek = wrapper.find('[data-testid="sidebar-lyrics-peek"]')
    expect(peek.exists()).toBe(true)
    expect(button.attributes('aria-pressed')).toBe('true')
    expect(peek.find('[data-testid="lyrics-pane"]').classes()).toContain('lyrics-pane--compact')
    expect(peek.find('[data-testid="lyric-line-1"]').attributes('data-state')).toBe('active')

    await dock.trigger('pointerleave')
    await vi.advanceTimersByTimeAsync(500)
    await flushPromises()
    expect(wrapper.find('[data-testid="sidebar-lyrics-peek"]').exists()).toBe(true)

    await button.trigger('click')
    await vi.advanceTimersByTimeAsync(500)
    await flushPromises()
    expect(wrapper.find('[data-testid="sidebar-lyrics-peek"]').exists()).toBe(false)
  })

  it('stays closed when the track has no lyrics', async () => {
    getLyrics.mockResolvedValue(null)
    const wrapper = mountDock()
    await wrapper.find('[data-testid="sidebar-player-dock"]').trigger('pointerenter', { pointerType: 'mouse' })
    await vi.advanceTimersByTimeAsync(300)
    await flushPromises()
    expect(wrapper.find('[data-testid="sidebar-lyrics-peek"]').exists()).toBe(false)
  })

  it('keeps the lyrics out of the collapsed sidebar', async () => {
    const wrapper = mountDock({ collapsed: true })
    await wrapper.find('[data-testid="sidebar-player-dock"]').trigger('pointerenter', { pointerType: 'mouse' })
    await vi.advanceTimersByTimeAsync(300)
    await flushPromises()
    expect(wrapper.find('[data-testid="sidebar-lyrics-peek"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="sidebar-player-seek"]').exists()).toBe(true)
  })

  // X-52: con la barra plegada sigue habiendo play/pause.
  it('keeps play/pause in the collapsed sidebar', async () => {
    const wrapper = mountDock({ collapsed: true })
    const button = wrapper.find('[data-testid="sidebar-player-toggle-collapsed"]')
    expect(button.exists()).toBe(true)
    await button.trigger('click')
    expect(toggle).toHaveBeenCalledTimes(1)
    expect(mountDock({ collapsed: false }).find('[data-testid="sidebar-player-toggle-collapsed"]').exists()).toBe(false)
  })

  it('pressing a lyric line seeks the song', async () => {
    const wrapper = mountDock()
    await wrapper.find('[data-testid="sidebar-player-lyrics"]').trigger('click')
    await flushPromises()
    await wrapper.find('[data-testid="lyric-line-2"]').trigger('click')
    expect(seek).toHaveBeenCalledWith(50)
  })

  it('C-39: el dock tiene el corazón de la pista que suena', async () => {
    const sent: unknown[] = []
    mockInvoke((cmd, args) => {
      if (cmd === 'get_favorite_ids') return [7]
      if (cmd !== 'set_favorite') return null
      sent.push(args)
      return { entityType: 'track', entityId: 7, isFavorite: false, localOnly: false, pushed: ['qobuz'], failed: [], unsupported: [] }
    })
    const wrapper = mountDock()
    await flushPromises()
    const heart = wrapper.find('[data-testid="favorite-button"]')
    expect(heart.attributes('aria-pressed')).toBe('true')
    await heart.trigger('click')
    await flushPromises()
    expect(sent).toEqual([{ entityType: 'track', entityId: 7, isFavorite: false }])
    expect(heart.attributes('aria-pressed')).toBe('false')
  })

  it('opens output device switcher popover, refreshes on open, switches output, and supports Escape with focus return', async () => {
    const initialState = {
      devices: [
        { id: 'alsa:default', name: 'Built-in Speakers', is_default: true },
        { id: 'alsa:usb-dac', name: 'Schiit Modi USB DAC', is_default: false },
      ],
      selected_device_id: null,
      selected_device_name: null,
      active_device_id: 'alsa:default',
      active_device_name: 'Built-in Speakers',
      using_default: true,
      fallback_reason: null,
    }
    const switchedState = {
      devices: initialState.devices,
      selected_device_id: 'alsa:usb-dac',
      selected_device_name: 'Schiit Modi USB DAC',
      active_device_id: 'alsa:usb-dac',
      active_device_name: 'Schiit Modi USB DAC',
      using_default: false,
      fallback_reason: null,
    }
    let listCalls = 0
    const setCalls: Array<string | null> = []
    mockInvoke((cmd, args) => {
      if (cmd === 'get_favorite_ids') return []
      if (cmd === 'player_list_output_devices') {
        listCalls += 1
        return initialState
      }
      if (cmd === 'player_set_output_device') {
        setCalls.push((args as { deviceId: string | null }).deviceId)
        return switchedState
      }
      return null
    })

    const wrapper = mountDock()
    await flushPromises()
    const trigger = wrapper.get('[data-testid="sidebar-output-device-trigger"]')
    expect(trigger.attributes('aria-expanded')).toBe('false')

    await trigger.trigger('click')
    await flushPromises()

    expect(listCalls).toBe(1)
    expect(trigger.attributes('aria-expanded')).toBe('true')
    const popover = wrapper.get('[data-testid="sidebar-output-device-popover"]')
    expect(popover.attributes('role')).toBe('menu')
    expect(popover.get('[data-testid="output-option-alsa:usb-dac"]').text()).toContain('Schiit Modi USB DAC')

    // Escape closes popover and returns focus to trigger
    await popover.trigger('keydown', { key: 'Escape' })
    await flushPromises()
    expect(wrapper.find('[data-testid="sidebar-output-device-popover"]').exists()).toBe(false)
    expect(document.activeElement).toBe(trigger.element)

    // Reopen and switch to USB DAC in two clicks
    await trigger.trigger('click')
    await flushPromises()
    expect(listCalls).toBe(2)

    await wrapper.get('[data-testid="output-option-alsa:usb-dac"]').trigger('click')
    await flushPromises()

    expect(setCalls).toEqual(['alsa:usb-dac'])
    expect(wrapper.find('[data-testid="sidebar-output-device-popover"]').exists()).toBe(false)
    expect(trigger.attributes('aria-label')).toBe('Audio output: Schiit Modi USB DAC')
  })

  it('shows friendly disconnected device name and fallback banner in sidebar popover without raw hardware ID', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_favorite_ids') return []
      if (cmd === 'player_list_output_devices') {
        return {
          devices: [{ id: 'alsa:default', name: 'Built-in Speakers', is_default: true }],
          selected_device_id: 'alsa:raw-hw-id-001',
          selected_device_name: 'Schiit Modi USB DAC',
          active_device_id: 'alsa:default',
          active_device_name: 'Built-in Speakers',
          using_default: true,
          fallback_reason: 'Saved output device is unavailable; fell back to system default.',
        }
      }
      return null
    })

    const wrapper = mountDock()
    await wrapper.get('[data-testid="sidebar-output-device-trigger"]').trigger('click')
    await flushPromises()

    const disconnected = wrapper.get('[data-testid="output-option-disconnected"]')
    expect(disconnected.text()).toContain('Schiit Modi USB DAC (disconnected)')
    expect(disconnected.text()).not.toContain('alsa:raw-hw-id-001')
    expect(wrapper.get('[data-testid="sidebar-output-device-fallback"]').text()).toBe(
      'Saved output device is unavailable; fell back to system default.',
    )
  })

  it('renders an inline playback error strip with Retry and Skip when playbackStatus is error or unavailable', async () => {
    playbackStatus.value = 'error'
    playbackStatusDetail.value = 'Audio output device busy'
    const wrapper = mountDock()

    const strip = wrapper.find('[data-testid="sidebar-player-error"]')
    expect(strip.exists()).toBe(true)
    expect(wrapper.find('[data-testid="sidebar-player-error-detail"]').text()).toBe('Audio output device busy')

    await wrapper.find('[data-testid="sidebar-player-retry"]').trigger('click')
    expect(retryCurrent).toHaveBeenCalledTimes(1)

    await wrapper.find('[data-testid="sidebar-player-skip"]').trigger('click')
    expect(next).toHaveBeenCalledTimes(1)

    playbackStatus.value = 'unavailable'
    playbackStatusDetail.value = 'No playable source'
    await flushPromises()
    expect(wrapper.find('[data-testid="sidebar-player-error-detail"]').text()).toBe('No playable source')
  })

  it('keeps collapsed sidebar compact without rendering the expanded error strip', () => {
    playbackStatus.value = 'error'
    playbackStatusDetail.value = 'Audio output device busy'
    const wrapper = mountDock({ collapsed: true })

    expect(wrapper.find('[data-testid="sidebar-player-error"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="sidebar-player-toggle-collapsed"]').exists()).toBe(true)
  })

  it('shows a lyrics lookup error with a working Retry button in SidebarLyricsPeek, distinct from empty lyrics', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {})
    const failingTrack = { id: 701, title: 'Failing Lyrics', artist: 'Artist', album: 'Album', coverUrl: null }
    getLyrics.mockRejectedValueOnce(new Error('Provider network failure')).mockResolvedValueOnce(SYNCED)

    const wrapper = mountDock({ track: failingTrack })
    await wrapper.find('[data-testid="sidebar-player-lyrics"]').trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="peek-lyrics-error"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="peek-lyrics-error-detail"]').text()).toContain('Provider network failure')
    expect(wrapper.find('[data-testid="peek-lyrics-empty"]').exists()).toBe(false)

    // Retry invokes ensureLyrics(track, true) -> getTrackMetadata + resolveTrackLyrics + getLyrics
    mockInvoke((cmd) => {
      if (cmd === 'get_track_metadata') {
        return { track_id: 701, title: 'Failing Lyrics', artist_name: 'Artist', album_name: 'Album', duration_ms: 180_000, sources: [] }
      }
      return null
    })
    await wrapper.find('[data-testid="peek-lyrics-retry"]').trigger('click')
    await flushPromises()

    expect(resolveTrackLyrics).toHaveBeenCalledWith(expect.objectContaining({ trackId: 701, force: true }))
    expect(wrapper.find('[data-testid="peek-lyrics-error"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="lyrics-pane"]').exists()).toBe(true)

    // A track whose lookup succeeds with null still renders the empty lyrics copy
    const emptyTrack = { id: 702, title: 'No Lyrics Track', artist: 'Artist', album: 'Album', coverUrl: null }
    getLyrics.mockResolvedValue(null)
    await wrapper.setProps({ track: emptyTrack })
    await flushPromises()

    expect(wrapper.find('[data-testid="peek-lyrics-error"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="peek-lyrics-empty"]').text()).toBe('No lyrics for this track')
  })
})

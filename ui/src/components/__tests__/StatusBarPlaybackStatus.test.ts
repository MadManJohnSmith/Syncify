/**
 * #799 — el botón principal del mini reproductor refleja el estado real del
 * reproductor: inactivo, cargando, buffering, reproduciendo, en pausa,
 * terminado (play para reiniciar), error (con el motivo) y fuente no
 * disponible. El reproductor se simula con refs para fijar cada estado.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { ref } from 'vue'
import type { PlaybackStatus } from '../../composables/playerPlaybackStatus'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn() }),
}))
vi.mock('../../api/storage', () => ({
  getStorageStats: vi.fn().mockResolvedValue({
    used_bytes: 0, total_bytes: 1, available_bytes: 1, path: '/tmp/music', breakdown: [],
  }),
  invalidateStorageStatsCache: vi.fn(),
}))
vi.mock('../../api/accounts', () => ({
  getServiceStatuses: vi.fn().mockResolvedValue([]),
}))
vi.mock('../../api/settings', () => ({
  saveSetting: vi.fn().mockResolvedValue(undefined),
}))

const state = vi.hoisted(() => ({
  status: null as unknown as { value: string },
  detail: null as unknown as { value: string | null },
  fullscreenOpen: null as unknown as { value: boolean },
  toggle: vi.fn(),
  retryCurrent: vi.fn(),
  next: vi.fn(),
}))

vi.mock('../../composables/usePlayer', async () => {
  const { ref } = await import('vue')
  state.status = ref('paused')
  state.detail = ref<string | null>(null)
  state.fullscreenOpen = ref(false)
  return {
    usePlayer: () => ({
      current: ref({ id: 1, title: 'Song', artist: 'Artist', album: null, coverUrl: null }),
      isPlaying: ref(false),
      isBuffering: ref(false),
      isFullscreenOpen: state.fullscreenOpen,
      positionSec: ref(0),
      durationSec: ref(0),
      playbackStatus: state.status,
      playbackStatusDetail: state.detail,
      toggle: state.toggle,
      retryCurrent: state.retryCurrent,
      next: state.next,
      restoreFromPersistence: vi.fn().mockResolvedValue(undefined),
    }),
  }
})

import StatusBar from '../StatusBar.vue'
import { resetGlobalTasks } from '../../composables/useGlobalTasks'

async function mountWith(status: PlaybackStatus, detail: string | null = null) {
  state.status.value = status
  state.detail.value = detail
  const wrapper = mount(StatusBar)
  await flushPromises()
  return wrapper
}

beforeEach(() => {
  resetGlobalTasks()
  state.fullscreenOpen.value = false
  state.toggle.mockReset()
  state.retryCurrent.mockReset()
  state.next.mockReset()
})

describe('StatusBar — estados reales del mini reproductor (#799)', () => {
  it.each([
    ['playing', 'pause', 'Pause'],
    ['paused', 'play_arrow', 'Play'],
    ['ended', 'play_arrow', 'Finished: play again'],
  ] as const)('%s muestra el icono %s', async (status, icon, label) => {
    const wrapper = await mountWith(status)
    const toggle = wrapper.get('[data-testid="status-bar-toggle"]')

    expect(toggle.attributes('data-status')).toBe(status)
    expect(toggle.get('[data-testid="status-bar-status-icon"]').text()).toBe(icon)
    expect(toggle.attributes('title')).toBe(label)
    expect(wrapper.find('[data-testid="status-bar-buffering"]').exists()).toBe(false)
  })

  it('el estado terminado ya no enseña spinner y pulsar reinicia', async () => {
    const wrapper = await mountWith('ended')

    expect(wrapper.find('.animate-spin').exists()).toBe(false)
    await wrapper.get('[data-testid="status-bar-toggle"]').trigger('click')
    expect(state.toggle).toHaveBeenCalledTimes(1)
  })

  it('buffering y cargando se pintan con spinner', async () => {
    const buffering = await mountWith('buffering')
    expect(buffering.find('[data-testid="status-bar-buffering"]').exists()).toBe(true)
    expect(buffering.get('[data-testid="status-bar-toggle"]').attributes('title')).toBe('Buffering…')

    const loading = await mountWith('loading')
    expect(loading.find('[data-testid="status-bar-loading"]').exists()).toBe(true)
    expect(loading.get('[data-testid="status-bar-toggle"]').attributes('title')).toBe('Loading…')
  })

  it('el error lleva el motivo en el tooltip', async () => {
    const wrapper = await mountWith('error', 'audio output unavailable: device busy')
    const toggle = wrapper.get('[data-testid="status-bar-toggle"]')

    expect(toggle.attributes('data-status')).toBe('error')
    expect(toggle.attributes('title')).toContain('device busy')
    expect(toggle.get('[data-testid="status-bar-status-icon"]').text()).toBe('error')
  })

  it('fuente no disponible / sin conexión tiene su propio estado', async () => {
    const wrapper = await mountWith('unavailable', 'No se pudo resolver ninguna fuente reproducible')
    const toggle = wrapper.get('[data-testid="status-bar-toggle"]')

    expect(toggle.attributes('data-status')).toBe('unavailable')
    expect(toggle.get('[data-testid="status-bar-status-icon"]').text()).toBe('cloud_off')
    expect(toggle.attributes('title')).toContain('fuente reproducible')
  })

  it('un error con la red del sistema caída se muestra como sin conexión', async () => {
    Object.defineProperty(navigator, 'onLine', { configurable: true, get: () => false })
    try {
      const wrapper = await mountWith('error', 'decoder failed')
      expect(wrapper.get('[data-testid="status-bar-toggle"]').attributes('data-status')).toBe('unavailable')
      expect(wrapper.get('[data-testid="status-bar-playback-error-detail"]').text()).toBe('decoder failed')
    } finally {
      Object.defineProperty(navigator, 'onLine', { configurable: true, get: () => true })
    }
  })

  it('renders inline playback error recovery with Retry and Skip when fullscreen is closed and hides it when fullscreen opens', async () => {
    const wrapper = await mountWith('error', 'Stream unavailable: connection lost')

    const alert = wrapper.get('[data-testid="status-bar-playback-error"]')
    expect(alert.attributes('role')).toBe('alert')
    expect(wrapper.get('[data-testid="status-bar-playback-error-detail"]').text()).toBe(
      'Stream unavailable: connection lost',
    )

    await wrapper.get('[data-testid="status-bar-playback-retry"]').trigger('click')
    expect(state.retryCurrent).toHaveBeenCalledTimes(1)

    await wrapper.get('[data-testid="status-bar-playback-skip"]').trigger('click')
    expect(state.next).toHaveBeenCalledTimes(1)

    state.status.value = 'unavailable'
    state.detail.value = 'Offline: track not cached'
    await flushPromises()
    expect(wrapper.get('[data-testid="status-bar-playback-error-detail"]').text()).toBe(
      'Offline: track not cached',
    )

    state.fullscreenOpen.value = true
    await flushPromises()
    expect(wrapper.find('[data-testid="status-bar-playback-error"]').exists()).toBe(false)

    state.fullscreenOpen.value = false
    state.status.value = 'playing'
    await flushPromises()
    expect(wrapper.find('[data-testid="status-bar-playback-error"]').exists()).toBe(false)
  })
})

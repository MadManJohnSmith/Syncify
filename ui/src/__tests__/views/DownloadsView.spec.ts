/**
 * Unit tests for DownloadsView.vue
 * Tests virtual scrolling, live concurrency controls, throttling, and reactive filtering
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const confirmMock = vi.hoisted(() => vi.fn<(...args: unknown[]) => Promise<boolean>>())
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>()
  return { ...actual, confirm: confirmMock }
})

import { useToast } from '@/composables/useToast'
import DownloadsView from '../../views/DownloadsView.vue'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'
import { invoke } from '@tauri-apps/api/core'

// Generate sample queue items including a large batch
const mockQueueItems = [
  {
    id: 1,
    track_id: 101,
    target_title: 'Synchronize',
    target_artist: 'Cosmic Sound',
    target_album: 'Starlight',
    service_name: 'qobuz',
    quality_preference: 'hires',
    status: 'downloading',
    priority: 60,
    progress_percent: 45,
    error_message: null,
    created_at: '2026-08-17T06:00:00Z',
    started_at: '2026-08-17T06:01:00Z',
    completed_at: null,
  },
  {
    id: 2,
    track_id: 102,
    target_title: 'Mass Track 2',
    target_artist: 'Electronic Waves',
    target_album: 'Frequency',
    service_name: 'tidal',
    quality_preference: 'lossless',
    status: 'queued',
    priority: 50,
    progress_percent: 0,
    error_message: null,
    created_at: '2026-08-17T06:00:01Z',
    started_at: null,
    completed_at: null,
  },
  {
    id: 3,
    track_id: 103,
    target_title: 'Finished Track 3',
    target_artist: 'Audio Master',
    target_album: 'Complete Works',
    service_name: 'qobuz',
    quality_preference: 'lossless',
    status: 'complete',
    priority: 50,
    progress_percent: 100,
    error_message: null,
    created_at: '2026-08-17T05:00:00Z',
    started_at: '2026-08-17T05:01:00Z',
    completed_at: '2026-08-17T05:03:00Z',
  },
  {
    id: 4,
    track_id: 104,
    target_title: 'Corrupted Source',
    target_artist: 'Broken Beats',
    target_album: 'Error Vol 1',
    service_name: 'spotify',
    quality_preference: 'lossless',
    status: 'failed',
    priority: 50,
    progress_percent: 0,
    error_message: 'SourceNotFound: 404 Stale Stream URL',
    created_at: '2026-08-17T04:00:00Z',
    started_at: '2026-08-17T04:01:00Z',
    completed_at: null,
  }
]

const mockStats = {
  total: 4,
  queued: 1,
  downloading: 1,
  completed: 1,
  failed: 1,
  paused: 0,
}

const mockWorkerStatus = {
  running: true,
  paused: false,
  active_downloads: 1,
  max_concurrent: 3,
  is_running: true,
  is_paused: false,
}

describe('DownloadsView.vue', () => {
  beforeEach(() => {
    resetMocks()
    confirmMock.mockReset()
    confirmMock.mockResolvedValue(true)
  })

  it('requires confirmation before clearing completed items', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQueueItems
      if (command === 'get_queue_stats') return mockStats
      if (command === 'get_worker_status') return mockWorkerStatus
    })
    const wrapper = mount(DownloadsView)
    await flushPromises()
    const clear = wrapper.find('.completed-section button:last-child')
    expect(clear).toBeDefined()
    confirmMock.mockResolvedValue(false)
    await clear!.trigger('click')
    await flushPromises()
    expect(confirmMock).toHaveBeenCalled()
    expect(invoke).not.toHaveBeenCalledWith('clear_queue', expect.anything())
    confirmMock.mockResolvedValue(true)
    await clear!.trigger('click')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('clear_queue', { status: 'complete' })
    wrapper.unmount()
  })

  it('keeps a user cancellation as cancelled instead of failed', async () => {
    const cancelledCandidate = { ...mockQueueItems[0], id: 99, status: 'downloading' }
    mockInvoke((command) => {
      if (command === 'get_queue') return [cancelledCandidate]
      if (command === 'get_queue_stats') return mockStats
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    emitMockEvent('syncify:download_progress', {
      queue_id: 99,
      track_id: 101,
      status: 'cancelled',
      message: 'Download cancelled by user',
      phase: 'cancelled',
      terminal: true,
    })
    await flushPromises()

    // ADR-0022: una cancelación no se contabiliza como fallo. Se busca la
    // pestaña (icono error + etiqueta Failed + contador), no la píldora de stats.
    const failedTab = wrapper
      .findAll('button')
      .find((button) => button.text().startsWith('errorFailed'))
    expect(failedTab).toBeDefined()
    expect(failedTab?.text()).toMatch(/Failed\s*0$/)
  })
})

/**
 * WF-DL-01 — botón "Clear All" de la sección Failed.
 *
 * `clearFailed()` existía desde antes pero no tenía botón: la cabecera de
 * Failed solo ofrecía "Retry All". El botón debe borrar únicamente las
 * fallidas —nunca las completadas ni las en curso— siguiendo el mismo
 * patrón que las demás categorías: confirmación, estado ocupado, manejo de
 * error y aviso al terminar.
 */
describe('DownloadsView — Clear All on Failed (WF-DL-01)', () => {
  const failedItems = [...mockQueueItems, {
    id: 5,
    track_id: 105,
    target_title: 'Auth Expired Track',
    target_artist: 'Secured Band',
    target_album: 'Protected Vault',
    service_name: 'tidal',
    quality_preference: 'hires',
    status: 'failed',
    priority: 50,
    progress_percent: 0,
    error_message: 'RequiresAuth: HTTP 401 Unauthorized token expired',
    created_at: '2026-08-17T04:30:00Z',
    started_at: '2026-08-17T04:31:00Z',
    completed_at: null,
  }]

  function findClearAllButton(wrapper: ReturnType<typeof mount>) {
    const failedHeader = wrapper.find('.failed-section')?.findAll('button')
      .find(b => b.text().trim() === 'Clear All')
    return failedHeader
  }

  beforeEach(() => {
    resetMocks()
    confirmMock.mockReset()
    confirmMock.mockResolvedValue(true)
  })

  it('counts every failed download, not just the search-filtered ones', async () => {
    const invoked: Array<{ command: string; args?: Record<string, unknown> }> = []
    mockInvoke((command, args) => {
      invoked.push({ command, args })
      if (command === 'get_queue') return failedItems
      if (command === 'get_queue_stats') return { ...mockStats, failed: 2 }
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    const searchInput = wrapper.find('input[placeholder*="Filter queue"]')
    expect(searchInput.exists(), 'the queue search box must be reachable').toBe(true)
    await searchInput.setValue('Auth Expired')
    await flushPromises()

    await findClearAllButton(wrapper)!.trigger('click')
    await flushPromises()

    // El borrado es total: el diálogo y el aviso citan las 2 fallidas
    // existentes, aunque el filtro de búsqueda solo deje pasar una.
    expect(confirmMock.mock.calls[0]?.[0]).toContain('2 failed')
    const successToasts = useToast().toasts.value.filter(t => t.type === 'success')
    expect(successToasts.some(t => t.title.includes('Cleared 2 failed'))).toBe(true)
    expect(invoked.filter(c => c.command === 'clear_failed_downloads')).toHaveLength(1)
  })

  it('does not clear anything when the confirmation is cancelled', async () => {
    confirmMock.mockResolvedValue(false)
    const invoked: string[] = []
    mockInvoke((command) => {
      invoked.push(command)
      if (command === 'get_queue') return failedItems
      if (command === 'get_queue_stats') return { ...mockStats, failed: 2 }
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    await findClearAllButton(wrapper)!.trigger('click')
    await flushPromises()

    expect(confirmMock).toHaveBeenCalledTimes(1)
    expect(invoked).not.toContain('clear_failed_downloads')
  })

  it('clears only failed items: queued, downloading and completed stay untouched', async () => {
    // Una sola petición tras el borrado: el backend devuelve la cola sin las
    // dos fallidas, y las completadas/en curso siguen renderizadas.
    let cleared = false
    mockInvoke((command) => {
      if (command === 'clear_failed_downloads') { cleared = true; return 'Cleared 2 failed downloads' }
      if (command === 'get_queue') return cleared ? failedItems.filter(i => i.status !== 'failed') : failedItems
      if (command === 'get_queue_stats') return cleared ? { ...mockStats, failed: 0 } : { ...mockStats, failed: 2 }
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    expect(wrapper.find('.failed-section').exists()).toBe(true)
    expect(wrapper.text()).toContain('Corrupted Source')

    await findClearAllButton(wrapper)!.trigger('click')
    await flushPromises()

    expect(cleared).toBe(true)

    const failedSection = wrapper.find('.failed-section')
    // Las fallidas desaparecen de la sección Failed…
    expect(failedSection.text()).not.toContain('Corrupted Source')
    expect(failedSection.text()).not.toContain('Auth Expired Track')
    expect(failedSection.text()).toContain('No failed downloads')
    // …y ni completadas ni en curso ni encoladas se han borrado.
    expect(wrapper.text()).toContain('Finished Track 3')
    expect(wrapper.text()).toContain('Synchronize')
    expect(wrapper.text()).toContain('Mass Track 2')
  })

  it('shows an error toast when clearing fails and stays usable', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return failedItems
      if (command === 'get_queue_stats') return { ...mockStats, failed: 2 }
      if (command === 'get_worker_status') return mockWorkerStatus
      if (command === 'clear_failed_downloads') throw new Error('Database error: locked')
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    const clearBtn = findClearAllButton(wrapper)!
    await clearBtn.trigger('click')
    await flushPromises()

    const errorToasts = useToast().toasts.value.filter(t => t.type === 'error')
    expect(errorToasts.some(t => t.title.includes('Failed to clear failed downloads') && t.description?.includes('Database error: locked'))).toBe(true)
    // El estado ocupado se libera: el botón vuelve a estar operativo.
    expect(clearBtn.attributes('disabled')).toBeUndefined()
  })

  it('blocks a second Clear All while the first one is in flight', async () => {
    let releaseClear: (() => void) | undefined
    mockInvoke((command) => {
      if (command === 'get_queue') return failedItems
      if (command === 'get_queue_stats') return { ...mockStats, failed: 2 }
      if (command === 'get_worker_status') return mockWorkerStatus
      if (command === 'clear_failed_downloads') return new Promise((resolve) => { releaseClear = () => resolve('Cleared 2 failed downloads') })
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    const clearBtn = findClearAllButton(wrapper)!
    await clearBtn.trigger('click')
    await flushPromises()

    // Mientras opera: botón deshabilitado (sin doble clic) y Retry All también.
    expect(clearBtn.attributes('disabled')).toBeDefined()
    const retryBtn = wrapper.findAll('.failed-section button').find(b => b.text().includes('Retry All'))
    expect(retryBtn!.attributes('disabled')).toBeDefined()

    releaseClear?.()
    await flushPromises()
    expect(clearBtn.attributes('disabled')).toBeUndefined()
  })
})

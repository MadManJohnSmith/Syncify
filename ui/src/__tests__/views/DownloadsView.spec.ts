/**
 * Unit tests for DownloadsView.vue
 * Tests virtual scrolling, live concurrency controls, throttling, and reactive filtering
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'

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

  it('allows live concurrency switching between 1 and 10 threads', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQueueItems
      if (command === 'get_queue_stats') return mockStats
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    // S203: concurrency buttons are now 1,2,3,4,5,6,8,10
    const buttons = wrapper.findAll('.downloads-page button[title*="concurrent download thread"]')
    expect(buttons.length).toBe(8)

    // Click on 10 threads (last button)
    await buttons[buttons.length - 1].trigger('click')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('set_max_concurrent_downloads', { max: 10 })
  })

  it('handles virtual rendering slice for mass batches', async () => {
    // Generate 500 queued items to test virtual list window
    const largeQueue = Array.from({ length: 500 }, (_, i) => ({
      id: i + 10,
      track_id: i + 1000,
      target_title: `Virtual Track ${i + 1}`,
      target_artist: `Artist ${i % 10}`,
      target_album: `Album ${i % 5}`,
      service_name: 'qobuz',
      quality_preference: 'hires',
      status: 'queued',
      priority: 50,
      progress_percent: 0,
      error_message: null,
      created_at: '2026-08-17T06:00:00Z',
      started_at: null,
      completed_at: null,
    }))

    mockInvoke((command) => {
      if (command === 'get_queue') return largeQueue
      if (command === 'get_queue_stats') return { ...mockStats, queued: 500, total: 500 }
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    // Verify virtual window only renders a small subset in DOM
    const renderedQueueItems = wrapper.findAll('.queue-item')
    expect(renderedQueueItems.length).toBeLessThan(50)
    expect(renderedQueueItems.length).toBeGreaterThan(0)
  })

  it('displays accurate total counts from backend stats independent of pagination/limits', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQueueItems.slice(0, 2) // only 2 items returned by limit
      if (command === 'get_queue_stats') return {
        total: 1500,
        queued: 1200,
        downloading: 5,
        completed: 280,
        failed: 15,
        paused: 0
      }
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    // Status cards show full totals, not 2
    expect(wrapper.text()).toContain('1200')
    expect(wrapper.text()).toContain('280')
    expect(wrapper.text()).toContain('15')
  })

  it('marks a terminal sentinel retry count instead of showing 99 attempts', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') {
        return [{
          id: 20,
          track_id: 301,
          target_title: 'Sentinel Track',
          target_artist: 'Unknown Band',
          target_album: 'Broken Edition',
          service_name: 'tidal',
          quality_preference: 'lossless',
          status: 'failed',
          priority: 50,
          progress_percent: 0,
          error_message: 'SourceIdentityMissing: No equivalent Tidal source found for edition identity',
          last_error: 'identity fallback refused: multiple matches',
          retry_count: 99,
          allow_fallback: false,
          created_at: '2026-08-17T04:00:00Z',
          started_at: '2026-08-17T04:01:00Z',
          completed_at: null,
        }]
      }
      if (command === 'get_queue_stats') return { total: 1, queued: 0, downloading: 0, completed: 0, failed: 1, paused: 0 }
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()
    expect(wrapper.text()).toContain('Source identity missing')
    expect(wrapper.text()).not.toContain('Attempts: 99')
    expect(wrapper.find('.failed-item').text()).toContain('Review source')
    expect(wrapper.find('.failed-item').text()).not.toContain('Retry with Fallback')

    const reviewButton = wrapper.findAll('.failed-item button').find(b => b.text().includes('Review source'))
    expect(reviewButton).toBeDefined()
    await reviewButton!.trigger('click')
    expect(wrapper.text()).toContain('Stopped after a terminal failure')
  })

  it('renders differentiated failure categories with metadata, provenance, and contextual retry buttons', async () => {
    const richFailedItems = [
      {
        id: 10,
        track_id: 201,
        target_title: 'Network Fail Track',
        target_artist: 'The Streamers',
        target_album: 'Lost Packets',
        service_name: 'qobuz',
        quality_preference: 'hires',
        status: 'failed',
        priority: 50,
        progress_percent: 0,
        error_message: 'Qobuz download failed: error decoding response body',
        last_error: 'stream timeout after 3 retries',
        retry_count: 3,
        allow_fallback: false,
        created_at: '2026-08-17T04:00:00Z',
        started_at: '2026-08-17T04:01:00Z',
        completed_at: null,
      },
      {
        id: 11,
        track_id: 202,
        target_title: 'Stale Source Track',
        target_artist: 'Archive Band',
        target_album: 'Old Catalog',
        service_name: 'spotify',
        effective_service: 'tidal',
        quality_preference: 'lossless',
        status: 'failed',
        priority: 50,
        progress_percent: 0,
        error_message: 'StaleSource: 404 not found on primary CDN',
        last_error: 'source deleted from catalog',
        retry_count: 1,
        allow_fallback: true,
        created_at: '2026-08-17T04:00:00Z',
        started_at: '2026-08-17T04:01:00Z',
        completed_at: null,
      },
      {
        id: 12,
        track_id: 203,
        target_title: 'Auth Expired Track',
        target_artist: 'Secured Band',
        target_album: 'Protected Vault',
        service_name: 'tidal',
        quality_preference: 'hires',
        status: 'failed',
        priority: 50,
        progress_percent: 0,
        error_message: 'RequiresAuth: HTTP 401 Unauthorized token expired',
        last_error: 'Invalid session credentials',
        retry_count: 0,
        allow_fallback: true,
        created_at: '2026-08-17T04:00:00Z',
        started_at: '2026-08-17T04:01:00Z',
        completed_at: null,
      },
      {
        id: 13,
        track_id: 204,
        target_title: 'Hi-Res Only Track',
        target_artist: 'Audiophile Master',
        target_album: 'Ultra Fidelity',
        service_name: 'qobuz',
        quality_preference: 'lossless',
        status: 'failed',
        priority: 50,
        progress_percent: 0,
        error_message: 'RejectedQuality: Requested 24/192 format not available for account tier',
        last_error: 'Quality preference not satisfied',
        retry_count: 2,
        allow_fallback: true,
        created_at: '2026-08-17T04:00:00Z',
        started_at: '2026-08-17T04:01:00Z',
        completed_at: null,
      }
    ]

    mockInvoke((command) => {
      if (command === 'get_queue') return richFailedItems
      if (command === 'get_queue_stats') return { total: 4, queued: 0, downloading: 0, completed: 0, failed: 4, paused: 0 }
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    const text = wrapper.text()

    // 1. Check classified failure badges
    expect(text).toContain('Network retry exhausted')
    expect(text).toContain('Stale source / 404')
    expect(text).toContain('Requires authentication')
    expect(text).toContain('Rejected quality')

    // 2. Metadata is collapsed by default; expanding the row reveals attempts,
    //    provenance, fallback flag and the quality decision.
    expect(text).not.toContain('Attempts: 3')
    expect(text).not.toContain('Attempts: 1')

    const expandButtons = wrapper.findAll('button').filter(b => b.text().includes('Show details'))
    expect(expandButtons.length).toBeGreaterThan(0)
    await expandButtons[0].trigger('click')

    const expandedText = wrapper.text()
    expect(expandedText).toContain('Attempts: 3')
    expect(expandedText).toContain('Network retry exhausted')
    expect(expandedText).toContain('Qobuz download failed: error decoding response body')
    expect(expandedText).toContain('stream timeout after 3 retries')

    const staleCard = expandButtons[1]
    await staleCard.trigger('click')
    expect(wrapper.text()).toContain('Origin: Spotify')
    expect(wrapper.text()).toContain('Effective: Tidal')
    expect(wrapper.text()).toContain('Fallback Allowed')

    // 3. Check contextual buttons:
    // Network error: "Retry original source" present; NO generic "Try another service"
    const retryOriginalBtn = wrapper.findAll('button').find(b => b.text().includes('Retry original source'))
    expect(retryOriginalBtn).toBeDefined()
    expect(text).not.toContain('Try another service')

    // Auth error: "Check Account" present; NO fallback UI
    const checkAccountBtn = wrapper.findAll('button').find(b => b.text().includes('Check Account'))
    expect(checkAccountBtn).toBeDefined()

    // Stale source with allowFallback: "Retry with Fallback"
    const retryFallbackBtn = wrapper.findAll('button').find(b => b.text().includes('Retry with Fallback'))
    expect(retryFallbackBtn).toBeDefined()

    // Rejected quality: "Retry Quality"
    const retryQualityBtn = wrapper.findAll('button').find(b => b.text().includes('Retry Quality'))
    expect(retryQualityBtn).toBeDefined()

    // 4. Verify failed rows are not in active section
    const activeSection = wrapper.find('.active-downloads-section')
    if (activeSection.exists()) {
      expect(activeSection.text()).not.toContain('Network Fail Track')
      expect(activeSection.text()).not.toContain('Stale Source Track')
    }
  })

  it('renders byte-level progress and throughput dynamically', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQueueItems
      if (command === 'get_queue_stats') return mockStats
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    // Emit byte progress with total_bytes
    emitMockEvent('syncify:download_progress', {
      queue_id: 1,
      track_id: 101,
      bytes_downloaded: 10 * 1024 * 1024,
      total_bytes: 20 * 1024 * 1024,
      percent: 50.0,
      instant_kbps: 2048.0,
      average_kbps: 1800.0,
      phase: 'downloading',
      terminal: false,
    })
    await flushPromises()

    const text = wrapper.text()
    expect(text).toContain('10.0 MB / 20.0 MB')
    expect(text).toContain('2.0 MB/s')
    expect(text).toContain('50%')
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

  it('renders indeterminate pulse bar and bytes when Content-Length is missing', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQueueItems
      if (command === 'get_queue_stats') return mockStats
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    // Emit byte progress with null total_bytes
    emitMockEvent('syncify:download_progress', {
      queue_id: 1,
      track_id: 101,
      bytes_downloaded: 4 * 1024 * 1024,
      total_bytes: null,
      percent: null,
      instant_kbps: 1024.0,
      average_kbps: 900.0,
      phase: 'downloading',
      terminal: false,
    })
    await flushPromises()

    const text = wrapper.text()
    expect(text).toContain('4.0 MB downloaded')
    expect(text).toContain('-- %')
    expect(text).not.toContain('45%') // Did not retain old percentage or invent a fake one

    const pulseBar = wrapper.find('.animate-pulse')
    expect(pulseBar.exists()).toBe(true)
  })

  it('S141: calculates global progress across total queue items separate from active streams', async () => {
    // 4 items total: 1 completed (100%), 1 downloading at 50%, 1 queued (0%), 1 failed (0%)
    // overall queue progress = ((1 * 100) + 50) / 4 = 37.5% -> 38%
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQueueItems
      if (command === 'get_queue_stats') return mockStats
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    // Top toolbar should display global queue progress
    expect(wrapper.text()).toContain('Queue:')
    expect(wrapper.text()).toContain('1/4 completed')
  })

  it('S141: displays preflight exclusions when items are skipped or deduplicated', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQueueItems
      if (command === 'get_queue_stats') return { ...mockStats, skipped: 5, deduplicated: 3 }
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    // Preflight exclusions badge is visible
    expect(wrapper.text()).toContain('8 excluded')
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

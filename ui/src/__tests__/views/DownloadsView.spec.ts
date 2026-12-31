/**
 * Unit tests for DownloadsView.vue
 * Tests virtual scrolling, live concurrency controls, throttling, and reactive filtering
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const confirmMock = vi.hoisted(() => vi.fn<(...args: unknown[]) => Promise<boolean>>())
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>()
  return { ...actual, confirm: confirmMock, confirmDestructive: confirmMock }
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
    const clear = wrapper.find('[data-testid="clear-completed"]')
    confirmMock.mockResolvedValue(false)
    await clear.trigger('click')
    await flushPromises()
    expect(confirmMock).toHaveBeenCalled()
    expect(invoke).not.toHaveBeenCalledWith('clear_queue', expect.anything())
    confirmMock.mockResolvedValue(true)
    await clear.trigger('click')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('clear_queue', { status: 'complete' })
    wrapper.unmount()
  })

  it('steps parallel downloads live, between 1 and 10', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQueueItems
      if (command === 'get_queue_stats') return mockStats
      if (command === 'get_worker_status') return { ...mockWorkerStatus, max_concurrent: 9 }
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    const more = wrapper.find('[data-testid="concurrency-more"]')
    await more.trigger('click')
    await flushPromises()

    expect(invoke).toHaveBeenCalledWith('set_max_concurrent_downloads', { max: 10 })
    expect(wrapper.find('[data-testid="concurrency-value"]').text()).toBe('10 parallel')
    expect(more.attributes('disabled')).toBeDefined()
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

    // Los contadores muestran el total real, no las 2 filas cargadas.
    const counts = wrapper.find('[data-testid="queue-counts"]').text()
    expect(counts).toMatch(new RegExp(`Queued:\\s*${(1200).toLocaleString()}`))
    expect(counts).toMatch(/Completed:\s*280/)
    expect(counts).toMatch(/Failed:\s*15/)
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
          failure_class: 'identity_conflict',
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
    const row = wrapper.find('.failed-item')
    expect(row.text()).toContain('No certain edition match')
    expect(row.text()).toContain('Search catalog')

    await row.trigger('click')
    const panel = wrapper.find('[data-testid="download-detail"]')
    expect(panel.text()).toContain('Stopped after a terminal failure')
    expect(panel.text()).not.toContain('99')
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
        failure_class: 'network_exhausted',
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
        failure_class: 'unavailable_from_provider',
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
        failure_class: 'auth_invalid',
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
        failure_class: 'rejected_quality',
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

    const rows = wrapper.findAll('.failed-item')
    expect(rows).toHaveLength(4)
    expect(rows[0].text()).toContain('Connection dropped')
    expect(rows[0].text()).toContain('Retry')
    expect(rows[1].text()).toContain('Removed from Tidal')
    expect(rows[1].text()).toContain('Search catalog')
    expect(rows[2].text()).toContain('Tidal sign-in expired')
    expect(rows[2].text()).toContain('Reconnect Tidal')
    expect(rows[3].text()).toContain('Not available in Lossless')
    expect(rows[3].text()).toContain('Download settings')

    // El texto crudo queda en el panel, no en la fila.
    expect(rows[0].text()).not.toContain('error decoding response body')
    await rows[0].trigger('click')
    const panel = wrapper.find('[data-testid="download-detail"]')
    expect(panel.text()).toContain('Every automatic retry failed.')
    expect(panel.find('[data-testid="detail-technical"]').text()).toContain('Qobuz download failed: error decoding response body')
    expect(panel.find('[data-testid="detail-technical"]').text()).toContain('stream timeout after 3 retries')
    await panel.find('[data-testid="detail-action-retry"]').trigger('click')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('retry_queue_item', expect.objectContaining({ queueId: 10 }))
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

  // #826: la píldora de velocidad cambia de texto con cada actualización; su
  // contenedor reserva el ancho (mínimo + cifras tabulares) para que el resto
  // de píldoras de la cabecera no se desplace.
  it('la píldora de velocidad reserva su ancho sea cual sea el valor mostrado', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQueueItems
      if (command === 'get_queue_stats') return mockStats
      if (command === 'get_worker_status') return mockWorkerStatus
    })

    vi.useFakeTimers()
    try {
      const wrapper = mount(DownloadsView)
      await flushPromises()

      const samples: Array<[number, string]> = [
        [8, '8 KB/s'],
        [980, '980 KB/s'],
        [2048, '2.0 MB/s'],
        [123_456, '120.6 MB/s'],
      ]
      const widthClasses = new Set<string>()
      for (const [kbps, expected] of samples) {
        emitMockEvent('syncify:download_progress', {
          queue_id: 1,
          track_id: 101,
          bytes_downloaded: 1024,
          total_bytes: 20 * 1024 * 1024,
          percent: 5.0,
          instant_kbps: kbps,
          average_kbps: kbps,
          phase: 'downloading',
          terminal: false,
        })
        await flushPromises()
        await vi.advanceTimersByTimeAsync(300)
        await flushPromises()

        const pill = wrapper.get('[data-testid="queue-speed"]')
        expect(pill.text()).toContain(expected)
        expect(pill.classes()).toContain('tabular-nums')
        widthClasses.add(pill.classes().filter(c => c.startsWith('min-w-')).join(' '))
      }
      // Mismo ancho mínimo en todos los valores, y existe: sin él la píldora
      // crece con el texto y empuja a las demás.
      expect([...widthClasses]).toEqual(['min-w-[14rem]'])
    } finally {
      vi.useRealTimers()
    }
  })

  // D-06: sin velocidad real no hay ETA inventada; con velocidad, sale de los
  // bytes que faltan de la pista (20 MB − 1 KB a 1 MB/s ≈ 20 s, sin cola).
  it('la ETA sale de la velocidad y los bytes reales, y sin velocidad muestra «—»', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return mockQueueItems.filter(item => item.status === 'downloading')
      if (command === 'get_queue_stats') return { ...mockStats, queued: 0 }
      if (command === 'get_worker_status') return mockWorkerStatus
    })
    const wrapper = mount(DownloadsView)
    await flushPromises()
    const pill = () => wrapper.find('[data-testid="queue-speed"]')
    expect(pill().text().endsWith('ETA —')).toBe(true)

    emitMockEvent('syncify:download_progress', {
      queue_id: 1, track_id: 101, bytes_downloaded: 1024, total_bytes: 20 * 1024 * 1024,
      percent: 5.0, instant_kbps: 1024, average_kbps: 1024, phase: 'downloading', terminal: false,
    })
    await vi.waitFor(() => expect(pill().text()).toMatch(/ETA 20s$/))
  })

  it('keeps a user cancellation as cancelled instead of failed', async () => {
    const cancelledCandidate = { ...mockQueueItems[0], id: 99, status: 'downloading' }
    mockInvoke((command) => {
      if (command === 'get_queue') return [cancelledCandidate]
      if (command === 'get_queue_stats') return { ...mockStats, failed: 0 }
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

    // ADR-0022: una cancelación no se contabiliza como fallo.
    expect(wrapper.findAll('.failed-item')).toHaveLength(0)
    expect(wrapper.find('.cancelled-item').text()).toContain('Cancelled')
  })

  it('renders a still indeterminate bar and bytes when Content-Length is missing', async () => {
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

    expect(wrapper.find('[data-testid="progress-indeterminate"]').exists()).toBe(true)
    // #770: ninguna animación por fila.
    expect(wrapper.find('.download-list [class*="animate-"]').exists()).toBe(false)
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
    return wrapper.find('[data-testid="clear-failed"]')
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

    await findClearAllButton(wrapper).trigger('click')
    await flushPromises()

    // El borrado es total: el diálogo y el aviso citan las 2 fallidas
    // existentes, aunque el filtro de búsqueda solo deje pasar una.
    expect(confirmMock.mock.calls[0]?.[0]).toContain('2 failed')
    const successToasts = useToast().toasts.value.filter(t => t.type === 'success')
    expect(successToasts.some(t => t.title.includes('Cleared 2 failed'))).toBe(true)
    expect(invoked.filter(c => c.command === 'clear_failed_downloads')).toHaveLength(1)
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

    expect(wrapper.text()).toContain('Corrupted Source')

    await findClearAllButton(wrapper).trigger('click')
    await flushPromises()

    expect(cleared).toBe(true)

    // Las fallidas desaparecen de la lista…
    expect(wrapper.findAll('.failed-item')).toHaveLength(0)
    expect(wrapper.text()).not.toContain('Corrupted Source')
    // …y ni completadas ni en curso ni encoladas se han borrado.
    expect(wrapper.text()).toContain('Finished Track 3')
    expect(wrapper.text()).toContain('Synchronize')
    expect(wrapper.text()).toContain('Mass Track 2')
    await wrapper.find('[data-testid="tab-failed"]').trigger('click')
    expect(wrapper.text()).toContain('No failed downloads')
  })

  it.each([
    ['fallo del backend', 'error'],
    ['petición en vuelo', 'pending'],
  ] as const)('clear all (%s): toasts and stays usable, or blocks both buttons while in flight', async (_label, mode) => {
    let releaseClear: (() => void) | undefined
    mockInvoke((command) => {
      if (command === 'get_queue') return failedItems
      if (command === 'get_queue_stats') return { ...mockStats, failed: 2 }
      if (command === 'get_worker_status') return mockWorkerStatus
      if (command === 'clear_failed_downloads') {
        if (mode === 'error') throw new Error('Database error: locked')
        return new Promise((resolve) => { releaseClear = () => resolve('Cleared 2 failed downloads') })
      }
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    const clearBtn = findClearAllButton(wrapper)
    await clearBtn.trigger('click')
    await flushPromises()

    if (mode === 'error') {
      const errorToasts = useToast().toasts.value.filter(t => t.type === 'error')
      expect(errorToasts.some(t => t.title.includes('Failed to clear failed downloads') && t.description?.includes('Database error: locked'))).toBe(true)
      // El estado ocupado se libera: el botón vuelve a estar operativo.
      expect(clearBtn.attributes('disabled')).toBeUndefined()
      return
    }

    // Mientras opera: botón deshabilitado (sin doble clic) y Retry All también.
    expect(clearBtn.attributes('disabled')).toBeDefined()
    const retryBtn = wrapper.find('[data-testid="retry-all-failed"]')
    expect(retryBtn.attributes('disabled')).toBeDefined()

    releaseClear?.()
    await flushPromises()
    expect(clearBtn.attributes('disabled')).toBeUndefined()
  })
})

describe('DownloadsView — rediseño (#766)', () => {
  const row = (id: number, status: string, extra: Record<string, unknown> = {}) => ({
    id,
    track_id: 100 + id,
    target_title: `Row ${id}`,
    target_artist: 'Artist',
    service_name: 'qobuz',
    status,
    progress_percent: 0,
    error_message: null,
    created_at: '2026-08-17T04:00:00Z',
    ...extra,
  })

  const rows = [
    row(1, 'queued', { job_id: 8, album: 'First Album' }),
    row(2, 'queued'),
    row(3, 'queued'),
    row(4, 'failed', { failure_class: 'timeout', job_id: 8 }),
    row(5, 'failed', { failure_class: 'auth_invalid' }),
  ]

  function install(overrides: (cmd: string) => unknown = () => undefined) {
    mockInvoke((command) => {
      const custom = overrides(command)
      if (custom !== undefined) return custom
      if (command === 'get_queue') return rows.map((r) => ({ ...r }))
      // El recuento es de toda la cola, no de la ventana cargada.
      if (command === 'get_queue_stats') {
        return { total: 45, queued: 3, downloading: 0, completed: 0, failed: 42, failure_classes: { timeout: 3, auth_invalid: 12, network_exhausted: 27 } }
      }
      if (command === 'get_worker_status') return mockWorkerStatus
      if (command === 'get_download_jobs') return [{ id: 8, kind: 'album', label: 'Album job', status: 'running', requestedCount: 2 }]
      return undefined
    })
  }

  async function mountView() {
    const wrapper = mount(DownloadsView)
    await flushPromises()
    return wrapper
  }

  const shownIds = (wrapper: ReturnType<typeof mount>) =>
    wrapper.findAll('.queue-row[data-testid]').map((r) => Number(r.attributes('data-testid')!.split('-').pop()))

  beforeEach(() => resetMocks())

  it('agrupa los fallos por causa, filtra y reintenta los de esa causa', async () => {
    install((command) => (command === 'retry_failed_by_class' ? 27 : undefined))
    const wrapper = await mountView()

    expect(wrapper.find('[data-testid="cause-auth"]').text()).toContain('12')
    expect(wrapper.find('[data-testid="retry-cause"]').text()).toContain('Retry network failures (27)')

    await wrapper.find('[data-testid="cause-timeout"]').trigger('click')
    await flushPromises()
    expect(shownIds(wrapper)).toEqual([4])
    expect(wrapper.find('[data-testid="retry-cause"]').text()).toContain('Retry these (3)')

    await wrapper.find('[data-testid="retry-cause"]').trigger('click')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('retry_failed_by_class', { classes: ['timeout'] })
    wrapper.unmount()
  })

  it('filtra por trabajo desde su fila', async () => {
    install()
    const wrapper = await mountView()

    await wrapper.find('[data-testid="job-select"]').trigger('click')
    expect(shownIds(wrapper)).toEqual([4, 1])
    await wrapper.find('[data-testid="job-select"]').trigger('click')
    expect(shownIds(wrapper)).toHaveLength(5)
    wrapper.unmount()
  })

  it('con la cola en pausa lo dice y «Resume» la reanuda', async () => {
    install((command) => (command === 'get_worker_status' ? { ...mockWorkerStatus, paused: true } : undefined))
    const wrapper = await mountView()

    await wrapper.find('[data-testid="queue-resume"]').trigger('click')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('resume_worker')
    expect(wrapper.find('[data-testid="queue-paused-banner"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('reordena la cola por id aunque la lista esté filtrada', async () => {
    install()
    const wrapper = await mountView()
    await wrapper.find('input[placeholder*="Filter queue"]').setValue('Row 3')
    await flushPromises()
    const third = wrapper.find('[data-testid="download-row-3"]')
    await third.trigger('dragstart')
    await wrapper.find('input[placeholder*="Filter queue"]').setValue('')
    await flushPromises()
    await wrapper.find('[data-testid="download-row-1"]').trigger('drop')
    await flushPromises()
    expect(invoke).toHaveBeenCalledWith('reorder_queue', expect.objectContaining({ queueIds: [3, 1, 2] }))
    wrapper.unmount()
  })

  it('una omisión en vivo no se queda como descarga activa', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') return [row(9, 'downloading')]
      if (command === 'get_worker_status') return mockWorkerStatus
      return undefined
    })
    const wrapper = await mountView()

    emitMockEvent('syncify:download_progress', { queue_id: 9, status: 'skipped', terminal: true, message: 'Only on a catalogue service' })
    await flushPromises()

    expect(wrapper.find('.download-item').exists()).toBe(false)
    expect(wrapper.find('.skipped-item').text()).toContain('Skipped')
    wrapper.unmount()
  })
})

describe('DownloadsView — server-side job, service, and failure filters', () => {
  interface QueueInvokeCall {
    statusFilter?: string
    limit?: number
    afterId?: number
    orderById?: boolean
    history?: {
      beforeId?: number
      search?: string
      jobId?: number
      service?: string
      failureClasses?: string[]
    }
  }

  const makeRow = (id: number, status: string, extra: Record<string, unknown> = {}) => ({
    id,
    track_id: 2000 + id,
    target_title: `Track ${id}`,
    target_artist: 'Artist',
    target_album: 'Album',
    service_name: 'qobuz',
    status,
    progress_percent: status === 'complete' ? 100 : 0,
    error_message: null,
    created_at: '2026-12-01T00:00:00Z',
    ...extra,
  })

  const pageOf = (topId: number, count: number, status: string, extra: Record<string, unknown> = {}) =>
    Array.from({ length: count }, (_, i) => makeRow(topId - i, status, extra))

  function installWindowedBackend(options: {
    completePage?: Record<string, unknown>[]
    failedPage?: Record<string, unknown>[]
    queuedPage?: Record<string, unknown>[]
    filteredRows?: (history: NonNullable<QueueInvokeCall['history']>) => Record<string, unknown>[]
    stats?: Record<string, unknown>
    jobs?: Record<string, unknown>[]
  }) {
    const calls: QueueInvokeCall[] = []
    mockInvoke((command, args) => {
      if (command === 'get_queue') {
        const a = (args ?? {}) as QueueInvokeCall
        calls.push(a)
        const h = a.history
        if (h && (h.search || h.jobId !== undefined || h.service || h.failureClasses)) {
          return options.filteredRows ? options.filteredRows(h) : []
        }
        if (a.statusFilter === 'complete') return h?.beforeId === undefined ? (options.completePage ?? []) : []
        if (a.statusFilter === 'failed') return h?.beforeId === undefined ? (options.failedPage ?? []) : []
        if (a.statusFilter === 'queued') return a.afterId === undefined ? (options.queuedPage ?? []) : []
        return []
      }
      if (command === 'get_queue_stats') {
        return {
          total: 3000,
          queued: 0,
          downloading: 0,
          completed: 2500,
          failed: 500,
          cancelled: 0,
          paused: 0,
          failure_classes: { timeout: 120, auth_invalid: 200, unknown: 180 },
          ...(options.stats ?? {}),
        }
      }
      if (command === 'get_worker_status') return mockWorkerStatus
      if (command === 'get_download_jobs') {
        return options.jobs ?? [
          { id: 42, kind: 'album', label: 'Jazz Classics', status: 'completed', requestedCount: 10 },
        ]
      }
      if (command === 'get_accounts') return []
      return undefined
    })
    return calls
  }

  beforeEach(() => {
    resetMocks()
  })

  it('issues one server-side get_queue call for jobFilter without backfill loops and drops filter-only rows on clear', async () => {
    const deepJobRow = makeRow(12, 'complete', { job_id: 42, target_title: 'Deep Job Track' })
    const calls = installWindowedBackend({
      completePage: pageOf(3000, 250, 'complete', { service_name: 'qobuz' }),
      filteredRows: (h) => (h.jobId === 42 ? [deepJobRow] : []),
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()
    expect(wrapper.find('[data-testid="show-more-complete"]').exists()).toBe(true)

    await wrapper.find('[data-testid="job-filter"]').setValue('42')
    await flushPromises()

    // Single bounded server-side query with jobId; zero cursor backfill calls.
    const filterCalls = calls.filter((c) => c.history?.jobId !== undefined)
    expect(filterCalls).toHaveLength(1)
    expect(filterCalls[0]).toMatchObject({ limit: 2000, history: { jobId: 42 } })
    expect(calls.filter((c) => c.history?.beforeId !== undefined)).toHaveLength(0)
    expect(calls.filter((c) => c.afterId !== undefined)).toHaveLength(0)

    // Deep row is rendered and history pagination footer is hidden while filtered.
    expect(wrapper.find('[data-testid="download-row-12"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="show-more-complete"]').exists()).toBe(false)

    // Clearing the job filter drops the filter-only row and restores pagination footer.
    const jobSelect = wrapper.find('[data-testid="job-filter"]')
    ;(jobSelect.element as HTMLSelectElement).selectedIndex = 0
    await jobSelect.trigger('change')
    await flushPromises()
    expect(wrapper.find('[data-testid="download-row-12"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="show-more-complete"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('issues one server-side get_queue call for serviceFilter, keeps serviceOptions stable, and avoids backfill loops', async () => {
    const deepTidalRow = makeRow(15, 'complete', { service_name: 'spotify', effective_service: 'tidal' })
    const baseline = [
      ...pageOf(3000, 249, 'complete', { service_name: 'qobuz' }),
      makeRow(2751, 'complete', { service_name: 'tidal' }),
    ]
    const calls = installWindowedBackend({
      completePage: baseline,
      filteredRows: (h) => (h.service === 'tidal' ? [deepTidalRow] : []),
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    await wrapper.find('[data-testid="service-filter"]').setValue('tidal')
    await flushPromises()

    const filterCalls = calls.filter((c) => c.history?.service !== undefined)
    expect(filterCalls).toHaveLength(1)
    expect(filterCalls[0]).toMatchObject({ limit: 2000, history: { service: 'tidal' } })
    expect(calls.filter((c) => c.history?.beforeId !== undefined)).toHaveLength(0)
    expect(wrapper.find('[data-testid="download-row-15"]').exists()).toBe(true)

    // Both qobuz and tidal remain selectable in the dropdown.
    const optionValues = wrapper.findAll('[data-testid="service-filter"] option').map((o) => o.attributes('value'))
    expect(optionValues).toEqual(['', 'qobuz', 'tidal'])
    wrapper.unmount()
  })

  it('issues one server-side get_queue call for causeFilter including unclassified failures without backfill loops', async () => {
    const deepNullFail = makeRow(7, 'failed', { failure_class: null })
    const calls = installWindowedBackend({
      failedPage: pageOf(3000, 250, 'failed', { failure_class: 'auth_invalid' }),
      filteredRows: (h) => (h.failureClasses?.includes('unknown') ? [deepNullFail] : []),
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()

    await wrapper.find('[data-testid="cause-other"]').trigger('click')
    await flushPromises()

    const filterCalls = calls.filter((c) => c.history?.failureClasses !== undefined)
    expect(filterCalls).toHaveLength(1)
    expect(filterCalls[0]?.limit).toBe(2000)
    expect(filterCalls[0]?.history?.failureClasses).toEqual(['unknown'])
    expect(calls.filter((c) => c.history?.beforeId !== undefined)).toHaveLength(0)
    expect(wrapper.find('[data-testid="download-row-7"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('combines search with jobFilter in one query and shows capped notice at SEARCH_LIMIT', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    try {
      const cappedRows = pageOf(2000, 2000, 'complete', { job_id: 42, target_title: 'Match Track' })
      const calls = installWindowedBackend({
        completePage: pageOf(5000, 250, 'complete', { job_id: 99 }),
        filteredRows: () => cappedRows,
      })

      const wrapper = mount(DownloadsView)
      await flushPromises()

      await wrapper.find('[data-testid="job-filter"]').setValue('42')
      await flushPromises()
      expect(wrapper.find('[data-testid="filter-capped-notice"]').exists()).toBe(true)
      expect(wrapper.find('[data-testid="filter-capped-notice"]').text()).toMatch(/2[,.]000/)

      await wrapper.find('input[placeholder*="Filter queue"]').setValue('Match')
      await vi.runAllTimersAsync()
      await flushPromises()

      const combinedCalls = calls.filter((c) => c.history?.jobId === 42 && c.history?.search === 'Match')
      expect(combinedCalls).toHaveLength(1)
      expect(calls.filter((c) => c.history?.beforeId !== undefined)).toHaveLength(0)
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('skips backend filter queries when relevant statuses are already exhausted in memory', async () => {
    const calls = installWindowedBackend({
      completePage: [makeRow(1, 'complete', { job_id: 42, service_name: 'qobuz' })],
      failedPage: [makeRow(2, 'failed', { failure_class: 'timeout' })],
      stats: { total: 2, queued: 0, downloading: 0, completed: 1, failed: 1, cancelled: 0 },
    })

    const wrapper = mount(DownloadsView)
    await flushPromises()
    const initialCalls = calls.length

    await wrapper.find('[data-testid="job-filter"]').setValue('42')
    await wrapper.find('[data-testid="service-filter"]').setValue('qobuz')
    await wrapper.find('[data-testid="cause-timeout"]').trigger('click')
    await flushPromises()

    expect(calls.length).toBe(initialCalls)
    wrapper.unmount()
  })
})

/**
 * DownloadsView vive en KeepAlive: sin estas reglas la cola, las tarjetas y los
 * jobs se quedaban con lo leído al primer montaje (prueba manual 2026-11-30).
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { defineComponent, h, KeepAlive, ref } from 'vue'
import DownloadsView from '../../views/DownloadsView.vue'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'

const queueItem = {
  id: 1,
  track_id: 101,
  target_title: 'Known',
  target_artist: 'Artist',
  target_album: 'Album',
  service_name: 'tidal',
  quality_preference: 'lossless',
  status: 'downloading',
  priority: 50,
  progress_percent: 10,
  error_message: null,
  created_at: '2026-11-30T00:00:00Z',
  started_at: '2026-11-30T00:00:01Z',
  completed_at: null,
}

const stats = { total: 1, queued: 0, downloading: 1, completed: 0, failed: 0, paused: 0 }
const worker = { running: true, paused: false, active_downloads: 1, max_concurrent: 2 }

const calls: string[] = []
const queueArgs: Array<Record<string, unknown> | undefined> = []

function installBackend() {
  calls.length = 0
  queueArgs.length = 0
  mockInvoke((command, args) => {
    calls.push(command)
    if (command === 'get_queue') queueArgs.push(args as Record<string, unknown> | undefined)
    if (command === 'get_queue') return [queueItem]
    if (command === 'get_queue_stats') return stats
    if (command === 'get_worker_status') return worker
    if (command === 'list_download_jobs') return []
    return undefined
  })
}

const count = (command: string) => calls.filter((c) => c === command).length

// #601: cada lectura completa de la cola son seis llamadas por estado
// (downloading, queued y reintentos completos; failed, complete y cancelled en
// ventana).
const FULL_READ_CALLS = 6

const Other = defineComponent({ name: 'OtherView', render: () => h('div', 'other') })

/** Host que reproduce el KeepAlive de App.vue alternando entre dos vistas. */
const Host = defineComponent({
  setup() {
    const showDownloads = ref(true)
    return { showDownloads }
  },
  render() {
    return h(KeepAlive, { include: ['DownloadsView'] }, [
      this.showDownloads ? h(DownloadsView) : h(Other),
    ])
  },
})

describe('DownloadsView freshness', () => {
  beforeEach(() => {
    resetMocks()
    installBackend()
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('re-reads the queue when it becomes visible again', async () => {
    const wrapper = mount(Host)
    await flushPromises()
    expect(count('get_queue')).toBe(FULL_READ_CALLS)

    ;(wrapper.vm as unknown as { showDownloads: boolean }).showDownloads = false
    await flushPromises()
    ;(wrapper.vm as unknown as { showDownloads: boolean }).showDownloads = true
    await flushPromises()

    // Volver a la vista sí relee todo: las cuatro llamadas por estado, sin afterId.
    expect(count('get_queue')).toBe(FULL_READ_CALLS * 2)
    expect(queueArgs.slice(FULL_READ_CALLS).every((args) => args?.afterId === undefined)).toBe(true)
    expect(count('get_queue_stats')).toBe(2)
    wrapper.unmount()
  })

  it.each([
    {
      name: 'progreso de fila nueva',
      emit: () => {
        emitMockEvent('syncify:download_progress', { queue_id: 99, status: 'downloading', percent: 5, phase: 'transfer' })
        emitMockEvent('syncify:download_progress', { queue_id: 98, status: 'downloading', percent: 5, phase: 'transfer' })
      },
      checkExtra: () => {
        // Dos filas desconocidas en ráfaga: una sola petición, y solo de filas nuevas.
        // El informe de la cola solo se calcula cuando se mira (D-07).
        expect(count('audit_download_queue')).toBe(0)
      },
    },
    {
      name: 'job terminal',
      emit: () => {
        emitMockEvent('syncify:download_job_progress', {
          job_id: 7, status: 'partial', total: 3, completed: 2, failed: 1, skipped: 0, terminal: true,
        })
      },
      checkExtra: () => {
        expect(count('get_queue_stats')).toBe(2)
      },
    },
  ])('reloads the queue when a job ends: $name', async ({ emit, checkExtra }) => {
    const wrapper = mount(DownloadsView)
    await flushPromises()
    expect(count('get_queue')).toBe(FULL_READ_CALLS)

    emit()
    await vi.runAllTimersAsync()
    await flushPromises()

    expect(count('get_queue')).toBe(FULL_READ_CALLS + 1)
    expect(queueArgs[FULL_READ_CALLS]?.afterId).toBe(1)
    checkExtra()
    wrapper.unmount()
  })

  it('refreshes the counters when a track finishes', async () => {
    const wrapper = mount(DownloadsView)
    await flushPromises()
    expect(count('get_queue_stats')).toBe(1)

    emitMockEvent('syncify:download_progress', { queue_id: 1, status: 'complete', percent: 100, terminal: true })
    await vi.runAllTimersAsync()
    await flushPromises()

    expect(count('get_queue_stats')).toBe(2)
    wrapper.unmount()
  })

  it('does not refetch for intermediate byte ticks of a known row', async () => {
    const wrapper = mount(DownloadsView)
    await flushPromises()

    emitMockEvent('syncify:download_progress', { queue_id: 1, status: 'downloading', percent: 40, phase: 'transfer' })
    await vi.runAllTimersAsync()
    await flushPromises()

    expect(count('get_queue')).toBe(FULL_READ_CALLS)
    expect(count('get_queue_stats')).toBe(1)
    wrapper.unmount()
  })

  it('defers work while hidden and catches up once on return', async () => {
    const wrapper = mount(Host)
    await flushPromises()
    ;(wrapper.vm as unknown as { showDownloads: boolean }).showDownloads = false
    await flushPromises()
    const before = count('get_queue')

    emitMockEvent('syncify:download_progress', { queue_id: 99, status: 'complete', percent: 100, terminal: true })
    emitMockEvent('syncify:download_progress', { queue_id: 1, status: 'complete', percent: 100, terminal: true })
    await vi.runAllTimersAsync()
    await flushPromises()
    expect(count('get_queue')).toBe(before)

    ;(wrapper.vm as unknown as { showDownloads: boolean }).showDownloads = true
    await flushPromises()
    await vi.runAllTimersAsync()
    await flushPromises()
    // Una sola puesta al día al volver: el lote completo de cuatro lecturas.
    expect(count('get_queue')).toBe(before + FULL_READ_CALLS)
    wrapper.unmount()
  })

  it('a row that fails while the reload is in flight does not come back as active', async () => {
    // Video del 2026-12-01: 16 «activas» con 3 hilos. La recarga de filas nuevas
    // salió antes de que fallaran y llegó después con la foto «downloading».
    let releaseNewRows: ((rows: unknown[]) => void) | null = null
    mockInvoke((command, args) => {
      calls.push(command)
      if (command === 'get_queue') {
        const after = (args as Record<string, unknown> | undefined)?.afterId
        if (after) return new Promise(resolve => { releaseNewRows = resolve })
        return [queueItem]
      }
      if (command === 'get_queue_stats') return stats
      if (command === 'get_worker_status') return worker
      if (command === 'list_download_jobs') return []
      return undefined
    })
    const wrapper = mount(DownloadsView)
    await flushPromises()

    emitMockEvent('syncify:download_progress', { queue_id: 7, status: 'downloading', percent: 0, phase: 'started' })
    await vi.runAllTimersAsync()
    await flushPromises()
    // La recarga está en vuelo; la fila falla antes de que vuelva.
    emitMockEvent('syncify:download_progress', {
      queue_id: 7, status: 'failed', terminal: true, message: 'HTTP 403',
    })
    await vi.runAllTimersAsync()
    releaseNewRows!([{ ...queueItem, id: 7, target_title: 'Late', status: 'downloading' }])
    await flushPromises()
    await vi.runAllTimersAsync()
    await flushPromises()

    expect(wrapper.text()).not.toMatch(/Late[\s\S]*Downloading/)
    const active = wrapper.findAll('[data-testid^="active-download-"]').map(w => w.attributes('data-testid'))
    expect(active).not.toContain('active-download-7')
    wrapper.unmount()
  })
})

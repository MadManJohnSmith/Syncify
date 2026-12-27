/**
 * #753: tirones en Downloads. Cada aviso de progreso repintaba la vista entera
 * una vez por descarga activa (y el caudal, en cada aviso, también en los que
 * el limitador descartaba) y reconstruía las listas de historial.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { defineComponent, h, KeepAlive, ref } from 'vue'
import DownloadsView from '../../views/DownloadsView.vue'
import * as downloadRowModule from '@/utils/downloadRow'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'

const row = (id: number, status: string) => ({
  id,
  track_id: 100 + id,
  target_title: `Track ${id}`,
  target_artist: 'Artist',
  target_album: 'Album',
  service_name: 'tidal',
  quality_preference: 'lossless',
  status,
  priority: 50,
  progress_percent: status === 'complete' ? 100 : 0,
  error_message: null,
  created_at: '2026-11-30T00:00:00Z',
  started_at: null,
  completed_at: null,
})

const ACTIVE = [row(1, 'downloading'), row(2, 'downloading'), row(3, 'downloading')]
const COMPLETED = Array.from({ length: 40 }, (_, i) => row(100 + i, 'complete'))

function installBackend() {
  mockInvoke((command, args) => {
    if (command === 'get_queue') {
      const statuses = (args as { statuses?: string[] } | undefined)?.statuses
      if (statuses?.includes('downloading')) return ACTIVE.map((r) => ({ ...r }))
      if (statuses?.includes('complete')) return COMPLETED.map((r) => ({ ...r }))
      return []
    }
    if (command === 'get_queue_stats') {
      return { total: 43, queued: 0, downloading: 3, completed: 40, failed: 0, paused: 0 }
    }
    if (command === 'get_worker_status') {
      return { running: true, paused: false, active_downloads: 3, max_concurrent: 3 }
    }
    if (command === 'list_download_jobs') return []
    return undefined
  })
}

/** Un segundo de descarga: 3 pistas a 4 avisos por segundo, escalonadas. */
async function oneSecondOfProgress(startPercent: number) {
  for (let tick = 0; tick < 4; tick += 1) {
    for (const id of [1, 2, 3]) {
      emitMockEvent('syncify:download_progress', {
        queue_id: id,
        status: 'downloading',
        percent: startPercent + tick + id / 10,
        bytes_downloaded: (startPercent + tick) * 1000,
        total_bytes: 100_000,
        instant_kbps: 2000 + tick * 10 + id,
        phase: 'downloading',
      })
      await vi.advanceTimersByTimeAsync(85) // cada pista, cada 255 ms
    }
  }
}

describe('DownloadsView: renders por aviso de progreso (#753)', () => {
  let updates = 0
  const countUpdates = {
    updated(this: { $options: { name?: string } }) {
      if (this.$options.name === 'DownloadsView') updates += 1
    },
  }

  async function mountView() {
    const wrapper = mount(DownloadsView, { global: { mixins: [countUpdates] } })
    await flushPromises()
    return wrapper
  }

  beforeEach(() => {
    resetMocks()
    installBackend()
    vi.useFakeTimers()
    updates = 0
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('repinta como mucho 4 veces por segundo con 3 descargas a la vez', async () => {
    const wrapper = await mountView()
    // El primer aviso de cada pista abre fase; se mide en régimen.
    await oneSecondOfProgress(10)
    updates = 0

    await oneSecondOfProgress(20)
    await vi.advanceTimersByTimeAsync(300)
    await flushPromises()

    expect(updates).toBeGreaterThan(0)
    expect(updates).toBeLessThanOrEqual(5)
    // El último valor de cada pista acaba pintado: agrupar no pierde datos.
    const text = wrapper.text()
    for (const id of [1, 2, 3]) expect(text).toContain(`${Math.round(23 + id / 10)}%`)
  })

  it('oculta (KeepAlive) no repinta y al volver enseña lo último', async () => {
    const visible = ref(true)
    const Host = defineComponent({
      render: () => h(KeepAlive, null, [visible.value ? h(DownloadsView) : h('div')]),
    })
    const wrapper = mount(Host, { global: { mixins: [countUpdates] } })
    await flushPromises()
    visible.value = false
    await flushPromises()
    updates = 0

    await oneSecondOfProgress(10)
    emitMockEvent('syncify:download_job_progress', {
      job_id: 7, label: 'Job', status: 'running', total: 3, completed: 1, failed: 0, skipped: 0,
      queued: 2, downloading: 0, cancelled: 0, percent: 33, terminal: false,
    })
    await vi.advanceTimersByTimeAsync(2000)
    await flushPromises()
    expect(updates).toBe(0)

    visible.value = true
    await flushPromises()
    expect(wrapper.findAll('.download-item').length).toBe(3)
  })

  it('un final de pista se pinta sin esperar a la ventana', async () => {
    const wrapper = await mountView()
    await oneSecondOfProgress(10)

    emitMockEvent('syncify:download_progress', { queue_id: 2, status: 'failed', terminal: true, message: 'boom' })
    await flushPromises()

    expect(wrapper.findAll('.download-item').length).toBeLessThanOrEqual(2)
    expect(wrapper.find('.failed-item').exists()).toBe(true)
  })

  it('los eventos de progreso en régimen no recalculan filtros estructurales de la cola', async () => {
    const wrapper = await mountView()
    // Cambiar a la pestaña Queued (vacía): visibleItems queda vacío, así que
    // cualquier llamada a rowStatus durante eventos de progreso en régimen solo
    // podría venir de computeds estructurales (activeDownloads, queuedItemsRaw,
    // completedItemsRaw, failedItemsRaw, cancelledItemsRaw, listItems).
    await wrapper.find('[data-testid="tab-queued"]').trigger('click')
    await flushPromises()

    const rowStatusSpy = vi.spyOn(downloadRowModule, 'rowStatus')
    rowStatusSpy.mockClear()

    await oneSecondOfProgress(15)
    await vi.advanceTimersByTimeAsync(300)
    await flushPromises()

    // Cero recálculos estructurales durante progreso en régimen.
    expect(rowStatusSpy).toHaveBeenCalledTimes(0)

    // Al llegar una transición de estado terminal, structureTick dispara inmediatamente.
    emitMockEvent('syncify:download_progress', {
      queue_id: 1,
      status: 'completed',
      percent: 100,
      terminal: true,
    })
    await flushPromises()

    expect(rowStatusSpy.mock.calls.length).toBeGreaterThan(0)
    rowStatusSpy.mockRestore()
    wrapper.unmount()
  })
})

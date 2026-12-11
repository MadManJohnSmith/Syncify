/**
 * #736 / #737: «Completed» dice lo que hay en el fichero entregado y quién lo
 * entregó, no lo que se pidió.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import DownloadsView from '@/views/DownloadsView.vue'
import { TauriEvents } from '@/api/tauri'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'

const base = {
  track_id: 101,
  target_title: 'Delivered Track',
  target_artist: 'Artist',
  quality_preference: 'hires',
  requested_quality: 'lossless',
  priority: 50,
  error_message: null,
  created_at: '2026-08-20T10:00:00Z',
  started_at: null,
  completed_at: null,
}

function mockQueue(rows: () => unknown[]) {
  mockInvoke((command, args) => {
    if (command === 'get_queue') {
      const status = args?.status as string | undefined
      return (rows() as Array<{ id: number; status: string }>).filter(
        row => (!status || row.status === status) && row.id > ((args?.afterId as number) ?? 0),
      )
    }
    if (command === 'get_queue_stats') return { total: 1, completed: 1 }
    if (command === 'get_worker_status') return {}
    return []
  })
}

describe('Downloads: calidad y fuente entregadas', () => {
  beforeEach(() => resetMocks())

  it('does not relabel a FLAC shortfall as AAC', async () => {
    mockQueue(() => [{
      ...base,
      id: 1,
      status: 'complete',
      progress_percent: 100,
      effective_service: 'qobuz',
      effective_quality: 'FLAC 16-bit / 44.1kHz',
      effective_format: 'FLAC',
      quality_decision: 'CompletedWithQualityShortfall',
      quality_fallback_used: 1,
    }])
    const wrapper = mount(DownloadsView)
    await flushPromises()

    const completed = wrapper.find('.completed-section').text()
    expect(completed).toContain('Downloaded FLAC 16-bit / 44.1kHz')
    expect(completed).not.toContain('AAC')
  })

  it('re-reads the row when it completes and shows the verified file', async () => {
    let row: Record<string, unknown> = {
      ...base,
      id: 7,
      status: 'downloading',
      progress_percent: 40,
      // Etiqueta despachada: lo pedido, todavía no lo entregado.
      effective_quality: 'HI_RES_LOSSLESS',
    }
    mockQueue(() => [row])
    const wrapper = mount(DownloadsView)
    await flushPromises()
    expect(wrapper.text()).not.toContain('Delivered: Hi-Res Lossless')

    row = {
      ...row,
      status: 'complete',
      progress_percent: 100,
      effective_service: 'tidal',
      effective_quality: 'FLAC 24-bit / 96.0kHz',
      effective_format: 'FLAC',
    }
    emitMockEvent(TauriEvents.DOWNLOAD_PROGRESS, { queue_id: 7, status: 'complete', terminal: true, percent: 100 })
    await vi.waitFor(() => {
      const completed = wrapper.find('.completed-section').text()
      expect(completed).toContain('Downloaded FLAC 24-bit / 96.0kHz')
      expect(completed.toLowerCase()).toContain('tidal')
      expect(completed).not.toContain('Unknown')
    })
  })

  it('does not invent a bit depth when nothing verified is known', async () => {
    mockQueue(() => [{ ...base, id: 3, status: 'complete', progress_percent: 100, effective_service: 'qobuz' }])
    const wrapper = mount(DownloadsView)
    await flushPromises()

    expect(wrapper.find('.completed-section').text()).not.toContain('16-bit')
  })
})

/**
 * #736 / #737: «Completed» dice lo que hay en el fichero entregado y quién lo
 * entregó, no lo que se pidió.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import DownloadsView from '@/views/DownloadsView.vue'
import { TauriEvents } from '@/api/tauri'
import { ICONS } from '@/design/icons'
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

    const completed = wrapper.find('.completed-item').text()
    expect(completed).toContain('FLAC 16-bit / 44.1kHz')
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
      const completed = wrapper.find('.completed-item').text()
      expect(completed).toContain('FLAC 24-bit / 96.0kHz')
      expect(completed.toLowerCase()).toContain('tidal')
      expect(completed).not.toContain('Unknown')
    })
  })

  it('does not invent a bit depth when nothing verified is known', async () => {
    mockQueue(() => [{ ...base, id: 3, status: 'complete', progress_percent: 100, effective_service: 'qobuz' }])
    const wrapper = mount(DownloadsView)
    await flushPromises()

    expect(wrapper.find('.completed-item').text()).not.toContain('16-bit')
  })

  it('pairs downgraded delivered badges with a warning icon and accessible downgrade announcement', async () => {
    mockQueue(() => [
      {
        ...base,
        id: 10,
        status: 'complete',
        progress_percent: 100,
        effective_service: 'qobuz',
        effective_quality: 'FLAC 16-bit / 44.1kHz',
        effective_format: 'FLAC',
        quality_decision: 'CompletedWithQualityShortfall',
        quality_fallback_used: 1,
      },
      {
        ...base,
        id: 11,
        target_title: 'Exact Track',
        status: 'complete',
        progress_percent: 100,
        effective_service: 'tidal',
        effective_quality: 'FLAC 24-bit / 96.0kHz',
        effective_format: 'FLAC',
        quality_decision: 'CompletedExactQuality',
        quality_fallback_used: 0,
      },
    ])
    const wrapper = mount(DownloadsView)
    await flushPromises()

    const rows = wrapper.findAll('.completed-item')
    expect(rows).toHaveLength(2)

    const downgradedRow = rows[0]
    const downgradedBadge = downgradedRow.get('[data-testid="delivered-badge"]')
    expect(downgradedBadge.classes().includes('app-badge')).toBe(true)
    expect(downgradedBadge.classes().includes('app-badge--warn')).toBe(true)
    expect(downgradedBadge.get('.app-icon').text()).toBe(ICONS.status.warning)
    expect(downgradedBadge.get('.app-icon').attributes('aria-hidden')).toBe('true')
    expect(downgradedBadge.get('.sr-only').text()).toMatch(/below requested quality/)
    expect(downgradedRow.get('.col-delivered').attributes('title')).toMatch(/below requested quality/)
    expect(downgradedRow.attributes('aria-label')).toMatch(/Delivered FLAC 16-bit \/ 44\.1kHz, below requested quality/)

    const exactRow = rows[1]
    const exactBadge = exactRow.get('[data-testid="delivered-badge"]')
    expect(exactBadge.find('.app-icon').exists()).toBe(false)
    expect(exactRow.attributes('aria-label')).not.toMatch(/below requested quality/)
  })
})

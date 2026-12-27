/**
 * D-08: una descarga en curso se puede cancelar desde el panel de detalle;
 * una terminada no ofrece Cancel.
 */
import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import DownloadDetailPanel from '@/components/DownloadDetailPanel.vue'
import { toDownloadRow, type EnrichedQueueItem } from '@/utils/downloadRow'

const context = { accountLabel: () => 'Qobuz', throughputKbps: 0, paused: false }

function panel(status: 'downloading' | 'complete' | 'failed', extra: Partial<EnrichedQueueItem> = {}) {
  const item = { id: 5, track_id: 9, status, title: 'Song', artist: 'Artist', instant_kbps: 0, ...extra } as unknown as EnrichedQueueItem
  return mount(DownloadDetailPanel, { props: { row: toDownloadRow(item, status, context), item, jobLabel: '' } })
}

describe('DownloadDetailPanel', () => {
  it('una descarga en curso ofrece Cancel download y lo emite', async () => {
    const wrapper = panel('downloading')
    await wrapper.find('[data-testid="detail-cancel"]').trigger('click')
    expect(wrapper.emitted('cancel')).toHaveLength(1)
  })

  it('una descarga terminada no ofrece Cancel', () => {
    expect(panel('complete').find('[data-testid="detail-cancel"]').exists()).toBe(false)
  })

  it('muestra la causa estructurada en What happened y mantiene Technical detail plegado por defecto', async () => {
    const wrapper = panel('failed', {
      failure_class: 'delivery_verification_failed',
      error_message: 'DeliveryVerificationFailed: isrc mismatch; duration out of tolerance',
      failure_detail: {
        kind: 'delivery_verification',
        summary: 'The downloaded file failed multiple verification checks.',
        reasons: [
          "The track's recording code (ISRC) does not match your library entry.",
          'Track duration mismatch (downloaded 180.0s vs expected 215.5s).',
        ],
      },
    })

    expect(wrapper.find('[data-testid="detail-failure-what"]').text()).toBe(
      'The downloaded file failed multiple verification checks.',
    )
    const reasons = wrapper.findAll('[data-testid="detail-failure-reasons"] li').map((li) => li.text())
    expect(reasons).toEqual([
      "The track's recording code (ISRC) does not match your library entry.",
      'Track duration mismatch (downloaded 180.0s vs expected 215.5s).',
    ])

    const disclosure = wrapper.find('[data-testid="detail-technical-disclosure"]').element as HTMLDetailsElement
    expect(disclosure.open).toBe(false)
    expect(wrapper.find('[data-testid="detail-copy-report"]').exists()).toBe(true)

    await wrapper.find('[data-testid="detail-copy-report"]').trigger('click')
    expect(wrapper.emitted('copy')).toHaveLength(1)
  })

  it('renderiza el fallback claro para filas legacy sin failure_detail', () => {
    const wrapper = panel('failed', {
      failure_class: 'database_failed',
      error_message: 'SQLITE_FULL: database or disk is full',
      failure_detail: null,
    })

    expect(wrapper.find('[data-testid="detail-failure-what"]').text()).toBe(
      'Syncify could not write this download to its library database.',
    )
    expect(wrapper.find('[data-testid="detail-failure-reasons"]').exists()).toBe(false)
    const disclosure = wrapper.find('[data-testid="detail-technical-disclosure"]').element as HTMLDetailsElement
    expect(disclosure.open).toBe(false)
  })
})

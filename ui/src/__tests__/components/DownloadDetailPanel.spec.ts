/**
 * D-08: una descarga en curso se puede cancelar desde el panel de detalle;
 * una terminada no ofrece Cancel.
 */
import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import DownloadDetailPanel from '@/components/DownloadDetailPanel.vue'
import { toDownloadRow, type EnrichedQueueItem } from '@/utils/downloadRow'

const context = { accountLabel: () => 'Qobuz', throughputKbps: 0, paused: false }

function panel(status: 'downloading' | 'complete') {
  const item = { id: 5, track_id: 9, status, title: 'Song', artist: 'Artist', instant_kbps: 0 } as unknown as EnrichedQueueItem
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
})

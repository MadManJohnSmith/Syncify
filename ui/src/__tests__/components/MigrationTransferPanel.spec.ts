/**
 * M-16: el resumen final separa lo que se añadió de lo que ya estaba en el
 * destino; antes todo contaba como «Successfully transferred».
 */
import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import MigrationTransferPanel from '@/components/MigrationTransferPanel.vue'

const progress = {
  current: 6, total: 6, percent: 100, transferred: 2, preexisting: 3, failed: 1, skipped: 0,
  currentAction: '', currentKind: '', eta: '', speed: '—',
}

describe('MigrationTransferPanel', () => {
  it('cuenta aparte lo añadido y lo que ya estaba', () => {
    const wrapper = mount(MigrationTransferPanel, {
      props: { started: true, complete: true, starting: false, error: null, progress, activityLog: [], readyDescription: '' },
    })
    expect(wrapper.find('[data-testid="complete-transferred"]').text()).toBe('2 tracks')
    expect(wrapper.find('[data-testid="complete-preexisting"]').text()).toBe('3 tracks')
  })
})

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
    expect(wrapper.find('[data-testid="complete-transferred"]').text()).toBe('2 items')
    expect(wrapper.find('[data-testid="complete-preexisting"]').text()).toBe('3 items')
  })

  const complete = (overrides: Record<string, unknown>) =>
    mount(MigrationTransferPanel, {
      props: { started: true, complete: true, starting: false, progress: { ...progress, ...overrides }, activityLog: [], readyDescription: '' },
    })

  it.each([
    ['all failed', { transferred: 0, preexisting: 0, failed: 6 }, 'Transfer failed'],
    ['job failed', { failed: 0, status: 'failed' }, 'Transfer failed'],
    ['cancelled', { failed: 0, status: 'cancelled' }, 'Transfer cancelled'],
    ['some failed', {}, 'Transfer finished with errors'],
    ['all skipped', { transferred: 0, preexisting: 0, failed: 0, skipped: 6 }, 'Nothing was transferred'],
  ])('M-19: %s is not celebrated', (_name, overrides, title) => {
    const wrapper = complete(overrides)
    expect(wrapper.find('[data-testid="transfer-outcome-title"]').text()).toBe(title)
    expect(wrapper.find('[data-testid="transfer-confetti"]').exists()).toBe(false)
  })

  it('M-19: a clean run is celebrated and opens details without a failed list', async () => {
    const wrapper = complete({ failed: 0 })
    expect(wrapper.find('[data-testid="transfer-outcome-title"]').text()).toBe('Transfer complete!')
    expect(wrapper.find('[data-testid="transfer-confetti"]').exists()).toBe(true)
    await wrapper.find('[data-testid="view-job-details"]').trigger('click')
    expect(wrapper.emitted('view-details')).toEqual([[false]])
  })

  it('shows inline breakdown error banner and emits retry-breakdown when clicked', async () => {
    const wrapper = mount(MigrationTransferPanel, {
      props: {
        started: true,
        complete: true,
        starting: false,
        progress: { ...progress, failed: 0 },
        activityLog: [],
        readyDescription: '',
        breakdown: {},
        breakdownError: 'Could not read migration items',
      },
    })
    expect(wrapper.find('[data-testid="complete-breakdown"]').exists()).toBe(false)
    const errorBanner = wrapper.find('[data-testid="complete-breakdown-error"]')
    expect(errorBanner.exists()).toBe(true)
    expect(errorBanner.text()).toContain('Could not read migration items')
    await wrapper.find('[data-testid="retry-transfer-breakdown"]').trigger('click')
    expect(wrapper.emitted('retry-breakdown')).toHaveLength(1)
  })
})

/**
 * #885: Run Diagnostics y Vacuum Database se deshabilitan mientras corren, así
 * que un doble clic no lanza dos pasadas.
 */
import { describe, it, expect, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import SettingsAdvanced from '@/views/settings/SettingsAdvanced.vue'
import { mockInvoke } from '../setup'

vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>()
  return {
    ...actual,
    confirm: vi.fn(async () => true),
    confirmDestructive: vi.fn(async () => true),
    alert: vi.fn(async () => undefined),
  }
})

describe('SettingsAdvanced busy states', () => {
  it('runs diagnostics once and vacuums once while each is in progress', async () => {
    let finishDiag: (value: unknown) => void = () => {}
    let finishVacuum: (value: unknown) => void = () => {}
    const calls: string[] = []
    mockInvoke((cmd) => {
      if (cmd === 'run_diagnostics') { calls.push(cmd); return new Promise((resolve) => { finishDiag = resolve }) }
      if (cmd === 'vacuum_database') { calls.push(cmd); return new Promise((resolve) => { finishVacuum = resolve }) }
      return null
    })
    const wrapper = mount(SettingsAdvanced)
    await flushPromises()

    const diag = wrapper.get('[data-testid="run-diagnostics"]')
    await diag.trigger('click')
    await diag.trigger('click')
    await flushPromises()
    expect(diag.attributes('disabled')).toBeDefined()
    expect(diag.text()).toBe('Running diagnostics…')

    const vacuum = wrapper.get('[data-testid="vacuum-database"]')
    await vacuum.trigger('click')
    await flushPromises()
    expect(vacuum.attributes('disabled')).toBeDefined()
    expect(vacuum.text()).toBe('Vacuuming…')

    finishDiag({})
    finishVacuum(null)
    await flushPromises()
    expect(calls.filter(c => c === 'run_diagnostics')).toHaveLength(1)
    expect(calls.filter(c => c === 'vacuum_database')).toHaveLength(1)
    expect(vacuum.text()).toBe('Vacuum Database')
  })

  it('renders a collapsible Library Repairs section that launches all four repair modals', async () => {
    mockInvoke(() => null)
    const wrapper = mount(SettingsAdvanced, {
      global: {
        stubs: {
          TidalRepairReviewModal: { name: 'TidalRepairReviewModal', props: ['modelValue'], template: '<div data-testid="modal-tidal" :data-open="String(modelValue)" />' },
          DisambiguationRepairReviewModal: { name: 'DisambiguationRepairReviewModal', props: ['modelValue'], template: '<div data-testid="modal-disambiguation" :data-open="String(modelValue)" />' },
          UuidRenameRevertModal: { name: 'UuidRenameRevertModal', props: ['modelValue'], template: '<div data-testid="modal-uuid" :data-open="String(modelValue)" />' },
          RepairHistoryModal: { name: 'RepairHistoryModal', props: ['modelValue'], template: '<div data-testid="modal-history" :data-open="String(modelValue)" />' },
          UserReportsModal: true,
        },
      },
    })
    await flushPromises()

    const toggle = wrapper.get('[data-testid="advanced-library-repairs-toggle"]')
    expect(toggle.attributes('aria-expanded')).toBe('false')
    expect(wrapper.find('[data-testid="advanced-library-repairs-body"]').exists()).toBe(false)

    await toggle.trigger('click')
    expect(toggle.attributes('aria-expanded')).toBe('true')
    expect(wrapper.find('[data-testid="advanced-library-repairs-body"]').exists()).toBe(true)

    await wrapper.get('[data-testid="advanced-open-repair-history"]').trigger('click')
    expect(wrapper.get('[data-testid="modal-history"]').attributes('data-open')).toBe('true')

    await wrapper.get('[data-testid="advanced-open-tidal-repair"]').trigger('click')
    expect(wrapper.get('[data-testid="modal-tidal"]').attributes('data-open')).toBe('true')

    await wrapper.get('[data-testid="advanced-open-disambiguation-repair"]').trigger('click')
    expect(wrapper.get('[data-testid="modal-disambiguation"]').attributes('data-open')).toBe('true')

    await wrapper.get('[data-testid="advanced-open-uuid-revert"]').trigger('click')
    expect(wrapper.get('[data-testid="modal-uuid"]').attributes('data-open')).toBe('true')

    wrapper.unmount()
  })

  it('renders Reset current tab and isolates Reset Database inside Danger Zone', async () => {
    const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = []
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args })
      if (cmd === 'reset_database') return 'Library reset'
      return null
    })
    const wrapper = mount(SettingsAdvanced)
    await flushPromises()

    const resetTabBtn = wrapper.get('[data-testid="reset-advanced-settings"]')
    expect(resetTabBtn.text()).toBe('Reset current tab')
    await resetTabBtn.trigger('click')
    await flushPromises()
    expect(calls.some(c => c.cmd === 'reset_to_defaults' && c.args?.settingsType === 'advanced')).toBe(true)

    const dangerZone = wrapper.get('[data-testid="advanced-danger-zone"]')
    const resetDbBtn = dangerZone.get('[data-testid="reset-database"]')
    expect(resetDbBtn.text()).toBe('Reset Database')
    await resetDbBtn.trigger('click')
    await flushPromises()
    expect(calls.some(c => c.cmd === 'reset_database')).toBe(true)

    wrapper.unmount()
  })
})

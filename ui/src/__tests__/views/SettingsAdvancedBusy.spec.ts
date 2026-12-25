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
  return { ...actual, confirm: vi.fn(async () => true) }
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
})

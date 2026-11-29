/**
 * SettingsComposition.spec.ts (WK03b, #434)
 *
 * The Settings panel must expose the three composition modes, persist the
 * selected one through the API wrapper, and warn about a restart only when the
 * stored mode differs from the one this process is running with.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import SettingsComposition from '@/views/settings/SettingsComposition.vue'

describe('SettingsComposition', () => {
  let stored: 'compatible' | 'auto' | 'accelerated'
  let calls: Array<{ cmd: string; args?: Record<string, unknown> }>

  beforeEach(() => {
    resetMocks()
    stored = 'compatible'
    calls = []
    mockInvoke((cmd, args) => {
      calls.push({ cmd, args })
      if (cmd === 'get_composition_mode') return stored
      if (cmd === 'set_composition_mode') {
        stored = (args?.mode as typeof stored) ?? stored
        return stored
      }
      return null
    })
  })

  it('shows the three modes and the stored preference without a restart notice', async () => {
    const wrapper = mount(SettingsComposition)
    await flushPromises()

    expect(wrapper.get('[data-testid="composition-mode-compatible"]').text()).toContain('Compatible')
    expect(wrapper.get('[data-testid="composition-mode-auto"]').text()).toContain('Automatic')
    expect(wrapper.get('[data-testid="composition-mode-accelerated"]').text()).toContain('Accelerated')
    expect(wrapper.get('[data-testid="composition-current-mode"]').text()).toContain('Compatible')
    expect(wrapper.find('[data-testid="composition-restart-notice"]').exists()).toBe(false)
    expect(
      (wrapper.get('[data-testid="composition-mode-input-compatible"]').element as HTMLInputElement).checked,
    ).toBe(true)
  })

  it('persists a new mode through the wrapper and asks for a restart', async () => {
    const wrapper = mount(SettingsComposition)
    await flushPromises()

    await wrapper.get('[data-testid="composition-mode-input-auto"]').setValue(true)
    await wrapper.get('[data-testid="save-composition-mode"]').trigger('click')
    await flushPromises()

    const save = calls.find(c => c.cmd === 'set_composition_mode')
    expect(save?.args).toEqual({ mode: 'auto' })
    expect(stored).toBe('auto')
    expect(wrapper.get('[data-testid="composition-current-mode"]').text()).toContain('Automatic')
    expect(wrapper.get('[data-testid="composition-restart-notice"]').text()).toContain('Restart Syncify')
  })

  it('hides the restart notice when the saved mode returns to the running one', async () => {
    const wrapper = mount(SettingsComposition)
    await flushPromises()

    await wrapper.get('[data-testid="composition-mode-input-auto"]').setValue(true)
    await wrapper.get('[data-testid="save-composition-mode"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="composition-restart-notice"]').exists()).toBe(true)

    await wrapper.get('[data-testid="composition-mode-input-compatible"]').setValue(true)
    await wrapper.get('[data-testid="save-composition-mode"]').trigger('click')
    await flushPromises()

    expect(stored).toBe('compatible')
    expect(wrapper.find('[data-testid="composition-restart-notice"]').exists()).toBe(false)
    expect(wrapper.get('[data-testid="composition-saved-note"]').text()).toContain('Mode saved')
  })

  it('does not offer saving when the selection already matches the stored mode', async () => {
    const wrapper = mount(SettingsComposition)
    await flushPromises()

    const save = wrapper.get('[data-testid="save-composition-mode"]')
    expect((save.element as HTMLButtonElement).disabled).toBe(true)

    await wrapper.get('[data-testid="composition-mode-input-accelerated"]').setValue(true)
    expect((save.element as HTMLButtonElement).disabled).toBe(false)
  })

  it('reports a load failure instead of silently showing a default', async () => {
    mockInvoke(cmd => {
      if (cmd === 'get_composition_mode') throw new Error('DB locked')
      return null
    })

    const wrapper = mount(SettingsComposition)
    await flushPromises()

    expect(wrapper.get('[data-testid="composition-error"]').text()).toContain('DB locked')
  })

  it('reports a save failure and keeps the stored mode unchanged', async () => {
    mockInvoke(cmd => {
      if (cmd === 'get_composition_mode') return 'compatible'
      if (cmd === 'set_composition_mode') throw new Error('disk full')
      return null
    })

    const wrapper = mount(SettingsComposition)
    await flushPromises()

    await wrapper.get('[data-testid="composition-mode-input-auto"]').setValue(true)
    await wrapper.get('[data-testid="save-composition-mode"]').trigger('click')
    await flushPromises()

    expect(wrapper.get('[data-testid="composition-error"]').text()).toContain('disk full')
    expect(wrapper.get('[data-testid="composition-current-mode"]').text()).toContain('Compatible')
    expect(wrapper.find('[data-testid="composition-restart-notice"]').exists()).toBe(false)
  })
})

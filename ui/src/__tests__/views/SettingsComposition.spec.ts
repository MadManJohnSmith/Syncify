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

  it('reports a load failure instead of silently showing a default', async () => {
    mockInvoke(cmd => {
      if (cmd === 'get_composition_mode') throw new Error('DB locked')
      return null
    })

    const wrapper = mount(SettingsComposition)
    await flushPromises()

    expect(wrapper.get('[data-testid="composition-error"]').text()).toContain('DB locked')
  })

  it('#758: choosing a mode saves it right away, with no extra Save button', async () => {
    const wrapper = mount(SettingsComposition)
    await flushPromises()
    expect(wrapper.find('[data-testid="save-composition-mode"]').exists()).toBe(false)
    expect(wrapper.findAll('button')).toHaveLength(0)

    await wrapper.get('[data-testid="composition-mode-input-accelerated"]').setValue(true)
    await flushPromises()

    expect(calls.filter(c => c.cmd === 'set_composition_mode')).toEqual([
      { cmd: 'set_composition_mode', args: { mode: 'accelerated' } },
    ])
    expect(stored).toBe('accelerated')
    expect(wrapper.find('[data-testid="composition-restart-notice"]').exists()).toBe(true)
  })

  it('#758: a failed save reports the error and keeps the stored mode', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_composition_mode') return 'compatible'
      if (cmd === 'set_composition_mode') throw new Error('disk full')
      return null
    })
    const wrapper = mount(SettingsComposition)
    await flushPromises()
    await wrapper.get('[data-testid="composition-mode-input-auto"]').setValue(true)
    await flushPromises()
    expect(wrapper.get('[data-testid="composition-error"]').text()).toContain('disk full')
    expect(wrapper.get('[data-testid="composition-current-mode"]').text()).toContain('Compatible')
  })
})

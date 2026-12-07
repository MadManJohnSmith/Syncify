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
})

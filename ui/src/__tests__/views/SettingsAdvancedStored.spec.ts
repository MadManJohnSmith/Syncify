/**
 * S-01: la pestaña Advanced enseña lo guardado y un cambio no pisa los demás
 * campos con valores de fábrica.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import SettingsAdvanced from '@/views/settings/SettingsAdvanced.vue'
import { resetAdvancedSettingsForTests, useAdvancedSettings } from '@/composables/useAdvancedSettings'

const stored = {
  id: 1,
  log_level: 'debug',
  log_to_file: false,
  max_retries: 7,
  retry_delay_seconds: 12,
  request_timeout_seconds: 45,
}

describe('SettingsAdvanced — stored values (S-01)', () => {
  let saved: Record<string, unknown> | null
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    resetAdvancedSettingsForTests()
    saved = null
    mockInvoke((command, args) => {
      if (command === 'get_advanced_settings') return { ...stored }
      if (command === 'update_advanced_settings') {
        saved = (args as { settings: Record<string, unknown> }).settings
        return saved
      }
      return null
    })
  })

  it('shows the stored retries and saves only the changed field over them', async () => {
    const wrapper = mount(SettingsAdvanced)
    await flushPromises()
    expect((wrapper.find('#advanced-max-retries').element as HTMLInputElement).value).toBe('7')
    expect((wrapper.find('#advanced-log-level').element as HTMLSelectElement).value).toBe('debug')

    const level = wrapper.find('#advanced-log-level')
    ;(level.element as HTMLSelectElement).value = 'warn'
    await level.trigger('change')
    await flushPromises()

    expect(saved).not.toBeNull()
    expect(saved!.log_level).toBe('warn')
    expect(saved!.max_retries).toBe(7)
    expect(saved!.retry_delay_seconds).toBe(12)
    expect(saved!.log_to_file).toBe(false)
    expect(saved!.request_timeout_seconds).toBe(45)
    wrapper.unmount()
  })

  it('shares one instance between the view and the tab', () => {
    expect(useAdvancedSettings()).toBe(useAdvancedSettings())
  })
})

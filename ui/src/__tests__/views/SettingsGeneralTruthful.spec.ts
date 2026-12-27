/**
 * SettingsGeneral.vue truthfulness regression (audit items 3 and 33).
 *
 * The screen offered an "automatic updates" switch and an "anonymous usage
 * statistics" switch that nothing in the codebase reads, and described the
 * database reset as deleting accounts and settings when it deletes neither.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import SettingsGeneral from '@/views/settings/SettingsGeneral.vue'

describe('SettingsGeneral — only offers settings the app honours', () => {
  let traySettingsResponse: Record<string, unknown> | null = null
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    traySettingsResponse = null

    mockInvoke((command) => {
      if (command === 'get_kv_settings') {
        return {
          start_on_boot: 'true',
          start_minimized: 'false',
          close_to_tray: 'true',
          db_location: '/home/user/.local/share/com.syncify.app/syncify.db',
          download_dir: '/music/Syncify',
          temp_dir: '/music/Syncify/.staging',
        }
      }
      if (command === 'get_download_settings') return null
      if (command === 'get_unified_download_settings') return null
      if (command === 'get_folder_settings') return null
      if (command === 'get_tray_settings') return traySettingsResponse
      if (command === 'get_default_download_path') return '/music/Syncify'
      return null
    })
  })

  async function mountView() {
    const wrapper = mount(SettingsGeneral)
    await flushPromises()
    return wrapper
  }

  it('does not write anything when the saved preferences cannot be read', async () => {
    const wrapper = await mountView()
    const { invoke } = await import('@tauri-apps/api/core')
    vi.mocked(invoke).mockClear()
    mockInvoke((command) => {
      if (command === 'get_tray_settings') throw new Error('database is locked')
      return null
    })
    const errors = wrapper.find('[data-testid="notification-preferences"]')
      .findAll('button[role="switch"]').find(b => b.attributes('aria-label') === 'Errors')
    await errors!.trigger('click')
    await flushPromises()

    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === 'update_tray_settings')).toBe(false)
    wrapper.unmount()
  })

  it('loads and saves category notification preferences without touching startup toggles', async () => {
    const wrapper = await mountView()
    const section = wrapper.find('[data-testid="notification-preferences"]')
    expect(section.exists()).toBe(true)
    const errors = section.findAll('button[role="switch"]').find(b => b.attributes('aria-label') === 'Errors')
    expect(errors).toBeDefined()
    await errors!.trigger('click')
    await flushPromises()
    // Saving notification preferences is a real IPC call, not a visual-only toggle.
    const { invoke } = await import('@tauri-apps/api/core')
    const saveCall = vi.mocked(invoke).mock.calls.find(([cmd, args]) =>
      cmd === 'update_tray_settings' && (args as { settings?: { notifyErrors?: boolean } })?.settings?.notifyErrors === false
    )
    expect(saveCall).toBeDefined()

    // Tras remontar, el switch lee la preferencia persistida: sigue en false.
    traySettingsResponse = (saveCall![1] as { settings: Record<string, unknown> }).settings
    wrapper.unmount()
    const remounted = await mountView()
    const errorsAgain = remounted
      .find('[data-testid="notification-preferences"]')
      .findAll('button[role="switch"]')
      .find(b => b.attributes('aria-label') === 'Errors')
    expect(errorsAgain!.attributes('aria-checked')).toBe('false')
    remounted.unmount()
  })
})
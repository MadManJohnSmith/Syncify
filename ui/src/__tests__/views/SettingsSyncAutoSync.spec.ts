/**
 * S-05: «Automatic sync» se puede encender desde Settings y guarda
 * auto_sync_enabled; si el guardado falla, el interruptor vuelve atrás.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import SettingsSync from '@/views/settings/SettingsSync.vue'
import { mockInvoke, resetMocks } from '../setup'

const stored = {
  id: 1,
  auto_sync_enabled: false,
  sync_interval_value: 60,
  sync_interval_unit: 'minutes',
  sync_on_startup: false,
  background_download: true,
  max_concurrent_downloads: 3,
  rate_limit_delay_ms: 500,
  pause_on_metered: true,
  pause_on_low_battery: true,
}

describe('SettingsSync — automatic sync switch (S-05)', () => {
  let saves: Array<Record<string, unknown>>
  let failSave: boolean
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    saves = []
    failSave = false
    mockInvoke((command, args) => {
      if (command === 'get_sync_settings') return { ...stored }
      if (command === 'get_service_preferences') return []
      if (command === 'get_service_sync_settings') return []
      if (command === 'get_effective_download_preferences') return { maxConcurrentDownloads: 3 }
      if (command === 'get_sync_scheduler_state') return { auto_sync_enabled: false, paused: true, pause_cause: 'auto_sync_disabled', accounts: [] }
      if (command === 'update_sync_settings') {
        if (failSave) throw new Error('disk full')
        saves.push((args as { settings: Record<string, unknown> }).settings)
        return null
      }
      return null
    })
  })

  it('turns automatic sync on and keeps the other stored values', async () => {
    const wrapper = mount(SettingsSync, { global: { stubs: { RouterLink: true, DownloadConcurrencySection: true } } })
    await flushPromises()
    const toggle = wrapper.find('[data-testid="auto-sync-enabled"]')
    expect(toggle.attributes('aria-checked')).toBe('false')
    await toggle.trigger('click')
    await flushPromises()
    expect(saves).toHaveLength(1)
    expect(saves[0].auto_sync_enabled).toBe(true)
    expect(saves[0].rate_limit_delay_ms).toBe(500)
    wrapper.unmount()
  })

  it('reverts the switch when saving fails', async () => {
    failSave = true
    const wrapper = mount(SettingsSync, { global: { stubs: { RouterLink: true, DownloadConcurrencySection: true } } })
    await flushPromises()
    const toggle = wrapper.find('[data-testid="auto-sync-enabled"]')
    await toggle.trigger('click')
    await flushPromises()
    const state = toggle.attributes('aria-checked')
    expect(state).toBe('false')
    wrapper.unmount()
  })
})

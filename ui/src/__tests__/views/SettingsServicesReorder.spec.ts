/**
 * SettingsServices.vue drag-to-reorder regression (R9).
 *
 * "Drag to reorder" was advertised but the row only had arrow buttons; the
 * drag now emits a real drop index and the new order is persisted through
 * reorder_service_priorities.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import type { Service, Account, ServiceStatus, ServicePreference } from '@/api/types'
import { useSyncSettings } from '@/composables/useSyncSettings'
import SettingsServices from '@/views/settings/SettingsServices.vue'

function dragEventStub() {
  return { dataTransfer: { setData: () => {}, effectAllowed: '' } }
}

describe('SettingsServices — download priority drag and drop', () => {
  let invokedCommands: Array<{ command: string; args?: Record<string, unknown> }>
  let mockPreferences: ServicePreference[]

  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    invokedCommands = []

    const mockServices: Service[] = [
      { id: 1, name: 'spotify', supports_download: 1, max_quality: '320kbps' },
      { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
      { id: 3, name: 'tidal', supports_download: 1, max_quality: 'lossless' },
    ]
    const mockAccounts: Account[] = []
    const mockStatuses: ServiceStatus[] = []

    mockPreferences = [
      { id: 1, service_name: 'spotify', priority: 1, auto_import_enabled: false },
      { id: 2, service_name: 'qobuz', priority: 2, auto_import_enabled: false },
      { id: 3, service_name: 'tidal', priority: 3, auto_import_enabled: false },
    ]

    mockInvoke((command, args) => {
      invokedCommands.push({ command, args })
      if (command === 'get_services') return mockServices
      if (command === 'get_accounts') return mockAccounts
      if (command === 'get_service_statuses') return mockStatuses
      if (command === 'get_service_preferences') return mockPreferences
      if (command === 'get_service_sync_settings') return []
      if (command === 'get_sync_settings') {
        return {
          id: 1,
          auto_sync_enabled: true,
          sync_interval_value: 1,
          sync_interval_unit: 'hours',
          sync_on_startup: true,
          background_download: true,
          max_concurrent_downloads: 3,
          rate_limit_delay_ms: 500,
          pause_on_metered: true,
          pause_on_low_battery: true,
        }
      }
      if (command === 'reorder_service_priorities') {
        const order = (args?.serviceNames as string[]) ?? []
        mockPreferences = order.map((name, index) => ({
          id: index + 1,
          service_name: name,
          priority: index + 1,
          auto_import_enabled: false,
        }))
        return mockPreferences
      }
      if (command === 'get_download_settings') return null
      return null
    })

    // useSyncSettings is a module singleton and the view only loads it when the
    // list is empty, so clear it to give each test the seeded order.
    useSyncSettings().servicePreferences.value = []
  })

  async function mountView() {
    const wrapper = mount(SettingsServices)
    await flushPromises()
    await flushPromises()
    return wrapper
  }

  function reorderCalls() {
    return invokedCommands.filter(c => c.command === 'reorder_service_priorities')
  }

  it('persists the new priority order after a drop', async () => {
    const wrapper = await mountView()
    reorderCalls().length = 0

    const rows = wrapper.findAll('[data-testid^="draggable-item-"]')
    await rows[2].trigger('dragstart', dragEventStub())
    await rows[0].trigger('drop', dragEventStub())
    await flushPromises()

    const calls = reorderCalls()
    expect(calls).toHaveLength(1)
    expect(calls[0].args?.serviceNames).toEqual(['tidal', 'spotify', 'qobuz'])
  })

})
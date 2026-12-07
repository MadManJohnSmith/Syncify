/**
 * ServiceCard.spec.ts
 * TASK-25: Vincular Eventos y Reactividad en ServiceCard.vue y SettingsServices.vue
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import ServiceCard from '@/components/settings/ServiceCard.vue'
import SettingsServices from '@/views/settings/SettingsServices.vue'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'
import { TauriEvents } from '@/api/tauri'
import type { Service, Account, ServiceStatus, ServicePreference } from '@/api/types'

describe('ServiceCard.vue - Component Unit Tests', () => {

  it('keeps the downloads toggle available for a retained inactive account', async () => {
    const wrapper = mount(ServiceCard, {
      props: { name: 'Tidal', icon: 'T', color: '#fff', isConnected: false, hasAccount: true, enabled: false },
    })
    const checkbox = wrapper.find<HTMLInputElement>('[data-testid="service-card-enabled"]')
    expect(checkbox.exists()).toBe(true)
    expect(checkbox.element.checked).toBe(false)
    await checkbox.setValue(true)
    expect(wrapper.emitted('update:enabled')?.[0]).toEqual([true])
  })

  it('resolves ID hierarchy: serviceId > id > lowercase name', async () => {
    // 1. With serviceId
    const w1 = mount(ServiceCard, {
      props: {
        serviceId: 'custom-svc',
        id: 42,
        name: 'Custom Service',
        icon: 'cloud',
        color: '#ff0000',
        isConnected: false,
      },
    })
    await w1.find('[data-testid="service-card-connect"]').trigger('click')
    expect(w1.emitted('connect')![0]).toEqual(['custom-svc'])

    // 2. With numeric id, no serviceId
    const w2 = mount(ServiceCard, {
      props: {
        id: 42,
        name: 'Custom Service',
        icon: 'cloud',
        color: '#ff0000',
        isConnected: false,
      },
    })
    await w2.find('[data-testid="service-card-connect"]').trigger('click')
    expect(w2.emitted('connect')![0]).toEqual(['42'])

    // 3. Fallback to name
    const w3 = mount(ServiceCard, {
      props: {
        name: 'SoundCloud',
        icon: 'cloud',
        color: '#ff5500',
        isConnected: false,
      },
    })
    await w3.find('[data-testid="service-card-connect"]').trigger('click')
    expect(w3.emitted('connect')![0]).toEqual(['soundcloud'])
  })
})

describe('SettingsServices.vue - Integration with ServiceCard Events', () => {
  let mockServices: Service[]
  let mockAccounts: Account[]
  let mockStatuses: ServiceStatus[]
  let mockPreferences: ServicePreference[]
  let invokedCommands: Array<{ command: string; args?: Record<string, unknown> }>

  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    invokedCommands = []

    mockServices = [
      { id: 1, name: 'spotify', supports_download: 1, max_quality: '320kbps' },
      { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
      { id: 3, name: 'tidal', supports_download: 1, max_quality: 'lossless' },
    ]

    mockAccounts = [
      {
        id: 101,
        service_id: 1,
        service_name: 'spotify',
        display_name: 'Spotify Tester',
        email: 'tester@spotify.com',
        is_active: true,
        last_synced: '2026-08-18T00:00:00Z',
        created_at: '2026-08-01T00:00:00Z',
        credentials_invalid: false,
      },
    ]

    mockStatuses = [
      {
        name: 'spotify',
        connected: true,
        account_email: 'tester@spotify.com',
        library_count: 50,
        favorites_count: 20,
        playlists_count: 5,
        last_synced: '2026-08-18T00:00:00Z',
        credentials_invalid: false,
      },
      {
        name: 'qobuz',
        connected: false,
        account_email: null,
        library_count: 0,
        favorites_count: 0,
        playlists_count: 0,
        last_synced: null,
        credentials_invalid: false,
      },
      {
        name: 'tidal',
        connected: false,
        account_email: null,
        library_count: 0,
        favorites_count: 0,
        playlists_count: 0,
        last_synced: null,
        credentials_invalid: false,
      },
    ]

    mockPreferences = [
      { id: 1, service_name: 'spotify', priority: 1, auto_import_enabled: true },
      { id: 2, service_name: 'qobuz', priority: 2, auto_import_enabled: false },
      { id: 3, service_name: 'tidal', priority: 3, auto_import_enabled: true },
    ]

    mockInvoke((command, args) => {
      invokedCommands.push({ command, args })
      if (command === 'get_services') return mockServices
      if (command === 'get_accounts') return mockAccounts
      if (command === 'get_service_statuses') return mockStatuses
      if (command === 'get_service_preferences') return mockPreferences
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
      if (command === 'get_service_sync_settings') return []
      if (command === 'start_account_login') {
        return { service: args?.service, profile_key: 'pk-spec-123' }
      }
      if (command === 'logout_service') {
        return { success: true, data: null, error: null }
      }
      if (command === 'remove_account') return null
      if (command === 'toggle_account_active') return null
      if (command === 'update_service_preference') {
        const sName = (args as any)?.serviceName || (args as any)?.service
        const pref = mockPreferences.find(p => p.service_name === sName)
        return {
          id: pref?.id || 99,
          service_name: sName,
          priority: pref?.priority || 1,
          auto_import_enabled: (args as any)?.autoImportEnabled,
        }
      }
      return null
    })
  })

  it('handles connect event from ServiceCard and invokes start_account_login (in-app webview, issue #84)', async () => {
    const wrapper = mount(SettingsServices)
    await flushPromises()

    const cards = wrapper.findAllComponents(ServiceCard)
    expect(cards.length).toBe(3)

    // Qobuz is not connected (index 1)
    const qobuzCard = cards[1]
    expect(qobuzCard.props('name')).toBe('Qobuz')
    expect(qobuzCard.props('isConnected')).toBe(false)

    // Click connect on Qobuz card
    await qobuzCard.find('[data-testid="service-card-connect"]').trigger('click')
    await flushPromises()

    const authCall = invokedCommands.find(c => c.command === 'start_account_login')
    expect(authCall).toBeDefined()
    expect(authCall?.args).toEqual({ service: 'qobuz' })

    // El desenlace llega por los eventos account-login-*: el intento completa
    // y la vista refresca.
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_COMPLETED, { profile_key: 'pk-spec-123' })
    await flushPromises()
  })

  it('handles disconnect without deleting account data', async () => {
    const wrapper = mount(SettingsServices)
    await flushPromises()

    const cards = wrapper.findAllComponents(ServiceCard)
    // Spotify is connected (index 0)
    const spotifyCard = cards[0]
    expect(spotifyCard.props('name')).toBe('Spotify')
    expect(spotifyCard.props('isConnected')).toBe(true)

    // Click disconnect
    await spotifyCard.find('[data-testid="service-card-disconnect"]').trigger('click')
    await flushPromises()

    const logoutCall = invokedCommands.find(c => c.command === 'logout_service')
    expect(logoutCall).toBeDefined()
    expect(logoutCall?.args).toEqual({ service: 'spotify', accountId: 101 })

    const removeCall = invokedCommands.find(c => c.command === 'remove_account')
    expect(removeCall).toBeUndefined()
  })

  it('handles reauth event from ServiceCard and triggers start_account_login (in-app webview, issue #84)', async () => {
    const wrapper = mount(SettingsServices)
    await flushPromises()

    const cards = wrapper.findAllComponents(ServiceCard)
    const spotifyCard = cards[0]

    // Click reauth
    await spotifyCard.find('[data-testid="service-card-reauth"]').trigger('click')
    await flushPromises()

    const reauthCall = invokedCommands.find(c => c.command === 'start_account_login')
    expect(reauthCall).toBeDefined()
    expect(reauthCall?.args).toEqual({ service: 'spotify' })

    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_COMPLETED, { profile_key: 'pk-spec-123' })
    await flushPromises()
  })

  it('handles toggleEnabled event from ServiceCard and invokes toggle_account_active', async () => {
    const wrapper = mount(SettingsServices)
    await flushPromises()

    const cards = wrapper.findAllComponents(ServiceCard)
    const spotifyCard = cards[0]

    const enabledCheckbox = spotifyCard.find<HTMLInputElement>('[data-testid="service-card-enabled"]')
    await enabledCheckbox.setValue(false)
    await flushPromises()

    const toggleActiveCall = invokedCommands.find(c => c.command === 'toggle_account_active')
    expect(toggleActiveCall).toBeDefined()
    expect(toggleActiveCall?.args).toEqual({ accountId: 101, isActive: false })
  })

  it('activates one account via set_active_account, never bulk toggle', async () => {
    mockAccounts[0].is_active = false
    mockAccounts.push({ ...mockAccounts[0], id: 102, display_name: 'Other', is_active: false })
    const wrapper = mount(SettingsServices)
    await flushPromises()
    const spotifyCard = wrapper.findAllComponents(ServiceCard)[0]
    const enabledCheckbox = spotifyCard.find<HTMLInputElement>('[data-testid="service-card-enabled"]')
    await enabledCheckbox.setValue(true)
    await flushPromises()
    expect(invokedCommands.filter(c => c.command === 'set_active_account')).toEqual([
      { command: 'set_active_account', args: { accountId: 101 } },
    ])
    expect(invokedCommands.some(c => c.command === 'toggle_account_active' && c.args?.isActive === true)).toBe(false)
  })

  it('handles toggleAutoImport event from ServiceCard and invokes update_service_preference', async () => {
    const wrapper = mount(SettingsServices)
    await flushPromises()

    const cards = wrapper.findAllComponents(ServiceCard)
    const spotifyCard = cards[0]

    const autoImportCheckbox = spotifyCard.find<HTMLInputElement>('[data-testid="service-card-auto-import"]')
    await autoImportCheckbox.setValue(false)
    await flushPromises()

    const updatePrefCall = invokedCommands.find(c => c.command === 'update_service_preference')
    expect(updatePrefCall).toBeDefined()
    expect(updatePrefCall?.args).toEqual({
      serviceName: 'spotify',
      autoImportEnabled: false,
    })
  })
})

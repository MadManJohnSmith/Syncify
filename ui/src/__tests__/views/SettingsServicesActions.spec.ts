/**
 * #755 / #759: una sola acción de alta por tarjeta de servicio y cada ajuste de
 * servicio una sola vez.
 *
 * Antes cada tarjeta tenía «Connect» y debajo otro botón «Add account for X»
 * que hacía lo mismo; y «Auto-import» aparecía en la tarjeta y otra vez en la
 * fila de prioridad de descarga.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useEventBus } from '@/composables/useEventBus'
import { mockInvoke, resetMocks } from '../setup'
import { useSyncSettings } from '@/composables/useSyncSettings'
import SettingsServices from '@/views/settings/SettingsServices.vue'
// Las confirmaciones usan el diálogo compartido de la app (useToast.confirm), no window.confirm.
const askConfirm = vi.hoisted(() => vi.fn())
vi.mock('@/composables/useToast', async (importOriginal) => ({
    ...(await importOriginal<typeof import('@/composables/useToast')>()),
    confirm: askConfirm,
}))
beforeEach(() => askConfirm.mockReset())

describe('SettingsServices — account actions', () => {
  beforeEach(() => {
    resetMocks()
    mockInvoke((command) => {
      if (command === 'get_services') {
        return [
          { id: 1, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
          { id: 2, name: 'tidal', supports_download: 1, max_quality: 'lossless' },
        ]
      }
      if (command === 'get_accounts') {
        return [
          {
            id: 10, service_id: 1, service_name: 'qobuz', display_name: 'Qobuz account',
            email: null, is_active: true, state: 'enabled', last_synced: null, created_at: null,
          },
        ]
      }
      if (command === 'get_service_statuses') {
        return [{
          name: 'qobuz', connected: true, account_email: null, library_count: 0,
          favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false,
        }]
      }
      if (command === 'get_service_preferences') {
        return [
          { id: 1, service_name: 'qobuz', priority: 1, auto_import_enabled: true },
          { id: 2, service_name: 'tidal', priority: 2, auto_import_enabled: true },
        ]
      }
      if (command === 'get_service_sync_settings') return []
      if (command === 'get_service_preferred_accounts') return []
      return null
    })
    useSyncSettings().servicePreferences.value = []
  })

  async function mountView() {
    const wrapper = mount(SettingsServices)
    await flushPromises()
    await flushPromises()
    return wrapper
  }

  it('a service without account offers a single Connect action and no extra add-account button', async () => {
    const wrapper = await mountView()
    const tidalCard = wrapper.findAll('[data-testid="service-card-connect"]')
    expect(tidalCard).toHaveLength(1)
    // La tarjeta de Tidal es la única sin conectar: nada más ofrece «añadir».
    expect(wrapper.find('[data-testid="add-account-tidal"]').exists()).toBe(false)
  })

  it('a connected service keeps one add-account action and no Connect button', async () => {
    const wrapper = await mountView()
    expect(wrapper.find('[data-testid="add-account-qobuz"]').exists()).toBe(true)
    expect(wrapper.findAll('[data-testid="service-card-reauth"]')).toHaveLength(1)
  })

  it('auto-import is edited only on the service card, not again in the priority rows', async () => {
    const wrapper = await mountView()
    expect(wrapper.findAll('[data-testid^="draggable-item-"]')).toHaveLength(2)
    const rows = wrapper.findAll('[data-testid^="draggable-item-"]')
    for (const row of rows) {
      expect(row.find('input[type="checkbox"]').exists()).toBe(false)
    }
  })

  it('refreshing in the background keeps what is on screen mounted', async () => {
    const wrapper = await mountView()
    const row = () => wrapper.get('[data-testid="settings-account-row-10"]').element
    const before = row()
    const loads = () => vi.mocked(invoke).mock.calls.filter(([c]) => c === 'get_accounts').length
    const loadsBefore = loads()

    void useEventBus().emit('auth-state-updated', { service: 'qobuz', status: 'connected' })
    await nextTick()

    expect(loads()).toBeGreaterThan(loadsBefore)
    // La misma fila: ningún spinner de carga ha desmontado la pantalla.
    expect(row()).toBe(before)
    await flushPromises()
  })
})

describe('SettingsServices — login de Tidal (#800)', () => {
  const calls: Array<{ command: string; args?: Record<string, unknown> }> = []

  beforeEach(() => {
    resetMocks()
    calls.length = 0
    mockInvoke((command, args) => {
      calls.push({ command, args })
      if (command === 'get_services') {
        return [{ id: 2, name: 'tidal', supports_download: 1, max_quality: 'lossless' }]
      }
      if (command === 'get_accounts') return []
      if (command === 'get_service_statuses') return []
      if (command === 'get_service_preferences') {
        return [{ id: 2, service_name: 'tidal', priority: 1, auto_import_enabled: true }]
      }
      if (command === 'start_account_login') return { service: 'tidal', profile_key: 'pk-settings-tidal' }
      if (command === 'get_tidal_login_link') return 'https://login.tidal.com/authorize?client_id=test'
      if (command === 'tidal_login_fallback_offered') return true
      if (command === 'cancel_account_login') return { cancelled: true, profile_key: 'pk-settings-tidal' }
      return null
    })
    useSyncSettings().servicePreferences.value = []
  })

  it('conectar Tidal desde Ajustes muestra el pegado de la dirección y «Cancel» cancela el intento', async () => {
    const wrapper = mount(SettingsServices)
    await flushPromises()
    await flushPromises()

    await wrapper.find('[data-testid="service-card-connect"]').trigger('click')
    await flushPromises()

    expect(calls.find(c => c.command === 'start_account_login')?.args).toEqual({ service: 'tidal' })
    expect(wrapper.find('[data-testid="settings-login-panel"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="tidal-login-redirect"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="tidal-login-submit"]').text()).toBe('Finish')

    await wrapper.find('[data-testid="settings-login-cancel"]').trigger('click')
    await flushPromises()
    expect(calls.find(c => c.command === 'cancel_account_login')?.args).toEqual({ profileKey: 'pk-settings-tidal' })
    wrapper.unmount()
  })

  it('Add Service opens stateless picker, closes on selection, starts login without start_auth_and_save, and allows Cancel', async () => {
    const wrapper = mount(SettingsServices)
    await flushPromises()
    await flushPromises()

    const addServiceButton = wrapper
      .findAll('button')
      .find(b => b.text().includes('Add Service'))
    expect(addServiceButton).toBeDefined()
    await addServiceButton!.trigger('click')
    await flushPromises()

    const tidalOption = document.body.querySelector<HTMLButtonElement>(
      '[data-testid="service-picker-option-tidal"]',
    )
    expect(tidalOption).not.toBeNull()
    tidalOption!.click()
    await flushPromises()

    // Picker modal closed immediately; legacy start_auth_and_save is never invoked.
    expect(document.body.querySelector('[data-testid="service-picker-option-tidal"]')).toBeNull()
    expect(calls.some(c => c.command === 'start_auth_and_save')).toBe(false)
    expect(calls.find(c => c.command === 'start_account_login')?.args).toEqual({ service: 'tidal' })
    expect(wrapper.find('[data-testid="settings-login-panel"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="tidal-login-redirect"]').exists()).toBe(true)

    await wrapper.find('[data-testid="settings-login-cancel"]').trigger('click')
    await flushPromises()
    expect(calls.find(c => c.command === 'cancel_account_login')?.args).toEqual({
      profileKey: 'pk-settings-tidal',
    })
    wrapper.unmount()
  })
})

describe('SettingsServices — Spotify API credentials pre-check', () => {
  it('opens Spotify credentials modal instead of starting login when configured is false', async () => {
    resetMocks()
    const calls: Array<{ command: string; args?: Record<string, unknown> }> = []
    mockInvoke((command, args) => {
      calls.push({ command, args })
      if (command === 'get_services') {
        return [{ id: 1, name: 'spotify', supports_download: 1, max_quality: 'high' }]
      }
      if (command === 'get_accounts') return []
      if (command === 'get_service_statuses') return []
      if (command === 'get_service_preferences') {
        return [{ id: 1, service_name: 'spotify', priority: 1, auto_import_enabled: true }]
      }
      if (command === 'get_service_preferred_accounts') return []
      if (command === 'get_kv_settings') return {}
      return null
    })
    useSyncSettings().servicePreferences.value = []

    const wrapper = mount(SettingsServices, {
      global: { stubs: { SpotifyApiConfigCard: true } },
    })
    await flushPromises()
    await flushPromises()

    await wrapper.find('[data-testid="service-card-connect"]').trigger('click')
    await flushPromises()

    expect(calls.some(c => c.command === 'start_account_login')).toBe(false)
    expect(calls.some(c => c.command === 'start_auth_and_save')).toBe(false)
    expect(document.body.querySelector('[data-testid="spotify-api-section"]')).not.toBeNull()
    wrapper.unmount()
  })

  it('falls through to start_account_login when reading Spotify API config fails', async () => {
    resetMocks()
    const calls: Array<{ command: string; args?: Record<string, unknown> }> = []
    mockInvoke((command, args) => {
      calls.push({ command, args })
      if (command === 'get_services') {
        return [{ id: 1, name: 'spotify', supports_download: 1, max_quality: 'high' }]
      }
      if (command === 'get_accounts') return []
      if (command === 'get_service_statuses') return []
      if (command === 'get_service_preferences') {
        return [{ id: 1, service_name: 'spotify', priority: 1, auto_import_enabled: true }]
      }
      if (command === 'get_service_preferred_accounts') return []
      if (command === 'get_kv_settings') {
        const keys = (args as { keys?: string[] } | undefined)?.keys ?? []
        if (keys.includes('spotify_client_id')) {
          return Promise.reject(new Error('db busy'))
        }
        return {}
      }
      if (command === 'start_account_login') {
        return { service: 'spotify', profile_key: 'pk-settings-spotify' }
      }
      if (command === 'cancel_account_login') {
        return { cancelled: true, profile_key: 'pk-settings-spotify' }
      }
      return null
    })
    useSyncSettings().servicePreferences.value = []

    const wrapper = mount(SettingsServices, {
      global: { stubs: { SpotifyApiConfigCard: true } },
    })
    await flushPromises()
    await flushPromises()

    await wrapper.find('[data-testid="service-card-connect"]').trigger('click')
    await flushPromises()

    expect(document.body.querySelector('[data-testid="spotify-api-section"]')).toBeNull()
    expect(calls.find(c => c.command === 'start_account_login')?.args).toEqual({
      service: 'spotify',
    })
    wrapper.unmount()
  })
})

describe('SettingsServices — tarjeta de servicio ordenada (#790)', () => {
  const calls: Array<{ command: string; args?: Record<string, unknown> }> = []

  const account = (id: number, active: boolean, name: string) => ({
    id, service_id: 1, service_name: 'qobuz', display_name: name, email: null,
    is_active: active, state: 'enabled', last_synced: null, created_at: null,
    credentials_invalid: false,
  })

  beforeEach(() => {
    resetMocks()
    calls.length = 0
    mockInvoke((command, args) => {
      calls.push({ command, args })
      if (command === 'get_services') {
        return [
          { id: 1, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
          { id: 2, name: 'tidal', supports_download: 1, max_quality: 'lossless' },
        ]
      }
      if (command === 'get_accounts') return [account(10, true, 'Main'), account(11, false, 'Second')]
      if (command === 'get_service_statuses') {
        return [{
          name: 'qobuz', connected: true, account_email: null, library_count: 0,
          favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false,
        }]
      }
      if (command === 'get_service_preferences') {
        return [
          { id: 1, service_name: 'qobuz', priority: 1, auto_import_enabled: true },
          { id: 2, service_name: 'tidal', priority: 2, auto_import_enabled: true },
        ]
      }
      if (command === 'get_service_preferred_accounts') return []
      if (command === 'set_active_account') return null
      if (command === 'logout_service') return { success: true, data: null, error: null }
      if (command === 'delete_account') return { audio_files_deleted: 0 }
      return null
    })
    useSyncSettings().servicePreferences.value = []
  })

  async function mountView() {
    const wrapper = mount(SettingsServices)
    await flushPromises()
    await flushPromises()
    return wrapper
  }

  it('keeps accounts, preferred-account selector and both toggles inside the service card', async () => {
    const wrapper = await mountView()
    const card = wrapper.get('[data-testid="service-card-qobuz"]')
    expect(card.find('[data-testid="settings-account-row-10"]').exists()).toBe(true)
    expect(card.find('[data-testid="settings-account-row-11"]').exists()).toBe(true)
    expect(card.find('[data-testid="preferred-account-qobuz"]').exists()).toBe(true)
    expect(card.find('[data-testid="service-card-enabled"]').exists()).toBe(true)
    expect(card.find('[data-testid="service-card-auto-import"]').exists()).toBe(true)
    // Outside the card nothing renders account rows or the selector.
    expect(wrapper.findAll('[data-testid^="settings-account-row-"]')).toHaveLength(2)
    expect(wrapper.findAll('[data-testid="preferred-account-qobuz"]')).toHaveLength(1)
  })

  it('aligns Re-authenticate and Disconnect on one non-wrapping row at the bottom of equal-height cards', async () => {
    const wrapper = await mountView()
    const grid = wrapper.get('[data-testid="settings-services-grid"]')
    expect(grid.classes()).toContain('items-stretch')
    const card = grid.get('[data-testid="service-card-qobuz"]')
    expect(card.classes()).toContain('h-full')
    const reauth = card.get('[data-testid="service-card-reauth"]')
    const disconnect = card.get('[data-testid="service-card-disconnect"]')
    expect(reauth.classes()).toContain('whitespace-nowrap')
    expect(disconnect.classes()).toContain('whitespace-nowrap')
    expect(reauth.element.parentElement).toBe(disconnect.element.parentElement)
    expect(reauth.element.parentElement!.classList.contains('grid-cols-2')).toBe(true)
  })

  it('account rows are compact: ACTIVE badge and icon-only actions with tooltip and aria-label', async () => {
    const wrapper = await mountView()
    const active = wrapper.get('[data-testid="settings-account-row-10"]')
    expect(active.text()).toContain('Active')
    expect(active.find('[aria-label="Use this account"]').exists()).toBe(false)
    const other = wrapper.get('[data-testid="settings-account-row-11"]')
    for (const label of ['Use this account', 'Disconnect', 'Remove account']) {
      const button = other.get(`button[aria-label="${label}"]`)
      expect(button.attributes('title')).toBe(label)
      // Icon only: the visible text is never split over two lines.
      expect(button.text().replace(/\s+/g, '')).toMatch(/^[a-z_]+$/)
    }
  })

  it('icon actions call the right wrappers', async () => {
    const confirm = askConfirm.mockResolvedValue(true)
    const wrapper = await mountView()
    const row = wrapper.get('[data-testid="settings-account-row-11"]')

    await row.get('button[aria-label="Use this account"]').trigger('click')
    await flushPromises()
    expect(calls.find(c => c.command === 'set_active_account')?.args).toEqual({ accountId: 11 })

    await row.get('button[aria-label="Disconnect"]').trigger('click')
    await flushPromises()
    expect(calls.find(c => c.command === 'logout_service')?.args).toEqual({ service: 'qobuz', accountId: 11 })

    await row.get('button[aria-label="Remove account"]').trigger('click')
    await flushPromises()
    document.body.querySelector<HTMLElement>('[data-testid="settings-remove-account-confirm"]')!.click()
    await flushPromises()
    expect(calls.find(c => c.command === 'delete_account')?.args).toEqual({ accountId: 11, deleteAudio: false })
    confirm.mockRestore()
  })

  it('services without a connection go to a compact "Available services" section', async () => {
    const wrapper = await mountView()
    const available = wrapper.get('[data-testid="settings-available-services"]')
    expect(available.text()).toContain('Available services')
    const tidal = available.get('[data-testid="service-card-tidal"]')
    expect(tidal.classes()).toContain('service-card--compact')
    // The compact card has no toggles, accounts or selector.
    expect(tidal.find('[data-testid="service-card-enabled"]').exists()).toBe(false)
    expect(wrapper.get('[data-testid="settings-services-grid"]').find('[data-testid="service-card-tidal"]').exists()).toBe(false)
    await tidal.get('[data-testid="service-card-connect"]').trigger('click')
    await flushPromises()
    expect(calls.find(c => c.command === 'start_account_login')?.args).toEqual({ service: 'tidal' })
  })
})

describe('SettingsServices — interruptores de descarga', () => {
  it('guarda en fila: el segundo no sale hasta que acaba el primero', async () => {
    resetMocks()
    const saved: string[] = []
    const replies: Array<() => void> = []
    mockInvoke((command, args) => {
      if (command === 'get_services') {
        return [
          { id: 1, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
          { id: 2, name: 'tidal', supports_download: 1, max_quality: 'lossless' },
        ]
      }
      if (command === 'save_setting') {
        saved.push(String((args as { value: string }).value))
        return new Promise<void>((resolve, reject) => {
          replies.push(saved.length === 1 ? () => reject(new Error('busy')) : () => resolve())
        })
      }
      if (command === 'get_kv_settings') return {}
      return []
    })
    useSyncSettings().servicePreferences.value = []
    const wrapper = mount(SettingsServices)
    await flushPromises()
    await flushPromises()
    const view = wrapper.vm as unknown as {
      handleToggleEnabled: (name: string, enabled: boolean) => Promise<void>
    }

    const first = view.handleToggleEnabled('qobuz', false)
    const second = view.handleToggleEnabled('tidal', false)
    await flushPromises()
    expect(saved).toEqual(['qobuz'])

    replies[0]()
    await flushPromises()
    replies[1]()
    await Promise.all([first, second])

    // El fallo del primero no pisa lo que el segundo sí guardó.
    expect(saved).toEqual(['qobuz', 'qobuz,tidal'])
  })
})

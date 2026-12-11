/**
 * #755 / #759: una sola acción de alta por tarjeta de servicio y cada ajuste de
 * servicio una sola vez.
 *
 * Antes cada tarjeta tenía «Connect» y debajo otro botón «Add account for X»
 * que hacía lo mismo; y «Auto-import» aparecía en la tarjeta y otra vez en la
 * fila de prioridad de descarga.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import { useSyncSettings } from '@/composables/useSyncSettings'
import SettingsServices from '@/views/settings/SettingsServices.vue'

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
})

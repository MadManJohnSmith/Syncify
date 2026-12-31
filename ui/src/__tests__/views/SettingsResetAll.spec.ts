/**
 * SettingsView "Reset to Defaults" contract (SB00, #196).
 *
 * El reset completo es una operación del backend: `reset_to_defaults('all')`
 * restaura TODAS las superficies tipadas y la KV de ajustes dentro de una
 * transacción (`settings_defaults::reset_all_settings`). La UI solo pide el
 * reset y recarga; ya no compensa en cliente re-sembrando quality, metadata,
 * prioridades de servicio ni proveedores de letras.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'

const confirmMock = vi.fn(async () => true)
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn(async () => null),
}))
// R13: la confirmación llega por el diálogo unificado de la app, no por
// plugin-dialog; se intercepta en su nuevo origen dejando el resto intacto.
vi.mock('@/composables/useToast', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/useToast')>()
  return {
    ...actual,
    confirm: (...args: unknown[]) => confirmMock(...(args as [])),
    confirmDestructive: (...args: unknown[]) => confirmMock(...(args as [])),
  }
})

import { mockInvoke, resetMocks } from '../setup'
import SettingsView from '@/views/SettingsView.vue'
import { useTheme, STORAGE_KEY, DYNAMIC_COVER_KEY } from '@/composables/useTheme'
import { useDensity, DENSITY_STORAGE_KEY, resetDensityForTests } from '@/composables/useDensity'
import { useTint, TINT_STORAGE_KEY } from '@/composables/useTint'

describe('SettingsView — Reset to Defaults es backend puro (SB00)', () => {
  let invoked: Array<{ command: string; args?: Record<string, unknown> }>
  let kvStore: Record<string, string>
  let failSaveBatch: boolean

  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    localStorage.clear()
    resetDensityForTests()
    confirmMock.mockResolvedValue(true)
    invoked = []
    failSaveBatch = false
    kvStore = {
      [STORAGE_KEY]: 'camaleon',
      [DENSITY_STORAGE_KEY]: 'compact',
      [DYNAMIC_COVER_KEY]: 'true',
      [TINT_STORAGE_KEY]: '0.35',
    }

    mockInvoke((command, args) => {
      invoked.push({ command, args })
      if (command === 'reset_to_defaults' && args?.settingsType === 'all') {
        kvStore = {
          [STORAGE_KEY]: 'syncify',
          [DENSITY_STORAGE_KEY]: 'cozy',
          [DYNAMIC_COVER_KEY]: 'false',
          [TINT_STORAGE_KEY]: '1',
        }
        return 'ok'
      }
      if (command === 'get_kv_settings') {
        const keys = (args?.keys as string[]) || []
        const out: Record<string, string> = {}
        for (const k of keys) {
          if (k in kvStore) out[k] = kvStore[k]
        }
        return out
      }
      if (command === 'save_settings_batch') {
        if (failSaveBatch) throw new Error('disk full')
        return null
      }
      if (command === 'get_services') return []
      if (command === 'get_accounts') return []
      if (command === 'get_service_statuses') return []
      if (command === 'get_service_sync_settings') return []
      if (command === 'get_sync_settings') return null
      if (command === 'get_quality_preferences') {
        return [
          { id: 1, service_name: 'spotify', max_quality: 'lossless', preferred_format: 'flac', fallback_quality: 'lossless', fallback_format: 'flac' },
        ]
      }
      if (command === 'get_service_preferences') {
        return [
          { id: 1, service_name: 'qobuz', priority: 1, auto_import_enabled: true },
        ]
      }
      if (command === 'get_lyrics_providers') return []
      if (command === 'get_lyrics_config') return null
      if (command === 'get_metadata_preferences') return null
      if (command === 'get_advanced_settings') return null
      if (command === 'get_audio_processing_settings') return null
      if (command === 'get_folder_settings') return null
      if (command === 'get_download_settings') return null
      if (command === 'health_check') {
        return {
          database_ok: true, python_ok: true, ffmpeg_available: true,
          chromaprint_available: false, services_configured: [], errors: [],
        }
      }
      return null
    })
  })

  async function reset() {
    const wrapper = mount(SettingsView, {
      global: { stubs: { RouterLink: true } },
    })
    await flushPromises()

    const button = wrapper.find('[data-testid="reset-all-settings"]')
    expect(button.exists()).toBe(true)
    expect(button.text()).toMatch(/Reset all settings/)
    await button.trigger('click')
    await flushPromises()
    await flushPromises()
    await flushPromises()
    return wrapper
  }

  function callsTo(command: string) {
    return invoked.filter(c => c.command === command)
  }

  it('asks the backend for the full reset without re-seeding from the client', async () => {
    const theme = useTheme()
    const density = useDensity()
    const tint = useTint()

    theme.setTheme('camaleon')
    theme.setDynamicCover(true)
    density.setDensity('compact')
    tint.setTintIntensity(0.35)
    invoked = []

    const wrapper = await reset()

    const resets = callsTo('reset_to_defaults')
    expect(resets.length).toBeGreaterThanOrEqual(1)
    expect(resets.some(c => c.args?.settingsType === 'all')).toBe(true)

    // Confirmation dialog explains that appearance settings also reset.
    expect(confirmMock).toHaveBeenCalledWith(
      expect.stringMatching(/application and appearance settings/i),
      expect.objectContaining({
        title: 'Reset all settings',
        confirmLabel: 'Reset all settings',
        details: expect.objectContaining({
          items: expect.arrayContaining([
            { label: 'Theme', value: 'Syncify' },
            { label: 'Spacing density', value: 'Cozy' },
            { label: 'Dynamic cover color', value: 'Off' },
            { label: 'Chameleon tint intensity', value: '100%' },
          ]),
        }),
      }),
    )

    // SB00: la compensación en cliente se retiró. Ninguna de estas llamadas
    // es parte del reset; si reaparecen, el reset volvió a depender de la UI.
    expect(callsTo('update_quality_preference')).toHaveLength(0)
    expect(callsTo('update_metadata_preferences')).toHaveLength(0)
    expect(callsTo('update_service_preference')).toHaveLength(0)
    expect(callsTo('reorder_service_priorities')).toHaveLength(0)
    expect(callsTo('reorder_lyrics_providers')).toHaveLength(0)
    expect(callsTo('update_lyrics_provider')).toHaveLength(0)
    expect(callsTo('save_setting')).toHaveLength(0)

    // Appearance composables, DOM, and localStorage are back at defaults.
    expect(theme.current.value).toBe('syncify')
    expect(document.documentElement.dataset.theme).toBe('syncify')
    expect(localStorage.getItem(STORAGE_KEY)).toBe('syncify')

    expect(theme.dynamicCoverEnabled.value).toBe(false)
    expect(document.documentElement.dataset.dynamicCover).toBe('false')
    expect(localStorage.getItem(DYNAMIC_COVER_KEY)).toBe('false')

    expect(density.density.value).toBe('cozy')
    expect(document.documentElement.dataset.density).toBe('cozy')
    expect(localStorage.getItem(DENSITY_STORAGE_KEY)).toBe('cozy')

    expect(tint.tintIntensity.value).toBe(1)
    expect(document.documentElement.style.getPropertyValue('--tint-k')).toBe('1')
    expect(localStorage.getItem(TINT_STORAGE_KEY)).toBe('1')

    expect(wrapper.find('[data-testid="settings-save-status"]').text()).toBe('Defaults restored')
    wrapper.unmount()
  })

  it('still applies appearance defaults from backend if saveSettings fails during reset', async () => {
    const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {})
    const theme = useTheme()
    const density = useDensity()
    const tint = useTint()

    theme.setTheme('tinta')
    theme.setDynamicCover(true)
    density.setDensity('compact')
    tint.setTintIntensity(0.2)
    failSaveBatch = true

    const wrapper = await reset()

    expect(theme.current.value).toBe('syncify')
    expect(document.documentElement.dataset.theme).toBe('syncify')
    expect(localStorage.getItem(STORAGE_KEY)).toBe('syncify')

    expect(theme.dynamicCoverEnabled.value).toBe(false)
    expect(document.documentElement.dataset.dynamicCover).toBe('false')
    expect(localStorage.getItem(DYNAMIC_COVER_KEY)).toBe('false')

    expect(density.density.value).toBe('cozy')
    expect(document.documentElement.dataset.density).toBe('cozy')
    expect(localStorage.getItem(DENSITY_STORAGE_KEY)).toBe('cozy')

    expect(tint.tintIntensity.value).toBe(1)
    expect(document.documentElement.style.getPropertyValue('--tint-k')).toBe('1')
    expect(localStorage.getItem(TINT_STORAGE_KEY)).toBe('1')

    errorSpy.mockRestore()
    wrapper.unmount()
  })
})

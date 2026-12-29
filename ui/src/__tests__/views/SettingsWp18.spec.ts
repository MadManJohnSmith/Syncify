/**
 * QA WP-18: S-04/S-32, S-30, S-06, S-09, S-14, S-20.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import { useSyncSettings } from '@/composables/useSyncSettings'
import { useMetadataSettings } from '@/composables/useMetadataSettings'
import SettingsServices from '@/views/settings/SettingsServices.vue'
import SettingsMetadata from '@/views/settings/SettingsMetadata.vue'
import SettingsBackup from '@/views/settings/SettingsBackup.vue'
import SettingsComposition from '@/views/settings/SettingsComposition.vue'

const askConfirm = vi.hoisted(() => vi.fn())
vi.mock('@/composables/useToast', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/composables/useToast')>()),
  confirm: askConfirm,
  confirmDestructive: askConfirm,
}))

type Args = Record<string, any> | undefined
const calls: Array<{ command: string; args?: Args }> = []
const called = (command: string) => calls.filter(c => c.command === command)

function backend(handlers: Record<string, (args: Args) => unknown>) {
  mockInvoke((command, args) => {
    calls.push({ command, args: args as Args })
    return handlers[command]?.(args as Args) ?? null
  })
}

beforeEach(() => {
  resetMocks()
  calls.length = 0
  askConfirm.mockReset()
  useSyncSettings().servicePreferences.value = []
  document.body.innerHTML = ''
})

async function mounted<T>(component: T): Promise<VueWrapper> {
  const wrapper = mount(component as any, {
    attachTo: document.body,
    global: { stubs: { RouterLink: true } },
  })
  await flushPromises()
  await flushPromises()
  return wrapper as VueWrapper
}

const inBody = (testid: string) => document.body.querySelector<HTMLElement>(`[data-testid="${testid}"]`)

describe('Settings › Services (S-04, S-30)', () => {
  let disabled = ''

  beforeEach(() => {
    disabled = ''
    backend({
      get_services: () => [
        { id: 1, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
        { id: 3, name: 'apple_music', supports_download: 0, max_quality: 'lossless' },
      ],
      get_accounts: () => [1, 3].map(service_id => ({
        id: service_id * 10, service_id, service_name: service_id === 1 ? 'qobuz' : 'apple_music',
        display_name: `Account ${service_id}`, email: null, is_active: true, state: 'enabled',
      })),
      get_service_statuses: () => [],
      get_service_preferences: () => [],
      get_service_sync_settings: () => [],
      get_service_preferred_accounts: () => [],
      get_kv_settings: () => ({ dl_disabled_services: disabled }),
      save_setting: args => { disabled = args!.value },
      delete_account: () => ({ audio_files_deleted: 2, delete_audio: true }),
    })
  })

  it('a failed load of the switches locks them instead of overwriting the stored list', async () => {
    mockInvoke((command, args) => {
      calls.push({ command, args: args as Args })
      if (command === 'get_kv_settings') throw new Error('locked database')
      if (command === 'get_services') return [{ id: 1, name: 'qobuz', supports_download: 1, max_quality: 'hires' }]
      if (command === 'get_accounts') return [{ id: 10, service_id: 1, service_name: 'qobuz', display_name: 'A', email: null, is_active: true, state: 'enabled' }]
      if (command.startsWith('get_')) return []
      return null
    })
    const wrapper = await mounted(SettingsServices)
    const box = wrapper.get<HTMLInputElement>('[data-testid="service-card-qobuz"] [data-testid="service-card-enabled"]')

    expect(box.element.disabled).toBe(true)
    await box.trigger('change')
    await flushPromises()
    expect(called('save_setting')).toHaveLength(0)
  })

  it('the download switch persists its own setting and never touches the account', async () => {
    const wrapper = await mounted(SettingsServices)
    const box = () => wrapper.get<HTMLInputElement>('[data-testid="service-card-qobuz"] [data-testid="service-card-enabled"]')
    expect(box().element.checked).toBe(true)

    await box().setValue(false)
    await flushPromises()

    expect(called('save_setting')[0].args).toEqual({ key: 'dl_disabled_services', value: 'qobuz' })
    expect(box().element.checked).toBe(false)
    expect(called('toggle_account_active')).toHaveLength(0)
    expect(called('set_active_account')).toHaveLength(0)

    await box().setValue(true)
    await flushPromises()
    expect(disabled).toBe('')
  })

  it('a service without downloads cannot be switched', async () => {
    const wrapper = await mounted(SettingsServices)
    const box = wrapper.get<HTMLInputElement>('[data-testid="service-card-apple_music"] [data-testid="service-card-enabled"]')
    expect(box.element.disabled).toBe(true)
    expect(box.element.checked).toBe(false)
  })

  it('removing an account uses delete_account with the audio choice', async () => {
    const wrapper = await mounted(SettingsServices)
    await wrapper.get('[data-testid="settings-account-remove-10"]').trigger('click')
    await flushPromises()
    expect(called('delete_account')).toHaveLength(0)

    inBody('settings-remove-account-audio')!.click()
    inBody('settings-remove-account-confirm')!.click()
    await flushPromises()

    expect(called('delete_account')[0].args).toEqual({ accountId: 10, deleteAudio: true })
    expect(called('remove_account')).toHaveLength(0)
  })
})

describe('Settings › Metadata (S-06, S-14)', () => {
  beforeEach(() => {
    backend({
      preview_library_enrichment: () => { throw new Error('preview boom') },
      get_metadata_preferences: () => ({ ...useMetadataSettings().settings, enable_lastfm: false }),
      update_metadata_preferences: () => { throw new Error('disk full') },
    })
  })

  it('offers no selection run and shows the failure with no invented sources', async () => {
    const wrapper = await mounted(SettingsMetadata)
    expect(wrapper.get<HTMLButtonElement>('[data-testid="enrichment-mode-selection"]').element.disabled).toBe(true)
    expect(wrapper.find('[data-testid="enrichment-error"]').exists()).toBe(true)
    expect(wrapper.get('[data-testid="enrichment-sources"]').text()).toBe('—')
  })

  it('a failed save puts the stored value back', async () => {
    const metadata = useMetadataSettings()
    await metadata.loadSettings()
    metadata.settings.enable_lastfm = true
    await expect(metadata.saveSettings()).rejects.toThrow()
    expect(metadata.settings.enable_lastfm).toBe(false)
  })
})

describe('Settings › Backup (S-09)', () => {
  beforeEach(() => {
    localStorage.clear()
    backend({
      import_library: args => {
        if (!args?.ignoreChecksumError) throw new Error('Backup file checksum mismatch (expected a, got b)')
        return { message: 'ok', settings_rows_restored: 1, accounts_restored: 0 }
      },
    })
  })

  it('warns, offers "Import anyway" on a checksum error and reloads shared settings', async () => {
    askConfirm.mockResolvedValue(true)
    const wrapper = await mounted(SettingsBackup)
    await wrapper.get('input[type="text"]').setValue('/home/u/Downloads/b.json')
    await wrapper.findAll('button').find(b => b.classes().includes('bg-info'))!.trigger('click')
    expect(wrapper.find('[data-testid="backup-settings-warning"]').exists()).toBe(true)
    await wrapper.findAll('button').filter(b => b.classes().includes('bg-info')).slice(-1)[0].trigger('click')
    await flushPromises()

    expect(called('import_library')).toHaveLength(2)
    for (const command of ['get_metadata_preferences', 'get_service_preferences', 'get_tray_settings']) {
      expect(called(command).length).toBeGreaterThan(0)
    }
    expect(wrapper.find('[data-testid="backup-import-date"]').exists()).toBe(true)
  })
})

describe('Settings › Appearance composition (S-20)', () => {
  it('keeps the restart notice after leaving and reopening the tab', async () => {
    let stored = 'compatible'
    backend({
      get_composition_mode: () => stored,
      set_composition_mode: args => (stored = args!.mode),
    })
    const first = await mounted(SettingsComposition)
    await first.get('[data-testid="composition-mode-input-accelerated"]').setValue(true)
    await flushPromises()
    first.unmount()

    const again = await mounted(SettingsComposition)
    expect(again.find('[data-testid="composition-restart-notice"]').exists()).toBe(true)
  })
})

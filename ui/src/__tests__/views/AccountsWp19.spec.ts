/**
 * QA WP-19 (Accounts): S-29, S-33, S-36, S-37, S-38, S-45.
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'
import type { Account, Service, ServiceStatus } from '@/api/types'
import { TauriEvents } from '@/composables/useEventBus'
import AccountsView from '@/views/AccountsView.vue'

const SERVICES: Service[] = [{ id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' }]

const ACCOUNT: Account = {
  id: 701,
  service_id: 2,
  service_name: 'qobuz',
  display_name: 'Ana Qobuz',
  email: 'ana@qobuz.example',
  is_active: true,
  state: 'enabled',
  last_synced: null,
  created_at: '2026-11-18T10:00:00Z',
  credentials_invalid: false,
  invalid_reason: null,
  last_auth_error: null,
}

const STATUS: ServiceStatus = {
  name: 'qobuz',
  connected: true,
  account_email: ACCOUNT.email,
  library_count: 0,
  favorites_count: 0,
  playlists_count: 0,
  last_synced: null,
  credentials_invalid: false,
  invalid_reason: null,
  last_auth_error: null,
}

let calls: { command: string; args: Record<string, unknown> | undefined }[] = []
let preferencesFail = false

function install() {
  calls = []
  preferencesFail = false
  mockInvoke((command, args) => {
    calls.push({ command, args: args as Record<string, unknown> | undefined })
    if (command === 'get_services') return SERVICES
    if (command === 'get_accounts') return [ACCOUNT]
    if (command === 'get_service_statuses') return [STATUS]
    if (command === 'get_service_import_preferences') {
      if (preferencesFail) throw new Error('database is locked')
      return { service_name: 'qobuz', favorite_tracks: false }
    }
    if (command === 'reauthenticate_account' || command === 'start_account_login') {
      return { service: 'qobuz', profile_key: 'pk' }
    }
    if (command === 'is_account_login_active') return true
    if (command === 'list_library_roots') return [{ path: '/music', last_scan: null, tracks: 3 }]
    return []
  })
}

const sent = (command: string) => calls.filter(call => call.command === command)

async function mountAccounts(): Promise<VueWrapper> {
  const wrapper = mount(AccountsView, {
    attachTo: document.body,
    global: { stubs: { SpotifyApiConfigCard: true, AccountSyncProfile: true, teleport: true } },
  })
  await flushPromises()
  return wrapper
}

async function openSettings(wrapper: VueWrapper, tab: 'import' | 'account') {
  await wrapper.find('[data-testid="service-card-qobuz"] [aria-label^="Service settings"]').trigger('click')
  await flushPromises()
  if (tab === 'account') {
    await wrapper.findAll('.modal-tabs [role="tab"]')[1]!.trigger('click')
    await flushPromises()
  }
}

describe('Accounts — QA WP-19', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    document.body.innerHTML = ''
    install()
  })

  it('S-29/S-37: a row Reconnect re-authenticates that account and closes the modal', async () => {
    const wrapper = await mountAccounts()
    await openSettings(wrapper, 'account')
    const row = wrapper.find('[data-testid="settings-account-row-701"]')
    await row.findAll('button').find(b => b.text() === 'Reconnect')!.trigger('click')
    await flushPromises()

    expect(sent('reauthenticate_account')[0]?.args).toEqual({ accountId: 701 })
    expect(sent('start_account_login')).toHaveLength(0)
    expect(wrapper.find('[data-testid="settings-account-row-701"]').exists()).toBe(false)
    wrapper.unmount()
  })

  it('S-36: a failed preferences load cannot be saved over the stored ones', async () => {
    const wrapper = await mountAccounts()
    preferencesFail = true
    await openSettings(wrapper, 'import')

    const save = () => wrapper.find('[data-testid="import-preferences-save"]')
    expect(wrapper.find('[data-testid="import-preferences-error"]').exists()).toBe(true)
    expect(save().attributes('disabled')).toBeDefined()

    preferencesFail = false
    await wrapper.find('[data-testid="import-preferences-retry"]').trigger('click')
    await flushPromises()
    expect(save().attributes('disabled')).toBeUndefined()

    await wrapper.findAll('.modal-tabs [role="tab"]')[1]!.trigger('click')
    expect(save().exists()).toBe(false)
    expect(sent('update_service_import_preferences')).toHaveLength(0)
    wrapper.unmount()
  })

  it('S-38: Remove and Re-sync are disabled while the service is syncing', async () => {
    const wrapper = await mountAccounts()
    emitMockEvent(TauriEvents.SYNC_PROGRESS, { service: 'qobuz' })
    await flushPromises()
    await openSettings(wrapper, 'account')

    for (const testid of ['account-remove-701', 'account-resync-701']) {
      expect(wrapper.find(`[data-testid="${testid}"]`).attributes('disabled')).toBeDefined()
    }
    expect(wrapper.find('[data-testid="account-syncing-reason-701"]').exists()).toBe(true)
    wrapper.unmount()
  })

  it('S-33: folders come from the backend with their own counts', async () => {
    const wrapper = await mountAccounts()
    const names = wrapper.findAll('[data-testid="library-path-name"]')
    expect(names.map(name => name.attributes('title'))).toEqual(['/music'])
    expect(sent('list_library_roots')).toHaveLength(1)
    expect(sent('get_library_stats')).toHaveLength(0)
    wrapper.unmount()
  })

  it('S-45: activity survives leaving the screen', async () => {
    const first = await mountAccounts()
    emitMockEvent(TauriEvents.SYNC_COMPLETE, { service: 'qobuz' })
    await flushPromises()
    const rows = first.findAll('[data-testid="activity-time"]').length
    expect(rows).toBeGreaterThan(0)
    first.unmount()

    const second = await mountAccounts()
    expect(second.findAll('[data-testid="activity-time"]')).toHaveLength(rows)
    second.unmount()
  })
})

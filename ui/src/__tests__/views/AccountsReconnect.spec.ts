/**
 * Reconnect an existing account without duplicating it (issue #94, ADR-0007
 * decision 13).
 *
 * The completed login says whether it refreshed an existing account
 * (`account_outcome: 'reconnected'`, with the identity that matched) or added a
 * different user of the same service (`'added'`). The view explains which case
 * happened and offers to open the account's card.
 */

import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { mockInvoke, resetMocks, emitMockEvent } from '../setup'
import { TauriEvents } from '@/api/tauri'
import type { Account, Service, ServiceStatus } from '@/api/types'
import AccountsView from '@/views/AccountsView.vue'

const SERVICES: Service[] = [
  { id: 1, name: 'spotify', supports_download: 0, max_quality: 'lossy' },
  { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
  { id: 3, name: 'tidal', supports_download: 1, max_quality: 'hires' },
  { id: 4, name: 'deezer', supports_download: 1, max_quality: 'lossless' },
  { id: 5, name: 'soundcloud', supports_download: 1, max_quality: 'lossless' },
  { id: 6, name: 'apple_music', supports_download: 0, max_quality: 'lossless' },
]

function disconnectedStatuses(): ServiceStatus[] {
  return SERVICES.map(service => ({
    name: service.name,
    connected: false,
    account_email: null,
    library_count: 0,
    favorites_count: 0,
    playlists_count: 0,
    last_synced: null,
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  }))
}

interface InvokeCall {
  command: string
  args?: Record<string, unknown>
}

function installBackend(state: {
  accounts: Account[]
  statuses: ServiceStatus[]
  calls: InvokeCall[]
}) {
  mockInvoke((command, args) => {
    state.calls.push({ command, args })
    if (command === 'get_services') return SERVICES
    if (command === 'get_accounts') return state.accounts
    if (command === 'get_service_statuses') return state.statuses
    if (command === 'get_service_preferences') return []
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
    if (command === 'get_download_settings') return {}
    if (command === 'refresh_account_identities') {
      return { checked: 0, updated: 0, unresolved: 0 }
    }
    if (command === 'get_kv_settings') {
      // #597: the test drives the Spotify reconnect flow, so its API
      // credentials are configured; the missing-credentials path has its own
      // spec (AccountsEmptyState).
      return { spotify_client_id: 'spotify-id', spotify_client_secret: '****abcd', spotify_redirect_uri: '' }
    }
    if (command === 'start_account_login') {
      return { service: args?.service, profile_key: 'pk-reconnect' }
    }
    return []
  })
}

async function mountAccounts(): Promise<VueWrapper> {
  const wrapper = mount(AccountsView, {
    global: { stubs: { SpotifyApiConfigCard: true } },
  })
  await flushPromises()
  return wrapper
}

const ANA: Account = {
  id: 801,
  service_id: 1,
  service_name: 'spotify',
  display_name: 'Ana',
  email: 'ana@spotify.example',
  is_active: true,
  state: 'enabled',
  last_synced: null,
  created_at: '2026-11-18T10:00:00Z',
  credentials_invalid: false,
  invalid_reason: null,
  last_auth_error: null,
}

const BEA: Account = { ...ANA, id: 802, display_name: 'Bea', email: 'bea@spotify.example' }

function connectedStatuses(): ServiceStatus[] {
  return disconnectedStatuses().map(status =>
    status.name === 'spotify' ? { ...status, connected: true, account_email: ANA.email } : status,
  )
}

async function completeLogin(wrapper: VueWrapper, payload: Record<string, unknown>) {
  await wrapper.find('.service-card [title="Link another account for this service"]').trigger('click')
  await flushPromises()
  emitMockEvent(TauriEvents.ACCOUNT_LOGIN_COMPLETED, { profile_key: 'pk-reconnect', ...payload })
  await flushPromises()
}

beforeEach(() => {
  resetMocks()
  vi.clearAllMocks()
  document.body.innerHTML = ''
})

describe('Reconnecting an existing account (#94)', () => {
  it('explains that the same user was reconnected, not duplicated', async () => {
    const state = { accounts: [ANA], statuses: connectedStatuses(), calls: [] as InvokeCall[] }
    installBackend(state)
    const wrapper = await mountAccounts()

    await completeLogin(wrapper, {
      account_id: ANA.id,
      account_outcome: 'reconnected',
      matched_by: 'external_user_id',
      display_name: 'Ana',
    })

    const notice = wrapper.find('[data-testid="login-resolution-notice"]')
    expect(notice.exists()).toBe(true)
    expect(notice.attributes('data-outcome')).toBe('reconnected')
    expect(notice.text()).toContain('Existing account reconnected')
    expect(notice.text()).toContain('No duplicate was created')
    expect(wrapper.findAll(`[data-testid="account-row-${ANA.id}"]`).length).toBe(1)
    wrapper.unmount()
  })

  it('names the email as the matching identity when that is how it was recognised', async () => {
    const state = { accounts: [ANA], statuses: connectedStatuses(), calls: [] as InvokeCall[] }
    installBackend(state)
    const wrapper = await mountAccounts()

    await completeLogin(wrapper, { account_id: ANA.id, account_outcome: 'reconnected', matched_by: 'email' })

    expect(wrapper.find('[data-testid="login-resolution-message"]').text()).toContain('the same email')
    wrapper.unmount()
  })

  it('explains that a different user of the same service was added as a new account', async () => {
    const state = { accounts: [ANA], statuses: connectedStatuses(), calls: [] as InvokeCall[] }
    installBackend(state)
    const wrapper = await mountAccounts()

    // The backend saves the second account before announcing the attempt.
    await wrapper.find('.service-card [title="Link another account for this service"]').trigger('click')
    await flushPromises()
    state.accounts = [ANA, BEA]
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_COMPLETED, {
      profile_key: 'pk-reconnect',
      account_id: BEA.id,
      account_outcome: 'added',
      matched_by: null,
    })
    await flushPromises()

    const notice = wrapper.find('[data-testid="login-resolution-notice"]')
    expect(notice.attributes('data-outcome')).toBe('added')
    expect(notice.text()).toContain('New account added')
    expect(notice.text()).toContain('different Spotify user')
    expect(notice.text()).toContain('other Spotify accounts are unchanged')
    wrapper.unmount()
  })

  it('opens the account card from the notice and can be dismissed', async () => {
    const state = { accounts: [ANA], statuses: connectedStatuses(), calls: [] as InvokeCall[] }
    installBackend(state)
    const wrapper = await mountAccounts()

    await completeLogin(wrapper, { account_id: ANA.id, account_outcome: 'reconnected', matched_by: 'external_user_id' })
    await wrapper.find('[data-testid="login-resolution-open"]').trigger('click')
    await flushPromises()

    // The settings modal (the account card) is teleported to <body>.
    expect(document.querySelector('.service-settings-overlay')?.textContent).toContain('Spotify Settings')
    expect(wrapper.find('[data-testid="login-resolution-notice"]').exists()).toBe(false)

    await completeLogin(wrapper, { account_id: ANA.id, account_outcome: 'reconnected', matched_by: 'email' })
    await wrapper.find('[data-testid="login-resolution-dismiss"]').trigger('click')
    expect(wrapper.find('[data-testid="login-resolution-notice"]').exists()).toBe(false)
    wrapper.unmount()
  })
})

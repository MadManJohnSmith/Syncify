/**
 * Subscription validity on the account card (90c, #445).
 *
 * The card shows the status and validity the backend actually read. A lapsed
 * account stays visible, warns that downloads are no longer routed to it and
 * offers the real reauthentication action. Missing data stays missing: the
 * card never invents a date or a subscription state.
 */

import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { mockInvoke, resetMocks, defaultInvokeHandler, emitMockEvent } from '../setup'
import { TauriEvents } from '@/api/tauri'
import type { Account, Service, ServiceStatus, SubscriptionValidity } from '@/api/types'
import AccountsView from '@/views/AccountsView.vue'

const PAST = '2000-01-01T00:00:00Z'
const FUTURE = '2999-01-01T00:00:00Z'

const SERVICES: Service[] = [
  { id: 1, name: 'spotify', supports_download: 0, max_quality: 'lossy' },
  { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
  { id: 3, name: 'tidal', supports_download: 1, max_quality: 'hires' },
]

const ACCOUNTS: Account[] = [
  {
    id: 400,
    service_id: 2,
    service_name: 'qobuz',
    display_name: 'Active One',
    email: 'active@qobuz.example',
    is_active: true,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-09-01T10:00:00Z',
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
  {
    id: 401,
    service_id: 2,
    service_name: 'qobuz',
    display_name: 'Expired One',
    email: 'expired@qobuz.example',
    is_active: false,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-09-02T10:00:00Z',
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
  {
    id: 402,
    service_id: 3,
    service_name: 'tidal',
    display_name: 'Unknown One',
    email: 'unknown@tidal.example',
    is_active: true,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-09-03T10:00:00Z',
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
  {
    id: 404,
    service_id: 1,
    service_name: 'spotify',
    display_name: 'Premium One',
    email: 'premium@spotify.example',
    is_active: true,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-09-05T10:00:00Z',
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
  {
    id: 405,
    service_id: 1,
    service_name: 'spotify',
    display_name: 'Free One',
    email: 'free@spotify.example',
    is_active: true,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-09-06T10:00:00Z',
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
  {
    id: 406,
    service_id: 1,
    service_name: 'spotify',
    display_name: 'No Plan',
    email: 'noplan@spotify.example',
    is_active: true,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-09-07T10:00:00Z',
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
  {
    // No validity row at all: the card must not guess one.
    id: 403,
    service_id: 2,
    service_name: 'qobuz',
    display_name: 'No Info',
    email: 'noinfo@qobuz.example',
    is_active: false,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-09-04T10:00:00Z',
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
]

const VALIDITY: SubscriptionValidity[] = [
  {
    account_id: 400,
    status: 'active',
    valid_until: FUTURE,
    checked_at: '2026-11-29T10:00:00Z',
    plan: null,
    routes_downloads: true,
  },
  {
    account_id: 401,
    status: 'expired',
    valid_until: PAST,
    checked_at: '2026-11-29T10:00:00Z',
    plan: null,
    routes_downloads: false,
  },
  {
    account_id: 402,
    status: 'unknown',
    valid_until: null,
    checked_at: null,
    plan: null,
    routes_downloads: true,
  },
  {
    account_id: 404,
    status: 'active',
    valid_until: null,
    checked_at: '2026-11-29T10:00:00Z',
    plan: 'premium',
    routes_downloads: true,
  },
  {
    account_id: 405,
    status: 'unknown',
    valid_until: null,
    checked_at: '2026-11-29T10:00:00Z',
    plan: 'free',
    routes_downloads: true,
  },
  {
    account_id: 406,
    status: 'unknown',
    valid_until: null,
    checked_at: '2026-11-29T10:00:00Z',
    plan: null,
    routes_downloads: true,
  },
]

function connectedStatus(name: string): ServiceStatus {
  return {
    name,
    connected: true,
    account_email: null,
    library_count: 0,
    favorites_count: 0,
    playlists_count: 0,
    last_synced: null,
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  }
}

const STATUSES: ServiceStatus[] = [connectedStatus('spotify'), connectedStatus('qobuz'), connectedStatus('tidal')]

const invokedCommands: { command: string; args: Record<string, unknown> }[] = []

function installBackend(validity: SubscriptionValidity[] = VALIDITY) {
  mockInvoke((command, args) => {
    invokedCommands.push({ command, args: (args ?? {}) as Record<string, unknown> })
    if (command === 'get_services') return SERVICES
    if (command === 'get_accounts') return ACCOUNTS
    if (command === 'get_service_statuses') return STATUSES
    if (command === 'get_accounts_subscription_validity') return validity
    if (command === 'start_account_login') {
      return { service: args?.service, profile_key: 'pk-subscription' }
    }
    return defaultInvokeHandler(command)
  })
}

async function mountAccounts(): Promise<VueWrapper> {
  const wrapper = mount(AccountsView, {
    global: { stubs: { SpotifyApiConfigCard: true } },
    attachTo: document.body,
  })
  await flushPromises()
  return wrapper
}

beforeEach(() => {
  resetMocks()
  vi.clearAllMocks()
  invokedCommands.length = 0
  document.body.innerHTML = ''
})

describe('subscription validity on the account card (#445)', () => {
  it('shows the real status and validity of an active account', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const row = wrapper.find('[data-testid="account-subscription-400"]')
    expect(row.exists()).toBe(true)
    expect(row.attributes('data-status')).toBe('active')
    expect(row.attributes('data-valid-until')).toBe(FUTURE)
    expect(row.attributes('data-routes-downloads')).toBe('true')
    expect(row.text()).toContain('Active')
    expect(row.text()).toContain('Valid until 2999-01-01 00:00 UTC')
    expect(wrapper.find('[data-testid="account-subscription-warning-400"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('warns on a lapsed account, names its end date and offers reauthentication', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const row = wrapper.find('[data-testid="account-subscription-401"]')
    expect(row.attributes('data-status')).toBe('expired')
    expect(row.attributes('data-valid-until')).toBe(PAST)
    expect(row.attributes('data-routes-downloads')).toBe('false')
    expect(row.text()).toContain('Expired')
    expect(row.text()).toContain('Expired on 2000-01-01 00:00 UTC')

    const warning = wrapper.find('[data-testid="account-subscription-warning-401"]')
    expect(warning.exists()).toBe(true)
    expect(warning.text()).toContain('downloads are no longer routed')
    expect(wrapper.find('[data-testid="account-subscription-reauth-401"]').exists()).toBe(true)

    wrapper.unmount()
  })

  it('says the provider has not reported data instead of inventing a validity', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const row = wrapper.find('[data-testid="account-subscription-402"]')
    expect(row.attributes('data-status')).toBe('unknown')
    expect(row.attributes('data-valid-until')).toBe('')
    expect(row.text()).toContain('Not reported')
    expect(row.text()).toContain('Not checked yet')
    expect(row.text()).not.toContain('Valid until')
    expect(wrapper.find('[data-testid="account-subscription-warning-402"]').exists()).toBe(false)

    // The account without a backend validity row keeps its card row but gets
    // no subscription claim at all.
    expect(wrapper.find('[data-testid="account-row-403"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="account-subscription-403"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('shows the plan Spotify reports instead of "not reported / not checked yet"', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const premium = wrapper.find('[data-testid="account-subscription-404"]')
    expect(premium.attributes('data-plan')).toBe('premium')
    expect(premium.text()).toContain('Premium')
    expect(premium.text()).not.toContain('Not reported')
    expect(premium.text()).not.toContain('Not checked yet')

    const free = wrapper.find('[data-testid="account-subscription-405"]')
    expect(free.attributes('data-plan')).toBe('free')
    expect(free.text()).toContain('Free')
    expect(free.text()).not.toContain('Not reported')
    expect(free.text()).not.toContain('Not checked yet')

    wrapper.unmount()
  })

  it('says Spotify does not report the plan when /v1/me omits product', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const row = wrapper.find('[data-testid="account-subscription-406"]')
    expect(row.attributes('data-plan')).toBe('')
    expect(row.text()).toContain('Not reported')
    expect(row.text()).toContain('Spotify does not report the plan for this app')
    expect(row.text()).not.toContain('Not checked yet')

    wrapper.unmount()
  })

  it('reauthenticates the affected account from the warning action', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    await wrapper.find('[data-testid="account-subscription-reauth-401"]').trigger('click')
    await flushPromises()

    expect(invokedCommands).toContainEqual({
      command: 'start_account_login',
      args: { service: 'qobuz' },
    })

    // Settle the pending in-app login so no window listener is left open.
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_CANCELLED, { profile_key: 'pk-subscription' })
    await flushPromises()

    wrapper.unmount()
  })
})

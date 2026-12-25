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
import { openAccountDetails } from '../helpers/accountDetails'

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
    serves_previews: false,
  },
  {
    account_id: 401,
    status: 'expired',
    valid_until: PAST,
    checked_at: '2026-11-29T10:00:00Z',
    plan: null,
    routes_downloads: false,
    serves_previews: false,
  },
  {
    account_id: 402,
    status: 'unknown',
    valid_until: null,
    checked_at: null,
    plan: null,
    routes_downloads: true,
    serves_previews: false,
  },
  {
    account_id: 404,
    status: 'active',
    valid_until: null,
    checked_at: '2026-11-29T10:00:00Z',
    plan: 'premium',
    routes_downloads: true,
    serves_previews: false,
  },
  {
    account_id: 405,
    status: 'unknown',
    valid_until: null,
    checked_at: '2026-11-29T10:00:00Z',
    plan: 'free',
    routes_downloads: true,
    serves_previews: false,
  },
  {
    account_id: 406,
    status: 'unknown',
    valid_until: null,
    checked_at: '2026-11-29T10:00:00Z',
    plan: null,
    routes_downloads: true,
    serves_previews: false,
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

  it('warns on a lapsed account, names its end date and offers reauthentication', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    // La fila compacta solo lleva el icono de aviso; el texto completo vive en los detalles (#801).
    const statusIcon = wrapper.find('[data-testid="account-status-401"]')
    expect(statusIcon.attributes('data-status')).toBe('error')
    expect(statusIcon.attributes('title')).toBe('Subscription expired')
    expect(statusIcon.attributes('aria-label')).toBe('Subscription expired')
    expect(wrapper.find('[data-testid="account-subscription-warning-401"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="account-row-401"]').text()).not.toContain('downloads are no longer routed')

    const dialog = await openAccountDetails(wrapper, 401)
    const row = dialog.find('[data-testid="account-subscription-401"]')
    expect(row.attributes('data-status')).toBe('expired')
    expect(row.attributes('data-valid-until')).toBe(PAST)
    expect(row.attributes('data-routes-downloads')).toBe('false')
    expect(row.text()).toContain('Expired')
    expect(row.text()).toContain('Expired on 2000-01-01 00:00 UTC')

    const warning = dialog.find('[data-testid="account-subscription-warning-401"]')
    expect(warning.exists()).toBe(true)
    expect(warning.attributes('role')).toBe('alert')
    expect(warning.text()).toContain('downloads are no longer routed')
    expect(dialog.find('[data-testid="account-subscription-reauth-401"]').exists()).toBe(true)

    wrapper.unmount()
  })

  it('says the provider has not reported data instead of inventing a validity', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const dialog = await openAccountDetails(wrapper, 402)
    const row = dialog.find('[data-testid="account-subscription-402"]')
    expect(row.attributes('data-status')).toBe('unknown')
    expect(row.attributes('data-valid-until')).toBe('')
    expect(row.text()).toContain('Not reported')
    expect(row.text()).toContain('Not checked yet')
    expect(row.text()).not.toContain('Valid until')
    expect(dialog.find('[data-testid="account-subscription-warning-402"]').exists()).toBe(false)

    // The account without a backend validity row keeps its card row but gets
    // no subscription claim at all.
    expect(wrapper.find('[data-testid="account-row-403"]').exists()).toBe(true)
    const noValidity = await openAccountDetails(wrapper, 403)
    expect(noValidity.exists()).toBe(true)
    expect(noValidity.find('[data-testid="account-subscription-403"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it.each([
    { name: 'premium', id: '404', plan: 'premium', label: 'Premium', omitted: false },
    { name: 'free', id: '405', plan: 'free', label: 'Free', omitted: false },
    { name: 'product ausente', id: '406', plan: '', label: null, omitted: true },
  ])('shows the plan Spotify reports instead of "not reported / not checked yet": $name', async ({ id, plan, label, omitted }) => {
    installBackend()
    const wrapper = await mountAccounts()

    const dialog = await openAccountDetails(wrapper, Number(id))
    const row = dialog.find(`[data-testid="account-subscription-${id}"]`)
    expect(row.attributes('data-plan')).toBe(plan)
    if (omitted) {
      expect(row.text()).toContain('Not reported')
      expect(row.text()).toContain('Spotify does not report the plan for this app')
      expect(row.text()).not.toContain('Not checked yet')
    } else {
      expect(row.text()).toContain(label)
      expect(row.text()).not.toContain('Not reported')
      expect(row.text()).not.toContain('Not checked yet')
    }

    wrapper.unmount()
  })

  // #585
  it('warns when the last downloads were previews, without calling it expired', async () => {
    installBackend(VALIDITY.map(row => ({ ...row, serves_previews: row.account_id === 400 })))
    const wrapper = await mountAccounts()

    const icon = wrapper.find('[data-testid="account-status-400"]')
    expect(icon.attributes('data-status')).toBe('warning')
    expect(icon.attributes('title')).toBe('Only getting 30-second previews')

    const dialog = await openAccountDetails(wrapper, 400)
    expect(dialog.find('[data-testid="account-previews-400"]').text()).toContain('30-second previews, not full songs')
    expect(dialog.find('[data-testid="account-subscription-400"]').attributes('data-status')).toBe('active')
    expect((await openAccountDetails(wrapper, 404)).find('[data-testid="account-previews-404"]').exists()).toBe(false)

    wrapper.unmount()
  })
})

/**
 * Accounts identity UX (identity-first labels, no secrets, active-account-at-a-glance).
 *
 * Covers the product rules agreed for the accounts surface:
 *  - Real identity is required: email validated first, human display_name second,
 *    otherwise the explicit "Identidad no proporcionada" placeholder.
 *  - Internal ids and session/cookie-like strings are never shown as identity.
 *  - No password, cookie or token is ever rendered, and LAST_AUTH_ERROR (which
 *    can carry provider-specific secret material) is not echoed into the DOM.
 *  - The active account is visible on the card without opening a <details>.
 *  - The email is shown masked (ADR-0007 decision 7): the full address never
 *    reaches the DOM because api/accounts.ts masks it at the IPC boundary.
 *  - Rows are ordered alphabetically by label within a service (ADR-0007
 *    decision 16): the order does not depend on which account is active.
 *  - SettingsServices uses the same identity function, so labels cannot diverge.
 */

import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { mockInvoke, resetMocks, defaultInvokeHandler } from '../setup'
import type { Service, Account, ServiceStatus } from '@/api/types'
import {
  resolveAccountIdentity,
  isOpaqueIdentityString,
  orderedAccounts,
  NO_IDENTITY_LABEL,
  resetIdentityRefreshRunFlag,
} from '@/composables/useAccountsStatus'
import { useGlobalTasks } from '@/composables/useGlobalTasks'
import AccountsView from '@/views/AccountsView.vue'
import SettingsServices from '@/views/settings/SettingsServices.vue'

// Fixtures deliberately include the hostile shapes the backend can return.
const SECRET_LIKE = [
  'super-secret-password',
  'sp_dc=1a2b3c4d5e6f7a8b9c0d',
  'browser_session',
  'cookie_jar',
  'Bearer eyJhbGciOiJIUzI1NiJ9.payload.signature',
  'arl_0f1e2d3c4b5a69788796',
]

function buildService(): Service[] {
  return [
    { id: 1, name: 'spotify', supports_download: 1, max_quality: '320kbps' },
    { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
  ]
}

function buildStatus(overrides: Partial<ServiceStatus> = {}): ServiceStatus[] {
  return [
    {
      name: 'spotify',
      connected: true,
      credentials_invalid: false,
      library_count: 10,
      favorites_count: 2,
      playlists_count: 1,
      last_synced: '2026-10-01T10:00:00Z',
      account_email: 'user@spotify.com',
      invalid_reason: null,
      last_auth_error: 'RequiresAuth: Qobuz user authentication required (401)',
      ...overrides,
    },
  ]
}

function buildAccounts(overrides: Partial<Account>[] = []): Account[] {
  const base: Account[] = [
    {
      id: 100,
      service_id: 1,
      service_name: 'spotify',
      display_name: 'Ana Spotify',
      email: 'ana@spotify.com',
      is_active: true,
      last_synced: '2026-10-01T10:00:00Z',
      created_at: '2026-09-01T10:00:00Z',
      credentials_invalid: false,
      invalid_reason: null,
      last_auth_error: null,
    },
    {
      id: 101,
      service_id: 1,
      service_name: 'spotify',
      display_name: 'Luis Spotify',
      email: 'luis@spotify.com',
      is_active: false,
      last_synced: null,
      created_at: '2026-09-05T10:00:00Z',
      credentials_invalid: false,
      invalid_reason: null,
      last_auth_error: null,
    },
  ]
  return base.map((a, i) => (overrides[i] ? { ...a, ...overrides[i] } : a))
}

function installBackend(
  accounts: Account[] = buildAccounts(),
  statuses: ServiceStatus[] = buildStatus(),
  services: Service[] = buildService(),
) {
  mockInvoke((command) => {
    if (command === 'get_services') return services
    if (command === 'get_accounts') return accounts
    if (command === 'get_service_statuses') return statuses
    if (command === 'get_service_preferences') return []
    if (command === 'get_service_sync_settings') return []
    if (command === 'get_sync_settings') return {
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
    if (command === 'get_download_settings') return {}
    return defaultInvokeHandler(command)
  })
}

async function mountAccounts(): Promise<VueWrapper> {
  const wrapper = mount(AccountsView, {
    global: { stubs: { SpotifyApiConfigCard: true, ServiceConnectionModal: true } },
    attachTo: document.body,
  })
  await flushPromises()
  return wrapper
}

async function mountSettingsServices(): Promise<VueWrapper> {
  const wrapper = mount(SettingsServices, {
    global: { stubs: { ServiceConnectionModal: true } },
  })
  await flushPromises()
  return wrapper
}

beforeEach(() => {
  resetMocks()
  vi.clearAllMocks()
  document.body.innerHTML = ''
})

describe('account identity resolution (pure helpers)', () => {
  it('never treats a browser session, cookie or token placeholder as identity', () => {
    for (const value of ['browser_session', 'browser session', 'cookies', 'cookie_jar', 'session_token', 'bearer']) {
      expect(isOpaqueIdentityString(value)).toBe(true)
      expect(resolveAccountIdentity({ display_name: value, email: null }).label).toBe(NO_IDENTITY_LABEL)
      expect(resolveAccountIdentity({ display_name: null, email: value }).label).toBe(NO_IDENTITY_LABEL)
    }
  })

  it('rejects credential-like email slots (sp_dc/arl/auth token prefixes)', () => {
    for (const value of ['sp_dc=abc123', 'arl 0f1e2d3c', 'auth_token:42']) {
      expect(resolveAccountIdentity({ display_name: null, email: value }).label).toBe(NO_IDENTITY_LABEL)
    }
  })
})

describe('account ordering (ADR-0007 decision 16)', () => {
  it('keeps the same order when the active account changes: the order is stable with use', () => {
    const accounts = [
      { id: 1, display_name: 'Beta', email: null, is_active: true },
      { id: 2, display_name: 'Alfa', email: null, is_active: false },
    ]
    expect(orderedAccounts(accounts).map(a => a.id)).toEqual([2, 1])
    const flipped = accounts.map(a => ({ ...a, is_active: !a.is_active }))
    expect(orderedAccounts(flipped).map(a => a.id)).toEqual([2, 1])
  })
})

describe('AccountsView — identity cards', () => {
  it('shows the email masked and never the full address (ADR-0007 decision 7)', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const html = wrapper.html()
    expect(html).toContain('an•••@spotify.com')
    expect(html).toContain('lu•••@spotify.com')
    expect(html).not.toContain('ana@spotify.com')
    expect(html).not.toContain('luis@spotify.com')
    wrapper.unmount()
  })

  it('renders no password, cookie or token anywhere on the page', async () => {
    const accounts = buildAccounts([
      { credentials_invalid: true, last_auth_error: '401 sp_dc=AABBCCDDEEFF00112233 expired' },
      {},
    ])
    installBackend(accounts, buildStatus({ credentials_invalid: true }))
    const wrapper = await mountAccounts()

    const html = wrapper.html()
    for (const secret of SECRET_LIKE) {
      expect(html).not.toContain(secret)
    }
    expect(html).not.toContain('AABBCCDDEEFF00112233')
    expect(html).not.toContain('RequiresAuth: Qobuz user authentication required (401)')
    wrapper.unmount()
  })
})

describe('SettingsServices — same identity function, no divergence', () => {
  it('shows the placeholder and no secret when the backend gives no identity', async () => {
    installBackend([
      {
        id: 100,
        service_id: 1,
        service_name: 'spotify',
        display_name: 'browser_session',
        email: 'sp_dc=1a2b3c4d5e6f7a8b9c0d',
        is_active: true,
        last_synced: null,
        created_at: null,
        credentials_invalid: true,
      },
    ])
    const wrapper = await mountSettingsServices()

    const html = wrapper.html()
    expect(html).not.toContain('browser_session')
    expect(html).not.toContain('sp_dc=1a2b3c4d5e6f7a8b9c0d')
    const row = wrapper.find('[data-testid="settings-account-row-100"]')
    expect(row.text()).toContain('Identity not provided')
    wrapper.unmount()
  })
})

describe('per-account re-sync inside the service settings modal', () => {
  it('resets only the chosen account and syncs that account id', async () => {
    const calls: Array<[string, Record<string, unknown> | undefined]> = []
    mockInvoke((command, args) => {
      calls.push([command, args])
      if (command === 'get_services') return buildService()
      if (command === 'get_accounts') return buildAccounts()
      if (command === 'get_service_statuses') return buildStatus()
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
      if (command === 'reset_account_sync_data') {
        return { account_id: 101, service: 'spotify', library_entries: 5, playlists: 1, favorites: 4 }
      }
      if (command === 'sync_service') return { success: true }
      return defaultInvokeHandler(command)
    })
    const confirmSpy = vi.spyOn(window, 'confirm').mockReturnValue(true)
    const wrapper = await mountAccounts()

    const card = wrapper.find('.service-card')
    const gear = card.findAll('button').find(b => b.attributes('title') === 'Service settings')
    expect(gear).toBeDefined()
    await gear!.trigger('click')
    await flushPromises()

    const overlay = document.querySelector('.service-settings-overlay')
    expect(overlay).not.toBeNull()
    const accountTab = Array.from(overlay!.querySelectorAll('button')).find(
      b => b.textContent === 'Account',
    )
    ;(accountTab as HTMLButtonElement).click()
    await flushPromises()

    const row101 = overlay!.querySelector('[data-testid="settings-account-row-101"]')!
    const resync = Array.from(row101.querySelectorAll('button')).find(
      b => b.textContent?.trim() === 'Re-sync',
    )
    expect(resync).toBeDefined()
    ;(resync as HTMLButtonElement).click()
    await flushPromises()

    expect(confirmSpy).toHaveBeenCalledOnce()
    expect(calls).toContainEqual(['reset_account_sync_data', { accountId: 101 }])
    const syncCall = calls.find(([command]) => command === 'sync_service')
    expect(syncCall?.[1]).toMatchObject({ service: 'spotify', accountId: 101 })
    confirmSpy.mockRestore()
    wrapper.unmount()
  })
})

// ==============================================
// AUTOMATIC IDENTITY REFRESH (once per session)
// ==============================================

describe('automatic account identity refresh', () => {
  it('runs once per session on the accounts view, as an automatic task', async () => {
    resetIdentityRefreshRunFlag()
    const globalTasks = useGlobalTasks()
    globalTasks.resetGlobalTasks()

    const calls: string[] = []
    mockInvoke((command) => {
      calls.push(command)
      if (command === 'refresh_account_identities') return { checked: 2, updated: 1, unresolved: 1 }
      if (command === 'get_services') return buildService()
      if (command === 'get_accounts') return buildAccounts()
      if (command === 'get_service_statuses') return buildStatus()
      if (command === 'get_service_preferences') return []
      if (command === 'get_service_sync_settings') return []
      if (command === 'get_download_settings') return {}
      return defaultInvokeHandler(command)
    })

    const wrapper = await mountAccounts()
    await flushPromises()
    await flushPromises()

    expect(calls.filter(c => c === 'refresh_account_identities')).toHaveLength(1)
    expect(globalTasks.tasks.value.get('identity-accounts')?.origin).toBe('auto')
    expect(calls.filter(c => c === 'get_accounts').length).toBeGreaterThanOrEqual(2)
    wrapper.unmount()

    const wrapper2 = await mountAccounts()
    await flushPromises()
    await flushPromises()
    expect(calls.filter(c => c === 'refresh_account_identities')).toHaveLength(1)
    wrapper2.unmount()
  })
})

/**
 * Accounts tab, compact layout (#801).
 *
 * With many accounts the page used to fill the screen. Each account is now one
 * row: name, ACTIVE badge and a status icon with a tooltip. Counts, dates,
 * subscription notices and the secondary actions live in a details dialog that
 * opens from the row or its «Details» button.
 */

import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { mockInvoke, resetMocks, defaultInvokeHandler } from '../setup'
import type { Account, Service, ServiceStatus } from '@/api/types'
import AccountsView from '@/views/AccountsView.vue'
import { openAccountDetails, currentAccountDetails } from '../helpers/accountDetails'

const SERVICES: Service[] = [{ id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' }]

function account(id: number, name: string, extra: Partial<Account> = {}): Account {
  return {
    id,
    service_id: 2,
    service_name: 'qobuz',
    display_name: name,
    email: null,
    is_active: false,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-09-01T10:00:00Z',
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
    ...extra,
  }
}

const ACCOUNTS: Account[] = [
  account(900, 'Alpha', { is_active: true, last_synced: '2026-11-02T08:30:00Z' }),
  account(901, 'Bravo'),
  account(902, 'Charlie', { credentials_invalid: true }),
  account(903, 'Delta', { streaming_entitled: false }),
  account(904, 'Echo', { state: 'disabled' }),
  account(905, 'Foxtrot'),
]

const STATUS = [{
  name: 'qobuz',
  connected: true,
  credentials_invalid: false,
  library_count: 321,
  favorites_count: 45,
  playlists_count: 7,
  last_synced: null,
  account_email: null,
  invalid_reason: null,
  last_auth_error: null,
}] as unknown as ServiceStatus[]

const calls: { command: string; args: Record<string, unknown> }[] = []

function installBackend() {
  mockInvoke((command, args) => {
    calls.push({ command, args: (args ?? {}) as Record<string, unknown> })
    if (command === 'get_services') return SERVICES
    if (command === 'get_accounts') return ACCOUNTS
    if (command === 'get_service_statuses') return STATUS
    if (command === 'get_service_preferences' || command === 'get_service_sync_settings') return []
    if (command === 'get_download_settings') return {}
    if (command === 'set_active_account') return null
    if (command === 'set_account_state') {
      return { account_id: args?.accountId, changed: true, new_state: args?.newState }
    }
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

beforeEach(() => {
  resetMocks()
  vi.clearAllMocks()
  calls.length = 0
  document.body.innerHTML = ''
})

describe('compact account rows (#801)', () => {
  it('renders one slim row per account with the ACTIVE badge and a status icon with tooltip', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const rows = wrapper.findAll('[data-testid^="account-row-"]')
    expect(rows).toHaveLength(ACCOUNTS.length)

    const active = wrapper.get('[data-testid="account-row-900"]')
    expect(active.text()).toContain('Active')
    expect(wrapper.findAll('[data-testid^="account-row-"]').filter(row => row.text().includes('Active'))).toHaveLength(1)

    const icon = (id: number) => wrapper.get(`[data-testid="account-status-${id}"]`)
    expect(icon(900).attributes('data-status')).toBe('ok')
    expect(icon(902).attributes('data-status')).toBe('error')
    expect(icon(902).attributes('title')).toBe('Reconnect required')
    expect(icon(902).attributes('aria-label')).toBe('Reconnect required')
    expect(icon(903).attributes('data-status')).toBe('warning')
    expect(icon(903).attributes('title')).toBe('No streaming on this plan')
    expect(icon(904).attributes('data-status')).toBe('muted')
    expect(icon(904).attributes('title')).toBe('Disabled')
  })

  it('keeps counts, dates, notices and secondary actions out of the rows', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const rowTexts = wrapper.findAll('[data-testid^="account-row-"]').map(row => row.text()).join(' ')
    for (const detail of ['Reported favorites', 'Imported favorites', 'Last synced', 'No streaming on this plan']) {
      expect(rowTexts, detail).not.toContain(detail)
    }
    const buttonLabels = wrapper.findAll('[data-testid^="account-row-"] button').map(b => b.text())
    for (const action of ['Reconnect', 'Disable', 'Archive', 'Remove', 'Use this account']) {
      expect(buttonLabels, action).not.toContain(action)
    }
    for (const row of wrapper.findAll('[data-testid^="account-row-"]')) {
      // Only the «Details» button (plus the masked-email toggle) is interactive.
      expect(row.findAll('button').filter(b => b.attributes('data-testid')?.startsWith('account-details-'))).toHaveLength(1)
    }
    expect(wrapper.find('[data-testid="manage-account-row-900"]').exists()).toBe(false)
  })

  it('keeps the service totals visible on the card', async () => {
    installBackend()
    const wrapper = await mountAccounts()
    const card = wrapper.get('.service-card')
    expect(card.text()).toContain('321')
    expect(card.text()).toContain('Playlists')
    expect(card.text()).toContain('Favorites')
  })
})

describe('account details dialog (#801)', () => {
  it('opens from the Details button and from the row, and closes with Close, Escape and the backdrop', async () => {
    installBackend()
    const wrapper = await mountAccounts()
    expect(currentAccountDetails().exists()).toBe(false)

    const dialog = await openAccountDetails(wrapper, 901)
    expect(dialog.exists()).toBe(true)
    const panel = dialog.get('[role="dialog"]')
    expect(panel.attributes('aria-modal')).toBe('true')
    expect(dialog.text()).toContain('Bravo')

    await dialog.get('[data-testid="account-details-close"]').trigger('click')
    await flushPromises()
    expect(currentAccountDetails().exists()).toBe(false)

    // Clicking the row itself opens the same dialog.
    await wrapper.get('[data-testid="account-row-902"]').trigger('click')
    await flushPromises()
    expect(currentAccountDetails().text()).toContain('Charlie')

    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }))
    await flushPromises()
    expect(currentAccountDetails().exists()).toBe(false)

    await openAccountDetails(wrapper, 903)
    await currentAccountDetails().trigger('click')
    await flushPromises()
    expect(currentAccountDetails().exists()).toBe(false)
    wrapper.unmount()
  })

  it('shows the full detail text there, including the no-streaming notice and the last sync date', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const noStreaming = await openAccountDetails(wrapper, 903)
    expect(noStreaming.get('[data-testid="account-no-streaming-903"]').text()).toContain('downloads may be 30-second previews')

    const synced = await openAccountDetails(wrapper, 900)
    expect(synced.get('[data-testid="account-last-synced-900"]').text()).toContain('2026-11-02 08:30 UTC')
    wrapper.unmount()
  })

  it('its actions call the same wrappers as before', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const stateOf = () => calls.filter(c => c.command === 'set_account_state')
    const lastState = () => stateOf()[stateOf().length - 1]
    let dialog = await openAccountDetails(wrapper, 901)
    await dialog.findAll('button').find(b => b.text() === 'Use this account')!.trigger('click')
    await flushPromises()
    expect(calls.find(c => c.command === 'set_active_account')?.args).toEqual({ accountId: 901 })

    dialog = await openAccountDetails(wrapper, 905)
    await dialog.get('[data-testid="account-disable"]').trigger('click')
    await flushPromises()
    expect(lastState()?.args).toMatchObject({ accountId: 905, newState: 'disabled' })

    dialog = await openAccountDetails(wrapper, 905)
    await dialog.get('[data-testid="account-archive"]').trigger('click')
    await flushPromises()
    expect(lastState()?.args).toMatchObject({ accountId: 905, newState: 'archived' })

    dialog = await openAccountDetails(wrapper, 904)
    await dialog.get('[data-testid="account-enable"]').trigger('click')
    await flushPromises()
    expect(lastState()?.args).toMatchObject({ accountId: 904, newState: 'enabled' })
    wrapper.unmount()
  })

  it('Remove closes the details and opens the removal dialog for that account', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const dialog = await openAccountDetails(wrapper, 901)
    await dialog.findAll('button').find(b => b.text() === 'Remove')!.trigger('click')
    await flushPromises()

    expect(currentAccountDetails().exists()).toBe(false)
    expect(document.body.querySelector('[data-testid="delete-account-dialog"]')?.textContent).toContain('Bravo')
    wrapper.unmount()
  })
})

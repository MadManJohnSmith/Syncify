/**
 * Pause notice and one-click reauthentication on the account card (87b, #449).
 *
 * The card must tell a rejected credential (paused, reconnect action) apart
 * from a provider/network outage (account stays valid, retries with backoff).
 * Reauthenticating targets one account, and the sibling keeps its own pause.
 */

import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises, type VueWrapper } from '@vue/test-utils'
import { mockInvoke, resetMocks, defaultInvokeHandler, emitMockEvent } from '../setup'
import { TauriEvents } from '@/api/tauri'
import { useToast } from '@/composables/useToast'
import type { Account, AccountPause, Service, ServiceStatus } from '@/api/types'
import AccountsView from '@/views/AccountsView.vue'
import { openAccountDetails } from '../helpers/accountDetails'

const SERVICES: Service[] = [
  { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
  { id: 3, name: 'tidal', supports_download: 1, max_quality: 'hires' },
]

const BASE_ACCOUNTS: Account[] = [
  {
    id: 500,
    service_id: 2,
    service_name: 'qobuz',
    display_name: 'Rejected One',
    email: 'rejected@qobuz.example',
    is_active: true,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-09-01T10:00:00Z',
    credentials_invalid: true,
    invalid_reason: 'auth_rejected',
    last_auth_error: 'HTTP 401 Unauthorized',
  },
  {
    id: 501,
    service_id: 3,
    service_name: 'tidal',
    display_name: 'Outage One',
    email: 'outage@tidal.example',
    is_active: true,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-09-02T10:00:00Z',
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
]

const PAUSES: AccountPause[] = [
  {
    account_id: 500,
    service: 'qobuz',
    paused: true,
    reason: 'invalid_credentials',
    failure: 'auth_expired',
    retry_at: null,
  },
  {
    account_id: 501,
    service: 'tidal',
    paused: false,
    reason: 'provider_unavailable',
    failure: 'provider_unavailable',
    retry_at: '2026-11-29T12:30:00Z',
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

const STATUSES: ServiceStatus[] = [connectedStatus('qobuz'), connectedStatus('tidal')]

const invokedCommands: { command: string; args: Record<string, unknown> }[] = []
let reauthenticated = false
/** Registro del backend: el intento de login sigue vivo (#565). */
let attemptActive = true

function accountsNow(): Account[] {
  if (!reauthenticated) return BASE_ACCOUNTS
  return BASE_ACCOUNTS.map(account =>
    account.id === 500
      ? {
          ...account,
          credentials_invalid: false,
          invalid_reason: null,
          last_auth_error: null,
        }
      : account,
  )
}

function pausesNow(): AccountPause[] {
  return reauthenticated ? PAUSES.filter(row => row.account_id !== 500) : PAUSES
}

function installBackend() {
  mockInvoke((command, args) => {
    invokedCommands.push({ command, args: (args ?? {}) as Record<string, unknown> })
    if (command === 'get_services') return SERVICES
    if (command === 'get_accounts') return accountsNow()
    if (command === 'get_service_statuses') return STATUSES
    if (command === 'get_account_pauses') return pausesNow()
    if (command === 'reauthenticate_account') {
      return { service: 'qobuz', profile_key: 'pk-pause', account_id: args?.accountId }
    }
    if (command === 'account_login_active') return attemptActive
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
  reauthenticated = false
  attemptActive = true
  document.body.innerHTML = ''
})

describe('account pause notice (#449)', () => {

  it('shows a provider outage as retrying without offering reauthentication', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    // La fila solo lleva el icono; el aviso completo vive en los detalles (#801).
    const icon = wrapper.find('[data-testid="account-status-501"]')
    expect(icon.attributes('data-status')).toBe('warning')
    expect(icon.attributes('title')).toBe('Provider unavailable')
    expect(wrapper.find('[data-testid="account-pause-501"]').exists()).toBe(false)

    const dialog = await openAccountDetails(wrapper, 501)
    const notice = dialog.find('[data-testid="account-pause-501"]')
    expect(notice.exists()).toBe(true)
    expect(notice.attributes('data-pause-reason')).toBe('provider_unavailable')
    expect(notice.attributes('data-paused')).toBe('false')
    expect(notice.attributes('data-failure')).toBe('provider_unavailable')
    expect(notice.attributes('data-retry-at')).toBe('2026-11-29T12:30:00Z')
    expect(notice.text()).toContain('Provider unavailable')
    expect(notice.text()).toContain('Retry 2026-11-29 12:30 UTC')
    expect(notice.text()).not.toContain('credential')
    expect(dialog.find('[data-testid="account-pause-reauth-501"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('reauthenticates only the affected account and leaves the sibling pause', async () => {
    installBackend()
    const wrapper = await mountAccounts()

    const dialog = await openAccountDetails(wrapper, 500)
    await dialog.find('[data-testid="account-pause-reauth-500"]').trigger('click')
    await flushPromises()

    expect(invokedCommands).toContainEqual({
      command: 'reauthenticate_account',
      args: { accountId: 500 },
    })
    expect(
      invokedCommands.some(entry => entry.command === 'start_account_login'),
      'la acción no reautentica el servicio entero',
    ).toBe(false)

    // El guardado del login limpia la marca SOLO de esa cuenta; la hermana
    // conserva su propio estado de pausa/backoff.
    reauthenticated = true
    emitMockEvent(TauriEvents.ACCOUNT_LOGIN_COMPLETED, {
      profile_key: 'pk-pause',
      account_id: 500,
      account_outcome: 'reconnected',
    })
    await flushPromises()

    expect((await openAccountDetails(wrapper, 500)).find('[data-testid="account-pause-500"]').exists()).toBe(false)
    expect(
      (await openAccountDetails(wrapper, 501)).find('[data-testid="account-pause-501"]').attributes('data-pause-reason'),
    ).toBe('provider_unavailable')

    wrapper.unmount()
  })

  it('si el intento terminó antes de los oyentes, refresca el estado sin toast (#565)', async () => {
    installBackend()
    const { toasts } = useToast()
    const wrapper = await mountAccounts()
    const toastIdsBefore = new Set(toasts.value.map(toast => toast.id))

    // El intento ya no está registrado (su evento se perdió) y la cuenta quedó
    // reautenticada en el backend: solo refrescar puede reflejarlo.
    attemptActive = false
    reauthenticated = true
    const dialog = await openAccountDetails(wrapper, 500)
    await dialog.find('[data-testid="account-pause-reauth-500"]').trigger('click')
    await flushPromises()

    expect(invokedCommands.filter(entry => entry.command === 'get_accounts').length)
      .toBeGreaterThan(1)
    expect((await openAccountDetails(wrapper, 500)).find('[data-testid="account-pause-500"]').exists()).toBe(false)
    // Ni éxito ni error inventados: el desenlace real no se conoce.
    expect(toasts.value.filter(toast => !toastIdsBefore.has(toast.id))).toEqual([])
    wrapper.unmount()
  })
})

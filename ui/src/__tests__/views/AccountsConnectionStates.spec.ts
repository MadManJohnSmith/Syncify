import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { mockInvoke, resetMocks } from '../setup'
import type { Account, Service, ServiceStatus } from '@/api/types'
import AccountsView from '@/views/AccountsView.vue'

const SERVICES: Service[] = [
  { id: 1, name: 'spotify', supports_download: 0, max_quality: 'lossy' },
  { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
  { id: 3, name: 'tidal', supports_download: 1, max_quality: 'hires' },
  { id: 4, name: 'deezer', supports_download: 1, max_quality: 'lossless' },
]

const ACCOUNTS: Account[] = [
  {
    id: 101,
    service_id: 1,
    service_name: 'spotify',
    display_name: 'Spotify Main',
    email: 'spotify@example.com',
    is_active: true,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-11-18T10:00:00Z',
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
  {
    id: 102,
    service_id: 2,
    service_name: 'qobuz',
    display_name: 'Qobuz Checking',
    email: 'qobuz@example.com',
    is_active: true,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-11-18T10:00:00Z',
    credentials_invalid: true,
    invalid_reason: 'check_pending',
    last_auth_error: 'secret-token-must-never-render',
  },
  {
    id: 103,
    service_id: 3,
    service_name: 'tidal',
    display_name: 'Tidal Blocked',
    email: 'tidal@example.com',
    is_active: true,
    state: 'enabled',
    last_synced: null,
    created_at: '2026-11-18T10:00:00Z',
    credentials_invalid: true,
    invalid_reason: 'account_blocked',
    last_auth_error: 'secret-cookie-must-never-render',
  },
]

const STATUSES: ServiceStatus[] = [
  {
    name: 'spotify',
    connected: true,
    account_email: 'spotify@example.com',
    library_count: 10,
    favorites_count: 5,
    playlists_count: 1,
    last_synced: null,
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
  {
    name: 'qobuz',
    connected: true,
    account_email: 'qobuz@example.com',
    library_count: 0,
    favorites_count: 0,
    playlists_count: 0,
    last_synced: null,
    credentials_invalid: true,
    invalid_reason: 'check_pending',
    last_auth_error: 'secret-token-must-never-render',
  },
  {
    name: 'tidal',
    connected: true,
    account_email: 'tidal@example.com',
    library_count: 0,
    favorites_count: 0,
    playlists_count: 0,
    last_synced: null,
    credentials_invalid: true,
    invalid_reason: 'account_blocked',
    last_auth_error: 'secret-cookie-must-never-render',
  },
  {
    name: 'deezer',
    connected: false,
    account_email: null,
    library_count: 0,
    favorites_count: 0,
    playlists_count: 0,
    last_synced: null,
    credentials_invalid: false,
    invalid_reason: null,
    last_auth_error: null,
  },
]

function installBackend() {
  mockInvoke((command) => {
    if (command === 'get_services') return SERVICES
    if (command === 'get_accounts') return ACCOUNTS
    if (command === 'get_service_statuses') return STATUSES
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
    if (command === 'get_download_settings') return { download_path: '' }
    if (command === 'refresh_account_identities') return { checked: 0, updated: 0, unresolved: 0 }
    if (command === 'get_kv_settings') return {}
    return []
  })
}

beforeEach(() => {
  resetMocks()
  vi.clearAllMocks()
  document.body.innerHTML = ''
})

describe('AccountsView unified connection states', () => {
  it('renders warning styling for checking accounts, secondary reconnect for blocked accounts, and never leaks raw auth errors', async () => {
    installBackend()
    const wrapper = mount(AccountsView, {
      global: { stubs: { SpotifyApiConfigCard: true } },
      attachTo: document.body,
    })
    await flushPromises()

    // Qobuz (checking): amber warning notice, no reconnect button, amber row ring and badge.
    const qobuzNotice = wrapper.get('[data-testid="service-notice-qobuz"]')
    expect(qobuzNotice.attributes('data-tone')).toBe('warn')
    expect(wrapper.find('[data-testid="reconnect-service-qobuz"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="footer-reconnect-service-qobuz"]').exists()).toBe(false)
    const qobuzRow = wrapper.get('[data-testid="account-row-102"]')
    expect(qobuzRow.classes().includes('ring-warn/40')).toBe(true)
    expect(qobuzRow.classes().includes('ring-error/40')).toBe(false)
    const qobuzBadge = wrapper.get('[data-testid="account-connection-badge-102"]')
    expect(qobuzBadge.classes().includes('app-badge--warn')).toBe(true)
    expect(qobuzBadge.text()).toBe('Checking')

    // Tidal (blocked): error notice with secondary reconnect button matching heldAccountNotice.
    const tidalNotice = wrapper.get('[data-testid="service-notice-tidal"]')
    expect(tidalNotice.attributes('data-tone')).toBe('error')
    const tidalReconnect = wrapper.get('[data-testid="reconnect-service-tidal"]')
    expect(tidalReconnect.attributes('data-reconnect-policy')).toBe('secondary')
    expect(tidalReconnect.text().trim()).toBe('Reconnect Tidal')
    expect(wrapper.find('[data-testid="footer-reconnect-service-tidal"]').exists()).toBe(false)
    const tidalBadge = wrapper.get('[data-testid="account-connection-badge-103"]')
    expect(tidalBadge.classes().includes('app-badge--error')).toBe(true)
    expect(tidalBadge.text()).toBe('Blocked')

    // Raw LAST_AUTH_ERROR strings never appear.
    expect(wrapper.text().includes('secret-token-must-never-render')).toBe(false)
    expect(wrapper.text().includes('secret-cookie-must-never-render')).toBe(false)

    wrapper.unmount()
  })

  it('co-renders Active and status pills in the service management modal with consistent blocked copy', async () => {
    installBackend()
    const wrapper = mount(AccountsView, {
      global: { stubs: { SpotifyApiConfigCard: true } },
      attachTo: document.body,
    })
    await flushPromises()

    // Open Tidal service settings modal (blocked active account) and switch to General tab.
    const cards = wrapper.findAll('.service-card')
    const tidalCard = cards.find(c => c.text().includes('Tidal'))!
    await tidalCard.get('button[aria-label="Service settings"]').trigger('click')
    await flushPromises()
    const generalTab = document.body.querySelector('#accounts-service-settings-tab-general') as HTMLButtonElement | null
    expect(generalTab).not.toBeNull()
    generalTab!.click()
    await flushPromises()

    const modalPill = document.body.querySelector('[data-testid="modal-account-status-pill-103"]') as HTMLElement
    expect(modalPill).not.toBeNull()
    expect(modalPill.textContent?.trim()).toBe('Blocked')
    expect(modalPill.parentElement?.textContent).toMatch(/Active/)

    const modalDetail = document.body.querySelector('[data-testid="modal-account-status-detail-103"]') as HTMLElement
    expect(modalDetail).not.toBeNull()
    expect(modalDetail.textContent).toMatch(/once they lift it, reconnect so Syncify can check again/)
    expect(modalDetail.textContent).not.toMatch(/reconnecting will not fix it/i)

    wrapper.unmount()
  })
})

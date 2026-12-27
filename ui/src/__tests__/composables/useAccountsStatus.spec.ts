/**
 * Unit tests for useAccountsStatus composable (TASK-16)
 * Verifies reactive error handling, loading state lifecycle, retry mechanisms, and toast notifications.
 */

import { describe, it, expect, beforeEach, vi } from 'vitest'
import { useAccountsStatus, NO_IDENTITY_LABEL } from '@/composables/useAccountsStatus'
import { accountsApi } from '@/api/accounts'
import type { Service, Account, ServiceStatus } from '@/api/types'

const mockToast = {
  error: vi.fn(),
  success: vi.fn(),
  warning: vi.fn(),
  info: vi.fn(),
}

vi.mock('@/composables/useToast', () => ({
  useToast: () => mockToast,
}))

describe('useAccountsStatus Composable (TASK-16)', () => {
  const sampleServices: Service[] = [
    { id: 1, name: 'spotify', supports_download: 1, max_quality: '320kbps' },
    { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
  ]

  const sampleAccounts: Account[] = [
    {
      id: 1,
      service_id: 1,
      service_name: 'spotify',
      display_name: 'Spotify User',
      email: 'user@spotify.com',
      is_active: true,
      last_synced: '2026-08-20T10:00:00Z',
      created_at: '2026-08-01T00:00:00Z',
      credentials_invalid: false,
    },
  ]

  const sampleStatuses: ServiceStatus[] = [
    {
      name: 'spotify',
      connected: true,
      credentials_invalid: false,
      library_count: 150,
      favorites_count: 50,
      playlists_count: 5,
      last_synced: '2026-08-20T10:00:00Z',
      account_email: 'user@spotify.com',
      invalid_reason: null,
      last_auth_error: null,
    },
    {
      name: 'qobuz',
      connected: false,
      credentials_invalid: true,
      library_count: 0,
      favorites_count: 0,
      playlists_count: 0,
      last_synced: null,
      account_email: null,
      invalid_reason: 'Token expired',
      last_auth_error: 'Auth expired',
    },
  ]

  beforeEach(() => {
    vi.clearAllMocks()
    vi.restoreAllMocks()
  })

  it('handles string rejection errors gracefully and exposes the error message', async () => {
    vi.spyOn(accountsApi, 'getServices').mockResolvedValue(sampleServices)
    vi.spyOn(accountsApi, 'getAccounts').mockRejectedValue('Connection timeout from SQLite')
    vi.spyOn(accountsApi, 'getServiceStatuses').mockResolvedValue(sampleStatuses)

    const { error, hasError, isLoading, fetchData } = useAccountsStatus()

    await fetchData()

    expect(error.value).toBe('Connection timeout from SQLite')
    expect(hasError.value).toBe(true)
    expect(isLoading.value).toBe(false)
    expect(mockToast.error).toHaveBeenCalledTimes(1)
    expect(mockToast.error).toHaveBeenCalledWith('Error loading accounts', 'Connection timeout from SQLite')
  })

  it('recovers reactively on retry() after a failed request, clearing previous error', async () => {
    const getAccountsSpy = vi.spyOn(accountsApi, 'getAccounts')
    vi.spyOn(accountsApi, 'getServices').mockResolvedValue(sampleServices)
    vi.spyOn(accountsApi, 'getServiceStatuses').mockResolvedValue(sampleStatuses)

    // First attempt fails
    getAccountsSpy.mockRejectedValueOnce(new Error('Network offline'))

    const { error, hasError, isLoading, retry, rawAccounts } = useAccountsStatus()

    await retry()

    expect(error.value).toBe('Network offline')
    expect(hasError.value).toBe(true)
    expect(isLoading.value).toBe(false)
    expect(rawAccounts.value).toEqual([])

    // Second attempt (retry) succeeds
    getAccountsSpy.mockResolvedValueOnce(sampleAccounts)

    await retry()

    expect(error.value).toBeNull()
    expect(hasError.value).toBe(false)
    expect(isLoading.value).toBe(false)
    expect(rawAccounts.value).toEqual(sampleAccounts)
  })
  it('prefers the active account and lists all accounts for its service', async () => {
    const state = useAccountsStatus(mockToast as never)
    vi.spyOn(accountsApi, 'getServices').mockResolvedValue(sampleServices)
    vi.spyOn(accountsApi, 'getAccounts').mockResolvedValue([
      { ...sampleAccounts[0], id: 3, is_active: false },
      { ...sampleAccounts[0], id: 4, is_active: true },
    ])
    vi.spyOn(accountsApi, 'getServiceStatuses').mockResolvedValue(sampleStatuses)
    await state.fetchData()
    expect(state.findAccountForService('spotify')?.id).toBe(4)
    expect(state.accountsForService('spotify').map(a => a.id)).toEqual([3, 4])
    expect(state.services.value[0].accounts.map(a => a.id)).toEqual([3, 4])
  })

  it('falls back to status.account_email when a service has zero account rows and rejects opaque or empty values', async () => {
    const state = useAccountsStatus(mockToast as never)
    vi.spyOn(accountsApi, 'getServices').mockResolvedValue([
      ...sampleServices,
      { id: 3, name: 'tidal', supports_download: 1, max_quality: 'hires' },
    ])
    vi.spyOn(accountsApi, 'getAccounts').mockResolvedValue([])
    vi.spyOn(accountsApi, 'getServiceStatuses').mockResolvedValue([
      {
        ...sampleStatuses[0],
        name: 'spotify',
        account_email: 'fallback@spotify.com',
      },
      {
        ...sampleStatuses[1],
        name: 'qobuz',
        account_email: '30834759201736548291038475610293847',
      },
      {
        ...sampleStatuses[1],
        name: 'tidal',
        account_email: null,
      },
    ])

    await state.fetchData()

    const spotifyCard = state.services.value.find(s => s.id === 'spotify')
    const qobuzCard = state.services.value.find(s => s.id === 'qobuz')
    const tidalCard = state.services.value.find(s => s.id === 'tidal')

    expect(spotifyCard?.identityLabel).toBe('fallback@spotify.com')
    expect(spotifyCard?.identityEmail).toBe('fallback@spotify.com')
    expect(spotifyCard?.identitySource).toBe('email')
    expect(spotifyCard?.primaryAccountId).toBeNull()

    expect(qobuzCard?.identityLabel).toBe(NO_IDENTITY_LABEL)
    expect(qobuzCard?.identityEmail).toBeNull()
    expect(qobuzCard?.identitySource).toBe('none')

    expect(tidalCard?.identityLabel).toBe(NO_IDENTITY_LABEL)
    expect(tidalCard?.identityEmail).toBeNull()
    expect(tidalCard?.identitySource).toBe('none')
  })

})

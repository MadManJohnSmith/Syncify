/**
 * AccountsSyncUnification.spec.ts
 * S126A: Unify UI of Accounts, Sync, and Import configuration
 */
import { describe, it, expect, beforeEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import AccountsView from '@/views/AccountsView.vue'
import { invoke } from '@tauri-apps/api/core'
import { mockInvoke, resetMocks, defaultInvokeHandler } from '../setup'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import type { ServiceStatus, Service, Account, SyncSettings, ServiceSyncSettings, ServicePreference } from '@/api/types'

const mockPush = vi.fn()
vi.mock('vue-router', () => ({
  useRouter: () => ({
    push: mockPush,
  }),
  useRoute: () => ({
    query: {},
    params: {},
  }),
}))

describe('S126A Accounts & Sync Unification Suite', () => {
  let mockStatuses: ServiceStatus[] = []
  let mockServices: Service[] = []
  let mockAccounts: Account[] = []
  let mockGlobalSync: SyncSettings
  let mockServiceSyncs: ServiceSyncSettings[] = []
  let mockServicePrefs: ServicePreference[] = []

  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()

    mockServices = [
      { id: 1, name: 'spotify', supports_download: 1, max_quality: '320kbps' },
      { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
      { id: 3, name: 'tidal', supports_download: 1, max_quality: 'lossless' },
    ]

    mockAccounts = [
      {
        id: 1,
        service_id: 1,
        service_name: 'spotify',
        display_name: 'Spotify User',
        email: 'user@spotify.com',
        is_active: true,
        last_synced: '2026-08-18T00:00:00Z',
        created_at: '2026-08-01T00:00:00Z',
        credentials_invalid: false,
      },
      {
        id: 2,
        service_id: 2,
        service_name: 'qobuz',
        display_name: 'Qobuz Expired User',
        email: 'user@qobuz.com',
        is_active: true,
        last_synced: '2026-08-17T00:00:00Z',
        created_at: '2026-08-01T00:00:00Z',
        credentials_invalid: true,
        last_auth_error: 'Token expired (401)',
      }
    ]

    mockStatuses = [
      {
        name: 'spotify',
        connected: true,
        account_email: 'user@spotify.com',
        library_count: 1540,
        favorites_count: 320,
        playlists_count: 12,
        last_synced: '2026-08-18T00:00:00Z',
        credentials_invalid: false,
      },
      {
        name: 'qobuz',
        connected: true,
        account_email: 'user@qobuz.com',
        library_count: 800,
        favorites_count: 150,
        playlists_count: 5,
        last_synced: '2026-08-17T00:00:00Z',
        credentials_invalid: true,
        last_auth_error: 'Token expired',
      },
      {
        name: 'tidal',
        connected: false,
        account_email: null,
        library_count: 0,
        favorites_count: 0,
        playlists_count: 0,
        last_synced: null,
        credentials_invalid: false,
      }
    ]

    mockGlobalSync = {
      id: 1,
      auto_sync_enabled: true,
      sync_interval_value: 6,
      sync_interval_unit: 'hours',
      sync_on_startup: true,
      background_download: true,
      max_concurrent_downloads: 3,
      rate_limit_delay_ms: 500,
      pause_on_metered: true,
      pause_on_low_battery: true,
    }

    mockServiceSyncs = [
      {
        id: 1,
        service_name: 'spotify',
        sync_favorites: true,
        sync_playlists: false,
        sync_albums: true,
        last_synced: null,
      },
      {
        id: 2,
        service_name: 'qobuz',
        sync_favorites: true,
        sync_playlists: true,
        sync_albums: true,
        last_synced: null,
      }
    ]

    mockServicePrefs = [
      { id: 1, service_name: 'qobuz', priority: 1, auto_import_enabled: true },
      { id: 2, service_name: 'spotify', priority: 2, auto_import_enabled: true },
      { id: 3, service_name: 'tidal', priority: 3, auto_import_enabled: false },
    ]

    const mockGranularPrefs: Record<string, any> = {
      spotify: {
        service_name: 'spotify',
        favorite_tracks: true,
        favorite_albums: false,
        favorite_artists: false,
        playlists: true,
        purchases: false,
        library_history: false,
        include_appearances: false,
      },
      qobuz: {
        service_name: 'qobuz',
        favorite_tracks: true,
        favorite_albums: true,
        favorite_artists: true,
        playlists: true,
        purchases: true,
        library_history: true,
        include_appearances: true,
      }
    }

    mockInvoke((command, args: any) => {
      if (command === 'get_services') return mockServices
      if (command === 'get_accounts') return mockAccounts
      if (command === 'get_service_statuses') return mockStatuses
      if (command === 'get_sync_settings') return mockGlobalSync
      if (command === 'get_service_sync_settings') return mockServiceSyncs
      if (command === 'get_service_preferences') return mockServicePrefs
      if (command === 'get_service_import_preferences') {
        return mockGranularPrefs[args.service] || {
          service_name: args.service,
          favorite_tracks: true,
          favorite_albums: false,
          favorite_artists: false,
          playlists: true,
          purchases: false,
          library_history: false,
          include_appearances: false,
        }
      }
      if (command === 'update_service_import_preferences') {
        mockGranularPrefs[args.preferences.service_name] = { ...args.preferences }
        return args.preferences
      }
      if (command === 'sync_service') {
        if (args.service === 'qobuz') {
          throw new Error('RequiresAuth: Qobuz user authentication required')
        }
        return {
          service: args.service,
          account_id: 1,
          success: true,
          message: 'Sync completed',
          imported_tracks_total: 10,
          favorite_tracks_total: 10,
          favorite_albums_total: 0,
          favorite_artists_total: 0,
          playlists_total: 0,
          purchases_total: 0,
          skipped_tracks_total: 0,
          errors: [],
        }
      }
      if (command === 'get_library') return { tracks: [], total: 0, offset: 0, limit: 50, has_more: false }
      return null
    })
  })

  it('3. Gear icon opens service modal and loads/saves real import preferences from backend', async () => {
    const wrapper = mount(AccountsView)
    await flushPromises()

    const spotifyCard = wrapper.findAll('.service-card').find(c => c.text().includes('Spotify'))
    expect(spotifyCard).toBeDefined()

    // Gear button exists on card
    const gearBtn = spotifyCard!.find('button.absolute.top-4.right-4')
    expect(gearBtn.exists()).toBe(true)

    await gearBtn.trigger('click')
    await flushPromises()

    // Modal is teleported to body and displays all required checkboxes
    const modalEl = document.body.querySelector('.service-settings-modal')
    expect(modalEl).not.toBeNull()
    expect(modalEl!.querySelector('[data-testid="import-preferences-list"]')).not.toBeNull()
    const expectedPrefKeys = [
      'favorite_tracks',
      'favorite_albums',
      'favorite_artists',
      'playlists',
      'purchases',
      'library_history',
      'include_appearances',
    ] as const
    for (const key of expectedPrefKeys) {
      expect(modalEl!.querySelector(`[data-testid="import-pref-${key}"]`), `import checkbox ${key}`).not.toBeNull()
    }

    // Save changes
    const saveBtn = Array.from(modalEl!.querySelectorAll('button')).find(b => b.textContent?.includes('Save Changes')) as HTMLButtonElement
    expect(saveBtn).toBeDefined()
    saveBtn.click()
    await flushPromises()

    // Las preferencias no son solo checkboxes renderizados: se leen del
    // backend al abrir y se guardan con sus args exactos.
    const calls = vi.mocked(invoke).mock.calls
    const getCall = calls.find(([cmd]) => cmd === 'get_service_import_preferences')
    expect(getCall?.[1]).toEqual({ service: 'spotify' })
    const saveCall = calls.find(([cmd]) => cmd === 'update_service_import_preferences')
    expect(saveCall?.[1]).toEqual({
      preferences: {
        service_name: 'spotify',
        favorite_tracks: true,
        favorite_albums: false,
        favorite_artists: false,
        playlists: true,
        purchases: false,
        library_history: false,
        include_appearances: false,
      },
    })
  })

  it('4. Sync invokes sync_service and never calls legacy import_qobuz_library from AccountsView', async () => {
    const invokedCommands: string[] = []
    mockInvoke((command, args: any) => {
      invokedCommands.push(command)
      if (command === 'get_services') return mockServices
      if (command === 'get_accounts') return mockAccounts
      if (command === 'get_service_statuses') return mockStatuses
      if (command === 'sync_service') {
        return {
          service: args.service,
          account_id: 1,
          success: true,
          message: 'Sync completed',
          imported_tracks_total: 5,
          favorite_tracks_total: 5,
          favorite_albums_total: 0,
          favorite_artists_total: 0,
          playlists_total: 0,
          purchases_total: 0,
          skipped_tracks_total: 0,
          errors: [],
        }
      }
      return null
    })

    const wrapper = mount(AccountsView)
    await flushPromises()

    const spotifyCard = wrapper.findAll('.service-card').find(c => c.text().includes('Spotify'))
    const syncButton = spotifyCard!.findAll('button').find(b => b.text().includes('Sync'))
    await syncButton!.trigger('click')
    await flushPromises()

    expect(invokedCommands.includes('sync_service')).toBe(true)
    expect(invokedCommands.includes('import_qobuz_library')).toBe(false)
    expect(invokedCommands.includes('import_spotify_library')).toBe(false)
  })

  it('4b. R3: Apple Music and SoundCloud launch the same full sync as the rest (no partial-catalog veto)', async () => {
    mockServices.push(
      { id: 4, name: 'apple_music', supports_download: 0, max_quality: null },
      { id: 5, name: 'soundcloud', supports_download: 0, max_quality: null },
    )
    mockAccounts.push(
      { id: 4, service_id: 4, service_name: 'apple_music', display_name: 'Apple User', email: null, is_active: true, last_synced: null, created_at: '2026-08-01T00:00:00Z', credentials_invalid: false },
      { id: 5, service_id: 5, service_name: 'soundcloud', display_name: 'SoundCloud User', email: null, is_active: true, last_synced: null, created_at: '2026-08-01T00:00:00Z', credentials_invalid: false },
    )
    mockStatuses.push(
      { name: 'apple_music', connected: true, account_email: null, library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
      { name: 'soundcloud', connected: true, account_email: null, library_count: 0, favorites_count: 0, playlists_count: 0, last_synced: null, credentials_invalid: false },
    )

    const invokedSyncs: string[] = []
    mockInvoke((command, args: any) => {
      if (command === 'sync_service') {
        invokedSyncs.push(args.service)
      }
      if (command === 'get_services') return mockServices
      if (command === 'get_accounts') return mockAccounts
      if (command === 'get_service_statuses') return mockStatuses
      if (command === 'sync_service') {
        return {
          service: args.service,
          account_id: 1,
          success: true,
          message: 'Sync completed',
          imported_tracks_total: 3,
          favorite_tracks_total: 3,
          favorite_albums_total: 0,
          favorite_artists_total: 0,
          playlists_total: 1,
          purchases_total: 0,
          skipped_tracks_total: 0,
          errors: [],
        }
      }
      return null
    })

    const wrapper = mount(AccountsView)
    await flushPromises()

    // The partial-catalog copy is gone from every card, in any language variant
    expect(wrapper.text()).not.toMatch(/Full catalog sync is not available yet|Unavailable/)

    // Apple Music and SoundCloud show exactly the same enabled Sync button as Spotify
    const cardNames = ['Spotify', 'Apple Music', 'SoundCloud']
    for (const name of cardNames) {
      const card = wrapper.findAll('.service-card').find(c => c.text().includes(name))
      expect(card, `card for ${name}`).toBeDefined()
      const syncButton = card!.findAll('button').find(b => b.text().includes('Sync'))
      expect(syncButton, `sync button for ${name}`).toBeDefined()
      expect(syncButton!.attributes('disabled')).toBeUndefined()
    }

    // And clicking them launches the same unified sync_service flow as the rest
    const soundcloudCard = wrapper.findAll('.service-card').find(c => c.text().includes('SoundCloud'))
    const soundcloudSync = soundcloudCard!.findAll('button').find(b => b.text().includes('Sync'))
    await soundcloudSync!.trigger('click')
    await flushPromises()

    const appleCard = wrapper.findAll('.service-card').find(c => c.text().includes('Apple Music'))
    const appleSync = appleCard!.findAll('button').find(b => b.text().includes('Sync'))
    await appleSync!.trigger('click')
    await flushPromises()

    expect(invokedSyncs).toEqual(expect.arrayContaining(['soundcloud', 'apple_music']))
  })

  it('7. If backend returns 401 / RequiresAuth on sync, displays actionable reauthentication message', async () => {
    mockInvoke((command) => {
      if (command === 'get_services') return mockServices
      if (command === 'get_accounts') return mockAccounts
      if (command === 'get_service_statuses') return mockStatuses
      if (command === 'sync_service') {
        throw new Error('RequiresAuth: Qobuz user authentication required (401)')
      }
      return null
    })

    const wrapper = mount(AccountsView)
    await flushPromises()

    const spotifyCard = wrapper.findAll('.service-card').find(c => c.text().includes('Spotify'))
    const syncButton = spotifyCard!.findAll('button').find(b => b.text().includes('Sync'))
    await syncButton!.trigger('click')
    await flushPromises()

    // Verify actionable reauthentication message and reconnect action in DOM
    const updatedSpotifyCard = wrapper.findAll('.service-card').find(c => c.text().includes('Spotify'))
    expect(updatedSpotifyCard).toBeDefined()
    expect(updatedSpotifyCard!.find('[data-testid="service-status-badge"]').attributes('data-status')).toBe('invalid')
    expect(updatedSpotifyCard!.find('[data-testid="service-auth-alert"]').exists()).toBe(true)
    // LAST_AUTH_ERROR must NOT be echoed: the raw provider string can carry
    // credentials/cookies, so the UI shows a safe classification instead.
    const rawAuthError = 'RequiresAuth: Qobuz user authentication required (401)'
    expect(updatedSpotifyCard!.text()).not.toContain(rawAuthError)
    expect(updatedSpotifyCard!.text()).not.toMatch(/RequiresAuth/)
    const reconnectBtn = updatedSpotifyCard!.find('[data-testid="service-reconnect-btn"]')
    expect(reconnectBtn.exists()).toBe(true)
  })

  it.each([
    {
      name: 'item con 401 (failed)',
      expectedStatus: 'failed',
      result: {
        success: false,
        message: 'Sync completed with 1 errors',
        imported_tracks_total: 0,
        favorite_tracks_total: 0,
        favorite_albums_total: 0,
        favorite_artists_total: 0,
        playlists_total: 0,
        purchases_total: 0,
        skipped_tracks_total: 0,
        errors: ['Tidal favorites error: item 4012345 could not be imported'],
      },
    },
    {
      name: 'exito parcial con errores (completed)',
      expectedStatus: 'completed',
      result: {
        success: true,
        message:
          'Sync completed for Spotify with 3 skipped item(s) (1 expansion failures): 100 favorites, 2 albums, 5 playlists',
        imported_tracks_total: 42,
        favorite_tracks_total: 100,
        favorite_albums_total: 2,
        favorite_artists_total: 0,
        playlists_total: 5,
        purchases_total: 0,
        skipped_tracks_total: 0,
        tracks_changed_unique: 42,
        tracks_already_present: 10,
        errors: ['a', 'b', 'c'],
      },
    },
  ])('7c. A sync with skipped items and imported data completes as a partial success without the connection error ($name)', async ({ expectedStatus, result }) => {
    const { useGlobalTasks, resetGlobalTasks } = await import('@/composables/useGlobalTasks')
    resetGlobalTasks()
    const globalTasks = useGlobalTasks()
    globalTasks.initEventListeners()

    mockInvoke((command, args: any) => {
      if (command === 'get_services') return mockServices
      if (command === 'get_accounts') return mockAccounts
      if (command === 'get_service_statuses') return mockStatuses
      if (command === 'sync_service') {
        return { service: args.service, account_id: 1, ...result }
      }
      return null
    })

    const wrapper = mount(AccountsView)
    await flushPromises()

    const spotifyCard = wrapper.findAll('.service-card').find(c => c.text().includes('Spotify'))
    const syncButton = spotifyCard!.findAll('button').find(b => b.text().includes('Sync'))
    await syncButton!.trigger('click')
    await flushPromises()

    // Un error de item no es un fallo de conexion: ni pide reconexion ni
    // cambia la tarjeta al estado invalido, sea failed o completed.
    const task = globalTasks.tasks.value.get('sync-spotify')
    expect(task?.status).toBe(expectedStatus)
    expect(task?.requiresAuth).toBe(false)
    const updatedSpotifyCard = wrapper.findAll('.service-card').find(c => c.text().includes('Spotify'))
    expect(updatedSpotifyCard!.find('[data-testid="service-status-badge"]').attributes('data-status')).toBe('connected')
    expect(updatedSpotifyCard!.find('[data-testid="service-auth-alert"]').exists()).toBe(false)
    // La tarjeta sigue siendo sincronizable.
    expect(updatedSpotifyCard!.findAll('button').some(b => b.text().includes('Sync'))).toBe(true)
  })

  it('8. S128A: Sync button registers an active task in useGlobalTasks and updates on success', async () => {
    const { useGlobalTasks, resetGlobalTasks } = await import('@/composables/useGlobalTasks')
    resetGlobalTasks()
    const globalTasks = useGlobalTasks()
    globalTasks.initEventListeners()

    mockInvoke((command, args: any) => {
      if (command === 'get_services') return mockServices
      if (command === 'get_accounts') return mockAccounts
      if (command === 'get_service_statuses') return mockStatuses
      if (command === 'sync_service') {
        return {
          service: args.service,
          account_id: 1,
          success: true,
          message: 'Sync completed for Spotify: 25 tracks imported (10 favorites)',
          imported_tracks_total: 25,
          favorite_tracks_total: 10,
          favorite_albums_total: 2,
          favorite_artists_total: 3,
          playlists_total: 1,
          purchases_total: 0,
          skipped_tracks_total: 0,
          errors: [],
        }
      }
      return null
    })

    const wrapper = mount(AccountsView)
    await flushPromises()

    const spotifyCard = wrapper.findAll('.service-card').find(c => c.text().includes('Spotify'))
    const syncButton = spotifyCard!.findAll('button').find(b => b.text().includes('Sync'))
    await syncButton!.trigger('click')
    await flushPromises()

    const task = globalTasks.tasks.value.get('sync-spotify')
    expect(task).toBeDefined()
    expect(task?.status).toBe('completed')
    expect(task?.importedCount).toBe(25)
    expect(task?.favoriteCount).toBe(10)
  })
})

/**
 * Issue #68 (ADR-0006, decisión 19): la corrida de una cuenta se pinta en la
 * misma tarjeta para Apple Music que para Qobuz — fases, progreso, estado y
 * resultado — sin confundir los ids de biblioteca con los de catálogo.
 *
 * El canal difiere según lo que el backend expone hoy:
 *  - Qobuz: SyncRun persistido (`start_sync_run`, `sync-run-*`, cancelación,
 *    historial).
 *  - Apple Music: orquestador común (`sync_service`, `sync-progress` con
 *    `account_id`), el mismo motor que aplica colecciones y cuenta elegida
 *    desde #400.
 * La tarjeta es la misma; cambia la fuente de los eventos.
 */
describe('AccountsSyncRunCard: la corrida de Apple usa la misma tarjeta (#68)', () => {
  const runServices: Service[] = [
    { id: 2, name: 'qobuz', supports_download: 1, max_quality: 'hires' },
    { id: 4, name: 'apple_music', supports_download: 0, max_quality: null },
  ]

  const runAccounts: Account[] = [
    {
      id: 2,
      service_id: 2,
      service_name: 'qobuz',
      display_name: 'Qobuz User',
      email: 'qobuz@example.com',
      is_active: true,
      last_synced: null,
      created_at: '2026-08-01T00:00:00Z',
      credentials_invalid: false,
    },
    {
      id: 4,
      service_id: 4,
      service_name: 'apple_music',
      display_name: 'Apple User',
      email: null,
      is_active: true,
      last_synced: null,
      created_at: '2026-08-01T00:00:00Z',
      credentials_invalid: false,
    },
  ]

  const runStatuses: ServiceStatus[] = [
    {
      name: 'qobuz',
      connected: true,
      account_email: 'qobuz@example.com',
      library_count: 0,
      favorites_count: 0,
      playlists_count: 0,
      last_synced: null,
      credentials_invalid: false,
    },
    {
      name: 'apple_music',
      connected: true,
      account_email: null,
      library_count: 0,
      favorites_count: 0,
      playlists_count: 0,
      last_synced: null,
      credentials_invalid: false,
    },
  ]

  let runInvoked: Array<{ command: string; args: any }> = []
  let resolveScopedSync: ((value: unknown) => void) | null = null
  let holdStartRun: Promise<unknown> | null = null

  function installRunBackend(
    syncServiceResult: Record<string, unknown> = {},
    accountSyncStatus: Record<string, unknown> | null = null
  ) {
    runInvoked = []
    mockInvoke((command, args: any) => {
      runInvoked.push({ command, args })
      if (command === 'get_services') return runServices
      if (command === 'get_accounts') return runAccounts
      if (command === 'get_service_statuses') return runStatuses
      if (command === 'get_service_preferences') return []
      if (command === 'get_service_sync_settings') return []
      if (command === 'get_sync_settings') {
        return {
          id: 1,
          auto_sync_enabled: true,
          sync_interval_value: 24,
          sync_interval_unit: 'hours',
          sync_on_startup: false,
          background_download: false,
          max_concurrent_downloads: 3,
          rate_limit_delay_ms: 500,
          pause_on_metered: false,
          pause_on_low_battery: false,
        }
      }
      if (command === 'get_service_import_preferences') {
        return {
          service_name: args.service,
          favorite_tracks: true,
          favorite_albums: true,
          favorite_artists: false,
          playlists: true,
          purchases: false,
          library_history: false,
          include_appearances: false,
        }
      }
      if (command === 'get_account_sync_status') {
        return accountSyncStatus ?? {
          account_id: args.accountId,
          run_state: null,
          has_running_run: false,
          last_run: null,
          collections: [],
          history: [],
        }
      }
      if (command === 'get_sync_run_coverage') {
        return [
          {
            collection: 'favorites',
            reported: 10,
            imported: 4,
            coverage: 'reported',
            percent: 40,
          },
          {
            collection: 'playlists',
            reported: null,
            imported: 0,
            coverage: 'unknown',
            percent: null,
          },
        ]
      }
      if (command === 'list_sync_runs') return []
      if (command === 'start_sync_run') return holdStartRun ?? { run_id: 70, status: 'running' }
      if (command === 'sync_account_scope') {
        return new Promise(resolve => {
          resolveScopedSync = resolve
        })
      }
      if (command === 'sync_service') {
        return {
          service: args.service,
          account_id: args.accountId,
          success: true,
          message: 'Sync completed',
          imported_tracks_total: 3,
          favorite_tracks_total: 3,
          favorite_albums_total: 0,
          favorite_artists_total: 0,
          playlists_total: 0,
          purchases_total: 0,
          skipped_tracks_total: 0,
          errors: [],
          ...syncServiceResult,
        }
      }
      if (command === 'get_library') return { tracks: [], total: 0, offset: 0, limit: 50, has_more: false }
      return defaultInvokeHandler(command, args)
    })
  }

  async function mountRunAccounts() {
    const wrapper = mount(AccountsView, {
      global: { stubs: { SpotifyApiConfigCard: true, ServiceConnectionModal: true } },
      attachTo: document.body,
    })
    await flushPromises()
    return wrapper
  }

  async function openAccountTab(wrapper: ReturnType<typeof mount>, cardName: string) {
    const card = wrapper.findAll('.service-card').find(c => c.text().includes(cardName))
    expect(card, `card for ${cardName}`).toBeDefined()
    const gear = card!.find('button.absolute.top-4.right-4')
    expect(gear.exists()).toBe(true)
    await gear.trigger('click')
    await flushPromises()
    const accountTab = Array.from(document.body.querySelectorAll('.service-settings-modal .modal-tabs button'))
      .find(button => button.textContent?.trim() === 'Account') as HTMLButtonElement | undefined
    expect(accountTab, 'Account tab').toBeDefined()
    accountTab!.click()
    await flushPromises()
  }

  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    document.body.innerHTML = ''
  })

  it('characterizes the persisted Qobuz run: provider total, counters and cancel', async () => {
    installRunBackend()
    const wrapper = await mountRunAccounts()
    await openAccountTab(wrapper, 'Qobuz')

    const start = document.body.querySelector('[data-testid="sync-run-start-2"]') as HTMLButtonElement
    expect(start).not.toBeNull()
    start.click()
    await flushPromises()

    expect(runInvoked.some(call => call.command === 'start_sync_run')).toBe(true)
    expect(runInvoked.some(call => call.command === 'sync_service')).toBe(false)

    const eventBus = useEventBus()
    await eventBus.emit(TauriEvents.SYNC_RUN_STARTED, {
      run_id: 70,
      account_id: 2,
      phase: 'started',
      status: 'running',
      seen: 0,
      imported: 0,
    })
    await eventBus.emit(TauriEvents.SYNC_RUN_PROGRESS, {
      run_id: 70,
      account_id: 2,
      phase: 'importing_favorite_tracks',
      status: 'running',
      seen: 12,
      reported_total: 40,
      imported: 5,
      elapsed_ms: 2000,
    })
    await flushPromises()

    const phase = document.body.querySelector('[data-testid="sync-run-phase-2"]')
    expect(phase?.getAttribute('data-phase')).toBe('importing_favorite_tracks')
    const counters = document.body.querySelector('[data-testid="sync-run-counters-2"]')
    expect(counters?.getAttribute('data-seen')).toBe('12')
    expect(counters?.getAttribute('data-reported-total')).toBe('40')
    expect(counters?.getAttribute('data-imported')).toBe('5')
    expect(document.body.querySelector('[data-testid="sync-run-cancel-2"]')).not.toBeNull()

    wrapper.unmount()
  })

  it('applies a terminal event that arrives before the start response (#653)', async () => {
    installRunBackend()
    let releaseStart: (value: unknown) => void = () => {}
    holdStartRun = new Promise(resolve => { releaseStart = resolve })
    const wrapper = await mountRunAccounts()
    await openAccountTab(wrapper, 'Qobuz')

    const start = document.body.querySelector('[data-testid="sync-run-start-2"]') as HTMLButtonElement
    start.click()
    await flushPromises()

    // El fallo temprano emite el terminal ANTES de que start_sync_run responda.
    const eventBus = useEventBus()
    await eventBus.emit(TauriEvents.SYNC_RUN_ERROR, {
      run_id: 70,
      account_id: 2,
      phase: 'finished',
      status: 'failed',
      seen: 0,
      imported: 0,
      elapsed_ms: 12,
      error: 'RequiresAuth: Credentials missing for account 2',
    })
    releaseStart({ run_id: 70, status: 'running' })
    holdStartRun = null
    await flushPromises()

    expect(
      document.body.querySelector('[data-testid="sync-run-cancel-2"]'),
      'una corrida ya terminada no debe seguir en vivo',
    ).toBeNull()

    wrapper.unmount()
  })

  it('starts the unified Apple run for the chosen account, never a fake SyncRun', async () => {
    installRunBackend()
    const wrapper = await mountRunAccounts()
    await openAccountTab(wrapper, 'Apple Music')

    const start = document.body.querySelector('[data-testid="sync-run-start-4"]') as HTMLButtonElement
    expect(start).not.toBeNull()
    start.click()
    await flushPromises()

    const syncCall = runInvoked.find(call => call.command === 'sync_service')
    expect(syncCall).toBeDefined()
    expect(syncCall!.args.service).toBe('apple_music')
    expect(syncCall!.args.accountId).toBe(4)
    expect(runInvoked.some(call => call.command === 'start_sync_run')).toBe(false)
    const lastRun = document.body.querySelector('[data-testid="sync-run-last-4"]')
    expect(lastRun?.getAttribute('data-run-state')).toBe('completed')
    expect(lastRun?.getAttribute('data-imported-total')).toBe('3')

    wrapper.unmount()
  })

  it('shows run state and coverage on two axes, with unknown totals never at 100%', async () => {
    const history = [
      {
        id: 71,
        account_id: 2,
        service_id: 2,
        mode: 'import_only',
        scope: 'favorites',
        // Persistida como completada, sin errores, pero el backend deriva
        // parcial por los huecos de cobertura (ADR-0006, decisión 5).
        status: 'completed',
        effective_state: 'partial',
        started_at: '2026-11-16 12:00:00',
        finished_at: '2026-11-16 12:00:05',
        reported_total: 10,
        imported_total: 4,
        error_count: 0,
      },
      {
        id: 70,
        account_id: 2,
        service_id: 2,
        mode: 'import_only',
        scope: 'favorites',
        status: 'completed',
        started_at: '2026-11-15 12:00:00',
        finished_at: '2026-11-15 12:00:05',
        reported_total: 10,
        imported_total: 10,
        error_count: 0,
      },
    ]
    installRunBackend({}, {
      account_id: 2,
      run_state: 'partial',
      has_running_run: false,
      collections: [
        { collection: 'favorites', reported: 10, imported: 4, coverage: 'reported', percent: 40 },
        { collection: 'playlists', reported: null, imported: 0, coverage: 'unknown', percent: null },
      ],
      history,
    })
    const wrapper = await mountRunAccounts()
    await openAccountTab(wrapper, 'Qobuz')

    const panel = document.body.querySelector('[data-testid="sync-run-panel-2"]') as HTMLElement
    expect(panel).not.toBeNull()
    // El eje de ejecución muestra el estado efectivo, no el persistido.
    const lastRun = document.body.querySelector('[data-testid="sync-run-last-2"]') as HTMLElement
    expect(lastRun.getAttribute('data-run-state')).toBe('partial')
    const favCoverage = document.body.querySelector('[data-testid="sync-run-coverage-2-favorites"]') as HTMLElement
    expect(favCoverage.getAttribute('data-coverage')).toBe('reported')
    expect(favCoverage.getAttribute('data-imported')).toBe('4')
    expect(favCoverage.getAttribute('data-reported')).toBe('10')
    expect(favCoverage.getAttribute('data-percent')).toBe('40')
    const plCoverage = document.body.querySelector('[data-testid="sync-run-coverage-2-playlists"]') as HTMLElement
    expect(plCoverage.getAttribute('data-coverage')).toBe('unknown')
    expect(plCoverage.getAttribute('data-percent')).toBe('')
    expect(plCoverage.textContent).not.toMatch(/100/)

    const entry = document.body.querySelector('[data-testid="sync-run-history-entry-2-71"]') as HTMLButtonElement
    expect(entry).not.toBeNull()
    entry.click()
    await flushPromises()

    expect(runInvoked.some(call => call.command === 'get_sync_run_coverage')).toBe(true)
    const detail = document.body.querySelector('[data-testid="sync-run-history-coverage-2-71"]') as HTMLElement
    expect(detail).not.toBeNull()
    const histFav = detail.querySelector('[data-testid="sync-run-history-coverage-2-71-favorites"]') as HTMLElement
    expect(histFav.getAttribute('data-coverage')).toBe('reported')
    expect(histFav.getAttribute('data-imported')).toBe('4')
    expect(histFav.getAttribute('data-reported')).toBe('10')
    expect(histFav.getAttribute('data-percent')).toBe('40')
    const histPl = detail.querySelector('[data-testid="sync-run-history-coverage-2-71-playlists"]') as HTMLElement
    expect(histPl.getAttribute('data-coverage')).toBe('unknown')
    expect(histPl.getAttribute('data-percent')).toBe('')

    wrapper.unmount()
  })

  it('#78: syncs one collection of an account and shows it queued while the service is busy', async () => {
    installRunBackend()
    const wrapper = await mountRunAccounts()
    await openAccountTab(wrapper, 'Qobuz')

    const select = document.body.querySelector('[data-testid="sync-scope-select-2"]') as HTMLSelectElement
    expect(select).not.toBeNull()
    const offered = Array.from(select.options).map(option => option.value).filter(Boolean)
    expect(offered).toEqual(['account', 'favorites', 'playlists', 'albums', 'artists'])

    select.value = 'albums'
    select.dispatchEvent(new Event('change'))
    await flushPromises()

    const call = runInvoked.find(c => c.command === 'sync_account_scope')
    expect(call?.args).toEqual({ accountId: 2, scope: 'albums' })
    expect(runInvoked.some(c => c.command === 'sync_service')).toBe(false)
    const scopeStatus = () => document.body.querySelector('[data-testid="sync-scope-status-2"]')
    expect(scopeStatus()?.getAttribute('data-scope')).toBe('albums')
    expect(scopeStatus()?.getAttribute('data-state')).toBe('syncing')

    const eventBus = useEventBus()
    await eventBus.emit(TauriEvents.SYNC_PROGRESS, {
      service: 'qobuz', account_id: 2, operation: 'sync', phase: 'queued', status: 'running',
      current: 0, total: null, message: 'Waiting for the running qobuz sync to finish...',
      imported_tracks_total: 0, terminal: false,
    })
    await flushPromises()
    expect(scopeStatus()?.getAttribute('data-scope')).toBe('albums')
    expect(scopeStatus()?.getAttribute('data-state')).toBe('queued')

    await eventBus.emit(TauriEvents.SYNC_PROGRESS, {
      service: 'qobuz', account_id: 2, operation: 'sync', phase: 'importing_favorite_albums', status: 'running',
      current: 1, total: 3, message: 'Importing albums', imported_tracks_total: 0, terminal: false,
    })
    await flushPromises()
    expect(scopeStatus()?.getAttribute('data-scope')).toBe('albums')
    expect(scopeStatus()?.getAttribute('data-state')).toBe('syncing')

    resolveScopedSync?.({ service: 'qobuz', account_id: 2, success: true, message: 'ok', errors: [], scope: 'albums' })
    await flushPromises()
    expect(document.body.querySelector('[data-testid="sync-scope-status-2"]')).toBeNull()
    expect(document.body.querySelector('[data-testid="sync-scope-select-2"]')).not.toBeNull()

    wrapper.unmount()
  })

  it('#78: does not offer collections the provider does not expose', async () => {
    installRunBackend()
    const wrapper = await mountRunAccounts()
    await openAccountTab(wrapper, 'Apple Music')

    const select = document.body.querySelector('[data-testid="sync-scope-select-4"]') as HTMLSelectElement
    expect(select).not.toBeNull()
    const offered = Array.from(select.options).map(option => option.value).filter(Boolean)
    expect(offered.includes('artists')).toBe(false)
    expect(offered.includes('albums')).toBe(true)

    wrapper.unmount()
  })
})

/**
 * Unit tests for DashboardView.vue (TASK-128, Tinta redesign)
 * Verifies zero fictitious mocks: every figure comes from a backend read,
 * each panel has an honest empty state and its own error, and every card
 * routes to the screen that resolves it.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import DashboardView from '@/views/DashboardView.vue'
import { emitMockEvent, mockInvoke, resetMocks } from '../setup'
import { useDialog } from '@/composables/useToast'

const mockPush = vi.fn()

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: mockPush }),
  useRoute: () => ({ query: {}, params: {} }),
}))

/**
 * El reproductor es un singleton con efectos (audio, MPRIS, persistencia): se
 * sustituye por refs controlados y espías, manteniendo `projectMetadata` real.
 */
const playerMock = vi.hoisted(() => ({
  play: vi.fn(),
  toggle: vi.fn(),
  state: null as null | {
    current: { value: unknown },
    isPlaying: { value: boolean },
    positionSec: { value: number },
    durationSec: { value: number },
    history: { value: unknown[] },
  },
}))

vi.mock('@/composables/usePlayer', async (importOriginal) => {
  const actual = await importOriginal<typeof import('@/composables/usePlayer')>()
  const { ref } = await import('vue')
  const state = {
    current: ref<unknown>(null),
    isPlaying: ref(false),
    positionSec: ref(0),
    durationSec: ref(0),
    history: ref<unknown[]>([]),
  }
  playerMock.state = state
  return { ...actual, usePlayer: () => ({ ...state, play: playerMock.play, toggle: playerMock.toggle }) }
})

function resetPlayer() {
  playerMock.play.mockReset()
  playerMock.toggle.mockReset()
  const state = playerMock.state
  if (!state) return
  state.current.value = null
  state.isPlaying.value = false
  state.positionSec.value = 0
  state.durationSec.value = 0
  state.history.value = []
}

/**
 * FE-PERF-04 (#51): el Dashboard lee sus agregados equivalentes en UNA
 * llamada (`get_dashboard_snapshot`). Los stubs que antes respondían a
 * `get_library_stats` / `get_metadata_stats` / `get_lyrics_stats` /
 * `get_library_snapshots` / `create_library_snapshot` se montan ahora en
 * este payload unificado.
 */
function unifiedSnapshot(
  overrides: {
    stats?: Record<string, number>,
    snapshot?: Record<string, unknown>,
    snapshots?: unknown[],
    metadata?: Record<string, unknown>,
    lyrics?: Record<string, unknown>,
  } = {},
) {
  return {
    stats: {
      total_tracks: 0, total_artists: 0, total_albums: 0, total_downloads: 0,
      queued_downloads: 0, active_downloads: 0, library_entries: 0,
      playlists: 0, services_with_data: 0,
      ...overrides.stats,
    },
    snapshot: {
      id: 1, snapshot_date: '2026-01-01', total_tracks: 0, total_albums: 0,
      total_artists: 0, total_size_bytes: 0, tracks_with_lyrics: 0,
      tracks_lossless: 0, tracks_hires: 0, downloaded_tracks: 0,
      ...overrides.snapshot,
    },
    snapshots: overrides.snapshots ?? [],
    metadata: {
      total_tracks: 0, with_isrc: 0, with_musicbrainz_id: 0, with_album: 0,
      with_year: 0, with_genre: 0, with_art: 0, average_completeness: 0,
      ...overrides.metadata,
    },
    lyrics: {
      total_tracks: 0, with_lyrics: 0, synced_lyrics: 0, embedded_lyrics: 0,
      ...overrides.lyrics,
    },
  }
}

/** Respuestas base: una biblioteca recién instalada, sin datos. */
type Handler = (command: string, args: unknown) => unknown

function baseHandler(overrides: Record<string, unknown> = {}): Handler {
  const defaults: Record<string, unknown> = {
    get_dashboard_snapshot: unifiedSnapshot(),
    get_queue_stats: { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 },
    get_service_statuses: [],
    get_storage_stats: { used_bytes: 0, total_bytes: 0, available_bytes: 0, path: '', breakdown: [] },
    get_duplicate_stats: 0,
    list_track_identity_reviews: [],
    list_metadata_reviews: [],
    get_listening_overview: { total_plays: 0, top_tracks: [], top_artists: [], recently_played: [], rediscover: [] },
    get_accounts: [],
    get_services: [],
    query_library_counts: { total: 0, byService: [], byAccount: [] },
    query_library_albums: { albums: [], total: 0, hasMore: false },
    query_library_artists: { artists: [], total: 0, hasMore: false },
  }
  return (command) => {
    if (command in overrides) {
      const value = overrides[command]
      if (value instanceof Error) throw value
      return value
    }
    return command in defaults ? defaults[command] : null
  }
}

function buttonWithText(wrapper: ReturnType<typeof mount>, label: string) {
  return wrapper.findAll('button').find(b => b.text().trim() === label)
}

function testText(wrapper: ReturnType<typeof mount>, testId: string) {
  return wrapper.get(`[data-testid="${testId}"]`).text().trim()
}

function listTexts(wrapper: ReturnType<typeof mount>, selector: string) {
  return wrapper.findAll(selector).map(el => el.text().trim())
}

/** Textos de los `span` hoja con contenido: la fila tal como se lee. */
function rowParts(row: ReturnType<ReturnType<typeof mount>['get']>) {
  return row.findAll('span')
    .filter(span => span.findAll('span').length === 0 && span.attributes('aria-hidden') !== 'true' && span.text().trim() !== '')
    .map(span => span.text().trim())
}

function listeningTrack(id: number, title: string, plays: number, lastPlayed: string | null = null) {
  return {
    track_id: id, title, artist_name: `Artist ${id}`, album_id: id * 10,
    album_title: `Album ${id}`, cover_art_url: null, play_count: plays, last_played: lastPlayed,
  }
}

describe('DashboardView.vue — empty library', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()
    resetPlayer()
    mockInvoke(baseHandler())
  })

  it('shows zeros and an honest empty state with a way forward in each panel', async () => {
    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(testText(wrapper, 'kpi-tracks-value')).toBe('0')
    expect(testText(wrapper, 'kpi-reviews-value')).toBe('0')
    expect(testText(wrapper, 'kpi-queue-value')).toBe('0')
    expect(testText(wrapper, 'kpi-providers-value')).toBe('0 / 0')
    expect(testText(wrapper, 'kpi-providers-foot')).toBe('Never synced')
    // Sin nada que revisar no se ofrecen las acciones de revisión.
    expect(wrapper.find('[data-testid="review-conflicts"]').exists()).toBe(false)
    expect(wrapper.find('[data-testid="auto-resolve"]').exists()).toBe(false)
    expect(wrapper.findAll('[data-testid="continue-item"]')).toHaveLength(0)

    const libraryCta = buttonWithText(wrapper, 'Go to Library')
    expect(libraryCta).toBeDefined()
    await libraryCta!.trigger('click')
    expect(mockPush).toHaveBeenLastCalledWith('/library')

    const accountsCta = buttonWithText(wrapper, 'Go to Accounts')
    expect(accountsCta).toBeDefined()
    await accountsCta!.trigger('click')
    expect(mockPush).toHaveBeenLastCalledWith('/accounts')
  })

  it('L-19: offers a three-step setup checklist with Pending download step on fresh install, tab deep-linking, and dismissal', async () => {
    localStorage.clear()
    mockInvoke(baseHandler({
      get_download_settings: {
        library_root: '/music/Syncify',
        download_path: '/music/Syncify',
        download_path_configured: false,
      },
    }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    const checklist = wrapper.get('[data-testid="setup-checklist"]')
    expect(checklist.findAll('li')).toHaveLength(3)
    expect(checklist.get('[data-testid="setup-checklist-progress"]').text()).toBe('0 of 3 completed')
    expect(checklist.get('[data-testid="setup-service"]').attributes('data-completed')).toBe('false')
    expect(checklist.get('[data-testid="setup-folder"]').attributes('data-completed')).toBe('false')
    expect(checklist.get('[data-testid="setup-location"]').attributes('data-completed')).toBe('false')
    expect(checklist.get('[data-testid="setup-location-status"]').text()).toBe('Pending')

    await checklist.get('[data-testid="setup-service"]').trigger('click')
    expect(mockPush).toHaveBeenCalledWith('/accounts?section=services')
    await checklist.get('[data-testid="setup-folder"]').trigger('click')
    expect(mockPush).toHaveBeenCalledWith('/accounts?section=local')
    await checklist.get('[data-testid="setup-location"]').trigger('click')
    expect(mockPush).toHaveBeenCalledWith('/settings?tab=general')

    await checklist.get('[data-testid="setup-checklist-dismiss"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="setup-checklist"]').exists()).toBe(false)
    expect(localStorage.getItem('syncify.setupChecklistDismissed.v1')).toBe('true')
    wrapper.unmount()
    localStorage.clear()
  })

  it('L-19: keeps the checklist visible with Step 1 Done when one account is connected and zero tracks exist', async () => {
    localStorage.clear()
    mockInvoke(baseHandler({
      get_accounts: [{ id: 1, service_id: 1, is_active: true }],
      get_download_settings: {
        library_root: '/music/Syncify',
        download_path: '/music/Syncify',
        download_path_configured: false,
      },
    }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(testText(wrapper, 'kpi-tracks-value')).toBe('0')
    const checklist = wrapper.get('[data-testid="setup-checklist"]')
    expect(checklist.get('[data-testid="setup-checklist-progress"]').text()).toBe('1 of 3 completed')
    expect(checklist.get('[data-testid="setup-service"]').attributes('data-completed')).toBe('true')
    expect(checklist.get('[data-testid="setup-service-status"]').text()).toBe('Done')
    expect(checklist.get('[data-testid="setup-folder"]').attributes('data-completed')).toBe('false')
    expect(checklist.get('[data-testid="setup-location"]').attributes('data-completed')).toBe('false')
    wrapper.unmount()
  })

  it('L-19: keeps the checklist visible with Step 2 Done when local tracks exist and zero services are connected', async () => {
    localStorage.clear()
    mockInvoke(baseHandler({
      get_dashboard_snapshot: unifiedSnapshot({
        stats: { total_tracks: 12, total_downloads: 0, total_albums: 2 },
      }),
      query_library_counts: { total: 12, downloaded: 0, albums: 2, artists: 2, byService: [], byAccount: [] },
      get_download_settings: {
        library_root: '/music/Syncify',
        download_path: '/music/Syncify',
        download_path_configured: false,
      },
    }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    const checklist = wrapper.get('[data-testid="setup-checklist"]')
    expect(checklist.get('[data-testid="setup-checklist-progress"]').text()).toBe('1 of 3 completed')
    expect(checklist.get('[data-testid="setup-service"]').attributes('data-completed')).toBe('false')
    expect(checklist.get('[data-testid="setup-folder"]').attributes('data-completed')).toBe('true')
    expect(checklist.get('[data-testid="setup-folder-status"]').text()).toBe('Done')
    expect(checklist.get('[data-testid="setup-location"]').attributes('data-completed')).toBe('false')
    wrapper.unmount()
  })

  it('L-19: marks Step 3 Done once a download location is saved and re-shows the checklist if an account is deleted', async () => {
    localStorage.clear()
    vi.useFakeTimers()
    try {
      mockInvoke(baseHandler({
        get_accounts: [{ id: 1, service_id: 1, is_active: true }],
        get_dashboard_snapshot: unifiedSnapshot({
          stats: { total_tracks: 5, total_downloads: 5, total_albums: 1 },
        }),
        query_library_counts: { total: 5, downloaded: 5, albums: 1, artists: 1, byService: [], byAccount: [] },
        get_download_settings: {
          library_root: '/music/Syncify',
          download_path: '/music/Syncify',
          download_path_configured: true,
        },
      }))
      const wrapper = mount(DashboardView)
      await flushPromises()
      expect(wrapper.find('[data-testid="setup-checklist"]').exists()).toBe(false)

      mockInvoke(baseHandler({
        get_download_settings: {
          library_root: '/music/Syncify',
          download_path: '/music/Syncify',
          download_path_configured: true,
        },
      }))
      emitMockEvent('auth-state-updated', {})
      await vi.advanceTimersByTimeAsync(15_000)
      await flushPromises()

      const checklist = wrapper.get('[data-testid="setup-checklist"]')
      expect(checklist.get('[data-testid="setup-location"]').attributes('data-completed')).toBe('true')
      expect(checklist.get('[data-testid="setup-location-status"]').text()).toBe('Done')
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('routes the primary action to Accounts, where each account is synced', async () => {
    const wrapper = mount(DashboardView)
    await flushPromises()

    await wrapper.get('[data-testid="sync-accounts"]').trigger('click')
    expect(mockPush).toHaveBeenCalledWith('/accounts')
  })
})

describe('DashboardView.vue — KPIs from real aggregates', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()
    resetPlayer()
  })

  function populated(extra: Record<string, unknown> = {}) {
    return baseHandler({
      get_dashboard_snapshot: unifiedSnapshot({
        stats: { total_tracks: 100, total_downloads: 60, total_albums: 12 },
        // El delta sale del snapshot más antiguo con pistas, no del orden del array.
        snapshots: [
          { id: 2, snapshot_date: '2026-12-10', total_tracks: 95 },
          { id: 1, snapshot_date: '2026-11-20', total_tracks: 80 },
          { id: 0, snapshot_date: '2026-11-19', total_tracks: 0 },
        ],
        metadata: { total_tracks: 100, with_musicbrainz_id: 45 },
      }),
      get_queue_stats: { total: 10, queued: 3, downloading: 2, completed: 4, failed: 1, paused: 0 },
      get_duplicate_stats: 2,
      // C-13: los KPIs leen las cifras vivas de Library.
      query_library_counts: { total: 100, downloaded: 60, albums: 12, artists: 7, byService: [], byAccount: [] },
      list_track_identity_reviews: [{ id: 1, service_id: 1, service_name: 'qobuz', service_track_id: 'q1', reason: 'ambiguous' }],
      list_metadata_reviews: [{ id: 1, track_id: 5 }, { id: 2, track_id: 6 }, { id: 3, track_id: 7 }],
      get_service_statuses: [
        { name: 'qobuz', connected: true, credentials_invalid: false, last_synced: null },
        { name: 'spotify', connected: true, credentials_invalid: true, last_synced: null },
      ],
      ...extra,
    })
  }

  it('fills each card from the snapshot, the queue, the reviews and the providers', async () => {
    mockInvoke(populated())
    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(testText(wrapper, 'kpi-tracks-value')).toBe('100')
    expect(testText(wrapper, 'kpi-tracks-delta')).toBe('+20')
    expect(testText(wrapper, 'kpi-tracks-foot')).toBe('60 downloaded · 60%')
    expect(testText(wrapper, 'kpi-identified-value')).toBe('45')
    expect(testText(wrapper, 'kpi-identified-percent')).toBe('45%')
    expect(testText(wrapper, 'kpi-reviews-value')).toBe('6')
    expect(testText(wrapper, 'kpi-reviews-breakdown')).toBe('2 duplicate groups · 1 identity · 3 tags')
    expect(testText(wrapper, 'kpi-queue-value')).toBe('5')
    expect(testText(wrapper, 'kpi-queue-failed')).toBe('1 failed')
    // Una cuenta con credenciales caducadas no cuenta como conectada.
    expect(testText(wrapper, 'kpi-providers-value')).toBe('1 / 2')
    expect(wrapper.find('[data-testid="review-conflicts"]').exists()).toBe(true)
    expect(wrapper.find('[data-testid="auto-resolve"]').exists()).toBe(true)
  })

  it('L-01: Auto-resolve merges only identity proposals through the undoable engine', async () => {
    const calls: { cmd: string, args: unknown }[] = []
    const track = (id: number) => ({ id, title: `T${id}`, artist: 'A', album: 'B', sources: [], accounts: [] })
    const base = populated({
      get_track_merge_proposals: [
        { rule: 'identity', keep: track(1), merge: [track(2)] },
        { rule: 'same_song', keep: track(3), merge: [track(4)] },
      ],
      apply_track_merge_proposals: 1,
    })
    mockInvoke((cmd: string, args?: unknown) => {
      calls.push({ cmd, args })
      return base(cmd, args as never)
    })
    const wrapper = mount(DashboardView)
    await flushPromises()

    await wrapper.get('[data-testid="auto-resolve"]').trigger('click')
    await flushPromises()
    const { dialogQueue, resolveDialog } = useDialog()
    expect(dialogQueue.value.length).toBe(1)
    resolveDialog('confirm')
    await flushPromises()

    expect(calls.some(c => c.cmd === 'auto_resolve_duplicates')).toBe(false)
    const apply = calls.find(c => c.cmd === 'apply_track_merge_proposals')
    expect(apply?.args).toEqual({ groups: [{ keepTrackId: 1, mergeTrackIds: [2] }] })
  })

  it('sends each card to the screen that resolves it', async () => {
    mockInvoke(populated())
    const wrapper = mount(DashboardView)
    await flushPromises()

    const expectedRoutes: Array<[string, string]> = [
      ['kpi-tracks', '/library'],
      ['kpi-identified', '/metadata'],
      ['kpi-reviews', '/reviews'],
      ['kpi-storage', '/settings'],
      ['kpi-providers', '/accounts'],
      ['kpi-queue', '/downloads?filter=failed'],
    ]

    for (const [testId, route] of expectedRoutes) {
      const card = wrapper.get(`[data-testid="${testId}"]`)
      expect(card.element.tagName).toBe('BUTTON')
      expect(card.attributes('type')).toBe('button')
      await card.trigger('click')
      expect(mockPush).toHaveBeenLastCalledWith(route)
    }
  })

  it('isolates a storage query failure on initial load and recovers via inline retry without re-querying healthy cards', async () => {
    let failStorage = true
    const calls: string[] = []
    const healthy = populated({
      get_storage_stats: {
        used_bytes: 1073741824,
        total_bytes: 10737418240,
        available_bytes: 9663676416,
        path: '/music',
        breakdown: [],
      },
    })
    mockInvoke((command, args) => {
      calls.push(command)
      if (command === 'get_storage_stats' && failStorage) {
        throw new Error('disk offline')
      }
      return healthy(command, args)
    })

    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(wrapper.find('[data-testid="dashboard-error"]').exists()).toBe(false)
    expect(testText(wrapper, 'kpi-tracks-value')).toBe('100')
    expect(testText(wrapper, 'kpi-identified-value')).toBe('45')
    expect(testText(wrapper, 'kpi-reviews-value')).toBe('6')
    expect(testText(wrapper, 'kpi-providers-value')).toBe('1 / 2')
    expect(testText(wrapper, 'kpi-queue-value')).toBe('5')

    const storageCard = wrapper.get('[data-testid="kpi-storage"]')
    expect(storageCard.element.tagName).toBe('DIV')
    expect(testText(wrapper, 'kpi-storage-unavailable')).toBe('Unavailable')
    const retryBtn = wrapper.get('[data-testid="kpi-storage-retry"]')
    expect(retryBtn.text().trim()).toBe('Retry')
    // No nested button elements during inline retry.
    expect(storageCard.findAll('button')).toHaveLength(1)

    failStorage = false
    calls.length = 0
    await retryBtn.trigger('click')
    await flushPromises()

    expect(calls).toEqual(['get_storage_stats'])
    expect(wrapper.find('[data-testid="kpi-storage-unavailable"]').exists()).toBe(false)
    expect(wrapper.get('[data-testid="kpi-storage"]').element.tagName).toBe('BUTTON')
    expect(wrapper.get('[data-testid="kpi-storage"] .tp-kpi-value').text().trim()).toBe('1 GB')
  })

  it('isolates snapshot, providers, and queue failures individually and retries only the failed source', async () => {
    const failures = new Set(['get_service_statuses', 'get_queue_stats'])
    const calls: string[] = []
    const healthy = populated()
    mockInvoke((command, args) => {
      calls.push(command)
      if (failures.has(command)) throw new Error(`${command} failed`)
      return healthy(command, args)
    })

    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(wrapper.find('[data-testid="dashboard-error"]').exists()).toBe(false)
    expect(testText(wrapper, 'kpi-tracks-value')).toBe('100')
    expect(testText(wrapper, 'kpi-providers-unavailable')).toBe('Unavailable')
    expect(testText(wrapper, 'kpi-queue-unavailable')).toBe('Unavailable')

    failures.delete('get_service_statuses')
    calls.length = 0
    await wrapper.get('[data-testid="kpi-providers-retry"]').trigger('click')
    await flushPromises()

    expect(calls).toEqual(['get_service_statuses'])
    expect(testText(wrapper, 'kpi-providers-value')).toBe('1 / 2')
    expect(testText(wrapper, 'kpi-queue-unavailable')).toBe('Unavailable')

    failures.delete('get_queue_stats')
    calls.length = 0
    await wrapper.get('[data-testid="kpi-queue-retry"]').trigger('click')
    await flushPromises()

    expect(calls).toEqual(['get_queue_stats'])
    expect(testText(wrapper, 'kpi-queue-value')).toBe('5')
  })

  it('renders full-page dashboard-error only when all four primary KPI queries fail on initial load', async () => {
    let failAll = true
    const healthy = populated()
    mockInvoke((command, args) => {
      if (
        failAll
        && (
          command === 'get_dashboard_snapshot'
          || command === 'get_queue_stats'
          || command === 'get_service_statuses'
          || command === 'get_storage_stats'
        )
      ) {
        throw new Error('backend unreachable')
      }
      return healthy(command, args)
    })

    const wrapper = mount(DashboardView)
    await flushPromises()

    const errorContainer = wrapper.get('[data-testid="dashboard-error"]')
    expect(wrapper.findAll('.stat-card')).toHaveLength(0)

    failAll = false
    await errorContainer.get('button').trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="dashboard-error"]').exists()).toBe(false)
    expect(testText(wrapper, 'kpi-tracks-value')).toBe('100')
  })

  it('keeps resolved snapshot updates during figuresRefresh when storage fails', async () => {
    vi.useFakeTimers()
    try {
      let tracks = 100
      let failStorage = false
      mockInvoke((command, args) => {
        if (command === 'get_storage_stats' && failStorage) {
          throw new Error('disk busy')
        }
        return populated({
          get_dashboard_snapshot: unifiedSnapshot({
            stats: { total_tracks: tracks, total_downloads: 60, total_albums: 12 },
            metadata: { total_tracks: tracks, with_musicbrainz_id: 45 },
          }),
          query_library_counts: new Error('counts busy'),
        })(command, args)
      })

      const wrapper = mount(DashboardView)
      await flushPromises()
      expect(testText(wrapper, 'kpi-tracks-value')).toBe('100')

      tracks = 125
      failStorage = true
      emitMockEvent('syncify:download_progress', { queue_id: 1, status: 'completed', terminal: true })
      await vi.advanceTimersByTimeAsync(60_000)
      await flushPromises()

      expect(testText(wrapper, 'kpi-tracks-value')).toBe('125')
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('L-19: hides the setup checklist once all three setup steps are complete', async () => {
    localStorage.clear()
    mockInvoke(populated({
      get_accounts: [{ id: 1, service_id: 1, is_active: true }],
      get_download_settings: {
        library_root: '/music/Syncify',
        download_path: '/music/Syncify',
        download_path_configured: true,
      },
    }))
    const wrapper = mount(DashboardView)
    await flushPromises()
    expect(wrapper.find('[data-testid="setup-checklist"]').exists()).toBe(false)
  })

  it('C-15: opens the Reviews inbox on the Duplicates tab when only duplicates are pending', async () => {
    mockInvoke(populated({ list_track_identity_reviews: [], list_metadata_reviews: [] }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(testText(wrapper, 'kpi-reviews-value')).toBe('2')
    await wrapper.get('[data-testid="review-conflicts"]').trigger('click')
    expect(mockPush).toHaveBeenLastCalledWith('/reviews?tab=duplicate')
  })

  it('keeps the page when a review list fails, counting it as zero', async () => {
    mockInvoke(populated({ list_metadata_reviews: new Error('db locked') }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(testText(wrapper, 'kpi-reviews-value')).toBe('3')
    expect(wrapper.find('[data-testid="dashboard-error"]').exists()).toBe(false)
  })

  it('C-13: con las cifras de Library, los KPIs no usan las tablas crudas del snapshot', async () => {
    mockInvoke(populated({
      get_dashboard_snapshot: unifiedSnapshot({ stats: { total_tracks: 140, total_downloads: 90, total_albums: 30 } }),
    }))
    const wrapper = mount(DashboardView)
    await flushPromises()
    expect(testText(wrapper, 'kpi-tracks-value')).toBe('100')
    expect(testText(wrapper, 'kpi-tracks-foot')).toBe('60 downloaded · 60%')
  })

  it('shows no delta without history', async () => {
    mockInvoke(populated({
      get_dashboard_snapshot: unifiedSnapshot({ stats: { total_tracks: 100, total_downloads: 60 } }),
    }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(testText(wrapper, 'kpi-tracks-value')).toBe('100')
    expect(wrapper.find('[data-testid="kpi-tracks-delta"]').exists()).toBe(false)
  })
})

describe('DashboardView.vue — listening', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()
    resetPlayer()
  })

  it('lists local plays in the order the backend ranks them and plays on click', async () => {
    mockInvoke(baseHandler({
      get_listening_overview: {
        total_plays: 20,
        top_tracks: [listeningTrack(2, 'Second', 9), listeningTrack(1, 'First', 4)],
        top_artists: [{ artist_id: 7, name: 'Ana', image_url: null, play_count: 13, track_count: 2 }],
        recently_played: [],
        rediscover: [],
      },
    }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    await wrapper.get('[data-testid="listening-tab-tracks"]').trigger('click')
    const rows = wrapper.findAll('[data-testid="top-track"]')
    expect(rows.map(r => r.find('p').text())).toEqual(['Second', 'First'])
    expect(rows[0].findAll('p')[1].text()).toBe('Artist 2 · 9 plays')

    await rows[0].trigger('click')
    expect(playerMock.play).toHaveBeenCalledWith({
      id: 2, title: 'Second', artist: 'Artist 2', album: 'Album 2', coverUrl: null,
    })

    await wrapper.get('[data-testid="listening-tab-artists"]').trigger('click')
    const artist = wrapper.get('[data-testid="top-artist"]')
    expect(artist.findAll('p').map(p => p.text())).toEqual(['Ana', '13 plays · 2 tracks played'])
    await artist.trigger('click')
    expect(mockPush).toHaveBeenLastCalledWith('/artist/7')
  })

  it('moves between tabs with the arrow keys', async () => {
    mockInvoke(baseHandler())
    const wrapper = mount(DashboardView, { attachTo: document.body })
    await flushPromises()

    const tablist = wrapper.get('[role="tablist"]')
    await tablist.trigger('keydown', { key: 'ArrowRight' })
    expect(wrapper.get('[data-testid="listening-tab-tracks"]').attributes('aria-selected')).toBe('true')
    await tablist.trigger('keydown', { key: 'ArrowLeft' })
    await tablist.trigger('keydown', { key: 'ArrowLeft' })
    expect(wrapper.get('[data-testid="listening-tab-artists"]').attributes('aria-selected')).toBe('true')
    wrapper.unmount()
  })

  it('shows a retry in the panel when the listening read fails, without failing the page', async () => {
    let calls = 0
    const handler = baseHandler()
    mockInvoke((command, args) => {
      if (command === 'get_listening_overview') {
        calls += 1
        throw new Error('no such table')
      }
      return handler(command, args)
    })
    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(wrapper.find('[data-testid="dashboard-error"]').exists()).toBe(false)
    expect(wrapper.findAll('.stat-card')).toHaveLength(6)
    await wrapper.get('[data-testid="listening-tab-tracks"]').trigger('click')
    const alert = wrapper.get('[data-testid="top-tracks"] [role="alert"]')
    expect(alert.find('p').text()).toBe('Could not load listening stats: no such table')

    const before = calls
    await alert.get('button').trigger('click')
    await flushPromises()
    expect(calls).toBe(before + 1)
  })

  it('puts the playing track first, then history newest first, resolving restored entries', async () => {
    mockInvoke(baseHandler({
      get_track_metadata: { track_id: 3, title: 'Restored', artist_name: 'Cleo', album_name: null, cover_art_url: null },
    }))
    playerMock.state!.current.value = { id: 1, title: 'Now', artist: 'Ana' }
    playerMock.state!.durationSec.value = 200
    playerMock.state!.positionSec.value = 50
    playerMock.state!.history.value = [
      { entryId: 'a', trackId: 2, track: { id: 2, title: 'Older', artist: 'Beto' } },
      { entryId: 'b', trackId: 3 },
      { entryId: 'c', trackId: 1, track: { id: 1, title: 'Now', artist: 'Ana' } },
      { entryId: 'd', trackId: 0 },
    ]
    const wrapper = mount(DashboardView)
    await flushPromises()

    const items = wrapper.findAll('[data-testid="continue-item"]')
    expect(items.map(i => i.find('p').text())).toEqual(['Now', 'Restored', 'Older'])
    expect(items[0].findAll('p')[1].text()).toBe('Ana · 2:30 left')

    await items[0].trigger('click')
    expect(playerMock.toggle).toHaveBeenCalledOnce()
    await items[2].trigger('click')
    expect(playerMock.play).toHaveBeenCalledWith({ id: 2, title: 'Older', artist: 'Beto' })
  })

  it('does not re-render DashboardView or rebuild continueItems across 20 playback ticks while updating progress leaf', async () => {
    mockInvoke(baseHandler())
    playerMock.state!.current.value = { id: 1, title: 'Now', artist: 'Ana' }
    playerMock.state!.durationSec.value = 200
    playerMock.state!.positionSec.value = 50
    playerMock.state!.history.value = []

    let dashboardUpdates = 0
    let scrollRegionUpdates = 0
    const wrapper = mount(DashboardView, {
      global: {
        mixins: [{
          updated() {
            const type = this.$?.type as { name?: string; __name?: string } | undefined
            if (type === DashboardView || type?.name === 'DashboardView' || type?.__name === 'DashboardView') {
              dashboardUpdates += 1
            } else if (type?.__name === 'ScrollRegion' || type?.name === 'ScrollRegion') {
              scrollRegionUpdates += 1
            }
          },
        }],
      },
    })
    await flushPromises()
    expect(wrapper.findAll('[data-testid="continue-item"]')[0].findAll('p')[1].text()).toBe('Ana · 2:30 left')
    dashboardUpdates = 0
    scrollRegionUpdates = 0

    for (let i = 1; i <= 20; i += 1) {
      playerMock.state!.positionSec.value = 50 + i * 0.25
      await nextTick()
    }

    expect(dashboardUpdates).toBe(0)
    expect(scrollRegionUpdates).toBe(0)
    const activeItem = wrapper.findAll('[data-testid="continue-item"]')[0]
    expect(activeItem.findAll('p')[1].text()).toBe('Ana · 2:25 left')
    const progressFill = activeItem.find('.bg-accent.rounded-full')
    expect(progressFill.attributes('style')).toBe('width: 28%;')
  })
})

describe('DashboardView.vue — discovery', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()
    resetPlayer()
  })

  it('shows the newest albums and a random set that links to its pages', async () => {
    const queries: Array<{ command: string, sort: string, offset: number, limit: number | null }> = []
    const handler = baseHandler()
    mockInvoke((command, args) => {
      const query = (args as { query?: { sort: string, offset: number, limit: number | null } })?.query
      if (command === 'query_library_albums' && query) {
        queries.push({ command, ...query })
        if (query.sort === 'dateAdded') {
          return { albums: [{ albumId: 9, title: 'Newest', artistName: 'Ana' }], total: 1 }
        }
        return { albums: [{ albumId: 4, title: 'Random', artistName: null }], total: 1 }
      }
      if (command === 'query_library_artists' && query) {
        return { artists: [{ artistId: 5, name: 'Beto', albumCount: 2 }], total: 1 }
      }
      return handler(command, args)
    })
    const wrapper = mount(DashboardView)
    await flushPromises()

    const recentQuery = queries.find(q => q.sort === 'dateAdded')
    expect(recentQuery).toMatchObject({ offset: 0, limit: 3 })
    const recent = wrapper.get('[data-testid="recent-album"]')
    await recent.trigger('click')
    expect(mockPush).toHaveBeenLastCalledWith('/album/9')

    expect(wrapper.get('[data-testid="random-album"]').findAll('p').map(p => p.text())).toEqual(['Random', 'Unknown artist'])
    await wrapper.get('[data-testid="random-artist"]').trigger('click')
    expect(mockPush).toHaveBeenLastCalledWith('/artist/5')
    // Con todo ya a la vista no hay nada que barajar.
    expect(wrapper.get('[aria-label="Shuffle albums"]').attributes('disabled')).toBeDefined()
  })

  it('reads a random page inside the catalog when there is more to shuffle', async () => {
    const offsets: number[] = []
    const handler = baseHandler()
    mockInvoke((command, args) => {
      const query = (args as { query?: { sort: string, offset: number } })?.query
      if (command === 'query_library_albums' && query && query.sort === 'title') {
        offsets.push(query.offset)
        return { albums: [1, 2, 3, 4].map(n => ({ albumId: n + query.offset, title: `A${n}` })), total: 50 }
      }
      return handler(command, args)
    })
    const wrapper = mount(DashboardView)
    await flushPromises()

    const shuffle = wrapper.get('[aria-label="Shuffle albums"]')
    expect(shuffle.attributes('disabled')).toBeUndefined()
    await shuffle.trigger('click')
    await flushPromises()
    // Primera lectura para el total, luego páginas al azar dentro de [0, 46].
    expect(offsets[0]).toBe(0)
    expect(offsets.length).toBe(3)
    for (const offset of offsets) {
      expect(offset).toBeGreaterThanOrEqual(0)
      expect(offset).toBeLessThanOrEqual(46)
    }
  })
})

/**
 * Pruebas de v0.6.6: el informe de diagnóstico salió de la cabecera del
 * Dashboard y vive en Logs (utils/diagnosticReport.spec.ts).
 */
describe('DashboardView.vue — header actions', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()
  })

  it('no longer offers Export Report in the header', async () => {
    mockInvoke((command) => {
      if (command === 'get_dashboard_snapshot') return unifiedSnapshot()
      if (command === 'get_queue_stats') {
        return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      }
      return null
    })
    const wrapper = mount(DashboardView)
    await flushPromises()
    expect(wrapper.find('[data-testid="export-report"]').exists()).toBe(false)
    expect(wrapper.findAll('button').some(b => b.text().includes('Export Report'))).toBe(false)
  })
})

/**
 * Panel de proveedores: una fila por servicio, sus cuentas debajo. Los
 * recuentos salen de `query_library_counts` (pertenencias por cuenta y por
 * servicio), así que una pista en dos cuentas cuenta en ambas, igual que en
 * la cabecera de Biblioteca.
 */
describe('DashboardView.vue — providers', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()
    resetPlayer()
  })

  function providersHandler(extra: Record<string, unknown> = {}) {
    return baseHandler({
      get_accounts: [
        { id: 1, service_id: 1, service_name: 'qobuz', display_name: 'Main', email: null, is_active: true, last_synced: null },
        { id: 2, service_id: 1, service_name: 'QOBUZ ', display_name: 'Old', email: null, is_active: false, last_synced: null },
        { id: 3, service_id: 2, service_name: 'spotify', display_name: 'Me', email: null, is_active: true, last_synced: null, credentials_invalid: true },
        { id: 4, service_id: 2, service_name: 'spotify', display_name: 'Gone', email: null, is_active: false, last_synced: null, state: 'archived' },
      ],
      get_services: [
        { id: 1, name: 'qobuz', supports_download: true, max_quality: null },
        { id: 2, name: 'spotify', supports_download: false, max_quality: null },
        { id: 3, name: 'tidal', supports_download: true, max_quality: null },
        { id: 4, name: 'musicbrainz', supports_download: false, max_quality: null },
      ],
      query_library_counts: {
        total: 140,
        byService: [{ serviceId: 1, serviceName: 'qobuz', count: 120 }, { serviceId: 2, serviceName: 'spotify', count: 40 }],
        byAccount: [{ accountId: 1, displayName: 'Main', serviceName: 'qobuz', count: 120 }, { accountId: 3, displayName: 'Me', serviceName: 'spotify', count: 40 }],
      },
      ...extra,
    })
  }

  it('groups accounts by service, lists streaming services without accounts and leaves metadata sources out', async () => {
    mockInvoke(providersHandler())
    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(listTexts(wrapper, '[data-testid="provider-name"]')).toEqual(['Qobuz', 'Spotify', 'Tidal'])
    expect(listTexts(wrapper, '[data-testid="provider-count"]')).toEqual(['120', '40', '0'])
    const groups = wrapper.findAll('[data-testid="provider-group"]')
    expect(groups.map(g => g.get('[data-testid="provider-status"] .status-indicator__label').text())).toEqual(['Connected', 'Needs attention', 'Not connected'])
    expect(groups.map(g => g.get('[data-testid="provider-status"] .app-icon').text())).toEqual(['check_circle', 'warning', 'wifi_off'])

    // El primero con cuentas abre solo; la archivada no aparece.
    const qobuzAccounts = groups[0].findAll('[data-testid="provider-account"]')
    expect(qobuzAccounts.map(rowParts)).toEqual([['Connected', 'Main', '120'], ['Not connected', 'Old', '· Disabled', '0']])
    expect(qobuzAccounts.map(a => a.get('[data-testid="provider-account-status"]').attributes('aria-hidden'))).toEqual([undefined, undefined])
    expect(qobuzAccounts.map(a => a.get('[data-testid="provider-account-status"] .app-icon').text())).toEqual(['check_circle', 'wifi_off'])
    expect(groups[1].findAll('[data-testid="provider-account"]')).toHaveLength(1)
  })

  it('expands a service on click and offers to connect one with no accounts', async () => {
    mockInvoke(providersHandler())
    const wrapper = mount(DashboardView)
    await flushPromises()

    const tidal = wrapper.findAll('[data-testid="provider-group"]')[2]
    const toggle = tidal.get('button[aria-expanded]')
    expect(toggle.attributes('aria-expanded')).toBe('false')
    await toggle.trigger('click')
    expect(toggle.attributes('aria-expanded')).toBe('true')
    const spotifyAccount = wrapper.findAll('[data-testid="provider-group"]')[1].get('[data-testid="provider-account"]')
    expect(rowParts(spotifyAccount)).toEqual(['Needs attention', 'Me', '· Needs sign-in', '40'])
    expect(spotifyAccount.get('[data-testid="provider-account-status"] .app-icon').text()).toBe('warning')

    const connect = buttonWithText(tidal as unknown as ReturnType<typeof mount>, 'Connect')
    expect(connect).toBeDefined()
    await connect!.trigger('click')
    expect(mockPush).toHaveBeenLastCalledWith('/accounts')
  })

  it('shows dashes, not zeros, when the per-account counts cannot be read', async () => {
    mockInvoke(providersHandler({ query_library_counts: new Error('busy') }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(listTexts(wrapper, '[data-testid="provider-count"]')).toEqual(['—', '—', '—'])
  })

  it('shows a retry when the accounts cannot be read', async () => {
    mockInvoke(providersHandler({ get_accounts: new Error('locked') }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    const alert = wrapper.get('[data-testid="providers-panel"] [role="alert"]')
    expect(alert.find('p').text()).toBe('Could not load providers: locked')
    expect(wrapper.find('[data-testid="dashboard-error"]').exists()).toBe(false)
  })

  it('distinguishes checking, blocked, and reconnect accounts in KPI summary and provider rows', async () => {
    mockInvoke(providersHandler({
      get_service_statuses: [
        { name: 'qobuz', connected: true, credentials_invalid: true, invalid_reason: 'check_pending', last_synced: null },
        { name: 'tidal', connected: true, credentials_invalid: true, invalid_reason: 'account_blocked', last_synced: null },
        { name: 'spotify', connected: true, credentials_invalid: true, invalid_reason: null, last_synced: null },
      ],
      get_accounts: [
        { id: 1, service_id: 1, service_name: 'qobuz', display_name: 'Qobuz User', email: null, is_active: true, state: 'enabled', credentials_invalid: true, invalid_reason: 'check_pending' },
        { id: 2, service_id: 3, service_name: 'tidal', display_name: 'Tidal User', email: null, is_active: true, state: 'enabled', credentials_invalid: true, invalid_reason: 'account_blocked' },
        { id: 3, service_id: 2, service_name: 'spotify', display_name: 'Spotify User', email: null, is_active: true, state: 'enabled', credentials_invalid: true, invalid_reason: null },
      ],
    }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    const kpiSummary = wrapper.get('[data-testid="kpi-providers-summary"]')
    expect(kpiSummary.text()).toBe('1 blocked · 1 need sign-in · 1 checking')
    expect(kpiSummary.classes().includes('text-error')).toBe(true)

    const groups = wrapper.findAll('[data-testid="provider-group"]')
    const byName = new Map(groups.map(g => [g.get('[data-testid="provider-name"]').text(), g]))

    const qobuz = byName.get('Qobuz')!
    expect(qobuz.get('[data-testid="provider-status"] .status-indicator__label').text()).toBe('Checking account')
    expect(qobuz.get('[data-testid="provider-status"] .app-icon').text()).toBe('hourglass_top')
    expect(rowParts(qobuz.get('[data-testid="provider-account"]'))).toEqual(['Checking account', 'Qobuz User', '· Checking', '120'])

    const tidal = byName.get('Tidal')!
    expect(tidal.get('[data-testid="provider-status"] .status-indicator__label').text()).toBe('Account blocked')
    expect(tidal.get('[data-testid="provider-status"] .app-icon').text()).toBe('block')
    expect(rowParts(tidal.get('[data-testid="provider-account"]'))).toEqual(['Account blocked', 'Tidal User', '· Blocked', '0'])

    const spotify = byName.get('Spotify')!
    expect(spotify.get('[data-testid="provider-status"] .status-indicator__label').text()).toBe('Needs attention')
    expect(rowParts(spotify.get('[data-testid="provider-account"]'))).toEqual(['Needs attention', 'Spotify User', '· Needs sign-in', '40'])

    wrapper.unmount()
  })
})


describe('DashboardView.vue — WP-24', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()
    resetPlayer()
  })

  const albums = [1, 2, 3, 4].map(albumId => ({ albumId, title: `A${albumId}`, artistName: 'X', coverArtUrl: null }))

  function counting(calls: string[], overrides: Record<string, unknown> = {}) {
    const base = baseHandler(overrides)
    return (cmd: string, args?: unknown) => {
      calls.push(cmd)
      return base(cmd, args)
    }
  }

  it('L-06: download progress rereads only the queue; a finished one also the figures', async () => {
    vi.useFakeTimers()
    try {
      const calls: string[] = []
      mockInvoke(counting(calls))
      const wrapper = mount(DashboardView)
      await flushPromises()

      calls.length = 0
      for (let i = 0; i < 20; i++) emitMockEvent('syncify:download_progress', { queue_id: 1, status: 'downloading' })
      await vi.advanceTimersByTimeAsync(60_000)
      await flushPromises()
      expect([...new Set(calls)]).toEqual(['get_queue_stats'])

      calls.length = 0
      emitMockEvent('syncify:download_progress', { queue_id: 1, status: 'completed', terminal: true })
      await vi.advanceTimersByTimeAsync(60_000)
      await flushPromises()
      expect(new Set(calls)).toEqual(new Set(['get_queue_stats', 'get_dashboard_snapshot', 'get_storage_stats', 'query_library_counts']))
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('passes includeDuplicates: false to query_library_counts on loadProviders and figuresRefresh', async () => {
    vi.useFakeTimers()
    try {
      const countQueries: Array<Record<string, unknown>> = []
      const base = baseHandler()
      mockInvoke((cmd: string, args?: unknown) => {
        if (cmd === 'query_library_counts' && args && typeof args === 'object' && 'query' in args) {
          countQueries.push((args as { query: Record<string, unknown> }).query)
        }
        return base(cmd, args)
      })
      const wrapper = mount(DashboardView)
      await flushPromises()

      expect(countQueries.length).toBeGreaterThanOrEqual(1)
      expect(countQueries.every(q => q.includeDuplicates === false)).toBe(true)

      const initialCalls = countQueries.length
      emitMockEvent('syncify:download_progress', { queue_id: 1, status: 'completed', terminal: true })
      await vi.advanceTimersByTimeAsync(60_000)
      await flushPromises()

      expect(countQueries.length).toBeGreaterThan(initialCalls)
      expect(countQueries.every(q => q.includeDuplicates === false)).toBe(true)
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('L-06: a background refresh keeps the random picks until Shuffle', async () => {
    vi.useFakeTimers()
    try {
      const calls: string[] = []
      mockInvoke(counting(calls, {
        query_library_albums: { albums, total: 4, hasMore: false },
        query_library_artists: { artists: [], total: 0, hasMore: false },
      }))
      const wrapper = mount(DashboardView)
      await flushPromises()

      calls.length = 0
      emitMockEvent('library-updated', {})
      await vi.advanceTimersByTimeAsync(15_000)
      await flushPromises()

      // Solo «Recently added»: los cuatro álbumes al azar se quedan.
      expect(calls.filter(c => c === 'query_library_albums')).toHaveLength(1)
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('a background refresh recounts the picks it keeps, so Shuffle wakes up', async () => {
    vi.useFakeTimers()
    try {
      let total = 4
      mockInvoke((command, args) => baseHandler({
        query_library_albums: { albums, total, hasMore: false },
        query_library_artists: { artists: [], total: 0, hasMore: false },
      })(command, args))
      const wrapper = mount(DashboardView)
      await flushPromises()
      expect(wrapper.get('[aria-label="Shuffle albums"]').attributes('disabled')).toBeDefined()

      total = 9
      emitMockEvent('library-updated', {})
      await vi.advanceTimersByTimeAsync(15_000)
      await flushPromises()

      expect(wrapper.get('[aria-label="Shuffle albums"]').attributes('disabled')).toBeUndefined()
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('watches the carousel size and lets go of it on unmount', async () => {
    const observe = vi.fn()
    const disconnect = vi.fn()
    vi.stubGlobal('ResizeObserver', class {
      observe = observe
      disconnect = disconnect
    })
    mockInvoke(baseHandler())
    const wrapper = mount(DashboardView)
    await flushPromises()
    expect(observe).toHaveBeenCalled()
    disconnect.mockClear()

    wrapper.unmount()

    expect(disconnect).toHaveBeenCalled()
    vi.unstubAllGlobals()
  })

  it('L-17: the confirm button names how many duplicates it resolves', async () => {
    const track = (id: number) => ({ id, title: `T${id}`, artist: 'A', album: 'B', sources: [], accounts: [] })
    mockInvoke(baseHandler({
      get_duplicate_stats: 1,
      get_track_merge_proposals: [{ rule: 'identity', keep: track(1), merge: [track(2), track(3)] }],
    }))
    const wrapper = mount(DashboardView)
    await flushPromises()

    await wrapper.get('[data-testid="auto-resolve"]').trigger('click')
    await flushPromises()
    const { dialogQueue, resolveDialog } = useDialog()
    expect(dialogQueue.value[0].confirmLabel).toMatch(/\b2\b/)
    resolveDialog('cancel')
  })

  it('L-18: a chevron with nothing left on its side is disabled', async () => {
    mockInvoke(baseHandler())
    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(wrapper.get('[data-testid="listening-prev"]').attributes('disabled')).toBeDefined()
    const panel = wrapper.get('[data-testid="continue-listening"]')
    Object.defineProperty(panel.element, 'scrollWidth', { value: 900, configurable: true })
    Object.defineProperty(panel.element, 'clientWidth', { value: 300, configurable: true })
    await panel.trigger('scroll')
    expect(wrapper.get('[data-testid="listening-next"]').attributes('disabled')).toBeUndefined()
  })

  it('refreshes carousel chevrons when ResizeObserver reports a container resize', async () => {
    const originalResizeObserver = globalThis.ResizeObserver
    const observed: Element[] = []
    const resizeCallbacks: ResizeObserverCallback[] = []
    const disconnect = vi.fn()

    class MockResizeObserver {
      constructor(callback: ResizeObserverCallback) {
        resizeCallbacks.push(callback)
      }
      observe(target: Element) {
        observed.push(target)
      }
      unobserve() {}
      disconnect() {
        disconnect()
      }
    }

    globalThis.ResizeObserver = MockResizeObserver as unknown as typeof ResizeObserver
    try {
      mockInvoke(baseHandler())
      const wrapper = mount(DashboardView)
      await flushPromises()

      const panel = wrapper.get('[data-testid="continue-listening"]')
      expect(observed.includes(panel.element)).toBe(true)
      expect(wrapper.get('[data-testid="listening-next"]').attributes('disabled')).toBeDefined()

      Object.defineProperty(panel.element, 'scrollWidth', { value: 900, configurable: true })
      Object.defineProperty(panel.element, 'clientWidth', { value: 300, configurable: true })
      expect(resizeCallbacks.length).toBeGreaterThan(0)
      for (const callback of resizeCallbacks) {
        callback([], {} as ResizeObserver)
      }
      await flushPromises()

      expect(wrapper.get('[data-testid="listening-next"]').attributes('disabled')).toBeUndefined()

      wrapper.unmount()
      expect(disconnect).toHaveBeenCalled()
    } finally {
      globalThis.ResizeObserver = originalResizeObserver
    }
  })
})

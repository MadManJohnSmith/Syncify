/**
 * Unit tests for DashboardView.vue (TASK-128)
 * Verifies zero fictitious mocks, honest empty states with CTAs,
 * real library growth derivations, and recent activity population.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { save as saveDialog } from '@tauri-apps/plugin-dialog'
import DashboardView from '@/views/DashboardView.vue'
import { mockInvoke, resetMocks } from '../setup'

const mockPush = vi.fn()

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: mockPush }),
  useRoute: () => ({ query: {}, params: {} }),
}))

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

describe('DashboardView.vue (TASK-128 UI Completion)', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()

    mockInvoke((command) => {
      if (command === 'get_dashboard_snapshot') return unifiedSnapshot()
      if (command === 'get_queue_stats') {
        return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      }
      if (command === 'get_service_statuses') return []
      if (command === 'get_storage_stats') {
        return { used_bytes: 0, available_bytes: 107374182400 }
      }
      if (command === 'get_top_artists') return []
      if (command === 'get_top_genres') return []
      if (command === 'get_audio_quality_distribution') return []
      if (command === 'get_duplicate_stats') return 0
      if (command === 'get_queue') return []
      if (command === 'check_ffmpeg') return { success: true }
      if (command === 'check_fingerprint') return { success: true }
      return null
    })
  })

  it('renders honest empty states with CTAs when library and queue are brand new', async () => {
    const wrapper = mount(DashboardView)
    await flushPromises()

    // Library growth honest empty state
    expect(wrapper.text()).toContain('No library growth data')
    expect(wrapper.text()).toContain('Track trends and history will appear here once tracks are imported.')

    // Recent activity honest empty state
    expect(wrapper.text()).toContain('No recent activity')
    expect(wrapper.text()).toContain('Activity from downloads and queue tasks will appear here.')

    // Validate CTAs are present and clickable
    const libraryCta = wrapper.findAll('button').find(b => b.text().includes('Go to Library'))
    expect(libraryCta).toBeDefined()
    await libraryCta!.trigger('click')
    expect(mockPush).toHaveBeenCalledWith('/library')

    const queueCta = wrapper.findAll('button').find(b => b.text().includes('Go to Queue'))
    expect(queueCta).toBeDefined()
    await queueCta!.trigger('click')
    expect(mockPush).toHaveBeenCalledWith('/queue')
  })

  it('derives growth stats from real library stats when historical snapshots are empty', async () => {
    mockInvoke((command) => {
      if (command === 'get_dashboard_snapshot') {
        return unifiedSnapshot({ stats: { total_tracks: 100, total_downloads: 60 } })
      }
      return null
    })

    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(wrapper.text()).not.toContain('No library growth data')
    expect(wrapper.text()).toContain('Current')
    expect(wrapper.text()).toContain('Total tracks')
    expect(wrapper.text()).toContain('Downloaded')
  })

  it('populates recent activity from real queue downloads', async () => {
    mockInvoke((command) => {
      if (command === 'get_queue') {
        return [
          {
            id: 101,
            track_id: 1,
            title: 'Stairway to Heaven',
            artist: 'Led Zeppelin',
            status: 'complete',
            priority: 1,
            progress_percent: 100,
            created_at: new Date(Date.now() - 3600000).toISOString(),
            completed_at: new Date(Date.now() - 1800000).toISOString(),
          },
          {
            id: 102,
            track_id: 2,
            title: 'Bohemian Rhapsody',
            artist: 'Queen',
            status: 'downloading',
            priority: 1,
            progress_percent: 50,
            created_at: new Date(Date.now() - 60000).toISOString(),
            started_at: new Date(Date.now() - 30000).toISOString(),
          },
          {
            id: 103,
            track_id: 3,
            title: 'Hotel California',
            artist: 'Eagles',
            status: 'failed',
            priority: 1,
            progress_percent: 10,
            created_at: new Date(Date.now() - 120000).toISOString(),
            error_message: 'Stream unavailable',
          },
        ]
      }
      return null
    })

    const wrapper = mount(DashboardView)
    await flushPromises()

    expect(wrapper.text()).not.toContain('No recent activity')
    expect(wrapper.text()).toContain('Downloaded: Stairway to Heaven • Led Zeppelin')
    expect(wrapper.text()).toContain('Downloading: Bohemian Rhapsody • Queen')
    expect(wrapper.text()).toContain('Failed: Hotel California • Eagles')
  })
})

/**
 * #568 — la descarga por `<a download>` la guardaba WebKitGTK sin preguntar en
 * el directorio de trabajo del proceso. Ahora la ruta sale del diálogo de
 * guardar y el fichero lo escribe `write_text_file`.
 */
describe('DashboardView.vue — export report (#568)', () => {
  function stubDashboard(writes: Array<{ path: string; contents: string }>) {
    mockInvoke((command, args) => {
      if (command === 'get_dashboard_snapshot') return unifiedSnapshot()
      if (command === 'get_queue_stats') {
        return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      }
      if (command === 'write_text_file') {
        const a = args as { path: string; contents: string }
        writes.push({ path: a.path, contents: a.contents })
        return a.contents.length
      }
      return null
    })
  }

  function exportButton(wrapper: ReturnType<typeof mount>) {
    return wrapper.findAll('button').find(b => b.text().includes('Export Report'))
  }

  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()
    vi.mocked(saveDialog).mockClear()
  })

  it('saves through the dialog-resolved path instead of the process cwd', async () => {
    const writes: Array<{ path: string; contents: string }> = []
    stubDashboard(writes)
    vi.mocked(saveDialog).mockResolvedValueOnce('/home/user/Documents/syncify-dashboard-report.json')

    const wrapper = mount(DashboardView)
    await flushPromises()

    const button = exportButton(wrapper)
    expect(button).toBeDefined()
    await button!.trigger('click')
    await flushPromises()

    expect(saveDialog).toHaveBeenCalledOnce()
    expect(writes).toHaveLength(1)
    expect(writes[0].path).toBe('/home/user/Documents/syncify-dashboard-report.json')
    const report = JSON.parse(writes[0].contents)
    expect(typeof report.exportedAt).toBe('string')
    expect(report.libraryStats).toBeTypeOf('object')
  })

  it('writes nothing when the user cancels the save dialog', async () => {
    const writes: Array<{ path: string; contents: string }> = []
    stubDashboard(writes)
    vi.mocked(saveDialog).mockResolvedValueOnce(null)

    const wrapper = mount(DashboardView)
    await flushPromises()

    await exportButton(wrapper)!.trigger('click')
    await flushPromises()

    expect(saveDialog).toHaveBeenCalledOnce()
    expect(writes).toHaveLength(0)
  })
})

/**
 * WF-DASH-01 — tarjeta "Sources" del dashboard.
 *
 * Contrato verificado contra el backend:
 *  - `get_service_statuses` (src-tauri/src/commands/service.rs:1219-1251) devuelve
 *    `library_count` = `COUNT(*) FROM library_entries le WHERE le.account_id = a.id`
 *    de LA cuenta activa de ese servicio. `library_entries` tiene
 *    UNIQUE(account_id, track_id) (migrations/0002_normalize_schema.sql:144), así
 *    que la misma pista en dos cuentas cuenta 1 en cada una.
 *  - `total_tracks` del dashboard viene de la VIEW `library_stats`
 *    (migrations/0085_alignment_audit.sql:212-218) = `COUNT(*) FROM tracks`,
 *    pistas únicas.
 *  Por tanto una pista presente en dos servicios suma cobertura en ambas barras:
 *  miden cobertura de biblioteca, NO reparto exclusivo, y no suman 100 %.
 */
describe('DashboardView.vue — Sources coverage card (WF-DASH-01)', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()

    mockInvoke((command) => {
      if (command === 'get_dashboard_snapshot') return unifiedSnapshot()
      if (command === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      if (command === 'get_storage_stats') return { used_bytes: 0, available_bytes: 107374182400 }
      if (command === 'get_top_artists') return []
      if (command === 'get_top_genres') return []
      if (command === 'get_audio_quality_distribution') return []
      if (command === 'get_duplicate_stats') return 0
      if (command === 'get_queue') return []
      return null
    })
  })

  function serviceStatus(entries: { name: string, library_count: number, connected?: boolean }[]) {
    return entries.map(e => ({
      name: e.name,
      connected: e.connected ?? true,
      account_email: `${e.name}@example.test`,
      library_count: e.library_count,
      favorites_count: 0,
      playlists_count: 0,
      last_synced: null,
      credentials_invalid: false,
    }))
  }

  function renderSources(withTracks = 0) {
    mockInvoke((command) => {
      if (command === 'get_dashboard_snapshot') return unifiedSnapshot({ stats: { total_tracks: withTracks } })
      if (command === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      if (command === 'get_service_statuses') {
        return serviceStatus([
          { name: 'qobuz', library_count: 30 },
          { name: 'spotify', library_count: 30 },
          { name: 'deezer', library_count: 40 },
        ])
      }
      if (command === 'get_storage_stats') return { used_bytes: 0, available_bytes: 107374182400 }
      if (command === 'get_top_artists') return []
      if (command === 'get_top_genres') return []
      if (command === 'get_audio_quality_distribution') return []
      if (command === 'get_duplicate_stats') return 0
      if (command === 'get_queue') return []
      return null
    })
  }

  function sourceRows(wrapper: ReturnType<typeof mount>) {
    return wrapper.find('.service-distribution').findAll('.space-y-2 > div')
  }

  it.each([
    {
      name: 'solape entre servicios: cada servicio cuenta la pista, sin normalizar a un reparto',
      // 60 pistas únicas reales, pero 30 + 30 + 40 = 100 entradas contadas.
      tracks: 60,
      // Ninguna barra se recorta para que el total quepa en 100 %.
      expected: ['50%', '50%', '67%'], // 30/60, 30/60 solapada con Qobuz, 40/60
    },
    {
      name: 'biblioteca vacía: no divide por cero y pinta barras al 0%',
      tracks: 0,
      expected: ['0%', '0%', '0%'],
    },
  ])('service distribution percentages: $name', async ({ tracks, expected }) => {
    renderSources(tracks)
    const wrapper = mount(DashboardView)
    await flushPromises()

    const rows = sourceRows(wrapper)
    expect(rows.length).toBe(3)
    rows.forEach((row, index) => {
      expect(row.text()).toContain(expected[index])
    })
  })

  it('assigns the color by normalized service name, not by array position', async () => {
    renderSources(100)
    const wrapper = mount(DashboardView)
    await flushPromises()

    const rows = sourceRows(wrapper)
    const barOf = (row: typeof rows[number]) => row.find('.h-full').classes()

    // Orden del backend: Qobuz, Spotify, Deezer.
    expect(rows[0].text()).toContain('Qobuz')
    expect(barOf(rows[0])).toContain('bg-blue-600')
    expect(rows[1].text()).toContain('Spotify')
    expect(barOf(rows[1])).toContain('bg-green-500')
    expect(rows[2].text()).toContain('Deezer')
    expect(barOf(rows[2])).toContain('bg-purple-500')

    // Mismo fixture con el orden invertido: cada servicio conserva su color.
    mockInvoke((command) => {
      if (command === 'get_dashboard_snapshot') return unifiedSnapshot({ stats: { total_tracks: 100 } })
      if (command === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      if (command === 'get_service_statuses') {
        return serviceStatus([
          { name: ' DEEZER ', library_count: 40 },
          { name: 'spotify', library_count: 30 },
          { name: 'QOBUZ', library_count: 30 },
        ])
      }
      if (command === 'get_storage_stats') return { used_bytes: 0, available_bytes: 107374182400 }
      if (command === 'get_top_artists') return []
      if (command === 'get_top_genres') return []
      if (command === 'get_audio_quality_distribution') return []
      if (command === 'get_duplicate_stats') return 0
      if (command === 'get_queue') return []
      return null
    })

    const reordered = mount(DashboardView)
    await flushPromises()

    const reorderedRows = sourceRows(reordered)
    expect(reorderedRows[0].text()).toContain('Deezer')
    expect(barOf(reorderedRows[0])).toContain('bg-purple-500')
    expect(reorderedRows[1].text()).toContain('Spotify')
    expect(barOf(reorderedRows[1])).toContain('bg-green-500')
    expect(reorderedRows[2].text()).toContain('Qobuz')
    expect(barOf(reorderedRows[2])).toContain('bg-blue-600')
  })

  it('reports one row per service when a service has several accounts (active account only)', async () => {
    // El backend ya acota a LA cuenta activa (service.rs:1232-1250, LEFT JOIN con
    // is_active = 1 ORDER BY id DESC LIMIT 1), así que dos cuentas del mismo
    // servicio llegan como UNA fila y no deben multiplicarse en la tarjeta.
    mockInvoke((command) => {
      if (command === 'get_dashboard_snapshot') return unifiedSnapshot({ stats: { total_tracks: 200 } })
      if (command === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      if (command === 'get_service_statuses') {
        // Qobuz: cuenta activa con 200 entradas (todas las pistas), cuenta
        // antigua con 0 — solo debe contarse la activa y sin duplicar filas.
        return serviceStatus([
          { name: 'qobuz', library_count: 200 },
          { name: 'spotify', library_count: 50 },
        ])
      }
      if (command === 'get_storage_stats') return { used_bytes: 0, available_bytes: 107374182400 }
      if (command === 'get_top_artists') return []
      if (command === 'get_top_genres') return []
      if (command === 'get_audio_quality_distribution') return []
      if (command === 'get_duplicate_stats') return 0
      if (command === 'get_queue') return []
      return null
    })

    const wrapper = mount(DashboardView)
    await flushPromises()

    const rows = sourceRows(wrapper)
    // Una fila por servicio, no una por cuenta.
    expect(rows.length).toBe(2)
    expect(rows[0].text()).toContain('Qobuz')
    expect(rows[0].text()).toContain('100%') // 200/200: cobertura total
    expect(rows[1].text()).toContain('Spotify')
    expect(rows[1].text()).toContain('25%')  // 50/200
  })
})

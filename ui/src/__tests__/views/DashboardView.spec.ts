/**
 * Unit tests for DashboardView.vue (TASK-128)
 * Verifies zero fictitious mocks, honest empty states with CTAs,
 * real library growth derivations, and recent activity population.
 */
import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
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

  it('counts a track present in several services as coverage in each service (no normalization to a share)', async () => {
    // 60 pistas únicas reales, pero 30 + 30 + 40 = 100 entradas contadas.
    renderSources(60)
    const wrapper = mount(DashboardView)
    await flushPromises()

    const rows = sourceRows(wrapper)
    // Ninguna barra se recorta para que el total quepa en 100 %.
    expect(rows[0].text()).toContain('50%')  // 30/60
    expect(rows[1].text()).toContain('50%')  // 30/60, solapada con Qobuz
    expect(rows[2].text()).toContain('67%')  // 40/60
  })

  it('does not divide by zero and shows 0% bars when the library has no tracks', async () => {
    renderSources(0)
    const wrapper = mount(DashboardView)
    await flushPromises()

    const rows = sourceRows(wrapper)
    expect(rows.length).toBe(3)
    for (const row of rows) {
      expect(row.text()).toContain('0%')
    }
  })

})

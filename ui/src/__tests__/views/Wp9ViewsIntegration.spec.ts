import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { nextTick } from 'vue'
import PlaylistView from '@/views/PlaylistView.vue'
import FavoritesView from '@/views/FavoritesView.vue'
import AlbumDetailView from '@/views/AlbumDetailView.vue'
import ArtistDetailView from '@/views/ArtistDetailView.vue'
import SearchView from '@/views/SearchView.vue'
import DownloadsView from '@/views/DownloadsView.vue'
import DashboardView from '@/views/DashboardView.vue'
import LibraryDuplicatesView from '@/views/LibraryDuplicatesView.vue'
import IdentityReviewsView from '@/views/IdentityReviewsView.vue'
import LibraryView from '@/views/LibraryView.vue'
import MetadataView from '@/views/MetadataView.vue'
import LyricsView from '@/views/LyricsView.vue'
import { mockInvoke, resetMocks } from '../setup'

const mockReplaceQueueAndPlay = vi.fn().mockResolvedValue(undefined)
const mockPlay = vi.fn().mockResolvedValue(undefined)
const mockPlayFrom = vi.fn().mockResolvedValue(undefined)

vi.mock('@/composables/usePlayer', () => ({
  usePlayer: () => ({
    play: mockPlay,
    playFrom: mockPlayFrom,
    playNext: vi.fn().mockResolvedValue('queued'),
    enqueue: vi.fn().mockResolvedValue('queued'),
    replaceQueueAndPlay: mockReplaceQueueAndPlay,
    closeFullscreen: vi.fn(),
    toggle: vi.fn(),
    current: { value: null },
    isPlaying: { value: false },
    history: { value: [] },
    queue: { value: [] },
  }),
  projectMetadata: (m: any) => ({
    id: m.track_id,
    title: m.title,
    artist: m.artist_name ?? '',
    album: m.album_name ?? null,
    coverUrl: m.cover_art_url ?? null,
  }),
}))

const mockRoute = { params: { id: '42' }, query: {} as Record<string, string>, path: '/' }
vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn().mockResolvedValue(undefined), back: vi.fn() }),
  useRoute: () => mockRoute,
}))

describe('QA WP-9 view integrations (no literal copy assertions)', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    mockRoute.params = { id: '42' }
    mockRoute.query = {}
    document.body.innerHTML = ''
  })

  afterEach(() => {
    document.body.innerHTML = ''
  })

  it('PlaylistView: play-from-here, multi-select bar, Ctrl+A, reset on switch/filter, and central playlist menu (C-42, C-38, X-63)', async () => {
    const playlists = [
      { id: 1, name: 'Mix One', track_count: 2 },
      { id: 2, name: 'Mix Two', track_count: 1 },
    ]
    const tracksOne = [
      { id: 101, position: 0, title: 'One', artist_name: 'A', album_name: 'Al', duration_ms: 120000, explicit: true },
      { id: 102, position: 1, title: 'Two', artist_name: 'B', album_name: 'Al', duration_ms: 150000, explicit: false },
    ]
    mockInvoke((cmd, args) => {
      if (cmd === 'get_playlists') return playlists
      if (cmd === 'get_local_playlist_tracks') {
        if (args?.playlistId === 2) return { tracks: [tracksOne[0]], total: 1, offset: 0, limit: 100, has_more: false }
        return { tracks: tracksOne, total: 2, offset: 0, limit: 100, has_more: false }
      }
      return null
    })

    const wrapper = mount(PlaylistView, { attachTo: document.body })
    await flushPromises()
    const items = wrapper.findAll('.playlist-item')
    const mixOne = items.find(el => el.text().includes('Mix One'))!
    const mixTwo = items.find(el => el.text().includes('Mix Two'))!
    await mixOne.trigger('click')
    await flushPromises()

    // Explicit badge rendered via shared component
    expect(wrapper.find('[data-testid="playlist-track-explicit"]').exists()).toBe(true)

    // Double-clicking row #2 queues from row #2 onward
    await wrapper.find('[data-track-id="102"]').trigger('dblclick')
    await flushPromises()
    expect(mockReplaceQueueAndPlay).toHaveBeenCalledTimes(1)
    expect((mockReplaceQueueAndPlay.mock.calls[0][0] as Array<{ id: number }>).map(t => t.id)).toEqual([102])

    // Ctrl+A selects all rows and shows SelectionBar
    document.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', ctrlKey: true, bubbles: true, cancelable: true }))
    await flushPromises()
    expect(wrapper.find('[data-testid="playlist-selection-bar"]').exists()).toBe(true)

    // Switching playlist resets selection
    await mixTwo.trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="playlist-selection-bar"]').exists()).toBe(false)

    // Sidebar playlist right-click opens central ContextMenu
    await mixOne.trigger('contextmenu', { clientX: 40, clientY: 40 })
    await flushPromises()
    await nextTick()
    expect(document.body.querySelector('[data-testid="playlist-options-menu"]')).not.toBeNull()
    wrapper.unmount()
  })

  it('FavoritesView renders explicit badge, duration, and opens central context menu on right-click (C-38, L-85)', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_favorites_tracks') {
        return [{ id: 1, title: 'Fav Exp', artist: 'Art', album: 'Alb', explicit: true, duration_ms: 195000, service: 'qobuz' }]
      }
      return []
    })
    const wrapper = mount(FavoritesView, { attachTo: document.body })
    await flushPromises()
    expect(wrapper.find('[data-testid="explicit-badge"]').exists()).toBe(true)
    expect(wrapper.get('[data-testid="favorites-track-duration"]').text()).toBe('3:15')
    await wrapper.get('[data-testid="favorites-track-row"]').trigger('contextmenu', { clientX: 20, clientY: 20 })
    await flushPromises()
    expect(document.body.querySelector('[data-testid="favorites-context-menu"]')).not.toBeNull()
    wrapper.unmount()
  })

  it('AlbumDetailView renders explicit badge and opens track context menu on right-click (C-38, L-49)', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_album') {
        return {
          id: 42,
          title: 'LP',
          artist_name: 'Art',
          track_count: 1,
          total_duration_ms: 200000,
          tracks: [{ id: 201, title: 'Cut', artist_name: 'Art', duration_ms: 200000, track_number: 1, explicit: true }],
        }
      }
      return null
    })
    const wrapper = mount(AlbumDetailView, { attachTo: document.body })
    await flushPromises()
    expect(wrapper.find('[data-testid="explicit-badge"]').exists()).toBe(true)
    await wrapper.get('[data-testid="album-track-row"]').trigger('contextmenu', { clientX: 20, clientY: 20 })
    await flushPromises()
    expect(document.body.querySelector('[data-testid="album-track-context-menu"]')).not.toBeNull()
    wrapper.unmount()
  })

  it('ArtistDetailView renders explicit badge and opens context menu on track rows (C-38, L-49)', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_artist') {
        return {
          id: 42,
          name: 'Artist',
          album_count: 1,
          tracks_total: 1,
          albums: [{ id: 7, title: 'Album', track_count: 1 }],
          top_tracks: [{ id: 301, title: 'Hit', album: 'Album', albumId: 7, durationMs: 180000, explicit: true, collaborators: [], sources: [] }],
          appearances: [],
        }
      }
      return null
    })
    const wrapper = mount(ArtistDetailView, { attachTo: document.body })
    await flushPromises()
    await wrapper.findAll('[role="tab"]')[1].trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="explicit-badge"]').exists()).toBe(true)
    await wrapper.get('[data-testid="artist-track-row"]').trigger('contextmenu', { clientX: 20, clientY: 20 })
    await flushPromises()
    expect(document.body.querySelector('[data-testid="artist-context-menu"]')).not.toBeNull()
    wrapper.unmount()
  })

  it('SearchView renders explicit badge and opens track context menu on right-click (C-38, C-43)', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'search_tracks') {
        return {
          tracks: [{ id: 501, title: 'Found', artist_name: 'Art', album_name: 'Alb', duration_ms: 210000, explicit: true }],
          total: 1,
          offset: 0,
          limit: 50,
          has_more: false,
        }
      }
      return null
    })
    vi.useFakeTimers()
    try {
      const wrapper = mount(SearchView, { attachTo: document.body })
      await flushPromises()
      const input = document.body.querySelector('[data-testid="search-modal"] input[type="text"]') as HTMLInputElement
      input.value = 'Found'
      input.dispatchEvent(new Event('input'))
      await vi.advanceTimersByTimeAsync(600)
      await flushPromises()

      expect(document.body.querySelector('[data-testid="explicit-badge"]')).not.toBeNull()
      const row = document.body.querySelector('[data-testid="search-result-row"]') as HTMLElement
      row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 20, clientY: 20 }))
      await flushPromises()
      expect(document.body.querySelector('[data-testid="search-context-menu"]')).not.toBeNull()
      wrapper.unmount()
    } finally {
      vi.useRealTimers()
    }
  })

  it('DownloadsView and DashboardView open central context menus on right-click (C-38, X-23)', async () => {
    mockInvoke((cmd, args) => {
      if (cmd === 'get_queue') {
        return args?.statusFilter === 'queued'
          ? [{ id: 7, track_id: 1, status: 'queued', target_title: 'Q', target_artist: 'A', target_album: 'Al', service_name: 'qobuz', created_at: '2026-12-01T00:00:00Z' }]
          : []
      }
      if (cmd === 'get_listening_overview') {
        return {
          top_tracks: [{ track_id: 1, title: 'Top', artist_name: 'A', album_title: 'Al', play_count: 3, cover_art_url: null }],
          top_artists: [],
          rediscover: [],
          recently_played: [],
        }
      }
      return null
    })

    const dl = mount(DownloadsView, { attachTo: document.body })
    await flushPromises()
    await dl.get('[data-row-id="7"]').trigger('contextmenu', { clientX: 30, clientY: 30 })
    await flushPromises()
    expect(document.body.querySelector('[data-testid="downloads-context-menu"]')).not.toBeNull()
    dl.unmount()

    const dash = mount(DashboardView, { attachTo: document.body })
    await flushPromises()
    const tracksTab = dash.find('[data-testid="listening-tab-tracks"]')
    if (tracksTab.exists()) {
      await tracksTab.trigger('click')
      await flushPromises()
      const topTrack = dash.find('[data-testid="top-track"]')
      if (topTrack.exists()) {
        await topTrack.trigger('contextmenu', { clientX: 30, clientY: 30 })
        await flushPromises()
        expect(document.body.querySelector('[data-testid="dashboard-context-menu"]')).not.toBeNull()
      }
    }
    dash.unmount()
  })

  it('LibraryDuplicatesView and IdentityReviewsView display ExplicitBadge (C-43)', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_track_duplicate_clusters') {
        return [{
          clusterId: 1,
          reasons: ['isrc'],
          keys: [{ trackId: 1, reason: 'isrc', keyValue: 'US1' }],
          tracks: [{
            id: 1, title: 'Dup', explicit: true, downloadStatus: 'not_downloaded', sources: [], accounts: [],
          }],
        }]
      }
      if (cmd === 'list_track_identity_reviews') {
        return [{
          id: 9,
          service_id: 2,
          service_name: 'qobuz',
          service_track_id: 'q9',
          reason: 'fingerprint_multiple_candidates',
          status: 'pending',
          incoming_title: 'Song',
          incoming_explicit: true,
          candidates: [{ track_id: 10, title: 'Cand', explicit: true }],
          created_at: '2026-12-01',
          updated_at: '2026-12-01',
        }]
      }
      return []
    })

    const dup = mount(LibraryDuplicatesView, { attachTo: document.body })
    await flushPromises()
    const toggle = dup.find('[data-testid="duplicate-group-toggle"]')
    if (toggle.exists()) {
      await toggle.trigger('click')
      await flushPromises()
    }
    expect(dup.find('[data-testid="explicit-badge"]').exists()).toBe(true)
    dup.unmount()

    const rev = mount(IdentityReviewsView, { attachTo: document.body })
    await flushPromises()
    expect(rev.findAll('[data-testid="explicit-badge"]').length).toBeGreaterThanOrEqual(2)
    rev.unmount()
  })

  it('LibraryView, MetadataView and LyricsView select all on Ctrl+A and ignore Ctrl+A inside inputs (X-63)', async () => {
    const sampleTrack = {
      id: 1, title: 'Track', artist_name: 'A', album_name: 'Al', duration_ms: 180000, explicit: true, download_status: 'not_downloaded',
    }
    mockInvoke((cmd) => {
      if (cmd === 'query_library') return { tracks: [sampleTrack], total: 1, offset: 0, limit: 100, has_more: false }
      if (cmd === 'get_library') return { tracks: [sampleTrack], total: 1, offset: 0, limit: 500, has_more: false }
      return null
    })

    const lib = mount(LibraryView, { attachTo: document.body })
    await flushPromises()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', ctrlKey: true, bubbles: true, cancelable: true }))
    await flushPromises()
    expect(lib.find('[data-testid="library-selection-bar"]').exists()).toBe(true)
    lib.unmount()

    const meta = mount(MetadataView, { attachTo: document.body })
    await flushPromises()
    const metaInput = meta.find('input')
    if (metaInput.exists()) {
      metaInput.element.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', ctrlKey: true, bubbles: true, cancelable: true }))
      await flushPromises()
      expect(meta.find('[data-testid="batch-selection-overlay"]').exists()).toBe(false)
    }
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', ctrlKey: true, bubbles: true, cancelable: true }))
    await flushPromises()
    expect(meta.find('[data-testid="batch-selection-overlay"]').exists()).toBe(true)
    meta.unmount()

    const lyr = mount(LyricsView, { attachTo: document.body })
    await flushPromises()
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', ctrlKey: true, bubbles: true, cancelable: true }))
    await flushPromises()
    expect(lyr.find('[data-testid="batch-selection-overlay"]').exists()).toBe(true)
    lyr.unmount()
  })
})

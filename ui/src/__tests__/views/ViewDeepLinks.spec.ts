import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { defineComponent, h, KeepAlive } from 'vue'
import { createRouter, createMemoryHistory, RouterView } from 'vue-router'
import { KEEP_ALIVE_INCLUDE } from '@/keepAliveViews'
import AccountsView from '@/views/AccountsView.vue'
import PlaylistView from '@/views/PlaylistView.vue'
import SettingsView from '@/views/SettingsView.vue'
import MetadataView from '@/views/MetadataView.vue'
import DownloadsView from '@/views/DownloadsView.vue'
import type { LibraryTrack } from '@/api/types'
import { mockInvoke, resetMocks } from '../setup'

const DummyView = defineComponent({
  name: 'DummyView',
  render: () => h('div', { 'data-testid': 'dummy-view' }, 'dummy'),
})

function createKeepAliveHost() {
  return defineComponent({
    render: () =>
      h(RouterView, null, {
        default: ({ Component }: { Component: unknown }) =>
          Component
            ? h(KeepAlive, { include: KEEP_ALIVE_INCLUDE }, [h(Component as never)])
            : null,
      }),
  })
}

function makeTrack(overrides: Partial<LibraryTrack> = {}): LibraryTrack {
  return {
    id: 1,
    title: 'Track 1',
    artist_name: 'Artist 1',
    artist_id: null,
    album_name: 'Album 1',
    album_id: null,
    duration_ms: 180000,
    isrc: 'USRC10000001',
    services: 'Spotify',
    quality: '320kbps',
    download_status: 'downloaded',
    metadata_score: 95,
    lyrics_type: 'none',
    cover_art_url: 'https://example.com/cover.jpg',
    track_number: 1,
    disc_number: 1,
    genre: 'Rock',
    bpm: 120,
    musical_key: 'C Major',
    release_year: 2020,
    explicit: false,
    file_path: '/music/track.flac',
    musicbrainz_id: 'mbid-1',
    ...overrides,
  }
}

describe('Standardized view deep links (useRouteQuery)', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    document.body.innerHTML = ''
  })

  describe('AccountsView (?service=)', () => {
    function setupAccountsMocks() {
      mockInvoke((command) => {
        if (command === 'get_services') {
          return [
            { id: 1, name: 'spotify', display_name: 'Spotify' },
            { id: 2, name: 'tidal', display_name: 'Tidal' },
          ]
        }
        if (command === 'get_accounts') {
          return [
            { id: 10, service_id: 1, username: 'alice@example.com', is_active: true },
            { id: 20, service_id: 2, username: 'bob@example.com', is_active: true },
          ]
        }
        if (command === 'get_service_statuses') {
          return [
            {
              name: 'spotify',
              connected: true,
              credentials_invalid: false,
              library_count: 10,
              favorites_count: 2,
              playlists_count: 1,
            },
            {
              name: 'tidal',
              connected: true,
              credentials_invalid: false,
              library_count: 5,
              favorites_count: 1,
              playlists_count: 1,
            },
          ]
        }
        if (command === 'get_accounts_subscription_validity') return []
        if (command === 'get_account_pauses') return []
        if (command === 'get_library_roots') return []
        if (command === 'get_spotify_api_config') return { configured: false }
        if (command === 'get_library_enrichment_status') return null
        return null
      })
    }

    it('highlights the target service card, switches to services section, scrolls into view, and clears ?service=', async () => {
      setupAccountsMocks()
      const scrollSpy = vi.fn()
      Element.prototype.scrollIntoView = scrollSpy

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [
          { path: '/accounts', component: AccountsView },
          { path: '/other', component: DummyView },
        ],
      })
      await router.push('/accounts?service=spotify')
      await router.isReady()

      const wrapper = mount(createKeepAliveHost(), {
        attachTo: document.body,
        global: { plugins: [router] },
      })
      await flushPromises()

      const spotifyCard = wrapper.find('[data-testid="service-card-spotify"]')
      expect(spotifyCard.exists()).toBe(true)
      expect(spotifyCard.attributes('aria-current')).toBe('true')
      expect(scrollSpy).toHaveBeenCalled()
      expect(router.currentRoute.value.query.service).toBeUndefined()

      // Switch to another section (Activity), then navigate to another service
      // on the same view.
      const activityTab = wrapper.find('#accounts-tab-activity')
      expect(activityTab.exists()).toBe(true)
      await activityTab.trigger('click')
      await flushPromises()
      expect(activityTab.attributes('aria-selected')).toBe('true')

      scrollSpy.mockClear()
      await router.push('/accounts?service=tidal')
      await flushPromises()

      expect(wrapper.find('#accounts-tab-services').attributes('aria-selected')).toBe('true')
      expect(wrapper.find('[data-testid="service-card-tidal"]').attributes('aria-current')).toBe('true')
      expect(scrollSpy).toHaveBeenCalled()
      expect(router.currentRoute.value.query.service).toBeUndefined()

      // Unknown service is ignored and preserves the current valid selection.
      await router.push('/accounts?service=nonexistent')
      await flushPromises()
      expect(wrapper.find('[data-testid="service-card-tidal"]').attributes('aria-current')).toBe('true')

      wrapper.unmount()
    })

    it('activates the requested section from ?section= and clears the query parameter', async () => {
      setupAccountsMocks()

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [
          { path: '/accounts', component: AccountsView },
          { path: '/other', component: DummyView },
        ],
      })
      await router.push('/accounts?section=local')
      await router.isReady()

      const wrapper = mount(createKeepAliveHost(), {
        attachTo: document.body,
        global: { plugins: [router] },
      })
      await flushPromises()

      expect(wrapper.find('#accounts-tab-local').attributes('aria-selected')).toBe('true')
      expect(router.currentRoute.value.query.section).toBeUndefined()

      for (const section of ['import', 'activity', 'services'] as const) {
        await router.push(`/accounts?section=${section}`)
        await flushPromises()
        expect(wrapper.find(`#accounts-tab-${section}`).attributes('aria-selected')).toBe('true')
        expect(router.currentRoute.value.query.section).toBeUndefined()
      }

      wrapper.unmount()
    })

    it('ignores unknown ?section= values and falls back cleanly to services', async () => {
      setupAccountsMocks()

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [
          { path: '/accounts', component: AccountsView },
        ],
      })
      await router.push('/accounts?section=unknown-tab')
      await router.isReady()

      const wrapper = mount(createKeepAliveHost(), {
        attachTo: document.body,
        global: { plugins: [router] },
      })
      await flushPromises()

      expect(wrapper.find('#accounts-tab-services').attributes('aria-selected')).toBe('true')

      wrapper.unmount()
    })
  })

  describe('PlaylistView (?create=1)', () => {
    it('opens the create playlist modal on mount and on same-view navigation, then clears ?create=', async () => {
      mockInvoke((command) => {
        if (command === 'get_playlists') return []
        if (command === 'list_playlist_conflict_reviews') return []
        return null
      })

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [{ path: '/playlists', component: PlaylistView }],
      })
      await router.push('/playlists?create=1')
      await router.isReady()

      const wrapper = mount(createKeepAliveHost(), {
        attachTo: document.body,
        global: { plugins: [router] },
      })
      await flushPromises()

      expect(document.body.querySelector('[data-testid="create-playlist-submit"]')).not.toBeNull()
      expect(router.currentRoute.value.query.create).toBeUndefined()

      // Close modal via Cancel button.
      const cancelBtn = Array.from(document.body.querySelectorAll<HTMLButtonElement>('[role="dialog"] button'))
        .find((b) => b.textContent?.trim() === 'Cancel')
      expect(cancelBtn).toBeDefined()
      cancelBtn!.click()
      await flushPromises()
      expect(document.body.querySelector('[data-testid="create-playlist-submit"]')).toBeNull()

      // Invalid value does not open modal.
      await router.push('/playlists?create=0')
      await flushPromises()
      expect(document.body.querySelector('[data-testid="create-playlist-submit"]')).toBeNull()

      // Same-view navigation to ?create=1 reopens modal and clears `create`.
      await router.push('/playlists?create=1')
      await flushPromises()
      expect(document.body.querySelector('[data-testid="create-playlist-submit"]')).not.toBeNull()
      expect(router.currentRoute.value.query.create).toBeUndefined()

      wrapper.unmount()
    })
  })

  describe('SettingsView (?tab= / ?category= with KeepAlive)', () => {
    function setupSettingsMocks() {
      mockInvoke((command) => {
        if (command === 'get_services') return []
        if (command === 'get_accounts') return []
        if (command === 'get_service_preferences') return []
        if (command === 'get_service_sync_settings') return []
        if (command === 'get_sync_settings') return null
        if (command === 'get_quality_preferences') return []
        if (command === 'get_folder_settings') return null
        if (command === 'get_audio_processing_settings') return null
        if (command === 'get_lyrics_providers') return []
        if (command === 'get_lyrics_config') return null
        if (command === 'get_advanced_settings') return null
        if (command === 'get_composition_mode') return 'compatible'
        if (command === 'health_check') {
          return {
            database_ok: true,
            python_ok: true,
            ffmpeg_available: true,
            chromaprint_available: false,
            services_configured: [],
            errors: [],
          }
        }
        return null
      })
    }

    it('aligns activeGroup on same-view navigation and KeepAlive reactivation while ignoring inactive routes and unknown tabs', async () => {
      setupSettingsMocks()

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [
          { path: '/settings', component: SettingsView },
          { path: '/other', component: DummyView },
        ],
      })
      await router.push('/settings')
      await router.isReady()

      const wrapper = mount(createKeepAliveHost(), {
        global: { plugins: [router] },
      })
      await flushPromises()

      // Filter sidebar to Core & UI (`core`), which hides Audio Quality (`media`).
      await wrapper.find('[data-testid="settings-group-core"]').trigger('click')
      await flushPromises()
      expect(wrapper.find('[data-testid="settings-group-core"]').attributes('aria-selected')).toBe('true')
      expect(wrapper.findAll('nav[aria-label="Settings categories"] button').some(b => b.text().includes('Audio Quality'))).toBe(false)

      // Same-view deep link to ?tab=quality activates Audio Quality and aligns activeGroup to media.
      await router.push('/settings?tab=quality')
      await flushPromises()
      expect(wrapper.find('[data-testid="settings-group-media"]').attributes('aria-selected')).toBe('true')
      const activeQualityBtn = wrapper.find('nav[aria-label="Settings categories"] button[aria-current="page"]')
      expect(activeQualityBtn.exists()).toBe(true)
      expect(activeQualityBtn.text().endsWith('Audio Quality')).toBe(true)

      // Switch back to `core`, navigate away (deactivating cached SettingsView),
      // trigger unrelated query on /other, then reactivate with ?category=sync.
      await wrapper.find('[data-testid="settings-group-core"]').trigger('click')
      await flushPromises()
      await router.push('/other?tab=quality')
      await flushPromises()

      await router.push('/settings?category=sync')
      await flushPromises()
      expect(wrapper.find('[data-testid="settings-group-sync"]').attributes('aria-selected')).toBe('true')
      expect(wrapper.find('nav[aria-label="Settings categories"] button[aria-current="page"]').text().endsWith('Sync & Scheduling')).toBe(true)

      // Unknown tab is ignored and preserves current state.
      await router.push('/settings?tab=unknown-tab')
      await flushPromises()
      expect(wrapper.find('[data-testid="settings-group-sync"]').attributes('aria-selected')).toBe('true')
      expect(wrapper.find('nav[aria-label="Settings categories"] button[aria-current="page"]').text().endsWith('Sync & Scheduling')).toBe(true)

      wrapper.unmount()
    })
  })

  describe('MetadataView (?trackId=)', () => {
    const STATS = {
      total_tracks: 3,
      with_isrc: 3,
      with_musicbrainz_id: 3,
      with_album: 3,
      with_year: 3,
      with_genre: 3,
      with_art: 3,
      average_completeness: 95,
    }
    const PREFS = {
      enable_musicbrainz: true,
      enable_lastfm: false,
      enable_acoustid: false,
      weight_album: 1,
      weight_isrc: 1,
      weight_mb_id: 1,
      weight_cover: 1,
      weight_year: 1,
      weight_genre: 1,
    }

    it('paginates on same-view ?trackId= updates, resets filterType if hidden, and cancels stale lookups', async () => {
      const page1Track = makeTrack({ id: 1, title: 'First Track', download_status: 'downloaded' })
      const page2Track = makeTrack({ id: 2, title: 'Second Track', download_status: 'not_downloaded' })
      const page3Track = makeTrack({ id: 3, title: 'Third Track', download_status: 'downloaded' })

      const deferredPage2: { resolve: (() => void) | null } = { resolve: null }
      let deferPage2 = false

      mockInvoke((command, args) => {
        if (command === 'get_library') {
          const offset = Number((args as { offset?: number } | undefined)?.offset ?? 0)
          if (offset === 0) {
            return { tracks: [page1Track], total: 3, offset: 0, limit: 1, has_more: true }
          }
          if (offset === 1) {
            const payload = { tracks: [page2Track], total: 3, offset: 1, limit: 1, has_more: true }
            if (deferPage2) {
              return new Promise((resolve) => {
                deferredPage2.resolve = () => resolve(payload)
              })
            }
            return payload
          }
          return { tracks: [page3Track], total: 3, offset: 2, limit: 1, has_more: false }
        }
        if (command === 'get_metadata_stats') return STATS
        if (command === 'get_metadata_preferences') return PREFS
        if (command === 'list_metadata_reviews') return []
        return null
      })

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [{ path: '/metadata', component: MetadataView }],
      })
      await router.push('/metadata')
      await router.isReady()

      const wrapper = mount(createKeepAliveHost(), {
        global: { plugins: [router] },
      })
      await flushPromises()

      // Switch to client-side 'Downloaded' filter so page2Track (not_downloaded) is hidden.
      const downloadedTab = wrapper.findAll('[role="tab"]').find((tab) => tab.text().includes('Downloaded'))
      expect(downloadedTab).toBeDefined()
      await downloadedTab!.trigger('click')
      await flushPromises()
      expect(downloadedTab!.attributes('aria-selected')).toBe('true')

      // First navigate to ?trackId=3 with deferred page 2 to test stale lookup cancellation.
      deferPage2 = true
      await router.push('/metadata?trackId=3')
      await flushPromises()

      // Before page 2 resolves, a newer ?trackId=1 arrives and is already loaded.
      await router.push('/metadata?trackId=1')
      await flushPromises()

      // Resolve deferred page 2; stale lookup for track 3 must be cancelled and not hijack selection.
      deferPage2 = false
      deferredPage2.resolve?.()
      await flushPromises()

      const selectedAfterCancel = wrapper.find('.track-row.bg-accent-soft')
      expect(selectedAfterCancel.exists()).toBe(true)
      expect(selectedAfterCancel.text().includes('First Track')).toBe(true)

      // Now navigate to ?trackId=2 (hidden by 'Downloaded' filter):
      // filterType must reset to 'all' and track 2 must become selected.
      await router.push('/metadata?trackId=2')
      await flushPromises()

      const allTab = wrapper.findAll('[role="tab"]').find((tab) => tab.text().includes('All'))
      expect(allTab?.attributes('aria-selected')).toBe('true')
      const selectedTrack2 = wrapper.find('.track-row.bg-accent-soft')
      expect(selectedTrack2.exists()).toBe(true)
      expect(selectedTrack2.text().includes('Second Track')).toBe(true)

      // Invalid trackId is ignored and keeps track 2 selected.
      await router.push('/metadata?trackId=invalid')
      await flushPromises()
      const stillSelectedTrack2 = wrapper.find('.track-row.bg-accent-soft')
      expect(stillSelectedTrack2.text().includes('Second Track')).toBe(true)

      wrapper.unmount()
    })
  })

  describe('DownloadsView (?filter=failed with KeepAlive)', () => {
    const queueItems = [
      {
        id: 1,
        track_id: 101,
        target_title: 'Active Track',
        target_artist: 'Artist A',
        target_album: 'Album A',
        service_name: 'qobuz',
        quality_preference: 'lossless',
        status: 'downloading',
        priority: 50,
        progress_percent: 40,
        error_message: null,
        created_at: '2026-08-17T06:00:00Z',
        started_at: '2026-08-17T06:01:00Z',
        completed_at: null,
      },
      {
        id: 2,
        track_id: 102,
        target_title: 'Failed Track',
        target_artist: 'Artist B',
        target_album: 'Album B',
        service_name: 'spotify',
        quality_preference: 'lossless',
        status: 'failed',
        priority: 50,
        progress_percent: 0,
        error_message: 'Auth expired',
        created_at: '2026-08-17T05:00:00Z',
        started_at: '2026-08-17T05:01:00Z',
        completed_at: null,
      },
    ]

    function setupDownloadsMocks() {
      mockInvoke((command) => {
        if (command === 'get_queue') return queueItems
        if (command === 'get_queue_stats') {
          return { total: 2, queued: 0, downloading: 1, completed: 0, failed: 1, paused: 0 }
        }
        if (command === 'get_worker_status') {
          return { running: true, paused: false, active_downloads: 1, max_concurrent: 3, is_running: true, is_paused: false }
        }
        if (command === 'get_download_jobs') return []
        if (command === 'get_accounts') return []
        if (command === 'get_services') return []
        return null
      })
    }

    it('switches viewFilter to failed on same-view navigation and KeepAlive reactivation while ignoring inactive updates', async () => {
      setupDownloadsMocks()

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [
          { path: '/downloads', component: DownloadsView },
          { path: '/other', component: DummyView },
        ],
      })
      await router.push('/downloads')
      await router.isReady()

      const wrapper = mount(createKeepAliveHost(), {
        global: { plugins: [router] },
      })
      await flushPromises()

      const findFilterTab = (label: string) =>
        wrapper.findAll('[role="tab"]').find((tab) => tab.text().includes(label))

      expect(findFilterTab('Failed')?.attributes('aria-selected')).toBe('false')

      // Same-view navigation to ?filter=failed switches filter immediately.
      await router.push('/downloads?filter=failed')
      await flushPromises()
      expect(findFilterTab('Failed')?.attributes('aria-selected')).toBe('true')

      // Switch back to All, navigate away to /other?filter=failed (inactive view must ignore).
      await findFilterTab('All')?.trigger('click')
      await flushPromises()
      expect(findFilterTab('All')?.attributes('aria-selected')).toBe('true')

      await router.push('/other?filter=failed')
      await flushPromises()

      // Return to /downloads without filter -> cached view keeps 'All' because /other?filter=failed was suppressed.
      await router.push('/downloads')
      await flushPromises()
      expect(findFilterTab('All')?.attributes('aria-selected')).toBe('true')

      // Navigate away and return with /downloads?filter=failed -> KeepAlive reactivation applies filter.
      await router.push('/other')
      await flushPromises()
      await router.push('/downloads?filter=failed')
      await flushPromises()
      expect(findFilterTab('Failed')?.attributes('aria-selected')).toBe('true')

      // Invalid filter value preserves current valid state.
      await router.push('/downloads?filter=bogus')
      await flushPromises()
      expect(findFilterTab('Failed')?.attributes('aria-selected')).toBe('true')

      wrapper.unmount()
    })
  })
})

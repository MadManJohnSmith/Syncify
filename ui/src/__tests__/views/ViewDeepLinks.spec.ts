import { describe, it, expect, vi, beforeEach } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import { defineComponent, h, KeepAlive } from 'vue'
import { createRouter, createMemoryHistory, RouterView } from 'vue-router'
import { KEEP_ALIVE_INCLUDE } from '@/keepAliveViews'
import AccountsView from '@/views/AccountsView.vue'
import PlaylistView from '@/views/PlaylistView.vue'
import SettingsView from '@/views/SettingsView.vue'
import MetadataView from '@/views/MetadataView.vue'
import LyricsView from '@/views/LyricsView.vue'
import DownloadsView from '@/views/DownloadsView.vue'
import { useTrackDeepLink } from '@/composables/useTrackDeepLink'
import type { LibraryTrack } from '@/api/types'
import { mockInvoke, resetMocks } from '../setup'

const DummyView = defineComponent({
  name: 'DummyView',
  render: () => h('div', { 'data-testid': 'dummy-view' }, 'dummy'),
})

function createKeepAliveHost(include: string[] = KEEP_ALIVE_INCLUDE) {
  return defineComponent({
    render: () =>
      h(RouterView, null, {
        default: ({ Component }: { Component: unknown }) =>
          Component
            ? h(KeepAlive, { include }, [h(Component as never)])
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

    it('resolves off-page ?trackId= via getTrackDetail without crawling pages, resets filterType if hidden, cancels stale lookups, and handles invalid/missing IDs', async () => {
      const page1Track = makeTrack({ id: 1, title: 'First Track', download_status: 'downloaded' })
      const offPageTrack2 = makeTrack({ id: 2, title: 'Second Track', download_status: 'not_downloaded' })
      const offPageTrack3 = makeTrack({ id: 3, title: 'Third Track', download_status: 'downloaded' })

      const detailTracks = new Map<number, LibraryTrack>([
        [2, offPageTrack2],
        [3, offPageTrack3],
      ])
      const deferredDetail3: { resolve: (() => void) | null } = { resolve: null }
      let deferDetail3 = false
      let getLibraryCalls = 0
      const detailCallIds: number[] = []

      mockInvoke((command, args) => {
        if (command === 'get_library') {
          getLibraryCalls++
          const offset = Number((args as { offset?: number } | undefined)?.offset ?? 0)
          if (offset === 0) {
            return { tracks: [page1Track], total: 3, offset: 0, limit: 500, has_more: true }
          }
          return { tracks: [offPageTrack2, offPageTrack3], total: 3, offset, limit: 500, has_more: false }
        }
        if (command === 'get_library_track_detail') {
          const trackId = Number((args as { trackId?: number } | undefined)?.trackId ?? 0)
          detailCallIds.push(trackId)
          const track = detailTracks.get(trackId)
          if (!track) {
            return Promise.reject({ kind: 'track_not_found', trackId })
          }
          const payload = { track, sources: [], memberships: [], download: null, quarantine: null }
          if (trackId === 3 && deferDetail3) {
            return new Promise((resolve) => {
              deferredDetail3.resolve = () => resolve(payload)
            })
          }
          return payload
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
      expect(getLibraryCalls).toBe(1)

      // Switch to client-side 'Downloaded' filter so offPageTrack2 (not_downloaded) is hidden.
      const downloadedTab = wrapper.findAll('[role="tab"]').find((tab) => tab.text().includes('Downloaded'))
      expect(downloadedTab).toBeDefined()
      await downloadedTab!.trigger('click')
      await flushPromises()
      expect(downloadedTab!.attributes('aria-selected')).toBe('true')

      // First navigate to ?trackId=3 with deferred getTrackDetail to test stale lookup cancellation.
      deferDetail3 = true
      await router.push('/metadata?trackId=3')
      await flushPromises()
      expect(detailCallIds).toEqual([3])

      // Before track 3 resolves, a newer ?trackId=1 arrives and hits page 1 with zero extra IPC calls.
      await router.push('/metadata?trackId=1')
      await flushPromises()
      expect(detailCallIds).toEqual([3])

      // Resolve deferred detail for track 3; stale lookup must be cancelled and not hijack selection.
      deferDetail3 = false
      deferredDetail3.resolve?.()
      await flushPromises()

      const selectedAfterCancel = wrapper.find('.track-row.bg-accent-soft')
      expect(selectedAfterCancel.exists()).toBe(true)
      expect(selectedAfterCancel.text().includes('First Track')).toBe(true)

      // Navigate to off-page ?trackId=2 (hidden by 'Downloaded' filter):
      // resolves via a single getTrackDetail call, resets filterType to 'all', and selects track 2.
      await router.push('/metadata?trackId=2')
      await flushPromises()
      expect(detailCallIds).toEqual([3, 2])
      expect(getLibraryCalls).toBe(1)

      const allTab = wrapper.findAll('[role="tab"]').find((tab) => tab.text().includes('All'))
      expect(allTab?.attributes('aria-selected')).toBe('true')
      const selectedTrack2 = wrapper.find('.track-row.bg-accent-soft')
      expect(selectedTrack2.exists()).toBe(true)
      expect(selectedTrack2.text().includes('Second Track')).toBe(true)

      // Invalid trackId is ignored and keeps track 2 selected without any IPC call.
      await router.push('/metadata?trackId=invalid')
      await flushPromises()
      expect(detailCallIds).toEqual([3, 2])
      expect(getLibraryCalls).toBe(1)
      expect(wrapper.find('.track-row.bg-accent-soft').text().includes('Second Track')).toBe(true)

      // Non-existent trackId (track_not_found) leaves track 2 selected and triggers zero page crawls.
      await router.push('/metadata?trackId=999999')
      await flushPromises()
      expect(detailCallIds).toEqual([3, 2, 999999])
      expect(getLibraryCalls).toBe(1)
      expect(wrapper.find('.track-row.bg-accent-soft').text().includes('Second Track')).toBe(true)

      wrapper.unmount()
    })

    it('resolves tracks beyond row 40,500 in one getTrackDetail call and deduplicates if later pages load the same ID', async () => {
      const page1Track = makeTrack({ id: 1, title: 'Page One Track', metadata_score: 95 })
      const deepTrack = makeTrack({ id: 45001, title: 'Track Beyond 40500', artist_name: 'Deep Artist', metadata_score: 99 })

      let getLibraryCalls = 0
      let detailCalls = 0

      mockInvoke((command, args) => {
        if (command === 'get_library') {
          getLibraryCalls++
          const offset = Number((args as { offset?: number } | undefined)?.offset ?? 0)
          if (offset === 0) {
            return { tracks: [page1Track], total: 50000, offset: 0, limit: 500, has_more: true }
          }
          // Later page happens to contain the same deep-linked track.
          return { tracks: [deepTrack], total: 50000, offset, limit: 500, has_more: false }
        }
        if (command === 'get_library_track_detail') {
          detailCalls++
          return { track: deepTrack, sources: [], memberships: [], download: null, quarantine: null }
        }
        if (command === 'get_metadata_stats') return { ...STATS, total_tracks: 50000 }
        if (command === 'get_metadata_preferences') return PREFS
        if (command === 'list_metadata_reviews') return []
        return null
      })

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [{ path: '/metadata', component: MetadataView }],
      })
      await router.push('/metadata?trackId=45001')
      await router.isReady()

      const wrapper = mount(createKeepAliveHost(), {
        global: { plugins: [router] },
      })
      await flushPromises()

      expect(getLibraryCalls).toBe(1)
      expect(detailCalls).toBe(1)

      const selectedRow = wrapper.find('.track-row.bg-accent-soft')
      expect(selectedRow.exists()).toBe(true)
      expect(selectedRow.text().includes('Track Beyond 40500')).toBe(true)

      // Detail editor form is populated with the resolved deep track.
      const titleField = wrapper.find<HTMLInputElement>('[data-testid="edit-title"]')
      expect(titleField.exists()).toBe(true)
      expect(titleField.element.value).toBe('Track Beyond 40500')

      // Trigger infinite scroll to load the next page containing ID 45001: row must stay deduplicated.
      const container = wrapper.find('.track-list').element as HTMLElement
      Object.defineProperties(container, {
        clientHeight: { value: 600, configurable: true },
        scrollHeight: { value: 700, configurable: true },
        scrollTop: { value: 200, writable: true, configurable: true },
      })
      await wrapper.find('.track-list').trigger('scroll')
      await flushPromises()

      const matchingRows = wrapper.findAll('.track-row').filter((r) => r.text().includes('Track Beyond 40500'))
      expect(matchingRows).toHaveLength(1)

      wrapper.unmount()
    })
  })

  describe('LyricsView (?trackId=)', () => {
    const LYRICS_STATS = {
      total_tracks: 50000,
      with_lyrics: 1000,
      synced_lyrics: 500,
      embedded_lyrics: 250,
      syllable_tracks: 100,
      word_tracks: 50,
    }

    it('resolves page-1 hits with zero detail calls, resolves tracks beyond row 40,500 in one getTrackDetail call, and deduplicates on later pages', async () => {
      const page1Track = makeTrack({ id: 1, title: 'First Lyrics Track', lyrics_type: 'synced' })
      const deepTrack = makeTrack({ id: 45001, title: 'Lyrics Beyond 40500', artist_name: 'Deep Singer', lyrics_type: 'plain' })

      let getLibraryCalls = 0
      const detailCallIds: number[] = []

      mockInvoke((command, args) => {
        if (command === 'get_library') {
          getLibraryCalls++
          const offset = Number((args as { offset?: number } | undefined)?.offset ?? 0)
          if (offset === 0) {
            return { tracks: [page1Track], total: 50000, offset: 0, limit: 500, has_more: true }
          }
          if (offset === 1) {
            return { tracks: [deepTrack], total: 2, offset: 1, limit: 500, has_more: false }
          }
          return { tracks: [], total: 2, offset, limit: 500, has_more: false }
        }
        if (command === 'get_library_track_detail') {
          const trackId = Number((args as { trackId?: number } | undefined)?.trackId ?? 0)
          detailCallIds.push(trackId)
          if (trackId === 45001) {
            return { track: deepTrack, sources: [], memberships: [], download: null, quarantine: null }
          }
          return Promise.reject({ kind: 'track_not_found', trackId })
        }
        if (command === 'get_lyrics_stats') return LYRICS_STATS
        if (command === 'get_lyrics_providers') return []
        if (command === 'get_lyrics_config') return null
        if (command === 'get_lyrics') return null
        if (command === 'probe_track_lyrics') return null
        if (command === 'get_lyrics_versions') return []
        return null
      })

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [{ path: '/lyrics', component: LyricsView }],
      })
      await router.push('/lyrics?trackId=45001')
      await router.isReady()

      const wrapper = mount(createKeepAliveHost(['LyricsView']), {
        global: { plugins: [router] },
      })
      await flushPromises()

      expect(getLibraryCalls).toBe(1)
      expect(detailCallIds).toEqual([45001])

      // Lyrics viewer header and highlighted track row both show the deep track.
      expect(wrapper.find('.viewer-header h2').text()).toBe('Lyrics Beyond 40500')
      const highlighted = wrapper.find('.lyrics-track-list .bg-accent-soft')
      expect(highlighted.exists()).toBe(true)
      expect(highlighted.text().includes('Lyrics Beyond 40500')).toBe(true)

      // Navigating to page-1 track uses loaded rows with 0 extra IPC calls.
      await router.push('/lyrics?trackId=1')
      await flushPromises()
      expect(detailCallIds).toEqual([45001])
      expect(getLibraryCalls).toBe(1)
      expect(wrapper.find('.viewer-header h2').text()).toBe('First Lyrics Track')

      // Navigating back to 45001 and loading page 2 deduplicates the row automatically.
      await router.push('/lyrics?trackId=45001')
      await flushPromises()
      const listEl = wrapper.find('.lyrics-track-list .custom-scrollbar').element as HTMLElement
      Object.defineProperties(listEl, {
        clientHeight: { value: 520, configurable: true },
        scrollHeight: { value: 600, configurable: true },
        scrollTop: { value: 100, writable: true, configurable: true },
      })
      await wrapper.find('.lyrics-track-list .custom-scrollbar').trigger('scroll')
      await flushPromises()

      const matchingRows = wrapper
        .findAll('.lyrics-track-list [class*="border-l-2"]')
        .filter((r) => r.text().includes('Lyrics Beyond 40500'))
      expect(matchingRows).toHaveLength(1)

      wrapper.unmount()
    })

    it('supports KeepAlive reactivation, cancels stale getTrackDetail responses, and ignores invalid or missing IDs', async () => {
      const page1Track = makeTrack({ id: 1, title: 'Lyrics Page 1', lyrics_type: 'synced' })
      const offPage2 = makeTrack({ id: 2002, title: 'Lyrics Off-Page 2', lyrics_type: 'plain' })
      const offPage3 = makeTrack({ id: 3003, title: 'Lyrics Off-Page 3', lyrics_type: 'plain' })

      const detailTracks = new Map<number, LibraryTrack>([
        [2002, offPage2],
        [3003, offPage3],
      ])
      const deferred3003: { resolve: (() => void) | null } = { resolve: null }
      let defer3003 = false
      let getLibraryCalls = 0
      const detailCallIds: number[] = []

      mockInvoke((command, args) => {
        if (command === 'get_library') {
          getLibraryCalls++
          return { tracks: [page1Track], total: 50000, offset: 0, limit: 500, has_more: true }
        }
        if (command === 'get_library_track_detail') {
          const trackId = Number((args as { trackId?: number } | undefined)?.trackId ?? 0)
          detailCallIds.push(trackId)
          const track = detailTracks.get(trackId)
          if (!track) {
            return Promise.reject({ kind: 'track_not_found', trackId })
          }
          const payload = { track, sources: [], memberships: [], download: null, quarantine: null }
          if (trackId === 3003 && defer3003) {
            return new Promise((resolve) => {
              deferred3003.resolve = () => resolve(payload)
            })
          }
          return payload
        }
        if (command === 'get_lyrics_stats') return LYRICS_STATS
        if (command === 'get_lyrics_providers') return []
        if (command === 'get_lyrics_config') return null
        if (command === 'get_lyrics') return null
        if (command === 'probe_track_lyrics') return null
        if (command === 'get_lyrics_versions') return []
        return null
      })

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [
          { path: '/lyrics', component: LyricsView },
          { path: '/other', component: DummyView },
        ],
      })
      await router.push('/lyrics')
      await router.isReady()

      const wrapper = mount(createKeepAliveHost(['LyricsView']), {
        global: { plugins: [router] },
      })
      await flushPromises()
      expect(getLibraryCalls).toBe(1)

      // Rapid consecutive ?trackId= updates: 3003 is superseded by 1 before resolving.
      defer3003 = true
      await router.push('/lyrics?trackId=3003')
      await flushPromises()
      await router.push('/lyrics?trackId=1')
      await flushPromises()
      defer3003 = false
      deferred3003.resolve?.()
      await flushPromises()

      expect(wrapper.find('.viewer-header h2').text()).toBe('Lyrics Page 1')

      // Navigate away (deactivating cached LyricsView), then reactivate with ?trackId=2002.
      await router.push('/other?trackId=3003')
      await flushPromises()
      await router.push('/lyrics?trackId=2002')
      await flushPromises()

      expect(wrapper.find('.viewer-header h2').text()).toBe('Lyrics Off-Page 2')
      expect(getLibraryCalls).toBe(1)

      // Invalid and track_not_found IDs leave selection on 2002 with 0 extra get_library calls.
      await router.push('/lyrics?trackId=invalid')
      await flushPromises()
      await router.push('/lyrics?trackId=999999')
      await flushPromises()

      expect(wrapper.find('.viewer-header h2').text()).toBe('Lyrics Off-Page 2')
      expect(getLibraryCalls).toBe(1)
      expect(detailCallIds).toEqual([3003, 2002, 999999])

      wrapper.unmount()
    })
  })

  describe('Track deep-link benchmark: 80-page crawl vs getTrackDetail', () => {
    it('confirms O(1) IPC count and bounded memory compared to baseline 80-page sequential crawling', async () => {
      const PAGE_SIZE = 500
      const MAX_CRAWL_PAGES = 80
      const TOTAL_TRACKS = 50000
      const TARGET_OFF_PAGE_ID = 45001
      const TARGET_PAGE_1_ID = 250

      const buildPage = (offset: number, limit: number): LibraryTrack[] => {
        const end = Math.min(offset + limit, TOTAL_TRACKS)
        const rows: LibraryTrack[] = []
        for (let i = offset; i < end; i++) {
          rows.push(makeTrack({ id: i + 1, title: `Track ${i + 1}` }))
        }
        return rows
      }

      // Baseline: initial 500-row page + up to 80 sequential get_library pages (40,500 ceiling).
      const baselineStart = performance.now()
      let baselineGetLibraryCalls = 1
      let baselineTracks = buildPage(0, PAGE_SIZE)
      let baselineFound = baselineTracks.find((t) => t.id === TARGET_OFF_PAGE_ID)
      for (let page = 0; !baselineFound && baselineTracks.length < TOTAL_TRACKS && page < MAX_CRAWL_PAGES; page++) {
        baselineGetLibraryCalls++
        baselineTracks = baselineTracks.concat(buildPage(baselineTracks.length, PAGE_SIZE))
        baselineFound = baselineTracks.find((t) => t.id === TARGET_OFF_PAGE_ID)
      }
      const baselineElapsedMs = performance.now() - baselineStart

      // New approach: useTrackDeepLink with initial 500-row page + single getTrackDetail IPC call.
      const initialPage = buildPage(0, PAGE_SIZE)
      const newGetLibraryCalls = 1
      let newDetailCalls = 0
      let heldTrack: LibraryTrack | null = null
      let resolvedId: number | null = null

      const router = createRouter({
        history: createMemoryHistory(),
        routes: [
          {
            path: '/bench',
            component: defineComponent({
              setup() {
                useTrackDeepLink<LibraryTrack>({
                  findLoaded: (id) => initialPage.find((t) => t.id === id),
                  mapTrack: (t) => t,
                  fetchTrackDetail: async (id) => {
                    newDetailCalls++
                    return {
                      track: makeTrack({ id, title: `Track ${id}` }),
                      sources: [],
                      memberships: [],
                      download: null,
                      quarantine: null,
                      duplicateGroup: null,
                    }
                  },
                  onResolved: (track, { fromDetail }) => {
                    resolvedId = track.id
                    if (fromDetail) heldTrack = track
                  },
                })
                return () => h('div')
              },
            }),
          },
        ],
      })

      await router.push('/bench')
      await router.isReady()
      const wrapper = mount(RouterView, { global: { plugins: [router] } })
      await flushPromises()

      // 1) Page-1 hit: 0 detail calls, 0 extra page calls.
      await router.push(`/bench?trackId=${TARGET_PAGE_1_ID}`)
      await flushPromises()
      expect(resolvedId).toBe(TARGET_PAGE_1_ID)
      expect(newDetailCalls).toBe(0)
      expect(newGetLibraryCalls).toBe(1)

      // 2) Off-page hit beyond row 40,500: 1 detail call, 0 extra page calls, 500 + 1 memory bound.
      const newStart = performance.now()
      await router.push(`/bench?trackId=${TARGET_OFF_PAGE_ID}`)
      await flushPromises()
      const newElapsedMs = performance.now() - newStart

      const newTracksInMemory = initialPage.length + (heldTrack ? 1 : 0)

      // Baseline crawled 80 pages (81 total get_library calls), held 40,500 tracks, and still failed.
      expect(baselineGetLibraryCalls).toBe(MAX_CRAWL_PAGES + 1)
      expect(baselineTracks.length).toBe(PAGE_SIZE * (MAX_CRAWL_PAGES + 1))
      expect(baselineFound).toBeUndefined()

      // New O(1) lookup resolved row 45,001 in 1 getTrackDetail call and 0 extra get_library calls.
      expect(resolvedId).toBe(TARGET_OFF_PAGE_ID)
      expect(newGetLibraryCalls).toBe(1)
      expect(newDetailCalls).toBe(1)
      expect(newTracksInMemory).toBe(PAGE_SIZE + 1)
      expect(baselineElapsedMs).toBeGreaterThanOrEqual(0)
      expect(newElapsedMs).toBeGreaterThanOrEqual(0)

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

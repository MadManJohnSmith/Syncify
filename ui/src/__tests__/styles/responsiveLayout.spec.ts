/**
 * WP-23 responsive layout and CSS container-query contracts.
 *
 * Covers the structural CSS contracts (jsdom does not compute @container layout
 * geometry) and mounted DOM behaviors for compact density, narrow master/detail
 * navigation, StatusBar hit targets, and FullscreenPlayer header controls.
 */
import { readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { nextTick } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import { resetDensityForTests, useDensity } from '@/composables/useDensity'
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'
import { usePlayer } from '@/composables/usePlayer'
import { useDialog } from '@/composables/useToast'
import LibraryView from '@/views/LibraryView.vue'
import LibraryAlbumsView from '@/views/LibraryAlbumsView.vue'
import PlaylistView from '@/views/PlaylistView.vue'
import LyricsView from '@/views/LyricsView.vue'
import MetadataView from '@/views/MetadataView.vue'
import StatusBar from '@/components/StatusBar.vue'
import FullscreenPlayer from '@/components/player/FullscreenPlayer.vue'
import { defaultInvokeHandler, mockInvoke, resetMocks } from '../setup'

const SRC = resolve(__dirname, '../..')
const read = (rel: string) => readFileSync(join(SRC, rel), 'utf8')

const mounted: VueWrapper[] = []

function makeRouter(_path = '/library') {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/:pathMatch(.*)*', component: { template: '<div />' } },
      { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div />' } },
      { path: '/artist/:id', name: 'ArtistDetail', component: { template: '<div />' } },
    ],
  })
}

async function mountWithRouter(component: Parameters<typeof mount>[0], path = '/') {
  const router = makeRouter(path)
  await router.push(path)
  await router.isReady()
  const wrapper = mount(component, {
    attachTo: document.body,
    global: { plugins: [router], stubs: { Teleport: true } },
  })
  mounted.push(wrapper)
  await flushPromises()
  return wrapper
}

describe('WP-23 responsive CSS and token contracts', () => {
  it('defines #page-content as an inline-size container without layout/paint containment', () => {
    const pageCss = read('styles/page.css')
    const match = pageCss.match(/#page-content\s*\{([^}]*)\}/)
    expect(match).not.toBeNull()
    const body = match![1]
    expect(body).toMatch(/container-type:\s*inline-size/)
    expect(body).toMatch(/container-name:\s*page-content/)
    expect(body).not.toMatch(/contain:\s*(?:layout|paint|strict)/)
  })

  it('offsets toasts from the measured --status-bar-h variable with fallback', () => {
    const tokensCss = read('styles/tokens.css')
    expect(tokensCss).toMatch(/--toast-offset-bottom:\s*calc\(var\(--status-bar-h,\s*var\(--shell-status-h\)\)\s*\+\s*var\(--space-3\)\)/)
  })

  it('keeps filter groups and trays bounded inside narrow containers', () => {
    const filtersCss = read('styles/filters.css')
    expect(filtersCss).toMatch(/\.filter-card__group\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s)
    expect(filtersCss).toMatch(/\.filter-tray\s*\{[^}]*max-width:\s*100%;/s)
  })

  it('aligns compact track row heights with the 38px design token', () => {
    expect(DENSITY_ROW_HEIGHTS.track.compact).toBe(38)
    expect(DENSITY_ROW_HEIGHTS.trackGroup.compact).toBe(38)
  })

  it.each([
    'components/ui/WorkspaceSplit.vue',
    'views/DashboardView.vue',
    'views/LibraryView.vue',
    'views/DownloadsView.vue',
    'views/PlaylistView.vue',
    'views/SettingsView.vue',
    'views/LyricsView.vue',
    'views/MetadataView.vue',
    'views/AlbumDetailView.vue',
    'views/ArtistDetailView.vue',
    'views/LibraryAlbumsView.vue',
    'views/LibraryArtistsView.vue',
    'views/AccountsView.vue',
    'views/IdentityReviewsView.vue',
    'views/MigrationView.vue',
  ])('%s uses @container rules for content-width responsiveness', (rel) => {
    expect(read(rel)).toMatch(/@container\s+page-content/)
  })

  it('removes rigid viewport breakpoints and fixed min-widths targeted by WP-23', () => {
    const workspaceSplit = read('components/ui/WorkspaceSplit.vue')
    expect(workspaceSplit).not.toMatch(/@media\s*\(max-width:\s*1024px\)/)

    const library = read('views/LibraryView.vue')
    expect(library).not.toMatch(/min-w-\[200px\]/)
    expect(library).not.toMatch(/hideBreakpoint:\s*'hidden (?:lg|xl):flex'/)

    const downloads = read('views/DownloadsView.vue')
    expect(downloads).toMatch(/\.queue-speed-pill\s*\{\s*min-width:\s*min\(14rem,\s*100%\);/)
    expect(downloads).toMatch(/@container\s+page-content\s*\(max-width:\s*639px\)\s*\{(?:[^{}]|\{[^}]*\})*\.downloads-kpi-grid\s*>\s*\*\s*\{[^}]*flex:\s*0\s+0\s+12\.5rem;/s)
    expect(downloads).not.toMatch(/flex:\s*0\s+0\s+auto/)
    expect(downloads).not.toMatch(/@media\s*\(max-width:\s*1439px\)/)

    const statusBar = read('components/StatusBar.vue')
    expect(statusBar).toMatch(/class="lg:hidden basis-full grid grid-cols-5/)
  })

  it('keeps desktop and default-window columns visible and wraps album badges', () => {
    const library = read('views/LibraryView.vue')
    expect(library).toMatch(/@container\s+page-content\s*\(max-width:\s*1000px\)\s*\{(?:[^{}]|\{[^}]*\})*\.library-col--services/)
    expect(library).not.toMatch(/class="[^"]*library-action-extra[^"]*"[^>]*title="Known origins"/)

    const playlists = read('views/PlaylistView.vue')
    expect(playlists).toMatch(/@container\s+page-content\s*\(max-width:\s*940px\)\s*\{(?:[^{}]|\{[^}]*\})*\.pl-col-added/)

    const albums = read('views/LibraryAlbumsView.vue')
    expect(albums).toMatch(/@container\s+page-content\s*\(max-width:\s*900px\)\s*\{(?:[^{}]|\{[^}]*\})*\.album-col-accounts/)
    expect(albums).toMatch(/class="[^"]*flex-wrap[^"]*"[^>]*data-testid="album-download-states"/)
    expect(albums).not.toMatch(/flex-nowrap\s+overflow-hidden"[^>]*data-testid="album-download-states"/)

    const artists = read('views/LibraryArtistsView.vue')
    expect(artists).toMatch(/@container\s+page-content\s*\(max-width:\s*900px\)\s*\{(?:[^{}]|\{[^}]*\})*\.artist-col-date/)

    const albumDetail = read('views/AlbumDetailView.vue')
    expect(albumDetail).toMatch(/@container\s+page-content\s*\(max-width:\s*560px\)\s*\{(?:[^{}]|\{[^}]*\})*\.album-row__badge-wrap\s*\{[^}]*order:\s*10;/)
    expect(albumDetail).not.toMatch(/\.album-row__badge,\s*\.album-row__num\s*\{\s*display:\s*none;/)

    const metadata = read('views/MetadataView.vue')
    expect(metadata).toMatch(/@container\s+page-content\s*\(max-width:\s*640px\)\s*\{(?:[^{}]|\{[^}]*\})*\.autofix-panel\s*\{[^}]*max-height:[^;]+;[^}]*overflow-y:\s*auto;/s)
  })

  it('uses flexible rem sizing and wrapping on base buttons, filters, tabs, library cards, and migration stepper', () => {
    const buttonsCss = read('styles/buttons.css')
    expect(buttonsCss).toMatch(/\.btn\s*\{[^}]*min-height:\s*2\.5rem;[^}]*font-size:\s*0\.75rem;[^}]*line-height:\s*1\.3333;[^}]*white-space:\s*normal;/s)
    expect(buttonsCss).not.toMatch(/\.btn\s*\{[^}]*(?<!-)height:\s*40px;/s)
    expect(buttonsCss).toMatch(/\.btn--compact\s*\{[^}]*min-height:\s*var\(--target-min\);/s)

    const filtersCss = read('styles/filters.css')
    expect(filtersCss).toMatch(/\.filter-field\s*\{[^}]*min-height:\s*var\(--target-min\);[^}]*font-size:\s*0\.75rem;[^}]*line-height:\s*1\.3333;/s)
    expect(filtersCss).not.toMatch(/\.filter-field\s*\{[^}]*(?<!-)height:\s*var\(--target-min\);/s)
    expect(filtersCss).toMatch(/\.view-tabs\s*\{[^}]*flex-wrap:\s*wrap;/s)
    expect(filtersCss).toMatch(/\.view-tab\s*\{[^}]*min-height:\s*var\(--target-min\);[^}]*font-size:\s*0\.875rem;[^}]*white-space:\s*normal;/s)

    const library = read('views/LibraryView.vue')
    expect(library).not.toMatch(/\bGRID_INFO_PX\b/)
    expect(library).not.toMatch(/class="tile-info[^"]*overflow-hidden/)
    expect(library).toMatch(/class="tile-info[^"]*"[^>]*:style="\{\s*minHeight:\s*scaledGridInfoBasePx \+ 'px'\s*\}"/)

    const migration = read('views/MigrationView.vue')
    expect(migration).not.toMatch(/class="step-progress[^"]*overflow-x-auto/)
    expect(migration).not.toMatch(/min-w-\[420px\]/)
    expect(migration).toMatch(/<ol class="grid grid-cols-1 sm:grid-cols-2 md:grid-cols-4/)
  })
})

describe('WP-23 mounted responsive DOM contracts', () => {
  const player = usePlayer()

  beforeEach(() => {
    resetMocks()
    resetDensityForTests()
    resetLibraryTabCachesForTests()
    player.stop()
    player.closeFullscreen()
    document.body.innerHTML = ''
    mockInvoke((cmd, args) => {
      if (cmd === 'query_library') {
        return {
          tracks: [
            {
              id: 101,
              title: 'Long Responsive Track Title',
              artist_name: 'Artist Name',
              album_name: 'Album Name',
              duration_ms: 210000,
              cover_art_url: null,
              download_status: 'downloaded',
              download_quality: 'FLAC 16/44.1',
              metadata_score: 90,
              lyrics_type: 'synced',
            },
          ],
          total: 1,
          offset: 0,
          limit: 100,
          has_more: false,
        }
      }
      if (cmd === 'query_library_albums') {
        return {
          albums: [
            {
              albumId: 201,
              title: 'Compact Album Title',
              artistName: 'Album Artist',
              releaseYear: 2024,
              trackCount: 10,
              declaredTracks: 12,
              downloadedCount: 2,
              queuedCount: 1,
              downloadingCount: 1,
              failedCount: 1,
              notDownloadedCount: 5,
              coverage: 0.2,
              accounts: [{ accountId: 1, displayName: 'Main', serviceName: 'qobuz' }],
              services: [{ serviceId: 1, serviceName: 'qobuz' }],
              dateAdded: '2026-01-01T00:00:00Z',
              coverArtUrl: null,
            },
          ],
          total: 1,
          offset: 0,
          limit: 100,
          hasMore: false,
        }
      }
      if (cmd === 'get_playlists') {
        return [{ id: 11, name: 'Roadtrip', track_count: 1, is_favorite: false, account_id: 1 }]
      }
      if (cmd === 'get_local_playlist_tracks') {
        return { tracks: [{ id: 1, position: 0, title: 'Track 1', duration_ms: 180000 }], total: 1, offset: 0, limit: 100, has_more: false }
      }
      if (cmd === 'get_library') {
        return {
          tracks: [
            {
              id: 301,
              title: 'Metadata & Lyrics Track',
              artist_name: 'Artist',
              album_name: 'Album',
              duration_ms: 180000,
              services: 'qobuz',
              quality: 'lossless',
              download_status: 'downloaded',
              metadata_score: 80,
              lyrics_type: 'plain',
              cover_art_url: null,
              file_path: '/music/test.flac',
            },
            {
              id: 302,
              title: 'Second Track',
              artist_name: 'Artist',
              album_name: 'Album',
              duration_ms: 200000,
              services: 'qobuz',
              quality: 'lossless',
              download_status: 'downloaded',
              metadata_score: 85,
              lyrics_type: 'synced',
              cover_art_url: null,
              file_path: '/music/test2.flac',
            },
          ],
          total: 2,
          offset: 0,
          limit: 500,
          has_more: false,
        }
      }
      if (cmd === 'get_lyrics') {
        if (args?.trackId === 301) {
          return { id: 1, track_id: 301, format: 'plain', content: 'Original lyrics', sync_level: 'none' }
        }
        if (args?.trackId === 302) {
          return { id: 2, track_id: 302, format: 'lrc', content: '[00:01.00] <00:01.00>Hello <00:02.00>world', sync_level: 'word' }
        }
        return null
      }
      if (cmd === 'get_worker_status') return { running: true, paused: false, active_downloads: 0, max_concurrent: 3 }
      if (cmd === 'get_queue_stats') return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
      if (cmd === 'get_storage_stats') return { used_bytes: 0, total_bytes: 0, free_bytes: 0, breakdown: [] }
      if (cmd === 'get_service_statuses') return []
      return defaultInvokeHandler(cmd, args)
    })
  })

  afterEach(() => {
    while (useDialog().dialogQueue.value.length > 0) {
      useDialog().resolveDialog(null)
    }
    mounted.splice(0).forEach((w) => w.unmount())
    player.stop()
    player.closeFullscreen()
    resetDensityForTests()
    document.body.innerHTML = ''
    vi.restoreAllMocks()
  })

  it('LibraryView renders 38px single-line compact rows with tooltips', async () => {
    useDensity().setDensity('compact')
    const wrapper = await mountWithRouter(LibraryView, '/library')
    const row = wrapper.get<HTMLElement>('.track-row')
    expect(row.element.style.height).toBe('38px')
    expect(row.find('.flex-row').exists()).toBe(true)
    const titledSpans = row.findAll('span[title]')
    expect(titledSpans.length).toBeGreaterThanOrEqual(2)
    const knownOriginsBtn = row.get('button[title="Known origins"]')
    expect(knownOriginsBtn.classes()).not.toContain('library-action-extra')
  })

  it('LibraryAlbumsView prevents vertical clipping and wraps state badges cleanly', async () => {
    useDensity().setDensity('compact')
    const wrapper = await mountWithRouter(LibraryAlbumsView, '/library/albums')
    const row = wrapper.get('[data-testid="album-row"]')
    expect(row.classes()).toContain('overflow-hidden')
    const states = row.get('[data-testid="album-download-states"]')
    expect(states.classes()).toContain('flex-wrap')
    expect(states.classes()).not.toContain('flex-nowrap')
    expect(states.find('[data-testid="album-state-queued"]').exists()).toBe(true)
    expect(states.find('[data-testid="album-state-downloading"]').exists()).toBe(true)
    expect(states.find('[data-testid="album-state-failed"]').exists()).toBe(true)
    expect(states.find('[data-testid="album-state-not-downloaded"]').exists()).toBe(true)
    expect(row.get('.album-mobile-meta').text()).toMatch(/10 of 12 tracks/)
  })

  it('PlaylistView toggles narrow master/detail state via data-has-selection and back button', async () => {
    const wrapper = await mountWithRouter(PlaylistView, '/playlists')
    const view = wrapper.get('.playlist-view')
    expect(view.attributes('data-has-selection')).toBe('false')
    const playlistItem = wrapper.findAll('.playlist-sidebar .playlist-item')[1]
    await playlistItem.trigger('click')
    await flushPromises()
    expect(view.attributes('data-has-selection')).toBe('true')
    await wrapper.get('[data-testid="playlist-back-to-list"]').trigger('click')
    await flushPromises()
    expect(view.attributes('data-has-selection')).toBe('false')
  })

  it('LyricsView toggles narrow master/detail state via data-has-selection and back button', async () => {
    const wrapper = await mountWithRouter(LyricsView, '/lyrics')
    const split = wrapper.get('.lyrics-split')
    expect(split.attributes('data-has-selection')).toBe('false')
    await wrapper.get('.lyrics-track-list .cursor-pointer').trigger('click')
    await flushPromises()
    expect(split.attributes('data-has-selection')).toBe('true')
    await wrapper.get('[data-testid="lyrics-back-to-list"]').trigger('click')
    await flushPromises()
    expect(split.attributes('data-has-selection')).toBe('false')
  })

  it('LyricsView confirms before discarding unsaved lyrics on Back', async () => {
    const { dialogQueue, resolveDialog } = useDialog()
    const wrapper = await mountWithRouter(LyricsView, '/lyrics')
    const split = wrapper.get('.lyrics-split')

    await wrapper.get('.lyrics-track-list .cursor-pointer').trigger('click')
    await flushPromises()
    expect(split.attributes('data-has-selection')).toBe('true')

    await wrapper.get('button[title="Edit"]').trigger('click')
    await flushPromises()
    await wrapper.get('textarea').setValue('Unsaved lyrics draft')

    await wrapper.get('[data-testid="lyrics-back-to-list"]').trigger('click')
    await flushPromises()
    expect(dialogQueue.value).toHaveLength(1)
    expect(split.attributes('data-has-selection')).toBe('true')

    resolveDialog(null)
    await flushPromises()
    expect(split.attributes('data-has-selection')).toBe('true')
    expect(wrapper.find('textarea').exists()).toBe(true)
    expect((wrapper.get('textarea').element as HTMLTextAreaElement).value).toBe('Unsaved lyrics draft')

    await wrapper.get('[data-testid="lyrics-back-to-list"]').trigger('click')
    await flushPromises()
    expect(dialogQueue.value).toHaveLength(1)
    resolveDialog('confirm')
    await flushPromises()
    expect(split.attributes('data-has-selection')).toBe('false')
  })

  it('LyricsView confirms on Back after word-synced edits across Visual and LRC Text modes', async () => {
    const { dialogQueue, resolveDialog } = useDialog()
    const wrapper = await mountWithRouter(LyricsView, '/lyrics')
    const split = wrapper.get('.lyrics-split')
    const secondTrackRow = () => wrapper.findAll('.lyrics-track-list .cursor-pointer').find((row) => row.text().includes('Second Track'))!

    await secondTrackRow().trigger('click')
    await flushPromises()
    await wrapper.get('button[title="Edit"]').trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="token-editor"]').exists()).toBe(true)

    await wrapper.get('[data-testid="lyrics-back-to-list"]').trigger('click')
    await flushPromises()
    expect(dialogQueue.value).toHaveLength(0)
    expect(split.attributes('data-has-selection')).toBe('false')

    await secondTrackRow().trigger('click')
    await flushPromises()
    await wrapper.get('button[title="Edit"]').trigger('click')
    await flushPromises()

    const wordInput = () => wrapper.get<HTMLInputElement>('input[aria-label="Text token 1-2"]')
    await wordInput().setValue('galaxy')
    await wrapper.get('[data-testid="lyrics-back-to-list"]').trigger('click')
    await flushPromises()
    expect(dialogQueue.value).toHaveLength(1)
    resolveDialog(null)
    await flushPromises()
    expect(split.attributes('data-has-selection')).toBe('true')
    expect(wordInput().element.value).toBe('galaxy')

    const textModeBtn = wrapper.findAll('button').find((b) => b.text().includes('LRC Text'))!
    const visualModeBtn = wrapper.findAll('button').find((b) => b.text().includes('Visual'))!
    await textModeBtn.trigger('click')
    await flushPromises()
    await wrapper.get('textarea').setValue('[00:01.00] <00:01.00>Hello <00:02.00>planet')
    await visualModeBtn.trigger('click')
    await flushPromises()

    expect(wrapper.find('[data-testid="token-editor"]').exists()).toBe(true)
    expect(wordInput().element.value).toBe('planet')

    await wrapper.get('[data-testid="lyrics-back-to-list"]').trigger('click')
    await flushPromises()
    expect(dialogQueue.value).toHaveLength(1)
    expect(split.attributes('data-has-selection')).toBe('true')

    resolveDialog(null)
    await flushPromises()
    expect(split.attributes('data-has-selection')).toBe('true')
    expect(wrapper.find('[data-testid="token-editor"]').exists()).toBe(true)
    expect(wordInput().element.value).toBe('planet')

    await wrapper.get('[data-testid="lyrics-back-to-list"]').trigger('click')
    await flushPromises()
    expect(dialogQueue.value).toHaveLength(1)
    resolveDialog('confirm')
    await flushPromises()
    expect(split.attributes('data-has-selection')).toBe('false')
  })

  it('MetadataView keeps track list visible on checkbox multi-select and opens detail on row click or Edit', async () => {
    const wrapper = await mountWithRouter(MetadataView, '/metadata')
    const split = wrapper.get('.metadata-split')
    expect(split.attributes('data-detail-open')).toBe('false')

    const checkboxes = wrapper.findAll('.track-row input[type="checkbox"]')
    expect(checkboxes.length).toBeGreaterThanOrEqual(2)
    await checkboxes[0].trigger('click')
    await flushPromises()
    expect(wrapper.find('[data-testid="batch-selection-overlay"]').exists()).toBe(true)
    expect(split.attributes('data-detail-open')).toBe('false')

    await checkboxes[1].trigger('click')
    await flushPromises()
    expect(split.attributes('data-detail-open')).toBe('false')
    expect(wrapper.findAll('.track-row input[type="checkbox"]').filter((c) => (c.element as HTMLInputElement).checked)).toHaveLength(2)

    await wrapper.get('[data-testid="metadata-open-detail"]').trigger('click')
    await flushPromises()
    expect(split.attributes('data-detail-open')).toBe('true')

    await wrapper.get('[data-testid="metadata-back-to-list"]').trigger('click')
    await flushPromises()
    expect(split.attributes('data-detail-open')).toBe('false')
    expect(wrapper.find('[data-testid="batch-selection-overlay"]').exists()).toBe(true)
    expect(wrapper.findAll('.track-row input[type="checkbox"]').filter((c) => (c.element as HTMLInputElement).checked)).toHaveLength(2)

    await wrapper.get('.track-row').trigger('click')
    await flushPromises()
    expect(split.attributes('data-detail-open')).toBe('true')
    await wrapper.get('[data-testid="metadata-back-to-list"]').trigger('click')
    await flushPromises()
    expect(split.attributes('data-detail-open')).toBe('false')
  })

  it('MetadataView preserves unsaved edits when navigating Back and toggling selection', async () => {
    const wrapper = await mountWithRouter(MetadataView, '/metadata')
    const split = wrapper.get('.metadata-split')
    const rows = wrapper.findAll('.track-row')
    const firstRow = rows.find((row) => row.text().includes('Metadata & Lyrics Track'))!
    const secondRow = rows.find((row) => row.text().includes('Second Track'))!
    const secondCheckbox = secondRow.get('input[type="checkbox"]')

    await firstRow.trigger('click')
    await flushPromises()
    expect(split.attributes('data-detail-open')).toBe('true')

    await wrapper.get('[data-testid="edit-title"]').setValue('Unsaved Draft Title')
    await wrapper.get('[data-testid="metadata-back-to-list"]').trigger('click')
    await flushPromises()
    expect(split.attributes('data-detail-open')).toBe('false')

    await firstRow.trigger('click')
    await flushPromises()
    expect(split.attributes('data-detail-open')).toBe('true')
    expect((wrapper.get('[data-testid="edit-title"]').element as HTMLInputElement).value).toBe('Unsaved Draft Title')

    await wrapper.get('[data-testid="metadata-back-to-list"]').trigger('click')
    await flushPromises()
    await secondCheckbox.trigger('click')
    await flushPromises()
    await secondCheckbox.trigger('click')
    await flushPromises()

    await wrapper.get('[data-testid="metadata-open-detail"]').trigger('click')
    await flushPromises()
    expect((wrapper.get('[data-testid="edit-title"]').element as HTMLInputElement).value).toBe('Unsaved Draft Title')

    const { dialogQueue, resolveDialog } = useDialog()
    await wrapper.get('[data-testid="metadata-back-to-list"]').trigger('click')
    await flushPromises()
    await secondRow.trigger('click')
    await flushPromises()
    expect(dialogQueue.value).toHaveLength(1)
    resolveDialog('confirm')
    await flushPromises()
    expect((wrapper.get('[data-testid="edit-title"]').element as HTMLInputElement).value).toBe('Second Track')
  })

  it('StatusBar uses lg:hidden for the mobile tab bar and keeps target-min on narrow player controls', async () => {
    const wrapper = await mountWithRouter(StatusBar, '/dashboard')
    player.current.value = { id: 1, title: 'Song', artist: 'Artist', album: 'Album', coverUrl: null }
    await flushPromises()
    await nextTick()
    const tabBar = wrapper.get('[data-testid="mobile-tab-bar"]')
    expect(tabBar.classes()).toContain('lg:hidden')
    expect(tabBar.classes()).not.toContain('md:hidden')
    for (const id of ['status-bar-prev', 'status-bar-toggle', 'status-bar-next', 'status-bar-volume', 'status-bar-expand-btn']) {
      expect(wrapper.get(`[data-testid="${id}"]`).classes()).toContain('target-min')
    }
  })

  it('FullscreenPlayer marks header tabs with aria-label and responsive label wrappers', async () => {
    player.current.value = { id: 1, title: 'Song', artist: 'Artist', album: 'Album', coverUrl: null }
    player.openFullscreen()
    const wrapper = await mountWithRouter(FullscreenPlayer, '/library')
    await nextTick()
    for (const id of ['tab-lyrics', 'tab-metadata', 'tab-queue']) {
      const tab = wrapper.get(`[data-testid="${id}"]`)
      expect((tab.attributes('aria-label') ?? '').length).toBeGreaterThan(0)
      expect(tab.find('.now-playing-header__tab-label').exists()).toBe(true)
    }
    expect(wrapper.find('.now-playing-upnext-wrap').exists()).toBe(true)
  })
})

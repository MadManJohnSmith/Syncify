/**
 * Every workspace screen opens with the same frame (styles/page.css): the
 * shared header first inside `.page-top`, page tabs in `.page-tabs`, and row
 * heights that follow Cozy/Compact.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import type { Component } from 'vue'
import AccountsView from '@/views/AccountsView.vue'
import DashboardView from '@/views/DashboardView.vue'
import DownloadsView from '@/views/DownloadsView.vue'
import IdentityReviewsView from '@/views/IdentityReviewsView.vue'
import LogsView from '@/views/LogsView.vue'
import LyricsView from '@/views/LyricsView.vue'
import MetadataView from '@/views/MetadataView.vue'
import MigrationView from '@/views/MigrationView.vue'
import SettingsView from '@/views/SettingsView.vue'
import { resetDensityForTests, useDensity } from '@/composables/useDensity'
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import { defaultInvokeHandler, mockInvoke, resetMocks } from '../setup'

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
  useRoute: () => ({ query: {}, params: {}, path: '/' }),
  RouterLink: { template: '<a><slot /></a>' },
}))

const libraryTrack = {
  id: 1,
  title: 'Test Track',
  artist_name: 'Test Artist',
  album_name: 'Test Album',
  duration_ms: 180000,
  services: 'Spotify',
  quality: '320kbps',
  download_status: 'downloaded',
  metadata_score: 80,
  lyrics_type: 'none',
  cover_art_url: null,
  file_path: '/music/test.flac',
}

const queuedRow = {
  id: 7,
  track_id: 1,
  status: 'queued',
  target_title: 'Test Track',
  target_artist: 'Test Artist',
  target_album: 'Test Album',
  service_name: 'qobuz',
  quality_preference: 'lossless',
  progress_percent: 0,
  error_message: null,
  created_at: '2026-12-01T00:00:00Z',
}

function mountView(view: Component) {
  return mount(view, { global: { stubs: { RouterLink: true, Teleport: true } } })
}

describe('workspace screens share the page skeleton', () => {
  beforeEach(() => {
    resetMocks()
    resetDensityForTests()
    mockInvoke((command, args) => {
      if (command === 'get_library') return { tracks: [libraryTrack], total: 1, offset: 0, limit: 500, has_more: false }
      if (command === 'get_queue') return args?.statusFilter === 'queued' ? [queuedRow] : []
      return defaultInvokeHandler(command, args)
    })
  })

  afterEach(() => {
    resetDensityForTests()
  })

  it.each([
    ['Dashboard', DashboardView],
    ['Downloads', DownloadsView],
    ['Migrate', MigrationView],
    ['Accounts', AccountsView],
    ['Reviews', IdentityReviewsView],
    ['Lyrics', LyricsView],
    ['Metadata', MetadataView],
    ['Logs', LogsView],
    ['Settings', SettingsView],
  ] as [string, Component][])('%s opens with the shared header inside .page-top', async (title, view) => {
    const wrapper = mountView(view)
    await flushPromises()

    const header = wrapper.get('.page-top').element.firstElementChild as HTMLElement
    expect(header.dataset.testid).toBe('page-header')
    expect(header.querySelector('h1')?.textContent).toBe(title)
  })

  it.each([
    ['Accounts', AccountsView, 'Accounts sections'],
    ['Reviews', IdentityReviewsView, 'Review types'],
    ['Settings', SettingsView, 'Settings groups'],
  ] as [string, Component, string][])('%s keeps its page tabs inside the page header', async (_title, view, label) => {
    const wrapper = mountView(view)
    await flushPromises()

    // Pruebas v0.6.6: las pestañas van dentro de la cabecera, a la derecha.
    expect(wrapper.find('.page-top .page-tabs').exists()).toBe(false)
    const tablist = wrapper.get('.page-top [data-testid="page-header"] .page-header__actions .view-tabs[role="tablist"]')
    expect(tablist.attributes('aria-label')).toBe(label)
    expect(tablist.findAll('[role="tab"][aria-selected="true"]')).toHaveLength(1)
  })

  it('moves between Settings groups with the arrow keys', async () => {
    const wrapper = mountView(SettingsView)
    await flushPromises()

    await wrapper.get('[data-testid="settings-group-all"]').trigger('keydown', { key: 'ArrowRight' })

    expect(wrapper.get('[data-testid="settings-group-core"]').attributes('aria-selected')).toBe('true')
  })

  it.each([
    ['Lyrics', LyricsView, '.lyrics-track-list input[type="checkbox"]', DENSITY_ROW_HEIGHTS.lyricsTrack],
    ['Metadata', MetadataView, '.track-row', DENSITY_ROW_HEIGHTS.metadataTrack],
    ['Downloads', DownloadsView, '[data-row-id="7"]', DENSITY_ROW_HEIGHTS.download],
  ] as [string, Component, string, { cozy: number; compact: number }][])(
    '%s rows follow Cozy/Compact',
    async (_title, view, selector, heights) => {
      const wrapper = mountView(view)
      await flushPromises()
      const rowHeight = () => {
        const found = wrapper.get(selector).element as HTMLElement
        return (found.closest('[style*="height"]') as HTMLElement).style.height
      }

      expect(rowHeight()).toBe(`${heights.cozy}px`)

      useDensity().setDensity('compact')
      await flushPromises()

      expect(rowHeight()).toBe(`${heights.compact}px`)
    },
  )
})

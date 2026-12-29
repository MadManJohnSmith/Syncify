import { describe, it, expect, beforeEach, vi } from 'vitest'
import { defineComponent, h, nextTick, ref } from 'vue'
import { flushPromises, mount } from '@vue/test-utils'
import axe from 'axe-core'
import { ESLint } from 'eslint'
import { mockInvoke, resetMocks } from '../setup'

import { BaseModal, PageHeader, SectionHeading } from '@/components/ui'
import { provideHeadingLevel, useHeadingLevel } from '@/composables/useHeadingLevel'
import AppHeader from '@/components/shell/AppHeader.vue'
import DownloadsEmptyState from '@/components/DownloadsEmptyState.vue'
import MusicBrainzMatchModal from '@/components/MusicBrainzMatchModal.vue'
import ArtistDetailView from '@/views/ArtistDetailView.vue'
import DownloadsView from '@/views/DownloadsView.vue'
import FavoritesView from '@/views/FavoritesView.vue'
import LibraryView from '@/views/LibraryView.vue'
import LyricsView from '@/views/LyricsView.vue'
import MetadataView from '@/views/MetadataView.vue'
import SettingsView from '@/views/SettingsView.vue'

const mockPush = vi.fn()
const mockReplace = vi.fn()
const mockBack = vi.fn()
let mockRouteQuery: Record<string, string> = {}

vi.mock('vue-router', () => ({
  useRouter: () => ({ push: mockPush, replace: mockReplace, back: mockBack }),
  useRoute: () => ({ path: '/', fullPath: '/', params: { id: '1' }, query: mockRouteQuery }),
}))

const PAGE_HEADING_AXE_OPTIONS: axe.RunOptions = {
  runOnly: {
    type: 'rule',
    values: ['heading-order', 'page-has-heading-one'],
  },
}

const HEADING_ORDER_ONLY_OPTIONS: axe.RunOptions = {
  runOnly: {
    type: 'rule',
    values: ['heading-order'],
  },
}

async function expectValidPageHeadings(container: Element) {
  const results = await axe.run(container, PAGE_HEADING_AXE_OPTIONS)
  const summary = results.violations.map(
    (v) => `${v.id}: ${v.nodes.map((n) => `${n.html} -> ${n.failureSummary}`).join('; ')}`,
  )
  expect(summary).toEqual([])
}

async function expectValidHeadingOrder(container: Element) {
  const results = await axe.run(container, HEADING_ORDER_ONLY_OPTIONS)
  const summary = results.violations.map(
    (v) => `${v.id}: ${v.nodes.map((n) => `${n.html} -> ${n.failureSummary}`).join('; ')}`,
  )
  expect(summary).toEqual([])
}

function getHeadingLevels(root: ParentNode): number[] {
  return Array.from(root.querySelectorAll('h1, h2, h3, h4, h5, h6')).map((el) =>
    Number(el.tagName.slice(1)),
  )
}

function expectMonotonicHeadings(levels: number[]) {
  expect(levels.length).toBeGreaterThan(0)
  for (let i = 1; i < levels.length; i++) {
    expect(levels[i]).toBeLessThanOrEqual(levels[i - 1] + 1)
  }
}

describe('SectionHeading primitive & useHeadingLevel composable', () => {
  beforeEach(() => {
    resetMocks()
    mockRouteQuery = {}
    document.body.innerHTML = ''
  })

  it('defaults to <h2> when no ancestor provides a heading level', () => {
    const wrapper = mount(SectionHeading, {
      slots: { default: 'Section title' },
    })
    expect(wrapper.element.tagName).toBe('H2')
    expect(wrapper.text()).toBe('Section title')
  })

  it('reads heading depth provided by PageHeader (level 1 -> h2, level 2 -> h3)', () => {
    const lvl1 = mount(PageHeader, {
      props: { icon: 'library_music', title: 'Library', level: 1 },
      slots: {
        subtitle: () => h(SectionHeading, null, () => 'Subheading'),
      },
    })
    expect(lvl1.find('h1').text()).toBe('Library')
    expect(lvl1.find('h2').text()).toBe('Subheading')

    const lvl2 = mount(PageHeader, {
      props: { icon: 'library_music', title: 'Subpage', level: 2 },
      slots: {
        subtitle: () => h(SectionHeading, null, () => 'Nested'),
      },
    })
    expect(lvl2.find('h2').text()).toBe('Subpage')
    expect(lvl2.find('h3').text()).toBe('Nested')
  })

  it('reads level 2 provided by BaseModal across Teleport so body sections render <h3> and offset renders <h4>', () => {
    const wrapper = mount(BaseModal, {
      attachTo: document.body,
      props: { open: true, title: 'Dialog Title' },
      slots: {
        default: () => [
          h(SectionHeading, { size: 'sm' }, () => 'Body Section'),
          h(SectionHeading, { offset: 1, size: 'xs' }, () => 'Item Title'),
        ],
      },
    })

    const dialog = document.body.querySelector('[role="dialog"]')!
    expect(dialog.querySelector('h2')?.textContent).toBe('Dialog Title')
    expect(dialog.querySelector('h3')?.textContent).toBe('Body Section')
    expect(dialog.querySelector('h3')?.className).toContain('text-sm')
    expect(dialog.querySelector('h4')?.textContent).toBe('Item Title')
    expect(dialog.querySelector('h4')?.className).toContain('text-xs')
    wrapper.unmount()
  })

  it('clamps computed heading level to <h6> and supports explicit level override', () => {
    const Host = defineComponent({
      setup() {
        provideHeadingLevel(6)
        const { parentLevel, nextLevel } = useHeadingLevel()
        return () =>
          h('div', [
            h('span', { 'data-parent': parentLevel.value, 'data-next': nextLevel.value }),
            h(SectionHeading, null, () => 'Clamped'),
            h(SectionHeading, { level: 3, size: 'lg' }, () => 'Explicit'),
          ])
      },
    })

    const wrapper = mount(Host)
    expect(wrapper.find('h6').text()).toBe('Clamped')
    expect(wrapper.find('h3').text()).toBe('Explicit')
    expect(wrapper.find('h3').classes()).toContain('text-lg')
  })
})

describe('syncify/no-skipped-heading-levels ESLint rule', () => {
  it('flags raw skipped headings and accepts monotonic SectionHeading usage', async () => {
    const eslint = new ESLint()

    const badPage = await eslint.lintText(
      `<template><div><PageHeader icon="home" title="Test" /><h4>Skipped</h4></div></template>`,
      { filePath: 'src/views/MetadataView.vue' },
    )
    expect(
      badPage[0].messages.some((m) => m.ruleId === 'syncify/no-skipped-heading-levels'),
    ).toBe(true)

    const badModal = await eslint.lintText(
      `<template><BaseModal :open="true" title="Modal"><h4>Skipped in modal</h4></BaseModal></template>`,
      { filePath: 'src/components/MusicBrainzMatchModal.vue' },
    )
    expect(
      badModal[0].messages.some((m) => m.ruleId === 'syncify/no-skipped-heading-levels'),
    ).toBe(true)

    const goodPage = await eslint.lintText(
      `<template><div><PageHeader icon="home" title="Test" /><SectionHeading>Section</SectionHeading><SectionHeading :level="3">Sub</SectionHeading></div></template>`,
      { filePath: 'src/views/MetadataView.vue' },
    )
    expect(
      goodPage[0].messages.filter((m) => m.ruleId === 'syncify/no-skipped-heading-levels'),
    ).toEqual([])
  })
})

describe('Remediated views and modals — axe-core heading-order & page-has-heading-one', () => {
  beforeEach(() => {
    resetMocks()
    mockPush.mockReset()
    mockReplace.mockReset()
    mockBack.mockReset()
    mockRouteQuery = {}
    document.body.innerHTML = ''
  })

  it('AppHeader renders Notifications as a non-heading label inside a named region', async () => {
    const wrapper = mount(AppHeader, {
      attachTo: document.body,
      props: { overlay: false, navOpen: false },
      global: {
        stubs: { RouterLink: { template: '<a><slot /></a>' } },
      },
    })
    await wrapper.find('.notification-button').trigger('click')
    await nextTick()

    const region = wrapper.find('[role="region"][aria-label="Notifications"]')
    expect(region.exists()).toBe(true)
    expect(region.findAll('h1, h2, h3, h4, h5, h6')).toHaveLength(0)
    expect(region.text()).toContain('Notifications')

    // When placed before <main><h1>...</h1></main>, document heading order is valid.
    const page = document.createElement('div')
    page.appendChild(wrapper.element.cloneNode(true))
    const main = document.createElement('main')
    main.innerHTML = '<h1>Dashboard</h1><h2>Recent</h2>'
    page.appendChild(main)
    document.body.appendChild(page)
    await expectValidPageHeadings(page)
    wrapper.unmount()
  })

  it('MusicBrainzMatchModal renders h2 -> h3 -> h4 under BaseModal and passes axe-core', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'match_musicbrainz') {
        return [
          {
            recording_id: 'rec-1',
            title: 'Canonical Song',
            artist: 'Canonical Artist',
            album: 'Canonical Album',
            release_date: '2024-01-01',
            score: 98,
            source: 'musicbrainz',
          },
        ]
      }
      return undefined
    })

    const isOpen = ref(false)
    const wrapper = mount(MusicBrainzMatchModal, {
      attachTo: document.body,
      props: {
        modelValue: isOpen.value,
        track: { id: 1, title: 'Song', artist: 'Artist', album: 'Album' },
      },
    })
    await wrapper.setProps({ modelValue: true })
    await flushPromises()
    await nextTick()

    const dialog = document.body.querySelector('[role="dialog"]')!
    const levels = getHeadingLevels(dialog)
    expect(levels).toEqual([2, 3, 3, 3, 4])
    expectMonotonicHeadings(levels)
    await expectValidHeadingOrder(dialog)
    wrapper.unmount()
  })

  it('DownloadsEmptyState and DownloadsView render monotonic headings and pass axe-core', async () => {
    const emptyWrapper = mount(DownloadsEmptyState, {
      props: { variant: 'empty', title: 'No downloads yet', description: 'Queue something.' },
    })
    expect(emptyWrapper.find('[data-testid="downloads-empty-title"]').element.tagName).toBe('H2')
    emptyWrapper.unmount()

    mockInvoke((cmd) => {
      if (cmd === 'get_download_queue') return []
      if (cmd === 'get_download_stats') {
        return {
          total: 0,
          active: 0,
          queued: 0,
          completed: 0,
          failed: 0,
          paused: 0,
          cancelled: 0,
        }
      }
      if (cmd === 'get_download_settings') return { max_concurrency: 3 }
      return []
    })

    const wrapper = mount(DownloadsView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    expectMonotonicHeadings(getHeadingLevels(wrapper.element))
    await expectValidPageHeadings(wrapper.element)
    wrapper.unmount()
  })

  it('ArtistDetailView renders h1 -> h2 -> h3 -> h4 without skips and passes axe-core', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_artist') {
        return {
          id: 1,
          name: 'Daft Punk',
          album_count: 1,
          track_count: 1,
          albums: [{ id: 10, title: 'Discovery', track_count: 14, release_year: 2001 }],
          top_tracks: [],
          appearances: [],
        }
      }
      if (cmd === 'query_library_artist_tracks') return { tracks: [], total: 0, hasMore: false }
      if (cmd === 'get_full_artist_discography') {
        return {
          missing: [
            {
              service: 'qobuz',
              serviceAlbumId: 'q-1',
              title: 'Homework',
              releaseYear: 1997,
              trackCount: 16,
              coverUrl: null,
              explicit: false,
            },
          ],
          truncated: false,
        }
      }
      return undefined
    })

    const wrapper = mount(ArtistDetailView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    const levels = getHeadingLevels(wrapper.element)
    expect(levels[0]).toBe(1)
    expect(levels).toContain(2)
    expect(levels).toContain(3)
    expectMonotonicHeadings(levels)
    await expectValidPageHeadings(wrapper.element)
    wrapper.unmount()
  })

  it('FavoritesView renders monotonic headings across tracks/albums/artists and passes axe-core', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_favorites_tracks') {
        return [
          {
            id: 1,
            title: 'Favorite Song',
            artist: 'Artist',
            album: 'Album',
            duration_ms: 180000,
            service: 'qobuz',
          },
        ]
      }
      if (cmd === 'get_favorites_albums') {
        return [{ id: 2, title: 'Favorite Album', artist: 'Artist', total_tracks: 10 }]
      }
      if (cmd === 'get_favorites_artists') {
        return [{ id: 3, name: 'Favorite Artist' }]
      }
      return []
    })

    const wrapper = mount(FavoritesView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    for (const tabId of ['#favorites-tab-tracks', '#favorites-tab-albums', '#favorites-tab-artists']) {
      await wrapper.find(tabId).trigger('click')
      await flushPromises()
      await nextTick()
      const levels = getHeadingLevels(wrapper.element)
      expect(levels[0]).toBe(1)
      expect(levels).toContain(2)
      expect(levels.every((l) => l === 1 || l === 2)).toBe(true)
      expectMonotonicHeadings(levels)
      await expectValidPageHeadings(wrapper.element)
    }
    wrapper.unmount()
  })

  it('LibraryView renders monotonic headings and passes axe-core', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'query_library_tracks') return { tracks: [], total: 0 }
      if (cmd === 'get_library_stats') {
        return { total_tracks: 0, total_albums: 0, total_artists: 0, downloaded_tracks: 0 }
      }
      if (cmd === 'get_library_filter_options') {
        return { services: [], genres: [], qualities: [], years: [] }
      }
      return []
    })

    const wrapper = mount(LibraryView, {
      attachTo: document.body,
      global: {
        stubs: { RouterLink: { template: '<a><slot /></a>' } },
      },
    })
    await flushPromises()
    await nextTick()

    expectMonotonicHeadings(getHeadingLevels(wrapper.element))
    await expectValidPageHeadings(wrapper.element)
    wrapper.unmount()
  })

  it('MetadataView renders monotonic headings and passes axe-core', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_metadata_tracks') return { tracks: [], total: 0 }
      if (cmd === 'get_metadata_stats') {
        return { total: 0, complete: 0, partial: 0, poor: 0, average_score: 0 }
      }
      if (cmd === 'get_lastfm_api_key_status') return { configured: false, masked: null, source: null }
      return []
    })

    const wrapper = mount(MetadataView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    expectMonotonicHeadings(getHeadingLevels(wrapper.element))
    await expectValidPageHeadings(wrapper.element)
    wrapper.unmount()
  })

  it('LyricsView renders monotonic headings and passes axe-core', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_lyrics_tracks') return { tracks: [], total: 0 }
      if (cmd === 'get_lyrics_stats') {
        return {
          total_tracks: 0,
          synced_lyrics: 0,
          unsynced_lyrics: 0,
          no_lyrics: 0,
          instrumental: 0,
          embedded_lyrics: 0,
        }
      }
      if (cmd === 'get_lyrics_providers') return []
      return []
    })

    const wrapper = mount(LyricsView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    expectMonotonicHeadings(getHeadingLevels(wrapper.element))
    await expectValidPageHeadings(wrapper.element)
    wrapper.unmount()
  })

  it('SettingsView with SettingsAppearance and SettingsComposition renders h1 -> h2 -> h3 -> h4 and passes axe-core', async () => {
    mockRouteQuery = { tab: 'appearance' }
    mockInvoke((cmd) => {
      if (cmd === 'get_composition_mode') return 'compatible'
      return {}
    })

    const wrapper = mount(SettingsView, { attachTo: document.body })
    await flushPromises()
    await nextTick()

    const levels = getHeadingLevels(wrapper.element)
    expect(levels[0]).toBe(1)
    expect(levels[1]).toBe(2)
    expect(levels).toContain(3)
    expect(levels).toContain(4)
    expectMonotonicHeadings(levels)
    await expectValidPageHeadings(wrapper.element)
    wrapper.unmount()
  })
})

/**
 * Accessibility regression suite for native buttons, stretched list/card primitives,
 * command palette listbox/option semantics, and the waveform seek slider.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import { createMemoryHistory, createRouter } from 'vue-router'
import axe from 'axe-core'
import StretchedButton from '@/components/ui/StretchedButton.vue'
import LyricsPane from '@/components/player/LyricsPane.vue'
import CommandPalette from '@/components/CommandPalette.vue'
import CatalogProviderResults from '@/components/search/CatalogProviderResults.vue'
import FavoritesView from '@/views/FavoritesView.vue'
import ArtistDetailView from '@/views/ArtistDetailView.vue'
import LyricsView from '@/views/LyricsView.vue'
import { buildLyricsDocument } from '@/utils/lyricsPresentation'
import { mockInvoke, resetMocks } from '../setup'
import * as libraryApi from '@/api/library'

const routerPush = vi.fn()
const routerReplace = vi.fn().mockResolvedValue(undefined)
vi.mock('vue-router', async (importOriginal) => {
  const actual = await importOriginal<typeof import('vue-router')>()
  return {
    ...actual,
    useRouter: () => ({ push: routerPush, replace: routerReplace }),
  }
})

const mockSeek = vi.fn().mockResolvedValue(undefined)
const mockPlay = vi.fn().mockResolvedValue(undefined)
const mockCloseFullscreen = vi.fn()
const mockPlayerState = {
  current: { value: { id: 1, title: 'Track 1', artist: 'Artist 1' } },
  positionSec: { value: 30 },
  durationSec: { value: 180 },
  isPlaying: { value: false },
  playbackRate: { value: 1 },
  play: mockPlay,
  seek: mockSeek,
  closeFullscreen: mockCloseFullscreen,
  replaceQueueAndPlay: vi.fn().mockResolvedValue(undefined),
  enqueue: vi.fn().mockResolvedValue('queued'),
  togglePlayPause: vi.fn().mockResolvedValue(undefined),
}
vi.mock('@/composables/usePlayer', () => ({
  usePlayer: () => mockPlayerState,
}))

const AXE_RULES = [
  'button-name',
  'nested-interactive',
  'aria-required-children',
  'aria-required-parent',
  'aria-valid-attr',
  'aria-valid-attr-value',
  'aria-allowed-attr',
  'aria-roles',
]

async function expectNoAxeViolations(el: Element) {
  const results = await axe.run(el as HTMLElement, { runOnly: AXE_RULES })
  expect(results.violations).toEqual([])
}

describe('Accessibility: native buttons, list primitives, listbox, and slider', () => {
  beforeEach(() => {
    resetMocks()
    vi.clearAllMocks()
    localStorage.clear()
    document.body.innerHTML = ''
  })

  afterEach(() => {
    document.body.innerHTML = ''
  })

  it('StretchedButton renders a native button with ARIA attributes and bubbles click', async () => {
    const onParentClick = vi.fn()
    const wrapper = mount({
      components: { StretchedButton },
      template: `
        <div class="relative" @click="onParentClick">
          <StretchedButton label="Open album" :expanded="false" />
          <button type="button" class="relative z-10" @click.stop="onNested">Play</button>
        </div>
      `,
      setup: () => ({ onParentClick, onNested: vi.fn() }),
    }, { attachTo: document.body })

    const btn = wrapper.get('button[aria-label="Open album"]')
    expect(btn.attributes('type')).toBe('button')
    expect(btn.attributes('aria-expanded')).toBe('false')
    await btn.trigger('click')
    expect(onParentClick).toHaveBeenCalledTimes(1)
    await expectNoAxeViolations(wrapper.element)
    wrapper.unmount()
  })

  it('LyricsPane renders native buttons for lines and karaoke words without nested interactive controls', async () => {
    const elrc = '[00:01.00]<00:01.00>Hel<00:01.40>lo <00:02.00>world\n[00:08.00]Second line'
    const doc = buildLyricsDocument({ content: elrc, format: 'lrc', sync_level: 'word' })
    const wrapper = mount(LyricsPane, {
      props: { lyricsDocument: doc, positionSec: 1.2 },
      attachTo: document.body,
    })

    const wordBtn = wrapper.get('[data-testid="lyric-word-0-2"]')
    expect(wordBtn.element.tagName).toBe('BUTTON')
    expect(wordBtn.attributes('type')).toBe('button')
    await wordBtn.trigger('click')
    expect(wrapper.emitted('seek')?.[0]).toEqual([2])

    const lineBtn = wrapper.get('[data-testid="lyric-line-1"]')
    expect(lineBtn.element.tagName).toBe('BUTTON')
    expect(lineBtn.attributes('type')).toBe('button')
    await lineBtn.trigger('keydown', { key: 'Enter' })
    expect(wrapper.emitted('seek')?.[1]).toEqual([8])

    await expectNoAxeViolations(wrapper.element)
    wrapper.unmount()
  })

  it('CommandPalette exposes combobox, listbox, option, aria-selected, and aria-activedescendant without violations', async () => {
    vi.spyOn(libraryApi, 'searchTracks').mockResolvedValue({
      tracks: [{ id: 7, title: 'Hoppípolla', artist_name: 'Sigur Rós', album_name: 'Takk', cover_art_url: null }],
      total: 1,
      offset: 0,
      limit: 100,
      has_more: false,
    } as never)

    const wrapper = mount(CommandPalette, { attachTo: document.body })
    ;(wrapper.vm as unknown as { open: () => void }).open()
    await flushPromises()

    const input = document.body.querySelector('input[role="combobox"]') as HTMLInputElement
    expect(input).not.toBeNull()

    input.value = 'Go to'
    input.dispatchEvent(new Event('input'))
    await flushPromises()

    expect(input.getAttribute('aria-controls')).toBe('command-palette-listbox')
    const listbox = document.body.querySelector('#command-palette-listbox[role="listbox"]')
    expect(listbox).not.toBeNull()

    const options = Array.from(document.body.querySelectorAll('[role="option"]'))
    expect(options.length).toBeGreaterThan(1)
    expect(options[0].getAttribute('aria-selected')).toBe('true')
    expect(input.getAttribute('aria-activedescendant')).toBe(options[0].id)

    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))
    await nextTick()
    expect(options[0].getAttribute('aria-selected')).toBe('false')
    expect(options[1].getAttribute('aria-selected')).toBe('true')
    expect(input.getAttribute('aria-activedescendant')).toBe(options[1].id)

    const dialog = document.body.querySelector('.command-palette') as Element
    await expectNoAxeViolations(dialog)
    wrapper.unmount()
  })

  it('CatalogProviderResults album card uses StretchedButton without nesting the download button', async () => {
    const wrapper = mount(CatalogProviderResults, {
      props: {
        query: 'radiohead',
        loading: false,
        error: null,
        response: {
          query: 'radiohead',
          providers: [{
            provider: 'qobuz',
            display_name: 'Qobuz',
            supports_download: true,
            capability_note: null,
            tracks: { page: { items: [] }, error: null },
            albums: {
              page: {
                items: [{ id: 'alb-1', title: 'OK Computer', artist: 'Radiohead', cover_url: null, track_count: 12 }],
              },
              error: null,
            },
            artists: { page: { items: [] }, error: null },
          }],
        } as never,
      },
      attachTo: document.body,
    })

    const card = wrapper.get('[data-testid="catalog-album"]')
    const stretched = card.get('button[aria-label="Open album OK Computer by Radiohead"]')
    expect(stretched.attributes('type')).toBe('button')
    await stretched.trigger('click')
    expect(wrapper.emitted('openAlbum')).toHaveLength(1)

    await expectNoAxeViolations(wrapper.element)
    wrapper.unmount()
  })

  it('FavoritesView album and artist cards use StretchedButton with zero nested-interactive violations', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_favorites_albums') {
        return [{
          id: 5,
          service_album_id: 'svc-5',
          title: 'In Rainbows',
          artist: 'Radiohead',
          upc: null,
          cover_art_url: null,
          service: 'qobuz',
          total_tracks: 10,
          release_date: '2007-10-10',
          favorited_at: '2026-01-01T00:00:00Z',
        }]
      }
      if (cmd === 'get_favorites_artists') {
        return [{
          id: 9,
          service_artist_id: 'svc-9',
          name: 'Radiohead',
          image_url: null,
          service: 'qobuz',
          favorited_at: '2026-01-01T00:00:00Z',
        }]
      }
      return []
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/favorites', component: FavoritesView },
        { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div />' } },
        { path: '/artist/:id', name: 'ArtistDetail', component: { template: '<div />' } },
      ],
    })
    await router.push('/favorites')
    await router.isReady()

    const wrapper = mount(FavoritesView, { global: { plugins: [router] }, attachTo: document.body })
    await flushPromises()
    await flushPromises()

    await wrapper.get('[data-testid="favorites-tab-albums"]').trigger('click')
    await flushPromises()

    const albumCard = wrapper.get('[data-testid="favorites-album-card"]')
    expect(albumCard.attributes('role')).toBeUndefined()
    expect(albumCard.attributes('tabindex')).toBeUndefined()
    expect(albumCard.get('button[aria-label="Open album In Rainbows"]').attributes('type')).toBe('button')

    await expectNoAxeViolations(albumCard.element)

    await wrapper.get('[data-testid="favorites-tab-artists"]').trigger('click')
    await flushPromises()

    const artistCard = wrapper.get('[data-testid="favorites-artist-card"]')
    expect(artistCard.attributes('role')).toBeUndefined()
    expect(artistCard.attributes('tabindex')).toBeUndefined()
    expect(artistCard.get('button[aria-label="Open artist Radiohead"]').attributes('type')).toBe('button')

    await expectNoAxeViolations(artistCard.element)
    wrapper.unmount()
  })

  it('ArtistDetailView album cards render as native buttons', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_artist') {
        return {
          id: 1,
          name: 'Radiohead',
          image_url: null,
          albums: [{ id: 42, title: 'Kid A', release_year: 2000, track_count: 10, declared_tracks: 10, cover_url: null }],
          top_tracks: [],
          total_tracks: 10,
          services: ['qobuz'],
        }
      }
      if (cmd === 'query_library_artist_tracks') {
        return { tracks: [], total: 0, offset: 0, limit: 50, has_more: false }
      }
      return null
    })

    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/artist/:id', name: 'ArtistDetail', component: ArtistDetailView },
        { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div />' } },
      ],
    })
    await router.push('/artist/1')
    await router.isReady()

    const wrapper = mount(ArtistDetailView, { global: { plugins: [router] }, attachTo: document.body })
    await flushPromises()
    await flushPromises()

    const albumsSection = wrapper.get('[data-testid="artist-albums"]')
    const albumBtn = albumsSection.get('button[type="button"]')
    expect(albumBtn.text()).toContain('Kid A')
    await expectNoAxeViolations(albumsSection.element)
    wrapper.unmount()
  })

  it('LyricsView waveform seek bar exposes slider ARIA attributes and seeks on ArrowLeft/ArrowRight', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_library') {
        return {
          tracks: [{
            id: 1,
            title: 'Track 1',
            artist_name: 'Artist 1',
            album_name: 'Album 1',
            duration_ms: 180000,
            lyrics_type: 'synced',
            cover_art_url: null,
          }],
          total: 1,
          offset: 0,
          limit: 500,
          has_more: false,
        }
      }
      if (cmd === 'get_lyrics') {
        return {
          id: 10,
          track_id: 1,
          content: '[00:10.00]First line\n[00:20.00]Second line',
          format: 'lrc',
          sync_level: 'line',
          source: 'lrclib',
          language: 'en',
          embedded_in_file: false,
          created_at: '2026-08-25T10:00:00Z',
        }
      }
      if (cmd === 'get_lyrics_stats') {
        return { total_tracks: 1, with_lyrics: 1, synced_lyrics: 1, embedded_lyrics: 0 }
      }
      if (cmd === 'get_lyrics_providers') return []
      if (cmd === 'get_lyrics_config') {
        return {
          id: 1, min_sync_level: 'none', preferred_language: '', storage_format: 'lrc',
          auto_fetch_on_import: false, retry_failed: false, retry_frequency: 'always',
        }
      }
      return null
    })

    const wrapper = mount(LyricsView, { attachTo: document.body })
    await flushPromises()
    await flushPromises()

    // Select track via its stretched native button
    const rowBtn = wrapper.get('button[aria-label="Select Track 1 by Artist 1"]')
    await rowBtn.trigger('click')
    await flushPromises()

    // Enter editor mode, then open sync editor (teleported to document.body)
    const editBtn = wrapper.find('button[title="Edit"]')
    expect(editBtn.exists()).toBe(true)
    await editBtn.trigger('click')
    await flushPromises()

    const openSyncBtn = wrapper.findAll('button').find(b => b.text().includes('Sync Timestamps'))
    expect(openSyncBtn).toBeDefined()
    await openSyncBtn!.trigger('click')
    await flushPromises()

    const slider = document.body.querySelector('[role="slider"][aria-label="Seek audio position"]') as HTMLElement | null
    expect(slider).not.toBeNull()
    expect(slider!.getAttribute('tabindex')).toBe('0')
    expect(slider!.getAttribute('aria-valuemin')).toBe('0')
    expect(slider!.getAttribute('aria-valuemax')).toBe('180')
    expect(slider!.getAttribute('aria-valuenow')).toBe('30')

    slider!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }))
    expect(mockSeek).toHaveBeenCalledTimes(1)
    expect(mockSeek.mock.calls[0][0]).toBeCloseTo(35, 5)

    slider!.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowLeft', bubbles: true }))
    expect(mockSeek).toHaveBeenCalledTimes(2)
    expect(mockSeek.mock.calls[1][0]).toBeCloseTo(25, 5)

    await expectNoAxeViolations(slider!)

    wrapper.unmount()
  })
})

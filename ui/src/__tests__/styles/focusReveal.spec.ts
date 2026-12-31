/**
 * Shared CSS focus-reveal utilities (.index-play-slot, .hover-reveal-overlay)
 * and keyboard reachability contracts for AlbumDetailView, PlaylistView,
 * LibraryView, and MetadataView (WCAG 2.2 SC 2.1.1 & SC 2.4.7).
 */
import { readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount, type VueWrapper } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'
import AlbumDetailView from '@/views/AlbumDetailView.vue'
import PlaylistView from '@/views/PlaylistView.vue'
import LibraryView from '@/views/LibraryView.vue'
import MetadataView from '@/views/MetadataView.vue'
import type { LibraryTrack } from '@/api/types'
import { mockInvoke, resetMocks } from '../setup'

const SRC = resolve(__dirname, '../..')
const read = (rel: string) => readFileSync(join(SRC, rel), 'utf8')

const mounted: VueWrapper[] = []

function makeRouter() {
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
  const router = makeRouter()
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

function createTestTrack(overrides: Partial<LibraryTrack> = {}): LibraryTrack {
  return {
    id: 1,
    title: 'Test Track',
    artist_name: 'Test Artist',
    artist_id: null,
    album_name: 'Test Album',
    album_id: 77,
    duration_ms: 180000,
    isrc: 'ISRC1000',
    services: 'Spotify',
    quality: 'FLAC',
    download_status: 'downloaded',
    metadata_score: 85,
    lyrics_type: 'none',
    cover_art_url: 'https://example.com/cover.jpg',
    track_number: 1,
    disc_number: 1,
    genre: 'Electronic',
    bpm: 120,
    musical_key: 'C Major',
    release_year: 2022,
    explicit: false,
    file_path: '/music/test.flac',
    musicbrainz_id: 'mbid-1',
    ...overrides,
  }
}

describe('Shared CSS focus-reveal utilities (buttons.css)', () => {
  const buttonsCss = read('styles/buttons.css')

  it('defines .index-play-slot stacking number and Play button without display: none', () => {
    expect(buttonsCss).toMatch(/\.index-play-slot\s*\{[^}]*display:\s*inline-grid;[^}]*place-items:\s*center;/s)
    expect(buttonsCss).toMatch(/\.index-play-slot__num,\s*\.index-play-slot__play\s*\{[^}]*grid-area:\s*1\s*\/\s*1;/s)
    expect(buttonsCss).toMatch(/\.index-play-slot__play\s*\{[^}]*opacity:\s*0;/s)
    expect(buttonsCss).not.toMatch(/\.index-play-slot[^{]*\{[^}]*display:\s*none/s)
  })

  it('reveals .index-play-slot__play and hides __num on hover, :focus-within, and :focus-visible', () => {
    expect(buttonsCss).toMatch(/\.group:hover\s+\.index-play-slot__num/)
    expect(buttonsCss).toMatch(/\.group:focus-within\s+\.index-play-slot__num/)
    expect(buttonsCss).toMatch(/\.index-play-slot:focus-within\s+\.index-play-slot__num/)
    expect(buttonsCss).toMatch(/\.group:hover\s+\.index-play-slot__play/)
    expect(buttonsCss).toMatch(/\.group:focus-within\s+\.index-play-slot__play/)
    expect(buttonsCss).toMatch(/\.index-play-slot:focus-within\s+\.index-play-slot__play/)
    expect(buttonsCss).toMatch(/\.index-play-slot__play:focus-visible/)
    expect(buttonsCss).toMatch(/@media\s*\(hover:\s*none\)\s*\{[^}]*\.index-play-slot__num\s*\{[^}]*opacity:\s*0;[^}]*\}[^}]*\.index-play-slot__play\s*\{[^}]*opacity:\s*1;/s)
  })

  it('defines .hover-reveal-overlay revealing opacity and scale on hover, :focus-within, and :focus-visible', () => {
    expect(buttonsCss).toMatch(/\.hover-reveal-overlay\s*\{[^}]*opacity:\s*0;/s)
    expect(buttonsCss).toMatch(/\.hover-reveal-overlay:hover,\s*\.hover-reveal-overlay:focus-within,\s*\.hover-reveal-overlay:focus-visible,\s*\.group:hover\s+\.hover-reveal-overlay\s*\{\s*opacity:\s*1;\s*\}/s)
    expect(buttonsCss).not.toMatch(/\.group:focus-within\s+\.hover-reveal-overlay/)
    expect(buttonsCss).toMatch(/\.hover-reveal-overlay__control\s*\{[^}]*transform:\s*scale\(0\.75\);/s)
    expect(buttonsCss).toMatch(/\.hover-reveal-overlay:focus-within\s+\.hover-reveal-overlay__control/)
    expect(buttonsCss).toMatch(/\.hover-reveal-overlay__control:focus-visible/)
  })

  it('preserves global :focus-visible, reduced-motion, and forced-colors rules in main.css', () => {
    const mainCss = read('styles/main.css')
    expect(mainCss).toMatch(/:focus-visible\s*\{[^}]*outline:\s*2px\s+solid\s+var\(--accent\);/s)
    expect(mainCss).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)/)
    expect(mainCss).toMatch(/@media\s*\(forced-colors:\s*active\)/)
    expect(buttonsCss).not.toMatch(/\.index-play-slot[^{]*\{[^}]*outline:\s*(?:none|0)/s)
    expect(buttonsCss).not.toMatch(/\.hover-reveal-overlay[^{]*\{[^}]*outline:\s*(?:none|0)/s)
  })
})

describe('View template and scoped style focus-reveal contracts', () => {
  it('AlbumDetailView uses .index-play-slot without hidden group-hover:flex and preserves touch rules', () => {
    const src = read('views/AlbumDetailView.vue')
    expect(src).toMatch(/class="index-play-slot\b/)
    expect(src).not.toMatch(/hidden\s+group-hover:flex/)
    expect(src).not.toMatch(/album-row__num[^"]*group-hover:hidden/)
    expect(src).toMatch(/@container\s+page-content\s*\(max-width:\s*560px\)[\s\S]*?\.album-row__play\s*\{[^}]*display:\s*inline-flex;[^}]*opacity:\s*1;/s)
    expect(src).toMatch(/@media\s*\(hover:\s*none\)[\s\S]*?\.album-row__play\s*\{[^}]*display:\s*inline-flex;[^}]*opacity:\s*1;/s)
  })

  it('PlaylistView uses .index-play-slot without hidden group-hover:block and preserves touch rules', () => {
    const src = read('views/PlaylistView.vue')
    expect(src).toMatch(/class="pl-col-index\s+index-play-slot\b/)
    expect(src).not.toMatch(/hidden\s+group-hover:block/)
    expect(src).not.toMatch(/pl-row-index[^"]*group-hover:hidden/)
    expect(src).toMatch(/@container\s+page-content\s*\(max-width:\s*560px\)[\s\S]*?\.pl-row-play\s*\{[^}]*display:\s*flex;[^}]*opacity:\s*1;/s)
    expect(src).toMatch(/@media\s*\(hover:\s*none\)[\s\S]*?\.pl-row-play\s*\{[^}]*display:\s*flex;[^}]*opacity:\s*1;/s)
  })

  it('LibraryView applies .hover-reveal-overlay scoped to .grid-tile:hover and .tile-overlay:focus-within', () => {
    const src = read('views/LibraryView.vue')
    expect(src).toMatch(/class="tile-overlay\s+hover-reveal-overlay\b/)
    expect(src).toMatch(/class="hover-reveal-overlay__control\b/)
    expect(src).not.toMatch(/tile-overlay[^"]*opacity-0/)
    expect(src).toMatch(/\.grid-tile:hover\s+\.tile-overlay,\s*\.tile-overlay:focus-within\s*\{[^}]*opacity:\s*1;/s)
    expect(src).not.toMatch(/\.grid-tile:focus-within\s+\.tile-overlay/)
  })

  it('MetadataView applies .hover-reveal-overlay and type="button" to the Change Art button', () => {
    const src = read('views/MetadataView.vue')
    expect(src).toMatch(/<button\s+type="button"\s+@click="openArtPicker"\s+class="hover-reveal-overlay\b/)
    expect(src).not.toMatch(/@click="openArtPicker"[^>]*opacity-0/)
  })
})

describe('Mounted view keyboard reachability and activation', () => {
  beforeEach(() => {
    resetMocks()
    resetLibraryTabCachesForTests()
    vi.clearAllMocks()
    document.body.innerHTML = ''
  })

  afterEach(() => {
    while (mounted.length > 0) {
      mounted.pop()?.unmount()
    }
    document.body.innerHTML = ''
  })

  it('AlbumDetailView keeps track Play buttons focusable in .index-play-slot and triggers playback', async () => {
    const played: Array<{ cmd: string; args: unknown }> = []
    mockInvoke((cmd, args) => {
      if (cmd === 'get_album') {
        return {
          id: 77,
          title: 'Discovery',
          artist_name: 'Daft Punk',
          artist_id: 9,
          release_year: 2001,
          track_count: 1,
          duration_ms: 320000,
          cover_art_url: null,
          tracks: [
            { id: 701, title: 'One More Time', duration_ms: 320000, track_number: 1, artist_name: 'Daft Punk' },
          ],
        }
      }
      if (cmd === 'player_load_track') {
        played.push({ cmd, args })
        return { seq: 1, duration_sec: 320, stream: null }
      }
      return null
    })

    const wrapper = await mountWithRouter(AlbumDetailView, '/album/77')
    const slot = wrapper.find('.index-play-slot')
    expect(slot.exists()).toBe(true)

    const num = slot.find('[data-testid="album-track-number"]')
    const playBtn = slot.find('[data-testid="album-track-play"]')
    expect(num.classes()).toContain('index-play-slot__num')
    expect(num.classes()).not.toContain('group-hover:hidden')
    expect(playBtn.classes()).toContain('index-play-slot__play')
    expect(playBtn.classes()).not.toContain('hidden')
    expect(playBtn.attributes('type')).toBe('button')

    const playEl = playBtn.element as HTMLButtonElement
    playEl.focus()
    expect(document.activeElement).toBe(playEl)

    await playBtn.trigger('click')
    await flushPromises()
    expect(played).toHaveLength(1)
  })

  it('PlaylistView keeps track Play buttons focusable in .index-play-slot and triggers playback', async () => {
    const played: Array<{ cmd: string; args: unknown }> = []
    mockInvoke((cmd, args) => {
      if (cmd === 'get_playlists') {
        return [{ id: 1, name: 'Focus Mix', track_count: 1, is_favorite: false, account_id: 1 }]
      }
      if (cmd === 'get_local_playlist_tracks') {
        return {
          tracks: [{ id: 301, title: 'Night Drive', artist_name: 'Artist', album_name: 'Album', duration_ms: 180000 }],
          total: 1,
          offset: 0,
          limit: 500,
          has_more: false,
        }
      }
      if (cmd === 'player_load_track') {
        played.push({ cmd, args })
        return { seq: 1, duration_sec: 180, stream: null }
      }
      return null
    })

    const wrapper = await mountWithRouter(PlaylistView, '/playlists')
    const playlistItem = wrapper.findAll('.playlist-item').find((el) => el.text().includes('Focus Mix'))
    expect(playlistItem).toBeDefined()
    await playlistItem!.trigger('click')
    await flushPromises()

    const slot = wrapper.find('.track-row .index-play-slot')
    expect(slot.exists()).toBe(true)
    const num = slot.find('.pl-row-index')
    const playWrap = slot.find('.pl-row-play')
    const playBtn = playWrap.find('button[aria-label="Play track"]')

    expect(num.classes()).toContain('index-play-slot__num')
    expect(playWrap.classes()).toContain('index-play-slot__play')
    expect(playWrap.classes()).not.toContain('hidden')
    expect(playBtn.exists()).toBe(true)

    const playEl = playBtn.element as HTMLButtonElement
    playEl.focus()
    expect(document.activeElement).toBe(playEl)

    await playBtn.trigger('click')
    await flushPromises()
    expect(played).toHaveLength(1)
  })

  it('LibraryView keeps StretchedButton outside .tile-overlay and exposes focusable album Play button', async () => {
    const played: Array<{ cmd: string; args: unknown }> = []
    mockInvoke((cmd, args) => {
      if (cmd === 'query_library') {
        return {
          tracks: [createTestTrack({ id: 401, title: 'Opener', album_name: 'Nightcall', album_id: 77 })],
          total: 1,
          offset: 0,
          limit: 50,
          has_more: false,
        }
      }
      if (cmd === 'player_load_track') {
        played.push({ cmd, args })
        return { seq: 1, duration_sec: 180, stream: null }
      }
      return null
    })

    const wrapper = await mountWithRouter(LibraryView, '/library')
    const gridBtn = wrapper.findAll('.view-toggle button')[1]
    expect(gridBtn).toBeDefined()
    await gridBtn.trigger('click')
    await flushPromises()

    const tile = wrapper.find('.grid-tile')
    const stretched = tile.find('.stretched-button')
    const overlay = tile.find('.tile-overlay')
    const playBtn = overlay.find('button.hover-reveal-overlay__control')

    expect(stretched.exists()).toBe(true)
    expect(overlay.classes()).toContain('hover-reveal-overlay')
    expect(overlay.element.contains(stretched.element)).toBe(false)
    expect(playBtn.exists()).toBe(true)
    expect(playBtn.attributes('type')).toBe('button')

    const playEl = playBtn.element as HTMLButtonElement
    playEl.focus()
    expect(document.activeElement).toBe(playEl)

    await playBtn.trigger('click')
    await flushPromises()
    expect(played).toHaveLength(1)
  })

  it('MetadataView renders Change Art with type="button" and .hover-reveal-overlay and opens the picker', async () => {
    mockInvoke((cmd) => {
      if (cmd === 'get_library') {
        return { tracks: [createTestTrack({ id: 1 })], total: 1, offset: 0, limit: 500, has_more: false }
      }
      if (cmd === 'get_metadata_stats') {
        return {
          total_tracks: 1,
          with_isrc: 1,
          with_musicbrainz_id: 1,
          with_album: 1,
          with_year: 1,
          with_genre: 1,
          with_art: 1,
          average_completeness: 100,
        }
      }
      if (cmd === 'get_metadata_preferences') {
        return {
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
      }
      return null
    })

    const wrapper = await mountWithRouter(MetadataView, '/metadata')
    await wrapper.find('.track-row').trigger('click')
    await flushPromises()

    const changeArtBtn = wrapper.find('.album-art-picker button.hover-reveal-overlay')
    expect(changeArtBtn.exists()).toBe(true)
    expect(changeArtBtn.attributes('type')).toBe('button')

    const btnEl = changeArtBtn.element as HTMLButtonElement
    btnEl.focus()
    expect(document.activeElement).toBe(btnEl)

    await changeArtBtn.trigger('click')
    await flushPromises()
    expect(wrapper.find('#album-art-url').exists()).toBe(true)
  })
})

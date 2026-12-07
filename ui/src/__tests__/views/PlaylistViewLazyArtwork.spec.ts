/**
 * Prueba manual 2026-11-30: con 354 playlists, abrir la vista lanzaba ~700
 * llamadas IPC a la vez (pistas de portada + detalle por playlist). Ahora solo
 * se piden para las filas visibles, con un tope de llamadas simultáneas.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mount, flushPromises } from '@vue/test-utils'
import PlaylistView from '@/views/PlaylistView.vue'
import { mockInvoke, resetMocks } from '../setup'
import { resetOnVisibleObserverForTests } from '@/directives/onVisible'

type Callback = (entries: Array<{ target: Element; isIntersecting: boolean }>) => void

class FakeIntersectionObserver {
  static instances: FakeIntersectionObserver[] = []
  observed = new Set<Element>()
  constructor(readonly callback: Callback) {
    FakeIntersectionObserver.instances.push(this)
  }
  observe(el: Element) { this.observed.add(el) }
  unobserve(el: Element) { this.observed.delete(el) }
  disconnect() { this.observed.clear() }
  takeRecords() { return [] }
}

const playlists = Array.from({ length: 30 }, (_, i) => ({
  id: i + 1,
  name: `Lista ${i + 1}`,
  track_count: 3,
  is_favorite: false,
  account_id: null,
}))

describe('PlaylistView — portadas perezosas', () => {
  let artworkCalls: number[]

  beforeEach(() => {
    resetMocks()
    FakeIntersectionObserver.instances = []
    resetOnVisibleObserverForTests()
    vi.stubGlobal('IntersectionObserver', FakeIntersectionObserver)
    artworkCalls = []
    mockInvoke(async (cmd, args: any) => {
      if (cmd === 'get_playlists') return playlists
      if (cmd === 'get_local_playlist_tracks' && args?.limit === 4) {
        artworkCalls.push(args.playlistId ?? args.playlist_id)
        return { tracks: [], total: 3, offset: 0, limit: 4, has_more: false }
      }
      return null
    })
  })

  afterEach(() => {
    resetOnVisibleObserverForTests()
    vi.unstubAllGlobals()
  })

  it('no pide portadas de filas que nadie ve', async () => {
    const wrapper = mount(PlaylistView)
    await flushPromises()
    expect(wrapper.findAll('.playlist-item').length).toBeGreaterThan(0)
    expect(artworkCalls).toHaveLength(0)
    wrapper.unmount()
  })
})

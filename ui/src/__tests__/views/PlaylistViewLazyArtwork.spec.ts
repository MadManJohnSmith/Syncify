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

function show(elements: Element[]) {
  for (const observer of FakeIntersectionObserver.instances) {
    const mine = elements.filter((el) => observer.observed.has(el))
    if (mine.length) observer.callback(mine.map((target) => ({ target, isIntersecting: true })))
  }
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
  let inFlight: number
  let maxInFlight: number

  beforeEach(() => {
    resetMocks()
    FakeIntersectionObserver.instances = []
    resetOnVisibleObserverForTests()
    vi.stubGlobal('IntersectionObserver', FakeIntersectionObserver)
    artworkCalls = []
    inFlight = 0
    maxInFlight = 0
    mockInvoke(async (cmd, args: any) => {
      if (cmd === 'get_playlists') return playlists
      if (cmd === 'get_local_playlist_tracks' && args?.limit === 4) {
        artworkCalls.push(args.playlistId ?? args.playlist_id)
        inFlight += 1
        maxInFlight = Math.max(maxInFlight, inFlight)
        // Microtareas, no setTimeout: deja solapar llamadas sin depender del reloj.
        for (let tick = 0; tick < 3; tick++) await Promise.resolve()
        inFlight -= 1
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

    // Hacer visibles solo 3 filas: se piden sus portadas y ninguna de fuera.
    const rows = wrapper.findAll('.playlist-item').filter((row) => row.text().includes('Lista')).map((row) => row.element)
    const visible = 3
    show(rows.slice(0, visible))
    for (let i = 0; i < 40; i++) await flushPromises()

    const visibleIds = playlists.slice(0, visible).map((p) => p.id)
    expect(artworkCalls).toHaveLength(visible)
    expect(new Set(artworkCalls)).toEqual(new Set(visibleIds))
    expect(artworkCalls.some((id) => !visibleIds.includes(id))).toBe(false)
    wrapper.unmount()
  })

  it('pide las visibles una sola vez y con un tope de llamadas simultáneas', async () => {
    const wrapper = mount(PlaylistView)
    await flushPromises()
    // La fila sintética «Favorites» nunca pidió portadas: solo las listas reales.
    const rows = wrapper.findAll('.playlist-item').filter((row) => row.text().includes('Lista')).map((row) => row.element)
    expect(rows.length).toBeGreaterThanOrEqual(10)

    show(rows.slice(0, 10))
    show(rows.slice(0, 10))
    for (let i = 0; i < 40; i++) await flushPromises()

    expect(artworkCalls).toHaveLength(10)
    expect(new Set(artworkCalls).size).toBe(10)
    expect(maxInFlight).toBeLessThanOrEqual(4)
    wrapper.unmount()
  })
})

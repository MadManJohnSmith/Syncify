/**
 * #602: la lista de artistas/álbumes no está en el KeepAlive acotado. Al abrir
 * un detalle se desmonta, y al volver se remonta en scrollTop 0: el usuario
 * pierde la posición. El composable de memoria de scroll la devuelve.
 *
 * Se monta un router-view real (sin KeepAlive) para que la navegación al
 * detalle desmonte la lista, igual que en la app.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { defineComponent } from 'vue'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryAlbumsView from '@/views/LibraryAlbumsView.vue'
import LibraryArtistsView from '@/views/LibraryArtistsView.vue'
import { mockInvoke, resetMocks } from '../setup'
import { resetScrollMemoryForTests } from '@/composables/useScrollMemory'
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'
import type { LibraryAlbumRow, LibraryArtistRow } from '@/api/types'

const ROW_HEIGHT = 76
const TOTAL = 200

function artistRow(id: number): LibraryArtistRow {
  return {
    artistId: id,
    name: `Artist ${id}`,
    imageUrl: null,
    trackCount: 8,
    albumCount: 3,
    collaborationCount: 1,
    accounts: [{ accountId: 1, displayName: 'A1', serviceName: 'spotify' }],
    services: [{ serviceId: 1, serviceName: 'spotify' }],
    dateAdded: '2026-01-01T00:00:00Z',
  }
}

function albumRow(id: number): LibraryAlbumRow {
  return {
    albumId: id,
    title: `Album ${id}`,
    artistName: `Artist ${id}`,
    releaseYear: 1999,
    trackCount: 10,
    downloadedCount: 4,
    queuedCount: 0,
    downloadingCount: 0,
    failedCount: 0,
    notDownloadedCount: 6,
    coverage: 0.4,
    accounts: [{ accountId: 1, displayName: 'A1', serviceName: 'spotify' }],
    services: [{ serviceId: 1, serviceName: 'spotify' }],
    dateAdded: '2026-01-01T00:00:00Z',
    coverArtUrl: null,
  }
}

const Host = defineComponent({
  template: '<router-view />',
})

function stubInvoke() {
  mockInvoke((cmd, args) => {
    const offset = Number((args?.query as { offset?: number } | undefined)?.offset ?? 0)
    if (cmd === 'query_library_albums') {
      return {
        albums: Array.from({ length: offset === 0 ? 100 : TOTAL - 100 }, (_, index) => albumRow(offset + index + 1)),
        total: TOTAL,
        offset,
        limit: 100,
        hasMore: offset === 0,
      }
    }
    if (cmd === 'query_library_artists') {
      return {
        artists: Array.from({ length: offset === 0 ? 100 : TOTAL - 100 }, (_, index) => artistRow(offset + index + 1)),
        total: TOTAL,
        offset,
        limit: 100,
        hasMore: offset === 0,
      }
    }
    if (cmd === 'get_accounts' || cmd === 'get_services') return []
    return null
  })
}

async function mountAt(path: string) {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/library/albums', name: 'LibraryAlbums', component: LibraryAlbumsView },
      { path: '/library/artists', name: 'LibraryArtists', component: LibraryArtistsView },
      { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div data-testid="album-detail" />' } },
      { path: '/artist/:id', name: 'ArtistDetail', component: { template: '<div data-testid="artist-detail" />' } },
    ],
  })
  await router.push(path)
  await router.isReady()
  const wrapper = mount(Host, { global: { plugins: [router] } })
  await flushPromises()
  await flushPromises()
  return { wrapper, router }
}

function scrollElement(wrapper: ReturnType<typeof mount>, testid: string): HTMLElement {
  const found = wrapper.find(`[data-testid="${testid}"]`)
  expect(found.exists()).toBe(true)
  const el = found.element as HTMLElement
  Object.defineProperty(el, 'scrollHeight', { value: TOTAL * ROW_HEIGHT, configurable: true })
  Object.defineProperty(el, 'clientHeight', { value: 600, configurable: true })
  return el
}

beforeEach(() => {
  resetMocks()
  resetScrollMemoryForTests()
  resetLibraryTabCachesForTests()
  document.body.innerHTML = ''
})

describe('#602 — volver del detalle conserva el scroll de las listas', () => {
  it('artistas: abre /artist/:id y vuelve a la misma fila', async () => {
    stubInvoke()
    const { wrapper, router } = await mountAt('/library/artists')
    const el = scrollElement(wrapper, 'artists-scroll')
    el.scrollTop = 1520
    el.dispatchEvent(new Event('scroll'))
    await flushPromises()

    await router.push('/artist/42')
    await flushPromises()
    expect(router.currentRoute.value.path).toBe('/artist/42')

    await router.push('/library/artists')
    await flushPromises()
    await flushPromises()

    const returned = scrollElement(wrapper, 'artists-scroll')
    expect(returned).not.toBe(el)
    expect(returned.scrollTop).toBe(1520)
  })

  it('álbumes: abre /album/:id y vuelve a la misma fila', async () => {
    stubInvoke()
    const { wrapper, router } = await mountAt('/library/albums')
    const el = scrollElement(wrapper, 'albums-scroll')
    el.scrollTop = 2280
    el.dispatchEvent(new Event('scroll'))
    await flushPromises()

    await router.push('/album/42')
    await flushPromises()
    expect(router.currentRoute.value.path).toBe('/album/42')

    await router.push('/library/albums')
    await flushPromises()
    await flushPromises()

    const returned = scrollElement(wrapper, 'albums-scroll')
    expect(returned).not.toBe(el)
    expect(returned.scrollTop).toBe(2280)
  })

  it('álbumes: no reutiliza la posición de otra consulta', async () => {
    stubInvoke()
    const { wrapper, router } = await mountAt('/library/albums?q=Jazz')
    const el = scrollElement(wrapper, 'albums-scroll')
    el.scrollTop = 1520
    el.dispatchEvent(new Event('scroll'))
    await flushPromises()

    await router.push('/album/42')
    await flushPromises()

    await router.push('/library/albums?q=Rock')
    await flushPromises()
    await flushPromises()

    const other = scrollElement(wrapper, 'albums-scroll')
    expect(other.scrollTop).toBe(0)

    await router.push('/album/43')
    await flushPromises()

    await router.push('/library/albums?q=Jazz')
    await flushPromises()
    await flushPromises()

    const returned = scrollElement(wrapper, 'albums-scroll')
    expect(returned.scrollTop).toBe(1520)
  })

  it('artistas: no reutiliza la posición de otra consulta', async () => {
    stubInvoke()
    const { wrapper, router } = await mountAt('/library/artists?q=Jazz')
    const el = scrollElement(wrapper, 'artists-scroll')
    el.scrollTop = 1520
    el.dispatchEvent(new Event('scroll'))
    await flushPromises()

    await router.push('/artist/42')
    await flushPromises()

    await router.push('/library/artists?q=Rock')
    await flushPromises()
    await flushPromises()

    const other = scrollElement(wrapper, 'artists-scroll')
    expect(other.scrollTop).toBe(0)

    await router.push('/artist/43')
    await flushPromises()

    await router.push('/library/artists?q=Jazz')
    await flushPromises()
    await flushPromises()

    const returned = scrollElement(wrapper, 'artists-scroll')
    expect(returned.scrollTop).toBe(1520)
  })
})

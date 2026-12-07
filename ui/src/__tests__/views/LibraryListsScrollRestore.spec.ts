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
import LibraryArtistsView from '@/views/LibraryArtistsView.vue'
import { mockInvoke, resetMocks } from '../setup'
import { resetScrollMemoryForTests } from '@/composables/useScrollMemory'
import type { LibraryArtistRow } from '@/api/types'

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

const Host = defineComponent({
  template: '<router-view />',
})

function stubInvoke() {
  mockInvoke((cmd, args) => {
    const offset = Number((args?.query as { offset?: number } | undefined)?.offset ?? 0)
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
      { path: '/library/artists', name: 'LibraryArtists', component: LibraryArtistsView },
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
})

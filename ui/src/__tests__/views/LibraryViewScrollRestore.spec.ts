/**
 * #602 / #603: al volver a Library desde otra vista, el contenedor de scroll
 * se reinserta desde el KeepAlive y WebKit lo deja en scrollTop 0, mientras
 * el kernel virtual conserva la posición anterior. La ventana pintada queda
 * fuera del viewport (filas «desaparecidas») y la posición se pierde.
 *
 * jsdom no reinicia el scroll al desmontar el subárbol, así que el test lo
 * hace explícitamente mientras la vista está desactivada: es el comportamiento
 * del navegador que reproduce el fallo.
 */
import { describe, it, expect, beforeEach } from 'vitest'
import { defineComponent, nextTick } from 'vue'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryView from '@/views/LibraryView.vue'
import { mockInvoke, resetMocks } from '../setup'
import { resetLibraryPageInvalidationForTests } from '@/composables/libraryCacheInvalidation'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import type { LibraryTrack } from '@/api/types'

const ROW_HEIGHT = 56
const VIEWPORT = 600
const SAVED_SCROLL = 2800
const TOTAL = 200

function createTestTrack(id: number): LibraryTrack {
  return {
    id,
    title: `Track ${id}`,
    artist_name: `Artist ${id}`,
    artist_id: null,
    album_name: `Album ${id}`,
    album_id: id,
    duration_ms: 180000,
    isrc: `TEST${id}`,
    services: 'Spotify',
    quality: '320kbps',
    download_status: 'not_downloaded',
    metadata_score: 80,
    lyrics_type: 'none',
    cover_art_url: null,
    track_number: null,
    disc_number: null,
    genre: null,
    bpm: null,
    musical_key: null,
    release_year: null,
    explicit: null,
    file_path: null,
    musicbrainz_id: null,
  }
}

const allTracks = Array.from({ length: TOTAL }, (_, index) => createTestTrack(index + 1))

function counts(total: number) {
  return {
    total,
    favorites: 0,
    downloaded: 0,
    inPlaylists: 0,
    albums: total,
    artists: total,
    byService: [],
    byAccount: [],
  }
}

const Host = defineComponent({
  components: { LibraryView },
  template: `
    <router-view v-slot="{ Component }">
      <KeepAlive :include="['LibraryView']">
        <component :is="Component" />
      </KeepAlive>
    </router-view>`,
})

async function mountWithKeepAlive() {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/library', name: 'Library', component: LibraryView },
      { path: '/dashboard', name: 'Dashboard', component: { template: '<div data-testid="dashboard" />' } },
      { path: '/album/:id', name: 'AlbumDetail', component: { template: '<div data-testid="album" />' } },
    ],
  })
  await router.push('/library')
  await router.isReady()
  const wrapper = mount(Host, { global: { plugins: [router] } })
  await flushPromises()
  await flushPromises()
  return { wrapper, router }
}

function listScroller(wrapper: ReturnType<typeof mount>): HTMLElement {
  const scroller = wrapper.find('.custom-scrollbar[style*="contain: strict"]')
  expect(scroller.exists()).toBe(true)
  const el = scroller.element as HTMLElement
  Object.defineProperty(el, 'scrollHeight', { value: TOTAL * ROW_HEIGHT, configurable: true })
  Object.defineProperty(el, 'clientHeight', { value: VIEWPORT, configurable: true })
  Object.defineProperty(el, 'scrollTop', { value: 0, writable: true, configurable: true })
  return el
}

async function scrollTo(el: HTMLElement, top: number): Promise<void> {
  el.scrollTop = top
  el.dispatchEvent(new Event('scroll'))
  await nextTick()
}

/** Lo que hace WebKit al desmontar el subárbol de un KeepAlive. */
function forgetBrowserScroll(el: HTMLElement): void {
  el.scrollTop = 0
}

beforeEach(() => {
  resetMocks()
  resetLibraryPageInvalidationForTests()
  mockInvoke((cmd, args) => {
    if (cmd === 'query_library') {
      const query = (args?.query ?? {}) as { offset?: number; limit?: number }
      const offset = Number(query.offset ?? 0)
      const limit = Number(query.limit ?? 100)
      const page = allTracks.slice(offset, offset + limit)
      return {
        tracks: page,
        total: TOTAL,
        offset,
        limit,
        has_more: offset + page.length < TOTAL,
      }
    }
    if (cmd === 'query_library_counts') return counts(TOTAL)
    if (cmd === 'get_queue_stats') {
      return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
    }
    if (cmd === 'get_worker_status') {
      return { running: false, paused: false, active_downloads: 0, max_concurrent: 3 }
    }
    return null
  })
})

describe('LibraryView — conserva el scroll al volver (KeepAlive)', () => {
  it('#602: volver de un álbum restaura el scrollTop y la misma ventana de filas', async () => {
    const { wrapper, router } = await mountWithKeepAlive()
    const el = listScroller(wrapper)
    await scrollTo(el, SAVED_SCROLL)

    const firstRowBefore = wrapper.find('.track-row').attributes('data-track-id')
    expect(firstRowBefore).toBe('41') // floor(2800/56) - 10 de overscan, +1 de id

    await router.push('/album/1')
    await flushPromises()
    expect(router.currentRoute.value.path).toBe('/album/1')
    forgetBrowserScroll(el)

    await router.push('/library')
    await flushPromises()
    await nextTick()

    // El KeepAlive reinserta el MISMO nodo: la posición vive en el DOM y el
    // composable la conserva; hay que devolvérsela al contenedor.
    const fresh = wrapper.find('.custom-scrollbar[style*="contain: strict"]')
    expect(fresh.element).toBe(el)
    expect(el.scrollTop).toBe(SAVED_SCROLL)
    expect(wrapper.find('.track-row').attributes('data-track-id')).toBe(firstRowBefore)
  })

  it('#603: recuperar el foco con el contenedor a 0 realinea la ventana virtual', async () => {
    const { wrapper } = await mountWithKeepAlive()
    const el = listScroller(wrapper)
    await scrollTo(el, SAVED_SCROLL)
    const firstRowBefore = wrapper.find('.track-row').attributes('data-track-id')

    // El webview vuelve del segundo plano con el contenedor a 0 y sin emitir
    // scroll; el kernel sigue en 2800 y pintaría filas fuera del viewport.
    forgetBrowserScroll(el)
    window.dispatchEvent(new Event('focus'))
    await nextTick()

    expect(el.scrollTop).toBe(SAVED_SCROLL)
    expect(wrapper.find('.track-row').attributes('data-track-id')).toBe(firstRowBefore)
  })

  it('#603: volver de otra ventana con una invalidación no deja la lista sin filas en el viewport', async () => {
    const { wrapper, router } = await mountWithKeepAlive()
    const el = listScroller(wrapper)
    await scrollTo(el, SAVED_SCROLL)

    await router.push('/dashboard')
    await flushPromises()
    expect(router.currentRoute.value.path).toBe('/dashboard')
    forgetBrowserScroll(el)

    // Una mutación mientras Library está oculta: onActivated recarga la
    // primera página. La recarga no debe dejar el contenedor en 0 mientras la
    // ventana virtual sigue apuntando al índice 40 (filas fuera del viewport).
    await useEventBus().emit(TauriEvents.LIBRARY_UPDATED, {})

    await router.push('/library')
    await flushPromises()
    await nextTick()

    expect(wrapper.find('.custom-scrollbar[style*="contain: strict"]').element).toBe(el)
    expect(el.scrollTop).toBe(SAVED_SCROLL)
    expect(wrapper.findAll('.track-row').length).toBeGreaterThan(0)
  })
})

describe('LibraryView — el scroll propio de grid y grupos también se restaura (#609-C)', () => {
  /** Contenedor de grid con métricas de scroll, como hace listScroller. */
  function gridScroller(wrapper: ReturnType<typeof mount>): HTMLElement {
    const scroller = wrapper.find('[data-testid="library-grid"]')
    expect(scroller.exists()).toBe(true)
    const el = scroller.element as HTMLElement
    Object.defineProperty(el, 'scrollHeight', { value: 40 * 286, configurable: true })
    Object.defineProperty(el, 'clientHeight', { value: 600, configurable: true })
    Object.defineProperty(el, 'scrollTop', { value: 0, writable: true, configurable: true })
    return el
  }

  function groupScroller(wrapper: ReturnType<typeof mount>): HTMLElement {
    const scroller = wrapper.find('[data-testid="library-groups"]')
    expect(scroller.exists()).toBe(true)
    const el = scroller.element as HTMLElement
    Object.defineProperty(el, 'scrollHeight', { value: TOTAL * 64, configurable: true })
    Object.defineProperty(el, 'clientHeight', { value: 600, configurable: true })
    Object.defineProperty(el, 'scrollTop', { value: 0, writable: true, configurable: true })
    return el
  }

  async function scrollTo(el: HTMLElement, top: number): Promise<void> {
    el.scrollTop = top
    el.dispatchEvent(new Event('scroll'))
    await nextTick()
  }

  it('grid: volver de un álbum restaura el scrollTop del grid', async () => {
    const { wrapper, router } = await mountWithKeepAlive()
    await wrapper.findAll('.view-toggle button')[1].trigger('click')
    await flushPromises()

    const el = gridScroller(wrapper)
    await scrollTo(el, 1144)
    const firstTileBefore = wrapper.find('.grid-tile').attributes('title') ?? wrapper.find('.grid-tile h4').text()

    await router.push('/album/1')
    await flushPromises()
    forgetBrowserScroll(el)

    await router.push('/library')
    await flushPromises()
    await nextTick()

    const fresh = wrapper.find('[data-testid="library-grid"]')
    expect(fresh.exists()).toBe(true)
    expect((fresh.element as HTMLElement).scrollTop).toBe(1144)
    const firstTileAfter = wrapper.find('.grid-tile').attributes('title') ?? wrapper.find('.grid-tile h4').text()
    expect(firstTileAfter).toBe(firstTileBefore)
    wrapper.unmount()
  })

  it('grupos: recuperar el foco con el contenedor a 0 realinea la ventana del grupo', async () => {
    const { wrapper } = await mountWithKeepAlive()
    // El vm del wrapper es el Host (router-view + KeepAlive): groupBy vive en
    // el vm de LibraryView.
    const libraryVm = wrapper.findComponent(LibraryView).vm as unknown as { groupBy: string }
    libraryVm.groupBy = 'artist'
    await flushPromises()

    const el = groupScroller(wrapper)
    await scrollTo(el, 640)
    const firstHeaderBefore = wrapper.find('.group-header').text()

    forgetBrowserScroll(el)
    window.dispatchEvent(new Event('focus'))
    await nextTick()

    expect(el.scrollTop).toBe(640)
    expect(wrapper.find('.group-header').text()).toBe(firstHeaderBefore)
    wrapper.unmount()
  })
})

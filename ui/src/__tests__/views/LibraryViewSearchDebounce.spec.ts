/**
 * #656 (2): la búsqueda diferida de la pestaña de pistas sobrevivía a la
 * navegación. Con KeepAlive, `onDeactivated` no cancelaba el debounce de 250 ms:
 * escribir y cambiar a Albums antes de que venciera reescribía la URL de Albums
 * con los parámetros de Tracks y lanzaba una consulta en la sombra.
 *
 * El texto no se pierde: al volver, la vista aplica la búsqueda pendiente.
 */
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { defineComponent, nextTick } from 'vue'
import { mount, flushPromises } from '@vue/test-utils'
import { createRouter, createMemoryHistory } from 'vue-router'
import LibraryView from '@/views/LibraryView.vue'
import { mockInvoke, resetMocks } from '../setup'
import { resetLibraryPageInvalidationForTests } from '@/composables/libraryCacheInvalidation'

const Host = defineComponent({
  components: { LibraryView },
  template: `
    <router-view v-slot="{ Component }">
      <KeepAlive :include="['LibraryView']">
        <component :is="Component" />
      </KeepAlive>
    </router-view>`,
})

let queriedTexts: Array<string | null> = []

beforeEach(() => {
  resetMocks()
  resetLibraryPageInvalidationForTests()
  queriedTexts = []
  mockInvoke((cmd, args) => {
    if (cmd === 'query_library') {
      const query = (args?.query ?? {}) as { offset?: number; limit?: number; text?: string | null }
      queriedTexts.push(query.text ?? null)
      return { tracks: [], total: 0, offset: Number(query.offset ?? 0), limit: 100, has_more: false }
    }
    if (cmd === 'query_library_counts') {
      return { total: 0, favorites: 0, downloaded: 0, inPlaylists: 0, albums: 0, artists: 0, byService: [], byAccount: [] }
    }
    if (cmd === 'get_queue_stats') {
      return { total: 0, queued: 0, downloading: 0, completed: 0, failed: 0, paused: 0 }
    }
    if (cmd === 'get_worker_status') {
      return { running: false, paused: false, active_downloads: 0, max_concurrent: 3 }
    }
    return null
  })
})

afterEach(() => {
  vi.useRealTimers()
})

async function settle(): Promise<void> {
  await flushPromises()
  await nextTick()
  await flushPromises()
}

describe('LibraryView — búsqueda diferida y KeepAlive (#656)', () => {
  it('cambiar de pestaña antes del debounce no reescribe la URL ajena ni consulta en la sombra', async () => {
    const router = createRouter({
      history: createMemoryHistory(),
      routes: [
        { path: '/library', name: 'Library', component: LibraryView },
        { path: '/library/albums', name: 'LibraryAlbums', component: { template: '<div data-testid="albums" />' } },
      ],
    })
    await router.push('/library')
    await router.isReady()
    const wrapper = mount(Host, { global: { plugins: [router] } })
    await settle()

    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    await wrapper.find('input[placeholder^="Filter by title"]').setValue('nightfall')
    await router.push({ path: '/library/albums', query: { sort: 'title' } })
    await settle()
    const queriesBefore = queriedTexts.length

    await vi.advanceTimersByTimeAsync(300)
    await settle()

    expect(router.currentRoute.value.path).toBe('/library/albums')
    expect(router.currentRoute.value.query).toEqual({ sort: 'title' })
    expect(queriedTexts.slice(queriesBefore)).not.toContain('nightfall')

    // Al volver, la búsqueda pendiente se aplica: el texto tecleado no se pierde.
    await router.push('/library')
    await settle()
    await vi.advanceTimersByTimeAsync(300)
    await settle()

    expect(queriedTexts).toContain('nightfall')
    expect(router.currentRoute.value.path).toBe('/library')
    expect(router.currentRoute.value.query.q).toBe('nightfall')
  })
})

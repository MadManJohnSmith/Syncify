import { beforeEach, describe, expect, it, vi } from 'vitest'
import { defineComponent, h, KeepAlive, ref } from 'vue'
import { flushPromises, mount } from '@vue/test-utils'
import { createMemoryHistory, createRouter } from 'vue-router'
import {
  accountLabel,
  serviceLabel,
  usePagedLibraryCollection,
  type PagedLibraryCollectionReturn,
} from '@/composables/usePagedLibraryCollection'
import { pageQueryKey, usePagedQueryCache, type PagedQuery } from '@/composables/usePagedQueryCache'
import { invalidateLibraryPages } from '@/composables/libraryCacheInvalidation'
import { resetLibraryTabCachesForTests } from '@/composables/libraryTabCaches'
import { resetScrollMemoryForTests } from '@/composables/useScrollMemory'
import { mockInvoke, resetMocks } from '../setup'

type TestSort = 'dateAdded' | 'title' | 'artist'

interface TestItem {
  id: number
  label: string
}

interface TestQuery extends PagedQuery {
  text: string | null
  accountIds: number[]
  serviceIds: number[]
  tag: string
  sort: TestSort
  direction: 'asc' | 'desc'
  limit: number
}

interface TestPage {
  rows: TestItem[]
  total: number
  hasMore: boolean
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason?: unknown) => void
  const promise = new Promise<T>((res, rej) => {
    resolve = res
    reject = rej
  })
  return { promise, resolve, reject }
}

function makeHarness(options: {
  fetchPage: (query: TestQuery) => Promise<TestPage>
  withExtraFilter?: boolean
}) {
  const pages = usePagedQueryCache<TestQuery, TestPage>({
    keyOf: pageQueryKey,
    fetchPage: options.fetchPage,
  })

  let exposed!: PagedLibraryCollectionReturn<TestItem, TestSort>
  let tagRef = ref('')

  const CollectionComp = defineComponent({
    name: 'TestPagedCollection',
    setup() {
      tagRef = ref('')
      exposed = usePagedLibraryCollection<TestQuery, TestPage, TestItem, TestSort>({
        routePath: '/library/test',
        allowedSorts: ['dateAdded', 'title', 'artist'],
        defaultSort: 'dateAdded',
        defaultDirection: 'desc',
        pages,
        buildQuery: ({ text, accountId, serviceId, sort, direction, offset, limit }) => ({
          text,
          accountIds: accountId === null ? [] : [accountId],
          serviceIds: serviceId === null ? [] : [serviceId],
          tag: options.withExtraFilter ? tagRef.value : '',
          sort,
          direction,
          offset,
          limit,
        }),
        extractItems: (page) => page.rows,
        viewModeScope: 'library:test',
        densityRowHeight: { cozy: 76, compact: 58 },
        ...(options.withExtraFilter
          ? {
              extraFilters: [tagRef],
              resetExtraFilters: () => {
                tagRef.value = ''
              },
            }
          : {}),
      })
      return {
        containerRef: exposed.containerRef,
        handleScroll: exposed.handleScroll,
        totalVirtualHeight: exposed.totalVirtualHeight,
      }
    },
    render() {
      return h(
        'div',
        {
          ref: 'containerRef',
          'data-testid': 'test-scroll',
          onScroll: this.handleScroll,
        },
        [h('div', { style: { height: `${this.totalVirtualHeight}px` } })],
      )
    },
  })

  return {
    pages,
    CollectionComp,
    getState: () => exposed,
    getTag: () => tagRef,
  }
}

async function mountWithRouter(
  CollectionComp: ReturnType<typeof defineComponent>,
  options: {
    initialPath?: string
    keepAlive?: boolean
  } = {},
) {
  const router = createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: '/library/test', name: 'TestCollection', component: CollectionComp },
      { path: '/other', name: 'Other', component: { template: '<div data-testid="other-view" />' } },
    ],
  })
  await router.push(options.initialPath ?? '/library/test')
  await router.isReady()

  const Host = defineComponent({
    setup() {
      return () =>
        h(
          'div',
          {},
          options.keepAlive
            ? [
                h(
                  KeepAlive,
                  null,
                  {
                    default: () =>
                      router.currentRoute.value.path === '/library/test'
                        ? h(CollectionComp)
                        : h('div', { 'data-testid': 'other-view' }),
                  },
                ),
              ]
            : [h(CollectionComp)],
        )
    },
  })

  const wrapper = mount(Host, { global: { plugins: [router] } })
  await flushPromises()
  await flushPromises()
  return { wrapper, router }
}

describe('usePagedLibraryCollection', () => {
  beforeEach(() => {
    localStorage.clear()
    resetMocks()
    resetLibraryTabCachesForTests()
    resetScrollMemoryForTests()
    mockInvoke((cmd) => {
      if (cmd === 'get_accounts' || cmd === 'get_services') return []
      return null
    })
  })

  it('peeks cached page on mount without calling fetchPage again', async () => {
    const fetchPage = vi.fn(async (): Promise<TestPage> => ({
      rows: [{ id: 1, label: 'Alpha' }],
      total: 1,
      hasMore: false,
    }))
    const harness = makeHarness({ fetchPage })

    // Prime the shared paged cache before mounting.
    await harness.pages.load({
      text: null,
      accountIds: [],
      serviceIds: [],
      tag: '',
      sort: 'dateAdded',
      direction: 'desc',
      offset: 0,
      limit: 100,
    })
    expect(fetchPage).toHaveBeenCalledTimes(1)

    await mountWithRouter(harness.CollectionComp)
    const state = harness.getState()

    expect(fetchPage).toHaveBeenCalledTimes(1)
    expect(state.loading.value).toBe(false)
    expect(state.items.value).toEqual([{ id: 1, label: 'Alpha' }])
    expect(state.total.value).toBe(1)
    expect(state.hasMore.value).toBe(false)
  })

  it('defers invalidation reload while deactivated and performs a silent reload on activation', async () => {
    let version = 1
    const fetchPage = vi.fn(async (): Promise<TestPage> => ({
      rows: [{ id: version, label: `Version ${version}` }],
      total: 1,
      hasMore: false,
    }))
    const harness = makeHarness({ fetchPage })

    const { router } = await mountWithRouter(harness.CollectionComp, { keepAlive: true })
    const state = harness.getState()
    expect(fetchPage).toHaveBeenCalledTimes(1)
    expect(state.items.value).toEqual([{ id: 1, label: 'Version 1' }])

    // Navigate away so KeepAlive deactivates the view.
    await router.push('/other')
    await flushPromises()

    version = 2
    vi.useFakeTimers()
    try {
      invalidateLibraryPages('sync')
      await vi.advanceTimersByTimeAsync(500)
    } finally {
      vi.useRealTimers()
    }
    // Must not reload while inactive.
    expect(fetchPage).toHaveBeenCalledTimes(1)

    // Returning to the tab triggers a silent reload with fresh data.
    await router.push('/library/test')
    await flushPromises()
    await flushPromises()

    expect(fetchPage).toHaveBeenCalledTimes(2)
    expect(state.loading.value).toBe(false)
    expect(state.items.value).toEqual([{ id: 2, label: 'Version 2' }])
  })

  it('reconciles route query on activation and normalizes invalid sort keys', async () => {
    const queries: TestQuery[] = []
    const fetchPage = vi.fn(async (query: TestQuery): Promise<TestPage> => {
      queries.push(query)
      return { rows: [{ id: 1, label: query.text ?? 'all' }], total: 1, hasMore: false }
    })
    const harness = makeHarness({ fetchPage })

    const { router } = await mountWithRouter(harness.CollectionComp, { keepAlive: true })
    const state = harness.getState()
    expect(queries).toHaveLength(1)

    await router.push('/other')
    await flushPromises()

    // Return with a new search term, an invalid sort key, and asc direction.
    await router.push({ path: '/library/test', query: { q: '  jazz  ', sort: 'invalid', dir: 'asc' } })
    await flushPromises()
    await flushPromises()

    // Only one reload for the activation reconciliation (filter watcher suppressed).
    expect(queries).toHaveLength(2)
    expect(state.text.value).toBe('  jazz  ')
    expect(state.appliedText.value).toBe('jazz')
    expect(state.sort.value).toBe('dateAdded')
    expect(state.direction.value).toBe('asc')
    expect(queries[1]).toMatchObject({ text: 'jazz', sort: 'dateAdded', direction: 'asc' })
    expect(router.currentRoute.value.query).toEqual({ q: 'jazz', dir: 'asc' })
  })

  it('counts, propagates, and clears extra filters alongside shared filters', async () => {
    const queries: TestQuery[] = []
    const fetchPage = vi.fn(async (query: TestQuery): Promise<TestPage> => {
      queries.push(query)
      return { rows: [], total: 0, hasMore: false }
    })
    const harness = makeHarness({ fetchPage, withExtraFilter: true })

    await mountWithRouter(harness.CollectionComp)
    const state = harness.getState()
    const tag = harness.getTag()

    expect(state.activeFilterCount.value).toBe(0)
    expect(state.hasActiveFilter.value).toBe(false)

    state.accountId.value = 7
    await flushPromises()
    tag.value = 'complete'
    await flushPromises()

    expect(state.activeFilterCount.value).toBe(2)
    expect(state.hasActiveFilter.value).toBe(true)
    expect(queries[queries.length - 1]).toMatchObject({
      accountIds: [7],
      tag: 'complete',
    })

    // clearFilters resets dropdowns + extra filters without touching text.
    state.appliedText.value = 'miles'
    await flushPromises()
    state.clearFilters()
    await flushPromises()

    expect(state.accountId.value).toBeNull()
    expect(tag.value).toBe('')
    expect(state.activeFilterCount.value).toBe(0)
    expect(state.hasActiveFilter.value).toBe(true)

    // clearAllFilters also cancels pending text debounce and resets text.
    vi.useFakeTimers()
    try {
      state.text.value = 'coltrane'
      await flushPromises()
      state.clearAllFilters()
      await vi.advanceTimersByTimeAsync(300)
    } finally {
      vi.useRealTimers()
    }
    await flushPromises()

    expect(state.text.value).toBe('')
    expect(state.appliedText.value).toBe('')
    expect(state.hasActiveFilter.value).toBe(false)
    // Pending debounce for 'coltrane' was cancelled and reset hits the cached initial page.
    expect(queries.some((query) => query.text === 'coltrane')).toBe(false)
    expect(harness.pages.stats.cacheHits).toBeGreaterThan(0)
  })

  it('discards stale responses when a newer request supersedes an older one', async () => {
    const first = deferred<TestPage>()
    const second = deferred<TestPage>()
    let call = 0
    const fetchPage = vi.fn(async (): Promise<TestPage> => {
      call++
      return call === 1 ? first.promise : second.promise
    })
    const harness = makeHarness({ fetchPage })

    await mountWithRouter(harness.CollectionComp)
    const state = harness.getState()

    // Trigger a second request while the first is still in flight.
    state.sort.value = 'title'
    await flushPromises()
    expect(fetchPage).toHaveBeenCalledTimes(2)

    // Resolve the second request first, then the stale first request.
    second.resolve({ rows: [{ id: 2, label: 'Fresh' }], total: 1, hasMore: false })
    await flushPromises()
    expect(state.items.value).toEqual([{ id: 2, label: 'Fresh' }])

    first.resolve({ rows: [{ id: 1, label: 'Stale' }], total: 1, hasMore: false })
    await flushPromises()
    expect(state.items.value).toEqual([{ id: 2, label: 'Fresh' }])
    expect(state.loading.value).toBe(false)
  })

  it('discards in-flight responses invalidated by a generation bump', async () => {
    const first = deferred<TestPage>()
    const fetchPage = vi.fn(async (): Promise<TestPage> => first.promise)
    const harness = makeHarness({ fetchPage })

    await mountWithRouter(harness.CollectionComp)
    const state = harness.getState()

    // Invalidate cache while the first request is in flight.
    harness.pages.invalidate()
    first.resolve({ rows: [{ id: 99, label: 'Pre-invalidation' }], total: 1, hasMore: false })
    await flushPromises()

    expect(state.items.value).toEqual([])
  })

  it('formats account and service labels consistently', () => {
    const baseAccount = {
      service_id: 1,
      email: null,
      is_active: true,
      last_synced: null,
      created_at: '2026-01-01T00:00:00Z',
    }
    expect(
      accountLabel({
        ...baseAccount,
        id: 1,
        display_name: 'Personal',
        service_name: 'spotify',
      }),
    ).toBe('Personal')
    expect(
      accountLabel({
        ...baseAccount,
        id: 2,
        display_name: null,
        service_name: 'qobuz',
      }),
    ).toBe('qobuz')
    expect(
      accountLabel({
        ...baseAccount,
        id: 3,
        display_name: null,
        service_name: '',
      }),
    ).toBe('Account 3')

    expect(
      serviceLabel({
        id: 1,
        name: 'tidal',
        display_name: 'TIDAL',
        supports_download: 1,
        max_quality: null,
      }),
    ).toBe('TIDAL')
    expect(
      serviceLabel({
        id: 2,
        name: 'spotify',
        supports_download: 0,
        max_quality: null,
      }),
    ).toBe('spotify')
  })
})

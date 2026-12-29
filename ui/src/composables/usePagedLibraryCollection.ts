import { computed, nextTick, onActivated, onDeactivated, onMounted, onUnmounted, ref, watch } from 'vue'
import type { ComputedRef, Ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import type { Account, Service, SortDirection } from '@/api/types'
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation'
import { getSharedAccounts, getSharedServices } from '@/composables/libraryTabCaches'
import { formatActionError } from '@/composables/useActionError'
import { useDensity } from '@/composables/useDensity'
import { useLibraryCacheInvalidation } from '@/composables/useLibraryCacheInvalidation'
import { pageQueryKey, type PagedQuery, type PagedQueryCache } from '@/composables/usePagedQueryCache'
import { useScrollMemory } from '@/composables/useScrollMemory'
import { chunkRows, useGridColumns, useViewMode, type ViewMode } from '@/composables/useViewMode'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import type { DensityMode } from '@/design/system'

const PAGE_SIZE = 100
const OVERSCAN = 8
const SCROLL_THROTTLE_MS = 120
const END_OF_LIST_FOOTER_PX = 48
const TEXT_DEBOUNCE_MS = 250
const RELOAD_DEBOUNCE_MS = 350
const GRID_MIN_CARD_PX = 210

export interface PagedCollectionPage {
  total: number
  hasMore: boolean
}

export interface PagedLibraryCollectionQueryContext<TSort extends string> {
  text: string | null
  accountId: number | null
  serviceId: number | null
  sort: TSort
  direction: SortDirection
  offset: number
  limit: number
}

export interface PagedLibraryCollectionOptions<
  TQuery extends PagedQuery,
  TPage extends PagedCollectionPage,
  TItem,
  TSort extends string,
> {
  routePath: string
  allowedSorts: readonly TSort[]
  defaultSort: TSort
  defaultDirection: SortDirection
  pages: PagedQueryCache<TQuery, TPage>
  buildQuery: (ctx: PagedLibraryCollectionQueryContext<TSort>) => TQuery
  extractItems: (page: TPage) => TItem[]
  viewModeScope: string
  densityRowHeight: Record<DensityMode, number>
  gridRowHeight?: (row: TItem[], density: DensityMode) => number
  gridRowHeights?: Record<DensityMode, number>
  gridMinCardPx?: number
  extraFilters?: readonly Ref<unknown>[]
  resetExtraFilters?: () => void
}

export interface PagedLibraryCollectionReturn<TItem, TSort extends string> {
  items: Ref<TItem[]>
  total: Ref<number>
  hasMore: Ref<boolean>
  loading: Ref<boolean>
  loadingMore: Ref<boolean>
  error: Ref<string | null>
  accounts: Ref<Account[]>
  services: Ref<Service[]>
  isEmpty: ComputedRef<boolean>
  text: Ref<string>
  appliedText: Ref<string>
  accountId: Ref<number | null>
  serviceId: Ref<number | null>
  sort: Ref<TSort>
  direction: Ref<SortDirection>
  density: Ref<DensityMode>
  rowHeight: ComputedRef<number>
  containerRef: Ref<HTMLElement | null>
  totalVirtualHeight: ComputedRef<number>
  virtualOffsetY: ComputedRef<number>
  visibleRows: ComputedRef<TItem[][]>
  visibleItems: ComputedRef<TItem[]>
  columns: Ref<number>
  viewMode: Ref<ViewMode>
  handleScroll: (event: Event) => void
  resetVirtualScroll: () => void
  loadPage: (refresh: boolean, options?: { silent?: boolean }) => Promise<void>
  loadMore: () => void
  reload: (options?: { silent?: boolean }) => void
  activeFilterCount: ComputedRef<number>
  hasActiveFilter: ComputedRef<boolean>
  clearFilters: () => void
  clearAllFilters: () => void
  accountLabel: (account: Account) => string
  serviceLabel: (service: Service) => string
}

export function accountLabel(account: Account): string {
  return account.display_name || account.service_name || `Account ${account.id}`
}

export function serviceLabel(service: Service): string {
  return service.display_name || service.name
}

export function firstQueryValue(value: unknown): string {
  if (Array.isArray(value)) {
    return typeof value[0] === 'string' ? value[0] : ''
  }
  return typeof value === 'string' ? value : ''
}

export function usePagedLibraryCollection<
  TQuery extends PagedQuery,
  TPage extends PagedCollectionPage,
  TItem,
  TSort extends string,
>(
  options: PagedLibraryCollectionOptions<TQuery, TPage, TItem, TSort>,
): PagedLibraryCollectionReturn<TItem, TSort> {
  const {
    routePath,
    allowedSorts,
    defaultSort,
    defaultDirection,
    pages,
    buildQuery: buildQueryFromContext,
    extractItems,
    viewModeScope,
    densityRowHeight,
    gridRowHeight,
    gridRowHeights,
    gridMinCardPx = GRID_MIN_CARD_PX,
    extraFilters = [],
    resetExtraFilters,
  } = options

  const route = useRoute()
  const router = useRouter()

  function initialSort(): TSort {
    const raw = firstQueryValue(route?.query?.sort)
    return allowedSorts.includes(raw as TSort) ? (raw as TSort) : defaultSort
  }

  function parseDirection(raw: string): SortDirection {
    if (raw === 'asc' || raw === 'desc') return raw
    return defaultDirection
  }

  const items = ref<TItem[]>([]) as Ref<TItem[]>
  const total = ref(0)
  const hasMore = ref(false)
  const loading = ref(true)
  const loadingMore = ref(false)
  const error = ref<string | null>(null)
  const accounts = ref<Account[]>([])
  const services = ref<Service[]>([])

  const text = ref(firstQueryValue(route?.query?.q))
  const appliedText = ref(text.value.trim())
  const accountId = ref<number | null>(null)
  const serviceId = ref<number | null>(null)
  const sort = ref(initialSort()) as Ref<TSort>
  const direction = ref<SortDirection>(parseDirection(firstQueryValue(route?.query?.dir)))

  function buildQuery(offset: number): TQuery {
    return buildQueryFromContext({
      text: appliedText.value || null,
      accountId: accountId.value,
      serviceId: serviceId.value,
      sort: sort.value,
      direction: direction.value,
      offset,
      limit: PAGE_SIZE,
    })
  }

  const { density } = useDensity()
  const viewMode = useViewMode(viewModeScope)
  const columns = ref(1)
  const rowHeight = computed(() =>
    !gridRowHeight && gridRowHeights && viewMode.value === 'grid'
      ? gridRowHeights[density.value]
      : densityRowHeight[density.value],
  )

  useLibraryCacheInvalidation()

  let isActive = true
  let dirtyWhileInactive = false
  let lastSyncedFilterKey = ''
  let suppressFilterWatch = false
  let requestSeq = 0

  function currentFilterKey(): string {
    return JSON.stringify([
      appliedText.value,
      accountId.value,
      serviceId.value,
      ...extraFilters.map((filter) => filter.value),
      sort.value,
      direction.value,
    ])
  }

  async function loadPage(refresh: boolean, loadOptions?: { silent?: boolean }): Promise<void> {
    const seq = ++requestSeq
    const offset = refresh ? 0 : items.value.length
    if (refresh) {
      if (!loadOptions?.silent) loading.value = true
      error.value = null
    } else {
      loadingMore.value = true
    }

    try {
      const result = await pages.load(buildQuery(offset))
      if (seq !== requestSeq) return
      // Una invalidación en vuelo no se pinta: el evento ya programó la recarga.
      if (result.generation !== pages.generation.value) return
      const nextItems = extractItems(result.page)
      items.value = refresh ? nextItems : items.value.concat(nextItems)
      total.value = result.page.total
      hasMore.value = result.page.hasMore
      lastSyncedFilterKey = currentFilterKey()
    } catch (e) {
      if (seq !== requestSeq) return
      error.value = formatActionError(e)
    } finally {
      if (seq === requestSeq) {
        loading.value = false
        loadingMore.value = false
      }
    }
  }

  function loadMore(): void {
    if (!hasMore.value || loading.value || loadingMore.value) return
    void loadPage(false)
  }

  function reload(reloadOptions?: { silent?: boolean }): void {
    if (!reloadOptions?.silent) resetVirtualScroll()
    void loadPage(true, reloadOptions)
  }

  let reloadTimer: ReturnType<typeof setTimeout> | null = null
  function scheduleReload(): void {
    if (!isActive) {
      dirtyWhileInactive = true
      return
    }
    if (reloadTimer) clearTimeout(reloadTimer)
    reloadTimer = setTimeout(() => {
      reloadTimer = null
      reload()
    }, RELOAD_DEBOUNCE_MS)
  }

  const offLibraryInvalidated = onLibraryPagesInvalidated(() => {
    pages.invalidate()
    scheduleReload()
  })

  onUnmounted(() => {
    isActive = false
    offLibraryInvalidated()
    if (reloadTimer) {
      clearTimeout(reloadTimer)
      reloadTimer = null
    }
    if (textTimer) {
      clearTimeout(textTimer)
      textTimer = null
    }
  })

  /** Texto y orden comparten URL con la pestaña de pistas (L03). Los filtros
   * específicos de la vista no se escriben en la URL. */
  function syncUrl(): void {
    if (!route || !isActive || route.path !== routePath) return
    const query: Record<string, string> = {}
    if (appliedText.value) query.q = appliedText.value
    if (sort.value !== defaultSort) query.sort = sort.value
    if (direction.value !== defaultDirection) query.dir = direction.value
    void router.replace({ path: route.path, query })
  }

  let textTimer: ReturnType<typeof setTimeout> | null = null
  watch(text, (value) => {
    if (suppressFilterWatch) return
    if (textTimer) clearTimeout(textTimer)
    textTimer = setTimeout(() => {
      textTimer = null
      appliedText.value = value.trim()
    }, TEXT_DEBOUNCE_MS)
  })

  watch([appliedText, accountId, serviceId, ...extraFilters, sort, direction], () => {
    if (suppressFilterWatch || !isActive) return
    syncUrl()
    forgetScrollPosition()
    reload()
  })

  const rows = computed(() => chunkRows(items.value, columns.value))

  const {
    containerRef,
    totalHeight: totalVirtualHeight,
    offsetY: virtualOffsetY,
    visibleItems: visibleRows,
    handleScroll,
    reset: resetVirtualScroll,
  } = useVirtualWindow(rows, {
    rowHeight,
    ...(gridRowHeight
      ? {
          rowHeightFor: (index: number) =>
            viewMode.value === 'grid' ? gridRowHeight(rows.value[index]!, density.value) : rowHeight.value,
        }
      : {}),
    overscan: OVERSCAN,
    footerHeight: () => (hasMore.value ? 0 : END_OF_LIST_FOOTER_PX),
    scrollThrottleMs: SCROLL_THROTTLE_MS,
    onScrollMeasured: (scrollBottom) => {
      if (scrollBottom < 300) loadMore()
    },
  })

  useGridColumns(containerRef, viewMode, columns, gridMinCardPx)
  watch(viewMode, () => resetVirtualScroll())
  const visibleItems = computed(() => visibleRows.value.flat())

  const scrollMemoryKey = computed(
    () => `${routePath}?${pageQueryKey(buildQuery(0))}${viewMode.value === 'grid' ? '&view=grid' : ''}`,
  )
  const {
    restore: restoreScrollPosition,
    reapply: reapplyScrollPosition,
    forget: forgetScrollPosition,
  } = useScrollMemory(containerRef, scrollMemoryKey)
  watch(totalVirtualHeight, () => reapplyScrollPosition())

  const isEmpty = computed(() => !loading.value && !error.value && items.value.length === 0)

  const activeFilterCount = computed(
    () =>
      (accountId.value === null ? 0 : 1) +
      (serviceId.value === null ? 0 : 1) +
      extraFilters.reduce((count, filter) => count + (filter.value ? 1 : 0), 0),
  )

  const hasActiveFilter = computed(
    () => appliedText.value.length > 0 || activeFilterCount.value > 0,
  )

  function clearFilters(): void {
    accountId.value = null
    serviceId.value = null
    resetExtraFilters?.()
  }

  function clearAllFilters(): void {
    if (textTimer) {
      clearTimeout(textTimer)
      textTimer = null
    }
    text.value = ''
    appliedText.value = ''
    clearFilters()
  }

  function reconcileQueryFromRoute(): boolean {
    if (!route || route.path !== routePath) return false
    const nextText = firstQueryValue(route.query.q)
    const nextApplied = nextText.trim()
    const nextSort = initialSort()
    const nextDir = parseDirection(firstQueryValue(route.query.dir))
    const changed = nextApplied !== appliedText.value || nextSort !== sort.value || nextDir !== direction.value
    if (changed) {
      suppressFilterWatch = true
      text.value = nextText
      appliedText.value = nextApplied
      sort.value = nextSort
      direction.value = nextDir
      suppressFilterWatch = false
    }
    return changed
  }

  onMounted(async () => {
    syncUrl()
    void getSharedAccounts()
      .then((accountRows) => {
        accounts.value = accountRows
      })
      .catch(() => undefined)
    void getSharedServices()
      .then((serviceRows) => {
        services.value = serviceRows
      })
      .catch(() => undefined)
    const cached = pages.peek(buildQuery(0))
    if (cached) {
      items.value = extractItems(cached)
      total.value = cached.total
      hasMore.value = cached.hasMore
      loading.value = false
      lastSyncedFilterKey = currentFilterKey()
      await nextTick()
      restoreScrollPosition()
      return
    }
    await loadPage(true)
    // #602: volver del detalle remonta la vista; devolver el scroll guardado.
    restoreScrollPosition()
  })

  onActivated(() => {
    isActive = true
    const queryChanged = reconcileQueryFromRoute()
    if (queryChanged || dirtyWhileInactive || currentFilterKey() !== lastSyncedFilterKey) {
      dirtyWhileInactive = false
      syncUrl()
      void loadPage(true, { silent: items.value.length > 0 })
    }
    restoreScrollPosition()
  })

  onDeactivated(() => {
    isActive = false
    if (reloadTimer) {
      clearTimeout(reloadTimer)
      reloadTimer = null
    }
    if (textTimer) {
      clearTimeout(textTimer)
      textTimer = null
    }
  })

  return {
    items,
    total,
    hasMore,
    loading,
    loadingMore,
    error,
    accounts,
    services,
    isEmpty,
    text,
    appliedText,
    accountId,
    serviceId,
    sort,
    direction,
    density,
    rowHeight,
    containerRef,
    totalVirtualHeight,
    virtualOffsetY,
    visibleRows,
    visibleItems,
    columns,
    viewMode,
    handleScroll,
    resetVirtualScroll,
    loadPage,
    loadMore,
    reload,
    activeFilterCount,
    hasActiveFilter,
    clearFilters,
    clearAllFilters,
    accountLabel,
    serviceLabel,
  }
}

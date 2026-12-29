<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
/**
 * LibraryArtistsView.vue — L08 (#105, spec #96): pestaña de artistas.
 *
 * Lista navegable de artistas con una fila por artista que tiene al menos una
 * pista viva en el filtro. La consulta, el orden y la paginación viven en el
 * servidor (`query_library_artists`); la lista se virtualiza con el kernel
 * compartido y solo pide la página siguiente al acercarse al final. No se
 * cargan todos los artistas ni se filtra en el cliente.
 */
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { artistMenu as buildArtistMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import AppIcon from '@/components/ui/AppIcon.vue'
import AccountsSummary from '@/components/AccountsSummary.vue'
import { rememberCoverOrigin, sharedCoverName } from '@/design/motion'
import PageHeader from '@/components/ui/PageHeader.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import StretchedButton from '@/components/ui/StretchedButton.vue'
import { ICONS } from '@/design/icons'
import FilterBar from '@/components/ui/FilterBar.vue'
import ServicesSummary from '@/components/ServicesSummary.vue'
import ViewModeToggle from '@/components/ui/ViewModeToggle.vue'
import { chunkRows, useGridColumns, useViewMode } from '@/composables/useViewMode'
import { computed, nextTick, onActivated, onDeactivated, onMounted, onUnmounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import type {
  Account,
  LibraryArtistQuery,
  LibraryArtistRow,
  LibraryArtistSortKey,
  Service,
  SortDirection,
} from '@/api/types'
import LibraryTabs from '@/components/LibraryTabs.vue'
import TrackCover from '@/components/TrackCover.vue'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import { useScrollMemory } from '@/composables/useScrollMemory'
import { pageQueryKey } from '@/composables/usePagedQueryCache'
import {
  getSharedAccounts,
  getSharedServices,
  sharedArtistPages,
} from '@/composables/libraryTabCaches'
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation'
import { useLibraryCacheInvalidation } from '@/composables/useLibraryCacheInvalidation'
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import { useDensity } from '@/composables/useDensity'

defineOptions({ name: 'LibraryArtistsView' })

const PAGE_SIZE = 100
const OVERSCAN = 8
const SCROLL_THROTTLE_MS = 120
const END_OF_LIST_FOOTER_PX = 48
const TEXT_DEBOUNCE_MS = 250
/** C-52: card grid geometry per density. */
const GRID_ROW_HEIGHTS = { cozy: 310, compact: 278 }
const GRID_MIN_CARD_PX = 210

const ARTIST_SORT_VALUES: readonly LibraryArtistSortKey[] = [
  'name',
  'tracks',
  'dateAdded',
]

const route = useRoute()
const router = useRouter()

function firstQueryValue(value: unknown): string {
  if (Array.isArray(value)) {
    return typeof value[0] === 'string' ? value[0] : ''
  }
  return typeof value === 'string' ? value : ''
}

function initialSort(): LibraryArtistSortKey {
  const raw = firstQueryValue(route?.query?.sort)
  return ARTIST_SORT_VALUES.includes(raw as LibraryArtistSortKey)
    ? (raw as LibraryArtistSortKey)
    : 'name'
}

const artists = ref<LibraryArtistRow[]>([])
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
const sort = ref<LibraryArtistSortKey>(initialSort())
/** Una lista de artistas se lee A→Z salvo que la URL diga lo contrario. */
const direction = ref<SortDirection>(firstQueryValue(route?.query?.dir) === 'desc' ? 'desc' : 'asc')

const sortOptions: Array<{ value: LibraryArtistSortKey; label: string }> = [
  { value: 'name', label: 'Name' },
  { value: 'tracks', label: 'Tracks' },
  { value: 'dateAdded', label: 'Date added' },
]

function buildQuery(offset: number): LibraryArtistQuery {
  return {
    text: appliedText.value || null,
    serviceIds: serviceId.value === null ? [] : [serviceId.value],
    accountIds: accountId.value === null ? [] : [accountId.value],
    sort: sort.value,
    direction: direction.value,
    offset,
    limit: PAGE_SIZE,
  }
}

const { density } = useDensity()
const viewMode = useViewMode('library:artists')
const columns = ref(1)
const rowHeight = computed(() =>
  viewMode.value === 'grid' ? GRID_ROW_HEIGHTS[density.value] : DENSITY_ROW_HEIGHTS.artist[density.value],
)

const artistPages = sharedArtistPages
useLibraryCacheInvalidation()

let isActive = true
let dirtyWhileInactive = false
let lastSyncedFilterKey = ''
let suppressFilterWatch = false
let requestSeq = 0

function currentFilterKey(): string {
  return JSON.stringify([appliedText.value, accountId.value, serviceId.value, sort.value, direction.value])
}

async function loadPage(refresh: boolean, options?: { silent?: boolean }): Promise<void> {
  const seq = ++requestSeq
  const offset = refresh ? 0 : artists.value.length
  if (refresh) {
    if (!options?.silent) loading.value = true
    error.value = null
  } else {
    loadingMore.value = true
  }

  try {
    const result = await artistPages.load(buildQuery(offset))
    if (seq !== requestSeq) return
    // Una invalidación en vuelo no se pinta: el evento ya programó la recarga.
    if (result.generation !== artistPages.generation.value) return
    artists.value = refresh ? result.page.artists : artists.value.concat(result.page.artists)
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

function reload(options?: { silent?: boolean }): void {
  if (!options?.silent) resetVirtualScroll()
  void loadPage(true, options)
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
  }, 350)
}

const offLibraryInvalidated = onLibraryPagesInvalidated(() => {
  artistPages.invalidate()
  scheduleReload()
})

onUnmounted(() => {
  isActive = false
  offLibraryInvalidated()
  if (reloadTimer) clearTimeout(reloadTimer)
  if (textTimer) clearTimeout(textTimer)
})

/** Texto y orden comparten URL con la pestaña de pistas (L03). Cuenta y
 * servicio son propios de esta lista y no se escriben. */
function syncUrl(): void {
  if (!route || !isActive || route.path !== '/library/artists') return
  const query: Record<string, string> = {}
  if (appliedText.value) query.q = appliedText.value
  if (sort.value !== 'name') query.sort = sort.value
  if (direction.value !== 'asc') query.dir = direction.value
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

watch([appliedText, accountId, serviceId, sort, direction], () => {
  if (suppressFilterWatch || !isActive) return
  syncUrl()
  forgetScrollPosition()
  reload()
})

const rows = computed(() => chunkRows(artists.value, columns.value))

const {
  containerRef,
  totalHeight: totalVirtualHeight,
  offsetY: virtualOffsetY,
  visibleItems: visibleRows,
  handleScroll,
  reset: resetVirtualScroll,
} = useVirtualWindow(rows, {
  rowHeight,
  overscan: OVERSCAN,
  footerHeight: () => (hasMore.value ? 0 : END_OF_LIST_FOOTER_PX),
  scrollThrottleMs: SCROLL_THROTTLE_MS,
  onScrollMeasured: (scrollBottom) => {
    if (scrollBottom < 300) loadMore()
  },
})

useGridColumns(containerRef, viewMode, columns, GRID_MIN_CARD_PX)
watch(viewMode, () => resetVirtualScroll())
const visibleArtists = computed(() => visibleRows.value.flat())

const scrollMemoryKey = computed(
  () => `/library/artists?${pageQueryKey(buildQuery(0))}${viewMode.value === 'grid' ? '&view=grid' : ''}`
)
const {
  restore: restoreScrollPosition,
  reapply: reapplyScrollPosition,
  forget: forgetScrollPosition,
} = useScrollMemory(containerRef, scrollMemoryKey)
watch(totalVirtualHeight, () => reapplyScrollPosition())

const isEmpty = computed(() => !loading.value && !error.value && artists.value.length === 0)

const entityActions = useEntityActions()
const artistMenu = ref<{ x: number; y: number; row: { artistId: number; name: string } } | null>(null)
const artistMenuItems = computed<MenuItem[]>(() =>
  artistMenu.value ? buildArtistMenu(entityActions.artistHandlers({ id: artistMenu.value.row.artistId, name: artistMenu.value.row.name })) : [],
)

function openArtist(artistId: number, event?: Event): void {
  rememberCoverOrigin(sharedCoverName.artist(artistId), event)
  void router.push({ name: 'ArtistDetail', params: { id: String(artistId) } })
}

function accountLabel(account: Account): string {
  return account.display_name || account.service_name || `Account ${account.id}`
}

function serviceLabel(service: Service): string {
  return service.display_name || service.name
}

const activeFilterCount = computed(
  () => (accountId.value === null ? 0 : 1) + (serviceId.value === null ? 0 : 1),
)

const hasActiveFilter = computed(
  () => appliedText.value.length > 0 || activeFilterCount.value > 0,
)

function clearFilters(): void {
  accountId.value = null
  serviceId.value = null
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
  if (!route || route.path !== '/library/artists') return false
  const nextText = firstQueryValue(route.query.q)
  const nextApplied = nextText.trim()
  const nextSort = initialSort()
  const nextDir: SortDirection = firstQueryValue(route.query.dir) === 'desc' ? 'desc' : 'asc'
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
  // La URL es la fuente del texto/orden compartidos; se normaliza al montar
  // (un sort de pistas que no aplica a artistas cae a nombre A→Z).
  syncUrl()
  void getSharedAccounts()
    .then((rows) => {
      accounts.value = rows
    })
    .catch(() => undefined)
  void getSharedServices()
    .then((rows) => {
      services.value = rows
    })
    .catch(() => undefined)
  const cached = artistPages.peek(buildQuery(0))
  if (cached) {
    artists.value = cached.artists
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
    void loadPage(true, { silent: artists.value.length > 0 })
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
</script>

<template>
  <div class="library-artists-page h-full flex flex-col bg-base overflow-hidden">
    <div class="page-top">
      <PageHeader :icon="ICONS.nav.library" eyebrow="Collection" title="Library" subtitle="One row per artist with at least one live track in the library">
        <template #badges>
          <AppBadge tone="accent" data-testid="library-artists-total">{{ total.toLocaleString() }} Artists</AppBadge>
        </template>
        <template #actions>
          <LibraryTabs current="artists" />
        </template>
      </PageHeader>
      <FilterBar
        v-model:query="text"
        class="library-artist-filters justify-start"
        data-testid="artists-filters"
        label="Artists filters"
        searchable
        search-placeholder="Filter by name, track, album..."
        search-width="16rem"
        search-testid="artists-filter-text"
        more-align="left"
        :more-count="activeFilterCount"
        @clear-more="clearFilters"
      >
        <template #more>
            <label>
              <span>Account</span>
              <select
                v-model="accountId"
                data-testid="artists-filter-account"
                aria-label="Filter by account"
                class="filter-field"
              >
                <option :value="null">All accounts</option>
                <option v-for="account in accounts" :key="account.id" :value="account.id">
                  {{ accountLabel(account) }}
                </option>
              </select>
            </label>
            <label>
              <span>Service</span>
              <select
                v-model="serviceId"
                data-testid="artists-filter-service"
                aria-label="Filter by service"
                class="filter-field"
              >
                <option :value="null">All services</option>
                <option v-for="service in services" :key="service.id" :value="service.id">
                  {{ serviceLabel(service) }}
                </option>
              </select>
            </label>
        </template>
        <template #controls>
          <select
            v-model="sort"
            data-testid="artists-sort"
            aria-label="Sort artists"
            class="filter-field"
          >
            <option v-for="option in sortOptions" :key="option.value" :value="option.value">
              {{ option.label }}
            </option>
          </select>
          <button
            type="button"
            data-testid="artists-direction"
            class="filter-chip target-min"
            :title="direction === 'asc' ? 'Ascending (click for descending)' : 'Descending (click for ascending)'"
            @click="direction = direction === 'desc' ? 'asc' : 'desc'"
          >
            <AppIcon :name="direction === 'asc' ? ICONS.nav.sortAscending : ICONS.nav.sortDescending" size="sm" />
          </button>
        </template>
        <template #trailing>
          <ViewModeToggle v-model="viewMode" />
        </template>
      </FilterBar>
    </div>

    <div v-if="error" class="page-body" data-testid="artists-error">
      <ErrorMessage title="Could not load artists" :message="error" retry-label="Try again" @retry="reload" />
    </div>

    <div v-else-if="loading" class="flex-1 min-h-0 mt-(--density-gutter) border-t border-line" data-testid="artists-loading">
      <SkeletonRows variant="avatars" :count="8" label="Loading artists…" />
    </div>

    <div v-else-if="isEmpty" class="page-body flex-1 flex items-center justify-center" data-testid="artists-empty">
      <EmptyState
        :kind="hasActiveFilter ? 'filtered' : 'empty'"
        :icon="hasActiveFilter ? undefined : ICONS.media.artist"
        :title="hasActiveFilter ? 'No artists match your filters' : 'No artists in library'"
        :hint="hasActiveFilter ? 'Try adjusting your search or filters.' : 'Import music from streaming services or scan local files to get started.'"
        :action-label="hasActiveFilter ? 'Clear filters' : 'Connect Services'"
        @action="hasActiveFilter ? clearAllFilters() : router.push('/accounts')"
      />
    </div>

    <div
      v-else
      ref="containerRef"
      data-testid="artists-scroll"
      class="flex-1 min-h-0 mt-(--density-gutter) overflow-y-auto custom-scrollbar border-t border-line relative"
      style="contain: strict;"
      @scroll="handleScroll"
    >
      <div :style="{ height: totalVirtualHeight + 'px', position: 'relative', width: '100%' }">
        <div :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
          <div
            v-if="viewMode === 'grid'"
            class="grid gap-x-3 px-4"
            data-testid="artists-grid"
            :style="{ gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))` }"
          >
            <div
              v-for="artist in visibleArtists"
              :key="artist.artistId"
              data-testid="artist-card"
              :data-artist-id="artist.artistId"
              :style="{ height: rowHeight - 12 + 'px', marginTop: '12px' }"
              class="relative flex flex-col items-center gap-1 min-w-0 overflow-hidden rounded-lg border border-line bg-surface p-3 text-center cursor-pointer hover:border-line-strong"
              @click="openArtist(artist.artistId, $event)"
              @contextmenu.prevent="artistMenu = { x: $event.clientX, y: $event.clientY, row: artist }"
            >
              <!-- The card's keyboard and screen-reader target (Enter and Space);
                   its click bubbles to the card. -->
              <button
                type="button"
                class="absolute inset-0 rounded-lg cursor-pointer focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
                data-testid="artist-card-open"
                :aria-label="`Open artist ${artist.name}`"
                :title="`Open artist ${artist.name}`"
              />
              <TrackCover
                :src="artist.imageUrl"
                :item-id="artist.artistId"
                :alt="artist.name"
                :size-class="density === 'compact' ? 'w-24 h-24' : 'w-32 h-32'"
                rounded="rounded-full"
                class="shrink-0"
                icon="person"
              />
              <p class="w-full h-5 shrink-0 text-sm font-semibold text-ink truncate">{{ artist.name }}</p>
              <div class="w-full h-12 shrink-0 text-xs text-ink-2" data-testid="artist-counts">
                <p class="truncate">{{ artist.trackCount }} track{{ artist.trackCount === 1 ? '' : 's' }}</p>
                <p class="truncate">{{ artist.albumCount }} album{{ artist.albumCount === 1 ? '' : 's' }}</p>
                <p class="truncate">{{ artist.collaborationCount }} collaboration{{ artist.collaborationCount === 1 ? '' : 's' }}</p>
              </div>
              <div class="relative z-10 flex items-center justify-center gap-1 w-full h-11 shrink-0 min-w-0">
                <div class="flex justify-center min-w-0" data-testid="artist-accounts">
                  <AccountsSummary :accounts="artist.accounts" />
                </div>
                <div class="flex justify-center shrink-0" data-testid="artist-services">
                  <ServicesSummary :services="artist.services" />
                </div>
              </div>
              <span class="w-full h-4 shrink-0 truncate text-xs text-ink-2" data-testid="artist-date-added">{{ artist.dateAdded || '' }}</span>
            </div>
          </div>
          <template v-else>
          <div
            v-for="artist in visibleArtists"
            :key="artist.artistId"
            data-testid="artist-row"
            :data-artist-id="artist.artistId"
            :style="{ height: rowHeight + 'px' }"
            :class="['artist-row relative page-gutter flex items-center gap-3 border-b border-line box-border overflow-hidden cursor-pointer hover:bg-surface', density === 'compact' ? 'py-1' : 'py-2']"
            @click="openArtist(artist.artistId, $event)"
            @contextmenu.prevent="artistMenu = { x: $event.clientX, y: $event.clientY, row: artist }"
          >
            <StretchedButton
              data-testid="artist-row-open"
              :label="`Open artist ${artist.name}`"
              :title="`Open artist ${artist.name}`"
            />
            <TrackCover
              :src="artist.imageUrl"
              :item-id="artist.artistId"
              :alt="artist.name"
              :size-class="density === 'compact' ? 'w-9 h-9' : 'w-12 h-12'"
              rounded="rounded-full"
              icon="person"
            />
            <div class="flex-1 min-w-0">
              <p class="text-sm font-semibold text-ink truncate" :title="artist.name">{{ artist.name }}</p>
              <p class="text-xs text-ink-2 truncate">
                {{ artist.trackCount }} track{{ artist.trackCount === 1 ? '' : 's' }}
                · {{ artist.albumCount }} album{{ artist.albumCount === 1 ? '' : 's' }}
                · {{ artist.collaborationCount }} collaboration{{ artist.collaborationCount === 1 ? '' : 's' }}
              </p>
            </div>
            <div class="artist-col-accounts flex items-center gap-1 flex-wrap w-40 shrink-0" data-testid="artist-accounts">
              <AppBadge
                v-for="account in artist.accounts"
                :key="account.accountId"
                tone="accent"
                class="truncate max-w-[8rem]"
                :title="account.serviceName"
              >{{ account.displayName || 'Unknown account' }}</AppBadge>
            </div>
            <div class="artist-col-services flex items-center gap-1 flex-wrap w-36 shrink-0" data-testid="artist-services">
              <AppBadge
                v-for="service in artist.services"
                :key="service.serviceId"
                tone="neutral"
              >{{ service.serviceName }}</AppBadge>
            </div>
            <span class="artist-col-date text-xs text-ink-2 ml-auto shrink-0" data-testid="artist-date-added">{{ artist.dateAdded || '' }}</span>
            <AppIcon :name="ICONS.nav.forward" size="md" class="text-ink-3 shrink-0" />
          </div>
          </template>
        </div>
      </div>
      <div v-if="loadingMore" class="py-2 text-center text-xs text-ink-2">Loading more artists…</div>
    </div>
    <!-- #49: menú contextual central -->
    <ContextMenu
      :open="!!artistMenu"
      :x="artistMenu?.x ?? 0"
      :y="artistMenu?.y ?? 0"
      :items="artistMenuItems"
      testid-prefix="artist-context"
      @close="artistMenu = null"
    />
  </div>
</template>

<style scoped>
/* X-50: progressive column hiding keyed to #page-content width. */
@container page-content (max-width: 900px) {
  .artist-col-date {
    display: none;
  }
}

@container page-content (max-width: 780px) {
  .artist-col-accounts {
    display: none;
  }
}

@container page-content (max-width: 580px) {
  .artist-col-services {
    display: none;
  }

  .artist-row {
    gap: var(--space-2);
  }
}
</style>

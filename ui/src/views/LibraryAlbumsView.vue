<script setup lang="ts">
import { formatAlbumTrackCount } from '@/utils/albumTrackCount'
/**
 * LibraryAlbumsView.vue — L07 (#104, spec #96): pestaña de álbumes.
 *
 * Lista navegable de álbumes con una fila por álbum que tiene al menos una
 * pista viva en el filtro. La consulta, el orden y la paginación viven en el
 * servidor (`query_library_albums`); la lista se virtualiza con el kernel
 * compartido y solo pide la página siguiente al acercarse al final. No se
 * cargan todos los álbumes ni se filtra en el cliente.
 *
 * L14 (#109): la fila muestra los contadores de los cinco estados de descarga
 * que agrega el servidor con la misma regla que el badge de pista. La
 * cobertura sigue siendo `downloadedCount / trackCount` y `null` con total
 * cero: cola, descarga en curso y fallo no se inventan como cobertura.
 */
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { albumMenu as buildAlbumMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import AccountsSummary from '@/components/AccountsSummary.vue'
import { rememberCoverOrigin, sharedCoverName } from '@/design/motion'
import AppIcon from '@/components/ui/AppIcon.vue'
import PageHeader from '@/components/ui/PageHeader.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import ProgressBar from '@/components/ui/ProgressBar.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import StretchedButton from '@/components/ui/StretchedButton.vue'
import { ICONS } from '@/design/icons'
import FilterBar from '@/components/ui/FilterBar.vue'
import ServicesSummary from '@/components/ServicesSummary.vue'
import ViewModeToggle from '@/components/ui/ViewModeToggle.vue'
import { computed, ref } from 'vue'
import { useRouter } from 'vue-router'
import type {
  AlbumCoverageFilter,
  LibraryAlbumQuery,
  LibraryAlbumRow,
  LibraryAlbumSortKey,
  LibraryAlbumsResult,
} from '@/api/types'
import LibraryTabs from '@/components/LibraryTabs.vue'
import TrackCover from '@/components/TrackCover.vue'
import { sharedAlbumPages } from '@/composables/libraryTabCaches'
import {
  accountLabel,
  serviceLabel,
  usePagedLibraryCollection,
} from '@/composables/usePagedLibraryCollection'
import { DENSITY_ROW_HEIGHTS, type DensityMode } from '@/design/system'

defineOptions({ name: 'LibraryAlbumsView' })

/** C-52: card grid geometry per density, for a card with no download-state
 * badges; each badge adds its own line so none is ever cut. */
const GRID_ROW_HEIGHTS: Record<DensityMode, number> = { cozy: 346, compact: 314 }
const GRID_STATE_LINE_PX = 26

const ALBUM_SORT_VALUES: readonly LibraryAlbumSortKey[] = [
  'dateAdded',
  'title',
  'artist',
  'year',
]

const sortOptions: Array<{ value: LibraryAlbumSortKey; label: string }> = [
  { value: 'dateAdded', label: 'Date added' },
  { value: 'title', label: 'Title' },
  { value: 'artist', label: 'Artist' },
  { value: 'year', label: 'Year' },
]

const coverageOptions: Array<{ value: AlbumCoverageFilter; label: string }> = [
  { value: 'complete', label: 'Complete' },
  { value: 'partial', label: 'Partial' },
  { value: 'none', label: 'Not downloaded' },
]

const router = useRouter()
const coverage = ref<AlbumCoverageFilter | ''>('')

function stateCount(album: LibraryAlbumRow): number {
  return [album.queuedCount, album.downloadingCount, album.failedCount, album.notDownloadedCount]
    .filter((count) => count > 0).length
}

/** A grid row is as tall as its card with the most badges. */
function gridRowHeight(row: LibraryAlbumRow[], currentDensity: DensityMode): number {
  return GRID_ROW_HEIGHTS[currentDensity] + GRID_STATE_LINE_PX * Math.max(0, ...row.map(stateCount))
}

const {
  total,
  loading,
  loadingMore,
  error,
  accounts,
  services,
  isEmpty,
  text,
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
  visibleItems: visibleAlbums,
  columns,
  viewMode,
  handleScroll,
  reload,
  activeFilterCount,
  hasActiveFilter,
  clearFilters,
  clearAllFilters,
} = usePagedLibraryCollection<LibraryAlbumQuery, LibraryAlbumsResult, LibraryAlbumRow, LibraryAlbumSortKey>({
  routePath: '/library/albums',
  allowedSorts: ALBUM_SORT_VALUES,
  defaultSort: 'dateAdded',
  defaultDirection: 'desc',
  pages: sharedAlbumPages,
  buildQuery: ({ text: queryText, accountId: nextAccountId, serviceId: nextServiceId, sort: nextSort, direction: nextDirection, offset, limit }) => ({
    text: queryText,
    serviceIds: nextServiceId === null ? [] : [nextServiceId],
    accountIds: nextAccountId === null ? [] : [nextAccountId],
    coverage: coverage.value ? [coverage.value] : [],
    sort: nextSort,
    direction: nextDirection,
    offset,
    limit,
  }),
  extractItems: (page) => page.albums,
  viewModeScope: 'library:albums',
  densityRowHeight: DENSITY_ROW_HEIGHTS.album,
  gridRowHeight,
  extraFilters: [coverage],
  resetExtraFilters: () => {
    coverage.value = ''
  },
})

const cardHeights = computed(
  () =>
    new Map(
      visibleRows.value.flatMap((row) =>
        row.map((album) => [album.albumId, gridRowHeight(row, density.value) - 12] as const),
      ),
    ),
)

const entityActions = useEntityActions()
const albumMenu = ref<{ x: number; y: number; row: { albumId: number } } | null>(null)
const albumMenuItems = computed<MenuItem[]>(() =>
  albumMenu.value ? buildAlbumMenu(entityActions.albumHandlers({ id: albumMenu.value.row.albumId })) : [],
)

function openAlbum(albumId: number, event?: Event): void {
  rememberCoverOrigin(sharedCoverName.album(albumId), event)
  void router.push({ name: 'AlbumDetail', params: { id: String(albumId) } })
}

function formatCoverage(value: number | null): string {
  if (value === null || !Number.isFinite(value)) return '—'
  return `${Math.round(value * 100)}%`
}

function coveragePercent(value: number | null): number {
  if (value === null || !Number.isFinite(value)) return 0
  return Math.max(0, Math.min(100, value * 100))
}
</script>

<template>
  <div class="library-albums-page h-full flex flex-col bg-base overflow-hidden">
    <div class="page-top">
      <PageHeader :icon="ICONS.nav.library" eyebrow="Collection" title="Library" subtitle="One row per album with at least one live track in the library">
        <template #badges>
          <AppBadge tone="accent" data-testid="library-albums-total">{{ total.toLocaleString() }} Albums</AppBadge>
        </template>
        <template #actions>
          <LibraryTabs current="albums" />
        </template>
      </PageHeader>
      <FilterBar
        v-model:query="text"
        class="library-album-filters justify-start"
        data-testid="albums-filters"
        label="Albums filters"
        searchable
        search-placeholder="Filter by title, artist, album..."
        search-width="16rem"
        search-testid="albums-filter-text"
        more-align="left"
        :more-count="activeFilterCount"
        @clear-more="clearFilters"
      >
        <template #more>
            <label>
              <span>Account</span>
              <select
                v-model="accountId"
                data-testid="albums-filter-account"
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
                data-testid="albums-filter-service"
                aria-label="Filter by service"
                class="filter-field"
              >
                <option :value="null">All services</option>
                <option v-for="service in services" :key="service.id" :value="service.id">
                  {{ serviceLabel(service) }}
                </option>
              </select>
            </label>
            <label>
              <span>Coverage</span>
              <select
                v-model="coverage"
                data-testid="albums-filter-coverage"
                aria-label="Filter by download coverage"
                class="filter-field"
              >
                <option value="">Any coverage</option>
                <option v-for="option in coverageOptions" :key="option.value" :value="option.value">
                  {{ option.label }}
                </option>
              </select>
            </label>
        </template>
        <template #controls>
          <select
            v-model="sort"
            data-testid="albums-sort"
            aria-label="Sort albums"
            class="filter-field"
          >
            <option v-for="option in sortOptions" :key="option.value" :value="option.value">
              {{ option.label }}
            </option>
          </select>
          <button
            type="button"
            data-testid="albums-direction"
            class="filter-chip target-min"
            :title="direction === 'desc' ? 'Descending (click for ascending)' : 'Ascending (click for descending)'"
            @click="direction = direction === 'desc' ? 'asc' : 'desc'"
          >
            <AppIcon :name="direction === 'desc' ? ICONS.nav.sortDescending : ICONS.nav.sortAscending" size="sm" />
          </button>
        </template>
        <template #trailing>
          <ViewModeToggle v-model="viewMode" />
        </template>
      </FilterBar>
    </div>

    <div v-if="error" class="page-body" data-testid="albums-error">
      <ErrorMessage title="Could not load albums" :message="error" retry-label="Try again" @retry="reload" />
    </div>

    <div v-else-if="loading" class="flex-1 min-h-0 mt-(--density-gutter) border-t border-line" data-testid="albums-loading">
      <SkeletonRows variant="avatars" :count="8" label="Loading albums…" />
    </div>

    <div v-else-if="isEmpty" class="page-body flex-1 flex items-center justify-center" data-testid="albums-empty">
      <EmptyState
        :kind="hasActiveFilter ? 'filtered' : 'empty'"
        :icon="hasActiveFilter ? undefined : ICONS.media.album"
        :title="hasActiveFilter ? 'No albums match your filters' : 'No albums in library'"
        :hint="hasActiveFilter ? 'Try adjusting your search or filters.' : 'Import music from streaming services or scan local files to get started.'"
        :action-label="hasActiveFilter ? 'Clear filters' : 'Connect Services'"
        @action="hasActiveFilter ? clearAllFilters() : router.push('/accounts')"
      />
    </div>

    <div
      v-else
      ref="containerRef"
      data-testid="albums-scroll"
      class="flex-1 min-h-0 mt-(--density-gutter) overflow-y-auto custom-scrollbar border-t border-line relative"
      style="contain: strict;"
      @scroll="handleScroll"
    >
      <div :style="{ height: totalVirtualHeight + 'px', position: 'relative', width: '100%' }">
        <div :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
          <div
            v-if="viewMode === 'grid'"
            class="grid gap-x-3 px-4"
            data-testid="albums-grid"
            :style="{ gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))` }"
          >
            <div
              v-for="album in visibleAlbums"
              :key="album.albumId"
              data-testid="album-card"
              :data-album-id="album.albumId"
              :style="{ height: cardHeights.get(album.albumId) + 'px', marginTop: '12px' }"
              class="relative flex flex-col items-center gap-1 min-w-0 overflow-hidden rounded-lg border border-line bg-surface p-3 text-center cursor-pointer hover:border-line-strong"
              @click="openAlbum(album.albumId, $event)"
              @contextmenu.prevent="albumMenu = { x: $event.clientX, y: $event.clientY, row: album }"
            >
              <!-- The card's keyboard and screen-reader target (Enter and Space);
                   its click bubbles to the card. -->
              <button
                type="button"
                class="absolute inset-0 rounded-lg cursor-pointer focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-accent"
                data-testid="album-card-open"
                :aria-label="`Open album ${album.title} by ${album.artistName || 'Unknown artist'}`"
                :title="`Open album ${album.title} by ${album.artistName || 'Unknown artist'}`"
              />
              <TrackCover
                :src="album.coverArtUrl"
                :item-id="album.albumId"
                :alt="album.title"
                :size-class="density === 'compact' ? 'w-28 h-28' : 'w-36 h-36'"
                rounded="rounded-lg"
                class="shrink-0"
                icon="album"
              />
              <p class="w-full h-5 shrink-0 text-sm font-semibold text-ink truncate">{{ album.title }}</p>
              <p class="flex justify-center w-full h-4 shrink-0 text-xs text-ink-2">
                <span class="truncate">{{ album.artistName || 'Unknown artist' }}</span>
                <span v-if="album.releaseYear" class="shrink-0">&nbsp;· {{ album.releaseYear }}</span>
              </p>
              <p class="w-full h-4 shrink-0 text-xs text-ink-2 truncate">
                {{ formatAlbumTrackCount(album.trackCount, album.declaredTracks) }}
              </p>
              <p class="w-full h-4 shrink-0 text-xs text-ink-2 truncate" data-testid="album-downloaded-count">{{ album.downloadedCount }} downloaded</p>
              <div
                class="flex flex-col items-center gap-1 w-full shrink-0"
                :style="{ height: stateCount(album) * GRID_STATE_LINE_PX + 'px' }"
                data-testid="album-download-states"
              >
                <AppBadge v-if="album.queuedCount > 0" tone="warn" data-testid="album-state-queued">{{ album.queuedCount }} queued</AppBadge>
                <AppBadge v-if="album.downloadingCount > 0" tone="accent" data-testid="album-state-downloading">{{ album.downloadingCount }} downloading</AppBadge>
                <AppBadge v-if="album.failedCount > 0" tone="error" data-testid="album-state-failed">{{ album.failedCount }} failed</AppBadge>
                <AppBadge v-if="album.notDownloadedCount > 0" tone="neutral" data-testid="album-state-not-downloaded">{{ album.notDownloadedCount }} not downloaded</AppBadge>
              </div>
              <div class="w-full h-6 shrink-0" data-testid="album-coverage">
                <ProgressBar :value="coveragePercent(album.coverage)" tone="ok" size="sm" :label="`Coverage for ${album.title}`" />
                <p class="text-xs text-ink-2">{{ formatCoverage(album.coverage) }} downloaded</p>
              </div>
              <div class="relative z-10 flex items-center justify-center gap-1 w-full h-11 shrink-0 min-w-0">
                <div class="flex justify-center min-w-0" data-testid="album-accounts">
                  <AccountsSummary :accounts="album.accounts" />
                </div>
                <div class="flex justify-center shrink-0" data-testid="album-services">
                  <ServicesSummary :services="album.services" />
                </div>
              </div>
            </div>
          </div>
          <template v-else>
          <div
            v-for="album in visibleAlbums"
            :key="album.albumId"
            data-testid="album-row"
            :data-album-id="album.albumId"
            :style="{ height: rowHeight + 'px' }"
            :class="['album-row relative page-gutter flex items-center gap-3 border-b border-line box-border overflow-hidden cursor-pointer hover:bg-surface', density === 'compact' ? 'py-1' : 'py-2']"
            @click="openAlbum(album.albumId, $event)"
            @contextmenu.prevent="albumMenu = { x: $event.clientX, y: $event.clientY, row: album }"
          >
            <StretchedButton
              data-testid="album-row-open"
              :label="`Open album ${album.title} by ${album.artistName || 'Unknown artist'}`"
              :title="`Open album ${album.title} by ${album.artistName || 'Unknown artist'}`"
            />
            <TrackCover
              :src="album.coverArtUrl"
              :item-id="album.albumId"
              :alt="album.title"
              :size-class="density === 'compact' ? 'w-9 h-9' : 'w-12 h-12'"
              rounded="rounded-lg"
              icon="album"
            />
            <div class="flex-1 min-w-0">
              <p class="text-sm font-semibold text-ink truncate" :title="album.title">{{ album.title }}</p>
              <p class="text-xs text-ink-2 truncate" :title="album.artistName || 'Unknown artist'">
                {{ album.artistName || 'Unknown artist' }}
                <span v-if="album.releaseYear"> · {{ album.releaseYear }}</span>
                <span class="album-mobile-meta"> · {{ formatAlbumTrackCount(album.trackCount, album.declaredTracks) }} · {{ formatCoverage(album.coverage) }}</span>
              </p>
            </div>
            <div class="album-col-stats w-48 text-xs text-ink-2 shrink-0 space-y-0.5 min-w-0">
              <p class="truncate">
                <span>{{ formatAlbumTrackCount(album.trackCount, album.declaredTracks) }}</span>
                <span aria-hidden="true"> · </span>
                <span data-testid="album-downloaded-count">{{ album.downloadedCount }} downloaded</span>
              </p>
              <!-- L14 (#109): los mismos cinco estados que el badge de la
                   pista; los contadores salen de la consulta de la página,
                   no de una consulta por álbum. -->
              <div class="flex items-center gap-1 flex-wrap" data-testid="album-download-states">
                <AppBadge
                  v-if="album.queuedCount > 0"
                  tone="warn"
                  data-testid="album-state-queued"
                >{{ album.queuedCount }} queued</AppBadge>
                <AppBadge
                  v-if="album.downloadingCount > 0"
                  tone="accent"
                  data-testid="album-state-downloading"
                >{{ album.downloadingCount }} downloading</AppBadge>
                <AppBadge
                  v-if="album.failedCount > 0"
                  tone="error"
                  data-testid="album-state-failed"
                >{{ album.failedCount }} failed</AppBadge>
                <AppBadge
                  v-if="album.notDownloadedCount > 0"
                  tone="neutral"
                  data-testid="album-state-not-downloaded"
                >{{ album.notDownloadedCount }} not downloaded</AppBadge>
              </div>
            </div>
            <div class="album-col-coverage w-28 shrink-0" data-testid="album-coverage">
              <ProgressBar
                :value="coveragePercent(album.coverage)"
                tone="ok"
                size="sm"
                :label="`Coverage for ${album.title}`"
              />
              <p class="text-xs text-ink-2 mt-1">{{ formatCoverage(album.coverage) }} downloaded</p>
            </div>
            <div class="album-col-accounts flex items-center w-36 shrink-0 min-w-0" data-testid="album-accounts">
              <AccountsSummary :accounts="album.accounts" />
            </div>
            <div class="album-col-services flex items-center gap-1 flex-wrap w-36 shrink-0" data-testid="album-services">
              <AppBadge
                v-for="service in album.services"
                :key="service.serviceId"
                tone="neutral"
              >{{ service.serviceName }}</AppBadge>
            </div>
            <AppIcon :name="ICONS.nav.forward" size="md" class="text-ink-3 ml-auto shrink-0" />
          </div>
          </template>
        </div>
      </div>
      <div v-if="loadingMore" class="py-2 text-center text-xs text-ink-2">Loading more albums…</div>
    </div>
    <!-- #49: menú contextual central -->
    <ContextMenu
      :open="!!albumMenu"
      :x="albumMenu?.x ?? 0"
      :y="albumMenu?.y ?? 0"
      :items="albumMenuItems"
      testid-prefix="album-context"
      @close="albumMenu = null"
    />
  </div>
</template>

<style scoped>
/* X-50: progressive column hiding keyed to #page-content width. */
.album-mobile-meta {
  display: none;
}

@container page-content (max-width: 900px) {
  .album-col-accounts {
    display: none;
  }
}

@container page-content (max-width: 780px) {
  .album-col-services {
    display: none;
  }
}

@container page-content (max-width: 640px) {
  .album-col-coverage {
    display: none;
  }
}

@container page-content (max-width: 540px) {
  .album-col-stats {
    display: none;
  }

  .album-mobile-meta {
    display: inline;
  }

  .album-row {
    gap: var(--space-2);
  }
}
</style>

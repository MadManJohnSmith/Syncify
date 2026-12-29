<script setup lang="ts">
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
import { computed, ref } from 'vue'
import { useRouter } from 'vue-router'
import type {
  LibraryArtistQuery,
  LibraryArtistRow,
  LibraryArtistSortKey,
  LibraryArtistsResult,
} from '@/api/types'
import LibraryTabs from '@/components/LibraryTabs.vue'
import TrackCover from '@/components/TrackCover.vue'
import { sharedArtistPages } from '@/composables/libraryTabCaches'
import {
  accountLabel,
  serviceLabel,
  usePagedLibraryCollection,
} from '@/composables/usePagedLibraryCollection'
import { DENSITY_ROW_HEIGHTS, type DensityMode } from '@/design/system'

defineOptions({ name: 'LibraryArtistsView' })

/** C-52: card grid geometry per density. */
const GRID_ROW_HEIGHTS: Record<DensityMode, number> = { cozy: 310, compact: 278 }

const ARTIST_SORT_VALUES: readonly LibraryArtistSortKey[] = [
  'name',
  'tracks',
  'dateAdded',
]

const sortOptions: Array<{ value: LibraryArtistSortKey; label: string }> = [
  { value: 'name', label: 'Name' },
  { value: 'tracks', label: 'Tracks' },
  { value: 'dateAdded', label: 'Date added' },
]

const router = useRouter()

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
  visibleItems: visibleArtists,
  columns,
  viewMode,
  handleScroll,
  reload,
  activeFilterCount,
  hasActiveFilter,
  clearFilters,
  clearAllFilters,
} = usePagedLibraryCollection<LibraryArtistQuery, LibraryArtistsResult, LibraryArtistRow, LibraryArtistSortKey>({
  routePath: '/library/artists',
  allowedSorts: ARTIST_SORT_VALUES,
  defaultSort: 'name',
  defaultDirection: 'asc',
  pages: sharedArtistPages,
  buildQuery: ({ text: queryText, accountId: nextAccountId, serviceId: nextServiceId, sort: nextSort, direction: nextDirection, offset, limit }) => ({
    text: queryText,
    serviceIds: nextServiceId === null ? [] : [nextServiceId],
    accountIds: nextAccountId === null ? [] : [nextAccountId],
    sort: nextSort,
    direction: nextDirection,
    offset,
    limit,
  }),
  extractItems: (page) => page.artists,
  viewModeScope: 'library:artists',
  densityRowHeight: DENSITY_ROW_HEIGHTS.artist,
  gridRowHeights: GRID_ROW_HEIGHTS,
})

const entityActions = useEntityActions()
const artistMenu = ref<{ x: number; y: number; row: { artistId: number; name: string } } | null>(null)
const artistMenuItems = computed<MenuItem[]>(() =>
  artistMenu.value ? buildArtistMenu(entityActions.artistHandlers({ id: artistMenu.value.row.artistId, name: artistMenu.value.row.name })) : [],
)

function openArtist(artistId: number, event?: Event): void {
  rememberCoverOrigin(sharedCoverName.artist(artistId), event)
  void router.push({ name: 'ArtistDetail', params: { id: String(artistId) } })
}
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

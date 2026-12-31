<template>
  <BaseModal
    :open="true"
    title="Search"
    size="xl"
    placement="top"
    hide-header
    flush-body
    layer="dialog"
    data-testid="search-modal-backdrop"
    card-testid="search-modal"
    card-class="max-w-3xl overflow-hidden"
    @close="close"
  >
        <!-- Query -->
        <div class="page-gutter flex items-center gap-3 py-4 border-b border-line shrink-0">
          <AppIcon :name="ICONS.library.search" size="lg" class="text-ink-3 shrink-0" />
          <input
            ref="searchInput"
            v-model="searchQuery"
            type="text"
            aria-label="Search tracks, artists, albums"
            v-bind="combobox.inputAttrs.value"
            placeholder="Search tracks, artists, albums..."
            class="flex-1 bg-transparent text-lg text-ink placeholder:text-ink-3 rounded-md"
            data-testid="search-modal-input"
            @input="handleInput"
          >
          <button
            v-if="searchQuery"
            type="button"
            class="btn btn--ghost btn--icon target-min shrink-0"
            aria-label="Clear search"
            @click="clearSearch"
          >
            <AppIcon :name="ICONS.nav.close" size="md" />
          </button>
          <button
            type="button"
            class="btn btn--secondary btn--compact target-min shrink-0 text-xs"
            aria-label="Close search"
            @click="close"
          >
            Esc
          </button>
        </div>

        <!-- Scope: local library vs. provider catalog (P10b, #409) -->
        <div class="page-gutter flex items-center justify-between gap-2 py-2 border-b border-line bg-shell shrink-0">
          <SegmentedTabs
            :model-value="activeTab"
            :items="searchScopeTabs"
            label="Search scope"
            id-prefix="search-scope"
            variant="pill"
            @update:model-value="switchTab($event as SearchTab)"
          />
        </div>

        <!-- Body -->
        <div ref="resultsContainerRef" class="page-body relative flex-1 min-h-0 overflow-y-auto" @scroll="onResultsScroll">
          <div
            v-if="combobox.isExpanded.value"
            v-bind="combobox.listboxAttrs.value"
            aria-label="Search results"
            class="sr-only"
          ></div>

          <div
            v-if="activeTab === 'library'"
            :id="segmentedPanelId('search-scope', 'library')"
            role="tabpanel"
            :aria-labelledby="segmentedTabId('search-scope', 'library')"
          >
            <!-- Initial state -->
            <EmptyState
              v-if="!searchQuery && !hasAnyLocalResults"
              compact
              :icon="ICONS.library.search"
              title="Find what you're looking for"
              hint="Type to search your entire music library."
            />

            <!-- Loading state -->
            <div v-else-if="isLoading && !hasAnyLocalResults" class="py-10 text-center text-ink-2">
              <AppIcon :name="ICONS.status.loading" size="xl" class="animate-spin text-accent" />
              <p class="mt-3 text-sm">Searching for "{{ searchQuery }}"...</p>
            </div>

            <!-- Error: a failed search is not "no results" -->
            <div v-else-if="localSearchError" class="py-10 text-center text-ink-2" data-testid="search-modal-error">
              <AppIcon :name="ICONS.sync.offline" size="xl" class="text-error" />
              <h3 class="text-title-lg text-ink mt-3 mb-1">Search failed</h3>
              <p class="select-text text-sm mb-4">{{ localSearchError }}</p>
              <button
                v-if="searchQuery"
                type="button"
                class="btn btn--primary btn--compact target-min"
                @click="performSearch(searchQuery)"
              >
                Try Again
              </button>
            </div>

            <!-- No results -->
            <EmptyState
              v-else-if="!isLoading && searchQuery && !hasAnyLocalResults"
              compact
              kind="filtered"
              :icon="ICONS.library.noResults"
              title="No results found"
              :hint="`We couldn't find anything matching &quot;${searchQuery}&quot;.`"
            />

            <!-- Grouped results list -->
            <div v-else class="space-y-4 pb-2">
              <!-- Artists -->
              <section
                v-if="artists.length > 0 || artistsError"
                class="space-y-2"
                data-testid="search-section-artists"
              >
                <div class="flex items-center justify-between gap-2">
                  <h2 class="text-title-md text-ink" data-testid="search-artists-count">
                    Artists<template v-if="artists.length > 0"> ({{ artists.length < artistsTotal ? `${artists.length} of ${artistsTotal}` : artists.length }})</template>
                  </h2>
                  <button
                    v-if="artists.length > 0 && artists.length < artistsTotal"
                    type="button"
                    class="text-xs font-medium text-accent-ink hover:underline target-min inline-flex items-center gap-1 shrink-0"
                    data-testid="search-artists-view-all"
                    @click="viewAllInLibrary('artists')"
                  >
                    View all in Library →
                  </button>
                </div>
                <ShellBanner
                  v-if="artistsError"
                  tone="warn"
                  data-testid="search-artists-error"
                >
                  Could not search artists: {{ artistsError }}
                </ShellBanner>
                <div v-if="artists.length > 0" class="flex flex-wrap gap-2">
                  <button
                    v-for="(artist, index) in artists"
                    :key="artist.artistId"
                    type="button"
                    v-bind="combobox.optionAttrs(artistOptionIndex(index))"
                    :class="[
                      'flex items-center gap-2 rounded-full border pl-1 pr-3 py-1 transition-colors target-min text-left',
                      artistOptionIndex(index) === selectedIndex
                        ? 'bg-accent-tint border-accent'
                        : 'bg-surface border-line-control hover:border-line-hover hover:bg-elevated',
                    ]"
                    data-testid="search-artist-chip"
                    @click="openLocalArtist(artist)"
                  >
                    <TrackCover :src="artist.imageUrl" :alt="artist.name" size-class="w-8 h-8" rounded="rounded-full" icon="person" />
                    <span class="text-sm font-medium text-ink truncate">{{ artist.name }}</span>
                    <span class="text-label-md text-ink-2 shrink-0">
                      {{ artist.albumCount }} {{ artist.albumCount === 1 ? 'album' : 'albums' }}
                    </span>
                  </button>
                </div>
                <div v-if="artists.length > 0 && artists.length < artistsTotal" class="flex justify-center pt-1">
                  <button
                    type="button"
                    class="btn btn--secondary btn--compact target-min"
                    data-testid="search-artists-load-more"
                    :disabled="isLoadingMoreArtists"
                    @click="loadMoreArtists"
                  >
                    {{ isLoadingMoreArtists ? 'Loading…' : `Load more (${artistsTotal - artists.length} left)` }}
                  </button>
                </div>
              </section>

              <!-- Albums -->
              <section
                v-if="albums.length > 0 || albumsError"
                class="space-y-2"
                data-testid="search-section-albums"
              >
                <div class="flex items-center justify-between gap-2">
                  <h2 class="text-title-md text-ink" data-testid="search-albums-count">
                    Albums<template v-if="albums.length > 0"> ({{ albums.length < albumsTotal ? `${albums.length} of ${albumsTotal}` : albums.length }})</template>
                  </h2>
                  <button
                    v-if="albums.length > 0 && albums.length < albumsTotal"
                    type="button"
                    class="text-xs font-medium text-accent-ink hover:underline target-min inline-flex items-center gap-1 shrink-0"
                    data-testid="search-albums-view-all"
                    @click="viewAllInLibrary('albums')"
                  >
                    View all in Library →
                  </button>
                </div>
                <ShellBanner
                  v-if="albumsError"
                  tone="warn"
                  data-testid="search-albums-error"
                >
                  Could not search albums: {{ albumsError }}
                </ShellBanner>
                <div v-if="albums.length > 0" class="grid grid-cols-1 sm:grid-cols-2 gap-2">
                  <button
                    v-for="(album, index) in albums"
                    :key="album.albumId"
                    type="button"
                    v-bind="combobox.optionAttrs(albumOptionIndex(index))"
                    :class="[
                      'flex items-center gap-3 rounded-lg border p-2 text-left transition-colors',
                      albumOptionIndex(index) === selectedIndex
                        ? 'bg-accent-tint border-accent'
                        : 'bg-surface border-line-control hover:border-line-hover hover:bg-elevated',
                    ]"
                    data-testid="search-album-card"
                    @click="openLocalAlbum(album)"
                  >
                    <TrackCover :src="album.coverArtUrl" :alt="album.title" size-class="w-12 h-12" />
                    <span class="min-w-0 flex-1">
                      <span class="block text-sm font-medium text-ink truncate">{{ album.title }}</span>
                      <span class="block text-xs text-ink-2 truncate">{{ album.artistName || 'Unknown Artist' }}</span>
                      <span class="block text-label-md text-ink-2">
                        {{ album.trackCount }} {{ album.trackCount === 1 ? 'track' : 'tracks' }}
                      </span>
                    </span>
                  </button>
                </div>
                <div v-if="albums.length > 0 && albums.length < albumsTotal" class="flex justify-center pt-1">
                  <button
                    type="button"
                    class="btn btn--secondary btn--compact target-min"
                    data-testid="search-albums-load-more"
                    :disabled="isLoadingMoreAlbums"
                    @click="loadMoreAlbums"
                  >
                    {{ isLoadingMoreAlbums ? 'Loading…' : `Load more (${albumsTotal - albums.length} left)` }}
                  </button>
                </div>
              </section>

              <!-- Tracks -->
              <section
                v-if="tracks.length > 0 || tracksError"
                class="space-y-2"
                data-testid="search-section-tracks"
              >
                <div class="flex items-center justify-between">
                  <h2 class="text-title-md text-ink" data-testid="search-tracks-count">
                    Tracks<template v-if="tracks.length > 0"> ({{ tracks.length < tracksTotal ? `${tracks.length} of ${tracksTotal}` : tracks.length }})</template>
                  </h2>
                </div>
                <ShellBanner
                  v-if="tracksError"
                  tone="warn"
                  data-testid="search-tracks-error"
                >
                  Could not search tracks: {{ tracksError }}
                </ShellBanner>

                <div v-if="tracks.length > 0" ref="trackListRef" class="rounded-lg border border-line bg-surface overflow-hidden">
                  <div :style="{ height: `${virtualTotalHeight}px`, position: 'relative', width: '100%' }">
                    <div :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
                      <div
                        v-for="(track, localIndex) in visibleTracks"
                        :key="track.id"
                        :style="{ height: `${rowHeight}px` }"
                        :class="[
                          'row-height box-border overflow-hidden relative flex items-center gap-4 px-4 hover:bg-elevated transition-colors border-b border-line last:border-0 cursor-pointer group',
                          density === 'compact' ? 'py-0.5' : 'py-2',
                          { 'bg-accent-tint': trackOptionIndex(virtualStartIndex + localIndex) === selectedIndex },
                        ]"
                        data-testid="search-result-row"
                        @click="playTrack(track)"
                        @contextmenu.prevent="openSearchTrackMenu($event, track)"
                      >
                        <div
                          v-bind="combobox.optionAttrs(trackOptionIndex(virtualStartIndex + localIndex))"
                          class="flex items-center gap-4 flex-1 min-w-0"
                        >
                          <!-- Index / Play icon -->
                          <div class="w-8 flex justify-center shrink-0">
                            <span class="text-sm text-ink-2 group-hover:hidden tabular-nums">{{ virtualStartIndex + localIndex + 1 }}</span>
                            <AppIcon :name="ICONS.media.play" size="lg" class="text-accent hidden group-hover:block" />
                          </div>

                          <!-- Art -->
                          <TrackCover
                            :src="track.cover_art_url"
                            :item-id="track.id"
                            :alt="track.album_name || track.title"
                            :size-class="density === 'compact' ? 'w-7 h-7' : 'w-10 h-10'"
                          />

                          <!-- Info -->
                          <div class="flex-1 min-w-0">
                            <div class="flex items-center gap-1 min-w-0">
                              <p class="font-medium text-ink truncate">{{ track.title }}</p>
                              <ExplicitBadge :explicit="track.explicit" />
                            </div>
                            <div class="flex items-center gap-1 text-sm text-ink-2 truncate">
                              <span class="hover:text-accent hover:underline transition-colors cursor-pointer" @click.stop="goToArtist(track)">{{ track.artist_name || 'Unknown Artist' }}</span>
                              <span>•</span>
                              <span class="hover:text-accent hover:underline transition-colors cursor-pointer" @click.stop="goToAlbum(track)">{{ track.album_name || 'Unknown Album' }}</span>
                            </div>
                          </div>
                        </div>

                        <FavoriteButton :id="track.id" :name="track.title" size="sm" class="relative z-10" />

                        <!-- Duration -->
                        <span class="text-sm text-ink-2 font-mono tabular-nums">{{ formatTrackDuration(track.duration_ms, { empty: '0:00', showHours: false }) }}</span>

                        <button
                          type="button"
                          class="relative z-10 btn btn--ghost btn--icon target-min opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
                          title="Show in Library"
                          aria-label="Show in Library"
                          data-testid="search-show-in-library"
                          @click.stop="showInLibrary(track)"
                        >
                          <AppIcon :name="ICONS.nav.library" size="md" />
                        </button>

                        <!-- Download button -->
                        <button
                          type="button"
                          class="relative z-10 btn btn--ghost btn--icon target-min opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
                          title="Download Track"
                          aria-label="Download Track"
                          @click.stop="downloadTrack(track)"
                        >
                          <AppIcon :name="ICONS.nav.downloads" size="md" />
                        </button>
                      </div>
                    </div>
                  </div>
                </div>
                <div v-if="tracks.length < tracksTotal" class="flex justify-center pt-2">
                  <button
                    type="button"
                    class="btn btn--secondary btn--compact target-min"
                    data-testid="search-load-more"
                    :disabled="isLoadingMore"
                    @click="loadMoreTracks"
                  >
                    {{ isLoadingMore ? 'Loading…' : `Load more (${tracksTotal - tracks.length} left)` }}
                  </button>
                </div>
              </section>
            </div>
          </div>

          <div
            v-else
            :id="segmentedPanelId('search-scope', 'providers')"
            role="tabpanel"
            :aria-labelledby="segmentedTabId('search-scope', 'providers')"
          >
            <!-- Job de descarga creado desde esta búsqueda (P17, #148) -->
            <DownloadJobStatusList
              v-if="catalogJobs.length"
              :jobs="catalogJobs"
              @open="openDownloads"
            />

            <ShellBanner
              v-if="catalogDownloadError"
              tone="error"
              class="mb-3 select-text"
              data-testid="catalog-download-error"
            >
              {{ catalogDownloadError }}
            </ShellBanner>

            <!-- Initial state -->
            <EmptyState
              v-if="!searchQuery.trim()"
              compact
              :icon="ICONS.library.findMatch"
              title="Search provider catalogs"
              hint="Type to search the active providers. Downloads stay in the download flow."
            />

            <!-- Ficha de álbum -->
            <CatalogAlbumDetail
              v-else-if="albumDetail"
              :album="albumDetail.album"
              :provider="albumDetail.provider"
              :section="albumTrackSection"
              :loading="detailLoading"
              :error="detailError"
              :selected-index="selectedIndex"
              :option-attrs="combobox.optionAttrs"
              @close="closeCatalogDetail"
              @play="playDetailTrack"
              @queue="queueDetailTrack"
              @download="downloadDetailTrack"
              @download-album="downloadDetailAlbum"
              @open-artist="openArtistByName"
            />

            <!-- Ficha de artista -->
            <CatalogArtistDetail
              v-else-if="artistDetail"
              :name="artistDetail.name"
              :image-url="artistDetail.imageUrl"
              :album-count="artistDetail.albumCount"
              :provider="artistDetail.provider"
              :section="artistAlbumSection"
              :loading="detailLoading"
              :error="detailError"
              :selected-index="selectedIndex"
              :option-attrs="combobox.optionAttrs"
              @close="closeCatalogDetail"
              @open-album="openAlbumFromArtist"
            />

            <!-- Resultados agrupados por proveedor y tipo -->
            <CatalogProviderResults
              v-else
              :response="catalogResponse"
              :loading="catalogLoading"
              :error="catalogError"
              :query="searchQuery"
              :account-labels="accountLabels"
              :selected-index="selectedIndex"
              :option-attrs="combobox.optionAttrs"
              @play="playCatalogTrack"
              @queue="queueCatalogTrack"
              @download="downloadCatalogTrack"
              @download-album="downloadCatalogAlbum"
              @open-album="openCatalogAlbum"
              @open-artist="openCatalogArtist"
              @retry="retryCatalogSearch"
            />
          </div>
        </div>

        <!-- Keyboard hints footer -->
        <div class="page-gutter py-2 bg-shell border-t border-line flex items-center justify-between text-xs text-ink-2 shrink-0">
          <span v-if="activeTab === 'library'">↑↓ to select · Enter to open or play · Shift+Enter to show in Library</span>
          <span v-else>↑↓ to select · Enter to open or play</span>
          <span>Esc to close</span>
        </div>
        <ContextMenu
          :open="!!searchTrackMenuAt"
          :x="searchTrackMenuAt?.x ?? 0"
          :y="searchTrackMenuAt?.y ?? 0"
          :items="searchTrackMenuItems"
          testid-prefix="search-context"
          @close="searchTrackMenuAt = null"
        />
  </BaseModal>
</template>

<script setup lang="ts">
/**
 * Search as a modal (R17).
 *
 * It used to be a view with its own sidebar tab and its own `/search` route.
 * It is now a modal layer opened from the navbar button and the `Ctrl+F`
 * shortcut, so it is the only possible entry point.
 */
import { isAccountBlocked } from '@/utils/serviceConnection'
import { computed, nextTick, onBeforeUnmount, onMounted, onUnmounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { queryLibraryAlbums, queryLibraryArtists, searchTracks } from '@/api/library'
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation'
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue'
import { catalogAlbumTracks, catalogArtistAlbums, catalogSearchProviders } from '@/api/catalogSearch'
import {
  type CatalogDownloadTrack,
} from '@/api/downloadJobs'
import { getAccounts } from '@/api/accounts'
import { downloadQualityLabelForCaps, getGlobalMaxQuality, getQualityPreferences } from '@/api/settings'
import { useToast } from '@/composables/useToast'
import { formatActionError } from '@/composables/useActionError'
import { LIBRARY_TABS, LIBRARY_URL_KEYS, type LibraryTabId } from '@/composables/libraryUrlState'
import { playFailureToast } from '@/utils/playFailure'
import { usePlayer } from '@/composables/usePlayer'
import { useTrackedDownloadJobs } from '@/composables/useTrackedDownloadJobs'
import { useCombobox } from '@/composables/useCombobox'
import TrackCover from '@/components/TrackCover.vue'
import FavoriteButton from '@/components/FavoriteButton.vue'
import { AppIcon, BaseModal, EmptyState, ExplicitBadge, SegmentedTabs, ShellBanner, segmentedPanelId, segmentedTabId, type SegmentedTabItem } from '@/components/ui'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { trackMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import { useDensity } from '@/composables/useDensity'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import { formatTrackDuration, toPlayerTrack } from '@/utils/playerTrack'
import { ICONS } from '@/design/icons'
import DownloadJobStatusList from '@/components/DownloadJobStatusList.vue'
import CatalogAlbumDetail from '@/components/search/CatalogAlbumDetail.vue'
import CatalogArtistDetail from '@/components/search/CatalogArtistDetail.vue'
import CatalogProviderResults from '@/components/search/CatalogProviderResults.vue'
import type {
  CatalogAlbum,
  CatalogArtist,
  CatalogProviderSearch,
  CatalogSearchResponse,
  CatalogSection,
  CatalogTrack,
} from '@/api/types/catalogSearch'
import type { Account, LibraryAlbumRow, LibraryArtistRow, LibraryTrack } from '@/api/types'

/** D-27: consulta con la que se abre el buscador. */
const props = defineProps<{ initialQuery?: string; initialTab?: 'library' | 'providers' }>()

const emit = defineEmits<{ close: [] }>()

const router = useRouter()
const toast = useToast()
const player = usePlayer()
const entityActions = useEntityActions()
const { density } = useDensity()

const searchTrackMenuAt = ref<{ x: number; y: number; track: LibraryTrack } | null>(null)
function openSearchTrackMenu(event: MouseEvent, track: LibraryTrack) {
  searchTrackMenuAt.value = { x: event.clientX, y: event.clientY, track }
}
const searchTrackMenuItems = computed<MenuItem[]>(() => {
  const track = searchTrackMenuAt.value?.track
  if (!track) return []
  const subject = {
    id: track.id,
    title: track.display_title || track.title,
    artist: track.artist_name || 'Unknown Artist',
    album: track.album_name || null,
    albumId: track.album_id ?? null,
    artistId: track.artist_id ?? null,
    coverUrl: track.cover_art_url || null,
    durationMs: track.duration_ms ?? null,
    quality: track.download_quality || track.quality || null,
    explicit: track.explicit ?? null,
    services: (track.services ?? '').split(',').map(s => s.trim()).filter(Boolean),
    downloadStatus: track.download_status ?? null,
  }
  return trackMenu(subject, {
    ...entityActions.trackHandlers(subject, { before: () => leaveSearch() }),
    playNow: () => playTrack(track),
    download: () => downloadTrack(track),
    trailing: [
      { id: 'show-in-library', label: 'Show in library', icon: 'library_music', separatorBefore: true, run: () => showInLibrary(track) },
    ],
  })
})

type SearchTab = 'library' | 'providers'

const searchScopeTabs: SegmentedTabItem[] = [
  { value: 'library', label: 'Library', icon: ICONS.nav.library, testid: 'search-tab-library' },
  { value: 'providers', label: 'Providers', icon: ICONS.sync.hub, testid: 'search-tab-providers' },
]

/**
 * Ficha abierta dentro de la pestaña de proveedores. El gateway no navega el
 * catálogo completo: la ficha recuerda el proveedor y la identidad que el
 * usuario ya está mirando para pedir solo su página acotada.
 */
type CatalogDetail =
  | { kind: 'album'; album: CatalogAlbum; provider: CatalogProviderSearch }
  | {
      kind: 'artist'
      name: string
      imageUrl: string | null
      albumCount: number | null
      provider: CatalogProviderSearch
    }

const activeTab = ref<SearchTab>('library')
const searchQuery = ref('')
const artists = ref<LibraryArtistRow[]>([])
const artistsTotal = ref(0)
const artistsError = ref<string | null>(null)
const albums = ref<LibraryAlbumRow[]>([])
const albumsTotal = ref(0)
const albumsError = ref<string | null>(null)
const tracks = ref<LibraryTrack[]>([])
const tracksError = ref<string | null>(null)
const isLoading = ref(false)
const searchInput = ref<HTMLInputElement | null>(null)
let debounceTimer: ReturnType<typeof setTimeout> | null = null

const hasAnyLocalResults = computed(() =>
  artists.value.length > 0 || albums.value.length > 0 || tracks.value.length > 0,
)

/** Combined failure when no local section returned results; separates error from "no results". */
const localSearchError = computed<string | null>(() => {
  if (hasAnyLocalResults.value) return null
  const errors = [tracksError.value, albumsError.value, artistsError.value].filter(
    (msg): msg is string => Boolean(msg),
  )
  return errors.length > 0 ? errors[0] : null
})

const catalogResponse = ref<CatalogSearchResponse | null>(null)
const catalogResultsQuery = ref('')
const catalogLoading = ref(false)
const catalogError = ref<string | null>(null)
let catalogRequestId = 0

const catalogDetail = ref<CatalogDetail | null>(null)
const albumDetail = computed(() =>
  catalogDetail.value?.kind === 'album' ? catalogDetail.value : null,
)
const artistDetail = computed(() =>
  catalogDetail.value?.kind === 'artist' ? catalogDetail.value : null,
)
const albumTrackSection = ref<CatalogSection<CatalogTrack> | null>(null)
const artistAlbumSection = ref<CatalogSection<CatalogAlbum> | null>(null)
const detailLoading = ref(false)
const detailError = ref<string | null>(null)
let detailRequestId = 0

// P17 (#148): los jobs de descarga creados desde la búsqueda se muestran con
// el mismo contrato D07 que el panel de Descargas.
const {
  jobs: catalogJobs,
  track: trackCatalogJob,
  ensureListening: ensureCatalogJobListening,
} = useTrackedDownloadJobs()
const catalogDownloadError = ref<string | null>(null)
const catalogDownloadBusy = ref(false)
const accounts = ref<Account[]>([])
let accountsRequest: Promise<void> | null = null

const accountLabels = computed<Record<number, string>>(() => {
  const labels: Record<number, string> = {}
  for (const account of accounts.value) {
    const label = account.display_name?.trim() || account.email?.trim()
    if (label) labels[account.id] = label
  }
  return labels
})

function close() {
  emit('close')
}

async function downloadTrack(track: LibraryTrack) {
  try {
    const res = await enqueueDownloads({ target: 'tracks', trackIds: [track.id], allowFallback: true })
    const refusal = enqueueRefusal(res)
    if (refusal) toast.warning('Not queued', `${track.title}: ${refusal}`)
    else toast.success('Queued for download', track.title)
  } catch (error: unknown) {
    const errStr = formatActionError(error, 'Could not queue download.')
    if (errStr.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', `Track "${track.title}" has no available provider source.`)
    } else {
      toast.error(`Failed to enqueue: ${errStr}`)
    }
  }
}

function switchTab(tab: SearchTab) {
  if (activeTab.value === tab) return
  activeTab.value = tab
  resetCatalogDetail()
  selectedIndex.value = activeOptionsCount.value > 0 ? 0 : -1
  if (tab === 'providers') void ensureAccountsLoaded()

  const query = searchQuery.value.trim()
  if (!query) return
  if (tab === 'library') {
    // X-04: se vuelve a buscar si los resultados son de otra consulta.
    if (!hasAnyLocalResults.value || resultsQuery.value !== query) void performSearch(query)
  } else if (!catalogResponse.value || catalogResultsQuery.value !== query) {
    void performCatalogSearch(query)
  }
}

function resetCatalogDetail() {
  detailRequestId += 1
  catalogDetail.value = null
  albumTrackSection.value = null
  artistAlbumSection.value = null
  detailLoading.value = false
  detailError.value = null
}

function closeCatalogDetail() {
  resetCatalogDetail()
  selectedIndex.value = providerOptions.value.length > 0 ? 0 : -1
}

function resetProviderSearch() {
  catalogRequestId += 1
  catalogResponse.value = null
  catalogResultsQuery.value = ''
  catalogError.value = null
  catalogDownloadError.value = null
  catalogLoading.value = false
  resetCatalogDetail()
}

async function performCatalogSearch(query: string) {
  const trimmed = query.trim()
  if (!trimmed) return
  const requestId = ++catalogRequestId
  catalogLoading.value = true
  catalogError.value = null
  catalogResponse.value = null
  catalogResultsQuery.value = ''
  resetCatalogDetail()
  try {
    const result = await catalogSearchProviders(trimmed)
    if (requestId !== catalogRequestId) return
    catalogResponse.value = result
    catalogResultsQuery.value = trimmed
    if (activeTab.value === 'providers') {
      selectedIndex.value = providerOptions.value.length > 0 ? 0 : -1
    }
  } catch (error) {
    if (requestId !== catalogRequestId) return
    catalogError.value = formatActionError(error, 'Could not search catalog providers.')
  } finally {
    if (requestId === catalogRequestId) catalogLoading.value = false
  }
}

function retryCatalogSearch() {
  const query = searchQuery.value.trim()
  if (query) void performCatalogSearch(query)
}

async function loadAlbumTracks(album: CatalogAlbum, provider: CatalogProviderSearch) {
  const requestId = ++detailRequestId
  albumTrackSection.value = null
  detailLoading.value = true
  detailError.value = null
  try {
    const section = await catalogAlbumTracks(provider.provider, album.title, album.artist)
    if (requestId !== detailRequestId) return
    albumTrackSection.value = section
    if (activeTab.value === 'providers') {
      selectedIndex.value = providerOptions.value.length > 0 ? 0 : -1
    }
  } catch (error) {
    if (requestId !== detailRequestId) return
    detailError.value = formatActionError(error, 'Could not load album tracks.')
  } finally {
    if (requestId === detailRequestId) detailLoading.value = false
  }
}

async function loadArtistAlbums(name: string, provider: CatalogProviderSearch) {
  const requestId = ++detailRequestId
  artistAlbumSection.value = null
  detailLoading.value = true
  detailError.value = null
  try {
    const section = await catalogArtistAlbums(provider.provider, name)
    if (requestId !== detailRequestId) return
    artistAlbumSection.value = section
    if (activeTab.value === 'providers') {
      selectedIndex.value = providerOptions.value.length > 0 ? 0 : -1
    }
  } catch (error) {
    if (requestId !== detailRequestId) return
    detailError.value = formatActionError(error, 'Could not load artist albums.')
  } finally {
    if (requestId === detailRequestId) detailLoading.value = false
  }
}

async function openCatalogAlbum(album: CatalogAlbum, provider: CatalogProviderSearch) {
  artistAlbumSection.value = null
  catalogDetail.value = { kind: 'album', album, provider }
  await loadAlbumTracks(album, provider)
}

async function openCatalogArtist(artist: CatalogArtist, provider: CatalogProviderSearch) {
  albumTrackSection.value = null
  catalogDetail.value = {
    kind: 'artist',
    name: artist.name,
    imageUrl: artist.image_url,
    albumCount: artist.album_count,
    provider,
  }
  await loadArtistAlbums(artist.name, provider)
}

function openArtistByName(name: string) {
  const detail = catalogDetail.value
  if (!detail) return
  albumTrackSection.value = null
  catalogDetail.value = {
    kind: 'artist',
    name,
    imageUrl: null,
    albumCount: null,
    provider: detail.provider,
  }
  void loadArtistAlbums(name, detail.provider)
}

function openAlbumFromArtist(album: CatalogAlbum) {
  const detail = catalogDetail.value
  if (!detail) return
  void openCatalogAlbum(album, detail.provider)
}

/**
 * Proyección para la cola efímera: identidad del proveedor, sin `tracks.id`
 * de biblioteca. La descarga queda fuera (P17, #148).
 */
function providerItemFor(
  track: CatalogTrack,
  provider: CatalogProviderSearch,
  album?: CatalogAlbum | null,
) {
  if (provider.service_id === null) {
    toast.error('Provider unavailable', `${provider.provider} has no service id; reconnect the provider.`)
    return null
  }
  return {
    serviceId: provider.service_id,
    serviceTrackId: track.id,
    title: track.title,
    artist: track.artist || album?.artist || null,
    album: track.album ?? album?.title ?? null,
    coverUrl: album?.cover_url ?? null,
  }
}

async function playCatalogTrack(
  track: CatalogTrack,
  provider: CatalogProviderSearch,
  album?: CatalogAlbum | null,
) {
  if (!provider.supports_playback) {
    toast.error('Playback not available', `${provider.provider} is catalog-only: it doesn't provide a stream.`)
    return
  }
  const item = providerItemFor(track, provider, album)
  if (!item) return
  try {
    await player.playProviderItem(item)
  } catch (error) {
    toast.error('Could not play from catalog', formatActionError(error, 'Could not play this catalog track.'))
  }
}

async function queueCatalogTrack(
  track: CatalogTrack,
  provider: CatalogProviderSearch,
  album?: CatalogAlbum | null,
) {
  if (!provider.supports_playback) {
    toast.error('Playback not available', `${provider.provider} is catalog-only: it doesn't provide a stream.`)
    return
  }
  const item = providerItemFor(track, provider, album)
  if (!item) return
  try {
    const outcome = await player.enqueueProvider(item)
    toast.success(
      outcome === 'started' ? 'Playing from catalog' : 'Queued from catalog',
      track.title,
    )
  } catch (error) {
    toast.error('Could not queue from catalog', formatActionError(error, 'Could not add this catalog track to the queue.'))
  }
}

/**
 * La cuenta de la búsqueda manda: si el backend ya sabe que no tiene
 * streaming, descargar solo produciría previews de 30 s (Qobuz). `null` en
 * `streaming_entitled` es «desconocido», que no es evidencia de nada.
 */
function downloadBlockedReason(provider: CatalogProviderSearch): string | null {
  if (provider.service_id === null) {
    return `${provider.provider} has no service id; reconnect the provider before downloading.`
  }
  if (!provider.supports_download) {
    return `${provider.provider} is catalog-only: it cannot deliver downloads. Connect Qobuz or Tidal to download a matched track.`
  }
  if (provider.account_id === null) return null
  const account = accounts.value.find(item => item.id === provider.account_id)
  if (!account) return null
  if (isAccountBlocked(account)) {
    return `${provider.provider} blocked this account. Contact ${provider.provider} support.`
  }
  if (account.credentials_invalid) {
    return `${provider.provider} account needs to be reconnected before downloading.`
  }
  if (account.state && account.state !== 'enabled') {
    return `${provider.provider} account is ${account.state}; enable it before downloading.`
  }
  if (account.streaming_entitled === false) {
    return `${provider.provider} account has no streaming entitlement, so downloads are disabled. Reconnect or upgrade the account.`
  }
  return null
}

async function ensureAccountsLoaded(): Promise<void> {
  if (accountsRequest) return accountsRequest
  accountsRequest = getAccounts()
    .then((list) => {
      accounts.value = Array.isArray(list) ? list : []
    })
    .catch(() => {
      // Sin cuentas cargadas no se bloquea por suposición: el backend aplica
      // el derecho real y devuelve un error tipado si no hay.
      accounts.value = []
      accountsRequest = null
    })
  return accountsRequest
}

/** El prefijo tipado viene del comando; el texto humano se compone aquí. */
function downloadErrorMessage(error: unknown): string {
  const raw = formatActionError(error, 'Could not start download.')
  if (raw.includes('NotEntitled')) {
    return 'This provider account has no streaming entitlement, so the download was not queued.'
  }
  if (raw.includes('AccountReconnectRequired') || raw.includes('logged_out')) {
    return 'This provider account needs to be reconnected before downloading.'
  }
  if (raw.includes('AccountDisabled')) {
    return 'This provider account is disabled; enable it before downloading.'
  }
  if (raw.includes('NoAccount') || raw.includes('UnknownProvider')) {
    return 'No usable account is connected for this provider.'
  }
  if (raw.includes('ProviderDoesNotSupportDownload')) {
    return 'This provider can stream but cannot deliver downloads.'
  }
  if (raw.includes('AccountProviderMismatch')) {
    return 'The selected account does not belong to this provider.'
  }
  return raw
}

function reportDownloadError(message: string) {
  catalogDownloadError.value = message
  toast.error('Download not available', message)
}

function catalogDownloadItem(
  track: CatalogTrack,
  album?: CatalogAlbum | null,
): CatalogDownloadTrack {
  return {
    serviceTrackId: track.id,
    title: track.title,
    artist: track.artist || album?.artist || null,
    album: track.album ?? album?.title ?? null,
    isrc: track.isrc,
    durationMs: track.duration_ms,
  }
}

async function submitCatalogDownload(
  label: string,
  provider: CatalogProviderSearch,
  items: CatalogDownloadTrack[],
): Promise<void> {
  if (catalogDownloadBusy.value) return
  catalogDownloadError.value = null
  await ensureAccountsLoaded()
  const blocked = downloadBlockedReason(provider)
  if (blocked) {
    reportDownloadError(blocked)
    return
  }
  if (items.length === 0) {
    reportDownloadError('This result has no tracks the provider can serve.')
    return
  }
  catalogDownloadBusy.value = true
  try {
    // Escuchar antes de crear evita perder el evento inicial del job.
    await ensureCatalogJobListening()
    // Mejor disponible: techo global del usuario y tope del proveedor. El
    // worker vuelve a aplicar el min por servicio (S203) antes de resolver,
    // así que aquí nunca se fija `lossless` a mano.
    const [globalMaxQuality, qualityPreferences] = await Promise.all([
      getGlobalMaxQuality(),
      getQualityPreferences().catch(() => []),
    ])
    const serviceCap = Array.isArray(qualityPreferences)
      ? qualityPreferences.find(
          pref => pref.service_name?.toLowerCase() === provider.provider.toLowerCase(),
        )?.max_quality
      : undefined
    const created = await enqueueDownloads({
      target: 'catalog',
      request: {
        serviceId: provider.service_id as number,
        accountId: provider.account_id ?? undefined,
        label,
        qualityPreference: downloadQualityLabelForCaps(globalMaxQuality, serviceCap),
        allowFallback: true,
        items,
      },
    })
    trackCatalogJob(created.jobId, label)
    toast.success(
      'Download job created',
      `Job #${created.jobId} · ${created.requested} track${created.requested === 1 ? '' : 's'}${created.skipped > 0 ? ` · ${created.skipped} already queued` : ''}.`,
    )
  } catch (error) {
    reportDownloadError(downloadErrorMessage(error))
  } finally {
    catalogDownloadBusy.value = false
  }
}

async function downloadCatalogTrack(
  track: CatalogTrack,
  provider: CatalogProviderSearch,
  album?: CatalogAlbum | null,
): Promise<void> {
  await submitCatalogDownload(track.title, provider, [catalogDownloadItem(track, album)])
}

async function downloadCatalogAlbum(
  album: CatalogAlbum,
  provider: CatalogProviderSearch,
): Promise<void> {
  catalogDownloadError.value = null
  await ensureAccountsLoaded()
  if (provider.service_id === null) {
    reportDownloadError(downloadBlockedReason(provider) ?? 'Provider unavailable')
    return
  }

  const detail = catalogDetail.value
  const loadedHere =
    detail?.kind === 'album' && detail.album.id === album.id && detail.provider.provider === provider.provider
  let section = loadedHere ? albumTrackSection.value : null

  if (!section) {
    try {
      section = await catalogAlbumTracks(provider.provider, album.title, album.artist)
    } catch (error) {
      reportDownloadError(downloadErrorMessage(error))
      return
    }
  }

  if (section?.error) {
    reportDownloadError(`Could not read the album from ${provider.provider}: ${section.error.message}`)
    return
  }
  const tracks = section?.page?.items ?? []
  if (tracks.length === 0) {
    reportDownloadError(`No tracks for "${album.title}" were found in ${provider.provider}.`)
    return
  }

  const label = album.artist ? `${album.title} — ${album.artist}` : album.title
  await submitCatalogDownload(label, provider, tracks.map(track => catalogDownloadItem(track, album)))
}

function downloadDetailTrack(track: CatalogTrack) {
  const detail = catalogDetail.value
  if (detail?.kind !== 'album') return
  void downloadCatalogTrack(track, detail.provider, detail.album)
}

function downloadDetailAlbum() {
  const detail = catalogDetail.value
  if (detail?.kind !== 'album') return
  void downloadCatalogAlbum(detail.album, detail.provider)
}

/** Cierra el buscador y lleva al panel donde el job sigue su vida. */
function openDownloads() {
  leaveSearch()
  void router.push({ name: 'Downloads' })
}

function playDetailTrack(track: CatalogTrack) {
  const detail = catalogDetail.value
  if (detail?.kind !== 'album') return
  void playCatalogTrack(track, detail.provider, detail.album)
}

function queueDetailTrack(track: CatalogTrack) {
  const detail = catalogDetail.value
  if (detail?.kind !== 'album') return
  void queueCatalogTrack(track, detail.provider, detail.album)
}

function resetLocalResults() {
  staleTrackIds = new Set()
  resetVirtualScroll()
  artists.value = []
  artistsTotal.value = 0
  artistsError.value = null
  isLoadingMoreArtists.value = false
  albums.value = []
  albumsTotal.value = 0
  albumsError.value = null
  isLoadingMoreAlbums.value = false
  tracks.value = []
  tracksTotal.value = 0
  tracksError.value = null
  isLoadingMore.value = false
}

function clearSearch() {
  // X-04: el temporizador pendiente traía de vuelta los resultados viejos.
  if (debounceTimer) clearTimeout(debounceTimer)
  libraryRequestId += 1
  isLoading.value = false
  resultsQuery.value = ''
  searchQuery.value = ''
  resetLocalResults()
  resetProviderSearch()
  searchInput.value?.focus()
}

function handleInput() {
  if (debounceTimer) clearTimeout(debounceTimer)

  const query = searchQuery.value.trim()
  artistsError.value = null
  albumsError.value = null
  tracksError.value = null
  catalogError.value = null
  catalogDownloadError.value = null

  if (!query) {
    libraryRequestId += 1
    resetLocalResults()
    resultsQuery.value = ''
    isLoading.value = false
    resetProviderSearch()
    return
  }

  if (activeTab.value === 'library') {
    isLoading.value = true
    debounceTimer = setTimeout(() => {
      void performSearch(query)
    }, 500)
    return
  }

  catalogRequestId += 1
  catalogLoading.value = true
  catalogResponse.value = null
  resetCatalogDetail()
  debounceTimer = setTimeout(() => {
    void performCatalogSearch(query)
  }, 500)
}

// X-03/X-04: cada búsqueda lleva su número; una respuesta vieja no pisa a la
// nueva. Los resultados recuerdan su consulta y traen el total para «Load
// more» en vez de cortar en 50 sin decirlo.
const SEARCH_PAGE = 50
const SEARCH_REFRESH_CAP = SEARCH_PAGE * 2
const SEARCH_VIRTUAL_OVERSCAN = 6
const LOCAL_ENTITY_LIMIT = 6
let libraryRequestId = 0
const resultsQuery = ref('')
const tracksTotal = ref(0)
const isLoadingMore = ref(false)
const isLoadingMoreArtists = ref(false)
const isLoadingMoreAlbums = ref(false)
/** Loaded rows a capped refresh did not re-read; they refresh when they show. */
let staleTrackIds = new Set<number>()

// Artists and albums sit above the tracks in the same scroller, so the window
// is measured from where the track list starts.
const trackListRef = ref<HTMLElement | null>(null)
const trackListOffset = () => trackListRef.value?.offsetTop ?? 0
const rowHeight = computed(() => DENSITY_ROW_HEIGHTS.track[density.value])
const {
  containerRef: resultsContainerRef,
  viewportHeight: virtualViewportHeight,
  totalHeight: virtualTotalHeight,
  startIndex: virtualStartIndex,
  offsetY: virtualOffsetY,
  visibleItems: visibleTracks,
  handleScroll: handleVirtualScroll,
  reset: resetVirtualScroll,
  scrollToOffset: scrollVirtualToOffset,
} = useVirtualWindow(tracks, {
  rowHeight,
  overscan: SEARCH_VIRTUAL_OVERSCAN,
  initialViewportHeight: 520,
  listOffset: trackListOffset,
  onScrollMeasured: (scrollBottom) => {
    if (activeTab.value !== 'library') return
    if (scrollBottom < 200) void loadMoreTracks()
    if (!isLoadingMore.value) void refreshStaleTracks()
  },
})
let isRefreshingStale = false

async function refreshStaleTracks() {
  if (isRefreshingStale || !visibleTracks.value.some(track => staleTrackIds.has(track.id))) return
  isRefreshingStale = true
  try {
    await refreshResults()
  } finally {
    isRefreshingStale = false
  }
}

function localArtistQuery(query: string, offset = 0, limit = LOCAL_ENTITY_LIMIT) {
  return {
    text: query,
    serviceIds: [],
    accountIds: [],
    sort: 'name' as const,
    direction: 'asc' as const,
    offset,
    limit,
  }
}

function localAlbumQuery(query: string, offset = 0, limit = LOCAL_ENTITY_LIMIT) {
  return {
    text: query,
    serviceIds: [],
    accountIds: [],
    coverage: [],
    sort: 'title' as const,
    direction: 'asc' as const,
    offset,
    limit,
  }
}

function syncTrackVirtualWindow() {
  void nextTick(() => {
    const el = resultsContainerRef.value
    if (el && activeTab.value === 'library') {
      handleVirtualScroll({ target: el } as unknown as Event)
    }
  })
}

async function performSearch(rawQuery: string) {
  // Results are tagged with the trimmed query, which is what Enter compares.
  const query = rawQuery.trim()
  if (!query) return
  const requestId = ++libraryRequestId
  isLoading.value = true
  artistsError.value = null
  albumsError.value = null
  tracksError.value = null
  isLoadingMoreArtists.value = false
  isLoadingMoreAlbums.value = false
  isLoadingMore.value = false
  try {
    const [tracksRes, albumsRes, artistsRes] = await Promise.allSettled([
      searchTracks(query, 0, SEARCH_PAGE),
      queryLibraryAlbums(localAlbumQuery(query)),
      queryLibraryArtists(localArtistQuery(query)),
    ])
    if (requestId !== libraryRequestId) return

    if (artistsRes.status === 'fulfilled') {
      artists.value = artistsRes.value?.artists ?? []
      artistsTotal.value = Math.max(artistsRes.value?.total ?? 0, artists.value.length)
    } else {
      console.error('Artist search failed:', artistsRes.reason)
      artists.value = []
      artistsTotal.value = 0
      artistsError.value = formatActionError(artistsRes.reason, 'Could not search artists.')
    }

    if (albumsRes.status === 'fulfilled') {
      albums.value = albumsRes.value?.albums ?? []
      albumsTotal.value = Math.max(albumsRes.value?.total ?? 0, albums.value.length)
    } else {
      console.error('Album search failed:', albumsRes.reason)
      albums.value = []
      albumsTotal.value = 0
      albumsError.value = formatActionError(albumsRes.reason, 'Could not search albums.')
    }

    if (tracksRes.status === 'fulfilled') {
      tracks.value = tracksRes.value?.tracks ?? []
      tracksTotal.value = Math.max(tracksRes.value?.total ?? 0, tracks.value.length)
    } else {
      console.error('Search failed:', tracksRes.reason)
      tracks.value = []
      tracksTotal.value = 0
      tracksError.value = formatActionError(tracksRes.reason, 'Could not search tracks.')
    }

    staleTrackIds = new Set()
    resultsQuery.value = query
    selectedIndex.value = localOptions.value.length > 0 ? 0 : -1
    resetVirtualScroll()
  } finally {
    if (requestId === libraryRequestId) isLoading.value = false
  }
}

async function loadMoreArtists() {
  const query = resultsQuery.value
  if (!query || isLoadingMoreArtists.value || artists.value.length >= artistsTotal.value) return
  const requestId = libraryRequestId
  const selectedKey = localOptions.value[selectedIndex.value]?.key
  isLoadingMoreArtists.value = true
  artistsError.value = null
  try {
    const result = await queryLibraryArtists(localArtistQuery(query, artists.value.length, LOCAL_ENTITY_LIMIT))
    if (requestId !== libraryRequestId) return
    const incoming = result?.artists ?? []
    const seen = new Set(artists.value.map(a => a.artistId))
    artists.value = [...artists.value, ...incoming.filter(a => !seen.has(a.artistId))]
    if (incoming.length === 0) {
      artistsTotal.value = artists.value.length
    } else if (typeof result?.total === 'number') {
      artistsTotal.value = Math.max(result.total, artists.value.length)
    }
    if (selectedKey) {
      const kept = localOptions.value.findIndex(opt => opt.key === selectedKey)
      if (kept >= 0) selectedIndex.value = kept
    }
    syncTrackVirtualWindow()
  } catch (error) {
    if (requestId === libraryRequestId) {
      artistsError.value = formatActionError(error, 'Could not load more artists.')
    }
  } finally {
    if (requestId === libraryRequestId) isLoadingMoreArtists.value = false
  }
}

async function loadMoreAlbums() {
  const query = resultsQuery.value
  if (!query || isLoadingMoreAlbums.value || albums.value.length >= albumsTotal.value) return
  const requestId = libraryRequestId
  const selectedKey = localOptions.value[selectedIndex.value]?.key
  isLoadingMoreAlbums.value = true
  albumsError.value = null
  try {
    const result = await queryLibraryAlbums(localAlbumQuery(query, albums.value.length, LOCAL_ENTITY_LIMIT))
    if (requestId !== libraryRequestId) return
    const incoming = result?.albums ?? []
    const seen = new Set(albums.value.map(a => a.albumId))
    albums.value = [...albums.value, ...incoming.filter(a => !seen.has(a.albumId))]
    if (incoming.length === 0) {
      albumsTotal.value = albums.value.length
    } else if (typeof result?.total === 'number') {
      albumsTotal.value = Math.max(result.total, albums.value.length)
    }
    if (selectedKey) {
      const kept = localOptions.value.findIndex(opt => opt.key === selectedKey)
      if (kept >= 0) selectedIndex.value = kept
    }
    syncTrackVirtualWindow()
  } catch (error) {
    if (requestId === libraryRequestId) {
      albumsError.value = formatActionError(error, 'Could not load more albums.')
    }
  } finally {
    if (requestId === libraryRequestId) isLoadingMoreAlbums.value = false
  }
}

async function loadMoreTracks() {
  const query = resultsQuery.value
  if (!query || isLoadingMore.value || tracks.value.length >= tracksTotal.value) return
  const requestId = libraryRequestId
  isLoadingMore.value = true
  try {
    const result = await searchTracks(query, tracks.value.length, SEARCH_PAGE)
    if (requestId !== libraryRequestId) return
    const seen = new Set(tracks.value.map(t => t.id))
    tracks.value = [...tracks.value, ...(result?.tracks ?? []).filter(t => !seen.has(t.id))]
    if ((result?.tracks ?? []).length === 0) tracksTotal.value = tracks.value.length
  } catch (error) {
    if (requestId === libraryRequestId) {
      tracksError.value = formatActionError(error, 'Could not load more tracks.')
    }
  } finally {
    isLoadingMore.value = false
  }
}

async function playTrack(track: LibraryTrack) {
  try {
    await player.play(toPlayerTrack(track, { artist: 'Unknown Artist' }))
  } catch (err) {
    // C-44: el fallo se ve, con la causa, como en Library.
    const { title, detail } = playFailureToast(track.title, err, track.download_status ? track.download_status === 'downloaded' : undefined)
    toast.error(title, detail)
  }
}

/** X-59: from the full player, navigating must not happen behind it. */
function leaveSearch() {
  player.closeFullscreen()
  close()
}

const libraryTabPathById = Object.fromEntries(
  LIBRARY_TABS.map(tab => [tab.id, tab.path]),
) as Record<LibraryTabId, string>

function viewAllInLibrary(tab: Extract<LibraryTabId, 'artists' | 'albums'>) {
  const query = resultsQuery.value || searchQuery.value.trim()
  leaveSearch()
  void router.push({
    path: libraryTabPathById[tab],
    query: query ? { [LIBRARY_URL_KEYS.text]: query } : {},
  })
}

function showInLibrary(track: LibraryTrack) {
  leaveSearch()
  router.push({ path: '/library', query: { track: String(track.id) } })
}

function openLocalArtist(artist: LibraryArtistRow) {
  leaveSearch()
  router.push({ name: 'ArtistDetail', params: { id: artist.artistId.toString() } })
}

function openLocalAlbum(album: LibraryAlbumRow) {
  leaveSearch()
  router.push({ name: 'AlbumDetail', params: { id: album.albumId.toString() } })
}

function goToArtist(track: LibraryTrack) {
  if (!track.artist_id) return
  leaveSearch()
  router.push({ name: 'ArtistDetail', params: { id: track.artist_id.toString() } })
}

function goToAlbum(track: LibraryTrack) {
  if (!track.album_id) return
  leaveSearch()
  router.push({ name: 'AlbumDetail', params: { id: track.album_id.toString() } })
}

type LocalSearchOption =
  | { kind: 'artist'; key: string; artist: LibraryArtistRow }
  | { kind: 'album'; key: string; album: LibraryAlbumRow }
  | { kind: 'track'; key: string; track: LibraryTrack }

type ProviderSearchOption =
  | { kind: 'detail-track'; key: string; track: CatalogTrack }
  | { kind: 'detail-album'; key: string; album: CatalogAlbum }
  | { kind: 'provider-track'; key: string; track: CatalogTrack; provider: CatalogProviderSearch }
  | { kind: 'provider-album'; key: string; album: CatalogAlbum; provider: CatalogProviderSearch }
  | { kind: 'provider-artist'; key: string; artist: CatalogArtist; provider: CatalogProviderSearch }

const localOptions = computed<LocalSearchOption[]>(() => [
  ...artists.value.map((artist): LocalSearchOption => ({ kind: 'artist', key: `artist:${artist.artistId}`, artist })),
  ...albums.value.map((album): LocalSearchOption => ({ kind: 'album', key: `album:${album.albumId}`, album })),
  ...tracks.value.map((track): LocalSearchOption => ({ kind: 'track', key: `track:${track.id}`, track })),
])

const providerOptions = computed<ProviderSearchOption[]>(() => {
  if (albumDetail.value) {
    return (albumTrackSection.value?.page?.items ?? []).map(
      (track): ProviderSearchOption => ({ kind: 'detail-track', key: `detail-track:${track.id}`, track }),
    )
  }
  if (artistDetail.value) {
    return (artistAlbumSection.value?.page?.items ?? []).map(
      (album): ProviderSearchOption => ({ kind: 'detail-album', key: `detail-album:${album.id}`, album }),
    )
  }
  const out: ProviderSearchOption[] = []
  for (const provider of catalogResponse.value?.providers ?? []) {
    if (!provider.tracks.error) {
      for (const track of provider.tracks.page?.items ?? []) {
        out.push({ kind: 'provider-track', key: `${provider.provider}:track:${track.id}`, track, provider })
      }
    }
    if (!provider.albums.error) {
      for (const album of provider.albums.page?.items ?? []) {
        out.push({ kind: 'provider-album', key: `${provider.provider}:album:${album.id}`, album, provider })
      }
    }
    if (!provider.artists.error) {
      for (const artist of provider.artists.page?.items ?? []) {
        out.push({ kind: 'provider-artist', key: `${provider.provider}:artist:${artist.id}`, artist, provider })
      }
    }
  }
  return out
})

const activeOptionsCount = computed(() =>
  activeTab.value === 'library' ? localOptions.value.length : providerOptions.value.length,
)

function artistOptionIndex(index: number): number {
  return index
}

function albumOptionIndex(index: number): number {
  return artists.value.length + index
}

function trackOptionIndex(index: number): number {
  return artists.value.length + albums.value.length + index
}

// X-05: the selection moves with the arrows while the focus stays in the box.
const selectedIndex = ref(0)

function clampSelection(index: number) {
  const count = activeOptionsCount.value
  selectedIndex.value = count === 0 ? -1 : Math.max(0, Math.min(index, count - 1))
}

function scrollSelectedOptionIntoView() {
  const body = resultsContainerRef.value
  if (activeTab.value === 'library') {
    const trackIndex = selectedIndex.value - trackOptionIndex(0)
    if (trackIndex >= 0 && body) {
      // The row may not be mounted: place it by arithmetic, not by element.
      const viewport = body.clientHeight || virtualViewportHeight.value
      const rowTop = trackIndex * rowHeight.value
      const rowBottom = rowTop + rowHeight.value
      const visibleTop = body.scrollTop - trackListOffset()
      if (rowTop < visibleTop) scrollVirtualToOffset(rowTop)
      else if (rowBottom > visibleTop + viewport) scrollVirtualToOffset(rowBottom - viewport)
      return
    }
  }
  void nextTick(() => {
    const optionId = combobox.activeDescendant.value
    const el = optionId ? document.getElementById(optionId) : null
    el?.scrollIntoView?.({ block: 'nearest' })
  })
}

const combobox = useCombobox({
  count: activeOptionsCount,
  expanded: () => activeOptionsCount.value > 0,
  activeIndex: selectedIndex,
  idPrefix: 'search-modal',
  loop: false,
  onBeforeMoveDown: (current) => {
    if (activeTab.value === 'library' && tracks.value.length > 0 && current >= localOptions.value.length - 1) {
      void loadMoreTracks()
    }
  },
  onMove: scrollSelectedOptionIntoView,
})

function onResultsKeydown(event: KeyboardEvent) {
  if (event.isComposing) return
  // Buttons and tabs keep their own Enter and arrows.
  const target = event.target
  if (target instanceof Element && target !== searchInput.value && target.closest('button, a, input, [role="tab"]')) return

  if (combobox.onKeydown(event)) return

  if (event.key === 'Enter') {
    event.preventDefault()
    const query = searchQuery.value.trim()
    if (activeTab.value === 'library') {
      // The list still belongs to an earlier query: search now, do not play it.
      if (query !== resultsQuery.value) {
        if (debounceTimer) clearTimeout(debounceTimer)
        void performSearch(query)
        return
      }
      const option = localOptions.value[selectedIndex.value]
      if (!option) return
      if (option.kind === 'artist') {
        openLocalArtist(option.artist)
      } else if (option.kind === 'album') {
        openLocalAlbum(option.album)
      } else if (event.shiftKey) {
        showInLibrary(option.track)
      } else {
        void playTrack(option.track)
      }
      return
    }

    if (!query) return
    if (!catalogResponse.value || catalogResultsQuery.value !== query) {
      if (debounceTimer) clearTimeout(debounceTimer)
      void performCatalogSearch(query)
      return
    }
    const option = providerOptions.value[selectedIndex.value]
    if (!option) return
    if (option.kind === 'detail-track') {
      playDetailTrack(option.track)
    } else if (option.kind === 'detail-album') {
      openAlbumFromArtist(option.album)
    } else if (option.kind === 'provider-track') {
      void playCatalogTrack(option.track, option.provider)
    } else if (option.kind === 'provider-album') {
      void openCatalogAlbum(option.album, option.provider)
    } else if (option.kind === 'provider-artist') {
      void openCatalogArtist(option.artist, option.provider)
    }
  }
}

function onResultsScroll(event: Event) {
  if (activeTab.value === 'library') handleVirtualScroll(event)
}

/** X-62: a sync or a removal while the modal is open re-reads what is shown. */
async function refreshResults() {
  const query = resultsQuery.value
  if (!query || query !== searchQuery.value.trim() || isLoading.value) return
  const requestId = ++libraryRequestId
  const selectedKey = localOptions.value[selectedIndex.value]?.key
  // Long lists re-read only a window around what is on screen.
  const loadedCount = tracks.value.length
  const capped = loadedCount > SEARCH_REFRESH_CAP
  const windowLimit = capped ? SEARCH_REFRESH_CAP : Math.max(SEARCH_PAGE, loadedCount)
  const windowOffset = capped
    ? Math.max(0, Math.min(virtualStartIndex.value - Math.floor(SEARCH_REFRESH_CAP / 4), loadedCount - SEARCH_REFRESH_CAP))
    : 0
  const [tracksRes, albumsRes, artistsRes] = await Promise.allSettled([
    searchTracks(query, windowOffset, windowLimit),
    queryLibraryAlbums(localAlbumQuery(query, 0, Math.max(LOCAL_ENTITY_LIMIT, albums.value.length))),
    queryLibraryArtists(localArtistQuery(query, 0, Math.max(LOCAL_ENTITY_LIMIT, artists.value.length))),
  ])
  if (requestId !== libraryRequestId) return

  if (artistsRes.status === 'fulfilled') {
    artists.value = artistsRes.value?.artists ?? []
    artistsTotal.value = Math.max(artistsRes.value?.total ?? 0, artists.value.length)
  } else {
    console.error('Artist search refresh failed:', artistsRes.reason)
  }
  if (albumsRes.status === 'fulfilled') {
    albums.value = albumsRes.value?.albums ?? []
    albumsTotal.value = Math.max(albumsRes.value?.total ?? 0, albums.value.length)
  } else {
    console.error('Album search refresh failed:', albumsRes.reason)
  }
  if (tracksRes.status === 'fulfilled') {
    const refreshed = tracksRes.value?.tracks ?? []
    const total = tracksRes.value?.total ?? 0
    if (capped && total > 0) {
      const fresh = new Set(refreshed.map(track => track.id))
      const before = tracks.value.slice(0, windowOffset).filter(track => !fresh.has(track.id))
      const after = tracks.value.slice(windowOffset + windowLimit).filter(track => !fresh.has(track.id))
      tracks.value = [...before, ...refreshed, ...after].slice(0, total)
      staleTrackIds = new Set([...before, ...after].map(track => track.id))
    } else {
      tracks.value = refreshed
      staleTrackIds = new Set()
    }
    tracksTotal.value = Math.max(total, tracks.value.length)
  } else {
    // The list on screen is still usable; the next search reports a failure.
    console.error('Search refresh failed:', tracksRes.reason)
  }

  const kept = selectedKey ? localOptions.value.findIndex(opt => opt.key === selectedKey) : -1
  // A background re-read must not move what the user is looking at.
  clampSelection(kept >= 0 ? kept : selectedIndex.value)
}

const stopWatchingLibrary = onLibraryPagesInvalidated(() => void refreshResults())
onBeforeUnmount(stopWatchingLibrary)

function onKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    event.stopPropagation()
    close()
    return
  }
  onResultsKeydown(event)
}

onMounted(async () => {
  document.addEventListener('keydown', onKeydown)
  void ensureAccountsLoaded()
  const query = props.initialQuery?.trim()
  if (query) {
    searchQuery.value = query
    activeTab.value = props.initialTab ?? 'library'
    if (activeTab.value === 'providers') void performCatalogSearch(query)
    else void performSearch(query)
  }
  await nextTick()
  searchInput.value?.focus()
})

onUnmounted(() => {
  document.removeEventListener('keydown', onKeydown)
  if (debounceTimer) {
    clearTimeout(debounceTimer)
    debounceTimer = null
  }
  catalogRequestId += 1
  detailRequestId += 1
})
</script>
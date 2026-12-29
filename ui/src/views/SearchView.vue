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
        <div ref="resultsContainerRef" class="page-body flex-1 min-h-0 overflow-y-auto" @scroll="onResultsScroll">
          <div
            v-if="activeTab === 'library'"
            :id="segmentedPanelId('search-scope', 'library')"
            role="tabpanel"
            :aria-labelledby="segmentedTabId('search-scope', 'library')"
          >
            <!-- Initial state -->
            <EmptyState
              v-if="!searchQuery && tracks.length === 0"
              compact
              :icon="ICONS.library.search"
              title="Find what you're looking for"
              hint="Type to search your entire music library."
            />

            <!-- Loading state -->
            <div v-else-if="isLoading && tracks.length === 0" class="py-10 text-center text-ink-2">
              <AppIcon :name="ICONS.status.loading" size="xl" class="animate-spin text-accent" />
              <p class="mt-3 text-sm">Searching for "{{ searchQuery }}"...</p>
            </div>

            <!-- Error: a failed search is not "no results" -->
            <div v-else-if="searchError" class="py-10 text-center text-ink-2" data-testid="search-modal-error">
              <AppIcon :name="ICONS.sync.offline" size="xl" class="text-error" />
              <h3 class="text-title-lg text-ink mt-3 mb-1">Search failed</h3>
              <p class="select-text text-sm mb-4">{{ searchError }}</p>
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
              v-else-if="!isLoading && searchQuery && tracks.length === 0"
              compact
              kind="filtered"
              :icon="ICONS.library.noResults"
              title="No results found"
              :hint="`We couldn't find anything matching &quot;${searchQuery}&quot;.`"
            />

            <!-- Results list -->
            <div v-else class="space-y-2 pb-2">
              <div class="flex items-center justify-between">
                <h2 class="text-title-md text-ink" data-testid="search-tracks-count">
                  Tracks ({{ tracks.length < tracksTotal ? `${tracks.length} of ${tracksTotal}` : tracks.length }})
                </h2>
              </div>

              <div
                v-if="combobox.isExpanded.value"
                v-bind="combobox.listboxAttrs.value"
                aria-label="Track search results"
                class="sr-only"
              ></div>

              <div class="rounded-lg border border-line bg-surface overflow-hidden">
                <div :style="{ height: `${virtualTotalHeight}px`, position: 'relative', width: '100%' }">
                  <div :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
                    <div
                      v-for="(track, localIndex) in visibleTracks"
                      :key="track.id"
                      :style="{ height: `${rowHeight}px` }"
                      :class="[
                        'row-height box-border overflow-hidden relative flex items-center gap-4 px-4 hover:bg-elevated transition-colors border-b border-line last:border-0 cursor-pointer group',
                        density === 'compact' ? 'py-0.5' : 'py-2',
                        { 'bg-accent-tint': virtualStartIndex + localIndex === selectedIndex },
                      ]"
                      data-testid="search-result-row"
                      @click="playTrack(track)"
                      @contextmenu.prevent="openSearchTrackMenu($event, track)"
                    >
                      <div
                        v-bind="combobox.optionAttrs(virtualStartIndex + localIndex)"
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
          <span v-if="activeTab === 'library'">↑↓ to select · Enter to play · Shift+Enter to show in Library</span>
          <span v-else>Click artist or album to browse</span>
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
import { computed, nextTick, onBeforeUnmount, onMounted, onUnmounted, ref } from 'vue'
import { useRouter } from 'vue-router'
import { searchTracks } from '@/api/library'
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation'
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue'
import { catalogAlbumTracks, catalogArtistAlbums, catalogSearchProviders } from '@/api/catalogSearch'
import {
  type CatalogDownloadTrack,
} from '@/api/downloadJobs'
import { getAccounts } from '@/api/accounts'
import { downloadQualityLabelForCaps, getGlobalMaxQuality, getQualityPreferences } from '@/api/settings'
import { useToast } from '@/composables/useToast'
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
import type { Account, LibraryTrack } from '@/api/types'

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
const tracks = ref<LibraryTrack[]>([])
const isLoading = ref(false)
/** Last search failure; separates "no results" from "could not search". */
const searchError = ref<string | null>(null)
const searchInput = ref<HTMLInputElement | null>(null)
let debounceTimer: ReturnType<typeof setTimeout> | null = null

const catalogResponse = ref<CatalogSearchResponse | null>(null)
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

function close() {
  emit('close')
}

async function downloadTrack(track: LibraryTrack) {
  try {
    const res = await enqueueDownloads({ target: 'tracks', trackIds: [track.id], allowFallback: true })
    const refusal = enqueueRefusal(res)
    if (refusal) toast.warning('Not queued', `${track.title}: ${refusal}`)
    else toast.success('Queued for download', track.title)
  } catch (error: any) {
    const errStr = String(error?.message || error || '')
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

  const query = searchQuery.value.trim()
  if (!query) return
  if (tab === 'library') {
    // X-04: se vuelve a buscar si los resultados son de otra consulta.
    if (tracks.value.length === 0 || resultsQuery.value !== query) void performSearch(query)
  } else if (!catalogResponse.value || catalogResponse.value.query !== query) {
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
}

function resetProviderSearch() {
  catalogRequestId += 1
  catalogResponse.value = null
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
  resetCatalogDetail()
  try {
    const result = await catalogSearchProviders(trimmed)
    if (requestId !== catalogRequestId) return
    catalogResponse.value = result
  } catch (error) {
    if (requestId !== catalogRequestId) return
    catalogError.value = String(error)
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
  } catch (error) {
    if (requestId !== detailRequestId) return
    detailError.value = String(error)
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
  } catch (error) {
    if (requestId !== detailRequestId) return
    detailError.value = String(error)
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
    toast.error('Could not play from catalog', String(error))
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
    toast.error('Could not queue from catalog', String(error))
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
      accounts.value = list
    })
    .catch(() => {
      // Sin cuentas cargadas no se bloquea por suposición: el backend aplica
      // el derecho real y devuelve un error tipado si no hay.
      accounts.value = []
    })
  return accountsRequest
}

/** El prefijo tipado viene del comando; el texto humano se compone aquí. */
function downloadErrorMessage(error: unknown): string {
  const raw = typeof error === 'string' ? error : (error as any)?.message ?? String(error)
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

function clearSearch() {
  // X-04: el temporizador pendiente traía de vuelta los resultados viejos.
  if (debounceTimer) clearTimeout(debounceTimer)
  libraryRequestId += 1
  isLoading.value = false
  resultsQuery.value = ''
  tracksTotal.value = 0
  searchQuery.value = ''
  tracks.value = []
  searchError.value = null
  resetVirtualScroll()
  resetProviderSearch()
  searchInput.value?.focus()
}

function handleInput() {
  if (debounceTimer) clearTimeout(debounceTimer)

  const query = searchQuery.value.trim()
  searchError.value = null
  catalogError.value = null
  catalogDownloadError.value = null

  if (!query) {
    libraryRequestId += 1
    tracks.value = []
    tracksTotal.value = 0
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
let libraryRequestId = 0
const resultsQuery = ref('')
const tracksTotal = ref(0)
const isLoadingMore = ref(false)

const rowHeight = computed(() => DENSITY_ROW_HEIGHTS.track[density.value])
const {
  containerRef: resultsContainerRef,
  scrollTop: virtualScrollTop,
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
  onScrollMeasured: (scrollBottom) => {
    if (activeTab.value === 'library' && scrollBottom < 200) {
      void loadMoreTracks()
    }
  },
})

async function performSearch(rawQuery: string) {
  // Results are tagged with the trimmed query, which is what Enter compares.
  const query = rawQuery.trim()
  if (!query) return
  const requestId = ++libraryRequestId
  isLoading.value = true
  searchError.value = null
  try {
    const result = await searchTracks(query, 0, SEARCH_PAGE)
    if (requestId !== libraryRequestId) return
    tracks.value = result?.tracks ?? []
    tracksTotal.value = Math.max(result?.total ?? 0, tracks.value.length)
    resultsQuery.value = query
    selectedIndex.value = 0
    resetVirtualScroll()
  } catch (error) {
    if (requestId !== libraryRequestId) return
    console.error('Search failed:', error)
    tracks.value = []
    tracksTotal.value = 0
    searchError.value = String(error)
  } finally {
    if (requestId === libraryRequestId) isLoading.value = false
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
    if (requestId === libraryRequestId) searchError.value = String(error)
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

function showInLibrary(track: LibraryTrack) {
  leaveSearch()
  router.push({ path: '/library', query: { track: String(track.id) } })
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

// X-05: the selection moves with the arrows while the focus stays in the box.
const selectedIndex = ref(0)

function clampSelection(index: number) {
  selectedIndex.value = tracks.value.length === 0 ? -1 : Math.max(0, Math.min(index, tracks.value.length - 1))
}

function scrollSelectedRowIntoView() {
  const idx = selectedIndex.value
  if (idx < 0) return
  const el = resultsContainerRef.value
  const viewport = el?.clientHeight || virtualViewportHeight.value
  const currentTop = virtualScrollTop.value
  const rowTop = idx * rowHeight.value
  const rowBottom = rowTop + rowHeight.value
  if (rowTop < currentTop) {
    scrollVirtualToOffset(rowTop)
  } else if (rowBottom > currentTop + viewport) {
    scrollVirtualToOffset(Math.max(0, rowBottom - viewport))
  }
}

const combobox = useCombobox({
  count: () => (activeTab.value === 'library' ? tracks.value.length : 0),
  expanded: () => activeTab.value === 'library' && tracks.value.length > 0,
  activeIndex: selectedIndex,
  idPrefix: 'search-modal',
  loop: false,
  onBeforeMoveDown: (current) => {
    if (current >= tracks.value.length - 1) void loadMoreTracks()
  },
  onMove: scrollSelectedRowIntoView,
})

function onResultsKeydown(event: KeyboardEvent) {
  if (activeTab.value !== 'library' || event.isComposing) return
  // Buttons and tabs keep their own Enter and arrows.
  const target = event.target
  if (target instanceof Element && target !== searchInput.value && target.closest('button, a, input, [role="tab"]')) return

  if (combobox.onKeydown(event)) return

  if (event.key === 'Enter') {
    event.preventDefault()
    const query = searchQuery.value.trim()
    // The list still belongs to an earlier query: search now, do not play it.
    if (query !== resultsQuery.value) {
      if (debounceTimer) clearTimeout(debounceTimer)
      void performSearch(query)
      return
    }
    const track = tracks.value[selectedIndex.value]
    if (!track) return
    if (event.shiftKey) showInLibrary(track)
    else void playTrack(track)
  }
}

function onResultsScroll(event: Event) {
  if (activeTab.value === 'library') {
    handleVirtualScroll(event)
  }
}

/** X-62: a sync or a removal while the modal is open re-reads what is shown. */
async function refreshResults() {
  const query = resultsQuery.value
  if (!query || query !== searchQuery.value.trim() || isLoading.value) return
  const requestId = ++libraryRequestId
  const loadedCount = tracks.value.length
  const isBoundedSlice = loadedCount > SEARCH_REFRESH_CAP
  const windowLimit = isBoundedSlice ? SEARCH_REFRESH_CAP : Math.max(SEARCH_PAGE, loadedCount)
  const lead = Math.floor(SEARCH_REFRESH_CAP / 4)
  const windowOffset = isBoundedSlice
    ? Math.max(0, Math.min(virtualStartIndex.value - lead, loadedCount - SEARCH_REFRESH_CAP))
    : 0
  try {
    const result = await searchTracks(query, windowOffset, windowLimit)
    if (requestId !== libraryRequestId) return
    const selectedId = tracks.value[selectedIndex.value]?.id
    const refreshed = result?.tracks ?? []
    const nextTotal = result?.total ?? 0
    if (!isBoundedSlice) {
      tracks.value = refreshed
    } else if (nextTotal === 0 && refreshed.length === 0) {
      tracks.value = []
    } else {
      const refreshedIds = new Set(refreshed.map(t => t.id))
      const before = tracks.value.slice(0, windowOffset).filter(t => !refreshedIds.has(t.id))
      const after = tracks.value.slice(windowOffset + windowLimit).filter(t => !refreshedIds.has(t.id))
      const merged = [...before, ...refreshed, ...after]
      tracks.value = nextTotal > 0 ? merged.slice(0, nextTotal) : merged
    }
    tracksTotal.value = Math.max(nextTotal, tracks.value.length)
    const kept = tracks.value.findIndex(t => t.id === selectedId)
    // A background re-read must not move what the user is looking at.
    clampSelection(kept >= 0 ? kept : selectedIndex.value)
  } catch (error) {
    // The list on screen is still usable; the next search reports a failure.
    console.error('Search refresh failed:', error)
  }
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
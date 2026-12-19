<script setup lang="ts">
/**
 * FavoritesView.vue — P16 (#147, spec #130): vista de Favoritos.
 *
 * Dos pestañas (#743, la activa vive en `?tab=`) sobre los favoritos reales
 * del backend (`get_favorites_albums` / `get_favorites_artists`): álbumes
 * (reproducir, encolar, abrir ficha) y
 * artistas (abrir detalle; sin top-tracks inventados: el detalle pide los
 * suyos al servidor, L08). El filtro por servicio viaja al backend (los
 * comandos ya filtran por nombre de servicio); la paginación también
 * (offset/limit, página completa = puede haber más).
 *
 * Los favoritos importados por sync llegan como stubs hasta que su tracklist
 * se expande; se piden (`includeStubs`) para que la vista no mienta, y
 * reproducir/encolar sobre uno sin pistas avisa en vez de fallar callendo.
 * La descarga desde favoritos NO vive aquí: es P17 (#148).
 */
import FilterBar, { type FilterOption } from '@/components/ui/FilterBar.vue'
import { rememberCoverOrigin, sharedCoverName } from '@/design/motion'
import PageHeader from '@/components/ui/PageHeader.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import ShellBanner from '@/components/ui/ShellBanner.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import { ICONS } from '@/design/icons'
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { getFavoritesAlbums, getFavoritesArtists, getAlbum } from '@/api/library'
import type { FavoriteAlbumItem, FavoriteArtistItem } from '@/api/library'
import { getServices } from '@/api/accounts'
import { downloadQualityLabelForCaps, getGlobalMaxQuality } from '@/api/settings'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import type { Service } from '@/api/types'
import {
  estimateDownloadJob,
  type DownloadJobRequest,
} from '@/api/downloadJobs'
import { enqueueDownloads, isAlreadyQueued } from '@/api/downloadEnqueue'
import QualitySplitButton from '@/components/QualitySplitButton.vue'
import type { JobQuality } from '@/utils/downloadQuality'

import type { PlayerTrack } from '@/composables/usePlayer'
import { usePlayer } from '@/composables/usePlayer'
import { useToast } from '@/composables/useToast'
import { useTrackedDownloadJobs } from '@/composables/useTrackedDownloadJobs'
import DownloadJobStatusList from '@/components/DownloadJobStatusList.vue'
import TrackCover from '@/components/TrackCover.vue'
import { getScrollPosition, saveScrollPosition } from '@/utils/scrollMemory'

defineOptions({ name: 'FavoritesView' })

const PAGE_SIZE = 100

const route = useRoute()
const router = useRouter()
const player = usePlayer()
const toast = useToast()

// P17 (#148): descarga como job D07, con acuse de estado en la propia vista.
const {
  jobs: trackedDownloads,
  track: trackDownloadJob,
  ensureListening: ensureDownloadJobListening,
} = useTrackedDownloadJobs()
const downloadError = ref<string | null>(null)
const downloadingAlbumId = ref<number | null>(null)

const albums = ref<FavoriteAlbumItem[]>([])
const artists = ref<FavoriteArtistItem[]>([])
const services = ref<Service[]>([])
const serviceTabs = computed<FilterOption[]>(() => [
  { value: '', label: 'All services', icon: ICONS.system.batches, testid: 'favorites-service-all' },
  { value: 'local', label: 'Local', icon: ICONS.system.storage, testid: 'favorites-service-local' },
  ...services.value.map(s => ({ value: s.name, label: s.name, icon: ICONS.sync.linked, testid: `favorites-service-${s.name.toLowerCase()}` })),
])

const service = ref('')
const loadingAlbums = ref(true)
const loadingArtists = ref(true)
const loadingMoreAlbums = ref(false)
const loadingMoreArtists = ref(false)
const albumsError = ref<string | null>(null)
const artistsError = ref<string | null>(null)
/** Una página completa devuelve `true`: puede haber más, nunca se afirma un total. */
const albumsMayHaveMore = ref(false)
const artistsMayHaveMore = ref(false)

let albumsRequestSeq = 0
let artistsRequestSeq = 0

function serviceArg(): string | undefined {
  return service.value === '' ? undefined : service.value
}

/** Un fallo de las facetas no bloquea la vista: el filtro degrada a «All». */
async function loadServices(): Promise<void> {
  try {
    services.value = await getServices()
  } catch {
    services.value = []
  }
}

async function loadAlbums(refresh: boolean): Promise<void> {
  const seq = ++albumsRequestSeq
  if (refresh) {
    loadingAlbums.value = true
    albumsError.value = null
  } else {
    loadingMoreAlbums.value = true
  }
  try {
    const page = await getFavoritesAlbums(serviceArg(), refresh ? 0 : albums.value.length, PAGE_SIZE, true)
    if (seq !== albumsRequestSeq) return
    albums.value = refresh ? page : albums.value.concat(page)
    albumsMayHaveMore.value = page.length === PAGE_SIZE
  } catch (e) {
    if (seq !== albumsRequestSeq) return
    albumsError.value = e instanceof Error ? e.message : String(e)
  } finally {
    if (seq === albumsRequestSeq) {
      loadingAlbums.value = false
      loadingMoreAlbums.value = false
    }
  }
}

async function loadArtists(refresh: boolean): Promise<void> {
  const seq = ++artistsRequestSeq
  if (refresh) {
    loadingArtists.value = true
    artistsError.value = null
  } else {
    loadingMoreArtists.value = true
  }
  try {
    const page = await getFavoritesArtists(serviceArg(), refresh ? 0 : artists.value.length, PAGE_SIZE)
    if (seq !== artistsRequestSeq) return
    artists.value = refresh ? page : artists.value.concat(page)
    artistsMayHaveMore.value = page.length === PAGE_SIZE
  } catch (e) {
    if (seq !== artistsRequestSeq) return
    artistsError.value = e instanceof Error ? e.message : String(e)
  } finally {
    if (seq === artistsRequestSeq) {
      loadingArtists.value = false
      loadingMoreArtists.value = false
    }
  }
}

function reload(): void {
  downloadError.value = null
  void loadAlbums(true)
  void loadArtists(true)
}

// El filtro es la única entrada compartida: cualquier cambio recarga ambas
// rejillas desde offset 0 (las respuestas viejas se descartan por seq).
watch(service, () => {
  reload()
})

// El conteo es honesto: sin total del backend, «100+» marca que la lista
// está truncada en la página cargada.
const albumsCountLabel = computed(() =>
  albumsMayHaveMore.value ? `${albums.value.length}+` : String(albums.value.length),
)
const artistsCountLabel = computed(() =>
  artistsMayHaveMore.value ? `${artists.value.length}+` : String(artists.value.length),
)

// La pestaña activa vive en la URL: esta vista no está en KeepAlive y sin
// esto volver desde la ficha de un artista caía otra vez en «Albums».
type FavoritesTab = 'albums' | 'artists'
const activeTab = ref<FavoritesTab>(route.query.tab === 'artists' ? 'artists' : 'albums')
const viewMode = ref<'grid' | 'list'>('grid')
const scroller = ref<HTMLElement | null>(null)
const tabs = computed(() => [
  { id: 'albums' as const, label: 'Albums', count: albumsCountLabel.value },
  { id: 'artists' as const, label: 'Artists', count: artistsCountLabel.value },
])

function selectTab(tab: FavoritesTab): void {
  if (activeTab.value === tab) return
  activeTab.value = tab
  if (scroller.value) scroller.value.scrollTop = 0
  saveScrollPosition(scrollKey(tab), 0)
  void router.replace({ query: { ...route.query, tab } })
}

function toPlayerTrack(track: { id: number; title: string }, album: FavoriteAlbumItem): PlayerTrack {
  return {
    id: track.id,
    title: track.title,
    artist: album.artist || 'Unknown Artist',
    album: album.title || null,
    coverUrl: album.cover_art_url ?? null,
  }
}

async function withAlbumTracks(album: FavoriteAlbumItem): Promise<{ id: number; title: string }[] | null> {
  try {
    const detail = await getAlbum(album.id)
    const tracks = detail?.tracks ?? []
    if (tracks.length === 0) {
      toast.warning(
        'No indexed tracks',
        `"${album.title || 'This album'}" has no expanded tracklist yet. Open it to refresh.`,
      )
      return null
    }
    return tracks
  } catch (err) {
    toast.error('Failed to load album', err instanceof Error ? err.message : String(err))
    return null
  }
}

/** Reproducir el álbum: reemplaza la cola con sus pistas en orden (#131). */
async function playAlbum(album: FavoriteAlbumItem): Promise<void> {
  const tracks = await withAlbumTracks(album)
  if (!tracks) return
  try {
    await player.replaceQueueAndPlay(tracks.map((t) => toPlayerTrack(t, album)))
    toast.success('Playing album', `${album.title} · ${tracks.length} tracks queued`)
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err)
    if (msg.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', 'One or more tracks have no available streaming provider source.')
    } else {
      toast.error('Playback error', msg)
    }
  }
}

/** Encolar el álbum al final de la cola de reproducción (no de descargas). */
async function queueAlbum(album: FavoriteAlbumItem): Promise<void> {
  const tracks = await withAlbumTracks(album)
  if (!tracks) return
  try {
    let started = false
    for (const track of tracks) {
      const outcome = await player.enqueue(toPlayerTrack(track, album))
      if (outcome === 'started') started = true
    }
    if (started) {
      toast.success('Playing album', `${album.title} · ${tracks.length} tracks queued`)
    } else {
      toast.success('Queued for playback', `${album.title} · ${tracks.length} tracks`)
    }
  } catch (err) {
    toast.error('Failed to queue tracks', err instanceof Error ? err.message : String(err))
  }
}

/**
 * Descargar un álbum favorito es un job del contrato D07 sobre su `tracks.id`
 * de biblioteca. La estimación evita crear jobs vacíos cuando la tracklist
 * importada sigue siendo un stub; el derecho por cuenta lo aplica el flujo de
 * descargas al resolver la entrega.
 */
async function downloadAlbum(album: FavoriteAlbumItem, quality?: JobQuality): Promise<void> {
  if (downloadingAlbumId.value === album.id) return
  downloadingAlbumId.value = album.id
  downloadError.value = null
  const label = album.title || 'Favorite album'
  // Sin filtro de servicio: el resolver elige la cuenta/proveedor con derecho
  // para cada pista; el `service` del favorito no siempre es su fuente. Se
  // pide el techo global del usuario y el resto lo recorta el tope de cada
  // servicio en el worker (S203); nunca se fija `lossless` a mano.
  const qualityPreference = quality ?? downloadQualityLabelForCaps(await getGlobalMaxQuality())
  const request: DownloadJobRequest = {
    kind: 'album',
    label,
    qualityPreference,
    allowFallback: true,
    filter: { albumId: album.id },
  }
  try {
    // Escuchar antes de crear evita perder el evento inicial del job.
    await ensureDownloadJobListening()
    const estimate = await estimateDownloadJob(request)
    if (!estimate || estimate.total === 0) {
      toast.warning(
        'No indexed tracks',
        `"${label}" has no expanded tracklist yet. Open it to refresh before downloading.`,
      )
      return
    }
    const created = await enqueueDownloads({ target: 'job', request })
    trackDownloadJob(created.jobId, label)
    toast.success(
      'Download job created',
      `Job #${created.jobId} · ${estimate.total.toLocaleString()} tracks.`,
    )
  } catch (error) {
    if (isAlreadyQueued(error)) {
      toast.info('Already in the queue', `Every track of "${label}" is already queued or downloading.`)
      return
    }
    const message = error instanceof Error ? error.message : String(error)
    downloadError.value = message
    toast.error('Could not create the download job', message)
  } finally {
    if (downloadingAlbumId.value === album.id) downloadingAlbumId.value = null
  }
}

function openDownloads(): void {
  void router.push({ name: 'Downloads' })
}

function openAlbum(albumId: number, event?: Event): void {
  rememberCoverOrigin(sharedCoverName.album(albumId), event)
  void router.push({ name: 'AlbumDetail', params: { id: String(albumId) } })
}

function openArtist(artistId: number, event?: Event): void {
  rememberCoverOrigin(sharedCoverName.artist(artistId), event)
  void router.push({ name: 'ArtistDetail', params: { id: String(artistId) } })
}

// #797: la vista se desmonta al abrir una ficha; la posición por pestaña se
// guarda al hacer scroll y se restaura cuando la rejilla ya tiene contenido.
const MAX_RESTORE_PAGES = 20
const scrollKey = (tab: FavoritesTab): string => `favorites:${tab}`

function onScrollerScroll(): void {
  if (restoring) return
  if (scroller.value) saveScrollPosition(scrollKey(activeTab.value), scroller.value.scrollTop)
}

let restoring = false

async function restoreScroll(): Promise<void> {
  const tab = activeTab.value
  const target = getScrollPosition(scrollKey(tab))
  if (target <= 0) return
  restoring = true
  try {
    for (let page = 0; page <= MAX_RESTORE_PAGES; page++) {
      await nextTick()
      const el = scroller.value
      if (!el) return
      const reachable = el.scrollHeight - el.clientHeight
      const hasMore = tab === 'albums' ? albumsMayHaveMore.value : artistsMayHaveMore.value
      if (reachable >= target || !hasMore) {
        el.scrollTop = target
        return
      }
      // La página inicial no llega al offset guardado: se cargan más.
      await (tab === 'albums' ? loadAlbums(false) : loadArtists(false))
    }
  } finally {
    restoring = false
  }
}

onMounted(() => {
  void loadServices()
  void Promise.all([loadAlbums(true), loadArtists(true)]).then(() => restoreScroll())
})

// Una sincronización de favoritos lanzada desde Accounts (o la automática)
// termina con esta vista abierta: sin esto mostraba la lista anterior.
void useEventBus().on(TauriEvents.FAVORITES_SYNC_COMPLETED, () => reload())
</script>

<template>
  <div class="favorites-page h-full flex flex-col bg-base overflow-hidden">
    <div class="px-8 pt-6 shrink-0">
      <PageHeader
        :icon="ICONS.nav.favorites"
        eyebrow="Collection"
        title="Favorites"
        subtitle="Albums and artists you marked as favorites in your library and services"
      >
        <template #badges>
          <AppBadge tone="accent" data-testid="favorites-total">{{ albumsCountLabel }} albums · {{ artistsCountLabel }} artists</AppBadge>
        </template>
        <template #actions>
          <div role="tablist" aria-label="Favorites sections" class="view-tabs">
            <button
              v-for="tab in tabs"
              :id="`favorites-tab-${tab.id}`"
              :key="tab.id"
              type="button"
              role="tab"
              :aria-selected="activeTab === tab.id"
              :aria-controls="`favorites-panel-${tab.id}`"
              :data-testid="`favorites-tab-${tab.id}`"
              class="view-tab target-min"
              @click="selectTab(tab.id)"
            >
              {{ tab.label }} <span class="view-tab__count">({{ tab.count }})</span>
            </button>
          </div>
        </template>
      </PageHeader>
    </div>

    <!-- Filtro de servicio + vista: tarjeta redondeada (Stitch 04). -->
    <div class="px-8 pt-3 shrink-0">
      <div class="rounded-xl bg-surface border border-line p-3 flex flex-wrap items-center justify-between gap-3">
        <FilterBar
          v-model="service"
          :options="serviceTabs"
          label="Filter by service"
          data-testid="favorites-filter-service"
          class="flex-1 min-w-0"
        />
        <div class="inline-flex rounded-lg border border-line bg-lowest p-0.5 shrink-0" role="group" aria-label="View mode">
          <button
            type="button"
            data-testid="favorites-view-grid"
            class="min-h-8 min-w-8 rounded-md flex items-center justify-center transition-colors"
            :class="viewMode === 'grid' ? 'bg-accent-soft text-accent-ink' : 'text-ink-2 hover:text-ink'"
            :aria-pressed="viewMode === 'grid'"
            aria-label="Grid view"
            @click="viewMode = 'grid'"
          >
            <AppIcon :name="ICONS.library.gridView" size="sm" />
          </button>
          <button
            type="button"
            data-testid="favorites-view-list"
            class="min-h-8 min-w-8 rounded-md flex items-center justify-center transition-colors"
            :class="viewMode === 'list' ? 'bg-accent-soft text-accent-ink' : 'text-ink-2 hover:text-ink'"
            :aria-pressed="viewMode === 'list'"
            aria-label="List view"
            @click="viewMode = 'list'"
          >
            <AppIcon :name="ICONS.library.listView" size="sm" />
          </button>
        </div>
      </div>
    </div>

    <main ref="scroller" class="flex-1 min-h-0 overflow-y-auto custom-scrollbar" @scroll="onScrollerScroll">
      <div class="px-8 pt-3">
        <DownloadJobStatusList
          v-if="trackedDownloads.length"
          :jobs="trackedDownloads"
          @open="openDownloads"
        />
        <div v-if="downloadError" class="mb-3" data-testid="favorites-download-error">
          <ShellBanner tone="error">{{ downloadError }}</ShellBanner>
        </div>
      </div>

      <!-- Albums -->
      <section
        v-show="activeTab === 'albums'"
        id="favorites-panel-albums"
        role="tabpanel"
        aria-labelledby="favorites-tab-albums"
        class="px-8 py-4"
        data-testid="favorites-albums-section"
      >

        <div v-if="albumsError" class="py-4" data-testid="favorites-albums-error">
          <ErrorMessage title="Could not load favorite albums" :message="albumsError" retry-label="Try again" @retry="reload" />
        </div>

        <div v-else-if="loadingAlbums" class="py-4" data-testid="favorites-albums-loading">
          <SkeletonRows variant="grid" :count="10" label="Loading favorite albums…" />
        </div>

        <div v-else-if="albums.length === 0" class="py-8" data-testid="favorites-albums-empty">
          <EmptyState
            :kind="service ? 'filtered' : 'empty'"
            :icon="service ? undefined : ICONS.media.album"
            title="No favorite albums match this filter."
            hint="Favorite albums from your library or sync them from a service."
          />
        </div>

        <template v-else>
          <div
            :class="viewMode === 'grid'
              ? 'grid grid-cols-2 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 gap-4'
              : 'rounded-xl bg-surface border border-line divide-y divide-line/60 overflow-hidden'"
          >
            <div
              v-for="album in albums"
              :key="album.id"
              data-testid="favorites-album-card"
              :data-album-id="album.id"
              :class="viewMode === 'grid'
                ? 'group cursor-pointer rounded-xl bg-surface border border-line p-3 hover:border-line-strong transition-colors'
                : 'group cursor-pointer px-4 py-3 flex items-center justify-between gap-3 hover:bg-elevated transition-colors'"
              @click="openAlbum(album.id, $event)"
            >
              <div :class="viewMode === 'grid' ? 'relative' : 'flex items-center gap-3 min-w-0 flex-1'">
                <TrackCover
                  :src="album.cover_art_url"
                  :item-id="album.id"
                  :alt="album.title"
                  :size-class="viewMode === 'grid' ? 'aspect-square w-full' : 'w-11 h-11 shrink-0'"
                  :rounded="viewMode === 'grid' ? 'rounded-lg mb-2.5' : 'rounded-lg'"
                  icon="album"
                />
                <div :class="viewMode === 'grid' ? 'min-w-0' : 'min-w-0 flex-1'">
                  <h4 class="font-medium text-ink text-sm truncate group-hover:text-accent-ink transition-colors">
                    {{ album.title || 'Untitled album' }}
                  </h4>
                  <p class="text-xs text-ink-2 truncate">
                    {{ album.artist || 'Unknown artist' }}
                    <span v-if="typeof album.total_tracks === 'number' && album.total_tracks > 0"> · {{ album.total_tracks }} tracks</span>
                    <span v-else> · Tracklist not expanded</span>
                  </p>
                </div>
              </div>
              <div :class="viewMode === 'grid' ? 'flex items-center justify-between mt-2.5 pt-2 border-t border-line/60' : 'flex items-center gap-3 shrink-0'">
                <AppBadge tone="neutral" data-testid="favorites-album-service">
                  {{ album.service || 'local' }}
                </AppBadge>
                <span class="flex items-center gap-1">
                  <button
                    type="button"
                    data-testid="favorites-album-play"
                    class="btn btn--ghost btn--compact target-min p-1 rounded-full text-ink-2 hover:text-accent-ink"
                    title="Play album"
                    aria-label="Play album"
                    @click.stop="playAlbum(album)"
                  >
                    <AppIcon :name="ICONS.media.play" size="md" />
                  </button>
                  <button
                    type="button"
                    data-testid="favorites-album-queue"
                    class="btn btn--ghost btn--compact target-min p-1 rounded-full text-ink-2 hover:text-accent-ink"
                    title="Queue album for playback"
                    aria-label="Queue album for playback"
                    @click.stop="queueAlbum(album)"
                  >
                    <AppIcon :name="ICONS.library.addToPlaylist" size="md" />
                  </button>
                  <span @click.stop>
                    <QualitySplitButton
                      testid="favorites-album-download"
                      title="Download album"
                      placement="up"
                      :disabled="downloadingAlbumId === album.id"
                      button-class="btn btn--ghost btn--compact target-min p-1 rounded-full text-ink-2 hover:text-accent-ink"
                      @choose="downloadAlbum(album, $event)"
                    >
                      <AppIcon
                        :name="downloadingAlbumId === album.id ? ICONS.status.loading : ICONS.nav.downloads"
                        size="md"
                        :class="{ 'animate-spin': downloadingAlbumId === album.id }"
                      />
                    </QualitySplitButton>
                  </span>
                </span>
              </div>
            </div>
          </div>
          <div v-if="albumsMayHaveMore" class="py-3 text-center">
            <button
              type="button"
              data-testid="favorites-albums-more"
              class="btn btn--secondary target-min"
              :disabled="loadingMoreAlbums"
              @click="loadAlbums(false)"
            >
              {{ loadingMoreAlbums ? 'Loading more albums…' : 'Load more albums' }}
            </button>
          </div>
        </template>
      </section>

      <!-- Artists -->
      <section
        v-show="activeTab === 'artists'"
        id="favorites-panel-artists"
        role="tabpanel"
        aria-labelledby="favorites-tab-artists"
        class="px-8 py-4"
        data-testid="favorites-artists-section"
      >

        <div v-if="artistsError" class="py-4" data-testid="favorites-artists-error">
          <ErrorMessage title="Could not load favorite artists" :message="artistsError" retry-label="Try again" @retry="reload" />
        </div>

        <div v-else-if="loadingArtists" class="py-4" data-testid="favorites-artists-loading">
          <SkeletonRows variant="avatars" :count="8" label="Loading favorite artists…" />
        </div>

        <div v-else-if="artists.length === 0" class="py-8" data-testid="favorites-artists-empty">
          <EmptyState
            :kind="service ? 'filtered' : 'empty'"
            :icon="service ? undefined : ICONS.media.artist"
            title="No favorite artists match this filter."
          />
        </div>

        <template v-else>
          <div
            :class="viewMode === 'grid'
              ? 'grid grid-cols-2 md:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5 gap-4'
              : 'rounded-xl bg-surface border border-line divide-y divide-line/60 overflow-hidden'"
          >
            <div
              v-for="artist in artists"
              :key="artist.id"
              data-testid="favorites-artist-card"
              :data-artist-id="artist.id"
              :class="viewMode === 'grid'
                ? 'group cursor-pointer text-center rounded-xl bg-surface border border-line p-4 hover:border-line-strong transition-colors'
                : 'group cursor-pointer px-4 py-3 flex items-center justify-between gap-3 hover:bg-elevated transition-colors'"
              @click="openArtist(artist.id, $event)"
            >
              <div :class="viewMode === 'grid' ? '' : 'flex items-center gap-3 min-w-0 flex-1'">
                <TrackCover
                  :src="artist.image_url"
                  :item-id="artist.id"
                  :alt="artist.name"
                  :size-class="viewMode === 'grid' ? 'aspect-square w-full' : 'w-11 h-11 shrink-0'"
                  :rounded="viewMode === 'grid' ? 'rounded-full shadow-card mb-2.5' : 'rounded-full'"
                  icon="person"
                />
                <h4 class="font-medium text-ink text-sm truncate group-hover:text-accent-ink transition-colors">
                  {{ artist.name || 'Unknown artist' }}
                </h4>
              </div>
              <AppBadge
                tone="neutral"
                :class="viewMode === 'grid' ? 'mt-2' : 'shrink-0'"
                data-testid="favorites-artist-service"
              >{{ artist.service || 'local' }}</AppBadge>
            </div>
          </div>
          <div v-if="artistsMayHaveMore" class="py-3 text-center">
            <button
              type="button"
              data-testid="favorites-artists-more"
              class="btn btn--secondary target-min"
              :disabled="loadingMoreArtists"
              @click="loadArtists(false)"
            >
              {{ loadingMoreArtists ? 'Loading more artists…' : 'Load more artists' }}
            </button>
          </div>
        </template>
      </section>
    </main>
  </div>
</template>

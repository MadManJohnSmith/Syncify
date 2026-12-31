<script setup lang="ts">
import { formatActionLabel } from '@/utils/actionLabel'
import { formatActionError } from '@/composables/useActionError'
import { onViewTabsKeydown } from '@/utils/viewTabsKeyboard'
import { parseSqliteUtc } from '@/utils/statusTelemetry'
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
import SectionHeading from '@/components/ui/SectionHeading.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import FavoriteOriginLogos from '@/components/FavoriteOriginLogos.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import ShellBanner from '@/components/ui/ShellBanner.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import StretchedButton from '@/components/ui/StretchedButton.vue'
import ExplicitBadge from '@/components/ui/ExplicitBadge.vue'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { albumMenu, artistMenu, trackMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import { useDensity } from '@/composables/useDensity'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import { chunkRows, useGridColumns } from '@/composables/useViewMode'
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import { formatTrackDuration, toPlayerTrack as buildPlayerTrack } from '@/utils/playerTrack'
import { ICONS } from '@/design/icons'
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch, type Ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { getFavoritesAlbums, getFavoritesArtists, getFavoritesTracks, getAlbum, syncFavorites, unsavedFavoritesNote } from '@/api/library'
import { getFavoriteQueueTracks, getFavoritesCounts, type FavoriteKind, type FavoritesCounts } from '@/api/favorites'
import { favoriteMark, favoriteState, seedFavorites } from '@/composables/favoriteState'
import { onLibraryPagesInvalidated } from '@/composables/libraryCacheInvalidation'
import FavoriteButton from '@/components/FavoriteButton.vue'
import type { FavoriteAlbumItem, FavoriteArtistItem, FavoriteTrackItem } from '@/api/library'
import { getAccounts, getServices } from '@/api/accounts'
import DownloadFavoritesModal from '@/components/DownloadFavoritesModal.vue'
import BulkDownloadDialog from '@/components/BulkDownloadDialog.vue'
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
import { formatServiceName } from '@/utils/serviceMetadata'
import { useToast } from '@/composables/useToast'
import { useTrackedDownloadJobs } from '@/composables/useTrackedDownloadJobs'
import DownloadJobStatusList from '@/components/DownloadJobStatusList.vue'
import TrackCover from '@/components/TrackCover.vue'
import { getScrollPosition, saveScrollPosition } from '@/utils/scrollMemory'

defineOptions({ name: 'FavoritesView' })

const PAGE_SIZE = 100
const TRACK_VIRTUAL_OVERSCAN = 8
const COLLECTION_VIRTUAL_OVERSCAN = 4
const GRID_MIN_CARD_PX = 210
const GRID_ROW_GAP_PX = 12
const ALBUM_GRID_ROW_HEIGHTS = { cozy: 308, compact: 264 } as const
const ARTIST_GRID_ROW_HEIGHTS = { cozy: 280, compact: 240 } as const

const route = useRoute()
const router = useRouter()
const player = usePlayer()
const toast = useToast()
const entityActions = useEntityActions()
const { density } = useDensity()

const favoritesContextMenu = ref<
  | { kind: 'track'; x: number; y: number; track: FavoriteTrackItem }
  | { kind: 'album'; x: number; y: number; album: FavoriteAlbumItem }
  | { kind: 'artist'; x: number; y: number; artist: FavoriteArtistItem }
  | null
>(null)

function openFavoriteTrackMenu(event: MouseEvent, track: FavoriteTrackItem): void {
  favoritesContextMenu.value = { kind: 'track', x: event.clientX, y: event.clientY, track }
}
function openFavoriteAlbumMenu(event: MouseEvent, album: FavoriteAlbumItem): void {
  favoritesContextMenu.value = { kind: 'album', x: event.clientX, y: event.clientY, album }
}
function openFavoriteArtistMenu(event: MouseEvent, artist: FavoriteArtistItem): void {
  favoritesContextMenu.value = { kind: 'artist', x: event.clientX, y: event.clientY, artist }
}

const favoritesContextMenuItems = computed<MenuItem[]>(() => {
  const menu = favoritesContextMenu.value
  if (!menu) return []
  if (menu.kind === 'album') {
    const album = menu.album
    return albumMenu({
      ...entityActions.albumHandlers({ id: album.id, title: album.title }),
      isFavorite: true,
      play: () => playAlbum(album),
      addToPlayQueue: () => queueAlbum(album),
      download: () => downloadAlbum(album),
      open: () => openAlbum(album.id),
    })
  }
  if (menu.kind === 'artist') {
    const artist = menu.artist
    return artistMenu({
      ...entityActions.artistHandlers({ id: artist.id, name: artist.name || 'Unknown artist' }),
      isFavorite: true,
      open: () => openArtist(artist.id),
    })
  }
  const t = menu.track
  const subject = {
    id: t.id,
    title: t.title || 'Untitled track',
    artist: t.artist || 'Unknown artist',
    album: t.album ?? null,
    coverUrl: t.cover_art_url ?? null,
    durationMs: t.duration_ms ?? null,
    explicit: t.explicit === true,
    services: t.favorite_services ?? (t.service ? [t.service] : []),
    isFavorite: true,
  }
  const base = entityActions.trackHandlers(subject)
  return trackMenu(subject, {
    ...base,
    playFromHere: () => playTrack(t),
    addToPlayQueue: () => queueTrack(t),
    toggleFavorite: async () => {
      await base.toggleFavorite?.()
      reload()
    },
  })
})

// P17 (#148): descarga como job D07, con acuse de estado en la propia vista.
const {
  jobs: trackedDownloads,
  track: trackDownloadJob,
  ensureListening: ensureDownloadJobListening,
} = useTrackedDownloadJobs()
const downloadError = ref<string | null>(null)
const downloadingAlbumId = ref<number | null>(null)

const services = ref<Service[]>([])
/** L-79: servicios con una cuenta activa; «Local» ya tiene su propia pestaña. */
const connectedServiceNames = ref<Set<string>>(new Set())
const serviceTabs = computed<FilterOption[]>(() => [
  { value: '', label: 'All services', icon: ICONS.system.batches, testid: 'favorites-service-all' },
  { value: 'local', label: 'Local', icon: ICONS.system.storage, testid: 'favorites-service-local' },
  ...services.value
    .filter((s) => s.name.toLowerCase() !== 'local')
    .filter((s) => connectedServiceNames.value.has(s.name.toLowerCase()) || s.name === service.value)
    .map(s => ({ value: s.name, label: formatServiceName(s.name), icon: ICONS.sync.linked, testid: `favorites-service-${s.name.toLowerCase()}` })),
])

/** L-82: filtro, búsqueda, orden y vista también viven en la URL, como la pestaña. */
function queryString(key: string): string {
  const v = route.query[key]
  return typeof v === 'string' ? v : ''
}
const service = ref(queryString('service'))

function serviceArg(): string | undefined {
  return service.value === '' ? undefined : service.value
}

// La búsqueda y el orden viajan al backend: abarcan todos los favoritos, no
// solo las filas cargadas (C-51, X-13, L-76).
type TrackSort = 'recent' | 'title' | 'artist'
const trackQuery = ref(queryString('q'))
const trackSort = ref<TrackSort>(
  queryString('sort') === 'title' ? 'title' : queryString('sort') === 'artist' ? 'artist' : 'recent',
)
const searchArg = (): string | undefined => trackQuery.value.trim() || undefined
const sortArg = (): string | undefined => (trackSort.value === 'recent' ? undefined : trackSort.value)

/** Un fallo de las facetas no bloquea la vista: el filtro degrada a «All». */
async function loadServices(): Promise<void> {
  try {
    services.value = await getServices()
  } catch {
    services.value = []
  }
  try {
    connectedServiceNames.value = new Set(
      (await getAccounts()).filter((a) => a.is_active).map((a) => a.service_name.toLowerCase()),
    )
  } catch {
    connectedServiceNames.value = new Set()
  }
}

/** Tope de filas por petición del backend. */
const MAX_PAGE = 500

/**
 * `reset`: primera página con esqueletos; `replace`: primera página sin ellos
 * (búsqueda u orden); `quiet`: vuelve a pedir todo lo cargado (L-83); `more`:
 * la página siguiente.
 */
type LoadMode = 'reset' | 'replace' | 'quiet' | 'more'

function pagedList<T extends { id: number }>(kind: FavoriteKind, fetch: (offset: number, limit: number) => Promise<T[]>) {
  const items = ref([]) as Ref<T[]>
  const loading = ref(true)
  const loadingMore = ref(false)
  const error = ref<string | null>(null)
  const loadMoreError = ref<string | null>(null)
  const mayHaveMore = ref(false)
  /** Sin las que se han quitado de favoritos desde que llegaron. */
  const visible = computed(() => items.value.filter((i) => favoriteState(kind, i.id) !== false))
  const loadedIds = new Set<number>()
  let requestSeq = 0
  let lastFailedMode: LoadMode = 'more'

  async function load(mode: LoadMode): Promise<string | null> {
    const seq = ++requestSeq
    const target = mode === 'quiet' ? Math.max(PAGE_SIZE, items.value.length) : PAGE_SIZE
    const start = mode === 'more' ? visible.value.length : 0
    if (mode === 'reset') loading.value = true
    else loadingMore.value = true
    loadMoreError.value = null
    if (mode === 'reset' || mode === 'replace' || (mode === 'quiet' && visible.value.length === 0)) {
      error.value = null
    }
    try {
      let rows: T[] = []
      let full = true
      while (full && rows.length < target) {
        const limit = Math.min(MAX_PAGE, target - rows.length)
        const mark = favoriteMark()
        const page = (await fetch(start + rows.length, limit)) ?? []
        if (seq !== requestSeq) return null
        seedFavorites(kind, page.map((i) => i.id), mark)
        rows = rows.concat(page)
        full = page.length === limit
      }
      if (mode === 'more') {
        const additions: T[] = []
        for (const row of rows) {
          if (!loadedIds.has(row.id)) {
            loadedIds.add(row.id)
            additions.push(row)
          }
        }
        if (additions.length > 0) {
          items.value.push(...additions)
        }
      } else {
        loadedIds.clear()
        const unique: T[] = []
        for (const row of rows) {
          if (!loadedIds.has(row.id)) {
            loadedIds.add(row.id)
            unique.push(row)
          }
        }
        items.value = unique
      }
      mayHaveMore.value = full
      error.value = null
      loadMoreError.value = null
      return null
    } catch (e) {
      if (seq !== requestSeq) return null
      const message = formatActionError(e)
      const isInitialFailure = mode === 'reset' || ((mode === 'replace' || mode === 'quiet') && visible.value.length === 0)
      if (isInitialFailure) {
        if (mode === 'reset') items.value = []
        error.value = message
      } else {
        lastFailedMode = mode
        loadMoreError.value = message
      }
      return message
    } finally {
      if (seq === requestSeq) {
        loading.value = false
        loadingMore.value = false
      }
    }
  }

  function retry(): Promise<string | null> {
    return load(lastFailedMode)
  }

  return { items, visible, loading, loadingMore, error, loadMoreError, mayHaveMore, load, retry }
}

const trackList = pagedList<FavoriteTrackItem>('track', (offset, limit) =>
  getFavoritesTracks(serviceArg(), offset, limit, searchArg(), sortArg()))
const albumList = pagedList<FavoriteAlbumItem>('album', (offset, limit) =>
  getFavoritesAlbums(serviceArg(), offset, limit, true, searchArg()))
const artistList = pagedList<FavoriteArtistItem>('artist', (offset, limit) =>
  getFavoritesArtists(serviceArg(), offset, limit, searchArg()))

const { visible: visibleTracks, loading: loadingTracks, loadingMore: loadingMoreTracks, error: tracksError, loadMoreError: tracksLoadMoreError, mayHaveMore: tracksMayHaveMore } = trackList
const { visible: visibleAlbums, loading: loadingAlbums, loadingMore: loadingMoreAlbums, error: albumsError, loadMoreError: albumsLoadMoreError, mayHaveMore: albumsMayHaveMore } = albumList
const { visible: visibleArtists, loading: loadingArtists, loadingMore: loadingMoreArtists, error: artistsError, loadMoreError: artistsLoadMoreError, mayHaveMore: artistsMayHaveMore } = artistList

/** Totales del backend (C-21); sin ellos, lo cargado y un «+». */
const counts = ref<FavoritesCounts | null>(null)
let countsSeq = 0
async function loadCounts(): Promise<void> {
  const seq = ++countsSeq
  try {
    const next = await getFavoritesCounts(serviceArg(), searchArg())
    if (seq === countsSeq) counts.value = next
  } catch {
    if (seq === countsSeq) counts.value = null
  }
}

function loadAll(mode: LoadMode): Promise<[string | null, string | null, string | null]> {
  void loadCounts()
  return Promise.all([trackList.load(mode), albumList.load(mode), artistList.load(mode)])
}

function reload(): void {
  downloadError.value = null
  void loadAll('reset')
}

// El filtro de servicio recarga las tres pestañas desde offset 0 (las
// respuestas viejas se descartan por seq).
watch(service, () => {
  resetTracksScroll()
  resetAlbumsScroll()
  resetArtistsScroll()
  reload()
})

let searchTimer: ReturnType<typeof setTimeout> | null = null
watch(trackQuery, () => {
  if (searchTimer) clearTimeout(searchTimer)
  searchTimer = setTimeout(() => {
    resetTracksScroll()
    resetAlbumsScroll()
    resetArtistsScroll()
    void loadAll('replace')
  }, 200)
})
watch(trackSort, () => {
  resetTracksScroll()
  void trackList.load('replace')
})

function countLabel(total: number | undefined, loading: boolean, loaded: number, mayHaveMore: boolean): string {
  if (loading && loaded === 0) return '…'
  if (total !== undefined) return String(total)
  return mayHaveMore ? `${loaded}+` : String(loaded)
}
const tracksCountLabel = computed(() =>
  countLabel(counts.value?.tracks, loadingTracks.value, visibleTracks.value.length, tracksMayHaveMore.value))
const albumsCountLabel = computed(() =>
  countLabel(counts.value?.albums, loadingAlbums.value, visibleAlbums.value.length, albumsMayHaveMore.value))
const artistsCountLabel = computed(() =>
  countLabel(counts.value?.artists, loadingArtists.value, visibleArtists.value.length, artistsMayHaveMore.value))

// La pestaña activa vive en la URL: esta vista no está en KeepAlive y sin
// esto volver desde la ficha de un artista caía otra vez en «Albums».
type FavoritesTab = 'tracks' | 'albums' | 'artists'
const activeTab = ref<FavoritesTab>(
  route.query.tab === 'artists' ? 'artists' : route.query.tab === 'albums' ? 'albums' : 'tracks',
)
const viewMode = ref<'grid' | 'list'>(queryString('view') === 'list' ? 'list' : 'grid')
const scroller = ref<HTMLElement | null>(null)
const gridColumns = ref(1)
useGridColumns(scroller, viewMode, gridColumns, GRID_MIN_CARD_PX)

const trackRowHeight = computed(() => DENSITY_ROW_HEIGHTS.track[density.value])
const albumRowHeight = computed(() =>
  viewMode.value === 'grid' ? ALBUM_GRID_ROW_HEIGHTS[density.value] : DENSITY_ROW_HEIGHTS.album[density.value],
)
const artistRowHeight = computed(() =>
  viewMode.value === 'grid' ? ARTIST_GRID_ROW_HEIGHTS[density.value] : DENSITY_ROW_HEIGHTS.artist[density.value],
)

const albumRows = computed(() => chunkRows(visibleAlbums.value, gridColumns.value))
const artistRows = computed(() => chunkRows(visibleArtists.value, gridColumns.value))

const {
  containerRef: tracksContainerRef,
  totalHeight: tracksTotalHeight,
  startIndex: tracksStartIndex,
  offsetY: tracksOffsetY,
  visibleItems: visibleTrackWindow,
  handleScroll: handleTracksScroll,
  reset: resetTracksScroll,
  scrollToOffset: scrollTracksToOffset,
} = useVirtualWindow(visibleTracks, {
  rowHeight: trackRowHeight,
  overscan: TRACK_VIRTUAL_OVERSCAN,
})

const {
  containerRef: albumsContainerRef,
  totalHeight: albumsTotalHeight,
  offsetY: albumsOffsetY,
  visibleItems: visibleAlbumRows,
  handleScroll: handleAlbumsScroll,
  reset: resetAlbumsScroll,
  scrollToOffset: scrollAlbumsToOffset,
} = useVirtualWindow(albumRows, {
  rowHeight: albumRowHeight,
  overscan: COLLECTION_VIRTUAL_OVERSCAN,
})

const {
  containerRef: artistsContainerRef,
  totalHeight: artistsTotalHeight,
  offsetY: artistsOffsetY,
  visibleItems: visibleArtistRows,
  handleScroll: handleArtistsScroll,
  reset: resetArtistsScroll,
  scrollToOffset: scrollArtistsToOffset,
} = useVirtualWindow(artistRows, {
  rowHeight: artistRowHeight,
  overscan: COLLECTION_VIRTUAL_OVERSCAN,
})

const visibleAlbumWindow = computed(() => visibleAlbumRows.value.flat())
const visibleArtistWindow = computed(() => visibleArtistRows.value.flat())

watch(
  scroller,
  (el) => {
    tracksContainerRef.value = el
    albumsContainerRef.value = el
    artistsContainerRef.value = el
  },
  { immediate: true },
)

watch(viewMode, () => {
  resetAlbumsScroll()
  resetArtistsScroll()
})

function activeVirtualControls(tab: FavoritesTab = activeTab.value) {
  if (tab === 'tracks') {
    return {
      totalHeight: tracksTotalHeight,
      handleScroll: handleTracksScroll,
      reset: resetTracksScroll,
      scrollToOffset: scrollTracksToOffset,
    }
  }
  if (tab === 'albums') {
    return {
      totalHeight: albumsTotalHeight,
      handleScroll: handleAlbumsScroll,
      reset: resetAlbumsScroll,
      scrollToOffset: scrollAlbumsToOffset,
    }
  }
  return {
    totalHeight: artistsTotalHeight,
    handleScroll: handleArtistsScroll,
    reset: resetArtistsScroll,
    scrollToOffset: scrollArtistsToOffset,
  }
}

const tabs = computed(() => [
  { id: 'tracks' as const, label: 'Tracks', count: tracksCountLabel.value },
  { id: 'albums' as const, label: 'Albums', count: albumsCountLabel.value },
  { id: 'artists' as const, label: 'Artists', count: artistsCountLabel.value },
])

function selectTab(tab: FavoritesTab): void {
  if (activeTab.value === tab) return
  activeTab.value = tab
  activeVirtualControls(tab).reset()
  saveScrollPosition(scrollKey(tab), 0)
  void router.replace({ query: { ...route.query, tab } })
}

watch([service, trackQuery, trackSort, viewMode], () => {
  const query: Record<string, string | undefined> = { ...route.query } as Record<string, string | undefined>
  query.service = service.value || undefined
  query.q = trackQuery.value.trim() || undefined
  query.sort = trackSort.value === 'recent' ? undefined : trackSort.value
  query.view = viewMode.value === 'grid' ? undefined : viewMode.value
  void router.replace({ query })
})
function toTrackPlayerTrack(track: FavoriteTrackItem): PlayerTrack {
  return buildPlayerTrack({
    id: track.id,
    title: track.title || 'Untitled track',
    artist: track.artist || 'Unknown Artist',
    album: track.album ?? null,
    coverUrl: track.cover_art_url ?? null,
    durationMs: track.duration_ms ?? null,
    explicit: track.explicit,
  })
}

async function playTrack(track: FavoriteTrackItem): Promise<void> {
  try {
    await player.replaceQueueAndPlay(visibleTracks.value.map(toTrackPlayerTrack).slice(
      Math.max(0, visibleTracks.value.indexOf(track)),
    ))
  } catch (err) {
    const msg = formatActionError(err)
    if (msg.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', 'This track has no available streaming provider source.')
    } else {
      toast.error('Playback error', msg)
    }
  }
}

/**
 * L-86: Play all / Shuffle con todos los favoritos del filtro en una sola
 * consulta ligera (sin bucle de páginas ni mutar la lista montada en el DOM).
 */
const playingAllMode = ref<'play' | 'shuffle' | null>(null)
const playingAllTracks = computed(() => playingAllMode.value !== null)
async function playAllTracks(shuffle: boolean): Promise<void> {
  if (playingAllTracks.value) return
  playingAllMode.value = shuffle ? 'shuffle' : 'play'
  try {
    const mark = favoriteMark()
    const queueRows = await getFavoriteQueueTracks(serviceArg(), searchArg(), sortArg())
    seedFavorites('track', queueRows.map(track => track.id), mark)
    const rows = queueRows
      .filter((track) => favoriteState('track', track.id) !== false)
      .map((track) => buildPlayerTrack({
        ...track,
        title: track.title || 'Untitled track',
        artist_name: track.artist_name || 'Unknown Artist',
      }))
    if (rows.length === 0) return
    if (shuffle) {
      for (let i = rows.length - 1; i > 0; i--) {
        const j = Math.floor(Math.random() * (i + 1))
        ;[rows[i], rows[j]] = [rows[j], rows[i]]
      }
    }
    await player.replaceQueueAndPlay(rows)
  } catch (err) {
    toast.error(shuffle ? 'Could not shuffle favorites' : 'Could not play favorites', formatActionError(err))
  } finally {
    playingAllMode.value = null
  }
}

async function queueTrack(track: FavoriteTrackItem): Promise<void> {
  try {
    const outcome = await player.enqueue(toTrackPlayerTrack(track))
    toast.success(
      outcome === 'started' ? 'Playing track' : 'Queued for playback',
      track.title || 'Untitled track',
    )
  } catch (err) {
    toast.error('Failed to queue track', formatActionError(err))
  }
}

function formatFavoritedAt(value?: string | null): string {
  if (!value) return '—'
  const d = parseSqliteUtc(value)
  return d ? d.toLocaleDateString() : '—'
}

// Cabecera (Stitch «Favorites»): sincronizar y descargar favoritos.
const syncingFavorites = ref(false)
const downloadModalOpen = ref(false)
const downloadModalQuality = ref<JobQuality | undefined>(undefined)
/** Descarga de favoritas de verdad (2026-12-25); el formulario técnico queda en «Advanced job…». */
const bulkDownloadOpen = ref(false)

function openDownloadFavorites(quality?: JobQuality): void {
  downloadModalQuality.value = quality
  bulkDownloadOpen.value = true
}

/** Servicios con sync de favoritos en `sync_favorites` (favorites.rs). */
const FAVORITES_SYNC_SERVICES = new Set(['tidal', 'qobuz', 'spotify', 'deezer', 'soundcloud', 'apple_music'])

/** Sincroniza los favoritos de cada cuenta activa; un fallo no frena al resto. */
async function syncAllFavorites(): Promise<void> {
  if (syncingFavorites.value) return
  syncingFavorites.value = true
  try {
    // L-70: solo los servicios que tienen sync de favoritos; la Local Library
    // no tiene y siempre acababa en «Failed: local».
    const accounts = (await getAccounts()).filter((a) => a.is_active && FAVORITES_SYNC_SERVICES.has(a.service_name.toLowerCase()))
    if (accounts.length === 0) {
      toast.warning('No connected accounts', 'Connect a service in Accounts to sync its favorites.')
      return
    }
    let imported = 0
    const failed: string[] = []
    for (const account of accounts) {
      try {
        const res = await syncFavorites(account.service_name, 'all', account.id)
        imported += res.imported ?? 0
        const unsaved = unsavedFavoritesNote(res)
        if (unsaved) failed.push(`${account.service_name}: ${unsaved}`)
      } catch (err) {
        const message = formatActionError(err)
        // L-70: una cuenta sin credenciales válidas se arregla reconectándola.
        const needsReconnect = /token|credential|auth|unauthori[sz]ed|401|expired|login/i.test(message)
        failed.push(needsReconnect ? `${account.service_name} (reconnect it in Accounts)` : `${account.service_name}: ${message}`)
      }
    }
    if (failed.length > 0) {
      toast.error('Favorites sync incomplete', `Failed: ${failed.join('; ')}. Imported ${imported} items.`)
    } else {
      toast.success('Favorites synced', `${imported} items imported from ${accounts.length} account(s).`)
    }
    reload()
  } catch (err) {
    toast.error('Could not sync favorites', formatActionError(err))
  } finally {
    syncingFavorites.value = false
  }
}

/** L-81: cada pista lleva su propio artista; el del álbum solo si falta. */
function toPlayerTrack(track: { id: number; title: string; artist_name?: string | null }, album: FavoriteAlbumItem): PlayerTrack {
  return {
    id: track.id,
    title: track.title,
    artist: track.artist_name || album.artist || 'Unknown Artist',
    album: album.title || null,
    coverUrl: album.cover_art_url ?? null,
  }
}

async function withAlbumTracks(album: FavoriteAlbumItem): Promise<{ id: number; title: string; artist_name?: string | null }[] | null> {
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
    toast.error('Failed to load album', formatActionError(err))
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
    const msg = formatActionError(err)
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
    const outcome = await player.enqueueMany(tracks.map(track => toPlayerTrack(track, album)))
    if (outcome === 'started') {
      toast.success('Playing album', `${album.title} · ${tracks.length} tracks queued`)
    } else {
      toast.success('Queued for playback', `${album.title} · ${tracks.length} tracks`)
    }
  } catch (err) {
    toast.error('Failed to queue tracks', formatActionError(err))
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
    const message = formatActionError(error)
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

function onScrollerScroll(event: Event): void {
  activeVirtualControls().handleScroll(event)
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
    const controls = activeVirtualControls(tab)
    for (let page = 0; page <= MAX_RESTORE_PAGES; page++) {
      await nextTick()
      const el = scroller.value
      if (!el) return
      const contentHeight = Math.max(el.scrollHeight, controls.totalHeight.value)
      const reachable = Math.max(0, contentHeight - el.clientHeight)
      const hasMore = tab === 'tracks' ? tracksMayHaveMore.value : tab === 'albums' ? albumsMayHaveMore.value : artistsMayHaveMore.value
      if (reachable >= target || !hasMore) {
        controls.scrollToOffset(target)
        return
      }
      // La página inicial no llega al offset guardado: se cargan más.
      const err = await (tab === 'tracks' ? trackList : tab === 'albums' ? albumList : artistList).load('more')
      if (err) return
    }
  } finally {
    restoring = false
  }
}

onMounted(() => {
  void loadServices()
  void loadAll('reset').then(() => restoreScroll())
})

// Una sincronización de favoritos lanzada desde Accounts (o la automática)
// termina con esta vista abierta: sin esto mostraba la lista anterior.
// L-83: varias cuentas terminan casi a la vez; un solo refresco silencioso,
// sin esqueletos ni volver a 100 filas.
let syncRefreshTimer: ReturnType<typeof setTimeout> | null = null
async function runQuietRefresh(): Promise<void> {
  const [tracksErr, albumsErr, artistsErr] = await loadAll('quiet')
  const firstError = tracksErr ?? albumsErr ?? artistsErr
  if (firstError) {
    toast.warning('Could not refresh favorites', firstError)
  }
}
function scheduleQuietRefresh(): void {
  if (syncRefreshTimer) clearTimeout(syncRefreshTimer)
  syncRefreshTimer = setTimeout(() => {
    syncRefreshTimer = null
    void runQuietRefresh()
  }, 400)
}
// Un corazón tocado en cualquier sitio (o un lote en Library) refresca listas y totales.
const stopListening = onLibraryPagesInvalidated((reason) => {
  if (reason === 'favorite' || reason === 'library-action') scheduleQuietRefresh()
})
onBeforeUnmount(() => {
  stopListening()
  if (syncRefreshTimer) clearTimeout(syncRefreshTimer)
  if (searchTimer) clearTimeout(searchTimer)
})

void useEventBus().on(TauriEvents.FAVORITES_SYNC_COMPLETED, () => scheduleQuietRefresh())
</script>

<template>
  <div class="favorites-page h-full flex flex-col bg-base overflow-hidden">
    <div class="page-top">
      <PageHeader
        :icon="ICONS.nav.favorites"
        eyebrow="Collection"
        title="Favorites"
        subtitle="Tracks, albums and artists you marked as favorites in your library and services"
      >
        <template #badges>
          <AppBadge tone="accent" data-testid="favorites-total">{{ tracksCountLabel }} tracks · {{ albumsCountLabel }} albums · {{ artistsCountLabel }} artists</AppBadge>
        </template>
        <template #actions>
          <div role="tablist" aria-label="Favorites sections" class="view-tabs" @keydown="onViewTabsKeydown">
            <button
              v-for="tab in tabs"
              :id="`favorites-tab-${tab.id}`"
              :key="tab.id"
              type="button"
              role="tab"
              :aria-selected="activeTab === tab.id"
              :aria-controls="`favorites-panel-${tab.id}`"
              :tabindex="activeTab === tab.id ? 0 : -1"
              :data-testid="`favorites-tab-${tab.id}`"
              class="view-tab target-min"
              @click="selectTab(tab.id)"
            >
              {{ tab.label }} <span class="view-tab__count">({{ tab.count }})</span>
            </button>
          </div>
          <button
            type="button"
            class="btn btn--compact btn--secondary target-min"
            data-testid="favorites-sync"
            title="Sync only your favorite tracks, albums and artists from every connected account. Nothing is downloaded."
            :disabled="syncingFavorites"
            @click="syncAllFavorites"
          >
            <AppIcon :name="ICONS.sync.linked" size="sm" :class="{ 'animate-spin': syncingFavorites }" />
            {{ syncingFavorites ? 'Syncing…' : 'Sync favorites' }}
          </button>
          <QualitySplitButton
            testid="favorites-download-all"
            title="Download favorites"
            button-class="btn btn--compact btn--secondary target-min"
            @choose="openDownloadFavorites($event)"
          >
            <AppIcon :name="ICONS.nav.downloads" size="sm" /> Download favorites
          </QualitySplitButton>
        </template>
      </PageHeader>
      <!-- Filtro de servicio + vista: tarjeta redondeada (Stitch 04). -->
      <FilterBar
        v-model="service"
        :options="serviceTabs"
        label="Filter by service"
        data-testid="favorites-filter-service"
      >
        <template #controls>
          <div class="filter-search">
            <AppIcon :name="ICONS.library.filter" size="xs" class="filter-search__icon" />
            <input
              v-model="trackQuery"
              type="search"
              data-testid="favorites-tracks-filter"
              class="filter-field"
              :placeholder="activeTab === 'artists' ? 'Search by name…' : 'Search by title, artist…'"
              aria-label="Search favorites"
            />
          </div>
          <template v-if="activeTab === 'tracks'">
            <select
              v-model="trackSort"
              data-testid="favorites-tracks-sort"
              class="filter-field"
              aria-label="Sort favorite tracks"
            >
              <option value="recent">Recently favorited</option>
              <option value="title">Title</option>
              <option value="artist">Artist</option>
            </select>
            <button
              type="button"
              class="btn btn--compact btn--secondary target-min"
              data-testid="favorites-tracks-play-all"
              title="Play all favorite tracks in this filter"
              :disabled="playingAllTracks || visibleTracks.length === 0"
              @click="playAllTracks(false)"
            >
              <AppIcon
                :name="playingAllMode === 'play' ? ICONS.status.loading : ICONS.media.play"
                size="sm"
                :class="{ 'animate-spin': playingAllMode === 'play' }"
              />
              {{ playingAllMode === 'play' ? 'Loading tracks…' : 'Play all' }}
            </button>
            <button
              type="button"
              class="btn btn--compact btn--ghost target-min"
              data-testid="favorites-tracks-shuffle"
              title="Shuffle all favorite tracks in this filter"
              :disabled="playingAllTracks || visibleTracks.length === 0"
              @click="playAllTracks(true)"
            >
              <AppIcon
                :name="playingAllMode === 'shuffle' ? ICONS.status.loading : ICONS.media.shuffle"
                size="sm"
                :class="{ 'animate-spin': playingAllMode === 'shuffle' }"
              />
              {{ playingAllMode === 'shuffle' ? 'Loading tracks…' : 'Shuffle' }}
            </button>
          </template>
          <div v-else class="inline-flex rounded-lg border border-line bg-lowest p-0.5 shrink-0" role="group" aria-label="View mode">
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
        </template>
      </FilterBar>
    </div>

    <div ref="scroller" data-testid="favorites-scroller" class="flex-1 min-h-0 overflow-y-auto custom-scrollbar" @scroll="onScrollerScroll">
      <div v-if="trackedDownloads.length || downloadError" class="page-gutter pt-(--density-gutter)">
        <DownloadJobStatusList
          v-if="trackedDownloads.length"
          :jobs="trackedDownloads"
          @open="openDownloads"
        />
        <div v-if="downloadError" class="mb-3" data-testid="favorites-download-error">
          <ShellBanner tone="error">{{ downloadError }}</ShellBanner>
        </div>
      </div>

      <!-- Tracks -->
      <section
        v-if="activeTab === 'tracks'"
        id="favorites-panel-tracks"
        role="tabpanel"
        aria-labelledby="favorites-tab-tracks"
        class="page-body"
        data-testid="favorites-tracks-section"
      >
        <div v-if="tracksError && visibleTracks.length === 0" class="py-4" data-testid="favorites-tracks-error">
          <ErrorMessage title="Could not load favorite tracks" :message="tracksError" retry-label="Try again" @retry="reload" />
        </div>

        <div v-else-if="loadingTracks" class="py-4" data-testid="favorites-tracks-loading">
          <SkeletonRows variant="rows" :count="8" label="Loading favorite tracks…" />
        </div>

        <div v-else-if="visibleTracks.length === 0" class="py-8" data-testid="favorites-tracks-empty">
          <EmptyState
            :kind="service || trackQuery ? 'filtered' : 'empty'"
            :icon="service || trackQuery ? undefined : ICONS.media.track"
            :title="service || trackQuery ? 'No favorite tracks match this filter.' : 'No favorite tracks yet.'"
            hint="Favorite tracks from your library or sync them from a service."
          />
        </div>

        <template v-else>
          <div class="rounded-xl bg-surface border border-line overflow-hidden">
            <div :style="{ height: `${tracksTotalHeight}px`, position: 'relative', width: '100%' }">
              <div
                class="divide-y divide-line/60"
                :style="{ transform: `translateY(${tracksOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }"
              >
                <div
                  v-for="(track, index) in visibleTrackWindow"
                  :key="track.id"
                  data-testid="favorites-track-row"
                  :data-track-id="track.id"
                  :style="{ height: `${trackRowHeight}px` }"
                  :class="[
                    'row-height box-border overflow-hidden group px-4 flex items-center gap-3 hover:bg-elevated transition-colors',
                    density === 'compact' ? 'py-0.5' : 'py-2',
                    { 'is-now-playing': player.current?.value?.id === track.id },
                  ]"
                  :aria-current="player.current?.value?.id === track.id ? 'true' : undefined"
                  @dblclick="playTrack(track)"
                  @contextmenu.prevent="openFavoriteTrackMenu($event, track)"
                >
                  <span class="w-8 text-right text-xs text-ink-3 tabular-nums shrink-0">{{ tracksStartIndex + index + 1 }}</span>
                  <TrackCover
                    :src="track.cover_art_url"
                    :item-id="track.id"
                    :alt="track.title ?? ''"
                    :size-class="density === 'compact' ? 'w-7 h-7 shrink-0' : 'w-10 h-10 shrink-0'"
                    rounded="rounded-md"
                    icon="music_note"
                  />
                  <div class="min-w-0 flex-1">
                    <div class="flex items-center gap-1 min-w-0">
                      <SectionHeading class="font-medium text-ink text-sm truncate">{{ track.title || 'Untitled track' }}</SectionHeading>
                      <ExplicitBadge :explicit="track.explicit" />
                    </div>
                    <p class="text-xs text-ink-2 truncate">
                      {{ track.artist || 'Unknown artist' }}<span v-if="track.album"> · {{ track.album }}</span>
                    </p>
                  </div>
                  <FavoriteOriginLogos :origins="track.favorite_services" :service="track.service" :local-only="track.local_only" data-testid="favorites-track-service" />
                  <span
                    v-if="track.duration_ms"
                    data-testid="favorites-track-duration"
                    class="hidden sm:block w-12 text-xs font-mono text-ink-3 text-right tabular-nums shrink-0"
                  >{{ formatTrackDuration(track.duration_ms) }}</span>
                  <span class="hidden md:block w-24 text-xs text-ink-3 text-right shrink-0" data-testid="favorites-track-date">
                    {{ formatFavoritedAt(track.favorited_at) }}
                  </span>
                  <span class="flex items-center gap-1 shrink-0">
                    <FavoriteButton :id="track.id" :name="track.title || 'this track'" :initial="true" />
                    <button
                      type="button"
                      data-testid="favorites-track-play"
                      class="btn btn--ghost btn--compact target-min p-1 rounded-full text-ink-2 hover:text-accent-ink"
                      title="Play track"
                      :aria-label="formatActionLabel('Play track', track.title)"
                      @click="playTrack(track)"
                    >
                      <AppIcon :name="ICONS.media.play" size="md" />
                    </button>
                    <button
                      type="button"
                      data-testid="favorites-track-queue"
                      class="btn btn--ghost btn--compact target-min p-1 rounded-full text-ink-2 hover:text-accent-ink"
                      title="Queue track for playback"
                      :aria-label="formatActionLabel('Queue track for playback', track.title)"
                      @click="queueTrack(track)"
                    >
                      <AppIcon :name="ICONS.library.addToPlaylist" size="md" />
                    </button>
                  </span>
                </div>
              </div>
            </div>
          </div>
          <div v-if="tracksLoadMoreError" class="pt-3" data-testid="favorites-tracks-load-more-error">
            <ShellBanner tone="error" title="Could not load more favorite tracks">
              {{ tracksLoadMoreError }}
              <template #actions>
                <button
                  type="button"
                  class="btn btn--secondary btn--compact target-min"
                  data-testid="favorites-tracks-retry-more"
                  :disabled="loadingMoreTracks"
                  @click="trackList.retry()"
                >
                  Retry
                </button>
              </template>
            </ShellBanner>
          </div>
          <div v-if="tracksMayHaveMore" class="py-3 text-center">
            <button
              type="button"
              data-testid="favorites-tracks-more"
              class="btn btn--secondary target-min"
              :disabled="loadingMoreTracks"
              @click="trackList.load('more')"
            >
              {{ loadingMoreTracks ? 'Loading more tracks…' : 'Load more tracks' }}
            </button>
          </div>
        </template>
      </section>

      <!-- Albums -->
      <section
        v-else-if="activeTab === 'albums'"
        id="favorites-panel-albums"
        role="tabpanel"
        aria-labelledby="favorites-tab-albums"
        class="page-body"
        data-testid="favorites-albums-section"
      >

        <div v-if="albumsError && visibleAlbums.length === 0" class="py-4" data-testid="favorites-albums-error">
          <ErrorMessage title="Could not load favorite albums" :message="albumsError" retry-label="Try again" @retry="reload" />
        </div>

        <div v-else-if="loadingAlbums" class="py-4" data-testid="favorites-albums-loading">
          <SkeletonRows variant="grid" :count="10" label="Loading favorite albums…" />
        </div>

        <div v-else-if="visibleAlbums.length === 0" class="py-8" data-testid="favorites-albums-empty">
          <EmptyState
            :kind="service || trackQuery ? 'filtered' : 'empty'"
            :icon="service || trackQuery ? undefined : ICONS.media.album"
            :title="service || trackQuery ? 'No favorite albums match this filter.' : 'No favorite albums yet.'"
            hint="Favorite albums from your library or sync them from a service."
          />
        </div>

        <template v-else>
          <div
            :class="viewMode === 'list' ? 'rounded-xl bg-surface border border-line' : undefined"
          >
            <div :style="{ height: `${albumsTotalHeight}px`, position: 'relative', width: '100%' }">
              <div
                :class="viewMode === 'grid' ? 'grid gap-x-3 gap-y-3' : 'divide-y divide-line/60'"
                :style="viewMode === 'grid'
                  ? { transform: `translateY(${albumsOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0, gridTemplateColumns: `repeat(${gridColumns}, minmax(0, 1fr))` }
                  : { transform: `translateY(${albumsOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }"
              >
                <div
                  v-for="album in visibleAlbumWindow"
                  :key="album.id"
                  data-testid="favorites-album-card"
                  :data-album-id="album.id"
                  :style="viewMode === 'grid'
                    ? { height: `${albumRowHeight - GRID_ROW_GAP_PX}px` }
                    : { height: `${albumRowHeight}px` }"
                  :class="viewMode === 'grid'
                    ? 'relative group cursor-pointer flex flex-col justify-between box-border rounded-xl bg-surface border border-line fluid-card-pad hover:border-line-strong transition-colors'
                    : [
                      'relative group cursor-pointer px-4 flex items-center justify-between gap-3 box-border hover:bg-elevated transition-colors',
                      density === 'compact' ? 'py-1' : 'py-3',
                    ]"
                  @click="openAlbum(album.id, $event)"
                  @contextmenu.prevent="openFavoriteAlbumMenu($event, album)"
                >
                  <StretchedButton
                    :label="`Open album ${album.title || 'Untitled album'}`"
                    :rounded-class="viewMode === 'grid' ? 'rounded-xl' : ''"
                  />
                  <div :class="viewMode === 'grid' ? 'relative min-w-0' : 'flex items-center gap-3 min-w-0 flex-1'">
                    <TrackCover
                      :src="album.cover_art_url"
                      :item-id="album.id"
                      :alt="album.title"
                      :size-class="viewMode === 'grid'
                        ? (density === 'compact' ? 'w-28 h-28 mx-auto shrink-0' : 'w-36 h-36 mx-auto shrink-0')
                        : (density === 'compact' ? 'w-9 h-9 shrink-0' : 'w-11 h-11 shrink-0')"
                      :rounded="viewMode === 'grid' ? 'rounded-lg mb-2.5' : 'rounded-lg'"
                      icon="album"
                    />
                    <div :class="viewMode === 'grid' ? 'min-w-0' : 'min-w-0 flex-1'">
                      <SectionHeading class="font-medium text-ink text-sm truncate group-hover:text-accent-ink transition-colors">
                        {{ album.title || 'Untitled album' }}
                      </SectionHeading>
                      <p class="text-xs text-ink-2 truncate">
                        {{ album.artist || 'Unknown artist' }}
                        <span v-if="typeof album.total_tracks === 'number' && album.total_tracks > 0"> · {{ album.total_tracks }} tracks</span>
                        <span v-else> · Tracklist not expanded</span>
                      </p>
                    </div>
                  </div>
                  <div :class="viewMode === 'grid' ? 'flex items-center justify-between mt-2.5 pt-2 border-t border-line/60 shrink-0' : 'flex items-center gap-3 shrink-0'">
                    <FavoriteOriginLogos :origins="album.favorite_services" :service="album.service" :local-only="album.local_only" data-testid="favorites-album-service" />
                    <span class="relative z-10 flex items-center gap-1">
                      <FavoriteButton kind="album" :id="album.id" :name="album.title || 'this album'" :initial="true" />
                      <button
                        type="button"
                        data-testid="favorites-album-play"
                        class="btn btn--ghost btn--compact target-min p-1 rounded-full text-ink-2 hover:text-accent-ink"
                        title="Play album"
                        :aria-label="formatActionLabel('Play album', album.title)"
                        @click.stop="playAlbum(album)"
                      >
                        <AppIcon :name="ICONS.media.play" size="md" />
                      </button>
                      <button
                        type="button"
                        data-testid="favorites-album-queue"
                        class="btn btn--ghost btn--compact target-min p-1 rounded-full text-ink-2 hover:text-accent-ink"
                        title="Queue album for playback"
                        :aria-label="formatActionLabel('Queue album for playback', album.title)"
                        @click.stop="queueAlbum(album)"
                      >
                        <AppIcon :name="ICONS.library.addToPlaylist" size="md" />
                      </button>
                      <span @click.stop>
                        <QualitySplitButton
                          testid="favorites-album-download"
                          title="Download album"
                          placement="auto"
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
            </div>
          </div>
          <div v-if="albumsLoadMoreError" class="pt-3" data-testid="favorites-albums-load-more-error">
            <ShellBanner tone="error" title="Could not load more favorite albums">
              {{ albumsLoadMoreError }}
              <template #actions>
                <button
                  type="button"
                  class="btn btn--secondary btn--compact target-min"
                  data-testid="favorites-albums-retry-more"
                  :disabled="loadingMoreAlbums"
                  @click="albumList.retry()"
                >
                  Retry
                </button>
              </template>
            </ShellBanner>
          </div>
          <div v-if="albumsMayHaveMore" class="py-3 text-center">
            <button
              type="button"
              data-testid="favorites-albums-more"
              class="btn btn--secondary target-min"
              :disabled="loadingMoreAlbums"
              @click="albumList.load('more')"
            >
              {{ loadingMoreAlbums ? 'Loading more albums…' : 'Load more albums' }}
            </button>
          </div>
        </template>
      </section>

      <!-- Artists -->
      <section
        v-else-if="activeTab === 'artists'"
        id="favorites-panel-artists"
        role="tabpanel"
        aria-labelledby="favorites-tab-artists"
        class="page-body"
        data-testid="favorites-artists-section"
      >

        <div v-if="artistsError && visibleArtists.length === 0" class="py-4" data-testid="favorites-artists-error">
          <ErrorMessage title="Could not load favorite artists" :message="artistsError" retry-label="Try again" @retry="reload" />
        </div>

        <div v-else-if="loadingArtists" class="py-4" data-testid="favorites-artists-loading">
          <SkeletonRows variant="avatars" :count="8" label="Loading favorite artists…" />
        </div>

        <div v-else-if="visibleArtists.length === 0" class="py-8" data-testid="favorites-artists-empty">
          <EmptyState
            :kind="service || trackQuery ? 'filtered' : 'empty'"
            :icon="service || trackQuery ? undefined : ICONS.media.artist"
            :title="service || trackQuery ? 'No favorite artists match this filter.' : 'No favorite artists yet.'"
            hint="Favorite artists from your library or sync them from a service."
          />
        </div>

        <template v-else>
          <div
            :class="viewMode === 'list' ? 'rounded-xl bg-surface border border-line overflow-hidden' : undefined"
          >
            <div :style="{ height: `${artistsTotalHeight}px`, position: 'relative', width: '100%' }">
              <div
                :class="viewMode === 'grid' ? 'grid gap-x-3 gap-y-3' : 'divide-y divide-line/60'"
                :style="viewMode === 'grid'
                  ? { transform: `translateY(${artistsOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0, gridTemplateColumns: `repeat(${gridColumns}, minmax(0, 1fr))` }
                  : { transform: `translateY(${artistsOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }"
              >
                <div
                  v-for="artist in visibleArtistWindow"
                  :key="artist.id"
                  data-testid="favorites-artist-card"
                  :data-artist-id="artist.id"
                  :style="viewMode === 'grid'
                    ? { height: `${artistRowHeight - GRID_ROW_GAP_PX}px` }
                    : { height: `${artistRowHeight}px` }"
                  :class="viewMode === 'grid'
                    ? 'relative group cursor-pointer flex flex-col justify-between box-border overflow-hidden text-center rounded-xl bg-surface border border-line fluid-card-pad hover:border-line-strong transition-colors'
                    : [
                      'relative group cursor-pointer px-4 flex items-center justify-between gap-3 box-border overflow-hidden hover:bg-elevated transition-colors',
                      density === 'compact' ? 'py-1' : 'py-3',
                    ]"
                  @click="openArtist(artist.id, $event)"
                  @contextmenu.prevent="openFavoriteArtistMenu($event, artist)"
                >
                  <StretchedButton
                    :label="`Open artist ${artist.name || 'Unknown artist'}`"
                    :rounded-class="viewMode === 'grid' ? 'rounded-xl' : ''"
                  />
                  <div :class="viewMode === 'grid' ? 'min-w-0' : 'flex items-center gap-3 min-w-0 flex-1'">
                    <TrackCover
                      :src="artist.image_url"
                      :item-id="artist.id"
                      :alt="artist.name"
                      :size-class="viewMode === 'grid'
                        ? (density === 'compact' ? 'w-28 h-28 mx-auto shrink-0' : 'w-36 h-36 mx-auto shrink-0')
                        : (density === 'compact' ? 'w-9 h-9 shrink-0' : 'w-11 h-11 shrink-0')"
                      :rounded="viewMode === 'grid' ? 'rounded-full shadow-card mb-2.5' : 'rounded-full'"
                      icon="person"
                    />
                    <SectionHeading class="font-medium text-ink text-sm truncate group-hover:text-accent-ink transition-colors">
                      {{ artist.name || 'Unknown artist' }}
                    </SectionHeading>
                  </div>
                  <div :class="viewMode === 'grid' ? 'flex items-center justify-center gap-2 mt-2 shrink-0' : 'flex items-center gap-3 shrink-0'">
                    <FavoriteOriginLogos
                      :origins="artist.favorite_services"
                      :service="artist.service"
                      :local-only="artist.local_only"
                      data-testid="favorites-artist-service"
                    />
                    <FavoriteButton kind="artist" :id="artist.id" :name="artist.name || 'this artist'" :initial="true" class="relative z-10" />
                  </div>
                </div>
              </div>
            </div>
          </div>
          <div v-if="artistsLoadMoreError" class="pt-3" data-testid="favorites-artists-load-more-error">
            <ShellBanner tone="error" title="Could not load more favorite artists">
              {{ artistsLoadMoreError }}
              <template #actions>
                <button
                  type="button"
                  class="btn btn--secondary btn--compact target-min"
                  data-testid="favorites-artists-retry-more"
                  :disabled="loadingMoreArtists"
                  @click="artistList.retry()"
                >
                  Retry
                </button>
              </template>
            </ShellBanner>
          </div>
          <div v-if="artistsMayHaveMore" class="py-3 text-center">
            <button
              type="button"
              data-testid="favorites-artists-more"
              class="btn btn--secondary target-min"
              :disabled="loadingMoreArtists"
              @click="artistList.load('more')"
            >
              {{ loadingMoreArtists ? 'Loading more artists…' : 'Load more artists' }}
            </button>
          </div>
        </template>
      </section>
    </div>
    <BulkDownloadDialog
      v-model="bulkDownloadOpen"
      scope="favorites"
      :initial-quality="downloadModalQuality"
      @advanced="downloadModalOpen = true"
    />
    <DownloadFavoritesModal
      v-model="downloadModalOpen"
      :initial-quality="downloadModalQuality"
      :initial-type="activeTab"
      :initial-service="service"
    />
    <ContextMenu
      :open="!!favoritesContextMenu"
      :x="favoritesContextMenu?.x ?? 0"
      :y="favoritesContextMenu?.y ?? 0"
      :items="favoritesContextMenuItems"
      testid-prefix="favorites-context"
      @close="favoritesContextMenu = null"
    />
  </div>
</template>

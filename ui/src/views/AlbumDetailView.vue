<template>
  <div class="h-full flex flex-col bg-base overflow-hidden">
    <!-- Header with back navigation -->
    <div class="page-top">
      <header class="flex items-center gap-4 rounded-lg border border-line bg-surface fluid-card-pad">
        <button
          type="button"
          class="btn btn--ghost btn--compact target-min p-2"
          aria-label="Go back"
          @click="goBack"
        >
          <AppIcon :name="ICONS.nav.wizardBack" size="md" class="text-ink-2" />
        </button>
        <div class="min-w-0">
          <h1 class="select-text text-xl font-semibold text-ink truncate">{{ album?.title || 'Album' }}</h1>
          <p class="text-sm text-ink-2 truncate">{{ album?.artist_name }}</p>
        </div>
      </header>
    </div>

    <!-- Main content -->
    <main class="flex-1 overflow-y-auto">
      <!-- Loading state -->
      <div v-if="isLoading" class="flex items-center justify-center h-64">
        <div class="flex items-center gap-3 text-ink-2">
          <AppIcon :name="ICONS.status.loading" size="lg" class="animate-spin" />
          <span>Loading album...</span>
        </div>
      </div>

      <!-- Error state -->
      <div v-else-if="error" class="page-body max-w-xl mx-auto">
        <ErrorMessage title="Failed to load album" :message="error" retry-label="Try Again" @retry="loadAlbum" />
      </div>

      <!-- Album content -->
      <div v-else-if="album" class="page-body space-y-(--density-margin)">
        <!-- Album header -->
        <div ref="headerEl" class="flex gap-6">
          <TrackCover
            :src="album.cover_art_url"
            :item-id="album.id"
            :alt="album.title"
            size-class="w-48 h-48"
            rounded="rounded-xl"
            icon="album"
          />

          <!-- Album info -->
          <div class="select-text flex-1 flex flex-col justify-center min-w-0">
            <span class="text-xs font-semibold text-accent-ink uppercase tracking-wide mb-1">Album</span>
            <h2 class="select-text text-3xl font-bold text-ink mb-2">{{ album.title }}</h2>
            <!-- L-46: el artista lleva a su página. -->
            <p class="text-lg text-ink-2 mb-4">
              <button
                v-if="album.tracks?.length"
                type="button"
                class="hover:text-ink hover:underline cursor-pointer text-left"
                data-testid="album-artist-link"
                @click="goToArtistOf(album.tracks[0].id)"
              >{{ album.artist_name }}</button>
              <span v-else>{{ album.artist_name }}</span>
            </p>

            <div class="flex flex-wrap items-center gap-4 text-sm text-ink-2">
              <span v-if="album.release_year" class="flex items-center gap-1">
                <AppIcon :name="ICONS.media.calendar" size="sm" />
                {{ album.release_year }}
              </span>
              <span class="flex items-center gap-1">
                <AppIcon :name="ICONS.media.track" size="sm" />
                {{ formatAlbumTrackCount(album.track_count, fullTrackCount ?? album.declared_tracks) }}
              </span>
              <span class="flex items-center gap-1">
                <AppIcon :name="ICONS.status.scheduled" size="sm" />
                {{ formatDuration(album.total_duration_ms) }}
              </span>
              <AppBadge v-if="album.genre" tone="neutral">
                {{ album.genre }}
              </AppBadge>
            </div>

            <!-- Actions -->
            <div class="flex flex-wrap gap-3 mt-4 items-center">
              <QualitySplitButton
                testid="album-download"
                button-class="btn btn--primary target-min flex items-center gap-2"
                @choose="downloadAlbum"
              >
                <AppIcon :name="ICONS.nav.downloads" size="md" />
                Download All
              </QualitySplitButton>
              <button
                type="button"
                class="btn btn--secondary target-min flex items-center gap-2"
                @click="playAlbum()"
              >
                <AppIcon :name="ICONS.media.play" size="md" />
                Play Album
              </button>
              <button
                type="button"
                class="btn btn--secondary target-min p-2"
                :title="isFavorite ? 'Remove from favorites' : 'Add to favorites'"
                :aria-label="isFavorite ? 'Remove from favorites' : 'Add to favorites'"
                @click="handleToggleFavorite"
              >
                <AppIcon
                  :name="ICONS.nav.favorites"
                  size="lg"
                  :active="isFavorite"
                  :class="isFavorite ? 'text-heart' : 'text-ink-3'"
                />
              </button>
              <span v-if="isFavorite && isLocalFavorite" data-testid="local-favorite-label" class="self-center rounded px-2 py-0.5 text-xs font-medium bg-elevated text-ink-2" title="No connected service took this favorite. Syncify keeps it, and syncs won't turn it off.">Local favorite</span>
            </div>
          </div>
        </div>

        <!-- Track list -->
        <section>
          <div class="flex items-center gap-3 mb-4">
            <h3 class="text-lg font-semibold text-ink">Tracks</h3>
            <span v-if="fullLoading" class="flex items-center gap-1.5 text-xs text-ink-2" data-testid="album-full-loading">
              <AppIcon :name="ICONS.status.loading" size="sm" class="animate-spin" />
              Loading the full album…
            </span>
          </div>
          <div
            v-if="fullError && !fullLoading"
            class="notice-banner mb-3"
            role="status"
            data-testid="album-full-notice"
          >
            <AppIcon :name="ICONS.status.info" size="md" />
            <p class="flex-1">Showing only your tracks. The rest of the album could not be loaded from Qobuz or Tidal right now.</p>
            <button type="button" class="btn btn--ghost btn--compact" @click="loadFullTracklist(true)">Retry</button>
          </div>

          <div v-if="rows.length === 0" class="rounded-xl border border-line bg-surface px-6 py-8">
            <EmptyState
              :icon="ICONS.media.album"
              title="No tracks indexed for this album yet"
              hint="This album was imported from your library catalog, but its tracklist may still be synchronizing or expanding from the streaming provider."
            >
              <template #actions>
                <div class="flex justify-center gap-3">
                  <button
                    type="button"
                    class="btn btn--primary target-min flex items-center gap-2"
                    data-testid="album-refresh-tracklist"
                    :disabled="isRefreshingTracklist"
                    @click="refreshTracklist"
                  >
                    <AppIcon :name="ICONS.sync.retry" size="md" :class="{ 'animate-spin': isRefreshingTracklist }" />
                    {{ isRefreshingTracklist ? 'Refreshing…' : 'Refresh Album' }}
                  </button>
                  <button type="button" class="btn btn--secondary target-min" @click="goBack">
                    Back to Library
                  </button>
                </div>
              </template>
            </EmptyState>
          </div>

          <div v-else class="bg-surface rounded-xl border border-line overflow-hidden">
            <template v-for="(row, index) in rows" :key="row.key">
            <!-- L-43: cabecera «Disc N» cuando el álbum tiene más de un disco. -->
            <div
              v-if="hasMultipleDiscs && (index === 0 || discOf(rows[index - 1]) !== discOf(row))"
              class="px-4 py-2 text-xs font-semibold uppercase tracking-wide text-ink-2 bg-elevated border-b border-line"
              data-testid="album-disc-header"
            >Disc {{ discOf(row) }}</div>
            <!-- Álbum completo (2026-12-25): las pistas que faltan salen atenuadas, pero se pueden seleccionar. -->
            <div
              v-if="row.ownId === null"
              data-testid="album-missing-row"
              class="select-text flex items-center gap-4 px-4 py-3 border-b border-line last:border-0 opacity-55 hover:opacity-80 transition-opacity"
              :aria-label="`${row.title}, not in your library`"
            >
              <span class="w-8 text-center text-sm text-ink-2 tabular-nums" data-testid="album-track-number">{{ row.track_number ?? index + 1 }}</span>
              <div class="w-9 h-9 rounded-md bg-elevated shrink-0" aria-hidden="true" />
              <div class="flex-1 min-w-0">
                <p class="font-medium text-ink truncate">{{ row.title }}</p>
                <p v-if="row.artist_name" class="text-sm text-ink-2 truncate">{{ row.artist_name }}</p>
              </div>
              <AppBadge v-if="row.service" tone="neutral" data-testid="album-missing-service">{{ formatServiceName(row.service) }}</AppBadge>
              <span class="text-sm text-ink-2 tabular-nums">{{ formatTrackDuration(row.duration_ms) }}</span>
              <button
                type="button"
                class="btn btn--ghost btn--compact target-min p-2 rounded-full text-ink-2 hover:text-heart"
                :title="row.adding ? 'Adding to your library…' : `Add to your library (favorite on ${formatServiceName(row.service ?? '')})`"
                :aria-label="`Add ${row.title} to your library`"
                :disabled="row.adding || !row.service || !row.serviceTrackId"
                data-testid="album-missing-add"
                @click="addMissingTrack(row)"
              >
                <AppIcon :name="ICONS.nav.favorites" size="md" :active="row.adding" :class="row.adding ? 'text-heart' : ''" />
              </button>
            </div>
            <div
              v-else
              :class="{ 'is-now-playing': player.current?.value?.id === row.ownId }"
              :aria-current="player.current?.value?.id === row.ownId ? 'true' : undefined"
              data-testid="album-track-row"
              class="flex items-center gap-4 px-4 py-3 hover:bg-elevated transition-colors border-b border-line last:border-0 group"
            >
              <!-- L-43/L-47: número de pista real; al pasar por la fila, reproducir desde aquí. -->
              <span class="w-8 text-center text-sm text-ink-2 tabular-nums group-hover:hidden" data-testid="album-track-number">{{ row.track_number ?? index + 1 }}</span>
              <button
                type="button"
                class="w-8 hidden group-hover:flex items-center justify-center text-ink hover:text-accent-ink target-min"
                :aria-label="`Play ${row.title}`"
                data-testid="album-track-play"
                @click="playFromRow(row)"
              >
                <AppIcon :name="ICONS.media.play" size="md" />
              </button>
              <!-- All tracks share the album cover. -->
              <TrackCover
                :src="album.cover_art_url"
                :item-id="row.ownId"
                :alt="album.title"
                size-class="w-9 h-9"
              />
              <div class="flex-1 min-w-0">
                <p class="font-medium text-ink truncate">{{ row.title }}</p>
                <button
                  v-if="row.artist_name"
                  type="button"
                  class="block max-w-full text-sm text-ink-2 truncate hover:text-ink hover:underline cursor-pointer text-left"
                  @click="goToArtistOf(row.ownId)"
                >{{ row.artist_name }}</button>
              </div>
              <!-- La pista propia vive en otra edición del álbum. -->
              <AppBadge
                v-if="row.editionTitle"
                tone="neutral"
                data-testid="album-track-edition"
                :title="`This track is in your library from ${row.editionTitle}`"
              >{{ row.editionTitle }}</AppBadge>
              <span class="text-sm text-ink-2 tabular-nums">{{ formatTrackDuration(row.duration_ms) }}</span>
              <button
                type="button"
                class="btn btn--ghost btn--compact target-min p-2 rounded-full text-ink-2 hover:text-accent-ink"
                title="Show Metadata"
                aria-label="Show Metadata"
                @click="showMetadata(row.ownId)"
              >
                <AppIcon :name="ICONS.action.editNote" size="md" />
              </button>
              <button
                type="button"
                class="btn btn--ghost btn--compact target-min p-2 rounded-full text-ink-2 hover:text-accent-ink"
                title="Download Track"
                aria-label="Download Track"
                @click="downloadTrack(row.ownId, row.title)"
              >
                <AppIcon :name="ICONS.nav.downloads" size="md" />
              </button>
            </div>
            </template>
          </div>
        </section>
      </div>
    </main>
  </div>
</template>

<script setup lang="ts">
import { formatAlbumTrackCount } from '@/utils/albumTrackCount'
import { defaultDownloadQuality } from '@/api/settings'
import { ref, computed, onMounted, nextTick, watch } from 'vue'
import { landSharedElement, sharedCoverName } from '@/design/motion'
import { useRoute, useRouter } from 'vue-router'
import {
  getAlbum,
  getFullAlbumTracklist,
  getTrackMetadata,
  hydrateStubAlbum,
  pushFavoriteToService,
  setFavorite,
  syncFavorites,
  type FullAlbumTracklist,
} from '@/api/library'
import { formatServiceName } from '@/composables/useGlobalTasks'
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue'
import QualitySplitButton from '@/components/QualitySplitButton.vue'
import type { JobQuality } from '@/utils/downloadQuality'
import { useToast } from '@/composables/useToast'
import { usePlayer } from '@/composables/usePlayer'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { AppBadge, AppIcon, EmptyState, ErrorMessage } from '@/components/ui'
import { ICONS } from '@/design/icons'
import TrackCover from '@/components/TrackCover.vue'
import type { AlbumDetail } from '@/api/types'

const route = useRoute()
const router = useRouter()
const toast = useToast()
const player = usePlayer()

const album = ref<AlbumDetail | null>(null)
const isLoading = ref(true)
const error = ref<string | null>(null)
const isFavorite = ref(false)
/** L-65: el corazón no llegó a ningún servicio. */
const isLocalFavorite = ref(false)

// C-04: el id sigue a la ruta; ir de /album/1 a /album/2 reutiliza la vista.
const albumIdRef = computed(() => Number(route.params.id))

async function downloadAlbum(quality?: JobQuality) {
  if (!album.value?.tracks || album.value.tracks.length === 0) return
  const trackIds = album.value.tracks.map(t => t.id)
  try {
    const res = await enqueueDownloads({
      target: 'tracks',
      trackIds,
      allowFallback: true,
      jobKind: 'album',
      // C-47: el job lleva el nombre del álbum en Downloads.
      jobLabel: album.value.title,
      // P-09/D-30: «Default» pide tu límite de Settings.
      qualityPreference: quality ?? await defaultDownloadQuality(),
    })
    const refusal = enqueueRefusal(res)
    if (refusal) toast.warning('Nothing queued', refusal)
    else toast.success('Queued for download', `${res.enqueued} tracks from ${album.value.title}`)
  } catch (err: any) {
    const errStr = String(err?.message || err || '')
    if (errStr.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', 'One or more tracks have no available streaming provider source.')
    } else {
      toast.error('Failed to queue download', errStr)
    }
  }
}

/** L-46: la página del artista de una pista (el detalle no trae su id). */
async function goToArtistOf(trackId: number) {
  const meta = await getTrackMetadata(trackId).catch(() => null)
  if (!meta?.artist_id) {
    toast.warning('No artist for this track')
    return
  }
  void router.push({ name: 'ArtistDetail', params: { id: String(meta.artist_id) } })
}

/** L-43: disco de una pista (1 si no consta). */
function discOf(track: { disc_number?: number | null }): number {
  return track.disc_number && track.disc_number > 0 ? track.disc_number : 1
}

/**
 * Álbum completo bajo pedido (2026-12-25, track-browser.md): las pistas propias
 * se ven al instante y la lista del servicio llega después sin bloquear.
 */
interface AlbumRow {
  key: string
  ownId: number | null
  title: string
  artist_name: string | null
  duration_ms: number | null
  track_number: number | null
  disc_number: number | null
  /** Título de la otra edición donde vive la pista propia. */
  editionTitle: string | null
  service: string | null
  serviceTrackId: string | null
  adding: boolean
}

const fullList = ref<FullAlbumTracklist | null>(null)
const fullLoading = ref(false)
const fullError = ref<string | null>(null)
/** Pistas que el usuario acaba de agregar: se encienden sin esperar la sync. */
const adding = ref(new Set<string>())

const rows = computed<AlbumRow[]>(() => {
  const current = album.value
  if (!current) return []
  const list = fullList.value
  if (list && list.albumId === current.id && list.tracks.length > 0) {
    return list.tracks.map((t, i) => {
      const key = t.libraryTrackId !== null ? `own:${t.libraryTrackId}` : `svc:${t.service}:${t.serviceTrackId ?? i}`
      return {
        key,
        ownId: t.libraryTrackId,
        title: t.title,
        artist_name: t.artist,
        duration_ms: t.durationMs,
        track_number: t.trackNumber,
        disc_number: t.discNumber,
        editionTitle: t.libraryAlbumId !== null && t.libraryAlbumId !== current.id ? t.libraryAlbumTitle : null,
        service: t.service,
        serviceTrackId: t.serviceTrackId,
        adding: adding.value.has(key),
      }
    })
  }
  return (current.tracks ?? []).map((t) => ({
    key: `own:${t.id}`,
    ownId: t.id,
    title: t.title,
    artist_name: t.artist_name ?? null,
    duration_ms: t.duration_ms ?? null,
    track_number: t.track_number ?? null,
    disc_number: t.disc_number ?? null,
    editionTitle: null,
    service: null,
    serviceTrackId: null,
    adding: false,
  }))
})
const ownedRows = computed(() => rows.value.filter((r): r is AlbumRow & { ownId: number } => r.ownId !== null))
const fullTrackCount = computed(() =>
  fullList.value && fullList.value.albumId === album.value?.id && !fullList.value.error ? fullList.value.tracks.length : null,
)
const hasMultipleDiscs = computed(() => new Set(rows.value.map(discOf)).size > 1)

async function loadFullTracklist(refresh = false) {
  const albumId = albumIdRef.value
  if (isNaN(albumId) || albumId === 0) return
  fullLoading.value = true
  fullError.value = null
  try {
    const list = await getFullAlbumTracklist(albumId, refresh)
    if (albumId !== albumIdRef.value || !list) return
    fullList.value = list
    fullError.value = list.error
  } catch (e) {
    if (albumId !== albumIdRef.value) return
    fullError.value = e instanceof Error ? e.message : String(e)
  } finally {
    if (albumId === albumIdRef.value) fullLoading.value = false
  }
}

/**
 * El corazón en una pista atenuada la marca como favorita en su servicio y
 * la trae a la biblioteca; la fila se enciende al instante.
 */
async function addMissingTrack(row: AlbumRow) {
  if (!row.service || !row.serviceTrackId || row.adding) return
  const key = row.key
  adding.value = new Set([...adding.value, key])
  try {
    await pushFavoriteToService(row.service, 'track', row.serviceTrackId, true)
    toast.success('Added to your library', `${row.title} is a favorite on ${formatServiceName(row.service)}.`)
    await syncFavorites(row.service, 'tracks').catch(() => null)
    await Promise.all([loadAlbum(), loadFullTracklist(true)])
  } catch (e) {
    toast.error('Could not add the track', e instanceof Error ? e.message : String(e))
  } finally {
    const next = new Set(adding.value)
    next.delete(key)
    adding.value = next
  }
}

/** L-47: reproducir desde una fila, con el resto del álbum detrás. */
async function playFromRow(row: AlbumRow) {
  const index = ownedRows.value.findIndex((r) => r.key === row.key)
  await playAlbum(Math.max(0, index))
}

/** «Play all» reproduce solo las pistas propias, en el orden del álbum completo. */
async function playAlbum(startIndex = 0) {
  if (!album.value || ownedRows.value.length === 0) return
  const cover = album.value.cover_art_url || null
  // L-57: cada pista lleva su propio artista en la cola, no el del álbum.
  const toPlayerTrack = (t: { id: number; title: string; artist_name?: string | null }) => ({
    id: t.id,
    title: t.title,
    artist: t.artist_name || album.value?.artist_name || 'Unknown Artist',
    album: album.value?.title || null,
    coverUrl: cover,
  })

  try {
    // Phase 1: play the first track and queue the rest IN ORDER (playNext
    // inserts at the front; the previous chaining reversed the tracklist).
    // L-44: una pista sin fuente no corta el álbum; se salta, como en Library.
    const queue = ownedRows.value.slice(startIndex).map((r) => toPlayerTrack({ id: r.ownId, title: r.title, artist_name: r.artist_name }))
    await player.playFrom(queue)
    toast.success('Playing album', `${album.value.title} · ${ownedRows.value.length} tracks queued`)
  } catch (err: any) {
    const errStr = String(err?.message || err || '')
    if (errStr.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', 'One or more tracks have no available streaming provider source.')
    } else {
      toast.error('Failed to queue tracks', errStr)
    }
  }
}

function showMetadata(trackId: number) {
  router.push({ path: '/metadata', query: { trackId: String(trackId) } })
}

async function downloadTrack(trackId: number, title: string) {
  try {
    const res = await enqueueDownloads({ target: 'tracks', trackIds: [trackId], allowFallback: true })
    const refusal = enqueueRefusal(res)
    if (refusal) toast.warning('Not queued', `${title}: ${refusal}`)
    else toast.success('Queued for download', title)
  } catch (err: any) {
    const errStr = String(err?.message || err || '')
    if (errStr.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', `Track "${title}" has no available streaming provider source.`)
    } else {
      toast.error('Failed to queue download', errStr)
    }
  }
}

async function handleToggleFavorite() {
  const previousState = isFavorite.value
  isFavorite.value = !previousState
  try {
    // C-01 / L-65: se fija el estado pedido y se lleva a los servicios.
    const result = await setFavorite('album', albumIdRef.value, !previousState)
    isFavorite.value = result.isFavorite
    isLocalFavorite.value = result.isFavorite && result.localOnly
    if (result.failed.length > 0) {
      toast.warning(
        result.isFavorite ? 'Saved as a local favorite' : 'Removed here only',
        result.failed.map(f => `${f.service}: ${f.message}`).join('\n'),
      )
    }
  } catch (err) {
    isFavorite.value = previousState
    console.error('Failed to toggle album favorite:', err)
    toast.error('Could not update the favorite', err instanceof Error ? err.message : String(err))
  }
}

function goBack() {
  // X-38: tras un enlace directo o una recarga no hay página anterior en el
  // historial; entonces Back lleva a la lista correspondiente de Library.
  if (typeof window !== 'undefined' && window.history.state?.back) router.back()
  else router.push('/library/albums')
}

function formatDuration(ms: number | undefined): string {
  if (!ms) return '0 min'
  const totalSeconds = Math.floor(ms / 1000)
  const hours = Math.floor(totalSeconds / 3600)
  const minutes = Math.floor((totalSeconds % 3600) / 60)
  
  if (hours > 0) {
    return `${hours}h ${minutes}m`
  }
  return `${minutes} min`
}

function formatTrackDuration(ms: number | null): string {
  if (!ms) return '0:00'
  const totalSeconds = Math.floor(ms / 1000)
  const minutes = Math.floor(totalSeconds / 60)
  const seconds = totalSeconds % 60
  return `${minutes}:${seconds.toString().padStart(2, '0')}`
}

async function loadAlbum() {
  const albumId = albumIdRef.value
  isLoading.value = true
  error.value = null
  
  if (isNaN(albumId) || albumId === 0) {
    error.value = "Invalid album ID"
    isLoading.value = false
    return
  }

  try {
    const result = await getAlbum(albumId)
    // Respuesta de un álbum anterior: se descarta.
    if (albumId !== albumIdRef.value) return
    if (result) {
      const first = album.value?.id !== result.id
      album.value = result
      isFavorite.value = result.is_favorite === true
      isLocalFavorite.value = result.favorite_local_only === true
      if (first) void loadFullTracklist()
    } else {
      error.value = 'Failed to load album'
    }
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Failed to load album'
    console.error('Failed to load album:', e)
  } finally {
    isLoading.value = false
  }
}

/**
 * L-75: «Refresh Album» pide la lista de pistas (MusicBrainz o el álbum con el
 * mismo UPC) en vez de solo releer la base de datos.
 */
const isRefreshingTracklist = ref(false)
async function refreshTracklist() {
  const albumId = albumIdRef.value
  if (isRefreshingTracklist.value || isNaN(albumId) || albumId === 0) return
  isRefreshingTracklist.value = true
  try {
    const report = await hydrateStubAlbum(albumId)
    if (albumId !== albumIdRef.value) return
    if (report.same_album_id !== null && report.same_album_id !== albumId) {
      toast.success('Album found', 'The same album (same barcode) is already in your library with its tracks.')
      await router.replace({ name: 'AlbumDetail', params: { id: String(report.same_album_id) } })
      return
    }
    await loadAlbum()
    if (!album.value?.tracks?.length) {
      if (report.total_processed === 0) {
        toast.info('Nothing to refresh', 'This album already gets its tracks from another album in your library.')
      } else {
        toast.info('No tracklist found yet', 'MusicBrainz has no matching release for this album. Try again after the next favorites sync.')
      }
    }
  } catch (e) {
    toast.error('Could not refresh album', e instanceof Error ? e.message : String(e))
  } finally {
    isRefreshingTracklist.value = false
  }
}

// La portada de la tarjeta pulsada aterriza en la cabecera al cargar.
const headerEl = ref<HTMLElement | null>(null)
watch(album, async (value, previous) => {
  if (!value || previous?.id === value.id) return
  await nextTick()
  void landSharedElement(sharedCoverName.album(value.id), headerEl.value?.querySelector<HTMLElement>('.track-cover'))
})

const eventBus = useEventBus()

watch(albumIdRef, (next, prev) => {
  if (next === prev || (route.path && !route.path.startsWith('/album/'))) return
  album.value = null
  fullList.value = null
  fullError.value = null
  isFavorite.value = false
  void loadAlbum()
})

onMounted(() => {
  loadAlbum()
  
  // Auto-refresh album if sync/import completes
  eventBus.on(TauriEvents.SYNC_COMPLETE, () => {
    loadAlbum()
  })
  eventBus.on(TauriEvents.IMPORT_COMPLETE, () => {
    loadAlbum()
  })
  eventBus.on(TauriEvents.SYNC_PROGRESS, (e: any) => {
    if (e?.status === 'completed' || e?.status === 'complete') {
      loadAlbum()
    }
  })
})
</script>

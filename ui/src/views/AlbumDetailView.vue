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
    <div class="flex-1 overflow-y-auto">
      <!-- Loading state -->
      <div v-if="isLoading" class="page-body" data-testid="album-loading">
        <SkeletonRows :count="8" label="Loading album…" />
      </div>

      <!-- Error state -->
      <div v-else-if="error" class="page-body max-w-xl mx-auto">
        <ErrorMessage title="Failed to load album" :message="error" retry-label="Try Again" @retry="loadAlbum()" />
      </div>

      <!-- Album content -->
      <div v-else-if="album" class="page-body space-y-(--density-margin)">
        <!-- Album header -->
        <div ref="headerEl" class="album-hero flex gap-6">
          <TrackCover
            :src="album.cover_art_url"
            :item-id="album.id"
            :alt="album.title"
            class="album-hero__cover"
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
                :aria-pressed="isFavorite"
                :disabled="busy"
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
          <div class="flex flex-wrap items-center gap-3 mb-4">
            <h3 class="text-lg font-semibold text-ink">Tracks</h3>
            <span v-if="fullLoading" class="flex items-center gap-2 text-xs text-ink-2" data-testid="album-full-loading">
              <AppIcon :name="ICONS.status.loading" size="sm" class="animate-spin" />
              Loading the full album…
            </span>
            <div class="ml-auto flex flex-wrap gap-2">
              <button
                v-if="missingRows.length > 0"
                type="button"
                class="btn btn--secondary btn--compact target-min flex items-center gap-2"
                data-testid="album-add-all-missing"
                :disabled="addingAll"
                @click="addAllMissing"
              >
                <AppIcon :name="addingAll ? ICONS.status.loading : ICONS.action.add" size="sm" :class="{ 'animate-spin': addingAll }" />
                <span data-testid="album-add-all-label">Add all missing ({{ missingRows.length }})</span>
              </button>
              <button
                v-if="rows.length > 0"
                type="button"
                class="btn btn--ghost btn--compact target-min flex items-center gap-2"
                data-testid="album-refresh-full"
                :disabled="isRefreshingTracklist"
                @click="refreshTracklist"
              >
                <AppIcon :name="ICONS.sync.retry" size="sm" :class="{ 'animate-spin': isRefreshingTracklist }" />
                {{ isRefreshingTracklist ? 'Refreshing…' : 'Refresh Album' }}
              </button>
            </div>
          </div>
          <div class="flex flex-wrap items-center gap-3 mb-3">
            <template v-if="editions && editions.editions.length > 1">
              <label class="flex items-center gap-2 text-sm text-ink-2">
                Editions
                <select class="filter-field target-min text-sm" data-testid="album-edition-mode" :value="editions.mode" :disabled="savingEditions" @change="chooseMode">
                  <option value="unified_auto">Combined (automatic)</option>
                  <option value="single_edition">Single edition</option>
                  <option value="mixed">Mixed editions</option>
                  <option value="separate">Separate albums</option>
                </select>
              </label>
              <label v-if="editions.mode !== 'separate'" class="flex items-center gap-2 text-sm text-ink-2">
                Base edition
                <select
                  class="filter-field target-min text-sm max-w-64"
                  data-testid="album-base-edition"
                  :value="editions.baseAlbumId === null ? '' : String(editions.baseAlbumId)"
                  :disabled="savingEditions"
                  @change="chooseBase"
                >
                  <option v-if="editions.mode !== 'single_edition'" value="">Most complete</option>
                  <option v-for="edition in editions.editions" :key="edition.albumId" :value="String(edition.albumId)">
                    {{ edition.title }}{{ edition.explicit ? ' · Explicit' : '' }} ({{ edition.trackCount }})
                  </option>
                </select>
              </label>
            </template>
            <button
              v-if="editions"
              type="button"
              class="btn btn--secondary btn--compact target-min ml-auto"
              data-testid="album-export-open"
              @click="exportOpen = true"
            >Export / organize…</button>
          </div>
          <AlbumExportModal
            v-if="editions"
            v-model:open="exportOpen"
            :album-id="album.id"
            :initial-layout="editions.mode === 'separate' ? 'by_edition' : editions.exportLayout"
            :last-export="editions.lastExport"
            @changed="loadAlbum({ silent: true })"
            @layout="saveEditions({ exportLayout: $event })"
          />
          <div
            v-if="fullError && !fullLoading"
            class="notice-banner mb-3"
            role="status"
            data-testid="album-full-notice"
          >
            <AppIcon :name="ICONS.status.info" size="md" />
            <p class="flex-1">{{ fullList?.cleanOnly ? 'Showing only your tracks. Only a clean edition of this explicit album is available, so nothing from it is shown or added.' : 'Showing only your tracks. The rest of the album could not be loaded from Qobuz or Tidal right now.' }}</p>
            <button type="button" class="btn btn--ghost btn--compact target-min" data-testid="album-full-retry" @click="loadFullTracklist(true)">Retry</button>
          </div>

          <div v-if="rows.length === 0 && !fullLoading" class="rounded-xl border border-line bg-surface px-6 py-8">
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

          <div v-else-if="rows.length > 0" class="bg-surface rounded-xl border border-line overflow-hidden">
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
              class="album-row select-text flex items-center gap-4 px-4 py-3 border-b border-line last:border-0 opacity-55 hover:opacity-80 transition-opacity"
              :aria-label="`${row.title}, not in your library`"
            >
              <span class="w-8 text-center text-sm text-ink-2 tabular-nums" data-testid="album-track-number">{{ row.track_number ?? index + 1 }}</span>
              <div class="album-row__cover w-9 h-9 rounded-md bg-elevated shrink-0" aria-hidden="true" />
              <div class="flex-1 min-w-0">
                <div class="flex items-center gap-1 min-w-0">
                  <p class="font-medium text-ink truncate">{{ row.title }}</p>
                  <ExplicitBadge :explicit="row.explicit" />
                </div>
                <p v-if="row.artist_name" class="text-sm text-ink-2 truncate">{{ row.artist_name }}</p>
              </div>
              <select
                v-if="row.versions.length > 0"
                class="filter-field target-min max-w-44 text-sm"
                data-testid="album-track-version"
                :aria-label="`Version of ${row.title}`"
                :value="row.chosen ? String(row.ownId) : ''"
                :disabled="savingEditions"
                @change="chooseVersion(row, $event)"
              >
                <option value="">Automatic</option>
                <option v-for="version in row.versions" :key="version.trackId" :value="String(version.trackId)">{{ versionLabel(version) }}</option>
              </select>
              <div v-if="row.service" class="album-row__badge-wrap">
                <AppBadge class="album-row__badge" tone="neutral" data-testid="album-missing-service">{{ formatServiceName(row.service) }}</AppBadge>
              </div>
              <span class="text-sm text-ink-2 tabular-nums">{{ formatTrackDuration(row.duration_ms, { empty: '0:00', showHours: false }) }}</span>
              <button
                type="button"
                class="btn btn--ghost btn--compact target-min p-2 rounded-full text-ink-2 hover:text-accent-ink"
                :title="`Play from ${formatServiceName(row.service ?? '')}`"
                :aria-label="`Play ${row.title}`"
                :disabled="row.serviceId === null || !row.serviceTrackId"
                data-testid="album-missing-play"
                @click="playMissingTrack(row)"
              >
                <AppIcon :name="ICONS.media.play" size="md" />
              </button>
              <button
                type="button"
                class="btn btn--ghost btn--compact target-min p-2 rounded-full text-ink-2 hover:text-accent-ink"
                title="Add to library"
                :aria-label="`Add ${row.title} to library`"
                :disabled="row.adding || addingAll || !row.service || !row.serviceTrackId"
                data-testid="album-missing-add"
                @click="addTracks([row])"
              >
                <AppIcon :name="row.adding ? ICONS.status.loading : ICONS.action.add" size="md" :class="{ 'animate-spin': row.adding }" />
              </button>
              <button
                type="button"
                class="btn btn--ghost btn--compact target-min p-2 rounded-full text-ink-2 hover:text-heart"
                :title="`Favorite on ${formatServiceName(row.service ?? '')} and add to your library`"
                :aria-label="`Favorite ${row.title}`"
                :disabled="row.adding || addingAll || !row.service || !row.serviceTrackId"
                data-testid="album-missing-favorite"
                @click="favoriteMissingTrack(row)"
              >
                <AppIcon :name="ICONS.nav.favorites" size="md" />
              </button>
            </div>
            <div
              v-else
              :class="[
                'album-row row-height flex items-center gap-4 px-4 hover:bg-elevated transition-colors border-b border-line last:border-0 group',
                density === 'compact' ? 'py-0.5' : 'py-2',
                { 'is-now-playing': player.current?.value?.id === row.ownId },
              ]"
              :aria-current="player.current?.value?.id === row.ownId ? 'true' : undefined"
              data-testid="album-track-row"
              @dblclick="playFromRow(row)"
              @contextmenu.prevent="openTrackMenu($event, row)" 
            >
              <!-- L-43/L-47: número de pista real; al pasar por la fila o enfocar, reproducir desde aquí. -->
              <div class="index-play-slot w-8">
                <span class="index-play-slot__num album-row__num w-8 text-center text-sm text-ink-2 tabular-nums" data-testid="album-track-number">{{ row.track_number ?? index + 1 }}</span>
                <button
                  type="button"
                  class="index-play-slot__play album-row__play w-8 flex items-center justify-center text-ink hover:text-accent-ink target-min"
                  :aria-label="`Play ${row.title}`"
                  data-testid="album-track-play"
                  @click="playFromRow(row)"
                >
                  <AppIcon :name="ICONS.media.play" size="md" />
                </button>
              </div>
              <!-- All tracks share the album cover. -->
              <TrackCover
                class="album-row__cover"
                :src="album.cover_art_url"
                :item-id="row.ownId"
                :alt="album.title"
                :size-class="density === 'compact' ? 'w-7 h-7' : 'w-9 h-9'"
              />
              <div class="flex-1 min-w-0">
                <div class="flex items-center gap-1 min-w-0">
                  <p class="font-medium text-ink truncate">{{ row.title }}</p>
                  <ExplicitBadge :explicit="row.explicit" />
                </div>
                <button
                  v-if="row.artist_name"
                  type="button"
                  class="block max-w-full text-sm text-ink-2 truncate hover:text-ink hover:underline cursor-pointer text-left"
                  @click="goToArtistOf(row.ownId)"
                >{{ row.artist_name }}</button>
              </div>
              <!-- La pista propia vive en otra edición del álbum. -->
              <div v-if="row.editionTitle" class="album-row__badge-wrap">
                <AppBadge
                  class="album-row__badge"
                  tone="neutral"
                  data-testid="album-track-edition"
                  :title="`This track is in your library from ${row.editionTitle}`"
                >{{ row.editionTitle }}</AppBadge>
              </div>
              <select
                v-if="row.versions.length > 0"
                class="filter-field target-min max-w-44 text-sm"
                data-testid="album-track-version"
                :aria-label="`Version of ${row.title}`"
                :value="row.chosen ? String(row.ownId) : ''"
                :disabled="savingEditions"
                @change="chooseVersion(row, $event)"
              >
                <option value="">Automatic</option>
                <option v-for="version in row.versions" :key="version.trackId" :value="String(version.trackId)">{{ versionLabel(version) }}</option>
              </select>
              <FavoriteButton v-if="row.ownId" :id="row.ownId" :name="row.title" />
              <span class="text-sm text-ink-2 tabular-nums">{{ formatTrackDuration(row.duration_ms, { empty: '0:00', showHours: false }) }}</span>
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
    </div>
    <ContextMenu
      :open="!!trackMenuAt"
      :x="trackMenuAt?.x ?? 0"
      :y="trackMenuAt?.y ?? 0"
      :items="albumTrackMenuItems"
      testid-prefix="album-track-context"
      @close="trackMenuAt = null"
    />
  </div>
</template>

<script setup lang="ts">
import { formatActionError } from '@/composables/useActionError'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import { formatAlbumTrackCount } from '@/utils/albumTrackCount'
import { defaultDownloadQuality } from '@/api/settings'
import { ref, computed, onMounted, nextTick, watch } from 'vue'
import { landSharedElement, sharedCoverName } from '@/design/motion'
import { useRoute, useRouter } from 'vue-router'
import {
  addMissingAlbumTracks,
  getAlbum,
  getFullAlbumTracklist,
  getTrackMetadata,
  hydrateStubAlbum,
  setFavorite,
  type FullAlbumTracklist,
  type TrackVersion,
} from '@/api/library'
import {
  getAlbumEditionSettings,
  setAlbumEditionSettings,
  setAlbumTrackVersion,
  type AlbumEditionSettings,
  type EditionMode,
  type ExportLayout,
} from '@/api/albumEditions'
import AlbumExportModal from '@/components/AlbumExportModal.vue'
import { formatServiceName } from '@/utils/serviceMetadata'
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue'
import QualitySplitButton from '@/components/QualitySplitButton.vue'
import type { JobQuality } from '@/utils/downloadQuality'
import { useToast } from '@/composables/useToast'
import { usePlayer } from '@/composables/usePlayer'
import { useEventBus, TauriEvents } from '@/composables/useEventBus'
import { AppBadge, AppIcon, EmptyState, ErrorMessage, ExplicitBadge } from '@/components/ui'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { trackMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import { useDensity } from '@/composables/useDensity'
import { usePageTitle } from '@/composables/usePageTitle'
import { formatTrackDuration, toPlayerTrack as buildPlayerTrack } from '@/utils/playerTrack'
import { ICONS } from '@/design/icons'
import TrackCover from '@/components/TrackCover.vue'
import { favoriteState, recordFavorite } from '@/composables/favoriteState'
import { useFavoriteToggle } from '@/composables/useFavoriteToggle'
import FavoriteButton from '@/components/FavoriteButton.vue'
import type { AlbumDetail } from '@/api/types'

const route = useRoute()
const router = useRouter()
const toast = useToast()
const player = usePlayer()
const entityActions = useEntityActions()
const { density } = useDensity()

const album = ref<AlbumDetail | null>(null)
const isLoading = ref(true)
const error = ref<string | null>(null)
const favorites = useFavoriteToggle()
const isFavorite = ref(false)
/** L-65: el corazón no llegó a ningún servicio. */
const isLocalFavorite = ref(false)
const busy = ref(false)

// C-04: el id sigue a la ruta; ir de /album/1 a /album/2 reutiliza la vista.
const albumIdRef = computed(() => Number(route.params.id))

usePageTitle(() => {
  const current = album.value
  if (!current || current.id !== albumIdRef.value) return null
  const title = current.title?.trim()
  return title ? `${title} - Album` : null
})

async function downloadAlbum(quality?: JobQuality) {
  if (!album.value) return
  const trackIds = ownedRows.value.map(r => r.ownId)
  if (trackIds.length === 0) {
    toast.warning('No tracks to download', 'This album has no owned tracks in your library to download.')
    return
  }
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
  serviceId: number | null
  serviceTrackId: string | null
  explicit: boolean
  adding: boolean
  slotKey: string
  versions: TrackVersion[]
  /** El usuario fijó la versión de este hueco. */
  chosen: boolean
}

const fullList = ref<FullAlbumTracklist | null>(null)
const fullLoading = ref(false)
const fullError = ref<string | null>(null)
/** Filas con un alta en curso. */
const adding = ref(new Set<string>())
const addingAll = ref(false)
/** Solo la última petición de la lista pinta: A → B → A no deja respuestas viejas. */
let fullRequest = 0

const rows = computed<AlbumRow[]>(() => {
  const current = album.value
  if (!current) return []
  const list = fullList.value
  // Sin lista del servicio mandan las pistas de la ficha, salvo que haya una
  // elección de edición que aplicar.
  const usesEditions = (l: FullAlbumTracklist) =>
    (editions.value !== null && editions.value.mode !== 'unified_auto') || l.tracks.some((t) => t.versions?.length)
  if (list && list.albumId === current.id && list.tracks.length > 0 && (list.service || usesEditions(list))) {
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
        serviceId: t.serviceId,
        serviceTrackId: t.serviceTrackId,
        explicit: t.explicit === true,
        adding: adding.value.has(key),
        slotKey: t.slotKey ?? '',
        versions: t.versions ?? [],
        chosen: t.matchedBy === 'choice',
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
    serviceId: null,
    serviceTrackId: null,
    explicit: t.explicit === true,
    adding: false,
    slotKey: '',
    versions: [],
    chosen: false,
  }))
})
const ownedRows = computed(() => rows.value.filter((r): r is AlbumRow & { ownId: number } => r.ownId !== null))
const missingRows = computed(() => rows.value.filter((r) => r.ownId === null && r.service && r.serviceTrackId))
const fullTrackCount = computed(() =>
  fullList.value && fullList.value.albumId === album.value?.id && !fullList.value.error ? fullList.value.tracks.length : null,
)
const hasMultipleDiscs = computed(() => new Set(rows.value.map(discOf)).size > 1)

async function loadFullTracklist(forceRefresh = false) {
  const albumId = albumIdRef.value
  if (isNaN(albumId) || albumId === 0) return
  const request = ++fullRequest
  fullLoading.value = true
  fullError.value = null
  try {
    const list = await getFullAlbumTracklist(albumId, forceRefresh)
    if (request !== fullRequest || albumId !== albumIdRef.value || !Array.isArray(list?.tracks)) return
    fullList.value = list
    fullError.value = list.error
  } catch (e) {
    if (request !== fullRequest || albumId !== albumIdRef.value) return
    fullError.value = formatActionError(e)
  } finally {
    if (request === fullRequest) fullLoading.value = false
  }
}

/** Elección de edición del álbum (0167); `null` mientras no llega. */
const editions = ref<AlbumEditionSettings | null>(null)
const exportOpen = ref(false)
const savingEditionsCount = ref(0)
const savingEditions = computed(() => savingEditionsCount.value > 0)

async function loadEditions() {
  const albumId = albumIdRef.value
  const settings = await getAlbumEditionSettings(albumId).catch(() => null)
  if (albumId === albumIdRef.value) editions.value = settings?.editions ? settings : null
}

async function saveEditions(change: { mode?: EditionMode; baseAlbumId?: number | null; exportLayout?: ExportLayout }) {
  const current = editions.value
  if (!current) return
  const next = { ...current, ...change }
  savingEditionsCount.value += 1
  try {
    try {
      await setAlbumEditionSettings(current.albumId, next.mode, next.baseAlbumId, next.exportLayout)
    } catch (e) {
      toast.error('Could not save the edition choice', formatActionError(e))
    }
    await loadEditions()
    if (change.exportLayout === undefined) await loadFullTracklist()
  } finally {
    savingEditionsCount.value = Math.max(0, savingEditionsCount.value - 1)
  }
}

function chooseMode(event: Event) {
  if (savingEditions.value) return
  const mode = (event.target as HTMLSelectElement).value as EditionMode
  void saveEditions({ mode })
}

function chooseBase(event: Event) {
  if (savingEditions.value) return
  const value = (event.target as HTMLSelectElement).value
  void saveEditions({ baseAlbumId: value ? Number(value) : null })
}

async function chooseVersion(row: AlbumRow, event: Event) {
  if (savingEditions.value) return
  const value = (event.target as HTMLSelectElement).value
  savingEditionsCount.value += 1
  try {
    try {
      await setAlbumTrackVersion(albumIdRef.value, row.slotKey, value ? Number(value) : null)
    } catch (e) {
      toast.error('Could not switch the version', formatActionError(e))
    }
    await loadEditions()
    await loadFullTracklist()
  } finally {
    savingEditionsCount.value = Math.max(0, savingEditionsCount.value - 1)
  }
}

function versionLabel(version: TrackVersion): string {
  const parts = [version.albumTitle, version.explicit ? 'Explicit' : 'Not explicit', formatTrackDuration(version.durationMs, { empty: '0:00', showHours: false })]
  if (!version.downloaded) parts.push('not downloaded')
  return parts.join(' · ')
}

/** Escucha una pista que falta desde el servicio, sin importarla. */
async function playMissingTrack(row: AlbumRow) {
  if (row.serviceId === null || !row.serviceTrackId) return
  try {
    await player.playProviderItem({
      serviceId: row.serviceId,
      serviceTrackId: row.serviceTrackId,
      title: row.title,
      artist: row.artist_name ?? album.value?.artist_name ?? null,
      album: album.value?.title ?? null,
      coverUrl: album.value?.cover_art_url ?? null,
    })
  } catch (e) {
    toast.error('Could not play the track', formatActionError(e))
  }
}

function markAdding(keys: string[], on: boolean) {
  const next = new Set(adding.value)
  for (const key of keys) {
    if (on) next.add(key)
    else next.delete(key)
  }
  adding.value = next
}

/** Trae pistas que faltan; el resultado se cuenta tal como fue. */
async function addTracks(targets: AlbumRow[]) {
  const albumId = albumIdRef.value
  const wanted = targets.filter((r) => r.service && r.serviceTrackId && !r.adding)
  if (wanted.length === 0) return
  const keys = wanted.map((r) => r.key)
  markAdding(keys, true)
  try {
    const report = await addMissingAlbumTracks(
      albumId,
      wanted.map((r) => ({ service: r.service as string, serviceTrackId: r.serviceTrackId as string })),
    )
    const parts = [`${report.added} added`]
    if (report.skipped > 0) parts.push(`${report.skipped} already in your library`)
    if (report.failed.length > 0) {
      parts.push(`${report.failed.length} failed`)
      toast.warning(
        parts.join(', '),
        report.failed.map((f) => `${titleOf(wanted, f.title)}: ${f.reason}`).join('\n'),
      )
    } else {
      toast.success(report.added > 0 ? 'Added to your library' : 'Already in your library', parts.join(', '))
    }
  } catch (e) {
    toast.error('Could not add to your library', formatActionError(e))
  } finally {
    markAdding(keys, false)
    if (albumId === albumIdRef.value) await loadAlbum({ silent: true })
  }
}

/** Un fallo sin título llega con el id del proveedor. */
function titleOf(targets: AlbumRow[], value: string): string {
  return targets.find((r) => r.serviceTrackId === value)?.title ?? value
}

async function addAllMissing() {
  addingAll.value = true
  try {
    await addTracks(missingRows.value)
  } finally {
    addingAll.value = false
  }
}

/**
 * El corazón en una pista atenuada la trae a la biblioteca y la marca como
 * favorita; el aviso dice lo que de verdad pasó con el servicio.
 */
async function favoriteMissingTrack(row: AlbumRow) {
  if (!row.service || !row.serviceTrackId || row.adding) return
  const albumId = albumIdRef.value
  markAdding([row.key], true)
  try {
    const report = await addMissingAlbumTracks(albumId, [{ service: row.service, serviceTrackId: row.serviceTrackId }])
    const trackId = report.tracks?.find((t) => t.serviceTrackId === row.serviceTrackId)?.trackId
    if (!trackId) {
      toast.error('Could not add the track', report.failed[0]?.reason ?? row.title)
      return
    }
    try {
      const favorite = await setFavorite('track', trackId, true)
      if (favorite.failed.length > 0) {
        toast.warning(
          'Added, but not favorited on every service',
          favorite.failed.map((f) => `${formatServiceName(f.service)}: ${f.message}`).join('\n'),
        )
      } else if (favorite.localOnly) {
        toast.warning('Added as Local favorite', `No service accepted ${row.title}.`)
      } else {
        toast.success('Added to your library', `${row.title} is a favorite on ${formatServiceName(row.service)}.`)
      }
    } catch (e) {
      toast.warning('Added, but not marked as favorite', formatActionError(e))
    }
  } catch (e) {
    toast.error('Could not add the track', formatActionError(e))
  } finally {
    markAdding([row.key], false)
    if (albumId === albumIdRef.value) await loadAlbum({ silent: true })
  }
}

const trackMenuAt = ref<{ x: number; y: number; row: AlbumRow & { ownId: number } } | null>(null)
function openTrackMenu(event: MouseEvent, row: AlbumRow) {
  if (row.ownId === null) return
  trackMenuAt.value = { x: event.clientX, y: event.clientY, row: row as AlbumRow & { ownId: number } }
}
const albumTrackMenuItems = computed<MenuItem[]>(() => {
  const row = trackMenuAt.value?.row
  if (!row) return []
  const subject = {
    id: row.ownId,
    title: row.title,
    artist: row.artist_name || album.value?.artist_name || 'Unknown Artist',
    album: album.value?.title || null,
    albumId: album.value?.id ?? null,
    coverUrl: album.value?.cover_art_url || null,
    durationMs: row.duration_ms ?? null,
    explicit: row.explicit,
  }
  return trackMenu(subject, {
    ...entityActions.trackHandlers(subject),
    playFromHere: () => playFromRow(row),
    download: () => downloadTrack(row.ownId, row.title),
    showMetadata: () => showMetadata(row.ownId),
  })
})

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
  const toPlayerTrack = (t: AlbumRow & { ownId: number }) => buildPlayerTrack({
    id: t.ownId,
    title: t.title,
    artist: t.artist_name || album.value?.artist_name || 'Unknown Artist',
    album: album.value?.title || null,
    albumId: album.value?.id ?? null,
    durationMs: t.duration_ms ?? null,
    explicit: t.explicit,
    coverUrl: cover,
  })

  try {
    // Phase 1: play the first track and queue the rest IN ORDER (playNext
    // inserts at the front; the previous chaining reversed the tracklist).
    // L-44: una pista sin fuente no corta el álbum; se salta, como en Library.
    const queue = ownedRows.value.slice(startIndex).map(toPlayerTrack)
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

// El corazón de la cabecera sigue los cambios hechos en otro sitio.
watch(() => favoriteState('album', albumIdRef.value), (value) => {
  if (value === undefined || value === isFavorite.value) return
  isFavorite.value = value
  if (!value) isLocalFavorite.value = false
})

async function handleToggleFavorite() {
  if (busy.value) return
  const albumId = albumIdRef.value
  const previousState = isFavorite.value
  const nextState = !previousState
  const name = album.value?.title || 'this album'
  busy.value = true
  isFavorite.value = nextState
  try {
    // C-01 / L-65: se fija el estado pedido y se lleva a los servicios.
    const result = await favorites.apply('album', albumId, nextState, name)
    if (albumId !== albumIdRef.value) return
    if (result) {
      isFavorite.value = result.isFavorite
      isLocalFavorite.value = result.isFavorite && result.localOnly
      if (result.isFavorite !== nextState) {
        recordFavorite('album', albumId, result.isFavorite)
      }
    } else {
      isFavorite.value = previousState
    }
  } finally {
    busy.value = false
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

/** Solo la última carga del álbum pinta. */
let albumRequest = 0

/** `silent`: relee sin tapar la vista con el indicador de carga. */
async function loadAlbum({ silent = false }: { silent?: boolean } = {}) {
  const albumId = albumIdRef.value
  const request = ++albumRequest
  if (!silent || !album.value) isLoading.value = true
  error.value = null
  
  if (isNaN(albumId) || albumId === 0) {
    error.value = "Invalid album ID"
    isLoading.value = false
    return
  }

  try {
    const result = await getAlbum(albumId)
    // Respuesta de un álbum anterior: se descarta.
    if (request !== albumRequest || albumId !== albumIdRef.value) return
    if (result) {
      album.value = result
      isFavorite.value = result.is_favorite === true
      isLocalFavorite.value = result.favorite_local_only === true
      // Lo propio ya está en pantalla; lo que falta llega sin bloquear.
      void loadEditions()
      void loadFullTracklist()
    } else {
      error.value = 'Failed to load album'
    }
  } catch (e) {
    if (request !== albumRequest || albumId !== albumIdRef.value) return
    error.value = formatActionError(e, 'Failed to load album')
    console.error('Failed to load album:', e)
  } finally {
    if (request === albumRequest) isLoading.value = false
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
    if (albumId !== albumIdRef.value) return
    if (!album.value?.tracks?.length) {
      if (report.total_processed === 0) {
        toast.info('Nothing to refresh', 'This album already gets its tracks from another album in your library.')
      } else {
        toast.info('No tracklist found yet', 'MusicBrainz has no matching release for this album. Try again after the next favorites sync.')
      }
    }
  } catch (e) {
    toast.error('Could not refresh album', formatActionError(e))
  } finally {
    if (albumId === albumIdRef.value) await loadFullTracklist(true)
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
  editions.value = null
  exportOpen.value = false
  fullList.value = null
  fullError.value = null
  fullRequest++
  fullLoading.value = false
  adding.value = new Set()
  addingAll.value = false
  isFavorite.value = false
  void loadAlbum()
})

onMounted(() => {
  loadAlbum()
  
  // Auto-refresh album if sync/import completes
  eventBus.on(TauriEvents.SYNC_COMPLETE, () => {
    loadAlbum({ silent: true })
  })
  eventBus.on(TauriEvents.IMPORT_COMPLETE, () => {
    loadAlbum({ silent: true })
  })
  eventBus.on(TauriEvents.SYNC_PROGRESS, (e: any) => {
    if (e?.status === 'completed' || e?.status === 'complete') {
      loadAlbum({ silent: true })
    }
  })
})
</script>

<style scoped>
/* X-48: stack album hero and tighten track rows on narrow panes. */
.album-row__badge-wrap {
  display: inline-flex;
  flex-shrink: 0;
}

@container page-content (max-width: 640px) {
  .album-hero {
    flex-direction: column;
    align-items: flex-start;
    gap: var(--space-4);
  }

  .album-hero__cover {
    width: 8rem;
    height: 8rem;
  }

  .album-hero h2 {
    font-size: var(--type-headline);
  }
}

@container page-content (max-width: 560px) {
  .album-row {
    flex-wrap: wrap;
    gap: var(--space-1) var(--space-2);
    padding-inline: var(--space-3);
  }

  .album-row__cover,
  .album-row__num {
    display: none;
  }

  .album-row__badge-wrap {
    order: 10;
    flex: 1 0 100%;
    padding-left: 2.5rem;
    min-width: 0;
  }

  .album-row__badge {
    max-width: 100%;
  }

  .album-row__play {
    display: inline-flex;
    opacity: 1;
  }
}

@media (hover: none) {
  .album-row__num {
    display: none;
  }

  .album-row__play {
    display: inline-flex;
    opacity: 1;
  }
}
</style>

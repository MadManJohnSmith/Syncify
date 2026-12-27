<template>
  <div class="h-full flex flex-col bg-base overflow-hidden">
    <!-- Header with back navigation -->
    <div class="page-top">
      <header class="flex flex-wrap items-center gap-4 rounded-lg border border-line bg-surface fluid-card-pad">
        <button
          type="button"
          class="btn btn--ghost btn--compact target-min p-2"
          aria-label="Go back"
          @click="goBack"
        >
          <AppIcon :name="ICONS.nav.wizardBack" size="md" class="text-ink-2" />
        </button>
        <div class="min-w-0">
          <h1 class="select-text text-xl font-semibold text-ink truncate">{{ artist?.name || 'Artist' }}</h1>
          <p class="text-sm text-ink-2">Artist</p>
        </div>
        <!-- Pestañas dentro de la tarjeta de título (regla del usuario, 22 dic: en
             toda vista con pestañas van dentro de la tarjeta de título). -->
        <div v-if="artist" role="tablist" aria-label="Artist sections" class="view-tabs ml-auto shrink-0" @keydown="onArtistTabKeydown">
          <button
            type="button"
            role="tab"
            data-tab="albums"
            :aria-selected="activeTab === 'albums'"
            :tabindex="activeTab === 'albums' ? 0 : -1"
            class="view-tab target-min"
            @click="activeTab = 'albums'"
          >
            Albums ({{ artist.album_count }})
          </button>
          <button
            type="button"
            role="tab"
            data-tab="tracks"
            :aria-selected="activeTab === 'tracks'"
            :tabindex="activeTab === 'tracks' ? 0 : -1"
            class="view-tab target-min"
            @click="activeTab = 'tracks'"
          >
            All Tracks ({{ tracksTotal }})
          </button>
          <button
            v-if="appearances.length > 0"
            type="button"
            role="tab"
            data-tab="appears"
            :aria-selected="activeTab === 'appears'"
            :tabindex="activeTab === 'appears' ? 0 : -1"
            class="view-tab target-min"
            data-testid="artist-tab-appears"
            @click="activeTab = 'appears'"
          >
            Appears on ({{ appearances.length }})
          </button>
        </div>
      </header>
    </div>

    <!-- Main content -->
    <main class="flex-1 min-h-0 flex flex-col">
      <!-- Loading state -->
      <div v-if="isLoading" class="page-body" data-testid="artist-loading">
        <SkeletonRows :count="8" label="Loading artist…" />
      </div>

      <!-- Error state -->
      <div v-else-if="error" class="page-body max-w-xl mx-auto">
        <ErrorMessage title="Failed to load artist" :message="error" retry-label="Try Again" @retry="loadArtist" />
      </div>

      <!-- Artist content -->
      <div v-else-if="artist" class="artist-detail-body flex-1 min-h-0 flex flex-col">
        <div class="artist-hero-wrap page-gutter pt-(--density-gutter) space-y-(--density-gutter) shrink-0">
          <!-- Artist header -->
          <div ref="headerEl" class="artist-hero flex gap-6">
            <TrackCover
              :src="artist.image_url"
              :item-id="artist.id"
              :alt="artist.name"
              class="artist-hero__cover"
              size-class="w-48 h-48"
              rounded="rounded-full shadow-lg"
              icon="person"
            />

            <!-- Artist info -->
            <div class="select-text flex-1 flex flex-col justify-center min-w-0">
              <span class="text-xs font-semibold text-accent-ink uppercase tracking-wide mb-1">Artist</span>
              <h2 class="text-3xl font-bold text-ink mb-4">{{ artist.name }}</h2>

              <div class="flex flex-wrap items-center gap-6 text-sm text-ink-2">
                <span class="flex items-center gap-1">
                  <AppIcon :name="ICONS.media.album" size="sm" />
                  {{ artist.album_count }} albums
                </span>
                <span class="flex items-center gap-1">
                  <AppIcon :name="ICONS.media.track" size="sm" />
                  {{ tracksTotal }} tracks
                </span>
              </div>

              <!-- Actions -->
              <div class="flex flex-wrap gap-3 mt-4 items-center">
                <!-- #53: reproducir todas las pistas del artista, en orden -->
                <button
                  type="button"
                  :disabled="collectionLoading"
                  data-testid="artist-play-all"
                  class="btn btn--primary target-min flex items-center gap-2 disabled:cursor-progress"
                  @click="playArtist(false)"
                >
                  <AppIcon :name="ICONS.media.play" size="md" />
                  Play All
                </button>
                <button
                  type="button"
                  :disabled="collectionLoading"
                  data-testid="artist-shuffle-play"
                  class="btn btn--secondary target-min flex items-center gap-2 disabled:cursor-progress"
                  @click="shufflePlay"
                >
                  <AppIcon :name="ICONS.media.shuffle" size="md" />
                  Shuffle Play
                </button>
                <!-- #54: el botón usa tu límite de calidad; la flecha deja elegir otra -->
                <QualitySplitButton
                  testid="artist-download-all"
                  title="Download every track by this artist"
                  :disabled="collectionLoading"
                  button-class="btn btn--secondary target-min"
                  @choose="downloadArtistTracks($event)"
                >
                  <AppIcon :name="ICONS.nav.downloads" size="md" /> Download All
                </QualitySplitButton>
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

        </div>

        <!-- Albums tab -->
        <section v-if="activeTab === 'albums'" class="page-body flex-1 min-h-0 overflow-y-auto" data-testid="artist-albums">
          <div v-if="(!artist.albums || artist.albums.length === 0) && missingReleases.length === 0 && !discographyLoading" class="py-8">
            <EmptyState :icon="ICONS.media.album" title="No albums found for this artist" />
          </div>

          <div v-else-if="artist.albums?.length" class="artist-albums-grid fluid-gap">
            <button
              v-for="album in artist.albums"
              :key="album.id"
              type="button"
              class="group cursor-pointer text-left appearance-none bg-transparent border-0 p-0 w-full rounded-lg focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
              @click="navigateToAlbum(album.id, $event)"
              @contextmenu.prevent="openAlbumCardMenu($event, album)"
            >
              <TrackCover
                :src="album.cover_url"
                :item-id="album.id"
                :alt="album.title"
                size-class="aspect-square w-full"
                rounded="rounded-lg mb-2"
                icon="album"
              />
              <h4 class="font-medium text-ink text-sm truncate group-hover:text-accent-ink transition-colors">{{ album.title }}</h4>
              <p class="text-xs text-ink-2">
                {{ album.release_year || 'Year unknown' }} • {{ formatAlbumTrackCount(album.track_count, album.declared_tracks, album.is_stub) }}
              </p>
            </button>
          </div>

          <!-- Discografía completa bajo pedido (2026-12-25): lo que falta, atenuado. -->
          <p v-if="discographyLoading" class="flex items-center gap-2 mt-4 text-xs text-ink-2" data-testid="artist-discography-loading">
            <AppIcon :name="ICONS.status.loading" size="sm" class="animate-spin" />
            Loading the full discography…
          </p>
          <div v-if="discographyError && !discographyLoading" class="notice-banner mt-4" role="status" data-testid="artist-discography-notice">
            <AppIcon :name="ICONS.status.info" size="md" />
            <p class="flex-1">Showing only your albums. The rest of the discography could not be loaded from Qobuz or Tidal right now.</p>
            <button type="button" class="btn btn--ghost btn--compact target-min" data-testid="artist-discography-retry" @click="loadDiscography(true)">Retry</button>
          </div>
          <p v-if="discographyTruncated && !discographyLoading" class="mt-4 text-sm text-ink-muted" data-testid="artist-discography-truncated">
            Only the first 300 results from each service were checked, so some releases may not be listed.
          </p>
          <template v-if="missingReleases.length > 0">
            <h3 class="mt-6 mb-3 text-lg font-semibold text-ink">Not in your library ({{ missingReleases.length }})</h3>
            <div class="artist-albums-grid fluid-gap">
              <div
                v-for="release in missingReleases"
                :key="`${release.service}:${release.serviceAlbumId}`"
                data-testid="artist-missing-release"
                class="select-text"
              >
                <div class="opacity-55">
                  <div class="aspect-square w-full rounded-lg mb-2 overflow-hidden bg-elevated">
                    <img v-if="release.coverUrl" :src="release.coverUrl" :alt="release.title" loading="lazy" class="w-full h-full object-cover" />
                  </div>
                  <h4 class="font-medium text-ink text-sm truncate" data-testid="artist-missing-title">{{ release.title }}</h4>
                  <p class="text-xs text-ink-2">
                    {{ release.releaseYear || 'Year unknown' }}<template v-if="release.trackCount"> • {{ release.trackCount }} tracks</template>
                  </p>
                </div>
                <div class="flex flex-wrap items-center gap-2 mt-1">
                  <AppBadge tone="neutral" data-testid="artist-missing-service">{{ formatServiceName(release.service) }}</AppBadge>
                  <AppBadge v-if="release.explicit" tone="neutral">Explicit</AppBadge>
                  <button
                    type="button"
                    class="btn btn--ghost btn--compact target-min"
                    data-testid="artist-missing-add"
                    :aria-label="`Add ${release.title} to library`"
                    :disabled="addingReleases.has(`${release.service}:${release.serviceAlbumId}`)"
                    @click="addRelease(release, false)"
                  >Add</button>
                  <button
                    type="button"
                    class="btn btn--ghost btn--compact target-min"
                    data-testid="artist-missing-open"
                    :aria-label="`Add ${release.title} and open it`"
                    :disabled="addingReleases.has(`${release.service}:${release.serviceAlbumId}`)"
                    @click="addRelease(release, true)"
                  >Add &amp; open</button>
                </div>
              </div>
            </div>
          </template>
        </section>

        <!-- C-50: Appears on, pistas del artista en discos de otros artistas. -->
        <section v-if="activeTab === 'appears'" class="page-body flex-1 min-h-0 overflow-y-auto" data-testid="artist-appears">
          <div
            v-for="(track, index) in appearances"
            :key="track.id"
            data-testid="artist-appears-row"
            :aria-current="player.current?.value?.id === track.id ? 'true' : undefined"
            :style="{ height: trackRowHeight + 'px' }"
            :class="[
              'page-gutter flex items-center gap-4 border-b border-line box-border group hover:bg-surface',
              density === 'compact' ? 'py-0.5' : 'py-2',
              { 'is-now-playing': player.current?.value?.id === track.id },
            ]"
            @dblclick="playAppearancesFrom(index)"
            @contextmenu.prevent="openAppearanceTrackMenu($event, track, index)"
          >
            <button
              type="button"
              class="btn btn--ghost btn--compact target-min p-2 rounded-full text-ink-2 hover:text-accent-ink"
              :aria-label="`Play ${track.title}`"
              title="Play from here"
              @click="playAppearancesFrom(index)"
            >
              <AppIcon :name="ICONS.media.play" size="md" />
            </button>
            <TrackCover
              :src="coverForAlbum(track.album_id, track.album)"
              :item-id="track.id"
              :alt="track.album || track.title"
              :size-class="density === 'compact' ? 'w-7 h-7' : 'w-9 h-9'"
            />
            <div class="flex-1 min-w-0">
              <div class="flex items-center gap-1 min-w-0">
                <p class="font-medium text-ink truncate select-text">{{ track.title }}</p>
                <ExplicitBadge :explicit="track.explicit" />
              </div>
              <p class="text-sm text-ink-2 truncate">
                <button
                  v-if="track.album_id && track.album"
                  type="button"
                  class="hover:text-ink hover:underline cursor-pointer"
                  @click="navigateToAlbum(track.album_id)"
                >{{ track.album }}</button>
                <span v-else>{{ track.album || 'Unknown album' }}</span>
                <span v-if="track.album_artist"> · {{ track.album_artist }}</span>
              </p>
            </div>
            <span v-if="track.role" class="artist-appears__role text-xs text-ink-2 capitalize w-20 shrink-0">{{ track.role }}</span>
            <FavoriteButton :id="track.id" :name="track.title" size="sm" />
            <span class="text-sm text-ink-2 w-14 text-right tabular-nums">{{ formatTrackDuration(track.duration_ms) }}</span>
          </div>
        </section>

        <!-- Tracks tab: TODAS las pistas vivas del artista, paginadas en
             servidor y virtualizadas (L08, #105). top_tracks es la primera
             página de esta misma consulta; el resto se pide al hacer scroll. -->
        <section
          v-if="activeTab === 'tracks'"
          ref="containerRef"
          data-testid="artist-tracks-scroll"
          class="flex-1 min-h-0 overflow-y-auto custom-scrollbar border-t border-line"
          @scroll="handleScroll"
        >
          <div v-if="tracksError" class="page-body" data-testid="artist-tracks-error">
            <ShellBanner tone="error">
              <span class="select-text">Could not load more tracks: {{ tracksError }}</span>
              <template #actions>
                <button
                  type="button"
                  data-testid="artist-tracks-retry"
                  class="btn btn--secondary btn--compact target-min"
                  @click="retryTracks"
                >
                  Try again
                </button>
              </template>
            </ShellBanner>
          </div>
          <div v-else-if="tracks.length === 0" class="py-8" data-testid="artist-tracks-empty">
            <EmptyState :icon="ICONS.media.musicOff" title="No tracks found for this artist" />
          </div>

          <template v-else>
            <div :style="{ height: totalVirtualHeight + 'px', position: 'relative', width: '100%' }">
              <div :style="{ transform: `translateY(${virtualOffsetY}px)`, position: 'absolute', top: 0, left: 0, right: 0 }">
                <div
                  v-for="(track, index) in visibleTracks"
                  :key="track.id"
                  data-testid="artist-track-row"
                  :data-track-id="track.id"
                  :aria-current="player.current?.value?.id === track.id ? 'true' : undefined"
                  :style="{ height: trackRowHeight + 'px' }"
                  :class="[
                    'artist-row page-gutter flex items-center gap-4 border-b border-line box-border group hover:bg-surface',
                    density === 'compact' ? 'py-0.5' : 'py-2',
                    { 'is-now-playing': player.current?.value?.id === track.id },
                  ]"
                  @dblclick="playTracksFrom(virtualStartIndex + index)"
                  @contextmenu.prevent="openArtistTrackMenu($event, track, virtualStartIndex + index)" 
                >
                  <span class="artist-row__num w-8 text-center text-sm text-ink-2 tabular-nums group-hover:hidden">{{ virtualStartIndex + index + 1 }}</span>
                  <!-- C-41: reproducir desde esta fila. -->
                  <button
                    type="button"
                    class="artist-row__play hidden group-hover:inline-flex group-focus-within:inline-flex w-8 justify-center text-ink-2 hover:text-accent-ink"
                    :aria-label="`Play ${track.title}`"
                    title="Play from here"
                    data-testid="artist-track-play"
                    @click="playTracksFrom(virtualStartIndex + index)"
                  >
                    <AppIcon :name="ICONS.media.play" size="md" />
                  </button>
                  <TrackCover
                    :src="coverForAlbum(track.albumId, track.album)"
                    :item-id="track.id"
                    :alt="track.album || track.title"
                    :size-class="density === 'compact' ? 'w-7 h-7' : 'w-9 h-9'"
                  />
                  <div class="flex-1 min-w-0">
                    <div class="flex items-center gap-1 min-w-0">
                      <p class="font-medium text-ink truncate">{{ track.title }}</p>
                      <ExplicitBadge :explicit="track.explicit" />
                    </div>
                    <p class="text-sm text-ink-2 truncate">
                      {{ track.album }}
                      <span
                        v-if="track.collaborators.length > 0"
                        data-testid="artist-track-collaborators"
                        class="text-accent-ink"
                      > · feat. {{ track.collaborators.join(', ') }}</span>
                    </p>
                  </div>
                  <div class="artist-row__sources flex items-center gap-1 flex-wrap w-36 shrink-0" data-testid="artist-track-sources">
                    <AppBadge
                      v-for="source in track.sources"
                      :key="source.serviceId"
                      tone="neutral"
                    >{{ source.serviceName }}</AppBadge>
                  </div>
                  <FavoriteButton :id="track.id" :name="track.title" size="sm" />
                  <span class="artist-row__duration text-sm text-ink-2 w-14 text-right tabular-nums">{{ formatTrackDuration(track.durationMs) }}</span>
                  <button
                    type="button"
                    class="btn btn--ghost btn--compact target-min p-2 rounded-full text-ink-2 hover:text-accent-ink"
                    title="Download Track"
                    aria-label="Download Track"
                    @click="downloadTrack(track.id, track.title)"
                  >
                    <AppIcon :name="ICONS.nav.downloads" size="md" />
                  </button>
                </div>
              </div>
            </div>
            <div v-if="tracksLoadingMore" class="py-2 text-center text-xs text-ink-2">Loading more tracks…</div>
          </template>
        </section>
      </div>
    </main>
    <ContextMenu
      :open="!!artistContextMenu"
      :x="artistContextMenu?.x ?? 0"
      :y="artistContextMenu?.y ?? 0"
      :items="artistContextMenuItems"
      testid-prefix="artist-context"
      @close="artistContextMenu = null"
    />
  </div>
</template>

<script setup lang="ts">
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import { formatAlbumTrackCount } from '@/utils/albumTrackCount'
import { defaultDownloadQuality } from '@/api/settings'
import QualitySplitButton from '@/components/QualitySplitButton.vue'
import type { JobQuality } from '@/utils/downloadQuality'
import { computed, ref, onMounted, nextTick, watch } from 'vue'
import { landSharedElement, rememberCoverOrigin, sharedCoverName } from '@/design/motion'
import { useRoute, useRouter } from 'vue-router'
import {
  addMissingArtistAlbum,
  getArtist,
  getFullArtistDiscography,
  queryLibraryArtistTracks,
  setFavorite,
  type MissingRelease,
} from '@/api/library'
import { formatServiceName } from '@/composables/useGlobalTasks'
import { enqueueDownloads, enqueueRefusal } from '@/api/downloadEnqueue'
import { useToast } from '@/composables/useToast'
import { usePlayer } from '@/composables/usePlayer'
import { useVirtualWindow } from '@/composables/useVirtualWindow'
import { useDensity } from '@/composables/useDensity'
import { DENSITY_ROW_HEIGHTS } from '@/design/system'
import { AppBadge, AppIcon, EmptyState, ErrorMessage, ExplicitBadge, ShellBanner } from '@/components/ui'
import ContextMenu from '@/components/ui/ContextMenu.vue'
import { albumMenu, trackMenu, type MenuItem } from '@/actions/contextMenu'
import { useEntityActions } from '@/composables/useEntityActions'
import { toPlayerTrack as buildPlayerTrack } from '@/utils/playerTrack'
import { ICONS } from '@/design/icons'
import TrackCover from '@/components/TrackCover.vue'
import { favoriteState } from '@/composables/favoriteState'
import FavoriteButton from '@/components/FavoriteButton.vue'
import type { ArtistDetail, ArtistTrackRow } from '@/api/types'

const TRACK_PAGE_SIZE = 100
/** Página máxima que acepta el servidor: la enumeración completa va a bloque lleno. */
const FULL_COLLECTION_PAGE_SIZE = 200
const TRACK_OVERSCAN = 8
const TRACK_SCROLL_THROTTLE_MS = 120

const route = useRoute()
const router = useRouter()
const toast = useToast()
const player = usePlayer()
const entityActions = useEntityActions()

const artist = ref<ArtistDetail | null>(null)
const isLoading = ref(true)
const error = ref<string | null>(null)
const activeTab = ref<'albums' | 'tracks' | 'appears'>('albums')
const isFavorite = ref(false)
/** L-65: el corazón no llegó a ningún servicio. */
const isLocalFavorite = ref(false)

/** Todas las pistas vivas cargadas hasta ahora (no todas de golpe). */
const tracks = ref<ArtistTrackRow[]>([])
const tracksTotal = ref(0)
const tracksLoadingMore = ref(false)
const tracksError = ref<string | null>(null)
/** Enumeración completa en vuelo: Download All / Shuffle Play esperan su colección. */
const collectionLoading = ref(false)
let tracksRequestSeq = 0

const hasMoreTracks = computed(() => tracks.value.length < tracksTotal.value)

// El id sale de la ruta en cada lectura: App.vue monta `<component :is="Component" />`
// sin `:key`, así que navegar de /artist/:id a otro /artist/:id REUTILIZA esta
// instancia y `onMounted` no se repite (mismo registro de ruta = mismo componente).
const artistId = computed(() => Number(route.params.id))

const { density } = useDensity()
const trackRowHeight = computed(() => DENSITY_ROW_HEIGHTS.artistTrack[density.value])

const {
  containerRef,
  totalHeight: totalVirtualHeight,
  offsetY: virtualOffsetY,
  startIndex: virtualStartIndex,
  visibleItems: visibleTracks,
  handleScroll,
  reset: resetVirtualTracks,
} = useVirtualWindow(tracks, {
  rowHeight: trackRowHeight,
  overscan: TRACK_OVERSCAN,
  scrollThrottleMs: TRACK_SCROLL_THROTTLE_MS,
  onScrollMeasured: (scrollBottom) => {
    if (scrollBottom < 300) loadMoreTracks()
  },
})

/**
 * Pide la siguiente página del MISMO query que produjo `top_tracks`. El
 * desplazamiento sale de lo ya cargado: no se piden pistas que ya están en
 * pantalla y el servidor sigue paginando.
 */
async function loadMoreTracks(): Promise<void> {
  if (tracksLoadingMore.value || tracksError.value) return
  if (!hasMoreTracks.value) return
  const seq = ++tracksRequestSeq
  tracksLoadingMore.value = true
  try {
    const result = await queryLibraryArtistTracks({
      artistId: artistId.value,
      offset: tracks.value.length,
      limit: TRACK_PAGE_SIZE,
    })
    if (seq !== tracksRequestSeq) return
    const known = new Set(tracks.value.map((track) => track.id))
    for (const track of result.tracks) {
      if (!known.has(track.id)) {
        tracks.value.push(track)
        known.add(track.id)
      }
    }
    tracksTotal.value = result.total
  } catch (e) {
    if (seq !== tracksRequestSeq) return
    tracksError.value = e instanceof Error ? e.message : String(e)
  } finally {
    if (seq === tracksRequestSeq) tracksLoadingMore.value = false
  }
}

/**
 * Un fallo de paginación no puede dejar la lista muerta: el early-return de
 * `loadMoreTracks` respeta `tracksError` para no reintentar en bucle desde el
 * scroll, así que el reintento es explícito.
 */
function retryTracks(): void {
  if (tracksLoadingMore.value) return
  tracksError.value = null
  void loadMoreTracks()
}

/**
 * Pide la página extra solo cuando la pestaña de pistas está abierta. Se usa
 * al entrar en la pestaña y también tras recargar el artista con esa pestaña
 * ya activa: ese caso no cambia `activeTab` y dejaría las cinco filas de
 * `top_tracks` sin scroll para pedir el resto.
 */
function ensureExtraTracksPage(): void {
  if (activeTab.value === 'tracks' && hasMoreTracks.value) {
    void loadMoreTracks()
  }
}

/**
 * `top_tracks` only brings the album title; the cover is resolved against the
 * albums already present in the same response, without querying again.
 */
/** C-41: portada por id del álbum; dos ediciones con el mismo título no se confunden. */
function coverForAlbum(albumId: number | null | undefined, albumTitle?: string | null): string | null {
  const albums = artist.value?.albums
  if (!albums) return null
  if (albumId != null) return albums.find(a => a.id === albumId)?.cover_url ?? null
  if (!albumTitle) return null
  return albums.find(a => a.title === albumTitle)?.cover_url ?? null
}

const appearances = computed(() => artist.value?.appearances ?? [])

const artistContextMenu = ref<
  | { kind: 'track'; x: number; y: number; track: ArtistTrackRow; index: number }
  | { kind: 'appearance'; x: number; y: number; track: NonNullable<ArtistDetail['appearances']>[number]; index: number }
  | { kind: 'album'; x: number; y: number; albumId: number }
  | null
>(null)

function openArtistTrackMenu(event: MouseEvent, track: ArtistTrackRow, index: number) {
  artistContextMenu.value = { kind: 'track', x: event.clientX, y: event.clientY, track, index }
}

function openAppearanceTrackMenu(event: MouseEvent, track: NonNullable<ArtistDetail['appearances']>[number], index: number) {
  artistContextMenu.value = { kind: 'appearance', x: event.clientX, y: event.clientY, track, index }
}

function openAlbumCardMenu(event: MouseEvent, album: { id: number }) {
  artistContextMenu.value = { kind: 'album', x: event.clientX, y: event.clientY, albumId: album.id }
}

const artistContextMenuItems = computed<MenuItem[]>(() => {
  const menu = artistContextMenu.value
  if (!menu) return []
  if (menu.kind === 'album') {
    return albumMenu(entityActions.albumHandlers({ id: menu.albumId, artistId: artist.value?.id }))
  }
  if (menu.kind === 'appearance') {
    const t = menu.track
    const subject = {
      id: t.id,
      title: t.title,
      artist: t.album_artist || artist.value?.name || 'Unknown Artist',
      album: t.album || null,
      albumId: t.album_id ?? null,
      coverUrl: coverForAlbum(t.album_id, t.album),
      durationMs: t.duration_ms ?? null,
      explicit: t.explicit === true,
    }
    return trackMenu(subject, {
      ...entityActions.trackHandlers(subject),
      playNow: () => playAppearancesFrom(menu.index),
      playFromHere: () => playAppearancesFrom(menu.index),
      download: () => downloadTrack(t.id, t.title),
    })
  }
  const t = menu.track
  const subject = {
    id: t.id,
    title: t.title,
    artist: artist.value?.name || 'Unknown Artist',
    artistId: artist.value?.id ?? null,
    album: t.album || null,
    albumId: t.albumId ?? null,
    coverUrl: coverForAlbum(t.albumId, t.album),
    durationMs: t.durationMs ?? null,
    explicit: t.explicit === true,
    services: t.sources.map(s => s.serviceName),
  }
  return trackMenu(subject, {
    ...entityActions.trackHandlers(subject),
    playNow: () => playTracksFrom(menu.index),
    playFromHere: () => playTracksFrom(menu.index),
    download: () => downloadTrack(t.id, t.title),
  })
})

/** C-41: reproduce desde una fila con las pistas ya cargadas; una que falla se salta. */
async function playTracksFrom(start: number) {
  const name = artist.value?.name || 'Unknown Artist'
  const queue = tracks.value.slice(start).map(t => buildPlayerTrack({
    id: t.id,
    title: t.title,
    artist: name,
    artistId: artist.value?.id ?? null,
    album: t.album || null,
    albumId: t.albumId ?? null,
    durationMs: t.durationMs ?? null,
    explicit: t.explicit,
    coverUrl: coverForAlbum(t.albumId, t.album),
  }))
  if (queue.length === 0) return
  try {
    await player.playFrom(queue)
  } catch (err: any) {
    toast.error('Playback error', String(err?.message || err || ''))
  }
}

/** C-50: reproduce las apariciones desde una fila. */
async function playAppearancesFrom(start: number) {
  const queue = appearances.value.slice(start).map(t => buildPlayerTrack({
    id: t.id,
    title: t.title,
    artist: t.album_artist || artist.value?.name || 'Unknown Artist',
    album: t.album || null,
    albumId: t.album_id ?? null,
    durationMs: t.duration_ms ?? null,
    explicit: t.explicit,
    coverUrl: coverForAlbum(t.album_id, t.album),
  }))
  if (queue.length === 0) return
  try {
    await player.playFrom(queue)
  } catch (err: any) {
    toast.error('Playback error', String(err?.message || err || ''))
  }
}

/**
 * Colección COMPLETA de pistas vivas del artista (#336). Download All y
 * Shuffle Play operan sobre el total que anuncia la cabecera, no sobre la
 * primera página de `top_tracks`: se pagina el MISMO
 * `query_library_artist_tracks` que alimenta la lista, a bloque lleno.
 * Si el artista ya está cargado entero en pantalla, se reutiliza.
 */
async function loadArtistCollection(): Promise<ArtistTrackRow[]> {
  if (!hasMoreTracks.value && tracks.value.length > 0) return [...tracks.value]

  const collected: ArtistTrackRow[] = []
  const seen = new Set<number>()
  let offset = 0
  for (;;) {
    const page = await queryLibraryArtistTracks({
      artistId: artistId.value,
      offset,
      limit: FULL_COLLECTION_PAGE_SIZE,
    })
    for (const track of page.tracks) {
      if (seen.has(track.id)) continue
      seen.add(track.id)
      collected.push(track)
    }
    // Una página vacía corta también un `hasMore` incoherente: sin avance no
    // hay nada más que pedir.
    if (!page.hasMore || page.tracks.length === 0) break
    offset += page.tracks.length
  }
  return collected
}

async function downloadArtistTracks(quality?: JobQuality) {
  if (!artist.value) return
  const artistName = artist.value.name
  collectionLoading.value = true
  let collection: ArtistTrackRow[]
  try {
    collection = await loadArtistCollection()
  } catch (err: any) {
    const errStr = String(err?.message || err || '')
    toast.error('Failed to load the artist tracks', errStr)
    return
  } finally {
    collectionLoading.value = false
  }
  if (collection.length === 0) return

  const trackIds = collection.map(t => t.id)
  try {
    const res = await enqueueDownloads({
      target: 'tracks',
      trackIds,
      allowFallback: true,
      jobKind: 'artist',
      // C-47: el job lleva el nombre del artista en Downloads.
      jobLabel: artist.value?.name,
      // P-09/D-30: «Default» pide tu límite de Settings.
      qualityPreference: quality ?? await defaultDownloadQuality(),
    })
    const refusal = enqueueRefusal(res)
    if (refusal) toast.warning('Nothing queued', refusal)
    else toast.success('Queued for download', `${res.enqueued} tracks from ${artistName}`)
  } catch (err: any) {
    const errStr = String(err?.message || err || '')
    if (errStr.includes('SourceIdentityMissing')) {
      toast.error('Source identity missing', 'One or more tracks have no available streaming provider source.')
    } else {
      toast.error('Failed to queue download', errStr)
    }
  }
}

function shufflePlay() {
  return playArtist(true)
}

async function playArtist(shuffle: boolean) {
  if (!artist.value) {
    toast.warning('No tracks available', 'This artist has no indexed tracks to play.')
    return
  }
  const artistName = artist.value.name
  collectionLoading.value = true
  let collection: ArtistTrackRow[]
  try {
    collection = await loadArtistCollection()
  } catch (err: any) {
    const errStr = String(err?.message || err || '')
    toast.error('Failed to load the artist tracks', errStr)
    return
  } finally {
    collectionLoading.value = false
  }
  if (collection.length === 0) {
    toast.warning('No tracks available', 'This artist has no indexed tracks to play.')
    return
  }

  const shuffled = [...collection]
  if (shuffle) {
    for (let i = shuffled.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [shuffled[i], shuffled[j]] = [shuffled[j], shuffled[i]]
    }
  }

  const toPlayerTrack = (t: { id: number; title: string; album: string | null }) => ({
    id: t.id,
    title: t.title,
    artist: artistName,
    album: t.album || null,
    coverUrl: coverForAlbum((t as { albumId?: number | null }).albumId, t.album),
  })

  try {
    // Phase 1: play the first track and queue the rest in listing order
    // (already shuffled above if coming from "Shuffle Play"); playNext used
    // to insert at the front and reverse the order.
    // L-44: una pista sin fuente se salta en vez de cortar la reproducción.
    await player.playFrom(shuffled.map(toPlayerTrack))
  } catch (err: any) {
    const errStr = String(err?.message || err || '')
    toast.error('Playback error', errStr)
  }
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
watch(() => favoriteState('artist', artistId.value), (value) => {
  if (value === undefined || value === isFavorite.value) return
  isFavorite.value = value
  if (!value) isLocalFavorite.value = false
})

async function handleToggleFavorite() {
  const previousState = isFavorite.value
  isFavorite.value = !previousState
  try {
    // C-01 / L-65: se fija el estado pedido y se lleva a los servicios.
    const result = await setFavorite('artist', artistId.value, !previousState)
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
    console.error('Failed to toggle artist favorite:', err)
    toast.error('Could not update the favorite', err instanceof Error ? err.message : String(err))
  }
}

function goBack() {
  // X-38: tras un enlace directo o una recarga no hay página anterior en el
  // historial; entonces Back lleva a la lista correspondiente de Library.
  if (typeof window !== 'undefined' && window.history.state?.back) router.back()
  else router.push('/library/artists')
}

function formatTrackDuration(ms: number | null): string {
  if (!ms) return '0:00'
  const totalSeconds = Math.floor(ms / 1000)
  const minutes = Math.floor(totalSeconds / 60)
  const seconds = totalSeconds % 60
  return `${minutes}:${seconds.toString().padStart(2, '0')}`
}

function navigateToAlbum(albumId: number, event?: Event) {
  rememberCoverOrigin(sharedCoverName.album(albumId), event)
  router.push({
    name: 'AlbumDetail',
    params: { id: albumId.toString() }
  })
}

/** Lanzamientos que el servicio tiene y la biblioteca no. */
const missingReleases = ref<MissingRelease[]>([])
const discographyLoading = ref(false)
const discographyError = ref<string | null>(null)
const discographyTruncated = ref(false)
const addingReleases = ref(new Set<string>())
/** Solo la última petición pinta: cambiar de artista descarta las anteriores. */
let artistRequest = 0
let discographyRequest = 0

function resetDiscography() {
  discographyRequest++
  missingReleases.value = []
  discographyLoading.value = false
  discographyError.value = null
  discographyTruncated.value = false
  addingReleases.value = new Set()
}

async function loadDiscography(forceRefresh = false) {
  const id = artistId.value
  const request = ++discographyRequest
  discographyLoading.value = true
  discographyError.value = null
  try {
    const result = await getFullArtistDiscography(id, forceRefresh)
    if (request !== discographyRequest || id !== artistId.value || !result) return
    missingReleases.value = result.releases ?? []
    discographyError.value = result.error ?? null
    discographyTruncated.value = result.truncated === true
  } catch (e) {
    if (request !== discographyRequest || id !== artistId.value) return
    discographyError.value = e instanceof Error ? e.message : String(e)
  } finally {
    if (request === discographyRequest) discographyLoading.value = false
  }
}

async function addRelease(release: MissingRelease, open: boolean) {
  const id = artistId.value
  const key = `${release.service}:${release.serviceAlbumId}`
  if (addingReleases.value.has(key)) return
  addingReleases.value = new Set([...addingReleases.value, key])
  try {
    const report = await addMissingArtistAlbum(id, release.service, release.serviceAlbumId)
    if (id !== artistId.value) return
    toast.success(report.created ? 'Added to your library' : 'Already in your library', release.title)
    if (open) {
      navigateToAlbum(report.albumId)
      return
    }
    const result = await getArtist(id)
    if (id !== artistId.value) return
    if (result) artist.value = result
    await loadDiscography()
  } catch (e) {
    toast.error('Could not add the album', e instanceof Error ? e.message : String(e))
  } finally {
    const next = new Set(addingReleases.value)
    next.delete(key)
    addingReleases.value = next
  }
}

async function loadArtist() {
  const request = ++artistRequest
  isLoading.value = true
  error.value = null
  resetDiscography()
  
  if (isNaN(artistId.value) || artistId.value === 0) {
    error.value = "Invalid artist ID"
    isLoading.value = false
    return
  }

  try {
    const result = await getArtist(artistId.value)
    if (request !== artistRequest) return
    if (result) {
      artist.value = result
      isFavorite.value = result.is_favorite === true
      isLocalFavorite.value = result.favorite_local_only === true
      // `top_tracks` ES la primera página de la consulta del detalle (L08) y
      // ya llega normalizada por `getArtist` (un solo normalizador, #336).
      tracksRequestSeq += 1
      tracks.value = result.top_tracks ?? []
      tracksTotal.value = result.tracks_total ?? tracks.value.length
      tracksError.value = null
      tracksLoadingMore.value = false
      resetVirtualTracks()
      // Si el reintento ocurre con la pestaña de pistas ya activa, el watch
      // no dispara: se pide aquí la página extra.
      ensureExtraTracksPage()
      // Lo propio ya está en pantalla; lo que falta llega sin bloquear.
      void loadDiscography()
    } else {
      error.value = 'Failed to load artist'
    }
  } catch (e) {
    if (request !== artistRequest) return
    error.value = e instanceof Error ? e.message : 'Failed to load artist'
    console.error('Failed to load artist:', e)
  } finally {
    if (request === artistRequest) isLoading.value = false
  }
}

/**
 * `top_tracks` ES la primera página de la consulta del detalle (L08), y son
 * solo cinco filas: si el viewport no desborda con cinco, no hay scroll y el
 * resto de páginas no llegaría a pedirse nunca. Al abrir la pestaña se pide
 * UNA página más; el scroll sigue paginando el resto (no se cargan todas).
 */
// La imagen de la tarjeta pulsada aterriza en la cabecera al cargar.
const headerEl = ref<HTMLElement | null>(null)
watch(artist, async (value, previous) => {
  if (!value || previous?.id === value.id) return
  await nextTick()
  void landSharedElement(sharedCoverName.artist(value.id), headerEl.value?.querySelector<HTMLElement>('.track-cover'))
})

watch(activeTab, () => {
  ensureExtraTracksPage()
})

/**
 * Cambiar de artista no remonta la vista (`<component :is="Component" />` sin
 * `:key` en App.vue), así que `onMounted` no vuelve a correr: sin este watch
 * quedarían en pantalla el artista, su colección y su paginación anteriores.
 * `loadArtist` ya reinicia la lista y, si la pestaña de pistas sigue activa,
 * vuelve a pedir su página extra.
 */
watch(() => route.params.id, () => {
  loadArtist()
})

onMounted(() => {
  loadArtist()
})

/** C-55: flechas, Inicio y Fin mueven entre pestañas, como en las demás vistas. */
function onArtistTabKeydown(event: KeyboardEvent): void {
  const order = (appearances.value.length > 0 ? ['albums', 'tracks', 'appears'] : ['albums', 'tracks']) as Array<'albums' | 'tracks' | 'appears'>
  const idx = order.indexOf(activeTab.value)
  let next: 'albums' | 'tracks' | 'appears' | null = null
  if (event.key === 'ArrowRight') next = order[(idx + 1) % order.length]
  else if (event.key === 'ArrowLeft') next = order[(idx - 1 + order.length) % order.length]
  else if (event.key === 'Home') next = order[0]
  else if (event.key === 'End') next = order[order.length - 1]
  if (!next) return
  event.preventDefault()
  activeTab.value = next
  const target = (event.currentTarget as HTMLElement | null)?.querySelector<HTMLElement>(`[data-tab="${next}"]`)
  target?.focus()
}
</script>

<style scoped>
/* X-48: responsive artist hero, discography grid, and track rows on #page-content width. */
.artist-albums-grid {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
}

@container page-content (max-width: 1039px) {
  .artist-albums-grid {
    grid-template-columns: repeat(4, minmax(0, 1fr));
  }
}

@container page-content (max-width: 779px) {
  .artist-albums-grid {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }
}

@container page-content (max-width: 720px) {
  .artist-row__sources,
  .artist-appears__role {
    display: none;
  }
}

@container page-content (max-width: 640px) {
  .artist-detail-body {
    overflow-y: auto;
  }

  .artist-hero {
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
  }

  .artist-hero__cover {
    width: 4.5rem;
    height: 4.5rem;
  }

  .artist-hero h2 {
    font-size: var(--type-headline);
    margin-bottom: var(--space-1);
  }

  [data-testid="artist-tracks-scroll"] {
    min-height: 260px;
  }
}

@container page-content (max-width: 559px) {
  .artist-albums-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

@container page-content (max-width: 520px) {
  .artist-row {
    gap: var(--space-2);
    padding-inline: var(--space-3);
  }

  .artist-row__duration,
  .artist-row__num {
    display: none;
  }

  .artist-row__play {
    display: inline-flex;
  }
}

@media (hover: none) {
  .artist-row__num {
    display: none;
  }

  .artist-row__play {
    display: inline-flex;
  }
}
</style>

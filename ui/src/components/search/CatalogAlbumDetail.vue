<template>
  <div class="space-y-3 pb-2" data-testid="catalog-album-detail">
    <div class="flex items-center gap-3">
      <button
        type="button"
        class="btn btn--ghost btn--icon rounded-full target-min"
        title="Back to catalog results"
        aria-label="Back to catalog results"
        data-testid="catalog-detail-back"
        @click="emit('close')"
      >
        <AppIcon :name="ICONS.nav.wizardBack" size="lg" />
      </button>
      <h2 class="text-title-md text-ink truncate">Album</h2>
      <AppBadge tone="neutral">{{ provider.provider }}</AppBadge>
      <AppBadge tone="neutral" data-testid="catalog-detail-capability">{{ capabilityLabel }}</AppBadge>
      <button
        type="button"
        :disabled="tracks.length === 0 || !provider.supports_download"
        class="ml-auto btn btn--secondary btn--compact target-min"
        :title="downloadTitle"
        data-testid="catalog-detail-download-album"
        @click="emit('downloadAlbum')"
      >
        <AppIcon :name="ICONS.nav.downloads" size="sm" />
        <span>Download album</span>
      </button>
    </div>

    <div class="flex items-start gap-4 rounded-lg border border-line bg-surface p-4">
      <TrackCover :src="album.cover_url" :alt="album.title" size-class="w-24 h-24" />
      <div class="select-text min-w-0">
        <h3 class="text-title-lg text-ink truncate" data-testid="catalog-album-title">{{ album.title }}</h3>
        <button
          v-if="album.artist"
          type="button"
          class="text-sm text-ink-2 hover:text-accent hover:underline transition-colors target-min"
          data-testid="catalog-album-artist"
          @click="emit('openArtist', album.artist)"
        >{{ album.artist }}</button>
        <p v-else class="text-sm text-ink-2">Unknown Artist</p>
        <p class="text-xs text-ink-2 mt-1">
          <template v-if="album.track_count !== null">{{ album.track_count }} tracks</template>
          <template v-if="album.track_count !== null && releaseYear"> • </template>
          <template v-if="releaseYear">{{ releaseYear }}</template>
        </p>
      </div>
    </div>

    <div class="rounded-lg border border-line bg-surface overflow-hidden">
      <h3 class="px-4 pt-3 pb-1 text-label-md font-bold uppercase text-ink-2">
        Tracks <span v-if="tracks.length">({{ tracks.length }})</span>
      </h3>

      <p v-if="loading" class="px-4 pb-3 text-sm text-ink-2" data-testid="catalog-detail-loading">
        Loading tracks...
      </p>
      <ShellBanner
        v-else-if="error"
        tone="error"
        class="mx-4 mb-3 select-text"
        data-testid="catalog-detail-error"
      >{{ error }}</ShellBanner>
      <ShellBanner
        v-else-if="sectionError"
        tone="warn"
        class="mx-4 mb-3"
        data-testid="catalog-detail-section-error"
      >
        <strong class="select-text">{{ catalogFailureLabel(sectionError.kind) }}:</strong> {{ sectionError.message }}
      </ShellBanner>
      <p v-else-if="tracks.length === 0" class="px-4 pb-3 text-sm text-ink-2" data-testid="catalog-detail-empty">
        No tracks for this album were found in the provider.
      </p>
      <ul v-else class="pb-2">
        <li
          v-for="(track, index) in tracks"
          :key="track.id"
          v-bind="attrsFor(index)"
          :class="[
            'flex items-center gap-3 px-4 py-2 hover:bg-elevated transition-colors group',
            { 'bg-accent-tint': index === (selectedIndex ?? -1) },
          ]"
          data-testid="catalog-detail-track"
        >
          <span class="w-6 text-sm text-ink-2 text-right shrink-0 tabular-nums">{{ index + 1 }}</span>
          <div class="flex-1 min-w-0">
            <p class="font-medium text-sm text-ink truncate">{{ track.title }}</p>
            <p class="text-xs text-ink-2 truncate">{{ track.artist || album.artist || 'Unknown Artist' }}</p>
          </div>
          <span class="text-xs text-ink-2 font-mono shrink-0 tabular-nums">{{ formatTrackDuration(track.duration_ms, { empty: '0:00', showHours: false }) }}</span>
          <div class="flex items-center gap-1 shrink-0 opacity-0 group-hover:opacity-100 focus-within:opacity-100 [@media(hover:none)]:opacity-100">
            <button
              v-if="provider.supports_playback"
              type="button"
              class="btn btn--ghost btn--icon rounded-full target-min"
              title="Play from catalog"
              aria-label="Play from catalog"
              data-testid="catalog-detail-play"
              @click="emit('play', track)"
            >
              <AppIcon :name="ICONS.media.play" size="md" />
            </button>
            <button
              v-if="provider.supports_playback"
              type="button"
              class="btn btn--ghost btn--icon rounded-full target-min"
              title="Add to play queue"
              aria-label="Add to play queue"
              data-testid="catalog-detail-queue"
              @click="emit('queue', track)"
            >
              <AppIcon :name="ICONS.nav.playlists" size="md" />
            </button>
            <button
              type="button"
              :disabled="!provider.supports_download"
              class="btn btn--ghost btn--icon rounded-full target-min"
              :title="downloadTitle"
              :aria-label="downloadTitle"
              data-testid="catalog-detail-download"
              @click="emit('download', track)"
            >
              <AppIcon :name="ICONS.nav.downloads" size="md" />
            </button>
          </div>
        </li>
      </ul>
    </div>
  </div>
</template>

<script setup lang="ts">
/**
 * Ficha de álbum del catálogo (P10b, #409): pistas del álbum abierto con
 * reproducir/encolar como entradas efímeras. La descarga (P17, #148) se emite
 * hacia `SearchView`, que la convierte en un job D07; esta ficha no llama IPC
 * de descargas.
 */
import { computed } from 'vue'
import TrackCover from '@/components/TrackCover.vue'
import { AppBadge, AppIcon, ShellBanner } from '@/components/ui'
import { ICONS } from '@/design/icons'
import { catalogCapabilityLabel, catalogDownloadTitle } from '@/utils/catalogCapability'
import { catalogFailureLabel } from '@/utils/catalogFailure'
import { formatTrackDuration } from '@/utils/playerTrack'
import type {
  CatalogAlbum,
  CatalogProviderSearch,
  CatalogSearchFailure,
  CatalogSection,
  CatalogTrack,
} from '@/api/types/catalogSearch'

const props = defineProps<{
  album: CatalogAlbum
  provider: CatalogProviderSearch
  section: CatalogSection<CatalogTrack> | null
  loading: boolean
  error: string | null
  selectedIndex?: number
  optionAttrs?: (index: number) => Record<string, unknown>
}>()

const emit = defineEmits<{
  close: []
  play: [track: CatalogTrack]
  queue: [track: CatalogTrack]
  download: [track: CatalogTrack]
  downloadAlbum: []
  openArtist: [name: string]
}>()

const tracks = computed(() => props.section?.page?.items ?? [])
const sectionError = computed<CatalogSearchFailure | null>(() => props.section?.error ?? null)
const capabilityLabel = computed(() => catalogCapabilityLabel(props.provider))
const downloadTitle = computed(() => catalogDownloadTitle(props.provider))

/** Marca Unix de la fecha publicada por el proveedor; sin fecha no se inventa. */
const releaseYear = computed(() => {
  if (!props.album.released_at) return null
  const date = new Date(props.album.released_at * 1000)
  return Number.isNaN(date.getTime()) ? null : date.getFullYear().toString()
})

function attrsFor(index: number): Record<string, unknown> {
  return props.optionAttrs ? props.optionAttrs(index) : {}
}
</script>

<template>
  <div class="space-y-3 pb-2" data-testid="catalog-artist-detail">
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
      <h2 class="text-title-md text-ink truncate">Artist</h2>
      <AppBadge tone="neutral">{{ provider.provider }}</AppBadge>
    </div>

    <div class="flex items-center gap-4 rounded-lg border border-line bg-surface p-4">
      <TrackCover :src="imageUrl" :alt="name" size-class="w-20 h-20" rounded="rounded-full" icon="person" />
      <div class="select-text min-w-0">
        <h3 class="text-title-lg text-ink truncate" data-testid="catalog-artist-title">{{ name }}</h3>
        <p v-if="albumCount !== null" class="text-xs text-ink-2 mt-1">{{ albumCount }} albums</p>
      </div>
    </div>

    <div class="rounded-lg border border-line bg-surface overflow-hidden">
      <h3 class="px-4 pt-3 pb-1 text-label-md font-bold uppercase text-ink-2">
        Albums <span v-if="albums.length">({{ albums.length }})</span>
      </h3>

      <p v-if="loading" class="px-4 pb-3 text-sm text-ink-2" data-testid="catalog-detail-loading">
        Loading albums...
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
      <p v-else-if="albums.length === 0" class="px-4 pb-3 text-sm text-ink-2" data-testid="catalog-detail-empty">
        No albums for this artist were found in the provider.
      </p>
      <div v-else class="grid grid-cols-2 gap-2 px-4 pb-3">
        <button
          v-for="(album, index) in albums"
          :key="album.id"
          type="button"
          v-bind="attrsFor(index)"
          :class="[
            'flex items-center gap-2 rounded-md border p-2 text-left transition-colors target-min',
            index === (selectedIndex ?? -1)
              ? 'bg-accent-tint border-accent'
              : 'border-line-control bg-base hover:border-line-hover',
          ]"
          data-testid="catalog-detail-album"
          @click="emit('openAlbum', album)"
        >
          <TrackCover :src="album.cover_url" :alt="album.title" size-class="w-12 h-12" />
          <span class="min-w-0">
            <span class="block text-sm font-medium text-ink truncate">{{ album.title }}</span>
            <span v-if="album.track_count !== null" class="block text-label-md text-ink-2">{{ album.track_count }} tracks</span>
          </span>
        </button>
      </div>
    </div>
  </div>
</template>

<script setup lang="ts">
/**
 * Ficha de artista del catálogo (P10b, #409): álbumes del artista abierto.
 * El gateway no navega el catálogo completo; la lista sale de la búsqueda por
 * nombre, filtrada por el artista que la ficha muestra.
 */
import { computed } from 'vue'
import TrackCover from '@/components/TrackCover.vue'
import { AppBadge, AppIcon, ShellBanner } from '@/components/ui'
import { ICONS } from '@/design/icons'
import { catalogFailureLabel } from '@/utils/catalogFailure'
import type {
  CatalogAlbum,
  CatalogProviderSearch,
  CatalogSearchFailure,
  CatalogSection,
} from '@/api/types/catalogSearch'

const props = defineProps<{
  name: string
  imageUrl: string | null
  albumCount: number | null
  provider: CatalogProviderSearch
  section: CatalogSection<CatalogAlbum> | null
  loading: boolean
  error: string | null
  selectedIndex?: number
  optionAttrs?: (index: number) => Record<string, unknown>
}>()

const emit = defineEmits<{
  close: []
  openAlbum: [album: CatalogAlbum]
}>()

const albums = computed(() => props.section?.page?.items ?? [])
const sectionError = computed<CatalogSearchFailure | null>(() => props.section?.error ?? null)

function attrsFor(index: number): Record<string, unknown> {
  return props.optionAttrs ? props.optionAttrs(index) : {}
}
</script>

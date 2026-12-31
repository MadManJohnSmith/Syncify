<template>
  <div class="space-y-4 pb-2" data-testid="catalog-provider-results">
    <!-- Búsqueda completa fallida: no es "sin resultados" -->
    <div v-if="error" class="py-10 text-center text-ink-2" data-testid="catalog-search-error">
      <AppIcon :name="ICONS.sync.offline" size="xl" class="text-error" />
      <h3 class="text-title-lg text-ink mt-3 mb-1">Catalog search failed</h3>
      <p class="select-text text-sm mb-4">{{ error }}</p>
      <button
        type="button"
        class="btn btn--primary btn--compact target-min"
        data-testid="catalog-retry"
        @click="emit('retry')"
      >
        Try Again
      </button>
    </div>

    <!-- Espera del gateway -->
    <div
      v-else-if="loading && !response"
      class="py-10 text-center text-ink-2"
      data-testid="catalog-search-loading"
    >
      <AppIcon :name="ICONS.status.loading" size="xl" class="animate-spin text-accent" />
      <p class="mt-3 text-sm">Searching providers for "{{ query }}"...</p>
    </div>

    <!-- Sin resultados en ningún proveedor -->
    <EmptyState
      v-else-if="response && response.providers.length === 0"
      compact
      :icon="ICONS.sync.offline"
      title="No providers available"
      hint="Connect a catalog provider account to search outside your library."
      data-testid="catalog-no-providers"
    />

    <template v-else-if="response">
      <section
        v-for="provider in response.providers"
        :key="provider.provider"
        class="rounded-lg border border-line bg-surface overflow-hidden"
        data-testid="catalog-provider"
        :data-provider="provider.provider"
      >
        <header class="flex items-center justify-between gap-3 px-4 py-2.5 bg-shell border-b border-line">
          <div class="flex items-center gap-2 min-w-0">
            <h2 class="text-title-md text-ink truncate">{{ formatServiceName(provider.provider) }}</h2>
            <AppBadge :tone="statusTone(provider)" data-testid="catalog-provider-status">
              {{ statusLabel(provider) }}
            </AppBadge>
            <AppBadge
              tone="neutral"
              :title="`Capabilities: ${capabilityLabel(provider)}`"
              data-testid="catalog-provider-capability"
            >
              {{ capabilityLabel(provider) }}
            </AppBadge>
          </div>
          <span
            v-if="provider.account_id !== null"
            class="text-label-md text-ink-2 shrink-0"
            data-testid="catalog-provider-account"
          >
            {{ accountLabel(provider.account_id) }}
          </span>
        </header>

        <div class="divide-y divide-line">
          <!-- Pistas -->
          <div v-if="hasSection(provider.tracks)" data-testid="catalog-section-tracks">
            <h3 class="px-4 pt-3 pb-1 text-label-md font-bold uppercase text-ink-2">
              Tracks <span v-if="items(provider.tracks).length">({{ items(provider.tracks).length }})</span>
            </h3>
            <ShellBanner
              v-if="sectionError(provider.tracks)"
              tone="warn"
              class="mx-4 mb-3"
              data-testid="catalog-section-error"
            >
              <strong class="select-text">{{ catalogFailureLabel(sectionError(provider.tracks)!.kind) }}:</strong>
              {{ sectionError(provider.tracks)!.message }}
            </ShellBanner>
            <p v-else-if="items(provider.tracks).length === 0" class="px-4 pb-3 text-sm text-ink-2">
              No tracks in this provider.
            </p>
            <ul v-else class="pb-2">
              <li
                v-for="track in items(provider.tracks)"
                :key="track.id"
                v-bind="attrsFor(trackOptionIndex(provider, track))"
                :class="[
                  'flex items-center gap-3 px-4 py-2 hover:bg-elevated transition-colors group',
                  { 'bg-accent-tint': isSelected(trackOptionIndex(provider, track)) },
                ]"
                data-testid="catalog-track"
              >
                <TrackCover :src="null" :alt="track.album || track.title" size-class="w-9 h-9" />
                <div class="flex-1 min-w-0">
                  <p class="font-medium text-sm text-ink truncate">{{ track.title }}</p>
                  <p class="text-xs text-ink-2 truncate">
                    {{ track.artist || 'Unknown Artist' }}<template v-if="track.album"> • {{ track.album }}</template>
                  </p>
                </div>
                <span class="text-xs text-ink-2 font-mono shrink-0 tabular-nums">{{ formatTrackDuration(track.duration_ms, { empty: '0:00', showHours: false }) }}</span>
                <div class="flex items-center gap-1 shrink-0 opacity-0 group-hover:opacity-100 focus-within:opacity-100 [@media(hover:none)]:opacity-100">
                  <button
                    v-if="provider.supports_playback"
                    type="button"
                    class="btn btn--ghost btn--icon rounded-full target-min"
                    title="Play from catalog"
                    aria-label="Play from catalog"
                    data-testid="catalog-play-track"
                    @click="emit('play', track, provider)"
                  >
                    <AppIcon :name="ICONS.media.play" size="md" />
                  </button>
                  <button
                    v-if="provider.supports_playback"
                    type="button"
                    class="btn btn--ghost btn--icon rounded-full target-min"
                    title="Add to play queue"
                    aria-label="Add to play queue"
                    data-testid="catalog-queue-track"
                    @click="emit('queue', track, provider)"
                  >
                    <AppIcon :name="ICONS.nav.playlists" size="md" />
                  </button>
                  <button
                    type="button"
                    :disabled="!provider.supports_download"
                    class="btn btn--ghost btn--icon rounded-full target-min"
                    :title="downloadTitle(provider)"
                    :aria-label="downloadTitle(provider)"
                    data-testid="catalog-download-track"
                    @click="emit('download', track, provider)"
                  >
                    <AppIcon :name="ICONS.nav.downloads" size="md" />
                  </button>
                </div>
              </li>
            </ul>
          </div>

          <!-- Álbumes -->
          <div v-if="hasSection(provider.albums)" data-testid="catalog-section-albums">
            <h3 class="px-4 pt-3 pb-1 text-label-md font-bold uppercase text-ink-2">
              Albums <span v-if="items(provider.albums).length">({{ items(provider.albums).length }})</span>
            </h3>
            <ShellBanner
              v-if="sectionError(provider.albums)"
              tone="warn"
              class="mx-4 mb-3"
              data-testid="catalog-section-error"
            >
              <strong class="select-text">{{ catalogFailureLabel(sectionError(provider.albums)!.kind) }}:</strong>
              {{ sectionError(provider.albums)!.message }}
            </ShellBanner>
            <p v-else-if="items(provider.albums).length === 0" class="px-4 pb-3 text-sm text-ink-2">
              No albums in this provider.
            </p>
            <div v-else class="grid grid-cols-2 gap-2 px-4 pb-3">
              <div
                v-for="album in items(provider.albums)"
                :key="album.id"
                v-bind="attrsFor(albumOptionIndex(provider, album))"
                :class="[
                  'relative flex items-center gap-2 rounded-md border p-2 text-left cursor-pointer transition-colors',
                  isSelected(albumOptionIndex(provider, album))
                    ? 'bg-accent-tint border-accent'
                    : 'border-line bg-base hover:border-line-hover',
                ]"
                data-testid="catalog-album"
                @click="emit('openAlbum', album, provider)"
              >
                <StretchedButton
                  :label="`Open album ${album.title} by ${album.artist || 'Unknown Artist'}`"
                  rounded-class="rounded-md"
                />
                <TrackCover :src="album.cover_url" :alt="album.title" size-class="w-12 h-12" />
                <span class="min-w-0 flex-1">
                  <span class="block text-sm font-medium text-ink truncate">{{ album.title }}</span>
                  <span class="block text-xs text-ink-2 truncate">{{ album.artist || 'Unknown Artist' }}</span>
                  <span v-if="album.track_count !== null" class="block text-label-md text-ink-2">{{ album.track_count }} tracks</span>
                </span>
                <button
                  type="button"
                  :disabled="!provider.supports_download"
                  class="relative z-10 btn btn--ghost btn--icon rounded-full target-min shrink-0"
                  :title="downloadTitle(provider)"
                  :aria-label="downloadTitle(provider)"
                  data-testid="catalog-download-album"
                  @click.stop="emit('downloadAlbum', album, provider)"
                >
                  <AppIcon :name="ICONS.nav.downloads" size="md" />
                </button>
              </div>
            </div>
          </div>

          <!-- Artistas -->
          <div v-if="hasSection(provider.artists)" data-testid="catalog-section-artists">
            <h3 class="px-4 pt-3 pb-1 text-label-md font-bold uppercase text-ink-2">
              Artists <span v-if="items(provider.artists).length">({{ items(provider.artists).length }})</span>
            </h3>
            <ShellBanner
              v-if="sectionError(provider.artists)"
              tone="warn"
              class="mx-4 mb-3"
              data-testid="catalog-section-error"
            >
              <strong class="select-text">{{ catalogFailureLabel(sectionError(provider.artists)!.kind) }}:</strong>
              {{ sectionError(provider.artists)!.message }}
            </ShellBanner>
            <p v-else-if="items(provider.artists).length === 0" class="px-4 pb-3 text-sm text-ink-2">
              No artists in this provider.
            </p>
            <div v-else class="flex flex-wrap gap-2 px-4 pb-3">
              <button
                v-for="artist in items(provider.artists)"
                :key="artist.id"
                type="button"
                v-bind="attrsFor(artistOptionIndex(provider, artist))"
                :class="[
                  'flex items-center gap-2 rounded-full border pl-1 pr-3 py-1 transition-colors target-min',
                  isSelected(artistOptionIndex(provider, artist))
                    ? 'bg-accent-tint border-accent'
                    : 'border-line-control bg-base hover:border-line-hover',
                ]"
                data-testid="catalog-artist"
                @click="emit('openArtist', artist, provider)"
              >
                <TrackCover :src="artist.image_url" :alt="artist.name" size-class="w-8 h-8" rounded="rounded-full" icon="person" />
                <span class="text-sm text-ink truncate">{{ artist.name }}</span>
                <span v-if="artist.album_count !== null" class="text-label-md text-ink-2">{{ artist.album_count }} albums</span>
              </button>
            </div>
          </div>
        </div>
      </section>

      <EmptyState
        v-if="response.providers.every(isEmptyAndHealthy)"
        compact
        kind="filtered"
        :icon="ICONS.library.noResults"
        title="No catalog results"
        :hint="`No provider returned matches for &quot;${response.query}&quot;.`"
        data-testid="catalog-no-results"
      />
    </template>
  </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import { formatServiceName } from '@/utils/serviceMetadata'
/**
 * P10b (#409): resultados de la pestaña de proveedores.
 *
 * Cada proveedor conserva su bloque aunque una de sus tres secciones falle:
 * el fallo parcial se pinta dentro de la sección afectada y las demás siguen
 * mostrando sus resultados. Un proveedor caído no se disfraza de «sin
 * resultados» (ADR-0010, decisión 5 y enmienda 6).
 */
import TrackCover from '@/components/TrackCover.vue'
import { AppBadge, AppIcon, EmptyState, ShellBanner, StretchedButton } from '@/components/ui'
import { ICONS } from '@/design/icons'
import { catalogCapabilityLabel, catalogDownloadTitle } from '@/utils/catalogCapability'
import { catalogFailureLabel } from '@/utils/catalogFailure'
import { formatTrackDuration } from '@/utils/playerTrack'
import type {
  CatalogAlbum,
  CatalogArtist,
  CatalogProviderSearch,
  CatalogSearchFailure,
  CatalogSearchResponse,
  CatalogSection,
  CatalogTrack,
} from '@/api/types/catalogSearch'

const props = defineProps<{
  response: CatalogSearchResponse | null
  loading: boolean
  error: string | null
  query: string
  accountLabels?: Record<number, string>
  selectedIndex?: number
  optionAttrs?: (index: number) => Record<string, unknown>
}>()

const emit = defineEmits<{
  play: [track: CatalogTrack, provider: CatalogProviderSearch]
  queue: [track: CatalogTrack, provider: CatalogProviderSearch]
  download: [track: CatalogTrack, provider: CatalogProviderSearch]
  downloadAlbum: [album: CatalogAlbum, provider: CatalogProviderSearch]
  openAlbum: [album: CatalogAlbum, provider: CatalogProviderSearch]
  openArtist: [artist: CatalogArtist, provider: CatalogProviderSearch]
  retry: []
}>()

function sections(provider: CatalogProviderSearch) {
  return [provider.tracks, provider.albums, provider.artists]
}

function items<T>(section: CatalogSection<T>): T[] {
  return section.page?.items ?? []
}

function sectionError<T>(section: CatalogSection<T>): CatalogSearchFailure | null {
  return section.error ?? null
}

function failures(provider: CatalogProviderSearch): CatalogSearchFailure[] {
  return sections(provider)
    .map(section => section.error)
    .filter((failure): failure is CatalogSearchFailure => Boolean(failure))
}

/** `connected` | `expired` | `unavailable` | `degraded`: estado real del proveedor. */
function statusLabel(provider: CatalogProviderSearch): string {
  const errors = failures(provider)
  if (errors.length === 0) return 'connected'
  if (errors.some(error => error.kind === 'auth_expired')) return 'expired'
  if (errors.length === sections(provider).length) return 'unavailable'
  return 'degraded'
}

function statusTone(provider: CatalogProviderSearch): 'ok' | 'error' | 'neutral' | 'warn' {
  switch (statusLabel(provider)) {
    case 'connected':
      return 'ok'
    case 'expired':
      return 'error'
    case 'unavailable':
      return 'neutral'
    default:
      return 'warn'
  }
}

/** Una sección vacía y sin fallo no necesita encabezado. */
function hasSection<T>(section: CatalogSection<T>): boolean {
  return Boolean(section.error) || Boolean(section.page && section.page.items.length > 0)
}

function isEmptyAndHealthy(provider: CatalogProviderSearch): boolean {
  return failures(provider).length === 0
    && sections(provider).every(section => (section.page?.items.length ?? 0) === 0)
}

/** Capacidad real del proveedor; Spotify y Apple Music se muestran como catálogo puro. */
function capabilityLabel(provider: CatalogProviderSearch): string {
  return catalogCapabilityLabel(provider)
}

function downloadTitle(provider: CatalogProviderSearch): string {
  return catalogDownloadTitle(provider)
}

function accountLabel(accountId: number): string {
  const label = props.accountLabels?.[accountId]?.trim()
  return label || 'Connected account'
}

const optionIndices = computed(() => {
  const map = new Map<string, number>()
  let idx = 0
  for (const provider of props.response?.providers ?? []) {
    if (!provider.tracks.error) {
      for (const track of items(provider.tracks)) {
        map.set(`${provider.provider}:track:${track.id}`, idx++)
      }
    }
    if (!provider.albums.error) {
      for (const album of items(provider.albums)) {
        map.set(`${provider.provider}:album:${album.id}`, idx++)
      }
    }
    if (!provider.artists.error) {
      for (const artist of items(provider.artists)) {
        map.set(`${provider.provider}:artist:${artist.id}`, idx++)
      }
    }
  }
  return map
})

function trackOptionIndex(provider: CatalogProviderSearch, track: CatalogTrack): number {
  return optionIndices.value.get(`${provider.provider}:track:${track.id}`) ?? -1
}

function albumOptionIndex(provider: CatalogProviderSearch, album: CatalogAlbum): number {
  return optionIndices.value.get(`${provider.provider}:album:${album.id}`) ?? -1
}

function artistOptionIndex(provider: CatalogProviderSearch, artist: CatalogArtist): number {
  return optionIndices.value.get(`${provider.provider}:artist:${artist.id}`) ?? -1
}

function isSelected(index: number): boolean {
  return index >= 0 && index === (props.selectedIndex ?? -1)
}

function attrsFor(index: number): Record<string, unknown> {
  if (index < 0 || !props.optionAttrs) return {}
  return props.optionAttrs(index)
}
</script>

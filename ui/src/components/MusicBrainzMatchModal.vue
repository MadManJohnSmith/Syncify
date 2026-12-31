<template>
  <BaseModal
    :open="modelValue"
    title="MusicBrainz Match"
    :subtitle="`Find better metadata for &quot;${track?.title ?? ''}&quot;`"
    :icon="ICONS.library.findMatch"
    size="xl"
    close-label="Close MusicBrainz match"
    @close="close"
  >
    <div class="flex flex-col gap-4 md:flex-row">
      <!-- Search Panel -->
      <div class="flex w-full flex-col gap-4 rounded-xl border border-line bg-elevated p-4 md:w-72 md:shrink-0">
        <SectionHeading class="text-sm font-semibold text-ink">Search Parameters</SectionHeading>
        <div class="space-y-3">
          <div>
            <label class="form-label" for="mb-artist">Artist</label>
            <input id="mb-artist" v-model="searchParams.artist" type="text" class="form-field" placeholder="Artist name" @keyup.enter="search">
          </div>
          <div>
            <label class="form-label" for="mb-title">Title</label>
            <input id="mb-title" v-model="searchParams.title" type="text" class="form-field" placeholder="Track title" @keyup.enter="search">
          </div>
          <div>
            <label class="form-label" for="mb-album">Album</label>
            <input id="mb-album" v-model="searchParams.album" type="text" class="form-field" placeholder="Album (optional)" @keyup.enter="search">
          </div>
          <button type="button" class="btn btn--primary w-full" :disabled="isSearching" @click="search">
            <AppIcon :name="isSearching ? ICONS.status.loading : ICONS.library.search" size="sm" :class="{ 'animate-spin': isSearching }" />
            {{ isSearching ? 'Searching...' : 'Search MusicBrainz' }}
          </button>
        </div>

        <!-- Current Metadata Summary -->
        <div class="border-t border-line pt-4">
          <SectionHeading class="mb-3 text-xs font-semibold uppercase tracking-wider text-ink-2">Current Metadata</SectionHeading>
          <dl class="space-y-2 text-sm">
            <div>
              <dt class="text-xs text-ink-2">Artist:</dt>
              <dd class="truncate font-medium text-ink">{{ track?.artist || '-' }}</dd>
            </div>
            <div>
              <dt class="text-xs text-ink-2">Title:</dt>
              <dd class="truncate font-medium text-ink">{{ track?.title || '-' }}</dd>
            </div>
            <div>
              <dt class="text-xs text-ink-2">Album:</dt>
              <dd class="truncate font-medium text-ink">{{ track?.album || '-' }}</dd>
            </div>
            <div>
              <dt class="text-xs text-ink-2">Year:</dt>
              <dd class="font-medium text-ink">{{ track?.year || '-' }}</dd>
            </div>
          </dl>
        </div>
      </div>

      <!-- Results Panel -->
      <div class="min-w-0 flex-1">
        <template v-if="searchState === 'loading'">
          <div class="mb-4 flex items-center justify-between">
            <SectionHeading class="font-semibold text-ink">Searching MusicBrainz...</SectionHeading>
          </div>
          <SkeletonRows variant="rows" :count="4" label="Searching MusicBrainz..." />
        </template>

        <ErrorMessage
          v-else-if="searchState === 'error'"
          variant="block"
          title="Could not search MusicBrainz"
          :message="searchError?.message"
          :detail="searchError?.detail"
          retry-label="Retry Search"
          retry-testid="mb-retry-search"
          :secondary-label="hasAlbumFilter ? 'Clear Album Filter' : undefined"
          secondary-testid="mb-clear-album-filter"
          @retry="search"
          @secondary="clearAlbumFilterAndSearch"
        />

        <EmptyState
          v-else-if="searchState === 'empty'"
          kind="filtered"
          :icon="ICONS.library.noResults"
          title="No matches found"
          hint="Try adjusting your search terms or removing the album filter to find more results."
          :secondary-label="hasAlbumFilter ? 'Clear Album Filter' : undefined"
          @secondary="clearAlbumFilterAndSearch"
        />

        <template v-else-if="searchState === 'results'">
          <ErrorMessage
            v-if="applyError"
            class="mb-4"
            variant="card"
            title="Could not apply match"
            :message="applyError.message"
            :detail="applyError.detail"
            retry-label="Retry Apply"
            retry-testid="mb-retry-apply"
            @retry="retryApply"
          />

          <div class="mb-4 flex items-center justify-between">
            <SectionHeading class="font-semibold text-ink">Found {{ results.length }} matches</SectionHeading>
            <span class="text-xs text-ink-2">Sorted by relevance</span>
          </div>

          <div class="space-y-3">
            <div
              v-for="result in results"
              :key="result.recording_id"
              :class="[
                'group relative rounded-xl border bg-surface p-4 transition-colors hover:border-accent',
                selectedResult?.recording_id === result.recording_id ? 'border-accent ring-2 ring-accent' : 'border-line',
              ]"
            >
              <div class="flex items-start gap-4">
                <div :class="['flex h-10 w-10 shrink-0 items-center justify-center rounded-full text-xs font-bold', getScoreClass(result.score)]">
                  {{ result.score }}
                </div>

                <div class="min-w-0 flex-1">
                  <SectionHeading :offset="1" class="mb-0.5 truncate text-base font-semibold text-ink">{{ result.title }}</SectionHeading>
                  <div class="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-ink-2">
                    <span class="font-medium text-ink">{{ result.artist }}</span>
                    <span class="text-ink-3">•</span>
                    <span>{{ result.album || 'No Album' }}</span>
                    <AppBadge v-if="result.release_date">{{ result.release_date.substring(0, 4) }}</AppBadge>
                  </div>

                  <div class="mt-3 flex gap-4 text-xs">
                    <span v-if="result.title !== track?.title" class="flex items-center gap-1 text-ok">
                      <AppIcon :name="ICONS.action.edit" size="xs" /> New Title
                    </span>
                    <span v-if="result.artist !== track?.artist" class="flex items-center gap-1 text-ok">
                      <AppIcon :name="ICONS.media.artist" size="xs" /> New Artist
                    </span>
                    <span v-if="result.album && result.album !== track?.album" class="flex items-center gap-1 text-ok">
                      <AppIcon :name="ICONS.media.album" size="xs" /> New Album
                    </span>
                  </div>
                </div>

                <button
                  type="button"
                  class="btn btn--secondary btn--compact shrink-0"
                  :disabled="isApplying"
                  @click="applyMatch(result)"
                >
                  {{ isApplying && selectedResult?.recording_id === result.recording_id ? 'Applying...' : 'Apply Match' }}
                </button>
              </div>
            </div>
          </div>
        </template>

        <EmptyState
          v-else
          :icon="ICONS.library.findMatch"
          title="Search MusicBrainz"
          hint="Search the authentic MusicBrainz database to find canonical metadata for this track. Matches provided include official titles, artists, and release info."
        />
      </div>
    </div>
  </BaseModal>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import BaseModal from '@/components/ui/BaseModal.vue'
import AppIcon from '@/components/ui/AppIcon.vue'
import AppBadge from '@/components/ui/AppBadge.vue'
import EmptyState from '@/components/ui/EmptyState.vue'
import ErrorMessage from '@/components/ui/ErrorMessage.vue'
import SectionHeading from '@/components/ui/SectionHeading.vue'
import SkeletonRows from '@/components/ui/SkeletonRows.vue'
import { formatActionError } from '@/composables/useActionError'
import { ICONS } from '@/design/icons'
import { metadataApi } from '@/api/metadata'
import { libraryApi } from '@/api/library'
import type { LibraryTrack } from '@/api/types'

// Types
interface Props {
  modelValue: boolean
  track: LibraryTrack | any | null // Accept MetadataTrack or LibraryTrack
}

interface MatchResult {
  recording_id: string
  title: string
  artist: string
  album?: string
  release_date?: string
  score: number
  source: string
}

type SearchState = 'idle' | 'loading' | 'error' | 'empty' | 'results'

interface ActionErrorState {
  message: string
  detail?: string
}

const DEFAULT_SEARCH_ERROR_MESSAGE = 'Could not reach MusicBrainz. Check your connection and try again.'
const DEFAULT_APPLY_ERROR_MESSAGE = 'The database could not save this MusicBrainz match. Your library was not changed.'

const props = defineProps<Props>()
const emit = defineEmits(['update:modelValue', 'saved'])

// State
const searchState = ref<SearchState>('idle')
const isSearching = computed(() => searchState.value === 'loading')
const isApplying = ref(false)
const results = ref<MatchResult[]>([])
const selectedResult = ref<MatchResult | null>(null)
const searchError = ref<ActionErrorState | null>(null)
const applyError = ref<ActionErrorState | null>(null)

let latestSearchRequestId = 0

const searchParams = reactive({
  artist: '',
  title: '',
  album: '',
})

const hasAlbumFilter = computed(() => searchParams.album.trim().length > 0)

function extractRawErrorDetail(error: unknown): string | undefined {
  if (typeof error === 'string') {
    const trimmed = error.trim()
    return trimmed || undefined
  }
  if (error instanceof Error) {
    const raw = (error.stack || error.message || '').trim()
    return raw || undefined
  }
  if (error && typeof error === 'object') {
    try {
      const serialized = JSON.stringify(error, null, 2)
      return serialized && serialized !== '{}' ? serialized : undefined
    } catch {
      return String(error)
    }
  }
  if (typeof error === 'number' || typeof error === 'boolean') {
    return String(error)
  }
  return undefined
}

function buildErrorState(error: unknown, fallback: string): ActionErrorState {
  const formatted = formatActionError(error, fallback)
    .replace(/^(?:match_musicbrainz|apply_musicbrainz_match)\s*(?:failed)?[:-]\s*/i, '')
    .trim()
  return {
    message: formatted || fallback,
    detail: extractRawErrorDetail(error),
  }
}

function resetModalState() {
  latestSearchRequestId += 1
  searchState.value = 'idle'
  results.value = []
  selectedResult.value = null
  searchError.value = null
  applyError.value = null
}

// Initialize form from track and clear state on close/reopen
watch(
  () => props.modelValue,
  (isOpen) => {
    resetModalState()
    if (isOpen && props.track) {
      searchParams.artist = props.track.artist || props.track.artist_name || ''
      searchParams.title = props.track.title || ''
      searchParams.album = props.track.album || props.track.album_name || ''

      // Auto-search if we have minimum data
      if (searchParams.artist && searchParams.title) {
        search()
      }
    }
  },
  { immediate: true },
)

function close() {
  resetModalState()
  emit('update:modelValue', false)
}

async function search() {
  if (!searchParams.title.trim() && !searchParams.artist.trim()) return

  const requestId = ++latestSearchRequestId
  searchState.value = 'loading'
  searchError.value = null
  applyError.value = null
  selectedResult.value = null
  results.value = []

  try {
    const matches = await metadataApi.matchMusicBrainz({
      title: searchParams.title,
      artist: searchParams.artist,
      album: searchParams.album || undefined,
    })

    if (requestId !== latestSearchRequestId) return

    // Convert to internal MatchResult type if needed (backend returns compatible struct)
    const normalized = matches as unknown as MatchResult[]
    results.value = normalized
    searchState.value = normalized.length > 0 ? 'results' : 'empty'
  } catch (error) {
    if (requestId !== latestSearchRequestId) return

    console.error('MusicBrainz search failed:', error)
    searchError.value = buildErrorState(error, DEFAULT_SEARCH_ERROR_MESSAGE)
    searchState.value = 'error'
  }
}

function clearAlbumFilterAndSearch() {
  searchParams.album = ''
  search()
}

async function applyMatch(match: MatchResult) {
  if (!props.track || isApplying.value) return

  selectedResult.value = match
  applyError.value = null
  isApplying.value = true

  try {
    const trackId = props.track.id
    const applied = await metadataApi.applyMusicBrainzMatch(trackId, match.recording_id)
    if (!applied) {
      applyError.value = {
        message: DEFAULT_APPLY_ERROR_MESSAGE,
        detail: `No library track was updated for track #${trackId} (recording_id: ${match.recording_id}).`,
      }
      return
    }
    // The caller's row has its own shape: hand back the library row, re-read.
    const fresh = await libraryApi.getTrackDetail(trackId).then(d => d.track).catch(() => null)
    if (fresh) emit('saved', fresh as unknown as LibraryTrack)
    emit('update:modelValue', false)
  } catch (error) {
    console.error('Failed to apply MusicBrainz match:', error)
    applyError.value = buildErrorState(error, DEFAULT_APPLY_ERROR_MESSAGE)
  } finally {
    isApplying.value = false
  }
}

function retryApply() {
  if (!selectedResult.value) return
  applyMatch(selectedResult.value)
}

function getScoreClass(score: number): string {
  if (score >= 90) return 'bg-ok text-on-accent'
  if (score >= 70) return 'bg-warn text-on-accent'
  return 'bg-elevated text-ink-2'
}
</script>
